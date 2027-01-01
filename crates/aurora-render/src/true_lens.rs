//! A picture seen through a true lens (`shaders/true_lens.wgsl`; the photo mode,
//! AV-5614): the scene drawn from many points of the lens's opening
//! (lens_points.rs), averaged as the light that goes through all of it. Hair, a
//! mirror or a glass are then really seen around, where the depth of field of a
//! single picture has to guess what they hide. Aurora's own: none of the reference
//! viewers has it.
//!
//! It stands after the depth of field, a small one that joins each picture to the
//! next, and before the exposure and the tone mapping (renderer.rs), in linear
//! light. The lamps have a layer of their own while the lens has highlights: in
//! each picture, a lamp is drawn over the patch of the lens the picture stands for,
//! and the highlights apply once, to all of them.
//!
//! [`LensStep`] says what a frame is for, [`LensShown`] which picture the passes
//! after it read. Its targets exist only while a frame asks for them.

use crate::bokeh;
use crate::dof::PostInputs;
use crate::lens_points::{EVEN, Opening, evenness, patch_reach, spread};
use crate::pipeline_cache::CachedPipelines;
use crate::renderer::DEPTH_FORMAT;
use crate::types::{LENS_AROUND, LensPicture, LensPoint, LensShown, LensStep, MirrorParams};
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The pictures added up at once, before these go into the sum of all: added one by
/// one to a sum of hundreds, what a half float leaves out of each shifts the colours.
const AT_ONCE: u32 = 16;
/// Bytes of a lamp in the list of those found (`Lamp` in true_lens.wgsl).
const LAMP_BYTES: u64 = 32;

/// Bytes of video memory a pixel of a photo takes for its lens: the two sums and the
/// picture; with `highlights`, the mask of the lights, their two layers, a depth and
/// the list of the lamps too, one for each cell of 4 x 4 pixels.
pub fn lens_bytes(highlights: bool) -> u64 {
    if highlights { 24 + 8 + 4 + 4 + LAMP_BYTES / 16 } else { 24 }
}

/// The size of the list of the lamps found in an image of `size`, in cells of `cell`
/// pixels: room for one in each. (A tree full of small lights has tens of thousands.)
fn list_bytes(size: (u32, u32), cell: u32, most: u64) -> u64 {
    let cells = u64::from(size.0.div_ceil(cell)) * u64::from(size.1.div_ceil(cell));
    // (after the arguments of their draw)
    (16 + cells * LAMP_BYTES).min(most / LAMP_BYTES * LAMP_BYTES)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    inv_proj: [[f32; 4]; 4],
    point: [f32; 4],
    iris: [f32; 4],
    circle: [f32; 4],
    image: [f32; 4],
    around: [[f32; 2]; LENS_AROUND],
    spread: [f32; 4],
}

/// The frame a lens takes.
pub(crate) struct Input<'a> {
    /// After its depth of field, and before it.
    pub picture: &'a wgpu::TextureView,
    pub sharp: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    /// A mask of the lights in place of [`TrueLens::lights`].
    pub lights: Option<&'a wgpu::TextureView>,
    pub proj: Mat4,
    pub cutout: bool,
}

/// The mirror of a frame, for [`TrueLens::seen`].
pub(crate) struct MirrorSeen<'a> {
    /// The depth of its image.
    pub depth: &'a wgpu::TextureView,
    pub mirror: &'a MirrorParams,
    pub inv_view_proj: Mat4,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MirrorUniform {
    inv_view_proj: [[f32; 4]; 4],
    in_box: [[f32; 4]; 4],
    plane: [f32; 4],
}

/// A picture the post pass can read.
struct Picture {
    view: wgpu::TextureView,
    post_bg: wgpu::BindGroup,
}

struct LampTargets {
    /// Where the scene has a light (object.wgsl `fs_lens_light`), at its own size.
    lights: wgpu::TextureView,
    scene: (u32, u32),
    /// The side of a cell the lamps are looked for in (pixels).
    cell: u32,
    /// The lamps of one picture, which then go into those of all. In a tree full of
    /// lights hundreds lie over each other: added one by one to the sum of all, a half
    /// float left each out in part, and not as much of every colour.
    own: wgpu::TextureView,
    layer: wgpu::TextureView,
    /// The scene's depth without the hair before it, and whether it is this frame's.
    behind: wgpu::TextureView,
    kept: bool,
    /// The lamps found, after the arguments of their draw.
    found: wgpu::Buffer,
}

struct Work {
    size: (u32, u32),
    few: wgpu::TextureView,
    sum: wgpu::TextureView,
    lamps: Option<LampTargets>,
    out: Picture,
    /// Whose they are, and how many points are in; none once one is missing.
    held: Option<(u64, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    None,
    Work,
    Shown,
}

pub(crate) struct TrueLens {
    layout: wgpu::BindGroupLayout,
    find_layout: wgpu::BindGroupLayout,
    patch_layout: wgpu::BindGroupLayout,
    seen_layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    mirror: wgpu::Buffer,
    /// The same of no mirror.
    no_mirror: wgpu::Buffer,
    /// What the points give together of the smallest lamps (`evenness`), and of which
    /// lens it is.
    even: wgpu::Buffer,
    even_of: Option<(u32, Opening)>,
    see: wgpu::RenderPipeline,
    /// The depth of what each pixel shows, and its size.
    seen: Option<((u32, u32), wgpu::TextureView)>,
    add: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    more: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    show_lamps: wgpu::RenderPipeline,
    find: wgpu::ComputePipeline,
    patch: wgpu::RenderPipeline,
    work: Option<Work>,
    /// The view's own: the last whole picture, its size, and whether it holds one.
    shown: Option<((u32, u32), Picture, bool)>,
    out: Out,
}

/// The module's source.
pub(crate) fn source() -> String {
    format!("{}\n{}", include_str!("shaders/iris.wgsl"), include_str!("shaders/true_lens.wgsl"))
}

/// Whether `point` draws the lamps apart. Not in a cut-out photo: what is behind its
/// subject is left out of it, lamps included (bokeh.rs `drawn`).
fn lamps_apart(point: &LensPoint, cutout: bool) -> bool {
    bokeh::gain(point.highlights) > 0.0 && !cutout
}

impl TrueLens {
    pub(crate) fn new(device: &wgpu::Device) -> TrueLens {
        use wgpu::ShaderStages as Stage;
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let color = texture(wgpu::TextureSampleType::Float { filterable: false });
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("true lens"),
                entries,
            })
        };
        let whole = layout(&[
            entry(0, Stage::FRAGMENT, uniform),
            entry(1, Stage::FRAGMENT, color),
            entry(2, Stage::FRAGMENT, color),
        ]);
        let find_layout = layout(&[
            entry(0, Stage::COMPUTE, uniform),
            entry(1, Stage::COMPUTE, color),
            entry(2, Stage::COMPUTE, color),
            entry(3, Stage::COMPUTE, texture(wgpu::TextureSampleType::Depth)),
            entry(4, Stage::COMPUTE, storage(false)),
        ]);
        let patch_layout = layout(&[
            entry(0, Stage::VERTEX_FRAGMENT, uniform),
            entry(5, Stage::VERTEX, storage(true)),
            entry(8, Stage::FRAGMENT, uniform),
        ]);
        let seen_layout = layout(&[
            entry(3, Stage::FRAGMENT, texture(wgpu::TextureSampleType::Depth)),
            entry(6, Stage::FRAGMENT, uniform),
            entry(7, Stage::FRAGMENT, texture(wgpu::TextureSampleType::Depth)),
        ]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("true lens"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let pipeline_layout = |group: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("true lens"),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        };
        let pipeline = |group: &wgpu::BindGroupLayout, vs: &str, fs: &str, blend| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout(group)),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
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
        let see = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("true lens depth"),
            layout: Some(&pipeline_layout(&seen_layout)),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_whole"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_seen"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: wgpu::PrimitiveState::default(),
            // (written as the shader gives it)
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
        });
        let added = |src_factor| {
            let part = wgpu::BlendComponent {
                src_factor,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            Some(wgpu::BlendState { color: part, alpha: part })
        };
        TrueLens {
            add: pipeline(&whole, "vs_whole", "fs_add", added(wgpu::BlendFactor::Constant)),
            copy: pipeline(&whole, "vs_whole", "fs_copy", None),
            more: pipeline(&whole, "vs_whole", "fs_copy", added(wgpu::BlendFactor::One)),
            show: pipeline(&whole, "vs_whole", "fs_show", None),
            show_lamps: pipeline(&whole, "vs_whole", "fs_show_lamps", None),
            patch: pipeline(&patch_layout, "vs_patch", "fs_patch", added(wgpu::BlendFactor::One)),
            find: device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some("true lens lamps"),
                layout: Some(&pipeline_layout(&find_layout)),
                module: &module,
                entry_point: Some("find"),
                compilation_options: Default::default(),
                cache: None,
            }),
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("true lens"),
                size: size_of::<Uniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            mirror: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("true lens mirror"),
                size: size_of::<MirrorUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            no_mirror: {
                use wgpu::util::DeviceExt;
                // (everything is a metre off its plane)
                let none = MirrorUniform {
                    plane: [0.0, 0.0, 0.0, 1.0],
                    ..Zeroable::zeroed()
                };
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("true lens no mirror"),
                    contents: bytemuck::bytes_of(&none),
                    usage: wgpu::BufferUsages::UNIFORM,
                })
            },
            even: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("true lens evenness"),
                size: size_of::<[f32; EVEN * EVEN]>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            even_of: None,
            see,
            seen: None,
            layout: whole,
            find_layout,
            patch_layout,
            seen_layout,
            work: None,
            shown: None,
            out: Out::None,
        }
    }

    /// Whether `ensure_targets` would make any for `what`, of a `scene` drawn at that
    /// size.
    pub(crate) fn needs(&self, what: &LensPicture, size: (u32, u32), scene: (u32, u32), cutout: bool) -> bool {
        self.needs_work(what, size, scene, cutout) || self.needs_shown(what, size)
    }

    fn needs_work(&self, what: &LensPicture, size: (u32, u32), scene: (u32, u32), cutout: bool) -> bool {
        let LensStep::Point(point) = &what.step else {
            return false;
        };
        let apart = lamps_apart(point, cutout);
        let asked = apart.then_some((scene, bokeh::tile(point.pixel)));
        let fits = |w: &Work| w.size == size && w.lamps.as_ref().map(|l| (l.scene, l.cell)) == asked;
        // (made for the first of its points, not half way)
        what.nth <= 1 && !self.work.as_ref().is_some_and(fits)
    }

    fn needs_shown(&self, what: &LensPicture, size: (u32, u32)) -> bool {
        let shows = matches!(what.shown, LensShown::Frame | LensShown::Kept | LensShown::Whole);
        shows && self.shown.as_ref().is_none_or(|(s, ..)| *s != size)
    }

    /// The targets `what` takes at `size` (the renderer makes them first, checked:
    /// renderer.rs `first_use`).
    pub(crate) fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        what: &LensPicture,
        size: (u32, u32),
        scene: (u32, u32),
        cutout: bool,
        post: &PostInputs,
    ) {
        let view = |label: &str, size: (u32, u32)| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            crate::renderer::make_view(device, label, size.0, size.1, FORMAT, 1, usage).1
        };
        let picture = |label: &str| {
            let view = view(label, size);
            Picture {
                post_bg: post.group(device, "post (true lens)", &view),
                view,
            }
        };
        if self.needs_work(what, size, scene, cutout) {
            self.work = None;
            let cell = match &what.step {
                LensStep::Point(point) if lamps_apart(point, cutout) => Some(bokeh::tile(point.pixel)),
                _ => None,
            };
            let most = device.limits().max_storage_buffer_binding_size;
            self.work = Some(Work {
                size,
                few: view("true lens few", size),
                sum: view("true lens sum", size),
                lamps: cell.map(|cell| LampTargets {
                    lights: view("true lens lights", scene),
                    scene,
                    cell,
                    own: view("true lens own lamps", (size.0.div_ceil(2), size.1.div_ceil(2))),
                    layer: view("true lens lamps", (size.0.div_ceil(2), size.1.div_ceil(2))),
                    behind: depth_view(device, "true lens behind", scene),
                    kept: false,
                    found: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("true lens lamps"),
                        size: list_bytes(size, cell, most),
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                }),
                out: picture("true lens out"),
                held: None,
            });
        }
        if self.needs_shown(what, size) {
            self.shown = None;
            self.shown = Some((size, picture("true lens shown"), false));
        }
    }

    /// The last frame was never drawn: what it added is not there.
    pub(crate) fn spoiled(&mut self) {
        if let Some(work) = &mut self.work {
            work.held = None;
        }
        if let Some((.., kept)) = &mut self.shown {
            *kept = false;
        }
    }

    /// The video memory has no room for what `what` takes: the points under way are
    /// let go, and the picture shown if it is not whole either.
    pub(crate) fn refused(&mut self, what: &LensPicture) {
        if matches!(what.step, LensStep::Point(_)) {
            self.work = None;
        }
        if self.shown.as_ref().is_some_and(|(.., kept)| !kept) {
            self.shown = None;
        }
    }

    /// The targets are let go.
    pub(crate) fn release(&mut self) {
        self.work = None;
        self.shown = None;
        self.seen = None;
        self.out = Out::None;
    }

    /// Whether [`TrueLens::seen`] would make a texture for a scene of `size`.
    pub(crate) fn needs_seen(&self, size: (u32, u32)) -> bool {
        self.seen.as_ref().is_none_or(|(s, _)| *s != size)
    }

    pub(crate) fn make_seen(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        self.seen = None;
        self.seen = Some((size, depth_view(device, "true lens depth", size)));
    }

    /// No room for it: a mirror goes by the depth of its glass.
    pub(crate) fn refused_seen(&mut self) {
        self.seen = None;
    }

    /// The depth of what each pixel of the scene shows, `depth` but on its mirror; none
    /// without a texture for it.
    pub(crate) fn seen(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        mirror: &MirrorSeen,
    ) -> Option<&wgpu::TextureView> {
        let (_, view) = self.seen.as_ref()?;
        let MirrorParams {
            point,
            normal,
            world_to_box,
        } = mirror.mirror;
        let uniform = MirrorUniform {
            inv_view_proj: mirror.inv_view_proj.to_cols_array_2d(),
            in_box: world_to_box.to_cols_array_2d(),
            plane: normal.extend(-normal.dot(*point)).to_array(),
        };
        queue.write_buffer(&self.mirror, 0, bytemuck::bytes_of(&uniform));
        self.see(device, encoder, view, depth, (&self.mirror, mirror.depth));
        Some(view)
    }

    /// The scene's depth before the hair's is written: a glint behind it is as far as it
    /// is. (By that of the hair, in focus, it was no disc but a point from each of the
    /// lens's.) Only for the point `take` is given next, where it has lamps apart.
    pub(crate) fn keep_depth(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) {
        let Some(lamps) = self.work.as_mut().and_then(|w| w.lamps.as_mut()) else {
            return;
        };
        lamps.kept = true;
        let behind = lamps.behind.clone();
        self.see(device, encoder, &behind, depth, (&self.no_mirror, depth));
    }

    /// `depth` drawn into `to`, but on the `mirror`, where it is that of its image.
    fn see(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        to: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        (mirror, image): (&wgpu::Buffer, &wgpu::TextureView),
    ) {
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("true lens depth"),
            layout: &self.seen_layout,
            entries: &[
                entry(3, wgpu::BindingResource::TextureView(depth)),
                entry(6, mirror.as_entire_binding()),
                entry(7, wgpu::BindingResource::TextureView(image)),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("true lens depth"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: to,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.see);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The mask of the scene's lights, which the renderer draws before `take`; none
    /// when `point` has no lamp apart.
    pub(crate) fn lights(&self, point: &LensPoint, cutout: bool) -> Option<&wgpu::TextureView> {
        let lamps = self.work.as_ref()?.lamps.as_ref()?;
        lamps_apart(point, cutout).then_some(&lamps.lights)
    }

    /// The picture to go on with after the frame [`TrueLens::take`] took last: the post
    /// pass's bind group that reads it, and its colours. None when there is none to
    /// show, or its targets are missing.
    pub(crate) fn picture(&self) -> Option<(&wgpu::BindGroup, &wgpu::TextureView)> {
        let picture = match self.out {
            Out::None => None,
            Out::Work => self.work.as_ref().map(|w| &w.out),
            Out::Shown => self.shown.as_ref().map(|(_, picture, _)| picture),
        };
        picture.map(|p| (&p.post_bg, &p.view))
    }

    /// The frame `input` taken as `what` says ([`TrueLens::picture`] is what comes
    /// out). False when a point of the picture asked is missing.
    pub(crate) fn take(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &Input,
        size: (u32, u32),
        what: &LensPicture,
    ) -> bool {
        self.out = Out::None;
        let mut work = self.work.take();
        let here = work.as_mut().filter(|w| w.size == size);
        // the last point is in, and every one before it
        let mut whole = false;
        let mut complete = true;
        if let LensStep::Point(point) = &what.step {
            let follows = |w: &Work| what.nth == 1 || w.held == Some((what.id, what.nth.wrapping_sub(1)));
            complete = false;
            if let Some(w) = here.filter(|w| what.nth > 0 && follows(w)) {
                self.add_point(device, queue, encoder, input, w, point, what.nth);
                w.held = Some((what.id, what.nth));
                complete = true;
                whole = what.nth == point.count;
            } else if let Some(w) = &mut work {
                // (another picture's, another size: this one misses a point)
                w.held = None;
            }
        }
        if whole && let Some(w) = &mut work {
            w.held = None;
        }
        match what.shown {
            LensShown::Nothing => {}
            LensShown::Final => {
                if whole {
                    self.out = Out::Work;
                }
                complete &= whole;
            }
            LensShown::Frame | LensShown::Kept | LensShown::Whole => {
                if let Some((_, picture, kept)) = self.shown.as_mut().filter(|(s, ..)| *s == size) {
                    let from = match what.shown {
                        LensShown::Whole if whole => work.as_ref().map(|w| &w.out.view),
                        LensShown::Frame => Some(input.picture),
                        _ if *kept => None,
                        // (it was let go meanwhile)
                        _ => {
                            complete = false;
                            Some(input.picture)
                        }
                    };
                    if let Some(from) = from {
                        let (layout, buffer) = (&self.layout, &self.buffer);
                        draw_whole(
                            device,
                            encoder,
                            (layout, buffer),
                            &self.copy,
                            &picture.view,
                            true,
                            (from, from),
                            1.0,
                        );
                        *kept = true;
                    }
                    self.out = Out::Shown;
                } else {
                    complete = false;
                }
            }
        }
        if let Some(lamps) = work.as_mut().and_then(|w| w.lamps.as_mut()) {
            lamps.kept = false;
        }
        // (whole or given up, and the frames go on: a large photo's are a gigabyte)
        if matches!(what.step, LensStep::Over) && work.as_ref().is_some_and(|w| w.held.is_none()) {
            work = None;
        }
        self.work = work;
        complete
    }

    /// `point`, the `nth` of its picture, added to it; the last one: the whole
    /// picture in `Work::out`.
    #[allow(clippy::too_many_arguments)]
    fn add_point(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &Input,
        w: &Work,
        point: &LensPoint,
        nth: u32,
    ) {
        let lamps = w.lamps.as_ref().filter(|_| lamps_apart(point, input.cutout));
        // (a cell is as large in the image as in the window: as many lamps to draw)
        let cell = bokeh::tile(point.pixel);
        let opening = Opening {
            blades: point.blades,
            rim: point.rim,
        };
        if lamps.is_some() && self.even_of != Some((point.count, opening)) {
            queue.write_buffer(&self.even, 0, bytemuck::cast_slice(&evenness(point.count, opening)));
            self.even_of = Some((point.count, opening));
        }
        let wide = spread(point.count);
        let uniform = Uniform {
            inv_proj: input.proj.inverse().to_cols_array_2d(),
            point: [point.at[0], point.at[1], patch_reach(point), point.rim.clamp(-1.0, 1.0)],
            iris: bokeh::iris(point.blades),
            circle: [
                point.circle[0],
                point.circle[1],
                if lamps.is_some() { bokeh::gain(point.highlights) } else { 0.0 },
                point.pixel.max(1.0),
            ],
            image: [w.size.0 as f32, w.size.1 as f32, cell as f32, if input.cutout { 1.0 } else { 0.0 }],
            around: point.around,
            spread: [0.5 / (wide * wide), 3.0 * wide, point.area, 0.0],
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&uniform));
        let bound = (&self.layout, &self.buffer);
        let first = (nth - 1).is_multiple_of(AT_ONCE);
        draw_whole(
            device,
            encoder,
            bound,
            &self.add,
            &w.few,
            first,
            (input.picture, input.picture),
            point.weight,
        );
        let last = nth == point.count;
        if last || nth.is_multiple_of(AT_ONCE) {
            draw_whole(device, encoder, bound, &self.more, &w.sum, nth <= AT_ONCE, (&w.few, &w.few), 1.0);
        }
        if let Some(lamps) = lamps {
            self.add_lamps(device, queue, encoder, input, w.size, lamps, (cell, nth == 1));
        }
        if last {
            let (pipeline, layer) = lamps.map_or((&self.show, &w.sum), |l| (&self.show_lamps, &l.layer));
            draw_whole(device, encoder, bound, pipeline, &w.out.view, true, (&w.sum, layer), 1.0);
        }
    }

    /// The lamps of the picture, over the patch of the lens it stands for.
    #[allow(clippy::too_many_arguments)]
    fn add_lamps(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &Input,
        size: (u32, u32),
        lamps: &LampTargets,
        (cell, first): (u32, bool),
    ) {
        let bind = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let view = |binding, view| bind(binding, wgpu::BindingResource::TextureView(view));
        // (6 vertices for each of the lamps, none found yet)
        queue.write_buffer(&lamps.found, 0, bytemuck::cast_slice(&[6u32, 0, 0, 0]));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("true lens lamps"),
            layout: &self.find_layout,
            entries: &[
                bind(0, self.buffer.as_entire_binding()),
                view(1, input.sharp),
                view(2, input.lights.unwrap_or(&lamps.lights)),
                view(3, if lamps.kept { &lamps.behind } else { input.depth }),
                bind(4, lamps.found.as_entire_binding()),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("true lens lamps"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.find);
            pass.set_bind_group(0, &group, &[]);
            let groups = |side: u32| side.div_ceil(cell).div_ceil(8);
            pass.dispatch_workgroups(groups(size.0), groups(size.1), 1);
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("true lens patches"),
            layout: &self.patch_layout,
            entries: &[
                bind(0, self.buffer.as_entire_binding()),
                bind(5, lamps.found.as_entire_binding()),
                bind(8, self.even.as_entire_binding()),
            ],
        });
        let mut pass = begin(encoder, &lamps.own, true);
        pass.set_pipeline(&self.patch);
        pass.set_bind_group(0, &group, &[]);
        pass.draw_indirect(&lamps.found, 0);
        drop(pass);
        let (bound, own) = ((&self.layout, &self.buffer), (&lamps.own, &lamps.own));
        draw_whole(device, encoder, bound, &self.more, &lamps.layer, first, own, 1.0);
    }
}

fn depth_view(device: &wgpu::Device, label: &str, size: (u32, u32)) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    crate::renderer::make_view(device, label, size.0, size.1, DEPTH_FORMAT, 1, usage).1
}

fn begin<'a>(encoder: &'a mut wgpu::CommandEncoder, to: &wgpu::TextureView, clear: bool) -> wgpu::RenderPass<'a> {
    let load = if clear {
        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
    } else {
        wgpu::LoadOp::Load
    };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("true lens"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: to,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

/// `pipeline` over the whole of `to`, reading `a` and `b`; `share`, what it is
/// multiplied by where it is added.
#[allow(clippy::too_many_arguments)]
fn draw_whole(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    (layout, buffer): (&wgpu::BindGroupLayout, &wgpu::Buffer),
    pipeline: &wgpu::RenderPipeline,
    to: &wgpu::TextureView,
    clear: bool,
    (a, b): (&wgpu::TextureView, &wgpu::TextureView),
    share: f32,
) {
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("true lens"),
        layout,
        entries: &[
            entry(0, buffer.as_entire_binding()),
            entry(1, wgpu::BindingResource::TextureView(a)),
            entry(2, wgpu::BindingResource::TextureView(b)),
        ],
    });
    let mut pass = begin(encoder, to, clear);
    pass.set_pipeline(pipeline);
    let share = f64::from(share);
    pass.set_blend_constant(wgpu::Color {
        r: share,
        g: share,
        b: share,
        a: share,
    });
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens_points::{Opening, lens_point};
    use crate::test_gpu::{Post, flat, pixels};

    const SIZE: (u32, u32) = (32, 8);

    struct Bench {
        device: wgpu::Device,
        queue: wgpu::Queue,
        post: Post,
        lens: TrueLens,
        depth: wgpu::TextureView,
        cutout: bool,
    }

    macro_rules! bench {
        () => {{
            let Some((device, queue)) = crate::test_gpu::device() else {
                return;
            };
            Bench {
                post: Post::new(&device, &queue),
                lens: TrueLens::new(&device),
                depth: depth(&device, &queue),
                device,
                queue,
                cutout: false,
            }
        }};
    }

    /// Nothing drawn: as far as can be.
    fn depth(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = crate::renderer::make_view(device, "depth", 4, 4, crate::renderer::DEPTH_FORMAT, 1, usage).1;
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        queue.submit([encoder.finish()]);
        view
    }

    fn image(device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32), at: impl Fn(u32, u32) -> [f32; 4]) -> wgpu::TextureView {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let format = wgpu::TextureFormat::Rgba32Float;
        let (texture, view) = crate::renderer::make_view(device, "image", size.0, size.1, format, 1, usage);
        let texels: Vec<[f32; 4]> = (0..size.0 * size.1).map(|i| at(i % size.0, i / size.0)).collect();
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 16),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        view
    }

    /// The `nth` point of a picture of `count`, with this share of the light.
    fn plain(count: u32, weight: f32) -> LensPoint {
        LensPoint {
            weight,
            ..lens_point(count, 0, Opening::default())
        }
    }

    impl Bench {
        /// A frame of the picture `id`: whether none is missing, and what shows.
        #[allow(clippy::too_many_arguments)]
        fn frame(
            &mut self,
            size: (u32, u32),
            (picture, lights): (&wgpu::TextureView, Option<&wgpu::TextureView>),
            id: u64,
            nth: u32,
            step: LensStep,
            shown: LensShown,
        ) -> (bool, Option<Vec<[f32; 4]>>) {
            let what = LensPicture { id, step, shown, nth };
            if self.lens.needs(&what, size, size, self.cutout) {
                self.lens
                    .ensure_targets(&self.device, &what, size, size, self.cutout, &self.post.inputs());
            }
            assert!(!self.lens.needs(&what, size, size, self.cutout));
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let input = Input {
                picture,
                sharp: picture,
                depth: &self.depth,
                lights,
                proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(0.9, 1.0, 0.1),
                cutout: self.cutout,
            };
            let whole = self.lens.take(&self.device, &self.queue, &mut encoder, &input, size, &what);
            let picture = self.lens.picture().map(|(_, view)| view.clone());
            self.queue.submit([encoder.finish()]);
            (whole, picture.map(|view| pixels(&self.device, &self.queue, &view, size)))
        }

        /// One of one colour, the `nth` of `count`.
        fn flat(&mut self, color: [f64; 4], id: u64, (nth, count): (u32, u32), weight: f32, shown: LensShown) -> (bool, Option<[f32; 4]>) {
            let view = flat(&self.device, &self.queue, SIZE, color);
            let step = LensStep::Point(plain(count, weight));
            let (whole, picture) = self.frame(SIZE, (&view, None), id, nth, step, shown);
            let one = picture.map(|p| {
                assert!(p.iter().all(|c| *c == p[0]), "one colour all over");
                p[0]
            });
            (whole, one)
        }

        fn over(&mut self, color: [f64; 4], shown: LensShown) -> Option<[f32; 4]> {
            let view = flat(&self.device, &self.queue, SIZE, color);
            self.frame(SIZE, (&view, None), 0, 0, LensStep::Over, shown).1.map(|p| p[0])
        }
    }

    fn near(a: [f32; 4], b: [f32; 4], by: f32) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= by * (b.abs() + 1e-3))
    }

    #[test]
    fn pictures_all_alike_come_out_as_one_of_them() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        // (as many as there are at most, of colours a half float rounds each time)
        let color = [0.7123, 0.0217, 3.337, 0.25];
        // (a device may round down what it adds, as Apple's do and Windows' software one,
        // the merge queue's: 0.85 % at the most with 256 of them, a level of 255. Added
        // one by one to the sum of all, they would be 1.3 to 5.5 % off)
        let by = 1e-2;
        for count in [32, 256] {
            let mut last = None;
            for k in 1..=count {
                let shown = if k == count { LensShown::Final } else { LensShown::Nothing };
                let (whole, picture) = b.flat(color, u64::from(count), (k, count), 1.0 / count as f32, shown);
                assert!(whole, "point {k}");
                assert_eq!(picture.is_some(), k == count);
                last = picture;
            }
            let last = last.expect("a picture");
            // (its glow is told from two of them)
            let asked = color.map(|v| v as f32);
            assert!(near(last, [asked[0], asked[1], asked[2], last[3]], by), "{count}: {last:?}");
            assert!((last[3] - asked[3]).abs() < 2e-3, "{count}: {last:?}");
        }
    }

    #[test]
    fn each_picture_has_its_share_of_the_light() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        b.flat([1.0, 0.0, 0.0, 0.0], 1, (1, 2), 0.25, LensShown::Nothing);
        let (whole, last) = b.flat([0.0, 40.0, 0.2, 0.0], 1, (2, 2), 0.75, LensShown::Final);
        let last = last.expect("a picture");
        assert!(whole && near(last, [0.25, 30.0, 0.15, 0.0], 1e-3), "{last:?}");
    }

    #[test]
    fn a_point_that_never_came_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let grey = [0.5, 0.5, 0.5, 0.0];
        assert!(b.flat(grey, 1, (1, 3), 0.3, LensShown::Nothing).0);
        assert_eq!(b.flat(grey, 1, (3, 3), 0.3, LensShown::Final), (false, None));
        // another picture's points are not its own
        assert!(b.flat(grey, 2, (1, 2), 0.5, LensShown::Nothing).0);
        assert_eq!(b.flat(grey, 3, (2, 2), 0.5, LensShown::Final), (false, None));
        // nor one the card refused to draw
        assert!(b.flat(grey, 5, (1, 2), 0.5, LensShown::Nothing).0);
        b.lens.spoiled();
        assert_eq!(b.flat(grey, 5, (2, 2), 0.5, LensShown::Final), (false, None));
        // it begins again
        assert!(b.flat(grey, 4, (1, 2), 0.5, LensShown::Nothing).0);
        assert!(b.flat(grey, 4, (2, 2), 0.5, LensShown::Final).1.is_some());
    }

    #[test]
    fn the_last_whole_picture_shows_meanwhile() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (red, green, blue) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]);
        let f = |c: [f64; 4]| c.map(|v| v as f32);
        // none yet: the frame itself
        assert_eq!(b.over(red, LensShown::Kept), Some(f(red)));
        // (which is kept, while the first one is made)
        assert_eq!(b.flat(green, 1, (1, 2), 0.5, LensShown::Kept).1, Some(f(red)));
        let (_, whole) = b.flat(green, 1, (2, 2), 0.5, LensShown::Whole);
        assert!(near(whole.expect("a picture"), f(green), 1e-3));
        assert!(near(b.over(blue, LensShown::Kept).expect("kept"), f(green), 1e-3));
        // let go
        assert_eq!(b.over(blue, LensShown::Frame), Some(f(blue)));
        // a photo's own leaves the view's alone
        b.flat(red, 9, (1, 1), 1.0, LensShown::Final);
        assert_eq!(b.over(green, LensShown::Kept), Some(f(blue)));
        b.lens.release();
        assert!(b.lens.picture().is_none());
    }

    /// A lamp that glows, somewhere else in each picture: its glow is spread as its
    /// light is, neither lost nor more.
    #[test]
    fn a_lamp_keeps_its_glow() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let count = 16;
        let mut last = None;
        for k in 0..count {
            let lit = |x, y| {
                if (x, y) == (k * 2, 3) {
                    [2.0, 1.0, 0.5, 0.8]
                } else {
                    [0.1, 0.1, 0.1, 0.0]
                }
            };
            let view = image(&b.device, &b.queue, SIZE, lit);
            let shown = if k + 1 == count { LensShown::Final } else { LensShown::Nothing };
            let step = LensStep::Point(plain(count, 1.0 / count as f32));
            last = b.frame(SIZE, (&view, None), 1, k + 1, step, shown).1;
        }
        let luma = |c: &[f32; 4]| c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
        let glow: f32 = last.expect("a picture").iter().map(|c| luma(c) * c[3]).sum();
        let whole = luma(&[2.0, 1.0, 0.5, 0.0]) * 0.8;
        assert!((glow - whole).abs() < 0.01 * whole, "{glow} of {whole}");
    }

    /// A photo takes the targets: the view is told that its picture is gone, and makes it
    /// again.
    #[test]
    fn a_picture_let_go_is_told() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let view = image(&b.device, &b.queue, SIZE, |_, _| [0.5, 0.5, 0.5, 0.0]);
        let over = |b: &mut Bench, shown| b.frame(SIZE, (&view, None), 3, 0, LensStep::Over, shown);
        assert!(over(&mut b, LensShown::Frame).0);
        assert!(over(&mut b, LensShown::Kept).0);
        b.lens.release();
        let (whole, picture) = over(&mut b, LensShown::Kept);
        assert!(!whole);
        assert!(near(picture.expect("the frame itself")[0], [0.5, 0.5, 0.5, 0.0], 1e-3));
    }

    /// The sums of a picture that is whole are let go as the view goes on, a photo's too:
    /// they are a gigabyte of a large one. Those under way are not.
    #[test]
    fn the_sums_of_a_whole_picture_are_let_go() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let grey = [0.5, 0.5, 0.5, 0.0];
        assert!(b.flat(grey, 1, (1, 2), 0.5, LensShown::Nothing).0);
        b.over(grey, LensShown::Kept);
        assert!(b.lens.work.is_some(), "a window's frame between two points");
        assert!(b.flat(grey, 1, (2, 2), 0.5, LensShown::Final).0);
        assert!(b.lens.work.is_some(), "the photo reads it");
        b.over(grey, LensShown::Kept);
        assert!(b.lens.work.is_none());
    }

    /// An edge out of focus of a photo with nothing behind it: half there.
    #[test]
    fn a_cut_out_edge_lets_half_through() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        b.cutout = true;
        b.flat([0.8, 0.4, 0.2, 1.0], 1, (1, 2), 0.5, LensShown::Nothing);
        let (_, last) = b.flat([0.0; 4], 1, (2, 2), 0.5, LensShown::Final);
        let last = last.expect("a picture");
        assert!(near(last, [0.4, 0.2, 0.1, 0.5], 1e-3), "{last:?}");
    }

    /// A depth image of `size`, all at `z` metres of a camera whose near plane is at
    /// 0.1.
    fn at_depth(b: &Bench, size: (u32, u32), z: f32) -> wgpu::TextureView {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = crate::renderer::make_view(&b.device, "depth", size.0, size.1, DEPTH_FORMAT, 1, usage).1;
        let mut encoder = b.device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.1 / z),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        b.queue.submit([encoder.finish()]);
        view
    }

    /// A wall 2 m away with a mirror of 1 m in its middle, that shows what is 6 m away.
    #[test]
    fn a_mirror_is_as_far_as_what_it_shows() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        const SIDE: (u32, u32) = (64, 64);
        let (wall, shown) = (at_depth(&b, SIDE, 2.0), at_depth(&b, (32, 32), 6.0));
        // (2 m high at 2 m)
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(2.0 * 0.5f32.atan(), 1.0, 0.1);
        let place =
            Mat4::from_scale_rotation_translation(glam::Vec3::new(1.0, 1.0, 0.3), Default::default(), glam::Vec3::new(0.0, 0.0, -2.0));
        let mirror = MirrorParams {
            point: glam::Vec3::new(0.0, 0.0, -2.02),
            normal: glam::Vec3::Z,
            world_to_box: place.inverse(),
        };
        let seen = MirrorSeen {
            depth: &shown,
            mirror: &mirror,
            inv_view_proj: proj.inverse(),
        };
        let mut encoder = b.device.create_command_encoder(&Default::default());
        assert!(
            b.lens.seen(&b.device, &b.queue, &mut encoder, &wall, &seen).is_none(),
            "no texture yet"
        );
        assert!(b.lens.needs_seen(SIDE));
        b.lens.make_seen(&b.device, SIDE);
        assert!(!b.lens.needs_seen(SIDE));
        let depth = b
            .lens
            .seen(&b.device, &b.queue, &mut encoder, &wall, &seen)
            .expect("a depth")
            .clone();
        b.queue.submit([encoder.finish()]);
        let all = crate::test_gpu::depths(&b.device, &b.queue, &depth, SIDE);
        let z = |x: u32, y: u32| 0.1 / all[(y * SIDE.0 + x) as usize];
        // its half of the picture
        for (x, y) in [(32, 32), (18, 32), (45, 45)] {
            assert!((z(x, y) - 6.0).abs() < 1e-3, "{} m in the mirror", z(x, y));
        }
        for (x, y) in [(3, 32), (32, 60), (13, 32), (50, 50)] {
            assert!((z(x, y) - 2.0).abs() < 1e-3, "{} m on the wall", z(x, y));
        }
    }

    /// The sun on what is far behind hair in focus: a disc, by the depth without the hair.
    #[test]
    fn a_glint_behind_hair_is_a_disc() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (hair, far) = (at_depth(&b, WIDE, 2.0), at_depth(&b, WIDE, 4000.0));
        b.depth = hair;
        let nothing = image(&b.device, &b.queue, WIDE, |_, _| [0.0; 4]);
        let mut middle = |keep: bool| {
            let mut last = None;
            for k in 0..32 {
                let point = LensPoint {
                    highlights: 0.8,
                    circle: [CIRCLE, 2.0],
                    ..lens_point(32, k, Opening::default())
                };
                let at = (64.0 + CIRCLE * point.at[0], 64.0 - CIRCLE * point.at[1]);
                let glint = |x: u32, y: u32| (x as f32 + 0.5 - at.0).abs() < 1.5 && (y as f32 + 0.5 - at.1).abs() < 1.5;
                let picture = image(&b.device, &b.queue, WIDE, |x, y| {
                    if glint(x, y) {
                        [30.0, 30.0, 30.0, 0.0]
                    } else {
                        [0.05, 0.05, 0.05, 0.0]
                    }
                });
                let shown = if k == 31 { LensShown::Final } else { LensShown::Nothing };
                let what = LensPicture {
                    id: 9,
                    step: LensStep::Point(point),
                    shown,
                    nth: k + 1,
                };
                b.lens.ensure_targets(&b.device, &what, WIDE, WIDE, false, &b.post.inputs());
                if keep {
                    let mut encoder = b.device.create_command_encoder(&Default::default());
                    b.lens.keep_depth(&b.device, &mut encoder, &far);
                    b.queue.submit([encoder.finish()]);
                }
                last = b.frame(WIDE, (&picture, Some(&nothing)), 9, k + 1, LensStep::Point(point), shown).1;
            }
            range(&ring(&last.expect("a picture"), 0.0, CIRCLE - 6.0))
        };
        let (low, high) = middle(true);
        // (over the glint of each picture, a point, which has no blur of its own here)
        assert!(low > 0.5 && low > 0.65 * high, "{low} to {high}");
        assert!(middle(false).0 < 0.2, "by the hair's depth, points");
    }

    const WIDE: (u32, u32) = (128, 128);
    const CIRCLE: f32 = 40.0;
    const LAMP: [f32; 3] = [1.0, 0.6, 0.2];

    /// A lamp of 5 pixels in the middle of a dark image, `z` metres away, through a
    /// lens focused at 2 m whose circle is 40 pixels far behind it.
    fn lamp(b: &mut Bench, count: u32, opening: Opening, highlights: f32, z: f32) -> Vec<[f32; 4]> {
        glowing(b, count, opening, highlights, z, (2.5, 0.0))
    }

    /// The same of another half side (pixels), so much of which glows.
    fn glowing(b: &mut Bench, count: u32, opening: Opening, highlights: f32, z: f32, (half, glow): (f32, f32)) -> Vec<[f32; 4]> {
        let circle = CIRCLE * (z - 2.0) / z;
        let mut last = None;
        for k in 0..count {
            let point = LensPoint {
                highlights,
                circle: [CIRCLE, 2.0],
                ..lens_point(count, k, opening)
            };
            let middle = (64.0 + circle * point.at[0], 64.0 - circle * point.at[1]);
            // (its edges fall between pixels)
            let cover = |x: u32, y: u32| {
                let part = |a: f32, m: f32| (half + 0.5 - (a + 0.5 - m).abs()).clamp(0.0, 1.0);
                part(x as f32, middle.0) * part(y as f32, middle.1)
            };
            let picture = image(&b.device, &b.queue, WIDE, |x, y| {
                let c = cover(x, y);
                [0.02 + LAMP[0] * c, 0.02 + LAMP[1] * c, 0.02 + LAMP[2] * c, glow * c]
            });
            let lights = image(&b.device, &b.queue, WIDE, |x, y| {
                if cover(x, y) > 0.5 { [1.0, 0.0, 1.0 / z, 0.0] } else { [0.0; 4] }
            });
            let shown = if k + 1 == count { LensShown::Final } else { LensShown::Nothing };
            let (whole, picture) = b.frame(WIDE, (&picture, Some(&lights)), 7, k + 1, LensStep::Point(point), shown);
            assert!(whole);
            last = picture;
        }
        last.expect("a picture")
    }

    /// The reds of the pixels from `from` to `to` pixels of the middle.
    fn ring(picture: &[[f32; 4]], from: f32, to: f32) -> Vec<f32> {
        let far = |i: usize| glam::Vec2::new((i as u32 % WIDE.0) as f32 - 63.5, (i as u32 / WIDE.0) as f32 - 63.5).length();
        (0..picture.len())
            .filter(|i| (from..to).contains(&far(*i)))
            .map(|i| picture[i][0])
            .collect()
    }

    fn range(all: &[f32]) -> (f32, f32) {
        all.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)))
    }

    #[test]
    fn a_lamp_out_of_focus_is_an_even_disc() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        for count in [32, 128] {
            let picture = lamp(&mut b, count, Opening::default(), 0.8, 4000.0);
            // (its edge is as soft as the lamp is wide)
            let (low, high) = range(&ring(&picture, 0.0, CIRCLE - 6.0));
            assert!(low > 0.92 * high, "{count} pictures: {low} to {high}");
            assert!(high > 0.4 && high <= LAMP[0] * LIFTED + 0.1, "as bright as the lamp, or so: {high}");
            // as large as the lens makes it, and nothing past it
            let (_, past) = range(&ring(&picture, CIRCLE + 5.0, 62.0));
            assert!(past < 0.06, "{count} pictures: {past} past its edge");
        }
    }

    /// The disc of a round lamp of `radius` pixels, seen in `count` pictures as frames
    /// have it: how bright, how uneven, and in how many pixels of theirs it was.
    fn disc_of(b: &mut Bench, count: u32, opening: Opening, radius: f32) -> (f32, f32, usize) {
        let mut last = None;
        let mut seen = 0;
        for k in 0..count {
            let point = LensPoint {
                highlights: 0.8,
                circle: [CIRCLE, 2.0],
                ..lens_point(count, k, opening)
            };
            // (each picture has its pixels elsewhere: renderer.rs `lens_jitter`)
            let jitter = glam::Vec2::new((k as f32 * 0.618_034).fract(), (k as f32 * 0.754_878).fract());
            let at = glam::Vec2::new(63.5 + CIRCLE * point.at[0], 63.5 - CIRCLE * point.at[1]) + jitter;
            // (a pixel is lit when its middle is)
            let lit = |x: u32, y: u32| glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(at) < radius;
            seen += (0..WIDE.0 * WIDE.1).filter(|i| lit(i % WIDE.0, i / WIDE.0)).count();
            let picture = image(&b.device, &b.queue, WIDE, |x, y| {
                let c = if lit(x, y) { 1.0 } else { 0.02 };
                [c, c, c, 0.0]
            });
            let lights = image(&b.device, &b.queue, WIDE, |x, y| {
                if lit(x, y) { [1.0, 0.0, 1.0 / 4000.0, 0.0] } else { [0.0; 4] }
            });
            let shown = if k + 1 == count { LensShown::Final } else { LensShown::Nothing };
            last = b.frame(WIDE, (&picture, Some(&lights)), 13, k + 1, LensStep::Point(point), shown).1;
        }
        // (within the sides of an opening of six)
        let disc = ring(&last.expect("a picture"), 0.0, CIRCLE * 0.8);
        let mean = disc.iter().sum::<f32>() / disc.len() as f32;
        let off = (disc.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / disc.len() as f32).sqrt();
        (mean, off / mean, seen)
    }

    /// The disc of a small lamp has its colour, over a sky as bright: not that of the sky
    /// right beside it, which is looked at for the lamps too thin to be where the mask has
    /// them. (bokeh.rs `a_small_lamp_over_a_bright_sky_keeps_its_colour`)
    #[test]
    fn a_small_lamp_over_a_bright_sky_keeps_its_colour() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let (amber, sky) = ([1.3, 0.8, 0.26, 0.0], [0.6, 0.75, 0.96, 0.0]);
        for half in [1.0, 1.5, 2.5] {
            // the picture, and the same without the lamp in its mask: its disc is what
            // the two have apart
            let mut drawn = |lamp: bool| {
                let mut last = None;
                for k in 0..32 {
                    let point = LensPoint {
                        highlights: 0.8,
                        circle: [CIRCLE, 2.0],
                        ..lens_point(32, k, Opening::default())
                    };
                    let at = (64.0 + CIRCLE * point.at[0], 64.0 - CIRCLE * point.at[1]);
                    let lit = |x: u32, y: u32| (x as f32 + 0.5 - at.0).abs() < half && (y as f32 + 0.5 - at.1).abs() < half;
                    let picture = image(&b.device, &b.queue, WIDE, |x, y| if lit(x, y) { amber } else { sky });
                    let lights = image(&b.device, &b.queue, WIDE, |x, y| {
                        if lamp && lit(x, y) {
                            [1.0, 0.0, 1.0 / 4000.0, 0.0]
                        } else {
                            [0.0; 4]
                        }
                    });
                    let shown = if k == 31 { LensShown::Final } else { LensShown::Nothing };
                    last = b.frame(WIDE, (&picture, Some(&lights)), 17, k + 1, LensStep::Point(point), shown).1;
                }
                let all = last.expect("a picture");
                let far = |i: usize| glam::Vec2::new((i as u32 % WIDE.0) as f32 - 63.5, (i as u32 / WIDE.0) as f32 - 63.5).length();
                let disc: Vec<_> = (0..all.len()).filter(|i| far(*i) < CIRCLE * 0.8).map(|i| all[i]).collect();
                [0, 2].map(|c| disc.iter().map(|p| p[c]).sum::<f32>() / disc.len() as f32)
            };
            let ([red, blue], [_, sky_blue]) = (drawn(true), drawn(false));
            // (an amber disc over a blue sky takes its blue away)
            assert!(red > 0.9 && blue < 0.6 * sky_blue, "{half}: red {red}, blue {blue} of {sky_blue}");
        }
    }

    /// A bulb of a string of lights far away: about a pixel wide, it is in some of the
    /// pictures only. Its disc was in patches.
    #[test]
    fn a_lamp_of_a_pixel_is_an_even_disc() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        for (count, opening) in [
            (32, Opening::default()),
            (128, Opening::default()),
            (128, Opening { blades: 6, rim: 0.0 }),
        ] {
            let (mean, uneven, seen) = disc_of(&mut b, count, opening, 0.6);
            assert!(seen > count as usize / 2, "{seen} pixels lit in {count} pictures");
            assert!(mean > 0.1, "{count}: a disc, {mean}");
            assert!(uneven < 0.15, "{count} pictures, {opening:?}: {uneven} of {mean}");
        }
    }

    /// So many lamps of a pixel or so, amber over a sky, a picture's pixels elsewhere in
    /// each: what is in the middle of the image.
    fn ambers(b: &mut Bench, count: u32, radius: f32, sky: [f32; 4], at: &dyn Fn(glam::Vec2) -> f32) -> Vec<[f32; 4]> {
        const AMBER: [f32; 4] = [1.3, 0.8, 0.26, 0.0];
        let mut last = None;
        for k in 0..count {
            let point = LensPoint {
                highlights: 0.8,
                circle: [CIRCLE, 2.0],
                ..lens_point(count, k, Opening::default())
            };
            let jitter = glam::Vec2::new((k as f32 * 0.618_034).fract(), (k as f32 * 0.754_878).fract());
            let moved = glam::Vec2::new(CIRCLE * point.at[0], -CIRCLE * point.at[1]) + jitter;
            // (`at`: how far a place of the image is from the nearest of them)
            let lit = |x: u32, y: u32| at(glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - moved) < radius;
            let picture = image(&b.device, &b.queue, WIDE, |x, y| if lit(x, y) { AMBER } else { sky });
            let lights = image(&b.device, &b.queue, WIDE, |x, y| {
                if lit(x, y) { [1.0, 0.0, 1.0 / 4000.0, 0.0] } else { [0.0; 4] }
            });
            let shown = if k + 1 == count { LensShown::Final } else { LensShown::Nothing };
            last = b.frame(WIDE, (&picture, Some(&lights)), 19, k + 1, LensStep::Point(point), shown).1;
        }
        let far = |i: usize| glam::Vec2::new((i as u32 % WIDE.0) as f32 - 63.5, (i as u32 / WIDE.0) as f32 - 63.5).length();
        let all = last.expect("a picture");
        (0..all.len()).filter(|i| far(*i) < CIRCLE * 0.8).map(|i| all[i]).collect()
    }

    /// A bulb of a pixel or two before a bright sky: how small it is is told by its own
    /// pixels, not by those of the sky around it, nearly as bright.
    #[test]
    fn a_small_lamp_is_an_even_disc_over_a_bright_sky() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let sky = [0.6, 0.75, 0.96, 0.0];
        let middle = glam::Vec2::splat(63.5);
        let mut worst = Vec::new();
        for (radius, most) in [(0.6, 0.08), (0.8, 0.06), (1.0, 0.03), (1.5, 0.02)] {
            let disc = ambers(&mut b, 128, radius, sky, &|at| at.distance(middle));
            // (by how much of the sky's blue it takes away)
            let taken: Vec<f32> = disc.iter().map(|c| sky[2] - c[2]).collect();
            let mean = taken.iter().sum::<f32>() / taken.len() as f32;
            let off = (taken.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / taken.len() as f32).sqrt();
            assert!(mean > 0.01, "{radius}: a disc, {mean}");
            if off / mean > most {
                worst.push((radius, off / mean, mean));
            }
        }
        assert!(worst.is_empty(), "uneven (radius, share, mean): {worst:?}");
    }

    /// Strings of bulbs whose discs lie over each other by the dozen are of the bulbs'
    /// colour: each adds a little at a time, which must not be lost in what is there.
    #[test]
    fn many_discs_over_each_other_keep_their_colour() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let dark = [0.0, 0.0, 0.0, 0.0];
        let mut wrong = Vec::new();
        for (step, count) in [(32.0, 128), (8.0, 32), (8.0, 128), (4.0, 128)] {
            let nearest = |at: glam::Vec2| ((at / step).fract_gl() * step - glam::Vec2::splat(step * 0.5)).length();
            let disc = ambers(&mut b, count, 0.75, dark, &nearest);
            let sum = disc
                .iter()
                .fold([0.0f64; 3], |s, c| std::array::from_fn(|i| s[i] + f64::from(c[i])));
            let (green, blue) = (sum[1] / sum[0], sum[2] / sum[0]);
            // (0.8 / 1.3 and 0.26 / 1.3)
            if (green - 0.6154).abs() > 0.02 || (blue - 0.2).abs() > 0.01 {
                wrong.push((step, count, green, blue));
            }
        }
        assert!(wrong.is_empty(), "(step, pictures, green, blue) of red: {wrong:?}");
    }

    /// Between a lamp of a pixel, which is spread, and a large one, which is not: the
    /// pictures have to agree on which it is, though each has it in other pixels.
    #[test]
    fn a_lamp_of_any_width_is_an_even_disc() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        for count in [32, 128] {
            for (radius, most) in [
                (0.8, 0.12),
                (1.0, 0.1),
                (1.25, 0.08),
                (1.5, 0.07),
                (1.75, 0.06),
                (2.0, 0.05),
                (2.5, 0.03),
                (3.0, 0.02),
                (4.0, 0.015),
            ] {
                let (mean, uneven, _) = disc_of(&mut b, count, Opening::default(), radius);
                assert!(uneven < most, "{count} pictures of a lamp of {radius}: {uneven} of {mean}");
            }
        }
    }

    /// Trees full of small lights: every one of them has its disc. (Past 16,384 cells of
    /// lamps the rest had none, from some height of the photo down.)
    #[test]
    fn every_light_of_many_has_its_disc() {
        const LARGE: (u32, u32) = (2048, 1024);
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        // (32,768, whose discs barely touch: laid over each other, they would be the mean
        // of those that are there)
        let lit = |x: u32, y: u32| x % 8 == 1 && y % 8 == 1;
        let picture = image(&b.device, &b.queue, LARGE, |x, y| {
            let c = if lit(x, y) { 1.0 } else { 0.02 };
            [c, c, c, 0.0]
        });
        let lights = image(&b.device, &b.queue, LARGE, |x, y| {
            if lit(x, y) { [1.0, 0.0, 1.0 / 4000.0, 0.0] } else { [0.0; 4] }
        });
        let mut last = None;
        for k in 0..32 {
            let point = LensPoint {
                highlights: 0.8,
                circle: [4.0, 2.0],
                ..lens_point(32, k, Opening::default())
            };
            let shown = if k == 31 { LensShown::Final } else { LensShown::Nothing };
            last = b
                .frame(LARGE, (&picture, Some(&lights)), 11, k + 1, LensStep::Point(point), shown)
                .1;
        }
        let last = last.expect("a picture");
        let rows = |from: u32, to: u32| {
            let all = &last[(from * LARGE.0) as usize..(to * LARGE.0) as usize];
            all.iter().map(|c| c[0]).sum::<f32>() / all.len() as f32
        };
        let (top, bottom) = (rows(80, 240), rows(784, 944));
        assert!(top > 0.2, "{top}: discs");
        assert!((bottom - top).abs() < 0.03 * top, "{top} at the top, {bottom} at the bottom");
    }

    /// The disc of a lamp is laid over it, and does not hide its glow: a large one was
    /// not white hot any more with the highlights up.
    #[test]
    fn a_lamp_glows_as_much_with_the_highlights() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let glow = |b: &mut Bench, highlights: f32, half: f32| -> f32 {
            let picture = glowing(b, 32, Opening::default(), highlights, 8.0, (half, 0.8));
            let light = |c: &[f32; 4]| (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722) * c[3];
            picture.iter().map(light).sum()
        };
        for half in [2.5, 20.0] {
            let (without, with) = (glow(&mut b, 0.0, half), glow(&mut b, 0.6, half));
            assert!((with - without).abs() < 0.03 * without, "{half}: {with} of {without}");
        }
    }

    /// `LIFTED` in true_lens.wgsl.
    const LIFTED: f32 = 3.0;

    #[test]
    fn the_highlights_say_how_bright_the_discs_are() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let middle = |b: &mut Bench, highlights: f32| {
            let all = ring(&lamp(b, 32, Opening::default(), highlights, 4000.0), 0.0, 30.0);
            all.iter().sum::<f32>() / all.len() as f32
        };
        let (none, some, most) = (middle(&mut b, 0.0), middle(&mut b, 0.4), middle(&mut b, 1.0));
        // (its 25 pixels of light over 5,000)
        assert!(none < 0.04, "{none}");
        assert!(none < some && some < most, "{none}, {some}, {most}");
        // in focus, it is what it is
        let sharp = lamp(&mut b, 32, Opening::default(), 1.0, 2.0);
        let (_, high) = range(&ring(&sharp, 0.0, 2.0));
        assert!((high - 1.02).abs() < 0.02, "{high}");
        assert!(range(&ring(&sharp, 8.0, 60.0)).1 < 0.03);
    }

    #[test]
    fn a_disc_has_the_sides_of_the_opening() {
        let _gpu = crate::test_gpu::lock();
        let mut b = bench!();
        let five = Opening { blades: 5, rim: 0.0 };
        let lit = |picture: &[[f32; 4]], x: f32, y: f32| picture[((64.0 + y) as u32 * WIDE.0 + (64.0 + x) as u32) as usize][0] > 0.2;
        // behind the focus a corner up, in front of it the lens is seen upside down
        for (z, up) in [(4000.0, 1.0), (1.0, -1.0)] {
            let picture = lamp(&mut b, 64, five, 0.8, z);
            assert!(lit(&picture, 0.0, -0.9 * CIRCLE * up), "a corner, {z} m away");
            assert!(!lit(&picture, 0.0, 0.9 * CIRCLE * up), "a side, {z} m away");
        }
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/):
//   [Alchemy] newview/app_settings/shaders/class1/deferred/postDeferredF.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Zanibar (highlight gain, shaped aperture)
//   [Alchemy] newview/app_settings/settings_alchemy.xml, the bokeh's options
//     no copyright line in its header
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Zanibar (the bokeh's settings and their defaults)
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The discs of the depth of field (`shaders/bokeh.wgsl`): each small bright
//! point out of focus drawn as a disc of light, in the shape of the lens's
//! opening (`shaders/iris.wgsl`). dof.rs runs it between its blur and its
//! composite while the lens asks for it (`DepthOfField::highlights`): without,
//! nothing here is made nor drawn.
//!
//! The options are Alchemy's (RenderBokehHighlightGain,
//! RenderBokehApertureBlades, RenderBokehSphericalAberration in
//! settings_alchemy.xml, drawn by postDeferredF.glsl; originally LGPL 2.1),
//! neutral by default as there; the drawing is Aurora's own.

use crate::DepthOfField;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The mask of the scene's lights (`Targets::lights`): how much of a light there
/// is, the own light of an emissive face, and how near it is. Half floats: through
/// a long lens wide open, ten bits put a jewel in focus 5 pixels out of it.
pub(crate) const LIGHTS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Half pixels per tile whose bright points are one disc, in the window.
const TILE: u32 = 4;
/// The largest, in a photo of many more pixels: a tile of 64 of its pixels,
/// which the parts of a photo start on (TILE_ALIGN in the viewer's snapshot).
const LARGEST_TILE: u32 = 32;
/// How far around a point it is looked whether it stands out: half pixels of the
/// window (AROUND in bokeh.wgsl).
const AROUND: f32 = 100.0;
/// How much more a bright point counts with the highlights at their most: one
/// half pixel is then most of a disc of 60 pixels across.
const MOST: f32 = 4096.0;

/// The opening of a lens of `blades` sides (`iris.wgsl`; round under 3).
pub(crate) fn iris(blades: u32) -> [f32; 4] {
    if blades < 3 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let side = std::f32::consts::TAU / blades as f32;
    [blades as f32, side * 0.5, (side * 0.5).cos(), side.sin() / side]
}

/// How much more a bright point counts for the lens's highlights (0 to 1): by
/// multiplying, since what a disc of twice the width needs is four times as
/// much. 0 for none.
pub(crate) fn gain(highlights: f32) -> f32 {
    if highlights.is_finite() {
        MOST.powf(highlights.clamp(0.0, 1.0)) - 1.0
    } else {
        0.0
    }
}

/// Whether the lens draws discs. Not in a cut-out photo: what is behind its
/// subject is left out of it, lamps included.
pub(crate) fn drawn(lens: &DepthOfField, cutout: bool) -> bool {
    gain(lens.highlights) > 0.0 && !cutout
}

/// Half pixels per tile in an image of `pixel` pixels for each of the window's:
/// as many tiles as in the window, or a photo of four times its rows would
/// draw 256 times as much.
pub(crate) fn tile(pixel: f32) -> u32 {
    // (what is no number is 0 once cast)
    let times = (pixel.clamp(1.0, 64.0) as u32).max(1);
    (TILE << times.ilog2()).min(LARGEST_TILE)
}

/// How far, in pixels of the image, the discs of circles of `max_coc` pixels
/// at most read an image of `pixel` pixels for each of the window's around
/// each one: a disc's radius, its tile and those beside it, and around these what
/// tells whether it stands out.
pub(crate) fn reach(max_coc: f32, pixel: f32) -> u32 {
    let look = (max_coc + 2.0 * AROUND * pixel.max(1.0)).ceil() as u32;
    look + 2 * 2 * 2 * tile(pixel)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    iris: [f32; 4],
    look: [f32; 4],
    lens: [f32; 4],
}

/// The images the discs need, for an image of one size.
pub(crate) struct Targets {
    /// Half pixels per tile they were made for.
    tile: u32,
    tiles: (u32, u32),
    /// The size of the scene's own image.
    scene: (u32, u32),
    /// Where the scene has a light, at that size (object.wgsl `fs_lens_light`).
    pub lights: wgpu::TextureView,
    color: wgpu::TextureView,
    place: wgpu::TextureView,
    sum: wgpu::TextureView,
    /// The far and near fields with their discs: the composite's.
    pub far: wgpu::TextureView,
    pub near: wgpu::TextureView,
}

impl Targets {
    /// Those of a half-resolution image of `half` pixels, of a scene drawn at
    /// `scene` pixels.
    pub(crate) fn new(device: &wgpu::Device, half: (u32, u32), tile: u32, scene: (u32, u32)) -> Targets {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = |label: &str, (w, h): (u32, u32)| crate::renderer::make_view(device, label, w, h, FORMAT, 1, usage).1;
        let tiles = (half.0.div_ceil(tile), half.1.div_ceil(tile));
        Targets {
            tile,
            tiles,
            scene,
            lights: crate::renderer::make_view(device, "bokeh lights", scene.0, scene.1, LIGHTS_FORMAT, 1, usage).1,
            color: view("bokeh points", tiles),
            place: view("bokeh places", tiles),
            sum: view("bokeh discs", half),
            far: view("bokeh far", half),
            near: view("bokeh near", half),
        }
    }

    /// The tile and the scene's size they were made for.
    pub(crate) fn made_for(&self) -> (u32, (u32, u32)) {
        (self.tile, self.scene)
    }
}

/// The image, the mask of its lights, and the blur's half-resolution images: the
/// image with its circles, and its far and near fields.
pub(crate) struct Blurred<'a> {
    pub image: &'a wgpu::TextureView,
    pub lights: &'a wgpu::TextureView,
    pub half: &'a wgpu::TextureView,
    pub far: &'a wgpu::TextureView,
    pub near: &'a wgpu::TextureView,
}

pub(crate) struct Bokeh {
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    points: wgpu::RenderPipeline,
    discs_far: wgpu::RenderPipeline,
    discs_near: wgpu::RenderPipeline,
    far: wgpu::RenderPipeline,
    near: wgpu::RenderPipeline,
}

/// The module's source.
pub(crate) fn source() -> String {
    format!("{}\n{}", include_str!("shaders/iris.wgsl"), include_str!("shaders/bokeh.wgsl"))
}

impl Bokeh {
    pub(crate) fn new(device: &wgpu::Device) -> Bokeh {
        let visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bokeh"),
            entries: &[
                tex(0),
                tex(1),
                tex(2),
                tex(3),
                tex(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bokeh params"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bokeh"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bokeh"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let added = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let added = wgpu::BlendState {
            color: added,
            alpha: added,
        };
        let pipe = |label: &str, vs: &str, fs: &str, targets: usize, blend: Option<wgpu::BlendState>| {
            let target = Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            });
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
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
                    targets: &vec![target; targets],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Bokeh {
            points: pipe("bokeh points", "vs_whole", "fs_points", 2, None),
            discs_far: pipe("bokeh far discs", "vs_far", "fs_disc", 1, Some(added)),
            discs_near: pipe("bokeh near discs", "vs_near", "fs_disc", 1, Some(added)),
            far: pipe("bokeh far", "vs_whole", "fs_far", 1, None),
            near: pipe("bokeh near", "vs_whole", "fs_near", 1, None),
            layout,
            buffer,
        }
    }

    /// The discs of the points of `blurred`, laid over its two fields into
    /// `targets`' own.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        blurred: &Blurred,
        targets: &Targets,
        lens: &DepthOfField,
    ) {
        let uniform = Uniform {
            iris: iris(lens.blades),
            look: [
                gain(lens.highlights),
                lens.rim.clamp(-1.0, 1.0),
                targets.tile as f32,
                lens.pixel.max(1.0),
            ],
            lens: [lens.coc_scale, lens.focus, lens.focus_far, lens.max_coc.max(0.5)],
        };
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&uniform));
        type Views<'v> = [&'v wgpu::TextureView];
        let mut run = |label: &str, to: &Views, pipe: &wgpu::RenderPipeline, from: &Views, (vertices, instances): (u32, u32)| {
            let texture = |binding: u32| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(from[binding as usize]),
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bokeh"),
                layout: &self.layout,
                entries: &[
                    texture(0),
                    texture(1),
                    texture(2),
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(blurred.image),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(blurred.lights),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.buffer.as_entire_binding(),
                    },
                ],
            });
            let attachments: Vec<_> = to
                .iter()
                .map(|view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                })
                .collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &attachments,
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..vertices, 0..instances);
        };
        let Blurred { half, far, near, .. } = *blurred;
        let t = targets;
        // a triangle over the whole image; a square for each tile
        let (whole, squares) = ((3, 1), (6, t.tiles.0 * t.tiles.1));
        let points = [&t.color, &t.place, half];
        run("bokeh points", &[&t.color, &t.place], &self.points, &[half, far, near], whole);
        run("bokeh far discs", &[&t.sum], &self.discs_far, &points, squares);
        run("bokeh far", &[&t.far], &self.far, &[far, &t.sum, half], whole);
        run("bokeh near discs", &[&t.sum], &self.discs_near, &points, squares);
        run("bokeh near", &[&t.near], &self.near, &[near, &t.sum, half], whole);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dof::{Dof, PostInputs};

    /// The view's rows and columns.
    const SIDE: u32 = 256;
    /// Its middle, and the circle of what is far behind the focus.
    const MIDDLE: f32 = 128.0;
    const FAR: f32 = 32.0;

    /// A square of a scene, in the view's pixels.
    #[derive(Clone, Copy)]
    struct Square {
        x: f32,
        y: f32,
        size: f32,
        light: f32,
        /// How blue it is, for its light of 1.
        blue: f32,
        /// Positive in front of the focus.
        circle: f32,
        /// The scene says it is a light.
        lamp: bool,
        /// It is an emissive face, whose own light is this bright (to 1).
        own: Option<f32>,
        /// It is of blended glass, which leaves the depth of what is behind it:
        /// its own circle.
        glass: Option<f32>,
        /// How much of what is behind it a light covers.
        cover: f32,
        /// A faint light of glass before it, by its circle.
        veil: Option<f32>,
    }

    fn lamp(x: f32, y: f32, size: f32) -> Square {
        Square {
            x,
            y,
            size,
            light: 1.0,
            blue: 1.0,
            circle: -FAR,
            lamp: true,
            own: None,
            glass: None,
            cover: 1.0,
            veil: None,
        }
    }

    /// Squares over a wall far behind the focus.
    struct Scene<'a> {
        wall: f32,
        squares: &'a [Square],
        /// The image's pixels for each of the view's.
        scale: u32,
        /// The part of the image drawn: its corner, its sides (its pixels).
        part: (u32, u32),
        /// How blue the wall is, for its light of 1.
        blue: f32,
    }

    struct Image {
        light: Vec<f32>,
        blue: Vec<f32>,
        side: u32,
        scale: f32,
    }

    impl Image {
        /// The light around a place of the view (its pixels), over 3 of them.
        fn at(&self, x: f32, y: f32) -> f32 {
            self.mean(&self.light, x, y)
        }

        fn mean(&self, of: &[f32], x: f32, y: f32) -> f32 {
            let around = |v: f32| ((v - 1.5) * self.scale) as u32..((v + 1.5) * self.scale) as u32;
            let mut sum = (0.0, 0.0);
            for y in around(y) {
                for x in around(x) {
                    sum.0 += of[(y * self.side + x) as usize];
                    sum.1 += 1.0;
                }
            }
            sum.0 / sum.1
        }

        /// At `r` pixels from the view's middle, `degrees` clockwise from its top.
        fn around(&self, degrees: f32, r: f32) -> f32 {
            let (sin, cos) = degrees.to_radians().sin_cos();
            self.at(MIDDLE + sin * r, MIDDLE - cos * r)
        }
    }

    const PLAIN: DepthOfField = DepthOfField {
        coc_scale: 0.0,
        focus: 8.0,
        focus_far: 8.0,
        max_coc: 0.0,
        pixel: 1.0,
        samples: 61,
        debug: false,
        peaking: None,
        highlights: 0.0,
        blades: 0,
        rim: 0.0,
    };

    fn whole(wall: f32, squares: &[Square]) -> Scene<'_> {
        Scene {
            wall,
            squares,
            scale: 1,
            part: (0, SIDE),
            blue: 1.0,
        }
    }

    /// `scene` through `lens` (its opening and its discs: the rest is the
    /// scene's).
    fn drawn(gpu: &(wgpu::Device, wgpu::Queue), scene: &Scene, lens: &DepthOfField) -> Image {
        const HDR: wgpu::TextureFormat = FORMAT;
        let (device, queue) = gpu;
        let scale = scene.scale as f32;
        let (from, side) = scene.part;
        let (near, focus) = (0.1, lens.focus);
        // (no circle behind the focus is as large as this one, infinity's)
        let infinity = 2.0 * FAR;
        let square_at = |x: u32, y: u32| {
            let (x, y) = ((x + from) as f32 / scale, (y + from) as f32 / scale);
            let within = |s: &&Square| x >= s.x && x < s.x + s.size && y >= s.y && y < s.y + s.size;
            scene.squares.iter().rev().find(within)
        };
        let mut pixels = Vec::with_capacity((side * side * 4) as usize);
        for i in 0..side * side {
            let (light, blue) = square_at(i % side, i / side).map_or((scene.wall, scene.blue), |s| (s.light, s.blue));
            pixels.extend([light, light, light * blue, 0.0]);
        }
        let read = wgpu::TextureUsages::TEXTURE_BINDING;
        let (lights, lights_view) = crate::renderer::make_view(
            device,
            "test lights",
            side,
            side,
            wgpu::TextureFormat::Rgba32Float,
            1,
            read | wgpu::TextureUsages::COPY_DST,
        );
        // (as fs_lens_light writes it)
        let lit: Vec<[f32; 4]> = (0..side * side)
            .map(|i| {
                let Some(s) = square_at(i % side, i / side).filter(|s| s.lamp || s.own.is_some()) else {
                    return [0.0; 4];
                };
                let (sure, own) = s.own.map_or((s.cover, 0.0), |own| (0.0, own));
                let near = |circle: f32| (1.0 + circle / infinity) / focus;
                let its = near(s.glass.unwrap_or(s.circle));
                let (solid, faint) = if s.cover >= 0.5 { (its, 0.0) } else { (0.0, its) };
                [sure, own, solid, s.veil.map_or(faint, |veil| near(veil).max(faint))]
            })
            .collect();
        queue.write_texture(
            lights.as_image_copy(),
            bytemuck::cast_slice(&lit),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 16),
                rows_per_image: None,
            },
            lights.size(),
        );
        let (input, input_view) = crate::renderer::make_view(
            device,
            "test night",
            side,
            side,
            wgpu::TextureFormat::Rgba32Float,
            1,
            read | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            input.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 16),
                rows_per_image: None,
            },
            input.size(),
        );
        // (32-bit floats are not filtered everywhere: a half-float copy)
        let copy = crate::renderer::make_view(
            device,
            "test scene",
            side,
            side,
            HDR,
            1,
            read | wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .1;
        let depth = crate::renderer::make_view(
            device,
            "test depth",
            side,
            side,
            wgpu::TextureFormat::Depth32Float,
            1,
            read | wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .1;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@vertex
fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment
fn copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(image, vec2<i32>(at.xy), 0);
}
@group(0) @binding(1) var<storage, read_write> light: array<vec2<f32>>;
@compute @workgroup_size(8, 8)
fn read(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(image);
    if (all(id.xy < size)) {
        light[id.y * size.x + id.x] = textureLoad(image, id.xy, 0).rb;
    }
}"#
                .into(),
            ),
        });
        let target = [Some(HDR.into())];
        let pipe = |fragment: bool| {
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("whole"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: (!fragment).then(|| wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: fragment.then(|| wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("copy"),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (copied, plane) = (pipe(true), pipe(false));
        let depth_of = |circle: f32| near / focus * (1.0 + circle / infinity);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &copy,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &copied.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input_view),
                }],
            });
            pass.set_pipeline(&copied);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(depth_of(-FAR)),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&plane);
            for s in scene.squares {
                let clip = |v: f32| ((v * scale).round() as i64 - i64::from(from)).clamp(0, i64::from(side)) as u32;
                let (x, y, right, bottom) = (clip(s.x), clip(s.y), clip(s.x + s.size), clip(s.y + s.size));
                if right > x && bottom > y {
                    let d = depth_of(s.circle);
                    pass.set_viewport(0.0, 0.0, side as f32, side as f32, d, d);
                    pass.set_scissor_rect(x, y, right - x, bottom - y);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        // (the post pass's group, which these tests do not draw)
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, texture),
                entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(3, texture),
            ],
        });
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let post = buffer(256, wgpu::BufferUsages::UNIFORM);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut dof = Dof::new(device, HDR);
        let (_, out) = dof.encode(
            device,
            queue,
            &mut encoder,
            &copy,
            &depth,
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, near),
            (side, side),
            &DepthOfField {
                coc_scale: infinity * scale,
                max_coc: FAR * scale,
                pixel: scale,
                ..*lens
            },
            HDR,
            &PostInputs {
                layout: &layout,
                sampler: &sampler,
                buffer: &post,
                glow: &copy,
            },
            false,
            Some(&lights_view),
        );
        let reader = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("read"),
            compilation_options: Default::default(),
            cache: None,
        });
        let light = buffer(
            u64::from(side * side) * 8,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &reader.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(out),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: light.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&reader);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(side.div_ceil(8), side.div_ceil(8), 1);
        }
        queue.submit([encoder.finish()]);
        let read: Vec<[f32; 2]> = crate::test_gpu::read(device, queue, &light);
        assert!(read.iter().flatten().all(|v| v.is_finite()), "not a number");
        let (light, blue) = read.into_iter().map(|[r, b]| (r, b)).unzip();
        Image { light, blue, side, scale }
    }

    fn discs(blades: u32, rim: f32) -> DepthOfField {
        DepthOfField {
            highlights: 1.0,
            blades,
            rim,
            ..PLAIN
        }
    }

    /// A lamp of a few pixels, the middle of the view.
    fn small_lamp() -> [Square; 1] {
        [lamp(MIDDLE - 2.0, MIDDLE - 2.0, 4.0)]
    }

    /// Through the plain lens a small lamp is lost in its disc; with the
    /// highlights, it is an even disc of its colour with a clean edge, in the
    /// view and in a photo of 2 and 3 times its rows.
    #[test]
    fn a_small_lamp_is_an_even_disc() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let lamps = small_lamp();
        let plain = drawn(&gpu, &whole(0.02, &lamps), &PLAIN);
        let mut wrong = Vec::new();
        for scale in [1, 2, 3] {
            let scene = Scene {
                scale,
                part: (0, SIDE * scale),
                ..whole(0.02, &lamps)
            };
            let image = drawn(&gpu, &scene, &discs(0, 0.0));
            for degrees in (0..360).step_by(30) {
                for r in [0.0, 8.0, 16.0, 24.0, 28.0] {
                    let light = image.around(degrees as f32, r);
                    if !(0.85..=1.01).contains(&light) {
                        wrong.push(format!("photo x{scale}, {r} pixels at {degrees}: {light:.3}"));
                    }
                }
                let past = image.around(degrees as f32, 39.0);
                if past > 0.03 {
                    wrong.push(format!("photo x{scale}, past its edge at {degrees}: {past:.3}"));
                }
            }
        }
        assert!(plain.around(0.0, 16.0) < 0.1, "the plain lens: {}", plain.around(0.0, 16.0));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The more the highlights, the brighter the disc, never past its lamp.
    #[test]
    fn the_highlights_grade_the_disc() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let lamps = small_lamp();
        let at = |highlights: f32| {
            let lens = DepthOfField { highlights, ..PLAIN };
            drawn(&gpu, &whole(0.02, &lamps), &lens).around(90.0, 20.0)
        };
        let steps = [0.0, 0.25, 0.5, 0.75, 1.0].map(at);
        assert!(steps.windows(2).all(|s| s[1] > s[0] + 0.005), "{steps:?}");
        assert!(steps[4] <= 1.01, "{steps:?}");
    }

    /// A lamp is known by the scene, not by how bright it is: over a floor as
    /// pale as itself it has its disc, and the pale edge of a panel in the dark
    /// has none.
    #[test]
    fn a_light_is_what_the_scene_says_it_is() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let over_pale = drawn(&gpu, &whole(0.8, &small_lamp()), &discs(0, 0.0));
        let (disc, floor) = (over_pale.around(45.0, 16.0), over_pale.around(45.0, 60.0));
        assert!(disc > 1.3 * floor, "a disc of {disc} over a floor of {floor}");
        let panel: Vec<Square> = (0..12)
            .map(|i| Square {
                light: 0.9,
                lamp: false,
                ..lamp(80.0 + i as f32 * 8.0, 124.0, 8.0)
            })
            .collect();
        let dark = whole(0.05, &panel);
        let (plain, with) = (drawn(&gpu, &dark, &PLAIN), drawn(&gpu, &dark, &discs(0, 0.0)));
        let most = plain.light.iter().zip(&with.light).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(most < 0.01, "{most} apart");
    }

    /// The disc of a small lamp has its colour, over a sky as bright: not that of
    /// the sky right beside it, which is looked at for the lamps too thin to be
    /// where the mask has them.
    #[test]
    fn a_small_lamp_over_a_bright_sky_keeps_its_colour() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        for size in [2.0, 3.0, 5.0] {
            for off in [0.0, 1.0] {
                let from = MIDDLE - (size * 0.5_f32).floor() + off;
                let amber = [Square {
                    light: 1.3,
                    blue: 0.2,
                    ..lamp(from, from, size)
                }];
                let scene = Scene {
                    blue: 1.6,
                    ..whole(0.6, &amber)
                };
                let image = drawn(&gpu, &scene, &discs(0, 0.0));
                let at = MIDDLE + 14.0;
                let (red, blue) = (image.at(at, at), image.mean(&image.blue, at, at));
                assert!(red > 1.0 && blue < 0.4 * red, "{size} px, {off}: red {red}, blue {blue}");
            }
        }
    }

    /// Faint glass has its disc, over a wall almost as bright, beside a lamp of
    /// another colour too: that it is hardly there does not make it a part of
    /// what is behind it.
    #[test]
    fn a_lamp_of_faint_glass_keeps_its_disc_beside_another() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let beside = Square {
            light: 0.3,
            blue: 4.0,
            ..lamp(MIDDLE - 8.0, MIDDLE, 4.0)
        };
        let glass = Square {
            light: 0.84,
            blue: 0.5,
            glass: Some(-FAR),
            cover: 0.2,
            ..lamp(MIDDLE, MIDDLE, 4.0)
        };
        // How much less blue its disc makes the wall, at its far side, out of
        // the other's.
        let disc = |others: &[Square]| {
            let blue = |lamp: bool| {
                let squares = [others, &[Square { lamp, ..glass }]].concat();
                let image = drawn(&gpu, &whole(0.8, &squares), &discs(0, 0.0));
                image.mean(&image.blue, MIDDLE + FAR - 1.0, MIDDLE + 2.0)
            };
            blue(false) - blue(true)
        };
        let (alone, both) = (disc(&[]), disc(&[beside]));
        // (less of one there: lamps side by side share the light)
        assert!(alone > 0.05 && both > 0.01, "{alone} alone, {both} beside another");
    }

    /// The bright side of a panel, a pixel wide and half of it lost between the
    /// pixels of the mask, is one even strip: what is beside it there has its
    /// colour, and is its light.
    #[test]
    fn a_thin_lamp_its_mask_has_in_part_is_an_even_strip() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let strip = |known: &dyn Fn(i32) -> bool| {
            let pixels: Vec<Square> = (-60..60)
                .map(|i| Square {
                    light: 0.9,
                    lamp: known(i),
                    ..lamp(MIDDLE, MIDDLE + i as f32, 1.0)
                })
                .collect();
            let lens = DepthOfField { highlights: 0.6, ..PLAIN };
            let image = drawn(&gpu, &whole(0.7, &pixels), &lens);
            (-30..30).map(|i| image.at(MIDDLE + 10.0, MIDDLE + i as f32)).collect::<Vec<_>>()
        };
        let all = strip(&|_| true);
        // (runs of the mask's pixels missed, as those of an upscaled image are)
        let part = strip(&|i| i.rem_euclid(3) == 0);
        for (i, (a, b)) in all.iter().zip(&part).enumerate() {
            assert!((a - b).abs() < 0.05 * a, "{i}: {b} for {a}");
        }
    }

    /// An emissive face is a light by its own light: the part of a screen that
    /// shines is one, its edge that the sun lights is not.
    #[test]
    fn an_emissive_face_is_a_light_by_its_own_light() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let around = |own: f32| {
            let face = [Square {
                own: Some(own),
                lamp: false,
                ..lamp(MIDDLE - 2.0, MIDDLE - 2.0, 4.0)
            }];
            drawn(&gpu, &whole(0.05, &face), &discs(0, 0.0)).around(45.0, 16.0)
        };
        assert!(around(0.9) > 0.8, "{}", around(0.9));
        assert!(around(0.2) < 0.1, "{}", around(0.2));
    }

    /// The sun on water or metal has a disc of its own: no face is a light
    /// there, but it is many times brighter than white.
    #[test]
    fn a_glint_has_a_disc_too() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let glint = |light: f32| {
            let spot = [Square {
                light,
                lamp: false,
                ..lamp(MIDDLE - 2.0, MIDDLE - 2.0, 4.0)
            }];
            drawn(&gpu, &whole(0.2, &spot), &discs(0, 0.0)).around(45.0, 16.0)
        };
        assert!(glint(30.0) > 2.0, "{}", glint(30.0));
        assert!(glint(1.0) < 0.25, "a white spot: {}", glint(1.0));
    }

    /// A room or a sky dome that is full bright all over is no lamp.
    #[test]
    fn a_full_bright_room_gives_no_disc() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let room = [
            lamp(0.0, 0.0, SIDE as f32),
            Square {
                light: 0.5,
                ..lamp(90.0, 90.0, 40.0)
            },
        ];
        let (plain, with) = (
            drawn(&gpu, &whole(0.0, &room), &PLAIN),
            drawn(&gpu, &whole(0.0, &room), &discs(0, 0.0)),
        );
        let most = plain.light.iter().zip(&with.light).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(most < 0.01, "{most} apart");
    }

    /// A white wall or a bright sky stands out of nothing: no disc, whatever
    /// its light, and the image is that of the plain lens.
    #[test]
    fn an_even_bright_background_gives_no_disc() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        for wall in [0.5, 1.0, 20.0] {
            let shade = Square {
                light: wall * 0.75,
                lamp: false,
                ..lamp(100.0, 60.0, 90.0)
            };
            let scene = whole(wall, std::slice::from_ref(&shade));
            let (plain, with) = (drawn(&gpu, &scene, &PLAIN), drawn(&gpu, &scene, &discs(0, 0.0)));
            let most = plain.light.iter().zip(&with.light).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(most < 0.01 * wall, "a wall of {wall}: {most} apart");
        }
    }

    /// The opening's sides show in the discs and in the blur itself, the same
    /// way up.
    #[test]
    fn the_opening_gives_its_shape() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        // (light enough for the blur alone to show)
        let strong = [Square {
            light: 400.0,
            ..lamp(MIDDLE - 5.0, MIDDLE - 5.0, 10.0)
        }];
        let small = small_lamp();
        for blades in [5, 6, 7, 8, 9] {
            let side = 360.0 / blades as f32;
            let inner = 32.0 * (side * 0.5).to_radians().cos();
            let disc = drawn(&gpu, &whole(0.0, &small), &discs(blades, 0.0));
            for corner in 0..blades {
                let corner = corner as f32 * side;
                assert!(disc.around(corner, 27.0) > 0.5, "{blades} sides: no corner at {corner}");
                let out = disc.around(corner + side * 0.5, inner + 6.0);
                assert!(out < 0.05, "{blades} sides: {out} past a side");
            }
        }
        // a pentagon: a corner at the top, a side at the bottom
        let blur = drawn(&gpu, &whole(0.0, &strong), &DepthOfField { blades: 5, ..PLAIN });
        let sum = |degrees: f32| (-8..=8).map(|i| blur.around(degrees + i as f32, 31.0)).sum::<f32>();
        assert!(sum(0.0) > 1.5 * sum(180.0), "{} at the top, {} at the bottom", sum(0.0), sum(180.0));
        // and the blur itself is even inside it, toward its corners as toward its
        // sides
        // (a narrow lamp and many samples, or it is smeared over both)
        let narrow = [Square {
            light: 2000.0,
            ..lamp(MIDDLE - 3.0, MIDDLE - 3.0, 6.0)
        }];
        let lens = DepthOfField {
            blades: 5,
            samples: 128,
            ..PLAIN
        };
        let blur = drawn(&gpu, &whole(0.0, &narrow), &lens);
        let toward = |from: f32| -> f32 {
            let rays = (0..5).flat_map(|side| (-8..=8).map(move |i| from + side as f32 * 72.0 + i as f32));
            rays.map(|degrees| blur.around(degrees, 17.0)).sum()
        };
        let share = toward(0.0) / toward(36.0);
        assert!(
            (share - 1.0).abs() < 0.1,
            "{share} as bright toward the corners as toward the sides"
        );
    }

    /// A bright rim is a ring brighter than the middle; a soft one fades out.
    #[test]
    fn the_rim_goes_from_soft_to_bright() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let lamps = small_lamp();
        let image = |rim: f32| drawn(&gpu, &whole(0.02, &lamps), &discs(0, rim));
        let ring = image(1.0);
        assert!(ring.around(45.0, 29.0) > 1.5 * ring.around(45.0, 10.0));
        let soft = image(-1.0);
        let steps = [4.0, 22.0, 27.0, 30.0].map(|r| soft.around(45.0, r));
        assert!(steps.windows(2).all(|s| s[1] < s[0] - 0.05), "{steps:?}");
        assert!(steps[3] < 0.4, "{steps:?}");
    }

    /// A subject in focus hides the lamps behind it, up to its outline; a lamp
    /// in front of the focus is laid over it.
    #[test]
    fn a_sharp_subject_hides_the_lamps_behind_it_only() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let subject = Square {
            x: MIDDLE + 10.0,
            y: 40.0,
            size: 100.0,
            light: 0.3,
            blue: 1.0,
            circle: 0.0,
            lamp: false,
            own: None,
            glass: None,
            cover: 1.0,
            veil: None,
        };
        let behind = [lamp(MIDDLE - 2.0, 88.0, 4.0), subject];
        let (plain, with) = (
            drawn(&gpu, &whole(0.02, &behind), &PLAIN),
            drawn(&gpu, &whole(0.02, &behind), &discs(0, 0.0)),
        );
        // (its first pixels hold what the upsampling mixes in)
        for x in [MIDDLE + 13.0, MIDDLE + 20.0, MIDDLE + 30.0] {
            let (a, b) = (plain.at(x, 90.0), with.at(x, 90.0));
            assert!((a - b).abs() < 0.01, "{a} then {b} at {x}");
        }
        assert!(
            with.at(MIDDLE + 6.0, 90.0) > 0.8,
            "no dark line along it: {}",
            with.at(MIDDLE + 6.0, 90.0)
        );
        let before = Square {
            circle: FAR,
            ..lamp(MIDDLE + 40.0, 88.0, 4.0)
        };
        let with = drawn(&gpu, &whole(0.02, &[subject, before]), &discs(0, 0.0));
        assert!(with.at(MIDDLE + 60.0, 90.0) > 0.8);
        assert!((with.at(MIDDLE + 90.0, 90.0) - 0.3).abs() < 0.02);
    }

    /// A lamp of several tiles is one disc: its light falls evenly across its
    /// edge, as wide as the lamp, with no step where the disc of a tile ends.
    #[test]
    fn a_lamp_of_several_tiles_has_one_edge() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let lamps = [lamp(MIDDLE - 10.0, MIDDLE - 10.0, 20.0)];
        for (scale, blades) in [(1, 0), (4, 0), (4, 6)] {
            let scene = Scene {
                scale,
                part: (0, SIDE * scale),
                ..whole(0.0, &lamps)
            };
            let lens = DepthOfField {
                highlights: 0.4,
                ..discs(blades, 0.0)
            };
            let image = drawn(&gpu, &scene, &lens);
            let edge: Vec<f32> = (0..60).map(|i| image.around(90.0, 14.0 + i as f32 * 0.5)).collect();
            let step = edge.windows(2).map(|w| w[0] - w[1]).fold(0.0, f32::max);
            assert!(step < 0.09, "photo x{scale}, {blades} sides: a step of {step} in {edge:?}");
            assert!(
                edge.windows(2).all(|w| w[1] < w[0] + 0.02),
                "photo x{scale}, {blades} sides: {edge:?}"
            );
        }
    }

    /// A lamp of blended glass writes no depth: the image has that of what is
    /// behind it. Its disc is that of its own distance: before a wall in focus, one
    /// over it; and a jewel in focus is none, however far what is behind it is.
    #[test]
    fn a_lamp_of_glass_has_the_circle_of_its_own_distance() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let wall = Square {
            size: SIDE as f32,
            light: 0.1,
            circle: 0.0,
            lamp: false,
            ..lamp(0.0, 0.0, 0.0)
        };
        let before = Square {
            circle: 0.0,
            glass: Some(FAR * 0.75),
            ..small_lamp()[0]
        };
        let image = drawn(&gpu, &whole(0.1, &[wall, before]), &discs(0, 0.0));
        assert!(image.around(45.0, 16.0) > 0.8, "{}", image.around(45.0, 16.0));
        assert!((image.around(45.0, 34.0) - 0.1).abs() < 0.02, "{}", image.around(45.0, 34.0));
        let jewel = [Square {
            glass: Some(0.0),
            ..small_lamp()[0]
        }];
        let (plain, with) = (
            drawn(&gpu, &whole(0.1, &jewel), &PLAIN),
            drawn(&gpu, &whole(0.1, &jewel), &discs(0, 0.0)),
        );
        let most = plain.light.iter().zip(&with.light).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(most < 0.01, "{most} apart");
        // a faint one before the wall: its own distance too, and less of a disc
        let faint = Square {
            cover: 0.3,
            light: 0.4,
            ..before
        };
        let faint = drawn(&gpu, &whole(0.1, &[wall, faint]), &discs(0, 0.0)).around(45.0, 16.0);
        assert!((0.25..0.41).contains(&faint), "{faint}");
        // and a far lamp behind faint glass in focus keeps its own
        let veiled = [Square {
            veil: Some(0.0),
            ..small_lamp()[0]
        }];
        let veiled = drawn(&gpu, &whole(0.1, &veiled), &discs(0, 0.0)).around(45.0, 16.0);
        assert!(veiled > 0.8, "{veiled}");
    }

    /// A far lamp right beside a blurred foreground is still behind it: it shares
    /// its half pixels with it, and was a disc laid over all the rest.
    #[test]
    fn a_lamp_beside_a_foreground_stays_behind_the_subject() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let dark = |x: f32, circle: f32, size: f32| Square {
            light: 0.1,
            circle,
            lamp: false,
            ..lamp(x, 60.0, size)
        };
        // the foreground up to an odd column, the lamp in it, then the subject
        let squares = [dark(21.0, FAR, 80.0), lamp(101.0, 100.0, 3.0), dark(112.0, 0.0, 100.0)];
        let (plain, with) = (
            drawn(&gpu, &whole(0.1, &squares), &PLAIN),
            drawn(&gpu, &whole(0.1, &squares), &discs(0, 0.0)),
        );
        for x in [116.0, 122.0, 130.0] {
            let (a, b) = (plain.at(x, 101.0), with.at(x, 101.0));
            assert!((a - b).abs() < 0.02, "{a} then {b} at {x}");
        }
    }

    /// The outline of a bright subject in focus is antialiased: a row of pixels
    /// of its light, as far as what is behind it. It is no row of lamps.
    #[test]
    fn a_bright_outline_is_no_row_of_lamps() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        for left in [120.0, 121.0] {
            let edge = |y: i32| Square {
                lamp: false,
                ..lamp(left - 1.0, 60.0 + y as f32, 1.0)
            };
            let mut squares: Vec<Square> = (0..100).map(edge).collect();
            squares.push(Square {
                x: left,
                y: 60.0,
                size: 100.0,
                light: 1.0,
                blue: 1.0,
                circle: 0.0,
                // (worn full bright, it is a light itself)
                lamp: true,
                own: None,
                glass: None,
                cover: 1.0,
                veil: None,
            });
            let scene = whole(0.02, &squares);
            let (plain, with) = (drawn(&gpu, &scene, &PLAIN), drawn(&gpu, &scene, &discs(0, 0.0)));
            for x in [92.0, 100.0, 110.0] {
                let (a, b) = (plain.at(x, 110.0), with.at(x, 110.0));
                assert!((a - b).abs() < 0.02, "{a} then {b} at {x}");
            }
        }
    }

    /// A lamp that moves goes from tile to tile: its disc keeps its light, or
    /// it would flicker as the camera turns.
    #[test]
    fn a_disc_keeps_its_light_from_tile_to_tile() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        for (highlights, size) in [(0.5, 3.0), (0.4, 4.0), (0.7, 4.0), (1.0, 4.0), (0.5, 7.0)] {
            let lens = DepthOfField { highlights, ..PLAIN };
            let lights: Vec<f32> = (0..8)
                .map(|step| {
                    let at = 120.0 + step as f32;
                    let middle = at + size * 0.5;
                    let lamps = [lamp(at, at, size)];
                    drawn(&gpu, &whole(0.02, &lamps), &lens).at(middle, middle - 18.0)
                })
                .collect();
            let (least, most) = lights.iter().fold((f32::MAX, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
            assert!(most - least < 0.06, "highlights {highlights}, {size} pixels: {lights:?}");
        }
    }

    /// A photo drawn in parts, each with what `tile_reach` asks around it, has
    /// the discs of one drawn whole.
    #[test]
    fn a_part_of_a_photo_has_the_discs_of_the_whole() {
        let _gpu = crate::test_gpu::lock();
        let Some(gpu) = crate::test_gpu::device() else {
            return;
        };
        let lamps = [lamp(403.0, 410.0, 5.0), lamp(440.0, 450.0, 3.0), lamp(380.0, 470.0, 9.0)];
        // the lower right corner of the photo, and what it reads around it
        let (kept, side) = (SIDE * 3, SIDE * 4);
        let whole = drawn(
            &gpu,
            &Scene {
                scale: 2,
                part: (0, side),
                ..whole(0.02, &lamps)
            },
            &discs(6, 0.3),
        );
        let from = (kept - crate::dof::tile_reach(FAR * 2.0, 2.0, true).min(kept)) / 64 * 64;
        assert!(from > 0, "a part");
        let part = drawn(
            &gpu,
            &Scene {
                scale: 2,
                part: (from, side - from),
                ..self::whole(0.02, &lamps)
            },
            &discs(6, 0.3),
        );
        let mut most = 0.0f32;
        for y in kept..side {
            for x in kept..side {
                let a = whole.light[(y * side + x) as usize];
                let b = part.light[((y - from) * part.side + x - from) as usize];
                most = most.max((a - b).abs());
            }
        }
        assert!(most < 0.04, "{most} apart");
    }

    /// As many tiles in a photo as in the view, on whole ones of its parts.
    #[test]
    fn the_tiles_grow_with_the_photo() {
        let tiles = [1.0, 1.9, 2.0, 3.0, 4.0, 8.0, 40.0, f32::NAN].map(tile);
        assert_eq!(tiles, [4, 4, 8, 8, 16, 32, 32, 4]);
    }

    #[test]
    fn a_part_of_a_photo_has_around_it_what_its_discs_read() {
        assert!(include_str!("shaders/bokeh.wgsl").contains(&format!("const AROUND: f32 = {AROUND:.1};")));
        // the disc, two tiles, and the two hundred pixels around
        assert_eq!(reach(10.0, 1.0), 10 + 200 + 32);
        assert_eq!(reach(40.0, 4.0), 40 + 800 + 128);
    }

    #[test]
    fn an_opening_covers_its_share_of_its_disk() {
        assert_eq!(iris(0), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(iris(2), iris(0));
        let hexagon = iris(6);
        assert!((hexagon[2] - 0.75f32.sqrt()).abs() < 1e-6);
        assert!((hexagon[3] - 1.5 * 3f32.sqrt() / std::f32::consts::PI).abs() < 1e-6);
        assert!(gain(0.0) == 0.0 && gain(f32::NAN) == 0.0 && gain(5.0) == MOST - 1.0);
    }
}

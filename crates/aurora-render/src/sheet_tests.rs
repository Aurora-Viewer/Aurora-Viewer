//! A see-through face lying exactly on a solid one shows over it whole
//! (object.wgsl `sheet_lead`), drawn at any size, straight and in a mirror.

use super::*;
use crate::blend_tests::shader_function;
use crate::types::flags;
use wgpu::util::DeviceExt;

/// The production `eye_clip` over unit squares, each placed by its record,
/// which also holds the normal of its vertices (in `emissive`, unread here).
fn shader() -> String {
    let (object, common) = (
        crate::object_wgsl().replace("\r\n", "\n"),
        crate::common_wgsl().replace("\r\n", "\n"),
    );
    let start = common.find("struct DrawRecord {").expect("production struct");
    let end = start + common[start..].find("};").expect("struct end") + 2;
    let constants = |names: &[&str]| -> String {
        names
            .iter()
            .map(|name| {
                common
                    .lines()
                    .find(|l| l.starts_with(&format!("const {name}:")))
                    .expect("production constant")
            })
            .fold(String::new(), |all, line| all + line + "\n")
    };
    format!(
        "{record}\n{constants}{from_eye}{cofactor}{sheet_lead}{eye_clip}
struct Frame {{ eye_view_proj: mat4x4<f32>, eye: vec4<f32> }};
struct VsIn {{ pos: vec3<f32>, normal: vec4<f32> }};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> records: array<DrawRecord>;
fn curve_eye(ep: vec4<f32>) -> vec4<f32> {{ return ep; }}
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> @invariant @builtin(position) vec4<f32> {{
    let corner = array<vec2<f32>, 6>(vec2(-0.5, -0.5), vec2(0.5, -0.5), vec2(0.5, 0.5), vec2(-0.5, -0.5), vec2(0.5, 0.5), vec2(-0.5, 0.5));
    let rec = records[i];
    let in = VsIn(vec3<f32>(corner[v], 0.0), vec4<f32>(rec.emissive.xyz, 0.0));
    let model = from_eye(rec.model, frame.eye.xyz);
    return eye_clip(rec, in, model, model * vec4<f32>(in.pos, 1.0));
}}
@fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(1.0); }}
",
        record = &common[start..end],
        constants = constants(&[
            "LAYER_RANK_SHIFT",
            "LAYER_RANK_MAX",
            "LAYER_DEPTH_STEP",
            "SHEET_LEAD",
            "SHEET_EDGE",
            "SHEET_BENT_EDGE",
            "OWN_NORMALS_MARK",
            "FLAG_ALPHA_BLEND",
            "FLAG_SKINNED",
        ]),
        from_eye = shader_function(&object, "from_eye", &[]),
        cofactor = shader_function(&object, "cofactor", &[]),
        sheet_lead = shader_function(&object, "sheet_lead", &[]),
        eye_clip = shader_function(&object, "eye_clip", &[]),
    )
}

/// Draws a solid face then a see-through one, as the scene does.
struct Bench {
    device: wgpu::Device,
    queue: wgpu::Queue,
    solid: wgpu::RenderPipeline,
    sheet: wgpu::RenderPipeline,
}

/// A see-through face: its place, the normal of its vertices, and whether the
/// scene found it to be its surface's (`DrawRecord::OWN_NORMALS`).
#[derive(Clone, Copy)]
struct Sheet {
    model: Mat4,
    normal: Vec3,
    own: bool,
}

/// A flat one, with the normal of its surface.
fn flat(model: Mat4) -> Sheet {
    Sheet {
        model,
        normal: Vec3::Z,
        own: true,
    }
}

/// What the shader reads of the frame: `eye_view_proj`, then `eye`.
type Seen = [[f32; 4]; 5];

fn seen_through(matrix: Mat4, eye: Vec3) -> Seen {
    let m = matrix.to_cols_array_2d();
    [m[0], m[1], m[2], m[3], eye.extend(0.0).to_array()]
}

/// The world seen by `view`.
fn world(view: Mat4) -> Seen {
    let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(60f32.to_radians(), 1.0, 0.1);
    let eye = view.inverse().transform_point3(Vec3::ZERO);
    seen_through(eye_view_proj(proj, view, eye, false), eye)
}

/// Where the see-through face shows: with the solid one, and alone.
struct Shown {
    over: usize,
    alone: usize,
}

impl Bench {
    fn new() -> Option<Self> {
        let (device, queue) = crate::test_gpu::device()?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sheets"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BufferBindingType::Uniform,
                wgpu::BufferBindingType::Storage { read_only: true },
            ]
            .map(|ty| wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            })
            .iter()
            .enumerate()
            .map(|(binding, &ty)| wgpu::BindGroupLayoutEntry {
                binding: binding as u32,
                visibility: wgpu::ShaderStages::VERTEX,
                ty,
                count: None,
            })
            .collect::<Vec<_>>(),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |solid: bool| {
            make_pipeline(
                &device,
                &module,
                &layout,
                PipeDesc {
                    label: "sheets",
                    vs: "vs",
                    fs: Some("fs"),
                    vb: Vb::None,
                    cull: None,
                    blend: None,
                    write_mask: if solid {
                        wgpu::ColorWrites::empty()
                    } else {
                        wgpu::ColorWrites::ALL
                    },
                    depth_write: solid,
                    depth_compare: if solid {
                        wgpu::CompareFunction::Greater
                    } else {
                        wgpu::CompareFunction::GreaterEqual
                    },
                    a2c: false,
                    samples: 1,
                    format: Some(wgpu::TextureFormat::R8Unorm),
                    gbuf: None,
                    albedo: false,
                    range: None,
                    depth_format: Some(DEPTH_FORMAT),
                    depth_bias: Default::default(),
                    constants: &[],
                    polygon_line: false,
                    unclipped_depth: false,
                },
            )
        };
        let (solid, sheet) = (pipeline(true), pipeline(false));
        Some(Self {
            device,
            queue,
            solid,
            sheet,
        })
    }

    /// `solid` places its square; `side` pixels high and wide.
    fn shown(&self, solid: Mat4, sheet: Sheet, frame: Seen, side: u32) -> Shown {
        let count = |with_solid: bool| {
            let record = |of: Sheet, flag: u32| {
                let mut record = DrawRecord {
                    model: of.model.to_cols_array_2d(),
                    emissive: of.normal.extend(0.0).to_array(),
                    flags: [flag, 0, 0, 0],
                    ..Default::default()
                };
                record.set_own_normals(of.own);
                record
            };
            let records = [record(flat(solid), 0), record(sheet, flags::ALPHA_BLEND)];
            let buffer = |contents: &[u8], usage| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents,
                    usage,
                })
            };
            let frame = buffer(bytemuck::cast_slice(&frame), wgpu::BufferUsages::UNIFORM);
            let records = buffer(bytemuck::cast_slice(&records), wgpu::BufferUsages::STORAGE);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.sheet.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: frame.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: records.as_entire_binding(),
                    },
                ],
            });
            let target = |format, usage| {
                make_view(
                    &self.device,
                    "sheets",
                    side,
                    side,
                    format,
                    1,
                    usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                )
            };
            let (image, color) = target(wgpu::TextureFormat::R8Unorm, wgpu::TextureUsages::COPY_SRC);
            let (_, depth) = target(DEPTH_FORMAT, wgpu::TextureUsages::empty());
            let row = side.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let out = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * side),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &group, &[]);
                if with_solid {
                    pass.set_pipeline(&self.solid);
                    pass.draw(0..6, 0..1);
                }
                pass.set_pipeline(&self.sheet);
                pass.draw(0..6, 1..2);
            }
            encoder.copy_texture_to_buffer(
                image.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &out,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                image.size(),
            );
            self.queue.submit([encoder.finish()]);
            let pixels: Vec<u8> = crate::test_gpu::read(&self.device, &self.queue, &out);
            pixels
                .chunks(row as usize)
                .flat_map(|line| &line[..side as usize])
                .filter(|&&p| p != 0)
                .count()
        };
        Shown {
            over: count(true),
            alone: count(false),
        }
    }
}

/// A floor's square, `side` metres, its middle at `at`, turned by `yaw`.
fn laid(at: Vec3, side: f32, yaw: f32) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::new(side, side * 1.2, 1.0), glam::Quat::from_rotation_z(yaw), at)
}

/// The middle of the floors: a region's coordinates, where a number holds
/// some micrometres.
const FLOOR: Vec3 = Vec3::new(104.37, 99.71, 22.637);

fn looking(eye: Vec3, at: Vec3) -> Mat4 {
    glam::camera::rh::view::look_at_mat4(eye, at, Vec3::Z)
}

/// Heights of a small window, a large one, and a photo's part.
const SIDES: [u32; 4] = [340, 681, 1022, 2048];

/// A see-through sheet exactly on a floor, of another object: each one's
/// corners are rounded to the pixels' grid apart, and which was in front was
/// up to that. A moss sheet showed in hard bands in the view's mirror, and
/// not at all in the photo, drawn larger (2026-12-24, grid).
#[test]
fn a_see_through_sheet_shows_whole_over_the_floor_it_lies_on() {
    let _gpu = crate::test_gpu::lock();
    let Some(bench) = Bench::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let floor = laid(FLOOR, 150.0, 0.0);
    // a wall's mirror, behind what is looked at
    let normal = Vec3::new(-0.8, 0.6, 0.0);
    let mirror = |view: Mat4, away: f32| view * reflection_matrix(normal, -normal.dot(FLOOR) + away);
    let mut torn = Vec::new();
    for away in [2.0f32, 6.0, 15.0, 40.0] {
        for yaw in [0.0, 0.2, 1.1] {
            let sheet = laid(FLOOR, 0.5 * away, yaw);
            let view = looking(FLOOR + Vec3::new(-0.8 * away, 0.6 * away, 1.8), FLOOR);
            // seen in a mirror standing twice as far, from in front of it
            let seen = looking(FLOOR + Vec3::new(0.0, 0.0, 1.8) + normal * away, FLOOR - normal * 2.0 * away);
            for (name, view) in [("straight", view), ("mirrored", mirror(seen, away))] {
                for side in SIDES {
                    let shown = bench.shown(floor, flat(sheet), world(view), side);
                    assert!(
                        shown.alone > 10,
                        "{name}, {away} m, {side}: the sheet is out of view ({})",
                        shown.alone
                    );
                    if shown.over != shown.alone {
                        torn.push(format!(
                            "{name}, {away} m, turned {yaw}, {side} high: {} of {}",
                            shown.over, shown.alone
                        ));
                    }
                }
            }
        }
    }
    assert!(torn.is_empty(), "torn sheets:\n{}", torn.join("\n"));
}

/// The lead is too small to bring a see-through face through a solid one it
/// stands behind.
#[test]
fn a_see_through_face_behind_a_solid_one_stays_hidden() {
    let _gpu = crate::test_gpu::lock();
    let Some(bench) = Bench::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let floor = laid(FLOOR, 150.0, 0.0);
    for (away, under) in [(2.0f32, 0.001f32), (6.0, 0.001), (15.0, 0.002), (40.0, 0.005)] {
        let sheet = laid(FLOOR - Vec3::Z * under, 0.3 * away, 0.2);
        for (name, height) in [("low", 1.8), ("above", 4.0 * away)] {
            let view = looking(FLOOR + Vec3::new(-0.8 * away, 0.6 * away, height), FLOOR);
            for side in SIDES {
                let shown = bench.shown(floor, flat(sheet), world(view), side);
                assert_eq!(shown.over, 0, "{name}, {away} m, {under} m under, {side} high");
            }
        }
    }
}

/// A mesh's normals may say nothing of its surface: the leaves of a plant
/// often have theirs all up. Taken for the surface's, a card seen from the
/// front is one seen from its edge, and it would stand out by a hundred
/// times the lead: through a wall 10 cm thick from 67 m on.
#[test]
fn a_face_with_bent_normals_stays_hidden_behind_a_wall() {
    let _gpu = crate::test_gpu::lock();
    let Some(bench) = Bench::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    // upright, facing the eye, which is on its -Y
    let upright = |at: Vec3, side: f32| {
        Mat4::from_scale_rotation_translation(Vec3::splat(side), glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), at)
    };
    for (away, behind) in [(2.0f32, 0.001f32), (10.0, 0.005), (100.0, 0.1)] {
        let wall = upright(FLOOR, away);
        let view = world(looking(FLOOR - Vec3::Y * away, FLOOR));
        for side in SIDES {
            let leaf = |own: bool| {
                let model = upright(FLOOR + Vec3::Y * behind, 0.02 * away);
                // (up in the world: across the card)
                let sheet = Sheet {
                    model,
                    normal: Vec3::Y,
                    own,
                };
                bench.shown(wall, sheet, view, side)
            };
            let bent = leaf(false);
            assert!(bent.alone > 10, "{away} m, {side} high: out of view");
            assert_eq!(bent.over, 0, "{away} m, {behind} m behind, {side} high");
            // (what the mark is for)
            assert!(leaf(true).over > 0, "{away} m, {side} high: no case");
        }
    }
}

/// A HUD is placed on the screen, not before an eye: a see-through face has
/// no lead there, or a button put a millimetre behind a panel to hide it
/// would show. Seen from the front, one lying on the panel needs none.
#[test]
fn a_hud_draws_its_see_through_faces_where_they_lie() {
    let _gpu = crate::test_gpu::lock();
    let Some(bench) = Bench::new() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    // (+X into the screen, +Y left, +Z up)
    let facing = |at: Vec3, side: f32| {
        Mat4::from_scale_rotation_translation(Vec3::splat(side), glam::Quat::from_rotation_arc(Vec3::Z, Vec3::NEG_X), at)
    };
    // a HUD's depth is that of all it holds
    for (nearest, farthest) in [(-1.0f32, 1.0f32), (-20.0, 4.0)] {
        let panel = facing(Vec3::ZERO, 1.0);
        for side in SIDES {
            let view = crate::HudView::new([side, side], 1.0, nearest, farthest);
            let seen = seen_through(view.matrix(), Vec3::ZERO);
            for (y, z) in [(0.0, 0.0), (0.35, 0.3), (-0.3, 0.1)] {
                let button = |behind: f32| bench.shown(panel, flat(facing(Vec3::new(behind, y, z), 0.2)), seen, side);
                let hidden = button(0.001);
                assert!(hidden.alone > 10, "({y}, {z}), {side} high: out of view");
                assert_eq!(hidden.over, 0, "({y}, {z}), {side} high, {nearest} to {farthest} m deep");
                let laid = button(0.0);
                assert_eq!(laid.over, laid.alone, "({y}, {z}), {side} high, on the panel");
            }
        }
    }
}

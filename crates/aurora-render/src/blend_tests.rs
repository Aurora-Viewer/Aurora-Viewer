//! Rasterize both windings through the production blend/depth fragment cuts.
use crate::pipeline_cache::CachedPipelines;
use crate::types::flags;
use wgpu::util::DeviceExt;

#[test]
fn transparent_pbr_sidedness_matches_colour_and_depth_on_gpu() {
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let mut fragments = String::new();
    for name in [
        "blend_class",
        "fs_blend",
        "depth_contact",
        "fs_depth_contact",
        "fs_depth_contact_normal",
        "fs_depth_opaque",
        "water_clip",
    ] {
        let start = object.find(&format!("fn {name}(")).expect("production fragment");
        let end = start + object[start..].find("\n}").expect("fragment end") + 2;
        fragments.push_str(
            &object[start..end]
                .replace("@builtin(front_facing) ", "")
                .replace("@location(0) ", ""),
        );
        fragments.push('\n');
    }
    let source = format!(
        r#"
const FLAG_DOUBLE_SIDED:u32={double_sided}u;
const FLAG_PORTAL_EFFECT:u32={portal}u;
const FLAG_ALPHA_MASK:u32={mask}u;
const PORTAL_SURFACE_SCALE:f32=1.16;
const BLEND_EARLY_DISCARD:bool=true;
const BLEND_SPLIT:u32=0u;
const BLEND_DIFFUSE:bool=false;
const BLEND_CLASS:u32=0u;
const FOLD_AVATAR_NO_WATER:bool=false;
const FOLD_AVATAR_NO_SNOW:bool=false;
const BLEND_WRITES_DEPTH:bool=true;
const DEPTH_CONTACT_ALPHA:f32=0.5;
const TRACE_RECEIVER_PASS:bool=false;
struct DrawRecord {{flags:vec4<u32>,tex:vec4<u32>,base_color:vec4<f32>,params:vec4<f32>}};
fn receiver_coverage(r:DrawRecord,uv:vec2<f32>,a:f32)->f32 {{return a;}}
@group(0) @binding(0) var<storage,read> records:array<DrawRecord>;
struct Frame {{sky_cloud_pd2:vec4<f32>,params:vec4<f32>,camera_pos:vec4<f32>}};
const frame=Frame(vec4<f32>(1.0),vec4<f32>(0.0),vec4<f32>(0.0,0.0,1.0,1.0));
override WATER_CLIP:u32=0u;
// (enhanced water's waves are off here: the flat level, object.wgsl water_clip_level)
fn water_clip_level(world_pos:vec3<f32>)->f32{{return frame.params.y;}}
// (and the camera's side by the still water, each fragment's by the level:
// object.wgsl water_clip_camera_under, water_clip_above)
fn water_clip_camera_under()->bool{{return frame.camera_pos.z<frame.params.y;}}
fn water_clip_above(world_pos:vec3<f32>)->bool{{return world_pos.z>=water_clip_level(world_pos);}}
struct VsOut {{@builtin(position) clip:vec4<f32>,@location(0) @interpolate(flat) record:u32,
    @location(1) world_pos:vec3<f32>,@location(2) uv:vec2<f32>,@location(3) normal:vec3<f32>}};
struct Material {{color:vec4<f32>}};
struct Surface {{alpha:f32,color:vec3<f32>}};
struct DepthMaskOut {{clip:vec4<f32>,record:u32,uv:vec2<f32>,world_pos:vec3<f32>,normal:vec3<f32>,motion_cur:vec4<f32>,motion_prev:vec4<f32>}};
// (no pipeline of this test measures a texel against the surface behind it)
fn texel_lies(r:DrawRecord,uv:vec2<f32>,clip:vec4<f32>,p:vec3<f32>,n:vec3<f32>)->f32 {{return 0.0;}}
fn portal_surface(r:DrawRecord,uv:vec2<f32>,aa:f32)->Surface {{return Surface(1.0,vec3<f32>(1.0));}}
fn apply_fog(c:vec3<f32>,p:vec3<f32>)->vec3<f32> {{return c;}}
fn portal_clip(r:DrawRecord,p:vec3<f32>) {{}}
fn sample_tex(t:u32,uv:vec2<f32>)->vec4<f32> {{return vec4<f32>(1.0);}}
fn eval_material(v:VsOut,front:bool)->Material {{return Material(records[v.record].base_color);}}
fn legacy_may_glare(r:DrawRecord,m:Material,p:vec3<f32>,f:vec2<f32>)->bool {{return false;}}
fn rain_veiled(c:vec3<f32>,w:vec3<f32>,_portal:bool)->vec3<f32> {{return c;}}
fn shade_material(v:VsOut,m:Material)->Material {{return m;}}
fn rez_alpha(r:DrawRecord,v:VsOut)->f32 {{return 1.0;}}
fn depth_normal(n:vec3<f32>,front:bool,cur:vec4<f32>,prev:vec4<f32>,c:f32)->vec4<f32> {{return vec4<f32>(1.0);}}
fn normal_composition(r:DrawRecord)->f32 {{return 0.0;}}
{fragments}
@vertex fn vs(@builtin(vertex_index) vertex:u32,@builtin(instance_index) instance:u32)->VsOut {{
    let positions=array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0),vec2<f32>(3.0,-1.0),vec2<f32>(-1.0,3.0));
    let index=select(vertex,2u-vertex,records[instance].flags.y!=0u);
    let height=select(-1.0,1.0,records[instance].flags.z!=0u);
    return VsOut(vec4<f32>(positions[index],0.5,1.0),instance,vec3<f32>(0.0,0.0,height),vec2<f32>(0.5),vec3<f32>(0.0,0.0,1.0));
}}
@fragment fn colour(v:VsOut,@builtin(front_facing) front:bool)->@location(0) vec4<f32> {{return fs_blend(v,front);}}
@fragment fn contact(v:VsOut,@builtin(front_facing) front:bool)->@location(0) vec4<f32> {{
    fs_depth_contact(v,front); return vec4<f32>(1.0);
}}
@fragment fn normal(v:VsOut,@builtin(front_facing) front:bool)->@location(0) vec4<f32> {{
    let m=DepthMaskOut(v.clip,v.record,v.uv,v.world_pos,vec3<f32>(0.0,0.0,1.0),vec4<f32>(0.0),vec4<f32>(0.0));
    return fs_depth_contact_normal(m,front);
}}
@fragment fn opaque(v:VsOut,@builtin(front_facing) front:bool)->@location(0) vec4<f32> {{
    fs_depth_opaque(v,front); return vec4<f32>(1.0);
}}
"#,
        double_sided = flags::DOUBLE_SIDED,
        portal = flags::PORTAL_EFFECT,
        mask = flags::ALPHA_MASK,
    );
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("sidedness GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production blended sidedness"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let mut records = Vec::<[u32; 16]>::new();
    // Every colour/depth cut, above and below the plane, for unclipped,
    // post-water and pre-water pipelines. This also covers the #1788 overlap.
    for row in 0..24 {
        for (double, back) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut rec = [0; 16];
            rec[0] = flags::PBR | flags::ALPHA_BLEND | if double { flags::DOUBLE_SIDED } else { 0 };
            rec[1] = u32::from(back);
            rec[2] = u32::from((row / 4) % 2 != 0);
            for value in &mut rec[8..12] {
                *value = 1.0_f32.to_bits();
            }
            rec[11] = if row % 4 == 3 { 0.98_f32 } else { 0.6_f32 }.to_bits();
            records.push(rec);
        }
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("front/back single/double materials"),
        contents: bytemuck::cast_slice(&records),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let (texture, view) = crate::renderer::make_view(
        &device,
        "sidedness pixels",
        64,
        384,
        wgpu::TextureFormat::Rgba8Unorm,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sidedness readback"),
        size: crate::readback::readback_size(384 * 256),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    for row in 0..24 {
        let entry = ["colour", "contact", "normal", "opaque"][row % 4];
        let water_clip = (row / 8) as f64;
        let pipelines = [false, true].map(|double_sided| {
            let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: crate::renderer::blend_cull(double_sided),
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[("WATER_CLIP", water_clip)],
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            (pipeline, group)
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if row == 0 {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        for column in 0..4 {
            let (pipeline, group) = &pipelines[usize::from(column >= 2)];
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.set_viewport(column as f32 * 16.0, row as f32 * 16.0, 16.0, 16.0, 0.0, 1.0);
            let record = row as u32 * 4 + column;
            pass.draw(0..3, record..record + 1);
        }
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("sidedness readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("sidedness completion");
    let pixels = readback.get_mapped_range(..).expect("sidedness pixels");
    for row in 0..24 {
        let clip = row / 8;
        let above = (row / 4) % 2 != 0;
        for column in 0..4 {
            let offset = (row * 16 + 8) * 256 + (column * 16 + 8) * 4;
            let visible = column != 1 && (clip == 0 || (clip == 1) == above);
            assert_eq!(pixels[offset] > 0, visible, "pass {row}, front/back case {column}");
        }
    }
}

#[test]
fn world_blend_pick_gpu_uses_legacy_threshold_without_changing_worn_or_mask_rules() {
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let accessors = frame_accessors(&crate::common_wgsl().replace("\r\n", "\n"), &["frame_soft"]);
    let cutoff = object
        .lines()
        .find(|line| line.starts_with("const PICK_ALPHA_CUTOFF:"))
        .expect("production cutoff");
    let mut fragments = String::new();
    for name in ["pick_depth", "pick_clip", "fs_pick", "fs_pick_visible"] {
        let start = object.find(&format!("fn {name}(")).expect("production fragment");
        let end = start + object[start..].find("\n}").expect("fragment end") + 2;
        fragments.push_str(&object[start..end].replace("@location(0) ", ""));
        fragments.push('\n');
    }
    let source = format!(
        r#"
{cutoff}
const FLAG_WORLD_BLEND_PICK:u32={world}u;
const FLAG_ALPHA_MASK:u32={mask}u;
const FLAG_ALPHA_BLEND:u32={blend}u;
const FLAG_PBR:u32={pbr}u;
const FLAG_TERRAIN:u32={terrain}u;
const FLAG_EMISSIVE_MASK:u32={emissive}u;
const FLAG_PICK_IGNORES_ALPHA:u32={ignores_alpha}u;
const FLAG_IGNORE_OBJECT_PICK:u32={ignore_object}u;
struct Frame {{ soft:vec4<f32> }};
var<private> frame:Frame;
{accessors}
override WORLD_LEFT_PICK:bool=false;
struct DrawRecord {{flags:vec4<u32>,tex:vec4<u32>,base_color:vec4<f32>,params:vec4<f32>}};
@group(0) @binding(0) var<storage,read> records:array<DrawRecord>;
struct PickOut {{@builtin(position) clip:vec4<f32>,@location(0) uv:vec2<f32>,
    @location(1) st:vec2<f32>,@location(2) @interpolate(flat) record:u32,@location(3) world_pos:vec3<f32>,@location(4) surface:vec2<f32>}};
fn portal_clip(r:DrawRecord,p:vec3<f32>) {{}}
fn sample_tex(t:u32,uv:vec2<f32>)->vec4<f32> {{return vec4<f32>(1.0,1.0,1.0,f32(t)/255.0);}}
{fragments}
@vertex fn vs(@builtin(vertex_index) v:u32,@builtin(instance_index) r:u32)->PickOut {{
    let p=array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0),vec2<f32>(3.0,-1.0),vec2<f32>(-1.0,3.0))[v];
    return PickOut(vec4<f32>(p,0.5,1.0),vec2<f32>(0.5),vec2<f32>(0.5),r,vec3<f32>(0.0),vec2<f32>(0.5,2.0));
}}
@fragment fn interaction(v:PickOut)->@location(0) vec4<u32> {{frame.soft.w=select(0.0,1.0,WORLD_LEFT_PICK);return fs_pick(v);}}
@fragment fn visible(v:PickOut)->@location(0) vec4<u32> {{frame.soft.w=select(0.0,1.0,WORLD_LEFT_PICK);return fs_pick_visible(v);}}
"#,
        world = flags::WORLD_BLEND_PICK,
        mask = flags::ALPHA_MASK,
        blend = flags::ALPHA_BLEND,
        pbr = flags::PBR,
        terrain = flags::TERRAIN,
        emissive = flags::EMISSIVE_MASK,
        ignores_alpha = flags::PICK_IGNORES_ALPHA,
        ignore_object = flags::IGNORE_OBJECT_PICK,
    );
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("pick GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production pick thresholds"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    // Last column repeats the solid texel with Ignore Object enabled.
    let alphas = [0, 1, 31, 32, 33, 128, 255, 255];
    let mut records = Vec::<[u32; 16]>::new();
    for row in 0..32 {
        for (column, alpha) in alphas.into_iter().enumerate() {
            let kind = row % 4;
            let mut rec = [0; 16];
            rec[0] = if kind == 1 || kind == 3 {
                flags::ALPHA_MASK
            } else {
                flags::ALPHA_BLEND
            };
            rec[3] = if kind < 2 { flags::WORLD_BLEND_PICK } else { 0 };
            if column == 7 {
                rec[3] |= flags::IGNORE_OBJECT_PICK;
            }
            rec[4] = alpha;
            rec[11] = if row % 8 < 4 { 1.0_f32 } else { 0.01_f32 }.to_bits();
            rec[15] = 0.5_f32.to_bits();
            records.push(rec);
        }
    }
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("world/worn/mask pick cases"),
        contents: bytemuck::cast_slice(&records),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let (texture, view) = crate::renderer::make_view(
        &device,
        "pick threshold pixels",
        8,
        32,
        crate::drawn_pick::FORMAT,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pick threshold readback"),
        size: crate::readback::readback_size(32 * 256),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    for mode in 0..4 {
        let visible = mode >= 2;
        let left = mode % 2 != 0;
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("pick threshold pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if visible { "visible" } else { "interaction" }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("WORLD_LEFT_PICK", f64::from(u8::from(left)))],
                    ..Default::default()
                },
                targets: &[Some(crate::drawn_pick::FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if mode == 0 {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        for row in mode * 8..(mode + 1) * 8 {
            for column in 0..8 {
                pass.set_viewport(column as f32, row as f32, 1.0, 1.0, 0.0, 1.0);
                let record = row * 8 + column;
                pass.draw(0..3, record..record + 1);
            }
        }
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(32),
            },
        },
        wgpu::Extent3d {
            width: 8,
            height: 32,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("pick readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
    let bytes = readback.get_mapped_range(..).expect("mapped pick pixels");
    for row in 0..32usize {
        let visible = row / 8 >= 2;
        let left = (row / 8) % 2 != 0;
        let kind = row % 4;
        let tint = if row % 8 < 4 { 1.0 } else { 0.01 };
        for (column, alpha) in alphas.into_iter().enumerate() {
            let blocks = if visible || (left && kind < 2) {
                alpha > 32
            } else if kind == 1 || kind == 3 {
                alpha as f32 / 255.0 * tint >= 0.5
            } else {
                true
            };
            let offset = row * 256 + column * 16;
            let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("record"));
            let expected = if blocks && !(column == 7 && left) {
                (row * 8 + column + 1) as u32
            } else {
                0
            };
            assert_eq!(
                actual, expected,
                "left={left}, visible={visible}, kind={kind}, tint={tint}, alpha={alpha}"
            );
            if expected != 0 {
                // where the surface is, not the depth it was tested at (0.5)
                let depth = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().expect("depth"));
                assert_eq!(f32::from_bits(depth), 0.25);
            }
        }
    }
}

/// The source of the shader function `name`, with the comment-free
/// constants named before it.
pub(crate) fn shader_function(shader: &str, name: &str, constants: &[&str]) -> String {
    let mut source = String::new();
    for constant in constants {
        let line = shader
            .lines()
            .find(|line| line.starts_with(&format!("const {constant}:")) || line.starts_with(&format!("override {constant}:")))
            .unwrap_or_else(|| panic!("production constant {constant}"));
        source.push_str(&line.replacen("override", "const", 1));
        source.push('\n');
    }
    let start = shader
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("production function {name}"));
    let end = start + shader[start..].find("\n}").expect("function end") + 2;
    source.push_str(&shader[start..end]);
    source.push('\n');
    source
}

/// The production accessors `names` of the frame's folded switches
/// (common.wgsl), with the constants they read: off, as in every pipeline
/// that is not folded, so they give the uniform's fields.
pub(crate) fn frame_accessors(common: &str, names: &[&str]) -> String {
    let functions: String = names.iter().map(|name| shader_function(common, name, &[])).collect();
    let mut constants = String::new();
    for line in common.lines().filter(|line| line.starts_with("const FOLD_")) {
        let name = line["const ".len()..].split(':').next().expect("a constant's name");
        if functions.contains(name) {
            constants.push_str(line);
            constants.push('\n');
        }
    }
    assert!(
        constants.contains("const FOLD_FRAME: bool = false;"),
        "the accessors read the uniform"
    );
    constants + &functions
}

/// `rule(v: vec4<f32>) -> f32` of `source` for each of `inputs`, run on
/// the GPU; none without one.
pub(crate) fn evaluate(source: &str, inputs: &[[f32; 4]]) -> Option<Vec<f32>> {
    evaluate_with_texels(source, inputs, None)
}

fn evaluate_with_texels(source: &str, inputs: &[[f32; 4]], texels: Option<&[u8; 32]>) -> Option<Vec<f32>> {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    Some(evaluate_on_adapter(&adapter, source, inputs, texels))
}

/// The caller holds the GPU lock while selecting and using the adapter.
pub(crate) fn evaluate_on_adapter(adapter: &wgpu::Adapter, source: &str, inputs: &[[f32; 4]], texels: Option<&[u8; 32]>) -> Vec<f32> {
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("rule GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production blended rule"),
        source: wgpu::ShaderSource::Wgsl(
            format!(
                "{source}
@group(0) @binding(0) var<storage,read> inputs:array<vec4<f32>>;
@group(0) @binding(1) var<storage,read_write> outputs:array<f32>;
@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id:vec3<u32>) {{
    if (id.x>=arrayLength(&inputs)) {{ return; }}
    outputs[id.x]=rule(inputs[id.x]);
}}"
            )
            .into(),
        ),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("production blended rule"),
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let given = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("rule inputs"),
        contents: bytemuck::cast_slice(inputs),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = (inputs.len() * 4) as u64;
    let [results, readback] = [
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    ]
    .map(|usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rule results"),
            size,
            usage,
            mapped_at_creation: false,
        })
    });
    // (the layers' two images, then the rows of the see-through rigged
    // layers' places, as the indirect light's pass lays them out)
    let rows = crate::rt_shadows::FIBER_ROWS;
    let texture = texels.map(|pixels| {
        let mut pixels = pixels.to_vec();
        pixels.resize(pixels.len() + (2 * 4 * rows) as usize, 0);
        device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("sky at two receiver depths"),
                    size: wgpu::Extent3d {
                        width: 2,
                        height: 4 + rows,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &pixels,
            )
            .create_view(&Default::default())
    });
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: given.as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 1,
            resource: results.as_entire_binding(),
        },
    ];
    if let Some(view) = &texture {
        entries.push(wgpu::BindGroupEntry {
            binding: 2,
            resource: wgpu::BindingResource::TextureView(view),
        });
    }
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rule"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((inputs.len() as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, size);
    queue.submit([encoder.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("rule readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("rule completion");
    let bytes = readback.get_mapped_range(..).expect("rule results");
    bytemuck::pod_collect_to_vec(&bytes)
}

#[test]
fn sky_on_fading_fur_interpolates_only_its_own_receivers_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = String::from(
        "@group(0) @binding(2) var gi_open_tex:texture_2d<f32>;\nvar<private> layer_bounce:vec3<f32>;\nfn screen_uv(p:vec2<f32>)->vec2<f32>{return p;}\n",
    ) + &shader_function(&common, "layer_on_surface", &["SCREEN_LAYER_REACH"])
        + &shader_function(&common, "sky_at_layer", &["FIBER_ROWS"])
        + "fn rule(v:vec4<f32>)->f32 {let sky=sky_at_layer(v.xy,v.z); if (v.w==2.0){return layer_bounce.r;} return select(sky.x,sky.y,v.w>0.0);}";
    // Two foreground samples, one bright background sample and an empty pixel.
    let pixels = [
        64, 128, 51, 102, 204, 128, 230, 242, 64, 128, 153, 204, 0, 128, 255, 255, 48, 0, 0, 255, 208, 0, 0, 255, 64, 0, 0, 255, 255, 0, 0,
        255,
    ];
    let inputs = [
        [0.5, 0.5, 0.25, 0.0],
        [0.5, 0.5, 0.25, 1.0],
        [0.5, 0.5, 0.8, 0.0],
        [0.5, 0.5, 0.8, 1.0],
        [0.5, 0.5, 0.55, 0.0],
        [0.75, 0.75, 0.25, 1.0],
        [0.5, 0.5, 0.25, 2.0],
        [0.5, 0.5, 0.8, 2.0],
        [0.5, 0.5, 0.55, 2.0],
    ];
    let Some(values) = evaluate_with_texels(&source, &inputs, Some(&pixels)) else {
        return;
    };
    for (value, expected) in values.iter().zip([102.0, 153.0, 230.0, 242.0, 255.0, 255.0, 56.0, 208.0, 0.0]) {
        assert!((value * 255.0 - expected).abs() < 0.01, "{values:?}");
    }
}

/// The strands behind the nearest one of their pixel (the cards of a hair,
/// one some centimetres behind the next) take the lamps' shadow that one
/// was traced: without any, they showed as bright patches with a comb's
/// edge in a hair's shade. The sun has its shadow maps there instead.
#[test]
fn strands_behind_the_nearest_keep_the_lamps_shadow_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    // one texel of the guide on the left, lit by a quarter, and none on the
    // right
    let source = String::from(
        "var<private> layer_lamps:vec3<f32>=vec3<f32>(1.0);\nvar<private> layer_lamp_share:f32;\nvar<private> layer_sun:vec4<f32>;
var<private> has_layer_direct:bool;\nvar<private> layer_ao:f32;\nvar<private> fiber_direct:bool=true;\nvar<private> layer_confidence:f32;
var<private> tag:u32;\nvar<private> traced_room_share:f32;
fn frame_misc()->vec4<f32>{return vec4<f32>(0.0);}\nfn screen_uv(p:vec2<f32>)->vec2<f32>{return p/4.0;}\nfn local_traced(p:vec2<f32>)->bool{return true;}
fn recorded(q:vec2<i32>)->vec4<u32>{return select(vec4<u32>(0u),vec4<u32>(bitcast<u32>(1.0),0xffffffffu,pack4x8unorm(vec4<f32>(0.25)),tag),q.x==0);}\n",
    ) + &shader_function(&common, "layer_on_surface", &["SCREEN_LAYER_REACH"])
        + &shader_function(&common, "read_layer_direct", &["STRAND_REACH", "STRAND_LEAST"])
            .replace("textureLoad(layer_direct_tex, q, 0)", "recorded(q)")
            .replace("textureDimensions(layer_direct_tex)", "vec2<u32>(2u,4u)")
        + &shader_function(&common, "local_share", &[])
            .replace("textureDimensions(contact_tex)", "vec2<u32>(4u)")
            .replace("textureLoad(contact_tex, p, 0)", "vec4<f32>(0.0)")
        + "fn rule(v:vec4<f32>)->f32 {tag=u32(v.z); read_layer_direct(vec2<f32>(v.x,1.0),v.y); if (v.w>0.0) {return layer_confidence;} return local_share(vec2<f32>(v.x,1.0)).r;}";
    let inputs = [
        // on it, and 10 cm behind it
        [1.0, 1.0, 1.0, 0.0],
        [1.0, 1.1, 1.0, 0.0],
        // beside it, where the next texel has none
        [2.5, 1.0, 1.0, 0.0],
        // another avatar's, far behind
        [1.0, 1.6, 1.0, 0.0],
        // 10 cm behind, as it was (`AURORA_RT_AB=strands,off`)
        [1.0, 1.1, 3.0, 0.0],
        // what the sun's shadow takes of the guide
        [1.0, 1.0, 1.0, 1.0],
        [1.0, 1.1, 1.0, 1.0],
    ];
    let Some(values) = evaluate(&source, &inputs) else { return };
    for (value, expected) in values.iter().zip([0.25, 0.25, 0.25, 1.0, 1.0, 1.0, 0.0]) {
        assert!((value - expected).abs() < 0.005, "{values:?}");
    }
}

/// What lies behind a strand (a top under a hair) takes the shadow traced
/// on it, not the strand's: the lower half of the guide holds the furthest
/// see-through surface of each pixel. It took the strand's, and the hair's
/// shadow on it was gone wherever the hair was seen before it.
#[test]
fn what_lies_behind_a_strand_takes_its_own_shadow_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    // a strand at 1 m lit by a quarter, before a top at 1.3 m lit by three
    let source = String::from(
        "var<private> layer_lamps:vec3<f32>=vec3<f32>(1.0);\nvar<private> layer_lamp_share:f32;\nvar<private> layer_sun:vec4<f32>;
var<private> has_layer_direct:bool;\nvar<private> layer_ao:f32;\nvar<private> fiber_direct:bool=true;\nvar<private> layer_confidence:f32;
fn frame_misc()->vec4<f32>{return vec4<f32>(0.0);}\nfn screen_uv(p:vec2<f32>)->vec2<f32>{return p/4.0;}
fn recorded(q:vec2<i32>)->vec4<u32>{let top=q.y>1; return vec4<u32>(bitcast<u32>(select(1.0,1.3,top)),pack4x8unorm(vec4<f32>(select(0.2,0.6,top))),pack4x8unorm(vec4<f32>(select(0.25,0.75,top))),1u);}\n",
    ) + &shader_function(&common, "layer_on_surface", &["SCREEN_LAYER_REACH"])
        + &shader_function(&common, "read_layer_direct", &["STRAND_REACH", "STRAND_LEAST"])
            .replace("textureLoad(layer_direct_tex, q, 0)", "recorded(q)")
            .replace("textureDimensions(layer_direct_tex)", "vec2<u32>(2u,4u)")
        + "fn rule(v:vec4<f32>)->f32 {read_layer_direct(vec2<f32>(1.0,v.x),v.y); return select(select(layer_lamps.r,layer_sun.w,v.z>0.5),layer_confidence,v.z>1.5);}";
    let mut inputs = Vec::new();
    // (its upper and its lower end: neither half reads the other's rows)
    for y in [0.0, 1.0, 2.0, 4.0] {
        for (dist, what) in [(1.0, 0.0), (1.0, 1.0), (1.0, 2.0), (1.3, 0.0), (1.3, 1.0), (1.3, 2.0)] {
            inputs.push([y, dist, what, 0.0]);
        }
    }
    // between the two, the nearer one counts the more
    inputs.push([1.0, 1.1, 0.0, 0.0]);
    inputs.push([1.0, 1.2, 0.0, 0.0]);
    let Some(values) = evaluate(&source, &inputs) else { return };
    for row in values[..24].chunks(6) {
        for (value, expected) in row.iter().zip([0.25, 0.2, 1.0, 0.75, 0.6, 1.0]) {
            assert!((value - expected).abs() < 0.005, "{values:?}");
        }
    }
    let (near, far) = (values[24], values[25]);
    assert!(0.3 < near && near < 0.5 && (near + far - 1.0).abs() < 0.01, "{values:?}");
}

/// A worn strand stops a shadow ray where its texture is over the Second
/// Life viewer's cutoff, but for what lies on the surface it would shade.
#[test]
fn a_strand_stops_the_rays_that_meet_its_dense_texels_gpu() {
    let common = include_str!("shaders/rt_common.wgsl").replace("\r\n", "\n");
    let source = String::from(
        "struct Met {t:f32,barycentrics:vec2<f32>}\nstruct Hit {record:u32,primitive:u32}
fn uv_at(record:u32,primitive:u32,b:vec2<f32>)->vec2<f32>{return b;}
fn base_color(record:u32,uv:vec2<f32>,lod:f32)->vec4<f32>{return vec4<f32>(1.0,1.0,1.0,uv.x);}\n",
    ) + &shader_function(&common, "strand_stops", &["ALPHA_BLEND_CUTOFF"]).replace("RayIntersection", "Met")
        + "fn rule(v:vec4<f32>)->f32 {return select(0.0,1.0,strand_stops(Met(v.x,vec2<f32>(v.y,0.0)),Hit(0u,0u),v.z));}";
    // (how far along the ray, its opacity, how far what lies on it is)
    let cases = [
        ([1.0, 0.61, 0.06], 1.0),
        ([1.0, 0.58, 0.06], 0.0),
        // on the surface, whatever its opacity
        ([0.014, 1.0, 0.06], 0.0),
        // a little off it: the densest texels alone
        ([0.0225, 0.85, 0.06], 1.0),
        ([0.0225, 0.75, 0.06], 0.0),
        ([0.031, 0.61, 0.06], 1.0),
        // nothing lies on a surface turned from the light
        ([0.01, 0.61, 0.0], 1.0),
    ];
    let inputs: Vec<[f32; 4]> = cases.iter().map(|([t, a, lying], _)| [*t, *a, *lying, 0.0]).collect();
    let Some(values) = evaluate(&source, &inputs) else { return };
    for ((case, expected), value) in cases.iter().zip(&values) {
        assert_eq!(value, expected, "{case:?}");
    }
}

/// In the shadow maps a rigged mesh (hair, clothes) casts by its texture, as
/// an unrigged one: the nearly clear parts of a hair's cards cast nothing,
/// where they drew their whole shape on the face (AV-2880). The system
/// avatar's own parts alone keep the avatar's rule.
#[test]
fn rigged_meshes_cast_by_their_texture_in_the_shadow_maps_gpu() {
    use crate::types::flags::{OBJECT_MASK_PICK, PBR, SKINNED};
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    // the four faces, with the bits the scene gives each of them
    let faces = [
        ("unrigged", 0, OBJECT_MASK_PICK),
        ("rigged", SKINNED, OBJECT_MASK_PICK),
        ("rigged glTF", SKINNED | PBR, OBJECT_MASK_PICK),
        ("system avatar", SKINNED, 0),
    ];
    let words: Vec<String> = faces.iter().map(|(_, x, w)| format!("vec4<u32>({x}u,0u,0u,{w}u)")).collect();
    let flags: String = ["FLAG_PBR", "FLAG_SKINNED", "FLAG_OBJECT_MASK_PICK"]
        .iter()
        .map(|name| {
            let line = common.lines().find(|line| line.starts_with(&format!("const {name}:")));
            format!("{}\n", line.expect("a flag of common.wgsl"))
        })
        .collect();
    // 0 no shadow, 1 one texel in two, 2 a whole one
    let source = flags
        + &shader_function(&object, "blend_casts", &[])
        + &format!(
            "fn rule(v:vec4<f32>)->f32 {{
    var faces=array<vec4<u32>,4>({});
    let f=faces[u32(v.x)];
    return select(0.0,1.0,blend_casts(f,v.y,v.y*v.z,false))+select(0.0,1.0,blend_casts(f,v.y,v.y*v.z,true));
}}",
            words.join(",")
        );
    // (the texture's opacity, the face's, and what each face casts there)
    let cases = [
        ([0.04, 1.0], [0.0, 0.0, 0.0, 0.0]),
        ([0.1, 1.0], [0.0, 0.0, 1.0, 1.0]),
        ([0.59, 1.0], [0.0, 0.0, 1.0, 1.0]),
        ([0.61, 1.0], [1.0, 1.0, 1.0, 2.0]),
        ([0.87, 1.0], [1.0, 1.0, 1.0, 2.0]),
        ([0.89, 1.0], [2.0, 2.0, 2.0, 2.0]),
        // a dense texture on a face made see-through
        ([1.0, 0.5], [1.0, 1.0, 1.0, 1.0]),
        ([1.0, 0.04], [0.0, 0.0, 0.0, 0.0]),
    ];
    let inputs: Vec<[f32; 4]> = cases
        .iter()
        .flat_map(|([texture, own], _)| (0..faces.len()).map(move |face| [face as f32, *texture, *own, 0.0]))
        .collect();
    let Some(values) = evaluate(&source, &inputs) else { return };
    for ((case, expected), values) in cases.iter().zip(values.chunks(faces.len())) {
        for (((name, ..), expected), value) in faces.iter().zip(expected).zip(values) {
            assert_eq!(value, expected, "{name}, texture and face opacity {case:?}");
        }
    }
}

/// The furthest see-through surface of a pixel sends rays of its own only
/// where it is not the nearest one again.
#[test]
fn the_furthest_layer_is_traced_where_it_is_another_gpu() {
    let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
    // the nearest at 1 m (a strand, but in the last column); the furthest
    // at 1.001 m, 1.3 m, none and 1.001 m
    let source = String::from(
        "const LAYER_REACH:f32=0.03;
fn direct_only_layer(w:f32)->bool {return w>0.5;}
fn surface_at(q:vec2<i32>)->vec4<f32> {
    if (q.y<2) {return vec4<f32>(0.0,0.0,1.0,select(1.0,0.0,q.x==3));}
    var far=array<f32,4>(1.001,1.3,0.0,1.001);
    return vec4<f32>(0.0,0.0,far[q.x],1.0);
}\n",
    ) + &shader_function(&lights, "layer_size", &[]).replace("textureDimensions(layer_surface)", "vec2<u32>(4u,4u)")
        + &shader_function(&lights, "layer_row", &[])
        + &shader_function(&lights, "layer_at", &[])
            .replace("textureLoad(layer_surface, at, 0)", "surface_at(at)")
            .replace(
                "textureLoad(layer_surface, at - vec2<i32>(0, top), 0)",
                "surface_at(at-vec2<i32>(0,top))",
            )
        + "fn rule(v:vec4<f32>)->f32 {return layer_at(vec2<i32>(v.xy)).z;}";
    let inputs: Vec<[f32; 4]> = (0..4).flat_map(|y| (0..4).map(move |x| [x as f32, y as f32, 0.0, 0.0])).collect();
    let Some(values) = evaluate(&source, &inputs) else { return };
    let far = [0.0, 1.3, 0.0, 1.001];
    for (at, value) in values.iter().enumerate() {
        let expected = if at < 8 { 1.0 } else { far[at % 4] };
        assert!((value - expected).abs() < 1e-5, "{values:?}");
    }
}

/// The lamps' rays from the blended layers: those of four by four
/// neighbours fill the lamps' shares evenly between them, so that a lamp
/// picked by few pixels leaves no band where it stops being picked.
#[test]
fn a_blended_layers_lamps_are_picked_evenly_between_neighbours_gpu() {
    let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
    let source = shader_function(&lights, "layer_pick", &[])
        + "fn rule(v:vec4<f32>)->f32 {return layer_pick(vec2<i32>(v.xy),u32(v.z),4u)[u32(v.w)];}";
    for corner in [[0.0, 0.0], [3.0, 6.0], [101.0, 58.0]] {
        let inputs: Vec<[f32; 4]> = (0..64)
            .map(|k| [corner[0] + (k % 4) as f32, corner[1] + (k / 4 % 4) as f32, (k / 16) as f32, 0.0])
            .collect();
        let Some(mut picks) = evaluate(&source, &inputs) else { return };
        for (input, pick) in inputs.iter().zip(&picks) {
            assert_eq!((pick * 4.0) as u32, input[2] as u32, "one ray a quarter: {input:?}");
        }
        picks.sort_by(f32::total_cmp);
        for (k, pick) in picks.iter().enumerate() {
            assert!((pick - (k as f32 + 0.5) / 64.0).abs() < 1e-5, "{k}: {pick}");
        }
    }
    let disc: Vec<[f32; 4]> = (0..128)
        .map(|k| [(k % 4) as f32, (k / 4 % 4) as f32, (k / 16 % 4) as f32, 1.0 + (k / 64) as f32])
        .collect();
    let Some(disc) = evaluate(&source, &disc) else { return };
    assert!(disc.iter().all(|u| (0.0..1.0).contains(u)));
}

/// The blended layers' lamps averaged over their neighbours: the pattern
/// of the picks, which repeats every four pixels, leaves nothing, and the
/// light of another surface or another kind of layer stays its own.
#[test]
fn a_blended_layers_lamps_are_smoothed_on_its_own_surface_gpu() {
    let lights = include_str!("shaders/rt_lights.wgsl").replace("\r\n", "\n");
    let source = String::from(
        "struct P {changes:vec4<f32>}\nvar<private> params:P;\nvar<private> scene:u32;\nconst LAYER_REACH:f32=0.03;
fn direct_only_layer(code:f32)->bool{return abs(code)>1024.0;}
fn lamps_at(q:vec2<i32>)->vec4<f32> {
    let dither=f32((u32(q.x)&3u)*4u+(u32(q.y)&3u))/15.0;
    if (scene==0u) {return vec4<f32>(vec3<f32>(dither),1.0);}
    if (scene==1u||scene==2u) {return vec4<f32>(vec3<f32>(select(0.25,1.0,q.x>10)),1.0);}
    if (scene==4u) {return vec4<f32>(vec3<f32>(select(0.25,1.0,q.y>=32)),1.0);}
    return vec4<f32>(vec3<f32>(0.25),select(1.0,0.0,q.x>10));
}
fn surface_at(q:vec2<i32>)->vec4<f32> {
    let far=q.x>10;
    return vec4<f32>(0.0,0.0,select(2.0,3.0,far&&scene==1u),select(1025.0,1.0,far&&scene==2u));
}\n",
    ) + &shader_function(&lights, "layer_lamps_at", &[])
        .replace("textureLoad(layer_lamps_tex, q, 0)", "lamps_at(q)")
        .replace("textureLoad(layer_surface, q, 0)", "surface_at(q)")
        + "fn rule(v:vec4<f32>)->f32 {scene=u32(v.z); params.changes.w=v.w; let hp=vec2<i32>(v.xy); return layer_lamps_at(hp,select(0,32,hp.y>=32),vec2<i32>(32,32),surface_at(hp)).r;}";
    let mut inputs = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            inputs.push([8.0 + x as f32, 9.0 + y as f32, 0.0, 0.0]);
        }
    }
    // beside a further surface, another kind of layer, and no lamp at all
    for scene in 1..4 {
        inputs.push([10.0, 10.0, scene as f32, 0.0]);
    }
    // (no lamp reaches this one: its neighbours' light, or all of it)
    inputs.push([11.0, 10.0, 3.0, 0.0]);
    inputs.push([20.0, 10.0, 3.0, 0.0]);
    // as it was (`AURORA_RT_AB=strands,off`): its own light alone
    inputs.push([8.0, 9.0, 0.0, 4.0]);
    // each side of where the image's two halves meet
    inputs.push([8.0, 31.0, 4.0, 0.0]);
    inputs.push([8.0, 32.0, 4.0, 0.0]);
    let Some(values) = evaluate(&source, &inputs) else { return };
    for value in &values[..16] {
        assert!((value - 0.5).abs() < 1e-4, "{values:?}");
    }
    for (value, expected) in values[16..].iter().zip([0.25, 0.25, 0.25, 0.25, 1.0, 1.0 / 15.0, 0.25, 1.0]) {
        assert!((value - expected).abs() < 1e-4, "{values:?}");
    }
}

#[test]
fn sparse_fibers_keep_the_solid_lighting_guide_on_the_background_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = shader_function(&common, "blend_screen_share", &["SCREEN_BLEND_ALPHA", "SCREEN_SOLID_ALPHA"])
        + &shader_function(&common, "fiber_guide_coverage", &[])
        + "fn rule(v:vec4<f32>)->f32 {return fiber_guide_coverage(v.x,v.y);}";
    let Some(guide) = evaluate(
        &source,
        &[
            [1.0, 0.21, 0.0, 0.0],
            [1.0, 0.67, 0.0, 0.0],
            [1.0, 0.915, 0.0, 0.0],
            [0.97, 0.95, 0.0, 0.0],
            [0.6, 1.0, 0.0, 0.0],
        ],
    ) else {
        return;
    };
    assert_eq!(guide[..2], [0.0, 0.0]);
    assert!((guide[2] - 0.5).abs() < 1e-4);
    assert_eq!(guide[3..], [0.97, 0.6]);
}

/// The wall's traced mask must fade out on a hole in solid fur. A pane
/// of constant opacity and a layer resting on its receiver keep the mask.
#[test]
fn traced_lighting_of_a_textured_alpha_ramp_on_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = shader_function(&common, "blend_screen_share", &["SCREEN_BLEND_ALPHA", "SCREEN_SOLID_ALPHA"])
        + &shader_function(&common, "room_mask_share", &[])
        + "fn rule(v:vec4<f32>)->f32 { return room_mask_share(v.x,v.y,max(blend_screen_share(v.x),v.z)); }";
    let mut inputs = vec![[0.5, 0.5, 0.0, 0.0], [0.9, 0.9, 0.0, 0.0], [0.5, 0.98, 1.0, 0.0]];
    inputs.extend((0..=1000).map(|i| [i as f32 / 1000.0, 0.98, 0.0, 0.0]));
    let Some(weights) = evaluate(&source, &inputs) else { return };
    assert_eq!(weights[..3], [1.0; 3]);
    let ramp = &weights[3..];
    assert_eq!(ramp[500], 0.0, "half-covered fur in front of a different surface");
    assert_eq!(ramp[950], 1.0, "the depth and mask belong to the fur");
    assert!(ramp.windows(2).all(|w| (0.0..0.03).contains(&(w[1] - w[0]))));
}

#[test]
fn visible_background_keeps_its_receiver_until_fading_fur_covers_it_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = shader_function(&common, "traced_fade_coverage", &["SCREEN_BLEND_ALPHA", "SCREEN_SOLID_ALPHA"])
        + "fn rule(v:vec4<f32>)->f32{return traced_fade_coverage(v.x,v.y,v.z);}";
    let alphas = [0.4, 0.88, 0.95, 0.98, 254.0 / 255.0, 1.0];
    let mut inputs = alphas.map(|alpha: f32| [alpha, 0.975, 0.2, 0.0]).to_vec();
    inputs.extend([[0.97, 0.97, 0.0, 0.0], [0.89, 0.89, 0.2, 0.0]]);
    let Some(weights) = evaluate(&source, &inputs) else { return };
    assert!(weights[..5].iter().all(|&w| f64::from(w) < crate::renderer::SCREEN_BLEND_ALPHA));
    assert_eq!(weights[5..], [1.0, 0.97, 0.89]);
    assert!(weights[..6].windows(2).all(|pair| pair[0] <= pair[1]));
}

/// A layer that fades out over a skin (a tattoo, a blush, a second skin):
/// its texels not yet solid take the occlusion and the contact shadow of
/// the skin they lie on, whole, as the solid ones do. A step there drew a
/// line around the layer.
#[test]
fn a_faint_layer_takes_the_screen_terms_of_the_surface_it_lies_on_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let source = shader_function(&common, "layer_on_surface", &["SCREEN_LAYER_REACH"])
        + "fn rule(v:vec4<f32>)->f32 {return layer_on_surface(v.x,v.y);}";
    // (here, there): the fragment and the surface in its pixel, from the
    // camera (m)
    let near = [0.0, 0.001, 0.004, 0.02, 0.029].map(|gap: f32| [2.5, 2.5 + gap, 0.0, 0.0]);
    // in front of it or just behind (under a solid texel of another layer,
    // some millimetres nearer than the skin)
    let behind = [[2.5, 2.496, 0.0, 0.0]];
    // a pane in front of a room, a strand before a face: none (#556)
    let far = [0.07, 0.2, 5.0].map(|gap: f32| [2.5, 2.5 + gap, 0.0, 0.0]);
    // far from the camera the reach is a hundredth of the distance
    let distant = [[50.0, 50.4, 0.0, 0.0], [50.0, 51.0, 0.0, 0.0]];
    // leaving the surface: no line either
    let leaving: Vec<[f32; 4]> = (0..=130).map(|step| [2.5, 2.5 + step as f32 * 0.0005, 0.0, 0.0]).collect();
    let inputs = [&near[..], &behind, &far, &distant, &leaving].concat();
    let Some(shares) = evaluate(&source, &inputs) else {
        return;
    };
    let (near, rest) = shares.split_at(near.len());
    assert!(near.iter().all(|&share| share == 1.0), "on the surface: {near:?}");
    assert_eq!(rest[0], 1.0, "just behind it");
    assert!(rest[1..4].iter().all(|&share| share == 0.0), "away from it: {:?}", &rest[1..4]);
    assert_eq!(rest[4..6], [1.0, 0.0], "50 m away");
    let leaving = &rest[6..];
    assert_eq!((leaving[0], leaving[130]), (1.0, 0.0));
    for pair in leaving.windows(2) {
        assert!(
            pair[1] <= pair[0] && pair[0] - pair[1] < 0.03,
            "half a millimetre further: {pair:?}"
        );
    }
}

/// The rule in front of the surfaces `scene` puts in the solid depth: WGSL
/// for `wall(ray: vec2<f32>, px: vec2<i32>) -> f32`, how far along the view
/// axis (m) the surface seen in the pixel `px` is, `ray` its direction from
/// the camera for one metre along that axis (x right, y up; 0: the sky). The
/// input is the pixel (xy), and which way the face is turned: 0 up, 1
/// towards the camera, 2 out of a ball 2 m ahead.
fn turned_rule(scene: &str) -> String {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    // a pixel 1.2 mm wide at 2 m, the near plane at 5 cm, the camera looking
    // 30 degrees down
    let seen = "
fn ray_of(px: vec2<i32>) -> vec2<f32> { return (vec2<f32>(px) + 0.5) * vec2<f32>(1.0, -1.0) * 0.0006; }
fn solid_depth_at(px: vec2<i32>) -> f32 {
    let along = wall(ray_of(px), px);
    return select(0.0, 0.05 / max(along, 1e-6), along > 0.0);
}
fn solid_point(px: vec2<i32>, depth: f32) -> vec3<f32> { return vec3<f32>(ray_of(px), 1.0) * 0.05 / max(depth, 1e-7); }
// up, and level along the view, in the camera's axes
const UP = vec3<f32>(0.0, 0.8660254, -0.5);
const LEVEL = vec3<f32>(0.0, 0.5, 0.8660254);
fn at_plane(ray: vec2<f32>, n: vec3<f32>, off: f32) -> f32 { return off / dot(vec3<f32>(ray, 1.0), n); }
";
    let rule = "
fn rule(v: vec4<f32>) -> f32 {
    let px = vec2<i32>(v.xy);
    var n = UP;
    if (v.z == 1.0) { n = -LEVEL; }
    if (v.z == 2.0) { n = solid_point(px, solid_depth_at(px)) - vec3<f32>(0.0, 0.0, 2.0); }
    return turned_share(px, n);
}";
    [
        seen.to_owned(),
        scene.to_owned(),
        shader_function(&common, "solid_step", &["SURFACE_BEND", "SURFACE_BEND_PIXELS"]),
        shader_function(&common, "solid_turn", &[]),
        shader_function(&common, "turned_share", &["SURFACE_TURN_CLEAR", "SURFACE_TURN"]),
        rule.to_owned(),
    ]
    .concat()
}

/// How high over the bed, 1 m under the camera, the pixel row `y` meets the
/// upright plane 1.7 m off (m).
fn over_bed(y: i32) -> f32 {
    let ray = -(y as f32 + 0.5) * 0.0006;
    1.7 / (0.5 * ray + 0.866_025_4) * (0.866_025_4 * ray - 0.5) + 1.0
}

/// A sheet of water 2.6 cm over its bed, a post standing in it: the sheet is
/// near both (`layer_on_surface` is whole for the few centimetres of the
/// post just behind it), and lies on the bed alone. It took the occlusion
/// and the shadows of the post, dark dots that changed with each pixel the
/// camera moved. So for posts from one pixel wide, whose slope across has no
/// second neighbour to be read from.
#[test]
fn a_flat_sheet_does_not_lie_on_the_post_that_stands_in_it_gpu() {
    // the bed 1 m under the camera; the post's front, upright, 1.7 m off
    // along the level and 5 cm tall, over the pixels 0 to `width` across
    for width in [1, 2, 3, 4, 8] {
        let source = turned_rule(&format!(
            "fn wall(ray: vec2<f32>, px: vec2<i32>) -> f32 {{
    let bed = at_plane(ray, UP, -1.0);
    let post = at_plane(ray, LEVEL, 1.7);
    if (px.x >= 0 && px.x < {width} && post < bed && post * dot(vec3<f32>(ray, 1.0), UP) < -0.95) {{ return post; }}
    return bed;
}}"
        ));
        let rows: Vec<i32> = (-200..200).filter(|&y| (0.003..0.047).contains(&over_bed(y))).collect();
        assert!(rows.len() > 10, "{rows:?}");
        let pixels: Vec<(i32, i32)> = rows.iter().flat_map(|&y| (0..width).map(move |x| (x, y))).collect();
        let inputs = |way: f32| -> Vec<[f32; 4]> { pixels.iter().map(|&(x, y)| [x as f32, y as f32, way, 0.0]).collect() };
        let Some(sheet) = evaluate(&source, &inputs(0.0)) else {
            return;
        };
        for (pixel, share) in pixels.iter().zip(&sheet) {
            assert_eq!(*share, 0.0, "a post {width} wide, the sheet at {pixel:?}");
        }
        // the bed beside the post, up to its edge: the sheet lies on it, a
        // face across it does not
        let beside: Vec<[f32; 4]> = rows
            .iter()
            .flat_map(|&y| [-3, -2, -1, width, width + 1].map(|x| [x as f32, y as f32, 0.0, 0.0]))
            .collect();
        let bed = evaluate(&source, &beside).expect("the adapter of the first run");
        assert!(
            bed.iter().all(|&share| share > 0.999),
            "the bed beside a post {width} wide: {bed:?}"
        );
        let across: Vec<[f32; 4]> = beside.iter().map(|&[x, y, _, w]| [x, y, 1.0, w]).collect();
        let upright = evaluate(&source, &across).expect("the adapter of the first run");
        assert!(
            upright.iter().all(|&share| share == 0.0),
            "an upright face on the bed beside a post {width} wide: {upright:?}"
        );
        // a sticker on the post, as near to it, lies on it as before (on a
        // post of up to three pixels the depths tell no slope, and there is
        // next to nothing to see of one)
        if width < 4 {
            continue;
        }
        let sticker = evaluate(&source, &inputs(1.0)).expect("the adapter of the first run");
        for (pixel, share) in pixels.iter().zip(&sticker) {
            assert!(*share > 0.999, "a post {width} wide, a sticker at {pixel:?}: {share}");
        }
    }
}

/// A layer worn on a round thing, and at the bottom of a crease: it lies on
/// it as far as its outline, the layer's smooth normal being the surface's.
/// A pixel of it lit back up there would be a hard edge again.
#[test]
fn a_layer_on_a_round_or_creased_surface_still_lies_on_it_gpu() {
    // a floor that meets an upright wall, seen from the front: up to the
    // last row on both sides
    let corner =
        turned_rule("fn wall(ray: vec2<f32>, px: vec2<i32>) -> f32 { return min(at_plane(ray, UP, -1.0), at_plane(ray, LEVEL, 1.7)); }");
    let inputs: Vec<[f32; 4]> = (-60..200)
        .map(|y| [3.0, y as f32, if over_bed(y) > 0.0 { 1.0 } else { 0.0 }, 0.0])
        .collect();
    let Some(shares) = evaluate(&corner, &inputs) else {
        return;
    };
    assert!(shares.iter().all(|&share| share > 0.999), "along the seam: {shares:?}");
    // a ball 40 cm wide, 2 m off, as far as the last pixel before its outline
    let ball = turned_rule(
        "fn wall(ray: vec2<f32>, px: vec2<i32>) -> f32 {
    let dir = vec3<f32>(ray, 1.0);
    let inside = 4.0 - dot(dir, dir) * (4.0 - 0.04);
    if (inside < 0.0) { return 0.0; }
    return (2.0 - sqrt(inside)) / dot(dir, dir);
}",
    );
    let inputs: Vec<[f32; 4]> = (-167..167).map(|x| [x as f32, 3.0, 2.0, 0.0]).collect();
    let shares = evaluate(&ball, &inputs).expect("the adapter of the first run");
    assert!(shares.iter().all(|&share| share > 0.999), "across the ball: {shares:?}");
    // a floor as far as the edges of the screen, past which there is no depth
    let edge = turned_rule(
        "fn wall(ray: vec2<f32>, px: vec2<i32>) -> f32 {
    if (any(px < vec2<i32>(0)) || any(px >= vec2<i32>(40))) { return 0.0; }
    return at_plane(ray, UP, -1.0);
}",
    );
    let inputs: Vec<[f32; 4]> = (0..40)
        .flat_map(|i| [[i, 0], [i, 39], [0, i], [39, i]].map(|[x, y]| [x as f32, y as f32, 0.0, 0.0]))
        .collect();
    let shares = evaluate(&edge, &inputs).expect("the adapter of the first run");
    assert!(shares.iter().all(|&share| share > 0.999), "along the screen's edges: {shares:?}");
}

/// The same layer in the occlusion's depth: it rises out of the skin it
/// lies on, from the skin's depth at one half to its own where it is opaque
/// to the eye, where it stood as a ledge the occlusion drew a line along.
/// Away from a solid surface a texel is in that depth only once opaque to
/// the eye: the occlusion of what stands behind a pane of glass stays its
/// own.
#[test]
fn a_fading_layer_rises_out_of_the_surface_under_it_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let enters = crate::renderer::SCREEN_BLEND_ALPHA as f32;
    let source = shader_function(&common, "blend_screen_share", &["SCREEN_BLEND_ALPHA", "SCREEN_SOLID_ALPHA"])
        + &shader_function(&object, "risen_depth", &["DEPTH_CONTACT_ALPHA", "OCCLUSION_RISE"])
        + "fn rule(v:vec4<f32>)->f32 {return risen_depth(vec4<f32>(0.0,0.0,v.x,v.y),v.w,v.z);}";
    // the main view's depth: the near plane over the distance; a fragment's
    // position holds it and one over the distance
    let (near, distance) = (0.05_f32, 2.5_f32);
    let alphas: Vec<f32> = (0..=500).map(|step| 0.5 + step as f32 * 0.001).collect();
    // how far behind itself each texel is written (m), over a solid
    // surface `gap` behind it (none: the sky)
    let behind = |gap: Option<f32>| -> Option<Vec<f32>> {
        let solid = gap.map_or(0.0, |gap| near / (distance + gap));
        let inputs: Vec<[f32; 4]> = alphas
            .iter()
            .map(|&alpha| [near / distance, 1.0 / distance, alpha, solid])
            .collect();
        let depths = evaluate(&source, &inputs)?;
        Some(
            depths
                .iter()
                .map(|depth| if *depth > 0.0 { near / depth - distance } else { f32::INFINITY })
                .collect(),
        )
    };
    // a layer 4 mm over a skin: the nearer of the two is kept. From the
    // skin where the layer is half covered to the layer where it is opaque
    // to the eye, by less than a fiftieth of a millimetre per thousandth
    // of alpha (4 mm at once before)
    let Some(layer) = behind(Some(0.004)) else {
        return;
    };
    assert!(layer[0].is_infinite(), "half covered, not written: {}", layer[0]);
    let kept: Vec<f32> = layer.iter().map(|behind| behind.min(0.004)).collect();
    for (alpha, behind) in alphas.iter().zip(&kept) {
        // never nearer than the face: the entry point promises the depth
        // test as much (`@early_depth_test(less_equal)`)
        assert!(*behind > -1e-5, "alpha {alpha}: {behind} m");
        if *alpha >= enters {
            assert!(behind.abs() < 1e-5, "alpha {alpha}, where it is: {behind} m");
        }
    }
    assert!(
        (kept[1] - 0.004).abs() < 1e-5,
        "the skin's depth where the layer starts to rise: {}",
        kept[1]
    );
    for pair in kept.windows(2) {
        assert!(pair[1] <= pair[0] + 1e-5 && pair[0] - pair[1] < 0.00002, "a ledge: {pair:?}");
    }
    // a pane 25 cm or 2 cm in front of a wall, or before the sky: not
    // written until it is opaque to the eye
    for gap in [Some(0.25), Some(0.02), None] {
        let pane = behind(gap).expect("the same GPU");
        for (alpha, behind) in alphas.iter().zip(&pane) {
            if *alpha >= enters {
                assert!(behind.abs() < 1e-5, "{gap:?}, alpha {alpha}, where it is: {behind} m");
            } else {
                assert!(behind.is_infinite(), "{gap:?}, alpha {alpha}: {behind} m");
            }
        }
    }
    // between the two, a face leaving its surface: it rises less and less
    let leaving = behind(Some(0.012)).expect("the same GPU");
    let at = |alpha: f32| alphas.iter().position(|a| (*a - alpha).abs() < 5e-4).expect("a step");
    assert!(
        leaving[at(0.87)] > 0.004 && leaving[at(0.87)] < 0.008,
        "12 mm over it: {}",
        leaving[at(0.87)]
    );
}

/// A blended fragment not yet solid takes the screen-space terms where it
/// lies on a solid surface, measured against the solid depth: in the
/// occlusion's own depth a texel between `SCREEN_BLEND_ALPHA` and
/// `SCREEN_SOLID_ALPHA` would find itself, and a pane of glass would take
/// them whole like a layer on a skin.
#[test]
fn a_blended_fragment_is_measured_against_the_solid_surfaces_only() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let renderer = include_str!("renderer.rs").replace("\r\n", "\n");
    let body = |source: &str, name: &str| {
        let from = source
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("production function {name}"));
        source[from..from + source[from..].find("\n}").expect("function end")].to_owned()
    };
    let on_surface = body(&common, "on_occlusion_surface");
    assert!(on_surface.contains("textureLoad(solid_depth,"), "the depth it is measured against");
    assert!(!common.contains("var occlusion_depth"), "one depth for it");
    let shade = body(&object, "shade_material");
    assert!(
        shade.contains("on = face_on_solid(rec, in, m.geo_n);"),
        "turned as the surface too, by the geometry's normal"
    );
    let face = body(&object, "face_on_solid");
    assert!(face.contains("FLAG_SKINNED"), "a layer worn on a body: by the distance alone");
    assert!(face.contains("return lies_on_solid(in.clip.xy, in.world_pos, n);"));
    let lies = body(&common, "lies_on_solid");
    assert!(lies.contains("let near = on_occlusion_surface(frag, world_pos);"), "near it");
    assert!(lies.contains("return near * turned_share(px, n);"), "and turned as it");
    let depth = body(&common, "solid_depth_at");
    assert!(
        depth.contains("if (any(px < vec2<i32>(0)) || any(px >= size)) {\n        return 0.0;"),
        "no surface past the edges of the screen"
    );
    assert!(shade.contains("max(share, on)"), "the larger of the two shares");
    // the solid depth is copied between the solid texels and the others;
    // the rising ones read it and write the depth alone
    let pass = &renderer[renderer
        .find("label: Some(\"occlusion depth\")")
        .expect("the occlusion's depth pass")..];
    let compact = renderer.split_whitespace().collect::<String>().replace(",)", ")");
    assert!(compact.contains("draw_sided_list(pass,[pipes;2],rg.blend,0,&lists.blend_double_sided,Coverage::All,depth_draws);"));
    assert!(
        compact.contains("draw_sided_list(pass,[pipes;2],rg.blend_under,0,&lists.blend_under_double_sided,Coverage::All,depth_draws);")
    );
    let first_draw = pass.find("draw_receivers(&mut pass, pipeline);").expect("the blended depth draw");
    let setup = &pass[..first_draw];
    assert!(setup.contains("match (self.targets.solid_depth.is_some(), normals.is_some())"));
    // Keep the solid depth at 0.95 when layers will read it. When only
    // GI needs the depth, its single draw can include the 0.88 receivers.
    for branch in [
        "(true, true) => (&self.groups.solid, &self.pipelines.pre_solid_normal)",
        "(true, false) => (&self.groups.solid, &self.pipelines.pre_solid)",
        "(false, true) => (&self.groups.a, &self.pipelines.pre_contact_normal)",
        "(false, false) => (&self.groups.blend, &self.pipelines.pre_contact)",
    ] {
        assert!(setup.contains(branch), "depth pipeline: {branch}");
    }
    let copy = pass.find("solid_tex.as_image_copy()").expect("the solid depth");
    let rising = pass
        .find("label: Some(\"occlusion depth, rising texels\")")
        .expect("the rising texels");
    assert!(first_draw < copy && copy < rising);
    let rising = &pass[rising..];
    let rising = &rising[..rising
        .find("draw_receivers(&mut pass, &self.pipelines.pre_contact);")
        .expect("their pipeline")];
    assert!(rising.contains("color_attachments: &[],"), "no normal written");
    assert!(
        rising.contains("bind_mesh(&mut pass, &self.groups.blend);"),
        "the solid depth bound"
    );
    assert!(body(&object, "fs_depth_occlusion").contains("risen_depth(in.clip, textureLoad(solid_depth,"));
    for (name, limit) in [
        ("prepass solid", "SCREEN_SOLID_ALPHA"),
        ("prepass solid normals", "SCREEN_SOLID_ALPHA"),
        ("prepass contact normals", "SCREEN_BLEND_ALPHA"),
    ] {
        let at = renderer
            .find(&format!("base(\"{name}\""))
            .unwrap_or_else(|| panic!("pipeline {name}"));
        let described = &renderer[renderer[..at].rfind("pipe(PipeDesc {").expect("its description")..at + 120];
        assert!(
            described.contains(&format!("(\"DEPTH_CONTACT_ALPHA\", {limit})")),
            "{name}: {described}"
        );
        assert!(described.contains("fs_depth_contact"), "{name}: {described}");
        assert!(described.contains("(\"TRACE_RECEIVER_PASS\", 1.0)"), "{name}: {described}");
    }
    // (the rising texels: from one half, the default of DEPTH_CONTACT_ALPHA)
    let at = renderer
        .find("base(\"prepass contact\", depth_vs")
        .expect("pipeline prepass contact");
    let described = &renderer[renderer[..at].rfind("pipe(PipeDesc {").expect("its description")..at];
    assert!(described.contains("fs: Some(\"fs_depth_occlusion\"),"), "{described}");
    assert!(!described.contains("DEPTH_CONTACT_ALPHA"), "{described}");
    assert!(described.contains("depth_compare: wgpu::CompareFunction::Greater,"), "{described}");
    // one value each for the renderer and the shaders
    for (name, value) in [
        ("SCREEN_BLEND_ALPHA", crate::renderer::SCREEN_BLEND_ALPHA),
        ("SCREEN_SOLID_ALPHA", crate::renderer::SCREEN_SOLID_ALPHA),
    ] {
        assert!(common.contains(&format!("\nconst {name}: f32 = {value};\n")), "{name}");
    }
}

/// The pipelines of the occlusion's depth leave out, before they are
/// rasterized, the blended faces of which `depth_contact` keeps no texel
/// (`depth_contact_none`): those whose own opacity is under the limit of
/// the pass. Never a face of which it would have kept one, whatever its
/// texture and what the receiver's coverage makes of its alpha: the depth
/// written is the same.
#[test]
fn the_occlusion_depth_leaves_out_only_the_faces_it_keeps_no_texel_of_on_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let renderer = include_str!("renderer.rs").replace("\r\n", "\n");
    let body = |source: &str, name: &str| {
        let from = source
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("production function {name}"));
        source[from..from + source[from..].find("\n}").expect("function end")].to_owned()
    };
    // what `rule` below repeats of depth_contact: the alpha it keeps a texel from
    let contact = body(&object, "depth_contact");
    for line in [
        "if ((rec.flags.x & FLAG_PORTAL_EFFECT) != 0u) {",
        "var alpha = sample_tex(rec.tex.x, uv).a * rec.base_color.a;",
        "if (TRACE_RECEIVER_PASS) { alpha = receiver_coverage(rec, uv, alpha); }",
        "if (alpha < DEPTH_CONTACT_ALPHA) {\n        discard;",
    ] {
        assert!(contact.contains(line), "depth_contact: {line}");
    }
    // The solid split and opaque passes test the same product themselves.
    // Keep this check tied to their thresholds and to the split direction.
    let split = body(&object, "fs_blend");
    assert!(split.contains("let half = sample_tex(rec.tex.x, in.uv).a * rec.base_color.a >= 0.5;"));
    assert!(split.contains("if ((BLEND_SPLIT == 1u) != half) {\n            discard;"));
    assert!(body(&object, "fs_depth_opaque").contains("sample_tex(rec.tex.x, in.uv).a * rec.base_color.a < 0.95"));
    assert!(object.contains("override DEPTH_CONTACT_ALPHA: f32 = 0.5;"));
    assert!(
        object.contains("\noverride DEPTH_FACE_CULL: bool = false;\n"),
        "off unless a pipeline asks"
    );
    let left_out: Vec<&str> = renderer
        .match_indices("(\"DEPTH_FACE_CULL\", 1.0)")
        .map(|(at, _)| {
            let name = at + renderer[at..].find("..base(\"").expect("its description") + 8;
            let described = &renderer[renderer[..at].rfind("pipe(PipeDesc {").expect("its description")..name + 120];
            assert!(
                ["fs_depth_contact\"", "fs_depth_contact_normal\"", "fs_depth_occlusion\""]
                    .iter()
                    .any(|fragment| described.contains(fragment)),
                "{described}"
            );
            &renderer[name..name + renderer[name..].find('"').expect("its label")]
        })
        .collect();
    assert_eq!(
        left_out,
        [
            "prepass contact",
            "prepass solid",
            "prepass contact normals",
            "prepass solid normals"
        ]
    );
    for name in ["fs_depth_contact", "fs_depth_contact_normal", "fs_depth_occlusion"] {
        assert!(
            body(&object, name).contains("depth_contact(in.record, in.uv, in.world_pos)"),
            "{name}"
        );
    }
    for name in ["vs_main", "vs_depth_mask_normal"] {
        assert!(
            body(&object, name).contains("let rec = records[in.instance];\n    if (depth_contact_none(rec)) {"),
            "{name}: before any of its work"
        );
    }
    for name in ["vs_fiber_depth", "vs_fiber_depth_normal", "cs_depth_commands"] {
        assert!(
            body(&object, name).contains("if (depth_contact_none(rec) || depth_fiber_none(rec)) {"),
            "{name}"
        );
    }
    let extent = body(&object, "texture_last_extent");
    assert!(extent.contains("textureNumLevels(tex_pages[texture_page_index(loc)]) - 1u"));
    assert!(extent.contains("textureDimensions(tex_pages[texture_page_index(loc)], last)"));
    // a face of the world, a rigged one (its strands guide the depth) and
    // the portal effect, each with and without traced receivers
    const WORLD: u32 = 0;
    const SKIN: u32 = 1;
    const PORTAL: u32 = 2;
    const TRACED: u32 = 4;
    // (AURORA_DEPTH_FACE_CULL=off: none is left out)
    const OFF: u32 = 8;
    const NO_AO: u32 = 16;
    const WIDE: u32 = 32;
    const TALL: u32 = 64;
    let functions = shader_function(
        &common,
        "blend_screen_share",
        &[
            "SCREEN_BLEND_ALPHA",
            "SCREEN_SOLID_ALPHA",
            "FLAG_SKINNED",
            "FLAG_PORTAL_EFFECT",
            "TRACED_BLEND_DEPTH",
            "DEPTH_FACE_CULL_OFF",
        ],
    ) + &shader_function(&common, "fiber_guide_coverage", &[])
        + &shader_function(&common, "traced_fade_coverage", &[])
        // (the traced bits are read through the ray tracer's path)
        + &shader_function(&common, "traced_mode", &["TRACE_PATH"])
        + &shader_function(&object, "uses_fiber_guide", &[])
        + &shader_function(&object, "receiver_coverage", &[])
        + &shader_function(&object, "depth_contact_none", &[])
        + &shader_function(&object, "depth_fiber_none", &[])
        + &shader_function(&object, "risen_depth", &["OCCLUSION_RISE"])
        + &frame_accessors(&common, &["frame_misc", "frame_light_mode_w"]);
    for limit in [
        0.5,
        0.95,
        crate::renderer::SCREEN_BLEND_ALPHA as f32,
        crate::renderer::SCREEN_SOLID_ALPHA as f32,
    ] {
        let source = format!(
            r#"
const DEPTH_CONTACT_ALPHA:f32={limit:?};
const DEPTH_FACE_CULL:bool=true;
struct DrawRecord {{flags:vec4<u32>,tex:vec4<u32>,base_color:vec4<f32>}};
struct Frame {{misc:vec4<f32>,light_mode:vec4<u32>}};
var<private> frame:Frame;
var<private> mean_alpha:f32;
var<private> last_extent:vec2<u32>;
fn texture_last_extent(slot:u32)->vec2<u32> {{return last_extent;}}
fn sample_tex_level(t:u32,uv:vec2<f32>,lod:f32)->vec4<f32> {{
    // A partial mip chain can be transparent at the centre but solid elsewhere.
    let other=any(last_extent!=vec2<u32>(1u)) && any(uv!=vec2<f32>(0.5));
    return vec4<f32>(select(mean_alpha,1.0,other));
}}
fn texture_last_level(t:u32)->f32 {{return 4.0;}}
{functions}
// Bits 0/1 test the original opacity cull. Bits 2/3 report whether this
// pipeline could actually write depth, and whether the fiber cull fires.
fn rule(v:vec4<f32>)->f32 {{
    let mode=u32(v.w);
    frame.misc.x=select(1.0,0.0,(mode&{NO_AO}u)!=0u);
    frame.light_mode.w=select(0u,TRACED_BLEND_DEPTH,(mode&{TRACED}u)!=0u)|select(0u,DEPTH_FACE_CULL_OFF,(mode&{OFF}u)!=0u);
    mean_alpha=v.z;
    last_extent=vec2<u32>(select(1u,2u,(mode&{WIDE}u)!=0u),select(1u,2u,(mode&{TALL}u)!=0u));
    var flags=0u;
    if((mode&{SKIN}u)!=0u){{flags|=FLAG_SKINNED;}}
    if((mode&{PORTAL}u)!=0u){{flags|=FLAG_PORTAL_EFFECT;}}
    let rec=DrawRecord(vec4<u32>(flags,0u,0u,0u),vec4<u32>(0u),vec4<f32>(1.0,1.0,1.0,v.y));
    var kept=true;
    var writes=true;
    if((flags&FLAG_PORTAL_EFFECT)==0u){{
        let alpha=v.x*v.y;
        let coverage=receiver_coverage(rec,vec2<f32>(0.25),alpha);
        // Comparisons alone would turn a NaN into a false decision.
        if ((bitcast<u32>(coverage)&0x7f800000u)==0x7f800000u) {{ return -1.0; }}
        kept=!(alpha<DEPTH_CONTACT_ALPHA)||!(coverage<DEPTH_CONTACT_ALPHA);
        writes=coverage>=DEPTH_CONTACT_ALPHA;
        if(DEPTH_CONTACT_ALPHA==0.5){{
            // The strongest possible rise (no gap to the surface behind it).
            let depth=risen_depth(vec4<f32>(0.0,0.0,0.5,1.0),0.5,coverage);
            if ((bitcast<u32>(depth)&0x7f800000u)==0x7f800000u) {{ return -2.0; }}
            writes=alpha>=DEPTH_CONTACT_ALPHA && depth>0.0;
        }}
    }}
    return select(0.0,1.0,kept)+select(0.0,2.0,depth_contact_none(rec))
        +select(0.0,4.0,writes)+select(0.0,8.0,depth_fiber_none(rec));
}}
"#
        );
        let mut texels: Vec<f32> = (0..=255).step_by(15).map(|a| a as f32 / 255.0).collect();
        texels.extend([127.0, 128.0, 224.0, 225.0, 243.0, 253.0, 254.0].map(|a| a / 255.0));
        // (the limit itself, and the nearest opacity on each side of it)
        let mut owns: Vec<f32> = (0..=50).map(|a| a as f32 / 50.0).collect();
        owns.extend([-0.01, 1.01]);
        owns.extend([f32::from_bits(limit.to_bits() - 1), limit, f32::from_bits(limit.to_bits() + 1)]);
        let mut inputs = Vec::new();
        for &texel in &texels {
            for &own in &owns {
                for mean in [0.0, 0.5, 0.9, 0.96, 1.0] {
                    for mode in [
                        WORLD,
                        1,
                        PORTAL,
                        TRACED | WORLD,
                        TRACED | 1,
                        TRACED | PORTAL,
                        OFF | WORLD,
                        OFF | TRACED | 1,
                    ] {
                        inputs.push([texel, own, mean, mode as f32]);
                    }
                }
            }
        }
        // Probe the new cutoff and both depth cutoffs on either side of the
        // raw alpha test. Include a portal on a rigged face and both axes of
        // a last mip that still has more than one texel.
        let cutoff = 0.85_f32;
        for texel in [0.0, f32::from_bits(0.5_f32.to_bits() - 1), 0.5, 0.88, 0.95, 1.0] {
            for own in [0.5, 0.88, 0.95, 1.0] {
                for mean in [
                    0.0,
                    0.5,
                    f32::from_bits(cutoff.to_bits() - 1),
                    cutoff,
                    f32::from_bits(cutoff.to_bits() + 1),
                    0.87,
                    0.88,
                    0.9,
                    0.95,
                    1.0,
                ] {
                    for mode in [
                        SKIN,
                        SKIN | TRACED,
                        SKIN | PORTAL,
                        SKIN | NO_AO,
                        SKIN | NO_AO | TRACED,
                        SKIN | WIDE,
                        SKIN | TALL,
                        SKIN | WIDE | TALL | TRACED,
                        SKIN | OFF,
                        WORLD,
                        TRACED,
                    ] {
                        inputs.push([texel, own, mean, mode as f32]);
                    }
                }
            }
        }
        assert!(inputs.len() <= 65535);
        assert!(inputs.iter().flatten().all(|v| v.is_finite()));
        let Some(results) = evaluate(&source, &inputs) else {
            eprintln!("no GPU adapter: skipped depth check at limit {limit}");
            return;
        };
        assert_eq!(results.len(), inputs.len());
        let mut none = 0;
        for (input, result) in inputs.iter().zip(&results) {
            assert!(
                result.is_finite() && *result >= 0.0,
                "non-finite depth decision {result} for {input:?}"
            );
            let [texel, own, mean, mode] = *input;
            let (kept, out) = (*result as u32 & 1 != 0, *result as u32 & 2 != 0);
            assert!(
                !(kept && out),
                "limit {limit}: a face left out of which a texel is kept (texel {texel}, own {own}, mean {mean}, case {mode})"
            );
            // the faces it leaves out: all those under the limit, but the portal effect
            assert_eq!(
                out,
                own < limit && mode as u32 & PORTAL == 0 && mode as u32 & OFF == 0,
                "limit {limit}, own {own}, case {mode}"
            );
            none += u32::from(out);
            let mode = mode as u32;
            let writes = *result as u32 & 4 != 0;
            let fiber_out = *result as u32 & 8 != 0;
            assert!(!(fiber_out && writes), "lost depth at limit {limit}, input {input:?}");
            let guide = mode & NO_AO == 0 || mode & TRACED != 0;
            assert_eq!(
                fiber_out,
                mode & (SKIN | PORTAL | OFF | WIDE | TALL) == SKIN && guide && mean < cutoff,
                "limit {limit}, input {input:?}"
            );
        }
        assert!(none > 0, "limit {limit}: some are left out");
    }
}

/// The screen-space occlusion, indirect light and contact shadows of a
/// blended face fade in with its opacity from the one at which it enters
/// the occlusion's depth: a step there drew a ragged line along the texels
/// of a glass texture whose opacity crosses it.
#[test]
fn blended_faces_take_the_screen_terms_by_their_opacity_without_a_step_on_gpu() {
    const STEPS: u32 = 1000;
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let share = shader_function(&common, "blend_screen_share", &["SCREEN_BLEND_ALPHA", "SCREEN_SOLID_ALPHA"]);
    // both terms of a blended face go through it
    let shade = &object[object.find("fn shade_material(").expect("shade_material")..];
    let shade = &shade[..shade.find("\n}").expect("shade_material end")];
    let (_, coverage) = shade.split_once("var coverage = m.color.a;").expect("the material's alpha");
    let (guard, shares) = coverage
        .split_once("coverage = receiver_coverage(rec, in.uv, coverage);")
        .expect("the guide can reduce the coverage");
    assert!(guard.contains("coverage >= SCREEN_BLEND_ALPHA || (TRACE_PATH && coverage >= 0.5)"));
    assert!(shares.contains("blend_screen_share(coverage)"), "the shares of a blended fragment");
    assert!(!shade.contains("m.color.a >="), "no step on the opacity");
    // the opacity from which fs_depth_occlusion writes the face into that
    // depth
    let depth_alpha = crate::renderer::SCREEN_BLEND_ALPHA as f32;
    let source = format!(
        r#"
{share}
@group(0) @binding(0) var<storage,read_write> shares:array<f32>;
@compute @workgroup_size(1) fn cs(@builtin(global_invocation_id) id:vec3<u32>) {{
    shares[id.x]=blend_screen_share(f32(id.x)/{STEPS}.0);
}}
"#
    );
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("share GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production blended share"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
        label: Some("blended share"),
        layout: None,
        module: &shader,
        entry_point: Some("cs"),
        compilation_options: Default::default(),
        cache: None,
    });
    let size = u64::from(STEPS + 1) * 4;
    let shares = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shares"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shares readback"),
        size: crate::readback::readback_size(size),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: shares.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(STEPS + 1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&shares, 0, &readback, 0, size);
    queue.submit([encoder.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("shares readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("shares completion");
    // (the readback is rounded up: only the shares computed)
    let shares = crate::readback::f32s(&readback.get_mapped_range(..).expect("shares"));
    let shares = &shares[..=STEPS as usize];
    let alpha = |i: usize| i as f32 / STEPS as f32;
    for (i, share) in shares.iter().enumerate() {
        assert!((0.0..=1.0).contains(share), "alpha {}: {share}", alpha(i));
        if alpha(i) < depth_alpha {
            // not in the occlusion's depth: the terms there are those of
            // what lies behind the face (#556)
            assert_eq!(*share, 0.0, "alpha {}", alpha(i));
        }
        if alpha(i) >= crate::renderer::SCREEN_SOLID_ALPHA as f32 {
            // solid to the eye: as the opaque faces beside it (#882)
            assert!(*share > 0.99, "alpha {}: {share}", alpha(i));
        }
    }
    assert_eq!(shares[STEPS as usize], 1.0);
    for (i, pair) in shares.windows(2).enumerate() {
        let rise = pair[1] - pair[0];
        assert!(
            (0.0..0.03).contains(&rise),
            "alpha {} to {}: {} to {}",
            alpha(i),
            alpha(i + 1),
            pair[0],
            pair[1]
        );
    }
}

/// The production fragments of an impostor picture's blended faces, the
/// solid texels' and the fainter ones'. `v.x` is the material's alpha,
/// `v.y` whether it may glare and `v.z` the alpha the glare then gives;
/// `v.w` the face: 0 a front, 1 the back of a single-sided face, 2 the back
/// of a double-sided one, 3 a front masked at 0.3.
#[test]
fn an_impostor_picture_keeps_each_blended_texel_once_and_lights_only_those_gpu() {
    let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
    let fragment = |name: &str| {
        let text = shader_function(&object, name, &[])
            .replace("@builtin(front_facing) ", "")
            .replace("@location(0) ", "")
            .replace("discard;", "return vec4<f32>(-1.0);")
            // (the faint ones', whose blend adds nothing of a zero)
            .replace("return vec4<f32>(0.0);", "return vec4<f32>(-1.0);");
        assert_eq!(
            text.matches("return vec4<f32>(-1.0);").count(),
            2,
            "{name}: the back of a face, then once after the lighting"
        );
        text
    };
    let source = format!(
        "const FLAG_DOUBLE_SIDED:u32={double_sided}u;
const FLAG_ALPHA_MASK:u32={mask}u;
struct DrawRecord {{flags:vec4<u32>,params:vec4<f32>}};
var<private> records:array<DrawRecord,1>;
var<private> given:vec4<f32>;
var<private> lit:f32;
struct VsOut {{clip:vec4<f32>,record:u32,world_pos:vec3<f32>}};
struct Material {{color:vec4<f32>}};
struct Shaded {{color:vec4<f32>}};
fn eval_material(v:VsOut,front:bool)->Material {{return Material(vec4<f32>(0.25,0.25,0.25,given.x));}}
fn legacy_may_glare(r:DrawRecord,m:Material,p:vec3<f32>,f:vec2<f32>)->bool {{return given.y>0.5;}}
fn rain_veiled(c:vec3<f32>,w:vec3<f32>,_portal:bool)->vec3<f32> {{return c;}}
fn shade_material(v:VsOut,m:Material)->Shaded {{
    lit+=1.0;
    return Shaded(vec4<f32>(m.color.rgb,max(m.color.a,select(0.0,given.z,given.y>0.5))));
}}
{constants}{solid}{faint}
// 1: a solid texel, 2: a faint one of the alpha and the premultiplied
// colour the lighting gives, 4: a faint one of another colour; plus 8 for
// each time the lighting ran
fn rule(v:vec4<f32>)->f32 {{
    given=v;
    lit=0.0;
    records[0].flags.x=select(0u,FLAG_DOUBLE_SIDED,v.w==2.0)|select(0u,FLAG_ALPHA_MASK,v.w==3.0);
    records[0].params.w=0.3;
    let front=v.w==0.0||v.w==3.0;
    let at=VsOut(vec4<f32>(0.0),0u,vec3<f32>(0.0));
    let s=fs_impostor_capture_blend(at,front);
    let f=fs_impostor_capture_faint(at,front);
    let alpha=max(v.x,select(0.0,v.z,v.y>0.5));
    var out=8.0*lit;
    if (s.x>=0.0) {{out+=select(4.0,1.0,s.a==1.0&&s.r==0.25);}}
    if (f.x>=0.0) {{out+=select(4.0,2.0,f.a==alpha&&f.r==0.25*alpha);}}
    return out;
}}",
        double_sided = flags::DOUBLE_SIDED,
        mask = flags::ALPHA_MASK,
        constants = shader_function(
            &object,
            "fs_impostor_capture_blend",
            &["IMPOSTOR_MIN_ALPHA", "IMPOSTOR_SOLID_ALPHA"]
        )
        .split("fn fs_impostor_capture_blend(")
        .next()
        .expect("the constants"),
        solid = fragment("fs_impostor_capture_blend"),
        faint = fragment("fs_impostor_capture_faint"),
    );
    let mut inputs = Vec::new();
    for alpha in [0.0, 0.003, 0.09, 0.1, 0.25, 0.3, 0.49, 0.5, 0.51, 0.9, 1.0] {
        for (may, glare) in [(0.0, 0.0), (1.0, 0.0), (1.0, 0.05), (1.0, 0.3), (1.0, 0.5), (1.0, 1.0)] {
            for face in [0.0, 1.0, 2.0, 3.0] {
                inputs.push([alpha, may, glare, face]);
            }
        }
    }
    let Some(values) = evaluate(&source, &inputs) else {
        return;
    };
    for ([alpha, may, glare, face], value) in inputs.iter().zip(&values) {
        // (fs_blend's tests before its lighting, then the alpha it gives)
        let drawn = *face != 1.0 && !(*face == 3.0 && *alpha < 0.3);
        let lit_alpha = alpha.max(*glare);
        let solid = drawn && lit_alpha >= 0.5;
        let faint = drawn && (0.1..0.5).contains(&lit_alpha);
        // lit by the solid texels' pass when it may keep it, and by the
        // faint ones' when it may: never a texel neither can keep
        let by_solid = drawn && (*alpha >= 0.5 || *may > 0.5);
        let by_faint = drawn && *alpha < 0.5 && (*alpha >= 0.1 || *may > 0.5);
        let expected =
            f32::from(u8::from(solid)) + 2.0 * f32::from(u8::from(faint)) + 8.0 * f32::from(u8::from(by_solid) + u8::from(by_faint));
        assert_eq!(*value, expected, "alpha {alpha}, may glare {may}, glare {glare}, face {face}");
    }
}

/// An impostor card in the mesh normals' target, through its production
/// fragment and write mask: where its picture covers a pixel and nothing
/// is nearer, the pixel has no motion of its own any more, and keeps its
/// normal.
#[test]
fn an_impostor_card_clears_the_motion_behind_it_and_keeps_the_normal_gpu() {
    let Some(pixel) = card_motion_pixels(crate::renderer::cards_motion_writes(false)) else {
        return;
    };
    assert_eq!(
        pixel[0],
        [CARD_SURFACE[0], CARD_SURFACE[1], 0, 0],
        "under a card: the surface's normal, no motion"
    );
    assert_eq!(pixel[1], CARD_SURFACE, "where the card's picture is clear");
    assert_eq!(pixel[2], CARD_SURFACE, "where the surface is in front of the card");
    assert_eq!(pixel[3], CARD_SURFACE, "beside the cards");
}

/// DLSS super resolution, the MetalFX upscaler and MetalFX's frame
/// interpolation take a pixel for drawn by the prepass, and its stored
/// motion for its own, a 0 included, when its normal is not 0
/// (dlss_motion.wgsl `motion_of`): a card that cleared the motion alone, in
/// front of a surface, read there as a thing that moves with the camera,
/// and tore in the frames made between two drawn ones. For them the card
/// clears the normal too, and the pixel is moved by the camera through the
/// card's depth.
#[test]
fn an_impostor_card_leaves_no_drawn_pixel_where_the_normal_tells_one_gpu() {
    let Some(pixel) = card_motion_pixels(crate::renderer::cards_motion_writes(true)) else {
        return;
    };
    assert_eq!(pixel[0], [0; 4], "under a card: not drawn, no motion");
    assert_eq!(pixel[1], CARD_SURFACE, "where the card's picture is clear");
    assert_eq!(pixel[2], CARD_SURFACE, "where the surface is in front of the card");
    assert_eq!(pixel[3], CARD_SURFACE, "beside the cards");
}

/// The surface the prepass drew under the cards of `card_motion_pixels`
/// (half floats: 0.25, 0.75, 0.5, -0.5).
const CARD_SURFACE: [u16; 4] = [0x3400, 0x3a00, 0x3800, 0xb800];

/// Four pixels of the mesh normals' target after three impostor cards, one
/// a column, were drawn with `write_mask` through their production
/// fragment over a moving surface: nearer and covered, nearer and clear,
/// behind and covered; the fourth column has no card. None without a GPU.
fn card_motion_pixels(write_mask: wgpu::ColorWrites) -> Option<[[u16; 4]; 4]> {
    let moving = wgpu::Color {
        r: 0.25,
        g: 0.75,
        b: 0.5,
        a: -0.5,
    };
    card_pixels("fs_impostor_still", crate::gtao::NORMAL_FORMAT, write_mask, moving, 3)
}

#[test]
fn camera_picks_only_covered_visible_impostor_pixels_gpu() {
    let background = wgpu::Color {
        r: 99.0,
        ..wgpu::Color::TRANSPARENT
    };
    let Some(pixel) = card_pixels::<[u32; 4], 5>("fs_pick_impostor", crate::drawn_pick::FORMAT, wgpu::ColorWrites::ALL, background, 5)
    else {
        return;
    };
    let surface = [99, 0, 0, 0];
    assert_eq!(pixel[0], [1, 0.5_f32.to_bits(), 0, 0], "record zero, alpha exactly 0.5");
    assert_eq!(pixel[1], surface, "hole in the picture");
    assert_eq!(pixel[2], surface, "surface in front");
    assert_eq!(pixel[3], surface, "excluded avatar must not hide the surface");
    assert_eq!(pixel[4], [5, 0.5_f32.to_bits(), 0, 0], "record plus one and card depth");
}

/// One card per pixel. The first three test coverage and occlusion, the
/// fourth has no pick record and the fifth has an ordinary nonzero record.
fn card_pixels<T: bytemuck::Pod, const N: usize>(
    fragment: &str,
    format: wgpu::TextureFormat,
    write_mask: wgpu::ColorWrites,
    background: wgpu::Color,
    cards: u32,
) -> Option<[T; N]> {
    let object = include_str!("shaders/object.wgsl").replace("\r\n", "\n");
    let source = format!(
        "struct SpriteOut {{@builtin(position) clip:vec4<f32>,@location(0) alpha:f32,@location(1) @interpolate(flat) record:u32}};
fn impostor_sample(v:SpriteOut)->vec4<f32> {{return vec4<f32>(0.0,0.0,0.0,v.alpha);}}
@fragment {entry}
// one card a column: nearer and covered, nearer and clear, behind and covered
@vertex fn vs(@builtin(vertex_index) vertex:u32,@builtin(instance_index) card:u32)->SpriteOut {{
    let positions=array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0),vec2<f32>(3.0,-1.0),vec2<f32>(-1.0,3.0));
    return SpriteOut(vec4<f32>(positions[vertex],select(0.5,0.125,card==2u),1.0),
        select(0.5,0.49,card==1u),select(card,0xffffffffu,card==3u));
}}",
        entry = shader_function(&object, fragment, &[]),
    );
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return None;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("impostor card GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production impostor card fragment"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let (texture, view) = crate::renderer::make_view(
        &device,
        "impostor card pixels",
        N as u32,
        1,
        format,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let (_depth, depth_view) = crate::renderer::make_view(
        &device,
        "impostor card depth",
        N as u32,
        1,
        wgpu::TextureFormat::Depth32Float,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some("impostor cards"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("impostor card readback"),
        size: crate::readback::readback_size(256),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        // a surface drawn by the prepass, behind the first two cards
        // and in front of the third (reverse-Z)
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(background),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.25),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        for card in 0..cards {
            pass.set_viewport(card as f32, 0.0, 1.0, 1.0, 0.0, 1.0);
            pass.draw(0..3, card..card + 1);
        }
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("impostor card readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("impostor card completion");
    let pixels = readback.get_mapped_range(..).expect("impostor card pixels");
    let stride = std::mem::size_of::<T>();
    Some(std::array::from_fn(|column| {
        bytemuck::pod_read_unaligned(&pixels[column * stride..(column + 1) * stride])
    }))
}

/// A layer of clouds hung some metres before the backdrop of a sky dome,
/// hundreds of metres off, lies on that backdrop as the sun's rays and the
/// shading hold it to (rt_view.wgsl `lies_on`, common.wgsl
/// `layer_on_surface`): where its texels are opaque to the eye they stood
/// in the lighting depth as islands metres before the backdrop, and the
/// contact shadows cast dark dashes from them along the clouds
/// (2026-12-13, grid). Such a texel stays out of that depth. Not a face
/// turned across the surface behind it (the side of a shoe 2 cm over the
/// ground, issue 988), one further off, nor one whose texture is opaque
/// throughout (a crate's top seen from far above).
#[test]
fn a_layer_lying_on_the_surface_behind_it_stays_out_of_the_lighting_depth_gpu() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = shader_function(&common, "layer_on_surface", &["SCREEN_LAYER_REACH"])
        + &shader_function(&object, "lying_share", &["LYING_TURN_CLEAR", "LYING_TURN", "LYING_OPAQUE_MEAN"])
        + "fn rule(v:vec4<f32>)->f32 {return lying_share(v.x,v.y,v.z,v.w);}";
    // (the texel's distance, the surface's behind it, the cosine between
    // the two, the mean opacity of the face's texture)
    let cases = [
        ([496.0, 500.0, 1.0, 0.87], 1.0, "a cloud layer 4 m before its backdrop, 500 m off"),
        ([496.0, 500.0, 0.95, 0.4], 1.0, "the same on the next facet round"),
        ([478.0, 500.0, 1.0, 0.87], 0.0, "22 m before it: a layer of its own"),
        ([496.0, 500.0, 0.7, 0.87], 0.0, "turned 45 degrees from it"),
        ([496.0, 500.0, 1.0, 1.0], 0.0, "a texture opaque throughout"),
        ([3.0, 3.02, 0.1, 0.9], 0.0, "the side of a shoe 2 cm over the ground"),
        ([3.0, 3.02, 1.0, 0.9], 1.0, "a decal 2 cm over a floor"),
        ([3.0, 3.2, 1.0, 0.9], 0.0, "a pane 20 cm before a wall"),
    ];
    let inputs: Vec<[f32; 4]> = cases.iter().map(|(input, _, _)| *input).collect();
    let Some(shares) = evaluate(&source, &inputs) else {
        return;
    };
    for ((_, expected, what), share) in cases.iter().zip(&shares) {
        assert!((share - expected).abs() < 1e-4, "{what}: {share}");
    }
    // no line where a layer leaves its surface, nor where it turns from it
    let leaving: Vec<[f32; 4]> = (0..=100).map(|step| [500.0 - 5.0 - step as f32 * 0.05, 500.0, 1.0, 0.87]).collect();
    let turning: Vec<[f32; 4]> = (0..=100).map(|step| [496.0, 500.0, 0.8 + step as f32 * 0.001, 0.87]).collect();
    for (what, inputs) in [("leaving", leaving), ("turning", turning)] {
        let shares = evaluate(&source, &inputs).expect("the adapter of the first run");
        assert!(shares.iter().all(|share| (0.0..=1.0).contains(share)), "{what}: {shares:?}");
        assert!((shares[0] - shares[100]).abs() > 0.99, "{what}: from all to none");
        let steepest = shares.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0_f32, f32::max);
        assert!(steepest < 0.02, "{what}: {steepest} in one step of a hundred");
    }
}

/// The depth such a texel writes: its own while it does not lie on the
/// surface, none (0, the sky's) once it does, and between the two a depth
/// that goes from one to the other and never comes nearer than the face
/// (`@early_depth_test(less_equal)`).
#[test]
fn a_lying_texel_goes_back_into_the_surface_behind_it_gpu() {
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let source = shader_function(&object, "lying_depth", &[])
        + "fn rule(v:vec4<f32>)->f32 {return lying_depth(vec4<f32>(0.0,0.0,v.x,v.y),v.z,v.w);}";
    let (near, here, there) = (0.05_f32, 496.0_f32, 500.0_f32);
    let inputs: Vec<[f32; 4]> = (0..=100)
        .map(|step| [near / here, 1.0 / here, near / there, step as f32 * 0.01])
        .collect();
    let Some(depths) = evaluate(&source, &inputs) else {
        return;
    };
    assert_eq!(depths[0], near / here, "its own depth");
    assert_eq!(depths[100], 0.0, "none written");
    let behind: Vec<f32> = depths[..100].iter().map(|depth| near / depth - here).collect();
    for pair in behind.windows(2) {
        assert!(
            pair[0] > -1e-3 && pair[1] >= pair[0] - 1e-3 && pair[1] < there - here + 1e-2,
            "{behind:?}"
        );
    }
    assert!(behind[99] > 3.9, "to the surface: {} m", behind[99]);
}

/// Each pass of the lighting depth measures a blended texel against the
/// surface behind it: the solid texels against the prepass (they make the
/// solid depth), the others against the solid depth.
#[test]
fn the_lighting_depth_passes_leave_out_the_lying_texels() {
    let common = crate::common_wgsl().replace("\r\n", "\n");
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let renderer = include_str!("renderer.rs").replace("\r\n", "\n");
    let body = |source: &str, name: &str| {
        let from = source
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("production function {name}"));
        source[from..from + source[from..].find("\n}").expect("function end")].to_owned()
    };
    assert!(object.contains("override LAYER_BEHIND: u32 = 0u;"), "off in every other pipeline");
    let lies = body(&object, "texel_lies");
    assert!(lies.contains("LAYER_BEHIND == 0u"), "{lies}");
    assert!(
        lies.contains("(frame_light_mode_w() & LAYER_LYING_OFF) != 0u"),
        "the diagnosis's switch"
    );
    assert!(lies.contains("FLAG_SKINNED | FLAG_PORTAL_EFFECT"), "not the rigged faces");
    assert!(lies.contains("lying_share("));
    let behind = body(&object, "behind_depth");
    assert!(behind.contains("textureLoad(depth_tex,") && behind.contains("textureLoad(solid_depth,"));
    for entry in ["fs_depth_contact", "fs_depth_contact_normal"] {
        assert!(
            body(&object, entry)
                .contains("if (texel_lies(records[in.record], in.uv, in.clip, in.world_pos, in.normal) > 0.0) { discard; }"),
            "{entry}"
        );
    }
    // (the rule measures the face's turn from the surface behind it: a
    // vertex stage that leaves the normal out hands it none, and no texel
    // then lies)
    for stage in ["vs_main", "vs_depth_mask_normal", "vs_fiber_depth", "vs_fiber_depth_normal"] {
        assert!(
            body(&object, stage).contains("out.normal = normal_matrix(rec, model) * vertex_normal(rec, in, morph[1]);"),
            "{stage} feeds a pass that reads the face's normal"
        );
    }
    assert!(
        !body(&object, "fs_depth_rr_face").contains("texel_lies"),
        "Ray Reconstruction's guides keep the face"
    );
    let rising = body(&object, "fs_depth_occlusion");
    assert!(
        rising.contains("lying_depth(in.clip, behind_depth(vec2<i32>(in.clip.xy)), lies)"),
        "{rising}"
    );
    assert!(common.contains("const LAYER_LYING_OFF: u32 = 0x8000u;"));
    for (name, behind) in [
        ("prepass solid", "1.0"),
        ("prepass solid normals", "1.0"),
        ("prepass contact normals", "2.0"),
        ("prepass contact", "2.0"),
    ] {
        let at = renderer
            .find(&format!("base(\"{name}\","))
            .unwrap_or_else(|| panic!("pipeline {name}"));
        let described = &renderer[renderer[..at].rfind("pipe(PipeDesc {").expect("its description")..at];
        assert!(described.contains(&format!("(\"LAYER_BEHIND\", {behind})")), "{name}: {described}");
    }
    assert_eq!(renderer.matches("(\"LAYER_BEHIND\",").count(), 4, "no other pipeline");
    // the group of each: the prepass's depth for the solid texels, which
    // must not read the solid depth they are drawn into
    assert!(
        renderer.contains("&t.depth_ss,\n                &dummies.depth,\n                contact,"),
        "frame solid"
    );
    assert_eq!(
        renderer.matches("bind_mesh(&mut pass, &self.groups.solid);").count(),
        1,
        "the contact shadows' own solid depth"
    );
    assert!(renderer.contains("main.light_sets.mode[3] |= 0x8000;"));
    assert!(renderer.contains("if crate::rt_shadows::ab_lying_off() {"));
}

/// AMD's compiler removes the wrong fragments at a `discard` whose test
/// comes after another has parted them and was worked out before it
/// (object.wgsl `BLEND_WRITES_DEPTH`): one empty texel took the 8 x 8 pixels
/// around it (#6891, #7017, #6964). So once they have their material, the
/// passes over the blended faces have one way out, tested at the top level.
#[test]
fn blended_passes_leave_once_after_their_material() {
    // (the comments left out: one of them quotes the refused form)
    let object: String = crate::object_wgsl()
        .lines()
        .map(|line| format!("{}\n", line.split("//").next().unwrap_or_default().trim_end()))
        .collect::<String>()
        .replace("\n\n", "\n");
    let by_depth = "        if (BLEND_WRITES_DEPTH) {\n            discard;\n        }\n        return vec4<f32>(0.0);\n    }\n";
    for (name, way_out) in [
        ("fs_blend", by_depth),
        ("fs_reflect_blend", by_depth),
        (
            "fs_impostor_capture_blend",
            "    if (c.a < IMPOSTOR_SOLID_ALPHA) {\n        discard;\n    }\n",
        ),
        ("fs_impostor_capture_faint", "        return vec4<f32>(0.0);\n    }\n"),
    ] {
        let start = object.find(&format!("fn {name}(")).expect("the pass");
        let text = &object[start..start + object[start..].find("\n}\n").expect("its end")];
        let after = &text[text.find("eval_material(").expect("its material")..];
        assert_eq!(after.matches(way_out).count(), 1, "{name}: its one way out");
        let left = after.replacen(way_out, "", 1);
        assert!(
            !left.contains("discard;") && !left.contains("return vec4<f32>(0.0)"),
            "{name}: another way out"
        );
    }
    // Exact never writes depth. The material and water tests can return
    // without discarding other lanes of the wave.
    let once = shader_function(&object, "fs_blend_once", &[]);
    let (_, after_face) = once.split_once("let portal =").expect("start of the material tests");
    assert!(
        !after_face.contains("discard;") && !after_face.contains("water_clip("),
        "a late discard in Exact"
    );
    // (never under the test that asks whether an empty texel may glare,
    // wherever it is written)
    for (at, _) in object.match_indices("legacy_may_glare(") {
        let block = object[at..].split('}').next().expect("the text after it");
        assert!(!block.contains("discard;"), "a `discard` under legacy_may_glare: {block}");
    }
}

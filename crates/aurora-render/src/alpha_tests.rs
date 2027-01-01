//! Production alpha pixels, discard ordering and the diagnostic positive control.
//! Atomic writes report ordering; they do not time helper-invocation work.
use crate::pipeline_cache::CachedPipelines;
use crate::types::flags;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Case {
    base_color: [f32; 4],
    params: [f32; 4],
    tex: [u32; 4],
    flags: [u32; 4],
}

#[test]
fn blended_alpha_preserves_pixels_and_detects_discard_mismatches() {
    let _gpu = crate::test_gpu::lock();
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    // Texture, face, cutoff, flags, distance fade, derez fade, glare, injected fault.
    let fixtures = [
        (0.0, 1.0, 0.0, 0, 1.0, 1.0, 0.0, false),
        (1.0, 0.0, 0.0, 0, 1.0, 1.0, 0.0, false),
        (0.0, 1.0, 0.0, flags::EMISSIVE_MASK, 1.0, 1.0, 0.0, false),
        (0.0, 0.0, 0.0, flags::EMISSIVE_MASK, 1.0, 1.0, 0.0, false),
        (0.2, 1.0, 0.5, flags::ALPHA_MASK, 1.0, 1.0, 0.0, false),
        (0.5, 1.0, 0.5, flags::ALPHA_MASK, 1.0, 1.0, 0.0, false),
        (0.8, 0.75, 0.0, flags::PBR, 0.5, 0.5, 0.0, false),
        (1.0, 0.004, 0.0, 0, 1.0, 1.0, 0.0, false),
        (1.0, 0.004, 0.0, 0, 0.5, 1.0, 0.0, false),
        (1.0, 0.004, 0.0, 0, 1.0, 0.5, 0.0, false),
        (0.0, 1.0, 0.0, flags::LEGACY_MAT, 1.0, 1.0, 0.4, false),
        (0.0, 1.0, 0.0, flags::LEGACY_MAT, 1.0, 1.0, 0.0, false),
        (0.0, 1.0, 0.2, flags::LEGACY_MAT | flags::ALPHA_MASK, 1.0, 1.0, 0.4, false),
        (0.8, 1.0, 0.0, 0, 1.0, 1.0, 0.0, true),
        (0.0, 1.0, 0.0, 0, 1.0, 1.0, 0.0, true),
    ];
    let cases: Vec<Case> = fixtures
        .iter()
        .enumerate()
        .map(|(i, &(tex, face, cutoff, bits, edge, fade, glare, fault))| Case {
            base_color: [1.0, 1.0, 1.0, face],
            params: [tex, edge, fade, cutoff],
            tex: [i as u32, 0, 0, 0],
            flags: [bits, u32::from(fault), f32::to_bits(glare), 0],
        })
        .collect();
    let object = crate::object_wgsl().replace("\r\n", "\n");
    let texel = crate::blend_tests::shader_function(&object, "material_base_texel", &[]);
    let start = object.find("fn fs_blend(").expect("production fragment");
    let entry = object[start..start + object[start..].find("\n}").expect("fragment end") + 2]
        .replace("@builtin(front_facing) ", "")
        .replace("@location(0) ", "");
    let source = format!(
        r#"
const NO_PORTAL:u32=0x200000u;
fn frame_light_mode_w()->u32 {{return 0u;}}
const FLAG_PORTAL_EFFECT:u32={portal}u;
const FLAG_ALPHA_MASK:u32={mask}u;
const FLAG_EMISSIVE_MASK:u32={emissive}u;
const FLAG_LEGACY_MAT:u32={legacy}u;
const FLAG_DOUBLE_SIDED:u32={double_sided}u;
const PORTAL_SURFACE_SCALE:f32=1.16;
override ALPHA_DECISION_CHECK:bool=false;
override BLEND_EARLY_DISCARD:bool=true;
override BLEND_WRITES_DEPTH:bool=true;
override BLEND_SPLIT:u32=0u;
struct Record {{base_color:vec4<f32>,params:vec4<f32>,tex:vec4<u32>,flags:vec4<u32>}};
struct VsOut {{world_pos:vec3<f32>,uv:vec2<f32>,record:u32,clip:vec4<f32>}};
struct Material {{color:vec4<f32>,legacy_env:f32,legacy_spec:vec4<f32>}};
struct Surface {{color:vec3<f32>,alpha:f32}};
struct Frame {{sky_cloud_pd2:vec4<f32>}};
const frame=Frame(vec4<f32>(1.0));
@group(0) @binding(0) var<storage,read> records:array<Record>;
@group(0) @binding(1) var<storage,read_write> costs:array<atomic<u32>>;
fn sample_tex(i:u32,uv:vec2<f32>)->vec4<f32>{{return vec4<f32>(0.2,0.4,0.6,records[i].params.x);}}
fn edge_alpha(i:u32)->f32{{return records[i].params.y;}}
fn eval_material_sampled(v:VsOut,front:bool,base:vec4<f32>)->Material{{
    atomicAdd(&costs[v.record*2u],1u);
    let r=records[v.record];
    var a=base.a*r.base_color.a;
    if ((r.flags.x&FLAG_EMISSIVE_MASK)!=0u) {{a=r.base_color.a;}}
    if (r.flags.y!=0u) {{a=1.0-a;}}
    return Material(vec4<f32>(base.rgb,a*edge_alpha(v.record)),bitcast<f32>(r.flags.z),vec4<f32>(0.0));
}}
fn legacy_may_glare(i:u32,env:f32,gloss:f32,w:vec3<f32>,p:vec2<f32>)->bool{{return env>0.0;}}
fn shade_material(v:VsOut,m:Material)->Material{{
    atomicAdd(&costs[v.record*2u+1u],1u);
    var lit=m;
    lit.color.a=max(m.color.a,m.legacy_env);
    return lit;
}}
const BLEND_DIFFUSE:bool=false;
const WATER_CLIP:u32=0u;
fn water_clip_camera_under()->bool{{return false;}}
fn water_clip_above(w:vec3<f32>)->bool{{return true;}}
fn blend_class()->u32{{return 0u;}}
{texel}
fn rain_veiled(c:vec3<f32>,w:vec3<f32>,portal:bool)->vec3<f32>{{return c;}}
fn portal_surface(r:u32,uv:vec2<f32>,aa:f32)->Surface{{return Surface(vec3<f32>(0.2),0.5);}}
fn apply_fog(c:vec3<f32>,p:vec3<f32>)->vec3<f32>{{return c;}}
fn rez_alpha(i:u32,z:f32)->f32{{return records[i].params.z;}}
{entry}
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4<f32>{{
    let p=array<vec2<f32>,3>(vec2<f32>(-1.0,-1.0),vec2<f32>(3.0,-1.0),vec2<f32>(-1.0,3.0));return vec4<f32>(p[i],0.0,1.0);
}}
@fragment fn fs(@builtin(position) p:vec4<f32>)->@location(0) vec4<f32>{{
    return fs_blend(VsOut(vec3<f32>(0.0),p.xy/128.0,u32(p.x)/8u,p),true);
}}
"#,
        portal = flags::PORTAL_EFFECT,
        mask = flags::ALPHA_MASK,
        emissive = flags::EMISSIVE_MASK,
        legacy = flags::LEGACY_MAT,
        double_sided = flags::DOUBLE_SIDED,
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production alpha entry points"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let records = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&cases),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let zero = vec![0u32; cases.len() * 2];
    let costs = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&zero),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
    });
    let width = cases.len() as u32 * 8;
    let height = 16;
    let (image, view) = crate::renderer::make_view(
        &device,
        "alpha test pixels",
        width,
        height,
        wgpu::TextureFormat::Rgba8Unorm,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let row = (width * 4).div_ceil(256) * 256;
    let readback = |size| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(size),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    };
    let pixels = readback(u64::from(row * height));
    let counters = readback(costs.size());
    for check in [false, true] {
        for early in [false, true] {
            // The standard pass can write depth or just colour. The split
            // writes depth for solid texels and only colour for fringes.
            for (split, writes_depth) in [(0, true), (0, false), (1, true), (2, false)] {
                queue.write_buffer(&costs, 0, bytemuck::cast_slice(&zero));
                let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                    label: None,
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
                        entry_point: Some("fs"),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &[
                                ("ALPHA_DECISION_CHECK", f64::from(check)),
                                ("BLEND_EARLY_DISCARD", f64::from(early)),
                                ("BLEND_WRITES_DEPTH", f64::from(writes_depth)),
                                ("BLEND_SPLIT", f64::from(split)),
                            ],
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
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: records.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: costs.as_entire_binding(),
                        },
                    ],
                });
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.draw(0..3, 0..1);
                }
                encoder.copy_texture_to_buffer(
                    image.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &pixels,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(row),
                            rows_per_image: Some(height),
                        },
                    },
                    wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
                encoder.copy_buffer_to_buffer(&costs, 0, &counters, 0, costs.size());
                queue.submit([encoder.finish()]);
                pixels.map_async(wgpu::MapMode::Read, .., |r| r.expect("pixels"));
                counters.map_async(wgpu::MapMode::Read, .., |r| r.expect("costs"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
                let bytes = pixels.get_mapped_range(..).expect("pixels");
                let cost_bytes = counters.get_mapped_range(..).expect("costs");
                let counts: &[u32] = bytemuck::cast_slice(&cost_bytes);
                for (i, &(tex, face, cutoff, bits, edge, fade, glare, fault)) in fixtures.iter().enumerate() {
                    let raw = tex * face;
                    let alpha = if bits & flags::EMISSIVE_MASK != 0 { face } else { raw } * edge;
                    let in_pass = split == 0 || ((split == 1) == (raw >= 0.5));
                    let masked = bits & flags::ALPHA_MASK != 0 && alpha < cutoff;
                    let empty = early && alpha < 0.004;
                    let material = in_pass && (check || !(masked || empty && bits & flags::LEGACY_MAT == 0));
                    let marker = check && fault && in_pass;
                    let lighting = in_pass && !masked && (!empty || glare > 0.0) && !marker;
                    assert_eq!(
                        counts[i * 2],
                        if material { 8 * height } else { 0 },
                        "material case {i}, check={check} early={early} split={split} depth={writes_depth}"
                    );
                    assert_eq!(
                        counts[i * 2 + 1],
                        if lighting { 8 * height } else { 0 },
                        "lighting case {i}, check={check} early={early} split={split} depth={writes_depth}"
                    );
                    let shaded = if fault { 1.0 - alpha } else { alpha }.max(glare) * fade;
                    let alpha = if lighting && shaded >= 0.004 { shaded } else { 0.0 };
                    let expected = if marker {
                        [255, 0, 255, 255]
                    } else {
                        [0.2 * alpha, 0.4 * alpha, 0.6 * alpha, alpha].map(|v| (v * 255.0).round() as u8)
                    };
                    let offset = (row * 8 + i as u32 * 8 * 4 + 4 * 4) as usize;
                    assert!(
                        bytes[offset..offset + 4].iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                        "pixels case {i}, check={check} early={early} split={split} depth={writes_depth}"
                    );
                }
                drop(bytes);
                drop(cost_bytes);
                pixels.unmap();
                counters.unmap();
            }
        }
    }
}

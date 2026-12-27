//! `AURORA_SHADE_ONCE=check` (development study): the forward pass and the
//! shade-once pass drawn in one frame, from the same depth, the same records
//! and the same uniforms, and written to a folder with what each pixel was
//! lit from. Then the shade-once pass again with one thing at a time taken
//! from the forward pass (`shaders/once_check.wgsl` STUDY_*).
//!
//! `AURORA_ONCE_CHECK_DIR` names the folder, `AURORA_ONCE_CHECK_FRAME` the
//! frame (900), `AURORA_ONCE_CHECK_MASKS` the variants (hexadecimal, by
//! commas; `0`, all, all but each, each alone by default),
//! `AURORA_ONCE_CHECK_WGSL` a study shader read from the disk.

use super::{Backend, HDR_FORMAT, PipeDesc, Thin, Vb, make_pipeline, scene_shader_source, tex, tex_entry};
use parking_lot::Mutex;
use std::path::PathBuf;

const LAYERS: u32 = 18;
const TRUTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
const ALL: u32 = 0x7ff;
/// The layers of the truth written to the folder.
const KEPT: [u32; 9] = [0, 1, 2, 3, 9, 10, 13, 14, 15];

pub(super) fn wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var("AURORA_SHADE_ONCE").is_ok_and(|v| v.trim() == "check"))
}

fn frame_wanted() -> u64 {
    std::env::var("AURORA_ONCE_CHECK_FRAME")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(900)
}

fn masks() -> Vec<u32> {
    if let Ok(v) = std::env::var("AURORA_ONCE_CHECK_MASKS") {
        return v.split(',').filter_map(|m| u32::from_str_radix(m.trim(), 16).ok()).collect();
    }
    let each = (0..11).map(|b| 1u32 << b);
    [0, ALL].into_iter().chain(each.clone().map(|b| ALL & !b)).chain(each).collect()
}

#[derive(Default)]
struct State {
    frames: u64,
    /// Copied into by the frame of the check, mapped once it is submitted.
    files: Vec<(String, wgpu::Buffer, u32, u32)>,
    mapped: bool,
    pipes: Option<Pipes>,
}

struct Pipes {
    truth: [wgpu::RenderPipeline; 4],
    study: [wgpu::RenderPipeline; 2],
    truth_layout: wgpu::BindGroupLayout,
    study_layout: wgpu::BindGroupLayout,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn padded(row: u32) -> u32 {
    row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// What the check draws with, lent by the frame.
pub(super) struct Lent<'a> {
    pub device: &'a wgpu::Device,
    pub frame_layout: &'a wgpu::BindGroupLayout,
    pub records_layout: &'a wgpu::BindGroupLayout,
    pub tex_layout: &'a wgpu::BindGroupLayout,
    pub paths: crate::shader_paths::ShaderPaths,
    pub depth: &'a wgpu::TextureView,
    pub thin: &'a Thin,
    pub size: wgpu::Extent3d,
    pub color: &'a wgpu::Texture,
    /// The forward pass's pipelines: the generic ones, those of the frame's
    /// switches.
    pub forward: Vec<(&'static str, [&'a wgpu::RenderPipeline; 4])>,
    pub once: Vec<(&'static str, &'a wgpu::RenderPipeline)>,
    /// Sets the groups 0 to 2 and the buffers of the meshes.
    pub bind: &'a dyn Fn(&mut wgpu::RenderPass),
    /// Draws the four bins with the given pipelines.
    pub draw: &'a dyn Fn(&mut wgpu::RenderPass, [&wgpu::RenderPipeline; 4]),
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn make_pipes(l: &Lent<'_>) -> Pipes {
    let study = std::env::var("AURORA_ONCE_CHECK_WGSL")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let study = study.as_deref().unwrap_or(include_str!("shaders/once_check.wgsl"));
    let src = format!("{}\n{study}", scene_shader_source(l.device.features(), l.paths));
    let module = crate::shader_prune::create_shader_module(l.device, "shade once check", &src);
    let truth_layout = l.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shade once truth"),
        entries: &[uniform_entry(43)],
    });
    let mut array = tex_entry(44, wgpu::TextureSampleType::Float { filterable: false });
    if let wgpu::BindingType::Texture { view_dimension, .. } = &mut array.ty {
        *view_dimension = wgpu::TextureViewDimension::D2Array;
    }
    let uint = wgpu::TextureSampleType::Uint;
    let study_layout = l.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("shade once study"),
        entries: &[
            tex_entry(40, uint),
            tex_entry(41, uint),
            tex_entry(42, uint),
            uniform_entry(43),
            array,
        ],
    });
    let layout = |own: &wgpu::BindGroupLayout| {
        l.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shade once check"),
            bind_group_layouts: &[Some(l.frame_layout), Some(l.records_layout), Some(l.tex_layout), Some(own)],
            immediate_size: 0,
        })
    };
    let base = PipeDesc {
        label: "shade once truth",
        vs: "vs_main",
        fs: Some("fs_truth"),
        vb: Vb::Mesh,
        cull: Some(wgpu::Face::Back),
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
        depth_write: false,
        depth_compare: wgpu::CompareFunction::GreaterEqual,
        a2c: false,
        samples: 1,
        format: Some(TRUTH_FORMAT),
        gbuf: None,
        albedo: false,
        range: None,
        depth_format: Some(super::DEPTH_FORMAT),
        depth_bias: Default::default(),
        constants: &[],
        polygon_line: false,
        unclipped_depth: false,
    };
    let truth_pl = layout(&truth_layout);
    let study_pl = layout(&study_layout);
    fn two(d: PipeDesc<'_>) -> PipeDesc<'_> {
        PipeDesc { cull: None, ..d }
    }
    fn mask(d: PipeDesc<'_>) -> PipeDesc<'_> {
        PipeDesc {
            fs: Some("fs_truth_mask"),
            depth_compare: wgpu::CompareFunction::Equal,
            ..d
        }
    }
    let truth = [
        make_pipeline(l.device, &module, &truth_pl, base),
        make_pipeline(l.device, &module, &truth_pl, two(base)),
        make_pipeline(l.device, &module, &truth_pl, mask(base)),
        make_pipeline(l.device, &module, &truth_pl, two(mask(base))),
    ];
    let study = |constants| {
        let d = PipeDesc {
            label: "shade once study",
            vs: "vs_once",
            fs: Some("fs_once_study"),
            vb: Vb::None,
            cull: None,
            write_mask: wgpu::ColorWrites::COLOR,
            depth_compare: wgpu::CompareFunction::Less,
            format: Some(HDR_FORMAT),
            constants,
            ..base
        };
        make_pipeline(l.device, &module, &study_pl, d)
    };
    Pipes {
        truth,
        study: [study(&[]), study(&[("ONCE_PLANES", 1.0)])],
        truth_layout,
        study_layout,
    }
}

/// Counts the frame; draws the check into `encoder` when it is the one.
/// Called after scene pass A, while the depth is the prepass's.
pub(super) fn frame(l: &Lent<'_>, encoder: &mut wgpu::CommandEncoder) {
    if !wanted() {
        return;
    }
    let mut state = STATE.lock();
    let state = state.get_or_insert_with(State::default);
    state.frames += 1;
    let at = frame_wanted();
    if state.frames == at + 1 {
        write_files(state);
    }
    if state.frames != at {
        return;
    }
    let started = std::time::Instant::now();
    let device = l.device;
    let pipes = state.pipes.get_or_insert_with(|| make_pipes(l));
    log::info!("shade once check: pipelines in {} ms", started.elapsed().as_millis());
    let (w, h) = (l.size.width, l.size.height);
    let target = |label, format, layers| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    };
    let mut keep = |encoder: &mut wgpu::CommandEncoder, name: String, texture: &wgpu::Texture, layer: u32, texel: u32| {
        let row = padded(w * texel);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shade once check"),
            size: crate::readback::readback_size(u64::from(row) * u64::from(h)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        state.files.push((name, buffer, w * texel, h));
    };
    let uniform = |mask: u32, layer: u32| {
        use wgpu::util::DeviceExt as _;
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shade once check"),
            contents: bytemuck::cast_slice(&[mask, layer, 0, 0]),
            usage: wgpu::BufferUsages::UNIFORM,
        })
    };
    let pass = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, draw: &dyn Fn(&mut wgpu::RenderPass)| {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shade once check"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: l.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        (l.bind)(&mut pass);
        draw(&mut pass);
    };
    // the picture as the frame has it, for the crops
    keep(encoder, "scene.f16".into(), l.color, 0, 8);
    let truth = target("shade once truth", TRUTH_FORMAT, LAYERS);
    for layer in 0..LAYERS {
        let view = truth.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: layer,
            array_layer_count: Some(1),
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipes.truth_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 43,
                resource: uniform(0, layer).as_entire_binding(),
            }],
        });
        pass(encoder, &view, &|pass| {
            pass.set_bind_group(3, &group, &[]);
            (l.draw)(pass, pipes.truth.each_ref());
        });
        if KEPT.contains(&layer) {
            keep(encoder, format!("truth{layer:02}.f32"), &truth, layer, 16);
        }
    }
    let picture = target("shade once check", HDR_FORMAT, 1);
    let view = picture.create_view(&Default::default());
    for (name, set) in &l.forward {
        for round in 0..2 {
            pass(encoder, &view, &|pass| (l.draw)(pass, *set));
            keep(encoder, format!("forward_{name}_{round}.f16"), &picture, 0, 8);
        }
    }
    for (name, pipe) in &l.once {
        pass(encoder, &view, &|pass| {
            pass.set_pipeline(pipe);
            pass.set_bind_group(3, &l.thin.group, &[]);
            pass.draw(0..3, 0..1);
        });
        keep(encoder, format!("once_{name}.f16"), &picture, 0, 8);
    }
    let array = truth.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    for mask in masks() {
        let buffer = uniform(mask, 0);
        let [a, b, c] = &l.thin.views;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipes.study_layout,
            entries: &[
                tex(40, a),
                tex(41, b),
                tex(42, c),
                wgpu::BindGroupEntry {
                    binding: 43,
                    resource: buffer.as_entire_binding(),
                },
                tex(44, &array),
            ],
        });
        pass(encoder, &view, &|pass| {
            pass.set_pipeline(&pipes.study[usize::from(l.thin.planes)]);
            pass.set_bind_group(3, &group, &[]);
            pass.draw(0..3, 0..1);
        });
        keep(encoder, format!("study_{mask:03x}.f16"), &picture, 0, 8);
    }
    log::info!("shade once check: frame {at}, {w} x {h}, planes {}", l.thin.planes);
}

/// Copies the post pass's numbers, once the frame's exposure is in them.
pub(super) fn post(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, post: &wgpu::Buffer) {
    if !wanted() {
        return;
    }
    let mut state = STATE.lock();
    let Some(state) = state.as_mut().filter(|s| s.frames == frame_wanted() && !s.files.is_empty()) else {
        return;
    };
    if state.files.iter().any(|f| f.0 == "post.f32") {
        return;
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shade once check"),
        size: crate::readback::readback_size(56),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(post, 0, &buffer, 0, 56);
    state.files.push(("post.f32".into(), buffer, 56, 1));
}

fn write_files(state: &mut State) {
    if std::mem::replace(&mut state.mapped, true) {
        return;
    }
    let dir = PathBuf::from(std::env::var("AURORA_ONCE_CHECK_DIR").unwrap_or_else(|_| "once_check".into()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::error!("shade once check: {}: {e}", dir.display());
        return;
    }
    let files = std::mem::take(&mut state.files);
    let left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(files.len()));
    let picture = files.iter().find(|f| f.0.starts_with("scene"));
    let (w, h) = picture.map_or((0, 0), |f| (f.2 / 8, f.3));
    let _ = std::fs::write(dir.join("size.txt"), format!("{w} {h}"));
    for (name, buffer, row, h) in files {
        let (dir, left) = (dir.clone(), left.clone());
        let read = buffer.clone();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |done| {
            if done.is_ok()
                && let Ok(bytes) = read.slice(..).get_mapped_range()
            {
                let step = if h == 1 { row } else { padded(row) } as usize;
                let mut out = Vec::with_capacity(row as usize * h as usize);
                for y in 0..h as usize {
                    out.extend_from_slice(&bytes[y * step..y * step + row as usize]);
                }
                if let Err(e) = std::fs::write(dir.join(&name), out) {
                    log::error!("shade once check: {name}: {e}");
                }
            } else {
                log::error!("shade once check: {name} not read back");
            }
            if left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                let _ = std::fs::write(dir.join("done.txt"), "done");
                log::info!("shade once check: written to {}", dir.display());
            }
        });
    }
}

const _: fn(&Backend) = |_| ();

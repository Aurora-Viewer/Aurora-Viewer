//! Shared OpenXR frame ownership; native Vulkan or Metal image import.
use crate::pipeline_cache::CachedPipelines;
use crate::stereo_view::{Anchor, EyeView, Fov, Pose};
#[cfg(not(target_os = "macos"))]
use ash::vk::{self, Handle};
use openxr as xr;
#[cfg(not(target_os = "macos"))]
use wgpu::hal;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[cfg(target_os = "macos")]
type GraphicsApi = crate::xr_device::Metal;
#[cfg(not(target_os = "macos"))]
type GraphicsApi = xr::Vulkan;
const VIEWS: xr::ViewConfigurationType = xr::ViewConfigurationType::PRIMARY_STEREO;
/// Frames in a row the head must hold within `SETTLE_STEP` (metres per
/// frame) before the view is anchored on it (`Session::begin`).
const SETTLE_FRAMES: u32 = 8;
const SETTLE_STEP: f32 = 0.05;
/// After anchoring, a head move over `JUMP` metres in one frame during
/// `WATCH` anchors again: no one moves that fast, a runtime fixing its pose
/// does.
const JUMP: f32 = 0.4;
const WATCH: std::time::Duration = std::time::Duration::from_secs(2);

const UI_PANEL_DISTANCE_DEFAULT_M: f32 = 1.25;
const UI_PANEL_DISTANCE_MIN_M: f32 = 0.55;
const UI_PANEL_DISTANCE_MAX_M: f32 = 3.20;
const UI_PANEL_DIST_SPEED_MPS: f32 = 1.20;
const UI_PANEL_WIDTH_M: f32 = 1.65;
const UI_PANEL_HEIGHT_MIN_M: f32 = 0.65;
const UI_PANEL_HEIGHT_MAX_M: f32 = 1.45;
const CYL_SEGMENTS: usize = 64;
const CYL_VERTS: usize = CYL_SEGMENTS * 6;
const MAX_CYL_ARC_RAD: f32 = 290.0_f32.to_radians();
const MAX_UI_TEX_DIM: u32 = 6144;
const UI_CLICK_DEADZONE_PT: f32 = 28.0;
const GRAB_BAR_WIDTH_M: f32 = 0.50;
const GRAB_BAR_HEIGHT_M: f32 = 0.056;
const GRAB_BAR_GAP_M: f32 = 0.036;
const GRAB_CLICK_MAX_SECS: f32 = 0.32;
const TRIGGER_PRESS_THRESHOLD: f32 = 0.45;
const TRIGGER_RELEASE_THRESHOLD: f32 = 0.25;
const SQUEEZE_PRESS_THRESHOLD: f32 = 0.80;
const SQUEEZE_RELEASE_THRESHOLD: f32 = 0.45;
const TRIGGER_SQUEEZE_LOCKOUT: f32 = 0.20;
const STICK_DEADZONE: f32 = 0.15;
const MAX_BEAM_VERTICES: usize = 1024;

fn controller_finger_curls(trig: f32, trig_touch: bool, sqz: f32, thumb_touch: bool) -> [f32; 5] {
    let thumb = if thumb_touch {
        (0.75 + 0.25 * sqz.clamp(0.0, 1.0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let index = if trig > 0.02 {
        (0.20 + trig * 0.80).clamp(0.0, 1.0)
    } else if trig_touch {
        0.22
    } else {
        0.0
    };
    let middle = sqz.clamp(0.0, 1.0);
    let ring = (sqz * 1.05).clamp(0.0, 1.0);
    let pinky = (sqz * 1.10).clamp(0.0, 1.0);
    [thumb, index, middle, ring, pinky]
}

fn hand_joints_to_curls(joints: &[xr::HandJointLocation; xr::HAND_JOINT_COUNT]) -> Option<[f32; 5]> {
    let valid_pos = xr::SpaceLocationFlags::POSITION_VALID;
    let mut curls = [0.0f32; 5];
    let mut valid_fingers = 0usize;

    let chain_curl = |indices: &[usize], min_rad: f32, max_rad: f32| -> Option<f32> {
        if !indices.iter().all(|&j| joints[j].location_flags.contains(valid_pos)) {
            return None;
        }
        let mut dirs = Vec::with_capacity(indices.len() - 1);
        for pair in indices.windows(2) {
            let p0 = joints[pair[0]].pose.position;
            let p1 = joints[pair[1]].pose.position;
            let v = glam::Vec3::new(p1.x - p0.x, p1.y - p0.y, p1.z - p0.z).try_normalize()?;
            dirs.push(v);
        }
        let bend: f32 = dirs.windows(2).map(|w| w[0].angle_between(w[1])).sum();
        Some(((bend - min_rad) / (max_rad - min_rad)).clamp(0.0, 1.0))
    };

    if let Some(c) = chain_curl(&[2, 3, 4, 5], 0.15, 1.35) {
        curls[0] = c;
        valid_fingers += 1;
    }
    let fingers: [(usize, [usize; 5]); 4] = [
        (1, [6, 7, 8, 9, 10]),
        (2, [11, 12, 13, 14, 15]),
        (3, [16, 17, 18, 19, 20]),
        (4, [21, 22, 23, 24, 25]),
    ];
    for (i, idx5) in fingers {
        let curl = chain_curl(&idx5, 0.25, 3.25).or_else(|| chain_curl(&idx5[1..], 0.15, 2.15));
        if let Some(c) = curl {
            curls[i] = c;
            valid_fingers += 1;
        }
    }
    (valid_fingers >= 3).then_some(curls)
}

#[allow(clippy::too_many_arguments)]
fn update_hand_buttons(
    active_hand: &mut usize,
    trigger_latched: &mut [bool; 2],
    squeeze_latched: &mut [bool; 2],
    prev_primary_btn: &mut [bool; 2],
    trig: [f32; 2],
    sqz: [f32; 2],
    has_ray: [bool; 2],
    primary_btn_down: [bool; 2],
    focused: bool,
) -> (bool, bool) {
    let prev_trig = *trigger_latched;
    let prev_sqz = *squeeze_latched;
    let prev_pbtn = *prev_primary_btn;
    *prev_primary_btn = primary_btn_down;

    for idx in 0..2 {
        if !trigger_latched[idx] && trig[idx] > TRIGGER_PRESS_THRESHOLD {
            trigger_latched[idx] = true;
        } else if trigger_latched[idx] && trig[idx] < TRIGGER_RELEASE_THRESHOLD {
            trigger_latched[idx] = false;
        }

        if !squeeze_latched[idx] && sqz[idx] > SQUEEZE_PRESS_THRESHOLD && !trigger_latched[idx] && trig[idx] < TRIGGER_SQUEEZE_LOCKOUT {
            squeeze_latched[idx] = true;
        } else if squeeze_latched[idx] && sqz[idx] < SQUEEZE_RELEASE_THRESHOLD {
            squeeze_latched[idx] = false;
        }
    }

    let trig_edge = [trigger_latched[0] && !prev_trig[0], trigger_latched[1] && !prev_trig[1]];
    let sqz_edge = [squeeze_latched[0] && !prev_sqz[0], squeeze_latched[1] && !prev_sqz[1]];
    let pbtn_edge = [primary_btn_down[0] && !prev_pbtn[0], primary_btn_down[1] && !prev_pbtn[1]];

    if (trig_edge[1] || pbtn_edge[1]) && has_ray[1] {
        *active_hand = 1;
    } else if (trig_edge[0] || pbtn_edge[0]) && has_ray[0] {
        *active_hand = 0;
    } else if sqz_edge[1] && has_ray[1] {
        *active_hand = 1;
    } else if sqz_edge[0] && has_ray[0] {
        *active_hand = 0;
    } else if !has_ray[*active_hand] {
        if has_ray[1] {
            *active_hand = 1;
        } else if has_ray[0] {
            *active_hand = 0;
        }
    }

    let ctrl_primary_down = focused && (trigger_latched[*active_hand] || primary_btn_down[*active_hand]);
    let ctrl_secondary_down =
        focused && squeeze_latched[*active_hand] && !ctrl_primary_down && trig[*active_hand] < TRIGGER_SQUEEZE_LOCKOUT;
    (ctrl_primary_down, ctrl_secondary_down)
}

#[derive(Debug, Clone, Copy)]
enum GrabMode {
    None,
    Holding {
        hand: usize,
        started: std::time::Instant,
        moved: bool,
        ray_dist: f32,
        bar_to_panel_local: glam::Vec2,
    },
    Latched {
        hand: usize,
    },
}

/// Adaptive velocity-based VR laser smoother (1-Euro-style).
/// Applies strong smoothing when holding steady over a button to eliminate hand tremor
/// and trigger-pull twitch, while staying snappy during fast wrist movements.
#[derive(Debug, Clone, Default)]
pub(crate) struct LaserSmoother {
    initialized: bool,
    smoothed_pos: glam::Vec3,
    smoothed_dir: glam::Vec3,
    smoothed_speed: f32,
    click_anchor: Option<[f32; 2]>,
    dragging: bool,
}

impl LaserSmoother {
    pub fn update_ray(&mut self, raw_pos: glam::Vec3, raw_dir: glam::Vec3, dt: f32) -> (glam::Vec3, glam::Vec3) {
        let dir = raw_dir.normalize_or_zero();
        if !self.initialized || dir.length_squared() < 0.5 {
            self.initialized = true;
            self.smoothed_pos = raw_pos;
            self.smoothed_dir = if dir.length_squared() > 0.5 { dir } else { glam::Vec3::NEG_Z };
            self.smoothed_speed = 0.0;
            return (self.smoothed_pos, self.smoothed_dir);
        }

        let dt = dt.clamp(0.002, 0.05);
        // Low-pass filter angular speed so a single-frame tremor spike doesn't blow past the threshold.
        let angle = self.smoothed_dir.dot(dir).clamp(-1.0, 1.0).acos();
        let inst_speed = angle / dt;
        let speed_alpha = (dt / (0.12 + dt)).clamp(0.05, 0.5);
        self.smoothed_speed = self.smoothed_speed * (1.0 - speed_alpha) + inst_speed * speed_alpha;

        let pos_tau = 1.0 / (std::f32::consts::TAU * 30.0);
        let pos_alpha = (dt / (pos_tau + dt)).clamp(0.45, 0.92);

        // Adaptive cutoff: responsive fine aim when steady, very snappy on fast swings.
        let cutoff_hz = (6.5 + self.smoothed_speed * 6.0).clamp(6.5, 32.0);
        let tau = 1.0 / (std::f32::consts::TAU * cutoff_hz);
        let dir_alpha = (dt / (tau + dt)).clamp(0.18, 0.88);

        self.smoothed_pos = self.smoothed_pos.lerp(raw_pos, pos_alpha);
        self.smoothed_dir = self.smoothed_dir.lerp(dir, dir_alpha).normalize_or_zero();
        if self.smoothed_dir.length_squared() < 0.5 {
            self.smoothed_dir = dir;
        }
        (self.smoothed_pos, self.smoothed_dir)
    }

    /// Stabilizes 2D UI clicks during trigger squeeze: locks the pointer at the press location
    /// until the user deliberately moves beyond `drag_deadzone_pt` (so buttons/popups never slip off
    /// due to finger torque, while sliders and scrollbars still drag smoothly).
    pub fn stabilize_ui_point(&mut self, raw_pt: [f32; 2], pressed: bool, drag_deadzone_pt: f32) -> [f32; 2] {
        if pressed {
            match self.click_anchor {
                None => {
                    self.click_anchor = Some(raw_pt);
                    self.dragging = false;
                    raw_pt
                }
                Some(anchor) => {
                    if self.dragging {
                        raw_pt
                    } else {
                        let dx = raw_pt[0] - anchor[0];
                        let dy = raw_pt[1] - anchor[1];
                        if (dx * dx + dy * dy).sqrt() > drag_deadzone_pt {
                            self.dragging = true;
                            raw_pt
                        } else {
                            anchor
                        }
                    }
                }
            }
        } else {
            let release_pt = if !self.dragging {
                self.click_anchor.unwrap_or(raw_pt)
            } else {
                raw_pt
            };
            self.click_anchor = None;
            self.dragging = false;
            release_pt
        }
    }

    pub fn reset_click(&mut self) {
        self.click_anchor = None;
        self.dragging = false;
    }
}

#[derive(Debug, Clone, Copy)]
struct VrHandLaser {
    origin: glam::Vec3,
    dir: glam::Vec3,
    length: f32,
    hit_point: Option<glam::Vec3>,
    on_panel: bool,
    interactive: bool,
    active: bool,
    pressed: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct OverlayUniform {
    view_proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct OverlayQuadVert {
    pos: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct OverlayColorVert {
    pos: [f32; 3],
    color: [f32; 4],
}

const VR_UI_QUAD_WGSL: &str = r#"
struct CameraUniform {
    view_proj: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> cam: CameraUniform;
@group(1) @binding(0) var ui_tex: texture_2d<f32>;
@group(1) @binding(1) var ui_samp: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn vs(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>) -> VsOut {
    var out: VsOut;
    out.clip_pos = cam.view_proj * vec4<f32>(pos, 1.0);
    out.uv = uv;
    return out;
}

@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(ui_tex, ui_samp, in.uv);
    if (c.a <= 0.001) {
        discard;
    }
    return c;
}
"#;

const VR_UI_BEAM_WGSL: &str = r#"
struct CameraUniform {
    view_proj: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> cam: CameraUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex fn vs(@location(0) pos: vec3<f32>, @location(1) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.clip_pos = cam.view_proj * vec4<f32>(pos, 1.0);
    out.color = color;
    return out;
}

@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

const VR_UI_MIP_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var out: VsOut;
    out.pos = vec4<f32>(p[i], 0.0, 1.0);
    out.uv = vec2<f32>(p[i].x * 0.5 + 0.5, 0.5 - p[i].y * 0.5);
    return out;
}

@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(src_tex, src_samp, in.uv);
}
"#;

pub(crate) struct Eyes {
    pub cameras: [EyeView; 2],
    pub head_rotation: Option<glam::Quat>,
    pub head_world_rotation: Option<glam::Quat>,
    pub head_position: glam::Vec3,
    pub hands: [Option<crate::TrackedHand>; 2],
    pub reference_changed: bool,
    pub textures: [wgpu::Texture; 2],
    pub ui_input: crate::VrUiInput,
}

struct UiActions {
    set: xr::ActionSet,
    hands: [xr::Path; 2],
    aim_pose: xr::Action<xr::Posef>,
    aim_spaces: [xr::Space; 2],
    grip_pose: xr::Action<xr::Posef>,
    grip_spaces: [xr::Space; 2],
    trigger: xr::Action<f32>,
    trigger_touch: xr::Action<bool>,
    squeeze: xr::Action<f32>,
    thumb_touch: xr::Action<bool>,
    thumbstick: xr::Action<xr::Vector2f>,
    toggle_ui: xr::Action<bool>,
    recenter_ui: xr::Action<bool>,
    primary_btn: xr::Action<bool>,
}

struct VrUiOverlay {
    quad_pipeline: wgpu::RenderPipeline,
    beam_pipeline: wgpu::RenderPipeline,
    mip_pipeline: wgpu::RenderPipeline,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mip_sampler: wgpu::Sampler,
    cam_ubs: [wgpu::Buffer; 2],
    cam_bgs: [wgpu::BindGroup; 2],
    world_cam_ubs: [wgpu::Buffer; 2],
    world_cam_bgs: [wgpu::BindGroup; 2],
    quad_vb: wgpu::Buffer,
    beam_vbs: [wgpu::Buffer; 2],
    tag_vbs: [wgpu::Buffer; 2],
    world_overlay_vb: wgpu::Buffer,
}

impl VrUiOverlay {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let cam_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("XR VR UI overlay camera layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("XR VR UI overlay texture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("XR VR UI quad"),
            source: wgpu::ShaderSource::Wgsl(VR_UI_QUAD_WGSL.into()),
        });
        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("XR VR UI quad pipeline layout"),
            bind_group_layouts: &[Some(&cam_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let quad_pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("XR VR UI quad pipeline"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayQuadVert>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    // egui-wgpu renders premultiplied alpha into the offscreen UI texture.
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let beam_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("XR VR UI laser beams"),
            source: wgpu::ShaderSource::Wgsl(VR_UI_BEAM_WGSL.into()),
        });
        let beam_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("XR VR UI beam pipeline layout"),
            bind_group_layouts: &[Some(&cam_layout)],
            immediate_size: 0,
        });
        let beam_pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("XR VR UI beam pipeline"),
            layout: Some(&beam_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &beam_shader,
                entry_point: Some("vs"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayColorVert>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &beam_shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let mip_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("XR VR UI mip"),
            source: wgpu::ShaderSource::Wgsl(VR_UI_MIP_WGSL.into()),
        });
        let mip_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("XR VR UI mip pipeline layout"),
            bind_group_layouts: &[Some(&tex_layout)],
            immediate_size: 0,
        });
        let mip_pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: Some("XR VR UI mip pipeline"),
            layout: Some(&mip_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &mip_shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &mip_shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("XR VR UI overlay sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("XR VR UI mip sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            anisotropy_clamp: 1,
            ..Default::default()
        });

        let make_cam_ub = |idx: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(if idx == 0 {
                    "XR VR UI cam uniform L"
                } else {
                    "XR VR UI cam uniform R"
                }),
                size: std::mem::size_of::<OverlayUniform>() as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let cam_ubs = [make_cam_ub(0), make_cam_ub(1)];
        let cam_bgs = std::array::from_fn(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(if i == 0 { "XR VR UI cam bg L" } else { "XR VR UI cam bg R" }),
                layout: &cam_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cam_ubs[i].as_entire_binding(),
                }],
            })
        });
        let world_cam_ubs = [
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("XR VR world cam uniform L"),
                size: std::mem::size_of::<OverlayUniform>() as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("XR VR world cam uniform R"),
                size: std::mem::size_of::<OverlayUniform>() as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        ];
        let world_cam_bgs = std::array::from_fn(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(if i == 0 { "XR VR world cam bg L" } else { "XR VR world cam bg R" }),
                layout: &cam_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: world_cam_ubs[i].as_entire_binding(),
                }],
            })
        });
        let quad_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("XR VR UI cylinder vb"),
            size: (CYL_VERTS * std::mem::size_of::<OverlayQuadVert>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let make_beam_vb = |idx: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(if idx == 0 { "XR VR UI beam vb L" } else { "XR VR UI beam vb R" }),
                size: (MAX_BEAM_VERTICES * std::mem::size_of::<OverlayColorVert>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let beam_vbs = [make_beam_vb(0), make_beam_vb(1)];
        let make_tag_vb = |idx: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(if idx == 0 { "XR VR name tag vb L" } else { "XR VR name tag vb R" }),
                size: (crate::vr_control::MAX_VR_NAME_TAGS * 6 * std::mem::size_of::<OverlayQuadVert>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let tag_vbs = [make_tag_vb(0), make_tag_vb(1)];
        const _: () = assert!(std::mem::size_of::<crate::VrWorldVert>() == std::mem::size_of::<OverlayColorVert>());
        let world_overlay_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("XR VR world overlay vb"),
            size: (crate::vr_control::MAX_WORLD_OVERLAY_VERTS * std::mem::size_of::<crate::VrWorldVert>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            quad_pipeline,
            beam_pipeline,
            mip_pipeline,
            tex_layout,
            sampler,
            mip_sampler,
            cam_ubs,
            cam_bgs,
            world_cam_ubs,
            world_cam_bgs,
            quad_vb,
            beam_vbs,
            tag_vbs,
            world_overlay_vb,
        }
    }

    fn create_tex_bind_group(&self, device: &wgpu::Device, ui_tex: &wgpu::Texture) -> wgpu::BindGroup {
        let view = ui_tex.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("XR VR UI overlay tex bg"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn create_mip_bind_groups(&self, device: &wgpu::Device, ui_tex: &wgpu::Texture, mip_levels: u32) -> Vec<wgpu::BindGroup> {
        (0..mip_levels.saturating_sub(1))
            .map(|level| {
                let view = ui_tex.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("XR VR UI mip bg"),
                    layout: &self.tex_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.mip_sampler),
                        },
                    ],
                })
            })
            .collect()
    }
}

pub(crate) struct Session {
    session: xr::Session<GraphicsApi>,
    waiter: xr::FrameWaiter,
    stream: xr::FrameStream<GraphicsApi>,
    local: xr::Space,
    head: xr::Space,
    swaps: Vec<xr::Swapchain<GraphicsApi>>,
    images: Vec<Vec<wgpu::Texture>>,
    pub width: u32,
    pub height: u32,
    pub default_resolution: [u32; 2],
    running: bool,
    pub focused: bool,
    anchor: Option<Anchor>,
    rig_revision: Option<u64>,
    /// Tracked head positions seen in a row, still within `SETTLE_STEP` of
    /// each other, before anchoring; then, for `WATCH`, the last one and
    /// when the anchor was taken (a jump means the pose it used was a
    /// placeholder).
    settle: (u32, Option<glam::Vec3>),
    anchored: Option<(std::time::Instant, glam::Vec3)>,
    frame: Option<(xr::Time, Vec<xr::View>, [glam::Mat4; 2], [EyeView; 2])>,
    started: Option<std::time::Instant>,
    requested_stop: bool,
    stop_wanted: bool,
    /// Display-encoded eyes in the viewer's format. Submission copies the
    /// bytes to sRGB images or converts them to linear colour for UNORM.
    staging: Option<[wgpu::Texture; 2]>,
    submission: Option<crate::vr_mirror::HeadsetGrade>,
    /// The swapchain image acquired for each eye in `begin`.
    acquired: [usize; 2],
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// The runtime is going away (`runtime_gone`): set when `begin` ends
    /// the session for that reason.
    pub runtime_lost: bool,
    actions: Option<UiActions>,
    hand_trackers: [Option<xr::HandTracker>; 2],
    ui_visible: bool,
    ui_panel_pose: Option<xr::Posef>,
    ui_panel_distance_m: f32,
    ui_panel_width_m: f32,
    ui_panel_height_m: f32,
    ui_cyl_arc_rad: f32,
    ui_cyl_height_m: f32,
    ui_grab: GrabMode,
    ui_grab_hovered: bool,
    prev_primary_down: bool,
    active_hand: usize,
    trigger_latched: [bool; 2],
    squeeze_latched: [bool; 2],
    prev_primary_btn: [bool; 2],
    prev_toggle_btn: bool,
    prev_recenter_btn: bool,
    ui_seq: u64,
    ui_format: wgpu::TextureFormat,
    ui_tex: Option<wgpu::Texture>,
    ui_overlay: VrUiOverlay,
    ui_overlay_bg: Option<wgpu::BindGroup>,
    tag_tex: Option<wgpu::Texture>,
    tag_bg: Option<wgpu::BindGroup>,
    tag_size: [u32; 2],
    ui_mip_levels: u32,
    ui_mip_bgs: Vec<wgpu::BindGroup>,
    ui_mip_dst_views: Vec<wgpu::TextureView>,
    ui_size: [u32; 2],
    ui_native_size: [u32; 2],
    pending_toggle_req: bool,
    pending_recenter_req: bool,
    pending_show_req: bool,
    hand_smoothers: [LaserSmoother; 2],
    hand_lasers: [Option<VrHandLaser>; 2],
    hand_press_seq: [u64; 2],
    hand_press_uv: [Option<[f32; 2]>; 2],
    last_frame_at: Option<std::time::Instant>,
}

/// Whether an OpenXR call failed because the runtime itself is gone (closed
/// by the user, or crashed), not only the session.
fn runtime_gone(result: xr::sys::Result) -> bool {
    matches!(
        result,
        xr::sys::Result::ERROR_INSTANCE_LOST | xr::sys::Result::ERROR_RUNTIME_FAILURE
    )
}

/// Between VR sessions: whether the runtime announced it is going away
/// (SteamVR closed by the user). The events of an ended session left in the
/// queue are dropped; nothing else reads the queue while no session runs.
///
/// The runtime ends the viewer's process a few seconds later if the
/// instance is still open then (SteamVR does, exit code 0): the caller lets
/// it go at once (`Renderer::vr_runtime_lost`).
pub(crate) fn runtime_leaving(instance: &xr::Instance) -> bool {
    let mut buffer = xr::EventDataBuffer::new();
    loop {
        match instance.poll_event(&mut buffer) {
            Ok(Some(xr::Event::InstanceLossPending(_))) => return true,
            Ok(Some(_)) => {}
            Ok(None) => return false,
            Err(e) => return runtime_gone(e),
        }
    }
}

fn head_tracked(flags: xr::SpaceLocationFlags) -> bool {
    flags.contains(
        xr::SpaceLocationFlags::POSITION_VALID
            | xr::SpaceLocationFlags::ORIENTATION_VALID
            | xr::SpaceLocationFlags::POSITION_TRACKED
            | xr::SpaceLocationFlags::ORIENTATION_TRACKED,
    )
}

pub(crate) fn default_resolution(instance: &xr::Instance, system: xr::SystemId, device_limit: u32) -> Option<[u32; 2]> {
    let views = instance.enumerate_view_configuration_views(system, VIEWS).ok()?;
    let [left, right] = views.as_slice() else { return None };
    let size = eye_resolution(None, left, right, device_limit);
    (size[0] != 0 && size[1] != 0).then_some(size)
}

fn eye_resolution(
    resolution: Option<[u32; 2]>,
    left: &xr::ViewConfigurationView,
    right: &xr::ViewConfigurationView,
    device_limit: u32,
) -> [u32; 2] {
    let [width, height] = resolution.map_or_else(
        || {
            [
                left.recommended_image_rect_width.max(right.recommended_image_rect_width),
                left.recommended_image_rect_height.max(right.recommended_image_rect_height),
            ]
        },
        |size| size.map(|n| n.clamp(256, 8192)),
    );
    [
        width
            .min(left.max_image_rect_width)
            .min(right.max_image_rect_width)
            .min(device_limit),
        height
            .min(left.max_image_rect_height)
            .min(right.max_image_rect_height)
            .min(device_limit),
    ]
}

fn import_swapchain_images(
    device: &wgpu::Device,
    swap: &xr::Swapchain<GraphicsApi>,
    tex_format: wgpu::TextureFormat,
    size: wgpu::Extent3d,
    eye_usage: wgpu::TextureUsages,
    needs_dst: bool,
    label: &'static str,
) -> Result<Vec<wgpu::Texture>> {
    let desc = wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: tex_format,
        usage: eye_usage,
        view_formats: &[],
    };
    let mut imported = Vec::new();
    for image in swap.enumerate_images()? {
        #[cfg(not(target_os = "macos"))]
        {
            // SAFETY: The session retains the live compatible Vulkan device.
            let h = unsafe { device.as_hal::<hal::api::Vulkan>() }.ok_or("Not Vulkan")?;
            let hd = hal::TextureDescriptor {
                label: desc.label,
                size: desc.size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: desc.dimension,
                format: tex_format,
                usage: wgpu::TextureUses::COLOR_TARGET
                    | wgpu::TextureUses::COPY_SRC
                    | wgpu::TextureUses::RESOURCE
                    | if needs_dst {
                        wgpu::TextureUses::COPY_DST
                    } else {
                        wgpu::TextureUses::empty()
                    },
                memory_flags: hal::MemoryFlags::empty(),
                view_formats: vec![],
            };
            // SAFETY: This runtime-owned image belongs to the bound device and matches hd.
            // External memory and no-op destruction retain ownership in OpenXR. The
            // imported wrappers are destroyed before the swapchains in Drop below.
            let raw = unsafe {
                h.texture_from_raw(
                    vk::Image::from_raw(image),
                    &hd,
                    Some(Box::new(|| {})),
                    hal::vulkan::TextureMemory::External,
                )
            };
            // SAFETY: Raw image and descriptor agree; initial content may be discarded.
            imported.push(unsafe { device.create_texture_from_hal::<hal::api::Vulkan>(raw, &desc, wgpu::TextureUses::UNINITIALIZED) });
        }
        #[cfg(target_os = "macos")]
        imported.push(crate::xr_device::import_texture(device, image, &desc)?);
    }
    Ok(imported)
}

fn setup_ui_actions(instance: &xr::Instance, session: &xr::Session<GraphicsApi>) -> Result<UiActions> {
    let set = instance.create_action_set("aurora_vr_ui", "Aurora VR Interface", 0)?;
    let left = instance.string_to_path("/user/hand/left")?;
    let right = instance.string_to_path("/user/hand/right")?;
    let hands = [left, right];

    let aim_pose = set.create_action::<xr::Posef>("aim_pose", "Controller Aim", &hands)?;
    let grip_pose = set.create_action::<xr::Posef>("grip_pose", "Controller Grip", &hands)?;
    let trigger = set.create_action::<f32>("ui_trigger", "Select / Click", &hands)?;
    let trigger_touch = set.create_action::<bool>("ui_trigger_touch", "Index Touch", &hands)?;
    let squeeze = set.create_action::<f32>("ui_squeeze", "Right Click", &hands)?;
    let thumb_touch = set.create_action::<bool>("ui_thumb_touch", "Thumb Touch", &hands)?;
    let thumbstick = set.create_action::<xr::Vector2f>("ui_scroll", "Move / Turn / Scroll", &hands)?;
    let toggle_ui = set.create_action::<bool>("toggle_ui", "Toggle Menu", &[])?;
    let recenter_ui = set.create_action::<bool>("recenter_ui", "Recenter Menu", &[])?;
    let primary_btn = set.create_action::<bool>("ui_primary_btn", "Alternate Select", &hands)?;

    #[derive(Clone, Copy)]
    enum BindKind {
        Aim,
        Grip,
        Trigger,
        TriggerTouch,
        Squeeze,
        ThumbTouch,
        Thumbstick,
        ToggleUi,
        RecenterUi,
        PrimaryBtn,
    }

    let suggest = |profile: &str, entries: &[(&str, BindKind)]| -> bool {
        let Ok(profile_path) = instance.string_to_path(profile) else {
            return false;
        };
        let mut bindings = Vec::new();
        for &(path_str, kind) in entries {
            let Ok(path) = instance.string_to_path(path_str) else {
                continue;
            };
            let b = match kind {
                BindKind::Aim => xr::Binding::new(&aim_pose, path),
                BindKind::Grip => xr::Binding::new(&grip_pose, path),
                BindKind::Trigger => xr::Binding::new(&trigger, path),
                BindKind::TriggerTouch => xr::Binding::new(&trigger_touch, path),
                BindKind::Squeeze => xr::Binding::new(&squeeze, path),
                BindKind::ThumbTouch => xr::Binding::new(&thumb_touch, path),
                BindKind::Thumbstick => xr::Binding::new(&thumbstick, path),
                BindKind::ToggleUi => xr::Binding::new(&toggle_ui, path),
                BindKind::RecenterUi => xr::Binding::new(&recenter_ui, path),
                BindKind::PrimaryBtn => xr::Binding::new(&primary_btn, path),
            };
            bindings.push(b);
        }
        if let Err(err) = instance.suggest_interaction_profile_bindings(profile_path, &bindings) {
            log::debug!("OpenXR profile {profile} skipped: {err}");
            false
        } else {
            log::info!("OpenXR UI bindings registered for {profile}");
            true
        }
    };

    let suggest_with_fallback = |profile: &str, preferred: &[(&str, BindKind)], fallback: &[(&str, BindKind)]| {
        if !suggest(profile, preferred) {
            let _ = suggest(profile, fallback);
        }
    };

    let touch_and_frame = [
        ("/user/hand/left/input/aim/pose", BindKind::Aim),
        ("/user/hand/right/input/aim/pose", BindKind::Aim),
        ("/user/hand/left/input/grip/pose", BindKind::Grip),
        ("/user/hand/right/input/grip/pose", BindKind::Grip),
        ("/user/hand/left/input/trigger/value", BindKind::Trigger),
        ("/user/hand/right/input/trigger/value", BindKind::Trigger),
        ("/user/hand/left/input/trigger/touch", BindKind::TriggerTouch),
        ("/user/hand/right/input/trigger/touch", BindKind::TriggerTouch),
        ("/user/hand/left/input/squeeze/value", BindKind::Squeeze),
        ("/user/hand/right/input/squeeze/value", BindKind::Squeeze),
        ("/user/hand/left/input/thumbstick", BindKind::Thumbstick),
        ("/user/hand/right/input/thumbstick", BindKind::Thumbstick),
        ("/user/hand/left/input/thumbstick/touch", BindKind::ThumbTouch),
        ("/user/hand/right/input/thumbstick/touch", BindKind::ThumbTouch),
        ("/user/hand/right/input/a/touch", BindKind::ThumbTouch),
        ("/user/hand/right/input/b/touch", BindKind::ThumbTouch),
        ("/user/hand/left/input/x/touch", BindKind::ThumbTouch),
        ("/user/hand/left/input/y/touch", BindKind::ThumbTouch),
        ("/user/hand/right/input/a/click", BindKind::PrimaryBtn),
        ("/user/hand/right/input/b/click", BindKind::ToggleUi),
        ("/user/hand/left/input/x/click", BindKind::RecenterUi),
        ("/user/hand/left/input/y/click", BindKind::ToggleUi),
    ];
    let mut meta_touch_bindings = touch_and_frame.to_vec();
    meta_touch_bindings.push(("/user/hand/left/input/menu/click", BindKind::ToggleUi));
    meta_touch_bindings.push(("/user/hand/left/input/thumbrest/touch", BindKind::ThumbTouch));
    meta_touch_bindings.push(("/user/hand/right/input/thumbrest/touch", BindKind::ThumbTouch));

    // Meta Quest 3 / Quest 3S (Touch Plus), Touch Pro, and Quest compatibility profile.
    suggest_with_fallback(
        "/interaction_profiles/meta/touch_controller_plus",
        &meta_touch_bindings,
        &touch_and_frame,
    );
    suggest_with_fallback(
        "/interaction_profiles/facebook/touch_controller_pro",
        &meta_touch_bindings,
        &touch_and_frame,
    );
    suggest_with_fallback(
        "/interaction_profiles/oculus/touch_controller",
        &meta_touch_bindings,
        &touch_and_frame,
    );
    // Valve Steam Frame
    suggest("/interaction_profiles/valve/frame_controller_valve", &touch_and_frame);
    suggest(
        "/interaction_profiles/valve/index_controller",
        &[
            ("/user/hand/left/input/aim/pose", BindKind::Aim),
            ("/user/hand/right/input/aim/pose", BindKind::Aim),
            ("/user/hand/left/input/grip/pose", BindKind::Grip),
            ("/user/hand/right/input/grip/pose", BindKind::Grip),
            ("/user/hand/left/input/trigger/value", BindKind::Trigger),
            ("/user/hand/right/input/trigger/value", BindKind::Trigger),
            ("/user/hand/left/input/trigger/touch", BindKind::TriggerTouch),
            ("/user/hand/right/input/trigger/touch", BindKind::TriggerTouch),
            ("/user/hand/left/input/squeeze/value", BindKind::Squeeze),
            ("/user/hand/right/input/squeeze/value", BindKind::Squeeze),
            ("/user/hand/left/input/thumbstick", BindKind::Thumbstick),
            ("/user/hand/right/input/thumbstick", BindKind::Thumbstick),
            ("/user/hand/left/input/thumbstick/touch", BindKind::ThumbTouch),
            ("/user/hand/right/input/thumbstick/touch", BindKind::ThumbTouch),
            ("/user/hand/right/input/a/touch", BindKind::ThumbTouch),
            ("/user/hand/right/input/b/touch", BindKind::ThumbTouch),
            ("/user/hand/left/input/a/touch", BindKind::ThumbTouch),
            ("/user/hand/left/input/b/touch", BindKind::ThumbTouch),
            ("/user/hand/right/input/a/click", BindKind::PrimaryBtn),
            ("/user/hand/right/input/b/click", BindKind::ToggleUi),
            ("/user/hand/left/input/a/click", BindKind::RecenterUi),
            ("/user/hand/left/input/b/click", BindKind::ToggleUi),
        ],
    );
    suggest(
        "/interaction_profiles/htc/vive_controller",
        &[
            ("/user/hand/left/input/aim/pose", BindKind::Aim),
            ("/user/hand/right/input/aim/pose", BindKind::Aim),
            ("/user/hand/left/input/grip/pose", BindKind::Grip),
            ("/user/hand/right/input/grip/pose", BindKind::Grip),
            ("/user/hand/left/input/trigger/value", BindKind::Trigger),
            ("/user/hand/right/input/trigger/value", BindKind::Trigger),
            ("/user/hand/left/input/menu/click", BindKind::ToggleUi),
            ("/user/hand/right/input/menu/click", BindKind::ToggleUi),
            ("/user/hand/left/input/trackpad", BindKind::Thumbstick),
            ("/user/hand/right/input/trackpad", BindKind::Thumbstick),
        ],
    );
    suggest(
        "/interaction_profiles/khr/generic_controller",
        &[
            ("/user/hand/left/input/aim/pose", BindKind::Aim),
            ("/user/hand/right/input/aim/pose", BindKind::Aim),
            ("/user/hand/left/input/grip/pose", BindKind::Grip),
            ("/user/hand/right/input/grip/pose", BindKind::Grip),
            ("/user/hand/left/input/trigger/value", BindKind::Trigger),
            ("/user/hand/right/input/trigger/value", BindKind::Trigger),
            ("/user/hand/left/input/squeeze/value", BindKind::Squeeze),
            ("/user/hand/right/input/squeeze/value", BindKind::Squeeze),
            ("/user/hand/left/input/thumbstick", BindKind::Thumbstick),
            ("/user/hand/right/input/thumbstick", BindKind::Thumbstick),
            ("/user/hand/right/input/primary/click", BindKind::PrimaryBtn),
            ("/user/hand/right/input/secondary/click", BindKind::ToggleUi),
            ("/user/hand/left/input/primary/click", BindKind::RecenterUi),
            ("/user/hand/left/input/secondary/click", BindKind::ToggleUi),
        ],
    );
    suggest(
        "/interaction_profiles/khr/simple_controller",
        &[
            ("/user/hand/left/input/aim/pose", BindKind::Aim),
            ("/user/hand/right/input/aim/pose", BindKind::Aim),
            ("/user/hand/left/input/grip/pose", BindKind::Grip),
            ("/user/hand/right/input/grip/pose", BindKind::Grip),
            ("/user/hand/left/input/select/click", BindKind::PrimaryBtn),
            ("/user/hand/right/input/select/click", BindKind::PrimaryBtn),
            ("/user/hand/left/input/menu/click", BindKind::ToggleUi),
            ("/user/hand/right/input/menu/click", BindKind::ToggleUi),
        ],
    );

    session.attach_action_sets(&[&set])?;
    let aim_left = aim_pose.create_space(session, left, xr::Posef::IDENTITY)?;
    let aim_right = aim_pose.create_space(session, right, xr::Posef::IDENTITY)?;
    let grip_left = grip_pose.create_space(session, left, xr::Posef::IDENTITY)?;
    let grip_right = grip_pose.create_space(session, right, xr::Posef::IDENTITY)?;

    Ok(UiActions {
        set,
        hands,
        aim_pose,
        aim_spaces: [aim_left, aim_right],
        grip_pose,
        grip_spaces: [grip_left, grip_right],
        trigger,
        trigger_touch,
        squeeze,
        thumb_touch,
        thumbstick,
        toggle_ui,
        recenter_ui,
        primary_btn,
    })
}

fn compute_panel_pose(head: xr::Posef, distance_m: f32) -> xr::Posef {
    let head_rot = glam::Quat::from_xyzw(head.orientation.x, head.orientation.y, head.orientation.z, head.orientation.w);
    let raw_fwd = head_rot * glam::Vec3::NEG_Z;
    let mut horiz = glam::Vec3::new(raw_fwd.x, 0.0, raw_fwd.z);
    if horiz.length_squared() < 1e-6 {
        horiz = glam::Vec3::NEG_Z;
    } else {
        horiz = horiz.normalize();
    }
    let pos = glam::Vec3::new(head.position.x, head.position.y, head.position.z) + horiz * distance_m + glam::Vec3::new(0.0, -0.04, 0.0);
    // Panel local +Z points back toward the viewer (-horiz); local +Y stays world +Y.
    let yaw = horiz.x.atan2(-horiz.z);
    let rot = glam::Quat::from_rotation_y(-yaw);
    xr::Posef {
        orientation: xr::Quaternionf {
            x: rot.x,
            y: rot.y,
            z: rot.z,
            w: rot.w,
        },
        position: xr::Vector3f {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
    }
}

fn ray_quad_uv_dist(ray_origin: glam::Vec3, ray_dir: glam::Vec3, panel_pose: Pose, width_m: f32, height_m: f32) -> Option<([f32; 2], f32)> {
    if width_m <= 0.0 || height_m <= 0.0 || ray_dir.length_squared() < 1e-8 {
        return None;
    }
    let dir = ray_dir.normalize();
    let normal = panel_pose.orientation * glam::Vec3::Z;
    let denom = dir.dot(normal);
    if denom.abs() < 1e-4 {
        return None;
    }
    let t = (panel_pose.position - ray_origin).dot(normal) / denom;
    if !(0.05..=12.0).contains(&t) {
        return None;
    }
    let hit = ray_origin + dir * t;
    let d = hit - panel_pose.position;
    let right = panel_pose.orientation * glam::Vec3::X;
    let up = panel_pose.orientation * glam::Vec3::Y;
    let uv_x = 0.5 + d.dot(right) / width_m;
    let uv_y = 0.5 - d.dot(up) / height_m;
    ((0.0..=1.0).contains(&uv_x) && (0.0..=1.0).contains(&uv_y)).then_some(([uv_x, uv_y], t))
}

#[cfg(test)]
fn ray_quad_uv(ray_origin: glam::Vec3, ray_dir: glam::Vec3, panel_pose: Pose, width_m: f32, height_m: f32) -> Option<[f32; 2]> {
    ray_quad_uv_dist(ray_origin, ray_dir, panel_pose, width_m, height_m).map(|(uv, _)| uv)
}

fn pose_to_xr(p: Pose) -> xr::Posef {
    let q = p.orientation.normalize();
    xr::Posef {
        orientation: xr::Quaternionf {
            x: q.x,
            y: q.y,
            z: q.z,
            w: q.w,
        },
        position: xr::Vector3f {
            x: p.position.x,
            y: p.position.y,
            z: p.position.z,
        },
    }
}

fn face_head_rotation(panel_pos: glam::Vec3, head_pos: glam::Vec3) -> glam::Quat {
    let to_head = head_pos - panel_pos;
    let mut horiz = glam::Vec3::new(to_head.x, 0.0, to_head.z);
    if horiz.length_squared() < 1e-6 {
        glam::Quat::IDENTITY
    } else {
        horiz = horiz.normalize();
        glam::Quat::from_rotation_y(horiz.x.atan2(horiz.z))
    }
}

fn grab_bar_pose(panel: Pose, panel_height_m: f32) -> Pose {
    let y_offset = -(panel_height_m * 0.5 + GRAB_BAR_GAP_M + GRAB_BAR_HEIGHT_M * 0.5);
    Pose {
        position: panel.position + panel.orientation * glam::Vec3::new(0.0, y_offset, 0.0),
        orientation: panel.orientation,
    }
}

fn adjust_panel_distance(panel: Pose, head_pos: glam::Vec3, stick_y: f32, dt: f32) -> (Pose, f32) {
    let from_head = panel.position - head_pos;
    let cur = from_head.length().max(0.2);
    let dir = from_head / cur;
    let new_dist = (cur + stick_y * UI_PANEL_DIST_SPEED_MPS * dt).clamp(UI_PANEL_DISTANCE_MIN_M, UI_PANEL_DISTANCE_MAX_M);
    let new_pos = head_pos + dir * new_dist;
    let new_rot = face_head_rotation(new_pos, head_pos);
    (
        Pose {
            position: new_pos,
            orientation: new_rot,
        },
        new_dist,
    )
}

fn route_right_stick(right_stick: [f32; 2], ui_visible: bool, pointer_on_ui: bool, grab_active: bool) -> ([f32; 2], f32) {
    if grab_active {
        return ([0.0, 0.0], 0.0);
    }
    if ui_visible && pointer_on_ui && right_stick[1].abs() > right_stick[0].abs() * 1.2 {
        return ([0.0, right_stick[1]], 0.0);
    }
    ([0.0, 0.0], right_stick[0])
}

fn push_panel_rect(
    verts: &mut Vec<OverlayColorVert>,
    center: glam::Vec3,
    right: glam::Vec3,
    up: glam::Vec3,
    width: f32,
    height: f32,
    color: [f32; 4],
) {
    if verts.len() + 6 > MAX_BEAM_VERTICES {
        return;
    }
    let hw = width * 0.5;
    let hh = height * 0.5;
    let tl = OverlayColorVert {
        pos: (center - right * hw + up * hh).to_array(),
        color,
    };
    let tr = OverlayColorVert {
        pos: (center + right * hw + up * hh).to_array(),
        color,
    };
    let br = OverlayColorVert {
        pos: (center + right * hw - up * hh).to_array(),
        color,
    };
    let bl = OverlayColorVert {
        pos: (center - right * hw - up * hh).to_array(),
        color,
    };
    verts.push(tl);
    verts.push(tr);
    verts.push(br);
    verts.push(tl);
    verts.push(br);
    verts.push(bl);
}

fn build_grab_bar_verts(panel: Pose, panel_height_m: f32, hovered: bool, active: bool) -> Vec<OverlayColorVert> {
    let mut verts = Vec::with_capacity(48);
    let bar = grab_bar_pose(panel, panel_height_m);
    let right = bar.orientation * glam::Vec3::X;
    let up = bar.orientation * glam::Vec3::Y;
    let normal = bar.orientation * glam::Vec3::Z;

    let bezel_color = if active {
        [0.60, 0.38, 1.0, 0.94]
    } else if hovered {
        [0.37, 0.92, 0.83, 0.92]
    } else {
        [0.32, 0.54, 0.72, 0.78]
    };
    let inner_color = if active {
        [0.16, 0.11, 0.30, 0.92]
    } else {
        [0.06, 0.09, 0.17, 0.88]
    };
    let pill_color = if active {
        [1.0, 1.0, 1.0, 0.96]
    } else if hovered {
        [0.45, 0.96, 0.88, 0.96]
    } else {
        [0.78, 0.88, 0.98, 0.82]
    };

    push_panel_rect(
        &mut verts,
        bar.position,
        right,
        up,
        GRAB_BAR_WIDTH_M,
        GRAB_BAR_HEIGHT_M,
        bezel_color,
    );
    push_panel_rect(
        &mut verts,
        bar.position + normal * 0.0005,
        right,
        up,
        GRAB_BAR_WIDTH_M - 0.008,
        GRAB_BAR_HEIGHT_M - 0.008,
        inner_color,
    );
    push_panel_rect(
        &mut verts,
        bar.position + normal * 0.001,
        right,
        up,
        GRAB_BAR_WIDTH_M * 0.44,
        0.011,
        pill_color,
    );
    for side_x in [-GRAB_BAR_WIDTH_M * 0.34, GRAB_BAR_WIDTH_M * 0.34] {
        push_panel_rect(
            &mut verts,
            bar.position + right * side_x + normal * 0.001,
            right,
            up,
            0.014,
            0.014,
            pill_color,
        );
    }
    verts
}

fn cylinder_dimensions(radius: f32, ref_arc_rad: f32, ref_cyl_height_m: f32, ref_panel_height_m: f32) -> (f32, f32, f32) {
    let r = radius.clamp(UI_PANEL_DISTANCE_MIN_M, UI_PANEL_DISTANCE_MAX_M);
    let arc_len_m = ref_arc_rad * UI_PANEL_DISTANCE_DEFAULT_M;
    let arc_rad = (arc_len_m / r).min(MAX_CYL_ARC_RAD);
    let scale = (arc_rad * r) / arc_len_m.max(1e-4);
    (arc_rad, ref_cyl_height_m * scale, ref_panel_height_m * scale)
}

fn cylinder_point_world(panel: Pose, radius: f32, arc_rad: f32, height_m: f32, uv: [f32; 2]) -> glam::Vec3 {
    let right = panel.orientation * glam::Vec3::X;
    let up = panel.orientation * glam::Vec3::Y;
    let normal = panel.orientation * glam::Vec3::Z;
    let center = panel.position + normal * radius;
    let theta = (uv[0] - 0.5) * arc_rad;
    let y = (0.5 - uv[1]) * height_m;
    center + (-normal * theta.cos() + right * theta.sin()) * radius + up * y
}

fn ray_cylinder_uv_dist(
    ray_origin: glam::Vec3,
    ray_dir: glam::Vec3,
    panel_pose: Pose,
    radius: f32,
    arc_rad: f32,
    height_m: f32,
) -> Option<([f32; 2], f32)> {
    let dir_len = ray_dir.length();
    if dir_len < 1e-6 || radius <= 1e-4 || arc_rad <= 1e-4 || height_m <= 1e-4 {
        return None;
    }
    let dir = ray_dir / dir_len;
    let right = panel_pose.orientation * glam::Vec3::X;
    let up = panel_pose.orientation * glam::Vec3::Y;
    let normal = panel_pose.orientation * glam::Vec3::Z;
    let neg_normal = -normal;
    let center = panel_pose.position + normal * radius;
    let o = ray_origin - center;

    let ox = o.dot(right);
    let oy = o.dot(up);
    let oz = o.dot(neg_normal);
    let dx = dir.dot(right);
    let dy = dir.dot(up);
    let dz = dir.dot(neg_normal);

    let a = dx * dx + dz * dz;
    if a < 1e-8 {
        return None;
    }
    let b = ox * dx + oz * dz;
    let c = ox * ox + oz * oz - radius * radius;
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let half_arc = arc_rad * 0.5;
    let half_h = height_m * 0.5;
    for t in [(-b - sqrt_d) / a, (-b + sqrt_d) / a] {
        if t <= 0.02 || !t.is_finite() {
            continue;
        }
        let hx = ox + t * dx;
        let hy = oy + t * dy;
        let hz = oz + t * dz;
        let theta = hx.atan2(hz);
        if theta.abs() <= half_arc && hy.abs() <= half_h {
            let u = 0.5 + theta / arc_rad;
            let v = 0.5 - hy / height_m;
            return Some(([u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)], t));
        }
    }
    None
}

fn build_name_tag_verts(eye: &EyeView, tags: &[crate::VrNameTagQuad]) -> Vec<OverlayQuadVert> {
    if tags.is_empty() {
        return Vec::new();
    }
    let cam_to_world = eye.view.inverse();
    let right = cam_to_world.x_axis.truncate().normalize_or_zero();
    let up = cam_to_world.y_axis.truncate().normalize_or_zero();
    let forward = -cam_to_world.z_axis.truncate().normalize_or_zero();
    if right.length_squared() < 0.5 || up.length_squared() < 0.5 {
        return Vec::new();
    }
    // Sort far-to-near so closer name tags cleanly overlap farther ones.
    let mut ordered: Vec<(f32, &crate::VrNameTagQuad)> = tags
        .iter()
        .filter_map(|tag| {
            let head = glam::Vec3::from_array(tag.head_pos);
            let delta = head - eye.position;
            let dist = delta.length();
            let depth = delta.dot(forward);
            (dist.is_finite() && depth > 0.15 && tag.aspect.is_finite() && tag.aspect > 0.05).then_some((dist, tag))
        })
        .collect();
    ordered.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut verts = Vec::with_capacity(ordered.len().min(crate::vr_control::MAX_VR_NAME_TAGS) * 6);
    for (dist, tag) in ordered.into_iter().take(crate::vr_control::MAX_VR_NAME_TAGS) {
        let head = glam::Vec3::from_array(tag.head_pos);
        // Gentle constant-angular-size scaling so tags stay crisp near and readable far away.
        let h = (dist * 0.032).clamp(0.09, 1.8) * tag.height_mult.clamp(0.5, 3.0);
        let w = h * tag.aspect;
        let center = head + glam::Vec3::Z * (0.06 + h * 0.5);
        let hw = w * 0.5;
        let hh = h * 0.5;
        let [u0, v0] = tag.uv_min;
        let [u1, v1] = tag.uv_max;
        let tl = OverlayQuadVert {
            pos: (center - right * hw + up * hh).to_array(),
            uv: [u0, v0],
        };
        let tr = OverlayQuadVert {
            pos: (center + right * hw + up * hh).to_array(),
            uv: [u1, v0],
        };
        let br = OverlayQuadVert {
            pos: (center + right * hw - up * hh).to_array(),
            uv: [u1, v1],
        };
        let bl = OverlayQuadVert {
            pos: (center - right * hw - up * hh).to_array(),
            uv: [u0, v1],
        };
        verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
    }
    verts
}

fn build_spatial_cylinder_verts(panel: Pose, radius: f32, arc_rad: f32, height_m: f32) -> [OverlayQuadVert; CYL_VERTS] {
    let right = panel.orientation * glam::Vec3::X;
    let up = panel.orientation * glam::Vec3::Y;
    let normal = panel.orientation * glam::Vec3::Z;
    let center = panel.position + normal * radius;
    let hh = height_m * 0.5;
    let mut verts = [OverlayQuadVert {
        pos: [0.0; 3],
        uv: [0.0; 2],
    }; CYL_VERTS];
    for i in 0..CYL_SEGMENTS {
        let u0 = i as f32 / CYL_SEGMENTS as f32;
        let u1 = (i + 1) as f32 / CYL_SEGMENTS as f32;
        let t0 = (u0 - 0.5) * arc_rad;
        let t1 = (u1 - 0.5) * arc_rad;
        let r0 = center + (-normal * t0.cos() + right * t0.sin()) * radius;
        let r1 = center + (-normal * t1.cos() + right * t1.sin()) * radius;
        let tl = OverlayQuadVert {
            pos: (r0 + up * hh).to_array(),
            uv: [u0, 0.0],
        };
        let tr = OverlayQuadVert {
            pos: (r1 + up * hh).to_array(),
            uv: [u1, 0.0],
        };
        let br = OverlayQuadVert {
            pos: (r1 - up * hh).to_array(),
            uv: [u1, 1.0],
        };
        let bl = OverlayQuadVert {
            pos: (r0 - up * hh).to_array(),
            uv: [u0, 1.0],
        };
        let base = i * 6;
        verts[base] = tl;
        verts[base + 1] = tr;
        verts[base + 2] = br;
        verts[base + 3] = tl;
        verts[base + 4] = br;
        verts[base + 5] = bl;
    }
    verts
}

fn push_disc(verts: &mut Vec<OverlayColorVert>, center: glam::Vec3, right: glam::Vec3, up: glam::Vec3, radius: f32, color: [f32; 4]) {
    const SEGMENTS: usize = 12;
    let c = OverlayColorVert {
        pos: center.to_array(),
        color,
    };
    for i in 0..SEGMENTS {
        if verts.len() + 3 > MAX_BEAM_VERTICES {
            break;
        }
        let a0 = (i as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
        let p0 = center + (right * a0.cos() + up * a0.sin()) * radius;
        let p1 = center + (right * a1.cos() + up * a1.sin()) * radius;
        verts.push(c);
        verts.push(OverlayColorVert { pos: p0.to_array(), color });
        verts.push(OverlayColorVert { pos: p1.to_array(), color });
    }
}

fn push_ribbon(
    verts: &mut Vec<OverlayColorVert>,
    start: glam::Vec3,
    end: glam::Vec3,
    side: glam::Vec3,
    half_w_start: f32,
    half_w_end: f32,
    color: [f32; 4],
) {
    if verts.len() + 6 > MAX_BEAM_VERTICES {
        return;
    }
    let s0 = OverlayColorVert {
        pos: (start - side * half_w_start).to_array(),
        color,
    };
    let s1 = OverlayColorVert {
        pos: (start + side * half_w_start).to_array(),
        color,
    };
    let e0 = OverlayColorVert {
        pos: (end - side * half_w_end).to_array(),
        color,
    };
    let e1 = OverlayColorVert {
        pos: (end + side * half_w_end).to_array(),
        color,
    };
    verts.push(s0);
    verts.push(s1);
    verts.push(e1);
    verts.push(s0);
    verts.push(e1);
    verts.push(e0);
}

fn build_beam_verts(eye_pos: glam::Vec3, panel: Option<(Pose, f32)>, hand_lasers: &[Option<VrHandLaser>; 2]) -> Vec<OverlayColorVert> {
    let mut verts = Vec::with_capacity(256);

    for laser in hand_lasers.iter().flatten() {
        let len = laser.length.max(0.05);
        let start = laser.origin + laser.dir * 0.025;
        let end = laser.origin + laser.dir * len;
        let to_eye = (eye_pos - start).normalize_or(glam::Vec3::Y);
        let side = laser.dir.cross(to_eye).normalize_or(glam::Vec3::X);
        let core_end = (0.0011 + len * 0.0004).clamp(0.0011, 0.012);
        let glow_end = core_end * 2.4;

        if laser.active {
            let (core_color, glow_color) = if laser.pressed {
                ([0.60, 0.38, 1.0, 0.92], [0.55, 0.36, 0.96, 0.28])
            } else if !laser.on_panel && laser.interactive {
                ([0.98, 0.88, 0.42, 0.90], [0.98, 0.84, 0.30, 0.24])
            } else {
                ([0.37, 0.92, 0.83, 0.88], [0.37, 0.92, 0.83, 0.24])
            };
            push_ribbon(&mut verts, start, end, side, 0.0045, glow_end, glow_color);
            push_ribbon(&mut verts, start, end, side, 0.0018, core_end, core_color);
            if let Some(hit) = laser.hit_point {
                if laser.on_panel {
                    if let Some((panel, cyl_radius)) = panel {
                        let base_right = panel.orientation * glam::Vec3::X;
                        let panel_up = panel.orientation * glam::Vec3::Y;
                        let base_normal = panel.orientation * glam::Vec3::Z;
                        let cyl_center = panel.position + base_normal * cyl_radius;
                        let to_axis = cyl_center - hit;
                        let radial = to_axis - panel_up * to_axis.dot(panel_up);
                        let panel_normal = radial.try_normalize().unwrap_or(base_normal);
                        let panel_right = panel_up.cross(panel_normal).try_normalize().unwrap_or(base_right);
                        let hit_front = hit + panel_normal * 0.002;
                        push_disc(&mut verts, hit_front, panel_right, panel_up, 0.011, [0.02, 0.04, 0.10, 0.78]);
                        let ring_color = if laser.pressed {
                            [0.60, 0.38, 1.0, 0.96]
                        } else {
                            [0.37, 0.92, 0.83, 0.96]
                        };
                        push_disc(
                            &mut verts,
                            hit_front + panel_normal * 0.0005,
                            panel_right,
                            panel_up,
                            0.0085,
                            ring_color,
                        );
                        push_disc(
                            &mut verts,
                            hit_front + panel_normal * 0.001,
                            panel_right,
                            panel_up,
                            0.0038,
                            [1.0, 1.0, 1.0, 0.98],
                        );
                    }
                } else {
                    let to_hit = hit - eye_pos;
                    let dist = to_hit.length().max(0.05);
                    let towards_eye = -to_hit / dist;
                    let right = glam::Vec3::Y.cross(towards_eye).normalize_or(glam::Vec3::X);
                    let up = towards_eye.cross(right).normalize_or(glam::Vec3::Y);
                    let pos = hit + towards_eye * (dist * 0.008).clamp(0.004, 0.04);
                    let r = (dist * 0.0085).clamp(0.009, 0.14);
                    let ring_color = if laser.pressed {
                        [0.60, 0.38, 1.0, 0.96]
                    } else if laser.interactive {
                        [1.0, 0.84, 0.28, 0.96]
                    } else {
                        [0.37, 0.92, 0.83, 0.94]
                    };
                    push_disc(&mut verts, pos, right, up, r * 1.25, [0.02, 0.04, 0.10, 0.78]);
                    push_disc(&mut verts, pos + towards_eye * 0.001, right, up, r, ring_color);
                    push_disc(&mut verts, pos + towards_eye * 0.002, right, up, r * 0.42, [1.0, 1.0, 1.0, 0.98]);
                }
            }
        } else {
            push_ribbon(&mut verts, start, end, side, 0.0014, 0.0008, [0.55, 0.72, 0.95, 0.30]);
        }
    }
    verts
}

impl Session {
    pub fn new(
        instance: &xr::Instance,
        system: xr::SystemId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        resolution: Option<[u32; 2]>,
    ) -> Result<Self> {
        #[cfg(not(target_os = "macos"))]
        let (session, waiter, stream) = {
            // SAFETY: Borrow live Vulkan handles; session retains the device for its full lifetime.
            let h = unsafe { device.as_hal::<hal::api::Vulkan>() }.ok_or("Not a Vulkan device")?;
            let vi = h.shared_instance().raw_instance();
            // SAFETY: The handles and queue are from this runtime-compatible device.
            let (session, waiter, stream) = unsafe {
                instance
                    .create_session::<xr::Vulkan>(
                        system,
                        &xr::vulkan::SessionCreateInfo {
                            instance: vi.handle().as_raw() as _,
                            physical_device: h.raw_physical_device().as_raw() as _,
                            device: h.raw_device().handle().as_raw() as _,
                            queue_family_index: h.queue_family_index(),
                            queue_index: h.queue_index(),
                        },
                    )
                    .map_err(|e| format!("xrCreateSession: {e}"))?
            };
            (session, waiter, stream)
        };
        #[cfg(target_os = "macos")]
        let (session, waiter, stream) = crate::xr_device::create_session(instance, system, queue)?;
        // The viewer's UNORM output already contains display-encoded bytes.
        // Prefer an sRGB runtime image so its compositor decodes those bytes.
        // UNORM-only runtimes (or RGBA-only runtimes such as Quest Link / VDXR)
        // convert via HeadsetGrade on submission.
        let offered = session.enumerate_swapchain_formats()?;
        let eye_format = choose_eye_format(format, &offered).inspect_err(|_| {
            log::warn!("XR world: the runtime offers only these image formats: {offered:?}");
        })?;
        let format_raw = raw_format(eye_format)?;
        let needs_channel_convert = eye_format.remove_srgb_suffix() != format.remove_srgb_suffix();
        let needs_staging = eye_format != format || !eye_format.is_srgb();
        let views = instance.enumerate_view_configuration_views(system, VIEWS)?;
        let [left, right] = views.as_slice() else {
            return Err("Expected stereo views".into());
        };
        let [width, height] = eye_resolution(resolution, left, right, device.limits().max_texture_dimension_2d);
        if width == 0 || height == 0 {
            return Err("Runtime reported an empty eye image".into());
        }
        log::info!(
            "XR world eye resolution: {width}x{height} (runtime recommended {}x{} / {}x{}, max {}x{})",
            left.recommended_image_rect_width,
            left.recommended_image_rect_height,
            right.recommended_image_rect_width,
            right.recommended_image_rect_height,
            left.max_image_rect_width.min(right.max_image_rect_width),
            left.max_image_rect_height.min(right.max_image_rect_height),
        );
        let local = session.create_reference_space(xr::ReferenceSpaceType::LOCAL, xr::Posef::IDENTITY)?;
        let head = session.create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY)?;
        let mut swap_usage =
            xr::SwapchainUsageFlags::COLOR_ATTACHMENT | xr::SwapchainUsageFlags::TRANSFER_SRC | xr::SwapchainUsageFlags::SAMPLED;
        let mut eye_usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        let copy_to_swap = needs_staging && eye_format.is_srgb() && !needs_channel_convert;
        if copy_to_swap {
            swap_usage |= xr::SwapchainUsageFlags::TRANSFER_DST;
            eye_usage |= wgpu::TextureUsages::COPY_DST;
        }
        let mut swaps = Vec::new();
        let mut images = Vec::new();
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        for _ in 0..2 {
            let swap = session.create_swapchain(&xr::SwapchainCreateInfo {
                create_flags: xr::SwapchainCreateFlags::EMPTY,
                usage_flags: swap_usage,
                format: format_raw,
                sample_count: 1,
                width,
                height,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            })?;
            let imported = import_swapchain_images(device, &swap, eye_format, size, eye_usage, copy_to_swap, "XR world eye")?;
            swaps.push(swap);
            images.push(imported);
        }
        let staging = needs_staging.then(|| {
            let desc = wgpu::TextureDescriptor {
                label: Some("XR world eye, staged for the runtime"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            };
            [device.create_texture(&desc), device.create_texture(&desc)]
        });
        let submission = if !eye_format.is_srgb() || needs_channel_convert {
            staging
                .as_ref()
                .map(|sources| crate::vr_mirror::HeadsetGrade::from_sources(device, sources.clone(), eye_format))
        } else {
            None
        };
        let actions = match setup_ui_actions(instance, &session) {
            Ok(actions) => Some(actions),
            Err(err) => {
                log::warn!("XR UI controller actions unavailable (gaze fallback active): {err}");
                None
            }
        };
        let hand_trackers = if instance.exts().ext_hand_tracking.is_some() {
            let left = session.create_hand_tracker(xr::Hand::LEFT).ok();
            let right = session.create_hand_tracker(xr::Hand::RIGHT).ok();
            log::info!("XR hand trackers: left={}, right={}", left.is_some(), right.is_some());
            [left, right]
        } else {
            [None, None]
        };
        Ok(Self {
            session,
            waiter,
            stream,
            local,
            head,
            swaps,
            images,
            width,
            height,
            default_resolution: eye_resolution(None, left, right, device.limits().max_texture_dimension_2d),
            running: false,
            focused: false,
            anchor: None,
            rig_revision: None,
            settle: (0, None),
            anchored: None,
            frame: None,
            started: None,
            requested_stop: false,
            stop_wanted: false,
            staging,
            submission,
            acquired: [0; 2],
            device: device.clone(),
            queue: queue.clone(),
            runtime_lost: false,
            actions,
            hand_trackers,
            ui_visible: true,
            ui_panel_pose: None,
            ui_panel_distance_m: UI_PANEL_DISTANCE_DEFAULT_M,
            ui_panel_width_m: UI_PANEL_WIDTH_M,
            ui_panel_height_m: 1.0,
            ui_cyl_arc_rad: (UI_PANEL_WIDTH_M / UI_PANEL_DISTANCE_DEFAULT_M * crate::VR_UI_CYL_WIDTH_MULT).min(MAX_CYL_ARC_RAD),
            ui_cyl_height_m: 1.0 * crate::VR_UI_CYL_HEIGHT_MULT,
            ui_grab: GrabMode::None,
            ui_grab_hovered: false,
            prev_primary_down: false,
            active_hand: 1,
            trigger_latched: [false; 2],
            squeeze_latched: [false; 2],
            prev_primary_btn: [false; 2],
            prev_toggle_btn: false,
            prev_recenter_btn: false,
            ui_seq: 0,
            ui_format: format,
            ui_tex: None,
            ui_overlay: VrUiOverlay::new(device, format),
            ui_overlay_bg: None,
            tag_tex: None,
            tag_bg: None,
            tag_size: [0, 0],
            ui_mip_levels: 1,
            ui_mip_bgs: Vec::new(),
            ui_mip_dst_views: Vec::new(),
            ui_size: [0, 0],
            ui_native_size: [1280, 800],
            pending_toggle_req: false,
            pending_recenter_req: false,
            pending_show_req: false,
            hand_smoothers: std::array::from_fn(|_| LaserSmoother::default()),
            hand_lasers: [None, None],
            hand_press_seq: [0; 2],
            hand_press_uv: [None; 2],
            last_frame_at: None,
        })
    }
    pub fn request_stop(&mut self) {
        self.stop_wanted = true;
    }

    pub fn acquire_ui_target(&mut self, requested_size: [u32; 2]) -> (wgpu::Texture, [u32; 2]) {
        let limit = self.device.limits().max_texture_dimension_2d.max(64);
        let safe_size = if requested_size[0] < 320 || requested_size[1] < 240 {
            if self.ui_native_size[0] >= 320 && self.ui_native_size[1] >= 240 {
                self.ui_native_size
            } else {
                [1280, 800]
            }
        } else {
            self.ui_native_size = requested_size;
            requested_size
        };
        let aspect = safe_size[0] as f32 / safe_size[1] as f32;
        self.ui_panel_width_m = if aspect > 1.9 { 2.05 } else { 1.75 };
        self.ui_panel_height_m = (self.ui_panel_width_m / aspect).clamp(UI_PANEL_HEIGHT_MIN_M, UI_PANEL_HEIGHT_MAX_M);
        let center_arc = (self.ui_panel_width_m / UI_PANEL_DISTANCE_DEFAULT_M).clamp(0.95, 1.65);
        self.ui_cyl_arc_rad = (center_arc * crate::VR_UI_CYL_WIDTH_MULT).min(MAX_CYL_ARC_RAD);
        self.ui_cyl_height_m = self.ui_panel_height_m * crate::VR_UI_CYL_HEIGHT_MULT;

        let want_w = safe_size[0] as f32 * crate::VR_UI_CYL_WIDTH_MULT;
        let want_h = safe_size[1] as f32 * crate::VR_UI_CYL_HEIGHT_MULT;
        let max_dim = limit.min(MAX_UI_TEX_DIM) as f32;
        let tex_scale = (max_dim / want_w.max(1.0)).min(max_dim / want_h.max(1.0)).min(1.0);
        let width = (want_w * tex_scale).round().max(64.0) as u32;
        let height = (want_h * tex_scale).round().max(64.0) as u32;

        if self.ui_tex.is_none() || self.ui_size != [width, height] {
            let mip_levels = (width.max(height).ilog2() + 1).clamp(1, 5);
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("XR VR UI offscreen"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mip_levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.ui_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.ui_overlay_bg = Some(self.ui_overlay.create_tex_bind_group(&self.device, &tex));
            self.ui_mip_bgs = self.ui_overlay.create_mip_bind_groups(&self.device, &tex, mip_levels);
            self.ui_mip_dst_views = (1..mip_levels)
                .map(|lvl| {
                    tex.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: lvl,
                        mip_level_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect();
            self.ui_mip_levels = mip_levels;
            self.ui_tex = Some(tex);
            self.ui_size = [width, height];
        }

        (self.ui_tex.as_ref().expect("UI offscreen texture initialized").clone(), safe_size)
    }

    pub fn acquire_tag_target(&mut self, requested_size: [u32; 2]) -> wgpu::Texture {
        let limit = self.device.limits().max_texture_dimension_2d.clamp(64, 2048);
        let width = requested_size[0].clamp(64, limit);
        let height = requested_size[1].clamp(64, limit);
        if self.tag_tex.is_none() || self.tag_size != [width, height] {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("XR VR name tags offscreen"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.ui_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.tag_bg = Some(self.ui_overlay.create_tex_bind_group(&self.device, &tex));
            self.tag_tex = Some(tex);
            self.tag_size = [width, height];
        }
        self.tag_tex.as_ref().expect("tag offscreen texture initialized").clone()
    }

    pub fn has_overlay_to_draw(&self, world_overlay: &[crate::VrWorldVert], name_tags: &[crate::VrNameTagQuad]) -> bool {
        let draw_quad = self.ui_visible && self.ui_panel_pose.is_some() && self.ui_overlay_bg.is_some();
        let draw_tags = self.ui_visible && !name_tags.is_empty() && self.tag_bg.is_some();
        let draw_beams = self.hand_lasers.iter().any(Option::is_some);
        let world_count = world_overlay.len().min(crate::vr_control::MAX_WORLD_OVERLAY_VERTS);
        (draw_quad || draw_tags || draw_beams || world_count >= 3) && self.frame.as_ref().is_some_and(|(_, views, _, _)| views.len() >= 2)
    }

    pub fn encode_ui_overlay(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        eye_targets: &[wgpu::Texture; 2],
        world_overlay: &[crate::VrWorldVert],
        name_tags: &[crate::VrNameTagQuad],
        regenerate_mips: bool,
    ) {
        let draw_quad = self.ui_visible && self.ui_panel_pose.is_some() && self.ui_overlay_bg.is_some();
        let draw_tags = self.ui_visible && !name_tags.is_empty() && self.tag_bg.is_some();
        let draw_beams = self.hand_lasers.iter().any(Option::is_some);
        let max_world = crate::vr_control::MAX_WORLD_OVERLAY_VERTS;
        let world_count = world_overlay.len().min(max_world);
        let world_count = (world_count - (world_count % 3)) as u32;
        if !draw_quad && !draw_tags && !draw_beams && world_count == 0 {
            return;
        }
        let Some((_, views, eye_view_projs, eye_cameras)) = &self.frame else {
            return;
        };
        if views.len() < 2 {
            return;
        }
        if world_count > 0 || draw_tags {
            if world_count > 0 {
                self.queue.write_buffer(
                    &self.ui_overlay.world_overlay_vb,
                    0,
                    bytemuck::cast_slice(&world_overlay[..world_count as usize]),
                );
            }
            for (eye_idx, vp) in eye_view_projs.iter().enumerate() {
                let uniform = OverlayUniform {
                    view_proj: vp.to_cols_array_2d(),
                };
                self.queue
                    .write_buffer(&self.ui_overlay.world_cam_ubs[eye_idx], 0, bytemuck::bytes_of(&uniform));
            }
        }
        let mut tag_counts = [0u32; 2];
        if draw_tags {
            for (eye_idx, eye_cam) in eye_cameras.iter().enumerate() {
                let tag_verts = build_name_tag_verts(eye_cam, name_tags);
                if !tag_verts.is_empty() {
                    let count = tag_verts.len().min(crate::vr_control::MAX_VR_NAME_TAGS * 6);
                    self.queue
                        .write_buffer(&self.ui_overlay.tag_vbs[eye_idx], 0, bytemuck::cast_slice(&tag_verts[..count]));
                    tag_counts[eye_idx] = count as u32;
                }
            }
        }
        let panel_pose = self.ui_panel_pose.map(pose);
        let cyl_radius = self.ui_panel_distance_m.clamp(UI_PANEL_DISTANCE_MIN_M, UI_PANEL_DISTANCE_MAX_M);
        let (cyl_arc_rad, cyl_height_m, eff_panel_height_m) =
            cylinder_dimensions(cyl_radius, self.ui_cyl_arc_rad, self.ui_cyl_height_m, self.ui_panel_height_m);
        if draw_quad && let Some(pp) = panel_pose {
            let cyl_verts = build_spatial_cylinder_verts(pp, cyl_radius, cyl_arc_rad, cyl_height_m);
            self.queue
                .write_buffer(&self.ui_overlay.quad_vb, 0, bytemuck::cast_slice(&cyl_verts));
        }

        let mut beam_counts = [0u32; 2];
        let mut eye_ok = [false; 2];
        for (eye_idx, view) in views.iter().take(2).enumerate() {
            let eye_pose = pose(view.pose);
            let eye_rot = if eye_pose.orientation.length_squared() > 1e-8 {
                eye_pose.orientation.normalize()
            } else {
                glam::Quat::IDENTITY
            };
            let eye_view = glam::Mat4::from_rotation_translation(eye_rot, eye_pose.position).inverse();
            let fov = Fov {
                left: view.fov.angle_left,
                right: view.fov.angle_right,
                down: view.fov.angle_down,
                up: view.fov.angle_up,
            };
            let Some(eye_proj) = fov.projection(0.05) else {
                continue;
            };
            let uniform = OverlayUniform {
                view_proj: (eye_proj * eye_view).to_cols_array_2d(),
            };
            self.queue
                .write_buffer(&self.ui_overlay.cam_ubs[eye_idx], 0, bytemuck::bytes_of(&uniform));
            let mut beams = if draw_quad && let Some(pp) = panel_pose {
                build_grab_bar_verts(
                    pp,
                    eff_panel_height_m,
                    self.ui_grab_hovered,
                    !matches!(self.ui_grab, GrabMode::None),
                )
            } else {
                Vec::new()
            };
            beams.extend(build_beam_verts(
                eye_pose.position,
                if draw_quad { panel_pose.map(|pp| (pp, cyl_radius)) } else { None },
                &self.hand_lasers,
            ));
            if !beams.is_empty() {
                let count = beams.len().min(MAX_BEAM_VERTICES);
                self.queue
                    .write_buffer(&self.ui_overlay.beam_vbs[eye_idx], 0, bytemuck::cast_slice(&beams[..count]));
                beam_counts[eye_idx] = count as u32;
            }
            eye_ok[eye_idx] = true;
        }

        if draw_quad && regenerate_mips && !self.ui_mip_dst_views.is_empty() {
            for (idx, dst_view) in self.ui_mip_dst_views.iter().enumerate() {
                let mut mip_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("XR VR UI mip downsample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: dst_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                mip_pass.set_pipeline(&self.ui_overlay.mip_pipeline);
                mip_pass.set_bind_group(0, &self.ui_mip_bgs[idx], &[]);
                mip_pass.draw(0..3, 0..1);
            }
        }
        for (eye_idx, target) in eye_targets.iter().enumerate() {
            if !eye_ok[eye_idx] {
                continue;
            }
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("XR VR UI overlay eye"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if world_count > 0 {
                pass.set_pipeline(&self.ui_overlay.beam_pipeline);
                pass.set_bind_group(0, &self.ui_overlay.world_cam_bgs[eye_idx], &[]);
                pass.set_vertex_buffer(0, self.ui_overlay.world_overlay_vb.slice(..));
                pass.draw(0..world_count, 0..1);
            }

            if tag_counts[eye_idx] > 0
                && let Some(tag_bg) = &self.tag_bg
            {
                pass.set_pipeline(&self.ui_overlay.quad_pipeline);
                pass.set_bind_group(0, &self.ui_overlay.world_cam_bgs[eye_idx], &[]);
                pass.set_bind_group(1, tag_bg, &[]);
                pass.set_vertex_buffer(0, self.ui_overlay.tag_vbs[eye_idx].slice(..));
                pass.draw(0..tag_counts[eye_idx], 0..1);
            }

            if draw_quad && let Some(ui_bg) = &self.ui_overlay_bg {
                pass.set_pipeline(&self.ui_overlay.quad_pipeline);
                pass.set_bind_group(0, &self.ui_overlay.cam_bgs[eye_idx], &[]);
                pass.set_bind_group(1, ui_bg, &[]);
                pass.set_vertex_buffer(0, self.ui_overlay.quad_vb.slice(..));
                pass.draw(0..CYL_VERTS as u32, 0..1);
            }

            if beam_counts[eye_idx] > 0 {
                pass.set_pipeline(&self.ui_overlay.beam_pipeline);
                pass.set_bind_group(0, &self.ui_overlay.cam_bgs[eye_idx], &[]);
                pass.set_vertex_buffer(0, self.ui_overlay.beam_vbs[eye_idx].slice(..));
                pass.draw(0..beam_counts[eye_idx], 0..1);
            }
        }
    }

    pub fn render_ui_overlay(
        &self,
        eye_targets: &[wgpu::Texture; 2],
        world_overlay: &[crate::VrWorldVert],
        name_tags: &[crate::VrNameTagQuad],
    ) {
        if !self.has_overlay_to_draw(world_overlay, name_tags) {
            return;
        }
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("XR VR UI overlay"),
        });
        self.encode_ui_overlay(&mut encoder, eye_targets, world_overlay, name_tags, false);
        self.queue.submit([encoder.finish()]);
    }

    fn log_active_interaction_profiles(&self, instance: &xr::Instance) {
        let Some(actions) = &self.actions else {
            return;
        };
        let label = |hand_path: xr::Path| -> String {
            match self.session.current_interaction_profile(hand_path) {
                Ok(path) if path != xr::Path::NULL => instance.path_to_string(path).unwrap_or_else(|_| "<unknown>".to_owned()),
                Ok(_) => "<none>".to_owned(),
                Err(e) => format!("<err:{e}>"),
            }
        };
        log::info!(
            "XR world interaction profiles: left={}, right={}",
            label(actions.hands[0]),
            label(actions.hands[1]),
        );
    }

    pub fn begin(
        &mut self,
        instance: &xr::Instance,
        desktop_view: glam::Mat4,
        near: f32,
        rig_mode: crate::stereo_view::RigMode,
        revision: u64,
        toggle_ui_req: bool,
        recenter_ui_req: bool,
        show_ui_req: bool,
        world_target: crate::VrWorldTarget,
    ) -> Result<Option<Eyes>> {
        self.pending_toggle_req |= toggle_ui_req;
        self.pending_recenter_req |= recenter_ui_req;
        self.pending_show_req |= show_ui_req;
        let mut event_buffer = xr::EventDataBuffer::new();
        let mut log_profiles = false;
        loop {
            let event = match instance.poll_event(&mut event_buffer) {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(e) => {
                    self.runtime_lost = runtime_gone(e);
                    return Err(e.into());
                }
            };
            if let xr::Event::InstanceLossPending(_) = event {
                self.runtime_lost = true;
                return Err("the XR runtime is closing".into());
            } else if let xr::Event::SessionStateChanged(e) = event {
                // a session dropped while being set up leaves its own events
                // in the instance's queue; its READY would begin this one a
                // second time (XR_ERROR_SESSION_RUNNING)
                if e.session() != self.session.as_raw() {
                    continue;
                }
                log::info!("XR world session: {:?}", e.state());
                self.focused = e.state() == xr::SessionState::FOCUSED;
                if self.focused {
                    log_profiles = true;
                }
                match e.state() {
                    xr::SessionState::READY => {
                        self.session.begin(VIEWS)?;
                        self.running = true;
                        self.started = Some(std::time::Instant::now());
                    }
                    xr::SessionState::STOPPING => {
                        self.session.end()?;
                        self.running = false;
                    }
                    xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => return Err("XR session finished".into()),
                    _ => {}
                }
            } else if let xr::Event::InteractionProfileChanged(e) = event {
                if e.session() == self.session.as_raw() {
                    log_profiles = true;
                }
            } else if let xr::Event::ReferenceSpaceChangePending(e) = event
                && e.session() == self.session.as_raw()
                && e.reference_space_type() == xr::ReferenceSpaceType::LOCAL
            {
                // the runtime recentred the space the head is located in
                // (Virtual Desktop does it once at the start of its first
                // session): anchor again, or the old origin's height stays
                // between the eyes and the avatar's
                log::info!("XR world: the runtime recentred the local space, anchoring again");
                self.anchor = None;
                self.settle = (0, None);
                self.anchored = None;
            }
        }
        if log_profiles {
            self.log_active_interaction_profiles(instance);
        }
        if !self.running {
            return Ok(None);
        }
        if !self.requested_stop
            && (self.stop_wanted
                || (std::env::var_os("AURORA_DEMO_XR_WORLD").is_some() && self.started.is_some_and(|s| s.elapsed().as_secs() >= 15)))
        {
            self.session.request_exit()?;
            self.requested_stop = true;
        }
        let frame = self.waiter.wait()?;
        self.stream.begin()?;
        let (flags, views) = self.session.locate_views(VIEWS, frame.predicted_display_time, &self.local)?;
        if !frame.should_render
            || views.len() != 2
            || !flags.contains(xr::ViewStateFlags::POSITION_VALID | xr::ViewStateFlags::ORIENTATION_VALID)
        {
            self.stream
                .end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[])?;
            return Ok(None);
        }
        // Virtual Desktop's first frames can report a tracked head at a
        // placeholder place (0, -1.64, 0 on 2026-11-01), then the real one:
        // anchored on the placeholder, the view floated above the avatar.
        // The head must hold still for a few frames before anchoring, and a
        // jump soon after anchors again.
        if let Some((at, last)) = self.anchored {
            if at.elapsed() < WATCH {
                let head = self.head.locate(&self.local, frame.predicted_display_time)?;
                let p = head.pose.position;
                let now = glam::Vec3::new(p.x, p.y, p.z);
                if head_tracked(head.location_flags) && now.distance(last) > JUMP {
                    log::info!(
                        "XR world: the head jumped {:.2} m after anchoring, anchoring again",
                        now.distance(last)
                    );
                    self.anchor = None;
                    self.settle = (0, None);
                    self.anchored = None;
                } else if head_tracked(head.location_flags) {
                    self.anchored = Some((at, now));
                }
            } else {
                self.anchored = None;
            }
        }
        let reference_changed = self.anchor.is_none();
        if self.anchor.is_none() {
            let head = self.head.locate(&self.local, frame.predicted_display_time)?;
            // tracked, not only valid: a first session's pose can be a
            // runtime's placeholder until the headset reports itself
            if !head.location_flags.contains(
                xr::SpaceLocationFlags::POSITION_VALID
                    | xr::SpaceLocationFlags::ORIENTATION_VALID
                    | xr::SpaceLocationFlags::POSITION_TRACKED
                    | xr::SpaceLocationFlags::ORIENTATION_TRACKED,
            ) {
                self.settle = (0, None);
                self.stream
                    .end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[])?;
                return Ok(None);
            }
            let p = head.pose.position;
            let now = glam::Vec3::new(p.x, p.y, p.z);
            let still = self.settle.1.is_some_and(|last| now.distance(last) <= SETTLE_STEP);
            self.settle = (if still { self.settle.0 + 1 } else { 0 }, Some(now));
            if self.settle.0 < SETTLE_FRAMES {
                self.stream
                    .end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[])?;
                return Ok(None);
            }
            self.anchored = Some((std::time::Instant::now(), now));
            self.anchor = Anchor::new(desktop_view, pose(head.pose));
            let at = desktop_view.inverse().w_axis.truncate();
            let h = head.pose.position;
            log::info!(
                "XR world anchored at the desktop view {:.2} {:.2} {:.2}, head at {:.2} {:.2} {:.2} in the local space",
                at.x,
                at.y,
                at.z,
                h.x,
                h.y,
                h.z
            );
        }
        let head = self.head.locate(&self.local, frame.predicted_display_time)?;
        if !head
            .location_flags
            .contains(xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID)
        {
            self.stream
                .end(frame.predicted_display_time, xr::EnvironmentBlendMode::OPAQUE, &[])?;
            return Ok(None);
        }
        let tracked = head_tracked(head.location_flags);
        let anchor = self.anchor.as_mut().ok_or("Invalid desktop anchor")?;
        anchor
            .follow_head(desktop_view, pose(head.pose), rig_mode)
            .ok_or("Invalid moving VR view")?;
        if tracked && self.rig_revision != Some(revision) && matches!(rig_mode, crate::stereo_view::RigMode::FirstPerson) {
            anchor.recenter_first_person(pose(head.pose)).ok_or("Invalid VR head recenter")?;
        }
        if tracked {
            self.rig_revision = Some(revision);
        }
        let camera = |i: usize| -> Result<EyeView> {
            let v = views[i];
            anchor
                .eye(
                    pose(v.pose),
                    Fov {
                        left: v.fov.angle_left,
                        right: v.fov.angle_right,
                        down: v.fov.angle_down,
                        up: v.fov.angle_up,
                    },
                    near,
                )
                .ok_or_else(|| "Invalid runtime eye pose".into())
        };
        let cameras = [camera(0)?, camera(1)?];
        let head_position = anchor.head_position(pose(head.pose)).ok_or("Invalid tracked head position")?;
        let head_rotation = tracked.then(|| anchor.relative_head_rotation(pose(head.pose))).flatten();
        let head_world_rotation = tracked.then(|| anchor.world_head_rotation(pose(head.pose))).flatten();
        let anchor_copy = *anchor;

        let now_instant = std::time::Instant::now();
        let dt = self
            .last_frame_at
            .map_or(1.0 / 90.0, |prev| now_instant.duration_since(prev).as_secs_f32().clamp(0.002, 0.05));
        self.last_frame_at = Some(now_instant);

        let mut toggle_pressed = false;
        let mut recenter_pressed = false;
        let mut primary_btn_down = [false; 2];
        let mut left_stick = [0.0f32; 2];
        let mut right_stick = [0.0f32; 2];
        let mut hand_rays: [Option<(glam::Vec3, glam::Vec3)>; 2] = [None, None];
        let mut tracked_hands: [Option<crate::TrackedHand>; 2] = [None, None];
        let mut trig_vals = [0.0f32; 2];
        let mut sqz_vals = [0.0f32; 2];
        let prev_active_hand = self.active_hand;

        if let Some(actions) = &self.actions {
            if self.focused {
                let _ = self.session.sync_actions(&[xr::ActiveActionSet::new(&actions.set)]);
            }
            toggle_pressed = actions
                .toggle_ui
                .state(&self.session, xr::Path::NULL)
                .ok()
                .is_some_and(|s| s.is_active && s.current_state);
            recenter_pressed = actions
                .recenter_ui
                .state(&self.session, xr::Path::NULL)
                .ok()
                .is_some_and(|s| s.is_active && s.current_state);

            for (idx, hand_path) in actions.hands.iter().enumerate() {
                primary_btn_down[idx] = actions
                    .primary_btn
                    .state(&self.session, *hand_path)
                    .ok()
                    .is_some_and(|s| s.is_active && s.current_state);
                let trig = actions
                    .trigger
                    .state(&self.session, *hand_path)
                    .ok()
                    .filter(|s| s.is_active)
                    .map_or(0.0, |s| s.current_state);
                let sqz = actions
                    .squeeze
                    .state(&self.session, *hand_path)
                    .ok()
                    .filter(|s| s.is_active)
                    .map_or(0.0, |s| s.current_state);
                trig_vals[idx] = trig;
                sqz_vals[idx] = sqz;

                let valid = xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID;
                let trig_touch = actions
                    .trigger_touch
                    .state(&self.session, *hand_path)
                    .ok()
                    .is_some_and(|s| s.is_active && s.current_state);
                let thumb_touch = actions
                    .thumb_touch
                    .state(&self.session, *hand_path)
                    .ok()
                    .is_some_and(|s| s.is_active && s.current_state);

                let tracked_hand_joints = self.hand_trackers[idx]
                    .as_ref()
                    .and_then(|ht| self.local.locate_hand_joints(ht, frame.predicted_display_time).ok().flatten());
                let fingers = tracked_hand_joints
                    .as_ref()
                    .and_then(hand_joints_to_curls)
                    .unwrap_or_else(|| controller_finger_curls(trig, trig_touch, sqz, thumb_touch));
                let bare_palm_pose = tracked_hand_joints.as_ref().and_then(|joints| {
                    let palm = joints[0];
                    palm.location_flags.contains(valid).then(|| pose(palm.pose))
                });

                let aim_active = actions.aim_pose.is_active(&self.session, *hand_path).unwrap_or(false);
                let mut aim_local_pose = None;
                if aim_active
                    && let Ok(loc) = actions.aim_spaces[idx].locate(&self.local, frame.predicted_display_time)
                    && loc.location_flags.contains(valid)
                {
                    let p = pose(loc.pose);
                    let raw_dir = p.orientation * glam::Vec3::NEG_Z;
                    hand_rays[idx] = Some(self.hand_smoothers[idx].update_ray(p.position, raw_dir, dt));
                    aim_local_pose = Some(p);
                }
                let grip_active = actions.grip_pose.is_active(&self.session, *hand_path).unwrap_or(false);
                let grip_local_pose = if grip_active
                    && let Ok(loc) = actions.grip_spaces[idx].locate(&self.local, frame.predicted_display_time)
                    && loc.location_flags.contains(valid)
                {
                    Some(pose(loc.pose))
                } else {
                    bare_palm_pose.or(aim_local_pose)
                };
                let aim_world_opt = aim_local_pose.and_then(|ap| anchor_copy.world_matrix(ap));
                if let Some(gp) = grip_local_pose
                    && let Some(grip_world) = anchor_copy.world_matrix(gp)
                    && let Some(rotation) = crate::stereo_view::xr_hand_to_sl_wrist(aim_world_opt, grip_world, idx == 1)
                {
                    let aim_world = aim_world_opt.unwrap_or(grip_world);
                    let aim_origin = aim_world.w_axis.truncate();
                    let aim_dir = (-aim_world.z_axis.truncate()).normalize_or(glam::Vec3::X);
                    tracked_hands[idx] = Some(crate::TrackedHand {
                        position: grip_world.w_axis.truncate(),
                        rotation,
                        aim_origin,
                        aim_dir,
                        trigger: trig,
                        squeeze: sqz,
                        fingers,
                    });
                }
            }

            let read_stick = |hand_path: xr::Path| -> [f32; 2] {
                if let Ok(stick) = actions.thumbstick.state(&self.session, hand_path)
                    && stick.is_active
                {
                    let sx = if stick.current_state.x.abs() > STICK_DEADZONE {
                        stick.current_state.x
                    } else {
                        0.0
                    };
                    let sy = if stick.current_state.y.abs() > STICK_DEADZONE {
                        stick.current_state.y
                    } else {
                        0.0
                    };
                    [sx, sy]
                } else {
                    [0.0, 0.0]
                }
            };
            left_stick = read_stick(actions.hands[0]);
            right_stick = read_stick(actions.hands[1]);
        }

        let toggle_req = std::mem::take(&mut self.pending_toggle_req);
        let recenter_req = std::mem::take(&mut self.pending_recenter_req);
        let show_req = std::mem::take(&mut self.pending_show_req);
        let toggle_edge = (toggle_pressed && !self.prev_toggle_btn) || toggle_req;
        let recenter_edge = (recenter_pressed && !self.prev_recenter_btn) || recenter_req;
        self.prev_toggle_btn = toggle_pressed;
        self.prev_recenter_btn = recenter_pressed;

        if toggle_edge {
            self.ui_visible = !self.ui_visible;
            self.ui_grab = GrabMode::None;
            self.ui_grab_hovered = false;
            if self.ui_visible {
                self.ui_panel_pose = None;
            }
        } else if show_req && !self.ui_visible {
            self.ui_visible = true;
            self.ui_grab = GrabMode::None;
            self.ui_grab_hovered = false;
            self.ui_panel_pose = None;
        }
        if recenter_edge {
            self.ui_grab = GrabMode::None;
            self.ui_grab_hovered = false;
            self.ui_panel_pose = None;
        }
        if self.ui_visible && self.ui_panel_pose.is_none() {
            self.ui_panel_pose = Some(compute_panel_pose(head.pose, self.ui_panel_distance_m));
        }

        let prev_trig_latched = self.trigger_latched;
        let prev_sqz_latched = self.squeeze_latched;
        let (ctrl_primary_down, ctrl_secondary_down) = update_hand_buttons(
            &mut self.active_hand,
            &mut self.trigger_latched,
            &mut self.squeeze_latched,
            &mut self.prev_primary_btn,
            trig_vals,
            sqz_vals,
            [hand_rays[0].is_some(), hand_rays[1].is_some()],
            primary_btn_down,
            self.focused,
        );
        if self.active_hand != prev_active_hand {
            self.hand_smoothers[prev_active_hand].reset_click();
        }
        if (self.trigger_latched[self.active_hand] && !prev_trig_latched[self.active_hand])
            || (self.squeeze_latched[self.active_hand] && !prev_sqz_latched[self.active_hand])
        {
            log::debug!(
                "XR click edge: hand={}, trig={:.2}, sqz={:.2}, primary={}, secondary={}",
                self.active_hand,
                trig_vals[self.active_hand],
                sqz_vals[self.active_hand],
                ctrl_primary_down,
                ctrl_secondary_down
            );
        }
        let world_laser = |origin: glam::Vec3, dir: glam::Vec3| -> VrHandLaser {
            let world_dist = world_target.hit_distance.map(|d| d.clamp(0.05, 64.0));
            let len = world_dist.unwrap_or(8.0);
            let hit_point = world_dist.map(|d| origin + dir * d);
            VrHandLaser {
                origin,
                dir,
                length: len,
                hit_point,
                on_panel: false,
                interactive: world_target.interactive,
                active: true,
                pressed: ctrl_primary_down || ctrl_secondary_down,
            }
        };
        let raw_primary_down = self.ui_visible && ctrl_primary_down;
        let raw_secondary_down = self.ui_visible && ctrl_secondary_down;
        let primary_pressed_edge = raw_primary_down && !self.prev_primary_down;
        let primary_released_edge = !raw_primary_down && self.prev_primary_down;
        self.prev_primary_down = raw_primary_down;
        self.hand_lasers = [None, None];
        self.ui_grab_hovered = false;
        let mut left_stick_used_for_grab = false;
        let mut hand_uvs: [Option<[f32; 2]>; 2] = [None; 2];

        let (pointer_uv, used_hand) = if self.ui_visible
            && let Some(panel_pose_xr) = self.ui_panel_pose
        {
            let mut panel_pose = pose(panel_pose_xr);
            let head_pos = pose(head.pose).position;
            let panel_pts = [self.ui_size[0].max(1280) as f32, self.ui_size[1].max(800) as f32];
            let mut active_uv = None;
            let mut used = 2u8;

            match self.ui_grab {
                GrabMode::Holding {
                    hand,
                    started,
                    mut moved,
                    mut ray_dist,
                    bar_to_panel_local,
                } => {
                    used = hand as u8;
                    if hand == 0 {
                        left_stick_used_for_grab = true;
                    }
                    let stick_y = if hand == 0 {
                        if left_stick[1].abs() > 0.01 {
                            left_stick[1]
                        } else {
                            right_stick[1]
                        }
                    } else if right_stick[1].abs() > 0.01 {
                        right_stick[1]
                    } else {
                        if left_stick[1].abs() > 0.01 {
                            left_stick_used_for_grab = true;
                        }
                        left_stick[1]
                    };
                    if stick_y.abs() > 0.01 {
                        ray_dist = (ray_dist + stick_y * UI_PANEL_DIST_SPEED_MPS * dt).clamp(0.45, UI_PANEL_DISTANCE_MAX_M);
                        moved = true;
                    }
                    if let Some((origin, dir)) = hand_rays[hand] {
                        let target_grab = origin + dir * ray_dist;
                        let target_rot = face_head_rotation(target_grab, head_pos);
                        let target_center = target_grab + target_rot * glam::Vec3::new(bar_to_panel_local.x, bar_to_panel_local.y, 0.0);
                        if (target_center - panel_pose.position).length() > 0.025 {
                            moved = true;
                        }
                        let blend = (dt * 18.0).clamp(0.15, 0.85);
                        panel_pose.position = panel_pose.position.lerp(target_center, blend);
                        panel_pose.orientation = panel_pose.orientation.slerp(target_rot, blend);
                        self.ui_panel_pose = Some(pose_to_xr(panel_pose));
                        self.ui_panel_distance_m = (panel_pose.position - head_pos)
                            .length()
                            .clamp(UI_PANEL_DISTANCE_MIN_M, UI_PANEL_DISTANCE_MAX_M);

                        let (_, _, eff_panel_h) = cylinder_dimensions(
                            self.ui_panel_distance_m,
                            self.ui_cyl_arc_rad,
                            self.ui_cyl_height_m,
                            self.ui_panel_height_m,
                        );
                        let bar_world = grab_bar_pose(panel_pose, eff_panel_h).position;
                        let len = (bar_world - origin).length().clamp(0.05, 12.0);
                        self.hand_lasers[hand] = Some(VrHandLaser {
                            origin,
                            dir,
                            length: len,
                            hit_point: Some(bar_world),
                            on_panel: true,
                            interactive: false,
                            active: true,
                            pressed: true,
                        });
                    }
                    if !self.trigger_latched[hand] && !primary_btn_down[hand] || primary_released_edge {
                        if !moved && started.elapsed().as_secs_f32() <= GRAB_CLICK_MAX_SECS {
                            self.ui_grab = GrabMode::Latched { hand };
                        } else {
                            self.ui_grab = GrabMode::None;
                        }
                    } else {
                        self.ui_grab = GrabMode::Holding {
                            hand,
                            started,
                            moved,
                            ray_dist,
                            bar_to_panel_local,
                        };
                    }
                }
                GrabMode::Latched { hand } => {
                    used = hand as u8;
                    let stick_y = if hand == 0 {
                        if left_stick[1].abs() > 0.01 {
                            left_stick_used_for_grab = true;
                            left_stick[1]
                        } else {
                            right_stick[1]
                        }
                    } else if right_stick[1].abs() > 0.01 {
                        right_stick[1]
                    } else {
                        if left_stick[1].abs() > 0.01 {
                            left_stick_used_for_grab = true;
                        }
                        left_stick[1]
                    };
                    if stick_y.abs() > 0.01 {
                        let (new_pose, new_dist) = adjust_panel_distance(panel_pose, head_pos, stick_y, dt);
                        panel_pose = new_pose;
                        self.ui_panel_pose = Some(pose_to_xr(panel_pose));
                        self.ui_panel_distance_m = new_dist;
                    }
                    let (_, _, eff_panel_h) = cylinder_dimensions(
                        self.ui_panel_distance_m,
                        self.ui_cyl_arc_rad,
                        self.ui_cyl_height_m,
                        self.ui_panel_height_m,
                    );
                    let bar_pose = grab_bar_pose(panel_pose, eff_panel_h);
                    if let Some((origin, dir)) = hand_rays[self.active_hand] {
                        let (len, hit_point) = ray_quad_uv_dist(origin, dir, bar_pose, GRAB_BAR_WIDTH_M + 0.08, GRAB_BAR_HEIGHT_M + 0.04)
                            .map_or((1.8, None), |(_, d)| (d.clamp(0.05, 12.0), Some(origin + dir * d)));
                        self.hand_lasers[self.active_hand] = Some(VrHandLaser {
                            origin,
                            dir,
                            length: len,
                            hit_point,
                            on_panel: true,
                            interactive: false,
                            active: true,
                            pressed: true,
                        });
                    }
                    if primary_pressed_edge {
                        self.ui_grab = GrabMode::None;
                    }
                }
                GrabMode::None => {
                    let cyl_r = self.ui_panel_distance_m.clamp(UI_PANEL_DISTANCE_MIN_M, UI_PANEL_DISTANCE_MAX_M);
                    let (cyl_arc, cyl_h, eff_panel_h) =
                        cylinder_dimensions(cyl_r, self.ui_cyl_arc_rad, self.ui_cyl_height_m, self.ui_panel_height_m);
                    let bar_pose = grab_bar_pose(panel_pose, eff_panel_h);
                    if hand_rays[0].is_some() || hand_rays[1].is_some() {
                        used = self.active_hand as u8;
                        // Raycast BOTH hands independently against the curved cylinder so
                        // dual-controller typing shows live cursor dots and registers
                        // overlapping rapid taps on both hands simultaneously.
                        for idx in 0..2 {
                            let Some((origin, dir)) = hand_rays[idx] else {
                                self.hand_smoothers[idx].reset_click();
                                continue;
                            };
                            let hand_pressed = self.focused && self.trigger_latched[idx];
                            let hand_trig_edge = hand_pressed && !prev_trig_latched[idx];
                            let is_active = idx == self.active_hand;
                            let bar_hit = if is_active {
                                ray_quad_uv_dist(origin, dir, bar_pose, GRAB_BAR_WIDTH_M + 0.08, GRAB_BAR_HEIGHT_M + 0.04)
                            } else {
                                None
                            };
                            if let Some((_, dist)) = bar_hit {
                                self.ui_grab_hovered = true;
                                self.hand_smoothers[idx].reset_click();
                                let hit_world = origin + dir * dist;
                                self.hand_lasers[idx] = Some(VrHandLaser {
                                    origin,
                                    dir,
                                    length: dist.clamp(0.05, 12.0),
                                    hit_point: Some(hit_world),
                                    on_panel: true,
                                    interactive: false,
                                    active: true,
                                    pressed: raw_primary_down || raw_secondary_down,
                                });
                                if primary_pressed_edge {
                                    let delta = panel_pose.position - hit_world;
                                    let panel_right = panel_pose.orientation * glam::Vec3::X;
                                    let panel_up = panel_pose.orientation * glam::Vec3::Y;
                                    let bar_to_panel_local = glam::Vec2::new(delta.dot(panel_right), delta.dot(panel_up));
                                    if idx == 0 {
                                        left_stick_used_for_grab = true;
                                    }
                                    self.ui_grab = GrabMode::Holding {
                                        hand: idx,
                                        started: now_instant,
                                        moved: false,
                                        ray_dist: dist.clamp(0.45, UI_PANEL_DISTANCE_MAX_M),
                                        bar_to_panel_local,
                                    };
                                }
                            } else if let Some((raw_uv, _dist)) = ray_cylinder_uv_dist(origin, dir, panel_pose, cyl_r, cyl_arc, cyl_h) {
                                let stabilize = is_active && world_target.ui_owns_pointer;
                                let uv = if stabilize {
                                    let pt = self.hand_smoothers[idx].stabilize_ui_point(
                                        [raw_uv[0] * panel_pts[0], raw_uv[1] * panel_pts[1]],
                                        hand_pressed,
                                        UI_CLICK_DEADZONE_PT,
                                    );
                                    [(pt[0] / panel_pts[0]).clamp(0.0, 1.0), (pt[1] / panel_pts[1]).clamp(0.0, 1.0)]
                                } else {
                                    let pt = self.hand_smoothers[idx].stabilize_ui_point(
                                        [raw_uv[0] * panel_pts[0], raw_uv[1] * panel_pts[1]],
                                        hand_pressed,
                                        UI_CLICK_DEADZONE_PT * 0.65,
                                    );
                                    [(pt[0] / panel_pts[0]).clamp(0.0, 1.0), (pt[1] / panel_pts[1]).clamp(0.0, 1.0)]
                                };
                                hand_uvs[idx] = Some(uv);
                                if hand_trig_edge {
                                    self.hand_press_seq[idx] = self.hand_press_seq[idx].wrapping_add(1);
                                    self.hand_press_uv[idx] = Some(uv);
                                }
                                let hit_point = cylinder_point_world(panel_pose, cyl_r, cyl_arc, cyl_h, uv);
                                let len = (hit_point - origin).length().clamp(0.05, 12.0);
                                let laser_pressed = if is_active {
                                    raw_primary_down || raw_secondary_down
                                } else {
                                    hand_pressed
                                };
                                if is_active && !world_target.ui_owns_pointer {
                                    self.hand_smoothers[idx].reset_click();
                                    self.hand_lasers[idx] = Some(world_laser(origin, dir));
                                    active_uv = Some(raw_uv);
                                } else {
                                    self.hand_lasers[idx] = Some(VrHandLaser {
                                        origin,
                                        dir,
                                        length: len,
                                        hit_point: Some(hit_point),
                                        on_panel: true,
                                        interactive: false,
                                        active: true,
                                        pressed: laser_pressed,
                                    });
                                    if is_active {
                                        active_uv = Some(uv);
                                    }
                                }
                            } else {
                                self.hand_smoothers[idx].reset_click();
                                if is_active {
                                    self.hand_lasers[idx] = Some(world_laser(origin, dir));
                                } else {
                                    self.hand_lasers[idx] = Some(VrHandLaser {
                                        origin,
                                        dir,
                                        length: 1.2,
                                        hit_point: None,
                                        on_panel: false,
                                        interactive: false,
                                        active: false,
                                        pressed: false,
                                    });
                                }
                            }
                        }
                    } else {
                        let hp = pose(head.pose);
                        active_uv =
                            ray_cylinder_uv_dist(hp.position, hp.orientation * glam::Vec3::NEG_Z, panel_pose, cyl_r, cyl_arc, cyl_h)
                                .map(|(uv, _)| uv);
                    }
                }
            }
            (active_uv, used)
        } else {
            self.ui_grab = GrabMode::None;
            self.hand_smoothers[0].reset_click();
            self.hand_smoothers[1].reset_click();
            let used = if let Some((origin, dir)) = hand_rays[self.active_hand] {
                self.hand_lasers[self.active_hand] = Some(world_laser(origin, dir));
                self.active_hand as u8
            } else {
                2u8
            };
            (None, used)
        };

        let grab_active = !matches!(self.ui_grab, GrabMode::None);
        let (scroll_delta, raw_turn) = route_right_stick(right_stick, self.ui_visible, pointer_uv.is_some(), grab_active);
        let turn_stick = if self.focused { raw_turn } else { 0.0 };
        let move_stick = if self.focused && !left_stick_used_for_grab {
            left_stick
        } else {
            [0.0, 0.0]
        };
        let world_ray = hand_rays[self.active_hand]
            .and_then(|(origin, dir)| anchor_copy.local_ray_to_world(origin, dir))
            .or_else(|| tracked_hands[self.active_hand].map(|h| (h.aim_origin, h.aim_dir)));
        let (world_ray_origin, world_ray_dir) = match world_ray {
            Some((o, d)) => (Some(o.to_array()), Some(d.to_array())),
            None => (None, None),
        };

        self.ui_seq = self.ui_seq.wrapping_add(1);
        let ui_input = crate::VrUiInput {
            ui_visible: self.ui_visible,
            pointer_uv,
            primary_down: raw_primary_down && !grab_active && !self.ui_grab_hovered,
            secondary_down: raw_secondary_down && !grab_active && !self.ui_grab_hovered,
            world_primary_down: ctrl_primary_down && !grab_active && !self.ui_grab_hovered,
            world_secondary_down: ctrl_secondary_down && !grab_active && !self.ui_grab_hovered,
            world_ray_origin,
            world_ray_dir,
            scroll_delta,
            move_stick,
            turn_stick,
            grab_active,
            active_hand: used_hand,
            seq: self.ui_seq,
            hand_uvs,
            hand_primary_down: [
                self.focused && self.trigger_latched[0] && !grab_active && !self.ui_grab_hovered,
                self.focused && self.trigger_latched[1] && !grab_active && !self.ui_grab_hovered,
            ],
            hand_press_seq: self.hand_press_seq,
            hand_press_uv: self.hand_press_uv,
        };

        let mut output = Vec::new();
        for i in 0..2 {
            let index = self.swaps[i].acquire_image()? as usize;
            self.swaps[i].wait_image(xr::Duration::INFINITE)?;
            self.acquired[i] = index;
            output.push(match &self.staging {
                Some(staging) => staging[i].clone(),
                None => self.images[i][index].clone(),
            });
        }
        self.frame = Some((
            frame.predicted_display_time,
            views,
            [cameras[0].projection * cameras[0].view, cameras[1].projection * cameras[1].view],
            cameras,
        ));
        Ok(Some(Eyes {
            cameras,
            head_rotation,
            head_world_rotation,
            head_position,
            hands: tracked_hands,
            reference_changed,
            textures: [output.remove(0), output.remove(0)],
            ui_input,
        }))
    }
    pub fn output_template(&self) -> &wgpu::Texture {
        self.staging.as_ref().map_or(&self.images[0][0], |eyes| &eyes[0])
    }

    pub fn grades_on_submission(&self) -> bool {
        self.submission.is_some()
    }

    pub fn end(&mut self, grade: [f32; 2]) -> Result<()> {
        let (time, views, _, _) = self.frame.take().ok_or("No acquired XR frame")?;
        if let Some(submission) = &self.submission {
            let targets = std::array::from_fn(|i| self.images[i][self.acquired[i]].clone());
            submission.encode_colour(
                &self.device,
                &self.queue,
                &targets,
                grade,
                [submission.sources[0].format().is_srgb(), true],
            );
        } else if let Some(staging) = &self.staging {
            // after the eyes' drawing on the same queue, before the release
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("XR world eye copy"),
            });
            for (i, eye) in staging.iter().enumerate() {
                encoder.copy_texture_to_texture(
                    eye.as_image_copy(),
                    self.images[i][self.acquired[i]].as_image_copy(),
                    wgpu::Extent3d {
                        width: self.width,
                        height: self.height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            // OpenXR takes the image back in the colour attachment layout; the
            // copy left it as a transfer destination. An empty pass that keeps
            // its content moves it there.
            for (i, eyes) in self.images.iter().enumerate() {
                let view = eyes[self.acquired[i]].create_view(&wgpu::TextureViewDescriptor::default());
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("XR world eye layout"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            self.queue.submit([encoder.finish()]);
        }
        for swap in &mut self.swaps {
            swap.release_image()?;
        }
        let rect = xr::Rect2Di {
            offset: xr::Offset2Di { x: 0, y: 0 },
            extent: xr::Extent2Di {
                width: self.width as i32,
                height: self.height as i32,
            },
        };
        let layers: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                xr::CompositionLayerProjectionView::new().pose(v.pose).fov(v.fov).sub_image(
                    xr::SwapchainSubImage::new()
                        .swapchain(&self.swaps[i])
                        .image_array_index(0)
                        .image_rect(rect),
                )
            })
            .collect();
        let proj_layer = xr::CompositionLayerProjection::new().space(&self.local).views(&layers);
        self.stream.end(time, xr::EnvironmentBlendMode::OPAQUE, &[&proj_layer])?;
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Teardown only: keep runtime-owned images alive until submitted
        // rendering completes; a lost device has nothing left to finish.
        let _ = crate::device_lost::poll_guarded(&self.device, wgpu::PollType::wait_indefinitely());
        self.images.clear();
    }
}
/// The runtime's image format code for an eye format.
#[cfg(not(target_os = "macos"))]
fn raw_format(format: wgpu::TextureFormat) -> Result<u32> {
    let raw = match format {
        wgpu::TextureFormat::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
        wgpu::TextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        wgpu::TextureFormat::Bgra8UnormSrgb => vk::Format::B8G8R8A8_SRGB,
        wgpu::TextureFormat::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
        _ => return Err("Unsupported eye output format".into()),
    };
    Ok(raw.as_raw() as u32)
}
#[cfg(target_os = "macos")]
fn raw_format(format: wgpu::TextureFormat) -> Result<u32> {
    crate::xr_device::image_format(format)
}

fn alt_channel_order(format: wgpu::TextureFormat) -> Option<wgpu::TextureFormat> {
    match format.remove_srgb_suffix() {
        wgpu::TextureFormat::Bgra8Unorm => Some(wgpu::TextureFormat::Rgba8Unorm),
        wgpu::TextureFormat::Rgba8Unorm => Some(wgpu::TextureFormat::Bgra8Unorm),
        _ => None,
    }
}

fn choose_eye_format(viewer_format: wgpu::TextureFormat, offered: &[u32]) -> Result<wgpu::TextureFormat> {
    let mut candidates = Vec::with_capacity(4);
    candidates.push(viewer_format.add_srgb_suffix());
    if let Some(alt) = alt_channel_order(viewer_format) {
        candidates.push(alt.add_srgb_suffix());
    }
    candidates.push(viewer_format.remove_srgb_suffix());
    if let Some(alt) = alt_channel_order(viewer_format) {
        candidates.push(alt.remove_srgb_suffix());
    }
    for cand in candidates {
        if offered.contains(&raw_format(cand)?) {
            return Ok(cand);
        }
    }
    Err("Runtime does not support the viewer output format".into())
}
fn pose(p: xr::Posef) -> Pose {
    Pose {
        position: glam::Vec3::new(p.position.x, p.position.y, p.position.z),
        orientation: glam::Quat::from_xyzw(p.orientation.x, p.orientation.y, p.orientation.z, p.orientation.w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(width: u32, height: u32) -> xr::ViewConfigurationView {
        xr::ViewConfigurationView {
            recommended_image_rect_width: width,
            recommended_image_rect_height: height,
            max_image_rect_width: 4096,
            max_image_rect_height: 4096,
            recommended_swapchain_sample_count: 1,
            max_swapchain_sample_count: 1,
        }
    }

    #[test]
    fn resolution_defaults_follow_runtime_shape_and_main_cap() {
        assert_eq!(eye_resolution(None, &view(1440, 1600), &view(1440, 1600), 8192), [1440, 1600]);
        assert_eq!(eye_resolution(None, &view(2000, 1800), &view(1800, 2200), 8192), [2000, 2200]);
        assert_eq!(eye_resolution(None, &view(2688, 2688), &view(2688, 2688), 8192), [2688, 2688]);
        let mut right = view(1000, 1000);
        right.max_image_rect_width = 1200;
        assert_eq!(eye_resolution(Some([2560, 2160]), &view(1000, 1000), &right, 2000), [1200, 2000]);
        assert_eq!(
            eye_resolution(Some([2048, 2304]), &view(1440, 1600), &view(1440, 1600), 8192),
            [2048, 2304]
        );
    }

    #[test]
    fn inferred_valid_head_is_renderable_but_cannot_drive_movement() {
        let valid = xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID;
        assert!(!head_tracked(valid));
        assert!(!head_tracked(valid | xr::SpaceLocationFlags::ORIENTATION_TRACKED));
        assert!(head_tracked(
            valid | xr::SpaceLocationFlags::POSITION_TRACKED | xr::SpaceLocationFlags::ORIENTATION_TRACKED
        ));
    }

    #[test]
    fn compute_panel_pose_and_ray_quad_uv_hit_center_and_corners() {
        let head = xr::Posef {
            orientation: xr::Quaternionf::IDENTITY,
            position: xr::Vector3f { x: 0.0, y: 1.6, z: 0.0 },
        };
        let panel_xr = compute_panel_pose(head, 1.5);
        let panel = pose(panel_xr);
        assert!((panel.position.z - (-1.5)).abs() < 1e-4);
        let center_uv = ray_quad_uv(glam::Vec3::new(0.0, 1.6, 0.0), glam::Vec3::NEG_Z, panel, 2.0, 1.0);
        let [u, v] = center_uv.expect("center ray hits");
        assert!((u - 0.5).abs() < 1e-4);
        assert!((v - 0.46).abs() < 1e-4);

        let top_left_target = panel.position + glam::Vec3::new(-1.0, 0.5, 0.0);
        let tl_uv =
            ray_quad_uv(glam::Vec3::ZERO, (top_left_target - glam::Vec3::ZERO).normalize(), panel, 2.0, 1.0).expect("top-left hits");
        assert!(tl_uv[0].abs() < 1e-4);
        assert!(tl_uv[1].abs() < 1e-4);

        assert!(ray_quad_uv(glam::Vec3::ZERO, glam::Vec3::Z, panel, 2.0, 1.0).is_none());
        assert!(ray_quad_uv(glam::Vec3::ZERO, glam::Vec3::new(5.0, 0.0, -1.5), panel, 2.0, 1.0).is_none());
    }

    #[test]
    fn laser_smoother_stabilizes_clicks_and_drags() {
        let mut s = LaserSmoother::default();
        let (p0, d0) = s.update_ray(glam::Vec3::ZERO, glam::Vec3::NEG_Z, 1.0 / 90.0);
        assert_eq!(p0, glam::Vec3::ZERO);
        assert!((d0 - glam::Vec3::NEG_Z).length() < 1e-4);

        let anchor = [500.0, 300.0];
        assert_eq!(s.stabilize_ui_point(anchor, true, UI_CLICK_DEADZONE_PT), anchor);
        // Small tremor during trigger squeeze stays locked on the anchor.
        assert_eq!(s.stabilize_ui_point([510.0, 308.0], true, UI_CLICK_DEADZONE_PT), anchor);
        // Release within deadzone releases at the exact press location.
        assert_eq!(s.stabilize_ui_point([512.0, 305.0], false, UI_CLICK_DEADZONE_PT), anchor);

        // Moving past the deadzone starts a smooth drag.
        assert_eq!(s.stabilize_ui_point(anchor, true, UI_CLICK_DEADZONE_PT), anchor);
        let dragged = [545.0, 300.0];
        assert_eq!(s.stabilize_ui_point(dragged, true, UI_CLICK_DEADZONE_PT), dragged);
        assert_eq!(s.stabilize_ui_point([550.0, 300.0], false, UI_CLICK_DEADZONE_PT), [550.0, 300.0]);
    }

    #[test]
    fn vr_ui_overlay_wgsl_shaders_validate() {
        for (name, src) in [("quad", VR_UI_QUAD_WGSL), ("beam", VR_UI_BEAM_WGSL), ("mip", VR_UI_MIP_WGSL)] {
            let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name} wgsl parse failed: {e}"));
            let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default());
            validator
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name} wgsl validate failed: {e}"));
        }
    }

    #[test]
    fn grab_bar_and_distance_adjustment_behave_cleanly() {
        let head = glam::Vec3::new(0.0, 1.6, 0.0);
        let panel = Pose {
            position: glam::Vec3::new(0.0, 1.6, -1.5),
            orientation: glam::Quat::IDENTITY,
        };
        let bar = grab_bar_pose(panel, 1.0);
        assert!(bar.position.y < panel.position.y - 0.5);
        assert!((bar.position.z - panel.position.z).abs() < 1e-4);

        let (pushed, d_far) = adjust_panel_distance(panel, head, 1.0, 0.25);
        assert!(d_far > 1.5);
        assert!((pushed.position.z - (-d_far)).abs() < 1e-4);

        let (pulled, d_near) = adjust_panel_distance(panel, head, -1.0, 0.25);
        assert!(d_near < 1.5);
        assert!((pulled.position.z - (-d_near)).abs() < 1e-4);

        let (_, d_min) = adjust_panel_distance(panel, head, -10.0, 5.0);
        assert!((d_min - UI_PANEL_DISTANCE_MIN_M).abs() < 1e-4);
        let (_, d_max) = adjust_panel_distance(panel, head, 10.0, 5.0);
        assert!((d_max - UI_PANEL_DISTANCE_MAX_M).abs() < 1e-4);

        let verts = build_grab_bar_verts(panel, 1.0, true, false);
        assert!(!verts.is_empty());
        assert_eq!(verts.len() % 3, 0);
        assert!(verts.len() < MAX_BEAM_VERTICES);
    }

    #[test]
    fn xr_cylinder_mesh_and_raycast_cover_wrap_around_wings() {
        let radius = 1.25;
        let arc_rad = 260.0_f32.to_radians();
        let height_m = 1.5;
        let panel = Pose {
            position: glam::Vec3::new(0.0, 1.6, -radius),
            orientation: glam::Quat::IDENTITY,
        };
        let eye = glam::Vec3::new(0.0, 1.6, 0.0);

        let verts = build_spatial_cylinder_verts(panel, radius, arc_rad, height_m);
        assert_eq!(verts.len(), CYL_VERTS);

        // Straight ahead hits the exact center (0.5, 0.5) at distance = radius.
        let (uv_c, d_c) = ray_cylinder_uv_dist(eye, glam::Vec3::NEG_Z, panel, radius, arc_rad, height_m).expect("center hit");
        assert!((uv_c[0] - 0.5).abs() < 1e-4 && (uv_c[1] - 0.5).abs() < 1e-4, "center uv: {uv_c:?}");
        assert!((d_c - radius).abs() < 1e-4);

        // Pointing 100 degrees left and right hits the curved side wings cleanly.
        let ang = 100.0_f32.to_radians();
        let left_dir = glam::Vec3::new(-ang.sin(), 0.0, -ang.cos());
        let (uv_l, d_l) = ray_cylinder_uv_dist(eye, left_dir, panel, radius, arc_rad, height_m).expect("left wing hit");
        assert!(uv_l[0] < 0.2, "left wing u should be < 0.2: {uv_l:?}");
        assert!((d_l - radius).abs() < 1e-4);

        let right_dir = glam::Vec3::new(ang.sin(), 0.0, -ang.cos());
        let (uv_r, d_r) = ray_cylinder_uv_dist(eye, right_dir, panel, radius, arc_rad, height_m).expect("right wing hit");
        assert!(uv_r[0] > 0.8, "right wing u should be > 0.8: {uv_r:?}");
        assert!((d_r - radius).abs() < 1e-4);

        // Straight behind the user falls in the open gap.
        assert!(ray_cylinder_uv_dist(eye, glam::Vec3::Z, panel, radius, arc_rad, height_m).is_none());

        // Round-trip point matches ray hit.
        let hit_world = cylinder_point_world(panel, radius, arc_rad, height_m, uv_r);
        assert!(hit_world.abs_diff_eq(eye + right_dir * d_r, 1e-4));

        // Shared canvas rect expands symmetrically around native bounds.
        let (cmin, cmax) = crate::vr_cylinder_rect([0.0, 0.0], [1000.0, 600.0]);
        assert!(((cmax[0] - cmin[0]) - 1000.0 * crate::VR_UI_CYL_WIDTH_MULT).abs() < 1e-3);
        assert!(((cmax[1] - cmin[1]) - 600.0 * crate::VR_UI_CYL_HEIGHT_MULT).abs() < 1e-3);

        // Aspect ratio stays strictly constant across the entire min..max distance range.
        let ref_arc = (1.75_f32 / UI_PANEL_DISTANCE_DEFAULT_M) * crate::VR_UI_CYL_WIDTH_MULT;
        let ref_cyl_h = 1.0_f32 * crate::VR_UI_CYL_HEIGHT_MULT;
        let ref_panel_h = 1.0_f32;
        let ref_aspect = (ref_arc * UI_PANEL_DISTANCE_DEFAULT_M) / ref_cyl_h;
        for dist in [0.55_f32, 0.85, 1.25, 2.0, 3.2] {
            let (arc, ch, ph) = cylinder_dimensions(dist, ref_arc, ref_cyl_h, ref_panel_h);
            assert!(arc <= MAX_CYL_ARC_RAD + 1e-4);
            let aspect = (arc * dist) / ch;
            assert!((aspect - ref_aspect).abs() < 1e-3, "dist {dist}: aspect {aspect} vs {ref_aspect}");
            assert!((ph / ch - ref_panel_h / ref_cyl_h).abs() < 1e-4);
            if dist >= 1.5 {
                assert!((ch - ref_cyl_h).abs() < 1e-4, "far dist keeps fixed physical height");
            }
        }
    }

    #[test]
    fn route_right_stick_separates_turn_from_scroll_and_grab() {
        assert_eq!(route_right_stick([0.9, -0.5], true, true, true), ([0.0, 0.0], 0.0));
        assert_eq!(route_right_stick([0.1, 0.8], true, true, false), ([0.0, 0.8], 0.0));
        assert_eq!(route_right_stick([0.75, 0.1], true, true, false), ([0.0, 0.0], 0.75));
        assert_eq!(route_right_stick([-0.6, 0.8], true, false, false), ([0.0, 0.0], -0.6));
        assert_eq!(route_right_stick([-0.6, 0.8], false, false, false), ([0.0, 0.0], -0.6));
    }

    #[test]
    fn update_hand_buttons_separates_trigger_from_quest_grip_and_prevents_hand_steal() {
        let mut active = 1;
        let mut trig = [false; 2];
        let mut sqz = [false; 2];
        let mut pbtn = [false; 2];

        // Casual Quest grip (0.55) resting under middle finger must NOT trigger right click.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.0, 0.55],
                [true, true],
                [false, false],
                true
            ),
            (false, false)
        );
        assert!(!sqz[1]);

        // Deliberate grip (0.88) with trigger released DOES trigger right click only.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.0, 0.88],
                [true, true],
                [false, false],
                true
            ),
            (false, true)
        );
        assert!(sqz[1]);

        // Release grip below release threshold.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.0, 0.30],
                [true, true],
                [false, false],
                true
            ),
            (false, false)
        );

        // Pulling trigger while grip is also pressed fires ONLY left click.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.70],
                [0.0, 0.90],
                [true, true],
                [false, false],
                true
            ),
            (true, false)
        );
        assert!(trig[1]);
        assert!(!sqz[1]);

        // Release both.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.0, 0.0],
                [true, true],
                [false, false],
                true
            ),
            (false, false)
        );

        // Holding grip on left hand (0) while pulling trigger on right hand (1)
        // must switch active_hand to 1 and fire ONLY primary (left click).
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.90, 0.0],
                [true, true],
                [false, false],
                true
            ),
            (false, true)
        );
        assert_eq!(active, 0);
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.75],
                [0.90, 0.0],
                [true, true],
                [false, false],
                true
            ),
            (true, false)
        );
        assert_eq!(active, 1);

        // Continuing to hold left grip must NOT steal active_hand back from right hand.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.90, 0.0],
                [true, true],
                [false, false],
                true
            ),
            (false, false)
        );
        assert_eq!(active, 1);

        // Rising edge of alternate select on left hand switches active_hand to 0.
        assert_eq!(
            update_hand_buttons(
                &mut active,
                &mut trig,
                &mut sqz,
                &mut pbtn,
                [0.0, 0.0],
                [0.0, 0.0],
                [true, true],
                [true, false],
                true
            ),
            (true, false)
        );
        assert_eq!(active, 0);
    }

    #[test]
    fn build_beam_verts_draws_billboarded_world_reticle_without_panel() {
        let laser = VrHandLaser {
            origin: glam::Vec3::new(0.2, 1.3, 0.0),
            dir: glam::Vec3::NEG_Z,
            length: 5.0,
            hit_point: Some(glam::Vec3::new(0.2, 1.3, -5.0)),
            on_panel: false,
            interactive: true,
            active: true,
            pressed: false,
        };
        let verts = build_beam_verts(glam::Vec3::new(0.0, 1.6, 0.0), None, &[None, Some(laser)]);
        // 2 ribbons (glow + core) = 12 verts, plus 3 billboarded reticle discs (far more than 12 verts).
        assert!(verts.len() > 12);
        assert_eq!(verts.len() % 3, 0);
        assert!(verts.iter().all(|v| v.pos.iter().all(|c| c.is_finite())));
    }

    #[test]
    fn controller_finger_curls_maps_point_thumbs_up_and_fist() {
        let open = controller_finger_curls(0.0, false, 0.0, false);
        assert!(open.iter().all(|&c| c <= 0.1));

        let point = controller_finger_curls(0.0, false, 1.0, true);
        assert!(point[0] > 0.5, "thumb curled on touch");
        assert!(point[1] == 0.0, "index straight when pointing");
        assert!(point[2] > 0.9 && point[3] > 0.9 && point[4] > 0.9);

        let thumbs_up = controller_finger_curls(1.0, true, 1.0, false);
        assert!(thumbs_up[0] < 0.1, "thumb up");
        assert!(thumbs_up[1] > 0.95 && thumbs_up[2] > 0.95 && thumbs_up[3] > 0.95 && thumbs_up[4] > 0.95);

        let fist = controller_finger_curls(1.0, true, 1.0, true);
        assert!(fist.iter().all(|&c| c > 0.95), "full fist: {fist:?}");
    }

    #[test]
    fn hand_joints_to_curls_measures_straight_vs_curled_fingers() {
        let empty = [xr::HandJointLocation {
            location_flags: xr::SpaceLocationFlags::EMPTY,
            pose: xr::Posef::IDENTITY,
            radius: 0.01,
        }; xr::HAND_JOINT_COUNT];
        assert_eq!(hand_joints_to_curls(&empty), None);

        let mut joints = empty;
        let valid = xr::SpaceLocationFlags::POSITION_VALID;
        let set_chain = |joints: &mut [xr::HandJointLocation; xr::HAND_JOINT_COUNT], idx: [usize; 4], pts: [[f32; 3]; 4]| {
            for (j, p) in idx.into_iter().zip(pts) {
                joints[j].location_flags = valid;
                joints[j].pose.position = xr::Vector3f { x: p[0], y: p[1], z: p[2] };
            }
        };
        // Straight index & middle, curled ring.
        set_chain(
            &mut joints,
            [7, 8, 9, 10],
            [[0.0, 0.0, 0.0], [0.0, 0.0, -0.04], [0.0, 0.0, -0.07], [0.0, 0.0, -0.09]],
        );
        set_chain(
            &mut joints,
            [12, 13, 14, 15],
            [[0.02, 0.0, 0.0], [0.02, 0.0, -0.04], [0.02, 0.0, -0.07], [0.02, 0.0, -0.09]],
        );
        set_chain(
            &mut joints,
            [17, 18, 19, 20],
            [[0.04, 0.0, 0.0], [0.04, 0.0, -0.04], [0.04, -0.03, -0.04], [0.04, -0.03, -0.01]],
        );
        let curls = hand_joints_to_curls(&joints).expect("3 valid fingers should decode");
        assert!(curls[1] < 0.05, "straight index: {}", curls[1]);
        assert!(curls[2] < 0.05, "straight middle: {}", curls[2]);
        assert!(curls[3] > 0.9, "curled ring: {}", curls[3]);
    }

    #[test]
    fn choose_eye_format_accepts_srgb_and_alternate_channel_orders() {
        let bgra_srgb = raw_format(wgpu::TextureFormat::Bgra8UnormSrgb).unwrap();
        let rgba_srgb = raw_format(wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
        let rgba_unorm = raw_format(wgpu::TextureFormat::Rgba8Unorm).unwrap();

        assert_eq!(
            choose_eye_format(wgpu::TextureFormat::Bgra8Unorm, &[rgba_srgb, bgra_srgb]).unwrap(),
            wgpu::TextureFormat::Bgra8UnormSrgb
        );
        assert_eq!(
            choose_eye_format(wgpu::TextureFormat::Bgra8Unorm, &[rgba_srgb, rgba_unorm]).unwrap(),
            wgpu::TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(
            choose_eye_format(wgpu::TextureFormat::Bgra8Unorm, &[rgba_unorm]).unwrap(),
            wgpu::TextureFormat::Rgba8Unorm
        );
    }

    #[test]
    fn build_name_tag_verts_billboards_sorts_far_first_and_culls_behind() {
        let eye = EyeView {
            // World-to-view looking along +Y with +X right and +Z up: inverse has x=X, y=Z, z=-Y.
            view: glam::Mat4::from_cols(glam::Vec4::X, glam::Vec4::Z, -glam::Vec4::Y, glam::Vec4::W).inverse(),
            projection: glam::Mat4::IDENTITY,
            position: glam::Vec3::ZERO,
        };
        let tags = vec![
            crate::VrNameTagQuad {
                head_pos: [0.0, 2.0, 1.8],
                aspect: 3.0,
                height_mult: 1.0,
                uv_min: [0.0, 0.0],
                uv_max: [0.2, 0.1],
            },
            crate::VrNameTagQuad {
                head_pos: [0.0, 8.0, 1.8],
                aspect: 4.0,
                height_mult: 1.38,
                uv_min: [0.2, 0.0],
                uv_max: [0.5, 0.2],
            },
            crate::VrNameTagQuad {
                head_pos: [0.0, -3.0, 1.8],
                aspect: 2.0,
                height_mult: 1.0,
                uv_min: [0.5, 0.0],
                uv_max: [0.7, 0.1],
            },
        ];
        let verts = build_name_tag_verts(&eye, &tags);
        assert_eq!(verts.len(), 12, "tag behind camera must be culled");
        assert!(verts[0].pos[1] > verts[6].pos[1], "farther tag must be emitted before nearer tag");
        assert!(verts[0].pos[2] > 1.8 && verts[6].pos[2] > 1.8, "tags float above head_pos");
        assert_eq!(verts[0].uv, [0.2, 0.0]);
        assert_eq!(verts[2].uv, [0.5, 0.2]);
    }
}

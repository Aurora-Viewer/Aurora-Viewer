// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/deferred/tonemapUtilF.glsl
//     Copyright (C) 2024, Linden Research, Inc.
//     originally LGPL 2.1 only
//   Khronos PBR Neutral tone mapper (KhronosGroup/ToneMapping), as
//   tonemapUtilF.glsl ships it
//     by The Khronos Group
//     Apache-2.0
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! HDR screen output, an Aurora addition (the reference viewers show
//! standard range only): on a Mac whose screen has extended dynamic range
//! (EDR: the XDR screens, other HDR screens), the light the tone mapping
//! squeezes under white is shown above the interface's white, as far as
//! the screen allows at that moment. Not "HDR and Emissive"
//! (`RenderSettings::hdr`, the Second Life viewer's
//! RenderDisableVintageMode), which is the renderer's own range and tone
//! mapping and stays what feeds this.
//!
//! Apple's route for an application that tone maps itself ("Performing
//! your own tone mapping", Metal documentation): a `CAMetalLayer` that
//! wants extended range content, in `rgba16Float`, with an extended linear
//! colour space, where 1.0 is the white of the interface and the screen
//! shows values up to `NSScreen`'s
//! `maximumExtendedDynamicRangeColorComponentValue`, its headroom. Per
//! Apple's documentation, that value moves with the display's brightness
//! setting ("Displaying HDR content in a Metal layer") and is 1 while no
//! content on screen provides extended values (that property's page), so
//! a screen is told capable by the value it can reach, not this one: the
//! host reads both on every frame ([`ScreenHeadroom`]). wgpu configures
//! the layer that way for `SurfaceColorSpace::ExtendedSrgbLinear`
//! ([`FORMAT`], [`COLOR_SPACE`]).
//!
//! The frame itself is not drawn any differently. Every pass after the tone
//! mapping (anti-aliasing, photo looks, outlines, the HUD attachments, the
//! glass, the interface) works on an 8-bit image, and the photos, films and
//! thumbnails read that image: so the frame is drawn as before into an
//! image of its own in the window's usual format ([`Edr::frame`]), and one
//! pass lays it into the window's extended-range image (post.wgsl
//! `fs_edr`), adding over each pixel what the screen can show above it:
//! the same scene colour tone mapped with a shoulder that ends at the
//! headroom instead of at white (`shoulder`, `stretch`), less the
//! colour the frame holds. A pixel under white is the frame's, to the bit;
//! the interface stays at white; a photo, read from the frame, stays
//! standard.
//!
//! What is drawn over the world after the tone mapping must hide the
//! highlight under it. The world's image is kept as the tone mapping and
//! the anti-aliasing left it ([`Edr::keep_world`]), and the light is added
//! only where the frame still holds that image (`kept`): any pixel a
//! later pass changed (a window, a name tag, an outline, a HUD attachment)
//! shows as the frame has it. A pass added later is covered without
//! knowing of this one. A colour alone would let a highlight through a
//! pixel of its own colour (white on a blown-out sun), so the frame's alpha
//! says it too: 0 as the tone mapping leaves it on such a frame
//! (renderer.rs `POST_NO_COVER`), then the cover of what the interface, the
//! name tags and the HUD attachments blend over it. When the world's image does not reach the frame as
//! drawn (a photo look, RLVa's reduced scene or spheres, a modal's blur),
//! no light is added and the frame shows as before.
//!
//! Off, nothing of this exists: the window's images, the frame and its
//! cost are those of before.

use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};
use std::time::Instant;

/// The window's images while the extended range is shown.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Their colour space: linear, 1.0 the interface's white, more above it.
pub(crate) const COLOR_SPACE: wgpu::SurfaceColorSpace = wgpu::SurfaceColorSpace::ExtendedSrgbLinear;

/// Where the tone mapping's shoulder begins, in shown light (1 = white):
/// Khronos PBR Neutral's `startCompression - 0.04` (post.wgsl `neutral`),
/// and the knee from which an ACES result is stretched (`stretch`).
/// post.wgsl `EDR_KNEE`.
#[cfg(test)]
const KNEE: f32 = 0.8 - 0.04;
/// Khronos PBR Neutral's `desaturation`.
#[cfg(test)]
const DESATURATION: f32 = 0.15;
/// The largest headroom taken from a screen: past it the numbers are not
/// a screen's (an external HDR monitor reported 10.15 at most).
const HEADROOM_MAX: f32 = 32.0;
/// Under this headroom the frame is shown as it is: nothing to add that an
/// eye would see, and the cheaper pass.
const HEADROOM_SHOWN: f32 = 1.02;
/// How fast the headroom drawn with rises to the screen's (seconds to
/// cover about two thirds of a step): the screen's value comes in steps
/// (1.20 to 4.76 within a few frames on an external HDR monitor), and a
/// window dragged to another screen is one too.
const FOLLOW_SECONDS: f32 = 0.2;
/// How many steps of the frame's 8 bits a pixel may differ from the
/// world's image before its highlight is hidden entirely (`kept`).
const RAMP_STEPS: f32 = 4.0;

/// What the screen under the window offers above the interface's white, as
/// the host read it on the main thread (`NSScreen`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenHeadroom {
    /// The brightest value the screen shows now, in whites (1: none):
    /// `maximumExtendedDynamicRangeColorComponentValue`.
    pub current: f32,
    /// The most it can offer, 1 for a standard screen:
    /// `maximumPotentialExtendedDynamicRangeColorComponentValue`.
    pub potential: f32,
}

/// `AURORA_EDR` (`1` or `on`, `0` or `off`), for this launch.
fn parse_switch(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" => Some(true),
        "0" | "off" | "false" => Some(false),
        _ => None,
    }
}

/// `AURORA_EDR_HEADROOM`: a headroom in whites, 1 or more.
fn parse_headroom(value: &str) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|h| h.is_finite() && *h >= 1.0)
        .map(|h| h.min(HEADROOM_MAX))
}

/// The headroom forced for this launch, read once.
fn forced_headroom() -> Option<f32> {
    static FORCED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let value = std::env::var("AURORA_EDR_HEADROOM").ok()?;
        let headroom = parse_headroom(&value);
        if headroom.is_none() {
            log::warn!("AURORA_EDR_HEADROOM={value}: not a headroom (a number, 1 or more)");
        }
        headroom
    })
}

/// HDR screen output is asked for: the setting
/// (`RenderSettings::edr_output`), unless `AURORA_EDR` overrides it for
/// this launch.
pub(crate) fn wanted(setting: bool) -> bool {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *FORCED.get_or_init(|| {
        let value = std::env::var("AURORA_EDR").ok()?;
        let switch = parse_switch(&value);
        if switch.is_none() {
            log::warn!("AURORA_EDR={value}: not a switch (1 or 0)");
        }
        switch
    });
    forced.unwrap_or(setting)
}

/// The screen as the renderer takes it: the host's reading, or
/// `AURORA_EDR_HEADROOM` in its place for this launch (a screen that has
/// that headroom now).
pub fn screen(read: Option<ScreenHeadroom>) -> Option<ScreenHeadroom> {
    with_forced(read, forced_headroom())
}

fn with_forced(read: Option<ScreenHeadroom>, forced: Option<f32>) -> Option<ScreenHeadroom> {
    match forced {
        Some(headroom) => Some(ScreenHeadroom {
            current: headroom,
            potential: headroom.max(read.map_or(1.0, |r| r.potential)),
        }),
        None => read,
    }
}

/// Whether `screen` can show more than the interface's white at all: what
/// Preferences shows the switch for, and what the window's images follow.
pub fn screen_capable(screen: Option<ScreenHeadroom>) -> bool {
    screen.is_some_and(|s| s.potential.is_finite() && s.potential > 1.0)
}

/// The headroom the highlights are mapped into for a screen: what it shows
/// now, never under white nor past what it says it can reach.
pub(crate) fn output_headroom(screen: ScreenHeadroom) -> f32 {
    let most = if screen.potential.is_finite() {
        screen.potential.clamp(1.0, HEADROOM_MAX)
    } else {
        1.0
    };
    if screen.current.is_finite() {
        screen.current.clamp(1.0, most)
    } else {
        1.0
    }
}

/// The headroom drawn with, `dt` seconds after it was `shown`, on its way
/// up to `target` ([`FOLLOW_SECONDS`]). Down, it is the screen's at once:
/// the screen cuts what is drawn past what it offers now, each channel on
/// its own, so a shoulder still ending higher would show flat and off hue.
pub(crate) fn follow(shown: f32, target: f32, dt: f32) -> f32 {
    if !shown.is_finite() || dt < 0.0 || target <= shown {
        return target;
    }
    let share = 1.0 - (-dt / FOLLOW_SECONDS).exp();
    let next = shown + (target - shown) * share;
    // (the last hundredth at once: no frames spent on a change no eye sees)
    if (next - target).abs() < 0.01 { target } else { next }
}

/// Khronos PBR Neutral's shoulder (PBRNeutralToneMapping,
/// tonemapUtilF.glsl) ending at `headroom` instead of at white: the peak
/// channel `peak` of an exposed colour, past `KNEE`, as shown. At a
/// headroom of 1 it is the tone mapper's own; its slope at the knee is 1
/// whatever the headroom, so the image under the knee joins it without a
/// seam. post.wgsl `neutral_edr` draws it; here for the tests, which hold
/// it to those properties and the GPU's pass to it.
#[cfg(test)]
fn shoulder(peak: f32, headroom: f32) -> f32 {
    if peak < KNEE {
        return peak;
    }
    let d = headroom - KNEE;
    headroom - d * d / (peak + d - KNEE)
}

/// A tone mapped peak (0 to 1) whose shoulder is stretched to end at
/// `headroom`: for a tone mapper with no headroom of its own (ACES), what
/// lies over `KNEE` is read back through the shoulder that ends at white
/// and laid on the one that ends at `headroom`. `stretch(shoulder(p, 1),
/// h)` is `shoulder(p, h)`. post.wgsl `stretch_edr` draws it; here for the
/// tests.
#[cfg(test)]
fn stretch(mapped: f32, headroom: f32) -> f32 {
    if mapped <= KNEE {
        return mapped;
    }
    let over = mapped - KNEE;
    // the light that was squeezed into `over`, by the shoulder ending at 1
    let light = over / (1.0 - over / (1.0 - KNEE)).max(1e-4);
    KNEE + light / (1.0 + light / (headroom - KNEE))
}

/// Khronos PBR Neutral with its shoulder ending at `headroom`: post.wgsl
/// `neutral_edr`, which is `neutral` at a headroom of 1.
#[cfg(test)]
fn neutral(color: [f32; 3], headroom: f32) -> [f32; 3] {
    let x = color[0].min(color[1]).min(color[2]);
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let color = color.map(|c| c - offset);
    let peak = color[0].max(color[1]).max(color[2]);
    if peak < KNEE {
        return color;
    }
    let new_peak = shoulder(peak, headroom);
    let g = 1.0 - 1.0 / (DESATURATION * (peak - new_peak) + 1.0);
    color.map(|c| {
        let c = c * (new_peak / peak);
        c + (new_peak - c) * g
    })
}

/// How much of a pixel's highlight shows when the frame differs from the
/// world's image there by `steps` of its 8 bits (the largest of its
/// channels): all of it where the frame is the world's image, none once
/// something drawn over it shows ([`RAMP_STEPS`]; a window fading in takes
/// the highlight down over its first frames instead of at once). post.wgsl
/// `fs_edr` draws it; here for the tests.
#[cfg(test)]
fn kept(steps: f32) -> f32 {
    1.0 - (steps / RAMP_STEPS).clamp(0.0, 1.0)
}

/// Whether the window's surface can take the extended range: the float
/// format in the extended linear colour space, on a Mac (elsewhere the
/// screen's headroom is not read, and the window's other presenters are
/// not taught this format).
pub(crate) fn surface_capable(caps: &wgpu::SurfaceCapabilities) -> bool {
    cfg!(target_os = "macos") && caps.color_spaces(FORMAT).contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR)
}

/// Must match `EdrParams` in post.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
struct EdrU {
    /// The headroom the highlights are mapped into.
    headroom: f32,
    /// 1: the light added is filtered over the pixel's neighbours
    /// ([`Light::soft`]).
    soft: f32,
    /// [`RAMP_STEPS`].
    ramp: f32,
    /// 1: the frame holds encoded colours (a format that does not encode
    /// by itself), decoded here.
    encoded: f32,
}

/// The light a frame adds over its image: the post pass's groups, read
/// again with the longer shoulder.
pub(crate) struct Light<'a> {
    /// The post pass's group 0 as the frame's post pass read it.
    pub post: &'a wgpu::BindGroup,
    /// Its group 1, the bloom's.
    pub bloom: &'a wgpu::BindGroup,
    /// The scene image is not anti-aliased before the tone mapping (FXAA
    /// and SMAA work on the frame): the light added is filtered over the
    /// pixel's four neighbours, or the edge of a highlight, the strongest
    /// contrast of the image, would be the only one left in steps.
    pub soft: bool,
}

struct Targets {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    /// The frame, drawn as on a standard screen.
    frame: wgpu::Texture,
    /// The world's image as the tone mapping and the anti-aliasing left it.
    world: wgpu::Texture,
    group: wgpu::BindGroup,
}

/// The pass being made away from the frame. Its two pipelines are compiled
/// by the driver: 110 to 145 ms the first time on an Apple M5 Pro, 1.6 ms
/// once Metal has them in its cache, and a frame must not wait for the
/// first. The window stays standard until the pass is there, as the
/// MetalFX scaler is made (metalfx.rs).
pub(crate) struct Maker<T> {
    working: Option<std::sync::mpsc::Receiver<Result<T, String>>>,
}

impl<T> Default for Maker<T> {
    fn default() -> Self {
        Maker { working: None }
    }
}

impl<T: Send + 'static> Maker<T> {
    /// What `make` gave, once; `None` while it works. `make` is started on
    /// a worker when none works. A worker that could not be started, or
    /// that ended without an answer, is a refusal.
    pub(crate) fn poll(&mut self, make: impl FnOnce() -> Result<T, String> + Send + 'static) -> Option<Result<T, String>> {
        let Some(made) = &self.working else {
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("aurora-hdr-output".into()).spawn(move || {
                // (no longer wanted, or the renderer gone meanwhile: nobody
                // to receive it)
                let _ = tx.send(make());
            });
            return match spawned {
                Ok(_) => {
                    self.working = Some(rx);
                    None
                }
                Err(e) => Some(Err(format!("its worker thread did not start ({e})"))),
            };
        };
        let made = match made.try_recv() {
            Ok(made) => made,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("its worker ended without making it".into()),
        };
        self.working = None;
        Some(made)
    }

    /// No longer wanted: what the worker makes is dropped.
    pub(crate) fn cancel(&mut self) {
        self.working = None;
    }
}

pub(crate) struct Edr {
    layout: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    /// The frame alone, decoded.
    plain: wgpu::RenderPipeline,
    /// The frame and the light over it.
    light: wgpu::RenderPipeline,
    targets: Option<Targets>,
    /// The headroom drawn with, and when ([`follow`]).
    shown: Option<(f32, Instant)>,
    /// The headroom last written to the log.
    logged: f32,
}

impl Edr {
    /// The pass on `device`, or what the device said against it: a
    /// pipeline its compiler gave up on comes back invalid, and a frame
    /// that draws it is rejected whole (`gpu_alloc::scoped_error`).
    /// `post_layouts`: the post pass's groups (scene image, bloom).
    pub(crate) fn checked(device: &wgpu::Device, post_layouts: [&wgpu::BindGroupLayout; 2]) -> Result<Edr, String> {
        Self::checked_from(device, post_layouts, include_str!("shaders/post.wgsl"))
    }

    fn checked_from(device: &wgpu::Device, post_layouts: [&wgpu::BindGroupLayout; 2], source: &str) -> Result<Edr, String> {
        match crate::gpu_alloc::scoped_error(device, || Self::new(device, post_layouts, source)) {
            (edr, None) => Ok(edr),
            (_, Some(error)) => Err(error),
        }
    }

    fn new(device: &wgpu::Device, post_layouts: [&wgpu::BindGroupLayout; 2], source: &str) -> Edr {
        let tex = |binding: u32| wgpu::BindGroupLayoutEntry {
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
            label: Some("HDR screen output"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
            label: Some("HDR screen output"),
            size: std::mem::size_of::<EdrU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("HDR screen output"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipe = |label: &str, fs: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_post"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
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
        Edr {
            // (group 2 is the sun shafts')
            plain: pipe("HDR screen output (frame)", "fs_edr_plain", &[None, None, None, Some(&layout)]),
            light: pipe(
                "HDR screen output",
                "fs_edr",
                &[Some(post_layouts[0]), Some(post_layouts[1]), None, Some(&layout)],
            ),
            layout,
            buffer,
            targets: None,
            shown: None,
            logged: 0.0,
        }
    }

    /// Whether the images for a frame of `size` in `format` are made.
    pub(crate) fn has_targets(&self, size: (u32, u32), format: wgpu::TextureFormat) -> bool {
        self.targets.as_ref().is_some_and(|t| t.size == size && t.format == format)
    }

    /// The images for a frame of `size` in `format` (the window's usual
    /// one), made if needed (the renderer makes them first, checked).
    pub(crate) fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32), format: wgpu::TextureFormat) {
        if self.has_targets(size, format) {
            return;
        }
        // (the old ones first: two sets at once would be a window's worth
        // of memory more for the time of a resize)
        self.targets = None;
        let texture = |label: &str, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        // (the frame as a photo's own image: drawn into, read by the glass
        // and the captures; a test fills it by a copy)
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        if cfg!(test) {
            usage |= wgpu::TextureUsages::COPY_DST;
        }
        let frame = texture("HDR screen output frame", usage);
        let world = texture(
            "HDR screen output world",
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("HDR screen output"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view(&frame)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view(&world)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.buffer.as_entire_binding(),
                },
            ],
        });
        self.targets = Some(Targets {
            size,
            format,
            frame,
            world,
            group,
        });
    }

    /// The images are dropped (refused by the video memory).
    pub(crate) fn release(&mut self) {
        self.targets = None;
    }

    /// The image the frame is drawn into, in the window's usual format.
    pub(crate) fn frame(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|t| &t.frame)
    }

    /// The headroom to draw this frame with, for the screen as read now:
    /// on its way to the screen's ([`follow`]), written to the log when it
    /// has moved by a tenth.
    pub(crate) fn headroom(&mut self, screen: Option<ScreenHeadroom>, now: Instant) -> f32 {
        let target = screen.map_or(1.0, output_headroom);
        let shown = match self.shown {
            Some((shown, at)) => follow(shown, target, now.saturating_duration_since(at).as_secs_f32()),
            None => target,
        };
        self.shown = Some((shown, now));
        if (shown - self.logged).abs() >= 0.1 * self.logged.max(1.0) {
            self.logged = shown;
            log::info!(
                "HDR screen output: highlights up to {shown:.2} times white (the screen offers {:.2} now, {:.2} at most)",
                screen.map_or(1.0, |s| s.current),
                screen.map_or(1.0, |s| s.potential),
            );
        }
        shown
    }

    /// The frame holds the world's image, as the tone mapping and the
    /// anti-aliasing left it: kept, to tell later what was drawn over it.
    pub(crate) fn keep_world(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(t) = &self.targets {
            encoder.copy_texture_to_texture(t.frame.as_image_copy(), t.world.as_image_copy(), t.frame.size());
        }
    }

    /// The frame laid into the window's extended-range image `target`, with
    /// the light over it at `headroom` where `light` is given (the frame's
    /// post pass drew the world's image straight into the frame, and
    /// [`Edr::keep_world`] kept it). Commands of their own, to submit after
    /// the frame's: they read the frame once everything is drawn into it.
    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        light: Option<Light<'_>>,
        headroom: f32,
    ) -> Option<wgpu::CommandBuffer> {
        let t = self.targets.as_ref()?;
        let light = light.filter(|_| headroom >= HEADROOM_SHOWN);
        queue.write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(&EdrU {
                headroom,
                soft: f32::from(light.as_ref().is_some_and(|l| l.soft)),
                ramp: RAMP_STEPS,
                encoded: f32::from(!t.format.is_srgb()),
            }),
        );
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("HDR screen output"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("HDR screen output"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            match &light {
                Some(light) => {
                    pass.set_pipeline(&self.light);
                    pass.set_bind_group(0, light.post, &[]);
                    pass.set_bind_group(1, light.bloom, &[]);
                }
                None => pass.set_pipeline(&self.plain),
            }
            pass.set_bind_group(3, &t.group, &[]);
            pass.draw(0..3, 0..1);
        }
        Some(encoder.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_variables_read_a_switch_and_a_headroom() {
        for on in ["1", "on", " ON ", "true"] {
            assert_eq!(parse_switch(on), Some(true), "{on}");
        }
        for off in ["0", "off", "False"] {
            assert_eq!(parse_switch(off), Some(false), "{off}");
        }
        for bad in ["", "2", "yes please"] {
            assert_eq!(parse_switch(bad), None, "{bad}");
        }
        assert_eq!(parse_headroom("4"), Some(4.0));
        assert_eq!(parse_headroom(" 2.5 "), Some(2.5));
        assert_eq!(parse_headroom("1"), Some(1.0));
        // past any screen's: held at the largest taken
        assert_eq!(parse_headroom("1000"), Some(HEADROOM_MAX));
        for bad in ["", "0.5", "-2", "nan", "inf", "bright"] {
            assert_eq!(parse_headroom(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_forced_headroom_stands_for_the_screen() {
        let xdr = ScreenHeadroom {
            current: 2.0,
            potential: 16.0,
        };
        assert_eq!(with_forced(Some(xdr), None), Some(xdr));
        assert_eq!(with_forced(None, None), None);
        // the screen has that headroom now, and can reach it
        assert_eq!(
            with_forced(Some(xdr), Some(4.0)),
            Some(ScreenHeadroom {
                current: 4.0,
                potential: 16.0
            })
        );
        // a standard screen, or none read: tests run off an HDR screen
        let forced = with_forced(None, Some(3.0)).expect("forced");
        assert_eq!((forced.current, forced.potential), (3.0, 3.0));
        assert!(screen_capable(Some(forced)));
        // forced to 1: a capable screen at its full brightness
        let none = with_forced(Some(xdr), Some(1.0)).expect("forced");
        assert_eq!(output_headroom(none), 1.0);
        assert!(screen_capable(Some(none)));
    }

    #[test]
    fn only_a_screen_with_headroom_to_offer_is_capable() {
        assert!(!screen_capable(None));
        let screen = |current, potential| Some(ScreenHeadroom { current, potential });
        assert!(!screen_capable(screen(1.0, 1.0)));
        // nothing asks for the range yet: the current value is still 1
        assert!(screen_capable(screen(1.0, 2.0)));
        assert!(screen_capable(screen(4.0, 16.0)));
        assert!(!screen_capable(screen(1.0, f32::NAN)));
        assert!(!screen_capable(screen(1.0, 0.0)));
    }

    #[test]
    fn the_headroom_drawn_with_is_the_screens_within_what_it_can_reach() {
        let screen = |current, potential| ScreenHeadroom { current, potential };
        assert_eq!(output_headroom(screen(1.0, 16.0)), 1.0);
        assert_eq!(output_headroom(screen(3.5, 16.0)), 3.5);
        // never under white, never past the screen's most, nor a number
        // that is not a screen's
        assert_eq!(output_headroom(screen(0.4, 16.0)), 1.0);
        assert_eq!(output_headroom(screen(20.0, 16.0)), 16.0);
        assert_eq!(output_headroom(screen(500.0, 1000.0)), HEADROOM_MAX);
        assert_eq!(output_headroom(screen(f32::NAN, 16.0)), 1.0);
        assert_eq!(output_headroom(screen(f32::INFINITY, 16.0)), 1.0);
        assert_eq!(output_headroom(screen(4.0, f32::NAN)), 1.0);
        assert_eq!(output_headroom(screen(4.0, 1.0)), 1.0);
    }

    #[test]
    fn the_headroom_follows_the_screen_without_a_jump() {
        // a step from 1 to 4: on its way, never past, there within a
        // second and a half
        let mut shown = 1.0;
        let mut last = shown;
        for _ in 0..180 {
            shown = follow(shown, 4.0, 1.0 / 120.0);
            assert!(shown >= last && shown <= 4.0, "{shown}");
            last = shown;
        }
        assert_eq!(shown, 4.0);
        // one frame of it at 120 Hz is a small share
        let first = follow(1.0, 4.0, 1.0 / 120.0);
        assert!(first > 1.0 && first < 1.2, "{first}");
        // down at once: the screen cuts what is drawn past what it offers
        // now, channel by channel
        assert_eq!(follow(4.0, 1.0, 0.05), 1.0);
        assert_eq!(follow(4.0, 3.9, 1.0 / 120.0), 3.9);
        // a long pause, or nothing shown yet: the screen's at once
        assert_eq!(follow(1.0, 4.0, 10.0), 4.0);
        assert_eq!(follow(f32::NAN, 4.0, 0.01), 4.0);
        assert_eq!(follow(2.0, 2.0, 0.01), 2.0);
    }

    #[test]
    fn the_shoulder_is_the_tone_mappers_at_white_and_ends_at_the_headroom() {
        // Khronos PBR Neutral's own: newPeak = 1 - d * d / (peak + d - start)
        for peak in [0.76f32, 0.8, 1.0, 2.0, 8.0, 100.0] {
            let d = 1.0 - KNEE;
            let own = 1.0 - d * d / (peak + d - KNEE);
            assert!((shoulder(peak, 1.0) - own).abs() < 1e-6, "{peak}");
        }
        for headroom in [1.0f32, 1.5, 2.0, 4.0, 16.0] {
            // the image under the knee is not touched
            for peak in [0.0f32, 0.18, 0.5, 0.75] {
                assert_eq!(shoulder(peak, headroom), peak);
            }
            // joins at the knee, with a slope of 1
            assert!((shoulder(KNEE, headroom) - KNEE).abs() < 1e-6);
            let slope = (shoulder(KNEE + 1e-3, headroom) - KNEE) / 1e-3;
            assert!((slope - 1.0).abs() < 0.01, "{headroom}: {slope}");
            // rises all the way, never past the headroom, and reaches it
            let mut last = KNEE;
            for i in 1..2000 {
                let peak = KNEE + i as f32 * 0.05;
                let shown = shoulder(peak, headroom);
                assert!(shown >= last && shown < headroom, "{headroom} {peak}: {shown}");
                // never brighter than the light itself
                assert!(shown <= peak + 1e-5);
                last = shown;
            }
            assert!(shoulder(1e6, headroom) > headroom - 1e-3);
        }
        // more headroom, more light: never less than on a standard screen
        for peak in [0.8f32, 1.0, 2.0, 4.0, 16.0] {
            let mut last = shoulder(peak, 1.0);
            for headroom in [1.5f32, 2.0, 4.0, 8.0, 16.0] {
                let shown = shoulder(peak, headroom);
                assert!(shown >= last, "{peak} {headroom}");
                last = shown;
            }
        }
        // what a sunlit white and a glint come to on a screen with 4 times white
        assert!((shoulder(1.0, 4.0) - 0.9835).abs() < 1e-3);
        assert!((shoulder(4.0, 4.0) - 2.380).abs() < 1e-3);
    }

    #[test]
    fn a_mapped_peak_is_stretched_as_the_shoulder_itself() {
        for headroom in [1.0f32, 2.0, 4.0, 16.0] {
            // under the knee, as mapped
            for mapped in [0.0f32, 0.3, 0.76] {
                assert_eq!(stretch(mapped, headroom), mapped);
            }
            // the shoulder ending at white, read back and laid on the longer one
            for peak in [0.8f32, 1.0, 1.5, 3.0, 10.0, 40.0] {
                let direct = shoulder(peak, headroom);
                let stretched = stretch(shoulder(peak, 1.0), headroom);
                assert!(
                    (direct - stretched).abs() < 2e-3 * direct,
                    "{headroom} {peak}: {direct} {stretched}"
                );
            }
            // rises with the mapped value, white comes to the headroom
            let mut last = 0.0;
            for i in 0..=1000 {
                let shown = stretch(i as f32 / 1000.0, headroom);
                assert!(shown >= last && shown <= headroom + 1e-4, "{headroom} {i}: {shown}");
                last = shown;
            }
            assert!((stretch(1.0, headroom) - headroom).abs() < 0.01 * headroom, "{headroom}");
        }
        // at a headroom of 1 nothing moves
        for i in 0..=100 {
            let mapped = i as f32 / 100.0;
            assert!((stretch(mapped, 1.0) - mapped).abs() < 1e-4, "{mapped}");
        }
    }

    #[test]
    fn the_tone_mapper_with_headroom_only_adds_light_over_the_knee() {
        let colours = [
            [0.02f32, 0.03, 0.01],
            [0.18, 0.18, 0.18],
            [0.5, 0.4, 0.3],
            [0.9, 0.6, 0.2],
            [1.0, 1.0, 1.0],
            [3.0, 2.0, 0.5],
            [12.0, 9.0, 6.0],
            [200.0, 150.0, 20.0],
        ];
        for color in colours {
            let sdr = neutral(color, 1.0);
            // within white on a standard screen, as the tone mapper is
            assert!(sdr.iter().all(|c| (0.0..=1.0).contains(c)), "{color:?}: {sdr:?}");
            for headroom in [1.5f32, 4.0, 16.0] {
                let hdr = neutral(color, headroom);
                let peak = sdr[0].max(sdr[1]).max(sdr[2]);
                for (h, s) in hdr.iter().zip(sdr) {
                    // nothing is taken away, nothing passes the headroom
                    assert!(*h >= s - 1e-5 && *h <= headroom, "{color:?} {headroom}: {hdr:?} {sdr:?}");
                    if peak < KNEE {
                        // the image under the knee, to the bit
                        assert_eq!(*h, s);
                    }
                }
            }
        }
        // a highlight keeps more of its colour than on a standard screen,
        // where it burns out to white
        let sun = [12.0f32, 9.0, 6.0];
        let spread = |c: [f32; 3]| (c[0] - c[2]) / c[0];
        assert!(spread(neutral(sun, 4.0)) > spread(neutral(sun, 1.0)));
    }

    #[test]
    fn a_highlight_shows_only_where_the_frame_is_still_the_worlds_image() {
        assert_eq!(kept(0.0), 1.0);
        // something drawn over it shows: hidden
        assert_eq!(kept(RAMP_STEPS), 0.0);
        assert_eq!(kept(255.0), 0.0);
        // a window fading in: down by steps, not at once
        let mut last = 1.0;
        for step in 1..=RAMP_STEPS as u32 {
            let k = kept(step as f32);
            assert!(k < last && k >= 0.0, "{step}: {k}");
            last = k;
        }
    }

    #[test]
    fn the_shader_is_valid_for_vulkan_and_metal_and_reads_the_uniforms_as_written() {
        let source = include_str!("shaders/post.wgsl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let mut seen = 0;
        for ep in module.entry_points.iter().filter(|ep| ep.name.starts_with("fs_edr")) {
            seen += 1;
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
            naga::back::msl::write_string(
                &module,
                &info,
                &naga::back::msl::Options {
                    lang_version: (2, 4),
                    ..Default::default()
                },
                &msl,
            )
            .unwrap_or_else(|e| panic!("{}: {e:?}", ep.name));
        }
        assert_eq!(seen, 2);
        let span = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("EdrParams"))
            .map(|(_, t)| match &t.inner {
                naga::TypeInner::Struct { span, .. } => *span,
                other => panic!("{other:?}"),
            })
            .expect("EdrParams");
        assert_eq!(span as usize, std::mem::size_of::<EdrU>());
        // the shader's curves are the ones tested here
        for line in [
            "const EDR_KNEE: f32 = 0.8 - 0.04;",
            "let new_peak = h - d * d / (peak + d - EDR_KNEE);",
            "let light = over / max(1.0 - over / (1.0 - EDR_KNEE), 1e-4);",
            "let new_peak = EDR_KNEE + light / (1.0 + light / (h - EDR_KNEE));",
            "let same = 1.0 - clamp(max(d.r, max(d.g, d.b)) * 255.0 / edr.ramp, 0.0, 1.0);",
            "let keep = min(1.0 - frame.a, same);",
        ] {
            assert!(source.contains(line), "{line}");
        }
    }

    /// One pixel of `rgba16float` as numbers.
    fn half(bytes: &[u8]) -> [f32; 4] {
        fn one(b: &[u8]) -> f32 {
            let h = u16::from_le_bytes([b[0], b[1]]);
            let sign = if h >> 15 == 1 { -1.0 } else { 1.0 };
            let (exponent, mantissa) = (i32::from((h >> 10) & 0x1f), f32::from(h & 0x3ff));
            sign * match exponent {
                0 => mantissa * 2f32.powi(-24),
                31 => f32::INFINITY,
                e => (1.0 + mantissa / 1024.0) * 2f32.powi(e - 15),
            }
        }
        [one(&bytes[0..2]), one(&bytes[2..4]), one(&bytes[4..6]), one(&bytes[6..8])]
    }

    fn srgb_to_linear(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    /// `poll` until the maker answers, a second at most.
    fn awaited<T: Send + 'static>(
        maker: &mut Maker<T>,
        make: impl Fn() -> Result<T, String> + Send + Clone + 'static,
    ) -> Option<Result<T, String>> {
        let until = Instant::now() + std::time::Duration::from_secs(1);
        loop {
            if let Some(made) = maker.poll(make.clone()) {
                return Some(made);
            }
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The frame that asks for the pass does not wait for it: it is made
    /// on a worker, once, and handed over when it is there.
    #[test]
    fn the_pass_is_made_without_holding_the_frame() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let make = {
            let started = started.clone();
            move || {
                started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = wait.lock().map(|wait| wait.recv());
                Ok(7)
            }
        };
        let mut maker = Maker::<u32>::default();
        // the driver still compiles: the frames go on without it
        assert_eq!(maker.poll(make.clone()), None);
        assert_eq!(maker.poll(make.clone()), None);
        go.send(()).expect("the worker waits");
        assert_eq!(awaited(&mut maker, make), Some(Ok(7)));
        assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1, "made once");
    }

    /// Switched off while it is made: that pass is dropped, and the next
    /// time it is wanted it is made anew.
    #[test]
    fn a_pass_no_longer_wanted_is_dropped() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        let mut maker = Maker::<&str>::default();
        let slow = move || {
            let _ = wait.lock().map(|wait| wait.recv());
            Ok("stale")
        };
        assert_eq!(maker.poll(slow), None);
        maker.cancel();
        go.send(()).expect("the worker waits");
        assert_eq!(awaited(&mut maker, || Ok("fresh")), Some(Ok("fresh")));
    }

    /// A refusal comes back as it is, and a worker that ended without an
    /// answer is one: the window stays standard either way.
    #[test]
    fn a_refused_pass_or_a_worker_that_ended_is_said_so() {
        let mut maker = Maker::<u32>::default();
        assert_eq!(awaited(&mut maker, || Err("refused".into())), Some(Err("refused".into())));
        // (ended without the panic hook's lines in the test's output)
        let ended = awaited(&mut maker, || std::panic::resume_unwind(Box::new(())));
        assert!(matches!(ended, Some(Err(_))), "{ended:?}");
    }

    /// The real pass through the maker, on a device.
    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_the_pass_is_made_on_a_worker() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("GPU adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let post_layout = crate::renderer::post_layout(&device);
        let bloom = crate::bloom::Bloom::new(&device, &post_layout);
        let mut maker = Maker::<Edr>::default();
        let make = {
            let (device, layouts) = (device.clone(), [post_layout.clone(), bloom.post_layout.clone()]);
            move || Edr::checked(&device, [&layouts[0], &layouts[1]])
        };
        let until = Instant::now() + std::time::Duration::from_secs(30);
        let made = loop {
            if let Some(made) = maker.poll(make.clone()) {
                break made;
            }
            assert!(Instant::now() < until, "the pass never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert!(made.is_ok(), "{:?}", made.err());
    }

    /// A pass the device refuses (here a shader it cannot read, as a
    /// driver's compiler that gives up on a pipeline) is not handed over:
    /// drawn, it would have every frame rejected.
    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_a_pass_the_device_refuses_is_not_kept() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("GPU adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let post_layout = crate::renderer::post_layout(&device);
        let bloom = crate::bloom::Bloom::new(&device, &post_layout);
        let layouts = [&post_layout, &bloom.post_layout];
        let refused = Edr::checked_from(&device, layouts, "fn vs_post() -> f32 { return nothing; }");
        assert!(refused.is_err(), "a refused pass is said so");
        assert!(Edr::checked(&device, layouts).is_ok());
    }

    /// The pass on a device: a frame of four pixels over a scene whose
    /// light is 8 times white, on a screen with 4 times white.
    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_the_frame_is_laid_as_it_is_and_the_light_only_over_the_worlds_image() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let post_layout = crate::renderer::post_layout(&device);
        let bloom = crate::bloom::Bloom::new(&device, &post_layout);
        let mut edr = Edr::checked(&device, [&post_layout, &bloom.post_layout]).expect("the pass");
        let format = wgpu::TextureFormat::Bgra8Unorm;
        edr.ensure_targets(&device, (5, 1), format);
        let t = edr.targets.as_ref().expect("targets");
        let extent = wgpu::Extent3d {
            width: 5,
            height: 1,
            depth_or_array_layers: 1,
        };
        // the world's image (BGRA, its alpha 0: nothing drawn over it yet):
        // white (the tone mapped light), white, a mid grey, white, white;
        // the frame: the same, but a dark window drawn over the second
        // pixel (its alpha: what covers the world), a faint veil (2 steps)
        // by a pass that leaves no cover over the fourth, and a white
        // window, the highlight's own colour, over the fifth
        let world: [u8; 20] = [
            255, 255, 255, 0, 255, 255, 255, 0, 128, 128, 128, 0, 255, 255, 255, 0, 255, 255, 255, 0,
        ];
        let frame: [u8; 20] = [
            255, 255, 255, 0, 40, 40, 40, 255, 128, 128, 128, 0, 253, 253, 253, 0, 255, 255, 255, 255,
        ];
        let upload = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame upload"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(20),
            rows_per_image: None,
        };
        queue.write_texture(t.world.as_image_copy(), &world, layout, extent);
        queue.write_texture(upload.as_image_copy(), &frame, layout, extent);
        // the scene: 8 times white on every pixel but the third, a mid
        // grey's light there (under the knee: no light over)
        // (0x4800 is 8 as a 16-bit float, 0x3400 a quarter)
        let (bright, grey) = ([0x4800u16, 0x4800, 0x4800, 0], [0x3400u16, 0x3400, 0x3400, 0]);
        let post = crate::renderer::post_group_for_tests(&device, &queue, &post_layout, &[bright, bright, grey, bright, bright]);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window image"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let read = |light: bool, headroom: f32| -> Vec<[f32; 4]> {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_texture(upload.as_image_copy(), t.frame.as_image_copy(), extent);
            let copy = encoder.finish();
            let light = light.then_some(Light {
                post: &post,
                bloom: bloom.post_bg(),
                soft: false,
            });
            let pass = edr.encode(&device, &queue, &target, light, headroom).expect("pass");
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("window image"),
                size: crate::readback::readback_size(256),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: None,
                    },
                },
                extent,
            );
            queue.submit([copy, pass, encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU readback");
            let data = readback.get_mapped_range(..).expect("mapped");
            (0..5).map(|i| half(&data[i * 8..i * 8 + 8])).collect()
        };
        let as_drawn: Vec<f32> = [255u8, 40, 128, 253, 255]
            .iter()
            .map(|v| srgb_to_linear(f32::from(*v) / 255.0))
            .collect();
        // the frame alone: each pixel as the standard screen shows it
        let plain = read(false, 4.0);
        for (px, want) in plain.iter().zip(&as_drawn) {
            assert!(
                (px[0] - want).abs() < 2e-3 && (px[1] - want).abs() < 2e-3 && (px[2] - want).abs() < 2e-3,
                "{plain:?}"
            );
            assert_eq!(px[3], 1.0);
        }
        // a headroom of 1: nothing to add, the same image
        assert_eq!(read(true, 1.0), plain);
        // 4 times white: the light of 8 times white, by the shoulder
        let lit = read(true, 4.0);
        // (the frame's white, and what the longer shoulder shows over the
        // shoulder that ends at white)
        let over = shoulder(8.0 - 0.04, 4.0) - shoulder(8.0 - 0.04, 1.0);
        let highlight = 1.0 + over;
        assert!(highlight > 3.0 && highlight < 4.0);
        // over the world's image: the highlight, whole
        assert!((lit[0][0] - highlight).abs() < 0.01 * highlight, "{lit:?} {highlight}");
        // under the window: the window, as drawn
        assert!((lit[1][0] - as_drawn[1]).abs() < 2e-3, "{lit:?}");
        // under the knee: the frame's pixel
        assert!((lit[2][0] - as_drawn[2]).abs() < 2e-3, "{lit:?}");
        // under a faint veil: most of it still
        let veiled = as_drawn[3] + over * kept(2.0);
        assert!((lit[3][0] - veiled).abs() < 0.01 * veiled, "{lit:?} {veiled}");
        // under a window of the highlight's own colour: the window, as
        // drawn (its colour says nothing, what covers the world does)
        assert!((lit[4][0] - as_drawn[4]).abs() < 2e-3, "{lit:?}");
        for px in &lit {
            assert!(px.iter().all(|c| c.is_finite() && *c <= 4.0), "{lit:?}");
        }
    }
}

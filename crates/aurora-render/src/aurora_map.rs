//! Aurora Weather: the northern lights drawn into a map of the sky
//! (shaders/aurora_map.wgsl), which the sky shader samples (env.wgsl
//! `aurora_sky`, frame binding 37): the main view, the water's reflection
//! and refraction, the probes' captures and the second views all see the
//! same curtains for one look-up each.
//!
//! Each frame while they show (the switch on, the sun low enough), three
//! compute passes before the volumetric clouds, inside the terrain and sky
//! element of the GPU times (`MARK_AURORA_END`). The curtains are kept as
//! seen from above, by azimuth and by the logarithm of the distance, so that
//! every direction crosses the layer in the same stretch of one column:
//!
//! 1. the field, at a smaller size: the distance to each folded sheet, and what
//!    changes slowly;
//! 2. the light: the rays, the sheets and the haze standing at each place;
//! 3. the sky map: every direction of the upper sky walked up the layer, a
//!    row of the light a step.
//!
//! Its size does not follow the screen's: the cost is the same at any
//! resolution. The Weather quality sets the light's rows. The
//! planar reflections and the probes' captures are drawn before it and show
//! the previous frame's curtains, a frame late, which their pace hides.
//!
//! Units: the curtains' lower edge stands at height 1 (about 100 km), their
//! main line `dist` away toward their heading, so that its foot is seen at
//! the height chosen (5 to 80 degrees up).

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};

/// The sky map: azimuths (with one more column on each side, so that a
/// clamping sampler wraps), elevations.
pub const SKY_WIDTH: u32 = 2048 + 2;
pub const SKY_HEIGHT: u32 = 640;
/// The field's size (its pads included).
const FIELD_SIZE: (u32, u32) = (768 + 2, 240);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How long after the last frame (s) half the rows are enough: later, the
/// new ones would show as lines between the old.
const HALF_ROWS_WITHIN: f32 = 0.06;

/// The frames without the lights after which the map is let go
/// (`Backend::prepare_aurora`): a switch flipped back and forth does not
/// make it again each time.
pub(crate) const KEPT_FRAMES: u32 = 240;

/// The rows of the light (each is a step of the walk up the layer, which
/// covers about a fifth of them) and the places a row averages, for a Weather
/// quality (0 Low, 1 Medium, 2 High).
pub fn detail(quality: u32) -> (u32, u32) {
    match quality {
        0 => (192, 3),
        1 => (288, 3),
        _ => (384, 4),
    }
}

/// How dark it is for the northern lights: 0 by day, 1 once the sun is a
/// little under the horizon (env.wgsl `aurora_sky` fades them alike).
pub fn night(sun_dir: glam::Vec3) -> f32 {
    let z = sun_dir.normalize_or_zero().z;
    let t = ((z + 0.2) / 0.2).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Whether the curtains show this frame (`RainLook::aurora`, the sun):
/// the map is drawn only then, and env.wgsl `aurora_sky` reads it only
/// then, on the same brightness and sun.
pub fn wanted(look: [f32; 4], sun_dir: glam::Vec3) -> bool {
    look[0] > 0.001 && night(sun_dir) > 0.0
}

/// Where the curtains stand, from their height (`RainLook::aurora`): the
/// main one's distance toward the heading (in heights of its lower edge),
/// how far its folds swing across, and the square of how far they reach
/// along the heading's side.
fn geometry(height: f32) -> (f32, f32, f32) {
    let elev = 0.09 + (1.4 - 0.09) * height.clamp(0.0, 1.0);
    let dist = 1.0 / elev.tan();
    (dist, 0.4 + 0.15 * dist, dist * dist * 6.0 + 16.0)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct AuroraU {
    look: [f32; 4],
    geom: [f32; 4],
    step: [f32; 4],
}

impl AuroraU {
    fn new(look: [f32; 4], parts: u32, time: f32, (full, parity): (bool, u32)) -> AuroraU {
        let (dist, swing, span) = geometry(look[2]);
        // a strong display's pink lower fringe
        let storm = ((look[0] - 0.6) / 0.4).clamp(0.0, 1.0);
        AuroraU {
            look,
            geom: [dist, swing, span, storm],
            step: [time, parts as f32, parity as f32, f32::from(u8::from(full))],
        }
    }
}

/// The light's map and the groups that name it, for one quality.
struct Light {
    rows: u32,
    light_group: wgpu::BindGroup,
    sky_group: wgpu::BindGroup,
}

pub(crate) struct AuroraMap {
    field: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    sky: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    lin: wgpu::Sampler,
    field_views: [wgpu::TextureView; 3],
    field_group: wgpu::BindGroup,
    made: Option<Light>,
    /// The sky map, sampled by the frame's bind group (binding 37).
    pub(crate) view: wgpu::TextureView,
    /// The frame it was last drawn for: half its rows are drawn a frame,
    /// all of them after a frame without (made, turned on again, a still).
    last: Option<u64>,
    /// The moment it was last drawn at (s).
    time: f32,
    /// What it was drawn for: all the rows follow another look.
    look: [f32; 4],
}

fn texture(device: &wgpu::Device, label: &str, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | if cfg!(test) {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
    })
}

fn group(
    device: &wgpu::Device,
    label: &str,
    pipeline: &wgpu::ComputePipeline,
    entries: &[(u32, wgpu::BindingResource<'_>)],
) -> wgpu::BindGroup {
    let entries: Vec<_> = entries
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

/// The passes' pipelines, compiled by a thread of their own: a third of a
/// second with nothing in the driver's cache.
pub(crate) struct Pipelines {
    field: wgpu::ComputePipeline,
    light: wgpu::ComputePipeline,
    sky: wgpu::ComputePipeline,
}

impl Pipelines {
    fn new(device: &wgpu::Device) -> Pipelines {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("aurora map"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/aurora_map.wgsl").into()),
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Pipelines {
            field: pipeline("cs_field"),
            light: pipeline("cs_light"),
            sky: pipeline("cs_sky"),
        }
    }

    /// Starts the thread; it sends `None` when they are refused.
    pub(crate) fn start(device: &wgpu::Device) -> std::sync::mpsc::Receiver<Option<Pipelines>> {
        let (send, receive) = std::sync::mpsc::channel();
        let device = device.clone();
        // (a thread that cannot start drops `send`: the receiver sees it)
        if let Err(e) = std::thread::Builder::new().name("aurora-lights".into()).spawn(move || {
            let (made, refused) = crate::gpu_alloc::scoped(&device, || Pipelines::new(&device));
            let _ = send.send((!refused).then_some(made));
        }) {
            log::warn!("northern lights: no thread to make them ({e})");
        }
        receive
    }
}

impl AuroraMap {
    pub(crate) fn new(device: &wgpu::Device, pipelines: Pipelines) -> AuroraMap {
        let sky = texture(device, "aurora sky map", (SKY_WIDTH, SKY_HEIGHT));
        Self::with(device, pipelines, &sky)
    }

    fn with(device: &wgpu::Device, Pipelines { field, light, sky }: Pipelines, sky_map: &wgpu::Texture) -> AuroraMap {
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aurora map params"),
            size: std::mem::size_of::<AuroraU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let field_views = ["aurora across", "aurora slope", "aurora slow"]
            .map(|label| texture(device, label, FIELD_SIZE).create_view(&Default::default()));
        let [across, slope, slow] = &field_views;
        let field_group = group(
            device,
            "aurora field",
            &field,
            &[
                (0, params.as_entire_binding()),
                (2, wgpu::BindingResource::TextureView(across)),
                (3, wgpu::BindingResource::TextureView(slope)),
                (4, wgpu::BindingResource::TextureView(slow)),
            ],
        );
        AuroraMap {
            light,
            sky,
            field,
            params,
            lin: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("aurora map"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            field_views,
            field_group,
            made: None,
            view: sky_map.create_view(&Default::default()),
            last: None,
            time: 0.0,
            look: [0.0; 4],
        }
    }

    fn make_light(&self, device: &wgpu::Device, rows: u32) -> Light {
        let light = texture(device, "aurora light", (SKY_WIDTH, rows)).create_view(&Default::default());
        let [across, slope, slow] = &self.field_views;
        let light_group = group(
            device,
            "aurora light",
            &self.light,
            &[
                (0, self.params.as_entire_binding()),
                (1, wgpu::BindingResource::Sampler(&self.lin)),
                (5, wgpu::BindingResource::TextureView(across)),
                (6, wgpu::BindingResource::TextureView(slope)),
                (7, wgpu::BindingResource::TextureView(slow)),
                (8, wgpu::BindingResource::TextureView(&light)),
            ],
        );
        let sky_group = group(
            device,
            "aurora sky map",
            &self.sky,
            &[
                (0, self.params.as_entire_binding()),
                (1, wgpu::BindingResource::Sampler(&self.lin)),
                (9, wgpu::BindingResource::TextureView(&light)),
                (10, wgpu::BindingResource::TextureView(&self.view)),
            ],
        );
        Light {
            rows,
            light_group,
            sky_group,
        }
    }

    /// The light's map for a Weather quality, made before the frame is
    /// recorded (the caller checks that the memory is there); without it
    /// nothing is drawn.
    pub(crate) fn ensure(&mut self, device: &wgpu::Device, quality: u32) {
        self.ensure_light(device, detail(quality).0);
    }

    /// Whether [`Self::ensure`] has nothing to make.
    pub(crate) fn ready(&self, quality: u32) -> bool {
        self.made.as_ref().is_some_and(|l| l.rows == detail(quality).0)
    }

    fn ensure_light(&mut self, device: &wgpu::Device, rows: u32) {
        if self.made.as_ref().is_none_or(|l| l.rows != rows) {
            self.made = Some(self.make_light(device, rows));
            // (nothing in it yet: the next frame draws all its rows)
            self.last = None;
        }
    }

    /// Draws the map for this frame's look (`RainLook::aurora`); called
    /// only when they show ([`wanted`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        look: [f32; 4],
        quality: u32,
        time: f32,
        frame: u64,
    ) {
        self.draw(device, queue, encoder, look, detail(quality), time, frame);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        look: [f32; 4],
        (light_rows, parts): (u32, u32),
        time: f32,
        frame: u64,
    ) {
        self.ensure_light(device, light_rows);
        let mut turn = rows(self.last.replace(frame), frame);
        let elapsed = time - std::mem::replace(&mut self.time, time);
        // another look, or rows too far apart in time (few frames a second,
        // a clock that jumped)
        if std::mem::replace(&mut self.look, look) != look || !(0.0..=HALF_ROWS_WITHIN).contains(&elapsed) {
            turn.0 = true;
        }
        let Some(made) = &self.made else { return };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&AuroraU::new(look, parts, time, turn)));
        let height = |h: u32| if turn.0 { h } else { h.div_ceil(2) }.div_ceil(8);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("aurora map"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.field);
        pass.set_bind_group(0, &self.field_group, &[]);
        pass.dispatch_workgroups(FIELD_SIZE.0.div_ceil(8), height(FIELD_SIZE.1), 1);
        pass.set_pipeline(&self.light);
        pass.set_bind_group(0, &made.light_group, &[]);
        pass.dispatch_workgroups(SKY_WIDTH.div_ceil(8), height(light_rows), 1);
        pass.set_pipeline(&self.sky);
        pass.set_bind_group(0, &made.sky_group, &[]);
        pass.dispatch_workgroups(SKY_WIDTH.div_ceil(8), height(SKY_HEIGHT), 1);
    }
}

/// Which rows of the light and the sky map a frame draws: all of them
/// (`true`) when the frame before drew none (or this is a still drawn
/// again, the same frame), else every other one, the even rows on even
/// frames (the second value), so that each is a frame old at most: the
/// curtains move slowly, and the cost is halved and even from frame to
/// frame.
fn rows(last: Option<u64>, frame: u64) -> (bool, u32) {
    let full = last.is_none_or(|l| l.wrapping_add(1) != frame);
    (full, (frame & 1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curtains_stand_where_their_foot_is_seen_at_the_height_chosen() {
        for height in [0.0, 0.3, 0.7, 1.0] {
            let (dist, _, span) = geometry(height);
            let elev = (1.0 / dist).atan();
            assert!((elev - (0.09 + 1.31 * height)).abs() < 1e-4, "height {height}: {elev}");
            assert!(span > dist * dist, "the curtains reach far along the side");
        }
    }

    #[test]
    fn half_the_rows_a_frame_all_of_them_after_a_gap() {
        assert!(rows(None, 7).0, "the first frame draws them all");
        assert_eq!(rows(Some(6), 7), (false, 1));
        assert_eq!(rows(Some(7), 8), (false, 0));
        assert!(rows(Some(3), 7).0, "after frames without");
        assert!(rows(Some(7), 7).0, "a still drawn again");
    }

    #[test]
    fn they_show_only_once_the_sun_is_down() {
        assert_eq!(night(glam::Vec3::Z), 0.0);
        assert_eq!(night(glam::Vec3::new(1.0, 0.0, 0.0)), 0.0);
        assert!(night(glam::Vec3::new(1.0, 0.0, -0.1)) > 0.0);
        assert_eq!(night(glam::Vec3::new(0.0, 0.0, -1.0)), 1.0);
    }

    #[test]
    fn the_sky_shader_knows_the_maps_width() {
        let env = crate::env_wgsl();
        assert!(env.contains(&format!("const AURORA_MAP_WIDTH: f32 = {SKY_WIDTH}.0;")));
        // and fades at dusk as `night` does
        assert!(env.contains("let night = 1.0 - smoothstep(-0.2, 0.0, normalize(frame.sky_sun.xyz).z);"));
    }

    fn half(bits: u16) -> f32 {
        let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
        let (e, m) = (i32::from((bits >> 10) & 31), f32::from(bits & 1023));
        match e {
            0 => sign * m * 2f32.powi(-24),
            31 => f32::NAN,
            _ => sign * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
        }
    }

    /// The whole map's texels, drawn off screen at a fixed moment; none
    /// without an adapter.
    fn drawn(look: [f32; 4], detail: (u32, u32), times: &[f32]) -> Option<Vec<[f32; 3]>> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let caps = adapter.get_downlevel_capabilities().flags;
        if !caps.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
            return None;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        let sky = texture(&device, "sky", (SKY_WIDTH, SKY_HEIGHT));
        let mut map = AuroraMap::with(&device, Pipelines::new(&device), &sky);
        let row = (SKY_WIDTH * 8).next_multiple_of(256);
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(u64::from(row * SKY_HEIGHT)),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for (n, t) in times.iter().enumerate() {
            let mut enc = device.create_command_encoder(&Default::default());
            map.draw(&device, &queue, &mut enc, look, detail, *t, n as u64);
            if n + 1 == times.len() {
                enc.copy_texture_to_buffer(
                    sky.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &out,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(row),
                            rows_per_image: None,
                        },
                    },
                    wgpu::Extent3d {
                        width: SKY_WIDTH,
                        height: SKY_HEIGHT,
                        depth_or_array_layers: 1,
                    },
                );
            }
            queue.submit([enc.finish()]);
        }
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the read back maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = out.slice(..).get_mapped_range().expect("mapped").to_vec();
        let mut texels = Vec::new();
        for line in bytes.chunks(row as usize) {
            for px in line[..(SKY_WIDTH * 8) as usize].chunks(8) {
                texels.push([0, 2, 4].map(|o| half(u16::from_le_bytes([px[o], px[o + 1]]))));
            }
        }
        Some(texels)
    }

    /// How far apart two maps are: the mean of their differences over their
    /// mean light, and the largest difference over the brightest light.
    fn apart(a: &[[f32; 3]], b: &[[f32; 3]]) -> (f32, f32) {
        let (mut sum, mut light, mut worst, mut top) = (0.0f64, 0.0f64, 0.0f32, 0.0f32);
        for (x, y) in a.iter().zip(b) {
            for (x, y) in x.iter().zip(y) {
                assert!(x.is_finite() && y.is_finite());
                sum += f64::from((x - y).abs());
                light += f64::from(*y);
                worst = worst.max((x - y).abs());
                top = top.max(*y);
            }
        }
        ((sum / light) as f32, worst / top)
    }

    #[test]
    fn no_piece_of_a_curtain_is_stepped_over() {
        let _gpu = crate::test_gpu::lock();
        // low and high in the sky, against twice the rows of High
        for (look, time) in [([0.9, 0.0, 0.25, 0.0], 100.0), ([0.5, 5.5, 0.6, 3.0], 5000.0)] {
            let Some(reference) = drawn(look, (768, 4), &[time]) else {
                eprintln!("no GPU adapter: skipped");
                return;
            };
            for quality in [0, 2] {
                let map = drawn(look, detail(quality), &[time]).expect("drawn before");
                let (mean, worst) = apart(&map, &reference);
                eprintln!("{look:?} at {time}, quality {quality}: mean {mean:.4}, worst {worst:.4}");
                assert!(mean < 0.09, "{look:?} at {time}, quality {quality}: mean {mean}");
            }
        }
    }

    #[test]
    fn half_the_rows_a_frame_look_like_all_of_them() {
        let _gpu = crate::test_gpu::lock();
        let look = [1.0, 0.0, 0.25, 0.0];
        // two frames at 60 Hz: the second draws half the rows
        let (t0, t1) = (100.0, 100.0 + 1.0 / 60.0);
        let Some(all) = drawn(look, detail(2), &[t1]) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let half = drawn(look, detail(2), &[t0, t1]).expect("drawn before");
        let (mean, worst) = apart(&half, &all);
        eprintln!("half the rows: mean {mean:.5}, worst {worst:.5}");
        assert!(mean < 0.01 && worst < 0.03, "mean {mean}, worst {worst}");
    }

    #[test]
    fn a_slow_frame_draws_all_the_rows() {
        let _gpu = crate::test_gpu::lock();
        let look = [1.0, 0.0, 0.25, 0.0];
        // five frames a second: rows 200 ms apart would show
        let Some(all) = drawn(look, detail(0), &[100.2]) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        assert_eq!(drawn(look, detail(0), &[100.0, 100.2]).expect("drawn before"), all);
        // nor a clock set back
        assert_eq!(drawn(look, detail(0), &[300.0, 100.2]).expect("drawn before"), all);
    }

    #[test]
    fn the_map_wraps_round_the_compass() {
        let _gpu = crate::test_gpu::lock();
        // the curtains toward the south, then the seam at the north in them
        for heading in [0.0] {
            let Some(map) = drawn([0.9, heading, 0.3, 0.0], detail(2), &[100.0]) else {
                eprintln!("no GPU adapter: skipped");
                return;
            };
            let w = SKY_WIDTH as usize;
            for line in map.chunks(w) {
                // (to a rounding: two pi is not exact)
                for (pad, column) in [(line[0], line[w - 2]), (line[w - 1], line[1])] {
                    for (x, y) in pad.iter().zip(column) {
                        assert!((x - y).abs() < 1e-3, "{pad:?} is not {column:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_map_shader_is_valid_for_vulkan_and_metal() {
        let source = include_str!("shaders/aurora_map.wgsl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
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
    }
}

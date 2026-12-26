//! Local exposure (`shaders/local_exposure.wgsl`, applied by post.wgsl
//! `local_gain`), Aurora's own: the Second Life viewer has one exposure for
//! the whole picture. In a dim room with a bright doorway in view that
//! exposure goes down and the walls with it; here the walls are given back
//! what it took from them, never more, and a small bright area is held back
//! a little. A picture that is lit evenly is left as it is, and light past
//! white counts as white: a bright sky does not make a shadow of the rest.
//!
//! Between frames only the frame's level is kept, eased by the automatic
//! exposure's own clock: a photo has a level of its own, the same for all
//! its tiles, and a film goes by the film's time.

use crate::compute_modules::ComputeModules;
use crate::pipeline_cache::CachedPipelines;
use bytemuck::{Pod, Zeroable};

/// The tiles of the picture and the steps of brightness of its grid
/// (local_exposure.wgsl `TILES`, `BINS`).
const TILES: (u32, u32) = (64, 36);
const BINS: u32 = 32;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// What a frame does with the local exposure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFrame {
    /// The window's, or a film's: measured, its level eased.
    Live,
    /// A photo in one pass, or the whole photo drawn small before its tiles:
    /// measured, at its own level at once.
    Photo,
    /// A tile: what the whole photo measured.
    Tile,
    /// A frame that shows no whole picture to measure: drawn without, the
    /// live level left as it is.
    Apart,
    /// None: a sky without exposure, or the setting off. The level is old by
    /// the time it is on again.
    Off,
}

/// What a frame draws, for [`LocalFrame::of`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Drawn {
    /// The setting, under a tone-mapped sky.
    pub(crate) on: bool,
    /// Read back as a photo, not a film's frame.
    pub(crate) photo: bool,
    /// One tile of it, and whether the whole photo was measured before.
    pub(crate) tile: bool,
    pub(crate) measured: bool,
    /// A 360° photo's face (each face's own level would show at the edges of
    /// the cube), or a cut-out subject on an empty background.
    pub(crate) partial: bool,
}

impl LocalFrame {
    pub(crate) fn of(d: Drawn) -> LocalFrame {
        match d {
            Drawn { on: false, .. } => LocalFrame::Off,
            Drawn { partial: true, .. } => LocalFrame::Apart,
            Drawn { photo: false, .. } => LocalFrame::Live,
            Drawn { tile: false, .. } => LocalFrame::Photo,
            Drawn { measured: true, .. } => LocalFrame::Tile,
            Drawn { .. } => LocalFrame::Apart,
        }
    }

    /// Whether the post pass applies it to this frame.
    pub(crate) fn applied(self) -> bool {
        !matches!(self, LocalFrame::Off | LocalFrame::Apart)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LocalU {
    a: [f32; 4],
    b: [f32; 4],
}

/// The grids of one picture and its level.
struct Set {
    raw: wgpu::TextureView,
    tiles: wgpu::Buffer,
    params: wgpu::Buffer,
    blur: wgpu::BindGroup,
    level: wgpu::BindGroup,
    wide_group: wgpu::BindGroup,
    grid: wgpu::TextureView,
    wide: wgpu::TextureView,
    #[cfg(test)]
    state: wgpu::Buffer,
}

pub(crate) struct LocalExposure {
    build: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
    level: wgpu::ComputePipeline,
    wide: wgpu::ComputePipeline,
    live: Set,
    /// The next live frame that measures takes its level at once: it was cut
    /// (`cut`), or off since the last one. A photo or a held frame in
    /// between leaves it asked.
    restart: bool,
    /// A photo's, while one is drawn: the window's frames between its tiles
    /// keep their own.
    photo: Option<Set>,
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

impl LocalExposure {
    /// `exposure`: the automatic exposure's state (`Exposure::state`).
    pub(crate) fn new(device: &wgpu::Device, exposure: &wgpu::Buffer) -> LocalExposure {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("local exposure"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/local_exposure.wgsl").into()),
        });
        let [build, blur, level, wide] = ["cs_build", "cs_blur", "cs_level", "cs_wide"].map(|name| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some("local exposure"),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        let live = Set::new(device, [&blur, &level, &wide], exposure);
        LocalExposure {
            build,
            blur,
            level,
            wide,
            live,
            restart: false,
            photo: None,
        }
    }

    /// Another place than the last frame's: the next live frame that
    /// measures takes its level at once. Asked as the frame comes, for one
    /// that is not drawn (no image to draw it into) does not `encode`.
    pub(crate) fn cut(&mut self) {
        self.restart = true;
    }

    /// Measures `scene`, the image the tone mapping reads, after the
    /// automatic exposure and by its clock (`eased`). `photo_open`: a
    /// photo is being drawn in parts, whose measure is kept for its tiles.
    #[allow(clippy::too_many_arguments, reason = "the frame's inputs, each its own")]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        exposure: &wgpu::Buffer,
        frame: LocalFrame,
        eased: &crate::exposure::Eased,
        photo_open: bool,
    ) {
        self.restart |= frame == LocalFrame::Off;
        let set = match frame {
            LocalFrame::Off | LocalFrame::Apart | LocalFrame::Live if !photo_open => {
                self.photo = None;
                &self.live
            }
            LocalFrame::Off | LocalFrame::Apart | LocalFrame::Live => &self.live,
            LocalFrame::Photo | LocalFrame::Tile => self
                .photo
                .get_or_insert_with(|| Set::new(device, [&self.blur, &self.level, &self.wide], exposure)),
        };
        if !frame.applied() || frame == LocalFrame::Tile {
            return;
        }
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let photo = frame == LocalFrame::Photo;
        let restart = !photo && !eased.hold && std::mem::take(&mut self.restart);
        let u = LocalU {
            a: [
                eased.dt,
                eased.speed,
                flag(photo || restart || eased.reset && !eased.hold),
                flag(eased.hold && !photo),
            ],
            b: [eased.curve_max, 0.0, 0.0, 0.0],
        };
        queue.write_buffer(&set.params, 0, bytemuck::bytes_of(&u));
        let build = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("local exposure build"),
            layout: &self.build.get_bind_group_layout(0),
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(scene)),
                entry(1, wgpu::BindingResource::TextureView(&set.raw)),
                entry(4, set.tiles.as_entire_binding()),
                entry(6, exposure.as_entire_binding()),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("local exposure"),
            timestamp_writes: None,
        });
        let tiles = [TILES.0.div_ceil(8), TILES.1.div_ceil(8), 1];
        for (pipeline, group, [x, y, z]) in [
            (&self.build, &build, tiles),
            (&self.blur, &set.blur, [TILES.0.div_ceil(4), TILES.1.div_ceil(4), BINS.div_ceil(4)]),
            (&self.level, &set.level, [1, 1, 1]),
            (&self.wide, &set.wide_group, tiles),
        ] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(x, y, z);
        }
    }

    /// The grid and the wide blur the post pass reads for `frame`.
    pub(crate) fn views(&self, frame: LocalFrame) -> (&wgpu::TextureView, &wgpu::TextureView) {
        let set = match (frame, &self.photo) {
            (LocalFrame::Photo | LocalFrame::Tile, Some(photo)) => photo,
            _ => &self.live,
        };
        (&set.grid, &set.wide)
    }
}

impl Set {
    fn new(device: &wgpu::Device, [blur, level, wide]: [&wgpu::ComputePipeline; 3], exposure: &wgpu::Buffer) -> Set {
        let texture = |label: &str, depth: Option<u32>| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: TILES.0,
                        height: TILES.1,
                        depth_or_array_layers: depth.unwrap_or(1),
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: if depth.is_some() {
                        wgpu::TextureDimension::D3
                    } else {
                        wgpu::TextureDimension::D2
                    },
                    format: FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let raw = texture("local exposure tiles", Some(BINS));
        let grid = texture("local exposure grid", Some(BINS));
        let wide_view = texture("local exposure wide", None);
        let storage = wgpu::BufferUsages::STORAGE;
        let tiles = buffer("local exposure means", u64::from(TILES.0 * TILES.1) * 8, storage);
        // (a new buffer reads zero: no level yet, the first is its target)
        let state = buffer("local exposure level", 16, storage | wgpu::BufferUsages::COPY_SRC);
        let params = buffer(
            "local exposure params",
            std::mem::size_of::<LocalU>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let group = |pipeline: &wgpu::ComputePipeline, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local exposure"),
                layout: &pipeline.get_bind_group_layout(0),
                entries,
            })
        };
        Set {
            blur: group(
                blur,
                &[
                    entry(1, wgpu::BindingResource::TextureView(&grid)),
                    entry(2, wgpu::BindingResource::TextureView(&raw)),
                ],
            ),
            level: group(
                level,
                &[
                    entry(4, tiles.as_entire_binding()),
                    entry(5, state.as_entire_binding()),
                    entry(6, exposure.as_entire_binding()),
                    entry(7, params.as_entire_binding()),
                ],
            ),
            wide_group: group(
                wide,
                &[
                    entry(3, wgpu::BindingResource::TextureView(&wide_view)),
                    entry(4, tiles.as_entire_binding()),
                    entry(5, state.as_entire_binding()),
                    entry(6, exposure.as_entire_binding()),
                ],
            ),
            raw,
            tiles,
            params,
            grid,
            wide: wide_view,
            #[cfg(test)]
            state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// post.wgsl `local_gain` for a part `d` stops from the frame's level,
    /// in stops, with the stops the exposure took from the view.
    fn stops(d: f32, budget: f32, strength: f32, shadows: f32) -> f32 {
        let lift = (0.45 * (-d - 1.5).max(0.0)).min(budget) * shadows;
        let cut = 0.4 * (d - 1.5).max(0.0);
        ((lift - cut) * strength).clamp(-1.0, 1.0)
    }

    #[test]
    fn the_shadows_get_back_what_the_exposure_took_and_no_more() {
        for budget in [0.0, 0.02, 0.5, 1.0] {
            for i in -160..=160 {
                let d = i as f32 * 0.1;
                let gain = stops(d, budget, 1.0, 1.0);
                assert!(gain <= budget && (-1.0..=1.0).contains(&gain), "{d} {budget}: {gain}");
                if d.abs() <= 1.5 {
                    assert_eq!(gain, 0.0, "a part near the frame's level is left as it is");
                }
                // "highlights only", and off
                assert!(stops(d, budget, 1.0, 0.0) <= 0.0);
                assert_eq!(stops(d, budget, 0.0, 1.0), 0.0);
            }
        }
        let post = include_str!("shaders/post.wgsl");
        for line in [
            "const LE_SHADOW_BAND: f32 = 1.5;",
            "const LE_SHADOW: f32 = 0.45;",
            "const LE_BRIGHT_BAND: f32 = 1.5;",
            "const LE_BRIGHT: f32 = 0.4;",
            "let lift = min(LE_SHADOW * max(-d - LE_SHADOW_BAND, 0.0), w.b) * post.local_exposure.z;",
            "let cut = LE_BRIGHT * max(d - LE_BRIGHT_BAND, 0.0);",
            "let l = clamp(log2(max(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-9)), LE_LOW, w.a);",
        ] {
            assert!(post.contains(line), "{line}");
        }
        let passes = include_str!("shaders/local_exposure.wgsl");
        for line in ["const LE_LOW: f32 = -10.0;", "const LE_HIGH: f32 = 6.0;"] {
            assert!(post.contains(line) && passes.contains(line), "{line}");
        }
    }

    #[test]
    fn a_photo_never_moves_the_windows_level() {
        let live = Drawn {
            on: true,
            ..Default::default()
        };
        assert_eq!(LocalFrame::of(live), LocalFrame::Live);
        let photo = Drawn { photo: true, ..live };
        assert_eq!(LocalFrame::of(photo), LocalFrame::Photo);
        let tile = Drawn {
            tile: true,
            measured: true,
            ..photo
        };
        assert_eq!(LocalFrame::of(tile), LocalFrame::Tile);
        // the whole photo not drawn before its tiles: none, rather than a
        // level for each
        assert_eq!(LocalFrame::of(Drawn { measured: false, ..tile }), LocalFrame::Apart);
        assert_eq!(LocalFrame::of(Drawn { partial: true, ..live }), LocalFrame::Apart);
        assert_eq!(LocalFrame::of(Drawn { on: false, ..tile }), LocalFrame::Off);
        assert_eq!(
            LocalFrame::of(Drawn {
                on: false,
                partial: true,
                ..live
            }),
            LocalFrame::Off
        );
        assert!([LocalFrame::Live, LocalFrame::Photo, LocalFrame::Tile].iter().all(|f| f.applied()));
        assert!(!LocalFrame::Off.applied() && !LocalFrame::Apart.applied());
    }

    /// The passes on a picture half dark and half lit: the level is the log
    /// of its mean, eased by the clock given, taken at once on a cut, held
    /// when asked, and a photo leaves it alone.
    #[test]
    fn the_level_follows_the_pictures_mean_by_the_clock_given_gpu() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = crate::test_gpu::device() else {
            return;
        };
        // (16-bit floats, by their bits)
        let picture = |dark: u16, lit: u16| {
            let texels: Vec<u16> = (0..128 * 72)
                .flat_map(|i| {
                    let v = if i % 128 < 64 { dark } else { lit };
                    [v, v, v, 0x3C00]
                })
                .collect();
            wgpu::util::DeviceExt::create_texture_with_data(
                &device,
                &queue,
                &wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: 128,
                        height: 72,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytemuck::cast_slice(&texels),
            )
            .create_view(&Default::default())
        };
        // the curve pulled down by half a stop
        let exposure = wgpu::util::DeviceExt::create_buffer_init(
            &device,
            &wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[1.0f32, 1.0, 0.0, 1.0, 0.0, std::f32::consts::SQRT_2]),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let mut local = LocalExposure::new(&device, &exposure);
        let eased = |dt: f32, hold: bool, curve_max: f32| crate::exposure::Eased {
            dt,
            speed: 1.0,
            reset: false,
            hold,
            curve_max,
        };
        let mut run = |scene: &wgpu::TextureView, frame, eased: crate::exposure::Eased, cut: bool| {
            let back = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(16),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            if cut {
                local.cut();
            }
            local.encode(&device, &queue, &mut encoder, scene, &exposure, frame, &eased, true);
            encoder.copy_buffer_to_buffer(&local.live.state, 0, &back, 0, 16);
            queue.submit([encoder.finish()]);
            back.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            let view = back.get_mapped_range(..).expect("mapped");
            let level: Vec<f32> = bytemuck::pod_collect_to_vec(&view[..]);
            level
        };
        // (0.0625 and 0.1875, then 0.5 and 1.5)
        let (dim, bright) = (picture(0x2C00, 0x3200), picture(0x3800, 0x3E00));
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let first = run(&dim, LocalFrame::Live, eased(0.1, false, 2.0), false);
        assert!(near(first[0], -3.0) && near(first[3], 0.5), "{first:?}");
        // three stops brighter, eased over a second, then held, then cut
        let then = run(&bright, LocalFrame::Live, eased(1.0, false, 2.0), false);
        assert!(near(then[0], -3.0 * (-1.0f32).exp()) && near(then[1], 0.0), "{then:?}");
        let held = run(&bright, LocalFrame::Live, eased(1.0, true, 0.0), false);
        assert!(near(held[0], then[0]) && held[3] == 0.0, "{held:?}");
        let held = run(&dim, LocalFrame::Live, eased(1.0, true, 0.0), true);
        assert!(near(held[0], then[0]), "a hold outlasts a cut: {held:?}");
        let photo = run(&dim, LocalFrame::Photo, eased(1.0, true, 2.0), false);
        assert_eq!(photo, held, "the photo has its own");
        // (the cut asked while it was held, the photo's frame in between)
        let cut = run(&bright, LocalFrame::Live, eased(0.0, false, 2.0), false);
        assert!(near(cut[0], 0.0), "{cut:?}");
        // and once only
        let after = run(&dim, LocalFrame::Live, eased(0.0, false, 2.0), false);
        assert!(near(after[0], 0.0) && near(after[1], -3.0), "{after:?}");
        let cut = run(&bright, LocalFrame::Live, eased(0.0, false, 2.0), true);
        assert!(near(cut[0], 0.0), "{cut:?}");
        // a frame with no whole picture leaves the level; turned off then on
        // again, it starts from what is seen
        run(&dim, LocalFrame::Apart, eased(0.0, false, 2.0), false);
        let kept = run(&dim, LocalFrame::Live, eased(0.0, false, 2.0), false);
        assert!(near(kept[0], 0.0), "{kept:?}");
        run(&dim, LocalFrame::Off, eased(0.0, false, 2.0), false);
        let back = run(&dim, LocalFrame::Live, eased(0.0, false, 2.0), false);
        assert!(near(back[0], -3.0), "{back:?}");
        // a sky past white counts as white, whatever its strength (0.0625
        // under 8, then under 32)
        let level = ((0.0625f32 + 1.58) / 2.0).log2();
        for sky in [0x4800, 0x5000] {
            let sky = run(&picture(0x2C00, sky), LocalFrame::Live, eased(0.0, false, 2.0), true);
            assert!(near(sky[0], level), "{sky:?} {level}");
        }
    }
}

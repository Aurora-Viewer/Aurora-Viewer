//! The projectors' shadow maps kept from frame to frame.
//!
//! Every projector that casts drew all its casters into its map at each
//! frame, and a cull of every face for it. Most of what a lamp lights
//! stands still. While a projector's light holds still and nothing changed
//! in its beam, the casters that stand still (`gpu_cull::stands_still`) are
//! drawn once into a layer kept aside, and a frame then lays that layer over
//! the map's tile and draws over it only what moves: avatars and what they
//! wear, rigged objects, physical ones and those that moved a moment ago
//! (`object_flags::PHYSICAL`, the viewer's scene/shelter_hold.rs), what an
//! anchor moves, flexible prims, animated alpha. A caster that comes, goes, moves or changes in the beam
//! (`StillChanges`) has the map drawn whole again in that very frame.
//!
//! Engines keep the depth of what stands still apart from what moves in the
//! same way: id Tech 6's shadow atlas caches its static geometry and
//! composites the dynamic one over it (Sousa and Geffroy, "The devil is in
//! the details", SIGGRAPH 2016), Unreal Engine's whole scene shadow caching
//! of movable lights and the static pages of its virtual shadow maps
//! ("separate static caching"), Unity HDRP's mixed cached shadow maps.
//!
//! The culling fills one bin per map, so one frame cannot draw a map's
//! still casters and its moving ones apart. A map to keep therefore takes
//! two frames ([`Step`]): the whole tile of a frame is copied to a spare
//! layer, and at the next frame the bin takes the still casters alone. They
//! are drawn in the map's own tile, which is copied to the kept layer, and
//! the tile is then the spare layer's: what moves in that one beam is a
//! frame old for that one frame. From then on the bin takes what moves
//! alone. Drawn in its own tile, a still caster covers the texels it covers
//! in a map drawn whole, at the same depths: a kept map is that map to the
//! bit.
//!
//! The depth goes from a layer to a tile and back with a draw
//! (held_projectors.wgsl): wgpu copies a depth texture whole or not at all.
//!
//! `AURORA_KEPT_LAMPS=0` draws every map whole at each frame, as before;
//! `check` keeps them and logs how each stands (docs/TESTING.md).

use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};

use crate::pipeline_cache::CachedPipelines;
use crate::projector_shadows::MAX_PROJECTOR_SHADOWS;

/// How long a beam must have stood unchanged before its still casters are
/// kept: longer than a change of level of detail fades
/// (`types::LOD_FADE_MS`), whose dither the shadow passes follow on the
/// clock with no change of a record between its two ends.
pub(crate) const SETTLE: Duration = Duration::from_millis(500);

/// How long a kept layer serves before it is drawn again, whatever was told:
/// the last resort for what no table tells (a terrain edit in place). A
/// texture whose texels were written is told, for the masked casters whose
/// shadow goes through it (`RecordStore::mark_retextured`).
pub(crate) const REFRESH: Duration = Duration::from_secs(4);

/// The most changed bounds a frame carries (`StillChanges`): past it, as
/// while a region arrives, every map is drawn whole.
pub(crate) const MOST_CHANGES: usize = 1024;

/// Whether the projectors' maps are kept (`AURORA_KEPT_LAMPS`, on unless 0).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_LAMPS").map_or(true, |v| v != "0"))
}

/// `AURORA_KEPT_LAMPS=check`: how the maps stand is logged once a second.
pub(crate) fn logged() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_KEPT_LAMPS").is_ok_and(|v| v == "check"))
}

/// What changed among the casters that stand still since the frame before,
/// from the main thread's tables (`RecordStore::take_casters`,
/// `GpuTable::take_bounds`).
#[derive(Debug, Default, Clone)]
pub(crate) struct StillChanges {
    /// Counts the frames whose changes were too many to tell one by one, or
    /// were not followed: a map kept under another count is drawn again.
    pub lost: u64,
    /// World spheres where a still caster came, went, moved or changed: for
    /// one that moved, where it was and where it is.
    pub bounds: Vec<[f32; 4]>,
    /// Those of `bounds` whose faces or records changed where they stand: a
    /// change of level of detail fades for a moment after it is told
    /// ([`SETTLE`]).
    pub changed: Vec<[f32; 4]>,
}

impl StillChanges {
    /// Adds the changes of a later frame.
    pub fn join(&mut self, later: StillChanges) {
        self.lost = self.lost.max(later.lost);
        self.bounds.extend(later.bounds);
        self.changed.extend(later.changed);
        if self.bounds.len() > MOST_CHANGES {
            self.bounds.clear();
            self.changed.clear();
            self.lost += 1;
        }
    }
}

/// A projector's map this frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Beam {
    pub slot: usize,
    pub vp: Mat4,
    /// Side of its tile in texels.
    pub side: u32,
    /// The camera's reach leaves nothing out of the beam: its still casters
    /// are then the same wherever the camera goes ([`within_reach`]).
    pub reached: bool,
    /// A still caster changed in the beam ([`touched`]).
    pub touched: bool,
    /// The terrain's casters in the beam ([`terrain_key`]).
    pub terrain: u64,
}

/// The still casters whose faces or records keep changing where they stand
/// (a texture a script slides, a transparency that pulses): told to the
/// culling, which bins them with what moves (`CullFrame::restless`). A map
/// is then kept without them, and their next change draws no map again.
/// Without this, one such caster in a beam left its map never kept.
///
/// A caster is one of them from its second change within [`SETTLE`] of the
/// one before, until it has not changed for `SETTLE`: a single change (a
/// level of detail, an edit) draws its maps again once, as it always did.
#[derive(Debug, Default)]
pub(crate) struct Restless {
    /// The casters that changed within `SETTLE`, by the bits of their
    /// sphere: their last change, and whether they had changed just before.
    recent: std::collections::HashMap<[u32; 4], (Instant, bool)>,
    /// Those that keep changing, for the culling.
    list: Vec<[f32; 4]>,
    touching: Vec<[f32; 4]>,
}

impl Restless {
    /// Takes the frame's changes. [`Self::touching`] is then the places
    /// whose maps are to draw again: a caster that came, went or moved; one
    /// that changed, unless it keeps changing (no map holds it then); and
    /// one that kept changing and has not for `SETTLE`, which the maps hold
    /// again from now on. Beyond `gpu_cull::RESTLESS` such casters, the
    /// others draw their maps again at each change, as all did.
    pub fn take(&mut self, changes: &StillChanges, now: Instant) {
        let bits = |s: &[f32; 4]| s.map(f32::to_bits);
        self.touching.clear();
        // first those that have settled: a change of this frame is then a
        // first one again
        let (list, touching) = (&mut self.list, &mut self.touching);
        self.recent.retain(|sphere, &mut (at, kept_on)| {
            let waits = now.duration_since(at) < SETTLE;
            if !waits && kept_on {
                list.retain(|s| bits(s) != *sphere);
                touching.push(sphere.map(f32::from_bits));
            }
            waits
        });
        for sphere in &changes.changed {
            let known = self.recent.get(&bits(sphere)).copied();
            let kept_on = match known {
                Some((_, true)) => true,
                // its second change in a row: apart from now on
                Some((_, false)) if self.list.len() < crate::gpu_cull::RESTLESS => {
                    self.list.push(*sphere);
                    self.touching.push(*sphere);
                    true
                }
                _ => {
                    self.touching.push(*sphere);
                    false
                }
            };
            // (bounded as what a frame may tell: past it, as before)
            if known.is_some() || self.recent.len() < MOST_CHANGES {
                self.recent.insert(bits(sphere), (now, kept_on));
            }
        }
        if changes.changed.is_empty() {
            self.touching.extend_from_slice(&changes.bounds);
        } else {
            let changed: std::collections::HashSet<[u32; 4]> = changes.changed.iter().map(bits).collect();
            self.touching.extend(changes.bounds.iter().filter(|s| !changed.contains(&bits(s))));
        }
    }

    pub fn touching(&self) -> &[[f32; 4]] {
        &self.touching
    }

    /// For `CullFrame::restless`.
    pub fn spheres(&self) -> impl ExactSizeIterator<Item = [f32; 4]> + '_ {
        self.list.iter().copied()
    }

    /// No map is kept: nothing is held apart any more.
    pub fn forget(&mut self) {
        self.recent.clear();
        self.list.clear();
        self.touching.clear();
    }
}

/// What a projector's map takes this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Every caster, into its cleared tile, as without keeping. `save`: the
    /// finished tile is then copied to the spare layer, for the `Capture`
    /// of the next frame.
    Whole { save: bool },
    /// Its still casters alone, which its kept layer then holds; its tile
    /// is the one of the frame before, from the spare layer.
    Capture,
    /// Its kept layer laid over its tile, and what moves drawn over it.
    /// `save`: as `Whole`'s, to draw the kept layer again.
    Held { save: bool },
}

impl Step {
    /// The culling gives the map's bin only what stands still.
    pub fn still_only(self) -> bool {
        self == Step::Capture
    }

    /// The culling gives the map's bin only what moves.
    pub fn moving_only(self) -> bool {
        matches!(self, Step::Held { .. })
    }

    pub fn saves(self) -> bool {
        matches!(self, Step::Whole { save: true } | Step::Held { save: true })
    }
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    vp: Mat4,
    side: u32,
    terrain: u64,
    /// Since when nothing changed in the beam.
    quiet: Instant,
    /// When its kept layer was drawn; None: it has none.
    kept: Option<Instant>,
}

/// How each projector's map stands, apart from the layers so that it is
/// tested without a GPU.
#[derive(Debug, Default)]
pub(crate) struct HeldMaps {
    slots: [Option<Slot>; MAX_PROJECTOR_SHADOWS],
    /// The map whose whole tile of the frame before is in the spare layer.
    saved: Option<usize>,
    /// The map whose tile this frame copies there.
    saving: Option<usize>,
    lost: u64,
    /// What all the maps were drawn under (`begin`).
    key: u64,
    /// Since the last log: frames of maps drawn whole, kept, and captures.
    pub counts: [u32; 3],
}

impl HeldMaps {
    /// A frame that draws the projectors' maps begins. `lost`:
    /// `StillChanges::lost`; `key`: what every map depends on beside its
    /// own beam (the atlas, how the faces cast): under another one, nothing
    /// is kept.
    pub fn begin(&mut self, lost: u64, key: u64) {
        if lost != self.lost || key != self.key {
            self.forget();
            self.lost = lost;
            self.key = key;
        }
        self.saved = self.saving.take();
    }

    /// Nothing is kept: every map is drawn whole until it settles again.
    pub fn forget(&mut self) {
        self.slots = [None; MAX_PROJECTOR_SHADOWS];
        self.saved = None;
        self.saving = None;
    }

    /// Slot `slot` draws no projector's map this frame.
    pub fn idle(&mut self, slot: usize) {
        if let Some(s) = self.slots.get_mut(slot) {
            *s = None;
        }
        if self.saved == Some(slot) {
            self.saved = None;
        }
    }

    /// What `beam`'s map takes this frame, `keeping` or not at all (then
    /// every map is drawn whole).
    pub fn plan(&mut self, beam: &Beam, keeping: bool, now: Instant) -> Step {
        let step = self.step(beam, keeping, now);
        self.counts[match step {
            Step::Whole { .. } => 0,
            Step::Held { .. } => 1,
            Step::Capture => 2,
        }] += 1;
        step
    }

    fn step(&mut self, beam: &Beam, keeping: bool, now: Instant) -> Step {
        let Some(slot) = self.slots.get_mut(beam.slot) else {
            return Step::Whole { save: false };
        };
        let saved = self.saved == Some(beam.slot);
        let stands = slot.is_some_and(|s| s.vp == beam.vp && s.side == beam.side && s.terrain == beam.terrain);
        if !keeping || !stands || beam.touched || !beam.reached {
            *slot = keeping.then_some(Slot {
                vp: beam.vp,
                side: beam.side,
                terrain: beam.terrain,
                quiet: now,
                kept: None,
            });
            if saved {
                self.saved = None;
            }
            return Step::Whole { save: false };
        }
        let Some(s) = slot.as_mut() else {
            return Step::Whole { save: false };
        };
        if saved {
            // the tile of the frame before is in the spare layer: this
            // frame's bin is its still casters'
            self.saved = None;
            s.kept = Some(now);
            return Step::Capture;
        }
        let due = match s.kept {
            None => now.duration_since(s.quiet) >= SETTLE,
            Some(at) => now.duration_since(at) >= REFRESH,
        };
        // one spare layer: one map a frame
        let save = due && self.saving.is_none();
        if save {
            self.saving = Some(beam.slot);
        }
        match s.kept {
            None => Step::Whole { save },
            Some(_) => Step::Held { save },
        }
    }
}

/// Centre and radius of a sphere around the beam of a projector's map
/// (`vp`: depth from 0 to 1).
pub(crate) fn beam_sphere(vp: Mat4) -> (Vec3, f32) {
    let inv = vp.inverse();
    let corners: [Vec3; 8] = std::array::from_fn(|i| {
        let at = Vec3::new(
            if i & 1 == 0 { -1.0 } else { 1.0 },
            if i & 2 == 0 { -1.0 } else { 1.0 },
            if i & 4 == 0 { 0.0 } else { 1.0 },
        );
        inv.project_point3(at)
    });
    let centre = corners.iter().sum::<Vec3>() / 8.0;
    let radius = corners.iter().map(|c| c.distance(centre)).fold(0.0, f32::max);
    (centre, radius)
}

/// Whether the camera's reach leaves no caster out of a beam (cull.wgsl
/// `face_mask`): the whole beam is nearer than the shadows reach and than
/// where an object gone at the draw distance comes back in (cull.wgsl
/// `edge_fade`: two bands of `fade` inside it). Its still casters are then
/// every one in the beam, wherever the camera stands within that.
pub(crate) fn within_reach((centre, radius): (Vec3, f32), eye: Vec3, shadow_distance: f32, draw_distance: f32, fade: f32) -> bool {
    let far = centre.distance(eye) + radius;
    far.is_finite() && far < shadow_distance && far < draw_distance - 2.0 * fade.max(0.0)
}

/// Whether one of `changes` reaches into the beam of `planes`
/// (`gpu_cull::view_planes` of its map's matrix).
pub(crate) fn touched(planes: &[[f32; 4]; 6], changes: &[[f32; 4]]) -> bool {
    changes
        .iter()
        .any(|s| crate::gpu_cull::sphere_in(planes, Vec3::new(s[0], s[1], s[2]), s[3]))
}

/// What the terrain's casters in a beam are, as one number: their draws.
/// The terrain stands still, and a chunk built again (terraforming, a
/// region arriving) is another draw.
pub(crate) fn terrain_key(draws: impl Iterator<Item = [u32; 4]>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for d in draws {
        d.hash(&mut h);
    }
    h.finish()
}

/// Which copy of a tile `HeldProjectors::lay` reads and `copy_tile` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The map's kept layer.
    Kept,
    /// The spare layer.
    Spare,
}

/// Must match `Copy` in held_projectors.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CopyU {
    /// First texel read (x, y) and written (z, w).
    texels: [u32; 4],
    /// x: the layer read.
    layer: [u32; 4],
}

/// Layout of a depth copy's group (held_projectors.wgsl,
/// held_cascades.wgsl): its block of `size` bytes, chosen by a dynamic
/// offset, and the depth texture it reads at `binding`.
pub(crate) fn depth_copy_layout(
    device: &wgpu::Device,
    label: &'static str,
    binding: u32,
    dimension: wgpu::TextureViewDimension,
    size: u64,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: dimension,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

/// A depth copy: `vs_full` of `shader` over the target, each fragment
/// writing the depth `fs` gives, with no test.
pub(crate) fn depth_copy_pipeline(
    device: &wgpu::Device,
    label: &'static str,
    shader: &wgpu::ShaderModule,
    group: &wgpu::BindGroupLayout,
    fs: &'static str,
    format: wgpu::TextureFormat,
    compare: wgpu::CompareFunction,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    });
    device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_full"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            targets: &[],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(true),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The layers kept aside, one per map and a spare one.
struct Layers {
    maps: usize,
    /// Each layer alone, to copy a tile into.
    targets: Vec<wgpu::TextureView>,
    stride: u32,
    /// Reads the layers (`lay`).
    from_layers: wgpu::BindGroup,
    /// Reads the shadow atlas (`copy_tile`).
    from_atlas: wgpu::BindGroup,
}

/// The projectors' kept maps: the layers aside and how each map stands.
pub(crate) struct HeldProjectors {
    pub maps: HeldMaps,
    pub restless: Restless,
    layers: Option<Layers>,
    lay: wgpu::RenderPipeline,
    save: wgpu::RenderPipeline,
    layers_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    /// What the frames before this one told and no map has looked at yet.
    pub pending: StillChanges,
    logged_at: Option<Instant>,
    /// The changes told since that line.
    changes: usize,
}

impl HeldProjectors {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("held projectors"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/held_projectors.wgsl").into()),
        });
        let size = std::mem::size_of::<CopyU>() as u64;
        let layers_layout = depth_copy_layout(device, "held projectors: layers", 1, wgpu::TextureViewDimension::D2Array, size);
        let atlas_layout = depth_copy_layout(device, "held projectors: atlas", 2, wgpu::TextureViewDimension::D2, size);
        let pipeline = |label, group: &wgpu::BindGroupLayout, fs| {
            depth_copy_pipeline(device, label, &shader, group, fs, format, wgpu::CompareFunction::Always)
        };
        HeldProjectors {
            maps: HeldMaps::default(),
            restless: Restless::default(),
            lay: pipeline("held projectors: lay", &layers_layout, "fs_from_layer"),
            save: pipeline("held projectors: save", &atlas_layout, "fs_from_atlas"),
            layers: None,
            layers_layout,
            atlas_layout,
            pending: StillChanges::default(),
            logged_at: None,
            changes: 0,
        }
    }

    /// The atlas is no longer the one the layers were made for, and has no
    /// projector's map: nothing is kept until `for_atlas`.
    pub fn shed(&mut self) {
        self.maps.forget();
        self.layers = None;
    }

    /// The layers for an atlas whose cascades are `size` texels across,
    /// with `maps` projector maps; none where nothing is kept, or where the
    /// video memory refuses them (the maps are then drawn whole, as without
    /// keeping). Nothing kept before stands.
    pub fn for_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView, format: wgpu::TextureFormat, size: u32, maps: usize) {
        self.shed();
        let maps = maps.min(MAX_PROJECTOR_SHADOWS);
        let side = size / 2;
        if !enabled() || maps == 0 || side == 0 {
            return;
        }
        let (layers, refused) = crate::gpu_alloc::scoped_error(device, || self.layers(device, atlas, format, size, maps));
        match refused {
            None => self.layers = Some(layers),
            Some(error) => log::warn!("kept projector maps: {maps} layers of {side} px refused ({error}), the maps are drawn whole"),
        }
    }

    fn layers(&self, device: &wgpu::Device, atlas: &wgpu::TextureView, format: wgpu::TextureFormat, size: u32, maps: usize) -> Layers {
        let side = size / 2;
        let origins: Vec<(u32, u32)> = (0..maps).map(|k| crate::projector_shadows::map_origin(size, k)).collect();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("held projector maps"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: maps as u32 + 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let targets = (0..=maps as u32)
            .map(|layer| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("held projector map"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let all = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("held projector maps"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // one block per map and way: kept layer to tile, spare layer to
        // tile, tile to spare layer
        let align = device.limits().min_uniform_buffer_offset_alignment.max(1);
        let stride = (std::mem::size_of::<CopyU>() as u32).div_ceil(align) * align;
        let mut bytes = vec![0u8; stride as usize * maps * 3];
        for (k, &(x, y)) in origins.iter().enumerate() {
            let blocks = [
                CopyU {
                    texels: [0, 0, x, y],
                    layer: [k as u32, 0, 0, 0],
                },
                CopyU {
                    texels: [0, 0, x, y],
                    layer: [maps as u32, 0, 0, 0],
                },
                CopyU {
                    texels: [x, y, 0, 0],
                    layer: [0; 4],
                },
            ];
            for (way, block) in blocks.iter().enumerate() {
                let at = (k * 3 + way) * stride as usize;
                bytes[at..at + std::mem::size_of::<CopyU>()].copy_from_slice(bytemuck::bytes_of(block));
            }
        }
        let uniforms = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("held projectors: copies"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        let group = |label, layout: &wgpu::BindGroupLayout, binding, view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &uniforms,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<CopyU>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                ],
            })
        };
        Layers {
            maps,
            from_layers: group("held projectors: layers", &self.layers_layout, 1, &all),
            from_atlas: group("held projectors: atlas", &self.atlas_layout, 2, atlas),
            targets,
            stride,
        }
    }

    /// Whether there are layers to keep map `slot` in.
    pub fn keeps(&self, slot: usize) -> bool {
        self.layers.as_ref().is_some_and(|l| slot < l.maps)
    }

    /// Lays a copy of map `slot` over its tile, in a pass on the atlas whose
    /// viewport and scissor are the tile's.
    pub fn lay(&self, pass: &mut wgpu::RenderPass, slot: usize, from: Source) {
        let Some(l) = self.layers.as_ref().filter(|l| slot < l.maps) else {
            return;
        };
        let way = match from {
            Source::Kept => 0,
            Source::Spare => 1,
        };
        pass.set_pipeline(&self.lay);
        pass.set_bind_group(0, &l.from_layers, &[(slot * 3 + way) as u32 * l.stride]);
        pass.draw(0..3, 0..1);
    }

    /// Copies the tile of map `slot`, as the atlas now holds it, to its
    /// kept layer or to the spare one.
    pub fn copy_tile(&self, encoder: &mut wgpu::CommandEncoder, slot: usize, to: Source) {
        let Some(l) = self.layers.as_ref().filter(|l| slot < l.maps) else {
            return;
        };
        let layer = match to {
            Source::Kept => slot,
            Source::Spare => l.maps,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("held projectors: copy"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &l.targets[layer],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.save);
        pass.set_bind_group(0, &l.from_atlas, &[(slot * 3 + 2) as u32 * l.stride]);
        pass.draw(0..3, 0..1);
    }

    /// `AURORA_KEPT_LAMPS=check`: once a second, how many frames of maps
    /// were drawn whole, were kept, how many kept layers were drawn, and
    /// how many still casters were told changed (`changes` of this frame).
    pub fn log(&mut self, now: Instant, changes: usize) {
        if !logged() {
            self.maps.counts = [0; 3];
            return;
        }
        self.changes += changes;
        let since = *self.logged_at.get_or_insert(now);
        if now.duration_since(since) >= Duration::from_secs(1) {
            let [whole, held, captures] = std::mem::take(&mut self.maps.counts);
            let changes = std::mem::take(&mut self.changes);
            log::info!(
                "kept lamps: whole={whole} held={held} captures={captures} changes={changes} lost={}",
                self.maps.lost
            );
            self.logged_at = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beam(slot: usize) -> Beam {
        Beam {
            slot,
            vp: Mat4::from_translation(Vec3::new(slot as f32, 0.0, 0.0)),
            side: 1024,
            reached: true,
            touched: false,
            terrain: 7,
        }
    }

    /// One frame of the maps of `beams`, `at` after `t0`.
    fn frame(maps: &mut HeldMaps, t0: Instant, at: Duration, beams: &[Beam]) -> Vec<Step> {
        maps.begin(0, 0);
        beams.iter().map(|b| maps.plan(b, true, t0 + at)).collect()
    }

    const MS: Duration = Duration::from_millis(1);

    /// The map of a projector at `at` shining straight down, its beam 90
    /// degrees wide, reaching 10 m.
    fn lamp(at: Vec3) -> Mat4 {
        let fov = std::f32::consts::FRAC_PI_2;
        crate::Projector::new(at, glam::Quat::IDENTITY, Vec3::splat(0.1), 10.0, Vec3::new(fov, 30.0, 0.0), 0).shadow_matrix
    }

    #[test]
    fn a_caster_that_keeps_changing_draws_the_maps_again_when_it_starts_and_when_it_stops() {
        let (mut restless, t0) = (Restless::default(), Instant::now());
        let (sign, door) = ([1.0, 2.0, 3.0, 0.5], [9.0, 2.0, 3.0, 1.0]);
        let told = |changed: &[[f32; 4]], moved: &[[f32; 4]]| StillChanges {
            lost: 0,
            bounds: changed.iter().chain(moved).copied().collect(),
            changed: changed.to_vec(),
        };
        // a sign whose texture a script slides ten times a second: its
        // first change is one like any other, its second sets it apart
        restless.take(&told(&[sign], &[]), t0);
        assert_eq!(restless.touching(), [sign]);
        assert_eq!(restless.spheres().len(), 0);
        restless.take(&told(&[sign], &[]), t0 + MS * 100);
        assert_eq!(restless.touching(), [sign]);
        for step in 2..30 {
            restless.take(&told(&[sign], &[]), t0 + MS * 100 * step);
            assert!(restless.touching().is_empty(), "step {step}");
            assert_eq!(restless.spheres().collect::<Vec<_>>(), [sign]);
            // (a frame between two steps tells nothing)
            restless.take(&StillChanges::default(), t0 + MS * (100 * step + 50));
            assert!(restless.touching().is_empty());
        }
        // a door that moves is told each time, and the sign stays apart
        restless.take(&told(&[sign], &[door]), t0 + MS * 3000);
        assert_eq!(restless.touching(), [door]);
        // the script stops: the maps take the sign back once it has settled
        let last = t0 + MS * 3000;
        restless.take(&StillChanges::default(), last + SETTLE - MS);
        assert!(restless.touching().is_empty() && restless.spheres().len() == 1);
        restless.take(&StillChanges::default(), last + SETTLE);
        assert_eq!(restless.touching(), [sign]);
        assert_eq!(restless.spheres().len(), 0);
        restless.take(&StillChanges::default(), last + SETTLE + MS);
        assert!(restless.touching().is_empty());
    }

    #[test]
    fn a_caster_that_changes_once_draws_its_maps_again_once() {
        let (mut restless, t0) = (Restless::default(), Instant::now());
        let tree = [4.0, 5.0, 6.0, 2.0];
        let changed = StillChanges {
            lost: 0,
            bounds: vec![tree],
            changed: vec![tree],
        };
        // a level of detail: told once, never apart, and nothing told when
        // it has settled (its maps have held it again since its change)
        restless.take(&changed, t0);
        assert_eq!(restless.touching(), [tree]);
        for ms in [16, 250, 499, 500, 516, 2000] {
            restless.take(&StillChanges::default(), t0 + MS * ms);
            assert!(restless.touching().is_empty() && restless.spheres().len() == 0, "{ms} ms");
        }
        // changes further apart than it takes to settle: each one told
        for step in 1..5 {
            restless.take(&changed, t0 + MS * 2000 + SETTLE * step);
            assert_eq!(restless.touching(), [tree], "step {step}");
            assert_eq!(restless.spheres().len(), 0);
        }
    }

    #[test]
    fn the_casters_beyond_what_the_culling_is_told_draw_their_maps_again_as_before() {
        let (mut restless, t0) = (Restless::default(), Instant::now());
        let many: Vec<[f32; 4]> = (0..crate::gpu_cull::RESTLESS + 1).map(|i| [i as f32, 0.0, 0.0, 1.0]).collect();
        let changes = StillChanges {
            lost: 0,
            bounds: many.clone(),
            changed: many.clone(),
        };
        restless.take(&changes, t0);
        assert_eq!(restless.touching().len(), many.len());
        restless.take(&changes, t0 + MS * 100);
        assert_eq!(restless.touching().len(), many.len());
        assert_eq!(restless.spheres().len(), crate::gpu_cull::RESTLESS);
        restless.take(&changes, t0 + MS * 200);
        assert_eq!(restless.touching(), [many[crate::gpu_cull::RESTLESS]]);
        assert_eq!(restless.spheres().len(), crate::gpu_cull::RESTLESS);
        restless.forget();
        assert_eq!(restless.spheres().len(), 0);
    }

    #[test]
    fn a_map_is_kept_with_a_caster_that_keeps_changing_in_its_beam() {
        let (mut maps, mut restless, t0) = (HeldMaps::default(), Restless::default(), Instant::now());
        let sign = [1.0, 2.0, 3.0, 0.5];
        let mut steps = Vec::new();
        // 16 ms frames; the sign changes every 96 ms, for three seconds
        for i in 0..188u32 {
            let now = t0 + MS * 16 * i;
            let changes = if i % 6 == 0 {
                StillChanges {
                    lost: 0,
                    bounds: vec![sign],
                    changed: vec![sign],
                }
            } else {
                StillChanges::default()
            };
            restless.take(&changes, now);
            let b = Beam {
                touched: !restless.touching().is_empty(),
                ..beam(0)
            };
            steps.push(frame(&mut maps, t0, MS * 16 * i, &[b])[0]);
        }
        // whole until it has settled after its second change, then kept
        let captured = steps.iter().position(|s| *s == Step::Capture).expect("captured");
        assert!(
            MS * 16 * captured as u32 <= MS * 96 + SETTLE + MS * 64,
            "captured at frame {captured}"
        );
        assert!(steps[captured + 1..].iter().all(|s| matches!(s, Step::Held { .. })));
        assert_eq!(restless.spheres().collect::<Vec<_>>(), [sign]);
    }

    #[test]
    fn a_still_beam_is_saved_then_captured_then_held() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = [beam(0)];
        assert_eq!(frame(&mut maps, t0, Duration::ZERO, &b), [Step::Whole { save: false }]);
        assert_eq!(frame(&mut maps, t0, MS * 16, &b), [Step::Whole { save: false }]);
        // not before it has stood for SETTLE
        assert_eq!(frame(&mut maps, t0, SETTLE - MS, &b), [Step::Whole { save: false }]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 16, &b), [Step::Whole { save: true }]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 32, &b), [Step::Capture]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 48, &b), [Step::Held { save: false }]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 64, &b), [Step::Held { save: false }]);
    }

    #[test]
    fn a_change_in_the_beam_draws_it_whole_at_once_and_it_settles_again() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = beam(0);
        frame(&mut maps, t0, Duration::ZERO, &[b]);
        frame(&mut maps, t0, SETTLE + MS, &[b]);
        frame(&mut maps, t0, SETTLE + MS * 2, &[b]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 3, &[b]), [Step::Held { save: false }]);
        let changed = Beam { touched: true, ..b };
        let at = SETTLE + MS * 4;
        assert_eq!(frame(&mut maps, t0, at, &[changed]), [Step::Whole { save: false }]);
        assert_eq!(frame(&mut maps, t0, at + MS * 16, &[b]), [Step::Whole { save: false }]);
        assert_eq!(frame(&mut maps, t0, at + SETTLE, &[b]), [Step::Whole { save: true }]);
        assert_eq!(frame(&mut maps, t0, at + SETTLE + MS, &[b]), [Step::Capture]);
    }

    #[test]
    fn a_light_that_moves_its_terrain_or_its_tile_is_never_kept() {
        for change in [
            |b: &mut Beam, i: u32| b.vp = Mat4::from_translation(Vec3::splat(i as f32)),
            |b: &mut Beam, i: u32| b.terrain = u64::from(i),
            |b: &mut Beam, i: u32| b.side = 512 + i,
        ] {
            let (mut maps, t0) = (HeldMaps::default(), Instant::now());
            for i in 0..200 {
                let mut b = beam(0);
                change(&mut b, i);
                assert_eq!(frame(&mut maps, t0, MS * 16 * i, &[b]), [Step::Whole { save: false }]);
            }
        }
    }

    #[test]
    fn a_beam_the_camera_does_not_reach_whole_is_not_kept() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let far = Beam { reached: false, ..beam(0) };
        for i in 0..100 {
            assert_eq!(frame(&mut maps, t0, MS * 16 * i, &[far]), [Step::Whole { save: false }]);
        }
    }

    #[test]
    fn a_change_between_the_save_and_the_capture_gives_the_capture_up() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = beam(0);
        frame(&mut maps, t0, Duration::ZERO, &[b]);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS, &[b]), [Step::Whole { save: true }]);
        let changed = Beam { touched: true, ..b };
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 2, &[changed]), [Step::Whole { save: false }]);
        // and the spare layer is no longer its tile
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 3, &[b]), [Step::Whole { save: false }]);
    }

    #[test]
    fn the_spare_layer_takes_one_map_a_frame_and_all_are_kept_in_turn() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let beams: Vec<Beam> = (0..4).map(beam).collect();
        frame(&mut maps, t0, Duration::ZERO, &beams);
        let first = frame(&mut maps, t0, SETTLE + MS, &beams);
        assert_eq!(first.iter().filter(|s| s.saves()).count(), 1);
        let mut held = 0;
        for i in 2..12 {
            let steps = frame(&mut maps, t0, SETTLE + MS * i, &beams);
            assert!(steps.iter().filter(|s| s.saves()).count() <= 1);
            assert!(steps.iter().filter(|s| **s == Step::Capture).count() <= 1);
            held = steps.iter().filter(|s| s.moving_only()).count();
        }
        assert_eq!(held, 4);
    }

    #[test]
    fn a_kept_layer_is_drawn_again_after_refresh_without_a_whole_frame() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = [beam(0)];
        frame(&mut maps, t0, Duration::ZERO, &b);
        frame(&mut maps, t0, SETTLE + MS, &b);
        let kept = SETTLE + MS * 2;
        assert_eq!(frame(&mut maps, t0, kept, &b), [Step::Capture]);
        assert_eq!(frame(&mut maps, t0, kept + REFRESH - MS, &b), [Step::Held { save: false }]);
        assert_eq!(frame(&mut maps, t0, kept + REFRESH, &b), [Step::Held { save: true }]);
        assert_eq!(frame(&mut maps, t0, kept + REFRESH + MS, &b), [Step::Capture]);
        assert_eq!(frame(&mut maps, t0, kept + REFRESH + MS * 2, &b), [Step::Held { save: false }]);
    }

    #[test]
    fn lost_changes_another_key_or_no_keeping_forget_everything() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = beam(0);
        let hold = |maps: &mut HeldMaps| {
            frame(maps, t0, Duration::ZERO, &[b]);
            frame(maps, t0, SETTLE + MS, &[b]);
            frame(maps, t0, SETTLE + MS * 2, &[b]);
            assert_eq!(frame(maps, t0, SETTLE + MS * 3, &[b]), [Step::Held { save: false }]);
        };
        hold(&mut maps);
        maps.begin(1, 0);
        assert_eq!(maps.plan(&b, true, t0 + SETTLE + MS * 4), Step::Whole { save: false });
        let mut maps = HeldMaps::default();
        hold(&mut maps);
        maps.begin(0, 9);
        assert_eq!(maps.plan(&b, true, t0 + SETTLE + MS * 4), Step::Whole { save: false });
        let mut maps = HeldMaps::default();
        hold(&mut maps);
        maps.begin(0, 0);
        assert_eq!(maps.plan(&b, false, t0 + SETTLE + MS * 4), Step::Whole { save: false });
        maps.begin(0, 0);
        assert_eq!(maps.plan(&b, true, t0 + SETTLE + MS * 5), Step::Whole { save: false });
    }

    #[test]
    fn an_idle_slot_forgets_its_map() {
        let (mut maps, t0) = (HeldMaps::default(), Instant::now());
        let b = beam(0);
        frame(&mut maps, t0, Duration::ZERO, &[b]);
        frame(&mut maps, t0, SETTLE + MS, &[b]);
        maps.begin(0, 0);
        maps.idle(0);
        assert_eq!(frame(&mut maps, t0, SETTLE + MS * 3, &[b]), [Step::Whole { save: false }]);
    }

    #[test]
    fn the_reach_takes_the_whole_beam() {
        let vp = lamp(Vec3::new(50.0, 0.0, 5.0));
        let (centre, radius) = beam_sphere(vp);
        assert!(centre.distance(Vec3::new(50.0, 0.0, 0.0)) < 6.0, "{centre}");
        assert!((12.0..18.0).contains(&radius), "{radius}");
        let sphere = (centre, radius);
        assert!(within_reach(sphere, Vec3::new(40.0, 0.0, 2.0), 96.0, 128.0, 8.0));
        // past the shadows' reach, then inside the fade of the draw distance
        assert!(!within_reach(sphere, Vec3::new(-40.0, 0.0, 2.0), 96.0, 256.0, 8.0));
        assert!(!within_reach(sphere, Vec3::new(40.0, 0.0, 2.0), 96.0, 30.0, 8.0));
        assert!(!within_reach((Vec3::NAN, 1.0), Vec3::ZERO, 96.0, 128.0, 0.0));
    }

    #[test]
    fn a_change_touches_the_beams_it_reaches_into_only() {
        let vp = lamp(Vec3::new(0.0, 0.0, 5.0));
        let planes = crate::gpu_cull::view_planes(vp).map(|p| p.to_array());
        assert!(touched(&planes, &[[0.0, 0.0, 1.0, 0.5]]));
        assert!(touched(&planes, &[[90.0, 0.0, 0.0, 0.5], [0.5, 0.0, 2.0, 0.1]]));
        assert!(!touched(&planes, &[[90.0, 0.0, 0.0, 0.5]]));
        assert!(!touched(&planes, &[]));
    }

    #[test]
    fn too_many_changes_count_as_lost() {
        let mut all = StillChanges::default();
        all.join(StillChanges {
            lost: 0,
            bounds: vec![[0.0; 4]; MOST_CHANGES],
            changed: vec![[0.0; 4]; 3],
        });
        assert_eq!((all.lost, all.bounds.len(), all.changed.len()), (0, MOST_CHANGES, 3));
        all.join(StillChanges {
            lost: 0,
            bounds: vec![[0.0; 4]; 1],
            changed: Vec::new(),
        });
        assert_eq!((all.lost, all.bounds.len(), all.changed.len()), (1, 0, 0));
    }

    #[test]
    fn shader_and_uniform_agree() {
        let src = include_str!("shaders/held_projectors.wgsl");
        let module = naga::front::wgsl::parse_str(src).expect("held_projectors.wgsl parses");
        let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        validator.validate(&module).expect("held_projectors.wgsl is valid");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Copy"))
            .expect("Copy is declared");
        assert_eq!(ty.inner.size(module.to_ctx()) as usize, std::mem::size_of::<CopyU>());
    }
}

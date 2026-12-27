//! Casters the light does not reach left out of the sun's cascades.
//!
//! In a room, under a roof or behind a wall, what a cascade draws is behind
//! what the light meets first, and the map keeps the nearest depth alone:
//! a crowd indoors was skinned and drawn up to three times a frame for
//! nothing. As the main view's occlusion (occlusion.rs), seen from the
//! light, in two phases (shadow_occlusion.wgsl): the opaque casters the
//! light saw last frame are drawn first, a pyramid of the farthest depths
//! is made of each tile, and every caster's sphere is tested against it;
//! what passes and was not drawn first is drawn with the rest. What is left
//! out is behind a caster drawn this frame in each texel it could cover, so
//! the maps, and the image, are the same to the bit, also on the frame of a
//! jump of the camera or of a door that opens. A caster whose sphere may not
//! hold all it draws (`object_flags::BOUNDED`) is always drawn.
//!
//! Every reader of the maps (the shading, the soft shadows, the volumetric
//! light, the reflections, the probes' indirect light) thus reads what it did.
//!
//! GPU culling only: the lists are filled from its bins. The CPU's few
//! draws, the terrain and the projectors' maps are drawn as before. Where
//! next to nothing is hidden the test rests (`Worth`), and the bins are
//! drawn whole: the same maps again.

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::compute_modules::ComputeModules;
use crate::gpu_alloc::Backoff;
use crate::gpu_cull::{CullCounts, frame_flags};
use crate::pipeline_cache::CachedPipelines;
use crate::shadow_cull::Merge;
use crate::types::DrawIndexedIndirect;

const CASCADES: usize = 3;
/// The lists of draws: three kinds ([`List`]), one per cascade.
const LISTS: usize = 3 * CASCADES;
/// Texels of a tile per texel of the pyramid's first level
/// (shadow_occlusion.wgsl `BLOCK`).
const BLOCK: u32 = 8;
/// Slots a workgroup of the shader goes through.
const GROUP: u32 = 64;
/// How much nearer the light than a caster its occluder must be, in metres:
/// more than the roundings of the matrices, the poses and the depths.
const MARGIN: f32 = 0.1;

/// `AURORA_SHADOW_OCCLUSION`: `0` draws every caster as before, `alt`
/// changes every `AURORA_ALT_SECONDS`, for a comparison, `alt,1` too, the
/// test never resting (`Worth`), `check` draws every caster over the finished
/// cascades each frame and logs how many texels that changes.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    On,
    Off,
    Alternate { rests: bool },
    Check,
}

fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_SHADOW_OCCLUSION").as_deref().map(str::trim) {
        Ok("0" | "off") => Mode::Off,
        Ok("alt") => Mode::Alternate { rests: true },
        Ok("alt,1") => Mode::Alternate { rests: false },
        Ok("check") => Mode::Check,
        _ => Mode::On,
    })
}

/// Whether the test is worth its cost, which is the same whatever it finds:
/// in the open, or where little is drawn, it would only add to the frame.
#[derive(Default)]
struct Worth {
    /// The last counts read (`CullCounts::seq`).
    seq: u64,
    /// Frames in a row that left out too little.
    poor: u32,
    /// Frames before the next try.
    rest: u32,
}

impl Worth {
    /// What a frame must leave out, in triangles, for the test to go on:
    /// what it costs itself. On an RTX 3090 the test takes 0.2 ms, a million
    /// triangles 0.07 ms and a thousand draws 0.05 ms, all three longer on a
    /// smaller card.
    const ENOUGH: u32 = 3_000_000;
    /// Triangles that take as long as a draw does by itself.
    const DRAW: u32 = 700;
    /// Frames in a row that leave out less before it rests: the first ones
    /// of a try do not know yet what the light sees.
    const POOR: u32 = 4;
    /// How many frames it then rests.
    const REST: u32 = 90;

    /// What a frame of these counts left out of its three cascades, in
    /// triangles.
    fn left(counts: &CullCounts) -> u32 {
        let sum = |n: [u32; CASCADES]| n.iter().fold(0u32, |a, &b| a.saturating_add(b));
        sum(counts.shadow_left)
            .saturating_mul(Self::DRAW)
            .saturating_add(sum(counts.shadow_left_triangles))
    }

    /// Whether the next frame tests, from the last counts read back: their
    /// number `seq`, and what their frame left out if it tested (`left`).
    fn next(&mut self, seq: u64, left: Option<u32>) -> bool {
        if self.rest > 0 {
            self.rest -= 1;
            return false;
        }
        if let Some(left) = left.filter(|_| seq != self.seq) {
            self.poor = if left < Self::ENOUGH { self.poor + 1 } else { 0 };
            if self.poor == Self::POOR {
                (self.poor, self.rest) = (0, Self::REST);
            }
        }
        self.seq = seq;
        self.rest == 0
    }
}

/// What the lists are filled from: the frame's culling.
#[derive(Clone, Copy)]
pub(crate) struct Casters<'a> {
    /// The scene's faces and objects (`CullFace`, `CullObject`).
    pub faces: &'a wgpu::Buffer,
    pub table: &'a wgpu::Buffer,
    /// The culling's bins, `cap` slots each, and their counts.
    pub bins: &'a wgpu::Buffer,
    pub counts: &'a wgpu::Buffer,
    pub cap: u32,
    /// Faces the culling went through: no bin holds more.
    pub slots: u32,
    /// World spheres of the objects this frame, and how many.
    pub spheres: &'a wgpu::Buffer,
    pub objects: u32,
}

/// The lists of draws, in the order of the shader's `LIST_*`.
#[derive(Clone, Copy)]
pub(crate) enum List {
    /// Opaque casters the light saw last frame.
    First,
    /// Opaque casters it sees now, not drawn first.
    Next,
    /// Alpha-tested casters it may see.
    Alpha,
}

/// Must match `Params` in shadow_occlusion.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParamsU {
    cascades: [[[f32; 4]; 4]; CASCADES],
    to_fine: [[f32; 4]; CASCADES],
    depth: [[f32; 4]; CASCADES],
    sizes: [u32; 4],
}

impl ParamsU {
    fn new(cascades: &[Mat4; CASCADES], merges: Option<&[Merge; CASCADES - 1]>, sizes: [u32; 4]) -> Self {
        let mut u = ParamsU::zeroed();
        u.cascades = cascades.map(|m| m.to_cols_array_2d());
        u.sizes = sizes;
        for (k, m) in cascades.iter().enumerate() {
            // (orthographic: a metre is the same depth everywhere)
            let metre = m.row(2).truncate().length();
            u.depth[k] = [1.0, 0.0, MARGIN * metre, metre];
            if let Some(merge) = k.checked_sub(1).and_then(|i| merges.map(|all| &all[i])) {
                u.to_fine[k] = merge.to_fine;
                // (what `fs_extract` lays may be `depth[3]` behind the
                // farthest texel it read: it goes on with their slope)
                u.depth[k][0] = merge.depth[0];
                u.depth[k][1] = merge.depth[1] + merge.depth[3];
            }
        }
        u
    }
}

/// The draws' buffers, for as many slots as the culling's bins.
struct Lists {
    cap: u32,
    args: wgpu::Buffer,
    lit: wgpu::Buffer,
}

/// The pyramids of a tile size, and what fills them.
struct Pyramids {
    size: u32,
    all: wgpu::TextureView,
    /// Per cascade, its levels' groups: the first reads the atlas.
    groups: [Vec<(wgpu::BindGroup, [u32; 2])>; CASCADES],
}

pub(crate) struct ShadowOcclusion {
    first: wgpu::ComputePipeline,
    test: wgpu::ComputePipeline,
    hiz_first: wgpu::ComputePipeline,
    hiz_down: wgpu::ComputePipeline,
    lists_layout: wgpu::BindGroupLayout,
    first_layout: wgpu::BindGroupLayout,
    down_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    params_group: wgpu::BindGroup,
    tiles: [wgpu::Buffer; CASCADES],
    nearest: wgpu::Sampler,
    counts: wgpu::Buffer,
    lists: Option<Lists>,
    pyramids: Option<Pyramids>,
    /// When their memory was refused.
    backoff: Backoff,
    worth: Worth,
    /// The culling's slots of the frame, 0 when the frame draws without.
    cap: u32,
    check: Option<Check>,
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

const UNIFORM: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};

const fn storage(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

const fn texture(sample_type: wgpu::TextureSampleType, view_dimension: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension,
        multisampled: false,
    }
}

const PYRAMID: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };
const LEVEL: wgpu::BindingType = wgpu::BindingType::StorageTexture {
    access: wgpu::StorageTextureAccess::WriteOnly,
    format: wgpu::TextureFormat::R32Float,
    view_dimension: wgpu::TextureViewDimension::D2,
};

impl ShadowOcclusion {
    /// None where the lists are the CPU's, or with
    /// `AURORA_SHADOW_OCCLUSION=0`.
    pub(crate) fn supported(device: &wgpu::Device) -> Option<Self> {
        (crate::gpu_cull::GpuCull::supported(device) && mode() != Mode::Off).then(|| Self::new(device))
    }

    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow occlusion"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/shadow_occlusion.wgsl").into()),
        });
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let params_layout = layout("shadow occlusion", &[entry(0, UNIFORM)]);
        let lists_layout = layout(
            "shadow occlusion lists",
            &[
                entry(0, storage(true)),
                entry(1, storage(true)),
                entry(2, storage(false)),
                entry(3, storage(true)),
                entry(4, storage(false)),
                entry(5, storage(false)),
                entry(6, storage(false)),
                entry(7, texture(PYRAMID, wgpu::TextureViewDimension::D2Array)),
                entry(8, storage(true)),
            ],
        );
        let first_layout = layout(
            "shadow pyramid first",
            &[
                entry(0, UNIFORM),
                entry(1, UNIFORM),
                entry(2, texture(wgpu::TextureSampleType::Depth, wgpu::TextureViewDimension::D2)),
                entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering)),
                entry(4, texture(PYRAMID, wgpu::TextureViewDimension::D2)),
                entry(5, LEVEL),
            ],
        );
        let down_layout = layout(
            "shadow pyramid down",
            &[entry(4, texture(PYRAMID, wgpu::TextureViewDimension::D2)), entry(5, LEVEL)],
        );
        let pipeline = |name: &'static str, layouts: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let lists = [Some(&params_layout), Some(&lists_layout)];
        let first = pipeline("cs_first", &lists);
        let test = pipeline("cs_test", &lists);
        let hiz_first = pipeline("cs_hiz_first", &[Some(&first_layout)]);
        let hiz_down = pipeline("cs_hiz_down", &[Some(&down_layout)]);
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let params = buffer("shadow occlusion", std::mem::size_of::<ParamsU>() as u64, uniform);
        let params_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow occlusion"),
            layout: &params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            }],
        });
        ShadowOcclusion {
            first,
            test,
            hiz_first,
            hiz_down,
            lists_layout,
            first_layout,
            down_layout,
            params,
            params_group,
            tiles: std::array::from_fn(|_| buffer("shadow occlusion tile", 16, uniform)),
            nearest: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shadow occlusion"),
                ..Default::default()
            }),
            counts: buffer(
                "shadow occlusion counts",
                LISTS as u64 * 4,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            ),
            lists: None,
            pyramids: None,
            backoff: Backoff::default(),
            worth: Worth::default(),
            cap: 0,
            check: (mode() == Mode::Check).then(|| Check::new(device)),
        }
    }

    /// The shadow atlas was created again.
    pub(crate) fn atlas_changed(&mut self) {
        self.pyramids = None;
        if let Some(c) = &mut self.check {
            c.groups = None;
        }
    }

    /// Lets go of what a world takes: the lists and the pyramids.
    pub(crate) fn shed(&mut self) {
        self.atlas_changed();
        self.lists = None;
        self.cap = 0;
    }

    /// Whether this frame leaves out the casters the light does not reach.
    /// `last`: the last counts of the culling read back.
    pub(crate) fn wanted(&mut self, last: &CullCounts) -> bool {
        match mode() {
            Mode::Check => true,
            Mode::Off => false,
            Mode::Alternate { .. } if crate::rt_shadows::alt_even() => false,
            Mode::Alternate { rests: false } => true,
            Mode::On | Mode::Alternate { .. } => {
                let tested = last.flags & frame_flags::SHADOWS_TESTED != 0;
                self.worth.next(last.seq, tested.then(|| Worth::left(last)))
            }
        }
    }

    /// This frame draws every bin whole.
    pub(crate) fn skip(&mut self) {
        self.cap = 0;
    }

    /// Whether this frame's cascades are drawn from the lists.
    pub(crate) fn on(&self) -> bool {
        self.cap != 0
    }

    /// This frame's parameters and buffers. `size`: side of a cascade's
    /// tile in texels, in an atlas of two tiles a row. Without the memory
    /// for the lists the frame draws every bin whole.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        casters: Casters,
        cascades: &[Mat4; CASCADES],
        merges: Option<&[Merge; CASCADES - 1]>,
        atlas: &wgpu::TextureView,
        size: u32,
    ) {
        self.cap = 0;
        let cap = casters.cap;
        // (a slot no dispatch reaches would not be drawn)
        if casters.slots.div_ceil(GROUP) > device.limits().max_compute_workgroups_per_dimension {
            return;
        }
        if !self.make_room(device, cap, atlas, size) {
            return;
        }
        let params = ParamsU::new(cascades, merges, [size, cap, casters.objects, 0]);
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        for (k, tile) in self.tiles.iter().enumerate() {
            let k = k as u32;
            let at = [(k % 2) * size, (k / 2) * size, k, u32::from(k > 0 && merges.is_some())];
            queue.write_buffer(tile, 0, bytemuck::bytes_of(&at));
        }
        self.cap = cap;
        if let Some(c) = &mut self.check {
            c.prepare(device, atlas, size);
        }
    }

    /// The lists for `cap` slots and the pyramids of tiles of `size` texels,
    /// made again when either changed. False while there is no memory for
    /// them: tried again later and later, not at every frame.
    fn make_room(&mut self, device: &wgpu::Device, cap: u32, atlas: &wgpu::TextureView, size: u32) -> bool {
        let (lists, pyramids) = (
            self.lists.as_ref().is_some_and(|l| l.cap == cap),
            self.pyramids.as_ref().is_some_and(|p| p.size == size),
        );
        if lists && pyramids {
            return true;
        }
        let now = std::time::Instant::now();
        if !self.backoff.ready(now) {
            return false;
        }
        let made = (|| {
            if !lists {
                // (the old ones first: a crowd's take 12 MB)
                self.lists = None;
                self.lists = Some(Self::make_lists(device, cap)?);
            }
            if !pyramids {
                self.pyramids = None;
                self.pyramids = Some(self.make_pyramids(device, atlas, size)?);
            }
            Ok::<_, String>(())
        })();
        match made {
            Ok(()) => self.backoff.succeeded(),
            Err(e) => {
                if !self.backoff.waiting() {
                    log::warn!("shadow occlusion: every caster is drawn until video memory is available ({e})");
                }
                self.backoff.failed(now);
            }
        }
        !self.backoff.waiting()
    }

    fn make_lists(device: &wgpu::Device, cap: u32) -> Result<Lists, String> {
        // (COPY_DST: what `try_buffer` checks a new buffer with)
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let make = |label, size, usage| {
            let desc = wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            };
            crate::gpu_alloc::try_buffer(device, &desc)
        };
        let slot = std::mem::size_of::<DrawIndexedIndirect>() as u64;
        Ok(Lists {
            cap,
            args: make(
                "shadow occlusion lists",
                LISTS as u64 * u64::from(cap) * slot,
                usage | wgpu::BufferUsages::INDIRECT,
            )?,
            lit: make("shadow occlusion lit", u64::from(cap) * 4, usage)?,
        })
    }

    /// None too while the comparison has no memory for what it keeps.
    pub(crate) fn check(&self) -> Option<&Check> {
        self.check.as_ref().filter(|c| c.groups.is_some())
    }

    fn make_pyramids(&self, device: &wgpu::Device, atlas: &wgpu::TextureView, size: u32) -> Result<Pyramids, String> {
        let side = size.div_ceil(BLOCK).max(1);
        let levels = side.ilog2() + 1;
        let desc = wgpu::TextureDescriptor {
            label: Some("shadow pyramids"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let every = wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        };
        // (four bytes a texel, a third more for the levels)
        let bytes = u64::from(side) * u64::from(side) * CASCADES as u64 * 4 * 4 / 3;
        let (texture, all) = crate::gpu_alloc::try_texture(device, &desc, &every, bytes, false)?;
        let view = |layer: u32, level: Option<u32>| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                base_mip_level: level.unwrap_or(0),
                mip_level_count: level.map(|_| 1),
                ..Default::default()
            })
        };
        let groups = std::array::from_fn(|k| {
            let layer = k as u32;
            (0..levels)
                .map(|level| {
                    // the first level of a cascade reads the pyramid of the
                    // cascade before (the first cascade another's, unread)
                    let source = match level.checked_sub(1) {
                        None => view((layer + CASCADES as u32 - 1) % CASCADES as u32, None),
                        above => view(layer, above),
                    };
                    let target = view(layer, Some(level));
                    let mut entries = vec![
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&source),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&target),
                        },
                    ];
                    if level == 0 {
                        entries.extend([
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: self.params.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.tiles[k].as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(atlas),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::Sampler(&self.nearest),
                            },
                        ]);
                    }
                    let layout = if level == 0 { &self.first_layout } else { &self.down_layout };
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("shadow pyramid"),
                        layout,
                        entries: &entries,
                    });
                    let side = (side >> level).max(1).div_ceil(8);
                    (group, [side, side])
                })
                .collect()
        });
        Ok(Pyramids { size, all, groups })
    }

    fn lists_group(&self, device: &wgpu::Device, casters: Casters) -> Option<wgpu::BindGroup> {
        let (lists, pyramids) = (self.lists.as_ref()?, self.pyramids.as_ref()?);
        let buffers = [
            casters.faces,
            casters.bins,
            casters.counts,
            casters.spheres,
            &lists.args,
            &self.counts,
            &lists.lit,
        ];
        let mut entries: Vec<_> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: 7,
            resource: wgpu::BindingResource::TextureView(&pyramids.all),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 8,
            resource: casters.table.as_entire_binding(),
        });
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow occlusion lists"),
            layout: &self.lists_layout,
            entries: &entries,
        }))
    }

    /// The casters drawn first, before the pass that draws them.
    pub(crate) fn encode_first(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, casters: Casters) {
        encoder.clear_buffer(&self.counts, 0, None);
        self.dispatch(device, encoder, casters, &self.first, CASCADES as u32);
    }

    /// The pyramids of what was drawn first, and the lists of what is left.
    pub(crate) fn encode_test(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, casters: Casters) {
        if let Some(pyramids) = &self.pyramids {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("shadow pyramids"),
                timestamp_writes: None,
            });
            // the first level of each cascade reads the pyramid of the one
            // before, whole
            for levels in &pyramids.groups {
                for (level, (group, [x, y])) in levels.iter().enumerate() {
                    pass.set_pipeline(if level == 0 { &self.hiz_first } else { &self.hiz_down });
                    pass.set_bind_group(0, group, &[]);
                    pass.dispatch_workgroups(*x, *y, 1);
                }
            }
        }
        self.dispatch(device, encoder, casters, &self.test, 2 * CASCADES as u32);
    }

    fn dispatch(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        casters: Casters,
        pipeline: &wgpu::ComputePipeline,
        rows: u32,
    ) {
        let Some(group) = self.lists_group(device, casters) else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("shadow occlusion"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.params_group, &[]);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(casters.slots.div_ceil(GROUP), rows, 1);
    }

    /// Draws `list` of cascade `k` with the pipeline and the groups set.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass, list: List, k: usize) {
        if let Some(lists) = &self.lists {
            let at = (list as usize * CASCADES + k) as u64;
            let stride = std::mem::size_of::<DrawIndexedIndirect>() as u64;
            pass.multi_draw_indexed_indirect_count(&lists.args, at * u64::from(lists.cap) * stride, &self.counts, at * 4, lists.cap);
        }
    }
}

/// `AURORA_SHADOW_OCCLUSION=check`: the finished cascades are kept, every
/// caster of their bins is drawn over them, and the texels that this changes
/// are counted: a caster left out that the light reaches.
pub(crate) struct Check {
    keep: wgpu::ComputePipeline,
    compare: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    found: wgpu::Buffer,
    groups: Option<(wgpu::BindGroup, u32)>,
    readback: wgpu::Buffer,
    /// 0 free, 1 copied by a frame, 2 being mapped, 3 mapped, to be read.
    state: std::sync::Arc<std::sync::atomic::AtomicU32>,
    frames: std::cell::Cell<u32>,
    backoff: Backoff,
}

/// Bytes of `Found` in shadow_occlusion_check.wgsl.
const FOUND: u64 = 5 * 4;

impl Check {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow occlusion check"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/shadow_occlusion_check.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow occlusion check"),
            entries: &[
                entry(0, texture(wgpu::TextureSampleType::Depth, wgpu::TextureViewDimension::D2)),
                entry(1, storage(false)),
                entry(2, storage(false)),
            ],
        });
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow occlusion check"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |name: &'static str| {
            device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipelines),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Check {
            keep: pipeline("cs_keep"),
            compare: pipeline("cs_compare"),
            found: buffer(
                "shadow occlusion check",
                FOUND,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            ),
            readback: buffer(
                "shadow occlusion check read",
                crate::readback::readback_size(FOUND),
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            layout,
            groups: None,
            state: Default::default(),
            frames: Default::default(),
            backoff: Backoff::default(),
        }
    }

    fn prepare(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView, size: u32) {
        use std::sync::atomic::Ordering::{Acquire, Release};
        // the counts of a past frame, and the next ones asked for
        match self.state.load(Acquire) {
            1 => {
                self.state.store(2, Release);
                let state = self.state.clone();
                self.readback.map_async(wgpu::MapMode::Read, .., move |r| {
                    state.store(if r.is_ok() { 3 } else { 0 }, Release);
                });
            }
            3 => {
                if let Ok(view) = self.readback.get_mapped_range(..) {
                    let n = crate::readback::u32_array::<5>(&view[..FOUND as usize]);
                    log::info!(
                        "shadow occlusion check: frame {}: {} texels differ ({} nearer, {} farther, by {} at most) of {} covered",
                        self.frames.get(),
                        n[0],
                        n[1],
                        n[2],
                        f32::from_bits(n[3]),
                        n[4],
                    );
                }
                self.readback.unmap();
                self.state.store(0, Release);
            }
            _ => {}
        }
        let now = std::time::Instant::now();
        if self.groups.is_none() && self.backoff.ready(now) {
            let bytes = u64::from(size) * u64::from(size) * CASCADES as u64 * 4;
            let kept = if bytes > device.limits().max_storage_buffer_binding_size {
                Err("larger than a shader may bind".to_owned())
            } else {
                // (COPY_DST: what `try_buffer` checks a new buffer with)
                let desc = wgpu::BufferDescriptor {
                    label: Some("shadow occlusion check kept"),
                    size: bytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                };
                crate::gpu_alloc::try_buffer(device, &desc)
            };
            let kept = match kept {
                Ok(kept) => kept,
                Err(e) => {
                    log::warn!("shadow occlusion check: nothing is compared for now ({e})");
                    self.backoff.failed(now);
                    return;
                }
            };
            self.backoff.succeeded();
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow occlusion check"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(atlas),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: kept.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.found.as_entire_binding(),
                    },
                ],
            });
            self.groups = Some((group, size.div_ceil(8)));
        }
    }

    fn dispatch(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline) {
        if let Some((group, side)) = &self.groups {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("shadow occlusion check"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(*side, *side, CASCADES as u32);
        }
    }

    /// The cascades just drawn lack the casters the light does not reach.
    pub(crate) fn keep(&self, encoder: &mut wgpu::CommandEncoder) {
        self.dispatch(encoder, &self.keep);
    }

    /// Every caster was then drawn over them.
    pub(crate) fn compare(&self, encoder: &mut wgpu::CommandEncoder) {
        self.frames.set(self.frames.get().wrapping_add(1));
        // (counts what differs in every frame between two readings)
        self.dispatch(encoder, &self.compare);
        if self.state.load(std::sync::atomic::Ordering::Acquire) == 0 {
            encoder.copy_buffer_to_buffer(&self.found, 0, &self.readback, 0, FOUND);
            encoder.clear_buffer(&self.found, 0, None);
            self.state.store(1, std::sync::atomic::Ordering::Release);
        }
    }
}

#[cfg(test)]
#[path = "shadow_occlusion_tests.rs"]
mod tests;

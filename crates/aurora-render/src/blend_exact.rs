//! Exact blend order (`RiggedBlendDepth::Exact`): what the pass of the
//! blended faces and the pass over the screen share, the front and the haze
//! of each pixel.
//!
//! Sorting faces back to front is right only while no two of them cross,
//! no face folds over itself and every face is one layer; mesh hair, worn
//! layers, crossing panes and the triangles of one face break all three.
//! Here the blended faces are drawn once (`fs_blend_once`, object.wgsl):
//! each fragment the opaque scene leaves visible is lit and files where it
//! lies, its alpha and its light in the front of its pixel. A pass over the
//! screen (`fs_blend_over`) then sorts the front of each
//! pixel, gives each fragment the share of light the fragments in front of
//! it let through, and lays the sum over what was drawn. The result is the
//! one a sort of the fragments of each pixel would give. The glow of a
//! fragment is kept and dimmed with it (`fs_blend_glow`).
//!
//! The front of a pixel is every strong fragment that comes to it, each in
//! the slot of its rank of arrival: no fragment reads another, and none is
//! moved. A pixel has `SLOTS` of its own, and takes pages of as many from a
//! pool the view shares, as many as it has fragments. The pass over the
//! screen composes the nearest of them (`SLOTS` x (1 + `PAGES`) at most)
//! each in its place, and the others, in a pixel that has more, as one
//! layer behind those: which are kept is read from all of them, one pixel
//! at a time, and does not change from a view to the next. A fragment too
//! faint to take a slot, or for which the pool has no page left, is of the
//! haze of its pixel: it writes no word of the fronts, the blending of the
//! pass sums it into two targets (`Lists::haze`, `Lists::range`), and the
//! pass over the screen composes the haze as one layer in which its
//! fragments are mixed (see the shader). The faces are drawn nearest first,
//! so that most fragments come behind those that hide them.
//!
//! How faint a fragment is of the haze is the precision the user chose
//! (`BlendPrecision`, `Info::faint`): 3 % of alpha at the finest, where the
//! picture is the one of the sort, up to 25 %, which files a third fewer
//! fragments in a busy region. The pool starts at one page for four pixels
//! and follows what the views take of it (`pool_wanted`): doubled as soon
//! as three quarters are taken, halved after some ten seconds under a
//! quarter. Light that is not a number is kept out of the fronts and of the
//! sums (`blend_finite` of the shader): one such fragment would otherwise
//! blacken its pixel, or spread through the bloom.
//!
//! A pixel also has its cut, the place under which its fragments let
//! nothing through: between runs of faces it goes into the depth of the
//! pass, and what lies under it is left out before its shader. The low
//! byte caches the slot count at the last cut. A pixel with no new slots
//! can keep its depth across runs. Its own six slots sort in registers
//! for both the cut and composition, with the same tie order as the
//! general sort of a pixel with pages.
//!
//! Before each view, Lists::clear empties the pixel heads, the keys
//! previously used in each pixel and all reserved pages. A cut that
//! sees a new count before the matching key must see zero there.
//!
//! The pass needs the depth test before its shader, which is a device
//! feature (`EARLY_TEST`): only what shows may be filed. Without it the
//! faces are drawn sorted, as without the exact order.

use std::time::{Duration, Instant};

/// The depth test before the fragment shader, where the device has it.
pub(crate) const EARLY_TEST: wgpu::Features = wgpu::Features::SHADER_EARLY_DEPTH_TEST;

/// Blending from two sources, where the device has it: the pass over the
/// screen is then one draw (`fs_blend_both`), light and glow together.
pub(crate) const TWO_SOURCES: wgpu::Features = wgpu::Features::DUAL_SOURCE_BLENDING;

/// `fs_blend_over` and `fs_blend_glow` of object.wgsl in one draw: the
/// light and the glow of the blended fragments of a pixel, over what is
/// drawn so far scaled by what they let through together (the second
/// source). Not in object.wgsl: a shader says first that it blends from two
/// sources, which only the devices that can may read.
pub(crate) const BOTH_SOURCE: &str = "
struct BlendBoth {
    @location(0) @blend_src(0) light: vec4<f32>,
    @location(0) @blend_src(1) through: vec4<f32>,
};

@fragment
fn fs_blend_both(@builtin(position) clip: vec4<f32>) -> BlendBoth {
    let composed = blend_compose(clip, true);
    if (composed.through >= 1.0 && composed.glow <= 0.0 && all(composed.light <= vec3<f32>(0.0))) {
        discard;
    }
    return BlendBoth(vec4<f32>(composed.light, composed.glow), vec4<f32>(composed.through));
}
";

/// The scene shader as the device takes it: with the one draw over the
/// screen where the device blends from two sources. (Its object.wgsl comes
/// from `object_shader_source`, already without the attribute of the early
/// depth test where the device does not know it.)
pub(crate) fn scene_source(source: String, features: wgpu::Features) -> String {
    if features.contains(TWO_SOURCES) {
        // (a directive: before everything else)
        format!("enable dual_source_blending;\n{source}\n{BOTH_SOURCE}")
    } else {
        source
    }
}

/// The functions of object.wgsl that file and compose the fragments of a
/// pixel, without those that read the world's materials: for the previews
/// (preview_blend.rs), whose see-through faces are sorted the same way.
pub(crate) fn order_source() -> String {
    let source = crate::object_wgsl();
    let part = |from: &str, to: &str| {
        let start = source.find(from)?;
        let end = start + source[start..].find(to)?;
        Some(&source[start..end])
    };
    let parts = [
        // the fronts, their slots and pages, the packing of what they hold
        part("struct BlendOrderInfo {", "// Where a fragment lies, in 24 bits"),
        part("// A light in one word:", "// `sample_tex` with the derivatives"),
        // the composition of a pixel
        part(
            "// What a layer that stops `stops` in all",
            "// The pass over the screen: the light",
        ),
    ];
    debug_assert!(parts.iter().all(Option::is_some), "object.wgsl keeps its parts (a test)");
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    format!("const HDR_MAX: f32 = 65504.0;\n{}", parts.join("\n"))
}

/// The blend of the one draw over the screen: its first output over what
/// is drawn, scaled by its second, colour and alpha alike.
pub(crate) fn both_blend() -> wgpu::BlendState {
    let over = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::Src1,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState {
        color: over,
        alpha: wgpu::BlendComponent {
            dst_factor: wgpu::BlendFactor::Src1Alpha,
            ..over
        },
    }
}

/// Slots of a pixel's own, and of a page (`BLEND_SLOTS` of object.wgsl).
/// Most pixels of most views stay under it: six layers of mesh hair, or a
/// window behind a window behind a sheer dress over a body.
pub(crate) const SLOTS: u32 = 6;

/// Pages a pixel may take from the pool (`BLEND_PAGES` of object.wgsl): the
/// blended fragments composed in their exact order are `SLOTS` x (1 +
/// `PAGES`) a pixel at most, those past it are mixed behind them.
pub(crate) const PAGES: u32 = 6;

/// Words of a pixel, in planes of four: its head (its count, its cut, the
/// glows of its slots and its pages), then two for each slot (`blend_slot`
/// of object.wgsl).
const PIXEL_WORDS: u32 = 4 + 2 * SLOTS;

/// The full clear covers the head and the two planes with slot keys.
/// Lights are only read in the later composition pass, after the writes.
const PIXEL_WORDS_EMPTIED: u32 = 12;

/// Words of a page of the pool (`BLEND_PAGE_WORDS` of object.wgsl): three
/// for each slot (its place, its light, its glow: the glow written whole,
/// where adding it to a word of four made the memory add each glow of a
/// stack of glowing layers in turn), the pages before it, and one to make it
/// a whole number of four words. The places and the link come first: eight
/// words, what the cuts read. The count of the pool takes the room of one
/// page before them.
const PAGE_WORDS: u32 = 3 * SLOTS + 2;

/// The most pages a pool has: a pixel names a page in so many bits
/// (`BLEND_LINK_BITS` of object.wgsl).
const POOL_MOST: u64 = (1 << 25) - 1;

/// The first target of the pass of the blended faces (`BlendOnce` of
/// object.wgsl): the light of the haze, and its glow.
pub(crate) const HAZE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Blending into a target of 32-bit floats, where the device has it: the
/// second target of the pass then holds the places of the haze whole.
pub(crate) const WIDE_RANGE: wgpu::Features = wgpu::Features::FLOAT32_BLENDABLE;

/// The second target of the pass (`BlendOnce::range`): the nearest and the
/// farthest place of the haze of a pixel, and what it stops.
/// The wide format can also keep the nearest rigged half coverage in z.
/// This is the original fragment depth, independent of the haze and cut.
pub(crate) fn range_format(features: wgpu::Features) -> wgpu::TextureFormat {
    if features.contains(WIDE_RANGE) {
        wgpu::TextureFormat::Rgba32Float
    } else {
        wgpu::TextureFormat::Rgba16Float
    }
}

/// The low bits a place of the haze goes without in that target
/// (`BlendOrderInfo::shift`): a place is 24 bits, and a 16-bit float holds
/// the whole numbers up to 2048.
pub(crate) fn range_shift(format: wgpu::TextureFormat) -> u32 {
    if format == wgpu::TextureFormat::Rgba32Float { 0 } else { 13 }
}

/// How the pass of the blended faces blends into its first target: the
/// haze is summed.
pub(crate) fn once_blend() -> wgpu::BlendState {
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color: add, alpha: add }
}

/// And into its second: the greatest of the places, the sum of what is
/// stopped.
pub(crate) fn range_blend() -> wgpu::BlendState {
    let component = |operation| wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation,
    };
    wgpu::BlendState {
        color: component(wgpu::BlendOperation::Max),
        alpha: component(wgpu::BlendOperation::Add),
    }
}

/// Pages of the pool of a view of `pixels` at most: two for each pixel, so
/// that every pixel may hold three times its own slots, or one in three all
/// that a pixel may hold.
pub(crate) fn pool_pages(pixels: u64) -> u64 {
    (pixels.max(1) * 2).min(POOL_MOST)
}

/// And at first: one for four pixels (20 bytes a pixel). Most views take
/// none or a few; the pool then follows what the views take
/// (`pool_wanted`).
pub(crate) fn pool_start(pixels: u64) -> u64 {
    pixels.div_ceil(4).clamp(1, POOL_MOST)
}

/// Views in a row that took less than a quarter of their pool before it is
/// halved (some ten seconds).
const POOL_QUIET: u32 = 600;

/// The pool a view should have instead of its `pages`, when the last view
/// took `taken` of them: twice as many once three quarters are taken (the
/// count stops at the pool: a view that found it empty says no more than
/// that), half as many after `quiet` views in a row under a quarter. A
/// halved pool is then under half taken: it does not grow back at once.
pub(crate) fn pool_wanted(pages: u64, taken: u64, quiet: u32, least: u64, most: u64) -> Option<u64> {
    if taken * 4 >= pages * 3 && pages < most {
        Some((pages * 2).min(most))
    } else if quiet >= POOL_QUIET && pages > least {
        Some((pages / 2).max(least))
    } else {
        None
    }
}

/// Bytes of the fronts of a view of `pixels` with a pool of `pages`, when
/// one binding of the device holds them: the planes of the pixels, the
/// count of the pool, the pages.
pub(crate) fn fronts_size(pixels: u64, pages: u64, max_binding: u64) -> Option<u64> {
    let size = pixels.max(1) * u64::from(PIXEL_WORDS) * 4 + (pages + 1) * u64::from(PAGE_WORDS) * 4;
    // (the shader counts its words in 32 bits)
    (size <= max_binding && size / 4 <= u64::from(u32::MAX) && pages <= POOL_MOST).then_some(size)
}

/// Bytes of the lists of a view of `pixels` as they are first made: the
/// fronts, and the pass's targets (haze, range, depth). 0 when the device
/// has no binding that large.
pub(crate) fn first_bytes(pixels: u64, features: wgpu::Features, max_binding: u64) -> u64 {
    let targets = [HAZE_FORMAT, range_format(features), wgpu::TextureFormat::Depth32Float]
        .iter()
        .map(|format| u64::from(format.block_copy_size(None).unwrap_or(4)))
        .sum::<u64>();
    fronts_size(pixels, pool_start(pixels), max_binding).map_or(0, |fronts| fronts + pixels * targets)
}

/// Those of a view of `pixels` with a binding of any size: what a pixel of
/// a smaller view takes, one that can have its lists where this one has none.
pub(crate) fn unbound_bytes(pixels: u64, features: wgpu::Features) -> u64 {
    first_bytes(pixels, features, u64::MAX)
}

/// Whether a view of `pixels` can have its lists with bindings of
/// `max_binding`.
pub(crate) fn fits(pixels: u64, max_binding: u64) -> bool {
    fronts_size(pixels, pool_start(pixels), max_binding).is_some()
}

/// The largest view, in pixels, one binding of the device holds the fronts
/// of (0: none).
pub(crate) fn most_pixels(max_binding: u64) -> u64 {
    // four pixels and the page they start with; the count of the pool, and
    // the page begun for the last ones
    let four = 4 * u64::from(PIXEL_WORDS) * 4 + u64::from(PAGE_WORDS) * 4;
    let bytes = max_binding.min(u64::from(u32::MAX) * 4);
    bytes.saturating_sub(2 * u64::from(PAGE_WORDS) * 4) / four * 4
}

/// The fronts of a window of `size`, `made` or not, were refused for want of
/// memory. A window too large for them (27 million pixels where one binding
/// is 2 GB) was refused nothing: a smaller photo has them.
pub(crate) fn out_of_memory(made: bool, size: (u32, u32), max_binding: u64) -> bool {
    !made && fits(u64::from(size.0) * u64::from(size.1), max_binding)
}

/// Times the cut of the pixels goes into the depth of the pass of the
/// blended faces. Each cut is a draw over the screen: three of them, each
/// run twice the one before, leave out most of what is hidden (2.6 ms of
/// 28 in a busy region) where a fourth gains nothing more.
const CUTS: u32 = 3;

/// Ends of the runs of `n` blended faces, nearest first, between which the
/// cut of the pixels goes into the depth of the pass: each run twice the
/// one before, the nearest faces being those that hide the most.
pub(crate) fn runs(n: u32) -> Vec<u32> {
    let mut ends: Vec<u32> = (1..=CUTS)
        .map(|k| n.checked_shr(CUTS + 1 - k).unwrap_or(0))
        .filter(|end| *end > 0 && *end < n)
        .collect();
    ends.push(n);
    ends.dedup();
    ends
}

/// `BlendOrderInfo` of object.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Info {
    width: u32,
    height: u32,
    /// The word of the count of the pool, after the planes of the pixels.
    pool: u32,
    pages: u32,
    /// The most strong fragments of a pixel composed each in its place.
    most: u32,
    /// `range_shift` of the second target of the pass.
    shift: u32,
    /// `BlendPrecision::faint`.
    faint: u32,
    /// Collect raw rigged half coverage in the third channel of the wide range.
    contact: u32,
    /// `AURORA_BLEND_DIAG` (`Lists::set_diag`).
    diag: u32,
}

const MAPPING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

fn count_buffer() -> wgpu::BufferDescriptor<'static> {
    wgpu::BufferDescriptor {
        label: Some("blend order pool count"),
        size: crate::readback::readback_size(8),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }
}

/// What a view took of its pool, read back a few frames later.
struct Watch {
    readback: Option<wgpu::Buffer>,
    /// Delay only replacements refused by the allocator.
    retry: crate::gpu_alloc::Backoff,
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// The count was copied this frame; its mapping was asked for.
    copied: bool,
    pending: bool,
    /// Pages the last view read took, and the views in a row that took
    /// less than a quarter of the pool.
    taken: u64,
    quiet: u32,
    /// The memory refused a larger pool: this one stays.
    refused: bool,
}

fn buffer_entry(binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BufferBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Bind group layouts of group 3: the pass of the blended faces writes the
/// fronts, the pass over the screen reads them and the two targets of the
/// first. Two layouts, so that the buffer changes usage between the two and
/// the writes of the first are over before the second reads.
pub(crate) fn layouts(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 2] {
    let stage = wgpu::ShaderStages::FRAGMENT;
    let info = buffer_entry(8, stage, wgpu::BufferBindingType::Uniform);
    let haze = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stage,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    [
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blend order fronts (written)"),
            entries: &[info, buffer_entry(9, stage, wgpu::BufferBindingType::Storage { read_only: false })],
        }),
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blend order fronts (read)"),
            entries: &[
                info,
                buffer_entry(10, stage, wgpu::BufferBindingType::Storage { read_only: true }),
                haze(11),
                haze(12),
            ],
        }),
    ]
}

/// Only consecutive window frames of the sorted order count. A suspended
/// window or an alternating view must not evict the other view's lists.
fn idle_elapsed(idle: &mut Option<(Instant, Instant)>, now: Instant, standard: bool, pressure: impl FnOnce() -> bool) -> bool {
    if !standard {
        *idle = None;
        return false;
    }
    let (since, last) = idle.get_or_insert((now, now));
    if now.saturating_duration_since(*last) > Duration::from_secs(2) {
        *since = now;
    }
    *last = now;
    let elapsed = now.saturating_duration_since(*since);
    elapsed >= Duration::from_secs(60) || elapsed >= Duration::from_secs(5) && pressure()
}

/// The fronts and the haze of one view size.
pub(crate) struct Lists {
    idle: Option<(Instant, Instant)>,
    page_clear: Option<PageClear>,
    fronts: wgpu::Buffer,
    info: wgpu::Buffer,
    /// `Info::faint` as the uniform holds it.
    faint: std::sync::atomic::AtomicU32,
    /// `Info::diag` as the uniform holds it.
    diag: std::sync::atomic::AtomicU32,
    /// The view, its pool, and what the views take of it.
    size: (u32, u32),
    pages: u64,
    watch: std::sync::Mutex<Watch>,
    /// Bytes of the heads, emptied before each view, and where the count of
    /// the pool is.
    emptied: u64,
    pool: u64,
    /// The targets of the pass of the blended faces.
    pub haze: wgpu::TextureView,
    pub range: wgpu::TextureView,
    /// The depth of the pass of the blended faces: the scene's, then the
    /// cut of each pixel as it rises (`fs_blend_cut`).
    pub depth_tex: wgpu::Texture,
    pub depth: wgpu::TextureView,
    /// Group 3 of the pass of the blended faces.
    pub write: wgpu::BindGroup,
    /// As write, with the half-coverage mask in the wide range.
    pub contact: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// Group 3 of the pass over the screen.
    pub read: wgpu::BindGroup,
}

/// Each reservation increments the pool count, even if the fragment
/// loses the race for the head and never uses the page. A new buffer is
/// zero, so clearing this prefix before each draw keeps every page clean.
/// The count is read on the GPU, independently of the delayed resize hint.
struct PageClear {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    /// Workgroups of a row, and rows.
    groups: [u32; 2],
}

impl PageClear {
    const SOURCE: &'static str = r#"
struct View {
    width: u32, height: u32, pool: u32, pages: u32,
}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read_write> fronts: array<vec4<u32>>;

@compute @workgroup_size(128)
fn clear(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) size: vec3<u32>) {
    let pixels = view.width * view.height;
    let pixel = id.y * size.x * 128u + id.x;
    if (pixel >= pixels) { return; }
    // The rank is claimed before its key is stored. Leave no opaque
    // key from the previous view for a concurrent depth cut to see.
    let head = fronts[pixel];
    // Most pixels hold nothing. Writing zeros over their empty heads took
    // three quarters of this pass at 3840 x 2160 (RTX 3090).
    if (any(head != vec4u(0))) {
        fronts[pixel] = vec4u(0);
        if (head.x != 0u) {
            fronts[pixels + pixel] = vec4u(0);
        }
        if (head.x > 4u) {
            fronts[2u * pixels + pixel] = vec4u(0);
        }
    }
    // Five vectors per page, at most two pages per pixel. Skip the
    // reserved page so all workgroups can read the same count.
    let pool = view.pool / 4u;
    let end = min(fronts[pool].x, view.pages) * 5u;
    var at = pixel;
    for (var batch = 0u; batch < 10u; batch++) {
        if (at >= end) { break; }
        fronts[pool + 5u + at] = vec4u(0);
        at += pixels;
    }
}
"#;

    /// One workgroup for 128 pixels. A row of them has 65 535 on desktop
    /// GPUs, 8 388 480 pixels: just over 3840 x 2160. A larger view takes
    /// several rows of the same length.
    fn groups(limits: &wgpu::Limits, pixels: u64, pages: u64) -> Option<[u32; 2]> {
        let most = u64::from(limits.max_compute_workgroups_per_dimension).max(1);
        let groups = pixels.div_ceil(128);
        let rows = groups.div_ceil(most);
        (groups > 0
            && rows <= most
            && limits.max_compute_workgroup_size_x >= 128
            && limits.max_compute_invocations_per_workgroup >= 128
            && pages <= pixels * 2)
            .then(|| [groups.div_ceil(rows) as u32, rows as u32])
    }

    fn new(device: &wgpu::Device, info: &wgpu::Buffer, fronts: &wgpu::Buffer, pixels: u64, pages: u64, old: Option<&Self>) -> Option<Self> {
        use crate::compute_modules::ComputeModules;
        use crate::pipeline_cache::CachedPipelines;
        let Some(groups) = Self::groups(&device.limits(), pixels, pages) else {
            log::warn!("blend page clear does not fit {pixels} pixels and {pages} pages, clearing the whole pool");
            return None;
        };
        let label = Some("blend order heads and used pages");
        let pipeline = if let Some(old) = old {
            old.pipeline.clone()
        } else {
            let (pipeline, error) = crate::gpu_alloc::scoped_error(device, || {
                let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
                    label,
                    source: wgpu::ShaderSource::Wgsl(Self::SOURCE.into()),
                });
                device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
                    label,
                    layout: None,
                    module: &module,
                    entry_point: Some("clear"),
                    compilation_options: Default::default(),
                    cache: None,
                })
            });
            if let Some(why) = error {
                log::warn!("blend page clear refused, clearing the whole pool: {why}");
                return None;
            }
            pipeline
        };
        let (group, error) = crate::gpu_alloc::scoped_error(device, || {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: info.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: fronts.as_entire_binding(),
                    },
                ],
            })
        });
        if let Some(why) = error {
            log::warn!("blend page group refused, clearing the whole pool: {why}");
            return None;
        }
        Some(Self { pipeline, group, groups })
    }
}

impl Lists {
    /// The fronts of a view of `size`; `None` when the device has no binding
    /// that large or no depth test before the shader (the blended faces are
    /// then drawn sorted, as without the exact order).
    pub fn new(device: &wgpu::Device, size: (u32, u32), depth_format: wgpu::TextureFormat) -> Option<Lists> {
        // (a pixel of more layers than its own slots needs a page: no pool,
        // no fronts)
        let pixels = u64::from(size.0) * u64::from(size.1);
        let pages = pool_start(pixels);
        fits(pixels, device.limits().max_storage_buffer_binding_size).then(|| Lists::with_pool(device, size, depth_format, pages))?
    }

    /// Recreating an idle target must not forget a larger pool, a refused
    /// growth, or a measurement that may still call for a larger one.
    pub fn release_idle(&mut self, now: Instant, standard: bool, pressure: impl FnOnce() -> bool) -> bool {
        idle_elapsed(&mut self.idle, now, standard, pressure)
            && self.pages == pool_start(u64::from(self.size.0) * u64::from(self.size.1))
            && self
                .watch
                .get_mut()
                .is_ok_and(|w| !w.pending && !w.copied && !w.refused && w.taken * 4 < self.pages * 3)
    }

    /// The view these fronts are of.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The first page count has come back. Before then, an apparently
    /// empty pool may be about to grow. A view taking zero pages counts
    /// too: it adds to the run of quiet views.
    pub fn pool_measured(&self) -> bool {
        self.watch.lock().is_ok_and(|w| !w.refused && (w.taken > 0 || w.quiet > 0))
    }

    /// The pool these fronts should have instead of theirs, from what the
    /// last views took of it (`pool_wanted`), within what one binding of
    /// the device holds.
    pub fn pool_wanted(&self, device: &wgpu::Device) -> Option<u64> {
        let watch = self.watch.lock().ok()?;
        if watch.refused {
            return None;
        }
        let pixels = u64::from(self.size.0) * u64::from(self.size.1);
        let max = device.limits().max_storage_buffer_binding_size;
        let most = [pool_pages(pixels), pool_pages(pixels) / 2, pool_pages(pixels) / 4]
            .into_iter()
            .find(|pages| fronts_size(pixels, *pages, max).is_some())
            .unwrap_or(self.pages);
        pool_wanted(self.pages, watch.taken, watch.quiet, pool_start(pixels).min(most), most).filter(|pages| *pages != self.pages)
    }

    /// The memory had no room for another pool: this one is kept.
    pub fn pool_refused(&self) {
        if let Ok(mut watch) = self.watch.lock() {
            watch.refused = true;
        }
    }

    /// After the pass of the blended faces: the count of the pages it took,
    /// to be read (`after_submit`).
    pub fn count_pool(&self, encoder: &mut wgpu::CommandEncoder) {
        let Ok(mut watch) = self.watch.lock() else { return };
        if watch.pending || watch.copied {
            return;
        }
        if let Some(buffer) = &watch.readback {
            encoder.copy_buffer_to_buffer(&self.fronts, self.pool, buffer, 0, 8);
            watch.copied = true;
        }
    }

    /// The frame was discarded before its copy ran. Mapping the buffer now
    /// would count the previous measurement twice. Leave older maps alone.
    pub fn discard_count(&self) {
        if let Ok(mut watch) = self.watch.lock() {
            watch.copied = false;
        }
    }

    /// Once the frame is sent: the count copied by `count_pool` is asked
    /// for, and the one of an earlier frame read if it came.
    pub fn after_submit(&self, device: &wgpu::Device) {
        self.finish_count(Instant::now, || crate::gpu_alloc::try_buffer(device, &count_buffer()).ok());
    }

    fn finish_count(&self, now: impl FnOnce() -> Instant, replace: impl FnOnce() -> Option<wgpu::Buffer>) {
        use std::sync::atomic::Ordering;
        let Ok(mut watch) = self.watch.lock() else { return };
        if watch.pending {
            match watch.state.load(Ordering::Acquire) {
                MAPPED => {
                    let taken = watch.readback.as_ref().and_then(|buffer| {
                        let taken = buffer
                            .get_mapped_range(..)
                            .ok()
                            .map(|view| u64::from(u32::from_le_bytes([view[0], view[1], view[2], view[3]])));
                        buffer.unmap();
                        taken
                    });
                    if let Some(taken) = taken {
                        watch.taken = taken;
                        watch.quiet = if taken * 4 < self.pages { watch.quiet.saturating_add(1) } else { 0 };
                    }
                }
                FAILED => {
                    // A failed map must not pin the fronts in Standard.
                    // Keep the last count and never read or reuse this buffer.
                    watch.quiet = 0;
                    watch.readback = None;
                }
                _ => return,
            }
            watch.pending = false;
        }
        if watch.readback.is_none() {
            // Until this succeeds, count_pool has nowhere to copy the count.
            // The new buffer will first have data in a later submission.
            let now = now();
            if watch.retry.ready(now) {
                watch.readback = replace();
                if watch.readback.is_some() {
                    watch.retry.succeeded();
                } else {
                    watch.retry.failed(now);
                }
            }
            return;
        }
        if watch.copied {
            watch.copied = false;
            if let Some(buffer) = &watch.readback {
                let state = watch.state.clone();
                state.store(MAPPING, Ordering::Release);
                buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                    state.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
                });
                watch.pending = true;
            }
        }
    }

    /// The faintest alpha that takes a slot in the views to come
    /// (`BlendPrecision::faint`).
    pub fn set_faint(&self, queue: &wgpu::Queue, faint: u32) {
        if self.faint.swap(faint, std::sync::atomic::Ordering::Relaxed) != faint {
            queue.write_buffer(&self.info, 24, bytemuck::bytes_of(&faint));
            if let Some((info, _)) = &self.contact {
                queue.write_buffer(info, 24, bytemuck::bytes_of(&faint));
            }
        }
    }

    /// `AURORA_BLEND_DIAG` (#5563, a measure only): the bits of
    /// `BlendOrderInfo::diag` of object.wgsl. All but bit 4 change the
    /// picture.
    pub fn set_diag(&self, queue: &wgpu::Queue, diag: u32) {
        if self.diag.swap(diag, std::sync::atomic::Ordering::Relaxed) != diag {
            queue.write_buffer(&self.info, 32, bytemuck::bytes_of(&diag));
            if let Some((info, _)) = &self.contact {
                queue.write_buffer(info, 32, bytemuck::bytes_of(&diag));
            }
        }
    }

    /// As `new`, with a pool of `pages`.
    pub fn with_pool(device: &wgpu::Device, size: (u32, u32), depth_format: wgpu::TextureFormat, pages: u64) -> Option<Lists> {
        Self::build(device, size, depth_format, pages, None)
    }

    /// The new fronts keep the targets of this view. The next pass clears
    /// both colours and replaces the depth. On refusal the old lists can
    /// still be used with their original groups.
    pub fn resized_pool(&self, device: &wgpu::Device, pages: u64) -> Option<Lists> {
        Self::build(device, self.size(), self.depth_tex.format(), pages, Some(self))
    }

    fn build(device: &wgpu::Device, size: (u32, u32), depth_format: wgpu::TextureFormat, pages: u64, old: Option<&Self>) -> Option<Lists> {
        if !device.features().contains(EARLY_TEST) {
            return None;
        }
        let pixels = u64::from(size.0) * u64::from(size.1);
        let bytes = fronts_size(pixels, pages, device.limits().max_storage_buffer_binding_size)?;
        let emptied = pixels.max(1) * u64::from(PIXEL_WORDS_EMPTIED) * 4;
        let pool = pixels.max(1) * u64::from(PIXEL_WORDS) * 4;
        let range_format = range_format(device.features());
        let params = Info {
            width: size.0,
            height: size.1,
            pool: (pool / 4) as u32,
            pages: pages as u32,
            most: SLOTS * (1 + PAGES),
            shift: range_shift(range_format),
            faint: crate::BlendPrecision::default().faint(),
            contact: 0,
            diag: 0,
        };
        let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let info = crate::gpu_alloc::buffer_init(device, "blend order info", bytemuck::bytes_of(&params), usage);
        // a new buffer is all zeros: every front empty
        let fronts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blend order fronts"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let target = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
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
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let (haze, range, depth_tex, depth) = if let Some(old) = old {
            (old.haze.clone(), old.range.clone(), old.depth_tex.clone(), old.depth.clone())
        } else {
            let haze = target("blend order haze", HAZE_FORMAT);
            let range = target("blend order range", range_format);
            let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("blend order depth"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: depth_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let depth = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
            (haze, range, depth_tex, depth)
        };
        let [write_layout, read_layout] = layouts(device);
        fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry { binding, resource }
        }
        let make_write = |info: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blend order fronts (written)"),
                layout: &write_layout,
                entries: &[entry(8, info.as_entire_binding()), entry(9, fronts.as_entire_binding())],
            })
        };
        let write = make_write(&info);
        let read = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blend order fronts (read)"),
            layout: &read_layout,
            entries: &[
                entry(8, info.as_entire_binding()),
                entry(10, fronts.as_entire_binding()),
                entry(11, wgpu::BindingResource::TextureView(&haze)),
                entry(12, wgpu::BindingResource::TextureView(&range)),
            ],
        });
        let watch = Watch {
            readback: Some(device.create_buffer(&count_buffer())),
            retry: crate::gpu_alloc::Backoff::default(),
            state: std::sync::Arc::new(std::sync::atomic::AtomicU8::new(MAPPING)),
            copied: false,
            pending: false,
            taken: 0,
            quiet: 0,
            refused: false,
        };
        // Keep the normal pair usable if the extra uniform or its group
        // is refused. No second colour or depth target is needed.
        let contact = if range_format == wgpu::TextureFormat::Rgba32Float && depth_format == wgpu::TextureFormat::Depth32Float {
            let (pair, error) = crate::gpu_alloc::scoped_error(device, || {
                let bytes = Info { contact: 1, ..params };
                crate::gpu_alloc::try_buffer_init(device, "blend contact info", bytemuck::bytes_of(&bytes), usage).map(|buffer| {
                    let group = make_write(&buffer);
                    (buffer, group)
                })
            });
            match (pair, error) {
                (Ok(pair), None) => Some(pair),
                (Err(why), _) | (_, Some(why)) => {
                    log::warn!("blend contact refused, keeping the rigged depth draw: {why}");
                    None
                }
            }
        } else {
            None
        };
        let page_clear = PageClear::new(
            device,
            &info,
            &fronts,
            pixels,
            pages,
            old.and_then(|lists| lists.page_clear.as_ref()),
        );
        Some(Lists {
            idle: None,
            page_clear,
            fronts,
            info,
            faint: std::sync::atomic::AtomicU32::new(crate::BlendPrecision::default().faint()),
            diag: std::sync::atomic::AtomicU32::new(0),
            size,
            pages,
            watch: std::sync::Mutex::new(watch),
            emptied,
            pool,
            haze,
            range,
            depth_tex,
            depth,
            write,
            contact,
            read,
        })
    }

    /// Clear all page links, keys and glows before the first fragment.
    /// Publishing a head in the shader does not order initialization of
    /// other words against concurrent deposits into the same page.
    pub fn clear(&self, encoder: &mut wgpu::CommandEncoder) {
        // A reloaded shader need not have kept the pool count intact.
        let Some(clear) = self.page_clear.as_ref().filter(|_| !crate::compute_modules::used_checkout()) else {
            encoder.clear_buffer(&self.fronts, 0, Some(self.emptied));
            encoder.clear_buffer(&self.fronts, self.pool, None);
            return;
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("blend order heads and used pages"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&clear.pipeline);
            pass.set_bind_group(0, &clear.group, &[]);
            let [columns, rows] = clear.groups;
            pass.dispatch_workgroups(columns, rows, 1);
        }
        // All readers of the old count have now finished.
        encoder.clear_buffer(&self.fronts, self.pool, Some(u64::from(PAGE_WORDS) * 4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sustained_switch_away_from_exact_releases_the_target() {
        let start = Instant::now();
        for (pressure, wait) in [(true, 5), (false, 60)] {
            let mut idle = None;
            let mut tick = |s, standard| idle_elapsed(&mut idle, start + Duration::from_secs(s), standard, || pressure);
            for s in 0..180 {
                assert!(!tick(s, s % 3 == 0));
            }
            for s in 180..180 + wait {
                assert!(!tick(s, true));
            }
            assert!(!tick(180 + wait, false));
            assert!(!tick(181 + wait, true));
            for s in 300..300 + wait {
                assert!(!tick(s, true));
            }
            assert!(tick(300 + wait, true));
        }
    }

    #[test]
    fn the_page_clear_covers_every_reservation_or_defers_to_the_full_clear() {
        assert_eq!((PIXEL_WORDS_EMPTIED, PAGE_WORDS), (12, 20));
        let mut limits = wgpu::Limits {
            max_compute_workgroups_per_dimension: 2,
            ..Default::default()
        };
        assert_eq!(PageClear::groups(&limits, 0, 1), None);
        assert_eq!(PageClear::groups(&limits, 128, 256), Some([1, 1]));
        assert_eq!(PageClear::groups(&limits, 129, 258), Some([2, 1]));
        assert_eq!(PageClear::groups(&limits, 129, 259), None);
        assert_eq!(PageClear::groups(&limits, 256, 512), Some([2, 1]));
        // more than a row holds, then more than all the rows do
        assert_eq!(PageClear::groups(&limits, 257, 1), Some([2, 2]));
        assert_eq!(PageClear::groups(&limits, 512, 1024), Some([2, 2]));
        assert_eq!(PageClear::groups(&limits, 513, 1), None);
        limits.max_compute_workgroup_size_x = 64;
        assert_eq!(PageClear::groups(&limits, 1, 1), None);
        limits.max_compute_workgroup_size_x = 128;
        limits.max_compute_invocations_per_workgroup = 64;
        assert_eq!(PageClear::groups(&limits, 1, 1), None);
    }

    /// A view above 8 388 480 pixels was refused the clear of the pages it
    /// took: each frame then emptied its whole pool.
    #[test]
    fn the_page_clear_serves_every_view_that_has_fronts() {
        let limits = wgpu::Limits::default();
        assert_eq!(limits.max_compute_workgroups_per_dimension, 65_535, "what desktop GPUs offer");
        let groups = |pixels| PageClear::groups(&limits, pixels, pool_pages(pixels)).unwrap();
        assert_eq!(groups(3840 * 2160), [64_800, 1]);
        assert_eq!(groups(65_535 * 128), [65_535, 1]);
        assert_eq!(groups(65_535 * 128 + 1), [32_768, 2]);
        assert_eq!(groups(5120 * 2160), [43_200, 2]);
        assert_eq!(groups(5120 * 2880), [57_600, 2]);
        // the widest the fronts allow, with the bindings of 2 and 4 GB
        for binding in [1 << 31, 1 << 32] {
            let pixels = most_pixels(binding);
            let [columns, rows] = groups(pixels).map(u64::from);
            assert!(columns <= 65_535 && columns * rows * 128 >= pixels, "{pixels}: {columns} x {rows}");
            assert!(
                columns * rows * 128 <= u64::from(u32::MAX),
                "the shader counts its pixels in 32 bits"
            );
        }
    }

    #[test]
    fn clearing_the_fronts_covers_the_last_reserved_page_on_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        if !adapter.features().contains(EARLY_TEST) {
            return;
        }
        // Partial last workgroup, maximum ten batches. The count includes pages reserved but never published.
        // Then the rows of a view too wide for one: full ones, and a last one that ends before its last workgroup.
        for (size, most, groups) in [
            ((43, 3), 65_535, [2, 1]),
            ((43, 9), 2, [2, 2]),
            ((43, 13), 3, [3, 2]),
            ((43, 25), 3, [3, 3]),
        ] {
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: EARLY_TEST,
                required_limits: wgpu::Limits {
                    max_compute_workgroups_per_dimension: most,
                    ..Default::default()
                },
                ..Default::default()
            }))
            .expect("blend page test device");
            let pages = pool_pages(u64::from(size.0 * size.1));
            let mut lists = Lists::with_pool(&device, size, wgpu::TextureFormat::Depth32Float, pages).unwrap();
            assert_eq!(lists.page_clear.as_ref().unwrap().groups, groups);
            let pool = (lists.pool / 4) as usize;
            let words = (lists.fronts.size() / 4) as usize;
            for (taken, fallback) in [(pages as u32 + 1, false), (1, false), (0, false), (1, true)] {
                if fallback {
                    lists.page_clear = None;
                }
                let mut expected = vec![0x5555_5555u32; words];
                // A sentinel after the used prefix must survive only a selective clear.
                expected[pool] = taken;
                // No keys, just the first plane, and both planes, including the
                // last pixel in the partial workgroup. The high bits hold glow.
                let pixels = pool / PIXEL_WORDS as usize;
                for (pixel, count) in [(0, 0), (1, 1), (2, 4), (3, 5), (pixels - 1, 0xff00_0006)] {
                    expected[pixel * 4] = count;
                }
                // one head with nothing in it: the keys it does not name stay
                expected[4 * 4..5 * 4].fill(0);
                // and three with a single word each: the cut, the glows, the page
                for word in 1..4 {
                    let head = (4 + word) * 4;
                    expected[head..head + 4].fill(0);
                    expected[head + word] = 0x5555_5555;
                }
                queue.write_buffer(&lists.fronts, 0, bytemuck::cast_slice(&expected));
                let mut encoder = device.create_command_encoder(&Default::default());
                lists.clear(&mut encoder);
                queue.submit([encoder.finish()]);
                let got = crate::test_gpu::read::<u32>(&device, &queue, &lists.fronts);
                let selective = !fallback && !crate::compute_modules::used_checkout();
                let end = if selective {
                    (pool + (1 + taken as usize) * PAGE_WORDS as usize).min(words)
                } else {
                    words
                };
                if selective {
                    for pixel in 0..pixels {
                        let used = expected[pixel * 4];
                        let planes = 1 + usize::from(used != 0) + usize::from(used > 4);
                        for i in 0..planes {
                            let at = (i * pixels + pixel) * 4;
                            expected[at..at + 4].fill(0);
                        }
                    }
                } else {
                    expected[..(lists.emptied / 4) as usize].fill(0);
                }
                expected[pool..end].fill(0);
                if let Some(i) = got.iter().zip(&expected).position(|(a, b)| a != b) {
                    panic!(
                        "{size:?}, taken {taken}, selective {selective}: word {i} is {}, expected {}",
                        got[i], expected[i]
                    );
                }
            }
        }
    }

    /// #7166: a window too large for the fronts counted as a full memory, and
    /// a photo they fit came in the Standard order, with a notice of it.
    #[test]
    fn a_failed_map_keeps_the_last_count_and_allows_the_next() {
        use std::sync::atomic::Ordering;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        if !adapter.features().contains(EARLY_TEST) {
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: EARLY_TEST,
            ..Default::default()
        }))
        .expect("blend counter test device");
        let mut lists = Lists::new(&device, (32, 32), wgpu::TextureFormat::Depth32Float).unwrap();
        let watch = lists.watch.get_mut().unwrap();
        watch.taken = 3;
        watch.quiet = 7;
        watch.pending = true;
        watch.state.store(FAILED, Ordering::Release);
        lists.after_submit(&device);
        let watch = lists.watch.get_mut().unwrap();
        assert_eq!((watch.taken, watch.quiet), (3, 0));
        assert!(!watch.copied && !watch.pending);
        assert!(watch.readback.is_some());
        let start = Instant::now();
        for i in 0..5 {
            assert!(!lists.release_idle(start + Duration::from_secs(i), true, || true));
        }
        assert!(lists.release_idle(start + Duration::from_secs(5), true, || true));

        // A failed first map followed by two refused replacements must
        // neither retry every frame nor lose the counter for good.
        let watch = lists.watch.get_mut().unwrap();
        watch.taken = 0;
        watch.pending = true;
        watch.state.store(FAILED, Ordering::Release);
        let step = crate::gpu_alloc::Backoff::FIRST;
        for at in [start, start + step] {
            lists.finish_count(|| at, || None);
            let watch = lists.watch.get_mut().unwrap();
            assert!(watch.readback.is_none() && !watch.pending && !watch.copied);
            lists.finish_count(|| at + step / 2, || panic!("retried before the delay elapsed"));
        }
        lists.finish_count(|| start + step * 2, || panic!("the second delay should double"));
        lists.finish_count(|| start + step * 3, || Some(device.create_buffer(&count_buffer())));
        let watch = lists.watch.get_mut().unwrap();
        assert!(watch.readback.is_some() && !watch.retry.waiting());
        assert!(!watch.copied && !watch.pending);
        assert!(!lists.pool_measured());

        queue.write_buffer(&lists.fronts, lists.pool, bytemuck::cast_slice(&[11u32, 0]));
        let mut encoder = device.create_command_encoder(&Default::default());
        lists.count_pool(&mut encoder);
        queue.submit([encoder.finish()]);
        lists.after_submit(&device);
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(10)),
            })
            .unwrap();
        lists.after_submit(&device);
        assert!(lists.pool_measured());
        let watch = lists.watch.get_mut().unwrap();
        assert_eq!(watch.taken, 11);
        assert!(!watch.pending);
    }

    #[test]
    fn a_window_too_large_for_the_fronts_is_no_full_memory() {
        let max = 1 << 31;
        let (window, photo) = ((7680, 4320), (3840, 2160));
        assert!(!out_of_memory(false, window, max), "nothing was refused");
        assert!(fits(3840 * 2160, max), "a photo keeps the exact order");
        assert!(out_of_memory(false, photo, max), "a window of that size was refused them");
        assert!(!out_of_memory(true, photo, max));
    }

    #[test]
    fn the_early_test_leaves_the_shader_where_the_device_lacks_it() {
        let source = crate::object_wgsl();
        assert_eq!(
            source.matches("@early_depth_test(force)").count(),
            1,
            "the pass of the blended faces alone"
        );
        // Account for platform-specific lighting and joint weighting.
        let two = crate::object_joint_products(crate::two_lamp_walks(source).into());
        assert_eq!(two.matches(crate::TWO_LAMP_WALKS).count(), 1, "the lamps' walks are found");
        assert_eq!(crate::two_lamp_walks(&crate::object_shader_source(EARLY_TEST)), two.as_ref());
        assert!(!crate::object_shader_source(wgpu::Features::empty()).contains("@early_depth_test"));
        // env.wgsl's: deep snow's surface, and the water reflection's gate
        let env = crate::env_wgsl();
        assert_eq!(
            env.matches("@early_depth_test(less_equal)").count(),
            3,
            "deep snow's surface: whole, and its two depth prepass entries"
        );
        assert_eq!(env.matches("@early_depth_test(force)").count(), 1, "the water reflection's gate");
        assert_eq!(env.matches("@early_depth_test").count(), 4);
        assert_eq!(crate::env_shader_source(EARLY_TEST), env);
        assert!(!crate::env_shader_source(wgpu::Features::empty()).contains("@early_depth_test"));
        // the one draw over the screen, and what it needs of the device
        let two = scene_source(source.to_string(), TWO_SOURCES);
        assert!(two.starts_with("enable dual_source_blending;"));
        assert!(two.contains("fn fs_blend_both("));
        assert_eq!(scene_source(source.to_string(), EARLY_TEST), source);
        assert!(!source.contains("@blend_src"), "other shaders take object.wgsl as it is");
    }

    #[test]
    fn the_previews_take_the_order_of_the_world() {
        let source = order_source();
        for function in [
            "blend_page(",
            "blend_pack(",
            "blend_unpack(",
            "blend_stops(",
            "blend_walk(",
            "blend_compose(",
        ] {
            assert_eq!(source.matches(&format!("fn {function}")).count(), 1, "{function}");
        }
        assert!(!source.contains("@fragment") && !source.contains("records["));
        let common = crate::common_wgsl();
        assert!(common.contains("const HDR_MAX: f32 = 65504.0;"));
    }

    #[test]
    fn the_first_lists_take_as_much_as_measured() {
        // 84 bytes a pixel in the fronts and 28 in the targets; with 80, a 4K view of
        // the highest preset took 845 MB more with them than without
        let uhd = 3840 * 2124;
        assert_eq!(first_bytes(uhd, WIDE_RANGE, 1 << 31), uhd * 112 + 80);
        assert_eq!(first_bytes(uhd, wgpu::Features::empty(), 1 << 31), uhd * 104 + 80);
        // not made at all
        assert_eq!(first_bytes(uhd, WIDE_RANGE, 1 << 27), 0);
    }

    #[test]
    fn a_window_too_large_for_its_lists_still_says_what_a_pixel_of_them_takes() {
        // bindings of 128 MB: a 4K window has no lists, a 720p film has them
        let (uhd, hd) = (3840 * 2160, 1280 * 720);
        let max = 1 << 27;
        assert!(!fits(uhd, max) && fits(hd, max));
        let film = unbound_bytes(uhd, WIDE_RANGE).div_ceil(uhd) * hd;
        let real = first_bytes(hd, WIDE_RANGE, max);
        assert!(film >= real && film - real <= hd, "{film} for {real}");
    }

    #[test]
    fn the_fronts_fit_one_binding_or_are_not_made() {
        // 1440p and 4K with the bindings of a desktop card: 64 bytes a
        // pixel, 80 a page, two pages a pixel, and the count of the pool
        let (qhd, uhd) = (2560 * 1440, 3840 * 2160);
        assert_eq!(fronts_size(qhd, pool_pages(qhd), 1 << 31), Some(qhd * 224 + 80));
        assert_eq!(fronts_size(uhd, pool_pages(uhd), 1 << 31), Some(uhd * 224 + 80));
        assert_eq!(fronts_size(uhd, 0, 1 << 31), Some(uhd * 64 + 80));
        // 5120 x 2160: two pages a pixel no longer fit 2 GiB (2.48 GB), one
        // does (`pool_wanted` takes half the pool there)
        let wide = 5120 * 2160;
        assert_eq!(fronts_size(wide, pool_pages(wide), 1 << 31), None);
        assert_eq!(fronts_size(wide, pool_pages(wide) / 2, 1 << 31), Some(wide * 144 + 80));
        // 4K with bindings of 128 MB
        assert_eq!(fronts_size(uhd, 0, 128 << 20), None);
        // a pixel names a page in 25 bits
        assert_eq!(pool_pages(1 << 30), POOL_MOST);
        assert_eq!(fronts_size(1, POOL_MOST + 1, u64::MAX), None);
        // at first 20 bytes of pool a pixel
        assert_eq!(fronts_size(qhd, pool_start(qhd), 1 << 31), Some(qhd * 84 + 80));
        assert_eq!(pool_start(0), 1);
    }

    #[test]
    fn the_largest_view_with_fronts_is_the_one_that_fits() {
        // the bindings of a small device, of 2 GB and of a desktop card
        // (4 GB less a byte)
        for max in [128 << 20, 1 << 31, (1 << 32) - 1] {
            let most = most_pixels(max);
            assert!(fits(most, max), "{max}: {most}");
            assert!(!fits(most + 16, max), "{max}: {most}");
        }
        // of any size (the shader's 32 bits)
        assert!(fits(most_pixels(u64::MAX), u64::MAX));
        // a desktop card has them for an 8K photo in one pass, not for 16K
        let most = most_pixels((1 << 32) - 1);
        assert!(most > 7680 * 4320 && most < 15360 * 8640, "{most}");
        assert_eq!(most_pixels(0), 0);
    }

    #[test]
    fn the_pool_follows_what_the_views_take() {
        let (least, most) = (1000, 8000);
        // under three quarters: as it is
        assert_eq!(pool_wanted(1000, 0, 0, least, most), None);
        assert_eq!(pool_wanted(1000, 749, 0, least, most), None);
        // from three quarters: twice as many, up to the most
        assert_eq!(pool_wanted(1000, 750, 0, least, most), Some(2000));
        assert_eq!(pool_wanted(1000, 1000, 0, least, most), Some(2000));
        assert_eq!(pool_wanted(6000, 6000, 0, least, most), Some(8000));
        assert_eq!(pool_wanted(8000, 8000, 0, least, most), None);
        // quiet for long: half as many, down to the least, and not at once
        assert_eq!(pool_wanted(4000, 900, POOL_QUIET - 1, least, most), None);
        assert_eq!(pool_wanted(4000, 900, POOL_QUIET, least, most), Some(2000));
        assert_eq!(pool_wanted(1500, 0, POOL_QUIET, least, most), Some(1000));
        assert_eq!(pool_wanted(1000, 0, POOL_QUIET, least, most), None);
        // a halved pool does not grow back at once: under a quarter of the
        // old one is under half of the new one
        assert_eq!(pool_wanted(2000, 999, 0, least, most), None);
        // every level of precision keeps the faintest fragments out, and
        // each coarser one more of them
        use crate::BlendPrecision::{Balanced, Fast, Full, High};
        let faint: Vec<u32> = [Full, High, Balanced, Fast].into_iter().map(crate::BlendPrecision::faint).collect();
        assert!(faint.windows(2).all(|pair| pair[0] < pair[1]), "{faint:?}");
        let source = crate::object_wgsl();
        assert!(source.contains(&format!("const BLEND_FAINT: u32 = {}u;", Full.faint())));
    }

    #[test]
    fn the_shader_agrees_on_the_fronts() {
        let source = crate::object_wgsl();
        let at = source.find("struct BlendOrderInfo").expect("the struct");
        let body = &source[at..at + source[at..].find("};").expect("its end")];
        let fields: Vec<_> = body.lines().filter_map(|line| line.trim().strip_suffix(": u32,")).collect();
        assert_eq!(
            fields,
            ["width", "height", "pool", "pages", "most", "shift", "faint", "contact", "diag"]
        );
        assert_eq!(fields.len() * 4, std::mem::size_of::<Info>());
        assert!(source.contains(&format!("const BLEND_SLOTS: u32 = {SLOTS}u;")));
        assert!(source.contains(&format!("const BLEND_PAGES: u32 = {PAGES}u;")));
        assert!(source.contains(&format!("const BLEND_MOST: u32 = {}u;", SLOTS * (1 + PAGES))));
        assert!(source.contains(&format!("const BLEND_PAGE_WORDS: u32 = {PAGE_WORDS}u;")));
        // a page is read four words at a time, its slots from its first
        assert_eq!(PAGE_WORDS % 4, 0);
        assert!(source.contains(&format!("const BLEND_PAGE_NEXT: u32 = {SLOTS}u;")));
        assert!(source.contains(&format!("const BLEND_PAGE_LIGHTS: u32 = {}u;", SLOTS + 2)));
        assert!(source.contains(&format!("const BLEND_PAGE_GLOWS: u32 = {}u;", 2 * SLOTS + 2)));
        // (`blend_walk` reads the places and the link in the first two
        // fours of words)
        assert!(source.contains("link = p1.z;"));
        assert!(source.contains(&format!("const BLEND_LINK_MASK: u32 = {POOL_MOST:#010x}u;")));
        // The last of the four pixel planes contains only lights.
        assert_eq!((PIXEL_WORDS, PIXEL_WORDS_EMPTIED), (16, 12));
        assert!(source.contains("let head = pixel * 4u;"));
        assert!(source.contains("return (pixels + pixel) * 4u + s;"));
        assert!(source.contains("return (2u * pixels + pixel) * 4u + s - 4u;"));
        // a place of the haze, whole or without its low bits, is a whole
        // number its target holds
        assert_eq!(range_shift(range_format(WIDE_RANGE)), 0);
        assert_eq!(range_format(wgpu::Features::empty()), HAZE_FORMAT);
        assert!(0x00ff_ffff_u32 >> range_shift(HAZE_FORMAT) < 2048);
    }
}

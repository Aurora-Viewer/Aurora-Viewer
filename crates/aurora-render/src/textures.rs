// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llimage/llimage.cpp, newview/llterrainpaintmap.cpp,
//   newview/llterrainpaintmap.h, newview/llviewertexture.cpp,
//   newview/app_settings/shaders/class1/deferred/pbrterrainF.glsl
//     Copyright (C) 2010-2024, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Bindless texture table, pooled into texture pages.
//!
//! Draw records reference textures by slot, a stable `u32`. Textures of the
//! same size and mip count share one `texture_2d_array` page, one layer
//! each; the shader reads the slot's packed (page, layer) location from a
//! storage buffer (`tex_loc`) and samples that layer of
//! `binding_array<texture_2d_array<f32>>[page]`.
//!
//! Why pages: wgpu-core merges every element of a bind group into the usage
//! scope of each pass that binds it (then again at pass end and at submit),
//! so with one texture per element `encoder.finish()` grew with the number
//! of textures (~9,400 in a busy region, several ms a frame). Pages bring the
//! array down to a few hundred elements, and streaming only rewrites entries
//! of the location buffer: the bind group changes only when a page is
//! created or dropped.
//!
//! The image is unchanged: a layer holds the same texels and mip chain as
//! the standalone texture did, and is sampled with the same sampler and the
//! same implicit derivatives.
//!
//! Pages are created and destroyed off the frame's threads, by the page
//! thread ([`PageWorker`]): the streamer asks before each upload whether
//! its layer is there ([`TextureTable::prepare_page`]), and has the page of
//! a size made ahead of the uploads that will take a layer of it
//! ([`TextureTable::expect_pages`]). Textures created by a direct call
//! (media, ban lines, the reserved slots) still create their page on the
//! spot when they need one.

use crate::texture_costs::{TEXELS, TextureCosts};
use crate::upload::{StagedTexture, TexelFormat, UploadQueue};
use crate::writes::{GpuWrites, TexelDst};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::num::{NonZeroU32, NonZeroU64};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Reserved slots.
pub const WHITE: u32 = 0;
pub const FLAT_NORMAL: u32 = 1;
pub const BLACK: u32 = 2;
pub const TRANSPARENT: u32 = 3;
/// The grey texel shown by textures still loading. Their slots point at
/// this one layer ([`TextureTable::create_placeholder`]) instead of each
/// getting a 1×1 layer written through the queue: a texture met for the
/// first time cost ~1.3 µs of `write_texture` in the scene sync, 16 ms for
/// the 12,000 of a region arrival.
pub const PLACEHOLDER: u32 = 4;
/// The grey of a texture that will not come (missing on the asset server,
/// failing again and again): LLViewerFetchedTexture::sDefaultImagep, the
/// 0x7f grey the Legacy Viewer binds instead (llviewertexture.cpp). A layer
/// of its own, so that the shader tells it from the loading grey
/// (`rez_still_grey` in object.wgsl): such a face is no rez grid for ever.
pub const MISSING: u32 = 5;
/// IMG_ALPHA_GRAD_2D, used by the region terrain's height/noise blend.
pub const TERRAIN_RAMP: u32 = 6;
/// A metallic-roughness texel: nothing hidden from the sky, rough, no metal.
pub const MATTE: u32 = 7;
/// Decoded top-down L8 pixels from skins/default/textures/alpha_gradient_2d.j2c
/// (Copyright Linden Research, Inc., originally LGPL 2.1). Kept linear.
pub const TERRAIN_RAMP_PIXELS: &[u8; 256 * 256] = include_bytes!("terrain_alpha_ramp.r8");

/// LLTerrainPaintMap's height/noise bake, using the same bilinear 2D ramp
/// and 0.1 layer threshold as pbrterrainF.glsl. Noise is in GL coordinates.
pub fn terrain_blend_weights(c: f32, noise: f32) -> [f32; 4] {
    let ramp = |u: f32| {
        let x = (u * 256.0 - 0.5).clamp(0.0, 255.0);
        let y = ((1.0 - noise) * 256.0 - 0.5).clamp(0.0, 255.0);
        let (ix, iy) = (x as usize, y as usize);
        let texel = |x: usize, y: usize| f32::from(TERRAIN_RAMP_PIXELS[y * 256 + x]) / 255.0;
        let row = |y| texel(ix, y) + (texel((ix + 1).min(255), y) - texel(ix, y)) * (x - ix as f32);
        row(iy) + (row((iy + 1).min(255)) - row(iy)) * (y - iy as f32)
    };
    let (a, b, f) = (ramp(c), ramp(c - 2.0), ramp(c - 1.0));
    let w = [f * a, f * (1.0 - a), (1.0 - f) * b, (1.0 - f) * (1.0 - b)].map(|v| (v - 0.1).max(0.0));
    let sum: f32 = w.iter().sum();
    w.map(|v| v / sum)
}
const RESERVED: u32 = 8;

/// What a face reads a texture as. It tells what stands in for it until its
/// first texels: a grey for a color, and what leaves the light as it is for the
/// other maps. The loading grey, read as a normal map, leans a surface by 45
/// degrees; as the other ones, it shines or glows. (The Second Life viewer
/// draws its grey default image there: LLTexUnit::bind.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadAs {
    #[default]
    Color,
    /// A normal map.
    Relief,
    /// A metallic-roughness map.
    Surface,
    /// The specular map of a legacy material, whose alpha tells how much of
    /// the surroundings it mirrors.
    Shine,
    /// An emissive map.
    Glow,
}

impl ReadAs {
    /// The reserved slot that stands in.
    pub const fn stand_in(self) -> u32 {
        match self {
            Self::Color => PLACEHOLDER,
            Self::Relief => FLAT_NORMAL,
            Self::Surface => MATTE,
            Self::Shine => TRANSPARENT,
            Self::Glow => BLACK,
        }
    }
}

/// The texels of a reserved slot, level 0 first.
pub(crate) fn reserved_levels(slot: u32) -> Option<Vec<(u32, u32, Vec<u8>)>> {
    let one = |rgba: [u8; 4]| Some(vec![(1, 1, rgba.to_vec())]);
    match slot {
        WHITE => one([255, 255, 255, 255]),
        FLAT_NORMAL => one([128, 128, 255, 255]),
        BLACK => one([0, 0, 0, 255]),
        TRANSPARENT => one([0, 0, 0, 0]),
        PLACEHOLDER => one([148, 148, 156, 255]),
        MISSING => one([127, 127, 127, 255]),
        MATTE => one([255, 255, 0, 255]),
        TERRAIN_RAMP => {
            let ramp: Vec<u8> = TERRAIN_RAMP_PIXELS.iter().flat_map(|&v| [v, v, v, 255]).collect();
            Some(build_mips(256, 256, ramp, u32::MAX))
        }
        _ => None,
    }
}

fn mip_levels(levels: &[(u32, u32, Vec<u8>)]) -> Vec<MipLevel<'_>> {
    levels
        .iter()
        .map(|(width, height, data)| MipLevel {
            width: *width,
            height: *height,
            data,
        })
        .collect()
}
/// The white texture is the first one created: page 0, layer 0. Freed slots
/// point there, so a stale draw record samples white, never a dropped page.
const WHITE_LOC: u32 = 0;

/// The first page of a size takes about this much of the card (at least one
/// layer), and each further page half as much as the pages of that size
/// already take, up to `PAGE_MAX_BYTES`: a size seen once wastes little, a common size
/// ends in large pages (few array elements), and the free layers of the
/// newest page stay under a third of the memory of that size. Past 32 MB,
/// fewer elements gain little while each size could leave that much unused.
const PAGE_FIRST_BYTES: u64 = 2 << 20;
const PAGE_MAX_BYTES: u64 = 32 << 20;
/// The first page of a size on a card with little memory, where the textures
/// share a few hundred MB among some fifty sizes: most of those have few
/// textures, and the empty layers of their first pages took a third of it.
/// Under pressure a page is still up to `PAGE_FIRST_BYTES`: pages this small
/// for the common sizes would be made and dropped five times as often.
const SMALL_CARD_FIRST_BYTES: u64 = 256 << 10;
/// A few common sizes can otherwise grow by 32 MiB at a time, just
/// as the same card needs room for mesh uploads and render targets.
/// One layer always fits, even if it is larger than this limit.
const SMALL_CARD_GROWTH_BYTES: u64 = 8 << 20;
/// Fewer bindings than this are not spent on small pages.
const SMALL_PAGES_MIN: u32 = 1024;
/// A location packs the page above `LAYER_BITS` and the layer below
/// (`sample_tex` in common.wgsl).
const LAYER_BITS: u32 = 16;
const MAX_LAYERS: u32 = 2048;
const MAX_PAGES: u32 = 1 << (32 - LAYER_BITS);
/// Slots of the table. A slot is an entry of the location buffer (4 bytes),
/// not an element of the bound array: only the pages count against what the
/// device lets a shader bind. While each texture was an element of its own
/// the two were one number, at most 16,384, and the table kept that size
/// once textures went to pages: arriving in a busy region (9,000 textures)
/// 45 s or less after leaving another, the last 1,500 textures found no
/// slot and were drawn white for as long as they were used. Then four
/// times that, 65,536: but a texture holds its slot while any object of a
/// connected region uses it, in view or not, and the camera moved through
/// an estate of busy neighbouring regions can keep that many in use
/// (#2822). Sixteen times: a slot without texels shows the shared
/// placeholder and costs 4 bytes of the location buffer (1 MB in all),
/// and the slots are handed out lowest first, so a scene of a few
/// thousand textures uploads no more of that buffer than before.
pub const SLOTS: u32 = 1 << 18;
const MAX_SLOTS: u32 = 1 << 20;

/// Slots of the table: [`SLOTS`], or what AURORA_TEXTURE_SLOTS asks for (to
/// test a full table).
pub fn slot_capacity(forced: Option<&str>) -> u32 {
    forced
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(SLOTS, |n| n.clamp(RESERVED + 1, MAX_SLOTS))
}

/// Pages the table can hold, from the elements the device lets a shader
/// bind in one array.
fn page_capacity(bindable: u32, partial: bool) -> u32 {
    if partial { bindable } else { bindable.min(UNPARTIAL_PAGES) }.clamp(1, MAX_PAGES)
}
/// Descriptors of the "textures" layout besides its pages: the sampler and
/// locations storage buffer. A set holds the pages plus these.
pub(crate) const OTHER_DESCRIPTORS: u32 = 2;
/// Without partially bound arrays every element of the page array is bound
/// in every pass (holes repeat page 0), so the array is kept shorter.
const UNPARTIAL_PAGES: u32 = 2048;
/// Rebuilds for dropped pages only are throttled; a new page is bound before
/// the next draw.
const REBUILD_THROTTLE: Duration = Duration::from_millis(100);
/// Compaction: at most one page a second is emptied into the other pages of
/// its size, when at most a quarter of its layers are used and the copy is
/// small. Without it, pages left nearly empty after textures are freed (a
/// teleport, a crowd leaving) would keep their memory.
const COMPACT_INTERVAL: Duration = Duration::from_secs(1);
const COMPACT_MAX_BYTES: u64 = 16 << 20;
/// Under memory pressure (`TextureTable::set_eager_compaction`) a page is
/// emptied this often, whatever its fill: at most 32 MB of GPU copies each
/// time, 640 MB a second, so the pages the lowered textures left are given
/// back within seconds without the copies weighing on the frames.
const COMPACT_EAGER_INTERVAL: Duration = Duration::from_millis(50);
/// Emptied pages are handed to the page thread one every this long (and
/// at least one, at most [`PAGES_DESTROYED_PER_FRAME`], a frame). Once the
/// bind group no longer holds a page, dropping it frees its video memory:
/// ~0.4 ms each on the thread that drops it. The pages a rebuild released
/// went together (1 to 4 ms in the frames where textures move to a finer
/// level), and the ~300 pages of a region left by teleport made one
/// submit of 18 to 50 ms. Paced, because the render thread meets the
/// page thread on the device's memory allocator at each queue write.
/// With the frames drawn by the render thread (render_thread.rs), the frame
/// in flight still holds the bind group of before the rebuild in its
/// packet: handles are reference counted, so a page handed to the page thread
/// meanwhile lives until that frame ends (it is then freed there, by the
/// render thread, never under a draw that reads it).
const PAGE_DESTROY_INTERVAL: Duration = Duration::from_millis(4);
const PAGES_DESTROYED_PER_FRAME: usize = 8;

/// Pages to hand to the page thread `since_last` after the previous ones.
fn pages_to_destroy(waiting: usize, since_last: Duration) -> usize {
    let due = (since_last.as_micros() / PAGE_DESTROY_INTERVAL.as_micros()) as usize;
    waiting.min(due.clamp(1, PAGES_DESTROYED_PER_FRAME))
}

/// A page made for the streamed uploads and not used after this long is
/// destroyed (the textures that asked for it were freed meanwhile).
const SPARE_TTL: Duration = Duration::from_secs(2);
/// A page asked from the page thread and not there after this long is late
/// (one takes about a millisecond): the driver is slow to hand out video
/// memory, usually because it is full. The uploads of that size keep
/// waiting for it; only a page thread that is gone hands the page back to
/// the caller (#4612, #4683: the main thread making it instead waited on
/// the same allocation, 175 s with NVIDIA's Linux driver, the window frozen).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);

/// What the pages are read and written for (COPY_SRC: compaction copies layers
/// between pages).
const PAGE_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING
    .union(wgpu::TextureUsages::COPY_DST)
    .union(wgpu::TextureUsages::COPY_SRC);

/// What holds the texels of a page, and the bytes that it takes of the card.
struct PageMemory {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bytes: u64,
}

/// A page created by the page thread, not in the table yet.
struct MadePage {
    key: PageKey,
    layers: u32,
    memory: PageMemory,
    /// Time its creation took on the page thread.
    ms: f32,
}

enum PageJob {
    Make { key: PageKey, layers: u32 },
    Destroy(PageMemory),
}

/// The page thread's answer to a `Make`: the page, or why video memory
/// could not hold it (the table then waits as if it had failed itself).
enum PageReply {
    Made(MadePage),
    Failed { key: PageKey, layers: u32, error: String },
}

/// Creates the pages of the streamed uploads and destroys the emptied ones
/// on a thread of its own (`aurora-pages`). Most pages are carved out of a
/// block of video memory the device already holds (a few µs), but the one
/// that needs a new block (128 then 256 MB each) waits for the driver to
/// allocate it, under the lock of the device's memory allocator: 1.0 to
/// 1.6 ms on the main thread in the streaming demo, at times 3 to 10 ms on
/// the grid with the video memory loaded. Smaller blocks
/// (`MemoryHints::Manual`, 64 MB) were tried and not kept: each costs less
/// (longest page creation 1.3 → 0.55 ms alone), but they come more often,
/// and in the viewer the render thread's `r_resources` step got longer at
/// worst (1.3 → 4.8 ms, median of 3 passes of the streaming demo; the
/// blocks of the staging memory of its queue writes shrink with them).
///
/// The render thread still meets the page thread on that lock (each of its
/// queue writes allocates a staging buffer), for the time of the block at
/// most; the main thread no longer does.
struct PageWorker {
    /// None when the thread could not start: pages are then created and
    /// dropped by the caller.
    tx: Option<std::sync::mpsc::Sender<PageJob>>,
    made: std::sync::mpsc::Receiver<PageReply>,
    /// The thread, to know whether a late page may still come.
    thread: Option<std::thread::JoinHandle<()>>,
    /// What the thread answers with, for the tests to answer in its place.
    #[cfg(test)]
    reply_tx: std::sync::mpsc::Sender<PageReply>,
}

// The worker owns a clone of the device. In tests it must drop that
// clone before the GPU lock is released and another test starts a device.
#[cfg(test)]
impl Drop for PageWorker {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl PageWorker {
    fn new(device: &wgpu::Device, integrated: bool) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<PageJob>();
        let (made_tx, made) = std::sync::mpsc::channel::<PageReply>();
        #[cfg(test)]
        let reply_tx = made_tx.clone();
        let device = device.clone();
        let spawned = std::thread::Builder::new().name("aurora-pages".into()).spawn(move || {
            for job in rx {
                // (the render thread can wait for it: frame_priority.rs)
                crate::frame_priority::apply();
                match job {
                    PageJob::Make { key, layers } => {
                        let t0 = Instant::now();
                        // (the table is gone: the page is dropped here)
                        let _ = made_tx.send(match make_page(&device, key, layers, integrated) {
                            Ok(memory) => PageReply::Made(MadePage {
                                key,
                                layers,
                                memory,
                                ms: t0.elapsed().as_secs_f32() * 1000.0,
                            }),
                            Err(error) => PageReply::Failed { key, layers, error },
                        });
                    }
                    PageJob::Destroy(page) => drop(page),
                }
            }
        });
        match spawned {
            Ok(thread) => PageWorker {
                tx: Some(tx),
                made,
                thread: Some(thread),
                #[cfg(test)]
                reply_tx,
            },
            Err(e) => {
                log::warn!("texture pages: page thread not started ({e}); pages are created and destroyed by the frame's threads");
                PageWorker {
                    tx: None,
                    made,
                    thread: None,
                    #[cfg(test)]
                    reply_tx,
                }
            }
        }
    }

    /// The thread runs: a page asked from it comes back, made or failed.
    fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Ask for a page; false when the thread is not there to make it.
    fn make(&self, key: PageKey, layers: u32) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(PageJob::Make { key, layers }).is_ok())
    }

    fn destroy(&self, page: PageMemory) {
        if let Some(tx) = &self.tx {
            // (a page that cannot be sent comes back in the error and is
            // dropped here)
            let _ = tx.send(PageJob::Destroy(page));
        }
    }
}

/// What to do about a page the streamed uploads wait for.
#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// Ask the page thread for it.
    Send,
    /// Already asked: wait.
    Wait,
    /// Asked more than `REQUEST_TIMEOUT` ago and not there yet; `first`
    /// the first time it is seen late (for the log).
    Late { first: bool },
}

/// Pages asked from the page thread and not received yet, one per size:
/// when each was asked, and whether it was seen late already; and the
/// sizes whose page the page thread could not make (video memory full),
/// with when it said so.
#[derive(Default)]
struct PageRequests {
    asked: HashMap<PageKey, (Instant, bool)>,
    failed: HashMap<PageKey, Instant>,
}

impl PageRequests {
    fn ask(&mut self, key: PageKey, now: Instant) -> Ask {
        // a page that could not be made is asked again after a while, as
        // often as the main thread used to try it (once per
        // `REQUEST_TIMEOUT`): the uploads of that size wait meanwhile
        if let Some(&at) = self.failed.get(&key) {
            if now.saturating_duration_since(at) < REQUEST_TIMEOUT {
                return Ask::Wait;
            }
            self.failed.remove(&key);
        }
        match self.asked.get_mut(&key) {
            None => {
                self.asked.insert(key, (now, false));
                Ask::Send
            }
            Some((since, _)) if now.saturating_duration_since(*since) < REQUEST_TIMEOUT => Ask::Wait,
            Some((_, late)) => Ask::Late {
                first: !std::mem::replace(late, true),
            },
        }
    }

    fn done(&mut self, key: PageKey) {
        self.asked.remove(&key);
    }

    /// The page thread could not make it: asked again `REQUEST_TIMEOUT`
    /// after `now`.
    fn failed(&mut self, key: PageKey, now: Instant) {
        self.asked.remove(&key);
        self.failed.insert(key, now);
    }
}

/// A page that took long to create (video memory under pressure?) is worth
/// a line: a hitch when the main thread created it, and on the page thread
/// the render thread may have waited for the allocator's lock meanwhile.
fn log_slow_page(key: PageKey, layers: u32, bytes: u64, ms: f32, by: &str) {
    if ms > 4.0 {
        log::info!(
            "texture page {}×{} ({} layers, {} MB) created in {ms:.1} ms by the {by}",
            key.width,
            key.height,
            layers,
            bytes >> 20
        );
    }
}

/// A page, or why video memory could not hold it.
fn make_page(device: &wgpu::Device, key: PageKey, layers: u32, integrated: bool) -> Result<PageMemory, String> {
    let desc = wgpu::TextureDescriptor {
        label: Some("texture page"),
        size: wgpu::Extent3d {
            width: key.width,
            height: key.height,
            depth_or_array_layers: layers,
        },
        mip_level_count: key.mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: key.format.wgpu(),
        usage: PAGE_USAGE,
        view_formats: &[],
    };
    // explicit: the default view of a one-layer texture would be D2
    let view = wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    };
    let (texture, view, bytes) = crate::gpu_alloc::try_sized_texture(device, &desc, &view, layers as u64 * key.layer_bytes(), integrated)?;
    Ok(PageMemory { texture, view, bytes })
}

const NO_SLOT: u32 = u32::MAX;

/// Mip level data, tightly packed RGBA8.
pub struct MipLevel<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

/// The streamer can give up its large RGBA levels after a successful
/// placement. Keep the small ones for UI previews and foliage detection.
enum RgbaChain<'a> {
    Borrowed(&'a [MipLevel<'a>]),
    Streamed(&'a mut [(u32, u32, Vec<u8>)], u32),
}

impl RgbaChain<'_> {
    fn key(&self, max_dim: u32) -> Option<PageKey> {
        match self {
            Self::Borrowed(mips) => page_key(mips, max_dim),
            Self::Streamed(mips, _) => chain_key(
                TexelFormat::Rgba8,
                mips.iter().map(|(w, h, data)| rgba_level(*w, *h, data)),
                max_dim,
            ),
        }
    }

    fn record(self, writes: &mut GpuWrites, texture: &wgpu::Texture, slot: u32, layer: u32, count: u32) {
        let dst = |mip, width, height| TexelDst {
            mip,
            x: 0,
            y: 0,
            layer,
            width,
            height,
        };
        match self {
            Self::Borrowed(levels) => {
                for (i, m) in levels.iter().take(count as usize).enumerate() {
                    writes.write_slot_texture(texture, dst(i as u32, m.width, m.height), m.data, slot);
                }
            }
            Self::Streamed(levels, keep_side) => {
                let last = levels.len().saturating_sub(1);
                for (i, (w, h, data)) in levels.iter_mut().take(count as usize).enumerate() {
                    let dst = dst(i as u32, *w, *h);
                    // A chain without a small level uses its last for foliage.
                    if (*w).max(*h) > keep_side && i != last {
                        writes.take_slot_texture(texture, dst, data, slot);
                    } else {
                        writes.write_slot_texture(texture, dst, data, slot);
                    }
                }
            }
        }
    }
}

/// What makes textures share a page: level-0 size, mip count and texel
/// format (RGBA8, or BC7 for the streamed textures that compress well).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PageKey {
    width: u32,
    height: u32,
    mips: u32,
    format: TexelFormat,
}

impl PageKey {
    /// Key of a regular chain of `levels` levels, as `chain_key` keeps it.
    fn of_chain(format: TexelFormat, width: u32, height: u32, levels: u32) -> Self {
        let mips = levels.min(32 - width.max(height).max(1).leading_zeros());
        PageKey {
            width,
            height,
            mips,
            format,
        }
    }

    /// Texels of one layer with its mip chain, in bytes.
    fn layer_bytes(&self) -> u64 {
        (0..self.mips)
            .map(|i| self.format.level_bytes(level_dim(self.width, i), level_dim(self.height, i)))
            .sum()
    }
}

fn level_dim(size: u32, level: u32) -> u32 {
    size.checked_shr(level).unwrap_or(0).max(1)
}

fn rgba_level(w: u32, h: u32, data: &[u8]) -> (u32, u32, bool) {
    (w, h, u64::from(w) * u64::from(h) <= (data.len() / 4) as u64)
}

/// Page key of a mip chain: level 0 must be valid and fit the device; only
/// the levels that form a chain from it are kept (each half the previous,
/// data long enough), as the standalone textures did. A short level 0 is
/// refused: in a shared page its layer would show the previous texels.
fn page_key(mips: &[MipLevel], max_dim: u32) -> Option<PageKey> {
    chain_key(
        TexelFormat::Rgba8,
        mips.iter().map(|m| rgba_level(m.width, m.height, m.data)),
        max_dim,
    )
}

/// Page key of a chain given as (width, height, data complete) per level.
fn chain_key(format: TexelFormat, mut levels: impl Iterator<Item = (u32, u32, bool)>, max_dim: u32) -> Option<PageKey> {
    let (w, h, complete) = levels.next()?;
    if w == 0 || h == 0 || w > max_dim || h > max_dim || !complete || !format.fits(w, h) {
        return None;
    }
    // a longer chain is invalid for the device (1×1 is the last level)
    let max_levels = 32 - w.max(h).leading_zeros();
    let count = 1 + levels
        .zip(1..max_levels)
        .take_while(|&((lw, lh, complete), i)| lw == level_dim(w, i) && lh == level_dim(h, i) && complete)
        .count() as u32;
    Some(PageKey {
        width: w,
        height: h,
        mips: count,
        format,
    })
}

/// Page key of a texture once its `levels` finest levels are dropped: level
/// `levels` becomes level 0 and the rest of the chain follows. None when
/// nothing would be dropped or nothing would be left, or when the level
/// that would come first is not made of whole blocks (a BC7 page cannot
/// start there: the texture keeps its size).
fn shrunk_key(key: PageKey, levels: u32) -> Option<PageKey> {
    let (width, height) = (level_dim(key.width, levels), level_dim(key.height, levels));
    (levels > 0 && levels < key.mips && key.format.fits(width, height)).then_some(PageKey {
        width,
        height,
        mips: key.mips - levels,
        format: key.format,
    })
}

fn pack(page: u32, layer: u32) -> u32 {
    debug_assert!(page < MAX_PAGES && layer < 1 << LAYER_BITS);
    (page << LAYER_BITS) | layer
}

#[cfg(test)]
fn unpack(loc: u32) -> (u32, u32) {
    (loc >> LAYER_BITS, loc & ((1 << LAYER_BITS) - 1))
}

/// Whether to have the next page of a size made while an upload takes one
/// of its `free` layers (`spare`: those of the spare page, used once the
/// others are full): when the `queued` uploads behind it need more layers
/// than will be left, and no spare page will be.
fn wants_spare(free: u32, spare: u32, queued: u32) -> bool {
    let spare_left = if free > 0 { spare } else { 0 };
    spare_left == 0 && queued > (free + spare).saturating_sub(1)
}

/// Whether to have a page of a size made ahead of the `queued` uploads that
/// will each take a layer of it, before the first of them goes (`free` and
/// `spare` as in [`wants_spare`]). While the memory `recovers`, only when
/// there is no layer for any of them.
fn wants_page(free: u32, spare: u32, queued: u32, recovers: bool) -> bool {
    // the first takes a layer, the others are behind it
    let Some(behind) = queued.checked_sub(1) else {
        return false;
    };
    free + spare == 0 || !recovers && wants_spare(free, spare, behind)
}

/// Grow with demand while there is room, from a page of `first` bytes. When
/// video memory runs out, a 32 MB page may never fit again even though the
/// next few layers would.
fn page_layers(layer_bytes: u64, allocated: u64, max_layers: u32, (first, growth_limit): (u64, u64)) -> u32 {
    let target = (allocated / 2).clamp(first, PAGE_MAX_BYTES).min(growth_limit);
    (target / layer_bytes.max(1)).clamp(1, max_layers.max(1) as u64) as u32
}

/// The page to take a layer from, among (page, used, layers) of one size:
/// the fullest one with room, so the emptier ones drain and get dropped.
fn pick_page(pages: impl Iterator<Item = (u32, u32, u32)>) -> Option<u32> {
    pages
        .filter(|&(_, used, len)| used < len)
        .max_by_key(|&(page, used, _)| (used, Reverse(page)))
        .map(|(page, _, _)| page)
}

/// The page to empty into the others of its size, among (page, used,
/// layers): sparse (at most a quarter used), small enough to copy, and
/// fitting in the free layers of the others. Page 0 holds the reserved slots
/// and never moves.
///
/// `eager` (memory pressure): any page that fits in the others, up to a
/// whole page to copy. Textures lowered to give memory back leave their
/// layers one here, one there: without it the pages they were in would stay
/// allocated, half empty, while smaller ones are created.
fn compaction_pick(pages: &[(u32, u32, u32)], layer_bytes: u64, eager: bool) -> Option<(u32, u32)> {
    let free: u32 = pages.iter().map(|&(_, used, len)| len - used).sum();
    let max_bytes = if eager { PAGE_MAX_BYTES } else { COMPACT_MAX_BYTES };
    pages
        .iter()
        .filter(|&&(page, used, len)| {
            page != 0 && (eager || used * 4 <= len) && used as u64 * layer_bytes <= max_bytes && used <= free - (len - used)
        })
        .min_by_key(|&&(page, used, _)| (used, page))
        .map(|&(page, used, _)| (page, used))
}

/// Free layers of a page, lowest first.
struct LayerAlloc {
    len: u32,
    /// Layers below this were handed out at least once.
    next: u32,
    freed: BinaryHeap<Reverse<u32>>,
}

impl LayerAlloc {
    fn new(len: u32) -> Self {
        Self {
            len,
            next: 0,
            freed: BinaryHeap::new(),
        }
    }

    fn alloc(&mut self) -> Option<u32> {
        if let Some(Reverse(layer)) = self.freed.pop() {
            return Some(layer);
        }
        (self.next < self.len).then(|| {
            self.next += 1;
            self.next - 1
        })
    }

    fn free(&mut self, layer: u32) {
        debug_assert!(layer < self.next);
        self.freed.push(Reverse(layer));
    }

    fn used(&self) -> u32 {
        self.next - self.freed.len() as u32
    }
}

struct Page {
    key: PageKey,
    memory: PageMemory,
    layers: LayerAlloc,
    /// Slot of each layer (`NO_SLOT` when free), to move them on compaction.
    owners: Vec<u32>,
}

struct Slot {
    key: PageKey,
    page: u32,
    layer: u32,
    /// Shows the shared placeholder layer: the slot owns no layer yet.
    shared: bool,
    /// Taken from the store's counter whenever the slot's texels are
    /// written ([`PageStore::stamp`]): a reader that cached something made
    /// from them tells a same-size reload from no change.
    revision: AtomicU64,
    /// Stamped when the slot's layer was last written whole by a write that
    /// gave it the layer (`create`, `target`) or that cannot be lost (a
    /// staged chain): a write into part of the layer, or one made in place
    /// that may be lost too, leaves it ([`Fresh::placed`]).
    placed: u64,
    /// The reserved slot it shows while it has no texels of its own: the
    /// loading placeholder, what stands in for the map that it is read as
    /// ([`ReadAs::stand_in`]), or the flat normal of a derived normal
    /// (`create_shared`). Kept through every layer it is given.
    origin: u32,
}

/// A slot given a layer of its own by a journal write (`create`, a
/// `replace` of another size): until the frame that carries the write is
/// answered, the layer may still hold what an earlier texture left there,
/// should the write not be made (write_staging.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fresh {
    slot: u32,
    /// The slot's [`Slot::placed`] once written: one given another layer
    /// since, written whole by a staged chain, freed or handed out again is
    /// left alone. Writes made into the layer since do not count: they may
    /// be lost as well, or cover part of it (a media frame's dirty rect).
    placed: u64,
    /// The reserved slot it shows if the write is lost: the one it showed
    /// before (the loading placeholder, the flat normal of a derived normal…),
    /// or its [`Slot::origin`] if it showed none or is read as another map since.
    back: u32,
}

/// Frames sent and not answered that keep their fresh slots: more are
/// never in flight; one never answered does not keep its own.
const FRESH_FRAMES: usize = 8;

/// Slots, pages and the CPU copy of the location buffer (no bind group).
struct PageStore {
    slots: Vec<Option<Slot>>,
    /// Free slots, lowest first.
    free_slots: BinaryHeap<Reverse<u32>>,
    capacity: u32,
    pages: Vec<Option<Page>>,
    /// Free page indices, lowest first (keeps the bound array short).
    free_pages: BinaryHeap<Reverse<u32>>,
    /// Live pages of each size.
    by_key: HashMap<PageKey, Vec<u32>>,
    page_capacity: u32,
    max_layers: u32,
    max_dim: u32,
    /// The device has BC texture compression: BC7 chains are accepted.
    bc7: bool,
    /// Location of each slot, uploaded by range in `TextureTable::maintain`.
    loc: Vec<u32>,
    loc_dirty: Option<(usize, usize)>,
    /// Last revision handed out ([`Slot::revision`]).
    stamps: AtomicU64,
    /// What a texture of each size takes of the card.
    costs: &'static TextureCosts,
    /// Bytes that the live textures take of the card, and that the pages do.
    bytes: u64,
    live: u32,
    page_bytes: u64,
    /// A page was created (the bind group must include it before the next
    /// draw) / dropped / a layer freed (compaction may apply).
    created: bool,
    dropped: bool,
    freed: bool,
    /// Memory pressure: compaction takes any page that fits in the others
    /// (`compaction_pick`).
    eager: bool,
    /// During recovery, the streamer's page budget after scenery reserve.
    recovery_target: Option<u64>,
    warned_full: bool,
    /// A page could not be made (video memory full): when to try again.
    page_backoff: crate::gpu_alloc::Backoff,
    page_failures: u64,
    /// A page lacked video memory or a free binding. Both are retryable.
    refused_for_memory: bool,
    /// Pages created so far, by whom and in how long (AURORA_PROFILE).
    made: PagesMade,
    /// Video memory work since the frame's last [`TextureTable::take_work`]
    /// (AURORA_PROFILE): the texture fields of it.
    work: crate::types::MemoryWork,
    /// Pages the page thread made, waiting for the first texture of their
    /// size (with when they arrived).
    spares: Vec<(MadePage, Instant)>,
    /// Emptied pages the current bind group may still hold: taken by
    /// `TextureTable::maintain` once it is rebuilt.
    retired: Vec<PageMemory>,
    integrated: bool,
    /// Bytes of the first page of a size.
    first_page: u64,
    /// The slots given a layer of their own by this frame's journal
    /// ([`Fresh`]), and those of the frames sent, by frame index
    /// (`TextureTable::writes_sent`, `TextureTable::lost_in_frame`).
    fresh: Vec<Fresh>,
    fresh_sent: VecDeque<(u64, Vec<Fresh>)>,
}

/// Pages created since the start: by the caller (the main thread) and by
/// the page thread, with the time they took there.
#[derive(Debug, Default, Clone, Copy)]
pub struct PagesMade {
    pub inline: u32,
    pub inline_ms: f32,
    pub threaded: u32,
    pub threaded_ms: f32,
    /// The longest one on the page thread.
    pub threaded_max_ms: f32,
    /// Made by the page thread and destroyed unused (`SPARE_TTL`).
    pub unused: u32,
}

impl PageStore {
    #[cfg(test)]
    fn new(capacity: u32, page_capacity: u32, max_layers: u32, max_dim: u32) -> Self {
        Self::new_with_integrated(capacity, page_capacity, max_layers, max_dim, false)
    }

    fn new_with_integrated(capacity: u32, page_capacity: u32, max_layers: u32, max_dim: u32, integrated: bool) -> Self {
        Self {
            // (room for the slots the table held before #2822, as then:
            // past them it grows, a few times at most)
            slots: Vec::with_capacity(capacity.min(1 << 16) as usize),
            free_slots: BinaryHeap::new(),
            capacity,
            pages: Vec::new(),
            free_pages: BinaryHeap::new(),
            by_key: HashMap::new(),
            page_capacity,
            max_layers,
            max_dim,
            bc7: false,
            loc: vec![WHITE_LOC; capacity as usize],
            loc_dirty: None,
            stamps: AtomicU64::new(0),
            costs: &TEXELS,
            bytes: 0,
            live: 0,
            page_bytes: 0,
            created: false,
            dropped: false,
            freed: false,
            eager: false,
            recovery_target: None,
            warned_full: false,
            page_backoff: Default::default(),
            page_failures: 0,
            refused_for_memory: false,
            made: PagesMade::default(),
            work: Default::default(),
            spares: Vec::new(),
            retired: Vec::new(),
            integrated,
            first_page: PAGE_FIRST_BYTES,
            fresh: Vec::new(),
            fresh_sent: VecDeque::new(),
        }
    }

    fn page(&self, page: u32) -> Option<&Page> {
        self.pages.get(page as usize)?.as_ref()
    }

    /// Mirror `rez_still_grey` in object.wgsl. A slot can share the
    /// loading texel regardless of its index, including after reuse.
    fn ready_for_blend(&self, slot: u32) -> bool {
        self.loc
            .get(slot as usize)
            .zip(self.loc.get(PLACEHOLDER as usize))
            .is_some_and(|(base, grey)| base != grey)
    }

    fn set_loc(&mut self, slot: u32, loc: u32) {
        let i = slot as usize;
        if let Some(l) = self.loc.get_mut(i) {
            *l = loc;
            self.loc_dirty = Some(match self.loc_dirty {
                Some((lo, hi)) => (lo.min(i), hi.max(i + 1)),
                None => (i, i + 1),
            });
        }
    }

    /// A free layer for `slot` in an existing page of that size (not
    /// `exclude`).
    fn find_layer(&mut self, key: PageKey, slot: u32, exclude: Option<u32>) -> Option<(u32, u32)> {
        let ids = self.by_key.get(&key)?;
        let page = pick_page(
            ids.iter()
                .filter(|&&p| Some(p) != exclude)
                .filter_map(|&p| self.page(p).map(|pg| (p, pg.layers.used(), pg.layers.len))),
        )?;
        let pg = self.pages.get_mut(page as usize)?.as_mut()?;
        let layer = pg.layers.alloc()?;
        pg.owners[layer as usize] = slot;
        Some((page, layer))
    }

    /// A layer for `slot`, in a new page if those of that size are full.
    fn place(&mut self, device: &wgpu::Device, key: PageKey, slot: u32) -> Option<(u32, u32)> {
        if let Some(found) = self.find_layer(key, slot, None) {
            return Some(found);
        }
        self.new_page(device, key)?;
        self.find_layer(key, slot, None)
    }

    /// Whether a page can still be added to the table.
    fn has_page_room(&self) -> bool {
        !self.free_pages.is_empty() || (self.pages.len() as u32) < self.page_capacity
    }

    /// First pages of `SMALL_CARD_FIRST_BYTES`.
    fn start_small(&mut self) {
        if self.page_capacity >= SMALL_PAGES_MIN {
            self.first_page = SMALL_CARD_FIRST_BYTES;
        }
    }

    /// Keep recovery pages small until half the bindings are in use.
    /// Then let common sizes grow up to their share of the remaining
    /// bytes. A first page is still needed for reductions to free memory.
    fn page_growth_limit(&self) -> u64 {
        let free = self.page_capacity - (self.pages.len() - self.free_pages.len()) as u32;
        let Some(target) = self.recovery_target else {
            return if self.first_page == SMALL_CARD_FIRST_BYTES && free > self.page_capacity / 2 {
                SMALL_CARD_GROWTH_BYTES
            } else {
                PAGE_MAX_BYTES
            };
        };
        if free > self.page_capacity / 2 {
            PAGE_FIRST_BYTES
        } else {
            PAGE_FIRST_BYTES.max(target.saturating_sub(self.page_bytes) / u64::from(free.max(1)))
        }
    }

    /// Bytes that a layer of this size takes of the card.
    fn takes(&self, key: PageKey) -> u64 {
        let whole = key.mips == 32 - key.width.max(key.height).leading_zeros();
        if whole {
            self.costs.chain(key.format, key.width, key.height)
        } else {
            key.layer_bytes()
        }
    }

    /// Layers of the next page of a size, from what its pages already take
    /// (the spare one included).
    fn next_page_layers(&self, key: PageKey) -> u32 {
        let pages = self
            .by_key
            .get(&key)
            .into_iter()
            .flatten()
            .filter_map(|&p| self.page(p))
            .map(|p| p.memory.bytes);
        let spares = self.spares.iter().filter(|(p, _)| p.key == key).map(|(p, _)| p.memory.bytes);
        let allocated = pages.chain(spares).sum();
        page_layers(
            self.takes(key),
            allocated,
            self.max_layers,
            (self.first_page, self.page_growth_limit()),
        )
    }

    /// Free layers in the pages of a size.
    fn free_layers(&self, key: PageKey) -> u32 {
        self.by_key.get(&key).map_or(0, |ids| {
            ids.iter()
                .filter_map(|&p| self.page(p))
                .map(|p| p.layers.len - p.layers.used())
                .sum()
        })
    }

    /// Layers of the spare pages of a size.
    fn spare_layers(&self, key: PageKey) -> u32 {
        self.spares.iter().filter(|(p, _)| p.key == key).map(|(p, _)| p.layers).sum()
    }

    /// Whether `slot` has a layer of that size of its own (new texels of
    /// that size overwrite it in place).
    fn holds(&self, slot: u32, key: PageKey) -> bool {
        self.slots
            .get(slot as usize)
            .and_then(Option::as_ref)
            .is_some_and(|s| s.key == key && !s.shared)
    }

    /// A page from the page thread: kept until a texture of its size needs
    /// a layer (`new_page`).
    fn add_spare(&mut self, page: MadePage) {
        self.made.threaded += 1;
        self.made.threaded_ms += page.ms;
        self.made.threaded_max_ms = self.made.threaded_max_ms.max(page.ms);
        log_slow_page(page.key, page.layers, page.memory.bytes, page.ms, "page thread");
        self.spares.push((page, Instant::now()));
    }

    /// The spare pages no texture took in `SPARE_TTL` (no bind group ever
    /// held them: they can be destroyed at once).
    fn expired_spares(&mut self, now: Instant) -> Vec<PageMemory> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.spares.len() {
            if now.saturating_duration_since(self.spares[i].1) >= SPARE_TTL {
                let (page, _) = self.spares.swap_remove(i);
                out.push(page.memory);
                self.made.unused += 1;
            } else {
                i += 1;
            }
        }
        out
    }

    /// A page video memory could not hold, made here or by the page thread.
    /// The wait before the caller tries a page itself again (`new_page`,
    /// `page_backoff`) lengthens only for a failure once it was due: the
    /// page thread's own tries, one per `REQUEST_TIMEOUT` while a shortage
    /// lasts, would otherwise push it back for good. Logged once per wait.
    fn page_failed(&mut self, key: PageKey, layers: u32, error: &str, now: Instant) {
        self.page_failures = self.page_failures.saturating_add(1);
        if !self.page_backoff.waiting() {
            log::warn!(
                "texture page {}×{} ({} MB) not made ({error}): video memory is full, the textures that need it wait",
                key.width,
                key.height,
                (layers as u64 * self.takes(key)) >> 20
            );
        }
        self.page_backoff.failed_try(now);
    }

    /// A new page of that size in the table: the spare one the page thread
    /// made if there is one, else created here.
    fn new_page(&mut self, device: &wgpu::Device, key: PageKey) -> Option<u32> {
        // (no room in the table: nothing is made, rather than a page made
        // in video memory then dropped, at each texture that asks again)
        if !self.has_page_room() {
            // Compaction or eviction may release a binding later. Keep
            // this upload retryable without reporting a driver failure.
            self.refused_for_memory = true;
            if !std::mem::replace(&mut self.warned_full, true) {
                log::warn!("texture pages: all {} page slots in use", self.page_capacity);
            }
            return None;
        }
        let spare = self.spares.iter().position(|(p, _)| p.key == key);
        let made = match spare {
            Some(_) => None,
            None => {
                // a page video memory could not hold is not installed (an
                // invalid texture failed every upload into it): the
                // texture waits, and the page is asked again a little later
                let now = Instant::now();
                if !self.page_backoff.ready(now) {
                    self.refused_for_memory = true;
                    return None;
                }
                let layers = self.next_page_layers(key);
                let t0 = Instant::now();
                match make_page(device, key, layers, self.integrated) {
                    Ok(memory) => {
                        self.page_backoff.succeeded();
                        let ms = t0.elapsed().as_secs_f32() * 1000.0;
                        self.made.inline += 1;
                        self.made.inline_ms += ms;
                        log_slow_page(key, layers, memory.bytes, ms, "main thread");
                        Some((layers, memory))
                    }
                    Err(e) => {
                        self.page_failed(key, layers, &e, now);
                        self.refused_for_memory = true;
                        return None;
                    }
                }
            }
        };
        let index = match self.free_pages.pop() {
            Some(Reverse(i)) => i,
            None => {
                // has_page_room checked above, before making the page.
                debug_assert!((self.pages.len() as u32) < self.page_capacity);
                self.pages.push(None);
                (self.pages.len() - 1) as u32
            }
        };
        let (layers, memory) = match (spare, made) {
            (_, Some(made)) => made,
            (Some(at), None) => {
                let (page, _) = self.spares.swap_remove(at);
                (page.layers, page.memory)
            }
            (None, None) => return None,
        };
        self.page_bytes += memory.bytes;
        self.work.pages_new += 1;
        self.work.pages_new_bytes += memory.bytes;
        self.pages[index as usize] = Some(Page {
            key,
            memory,
            layers: LayerAlloc::new(layers),
            owners: vec![NO_SLOT; layers as usize],
        });
        self.by_key.entry(key).or_default().push(index);
        self.created = true;
        Some(index)
    }

    /// Free a layer; an empty page is dropped (not destroyed: the current
    /// bind group may still reference it until rebuilt, and it is then
    /// destroyed with a few others per frame).
    fn release(&mut self, page: u32, layer: u32) {
        let Some(Some(p)) = self.pages.get_mut(page as usize) else {
            return;
        };
        if let Some(o) = p.owners.get_mut(layer as usize) {
            *o = NO_SLOT;
        }
        p.layers.free(layer);
        if p.layers.used() > 0 || page == 0 {
            self.freed = true;
            return;
        }
        let key = p.key;
        if let Some(p) = self.pages[page as usize].take() {
            self.page_bytes = self.page_bytes.saturating_sub(p.memory.bytes);
            self.retired.push(p.memory);
        }
        if let Some(ids) = self.by_key.get_mut(&key) {
            ids.retain(|&i| i != page);
            if ids.is_empty() {
                self.by_key.remove(&key);
            }
        }
        self.free_pages.push(Reverse(page));
        self.dropped = true;
    }

    /// A new revision number (never 0).
    fn stamp(&self) -> u64 {
        self.stamps.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// `slot`'s texels were written: a new revision.
    fn touch(&self, slot: u32) {
        if let Some(Some(s)) = self.slots.get(slot as usize) {
            s.revision.store(self.stamp(), Ordering::Relaxed);
        }
    }

    fn upload(&self, writes: &mut GpuWrites, slot: u32, page: u32, layer: u32, mips: &[MipLevel], count: u32) {
        if let Some(p) = self.page(page) {
            RgbaChain::Borrowed(mips).record(writes, &p.memory.texture, slot, layer, count);
        }
    }

    fn create(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, mips: &[MipLevel]) -> Option<u32> {
        self.refused_for_memory = false;
        let key = page_key(mips, self.max_dim)?;
        let slot = match self.free_slots.pop() {
            Some(Reverse(s)) => s,
            None => {
                if self.slots.len() as u32 >= self.capacity {
                    return None;
                }
                self.slots.push(None);
                (self.slots.len() - 1) as u32
            }
        };
        let Some((page, layer)) = self.place(device, key, slot) else {
            self.free_slots.push(Reverse(slot));
            return None;
        };
        self.upload(writes, slot, page, layer, mips, key.mips);
        let revision = self.stamp();
        self.slots[slot as usize] = Some(Slot {
            key,
            page,
            layer,
            shared: false,
            revision: AtomicU64::new(revision),
            placed: revision,
            origin: PLACEHOLDER,
        });
        self.fresh.push(Fresh {
            slot,
            placed: revision,
            back: PLACEHOLDER,
        });
        self.bytes += self.takes(key);
        self.live += 1;
        self.set_loc(slot, pack(page, layer));
        Some(slot)
    }

    /// A slot showing the shared placeholder layer until its first texels
    /// arrive (`replace` / `replace_staged`): nothing is written and no
    /// layer is taken.
    fn create_placeholder(&mut self) -> Option<u32> {
        self.create_shared(PLACEHOLDER)
    }

    /// A slot that shows this reserved texture until its first texels. It
    /// takes no layer.
    fn create_shared(&mut self, reserved: u32) -> Option<u32> {
        let (key, page, layer) = self
            .slots
            .get(reserved as usize)
            .and_then(Option::as_ref)
            .map(|s| (s.key, s.page, s.layer))?;
        let slot = match self.free_slots.pop() {
            Some(Reverse(s)) => s,
            None => {
                if self.slots.len() as u32 >= self.capacity {
                    return None;
                }
                self.slots.push(None);
                (self.slots.len() - 1) as u32
            }
        };
        let stamp = self.stamp();
        self.slots[slot as usize] = Some(Slot {
            key,
            page,
            layer,
            shared: true,
            revision: AtomicU64::new(stamp),
            placed: stamp,
            origin: reserved,
        });
        self.live += 1;
        self.set_loc(slot, pack(page, layer));
        Some(slot)
    }

    /// The slot shows its reserved slot again (what stands in for the map it
    /// is read as), whatever it showed, and gives back the layer it had, as
    /// `free` does. It stays its owner's, whose next
    /// texels replace it. False for a reserved slot or a free one.
    fn show_loading(&mut self, slot: u32) -> bool {
        if slot < RESERVED {
            return false;
        }
        let Some(back) = self.slots.get(slot as usize).and_then(Option::as_ref).map(|s| s.origin) else {
            return false;
        };
        let Some((key, page, layer)) = self
            .slots
            .get(back as usize)
            .and_then(Option::as_ref)
            .map(|s| (s.key, s.page, s.layer))
        else {
            return false;
        };
        let stamp = self.stamp();
        let shown = Slot {
            key,
            page,
            layer,
            shared: true,
            revision: AtomicU64::new(stamp),
            placed: stamp,
            origin: back,
        };
        let Some(old) = self.slots.get_mut(slot as usize).and_then(|s| s.replace(shown)) else {
            return false;
        };
        if !old.shared {
            self.release(old.page, old.layer);
            self.bytes = self.bytes.saturating_sub(self.takes(old.key));
        }
        self.set_loc(slot, pack(page, layer));
        true
    }

    /// A slot without texels of its own, whatever stands in for them, shows
    /// the missing grey ([`MISSING`]) instead; its first texels, if they ever
    /// come, replace it. False for any other slot, and for a reserved one.
    fn show_missing(&mut self, slot: u32) -> bool {
        self.show_shared(slot, MISSING, None)
    }

    /// A slot without texels of its own shows this reserved texture from now
    /// on: false for any other. `origin`: what the slot shows again once the
    /// texels it has are lost, when that changes too.
    fn show_shared(&mut self, slot: u32, reserved: u32, origin: Option<u32>) -> bool {
        let Some((key, page, layer)) = self
            .slots
            .get(reserved as usize)
            .and_then(Option::as_ref)
            .map(|s| (s.key, s.page, s.layer))
        else {
            return false;
        };
        if slot < RESERVED {
            return false;
        }
        let stamp = self.stamp();
        let Some(Some(s)) = self.slots.get_mut(slot as usize) else {
            return false;
        };
        s.origin = origin.unwrap_or(s.origin);
        if !s.shared {
            // (what it goes back to if the write of its texels is lost, too)
            if let Some(origin) = origin {
                let sent = self.fresh_sent.iter_mut().flat_map(|(_, fresh)| fresh);
                for f in self.fresh.iter_mut().chain(sent).filter(|f| f.slot == slot) {
                    f.back = origin;
                }
            }
            return false;
        }
        *s = Slot {
            key,
            page,
            layer,
            shared: true,
            revision: AtomicU64::new(stamp),
            placed: stamp,
            origin: s.origin,
        };
        self.set_loc(slot, pack(page, layer));
        true
    }

    fn replace(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, slot: u32, mips: &[MipLevel]) -> bool {
        self.replace_rgba(device, writes, slot, RgbaChain::Borrowed(mips))
    }

    fn replace_rgba(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, slot: u32, mips: RgbaChain<'_>) -> bool {
        self.refused_for_memory = false;
        let Some(key) = mips.key(self.max_dim) else {
            return false;
        };
        let Some((page, layer, back)) = self.target(device, slot, key) else {
            return false;
        };
        let Some(p) = self.page(page) else {
            return false;
        };
        mips.record(writes, &p.memory.texture, slot, layer, key.mips);
        self.touch(slot);
        if let Some(back) = back
            && let Some(Some(s)) = self.slots.get(slot as usize)
        {
            let placed = s.placed;
            self.fresh.push(Fresh { slot, placed, back });
        }
        true
    }

    /// Like `replace`, from a mip chain staged by a background job: the
    /// copies are recorded in the frame's upload encoder.
    fn replace_staged(&mut self, device: &wgpu::Device, uploads: &mut UploadQueue, slot: u32, staged: &StagedTexture) -> bool {
        self.refused_for_memory = false;
        if staged.format == TexelFormat::Bc7 && !self.bc7 {
            return false;
        }
        let Some(key) = chain_key(staged.format, staged.levels.iter().map(|l| (l.width, l.height, true)), self.max_dim) else {
            return false;
        };
        // (its copies are not the journal's: never refused, never fresh)
        let Some((page, layer, _)) = self.target(device, slot, key) else {
            return false;
        };
        let Some(p) = self.page(page) else {
            return false;
        };
        uploads.copy_to_layer(device, staged, &p.memory.texture, layer, key.mips);
        self.touch(slot);
        self.written_whole(slot);
        true
    }

    /// `slot`'s layer was written whole by copies that cannot be lost (a
    /// staged chain): a journal write into it still waiting for its frame's
    /// answer no longer takes it back to its reserved slot if lost.
    fn written_whole(&mut self, slot: u32) {
        let stamp = self.stamp();
        if let Some(Some(s)) = self.slots.get_mut(slot as usize) {
            s.placed = stamp;
        }
    }

    /// The layer that receives `slot`'s new texels of size `key`. Same size:
    /// the slot's layer, overwritten in place (the write is replayed with
    /// this frame: the frames before it keep the old texels). Another size (higher
    /// resolution): a layer of a page of the new size, then the old layer
    /// is freed. With a new layer, the reserved slot the slot showed
    /// before, or for a slot that had texels of its own, the one it shows
    /// while it has none ([`Fresh::back`], [`Slot::origin`]).
    fn target(&mut self, device: &wgpu::Device, slot: u32, key: PageKey) -> Option<(u32, u32, Option<u32>)> {
        if slot < RESERVED || slot as usize >= self.slots.len() {
            return None;
        }
        if let Some(s) = &self.slots[slot as usize]
            && s.key == key
            && !s.shared
        {
            return Some((s.page, s.layer, None));
        }
        let origin = self.slots[slot as usize].as_ref().map_or(PLACEHOLDER, |s| s.origin);
        let (page, layer) = self.place(device, key, slot)?;
        let stamp = self.stamp();
        let back = match self.slots[slot as usize].replace(Slot {
            key,
            page,
            layer,
            shared: false,
            revision: AtomicU64::new(stamp),
            placed: stamp,
            origin,
        }) {
            // (the placeholder layer stays: other slots show it)
            Some(old) if old.shared => self.reserved_at(old.page, old.layer),
            Some(old) => {
                self.release(old.page, old.layer);
                self.bytes = self.bytes.saturating_sub(self.takes(old.key));
                old.origin
            }
            None => {
                // a freed slot filled again: no longer free
                self.free_slots.retain(|r| r.0 != slot);
                self.live += 1;
                PLACEHOLDER
            }
        };
        self.bytes += self.takes(key);
        self.set_loc(slot, pack(page, layer));
        Some((page, layer, Some(back)))
    }

    /// The reserved slot whose layer this is (the loading placeholder if
    /// none is).
    fn reserved_at(&self, page: u32, layer: u32) -> u32 {
        self.page(page)
            .and_then(|p| p.owners.get(layer as usize).copied())
            .filter(|&s| s < RESERVED)
            .unwrap_or(PLACEHOLDER)
    }

    /// This frame's journal leaves for the render thread as frame `index`:
    /// its fresh slots wait for the frame's answer.
    fn writes_sent(&mut self, index: u64) {
        if self.fresh.is_empty() {
            return;
        }
        while self.fresh_sent.len() >= FRESH_FRAMES {
            self.fresh_sent.pop_front();
        }
        self.fresh_sent.push_back((index, std::mem::take(&mut self.fresh)));
    }

    /// Whether the write that gave `slot` its layer waits for the answer of
    /// its frame: until then it may still be lost (`lost_in_frame`).
    fn unanswered(&self, slot: u32) -> bool {
        let Some(placed) = self.slots.get(slot as usize).and_then(Option::as_ref).map(|s| s.placed) else {
            return false;
        };
        let sent = self.fresh_sent.iter().flat_map(|(_, fresh)| fresh);
        self.fresh.iter().chain(sent).any(|f| f.slot == slot && f.placed == placed)
    }

    /// Once a frame is answered (`lost_in_frame`), of the slots it could not
    /// write those still to be sent again: one written whole into a new
    /// layer by a later frame lost only what it held before (freed and
    /// handed out again, or replaced).
    fn still_lost(&self, lost: &mut Vec<u32>) {
        lost.retain(|&slot| !self.unanswered(slot));
    }

    /// The answer of frame `index`, with the slots whose texels it could
    /// not write (`lost`): each of them given a layer of its own by that
    /// frame shows its reserved slot again ([`Fresh::back`]), not what
    /// an earlier texture left in the layer, and the layer is freed. The
    /// frames up to it are answered. Returns how many went back.
    fn lost_in_frame(&mut self, index: u64, lost: &[u32]) -> usize {
        let mut back = 0;
        while self.fresh_sent.front().is_some_and(|(i, _)| *i <= index) {
            let Some((i, fresh)) = self.fresh_sent.pop_front() else {
                break;
            };
            if i != index || lost.is_empty() {
                continue;
            }
            let lost: HashSet<u32> = lost.iter().copied().collect();
            for f in fresh {
                if lost.contains(&f.slot) && self.show_back(f) {
                    back += 1;
                }
            }
        }
        back
    }

    /// `f.slot` shows its reserved slot again (`lost_in_frame`), the layer
    /// of its own freed, as `target` frees one; its owner sends its texels
    /// again into a new one. False when the slot moved on since (another
    /// layer, written whole by a staged chain, freed, handed out again) or
    /// is reserved. Writes made into the layer since do not keep it: in a
    /// frame after this one (the render thread answers a frame late) they
    /// may be lost as well, or cover part of it, and those still waiting
    /// land in the freed layer before any write of its next owner, which
    /// writes it whole; a texture whose later write did land shows the
    /// reserved slot until its owner sends it again.
    fn show_back(&mut self, f: Fresh) -> bool {
        if f.slot < RESERVED || f.back >= RESERVED {
            return false;
        }
        let Some((key, page, layer)) = self
            .slots
            .get(f.back as usize)
            .and_then(Option::as_ref)
            .map(|s| (s.key, s.page, s.layer))
        else {
            return false;
        };
        let stamp = self.stamp();
        let Some(Some(s)) = self.slots.get_mut(f.slot as usize) else {
            return false;
        };
        if s.shared || s.placed != f.placed {
            return false;
        }
        let origin = s.origin;
        let old = std::mem::replace(
            s,
            Slot {
                key,
                page,
                layer,
                shared: true,
                revision: AtomicU64::new(stamp),
                placed: stamp,
                origin,
            },
        );
        self.release(old.page, old.layer);
        self.bytes = self.bytes.saturating_sub(self.takes(old.key));
        self.set_loc(f.slot, pack(page, layer));
        true
    }

    /// Whether new texels of this size for `slot` would need a new page
    /// (none of that size has a free layer, and the slot is not already of
    /// that size). `levels`: length of the mip chain, as uploaded.
    #[cfg(test)]
    fn needs_page(&self, slot: u32, format: TexelFormat, width: u32, height: u32, levels: u32) -> bool {
        let key = PageKey::of_chain(format, width, height, levels);
        !self.holds(slot, key) && self.free_layers(key) == 0
    }

    fn free(&mut self, slot: u32) {
        if slot < RESERVED {
            return;
        }
        let Some(old) = self.slots.get_mut(slot as usize).and_then(Option::take) else {
            return;
        };
        if !old.shared {
            self.release(old.page, old.layer);
            self.bytes = self.bytes.saturating_sub(self.takes(old.key));
        }
        self.live = self.live.saturating_sub(1);
        self.free_slots.push(Reverse(slot));
        self.set_loc(slot, WHITE_LOC);
    }

    /// Immediate path for the GPU round-trip tests of the store alone.
    #[cfg(test)]
    fn shrink(&mut self, device: &wgpu::Device, uploads: &mut UploadQueue, slot: u32, levels: u32) -> bool {
        let Some(source) = self
            .slots
            .get(slot as usize)
            .and_then(Option::as_ref)
            .filter(|s| slot >= RESERVED && !s.shared)
        else {
            return false;
        };
        let revision = source.revision.load(Ordering::Relaxed);
        let Some(target) = shrunk_key(source.key, levels) else {
            return false;
        };
        let Some(destination) = self.place(device, target, slot) else {
            return false;
        };
        self.finish_shrink(
            device,
            uploads,
            slot,
            PendingShrink {
                levels,
                revision,
                destination,
            },
        );
        true
    }

    /// The destination layer is already reserved. A newer upload can
    /// supersede the copy before the frame is submitted, even in place.
    fn finish_shrink(&mut self, device: &wgpu::Device, uploads: &mut UploadQueue, slot: u32, request: PendingShrink) {
        let PendingShrink {
            levels,
            revision,
            destination: (dst, dst_layer),
        } = request;
        let Some(source) = self
            .slots
            .get(slot as usize)
            .and_then(Option::as_ref)
            .filter(|s| s.revision.load(Ordering::Relaxed) == revision)
        else {
            self.release(dst, dst_layer);
            return;
        };
        let (key, page, layer, placed, origin) = (source.key, source.page, source.layer, source.placed, source.origin);
        let (Some(s), Some(d)) = (self.page(page), self.page(dst)) else {
            self.release(dst, dst_layer);
            return;
        };
        let small = d.key;
        let encoder = uploads.encoder(device);
        for level in 0..small.mips {
            let (width, height) = small
                .format
                .copy_extent(level_dim(small.width, level), level_dim(small.height, level));
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &s.memory.texture,
                    mip_level: level + levels,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &d.memory.texture,
                    mip_level: level,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: dst_layer },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        // (copied from the old layer: a lost write into it is lost in this
        // one too, so the slot keeps its `placed`)
        self.slots[slot as usize] = Some(Slot {
            key: small,
            page: dst,
            layer: dst_layer,
            shared: false,
            revision: AtomicU64::new(self.stamp()),
            placed,
            origin,
        });
        self.bytes = self.bytes.saturating_sub(self.takes(key)) + self.takes(small);
        self.work.moved_bytes += small.layer_bytes();
        self.set_loc(slot, pack(dst, dst_layer));
        // (the last layer of a page drops it; the encoder keeps it alive)
        self.release(page, layer);
    }

    /// Empty one sparse page into the other pages of its size (GPU copies of
    /// every level, submitted before the frame that sees the new locations).
    /// Whether a page was emptied.
    fn compact(&mut self, device: &wgpu::Device, uploads: &mut UploadQueue) -> bool {
        if !std::mem::take(&mut self.freed) {
            return false;
        }
        let eager = self.eager;
        let candidate = self.by_key.iter().filter(|(_, ids)| ids.len() > 1).find_map(|(key, ids)| {
            let pages: Vec<(u32, u32, u32)> = ids
                .iter()
                .filter_map(|&p| self.page(p).map(|pg| (p, pg.layers.used(), pg.layers.len)))
                .collect();
            compaction_pick(&pages, key.layer_bytes(), eager).map(|(page, _)| (page, *key))
        });
        let Some((src, key)) = candidate else {
            return false;
        };
        let Some(moves) = self.page(src).map(|p| {
            p.owners
                .iter()
                .enumerate()
                .filter(|&(_, &s)| s != NO_SLOT)
                .map(|(l, &s)| (l as u32, s))
                .collect::<Vec<_>>()
        }) else {
            return false;
        };
        // in the upload encoder: after the copies of this frame's uploads
        // (a moved layer may just have been written), before the passes
        let encoder = uploads.encoder(device);
        for (src_layer, slot) in moves {
            let Some((dst, dst_layer)) = self.find_layer(key, slot, Some(src)) else {
                break;
            };
            if let (Some(s), Some(d)) = (self.page(src), self.page(dst)) {
                for level in 0..key.mips {
                    let (width, height) = key.format.copy_extent(level_dim(key.width, level), level_dim(key.height, level));
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &s.memory.texture,
                            mip_level: level,
                            origin: wgpu::Origin3d { x: 0, y: 0, z: src_layer },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &d.memory.texture,
                            mip_level: level,
                            origin: wgpu::Origin3d { x: 0, y: 0, z: dst_layer },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            if let Some(Some(s)) = self.slots.get_mut(slot as usize) {
                s.page = dst;
                s.layer = dst_layer;
            }
            self.work.moved_bytes += key.layer_bytes();
            self.set_loc(slot, pack(dst, dst_layer));
            // the last one drops the page; the encoder keeps it alive
            self.release(src, src_layer);
        }
        // other pages may qualify: look again at the next interval
        self.freed = true;
        true
    }
}

/// Anisotropy of the HUD sampler, whatever the world's setting.
const HUD_ANISOTROPY: u16 = 1;

/// Sampler anisotropy level: 1 (off) to 16.
fn clamp_anisotropy(anisotropy: u16) -> u16 {
    anisotropy.clamp(1, 16)
}

/// A deferred copy belongs to the texels at the time of the request.
/// A same-size replacement or slot reuse gets a new revision, while
/// a failed replacement and a move during compaction keep the old one.
struct PendingShrink {
    levels: u32,
    revision: u64,
    destination: (u32, u32),
}

/// Whether the caller can account for a reduction on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum ShrinkResult {
    /// A layer is reserved for this frame's copy. Levels dropped.
    Applied(u32),
    /// No layer available. Retry only while this revision still qualifies.
    Wait(u64),
    /// No reduction possible or already scheduled for this revision.
    Invalid,
}

pub struct TextureTable {
    pub layout: wgpu::BindGroupLayout,
    /// its entries (the stochastic transparency's sample mask shader is
    /// written against them, oit_stochastic.rs)
    pub(crate) layout_entries: Vec<wgpu::BindGroupLayoutEntry>,
    pub bind_group: wgpu::BindGroup,
    /// Same pages and locations as `bind_group`, sampled without anisotropic
    /// filtering: HUDs are flat screen-space quads and stay sharp.
    hud_bind_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    hud_sampler: wgpu::Sampler,
    /// Packed location of every slot (`tex_loc` in common.wgsl).
    loc_buffer: wgpu::Buffer,
    store: PageStore,
    /// The device allows a bind group shorter than the layout's array
    /// (PARTIALLY_BOUND_BINDING_ARRAY); else every page element is bound.
    partial: bool,
    /// Page elements in the current bind group.
    bound: u32,
    /// The bind group must be rebuilt before the next draw, whatever the
    /// throttle (new page, sampler change).
    rebuild_now: bool,
    dirty: bool,
    last_rebuild: Instant,
    last_compact: Instant,
    /// Emptied pages no bind group holds any more, destroyed a few per
    /// frame by the page thread (`pages_to_destroy`).
    doomed: std::collections::VecDeque<PageMemory>,
    worker: PageWorker,
    /// Pages the streamed uploads wait for.
    requests: PageRequests,
    last_destroy: Instant,
    /// Reserved reductions by slot, copied before compaction in `maintain`.
    shrinks: HashMap<u32, PendingShrink>,
    /// The last eager compaction emptied a page: more may follow.
    compacting: bool,
}

/// Vertex reads of material textures add the location table to the
/// scene's seven vertex storage buffers (frame and six record bindings).
pub(crate) fn vertex_textures(limits: &wgpu::Limits) -> bool {
    limits.max_storage_buffers_per_shader_stage >= 8
}

impl TextureTable {
    pub(crate) fn ready_for_blend(&self, slot: u32) -> bool {
        self.store.ready_for_blend(slot)
    }

    /// `capacity`: slots (textures) of the table; `bindable`: elements the
    /// device lets a shader bind in one array, which bounds the pages.
    pub fn new(device: &wgpu::Device, writes: &mut GpuWrites, capacity: u32, bindable: u32, anisotropy: u16) -> Self {
        Self::new_with_integrated(device, writes, capacity, bindable, anisotropy, false)
    }

    /// As [`Self::new`], with the selected adapter class for page allocation.
    pub fn new_with_integrated(
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        capacity: u32,
        bindable: u32,
        anisotropy: u16,
        integrated: bool,
    ) -> Self {
        let partial = device.features().contains(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY);
        let limits = device.limits();
        let capacity = capacity.max(RESERVED + 1);
        let page_capacity = page_capacity(bindable, partial);
        let max_layers = limits.max_texture_array_layers.clamp(1, MAX_LAYERS);
        // Traced passes read the textures under their hits. Dense
        // receiver draws also use this table from compute, even on a
        // device without ray queries (depth_commands.rs).
        let stages = if device.features().contains(crate::rt_shadows::FEATURES) {
            wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE
        } else {
            wgpu::ShaderStages::FRAGMENT
        };
        let stages = if vertex_textures(&limits) {
            stages | wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::COMPUTE
        } else {
            stages
        };
        let layout_entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: stages,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: NonZeroU32::new(page_capacity),
            },
            // the entries after the pages: `OTHER_DESCRIPTORS`
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: stages,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: stages,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(8),
                },
                count: None,
            },
        ];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("textures"),
            entries: &layout_entries,
        });
        let loc_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("texture locations"),
            size: (u64::from(capacity) + 1) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut store = PageStore::new_with_integrated(capacity, page_capacity, max_layers, limits.max_texture_dimension_2d, integrated);
        store.bc7 = device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        store.costs = crate::texture_costs::learn(device, PAGE_USAGE);
        for slot in 0..RESERVED {
            let Some(levels) = reserved_levels(slot) else {
                continue;
            };
            let created = store.create(device, writes, &mip_levels(&levels));
            debug_assert_eq!(created, Some(slot));
        }
        debug_assert_eq!(store.loc[WHITE as usize], WHITE_LOC);
        // the reserved slots are not counted in the statistics
        store.live = 0;
        store.bytes = 0;
        store.loc_dirty = None;
        store.created = false;
        let sampler = Self::make_sampler(device, anisotropy);
        let bound = bound_len(&store, partial);
        debug_assert!(page_locations_fit(&store.loc, bound));
        writes.write_buffer(&loc_buffer, 0, bytemuck::bytes_of(&bound));
        writes.write_buffer(&loc_buffer, 4, bytemuck::cast_slice(&store.loc));
        let bind_group = Self::build(device, &layout, &sampler, &loc_buffer, &store, bound);
        let hud_sampler = Self::make_sampler(device, HUD_ANISOTROPY);
        let hud_bind_group = Self::build(device, &layout, &hud_sampler, &loc_buffer, &store, bound);
        Self {
            layout,
            layout_entries,
            bind_group,
            hud_bind_group,
            sampler,
            hud_sampler,
            loc_buffer,
            store,
            partial,
            bound,
            rebuild_now: false,
            dirty: false,
            last_rebuild: Instant::now(),
            last_compact: Instant::now(),
            doomed: Default::default(),
            worker: PageWorker::new(device, integrated),
            requests: PageRequests::default(),
            last_destroy: Instant::now(),
            shrinks: HashMap::new(),
            compacting: false,
        }
    }

    /// Texture bind group of the HUD passes (anisotropy fixed at 1).
    pub fn hud_bind_group(&self) -> &wgpu::BindGroup {
        &self.hud_bind_group
    }

    fn make_sampler(device: &wgpu::Device, anisotropy: u16) -> wgpu::Sampler {
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: None,
            anisotropy_clamp: clamp_anisotropy(anisotropy),
            border_color: None,
        })
    }

    /// Change the anisotropic filtering level (1 = off, up to 16); applied
    /// by the next `maintain`, before the next draw.
    pub fn set_anisotropy(&mut self, device: &wgpu::Device, anisotropy: u16) {
        self.sampler = Self::make_sampler(device, anisotropy);
        self.dirty = true;
        self.rebuild_now = true;
    }

    fn build(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        loc_buffer: &wgpu::Buffer,
        store: &PageStore,
        len: u32,
    ) -> wgpu::BindGroup {
        let Some(first) = store.page(0) else {
            unreachable!("page 0 holds the reserved slots and is never dropped");
        };
        let views: Vec<&wgpu::TextureView> = (0..len).map(|i| &store.page(i).unwrap_or(first).memory.view).collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("textures"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&views),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: loc_buffer.as_entire_binding(),
                },
            ],
        })
    }

    pub fn live(&self) -> u32 {
        self.store.live
    }

    /// Bytes that the live textures take of the card.
    pub fn bytes(&self) -> u64 {
        self.store.bytes
    }

    /// Live pages and their allocated memory (free layers included).
    pub fn pages(&self) -> u32 {
        self.store.pages.iter().filter(|p| p.is_some()).count() as u32
    }

    pub fn page_bytes(&self) -> u64 {
        self.store.page_bytes
    }

    pub fn capacity(&self) -> u32 {
        self.store.capacity
    }

    /// The device has BC texture compression: `replace_staged` accepts BC7
    /// chains (a quarter of the video memory of RGBA8).
    pub fn bc7(&self) -> bool {
        self.store.bc7
    }

    /// CPU time the caller spent creating pages since the start (ms;
    /// AURORA_PROFILE): those of the streamed uploads are made by the page
    /// thread and cost it nothing (`prepare_page`).
    pub fn page_create_ms(&self) -> f32 {
        self.store.made.inline_ms
    }

    /// Pages created since the start, by the caller and by the page thread.
    pub fn pages_made(&self) -> PagesMade {
        self.store.made
    }

    /// Failed allocations since this table was created, on either thread.
    /// A streamed upload waits for its page without a refused `replace`,
    /// so the streamer needs this signal even when the driver reports
    /// enough memory in its budget. Waiting alone does not count.
    pub fn page_failures(&self) -> u64 {
        self.store.page_failures
    }

    /// For a card with little memory of its own (`vram::SMALL_CARD_MB`): the
    /// first page of a size takes less of it.
    pub fn start_small(&mut self) {
        self.store.start_small();
    }

    /// Under pressure, limit page growth and ask for pages only once
    /// there is nowhere to put the next texture. Keep existing spares.
    pub fn set_recovery_target(&mut self, bytes: Option<u64>) {
        self.store.recovery_target = bytes;
    }

    /// The video memory work of the textures since the last call (pages
    /// in and out, layers moved, bind group made again), once a frame
    /// (AURORA_PROFILE).
    pub fn take_work(&mut self) -> crate::types::MemoryWork {
        std::mem::take(&mut self.store.work)
    }

    /// Before a streamed upload (`replace` / `replace_staged` of a chain of
    /// `levels` levels): true when its texels can be placed now without
    /// creating a page. Otherwise the page is being made by the page thread
    /// and the upload must wait for a later frame: creating it here cost
    /// the main thread 0.4 to 1.5 ms whenever the device's allocator took a
    /// new block of video memory, at times much more.
    ///
    /// `queued`: the uploads waiting behind this one that will take a layer
    /// of that size too. When they outnumber the layers left, the next page
    /// is asked for at once (one spare page per size at most), so that a size
    /// being loaded finds its pages ready and waits only for its first one: a
    /// frame per page would slow the uploads of the large sizes down at 60
    /// frames a second (a 2048² texture fills a page).
    ///
    /// True as well when the page thread cannot make the page (not started
    /// or gone, table full): the upload then creates it or is refused, as
    /// before. A page that is late is waited for: the driver is slow to
    /// allocate it, and the main thread would wait on the same allocation
    /// (#4612). One the page thread could not make (video memory full) is
    /// asked from it again a little later (`PageRequests::failed`); the
    /// uploads wait meanwhile, with their texels.
    pub fn prepare_page(&mut self, slot: u32, (format, width, height, levels): (TexelFormat, u32, u32, u32), queued: u32) -> bool {
        self.receive_pages();
        let key = PageKey::of_chain(format, width, height, levels);
        if self.store.holds(slot, key) || !self.store.has_page_room() {
            return true;
        }
        let (free, spare) = (self.store.free_layers(key), self.store.spare_layers(key));
        if free + spare == 0 {
            return !self.ask_for_page(key);
        }
        // this upload takes a layer (of the spare page when the others are
        // full, which then joins the table)
        if self.store.recovery_target.is_none() && wants_spare(free, spare, queued) {
            self.ask_for_page(key);
        }
        true
    }

    /// As soon as uploads are known, and not once each can go: the pages of
    /// their sizes are asked for, the most wanted size first. An arrival
    /// brings dozens of sizes, whose pages are made one after the other while
    /// the staging memory is on its way.
    ///
    /// With each size, how many of its uploads will take a layer of it. One
    /// that goes where its slot has a layer of that very size already is not
    /// among them (`prepare_page` asks for nothing for it either): a page made
    /// for it would be destroyed unused.
    pub fn expect_pages(&mut self, sizes: impl IntoIterator<Item = ((TexelFormat, u32, u32, u32), u32)>) {
        self.receive_pages();
        if !self.store.has_page_room() {
            return;
        }
        let recovering = self.store.recovery_target.is_some();
        let mut missing: Vec<(u32, PageKey)> = sizes
            .into_iter()
            .map(|((format, width, height, levels), queued)| (queued, PageKey::of_chain(format, width, height, levels)))
            .filter(|&(queued, key)| {
                let (free, spare) = (self.store.free_layers(key), self.store.spare_layers(key));
                wants_page(free, spare, queued, recovering)
            })
            .collect();
        missing.sort_by_key(|&(queued, _)| std::cmp::Reverse(queued));
        for (_, key) in missing {
            self.ask_for_page(key);
        }
    }

    /// Have the page thread make the next page of a size, unless it is at
    /// it already. False when it cannot (not started, or gone): the caller
    /// creates the page.
    fn ask_for_page(&mut self, key: PageKey) -> bool {
        match self.requests.ask(key, Instant::now()) {
            Ask::Send => {
                if self.worker.make(key, self.store.next_page_layers(key)) {
                    true
                } else {
                    self.requests.done(key);
                    false
                }
            }
            // a size the page thread could not make, asked again a little
            // later; with the thread gone meanwhile, the caller makes it now
            Ask::Wait if !self.worker.alive() && self.requests.failed.contains_key(&key) => {
                self.requests.failed.remove(&key);
                false
            }
            Ask::Wait => true,
            // the driver is slow to allocate it (video memory full): the
            // page thread is still at it, and the main thread would only
            // freeze the window on the same allocation
            Ask::Late { first } if self.worker.alive() => {
                if first {
                    log::warn!(
                        "texture pages: a {}×{} page takes the driver over {REQUEST_TIMEOUT:?} (video memory full?); its textures wait for it",
                        key.width,
                        key.height
                    );
                }
                true
            }
            Ask::Late { .. } => {
                self.requests.done(key);
                log::warn!("texture pages: the page thread is gone; pages are created by the main thread");
                false
            }
        }
    }

    /// Take the pages the page thread finished, and its failures (video
    /// memory full): the uploads of that size wait, and the page is asked
    /// again a little later.
    fn receive_pages(&mut self) {
        while let Ok(reply) = self.worker.made.try_recv() {
            match reply {
                // (`page_backoff` is left as it is: a page carved out of a
                // block the device already holds says nothing of whether a
                // new one fits; only the caller's own success ends the wait)
                PageReply::Made(page) => {
                    self.requests.done(page.key);
                    self.store.add_spare(page);
                }
                PageReply::Failed { key, layers, error } => {
                    let now = Instant::now();
                    self.requests.failed(key, now);
                    self.store.page_failed(key, layers, &error, now);
                }
            }
        }
    }

    pub fn is_full(&self) -> bool {
        self.store.free_slots.is_empty() && self.store.slots.len() as u32 >= self.store.capacity
    }

    /// Create a texture from a full mip chain (level 0 first). Returns the slot.
    pub fn create(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, mips: &[MipLevel]) -> Option<u32> {
        self.store.create(device, writes, mips)
    }

    /// A slot for a texture still loading: it shows the shared grey
    /// placeholder ([`PLACEHOLDER`]) until `replace` / `replace_staged`
    /// gives it texels. Costs no GPU work.
    pub fn create_placeholder(&mut self) -> Option<u32> {
        self.store.create_placeholder()
    }

    /// The same for a texture that a face reads as this map.
    pub fn create_stand_in(&mut self, read_as: ReadAs) -> Option<u32> {
        self.store.create_shared(read_as.stand_in())
    }

    /// What the slot shows must not be seen any more: it shows what stands
    /// in for its map until its next texels. Costs no GPU work.
    pub fn show_loading(&mut self, slot: u32) -> bool {
        self.store.show_loading(slot)
    }

    /// The slot, while it has no texels of its own, shows what stands in for
    /// this map. Costs no GPU work.
    pub fn show_stand_in(&mut self, slot: u32, read_as: ReadAs) {
        let reserved = read_as.stand_in();
        self.store.show_shared(slot, reserved, Some(reserved));
    }

    /// A texture that will not come: its slot, while it has no texels of its
    /// own, shows the missing grey ([`MISSING`]) in place of what stands in
    /// for them. Costs no GPU work. False for a slot with texels of its own,
    /// and for a reserved one.
    pub fn show_missing(&mut self, slot: u32) -> bool {
        self.store.show_missing(slot)
    }

    /// A reserved slot's texels (white, the flat normal, the terrain ramp…)
    /// written again where they are, after their staging buffer was refused
    /// at start-up (`Renderer::take_lost_textures`). False for any other slot.
    pub fn send_reserved_again(&mut self, writes: &mut GpuWrites, slot: u32) -> bool {
        let Some(levels) = reserved_levels(slot) else {
            return false;
        };
        let Some(Some(s)) = self.store.slots.get(slot as usize) else {
            return false;
        };
        let (page, layer, count) = (s.page, s.layer, s.key.mips);
        self.store.upload(writes, slot, page, layer, &mip_levels(&levels), count);
        self.store.touch(slot);
        true
    }

    /// Replace the contents of an existing slot (e.g. higher resolution).
    pub fn replace(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, slot: u32, mips: &[MipLevel]) -> bool {
        self.store.replace(device, writes, slot, mips)
    }

    pub(crate) fn replace_streamed(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        slot: u32,
        mips: &mut [(u32, u32, Vec<u8>)],
        keep_side: u32,
    ) -> bool {
        self.store.replace_rgba(device, writes, slot, RgbaChain::Streamed(mips, keep_side))
    }

    /// Replace the contents of a slot from a staged mip chain (its region
    /// must be ready); the copies go to the frame's upload encoder.
    pub fn replace_staged(&mut self, device: &wgpu::Device, uploads: &mut UploadQueue, slot: u32, staged: &StagedTexture) -> bool {
        self.store.replace_staged(device, uploads, slot, staged)
    }

    /// After a refused `replace` / `replace_staged`: when to upload it
    /// again if video memory or page bindings ran out, `None` if it was
    /// refused for good (size, format, invalid slot).
    pub fn retry_after_refusal(&self) -> Option<Instant> {
        retry_after(self.store.refused_for_memory, self.store.page_backoff.next_try(), Instant::now())
    }

    /// Size of the texture in a slot (level 0).
    pub fn size_of(&self, slot: u32) -> Option<(u32, u32)> {
        let s = self.store.slots.get(slot as usize)?.as_ref()?;
        Some((s.key.width, s.key.height))
    }

    /// How many times the texels of a slot were written (a number that
    /// changes with every `create`, `replace`, `replace_staged` and
    /// `write_region`), for a cache made from them. `None` for a free slot.
    pub fn revision_of(&self, slot: u32) -> Option<u64> {
        let s = self.store.slots.get(slot as usize)?.as_ref()?;
        Some(s.revision.load(Ordering::Relaxed))
    }

    /// Diagnostic: where a slot lives (page, layer, size and levels).
    pub fn describe(&self, slot: u32) -> String {
        match self.store.slots.get(slot as usize).and_then(Option::as_ref) {
            None => "free".into(),
            Some(s) => format!(
                "page {} layer {} ({}×{} {:?}, {} levels{})",
                s.page,
                s.layer,
                s.key.width,
                s.key.height,
                s.key.format,
                s.key.mips,
                if self.store.loc.get(slot as usize) == Some(&pack(s.page, s.layer)) {
                    ""
                } else {
                    ", location out of date"
                }
            ),
        }
    }

    /// Overwrite a rectangle of level 0 in place (media textures updated
    /// every frame: no new texture, no bind group rebuild). `data` holds
    /// `h` rows of `w` RGBA8 pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn write_region(&self, writes: &mut GpuWrites, slot: u32, x: u32, y: u32, w: u32, h: u32, data: &[u8]) -> bool {
        let Some(Some(s)) = self.store.slots.get(slot as usize) else {
            return false;
        };
        let Some(page) = self.store.page(s.page) else {
            return false;
        };
        let need = w as usize * h as usize * 4;
        if slot < RESERVED
            || s.shared
            || s.key.format != TexelFormat::Rgba8
            || w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|r| r > s.key.width)
            || y.checked_add(h).is_none_or(|b| b > s.key.height)
            || data.len() < need
        {
            return false;
        }
        let dst = TexelDst {
            mip: 0,
            x,
            y,
            layer: s.layer,
            width: w,
            height: h,
        };
        writes.write_slot_texture(&page.memory.texture, dst, &data[..need], slot);
        self.store.touch(slot);
        true
    }

    pub fn free(&mut self, slot: u32) {
        self.store.free(slot);
    }

    /// The journal of the frame leaves as frame `index` (`writes_sent`):
    /// the slots it gave a layer of their own wait for that frame's answer.
    pub fn writes_sent(&mut self, index: u64) {
        self.store.writes_sent(index);
    }

    /// The journal of the frame was dropped, not sent (the renderer failed).
    pub fn writes_dropped(&mut self) {
        self.store.fresh.clear();
    }

    /// Frame `index` answered, with the slots whose texels it could not
    /// write (`Renderer::take_lost_textures`): those it gave a layer of
    /// their own show the loading placeholder again (or the reserved
    /// texture they showed before) until sent again, not what an earlier
    /// texture left in the layer. Returns how many.
    pub fn lost_in_frame(&mut self, index: u64, lost: &[u32]) -> usize {
        self.store.lost_in_frame(index, lost)
    }

    /// Whether the frame that writes `slot`'s first texels is not answered
    /// yet (`lost_in_frame`).
    pub fn unanswered(&self, slot: u32) -> bool {
        self.store.unanswered(slot)
    }

    /// Of the slots the frame just answered (`lost_in_frame`) could not
    /// write, those no later frame writes whole.
    pub fn still_lost(&self, lost: &mut Vec<u32>) {
        self.store.still_lost(lost);
    }

    /// Reserve a smaller layer before the streamer counts the reduction.
    /// The streamer keeps requests waiting for a page and rechecks their
    /// eligibility. Keep the source layer until `maintain`: journal writes
    /// recorded later this frame land before the copy reads its texels.
    pub fn try_shrink(&mut self, device: &wgpu::Device, slot: u32, levels: u32) -> ShrinkResult {
        let Some(source) = self
            .store
            .slots
            .get(slot as usize)
            .and_then(Option::as_ref)
            .filter(|s| slot >= RESERVED && !s.shared)
        else {
            return ShrinkResult::Invalid;
        };
        let levels = levels.min(source.key.mips - 1);
        let Some(target) = shrunk_key(source.key, levels) else {
            return ShrinkResult::Invalid;
        };
        let revision = source.revision.load(Ordering::Relaxed);
        if let std::collections::hash_map::Entry::Occupied(entry) = self.shrinks.entry(slot) {
            if entry.get().revision == revision {
                return ShrinkResult::Invalid;
            }
            // The slot was overwritten or reused before the frame ended.
            let (page, layer) = entry.remove().destination;
            self.store.release(page, layer);
        }
        let destination = if let Some(layer) = self.store.find_layer(target, slot, None) {
            layer
        } else {
            if !self.store.has_page_room() {
                return ShrinkResult::Wait(revision);
            }
            self.receive_pages();
            if self.store.spare_layers(target) == 0 && self.ask_for_page(target) {
                return ShrinkResult::Wait(revision);
            }
            // A spare, or the inline fallback if the worker has gone.
            let Some(layer) = self.store.place(device, target, slot) else {
                return ShrinkResult::Wait(revision);
            };
            layer
        };
        self.shrinks.insert(
            slot,
            PendingShrink {
                levels,
                revision,
                destination,
            },
        );
        ShrinkResult::Applied(levels)
    }

    /// Memory pressure on or off: under pressure the pages are compacted
    /// often and whatever their fill, see [`COMPACT_EAGER_INTERVAL`].
    pub fn set_eager_compaction(&mut self, eager: bool) {
        if eager && !self.store.eager {
            // (pages the usual rule left alone may qualify now)
            self.store.freed = true;
        }
        self.store.eager = eager;
        self.compacting &= eager;
    }

    /// Memory is still being given back: reductions asked and not done
    /// yet, or pages being emptied under pressure.
    pub fn settling(&self) -> bool {
        !self.shrinks.is_empty() || self.compacting
    }

    /// Once a frame, when it is handed to the render thread: reduce the
    /// textures asked to, compact (throttled), record the upload of the
    /// changed locations, and rebuild the bind group when pages changed (at
    /// once for a new page, throttled for dropped ones).
    pub fn maintain(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, uploads: &mut UploadQueue, force: bool) {
        self.receive_pages();
        for page in self.store.expired_spares(Instant::now()) {
            self.store.work.pages_freed += 1;
            self.store.work.pages_freed_bytes += page.bytes;
            self.worker.destroy(page);
        }
        // Every queued reduction already owns a layer. No allocation or
        // callback can fail between accepting and recording the copy.
        for (slot, request) in self.shrinks.drain() {
            self.store.finish_shrink(device, uploads, slot, request);
        }
        let eager = self.store.eager;
        if self.last_compact.elapsed() >= if eager { COMPACT_EAGER_INTERVAL } else { COMPACT_INTERVAL } {
            self.last_compact = Instant::now();
            self.compacting = self.store.compact(device, uploads) && eager;
        }
        if let Some((lo, hi)) = self.store.loc_dirty.take() {
            writes.write_buffer(
                &self.loc_buffer,
                loc_buffer_offset(lo),
                bytemuck::cast_slice(&self.store.loc[lo..hi]),
            );
        }
        if std::mem::take(&mut self.store.created) {
            self.dirty = true;
            self.rebuild_now = true;
        }
        if std::mem::take(&mut self.store.dropped) {
            self.dirty = true;
        }
        if self.dirty && (force || self.rebuild_now || self.last_rebuild.elapsed() >= REBUILD_THROTTLE) {
            self.bound = bound_len(&self.store, self.partial);
            debug_assert!(page_locations_fit(&self.store.loc, self.bound));
            writes.write_buffer(&self.loc_buffer, 0, bytemuck::bytes_of(&self.bound));
            self.bind_group = Self::build(device, &self.layout, &self.sampler, &self.loc_buffer, &self.store, self.bound);
            self.hud_bind_group = Self::build(device, &self.layout, &self.hud_sampler, &self.loc_buffer, &self.store, self.bound);
            self.dirty = false;
            self.rebuild_now = false;
            self.last_rebuild = Instant::now();
            self.store.work.rebuilt = true;
            // the pages emptied before this rebuild are in no bind group now
            self.doomed.extend(self.store.retired.drain(..));
        }
        if !self.doomed.is_empty() {
            let n = pages_to_destroy(self.doomed.len(), self.last_destroy.elapsed());
            self.last_destroy = Instant::now();
            for page in self.doomed.drain(..n) {
                self.store.work.pages_freed += 1;
                self.store.work.pages_freed_bytes += page.bytes;
                self.worker.destroy(page);
            }
        }
    }
}

/// Page elements to bind: every page up to the last live one; the whole
/// array without partially bound arrays.
fn bound_len(store: &PageStore, partial: bool) -> u32 {
    bound_for(store.pages.iter().rposition(Option::is_some), store.page_capacity, partial)
}

fn bound_for(last_live: Option<usize>, page_capacity: u32, partial: bool) -> u32 {
    if !partial {
        return page_capacity;
    }
    last_live.map_or(1, |i| i as u32 + 1)
}

fn page_locations_fit(locations: &[u32], bound: u32) -> bool {
    bound > 0 && locations.iter().all(|loc| (loc >> 16) < bound)
}

fn loc_buffer_offset(slot: usize) -> u64 {
    (slot as u64 + 1) * std::mem::size_of::<u32>() as u64
}

#[cfg(test)]
fn safe_texture_page_index(loc: u32, page_count: u32) -> u32 {
    let page = loc >> 16;
    let last_bound_page = page_count.saturating_sub(1);
    if page > last_bound_page { 0 } else { page }
}

/// Generate a box-filtered mip chain from RGBA8 data (level 0 included).
/// Every channel is the plain average of its four texels, as the Legacy
/// Viewer's mips (glGenerateMipmap, or LLImageBase::generateMip,
/// indra/llimage/llimage.cpp, originally LGPL 2.1): the colour of the empty
/// texels around a cut-out blends into it down the levels, and content is
/// made against that look (that colour is often a dark one around grass
/// and leaves, which darkens them with the distance); averaged by the alpha, as before, a
/// grass bed stayed the colour of its blades and came out much brighter
/// than in the Legacy Viewer.
pub fn build_mips(width: u32, height: u32, data: Vec<u8>, max_levels: u32) -> Vec<(u32, u32, Vec<u8>)> {
    box_mips(width, height, data, max_levels, plain_mip)
}

/// The same chain with each colour averaged by the alpha of its texels (the
/// empty ones leave no trace): what Aurora did before, kept to compare
/// (`AURORA_MIP_FILTER=weighted`).
pub fn build_mips_alpha_weighted(width: u32, height: u32, data: Vec<u8>, max_levels: u32) -> Vec<(u32, u32, Vec<u8>)> {
    box_mips(width, height, data, max_levels, |w, h, prev, next| {
        scalar_mip(w, h, prev, next, true)
    })
}

fn box_mips(
    width: u32,
    height: u32,
    data: Vec<u8>,
    max_levels: u32,
    filter: impl Fn(u32, u32, &[u8], &mut [u8]),
) -> Vec<(u32, u32, Vec<u8>)> {
    // A short final row would be silently skipped by the packed filter.
    assert_eq!(
        (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)),
        Some(data.len()),
        "mip source must contain exactly width * height RGBA texels"
    );
    let mut out = Vec::new();
    let (mut w, mut h) = (width, height);
    out.push((w, h, data));
    while (w > 1 || h > 1) && (out.len() as u32) < max_levels {
        let nw = (w / 2).max(1);
        let nh = (h / 2).max(1);
        let Some((_, _, prev)) = out.last() else {
            break;
        };
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        filter(w, h, prev, &mut next);
        out.push((nw, nh, next));
        w = nw;
        h = nh;
    }
    out
}

#[cfg(target_arch = "aarch64")]
fn box_downsample_row_plain(row0: &[u8], row1: &[u8], dst: &mut [u8], nw: usize) {
    use std::arch::aarch64::{
        vaddl_high_u8, vaddl_u8, vaddq_u16, vcombine_u8, vget_low_u8, vld1q_u8, vreinterpretq_u8_u32, vreinterpretq_u32_u8, vrshrn_n_u16,
        vst1q_u8, vuzp1q_u32, vuzp2q_u32,
    };
    let simd = nw & !3;
    assert!(nw <= row0.len() / 8 && nw <= row1.len() / 8 && nw <= dst.len() / 4);
    let mut x = 0;
    while x < simd {
        let src_off = x * 8;
        let dst_off = x * 4;
        // SAFETY: `x + 4 <= nw`, so `src_off + 32 <= nw * 8 <= row{0,1}.len()`
        // and `dst_off + 16 <= nw * 4 <= dst.len()`. `vld1q_u8`/`vst1q_u8` have
        // byte alignment (1), and NEON is baseline on AArch64.
        unsafe {
            let r0_lo = vreinterpretq_u32_u8(vld1q_u8(row0.as_ptr().add(src_off)));
            let r0_hi = vreinterpretq_u32_u8(vld1q_u8(row0.as_ptr().add(src_off + 16)));
            let r1_lo = vreinterpretq_u32_u8(vld1q_u8(row1.as_ptr().add(src_off)));
            let r1_hi = vreinterpretq_u32_u8(vld1q_u8(row1.as_ptr().add(src_off + 16)));
            let a = vreinterpretq_u8_u32(vuzp1q_u32(r0_lo, r0_hi));
            let b = vreinterpretq_u8_u32(vuzp2q_u32(r0_lo, r0_hi));
            let c = vreinterpretq_u8_u32(vuzp1q_u32(r1_lo, r1_hi));
            let d = vreinterpretq_u8_u32(vuzp2q_u32(r1_lo, r1_hi));
            let lo = vrshrn_n_u16::<2>(vaddq_u16(
                vaddl_u8(vget_low_u8(a), vget_low_u8(b)),
                vaddl_u8(vget_low_u8(c), vget_low_u8(d)),
            ));
            let hi = vrshrn_n_u16::<2>(vaddq_u16(vaddl_high_u8(a, b), vaddl_high_u8(c, d)));
            vst1q_u8(dst.as_mut_ptr().add(dst_off), vcombine_u8(lo, hi));
        }
        x += 4;
    }
    while x < nw {
        let s = x * 8;
        let o = x * 4;
        for ch in 0..4 {
            dst[o + ch] = ((row0[s + ch] as u32 + row0[s + 4 + ch] as u32 + row1[s + ch] as u32 + row1[s + 4 + ch] as u32 + 2) / 4) as u8;
        }
        x += 1;
    }
}

/// Average R and B together, then G and A by shifting the two rows one
/// byte. Each sum has a 16-bit lane to itself (at most 4 × 255 + 2).
/// Add the two columns before rounding, exactly as in the scalar filter.
#[cfg(not(target_arch = "aarch64"))]
fn average_pair(top: u64, bottom: u64) -> u32 {
    const EVEN: u64 = 0x00ff_00ff_00ff_00ff;
    let columns = (top & EVEN) + (bottom & EVEN);
    let rounded = (columns + (columns >> 32) + 0x0002_0002) >> 2;
    rounded as u32 & 0x00ff_00ff
}

fn plain_mip(w: u32, h: u32, prev: &[u8], next: &mut [u8]) {
    if w < 2 || h < 2 {
        // A single row or column is sampled twice.
        scalar_mip(w, h, prev, next, false);
        return;
    }
    // Like the floor division that sizes the level, ignore a trailing
    // unpaired row or column. Never pair texels across a row boundary.
    let stride = w as usize * 4;
    let nw = (w / 2) as usize;
    for (rows, out) in prev.chunks_exact(2 * stride).zip(next.chunks_exact_mut(nw * 4)) {
        let (top, bottom) = rows.split_at(stride);
        #[cfg(target_arch = "aarch64")]
        {
            box_downsample_row_plain(top, bottom, out, nw);
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            let pairs = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
            for ((a, b), pixel) in pairs.zip(out.as_chunks_mut::<4>().0) {
                let (a, b) = (u64::from_le_bytes(*a), u64::from_le_bytes(*b));
                *pixel = (average_pair(a, b) | (average_pair(a >> 8, b >> 8) << 8)).to_le_bytes();
            }
        }
    }
}

fn scalar_mip(w: u32, h: u32, prev: &[u8], next: &mut [u8], alpha_weighted: bool) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    for y in 0..nh {
        for x in 0..nw {
            let x0 = (x * 2).min(w - 1);
            let x1 = (x * 2 + 1).min(w - 1);
            let y0 = (y * 2).min(h - 1);
            let y1 = (y * 2 + 1).min(h - 1);
            let idx = |xx: u32, yy: u32| ((yy * w + xx) * 4) as usize;
            let (a, b, c, d) = (idx(x0, y0), idx(x1, y0), idx(x0, y1), idx(x1, y1));
            let wa = prev[a + 3] as u32;
            let wb = prev[b + 3] as u32;
            let wc = prev[c + 3] as u32;
            let wd = prev[d + 3] as u32;
            let wsum = wa + wb + wc + wd;
            let o = ((y * nw + x) * 4) as usize;
            for ch in 0..3 {
                let plain = (prev[a + ch] as u32 + prev[b + ch] as u32 + prev[c + ch] as u32 + prev[d + ch] as u32 + 2) / 4;
                let v = if alpha_weighted {
                    let weighted = prev[a + ch] as u32 * wa
                        + prev[b + ch] as u32 * wb
                        + prev[c + ch] as u32 * wc
                        + prev[d + ch] as u32 * wd
                        + wsum / 2;
                    weighted.checked_div(wsum).unwrap_or(plain)
                } else {
                    plain
                };
                next[o + ch] = v as u8;
            }
            next[o + 3] = ((wsum + 2) / 4) as u8;
        }
    }
}

/// Alpha of the cutoff an alpha-tested face draws with when nothing else
/// sets it (0.5, as a texture whose alpha is a mask): a texel draws from 128.
pub const MASK_CUTOFF: u8 = 128;

/// Share of the texels of an RGBA8 level whose alpha reaches `cutoff`:
/// what an alpha test at that cutoff keeps.
pub fn alpha_coverage(data: &[u8], cutoff: u8) -> f32 {
    let n = data.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let kept = data.as_chunks::<4>().0.iter().filter(|p| p[3] >= cutoff).count();
    kept as f32 / n as f32
}

/// Keep what an alpha test at `cutoff` draws the same at every level of a
/// mip chain (Castaño, "Computing Alpha Mipmaps", 2010). The box filter
/// averages thin opaque texels with the empty ones around them, so a leaf,
/// a blade of grass, a hair strand or a fence wire falls under the cutoff a
/// few levels down and the foliage thins out with the distance. Each level
/// from 1 on can have its alpha raised to restore level 0's share: find the
/// threshold on its histogram and scale by cutoff / threshold. A fuller
/// level stays at the plain average (LLImageBase::generateMip,
/// indra/llimage/llimage.cpp). Never lower alpha: the same texture may be
/// used with a higher material cutoff, and dimming even its opaque texels
/// erased HUD panels (#2163, #2452). Level 0 and colour stay unchanged;
/// fully drawn or fully hidden textures are not touched.
pub fn preserve_alpha_coverage(mips: &mut [(u32, u32, Vec<u8>)], cutoff: u8) {
    let cutoff = cutoff.max(1);
    let Some(target) = mips.first().map(|(_, _, d)| alpha_coverage(d, cutoff)) else {
        return;
    };
    if target <= 0.0 || target >= 1.0 {
        return;
    }
    for (_, _, data) in mips.iter_mut().skip(1) {
        let n = data.len() / 4;
        if n == 0 {
            continue;
        }
        let mut hist = [0u32; 256];
        for p in data.as_chunks::<4>().0 {
            hist[p[3] as usize] += 1;
        }
        // kept[t]: texels with alpha >= t, from 255 down
        let mut kept = [0u32; 257];
        for t in (0..256).rev() {
            kept[t] = kept[t + 1] + hist[t];
        }
        let want = target * n as f32;
        if kept[usize::from(cutoff)] as f32 >= want {
            continue;
        }
        let threshold = (1..=usize::from(cutoff))
            .min_by(|&a, &b| {
                let da = (kept[a] as f32 - want).abs();
                let db = (kept[b] as f32 - want).abs();
                // closest share first; on a tie the lower threshold, the
                // fuller one (thinning out is what this is against)
                da.total_cmp(&db).then(a.cmp(&b))
            })
            .unwrap_or(cutoff as usize) as u32;
        if threshold == cutoff as u32 {
            continue;
        }
        // floor(alpha × cutoff / threshold): alpha >= threshold maps to
        // >= cutoff, alpha < threshold to < cutoff
        let cut = cutoff as u32;
        for p in data.as_chunks_mut::<4>().0 {
            p[3] = (p[3] as u32 * cut / threshold).min(255) as u8;
        }
    }
}

/// When a texture refused by `replace` is uploaded again: at the pages'
/// next try if video memory refused its page, `now` when no try is waiting
/// or the bindings ran out. `None` for permanent refusals.
fn retry_after(refused_for_memory: bool, next_try: Option<Instant>, now: Instant) -> Option<Instant> {
    refused_for_memory.then(|| next_try.unwrap_or(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline_cache::CachedPipelines;
    use crate::texture_costs::NVIDIA;
    use crate::writes::QueueSink;

    /// A 64 × 64 grid of one-texel opaque lines every 4 texels (a fence or
    /// grass blades), the rest transparent.
    fn thin_lines() -> Vec<u8> {
        let mut px = vec![0u8; 64 * 64 * 4];
        for y in 0..64 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                px[i..i + 3].copy_from_slice(&[40, 160, 60]);
                px[i + 3] = if x % 4 == 0 { 255 } else { 0 };
            }
        }
        px
    }

    /// A blade colour beside an empty texel of another colour: the plain
    /// average takes both, as the Legacy Viewer's mips; the weighted one
    /// keeps the blade's.
    #[test]
    fn only_a_texture_refused_for_memory_is_uploaded_again() {
        let now = Instant::now();
        let later = now + std::time::Duration::from_secs(4);
        // refused for its size or format, or an invalid slot: for good
        assert_eq!(retry_after(false, Some(later), now), None);
        assert_eq!(retry_after(false, None, now), None);
        // its page refused: at the pages' next try, or now if none waits
        assert_eq!(retry_after(true, Some(later), now), Some(later));
        assert_eq!(retry_after(true, None, now), Some(now));
    }

    #[test]
    fn empty_texels_colour_blends_into_the_mips() {
        let mut px = vec![0u8; 2 * 2 * 4];
        for (i, p) in px.chunks_mut(4).enumerate() {
            p.copy_from_slice(if i % 2 == 0 { &[200, 220, 100, 255] } else { &[40, 44, 20, 0] });
        }
        let plain = build_mips(2, 2, px.clone(), 16);
        assert_eq!(plain[1].2, vec![120, 132, 60, 128]);
        let weighted = build_mips_alpha_weighted(2, 2, px, 16);
        assert_eq!(weighted[1].2, vec![200, 220, 100, 128]);
    }

    fn scalar_plain_mips(w: u32, h: u32, pixels: Vec<u8>, levels: u32) -> Vec<(u32, u32, Vec<u8>)> {
        box_mips(w, h, pixels, levels, |w, h, prev, next| scalar_mip(w, h, prev, next, false))
    }

    fn varied_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut state = 17u32;
        (0..w * h * 4)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    #[should_panic(expected = "mip source must contain exactly width * height RGBA texels")]
    fn truncated_rgba_cannot_silently_leave_a_black_mip_row() {
        let _ = build_mips(4, 4, vec![255; 4 * 4 * 4 - 1], 2);
    }

    #[test]
    fn plain_mips_match_the_scalar_filter_byte_for_byte() {
        for (w, h) in [
            (1, 1),
            (1, 23),
            (36, 1),
            (2, 2),
            (3, 5),
            (15, 17),
            (17, 16),
            (12, 31),
            (65, 33),
            (512, 256),
        ] {
            let pixels = varied_rgba(w, h);
            for levels in [0, 1, 2, 16] {
                let expected = scalar_plain_mips(w, h, pixels.clone(), levels);
                assert_eq!(build_mips(w, h, pixels.clone(), levels), expected, "{w}x{h}, {levels} levels");
            }
        }
        // Maximum sums, empty channels between them, and a half rounded up.
        for pixel in [[255; 4], [255, 0, 255, 0], [0, 255, 0, 255]] {
            let mips = build_mips(2, 2, pixel.repeat(4), 2);
            assert_eq!(mips[1].2, pixel);
        }
        let mips = build_mips(2, 2, vec![0, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 2);
        assert_eq!(mips[1].2, [0, 0, 1, 1]);
    }

    /// Alternate the two filters on the same input. Exclude preparing level
    /// zero and freeing the chain from both measurements.
    #[test]
    #[ignore = "manual timing of texture preparation"]
    fn benchmark_plain_texture_mips() {
        for side in [256, 1024, 2048] {
            let pixels = varied_rgba(side, side);
            assert_eq!(
                build_mips(side, side, pixels.clone(), 16),
                scalar_plain_mips(side, side, pixels.clone(), 16)
            );
            let measure = |packed| {
                let input = pixels.clone();
                let start = Instant::now();
                let chain = if packed {
                    build_mips(side, side, input, 16)
                } else {
                    scalar_plain_mips(side, side, input, 16)
                };
                std::hint::black_box(&chain);
                start.elapsed().as_secs_f64() * 1000.0
            };
            let mut scalar = [0.0; 21];
            let mut packed = [0.0; 21];
            for (i, (s, p)) in scalar.iter_mut().zip(&mut packed).enumerate() {
                if i.is_multiple_of(2) {
                    *s = measure(false);
                    *p = measure(true);
                } else {
                    *p = measure(true);
                    *s = measure(false);
                }
            }
            scalar.sort_unstable_by(f64::total_cmp);
            packed.sort_unstable_by(f64::total_cmp);
            let (before, after) = (scalar[scalar.len() / 2], packed[packed.len() / 2]);
            println!(
                "{side}x{side} median of 21 chains: scalar {before:.3} ms, packed {after:.3} ms ({:.2}x)",
                before / after
            );
        }
    }

    #[test]
    fn thin_alpha_fades_under_the_cutoff_without_coverage() {
        let mips = build_mips(64, 64, thin_lines(), 16);
        assert!((alpha_coverage(&mips[0].2, MASK_CUTOFF) - 0.25).abs() < 1e-3);
        // two levels down a line is a quarter of a texel: nothing draws
        assert_eq!(alpha_coverage(&mips[2].2, MASK_CUTOFF), 0.0);
    }

    #[test]
    fn alpha_coverage_keeps_masked_hud_panels_at_the_creators_cutoff() {
        // An opaque panel with a one-texel transparent border. Its 8 x 8
        // mip already covers more than level 0 at the automatic cutoff.
        // Scaling that coverage down made even its opaque centre 165/255:
        // a HUD material cut at 200/255 disappeared altogether (#2163).
        let mut pixels = [20, 40, 80, 255].repeat(64 * 64);
        for y in 0..64 {
            for x in 0..64 {
                if x == 0 || y == 0 || x == 63 || y == 63 {
                    pixels[(y * 64 + x) * 4 + 3] = 0;
                }
            }
        }
        let plain = build_mips(64, 64, pixels, 16);
        assert!(alpha_coverage(&plain[3].2, 200) > 0.5);
        let mut kept = plain.clone();
        preserve_alpha_coverage(&mut kept, MASK_CUTOFF);
        assert!(alpha_coverage(&kept[3].2, 200) > 0.5, "a 200/255 HUD panel must remain visible");
        for (level, ((_, _, before), (_, _, after))) in plain.iter().zip(&kept).enumerate() {
            for cutoff in [1, 128, 200, 255] {
                assert!(
                    alpha_coverage(after, cutoff) >= alpha_coverage(before, cutoff),
                    "level {level}, cutoff {cutoff}: coverage preservation must not hide a panel the plain mip draws"
                );
            }
            for (before, after) in before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0) {
                assert_eq!(after[..3], before[..3]);
                assert!(after[3] >= before[3], "level {level}: alpha must never decrease");
            }
        }
    }

    /// 128 × 128 texels, a quarter of them opaque, scattered (splitmix64).
    fn scattered() -> Vec<u8> {
        let mut px = vec![0u8; 128 * 128 * 4];
        for i in 0..128 * 128u64 {
            let mut z = i.wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            px[i as usize * 4 + 3] = if (z ^ (z >> 31)) % 4 == 0 { 255 } else { 0 };
        }
        px
    }

    #[test]
    fn coverage_is_kept_at_every_level() {
        let plain = build_mips(128, 128, scattered(), 16);
        let mut mips = plain.clone();
        preserve_alpha_coverage(&mut mips, MASK_CUTOFF);
        let target = alpha_coverage(&mips[0].2, MASK_CUTOFF);
        assert!((target - 0.25).abs() < 0.02, "{target}");
        // plain mips lose most of it at 32 × 32
        assert!(alpha_coverage(&plain[2].2, MASK_CUTOFF) < 0.1);
        // kept ones hold it down to 8 × 8, within what the few alpha values
        // of a level allow (at 32 × 32, 16 samples a texel: 0.19 or 0.37)
        for (w, _, d) in mips.iter().take_while(|(w, _, _)| *w >= 8) {
            let c = alpha_coverage(d, MASK_CUTOFF);
            assert!((c - target).abs() < 0.13, "{w} × {w}: {c} for {target}");
        }
    }

    #[test]
    fn coverage_leaves_level_0_colour_opaque_and_empty_textures_alone() {
        let px = thin_lines();
        let mut mips = build_mips(64, 64, px.clone(), 16);
        let colours: Vec<Vec<u8>> = mips
            .iter()
            .map(|(_, _, d)| d.as_chunks::<4>().0.iter().flat_map(|p| p[..3].to_vec()).collect())
            .collect();
        preserve_alpha_coverage(&mut mips, MASK_CUTOFF);
        assert_eq!(mips[0].2, px);
        for (i, (_, _, d)) in mips.iter().enumerate() {
            let c: Vec<u8> = d.as_chunks::<4>().0.iter().flat_map(|p| p[..3].to_vec()).collect();
            assert_eq!(c, colours[i], "level {i}: only the alpha changes");
        }
        // fully opaque and fully transparent chains stay as built
        for a in [0u8, 255] {
            let solid = [10, 20, 30, a].repeat(32 * 32);
            let built = build_mips(32, 32, solid.clone(), 16);
            let mut kept = built.clone();
            preserve_alpha_coverage(&mut kept, MASK_CUTOFF);
            assert_eq!(kept, built);
        }
    }

    #[test]
    fn scaling_puts_the_threshold_on_the_cutoff() {
        // level 0 half covered; level 1 four texels at 40, 60, 80, 100: the
        // threshold keeping half of them is 80, so 80 and 100 draw, 40 and 60
        // do not
        let mut level0 = [0, 0, 0, 255].repeat(8);
        level0.extend([0, 0, 0, 0].repeat(8));
        let level1: Vec<u8> = [40u8, 60, 80, 100].iter().flat_map(|&a| [0, 0, 0, a]).collect();
        let mut mips = vec![(4, 4, level0), (2, 2, level1)];
        preserve_alpha_coverage(&mut mips, MASK_CUTOFF);
        let a: Vec<u8> = mips[1].2.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        assert!(a[0] < MASK_CUTOFF && a[1] < MASK_CUTOFF, "{a:?}");
        assert!(a[2] >= MASK_CUTOFF && a[3] >= MASK_CUTOFF, "{a:?}");
        assert!((alpha_coverage(&mips[1].2, MASK_CUTOFF) - 0.5).abs() < 1e-6);
    }
    use std::cell::RefCell;

    fn chain<'a>(data: &'a [u8], dims: &[(u32, u32)]) -> Vec<MipLevel<'a>> {
        dims.iter()
            .map(|&(width, height)| MipLevel {
                width,
                height,
                data: &data[..(width * height * 4) as usize],
            })
            .collect()
    }

    #[test]
    fn streamed_rgba_accepts_the_same_levels_as_borrowed_rgba() {
        let mut levels = build_mips(512, 16, vec![127; 512 * 16 * 4], 16);
        for at in (0..levels.len()).rev() {
            let expected = page_key(&mip_levels(&levels), 1024);
            assert_eq!(RgbaChain::Streamed(&mut levels, 256).key(1024), expected);
            levels[at].2.pop();
        }
        let original = levels.clone();
        assert_eq!(RgbaChain::Streamed(&mut levels, 256).key(1024), None);
        assert_eq!(levels, original);
        let mut bad = vec![(u32::MAX, u32::MAX, Vec::new())];
        assert_eq!(RgbaChain::Streamed(&mut bad, 256).key(1024), None);
    }

    #[test]
    fn page_key_keeps_the_valid_part_of_the_chain() {
        let d = vec![0u8; 64 * 64 * 4];
        let full = chain(&d, &[(64, 32), (32, 16), (16, 8), (8, 4), (4, 2), (2, 1), (1, 1)]);
        assert_eq!(
            page_key(&full, 16384),
            Some(PageKey {
                width: 64,
                height: 32,
                mips: 7,
                format: TexelFormat::Rgba8,
            })
        );
        // a level of the wrong size ends the chain
        assert_eq!(
            page_key(&chain(&d, &[(64, 32), (32, 16), (10, 10)]), 16384).map(|k| k.mips),
            Some(2)
        );
        // not a power of two
        let npot = chain(&d, &[(48, 48), (24, 24), (12, 12), (6, 6), (3, 3), (1, 1)]);
        assert_eq!(page_key(&npot, 16384).map(|k| k.mips), Some(6));
        // 1×1 levels past the end of the chain are ignored
        assert_eq!(
            page_key(&chain(&d, &[(2, 2), (1, 1), (1, 1), (1, 1)]), 16384).map(|k| k.mips),
            Some(2)
        );
        // a short level ends the chain; a short level 0 is refused
        let short = [
            MipLevel {
                width: 4,
                height: 4,
                data: &d[..64],
            },
            MipLevel {
                width: 2,
                height: 2,
                data: &d[..15],
            },
        ];
        assert_eq!(page_key(&short, 16384).map(|k| k.mips), Some(1));
        assert_eq!(page_key(&short[1..], 16384), None);
        // empty, zero sized or larger than the device allows
        assert_eq!(page_key(&[], 16384), None);
        assert_eq!(page_key(&chain(&d, &[(0, 4)]), 16384), None);
        assert_eq!(page_key(&full, 32), None);
    }

    #[test]
    fn layer_bytes_count_the_mip_chain() {
        let key = |width, height, mips| PageKey {
            width,
            height,
            mips,
            format: TexelFormat::Rgba8,
        };
        assert_eq!(key(4, 2, 3).layer_bytes(), (8 + 2 + 1) * 4);
        assert_eq!(key(1, 1, 1).layer_bytes(), 4);
        assert_eq!(key(64, 64, 1).layer_bytes(), 64 * 64 * 4);
    }

    #[test]
    fn bc7_pages_hold_whole_blocks() {
        let key = |width, height, mips| PageKey {
            width,
            height,
            mips,
            format: TexelFormat::Bc7,
        };
        // a quarter of RGBA8 at the large levels; the levels under 4 texels
        // still take one block each
        assert_eq!(key(64, 64, 1).layer_bytes(), 64 * 64);
        assert_eq!(key(8, 8, 4).layer_bytes(), (4 + 1 + 1 + 1) * 16);
        // 100 × 60: 50 × 30 is 13 × 8 blocks
        assert_eq!(key(100, 60, 2).layer_bytes(), (25 * 15 + 13 * 8) * 16);
        // level 0 must be whole blocks, in its own pages
        let levels = |w, h| [(w, h, true), (w / 2, h / 2, true)].into_iter();
        assert_eq!(chain_key(TexelFormat::Bc7, levels(64, 32), 16384), Some(key(64, 32, 2)));
        assert_eq!(chain_key(TexelFormat::Bc7, levels(66, 32), 16384), None);
        assert_ne!(
            chain_key(TexelFormat::Bc7, levels(64, 32), 16384),
            chain_key(TexelFormat::Rgba8, levels(64, 32), 16384)
        );
    }

    #[test]
    fn locations_pack_page_and_layer() {
        for (page, layer) in [(0, 0), (1, 0), (0, 2047), (16383, 2047), (65535, 65535)] {
            assert_eq!(unpack(pack(page, layer)), (page, layer));
        }
        assert_eq!(pack(3, 5), (3 << 16) | 5);
        assert_eq!(pack(0, 0), WHITE_LOC);
    }

    #[test]
    fn the_table_has_more_slots_than_the_device_binds_pages() {
        // the slots do not follow what the device binds
        assert_eq!(slot_capacity(None), SLOTS);
        const { assert!(SLOTS > 16384) };
        // (the pages do: every element at most, fewer when all are bound)
        assert_eq!(page_capacity(16384, true), 16384);
        assert_eq!(page_capacity(16384, false), UNPARTIAL_PAGES);
        assert_eq!(page_capacity(64, false), 64);
        assert_eq!(page_capacity(1 << 20, true), MAX_PAGES);
        assert_eq!(page_capacity(0, true), 1);
        // AURORA_TEXTURE_SLOTS: a smaller or larger table, within bounds
        assert_eq!(slot_capacity(Some("16384")), 16384);
        assert_eq!(slot_capacity(Some(" 200 ")), 200);
        assert_eq!(slot_capacity(Some("0")), RESERVED + 1);
        assert_eq!(slot_capacity(Some("4000000000")), MAX_SLOTS);
        assert_eq!(slot_capacity(Some("many")), SLOTS);
    }

    /// A store with its reserved slots and no page behind them (no device):
    /// enough for what only hands slots out.
    fn bare_store(capacity: u32, page_capacity: u32) -> PageStore {
        let mut store = PageStore::new(capacity, page_capacity, MAX_LAYERS, 4096);
        for _ in 0..RESERVED {
            store.slots.push(Some(Slot {
                key: PageKey::of_chain(TexelFormat::Rgba8, 1, 1, 1),
                page: 0,
                layer: 0,
                shared: false,
                revision: AtomicU64::new(0),
                placed: 0,
                origin: PLACEHOLDER,
            }));
        }
        store
    }

    #[test]
    fn textures_waiting_for_their_texels_take_a_slot_and_no_page() {
        // a device that binds 64 pages, and more textures in use than the
        // 16,384 the table once stopped at
        let mut store = bare_store(slot_capacity(None), page_capacity(64, true));
        let waiting: Vec<u32> = (0..20_000).map(|_| store.create_placeholder().expect("slot")).collect();
        assert_eq!(waiting.last(), Some(&(RESERVED + 19_999)));
        assert_eq!((store.live, store.pages.len(), store.bytes), (20_000, 0, 0));
        // up to its last slot; then none, until one is freed
        while store.create_placeholder().is_some() {}
        assert_eq!(store.live, SLOTS - RESERVED);
        store.free(waiting[7]);
        assert_eq!(store.create_placeholder(), Some(waiting[7]));
        assert_eq!(store.create_placeholder(), None);
        // the reserved slots are never handed out nor freed
        store.free(WHITE);
        assert_eq!(store.create_placeholder(), None);
    }

    #[test]
    fn every_write_to_a_slot_gives_it_a_new_revision() {
        let mut store = bare_store(64, 64);
        let (a, b) = (store.create_placeholder().unwrap(), store.create_placeholder().unwrap());
        let rev = |s: &PageStore, slot: u32| s.slots[slot as usize].as_ref().unwrap().revision.load(Ordering::Relaxed);
        let (ra, rb) = (rev(&store, a), rev(&store, b));
        assert_ne!(ra, rb, "two slots never share one");
        store.touch(a);
        assert!(rev(&store, a) > ra, "a same-size reload changes it");
        assert_eq!(rev(&store, b), rb, "another slot's does not");
    }

    #[test]
    fn bump_normal_placeholder_shares_the_flat_normal_without_allocating_texels() {
        let mut store = bare_store(64, 64);
        store.slots[FLAT_NORMAL as usize].as_mut().unwrap().layer = 1;
        let slot = store.create_shared(FLAT_NORMAL).unwrap();
        assert_eq!(store.loc[slot as usize], pack(0, 1));
        assert_eq!((store.bytes, store.pages.len(), store.live), (0, 0, 1));
        store.free(slot);
        assert_eq!((store.bytes, store.live), (0, 0));
    }

    #[test]
    fn a_texture_that_will_not_come_leaves_the_loading_grey() {
        let mut store = bare_store(64, page_capacity(64, true));
        for (slot, layer) in [(PLACEHOLDER, 4), (MISSING, 5)] {
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                s.layer = layer;
            }
            store.set_loc(slot, pack(0, layer));
        }
        let waiting = store.create_placeholder().expect("slot");
        let other = store.create_placeholder().expect("slot");
        assert!(!store.ready_for_blend(waiting));
        assert!(!store.ready_for_blend(u32::MAX));
        assert_eq!(store.loc[waiting as usize], store.loc[PLACEHOLDER as usize]);
        // the missing grey, without a layer of its own; the others still load
        let (bytes, live) = (store.bytes, store.live);
        assert!(store.show_missing(waiting));
        assert!(store.ready_for_blend(waiting));
        assert!(!store.ready_for_blend(other));
        assert_eq!(store.loc[waiting as usize], store.loc[MISSING as usize]);
        assert_ne!(store.loc[waiting as usize], store.loc[PLACEHOLDER as usize]);
        assert_eq!(store.loc[other as usize], store.loc[PLACEHOLDER as usize]);
        assert_eq!((store.bytes, store.live), (bytes, live));
        assert!(store.slots[waiting as usize].as_ref().is_some_and(|s| s.shared));
        // never a reserved slot, a free one or one with texels of its own
        assert!(!store.show_missing(PLACEHOLDER));
        assert!(!store.show_missing(WHITE));
        assert!(!store.show_missing(63));
        if let Some(Some(s)) = store.slots.get_mut(other as usize) {
            s.shared = false;
            s.layer = 9;
        }
        assert!(!store.show_missing(other));
        // freed, it is white again and handed out as a placeholder
        store.free(waiting);
        assert_eq!(store.loc[waiting as usize], WHITE_LOC);
        assert_eq!(store.create_placeholder(), Some(waiting));
        assert!(!store.ready_for_blend(waiting));
        assert_eq!(store.loc[waiting as usize], store.loc[PLACEHOLDER as usize]);
    }

    #[test]
    fn a_new_layer_is_unanswered_until_its_frame_is() {
        let mut store = bare_store(64, page_capacity(64, true));
        let key = PageKey::of_chain(TexelFormat::Rgba8, 16, 16, 5);
        let written = |store: &mut PageStore, slot: u32| {
            let placed = store.stamp();
            store.slots[slot as usize] = Some(Slot {
                key,
                page: 0,
                layer: 20 + slot,
                shared: false,
                revision: AtomicU64::new(placed),
                placed,
                origin: PLACEHOLDER,
            });
            store.fresh.push(Fresh {
                slot,
                placed,
                back: PLACEHOLDER,
            });
        };
        let (first, second) = (store.create_placeholder().expect("slot"), store.create_placeholder().expect("slot"));
        assert!(!store.unanswered(first), "nothing written");
        written(&mut store, first);
        assert!(store.unanswered(first), "in this frame's journal");
        store.writes_sent(5);
        written(&mut store, second);
        store.writes_sent(6);
        assert!(store.unanswered(first) && store.unanswered(second), "sent");
        store.lost_in_frame(5, &[]);
        assert!(!store.unanswered(first) && store.unanswered(second));
        // refused: its frame is answered all the same
        store.lost_in_frame(6, &[second]);
        assert!(!store.unanswered(second));
        // freed and handed out again: the write was the earlier texture's
        written(&mut store, first);
        store.writes_sent(7);
        store.free(first);
        assert!(!store.unanswered(first));
        assert_eq!(store.create_placeholder(), Some(first));
        assert!(!store.unanswered(first));
        assert!(!store.unanswered(WHITE) && !store.unanswered(u32::MAX));
        // frame 7 lost it, and frame 8 writes the slot's next texture: that
        // one is not lost, unless frame 8 loses it too
        written(&mut store, first);
        store.writes_sent(8);
        store.lost_in_frame(7, &[first, second]);
        let mut lost = vec![first, second];
        store.still_lost(&mut lost);
        assert_eq!(lost, [second]);
        store.lost_in_frame(8, &[first]);
        let mut lost = vec![first];
        store.still_lost(&mut lost);
        assert_eq!(lost, [first]);
    }

    #[test]
    fn a_slot_shown_as_loading_gives_its_layer_back_and_keeps_its_owner() {
        let mut store = bare_store(64, page_capacity(64, true));
        // (a small chain takes more of the card than its texels)
        store.costs = &NVIDIA;
        for (slot, layer) in [(PLACEHOLDER, 4), (FLAT_NORMAL, 1), (MISSING, 6)] {
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                s.layer = layer;
            }
            store.set_loc(slot, pack(0, layer));
        }
        let key = PageKey::of_chain(TexelFormat::Rgba8, 16, 16, 5);
        assert!(store.takes(key) > key.layer_bytes());
        let bytes = store.bytes;
        for back in [PLACEHOLDER, FLAT_NORMAL] {
            let slot = store.create_shared(back).expect("slot");
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                (s.key, s.layer, s.shared) = (key, 20, false);
            }
            store.set_loc(slot, pack(0, 20));
            store.bytes += store.takes(key);
            let (live, before) = (store.live, store.stamp());
            assert!(store.show_loading(slot));
            assert_eq!(store.loc[slot as usize], store.loc[back as usize]);
            assert_eq!((store.bytes, store.live), (bytes, live));
            let s = store.slots[slot as usize].as_ref().expect("still its owner's");
            assert!(s.shared && s.origin == back);
            assert!(s.revision.load(Ordering::Relaxed) > before, "its readers see a change");
        }
        // one that never came can come from the next grid
        let gone = store.create_placeholder().expect("slot");
        assert!(store.show_missing(gone) && store.show_loading(gone));
        assert_eq!(store.loc[gone as usize], store.loc[PLACEHOLDER as usize]);
        assert_eq!(store.bytes, bytes);
        assert!(!store.show_loading(PLACEHOLDER) && !store.show_loading(63));
    }

    #[test]
    fn a_slot_shows_what_stands_in_for_the_map_it_is_read_as() {
        let mut store = bare_store(64, page_capacity(64, true));
        for slot in 0..RESERVED {
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                s.layer = slot;
            }
            store.set_loc(slot, pack(0, slot));
        }
        let texel = |read_as: ReadAs| reserved_levels(read_as.stand_in()).expect("reserved")[0].2.clone();
        assert_eq!(texel(ReadAs::Relief), [128, 128, 255, 255], "no slope");
        assert_eq!(texel(ReadAs::Surface), [255, 255, 0, 255], "rough, no metal");
        assert_eq!(texel(ReadAs::Shine), [0; 4], "no highlight, no mirror");
        assert_eq!(texel(ReadAs::Glow), [0, 0, 0, 255], "dark");
        let slot = store.create_shared(ReadAs::Relief.stand_in()).expect("slot");
        let shows = |store: &PageStore| (0..RESERVED).find(|&r| store.loc[r as usize] == store.loc[slot as usize]);
        let origin = |store: &PageStore| store.slots[slot as usize].as_ref().map(|s| s.origin);
        assert_eq!((shows(&store), origin(&store)), (Some(FLAT_NORMAL), Some(FLAT_NORMAL)));
        // read as a color too, then missing: what it goes back to stays the grey
        // of one that loads
        assert!(store.show_shared(slot, PLACEHOLDER, Some(PLACEHOLDER)));
        assert_eq!((shows(&store), origin(&store)), (Some(PLACEHOLDER), Some(PLACEHOLDER)));
        assert!(store.show_missing(slot));
        assert_eq!((shows(&store), origin(&store)), (Some(MISSING), Some(PLACEHOLDER)));
        // with texels of its own, only what it would go back to changes
        if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
            (s.shared, s.layer) = (false, 20);
        }
        store.set_loc(slot, pack(0, 20));
        assert!(!store.show_shared(slot, BLACK, Some(BLACK)));
        assert_eq!((store.loc[slot as usize], origin(&store)), (pack(0, 20), Some(BLACK)));
        // never a reserved slot
        assert!(!store.show_shared(WHITE, BLACK, Some(BLACK)));
        assert_eq!(store.loc[WHITE as usize], pack(0, 0));
    }

    /// Read as another map between its write and the answer that loses it, a
    /// texture shows what stands in for that one.
    #[test]
    fn a_lost_write_shows_what_stands_in_for_the_map_it_is_read_as_by_then() {
        let mut store = bare_store(64, page_capacity(64, true));
        for slot in 0..RESERVED {
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                s.layer = slot;
            }
            store.set_loc(slot, pack(0, slot));
        }
        // the write still in the journal, then sent with its frame
        for sent in [false, true] {
            let slot = store.create_shared(FLAT_NORMAL).expect("slot");
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                (s.shared, s.layer) = (false, 20);
                store.fresh.push(Fresh {
                    slot,
                    placed: s.placed,
                    back: FLAT_NORMAL,
                });
            }
            if sent {
                store.writes_sent(5);
            }
            assert!(!store.show_shared(slot, PLACEHOLDER, Some(PLACEHOLDER)));
            store.writes_sent(5);
            assert_eq!(store.lost_in_frame(5, &[slot]), 1);
            assert_eq!(store.loc[slot as usize], store.loc[PLACEHOLDER as usize], "sent: {sent}");
        }
    }

    #[test]
    fn a_lost_write_into_a_new_layer_shows_what_the_slot_showed_before() {
        let mut store = bare_store(64, page_capacity(64, true));
        for (slot, layer) in [(PLACEHOLDER, 4), (FLAT_NORMAL, 1)] {
            if let Some(Some(s)) = store.slots.get_mut(slot as usize) {
                s.layer = layer;
            }
            store.set_loc(slot, pack(0, layer));
        }
        let key = PageKey::of_chain(TexelFormat::Rgba8, 16, 16, 5);
        // a slot given a layer of its own by a journal write, as `create`
        // and `target` give one (no page behind it here)
        let written = |store: &mut PageStore, back: u32| {
            let slot = store.create_placeholder().expect("slot");
            let revision = store.stamp();
            store.slots[slot as usize] = Some(Slot {
                key,
                page: 0,
                layer: 20 + slot,
                shared: false,
                revision: AtomicU64::new(revision),
                placed: revision,
                origin: back,
            });
            store.set_loc(slot, pack(0, 20 + slot));
            store.bytes += key.layer_bytes();
            store.fresh.push(Fresh {
                slot,
                placed: revision,
                back,
            });
            slot
        };
        let [lost, again, whole, kept, freed, normal] =
            [PLACEHOLDER, PLACEHOLDER, PLACEHOLDER, PLACEHOLDER, PLACEHOLDER, FLAT_NORMAL].map(|back| written(&mut store, back));
        store.writes_sent(5);
        assert!(store.fresh.is_empty());
        // since then: one written into in place (a media frame's dirty
        // rect, the same frame or the next), one written whole by a staged
        // chain, one freed and handed out again
        store.touch(again);
        store.written_whole(whole);
        store.free(freed);
        assert_eq!(store.create_placeholder(), Some(freed));
        let bytes = store.bytes;
        let back = store.lost_in_frame(5, &[lost, again, whole, freed, normal, WHITE]);
        assert_eq!(back, 3);
        assert_eq!(store.loc[lost as usize], store.loc[PLACEHOLDER as usize]);
        assert!(store.slots[lost as usize].as_ref().is_some_and(|s| s.shared));
        assert_eq!(
            store.loc[normal as usize], store.loc[FLAT_NORMAL as usize],
            "a derived normal shows the flat normal again"
        );
        assert_eq!(store.slots[normal as usize].as_ref().map(|s| s.origin), Some(FLAT_NORMAL));
        assert_eq!(store.bytes, bytes - 3 * key.layer_bytes(), "their layers are freed");
        assert_eq!(
            store.loc[again as usize], store.loc[PLACEHOLDER as usize],
            "written into since: that write may be lost too, or cover part of the layer"
        );
        assert_eq!(
            store.loc[whole as usize],
            pack(0, 20 + whole),
            "written whole since: its texels stand"
        );
        assert_eq!(store.loc[kept as usize], pack(0, 20 + kept), "not lost");
        assert_eq!(store.loc[freed as usize], store.loc[PLACEHOLDER as usize]);
        assert!(store.fresh_sent.is_empty(), "the frame is answered");
        // a frame answered without its slots in the list: written, kept
        let earlier = written(&mut store, PLACEHOLDER);
        store.writes_sent(6);
        written(&mut store, PLACEHOLDER);
        store.writes_sent(7);
        assert_eq!(store.lost_in_frame(7, &[earlier]), 0);
        assert_eq!(store.loc[earlier as usize], pack(0, 20 + earlier));
        assert!(store.fresh_sent.is_empty());
        // a journal dropped unsent keeps nothing; never more frames than in flight
        written(&mut store, PLACEHOLDER);
        store.fresh.clear();
        for frame in 10..30 {
            written(&mut store, PLACEHOLDER);
            store.writes_sent(frame);
        }
        assert_eq!(store.fresh_sent.len(), FRESH_FRAMES);
        assert_eq!(store.fresh_sent.front().map(|f| f.0), Some(30 - FRESH_FRAMES as u64));
        // never a reserved slot
        let placed = store.slots[WHITE as usize].as_ref().map(|s| s.placed).unwrap_or(0);
        assert!(!store.show_back(Fresh {
            slot: WHITE,
            placed,
            back: PLACEHOLDER
        }));
    }

    /// A page of a card with room.
    const ROOM: (u64, u64) = (PAGE_FIRST_BYTES, PAGE_MAX_BYTES);

    /// Layers of successive pages of one size, each sized from the
    /// pages before it.
    fn growth(layer_bytes: u64, pages: usize) -> Vec<u32> {
        growth_from(ROOM, layer_bytes, pages)
    }

    fn growth_from(limits: (u64, u64), layer_bytes: u64, pages: usize) -> Vec<u32> {
        let mut allocated = 0;
        (0..pages)
            .map(|_| {
                let layers = page_layers(layer_bytes, allocated, 2048, limits);
                allocated += layers as u64 * layer_bytes;
                layers
            })
            .collect()
    }

    #[test]
    fn the_key_of_a_regular_chain_is_its_page_key() {
        for (w, h) in [(1024u32, 1024u32), (512, 256), (384, 384), (2048, 2), (1, 1)] {
            let full = 32 - w.max(h).leading_zeros();
            // the whole chain, a cut one, and levels past 1×1 (ignored)
            for levels in [full, full.min(3), full + 2] {
                let dims = (0..levels).map(|l| (level_dim(w, l), level_dim(h, l), true));
                assert_eq!(
                    chain_key(TexelFormat::Rgba8, dims, 16384),
                    Some(PageKey::of_chain(TexelFormat::Rgba8, w, h, levels)),
                    "{w}×{h}, {levels} levels"
                );
            }
        }
    }

    #[test]
    fn the_next_page_is_asked_before_the_layers_run_out() {
        // nothing waits behind this upload: no page ahead
        assert!(!wants_spare(3, 0, 0));
        // more uploads waiting than layers left once this one has its own
        assert!(wants_spare(3, 0, 3));
        assert!(!wants_spare(3, 0, 2));
        // a spare page is there and stays one: never a second
        assert!(!wants_spare(1, 6, 100));
        // this upload starts the spare page: the next one if the queue fills it
        assert!(wants_spare(0, 6, 6));
        assert!(!wants_spare(0, 6, 5));
        // a page of one layer (2048²): one ahead as long as uploads wait
        assert!(wants_spare(0, 1, 1));
        assert!(!wants_spare(0, 1, 0));
    }

    #[test]
    fn a_page_is_made_ahead_only_for_the_uploads_that_fill_it() {
        // nothing will take a layer: no page, not even the first
        assert!(!wants_page(0, 0, 0, false) && !wants_page(3, 0, 0, false));
        // the page of the first one, also while the memory recovers
        assert!(wants_page(0, 0, 1, false) && wants_page(0, 0, 1, true));
        // a lone 2048² texture takes the page of one layer that was made for
        // it: a second one only when another waits behind it
        assert!(!wants_page(0, 1, 1, false));
        assert!(wants_page(0, 1, 2, false));
        // as many as the layers left: the first is one of them
        assert!(!wants_page(3, 0, 3, false));
        assert!(wants_page(3, 0, 4, false));
        // while the memory recovers, a page only once no layer is left
        assert!(!wants_page(3, 0, 4, true) && !wants_page(0, 1, 2, true));
    }

    #[test]
    fn a_page_is_asked_once_until_it_comes_or_is_given_up() {
        let key = |width| PageKey {
            width,
            height: 64,
            mips: 7,
            format: TexelFormat::Rgba8,
        };
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut requests = PageRequests::default();
        assert_eq!(requests.ask(key(64), t0), Ask::Send);
        assert_eq!(requests.ask(key(64), t0 + ms(10)), Ask::Wait);
        // each size has its own
        assert_eq!(requests.ask(key(128), t0 + ms(10)), Ask::Send);
        // received: the next page of that size is a new request
        requests.done(key(64));
        assert_eq!(requests.ask(key(64), t0 + ms(20)), Ask::Send);
        // no answer yet: late, once for the log, then late still (never
        // asked again while it is out), until it comes
        assert_eq!(requests.ask(key(64), t0 + ms(19) + REQUEST_TIMEOUT), Ask::Wait);
        assert_eq!(requests.ask(key(64), t0 + ms(20) + REQUEST_TIMEOUT), Ask::Late { first: true });
        assert_eq!(requests.ask(key(64), t0 + ms(500) + REQUEST_TIMEOUT), Ask::Late { first: false });
        requests.done(key(64));
        assert_eq!(requests.ask(key(64), t0 + ms(600) + REQUEST_TIMEOUT), Ask::Send);
        assert_eq!(requests.ask(key(128), t0 + ms(30)), Ask::Wait);
    }

    #[test]
    fn pages_grow_from_small_to_large() {
        // 1024² with mips (5.3 MB a layer): single layers, then up to 32 MB
        let big = PageKey {
            width: 1024,
            height: 1024,
            mips: 11,
            format: TexelFormat::Rgba8,
        }
        .layer_bytes();
        assert_eq!(growth(big, 12), vec![1, 1, 1, 1, 2, 3, 4, 6, 6, 6, 6, 6]);
        // 64² with mips (21 KB a layer): 2 MB pages, then half the total
        let small = PageKey {
            width: 64,
            height: 64,
            mips: 7,
            format: TexelFormat::Rgba8,
        }
        .layer_bytes();
        assert_eq!(growth(small, 6), vec![96, 96, 96, 144, 216, 324]);
        // the free layers of a new page stay under a third of the size's memory
        let mut allocated = 0u64;
        for _ in 0..40 {
            let page = page_layers(small, allocated, 2048, ROOM) as u64 * small;
            allocated += page;
            assert!(page <= PAGE_FIRST_BYTES.max(allocated / 3 + small), "{page} of {allocated}");
        }
        // tiny textures are bounded by the layer limit, huge ones get one
        assert_eq!(page_layers(4, 0, 2048, ROOM), 2048);
        assert_eq!(page_layers(4, 0, 256, ROOM), 256);
        assert_eq!(page_layers(small, 1 << 40, 2048, ROOM), (PAGE_MAX_BYTES / small) as u32);
        assert_eq!(page_layers(small, 1 << 40, 1024, ROOM), 1024);
        assert_eq!(page_layers(100 << 20, 1 << 30, 2048, ROOM), 1);
    }

    #[test]
    fn a_small_card_begins_with_smaller_pages() {
        let small = PageKey::of_chain(TexelFormat::Rgba8, 64, 64, 7).layer_bytes();
        let tight = (SMALL_CARD_FIRST_BYTES, PAGE_MAX_BYTES);
        // 12 layers of 21 KB in place of 96, then half of what there is
        assert_eq!(growth_from(tight, small, 8), vec![12, 12, 12, 18, 27, 40, 60, 90]);
        // a page of one layer is no smaller
        let big = PageKey::of_chain(TexelFormat::Rgba8, 1024, 1024, 11).layer_bytes();
        assert_eq!(growth_from(tight, big, 12), growth(big, 12));
        // under pressure the common sizes still get the usual pages
        let pressed = (SMALL_CARD_FIRST_BYTES, PAGE_FIRST_BYTES);
        assert_eq!(page_layers(small, 64 << 20, 2048, pressed), 96);
        assert_eq!(page_layers(small, 0, 2048, pressed), 12);
        // few bindings are not spent on it
        for (pages, first) in [(512, PAGE_FIRST_BYTES), (1024, SMALL_CARD_FIRST_BYTES)] {
            let mut store = bare_store(4096, pages);
            assert_eq!(store.first_page, PAGE_FIRST_BYTES);
            store.start_small();
            assert_eq!(store.first_page, first);
        }
    }

    #[test]
    fn a_page_is_sized_by_what_it_takes_of_the_card() {
        let mut store = bare_store(4096, 1024);
        store.start_small();
        let first = |store: &PageStore, side: u32| {
            let key = PageKey::of_chain(TexelFormat::Bc7, side, side, 32 - side.leading_zeros());
            u64::from(store.next_page_layers(key)) * NVIDIA.chain(TexelFormat::Bc7, side, side)
        };
        // by its texels, one for the textures of 16 pixels takes seven times its room
        assert!(first(&store, 16) > 6 * SMALL_CARD_FIRST_BYTES);
        store.costs = &NVIDIA;
        for side in [4, 8, 16, 32, 64, 128] {
            let bytes = first(&store, side);
            assert!(
                (SMALL_CARD_FIRST_BYTES * 9 / 10..=SMALL_CARD_FIRST_BYTES).contains(&bytes),
                "{side}: {bytes}"
            );
        }
        // a cut chain has the texels alone
        let cut = PageKey::of_chain(TexelFormat::Rgba8, 64, 64, 3);
        assert_eq!(store.takes(cut), cut.layer_bytes());
    }

    #[test]
    fn small_pages_ignore_earlier_growth_but_still_fit_one_whole_layer() {
        let layer = PageKey::of_chain(TexelFormat::Rgba8, 256, 256, 9).layer_bytes();
        let allocated = 64 << 20;
        let tight = (PAGE_FIRST_BYTES, PAGE_FIRST_BYTES);
        let first = page_layers(layer, 0, MAX_LAYERS, ROOM);
        assert!(page_layers(layer, allocated, MAX_LAYERS, ROOM) > first);
        assert_eq!(page_layers(layer, allocated, MAX_LAYERS, tight), first);
        assert_eq!(page_layers(4, allocated, 256, tight), 256);
        assert_eq!(page_layers(4 << 20, allocated, MAX_LAYERS, tight), 1);
    }

    #[test]
    fn small_pages_leave_binding_room_and_yield_to_recovery() {
        let mut few = bare_store(4096, 1023);
        few.start_small();
        assert_eq!(few.page_growth_limit(), PAGE_MAX_BYTES);
        let mut store = bare_store(4096, 1024);
        assert_eq!(store.page_growth_limit(), PAGE_MAX_BYTES);
        store.start_small();
        let limit = store.page_growth_limit();
        assert_eq!(limit, 8 << 20);
        let size = (store.first_page, limit);
        assert_eq!(page_layers(1 << 20, 64 << 20, MAX_LAYERS, size), 8);
        // Even a single layer can be larger than the growth limit.
        assert_eq!(page_layers(12 << 20, 64 << 20, MAX_LAYERS, size), 1);

        store.pages.resize_with(512, || None);
        assert_eq!(store.page_growth_limit(), PAGE_MAX_BYTES);
        store.free_pages.push(Reverse(511));
        assert_eq!(store.page_growth_limit(), limit);
        store.recovery_target = Some(256 << 20);
        assert_eq!(store.page_growth_limit(), PAGE_FIRST_BYTES);
        store.free_pages.clear();
        // Eight bindings left, all available to recovery.
        store.pages.resize_with(1016, || None);
        store.page_bytes = 128 << 20;
        assert_eq!(store.page_growth_limit(), 16 << 20);
        store.recovery_target = None;
        assert_eq!(store.page_growth_limit(), PAGE_MAX_BYTES);
        store.free_pages.extend((3..1016).map(Reverse));
        assert_eq!(store.page_growth_limit(), limit);
    }

    #[test]
    fn recovery_pages_budget_both_binding_slots_and_bytes() {
        let mut store = bare_store(512, 64);
        store.pages.resize_with(2, || None); // two reserved bindings
        store.page_bytes = 2 * PAGE_FIRST_BYTES;
        let target = 256 << 20;
        store.recovery_target = Some(target);
        let layer = PageKey::of_chain(TexelFormat::Rgba8, 256, 256, 9).layer_bytes();
        let mut layers = 0;
        while layers < 373 {
            assert!(store.has_page_room());
            let growth = store.page_growth_limit();
            if store.pages.len() < 32 {
                assert_eq!(growth, PAGE_FIRST_BYTES);
            }
            let count = page_layers(layer, layers * layer, MAX_LAYERS, (store.first_page, growth)) as u64;
            layers += count;
            store.pages.push(None);
            store.page_bytes += count * layer;
        }
        assert!(store.has_page_room());
        assert!(store.page_bytes <= target);
        store.recovery_target = Some(store.page_bytes + PAGE_FIRST_BYTES);
        assert_eq!(store.page_growth_limit(), PAGE_FIRST_BYTES);
        store.recovery_target = Some(target);
        for i in 2..store.pages.len() {
            store.free_pages.push(Reverse(i as u32));
        }
        assert_eq!(store.page_growth_limit(), PAGE_FIRST_BYTES);
    }

    #[test]
    fn every_failed_page_counts_even_while_an_earlier_failure_delays_the_next_try() {
        let mut store = bare_store(64, 64);
        let key = PageKey::of_chain(TexelFormat::Rgba8, 256, 256, 9);
        let now = Instant::now();
        assert_eq!(store.page_failures, 0);
        store.page_failed(key, 96, "out of device memory", now);
        store.page_failed(key, 6, "out of device memory", now);
        assert_eq!(store.page_failures, 2);
    }

    #[test]
    fn layers_are_reused_lowest_first() {
        let mut a = LayerAlloc::new(3);
        assert_eq!([a.alloc(), a.alloc(), a.alloc(), a.alloc()], [Some(0), Some(1), Some(2), None]);
        assert_eq!(a.used(), 3);
        a.free(2);
        a.free(0);
        assert_eq!(a.used(), 1);
        assert_eq!([a.alloc(), a.alloc(), a.alloc()], [Some(0), Some(2), None]);
    }

    #[test]
    fn the_fullest_page_with_room_is_filled_first() {
        assert_eq!(pick_page([(1, 3, 4), (2, 10, 16), (3, 16, 16)].into_iter()), Some(2));
        // equal use: the lowest page
        assert_eq!(pick_page([(5, 2, 4), (4, 2, 8)].into_iter()), Some(4));
        assert_eq!(pick_page([(1, 4, 4)].into_iter()), None);
        assert_eq!(pick_page(std::iter::empty()), None);
    }

    #[test]
    fn compaction_empties_a_sparse_page_that_fits_elsewhere() {
        let kb = 1024;
        // a quarter used, fits in the free layers of page 1
        assert_eq!(compaction_pick(&[(1, 10, 16), (2, 4, 16)], kb, false), Some((2, 4)));
        // the emptiest candidate first
        assert_eq!(compaction_pick(&[(1, 2, 16), (2, 3, 16), (3, 10, 64)], kb, false), Some((1, 2)));
        // more than a quarter used
        assert_eq!(compaction_pick(&[(1, 10, 16), (2, 5, 16)], kb, false), None);
        // no room in the other pages
        assert_eq!(compaction_pick(&[(1, 15, 16), (2, 2, 16)], kb, false), None);
        // page 0 (reserved slots) never moves
        assert_eq!(compaction_pick(&[(0, 1, 2048), (1, 10, 16)], kb, false), None);
        // too much to copy at once (4 × 8 MB)
        assert_eq!(compaction_pick(&[(1, 40, 64), (2, 4, 16)], 8 << 20, false), None);
        assert_eq!(compaction_pick(&[(1, 1, 64), (2, 4, 16)], 8 << 20, false), Some((1, 1)));
    }

    #[test]
    fn eager_compaction_takes_any_page_that_fits_elsewhere() {
        let kb = 1024;
        // more than a quarter used: left alone as a rule, emptied under
        // memory pressure
        assert_eq!(compaction_pick(&[(1, 10, 16), (2, 5, 16)], kb, true), Some((2, 5)));
        // half-empty pages left by lowered textures: one goes into the other
        assert_eq!(compaction_pick(&[(1, 3, 5), (2, 2, 5)], 5 << 20, true), Some((2, 2)));
        // still only when the others have the room
        assert_eq!(compaction_pick(&[(1, 15, 16), (2, 2, 16)], kb, true), None);
        assert_eq!(compaction_pick(&[(1, 4, 5), (2, 4, 5)], 5 << 20, true), None);
        // page 0 never moves (the others may move into it), and never more
        // than a whole page to copy (5 × 8 MB)
        assert_eq!(compaction_pick(&[(0, 9, 16), (1, 10, 16)], kb, true), None);
        assert_eq!(compaction_pick(&[(0, 1, 2048), (1, 10, 16)], kb, true), Some((1, 10)));
        assert_eq!(compaction_pick(&[(1, 5, 64), (2, 60, 64)], 8 << 20, true), None);
        assert_eq!(compaction_pick(&[(1, 4, 64), (2, 60, 64)], 8 << 20, true), Some((1, 4)));
    }

    #[test]
    fn emptied_pages_are_destroyed_at_a_steady_pace() {
        let ms = Duration::from_millis;
        // a fast frame: one page, so that the backlog always shrinks
        assert_eq!(pages_to_destroy(300, ms(2)), 1);
        assert_eq!(pages_to_destroy(300, ms(5)), 1);
        // 30 frames a second: as many pages a second as at 200
        assert_eq!(pages_to_destroy(300, ms(33)), 8);
        assert_eq!(pages_to_destroy(300, ms(17)), 4);
        // a long frame does not release a burst
        assert_eq!(pages_to_destroy(300, ms(500)), PAGES_DESTROYED_PER_FRAME);
        assert_eq!(pages_to_destroy(3, ms(500)), 3);
        assert_eq!(pages_to_destroy(0, ms(500)), 0);
    }

    #[test]
    fn bound_length_follows_the_last_live_page() {
        assert_eq!(bound_for(None, 16384, true), 1);
        assert_eq!(bound_for(Some(0), 16384, true), 1);
        assert_eq!(bound_for(Some(299), 16384, true), 300);
        // without partially bound arrays every element is bound
        assert_eq!(bound_for(Some(3), 2048, false), 2048);
        assert!(page_locations_fit(&[0, 1, (299 << 16) | 7], bound_for(Some(299), 16384, true)));
        assert!(!page_locations_fit(&[0, 1, (300 << 16) | 7], bound_for(Some(299), 16384, true)));
        assert!(!page_locations_fit(&[0], 0));
    }

    #[test]
    fn out_of_range_texture_locations_fall_back_to_a_bound_page() {
        assert_eq!(safe_texture_page_index(7, 1), 0);
        assert_eq!(safe_texture_page_index((2 << 16) | 9, 3), 2);
        assert_eq!(safe_texture_page_index((3 << 16) | 9, 3), 0);
        assert_eq!(safe_texture_page_index(u32::MAX, 0), 0);
    }

    #[test]
    fn texture_location_buffer_reserves_word_zero_for_page_count() {
        assert_eq!(loc_buffer_offset(0), 4);
        assert_eq!(loc_buffer_offset(7), 32);
    }

    /// `texture_page_index` as common.wgsl defines it, with LF line endings
    /// (a Windows checkout has CRLF).
    fn page_helper() -> String {
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let start = common.find("fn texture_page_index(").expect("page helper in common.wgsl");
        let end = start + common[start..].find("\n}\n").expect("end of the page helper") + 2;
        common[start..end].to_owned()
    }

    #[test]
    fn the_overlay_page_lookup_is_the_scene_helper() {
        // rlva_overlay.wgsl has its own bindings: the same body, on its buffer
        let overlay = include_str!("shaders/rlva_overlay.wgsl").replace("\r\n", "\n");
        let expected = page_helper()
            .replace("fn texture_page_index(", "fn page_of(")
            .replace("tex_loc.", "locations.");
        assert!(
            overlay.contains(&expected),
            "rlva_overlay.wgsl's page_of differs from common.wgsl's texture_page_index"
        );
    }

    #[test]
    fn every_scene_page_lookup_uses_the_bound_page_helper() {
        let common = crate::common_wgsl();
        assert_eq!(common.matches("fn texture_page_index(").count(), 1);
        assert!(common.contains("let last_bound_page = max(tex_loc.page_count, 1u) - 1u;"));
        assert!(common.contains("return select(page, 0u, page > last_bound_page);"));
        let shader_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        for entry in std::fs::read_dir(shader_dir).expect("shader source directory") {
            let path = entry.expect("shader directory entry").path();
            if path.extension() != Some(std::ffi::OsStr::new("wgsl")) {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("WGSL shader source");
            for (at, _) in source.match_indices("tex_pages[") {
                assert!(
                    source[at..].starts_with("tex_pages[texture_page_index("),
                    "unbounded texture page lookup at {}:{at}",
                    path.display()
                );
            }
            // any other shader binding the page array (the RLVa overlay):
            // the table with its page-count header, never a raw page index
            if source.contains("binding_array<texture_2d_array<f32>>") {
                assert!(
                    !source.contains("@binding(2) var<storage, read> locations: array<u32>")
                        && !source.contains("@binding(2) var<storage, read> tex_loc: array<u32>"),
                    "flat texture location table in {}: the first word is the page count",
                    path.display()
                );
                assert!(!source.contains("[loc >> 16u]"), "unbounded page index in {}", path.display());
            }
        }
    }

    #[test]
    fn mips_chain() {
        let m = build_mips(8, 4, vec![255u8; 8 * 4 * 4], 16);
        let dims: Vec<_> = m.iter().map(|(w, h, _)| (*w, *h)).collect();
        assert_eq!(dims, vec![(8, 4), (4, 2), (2, 1), (1, 1)]);
        assert!(m.iter().all(|(w, h, d)| d.len() == (w * h * 4) as usize));
        assert_eq!(m[3].2, vec![255, 255, 255, 255]);
    }

    #[test]
    fn shrunk_key_drops_the_finest_levels() {
        let key = PageKey {
            width: 1024,
            height: 512,
            mips: 11,
            format: TexelFormat::Rgba8,
        };
        assert_eq!(
            shrunk_key(key, 2),
            Some(PageKey {
                width: 256,
                height: 128,
                mips: 9,
                format: TexelFormat::Rgba8,
            })
        );
        // down to the last level, never past it
        assert_eq!(
            shrunk_key(key, 10),
            Some(PageKey {
                width: 1,
                height: 1,
                mips: 1,
                format: TexelFormat::Rgba8,
            })
        );
        assert_eq!(shrunk_key(key, 11), None);
        assert_eq!(shrunk_key(key, 0), None);
        // sizes that are not powers of two halve as their mip chain does
        let odd = PageKey {
            width: 48,
            height: 6,
            mips: 6,
            format: TexelFormat::Rgba8,
        };
        assert_eq!(
            shrunk_key(odd, 3),
            Some(PageKey {
                width: 6,
                height: 1,
                mips: 3,
                format: TexelFormat::Rgba8,
            })
        );
        // the memory of a layer falls by about four per level dropped
        let small = shrunk_key(key, 1).expect("one level dropped");
        assert!(small.layer_bytes() * 4 >= key.layer_bytes() && small.layer_bytes() * 3 < key.layer_bytes());
    }

    /// Texels of test texture `i` at a level: a value proper to the texture,
    /// the level and the texel.
    fn texels(i: u32, w: u32, h: u32, level: u32) -> Vec<u8> {
        let (lw, lh) = (level_dim(w, level), level_dim(h, level));
        (0..lw * lh)
            .flat_map(|t| [i as u8, (i >> 8) as u8, level as u8 * 16 + (t % 16) as u8, (t / 16) as u8])
            .collect()
    }

    /// What the render thread does with a frame: the journal in order, then
    /// the frame's copies, then the staging memory that comes back.
    fn run_frame(queue: &wgpu::Queue, writes: &RefCell<GpuWrites>, uploads: &mut UploadQueue) {
        writes.borrow_mut().replay(&mut QueueSink(queue));
        let mut frame = uploads.take_frame();
        queue.submit(frame.take_commands());
        frame.after_submit(queue);
    }

    /// Read every level of a slot back from its page.
    fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, store: &PageStore, slot: u32) -> Vec<Vec<u8>> {
        let s = store.slots[slot as usize].as_ref().expect("live slot");
        let page = store.page(s.page).expect("live page");
        assert_eq!(store.loc[slot as usize], pack(s.page, s.layer));
        let k = s.key;
        // (rows of blocks for a BC7 page: the read-back gives the blocks)
        let rows: u32 = (0..k.mips).map(|l| k.format.rows(level_dim(k.height, l))).sum();
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(rows as u64 * 256),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut offset = 0u64;
        for l in 0..k.mips {
            let (w, h) = k.format.copy_extent(level_dim(k.width, l), level_dim(k.height, l));
            let h_rows = k.format.rows(h);
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &page.memory.texture,
                    mip_level: l,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: s.layer },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(h_rows),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            offset += h_rows as u64 * 256;
        }
        queue.submit(std::iter::once(enc.finish()));
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = buf.slice(..).get_mapped_range().expect("mapped read-back").to_vec();
        let mut out = Vec::new();
        let mut row = 0usize;
        for l in 0..k.mips {
            let (w, h) = (level_dim(k.width, l), level_dim(k.height, l));
            let (w, h) = (k.format.row_bytes(w) as usize, k.format.rows(h) as usize);
            let mut level = Vec::new();
            for y in 0..h {
                let start = (row + y) * 256;
                level.extend_from_slice(&data[start..start + w]);
            }
            row += h;
            out.push(level);
        }
        out
    }

    /// The read-back helper has a 256 byte pitch. Use a tall texture so
    /// that the largest levels can move while every row fits that pitch.
    #[test]
    #[ignore]
    fn streamed_rgba_keeps_preview_levels_and_round_trips_every_alpha() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut store = PageStore::new(4096, 64, device.limits().max_texture_array_layers.min(MAX_LAYERS), 4096);
        let mut writes = GpuWrites::default();
        let white = [MipLevel {
            width: 1,
            height: 1,
            data: &[255; 4],
        }];
        for _ in 0..RESERVED {
            store.create(&device, &mut writes, &white).expect("reserved slot");
        }
        let slot = store.create_placeholder().expect("placeholder");
        for (index, side) in [256, 1024].into_iter().enumerate() {
            let mut levels = build_mips(64, 2048, texels(index as u32, 64, 2048, 0), 16);
            let expected: Vec<_> = levels.iter().map(|(_, _, px)| px.clone()).collect();
            assert!(store.replace_rgba(&device, &mut writes, slot, RgbaChain::Streamed(&mut levels, side)));
            for ((w, h, data), original) in levels.iter().zip(&expected) {
                if (*w).max(*h) > side {
                    assert!(data.is_empty());
                } else {
                    assert_eq!(data, original);
                }
            }
            writes.replay(&mut QueueSink(&queue));
            assert_eq!(read_back(&device, &queue, &store, slot), expected);
        }
    }

    /// GPU round trip: textures created, upgraded (in place and to another
    /// size), freed, and a sparse page compacted; every live slot must read
    /// back its own texels at every level. Needs a GPU, so not run by
    /// check.ps1: `cargo test -p aurora-render pages_round_trip -- --ignored`.
    #[test]
    #[ignore]
    fn pages_round_trip_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        // default limits: 256 layers, so 16×16 textures fill pages of 256
        let max_layers = device.limits().max_texture_array_layers.min(MAX_LAYERS);
        assert_eq!(max_layers, 256);
        let mut store = PageStore::new(4096, 64, max_layers, 4096);
        let writes = RefCell::new(GpuWrites::default());
        for _ in 0..RESERVED {
            store.create(
                &device,
                &mut writes.borrow_mut(),
                &[MipLevel {
                    width: 1,
                    height: 1,
                    data: &[255; 4],
                }],
            );
        }
        let upload = |store: &mut PageStore, i: u32, size: u32, slot: Option<u32>| {
            let levels: Vec<Vec<u8>> = (0..5).map(|l| texels(i, size, size, l)).collect();
            let mips: Vec<MipLevel> = levels
                .iter()
                .enumerate()
                .map(|(l, d)| MipLevel {
                    width: level_dim(size, l as u32),
                    height: level_dim(size, l as u32),
                    data: d,
                })
                .collect();
            match slot {
                Some(s) => {
                    assert!(store.replace(&device, &mut writes.borrow_mut(), s, &mips));
                    s
                }
                None => store.create(&device, &mut writes.borrow_mut(), &mips).expect("slot"),
            }
        };
        // 600 textures of 16×16 (5 levels): pages 1, 2 (256 each) and 3
        let mut live: Vec<(u32, u32, u32)> = (0..600).map(|i| (upload(&mut store, i, 16, None), i, 16)).collect();
        assert_eq!(store.by_key.len(), 2);
        // free every other one: page 3 is left with 44 of 256 layers
        let (gone, kept): (Vec<_>, Vec<_>) = live.into_iter().partition(|&(_, i, _)| i % 2 == 0);
        for (slot, _, _) in gone {
            store.free(slot);
            assert_eq!(store.loc[slot as usize], WHITE_LOC);
        }
        live = kept;
        // upgrades: same size in place, then a larger size (moves page)
        for entry in live.iter_mut().take(20) {
            entry.1 += 1000;
            upload(&mut store, entry.1, 16, Some(entry.0));
        }
        for entry in live.iter_mut().skip(20).take(20) {
            entry.1 += 2000;
            entry.2 = 32;
            upload(&mut store, entry.1, 32, Some(entry.0));
        }
        let before = store.page(3).map(|p| p.layers.used());
        assert!(before.is_some_and(|u| u * 4 <= 256), "{before:?}");
        let mut uploads = UploadQueue::new(&device, true);
        store.compact(&device, &mut uploads);
        run_frame(&queue, &writes, &mut uploads);
        assert!(store.page(3).is_none(), "page 3 emptied and dropped");
        assert!(store.dropped);
        for &(slot, i, size) in &live {
            let got = read_back(&device, &queue, &store, slot);
            for (l, level) in got.iter().enumerate() {
                assert_eq!(level, &texels(i, size, size, l as u32), "slot {slot} texture {i} level {l}");
            }
        }
        assert_eq!(store.live as usize, live.len() + RESERVED as usize);
    }

    /// GPU check of the reductions: textures lose their finest levels on the
    /// GPU and must read back, in their smaller layer, the texels their
    /// coarser levels held; the layers they leave are reused by new textures
    /// in the same frame without spoiling the copies, their memory is given
    /// back, and what cannot be reduced is refused.
    /// `cargo test -p aurora-render shrink -- --ignored`.
    #[test]
    #[ignore]
    fn textures_shrink_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let max_layers = device.limits().max_texture_array_layers.min(MAX_LAYERS);
        let mut store = PageStore::new(4096, 64, max_layers, 4096);
        let writes = RefCell::new(GpuWrites::default());
        for _ in 0..RESERVED {
            store.create(
                &device,
                &mut writes.borrow_mut(),
                &[MipLevel {
                    width: 1,
                    height: 1,
                    data: &[255; 4],
                }],
            );
        }
        // 64×32 textures with their whole chain (7 levels)
        let create = |store: &mut PageStore, i: u32| {
            let levels: Vec<Vec<u8>> = (0..7).map(|l| texels(i, 64, 32, l)).collect();
            let mips: Vec<MipLevel> = levels
                .iter()
                .enumerate()
                .map(|(l, d)| MipLevel {
                    width: level_dim(64, l as u32),
                    height: level_dim(32, l as u32),
                    data: d,
                })
                .collect();
            store.create(&device, &mut writes.borrow_mut(), &mips).expect("slot")
        };
        // (the reserved slots count here; the table leaves them out)
        let reserved = store.bytes;
        let slots: Vec<u32> = (0..40).map(|i| create(&mut store, i)).collect();
        let mut uploads = UploadQueue::new(&device, true);
        run_frame(&queue, &writes, &mut uploads);
        let full = store.bytes - reserved;
        let layer = PageKey {
            width: 64,
            height: 32,
            mips: 7,
            format: TexelFormat::Rgba8,
        }
        .layer_bytes();
        assert_eq!(full, 40 * layer);
        // every other texture loses 1 to 3 levels
        let dropped = |i: u32| if i.is_multiple_of(2) { 1 + i / 2 % 3 } else { 0 };
        for (i, &slot) in slots.iter().enumerate() {
            let k = dropped(i as u32);
            assert_eq!(store.shrink(&device, &mut uploads, slot, k), k > 0, "texture {i}");
        }
        // what cannot be reduced: the whole chain, a reserved slot, a
        // placeholder, a free slot
        assert!(!store.shrink(&device, &mut uploads, slots[1], 7));
        assert!(!store.shrink(&device, &mut uploads, WHITE, 1));
        let waiting = store.create_placeholder().expect("placeholder slot");
        assert!(!store.shrink(&device, &mut uploads, waiting, 1));
        store.free(waiting);
        assert!(!store.shrink(&device, &mut uploads, waiting, 1));
        // new textures take the layers just left (staged uploads are copies
        // recorded after the reductions, in the same encoder)
        let chains: Vec<(u32, StagedTexture)> = (100..110)
            .map(|i| {
                let levels: Vec<Vec<u8>> = (0..7).map(|l| texels(i, 64, 32, l)).collect();
                let chain: Vec<(u32, u32, &[u8])> = levels
                    .iter()
                    .enumerate()
                    .map(|(l, d)| (level_dim(64, l as u32), level_dim(32, l as u32), d.as_slice()))
                    .collect();
                (i, StagedTexture::new(uploads.pool(), &chain).expect("staging room"))
            })
            .collect();
        uploads.prepare();
        let staged: Vec<(u32, u32)> = chains
            .iter()
            .map(|(i, texture)| {
                assert!(texture.data.ready());
                let slot = store.create_placeholder().expect("slot");
                assert!(store.replace_staged(&device, &mut uploads, slot, texture));
                (slot, *i)
            })
            .collect();
        drop(chains);
        run_frame(&queue, &writes, &mut uploads);
        for (i, &slot) in slots.iter().enumerate() {
            let k = dropped(i as u32);
            let got = read_back(&device, &queue, &store, slot);
            assert_eq!(got.len() as u32, 7 - k, "texture {i}");
            for (l, level) in got.iter().enumerate() {
                assert_eq!(
                    level,
                    &texels(i as u32, 64, 32, l as u32 + k),
                    "texture {i} level {l} after dropping {k}"
                );
            }
        }
        for &(slot, i) in &staged {
            let got = read_back(&device, &queue, &store, slot);
            for (l, level) in got.iter().enumerate() {
                assert_eq!(level, &texels(i, 64, 32, l as u32), "new texture {i} level {l}");
            }
        }
        let small: u64 = (0..40u32)
            .map(|i| {
                shrunk_key(
                    PageKey {
                        width: 64,
                        height: 32,
                        mips: 7,
                        format: TexelFormat::Rgba8,
                    },
                    dropped(i),
                )
                .map_or(layer, |k| k.layer_bytes())
            })
            .sum();
        assert_eq!(store.bytes - reserved, small + 10 * layer);
        assert!(small < full * 3 / 4, "{small} of {full}");
        assert_eq!(store.live as usize, 50 + RESERVED as usize);
    }

    /// GPU check of the shared placeholder: slots of textures still loading
    /// show the one grey layer without owning it; their first texels (even
    /// 1×1 ones, the placeholder's own size) go to a layer of their own and
    /// BC7 chains staged by a job land block for block in pages of their
    /// own, levels under one block and sizes that are not a power of two
    /// included; an RGBA8 chain then moves the slot back to an RGBA8 page.
    /// `cargo test -p aurora-render bc7_pages -- --ignored`.
    #[test]
    #[ignore]
    fn bc7_pages_round_trip_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        if !adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            eprintln!("no BC texture compression: skipped");
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::TEXTURE_COMPRESSION_BC,
            ..Default::default()
        }))
        .expect("GPU device");
        let max_layers = device.limits().max_texture_array_layers.min(MAX_LAYERS);
        let mut store = PageStore::new(4096, 64, max_layers, 4096);
        let writes = RefCell::new(GpuWrites::default());
        for slot in 0..RESERVED {
            let created = store.create(
                &device,
                &mut writes.borrow_mut(),
                &[MipLevel {
                    width: 1,
                    height: 1,
                    data: &[slot as u8; 4],
                }],
            );
            assert_eq!(created, Some(slot));
        }
        let mut uploads = UploadQueue::new(&device, true);
        // blocks proper to the texture, the level and the block
        let blocks = |i: u8, w: u32, h: u32| -> Vec<Vec<u8>> {
            (0..32 - w.max(h).leading_zeros())
                .map(|l| {
                    let n = TexelFormat::Bc7.level_bytes(level_dim(w, l), level_dim(h, l)) as usize;
                    (0..n)
                        .map(|b| i.wrapping_mul(31) ^ (l as u8 * 16) ^ (b / 16) as u8 ^ (b as u8 % 16))
                        .collect()
                })
                .collect()
        };
        let sizes = [(64u32, 64u32), (64, 64), (16, 8), (40, 12), (4, 4)];
        let mut slots = Vec::new();
        for (i, &(w, h)) in sizes.iter().enumerate() {
            let slot = store.create_placeholder().expect("slot");
            let data = blocks(i as u8, w, h);
            let levels: Vec<(u32, u32, &[u8])> = data
                .iter()
                .enumerate()
                .map(|(l, d)| (level_dim(w, l as u32), level_dim(h, l as u32), d.as_slice()))
                .collect();
            let staged = StagedTexture::with_format(uploads.pool(), TexelFormat::Bc7, &levels).expect("staging room");
            uploads.prepare();
            // refused without the device feature, accepted with it
            assert!(!store.replace_staged(&device, &mut uploads, slot, &staged));
            store.bc7 = true;
            assert!(store.replace_staged(&device, &mut uploads, slot, &staged));
            store.bc7 = false;
            drop(staged);
            run_frame(&queue, &writes, &mut uploads);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            slots.push((slot, data));
        }
        for (slot, data) in &slots {
            assert_eq!(&read_back(&device, &queue, &store, *slot), data, "slot {slot}");
        }
        // the two 64 × 64 share a page, apart from the RGBA8 pages
        let key = |store: &PageStore, slot: u32| store.slots[slot as usize].as_ref().map(|s| (s.page, s.key.format));
        assert_eq!(key(&store, slots[0].0), key(&store, slots[1].0));
        assert_eq!(key(&store, slots[0].0).map(|k| k.1), Some(TexelFormat::Bc7));
        assert_ne!(key(&store, slots[0].0).map(|k| k.0), Some(0));
        // a quarter of the RGBA8 size (64 × 64 with 7 levels: 4 levels of
        // whole blocks, 3 of one block)
        assert_eq!(
            store.slots[slots[0].0 as usize].as_ref().map(|s| s.key.layer_bytes()),
            Some((256 + 64 + 16 + 4 + 1 + 1 + 1) * 16)
        );
        // an RGBA8 chain of the same size: another page, the BC7 layer freed
        let slot = slots[0].0;
        let rgba: Vec<Vec<u8>> = (0..7).map(|l| texels(9, 64, 64, l)).collect();
        let mips: Vec<MipLevel> = rgba
            .iter()
            .enumerate()
            .map(|(l, d)| MipLevel {
                width: level_dim(64, l as u32),
                height: level_dim(64, l as u32),
                data: d,
            })
            .collect();
        assert!(store.replace(&device, &mut writes.borrow_mut(), slot, &mips));
        run_frame(&queue, &writes, &mut uploads);
        assert_eq!(read_back(&device, &queue, &store, slot), rgba);
        assert_eq!(key(&store, slot).map(|k| k.1), Some(TexelFormat::Rgba8));
        assert_eq!(read_back(&device, &queue, &store, slots[1].0), slots[1].1);
        // memory to give back: the finest level dropped on the GPU, the
        // others block for block in a BC7 page of the smaller size
        assert!(store.shrink(&device, &mut uploads, slots[1].0, 1));
        run_frame(&queue, &writes, &mut uploads);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert_eq!(read_back(&device, &queue, &store, slots[1].0), slots[1].1[1..]);
        assert_eq!(
            store.slots[slots[1].0 as usize].as_ref().map(|s| (s.key.width, s.key.format)),
            Some((32, TexelFormat::Bc7))
        );
        // 40 × 12 would start at 20 × 6, which is not whole blocks: kept
        assert!(!store.shrink(&device, &mut uploads, slots[3].0, 1));
        assert_eq!(read_back(&device, &queue, &store, slots[3].0), slots[3].1);
    }

    /// leave it untouched, and freeing them does not release it.
    /// `cargo test -p aurora-render placeholders -- --ignored`.
    #[test]
    #[ignore]
    fn placeholders_share_one_layer_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let max_layers = device.limits().max_texture_array_layers.min(MAX_LAYERS);
        let mut store = PageStore::new(4096, 64, max_layers, 4096);
        // the journal of the frame, replayed before each read-back
        let mut writes = GpuWrites::default();
        const GREY: [u8; 4] = [148, 148, 156, 255];
        for slot in 0..RESERVED {
            let texel = if slot == PLACEHOLDER { GREY } else { [slot as u8; 4] };
            let created = store.create(
                &device,
                &mut writes,
                &[MipLevel {
                    width: 1,
                    height: 1,
                    data: &texel,
                }],
            );
            assert_eq!(created, Some(slot));
        }
        let (bytes, pages) = (store.bytes, store.pages.len());
        let grey_loc = store.loc[PLACEHOLDER as usize];
        let waiting: Vec<u32> = (0..300).map(|_| store.create_placeholder().expect("slot")).collect();
        // no layer taken, nothing allocated, every slot shows the grey texel
        assert_eq!((store.bytes, store.pages.len()), (bytes, pages));
        assert_eq!(store.live, RESERVED + 300);
        assert!(waiting.iter().all(|&s| store.loc[s as usize] == grey_loc));
        assert_eq!(store.page(0).map(|p| p.layers.used()), Some(RESERVED));
        // (placeholders recorded nothing: the journal only holds the reserved texels)
        writes.replay(&mut QueueSink(&queue));
        assert!(writes.is_empty());
        assert_eq!(read_back(&device, &queue, &store, waiting[7]), vec![GREY.to_vec()]);
        // first texels of a texture: a layer of its own
        let levels: Vec<Vec<u8>> = (0..5).map(|l| texels(42, 16, 16, l)).collect();
        let mips: Vec<MipLevel> = levels
            .iter()
            .enumerate()
            .map(|(l, d)| MipLevel {
                width: level_dim(16, l as u32),
                height: level_dim(16, l as u32),
                data: d,
            })
            .collect();
        assert!(store.needs_page(waiting[0], TexelFormat::Rgba8, 16, 16, 5));
        assert!(store.replace(&device, &mut writes, waiting[0], &mips));
        writes.replay(&mut QueueSink(&queue));
        assert_ne!(store.loc[waiting[0] as usize], grey_loc);
        assert_eq!(read_back(&device, &queue, &store, waiting[0]), levels);
        // a 1×1 texture has the placeholder's size: not written over it
        let one = [MipLevel {
            width: 1,
            height: 1,
            data: &[9, 8, 7, 6],
        }];
        assert!(store.needs_page(waiting[1], TexelFormat::Rgba8, 1, 1, 1) || store.page(0).is_some_and(|p| p.layers.used() < p.layers.len));
        assert!(store.replace(&device, &mut writes, waiting[1], &one));
        writes.replay(&mut QueueSink(&queue));
        assert_ne!(store.loc[waiting[1] as usize], grey_loc);
        assert_eq!(read_back(&device, &queue, &store, waiting[1]), vec![vec![9, 8, 7, 6]]);
        assert_eq!(read_back(&device, &queue, &store, PLACEHOLDER), vec![GREY.to_vec()]);
        assert_eq!(read_back(&device, &queue, &store, waiting[2]), vec![GREY.to_vec()]);
        // the media path refuses to draw into the shared layer
        // (TextureTable::write_region checks `shared`); frees leave it alone
        for &s in &waiting {
            store.free(s);
            assert_eq!(store.loc[s as usize], WHITE_LOC);
        }
        assert_eq!(store.live, RESERVED);
        assert_eq!(store.bytes, bytes);
        assert_eq!(store.page(0).map(|p| p.layers.used()), Some(RESERVED));
        assert_eq!(read_back(&device, &queue, &store, PLACEHOLDER), vec![GREY.to_vec()]);
        // freed slots are handed out again, as placeholders too
        let again = store.create_placeholder().expect("slot");
        assert!(waiting.contains(&again));
        assert_eq!(store.loc[again as usize], grey_loc);
    }

    /// A journal write lost (its staging refused, write_staging.rs) into a
    /// layer it had just given its slot: once the frame is answered, the
    /// slot shows what it showed before, not the layer's leftovers; the
    /// texture sent again lands; a write over the slot's own layer leaves
    /// its older texels; one written into since, in its frame or the next,
    /// shows the placeholder too; a derived normal's lost upgrade shows the
    /// flat normal. `cargo test --workspace lost_write -- --ignored`.
    #[test]
    #[ignore]
    fn a_lost_write_into_a_new_layer_shows_the_placeholder_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let max_layers = device.limits().max_texture_array_layers.min(MAX_LAYERS);
        let mut store = PageStore::new(4096, 64, max_layers, 4096);
        let mut writes = GpuWrites::default();
        const GREY: [u8; 4] = [148, 148, 156, 255];
        for slot in 0..RESERVED {
            let texel = if slot == PLACEHOLDER { GREY } else { [slot as u8; 4] };
            let one = [MipLevel {
                width: 1,
                height: 1,
                data: &texel,
            }];
            assert_eq!(store.create(&device, &mut writes, &one), Some(slot));
        }
        writes.replay(&mut QueueSink(&queue));
        store.writes_sent(0);
        assert_eq!(store.lost_in_frame(0, &[]), 0);
        let chain = |seed: u32| -> Vec<Vec<u8>> { (0..5).map(|l| texels(seed, 16, 16, l)).collect() };
        let as_mips = |levels: &[Vec<u8>]| -> Vec<(u32, Vec<u8>)> {
            levels
                .iter()
                .enumerate()
                .map(|(l, d)| (level_dim(16, l as u32), d.clone()))
                .collect()
        };
        let replace = |store: &mut PageStore, writes: &mut GpuWrites, slot: u32, levels: &[Vec<u8>]| {
            let owned = as_mips(levels);
            let m: Vec<MipLevel> = owned
                .iter()
                .map(|(d, data)| MipLevel {
                    width: *d,
                    height: *d,
                    data,
                })
                .collect();
            store.replace(&device, writes, slot, &m)
        };
        let (bytes, used) = (store.bytes, store.page(0).map(|p| p.layers.used()));
        // first texels of a loading texture, lost: the grey again, its layer freed
        let waiting = store.create_placeholder().expect("slot");
        let first = chain(1);
        assert!(replace(&mut store, &mut writes, waiting, &first));
        assert_ne!(store.loc[waiting as usize], store.loc[PLACEHOLDER as usize]);
        writes.clear();
        store.writes_sent(1);
        assert_eq!(store.lost_in_frame(1, &[waiting]), 1);
        assert_eq!(store.loc[waiting as usize], store.loc[PLACEHOLDER as usize]);
        assert_eq!((store.bytes, store.page(0).map(|p| p.layers.used())), (bytes, used));
        assert_eq!(read_back(&device, &queue, &store, waiting), vec![GREY.to_vec()]);
        // sent again, it lands
        assert!(replace(&mut store, &mut writes, waiting, &first));
        writes.replay(&mut QueueSink(&queue));
        store.writes_sent(2);
        assert_eq!(store.lost_in_frame(2, &[]), 0);
        assert_eq!(read_back(&device, &queue, &store, waiting), first);
        // a same-size reload lost: written over in place, its texels stand
        let loc = store.loc[waiting as usize];
        assert!(replace(&mut store, &mut writes, waiting, &chain(2)));
        writes.clear();
        store.writes_sent(3);
        assert_eq!(store.lost_in_frame(3, &[waiting]), 0);
        assert_eq!(store.loc[waiting as usize], loc);
        assert_eq!(read_back(&device, &queue, &store, waiting), first);
        // a derived normal lost: the flat normal again
        let normal = store.create_shared(FLAT_NORMAL).expect("slot");
        assert!(replace(&mut store, &mut writes, normal, &chain(3)));
        writes.clear();
        store.writes_sent(4);
        assert_eq!(store.lost_in_frame(4, &[normal]), 1);
        assert_eq!(store.loc[normal as usize], store.loc[FLAT_NORMAL as usize]);
        // a texture made at once, lost: the loading grey
        let made = {
            let owned = as_mips(&chain(4));
            let m: Vec<MipLevel> = owned
                .iter()
                .map(|(d, data)| MipLevel {
                    width: *d,
                    height: *d,
                    data,
                })
                .collect();
            store.create(&device, &mut writes, &m).expect("slot")
        };
        writes.clear();
        store.writes_sent(5);
        assert_eq!(store.lost_in_frame(5, &[made]), 1);
        assert_eq!(read_back(&device, &queue, &store, made), vec![GREY.to_vec()]);
        // made, then written into in the same frame (a media texture: its
        // black, then its frame's rect), both lost: the loading grey
        let made_into = |store: &mut PageStore, writes: &mut GpuWrites, seed: u32| {
            let owned = as_mips(&chain(seed));
            let m: Vec<MipLevel> = owned
                .iter()
                .map(|(d, data)| MipLevel {
                    width: *d,
                    height: *d,
                    data,
                })
                .collect();
            let slot = store.create(&device, writes, &m).expect("slot");
            store.touch(slot);
            slot
        };
        let media = made_into(&mut store, &mut writes, 5);
        writes.clear();
        store.writes_sent(6);
        assert_eq!(store.lost_in_frame(6, &[media]), 1);
        assert_eq!(read_back(&device, &queue, &store, media), vec![GREY.to_vec()]);
        // made in one frame, written into in the next before the first is
        // answered (the render thread answers a frame late), both lost
        let late = made_into(&mut store, &mut writes, 6);
        writes.clear();
        store.writes_sent(7);
        store.touch(late);
        store.writes_sent(8);
        assert_eq!(store.lost_in_frame(7, &[late]), 1);
        assert_eq!(store.lost_in_frame(8, &[late]), 0);
        assert_eq!(read_back(&device, &queue, &store, late), vec![GREY.to_vec()]);
        // a derived normal whose texels landed, then a lost upgrade to
        // another size: the flat normal again, not the loading grey
        assert!(replace(&mut store, &mut writes, normal, &chain(3)));
        writes.replay(&mut QueueSink(&queue));
        store.writes_sent(9);
        assert_eq!(store.lost_in_frame(9, &[]), 0);
        assert_eq!(read_back(&device, &queue, &store, normal), chain(3));
        let bigger: Vec<Vec<u8>> = (0..6).map(|l| texels(7, 32, 32, l)).collect();
        let m: Vec<MipLevel> = bigger
            .iter()
            .enumerate()
            .map(|(l, data)| MipLevel {
                width: level_dim(32, l as u32),
                height: level_dim(32, l as u32),
                data,
            })
            .collect();
        assert!(store.replace(&device, &mut writes, normal, &m));
        writes.clear();
        store.writes_sent(10);
        assert_eq!(store.lost_in_frame(10, &[normal]), 1);
        assert_eq!(store.loc[normal as usize], store.loc[FLAT_NORMAL as usize]);
        assert_eq!(read_back(&device, &queue, &store, normal), vec![vec![FLAT_NORMAL as u8; 4]]);
        // the media texture's owner fills it again whole
        // (`MediaManager::texture_lost`: its next frame is fresh, a
        // `replace_texture` of the full size): a layer of its own again, so
        // `TextureTable::write_region` draws its rects into it
        assert!(replace(&mut store, &mut writes, media, &chain(5)));
        writes.replay(&mut QueueSink(&queue));
        store.writes_sent(11);
        assert_eq!(store.lost_in_frame(11, &[]), 0);
        assert!(!store.slots[media as usize].as_ref().expect("slot").shared);
        assert_eq!(read_back(&device, &queue, &store, media), chain(5));
        // a page table with no room left: no page is made for a new size
        // (made then dropped, at each texture that asks again)
        let mut full = PageStore::new(64, 1, max_layers, 4096);
        let one = [MipLevel {
            width: 1,
            height: 1,
            data: &GREY,
        }];
        assert!(full.create(&device, &mut writes, &one).is_some());
        let big = vec![7u8; 32 * 32 * 4];
        let other = [MipLevel {
            width: 32,
            height: 32,
            data: &big,
        }];
        let made = full.made.inline;
        assert!(full.create(&device, &mut writes, &other).is_none());
        assert!(full.refused_for_memory);
        assert_eq!(full.page_failures, 0);
        assert!(full.create(&device, &mut writes, &one).is_some());
        assert!(!full.refused_for_memory);
        assert_eq!(full.made.inline, made, "no page made");
        writes.clear();
    }

    /// Randomized GPU check of the page store: creations, upgrades to the
    /// same or another size, frees, slot reuse and compaction interleaved
    /// (as streaming and eviction do), with every live slot read back from
    /// its location at regular intervals. `cargo test -p aurora-render
    /// pages_fuzz -- --ignored`.
    #[test]
    #[ignore]
    fn pages_fuzz_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        // small pages so that sizes spread over several pages and compact
        let mut store = PageStore::new(4096, 512, 16, 4096);
        let mut uploads = UploadQueue::new(&device, true);
        let writes = RefCell::new(GpuWrites::default());
        for _ in 0..RESERVED {
            store.create(
                &device,
                &mut writes.borrow_mut(),
                &[MipLevel {
                    width: 1,
                    height: 1,
                    data: &[255; 4],
                }],
            );
        }
        let sizes = [(1, 1), (4, 4), (8, 8), (16, 16), (16, 8), (8, 16), (12, 12), (32, 32)];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let upload = |store: &mut PageStore, uploads: &mut UploadQueue, id: u32, (w, h): (u32, u32), slot: Option<u32>| {
            let count = 32 - w.max(h).leading_zeros();
            let levels: Vec<Vec<u8>> = (0..count).map(|l| texels(id, w, h, l)).collect();
            let mips: Vec<MipLevel> = levels
                .iter()
                .enumerate()
                .map(|(l, d)| MipLevel {
                    width: level_dim(w, l as u32),
                    height: level_dim(h, l as u32),
                    data: d,
                })
                .collect();
            match slot {
                // every other upgrade staged as a decode job does: copies
                // in the upload encoder, submitted with the frame
                Some(s) if id.is_multiple_of(2) => {
                    let staged_levels: Vec<(u32, u32, &[u8])> = mips.iter().map(|m| (m.width, m.height, m.data)).collect();
                    let staged = StagedTexture::new(uploads.pool(), &staged_levels).expect("staging room");
                    uploads.prepare();
                    assert!(staged.data.ready());
                    let done = store.replace_staged(&device, uploads, s, &staged);
                    drop(staged);
                    run_frame(&queue, &writes, uploads);
                    // wait for the GPU: the chunks are mapped again
                    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                    done.then_some(s)
                }
                Some(s) => store.replace(&device, &mut writes.borrow_mut(), s, &mips).then_some(s),
                None => store.create(&device, &mut writes.borrow_mut(), &mips),
            }
        };
        // slot -> (texture id, size)
        let mut live: std::collections::BTreeMap<u32, (u32, (u32, u32))> = Default::default();
        let mut next_id = 1u32;
        for step in 0..3000 {
            match rand(10) {
                0..=3 => {
                    // a new texture starts as a 1×1 placeholder
                    let slot = upload(&mut store, &mut uploads, next_id, (1, 1), None).expect("slot");
                    assert!(!live.contains_key(&slot), "slot {slot} handed out twice");
                    live.insert(slot, (next_id, (1, 1)));
                    next_id += 1;
                }
                4..=6 if !live.is_empty() => {
                    // upgrade (sometimes to the same size: in place)
                    let slot = *live.keys().nth(rand(live.len())).expect("slot");
                    let size = sizes[rand(sizes.len())];
                    assert_eq!(upload(&mut store, &mut uploads, next_id, size, Some(slot)), Some(slot));
                    live.insert(slot, (next_id, size));
                    next_id += 1;
                }
                7..=8 if !live.is_empty() => {
                    let slot = *live.keys().nth(rand(live.len())).expect("slot");
                    store.free(slot);
                    live.remove(&slot);
                }
                _ => {
                    store.compact(&device, &mut uploads);
                    // a submit in the middle of a frame, kept in its place
                    // by the journal
                    uploads.flush(&mut writes.borrow_mut(), None);
                }
            }
            if step % 250 == 249 {
                run_frame(&queue, &writes, &mut uploads);
                for (&slot, &(id, (w, h))) in &live {
                    let got = read_back(&device, &queue, &store, slot);
                    for (l, level) in got.iter().enumerate() {
                        assert_eq!(level, &texels(id, w, h, l as u32), "step {step} slot {slot} texture {id} level {l}");
                    }
                }
                // owners and slots agree
                for (p, page) in store.pages.iter().enumerate() {
                    let Some(page) = page else { continue };
                    for (layer, &owner) in page.owners.iter().enumerate() {
                        if owner != NO_SLOT {
                            let s = store.slots[owner as usize].as_ref().expect("owner is live");
                            assert_eq!((s.page, s.layer), (p as u32, layer as u32));
                        }
                    }
                }
            }
        }
        assert_eq!(store.live as usize, live.len() + RESERVED as usize);
    }

    /// The page thread on the GPU: a streamed upload waits for the first
    /// page of its size, the next page is ready before the first is full
    /// while uploads wait behind, and a spare page nothing took is
    /// destroyed. `cargo test --workspace pages_come_from_the_page_thread -- --ignored`.
    #[test]
    #[ignore]
    fn pages_come_from_the_page_thread() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let features = wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | (adapter.features() & wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let mut writes = GpuWrites::default();
        let given = crate::dedicated::bytes();
        let mut table = TextureTable::new(&device, &mut writes, SLOTS, 512, 8);
        let mut uploads = UploadQueue::new(&device, true);
        // The one-texel defaults share a page. The terrain ramp needs its own.
        const RESERVED_PAGES: u32 = 2;
        let inline = table.pages_made().inline;
        assert_eq!((table.pages(), table.pages_made().threaded), (RESERVED_PAGES, 0));
        const COUNT: u32 = 100;
        let key = PageKey::of_chain(TexelFormat::Rgba8, 64, 64, 7);
        // 64² with its mips is 21 KB, a little more on a card that says so:
        // pages of 96 layers at most at first
        let layers = table.store.next_page_layers(key);
        assert!((COUNT / 2..=96).contains(&layers), "{layers}");
        let chain = |i: u32| -> Vec<Vec<u8>> { (0..7).map(|l| texels(i, 64, 64, l)).collect() };
        let slots: Vec<u32> = (0..COUNT).map(|_| table.create_placeholder().expect("slot")).collect();
        // true once the upload of `slot` can go, as the frames of the streamer ask
        let ready = |table: &mut TextureTable, slot: u32, queued: u32| {
            let t0 = Instant::now();
            while !table.prepare_page(slot, (TexelFormat::Rgba8, 64, 64, 7), queued) {
                assert!(t0.elapsed() < Duration::from_secs(5), "no page from the page thread");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        // no page of that size yet: the page thread makes it, the upload waits
        assert!(!table.prepare_page(slots[0], (TexelFormat::Rgba8, 64, 64, 7), COUNT - 1));
        assert_eq!((table.pages(), table.store.free_layers(key)), (RESERVED_PAGES, 0));
        for (i, &slot) in slots.iter().enumerate() {
            // (the second page was asked with the first upload: 99 waited
            // behind it for the layers left)
            ready(&mut table, slot, COUNT - 1 - i as u32);
            let levels = chain(i as u32);
            let mips: Vec<MipLevel> = levels
                .iter()
                .enumerate()
                .map(|(l, d)| MipLevel {
                    width: level_dim(64, l as u32),
                    height: level_dim(64, l as u32),
                    data: d,
                })
                .collect();
            assert!(table.replace(&device, &mut writes, slot, &mips));
            // in place from now on: no layer, no page
            assert!(table.prepare_page(slot, (TexelFormat::Rgba8, 64, 64, 7), 1000));
        }
        let made = table.pages_made();
        assert_eq!((made.threaded, made.inline, table.pages()), (2, inline, RESERVED_PAGES + 2));
        assert_eq!(
            (table.store.free_layers(key), table.store.spare_layers(key)),
            (2 * layers - COUNT, 0)
        );
        let gave = crate::dedicated::bytes() - given;
        assert!(
            gave == 0 || gave == table.page_bytes(),
            "{gave} of the card for {}",
            table.page_bytes()
        );
        table.maintain(&device, &mut writes, &mut uploads, false);
        writes.replay(&mut QueueSink(&queue));
        for (i, &slot) in slots.iter().enumerate() {
            assert_eq!(read_back(&device, &queue, &table.store, slot), chain(i as u32), "slot {slot}");
        }
        // a page asked for an upload that never came: kept a while, then destroyed
        let unused = PageKey::of_chain(TexelFormat::Rgba8, 32, 32, 6);
        let extra = table.create_placeholder().expect("slot");
        assert!(!table.prepare_page(extra, (TexelFormat::Rgba8, 32, 32, 6), 0));
        let t0 = Instant::now();
        while table.store.spare_layers(unused) == 0 {
            assert!(t0.elapsed() < Duration::from_secs(5), "no page from the page thread");
            std::thread::sleep(Duration::from_millis(1));
            table.maintain(&device, &mut writes, &mut uploads, false);
        }
        assert_eq!((table.pages_made().threaded, table.pages()), (3, RESERVED_PAGES + 2));
        std::thread::sleep(SPARE_TTL);
        table.maintain(&device, &mut writes, &mut uploads, false);
        assert_eq!((table.store.spare_layers(unused), table.pages()), (0, RESERVED_PAGES + 2));
        assert_eq!(table.pages_made().unused, 1);
        // asked again when an upload does come
        assert!(!table.prepare_page(extra, (TexelFormat::Rgba8, 32, 32, 6), 0));
    }

    fn page_table_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return None;
        };
        let features = wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | (adapter.features() & wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY);
        Some(
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_features: features,
                required_limits: adapter.limits(),
                ..Default::default()
            }))
            .expect("GPU device"),
        )
    }

    #[test]
    fn deferred_shrinks_follow_the_original_texels_across_uploads_and_slot_reuse() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = page_table_device() else { return };
        let mut writes = GpuWrites::default();
        let mut uploads = UploadQueue::new(&device, true);
        let mut table = TextureTable::new(&device, &mut writes, SLOTS, 512, 8);
        let chain = build_mips(64, 64, texels(0, 64, 64, 0), 7);
        let mips = mip_levels(&chain);
        let small = PageKey::of_chain(TexelFormat::Rgba8, 16, 16, 5);
        table.create(&device, &mut writes, &mips[2..]).expect("small page");
        let free = table.store.free_layers(small);
        let [direct, staged, reused, refused] = std::array::from_fn(|_| {
            let slot = table.create(&device, &mut writes, &mips).expect("slot");
            assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Applied(2));
            assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Invalid);
            slot
        });
        assert_eq!(table.shrinks.len(), 4);
        assert_eq!(table.store.free_layers(small), free - 4);

        assert!(table.replace(&device, &mut writes, direct, &mips));
        let upload = StagedTexture::with_format(uploads.pool(), TexelFormat::Rgba8, &chain).unwrap();
        uploads.prepare();
        assert!(table.replace_staged(&device, &mut uploads, staged, &upload));
        table.free(reused);
        assert_eq!(table.create(&device, &mut writes, &mips), Some(reused));
        assert!(!table.replace(&device, &mut writes, refused, &[]));

        // Only the failed replacement still needs its reserved layer.
        table.maintain(&device, &mut writes, &mut uploads, false);
        assert!(table.shrinks.is_empty());
        assert_eq!(table.store.free_layers(small), free - 1);
        for slot in [direct, staged, reused] {
            assert_eq!(table.size_of(slot), Some((64, 64)));
        }
        assert_eq!(table.size_of(refused), Some((16, 16)));
    }

    #[test]
    fn a_shrink_waits_for_a_free_binding_and_an_actual_layer() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = page_table_device() else { return };
        let mut writes = GpuWrites::default();
        let mut uploads = UploadQueue::new(&device, true);
        // Two reserved pages, the source size and one other size.
        let mut table = TextureTable::new(&device, &mut writes, SLOTS, 4, 8);
        let chain = build_mips(64, 64, texels(0, 64, 64, 0), 7);
        let mips = mip_levels(&chain);
        let slot = table.create(&device, &mut writes, &mips).unwrap();
        let protected = table.create(&device, &mut writes, &mips).unwrap();
        let other = table.create(&device, &mut writes, &mips[1..]).unwrap();
        let revision = table.revision_of(slot).unwrap();
        assert!(!table.store.has_page_room());
        assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Wait(revision));
        assert!(table.requests.asked.is_empty());
        assert!(!table.settling());

        table.free(other);
        // Hold the worker's reply back. Both textures keep their levels.
        let small = PageKey::of_chain(TexelFormat::Rgba8, 16, 16, 5);
        table.requests.asked.insert(small, (Instant::now(), false));
        for id in [slot, protected] {
            assert_eq!(table.try_shrink(&device, id, 2), ShrinkResult::Wait(table.revision_of(id).unwrap()));
        }
        // A different size takes the last binding before the reply.
        // Even a ready spare cannot commit the reduction by itself.
        let blocker = table.create(&device, &mut writes, &mips[1..]).unwrap();
        let memory = make_page(&device, small, 2, false).unwrap();
        table
            .worker
            .reply_tx
            .send(PageReply::Made(MadePage {
                key: small,
                layers: 2,
                memory,
                ms: 0.0,
            }))
            .unwrap();
        table.maintain(&device, &mut writes, &mut uploads, false);
        assert!(table.shrinks.is_empty());
        assert_eq!(table.store.spare_layers(small), 2);
        assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Wait(revision));
        assert_eq!(table.store.expired_spares(Instant::now() + SPARE_TTL).len(), 1);
        table.free(blocker);

        // Even the inline fallback can fail. The wait stays with the
        // caller, which can withdraw permission while the page is missing.
        table.worker.tx = None;
        table.store.page_backoff.failed(Instant::now());
        let pages = table.pages_made().inline;
        for _ in 0..3 {
            assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Wait(revision));
            assert_eq!(table.pages_made().inline, pages);
            assert_eq!(table.revision_of(slot), Some(revision));
            assert_eq!(table.size_of(slot), Some((64, 64)));
            assert!(!table.settling());
        }
        table.store.page_backoff.succeeded();
        assert_eq!(table.try_shrink(&device, slot, 2), ShrinkResult::Applied(2));
        assert_eq!(table.size_of(slot), Some((64, 64)), "source held through the frame");
        table.maintain(&device, &mut writes, &mut uploads, false);
        assert_eq!(table.size_of(slot), Some((16, 16)));
        assert_eq!(table.size_of(protected), Some((64, 64)));
        assert_ne!(table.revision_of(slot), Some(revision));
        assert!(!table.settling());
    }

    /// #4612, #4683: a page the page thread is late with (the driver slow
    /// to allocate it, video memory full) is waited for, never made by the
    /// main thread, which froze the window on the same allocation; after a
    /// failure the page thread reports, the upload waits with its texels
    /// (not refused: nothing to decode again) and the page is asked from the
    /// page thread again, again without a page made here. A second failure
    /// within the caller's wait does not push that wait back.
    #[test]
    fn a_late_or_failed_page_is_never_made_by_the_main_thread() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = page_table_device() else { return };
        let mut writes = GpuWrites::default();
        let mut table = TextureTable::new(&device, &mut writes, SLOTS, 512, 8);
        let (inline, pages) = (table.pages_made().inline, table.pages());
        let chain = (TexelFormat::Rgba8, 64, 64, 7);
        let key = PageKey::of_chain(chain.0, chain.1, chain.2, chain.3);
        let slot = table.create_placeholder().expect("slot");
        // asked from the page thread long ago, no answer yet
        let long_ago = Instant::now() - REQUEST_TIMEOUT - Duration::from_millis(1);
        table.requests.asked.insert(key, (long_ago, false));
        for _ in 0..3 {
            assert!(!table.prepare_page(slot, chain, 0), "a late page is waited for");
        }
        assert_eq!(table.page_failures(), 0);
        assert_eq!((table.pages_made().inline, table.pages()), (inline, pages));
        // the page thread answers that video memory could not hold it
        table
            .worker
            .reply_tx
            .send(PageReply::Failed {
                key,
                layers: 96,
                error: "out of device memory".into(),
            })
            .expect("reply");
        // the upload waits with its texels, with no page tried here, and
        // the page thread is not asked again at once
        for _ in 0..3 {
            assert!(!table.prepare_page(slot, chain, 0), "the upload waits after a failure");
        }
        assert!(table.requests.failed.contains_key(&key));
        assert_eq!(table.page_failures(), 1);
        assert!(!table.requests.asked.contains_key(&key));
        assert_eq!((table.pages_made().inline, table.pages()), (inline, pages));
        // the caller's own tries wait (`page_backoff`), but the upload is
        // only waiting, not refused: nothing to decode again
        assert!(table.store.page_backoff.waiting());
        assert_eq!(table.retry_after_refusal(), None);
        // another failure while that wait runs: its deadline stays put
        let deadline = table.store.page_backoff.next_try();
        table
            .worker
            .reply_tx
            .send(PageReply::Failed {
                key,
                layers: 96,
                error: "out of device memory".into(),
            })
            .expect("reply");
        assert!(!table.prepare_page(slot, chain, 0));
        assert_eq!(table.store.page_backoff.next_try(), deadline);
        assert_eq!(table.page_failures(), 2);
        table.set_recovery_target(Some(256 << 20));
        // a little later (video memory free again): the page thread is asked
        // again, makes the page, and the upload goes
        table.requests.failed.insert(key, long_ago);
        let t0 = Instant::now();
        while !table.prepare_page(slot, chain, 0) {
            assert!(t0.elapsed() < Duration::from_secs(5), "no page from the page thread");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Even a long queue takes the available page without asking for a
        // second one until normal growth resumes.
        assert!(table.prepare_page(slot, chain, 1024));
        assert!(!table.requests.asked.contains_key(&key));
        assert_eq!(table.page_failures(), 2);
        let levels: Vec<Vec<u8>> = (0..7).map(|l| texels(0, 64, 64, l)).collect();
        let mips: Vec<MipLevel> = levels
            .iter()
            .enumerate()
            .map(|(l, d)| MipLevel {
                width: level_dim(64, l as u32),
                height: level_dim(64, l as u32),
                data: d,
            })
            .collect();
        assert!(table.replace(&device, &mut writes, slot, &mips));
        let made = table.pages_made();
        assert_eq!((made.inline, made.threaded, table.pages()), (inline, 1, pages + 1));
        // a page the page thread made says nothing of whether the caller's
        // own new page fits: its wait goes on
        assert!(table.store.page_backoff.waiting());
        table.set_recovery_target(None);
        let other = table.create_placeholder().expect("another slot");
        assert!(table.prepare_page(other, chain, 1024));
        assert!(table.requests.asked.contains_key(&key));
    }

    /// A page thread that is gone makes no page: a late one is then made by
    /// the caller, as before the page thread existed.
    #[test]
    fn a_late_page_is_made_by_the_caller_once_the_page_thread_is_gone() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = page_table_device() else { return };
        let mut writes = GpuWrites::default();
        let mut table = TextureTable::new(&device, &mut writes, SLOTS, 512, 8);
        let (inline, pages) = (table.pages_made().inline, table.pages());
        let chain = (TexelFormat::Rgba8, 64, 64, 7);
        let key = PageKey::of_chain(chain.0, chain.1, chain.2, chain.3);
        let slot = table.create_placeholder().expect("slot");
        // the page thread ends once nothing can send it work
        table.worker.tx = None;
        let t0 = Instant::now();
        while table.worker.alive() {
            assert!(t0.elapsed() < Duration::from_secs(5), "the page thread did not end");
            std::thread::sleep(Duration::from_millis(1));
        }
        // a page asked from it long ago: the caller makes it now
        let long_ago = Instant::now() - REQUEST_TIMEOUT - Duration::from_millis(1);
        table.requests.asked.insert(key, (long_ago, false));
        assert!(table.prepare_page(slot, chain, 0), "with no page thread the upload goes");
        assert!(!table.requests.asked.contains_key(&key));
        let levels: Vec<Vec<u8>> = (0..7).map(|l| texels(0, 64, 64, l)).collect();
        let mips: Vec<MipLevel> = levels
            .iter()
            .enumerate()
            .map(|(l, d)| MipLevel {
                width: level_dim(64, l as u32),
                height: level_dim(64, l as u32),
                data: d,
            })
            .collect();
        assert!(table.replace(&device, &mut writes, slot, &mips));
        assert_eq!((table.pages_made().inline, table.pages()), (inline + 1, pages + 1));
    }

    #[test]
    fn anisotropy_is_clamped_and_the_hud_stays_at_one() {
        for (asked, expected) in [(0, 1), (1, 1), (8, 8), (16, 16), (32, 16)] {
            assert_eq!(clamp_anisotropy(asked), expected);
        }
        assert_eq!(clamp_anisotropy(HUD_ANISOTROPY), 1);
    }

    /// The HUD bind group is its own object, rebuilt with the world's on a
    /// sampler change and on a page rebuild.
    /// `cargo test --workspace hud_bind_group -- --ignored`.
    #[test]
    #[ignore]
    fn hud_bind_group_follows_the_world_bind_group() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let features = wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | (adapter.features() & wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY);
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let writes = RefCell::new(GpuWrites::default());
        let mut uploads = UploadQueue::new(&device, true);
        let mut table = TextureTable::new(&device, &mut writes.borrow_mut(), 512, 512, 8);
        assert_ne!(table.bind_group.clone(), table.hud_bind_group().clone());
        let (world, hud) = (table.bind_group.clone(), table.hud_bind_group().clone());
        table.set_anisotropy(&device, 16);
        table.maintain(&device, &mut writes.borrow_mut(), &mut uploads, true);
        assert_ne!(table.bind_group, world);
        assert_ne!(*table.hud_bind_group(), hud);
        assert_ne!(table.bind_group.clone(), table.hud_bind_group().clone());
        let (world, hud) = (table.bind_group.clone(), table.hud_bind_group().clone());
        table.dirty = true;
        table.maintain(&device, &mut writes.borrow_mut(), &mut uploads, true);
        assert_ne!(table.bind_group, world);
        assert_ne!(*table.hud_bind_group(), hud);
    }

    /// The whole table on the GPU as the renderer uses it: random creations,
    /// upgrades, frees and compactions between "frames" (`maintain`), then
    /// every live slot is sampled through the bind group and the location
    /// buffer (one pixel per slot) and must give its texture's first texel.
    /// `cargo test --workspace pages_sampled -- --ignored`.
    #[test]
    #[ignore]
    fn pages_sampled_through_the_bind_group() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let features = wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | (adapter.features() & (wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY | wgpu::Features::TEXTURE_COMPRESSION_BC));
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        // Keep checking the fragment reads on smaller devices too.
        let vertex_reads = vertex_textures(&device.limits());
        let lookup = if vertex_reads {
            "texture_last_extent(slot), sample_tex_level(slot, vec2<f32>(0.5), 32.0).a"
        } else {
            "vec2<u32>(0u), 0.0"
        };
        const SLOTS: u32 = 512;
        let writes = RefCell::new(GpuWrites::default());
        let mut table = TextureTable::new(&device, &mut writes.borrow_mut(), SLOTS, SLOTS, 8);
        let mut uploads = UploadQueue::new(&device, true);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            // common.wgsl's own page helper, not a copy of it
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "enable wgpu_binding_array;
                @group(0) @binding(0) var tex_pages: binding_array<texture_2d_array<f32>>;
                @group(0) @binding(1) var tex_sampler: sampler;
                struct TextureLocations {{
                    page_count: u32,
                    values: array<u32>,
                }}
                @group(0) @binding(2) var<storage, read> tex_loc: TextureLocations;
                {helper}
                {extent}
                {sample}
                struct V {{
                    @builtin(position) clip: vec4<f32>,
                    @location(0) @interpolate(flat) extent: vec2<u32>,
                    @location(1) @interpolate(flat) mean: f32,
                }}
                // One column per material, with adjacent vertices indexing
                // different texture pages in one draw.
                @vertex fn vs(@builtin(vertex_index) i: u32) -> V {{
                    let slot = i / 6u;
                    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[i % 6u];
                    let x = f32(slot + (corner & 1u)) * (2.0 / {SLOTS}.0) - 1.0;
                    let y = f32(corner & 2u) - 1.0;
                    return V(vec4<f32>(x, y, 0.0, 1.0), {lookup});
                }}
                @fragment fn fs(v: V) -> @location(0) vec4<f32> {{
                    let p = v.clip;
                    // row 0: level 0, row 1: the last level (first texel of each)
                    let loc = tex_loc.values[u32(p.x)];
                    let levels = textureNumLevels(tex_pages[texture_page_index(loc)]);
                    let level = select(0u, levels - 1u, p.y > 1.0);
                    let dims = textureDimensions(tex_pages[texture_page_index(loc)], level);
                    let uv = vec2<f32>(0.5) / vec2<f32>(dims);
                    if ({vertex_reads} && p.y > 1.0) {{
                        let repeated = sample_tex_level(u32(p.x), p.xy * vec2<f32>(-9.17, 0.271), 32.0).a;
                        // Only the shortened 8x4 fixture can have different alpha at different UVs.
                        let base = textureDimensions(tex_pages[texture_page_index(loc)], 0u);
                        let short_chain = levels == 3u && all(base == vec2<u32>(8u, 4u));
                        let expected = select(vec2<u32>(1u), vec2<u32>(2u, 1u), short_chain);
                        let mismatch = abs(v.mean - repeated) > 1.5 / 255.0 || (v.mean < 0.85 && repeated >= 0.88);
                        if (any(v.extent != expected) || any(dims != expected) || (!short_chain && mismatch)) {{
                            // A first texel always has blue <= 176.
                            return vec4<f32>(0.0, 0.0, 1.0, 1.0);
                        }}
                    }}
                    return textureSampleLevel(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, f32(level));
                }}",
                    helper = page_helper(),
                    extent = crate::blend_tests::shader_function(&crate::object_wgsl().replace("\r\n", "\n"), "texture_last_extent", &[]),
                    sample = crate::blend_tests::shader_function(&crate::common_wgsl().replace("\r\n", "\n"), "sample_tex_level", &[]),
                )
                .into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&table.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: SLOTS,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let sample_all = |table: &TextureTable| -> Vec<u8> {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(SLOTS as u64 * 8),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target_view,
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
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &table.bind_group, &[]);
                pass.draw(0..6 * SLOTS, 0..1);
            }
            enc.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SLOTS * 4),
                        rows_per_image: Some(2),
                    },
                },
                wgpu::Extent3d {
                    width: SLOTS,
                    height: 2,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(enc.finish()));
            buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            buf.slice(..).get_mapped_range().expect("mapped read-back").to_vec()
        };
        // Keep the slot and base dimensions fixed while changing its page.
        // The 2x1 level has a clear and an opaque texel. Only the complete
        // chain ends with one alpha shared by every UV.
        let slot = table.create_placeholder().expect("texture slot");
        let row = [[0u8; 16], [255; 16]].concat();
        let rgba = build_mips(8, 4, row.repeat(4), 4);
        let bc7 = table
            .bc7()
            .then(|| (TexelFormat::Bc7, crate::bc7::encode_chain(&rgba, true).expect("BC7 fixture")));
        for (format, chain) in [(TexelFormat::Rgba8, rgba)].into_iter().chain(bc7) {
            let levels: Vec<_> = chain.iter().map(|(w, h, data)| (*w, *h, data.as_slice())).collect();
            for count in [4, 3, 4] {
                let staged = StagedTexture::with_format(uploads.pool(), format, &levels[..count]).expect("staging room");
                uploads.prepare();
                assert!(table.replace_staged(&device, &mut uploads, slot, &staged));
                drop(staged);
                table.maintain(&device, &mut writes.borrow_mut(), &mut uploads, false);
                run_frame(&queue, &writes, &mut uploads);
                let px = sample_all(&table);
                let (w, h, data) = levels[count - 1];
                let expected = match format {
                    TexelFormat::Rgba8 => data.to_vec(),
                    TexelFormat::Bc7 => crate::bc7::decode_level(data, w, h).expect("BC7 level"),
                };
                let at = (SLOTS + slot) as usize * 4;
                assert_eq!(&px[at..at + 4], &expected[..4], "{format:?} last level {w}x{h}");
            }
        }
        table.free(slot);

        let sizes = [
            (1, 1),
            (4, 4),
            (64, 64),
            (128, 128),
            (128, 64),
            (12, 12),
            (256, 256),
            (1024, 1024),
            (2048, 2048),
            (2048, 1024),
            (512, 1024),
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let fiber_texels = |id: u32, w, h, l| {
            let mut px = texels(id, w, h, l);
            px[3] = id.wrapping_mul(151) as u8;
            px
        };
        let upload = |table: &mut TextureTable, id: u32, (w, h): (u32, u32), slot: Option<u32>| {
            let levels: Vec<Vec<u8>> = (0..32 - w.max(h).leading_zeros()).map(|l| fiber_texels(id, w, h, l)).collect();
            let mips: Vec<MipLevel> = levels
                .iter()
                .enumerate()
                .map(|(l, d)| MipLevel {
                    width: level_dim(w, l as u32),
                    height: level_dim(h, l as u32),
                    data: d,
                })
                .collect();
            match slot {
                Some(s) => table.replace(&device, &mut writes.borrow_mut(), s, &mips).then_some(s),
                None => table.create(&device, &mut writes.borrow_mut(), &mips),
            }
        };
        let mut live: std::collections::BTreeMap<u32, (u32, (u32, u32))> = Default::default();
        let mut next_id = 1u32;
        // More distinct page keys than Metal's ordinary 96 texture slots.
        // Every page is sampled through the production binding-array layout.
        for width in 1..=128 {
            let slot = upload(&mut table, next_id, (width, 1), None).expect("bindless page");
            live.insert(slot, (next_id, (width, 1)));
            next_id += 1;
        }
        assert!(table.store.pages.len() > 96);
        for frame in 0..400 {
            for _ in 0..rand(12) {
                match rand(10) {
                    0..=3 if live.len() < SLOTS as usize - 8 => {
                        let slot = upload(&mut table, next_id, (1, 1), None).expect("slot");
                        live.insert(slot, (next_id, (1, 1)));
                        next_id += 1;
                    }
                    4..=6 if !live.is_empty() => {
                        let slot = *live.keys().nth(rand(live.len())).expect("slot");
                        let size = sizes[rand(sizes.len())];
                        assert_eq!(upload(&mut table, next_id, size, Some(slot)), Some(slot));
                        live.insert(slot, (next_id, size));
                        next_id += 1;
                    }
                    7..=9 if !live.is_empty() => {
                        let slot = *live.keys().nth(rand(live.len())).expect("slot");
                        table.free(slot);
                        live.remove(&slot);
                    }
                    _ => {}
                }
            }
            if frame % 7 == 0 {
                // let the throttled compaction run this frame
                table.last_compact = Instant::now() - COMPACT_INTERVAL;
            }
            table.maintain(&device, &mut writes.borrow_mut(), &mut uploads, false);
            run_frame(&queue, &writes, &mut uploads);
            let px = sample_all(&table);
            if frame == 0 {
                let slot = *live.keys().next().expect("a live texture");
                let saved_loc = table.store.loc[slot as usize];
                let invalid_page = table.bound << 16;
                queue.write_buffer(
                    &table.loc_buffer,
                    loc_buffer_offset(slot as usize),
                    bytemuck::bytes_of(&invalid_page),
                );
                let fallback = sample_all(&table);
                assert_eq!(
                    &fallback[slot as usize * 4..][..4],
                    &[255, 255, 255, 255],
                    "an out-of-range page must fall back to reserved page 0"
                );
                queue.write_buffer(&table.loc_buffer, loc_buffer_offset(slot as usize), bytemuck::bytes_of(&saved_loc));
            }
            for (&slot, &(id, (w, h))) in &live {
                let at = |row: u32| &px[(row * SLOTS + slot) as usize * 4..][..4];
                let last = 31 - w.max(h).leading_zeros();
                assert_eq!(at(0), &fiber_texels(id, w, h, 0)[..4], "frame {frame} slot {slot} texture {id}");
                assert_eq!(
                    at(1),
                    &fiber_texels(id, w, h, last)[..4],
                    "frame {frame} slot {slot} texture {id} level {last}"
                );
            }
            assert_eq!(&px[..4], &[255, 255, 255, 255]);
        }
        eprintln!("{} live, {} pages", live.len(), table.pages());
    }
}

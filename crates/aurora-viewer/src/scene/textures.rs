// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/bumpF.glsl,
//   newview/lldrawpoolbump.cpp,
//   newview/lldrawpoolwaterexclusion.cpp, newview/lldrawpoolwaterexclusion.h,
//   llimage/llimage.h, llmath/llvolume.cpp,
//   llrender/llimagegl.cpp, llrender/llimagegl.h,
//   newview/llpanelface.cpp, newview/llpanelface.h,
//   newview/lltexturecache.cpp, newview/lltexturecache.h,
//   newview/lltexturefetch.cpp, newview/lltexturefetch.h,
//   newview/llviewerdisplay.cpp, newview/llviewermenu.cpp,
//   newview/llviewertexture.cpp, newview/llviewertexture.h,
//   newview/llviewertexturelist.cpp, newview/llviewertexturelist.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h, newview/llvovolume.cpp
//     Copyright (C) 2007-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, Legacy Bake)
//   newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Texture streaming: progressive JPEG2000 fetch by byte ranges, disk cache,
//! parallel decode at the discard level matching on-screen size, bindless
//! slot management and GPU upload budgeting.
//!
//! Uploads keep the frame smooth (Firestorm creates its GL textures within
//! 2–5 ms a frame, LLViewerTextureList::updateImagesCreateTextures; here the
//! budget is ~1 ms at 60 frames a second, 2 for what shows nothing yet, and
//! 3 at most): the decode job also writes the mip chain into mapped staging
//! memory (aurora_render::upload), so the main thread only records the GPU
//! copies, each in its turn (texture_turn.rs: the interface and our own
//! avatar, then first texels in view, then what shows the most for its
//! bytes), within a time and a byte budget.
//!
//! The housekeeping does not walk every texture: unused ones wait in a
//! queue in the order they were released and are evicted a few per frame,
//! downloaded data to persist is listed when it arrives, and what the main
//! thread no longer needs (decoded levels, the J2C data of evicted
//! textures) is freed by the trash thread (`Jobs::discard`). A pass over
//! all of them looks at their sizes on screen again, every 30 frames and
//! when the memory of the card asks for it (`recompute_wants`).

use crate::snapshot::gobos;

use super::decode_queue::{Again, DecodeQueue, Filed};
use super::fetch_priority;
use super::jobs::{AlphaKind, Crew, JobResult, Jobs, SculptMap, Trash};
use super::legacy_mat::alpha_mode;
use super::texture_budget::{self, Film, Foreground, Pressure, Recovery};
use super::texture_early::{self as early, FINISHED, Held, Moment, Picture};
use super::texture_level;
use super::texture_load::{DecodeMeter, LoadTotals, LoadWatch};
use super::texture_pack::{self, Kept, Missed, NotYet, Pack};
use super::texture_share::{Look, Seen, Share};
use super::texture_trace as trace;
use super::texture_turn::{self as turn, Turn};
use crate::ui::texture_library::texture_view::{Metadata, metadata};
use crate::world::{HostAnswer, HostImage};
use aurora_assets::J2kInfo;
use aurora_assets::j2k::{MAX_DISCARD_LEVEL, Shown};
use aurora_j2k::workshop;
use aurora_net::fetch::ByteRange;
use aurora_net::{FetchRequest, FetchResult, Fetcher, Lane};
use aurora_render::textures::{ReadAs, ShrinkResult};
use aurora_render::{MipLevel, Renderer, StagedTexture, StagingPool, TexelFormat, build_mips};
use std::borrow::Cow;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const FETCH_KIND_TEXTURE: u64 = 1 << 60;

pub(crate) use aurora_net::fetch::FETCH_KIND_EXPORT;
pub(crate) const EXPORT_TRANSFERS: usize = 3;

/// Object Export shares the paced asset queue but must never append an
/// original to a resident prefix or change the displayed texture on failure.
#[derive(Default)]
pub(crate) struct ExportOriginals {
    /// An abandoned transfer keeps its slot but loses its recipient.
    pending: HashMap<u64, Option<crossbeam_channel::Sender<Vec<u8>>>>,
}

impl ExportOriginals {
    pub(crate) fn request(&mut self, base: &str, id: Uuid) -> Option<(FetchRequest, crossbeam_channel::Receiver<Vec<u8>>)> {
        if self.pending.len() >= EXPORT_TRANSFERS {
            return None;
        }
        // A late reply can outlive the scene that issued the request.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let key = FETCH_KIND_EXPORT | NEXT.fetch_add(1, AtomicOrdering::Relaxed);
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.pending.insert(key, Some(tx));
        let request = FetchRequest {
            key,
            url: asset_url(base, "texture_id", &id),
            // An open-ended range can return a prefix with an unknown total.
            range: None,
            priority: fetch_priority::texture(0.0, true),
            lane: Lane::Bulk,
            accept: "image/x-j2c",
        };
        Some((request, rx))
    }

    /// Queued requests get a cancellation reply. An attempt already on the
    /// wire finishes without further retries. Count both until
    /// on_fetch receives the final result, even after the window closes.
    pub(crate) fn cancel_unused(&mut self, needed: impl Fn(u64) -> bool, mut cancel: impl FnMut(u64)) {
        for (&key, recipient) in &mut self.pending {
            if recipient.is_some() && !needed(key) {
                *recipient = None;
                cancel(key);
            }
        }
    }

    /// Return rejected or abandoned data for disposal off the frame thread.
    pub(super) fn on_fetch(&mut self, r: FetchResult) -> Option<Vec<u8>> {
        let recipient = self.pending.remove(&r.key).flatten();
        let data = r.data.ok()?;
        if let Some(tx) = recipient
            && r.complete
            && r.offset == 0
            && r.status == 200
            && !r.cancelled
            && !data.is_empty()
        {
            return tx.try_send(data).err().map(|error| error.into_inner());
        }
        Some(data)
    }
}

/// ViewerAsset URL as built by LL: `cap + "/?<kind>=<uuid>"`.
pub fn asset_url(base: &str, kind: &str, id: &Uuid) -> String {
    if base.contains('?') {
        format!("{base}&{kind}={id}")
    } else if base.ends_with('/') {
        format!("{base}?{kind}={id}")
    } else {
        format!("{base}/?{kind}={id}")
    }
}
/// First request of a texture whose size on screen is not known yet, and
/// the least asked for one that is.
const INITIAL_BYTES: usize = 16 * 1024;
/// The size the first request assumes for a file it has not seen: that of
/// most textures large enough on screen to need more than `INITIAL_BYTES`.
const TYPICAL: J2kInfo = J2kInfo {
    width: 1024,
    height: 1024,
    components: 3,
    levels: 5,
};

/// Textures drawn with the built-in transparent slot, never downloaded: the
/// transparent texture, and the bake of a part an alpha layer hides whole
/// (IMG_INVISIBLE, never fetched from the bake service:
/// LLVOAvatar::getBakedTextureImage, indra/newview/llvoavatar.cpp). The
/// viewer-local alpha ramp is invisible in colour; its geometry goes to
/// the separate water exclusion pass (LLDrawPoolWaterExclusion::render).
pub fn is_builtin_transparent(id: &Uuid) -> bool {
    *id == aurora_prim::te::TRANSPARENT_TEXTURE || *id == super::avatar::IMG_INVISIBLE || *id == aurora_prim::te::WATER_EXCLUSION_TEXTURE
}

/// Solid 0x7f the Legacy Viewer writes into `IMG_DEFAULT`
/// (`LLViewerTextureManager::init`, llviewertexture.cpp).
const IMG_DEFAULT_GREY: [u8; 4] = [0x7f, 0x7f, 0x7f, 0xff];

/// Slot of a texture this viewer paints itself. `None` when the asset is fetched.
///
/// `IMG_DEFAULT` is the empty `@setcam_textures` substitute (rlvhelper.cpp).
/// The Legacy Viewer fills it locally and does not keep the downloaded
/// texels (`LLViewerTextureManager::init`, llviewertexture.cpp), so faces
/// and particles that acquire it bind the missing grey and queue no fetch.
///
/// `BLANK_NORMAL` too is the viewer's own (flatnormal.tga,
/// `LLViewerTextureList::doPreloadImages`): the grid's copy has compression
/// artifacts.
fn reserved_slot(id: &Uuid) -> Option<u32> {
    if id.is_nil() || *id == aurora_prim::te::BLANK_TEXTURE {
        Some(aurora_render::textures::WHITE)
    } else if *id == aurora_prim::te::BLANK_NORMAL {
        Some(aurora_render::textures::FLAT_NORMAL)
    } else if is_builtin_transparent(id) {
        Some(aurora_render::textures::TRANSPARENT)
    } else if *id == aurora_prim::te::IMG_DEFAULT {
        Some(aurora_render::textures::MISSING)
    } else {
        None
    }
}

/// 1×1 preview of a reserved texture. The nil id has no preview of its own.
fn reserved_preview(id: &Uuid) -> Option<[u8; 4]> {
    if is_builtin_transparent(id) {
        Some([0; 4])
    } else if *id == aurora_prim::te::BLANK_TEXTURE {
        Some([255; 4])
    } else if *id == aurora_prim::te::BLANK_NORMAL {
        Some([128, 128, 255, 255])
    } else if *id == aurora_prim::te::IMG_DEFAULT {
        Some(IMG_DEFAULT_GREY)
    } else {
        None
    }
}

/// `reserved_preview` as the map of a sculpt. One `Arc` for each colour: the 3D
/// view of an object makes its model again when that of a map changes
/// (object_stage::Input).
fn painted_map(id: &Uuid) -> Option<Arc<SculptMap>> {
    static MADE: Mutex<BTreeMap<[u8; 4], Arc<SculptMap>>> = Mutex::new(BTreeMap::new());
    let colour = reserved_preview(id)?;
    let map = || SculptMap {
        width: 1,
        height: 1,
        components: 4,
        pixels: colour.to_vec(),
    };
    Some(MADE.lock().unwrap().entry(colour).or_insert_with(|| Arc::new(map())).clone())
}

/// Bytes of the first request of a texture that covers `px` pixels on
/// screen (0: not known). The size of the file is not known before its
/// first bytes, and what a level needs depends on it: this asks what a
/// `TYPICAL` texture needs to show `px` pixels, so that the first reply is
/// enough for most textures and one round trip shows them at the level they
/// are wanted. Never its full resolution: that is the whole file, megabytes
/// for a large one, and is asked once the size is known. A smaller file
/// comes whole; a texture that needs more gets its first pixels from this
/// reply while the rest is asked (`holds_first_pixels`).
/// Firestorm always starts with `FIRST_PACKET_SIZE` (600 bytes) and asks
/// for the level in a second request (LLTextureFetchWorker::doWork).
fn first_bytes(px: f32) -> usize {
    if px <= 0.0 {
        return INITIAL_BYTES;
    }
    let discard = discard_for(TYPICAL.width as f32, px, None).max(1);
    aurora_assets::bytes_for_discard(&TYPICAL, discard).max(INITIAL_BYTES)
}

/// Finest level, from `want` towards the coarsest, that `len` bytes of a
/// file hold. Level 0 only from the complete file (a partial one is
/// blurry).
fn level_held(info: &J2kInfo, len: usize, want: u8) -> u8 {
    let mut discard = want;
    while discard < 5 && (discard == 0 || aurora_assets::bytes_for_discard(info, discard) > len) {
        discard += 1;
    }
    discard
}

/// The picture that the first `len` bytes of a file give by the usual rule:
/// the finest level, from `want` on, that they are enough for. After a failure
/// they may be too few for the coarsest one; or the file is not halved that
/// often, and gives a larger picture than they are enough for. It is shown all
/// the same, and is not the last.
fn usual_picture(info: &J2kInfo, len: usize, want: u8) -> Picture {
    let level = level_held(info, len, want);
    let finished = level <= info.levels && aurora_assets::bytes_for_discard(info, level) <= len;
    let from = if finished { FINISHED } else { len };
    Picture { level, from }
}
const UNUSED_EVICT: Duration = Duration::from_secs(45);
/// A UI user that has not asked for its texture for this long is done with
/// it (a window closed, a picture delivered that nothing refines).
const UI_ASK_LAPSE: Duration = Duration::from_secs(5);
/// Unused textures evicted per frame at most, and queue entries looked at
/// (those used again since are only skipped): the textures of a region
/// left by teleport go in about a second instead of in one frame.
const EVICT_PER_FRAME: usize = 64;
const EVICT_LOOKS_PER_FRAME: usize = 512;
/// Texture sizes whose page is still being made, set aside in a frame
/// before it stops looking for an upload that can go. The uploads of a
/// size already waiting do not count: a page the driver takes long to
/// allocate (video memory full, #4612) would otherwise hold back for that
/// long the sizes whose pages have room.
const PAGE_WAITS: usize = 16;
/// Time a frame spends at most setting aside uploads whose page is not
/// there, from the first one: thousands may wait for the same page, and a
/// count would stop the frame in front of them (a frame that has uploaded
/// nothing has no other limit, `UploadBudget::allows`). Several thousand
/// set aside in that time.
const PAGE_WAIT_WALK: Duration = Duration::from_millis(1);
/// Shortest wait before a texture refused by a full video memory is
/// decoded and sent again (the renderer's own page wait is 2 s to 30 s).
const MEMORY_RETRY_MIN: Duration = Duration::from_secs(1);

/// Textures whose upload a full video memory refused, waiting to be sent
/// again: one warning when the first waits, one line when none waits.
#[derive(Default)]
struct MemoryWaits(std::collections::HashSet<Uuid>);

impl MemoryWaits {
    /// `id` was refused: true when it is the first to wait.
    fn refused(&mut self, id: Uuid) -> bool {
        let first = self.0.is_empty();
        self.0.insert(id) && first
    }

    /// `id` went through: true when it was the last to wait.
    fn uploaded(&mut self, id: Uuid) -> bool {
        self.0.remove(&id) && self.0.is_empty()
    }

    /// Keeps the textures still wanted at that level: true when none waits
    /// any more because of it.
    fn retain(&mut self, keep: impl FnMut(&Uuid) -> bool) -> bool {
        let before = self.0.len();
        self.0.retain(keep);
        before > 0 && self.0.is_empty()
    }

    fn ids(&self) -> impl Iterator<Item = &Uuid> {
        self.0.iter()
    }
}

/// When a texture refused by a full video memory is decoded and sent
/// again: at the renderer's next page try, and never sooner than
/// `MEMORY_RETRY_MIN` (no decode in a loop when the try is due).
fn memory_retry_at(next_try: Instant, now: Instant) -> Instant {
    next_try.max(now + MEMORY_RETRY_MIN)
}
/// Downloaded data is written to the disk cache this often.
const HOUSEKEEPING_EVERY: Duration = Duration::from_secs(2);
/// The bytes held of a texture that is not shown whole stay in memory for this
/// long at least once the disk has them and nothing is made of them (those of
/// one shown whole go at once): one that is refined is so a few times in a row.
const RESTS: Duration = Duration::from_secs(30);
/// First pictures of textures that nothing shows, made in a frame at most,
/// when the workers have nothing else to do (`TextureStreamer::let_some_out`):
/// so many for each worker at rest (some milliseconds of its time), and so
/// many at least. By 32 a frame, a return on 22 workers took a second to make
/// what they make in a tenth, and the camera turns meanwhile. Two workers are
/// done with 32 of them in a tenth of a frame too, where there are 11 a second.
const UNSEEN_A_WORKER: usize = 8;
const UNSEEN_EACH: usize = 128;
/// The memory budget is checked this often (a query to the driver).
const BUDGET_EVERY: Duration = Duration::from_millis(250);
/// Textures left without a slot by a full table are given one this often
/// at most (`TextureStreamer::give_slots`).
const RESLOT_EVERY: Duration = Duration::from_millis(250);
/// Textures lowered a second under memory pressure, and per frame at least
/// and at most: GPU copies of their coarser levels, small (Firestorm scales
/// down within its 2 to 5 ms of texture work a frame, at least five
/// textures). By the second, not by the frame: a video memory that
/// overflows makes slow frames, and giving it back must not slow down with
/// them.
const REDUCTIONS_PER_SECOND: f32 = 3000.0;
const REDUCTIONS_PER_FRAME: std::ops::RangeInclusive<usize> = 8..=512;
/// While the 3D drawing is paused behind, or in gaming mode
/// (texture_budget::Background::drops_all): the size on screen divided by
/// this (ten levels: every texture at its last
/// one, those of a fixed size, HUDs and the interface, left as they are),
/// and that many reductions a frame. On the grid the window behind still
/// held 2 GB of textures 8 s into the pause, their size on screen decaying
/// by half a pass, while the one in front grew by 4 GB in 10 s and lost
/// its device (#1808).
const PAUSED_DROPPED: f32 = 1024.0;
const PAUSED_REDUCTIONS_PER_FRAME: usize = 8192;
/// Firestorm asks for MAX_IMAGE_DATA_SIZE (indra/llimage/llimage.h) when it
/// wants the whole file.
const MAX_IMAGE_DATA_SIZE: u64 = 4096 * 4096 * 8;
/// Past this end, LLTextureFetchWorker sends an open range (`bytes=a-`).
const HTTP_REQUESTS_RANGE_END_MAX: u64 = 20_000_000;

/// Byte range of the next request when we hold `have` bytes and want
/// `needed` (port of LLTextureFetchWorker::doWork, SEND_HTTP_REQ, in
/// indra/newview/lltexturefetch.cpp, originally LGPL 2.1): a resumed
/// request starts one byte early so that it is always partially
/// satisfiable (some caches answer an unsatisfiable range with a 200 and
/// the whole asset), and a range ending past HTTP_REQUESTS_RANGE_END_MAX
/// is left open.
fn next_range(have: usize, needed: usize) -> ByteRange {
    let have = have as u64;
    let desired = (needed as u64).min(MAX_IMAGE_DATA_SIZE).max(have + 1);
    let (mut start, mut size) = (have, desired - have);
    if start > 0 {
        start -= 1;
        size += 1;
    }
    let end = (start + size <= HTTP_REQUESTS_RANGE_END_MAX).then(|| start + size - 1);
    ByteRange { start, end }
}

/// Append a ranged reply starting at `offset` to `data`; it may overlap the
/// end of what we have (the byte asked again). False, leaving `data`
/// untouched, when the reply would leave a gap or ends before our data
/// (Firestorm aborts that load).
fn merge_reply(data: &mut Vec<u8>, offset: u64, body: &[u8]) -> bool {
    let have = data.len() as u64;
    if offset > have || have > offset + body.len() as u64 {
        return false;
    }
    let skip = (have - offset) as usize;
    data.extend_from_slice(&body[skip..]);
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexSource {
    Asset,
    /// Server-side bake fetched from the appearance service.
    Bake {
        url: String,
    },
    /// Bake fetched from the avatar's simulator with `RequestImage`
    /// (`LLVOAvatar::getBakedTextureImage` of Firestorm when `getImageURL` is
    /// empty: `FTT_HOST_BAKE`).
    /// Not HTTP. OpenSim keeps the uploaded bake in that simulator only.
    Host {
        region: aurora_net::RegionHandle,
        /// The avatar wearing it: our own is urgent (`own_bake`).
        avatar: Uuid,
    },
}

impl TexSource {
    /// A bake, from the appearance service or from the simulator: left at
    /// its level under memory pressure, except while the drawing is paused.
    pub(super) fn is_bake(&self) -> bool {
        matches!(self, TexSource::Bake { .. } | TexSource::Host { .. })
    }
}

/// `DownloadPriority` of our own host bake: LLViewerTexture::
/// processTextureStats gives a boosted texture (BOOST_AVATAR_BAKED_SELF is
/// above BOOST_HIGH) a virtual size of 2048 × 2048, the priority the fetch
/// sends.
const OWN_HOST_BAKE_PRIORITY: f32 = 2048.0 * 2048.0;

// LLImageGL::updatePickMask (indra/llrender/llimagegl.cpp, LGPL 2.1).
const PICK_ALPHA_CUTOFF: u8 = 32;

/// Picking follows LLImageGL::updatePickMask / getMask: one bit per 2×2
/// block, alpha > 32 at its first texel, repeated UVs. Top-left decoded rows
/// are indexed from the bottom, like world UVs. No OpenGL state or
/// readback is involved; masks are built by decode workers and retired off-thread.
/// A second, full-resolution bit plane uses the same alpha > 32 for left clicks
/// on world Blend faces, without changing the legacy mask used by HUDs.
#[derive(Clone)]
pub struct PickMask {
    width: u32,
    height: u32,
    bits: Vec<u8>,
    /// The share of its texels at or below the cutoff (0..1): how much of
    /// the texture is a hole (sound occlusion: leaves, not a stray alpha
    /// channel).
    open: f32,
}

impl PickMask {
    /// The share of the full-resolution plane's texels that are holes.
    fn open_share(width: u32, height: u32, bits: &[u8]) -> f32 {
        let pixels = width as usize * height as usize;
        let coarse = (width.div_ceil(2) as usize * height.div_ceil(2) as usize).div_ceil(8);
        let solid: u32 = bits.get(coarse..).unwrap_or_default().iter().map(|b| b.count_ones()).sum();
        if pixels == 0 {
            1.0
        } else {
            (1.0 - solid as f32 / pixels as f32).clamp(0.0, 1.0)
        }
    }

    /// The share of the texture that is a hole (0..1).
    pub fn open(&self) -> f32 {
        self.open
    }

    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        let pixels = (width as usize).checked_mul(height as usize)?;
        if width == 0 || height == 0 || rgba.len() != pixels.checked_mul(4)? {
            return None;
        }
        let (w, h) = (width.div_ceil(2), height.div_ceil(2));
        let coarse = (w as usize * h as usize).div_ceil(8);
        let mut bits = vec![0; coarse + pixels.div_ceil(8)];
        if width.is_multiple_of(16) {
            let (low, full) = bits.split_at_mut(coarse);
            Self::aligned_rows(width as usize, rgba, low, full);
        } else {
            for y in 0..h {
                for x in 0..w {
                    let row = height - 1 - y * 2;
                    if rgba[((row * width + x * 2) as usize) * 4 + 3] > PICK_ALPHA_CUTOFF {
                        let bit = (y * w + x) as usize;
                        bits[bit / 8] |= 1 << (bit % 8);
                    }
                }
            }
            for y in 0..height {
                for x in 0..width {
                    if rgba[(((height - 1 - y) * width + x) as usize) * 4 + 3] > PICK_ALPHA_CUTOFF {
                        let bit = (y * width + x) as usize;
                        bits[coarse + bit / 8] |= 1 << (bit % 8);
                    }
                }
            }
        }
        let open = Self::open_share(width, height, &bits);
        Some(Self { width, height, bits, open })
    }

    /// One bit a texel, set when it stops a click.
    #[cfg(target_arch = "x86_64")]
    fn solid_texels(pixels: &[u8; 64]) -> u16 {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is part of x86-64, and the four loads cover the 64
        // bytes of the array, no more.
        unsafe {
            let alpha = |i: usize| _mm_srli_epi32::<24>(_mm_loadu_si128(pixels.as_ptr().add(16 * i).cast()));
            let alpha = _mm_packus_epi16(_mm_packs_epi32(alpha(0), alpha(1)), _mm_packs_epi32(alpha(2), alpha(3)));
            let above = _mm_subs_epu8(alpha, _mm_set1_epi8(PICK_ALPHA_CUTOFF as i8));
            !_mm_movemask_epi8(_mm_cmpeq_epi8(above, _mm_setzero_si128())) as u16
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    fn solid_texels(pixels: &[u8; 64]) -> u16 {
        (0..16).fold(0, |bits, i| bits | u16::from(pixels[i * 4 + 3] > PICK_ALPHA_CUTOFF) << i)
    }

    // Each group of 16 texels fills two full-resolution bytes and one
    // coarse byte. Read the pixels once, in bottom-up picking order.
    fn aligned_rows(width: usize, rgba: &[u8], coarse: &mut [u8], full: &mut [u8]) {
        let rows = rgba.chunks_exact(width * 4).rev();
        for (src, dst) in rows.zip(full.chunks_exact_mut(width / 8)) {
            for (pixels, bytes) in src.as_chunks::<64>().0.iter().zip(dst.as_chunks_mut::<2>().0) {
                *bytes = Self::solid_texels(pixels).to_le_bytes();
            }
        }
        // Keep the even bits (x = 0, 2, ..., 14) of every second row.
        let selected = full.chunks_exact(width / 8).step_by(2);
        for (src, dst) in selected.zip(coarse.chunks_exact_mut(width / 16)) {
            for (pair, byte) in src.as_chunks::<2>().0.iter().zip(dst) {
                let x = u16::from_le_bytes(*pair) & 0x5555;
                let x = (x | (x >> 1)) & 0x3333;
                let x = (x | (x >> 2)) & 0x0f0f;
                *byte = (x | (x >> 4)) as u8;
            }
        }
    }

    pub fn hits(&self, uv: glam::Vec2) -> bool {
        self.hits_plane(uv, self.width.div_ceil(2), self.height.div_ceil(2), 0)
    }

    pub fn hits_exact(&self, uv: glam::Vec2) -> bool {
        let coarse = (self.width.div_ceil(2) as usize * self.height.div_ceil(2) as usize).div_ceil(8);
        self.hits_plane(uv, self.width, self.height, coarse)
    }

    fn hits_plane(&self, uv: glam::Vec2, width: u32, height: u32, offset: usize) -> bool {
        let uv = if uv.is_finite() { uv } else { glam::Vec2::ZERO };
        let x = (uv.x.rem_euclid(1.0) * width as f32) as usize;
        let y = (uv.y.rem_euclid(1.0) * height as f32) as usize;
        let bit = y.min(height as usize - 1) * width as usize + x.min(width as usize - 1);
        self.bits[offset + bit / 8] & (1 << (bit % 8)) != 0
    }
}

/// Only consecutive decode failures on unchanged bytes can reject them.
/// Network failures still contribute to backoff independently.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DecodeAttempt {
    First,
    Retry,
    /// More bytes arrived before the current decode finished.
    Superseded,
}

/// The same asset can cover an attachment and a wall. Keep the last complete
/// visibility pass alongside the current one so their order in the parallel
/// cull cannot make a shared texture wait behind the scenery.
#[derive(Default)]
struct TextureUsers {
    current: u8,
    previous: u8,
    waiting: Option<Instant>,
}

impl TextureUsers {
    const SCENE: u8 = 1;
    const REMOTE: u8 = 2;
    const SCENERY_FACE: u8 = 4;
    const PREVIEW: u8 = 8;
    const AGE: Duration = Duration::from_secs(5);

    fn finish_pass(&mut self) {
        self.previous = std::mem::take(&mut self.current);
    }

    fn remote_only(&self, bake: bool) -> bool {
        match self.current | self.previous {
            Self::REMOTE => true,
            0 => bake,
            _ => false,
        }
    }
}

struct Entry {
    slot: u32,
    refs: u32,
    /// What its users read it as: a color as soon as two of them differ.
    read_as: ReadAs,
    source: TexSource,
    /// The J2C bytes so far; shared with decode jobs and cache writes
    /// (cloned only if a job still holds it when more bytes arrive).
    data: Arc<Vec<u8>>,
    complete: bool,
    info: Option<J2kInfo>,
    decoded: Option<u8>,
    /// Bytes of the file that the picture shown was made from: not
    /// `FINISHED` while a better one of the same level is on its way.
    made_from: usize,
    want: u8,
    /// Pixels it covers on screen (largest face in view), and those it
    /// would cover from where the camera is, in view or not; `fixed_px`:
    /// noted by what memory pressure never lowers (HUDs, sky, terrain).
    /// All three decay, see `recompute_wants`.
    need_px: f32,
    away_px: f32,
    fixed_px: f32,
    /// Those of the avatar that waits for it before it shows: they give its
    /// rank, never its level (`note_usage_waited`). They decay too.
    waited_px: f32,
    /// Pixels in view `want` was last computed from (0 before the first
    /// time): unlike `need_px`, it does not decay between two computations.
    seen_px: f32,
    /// What it last covered in view, and when, whatever the maximum
    /// resolution: its part of a memory that is short (texture_share.rs).
    sight: Seen,
    /// The cut of the last pass for it (`Share::cut_of`), minus infinity
    /// while the memory leaves it what it asks: `limit`.
    cut: f32,
    /// The maximum resolution of Preferences, in pixels (512..2048), that
    /// its sizes on screen are capped to (`capped`).
    max_px: f32,
    /// Limit on new detail for this usage pass, including the first read
    /// before the file dimensions are known. Never used to shrink a page.
    loading_limit: Option<u32>,
    users: TextureUsers,
    /// Noted through `note_usage_boosted` since the last computation: not
    /// capped.
    boosted: bool,
    /// Its first request, until its first pixels are shown (the wait the
    /// `texture load:` line tells).
    asked_at: Option<Instant>,
    /// Size of its level 0 on the GPU (0 until the first upload).
    gpu_size: (u32, u32),
    /// Actual upload format, including direct RGBA and BC7 fallbacks; before
    /// the first upload, the one that is expected.
    gpu_format: TexelFormat,
    fetching: bool,
    decoding: bool,
    /// The level that it makes: `want` may have changed since.
    making: u8,
    /// That decode is of a part of a download on its way.
    growing: bool,
    /// Its number (`Shop::filed`), 0 for one filed by the frame.
    filed: u64,
    decode_attempt: DecodeAttempt,
    /// Its JPEG 2000 file on the disk: 0 new here, 3 left there until a level
    /// is wanted that its record does not have, 1 being read, 2 read (or not
    /// there).
    cache_state: u8,
    /// Finest discard level of its record in the pack, as far as is known.
    kept: Option<u8>,
    /// BC7 would harm this texture (its record says so).
    keep_rgba: bool,
    failures: u32,
    /// Times its bytes were rejected since it was last decoded as fine as
    /// wanted: a download that succeeds clears `failures`, not this. From
    /// the first on, the whole file is asked for (`bytes_needed`), and only
    /// a whole file counts further.
    rejected: u8,
    retry_at: Option<Instant>,
    keep_pixels: bool,
    sculpt: Option<Arc<SculptMap>>,
    /// It was made of the file as it is now. (Not after a refresh: that of the
    /// version before stays until the new one comes.)
    sculpt_made: bool,
    /// What the first bytes of that file gave (`TextureStreamer::sculpt_part`),
    /// with its number.
    sculpt_part: Option<(u32, Arc<SculptMap>)>,
    alpha: AlphaKind,
    unused_since: Option<Instant>,
    fetch_key: u64,
    /// The rank its download was last given (`fetch_priority`).
    sent: f32,
    /// Its download was cancelled when nothing used it any more: taken out
    /// of the fetcher's queue if it still waited (an answer says so), or
    /// left to end if it was sent, its bytes kept (`recompute_wants`).
    cancelled: bool,
    /// Our own avatar's bake, or an image of the interface: in the
    /// fetcher's urgent lane.
    urgent: bool,
    dirty_cache: bool,
    /// The disk had the bytes held, or better. Asked for once: a cache too
    /// small for what is in use would have them written again and again.
    stored: bool,
    /// Its file is asked for as the grid has it (`want_original`), since the
    /// last look at what may leave the memory, or is still on its way.
    original: bool,
    /// How many times its file came back for who found nothing of it
    /// (`Missing`).
    returns: usize,
    /// Why the last fetch failed (status, error kind, host; never the URL).
    last_error: Option<String>,
    /// The failure was already logged at info level.
    error_logged: bool,
    /// The last fetch was answered 404, or what the server sends does not
    /// decode: asked again much later.
    gone: bool,
    /// Listed in `TextureStreamer::todo`.
    queued: bool,
    /// What it adds to `TextureStreamer::counts` (`count` bits).
    counted: u8,
    /// "Refresh textures" asked: what is held of it is forgotten as soon as
    /// no read, decode or download is under way (`TextureStreamer::refresh`).
    refresh: bool,
    /// The refresh asked for is a change of grid's (`change_grid`): the
    /// texture is read again from the store of the new grid, and the files
    /// of the grid left stay.
    other_grid: bool,
    /// Bumped by each refresh: an upload decoded before it is dropped.
    epoch: u32,
    /// A host bake acquired afresh (a new entry, or one nothing held any
    /// more): its next want asks the simulator again even if it answered
    /// `ImageNotInDatabase` before (`image_udp::Want::fresh`).
    host_retry: bool,
    /// Request generation used to reject replies from an older host bake.
    host_generation: u64,
    /// Its simulator is asked for the file of this host bake, since the look
    /// that found nothing nearer and until it is no longer needed
    /// (`host_want`).
    host_asked: bool,
    /// What the worker that takes its download reads of it, from its first
    /// request on (`settle` follows it).
    view: Option<Arc<View>>,
    /// A teleport has it loaded before the arrival: one of its `refs`.
    hold: Option<Hold>,
    /// Its first picture could be made, and nothing shows it: that waits, for
    /// something that does or for workers with nothing else to do
    /// (`TextureStreamer::unseen`).
    waits: bool,
    /// Its first picture does not wait, seen or not: its turn came, or
    /// `AURORA_TEXTURE_FIRST=all`.
    let_out: bool,
    /// When something showed it while that picture waited, until it is on the
    /// card (the `texture load:` line tells how long that takes).
    woken_at: Option<Instant>,
}

/// `Entry::counted`.
mod count {
    pub const LOADED: u8 = 1;
    pub const FETCHING: u8 = 2;
    pub const FAILING: u8 = 4;
    pub const READING: u8 = 8;
}

/// How many textures are in each state of `count`, kept as they change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    loaded: usize,
    fetching: usize,
    failing: usize,
    reading: usize,
}

impl Counts {
    /// A texture went from the states `old` to the states `new`.
    fn change(&mut self, old: u8, new: u8) {
        for (bit, n) in [
            (count::LOADED, &mut self.loaded),
            (count::FETCHING, &mut self.fetching),
            (count::FAILING, &mut self.failing),
            (count::READING, &mut self.reading),
        ] {
            match (old & bit != 0, new & bit != 0) {
                (false, true) => *n += 1,
                (true, false) => *n = n.saturating_sub(1),
                _ => {}
            }
        }
    }
}

impl Entry {
    fn new(slot: u32, source: TexSource, max_resolution: u32) -> Self {
        Self {
            slot,
            refs: 1,
            read_as: ReadAs::Color,
            source,
            data: Arc::default(),
            complete: false,
            info: None,
            decoded: None,
            made_from: FINISHED,
            // Not seen yet: the coarsest level, which `recompute_wants`
            // gives whatever is out of view. The level of a new entry was a
            // quarter of its size, read again from the disk and decoded once
            // the coarsest was shown, or downloaded further, for every
            // texture of an arrival out of view: at a login on Agni, 2,208
            // of the 3,590 decodes of the first 10 s. What is in view has
            // its size noted before its first read
            // (`want_before_the_first_pass`).
            want: aurora_assets::j2k::MAX_DISCARD_LEVEL,
            need_px: 0.0,
            away_px: 0.0,
            fixed_px: 0.0,
            waited_px: 0.0,
            seen_px: 0.0,
            sight: Seen::default(),
            cut: f32::NEG_INFINITY,
            max_px: cap_px(max_resolution),
            loading_limit: None,
            users: TextureUsers::default(),
            boosted: false,
            asked_at: None,
            gpu_size: (0, 0),
            gpu_format: TexelFormat::Rgba8,
            fetching: false,
            decoding: false,
            making: 0,
            growing: false,
            filed: 0,
            decode_attempt: DecodeAttempt::First,
            cache_state: 0,
            kept: None,
            keep_rgba: false,
            failures: 0,
            rejected: 0,
            retry_at: None,
            keep_pixels: false,
            sculpt: None,
            sculpt_made: false,
            sculpt_part: None,
            alpha: AlphaKind::Opaque,
            unused_since: None,
            fetch_key: 0,
            sent: 0.0,
            cancelled: false,
            urgent: false,
            dirty_cache: false,
            stored: false,
            original: false,
            returns: 0,
            last_error: None,
            error_logged: false,
            gone: false,
            queued: false,
            counted: 0,
            refresh: false,
            other_grid: false,
            epoch: 0,
            host_retry: true,
            host_generation: 0,
            host_asked: false,
            view: None,
            hold: None,
            waits: false,
            let_out: !first_pictures_wait(),
            woken_at: None,
        }
    }

    /// A size on screen under the maximum resolution:
    /// LLViewerFetchedTexture::processTextureStats and
    /// LLViewerLODTexture::processTextureStats (indra/newview/llviewertexture.cpp)
    /// clamp the virtual size of every texture boosted under BOOST_HIGH to
    /// RenderMaxTextureResolution², clamped to 512..2048, once the memory
    /// bias divided it (LLViewerTextureList::updateImageDecodePriority): the
    /// sizes noted stay whole, capped as they are read, after the pressure
    /// divisor (`wanted`). Those boosted above it keep their size: our own
    /// bakes and the images of the interface (the urgent lane), and what
    /// goes through `note_usage_boosted` or `note_usage_fixed` (HUDs, sky,
    /// previews); the terrain is capped where it is noted, BOOST_TERRAIN
    /// being under BOOST_HIGH.
    fn capped(&self, px: f32) -> f32 {
        if self.urgent || self.boosted { px } else { px.min(self.max_px) }
    }

    fn set_loading_limit(&mut self, limit: Option<u32>) {
        self.loading_limit = limit
            .filter(|_| self.source == TexSource::Asset && !self.urgent && !self.boosted && !self.keep_pixels && self.fixed_px == 0.0)
            .map(|px| px.min(self.max_px as u32));
    }

    fn allows_recovery_limit(&self) -> bool {
        !self.urgent && !self.boosted && !self.keep_pixels && self.fixed_px == 0.0
    }

    /// Keep a first version on screen during an allocation shortage.
    /// The reference viewers bias ordinary textures. Aurora also budgets
    /// the other residents' bakes, which can fill a small card on their own.
    /// A shared map follows the scenery, even if a resident needs it too.
    fn apply_recovery(&mut self, stage: Recovery, reserve: bool) {
        if stage == Recovery::Normal || !self.allows_recovery_limit() {
            return;
        }
        let visible = self.users.current | self.users.previous;
        let remote = self.users.remote_only(self.source.is_bake());
        let mut side = if stage == Recovery::Reclaim { 128 } else { 256 };
        if remote || visible == 0 {
            side /= 2;
        }
        if reserve && remote {
            side /= 2;
        }
        self.loading_limit = Some(self.loading_limit.unwrap_or(side).min(side));
    }

    /// The image header may arrive between passes. Apply the same limit
    /// to the first estimate, the corrected size and the next usage pass.
    fn loading_discard(&self, want: u8) -> u8 {
        self.discard_under(want, self.loading_limit)
    }

    /// The level to load for `want` when no side may be longer than `limit`.
    fn discard_under(&self, want: u8, limit: Option<u32>) -> u8 {
        let Some(limit) = limit else {
            return want;
        };
        // (the first HTTP range is bounded in bytes_needed)
        let Some((w, h)) = full_size(self) else {
            return want;
        };
        texture_level::limited_discard(want, w, h, self.info.map_or(5, |i| i.levels), limit)
    }

    /// Weight only the queue rank. Never change which levels to fetch or
    /// keep. Missing pixels still outrank refinements, and waiting avatars
    /// regain part of their rank even in a long arrival.
    fn update_priority(&mut self, enabled: bool, now: Instant) {
        if enabled
            && self.refs > 0
            && !self.urgent
            && !self.boosted
            && !self.keep_pixels
            && self.fixed_px == 0.0
            && self.users.remote_only(self.source.is_bake())
            && self.needs_decode(self.want)
        {
            self.users.waiting.get_or_insert(now);
        } else {
            self.users.waiting = None;
        }
    }

    fn priority_pixels(&self, px: f32, now: Instant) -> f32 {
        match self.users.waiting {
            None => px,
            Some(start) if now.saturating_duration_since(start) >= TextureUsers::AGE => px * 0.5,
            Some(_) => px * 0.25,
        }
    }

    fn cache_rank(&self) -> f32 {
        if self.users.waiting.is_some() {
            self.priority_pixels(self.rank_px(), Instant::now())
        } else {
            self.rank_px()
        }
    }

    /// An image of the interface, our own avatar's, or one that a window
    /// shows: before the world (`Turn::ahead`).
    fn ahead(&self) -> bool {
        self.urgent || self.boosted
    }

    /// A picture of this level is to give its shape. (A coarser one gives what
    /// stands in for it at most, see `handed`.)
    fn needs_sculpt_pixels(&self, discard: u8) -> bool {
        self.keep_pixels && !self.sculpt_made && discard == 0
    }

    /// GPU residency does not fulfill a late request for sculpt-map pixels.
    fn needs_decode(&self, discard: u8) -> bool {
        self.decoded.is_none_or(|decoded| discard < decoded) || self.needs_sculpt_pixels(discard) || self.provisional(discard)
    }

    /// The picture on the GPU.
    fn shown(&self) -> Option<Picture> {
        self.decoded.map(|level| Picture {
            level,
            from: self.made_from,
        })
    }

    /// A picture of this size will take a layer: its slot, if it has one, has
    /// no layer of that very size and format, where it would be written in
    /// place (the number of levels follows from the size).
    ///
    /// One case is not known here: a write that the card lost may have given
    /// that layer back (`TextureTable::lost_in_frame`). No page is asked for
    /// ahead of the next picture then. The layer is free again, and should
    /// another texture have taken it meanwhile, its page is asked for at its
    /// turn (`prepare_page`), a frame or two late.
    fn takes_layer(&self, (format, width, height, _): ChainSize) -> bool {
        self.slot != NO_SLOT && (self.gpu_format, self.gpu_size) != (format, (width, height))
    }

    /// What is held of its file.
    fn held(&self) -> Option<Held<'_>> {
        Held::of(self.info.as_ref()?, &self.data, self.data.len(), self.complete)
    }

    /// That picture is on the GPU. True: its file serves no more
    /// (`TextureStreamer::let_files_go`).
    fn shows(&mut self, picture: Picture) -> bool {
        (self.decoded, self.made_from) = (Some(picture.level), picture.from);
        // (one that was on its way)
        self.waits = false;
        // (a teleport asks for more once something is shown)
        if let Some(held) = self.held_level() {
            self.want = self.want.min(held);
        }
        picture.level == 0 && !self.data.is_empty()
    }

    /// Nothing is made of the bytes held, nor soon.
    fn rests(&self) -> bool {
        let made = self.decoded.is_some() && self.made_from == FINISHED && !self.needs_decode(self.want);
        // (what waits to be shown may do so for long: it is read again then)
        (made || self.waits) && !self.refresh && !self.busy()
    }

    /// The picture that the bytes held give by the usual rule.
    fn usual_picture(&self) -> Picture {
        match self.info.filter(|_| !self.complete) {
            Some(info) => usual_picture(&info, self.data.len(), self.want),
            None => Picture::finished(self.want),
        }
    }

    /// The disk has what the bytes held are worth.
    fn kept_by(&self, disk: &texture_pack::Has) -> bool {
        let gives = || early::finest(self.info.as_ref()?, &self.data, self.complete);
        disk.stands_for(self.data.len(), self.complete, gives)
    }

    /// The disk has what the bytes held say: the entry becomes that of a
    /// texture whose file was left there, `kept` being the finest level of its
    /// record. Returns the bytes, to free.
    fn let_go(&mut self, kept: Option<u8>) -> Arc<Vec<u8>> {
        self.complete = false;
        self.stored = false;
        self.cache_state = 3;
        self.kept = kept;
        std::mem::take(&mut self.data)
    }

    /// The rest of its file is to be fetched, whatever is shown of it.
    fn wants_original(&self) -> bool {
        self.original && !self.complete && !self.gone && self.failures <= 3
    }

    /// Bytes of its file came: who asked for all of them is to look again.
    /// (Not at what is no picture, whatever a record said of it: they would ask
    /// again, without end.)
    fn file_came(&mut self) {
        self.returns += usize::from(self.original && self.complete && aurora_assets::j2k_info(&self.data).is_some());
    }

    /// It is shown, but from fewer bytes than the level `want` ends with.
    fn provisional(&self, want: u8) -> bool {
        self.made_from != FINISHED
            && self
                .shown()
                .is_some_and(|shown| self.held().is_none_or(|held| !held.serves(shown, want)))
    }

    /// The level that who reads its file, not the GPU, may decode: the one
    /// shown, unless that picture is a provisional one. A window, an export
    /// or a bake takes its pixels once: they are those of a finished level.
    fn finished_level(&self) -> Option<u8> {
        let shown = self.decoded?;
        if self.made_from == FINISHED || self.complete {
            return Some(shown);
        }
        let held = self.info.filter(|_| !self.data.is_empty());
        let held = held.and_then(|info| early::finest(&info, &self.data, false));
        // (the pack may have what was shown before, finer than what has come of
        // the download that this picture is made from)
        held.into_iter().chain(self.kept).min().map(|finest| finest.max(shown))
    }

    /// It shows a picture that the rest of its file will not sharpen, or that
    /// rest does not come.
    fn sharp(&self) -> bool {
        self.decoded.is_some() && (!self.provisional(self.want) || self.gone || self.failures > 3)
    }

    /// A finer picture than the one shown, or a sharper one, is on its way for
    /// what uses it now.
    fn grows(&self) -> bool {
        let comes = !self.gone && self.failures <= 3;
        !self.sharp() || (comes && self.decoded > Some(self.level_for(self.px_now())))
    }

    /// Whether the world alone shows it. What keeps its pixels (a sculpt,
    /// whose shape they are) or hands them to the interface waits for the
    /// level that its bytes are enough for. One that is shown blurred is
    /// sharpened all the same: that level may be a coarser one, which would
    /// never take its place and be decoded again and again.
    fn may_show_early(&self, ui_wanted: bool) -> bool {
        early::on() && !self.keep_pixels && (!ui_wanted || self.provisional(self.want))
    }

    /// Pixels it covers on screen as far as known now: what `want` was
    /// computed from, or what was noted since if that is more (a texture
    /// just arrived has only that). 0: not seen yet.
    fn px_now(&self) -> f32 {
        self.seen_px.max(self.capped(self.need_px)).max(self.fixed_px)
    }

    /// The pixels that give it its rank: those that it covers, or those of an
    /// avatar that shows once it is there.
    fn rank_px(&self) -> f32 {
        self.px_now().max(self.capped(self.waited_px))
    }

    /// Nothing of it is on the card and nothing shows it: no face in view, no
    /// avatar that waits for it. Its first picture is made last
    /// (`TextureStreamer::unseen`): of the 11,719 that a recorded arrival made
    /// in its first minute, 7,419 were of textures that were never seen
    /// (2026-12-23). Not one that gives its pixels or its file to something
    /// else than the world, nor one that a teleport has loaded.
    fn unseen(&self) -> bool {
        self.decoded.is_none()
            && self.rank_px() <= 0.0
            && !(self.let_out || self.keep_pixels || self.original || self.ahead() || self.hold.is_some())
    }

    /// Its first picture waits no more once something shows it, or takes it.
    fn wake(&mut self) {
        if self.waits && !self.unseen() {
            (self.waits, self.woken_at) = (false, Some(Instant::now()));
        }
    }

    /// Its first size on screen, noted after it was looked for on the disk:
    /// the level that it asks is wanted at the next frame, not after the next
    /// pass. True when that is so: the caller has it settled.
    fn comes_into_view(&mut self) -> bool {
        let late = self.seen_px <= 0.0 && self.cache_state != 0;
        if late {
            self.wake();
            self.want_before_the_first_pass();
        }
        late
    }

    /// A texture used for the first time has its size on screen noted in
    /// the frame its object is built (`Scene::fresh_usage`), before
    /// `recompute_wants` next comes by: its level follows from that size at
    /// once, for a file of unknown size as that pass would compute it,
    /// instead of the level of a new entry.
    fn want_before_the_first_pass(&mut self) {
        if let Some(px) = self.first_px().filter(|px| *px > 0.0) {
            self.want = self.level_for(px);
        }
    }

    /// A larger size on screen was noted since the last pass of
    /// `recompute_wants`: the finer level that it asks for is wanted at once,
    /// not at the next pass, up to half a second later. Only that pass goes
    /// back to a coarser one, once it has every face that shows the texture.
    fn sharpen(&mut self) -> bool {
        let want = self.level_for(self.px_now());
        let finer = want < self.want && !self.keep_pixels;
        if finer {
            self.want = want;
        }
        finer
    }

    /// The level that a size on screen asks, for a file of 512 pixels while
    /// its own size is not known, and that the memory leaves it.
    fn level_for(&self, px: f32) -> u8 {
        let full = full_size(self).map_or(512, |(w, h)| w.max(h)) as f32;
        let level = self.discard_under(discard_for(full, px, self.info.map(|i| i.levels)), self.limit());
        self.held_level().map_or(level, |held| level.min(held))
    }

    /// The pixels on screen that alone decide its level until that pass; 0
    /// while they are not known either.
    fn first_px(&self) -> Option<f32> {
        (self.seen_px <= 0.0 && !self.keep_pixels).then(|| self.capped(self.need_px).max(self.fixed_px))
    }

    /// The file just told its size (first bytes downloaded, or read from
    /// the disk): `want` was computed for a texture of unknown size, taken
    /// as 512 pixels, and is computed again for this one. Without it a
    /// 1024 texture is decoded and downloaded one level finer than its size
    /// on screen asks, until `recompute_wants` next comes by: four times
    /// the pixels, four times the bytes. A small one that is out of view has
    /// at once the level that this pass would give it, a finer one than the
    /// coarsest of an unknown file, and is not decoded twice.
    fn want_for_its_size(&mut self) {
        if self.keep_pixels || self.info.is_none() {
            return;
        }
        let px = self.px_now();
        let want = self.level_for(px);
        self.want = if px > 0.0 { want } else { want.min(self.want) };
    }

    /// Nothing of it is shown, the bytes held do not reach the level
    /// wanted, but they hold a coarser one: its first pixels, to decode now
    /// while the rest is downloaded.
    fn holds_first_pixels(&self, needed: usize) -> bool {
        self.decoded.is_none()
            && !self.complete
            && self.data.len() < needed
            && self
                .info
                .is_some_and(|info| aurora_assets::bytes_for_discard(&info, aurora_assets::j2k::MAX_DISCARD_LEVEL) <= self.data.len())
    }

    /// `TextureStreamer::update` has something to do for it, now or once
    /// what it waits for has come (a retry delay, the disk cache: its index,
    /// or a disk that has just stopped answering; room in a memory that is
    /// short; its upload): its first disk read, or a finer level than the one
    /// on the GPU to read, decode or download. Not while nothing uses it, nor
    /// while a read, a decode or a download is under way: their result lists
    /// it again.
    fn has_work(&self) -> bool {
        if self.refresh {
            return !self.busy();
        }
        if self.refs == 0 {
            return false;
        }
        if self.cache_state == 0 {
            return true;
        }
        if self.busy() {
            return false;
        }
        // (all is there for a first picture that waits)
        (!self.waits && self.needs_decode(self.want)) || self.wants_original()
    }

    /// The want of a host bake that its simulator is asked for (`host_asked`),
    /// each frame until its file is no longer needed: the session drops a
    /// transfer that a frame does not want, with the packets it has. So it
    /// lasts while a part of the file, from the disk, is decoded or waits to be
    /// tried again, when `update` does not look at the texture.
    fn host_want(&mut self, id: Uuid) -> Option<aurora_net::image_udp::Want> {
        let TexSource::Host { region, .. } = self.source else {
            self.host_asked = false;
            return None;
        };
        let needed = self.busy() || (!self.waits && self.needs_decode(self.want)) || self.wants_original();
        self.host_asked &= self.refs > 0 && !self.gone && !self.complete && needed;
        if !self.host_asked {
            return None;
        }
        let fresh = std::mem::take(&mut self.host_retry);
        if fresh {
            self.host_generation = next_host_generation();
        }
        Some(aurora_net::image_udp::Want {
            region,
            image: id,
            generation: self.host_generation,
            fresh,
            // Always the whole file. A simulator stops at the packet of the
            // level asked (OpenSim J2KImage m_stopPacket) while the header
            // still counts every packet, and the bytes here are decoded only
            // once complete. A bake is small; the Legacy Viewer's partial
            // levels are not kept for it.
            discard: 0,
            priority: if self.urgent {
                self.px_now().max(OWN_HOST_BAKE_PRIORITY)
            } else {
                self.px_now()
            },
            bake: true,
        })
    }

    /// A disk read, a decode or a download of it is under way.
    fn busy(&self) -> bool {
        self.cache_state == 1 || self.decoding || self.fetching
    }

    /// Never loaded and not coming for now: missing on the asset server
    /// (asked again in ten minutes), or failing again and again.
    fn unavailable(&self) -> bool {
        self.decoded.is_none() && (self.gone || self.failures > 3)
    }

    /// A cached rejection of BC7 means the frame can take the RGBA
    /// levels directly. Waiting for staging would block all other reads
    /// and decodes on a single worker. Keep the usual backpressure when
    /// several workers can build mip chains at once.
    fn stage_rgba_without_waiting(&self, workers: usize) -> bool {
        self.keep_rgba && workers == 1
    }

    fn decode_over(&mut self) {
        self.decoding = false;
        self.growing = false;
    }

    fn source_changed(&mut self) {
        if self.decode_attempt == DecodeAttempt::Retry {
            self.retry_at = None;
        }
        self.decode_attempt = if self.decoding {
            DecodeAttempt::Superseded
        } else {
            DecodeAttempt::First
        };
    }

    /// Asked again from now on: what earlier answers said (missing, failing,
    /// waiting for a retry) is forgotten.
    fn clear_failures(&mut self) {
        self.gone = false;
        self.failures = 0;
        self.retry_at = None;
        self.last_error = None;
        self.error_logged = false;
    }

    /// Texture Refresh (destroy_texture, llviewermenu.cpp): what is held of
    /// it is forgotten and it is downloaded again, not read from the disk
    /// (its files are removed by the caller). The slot keeps showing its
    /// texels until the new ones replace them, where Firestorm shows the
    /// grey placeholder meanwhile. Returns the data it held, to free.
    fn forget(&mut self, epoch: u32) -> Arc<Vec<u8>> {
        self.refresh = false;
        self.epoch = epoch;
        self.complete = false;
        self.info = None;
        self.decoded = None;
        self.sculpt_made = false;
        self.sculpt_part = None;
        self.waits = false;
        // (2: the JPEG 2000 data is read, or not on the disk)
        self.cache_state = 2;
        self.kept = None;
        self.keep_rgba = false;
        self.decode_attempt = DecodeAttempt::First;
        self.failures = 0;
        self.rejected = 0;
        self.retry_at = None;
        self.last_error = None;
        self.error_logged = false;
        self.gone = false;
        self.dirty_cache = false;
        self.stored = false;
        self.original = false;
        self.asked_at = None;
        self.woken_at = None;
        self.fetch_key = 0;
        self.host_asked = false;
        if matches!(self.source, TexSource::Host { .. }) {
            // (an answer already here is of before)
            self.host_generation = next_host_generation();
            self.host_retry = true;
        }
        std::mem::take(&mut self.data)
    }

    /// Its states for `Counts`.
    fn count_bits(&self) -> u8 {
        let mut bits = 0;
        if self.decoded.is_some() {
            bits |= count::LOADED;
        }
        if self.fetching {
            bits |= count::FETCHING;
        }
        if self.refs > 0 && self.decoded.is_none() && self.last_error.is_some() {
            bits |= count::FAILING;
        }
        if self.cache_state == 1 {
            bits |= count::READING;
        }
        bits
    }
}

/// AURORA_TEXTURE_TODO.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TodoMode {
    /// `update` visits the textures listed for it.
    Listed,
    /// It walks every texture, as before the list.
    Walk,
    /// It visits the listed ones; the list and the counters are compared
    /// with a walk of every texture now and then.
    Check,
}

fn todo_mode() -> TodoMode {
    static MODE: std::sync::OnceLock<TodoMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_TEXTURE_TODO").as_deref() {
        Ok("0") => TodoMode::Walk,
        Ok("check") => TodoMode::Check,
        _ => TodoMode::Listed,
    })
}

/// The first pictures of the textures that nothing shows are made last;
/// under `AURORA_TEXTURE_FIRST=all` as soon as their bytes are there, to
/// compare.
fn first_pictures_wait() -> bool {
    static WAIT: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("AURORA_TEXTURE_FIRST").as_deref() != Ok("all"));
    *WAIT
}

/// What decides the texture page of an upload: texel format, level-0
/// size and number of levels.
type ChainSize = (TexelFormat, u32, u32, u32);

struct PendingUpload {
    id: Uuid,
    discard: u8,
    /// `Entry::made_from` once it is shown.
    from: usize,
    /// Staged by the decode job: only the copies are left to record.
    staged: Option<StagedTexture>,
    /// The levels in memory: the whole chain when not staged (written by
    /// the main thread), else only those up to 256 px (UI copies).
    mips: Vec<(u32, u32, Vec<u8>)>,
    alpha: AlphaKind,
    alpha_channel: bool,
    pick_mask: Option<PickMask>,
    turn: Turn,
    /// Original rank, so changing the option or ageing a queued upload
    /// does not apply the discount a second time.
    original_pixels: f32,
    /// `Entry::epoch` when it was decoded: one decoded before a refresh is
    /// dropped.
    epoch: u32,
    /// Counts derived results even after their entry is evicted.
    derived: bool,
    /// Tests: as if staged in a chunk a job still writes in.
    #[cfg(test)]
    held: bool,
}

/// The JPEG 2000 file of a texture, to read on the jobs pool. With a large
/// first batch the objects may be placed only after their texture reads were
/// queued.
struct CacheRead {
    id: Uuid,
    rejected: Option<Arc<Invalidation>>,
    ordinary: bool,
    first: bool,
    pixels: f32,
}

impl CacheRead {
    fn new(id: Uuid, e: &Entry) -> Self {
        let ordinary = e.source == TexSource::Asset && !e.urgent && !e.boosted && !e.keep_pixels && e.fixed_px <= 0.0;
        Self {
            id,
            rejected: None,
            ordinary,
            first: e.decoded.is_none(),
            pixels: if ordinary { e.cache_rank() } else { 0.0 },
        }
    }

    /// Queue visible ones first in the FIFO batch, using the same priority as
    /// decodes. Keep special requests in place.
    fn prioritize(reads: &mut [Self]) -> bool {
        static ORDER: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| std::env::var("AURORA_TEXTURE_BC7_ORDER").unwrap_or_default());
        if reads.len() < 2 {
            return false;
        }
        log::debug!(
            "texture read order: {} requests, {} ordinary visible, arrival {}",
            reads.len(),
            reads.iter().filter(|r| r.ordinary && r.pixels > 0.0).count(),
            *ORDER == "arrival"
        );
        if *ORDER == "arrival" {
            return false;
        }
        Self::visible_first(reads);
        *ORDER != "initial" && reads.len() >= 128 && reads.iter().any(|r| r.ordinary && r.first)
    }

    fn visible_first(reads: &mut [Self]) {
        for run in reads.split_mut(|r| !r.ordinary) {
            // Stable: ties and all unseen requests retain their order.
            run.sort_by_key(|r| {
                std::cmp::Reverse(Turn {
                    first: r.first && r.pixels > 0.0,
                    pixels: r.pixels,
                    ..Default::default()
                })
            });
        }
    }
}

/// One FIFO claim per scheduled job. The worker releases the queue before
/// opening a file or waiting for the GPU. The frame never waits for a claim.
/// Revisit a large burst on frames 1, 2, 4, 8 and 16, then every 16
/// frames while reads remain. Small batches keep their direct dispatch.
struct WaitingReads {
    queue: Arc<Mutex<VecDeque<CacheRead>>>,
    age: u8,
}

impl WaitingReads {
    fn submit(jobs: &Jobs, reads: Vec<CacheRead>, read: impl Fn(CacheRead) -> JobResult + Send + Sync + 'static) -> Self {
        let count = reads.len();
        let batch = Self {
            queue: Arc::new(Mutex::new(reads.into())),
            age: 0,
        };
        let queue = batch.queue.clone();
        jobs.spawn_many(vec![(); count], move |()| {
            let request = queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front()
                .expect("one read per job");
            read(request)
        });
        batch
    }

    /// New reads of what is in view take the slots at the head of the
    /// backlog. A displaced request travels in the new batch, so neither
    /// queue needs extra jobs, cancellations or a second dispatch.
    fn advance(&self, reads: &mut [CacheRead], entries: &HashMap<Uuid, Entry>) -> usize {
        let Ok(mut queue) = self.queue.try_lock() else { return 0 };
        let visible = reads.iter_mut().take_while(|r| r.ordinary && r.pixels > 0.0);
        // A request may have become visible since the last scan. Check
        // just the candidates for displacement against the live sizes.
        let unseen = queue.iter_mut().take(4096).take_while(|r| r.ordinary).filter(|r| {
            r.pixels == 0.0
                && entries
                    .get(&r.id)
                    .is_none_or(|e| e.px_now() <= 0.0 && !e.urgent && !e.boosted && !e.keep_pixels && e.fixed_px <= 0.0)
        });
        let mut moved = 0;
        for (incoming, pending) in visible.zip(unseen) {
            std::mem::swap(incoming, pending);
            moved += 1;
        }
        moved
    }

    fn revisit(&mut self, entries: &HashMap<Uuid, Entry>) -> bool {
        self.age += 1;
        if !self.age.is_power_of_two() && !self.age.is_multiple_of(16) {
            return true;
        }
        // Keep the cadence even on a slow disk or a single worker.
        self.age = self.age.min(16);
        let Ok(mut queue) = self.queue.try_lock() else {
            return true;
        };
        if queue.is_empty() {
            return false;
        }
        let mut changed = 0;
        // Bound the lookups on a single frame even on very large arrivals.
        // A later pass sees further into the batch as workers take its head.
        let n = queue.len().min(4096);
        let reads = &mut queue.make_contiguous()[..n];
        for r in reads.iter_mut().filter(|r| r.ordinary && r.first) {
            let Some(e) = entries.get(&r.id) else { continue };
            if e.refresh || e.cache_state != 1 || e.keep_pixels || e.urgent || e.boosted || e.fixed_px > 0.0 {
                r.ordinary = false;
                continue;
            }
            let pixels = if e.refs == 0 { 0.0 } else { e.cache_rank() };
            if pixels != r.pixels {
                r.pixels = pixels;
                changed += 1;
            }
        }
        if changed > 0 {
            CacheRead::visible_first(reads);
            log::debug!("texture read order: updated {changed} of {n} pending requests");
        }
        true
    }
}

impl PartialEq for PendingUpload {
    fn eq(&self, o: &Self) -> bool {
        self.turn == o.turn
    }
}

impl Eq for PendingUpload {}

impl Ord for PendingUpload {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.turn.cmp(&o.turn)
    }
}

impl PartialOrd for PendingUpload {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// What one frame may spend on uploads: main-thread time, and bytes copied
/// by the GPU (a copy is ~1 ms of GPU per 24 MB).
#[derive(Clone, Copy, Debug)]
pub struct UploadBudget {
    pub time: Duration,
    /// For the textures that show nothing yet.
    pub first: Duration,
    pub bytes: u64,
}

/// How long the textures do without a disk that has not answered. (The pack
/// lets one read through in so long, to see: aurora-texture-pack, silence.rs.)
const SILENCE: Duration = Duration::from_secs(5);
/// First, those that it has a record of wait for it that long: else a stop of a
/// second has the network asked for all that is there of a region.
const HOPE: Duration = Duration::from_secs(2);
/// Once in so long. A disk that stops again and again is not waited for: no
/// texture may wait for ever.
const HOPE_EACH: Duration = Duration::from_secs(30);

/// Main-thread time a frame of `frame` may give to a streaming step: 5 % of
/// the frame (the share Firestorm gives its texture updates, 50 ms a second
/// in llviewerdisplay.cpp), at least `floor` and at most 3 ms. A fast frame
/// keeps the floor; at 15 or 30 frames a second (window in the background,
/// modest machine) the same work is not spread over ten times more time.
pub fn frame_share(frame: Duration, floor: Duration) -> Duration {
    (frame / 20).clamp(floor, Duration::from_millis(3).max(floor))
}

impl UploadBudget {
    /// Bytes that a frame at 60 a second, or a faster one, may copy.
    const COPIED: u64 = 24 << 20;

    /// The budget of a frame that lasts `frame`.
    pub fn for_frame(frame: Duration) -> Self {
        let time = frame_share(frame, Duration::from_micros(800));
        UploadBudget {
            time,
            // 2 ms at 60 frames a second, a thousand small textures: an
            // arrival whose textures are all in the disk cache is copied in
            // two frames instead of five. The floor for a fast frame.
            first: (frame / 8).clamp(time, Duration::from_millis(3).max(time)),
            // the same share of the GPU's time in a slow frame, down to 15 a
            // second: a return to a place of large textures is not four times
            // as long there
            bytes: (Self::COPIED as f64 * (frame.as_secs_f64() * 60.0).clamp(1.0, 4.0)) as u64,
        }
    }
}

impl UploadBudget {
    /// Whether another upload may start after `done` uploads of `bytes`
    /// in `elapsed`: always the first of the frame (a texture larger than
    /// the budget still goes), then while both budgets hold. `first`: its
    /// texture shows nothing yet.
    pub fn allows(&self, done: usize, bytes: u64, elapsed: Duration, first: bool) -> bool {
        done == 0 || (bytes < self.bytes && elapsed < if first { self.first } else { self.time })
    }
}

impl PendingUpload {
    /// Bytes that the GPU copies.
    fn bytes(&self) -> u64 {
        match &self.staged {
            Some(staged) => staged.bytes(),
            None => self.mips.iter().map(|m| m.2.len() as u64).sum(),
        }
    }

    /// A page can fail after decode or even while this upload is at the
    /// head of the queue. Use the existing mip tail before asking again.
    /// This runs *after* pop, so requeue counts the new chain and discard.
    /// The offsets of staged copies stay relative to the original buffer.
    fn fit_memory(&mut self, side: u32, max_discard: u8, trash: &mut Trash<Vec<u8>>) {
        let Some((format, w, h, levels)) = self.chain() else { return };
        let desired = texture_level::limited_discard(0, w, h, max_discard.saturating_sub(self.discard), side);
        let Some(skip) = (1..=desired)
            .rev()
            .find(|&n| u32::from(n) < levels && format.fits((w >> n).max(1), (h >> n).max(1)))
        else {
            return;
        };
        if let Some(staged) = &mut self.staged {
            staged.levels.drain(..usize::from(skip));
        } else {
            for (_, _, pixels) in self.mips.drain(..usize::from(skip)) {
                trash.push(pixels);
            }
        }
        self.discard += skip;
    }

    fn picture(&self) -> Picture {
        Picture {
            level: self.discard,
            from: self.from,
        }
    }

    /// Its staged data can be copied (or it has none: a main-thread write).
    fn ready(&self) -> bool {
        #[cfg(test)]
        if self.held {
            return false;
        }
        self.staged.as_ref().is_none_or(|s| s.data.ready())
    }

    /// Texel format, level-0 size and number of levels of the chain to
    /// upload (what decides its texture page).
    fn chain(&self) -> Option<ChainSize> {
        match &self.staged {
            Some(staged) => staged
                .levels
                .first()
                .map(|l| (staged.format, l.width, l.height, staged.levels.len() as u32)),
            None => self.mips.first().map(|m| (TexelFormat::Rgba8, m.0, m.1, self.mips.len() as u32)),
        }
    }

    /// Done with this upload. Its staging region is released here (the
    /// chunk is recycled once its last region is gone, which must not wait
    /// for another thread); its levels in memory are left to the trash
    /// thread: freeing them here took 1–3 ms a frame while the decode jobs
    /// allocate on every core, unseen by the time budget.
    fn retire(self, trash: &mut Trash<Vec<u8>>) {
        if let Some(mask) = self.pick_mask {
            trash.push(mask.bits);
        }
        for (_, _, pixels) in self.mips {
            if !pixels.is_empty() {
                trash.push(pixels);
            }
        }
    }
}

/// The best picture of a texture that waits for the GPU.
struct Best {
    epoch: u32,
    picture: Picture,
    derived: bool,
    chain: Option<ChainSize>,
    /// It is one of those that `PendingUploads::chains` counts.
    counted: bool,
}

impl Best {
    /// Counts it among the uploads that will take a layer of its size, or no
    /// longer. The counts change nowhere else: each of them is, at any time,
    /// the number of the pictures that say they are counted.
    fn count(&mut self, chains: &mut HashMap<ChainSize, u32>, takes_layer: bool) {
        let Some(chain) = self.chain.filter(|_| self.counted != takes_layer) else {
            return;
        };
        self.counted = takes_layer;
        if takes_layer {
            *chains.entry(chain).or_default() += 1;
        } else if let std::collections::hash_map::Entry::Occupied(mut n) = chains.entry(chain) {
            *n.get_mut() -= 1;
            if *n.get() == 0 {
                n.remove();
            }
        }
    }
}

/// Decoded textures waiting for the GPU, most urgent first.
#[derive(Default)]
struct PendingUploads {
    heap: BinaryHeap<PendingUpload>,
    /// Staged in a chunk a job still writes in: not copyable yet. Kept out
    /// of the heap, so a frame does not pop and push back each of them on
    /// its way to the uploads that can go.
    unready: Vec<PendingUpload>,
    /// Best picture waiting, per texture: a coarser one still in the queue,
    /// or one made from fewer bytes, is dropped when its turn comes (the
    /// better one replaces it).
    finest: HashMap<Uuid, Best>,
    derived: usize,
    /// How many of those best pictures will take a layer, per chain size: the
    /// pages are made for them (`TextureTable::expect_pages`,
    /// `TextureTable::prepare_page`). Not one that will be written where its
    /// slot has a layer of that size, nor one that will be dropped. Whatever
    /// changes that has it counted again (`recount`): no frame walks the
    /// thousands of uploads that may wait.
    ///
    /// Missing here: a coarser picture still in the queue goes all the same
    /// while the best one of its texture is set aside for want of a page, or
    /// once a full memory has refused that one (a bump, even once that one is
    /// shown). The page that it may need is asked for at its turn, a frame or
    /// two late.
    chains: HashMap<ChainSize, u32>,
    seq: u64,
}

impl PendingUploads {
    fn rerank(&mut self, entries: &HashMap<Uuid, Entry>, now: Instant) {
        if self.heap.is_empty() && self.unready.is_empty() {
            return;
        }
        let mut queued = std::mem::take(&mut self.heap).into_vec();
        for upload in queued.iter_mut().chain(&mut self.unready) {
            if let Some(e) = entries.get(&upload.id) {
                upload.turn.pixels = e.priority_pixels(upload.original_pixels, now);
            }
        }
        self.heap = BinaryHeap::from(queued);
    }

    fn len(&self) -> usize {
        self.heap.len() + self.unready.len()
    }

    /// An upload of `id` at `discard` or finer is waiting.
    fn covers(&self, id: &Uuid, epoch: u32, discard: u8) -> bool {
        self.covers_picture(id, epoch, Picture::finished(discard))
    }

    /// An upload of `id` that this picture would not improve is waiting.
    fn covers_picture(&self, id: &Uuid, epoch: u32, picture: Picture) -> bool {
        self.finest
            .get(id)
            .is_some_and(|best| best.epoch == epoch && !picture.beats(Some(best.picture)))
    }

    /// One of `id` waits, however coarse.
    fn hold(&self, id: &Uuid, epoch: u32) -> bool {
        self.level(id, epoch).is_some()
    }

    /// The level of the best one of `id` that waits.
    fn level(&self, id: &Uuid, epoch: u32) -> Option<u8> {
        self.finest
            .get(id)
            .filter(|best| best.epoch == epoch)
            .map(|best| best.picture.level)
    }

    /// Queue an upload, for its `turn`: what it costs and who came before it
    /// are told here.
    fn push(&mut self, mut u: PendingUpload, turn: Turn) {
        self.seq += 1;
        u.turn = Turn {
            cost: turn::upload_cost(u.bytes()),
            seq: self.seq,
            ..turn
        };
        self.requeue(u);
    }

    /// Put back an upload that cannot go yet, at its place. It counts as one
    /// that takes a layer until `recount` looks at its texture.
    fn requeue(&mut self, u: PendingUpload) {
        self.derived += usize::from(u.derived);
        let mut new = Best {
            epoch: u.epoch,
            picture: u.picture(),
            derived: u.derived,
            chain: u.chain(),
            counted: false,
        };
        let old = self.finest.get_mut(&u.id);
        let better = old.as_ref().is_none_or(|old| {
            if old.epoch == new.epoch {
                new.picture.beats(Some(old.picture))
            } else {
                new.epoch.wrapping_sub(old.epoch) < u32::MAX / 2
            }
        });
        if better {
            if let Some(old) = old {
                old.count(&mut self.chains, false);
            }
            new.count(&mut self.chains, true);
            self.finest.insert(u.id, new);
        }
        if u.ready() {
            self.heap.push(u);
        } else {
            self.unready.push(u);
        }
    }

    /// Once a frame: the uploads whose staging chunk became copyable join
    /// the others (one flag read per waiting upload).
    fn promote_ready(&mut self) {
        let mut i = 0;
        while i < self.unready.len() {
            if self.unready[i].ready() {
                let u = self.unready.swap_remove(i);
                self.heap.push(u);
            } else {
                i += 1;
            }
        }
    }

    /// Some wait for their staging memory, and none can go.
    fn starved(&self) -> bool {
        self.heap.is_empty() && !self.unready.is_empty() && !self.unready.iter().any(PendingUpload::ready)
    }

    /// The next one is of a texture that shows nothing yet.
    fn next_is_first(&self) -> bool {
        self.heap.peek().is_some_and(|u| u.turn.first)
    }

    /// Counts again whether the best picture of `id` that waits will take a
    /// layer (`chains`), its texture being `e` now (None: evicted). To be
    /// called at every change of what `upload_in` goes by at its turn: the
    /// slot, the size on the card, the picture shown, a refresh.
    fn recount(&mut self, id: &Uuid, e: Option<&Entry>) {
        let Some(best) = self.finest.get_mut(id) else {
            return;
        };
        // (what does not go is dropped)
        let goes = |e: &&Entry| !e.refresh && e.epoch == best.epoch && (best.derived || best.picture.beats(e.shown()));
        let takes_layer = best.chain.zip(e.filter(goes)).is_some_and(|(chain, e)| e.takes_layer(chain));
        best.count(&mut self.chains, takes_layer);
    }

    /// Uploads waiting, copyable or not, that will take a layer of that size.
    fn queued(&self, chain: ChainSize) -> u32 {
        self.chains.get(&chain).copied().unwrap_or(0)
    }

    /// The most urgent copyable upload that is still the finest of its
    /// texture; the coarser ones met on the way are retired.
    fn pop(&mut self, trash: &mut Trash<Vec<u8>>) -> Option<PendingUpload> {
        while let Some(u) = self.heap.pop() {
            self.derived -= usize::from(u.derived);
            if let Some(best) = self.finest.get_mut(&u.id) {
                if best.epoch != u.epoch || best.picture.beats(Some(u.picture())) {
                    u.retire(trash);
                    continue;
                }
                best.count(&mut self.chains, false);
                self.finest.remove(&u.id);
            }
            return Some(u);
        }
        None
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TextureStats {
    pub total: usize,
    pub loaded: usize,
    pub fetching: usize,
    pub decoding: usize,
    pub pending_upload: usize,
    pub uploaded_bytes_frame: u64,
    pub uploads_frame: usize,
    /// Uploads since the start: staged by the decode job (the main thread
    /// recorded copies) and direct (written by the main thread).
    pub uploads_staged: u64,
    pub uploads_direct: u64,
    /// In use, never loaded, and the last fetch failed.
    pub failing: usize,
    /// Listed for `update`: they have work, or wait for a retry delay, the
    /// disk cache (its index, or a disk that has just stopped answering),
    /// room in a memory that is short or their upload.
    pub listed: usize,
    /// Memory budget (texture_budget.rs): bytes the pages may hold now, the
    /// pressure step, and textures lowered on the GPU since the start.
    pub target_bytes: u64,
    pub pressure: u8,
    pub reduced: u64,
    /// The highest step held because the window stepped back (gaming mode,
    /// minimised, behind), not because the memory is short.
    pub stepped_back: Option<texture_budget::SteppedBack>,
}

/// Demo textures without a file to decode (AURORA_DEMO_STREAM under a
/// forced memory budget): `texels` draws the mip chain of one of them
/// (`has`) at a discard level, on the background pool, when the streamer
/// wants it finer than it is, as a decode of downloaded data would. Without
/// it a demo texture lowered by the memory budget could never load again.
#[derive(Clone, Copy)]
pub struct DemoSource {
    pub has: fn(&Uuid) -> bool,
    pub texels: fn(&Uuid, u8) -> Vec<(u32, u32, Vec<u8>)>,
}

/// Discard level of a texture of `full` pixels (its largest side) to cover
/// `px` pixels on screen, among the `levels` its file holds.
pub(super) fn discard_for(full: f32, px: f32, levels: Option<u8>) -> u8 {
    let d = (full / px.max(8.0)).log2().floor().clamp(0.0, 5.0) as u8;
    levels.map_or(d, |l| d.min(l.min(5)))
}

/// The maximum resolution in pixels, clamped to 512..2048 as
/// RenderMaxTextureResolution.
fn cap_px(max_resolution: u32) -> f32 {
    max_resolution.clamp(512, 2048) as f32
}

/// The discard level the maximum resolution leaves a texture of `full`
/// pixels at the finest: 1 for a 2048 texture under 1024.
fn capped_discard(full: f32, max_resolution: u32, levels: Option<u8>) -> u8 {
    discard_for(full, cap_px(max_resolution), levels)
}

/// The discard level a texture is loaded to, and the one it is lowered to
/// under memory pressure when it holds more, the sizes on screen divided
/// by what the pressure step takes (`texture_budget::dropped`: in view,
/// out of view). Loading follows what is in view; lowering stops at what
/// the texture would need from where the camera is, half a level finer, so
/// the two never chase each other (`keep <= want`). The maximum resolution
/// caps what is left once divided, as in the Legacy Viewer (`capped`): at
/// 2048 a texture seen close keeps its level under pressure.
fn wanted(full: f32, levels: Option<u8>, e: &Entry, (in_view, away): (f32, f32)) -> (u8, u8) {
    let seen = e.fixed_px.max(e.capped(e.need_px / in_view));
    let near = seen.max(e.capped(e.away_px / away));
    (
        discard_for(full, seen, levels),
        discard_for(full, near * std::f32::consts::SQRT_2, levels),
    )
}

/// A bake of our own avatar: its URL holds `/texture/<our agent>/` (the
/// appearance service's `texture/<avatar>/<bake>/<texture>`, `bake_source`),
/// or the simulator holds it for our agent.
fn own_bake(own_bakes: &str, own_agent: Uuid, source: &TexSource) -> bool {
    match source {
        TexSource::Bake { url } => !own_bakes.is_empty() && url.contains(own_bakes),
        TexSource::Host { avatar, .. } => !own_agent.is_nil() && *avatar == own_agent,
        TexSource::Asset => false,
    }
}

/// Size of a texture at full resolution: that of its file, else from what
/// it holds on the GPU (demo textures have no file), else unknown. So is one that
/// no texture has, which a header may claim: it would take the memory of the others.
fn full_size(e: &Entry) -> Option<(u32, u32)> {
    match (e.info, e.decoded) {
        (Some(i), _) => i.is_of_a_texture().then_some((i.width, i.height)),
        (None, Some(d)) if e.gpu_size.0 > 0 => Some((e.gpu_size.0 << d, e.gpu_size.1 << d)),
        _ => None,
    }
}

/// Bytes that a texture takes of the card at a discard level, with its mip
/// chain; 0 while its size is not known.
fn bytes_at(e: &Entry, discard: u8, bc7: bool) -> u64 {
    let Some((w, h)) = full_size(e) else { return 0 };
    let resident = e.decoded.is_some() && e.gpu_size.0 > 0;
    let (w, h) = if resident && e.decoded == Some(discard) {
        e.gpu_size
    } else {
        texture_level::discard_size(w, h, discard)
    };
    // Predict the first upload. Once resident, trust the actual format:
    // some images failed the BC7 quality check or needed a direct write.
    let compressed = if resident {
        e.gpu_format == TexelFormat::Bc7
    } else {
        bc7 && !e.keep_rgba
    };
    let format = if compressed { TexelFormat::Bc7 } else { TexelFormat::Rgba8 };
    aurora_render::texture_costs::of_card().chain(format, w, h)
}

/// `Entry::slot` of a texture that could not have one (`acquire`, with the
/// table full of textures in use): the white texture, which its faces draw.
/// The renderer takes no texels for it.
const NO_SLOT: u32 = aurora_render::textures::WHITE;

/// What an evicted texture leaves to free off the main thread: its J2C
/// data, its sculpt map and its last error.
type Evicted = (Arc<Vec<u8>>, Option<Arc<SculptMap>>, Option<String>);

/// The slots of the renderer's texture table, as the streamer takes them
/// and gives them back (the tests stand in for the table).
trait SlotTable {
    /// A slot showing what stands in for a texture that is read so, None when
    /// the table is full.
    fn stand_in(&mut self, read_as: ReadAs) -> Option<u32>;
    /// The slot, while it has no texels of its own, shows that instead.
    fn show_stand_in(&mut self, slot: u32, read_as: ReadAs);
    fn free(&mut self, slot: u32);
    /// The slot shows what stands in for its texture again, whatever it showed.
    fn show_loading(&mut self, slot: u32) -> bool;
    /// The slot, while it has no texels of its own, shows the missing grey.
    fn show_missing(&mut self, slot: u32) -> bool;
    /// A slot holding these texels, None when refused.
    fn create(&mut self, mips: &[MipLevel]) -> Option<u32>;
    /// The slot's texels replaced by these, false when refused.
    fn replace(&mut self, slot: u32, mips: &[MipLevel]) -> bool;
    /// After a refused `create` or `replace`: the page ran out of video
    /// memory or bindings and may be available later.
    fn refused_for_memory(&self) -> bool;
}

impl SlotTable for Renderer {
    fn create(&mut self, mips: &[MipLevel]) -> Option<u32> {
        self.create_texture(mips)
    }

    fn replace(&mut self, slot: u32, mips: &[MipLevel]) -> bool {
        self.replace_texture(slot, mips)
    }

    fn refused_for_memory(&self) -> bool {
        self.textures.retry_after_refusal().is_some()
    }

    fn stand_in(&mut self, read_as: ReadAs) -> Option<u32> {
        self.textures.create_stand_in(read_as)
    }

    fn show_stand_in(&mut self, slot: u32, read_as: ReadAs) {
        self.textures.show_stand_in(slot, read_as);
    }

    fn free(&mut self, slot: u32) {
        self.free_texture(slot);
    }

    fn show_loading(&mut self, slot: u32) -> bool {
        self.textures.show_loading(slot)
    }

    fn show_missing(&mut self, slot: u32) -> bool {
        self.textures.show_missing(slot)
    }
}

/// What `upload` asks of the texture table besides its slots.
trait PagedTable: SlotTable {
    /// The pages are made meanwhile for the uploads that will take a layer: so
    /// many of each size.
    fn expect_pages(&mut self, chains: impl Iterator<Item = (ChainSize, u32)>);
    /// Whether an upload of this size can go to that slot: it has such a layer
    /// already, or a page is there. `queued`: the uploads waiting behind this
    /// one that will take a layer of that size too.
    fn prepare_page(&mut self, slot: u32, chain: ChainSize, queued: u32) -> bool;
    /// The slot's texels replaced by the upload's, false when refused. Its
    /// levels larger than `keep_side` may be taken from it.
    fn send(&mut self, slot: u32, upload: &mut PendingUpload, keep_side: u32) -> bool;
    /// After a refused one: when a full memory is tried again. None: the
    /// texture is refused for good.
    fn retry_after_refusal(&self) -> Option<Instant>;
}

impl PagedTable for Renderer {
    fn expect_pages(&mut self, chains: impl Iterator<Item = (ChainSize, u32)>) {
        self.textures.expect_pages(chains);
    }

    fn prepare_page(&mut self, slot: u32, chain: ChainSize, queued: u32) -> bool {
        self.textures.prepare_page(slot, chain, queued)
    }

    fn send(&mut self, slot: u32, upload: &mut PendingUpload, keep_side: u32) -> bool {
        match &upload.staged {
            Some(staged) => self.replace_texture_staged(slot, staged),
            None => self.replace_texture_streamed(slot, &mut upload.mips, keep_side),
        }
    }

    fn retry_after_refusal(&self) -> Option<Instant> {
        self.textures.retry_after_refusal()
    }
}

/// The alpha classes of the renderer's built-in slots: the transparent
/// texture has no visible pixel. Every renderer has them, the one of a GPU
/// recovery too (`gpu_reset_into`): without them, a face of the built-in
/// transparent texture is drawn opaque, as the shine layers of mesh heads
/// (eyebrows, lips, eyes) black after a reset.
fn builtin_alpha() -> Vec<AlphaKind> {
    let mut a = vec![AlphaKind::Opaque; 16];
    a[aurora_render::textures::TRANSPARENT as usize] = AlphaKind::Mask;
    a
}

/// Alpha class of a bindless slot; a change bumps `generation` and is
/// listed in `changes` (`TextureStreamer::take_alpha_changes`).
fn set_slot_alpha(alpha: &mut Vec<AlphaKind>, generation: &mut u64, changes: &mut Vec<u32>, slot: u32, a: AlphaKind) {
    let i = slot as usize;
    if i >= alpha.len() {
        alpha.resize(i + 1024, AlphaKind::Opaque);
    }
    if alpha[i] != a {
        alpha[i] = a;
        *generation += 1;
        changes.push(slot);
    }
}

/// Whether the picture in `slot` has an alpha channel (`has_alpha_channel`).
fn set_slot_alpha_channel(channels: &mut Vec<bool>, generation: &mut u64, changes: &mut Vec<u32>, slot: u32, has: bool) {
    let i = slot as usize;
    if i >= channels.len() {
        channels.resize(i + 1024, false);
    }
    if channels[i] != has {
        channels[i] = has;
        *generation += 1;
        changes.push(slot);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReductionReason {
    MaxResolution,
    Pressure,
    Recovery,
}

#[derive(Clone, Copy)]
struct Reduction {
    id: Uuid,
    keep: u8,
    held: u64,
    reason: ReductionReason,
    /// Once a page is requested, retry only against the original texels.
    waiting_for: Option<u64>,
}

pub struct TextureStreamer {
    entries: HashMap<Uuid, Entry>,
    bake_watch: Option<Weak<BakeWatch>>,
    /// Uploads can outlive eviction. A newly acquired entry must not
    /// accept the previous occupant's data after a texture refresh.
    asset_epoch: u32,
    /// The host bakes that may still be asked of a simulator
    /// (`retarget_host_bakes`), pruned there once finished; one its simulator
    /// does not have stays, for the avatar's next region.
    host_bakes: HashSet<Uuid>,
    /// The textures `update` has something to do for (`Entry::has_work`),
    /// each listed once. It only visits these: walking every texture at
    /// each frame cost 0.14 to 0.17 ms for the 4,300 textures of a skybox
    /// at rest, and 0.26 to 0.45 ms with the 13,700 of a busy region, kept
    /// 45 s after leaving it. Every change to what `has_work` reads goes
    /// through `settle`.
    todo: Vec<Uuid>,
    /// The textures that nothing shows and whose first picture could be made
    /// (`Entry::waits`), in the order they came: it is made for the first size
    /// noted (`Entry::comes_into_view`), or once the workers have nothing else
    /// to do (`let_some_out`). Some were shown since, or are gone.
    unseen: VecDeque<Uuid>,
    /// Loaded, downloading, failing and being read: counted as the
    /// textures change, not by the walk.
    counts: Counts,
    /// AURORA_TEXTURE_TODO=check: updates since the session began.
    checks: u32,
    by_fetch_key: HashMap<u64, Uuid>,
    /// Downloads to rank again, or to drop (nothing uses the texture any
    /// more), told to the fetcher at the next `update`.
    moved: Vec<(u64, f32)>,
    promote_visible: bool,
    /// A larger size on screen asks for its level at once (`note_usage`), and
    /// what has just grown is noted before its turn (`growth_watch`). Both
    /// wait for the passes under `AURORA_TEXTURE_SIZES=cycle`, to compare.
    pub(super) follow_growth: bool,
    dropped: Vec<u64>,
    /// `/texture/<our agent>/`: the path of our own bakes (`set_agent`).
    own_bakes: String,
    own_agent: Uuid,
    next_key: u64,
    uploads: PendingUploads,
    /// Staging memory of the renderer, given to the decode jobs.
    pub staging: Option<Arc<StagingPool>>,
    /// The decode jobs compress to BC7 the textures that come out of it
    /// unharmed (`aurora_render::bc7`): the GPU has BC compression and
    /// AURORA_TEXTURE_BC7 does not turn it off.
    pub bc7: bool,
    /// What the decoder reads in the files is kept on the disk, and read there
    /// instead of in them from then on (`texture_pack.rs`).
    pub uses_pack: bool,
    /// Alpha class by bindless slot (fast lookup during list building).
    pub alpha_by_slot: Vec<AlphaKind>,
    /// Aurora Weather's foliage by slot (`jobs::classify_foliage`): leaves
    /// fall from where the top of the canopy map is such a texture.
    pub foliage_by_slot: Vec<bool>,
    /// The classifier's verdicts, once per texture id.
    foliage_by_id: HashMap<Uuid, bool>,
    /// Textures never taken as foliage (the Weather settings' exclusion
    /// list, for false positives).
    foliage_excluded: std::collections::HashSet<Uuid>,
    /// Textures always taken as foliage: the Linden trees'.
    foliage_forced: std::collections::HashSet<Uuid>,
    pub(super) pick_masks: HashMap<Uuid, PickMask>,
    /// Per slot: the decoded image has an alpha channel (LL sends such
    /// faces to the alpha pool when rigged or glowing, even if opaque).
    pub alpha_channel_by_slot: Vec<bool>,
    cache_dir: Arc<PathBuf>,
    /// Procedural demo textures: id -> slot.
    local_slots: HashMap<Uuid, u32>,
    /// Those of `local_slots` video memory refused a page for at first,
    /// not yet handed on (`take_refused_local`).
    local_refused: Vec<u32>,
    /// The slots of `local_slots` still showing the placeholder (their
    /// page refused, or their write's staging buffer: `note_lost_local`):
    /// not drawn yet, so not `is_local` nor settled, and wanted.
    local_waiting: HashSet<u32>,
    /// The slots of `local_slots` holding a procedural demo texture (not a
    /// local file or a media texture): the ones `note_lost_local` and
    /// `send_again` make again.
    local_procedural: HashSet<u32>,
    /// The gobos that a worker makes, or has made, for the light that waits
    /// for them (`gobo_ready`).
    gobos_made: HashMap<Uuid, Arc<OnceLock<LocalMade>>>,
    /// The slots of `local_slots` refused for good when made again while
    /// they waited (they leave `local_waiting`): they show the missing grey,
    /// opaque, not coming, as an unavailable streamed texture
    /// (`is_unavailable`), so nothing waits for them.
    local_missing: HashSet<u32>,
    /// The mip chains of those of `local_waiting` video memory refused, kept
    /// from their first try: `send_again` sends them as they are, instead
    /// of making the picture again on the frame thread at every turn.
    local_pending: HashMap<u32, LocalMade>,
    /// Worker-prepared local pixels, shared with avatar baking and UI previews.
    local_images: HashMap<Uuid, Arc<aurora_render::preview::Image>>,
    /// Derived maps use ordinary streamed entries, slots and memory accounting.
    legacy_bumps: HashMap<(Uuid, u8), Uuid>,
    legacy_bump_entries: HashMap<Uuid, legacy_bump_stream::LegacyBumpState>,
    legacy_bump_jobs: usize,
    /// The full size of the textures evicted since the session began
    /// (`known_size`): an avatar's complexity counts its textures' sizes,
    /// and forgetting them on eviction made our own complexity move with
    /// the texture memory, a "Your avatar complexity is N" notice each
    /// time (#3381). 12 bytes a texture.
    evicted_sizes: HashMap<Uuid, (u32, u32)>,
    /// Textures the asset server does not have (403, 404), evicted before
    /// their ten minutes were up: when to ask again. A fresh entry made
    /// for one comes back missing until then, instead of fetching at once
    /// each time the texture leaves the view and comes back (#1859).
    evicted_gone: HashMap<Uuid, Instant>,
    /// Bumped whenever a slot's alpha class or alpha channel, or a sculpt
    /// map, changes.
    pub generation: u64,
    /// The number of the last map that came in part (`sculpt_part_number`).
    sculpt_parts: u32,
    /// Slots whose alpha class or alpha channel changed since the scene
    /// last took them: it classifies the faces using them again (their
    /// pass is cached, and the GPU lists read it).
    alpha_changes: Vec<u32>,
    /// Slots whose texture showed its first pixels since the last
    /// `take_first_texels` (the rez effect's objects waiting for them).
    first_texels: Vec<u32>,
    max_decodes: usize,
    /// Decodes under way, those that wait in `queue` included.
    decodes: usize,
    /// The decodes that no worker has taken yet, and what the workers need
    /// for them (texture_arrival.rs). Made at the first update.
    shop: Option<Arc<Shop>>,
    /// Those that a worker kept a frame from filing: the next one does.
    unfiled: Vec<Filed<DecodeWork>>,
    /// Requests for the rest of a texture that is held in part, in the order
    /// they were sent, and when each is late: what is held is shown then.
    awaited: VecDeque<(Instant, u64)>,
    /// The levels wanted have changed since the frame last went over the
    /// decodes that wait (`revisit_decodes`).
    decodes_to_revisit: bool,
    /// What those workers finish (`take_finished`).
    finished: Option<crossbeam_channel::Receiver<JobResult>>,
    /// How many of the pictures that `update` has made from the records will
    /// take a layer, per chain size (`expect_pages`).
    coming: HashMap<ChainSize, u32>,
    /// The disk has stopped answering: until then the textures do without it
    /// (`SILENCE`).
    silent: Option<Instant>,
    /// Until then those that it has a record of wait for it (`HOPE`). Kept
    /// afterwards, for the next time that it stops (`HOPE_EACH`).
    hope: Option<Instant>,
    /// What each texture has of a memory that is short (texture_share.rs,
    /// texture_fit.rs). None: the steps and the stages of texture_budget.rs
    /// (`pressure`, `foreground`), at rest otherwise.
    share: Option<Share>,
    /// With the share: the geometry holds back as well.
    guards: bool,
    /// Bytes that the meshes may take more before it does
    /// (`texture_budget::room_for_meshes`).
    pub(super) mesh_room: Option<u64>,
    /// The pressure that the log was last told, and when.
    pressure_told: Option<(u8, Instant)>,
    /// Memory pressure step (texture_budget.rs), decided in `maintain`.
    pressure: Pressure,
    /// The window in the background long enough to give its textures back
    /// (texture_budget::Background), and its state (`set_window_state`).
    background: texture_budget::Background,
    in_front: bool,
    minimized: bool,
    /// What the Director makes of the view
    /// (`texture_budget::Background::shown_as`), and whether a live recording
    /// behind has been short of memory for too long.
    film: Film,
    film_short: texture_budget::FilmShort,
    film_stops: bool,
    /// Gaming mode (app/gaming_mode.rs): the textures go back after a
    /// minimised window's second, the avatars' bakes too
    /// (`set_stepped_back`).
    stepped_back: bool,
    /// The other viewers on this PC (instances.rs): the budget is shared
    /// with them. And what the driver counts for this one, for them.
    peers: crate::instances::Peers,
    video_usage: u64,
    /// The card as every program uses it (gpu_load.rs), its total memory
    /// (read with the first budget pass), and the target eased on its rise.
    gpu: crate::gpu_load::GpuLoad,
    card_total: Option<u64>,
    /// The card's identity, 0 until known (instances.rs).
    card_luid: u64,
    /// The card was asked for: not asked again when it has no answer.
    card_asked: bool,
    card_sharing: bool,
    relief: texture_budget::Relief,
    target_ramp: texture_budget::TargetRamp,
    passing: texture_budget::Passing,
    last_budget: Instant,
    /// A pass that takes some of the textures in each frame.
    turns: Option<Turns>,
    /// Passes of `recompute_wants` since the step last changed.
    passes_at_step: u32,
    /// Loaded textures to lower to a discard level, listed by the last
    /// pass (under pressure, or finer than the maximum resolution) and done
    /// a few per frame, the largest first: taken from the end.
    reductions: VecDeque<Reduction>,
    /// Some of them may be of the maximum resolution (`reduce` looks).
    over_maximum: bool,
    /// A frame used its entire allowance without finding a destination.
    /// Resume at the next candidate even if a wants pass reorders the queue.
    reductions_blocked: bool,
    /// Bytes still to give back since the last budget reading. Only an
    /// accepted copy counts towards this goal. No limit until the first reading.
    to_lower: u64,
    /// Bytes the textures would hold one pressure step below, from the
    /// last pass.
    bytes_below: u64,
    /// The photo quality: the textures in view at full resolution.
    pub full_resolution: bool,
    /// Preferences › Graphics › Maximum texture resolution (the Legacy
    /// Viewer's RenderMaxTextureResolution): the largest side ordinary
    /// textures are loaded at, see `note_usage`.
    max_resolution: u32,
    pub(super) adaptive: super::texture_loading::Adaptive,
    foreground: Foreground,
    /// Visible scenery still waiting for its first pixels at the last pass.
    pending_scenery: usize,
    reserve: u64,
    scene_priority: bool,
    /// Textures in view still loading, from the last pass.
    pending_in_view: usize,
    /// Passes of `recompute_wants` so far (a photo waits for one after the
    /// drawing resumes, `snapshot::PausedWait`).
    wants_passes: u64,
    /// The last pass dropped every texture to its last level
    /// (`texture_budget::Background::drops_all`): a photo waits for a pass
    /// that does not (`wants_dropped`).
    wants_dropped: bool,
    /// The last `update` had somewhere to download textures from.
    can_fetch: bool,
    /// Textures the demo draws itself, see [`DemoSource`].
    pub demo_source: Option<DemoSource>,
    /// Textures also wanted as egui images (profile pictures...): small CPU copies.
    ui_wanted: std::collections::HashSet<Uuid>,
    /// Textures whose upload a full video memory refused, waiting to be
    /// sent again (one warning while any wait, one line when all went).
    memory_waits: MemoryWaits,
    /// UI users other than the bounded hover cache: they keep the texture
    /// for as long as they ask for it (`UI_ASK_LAPSE`).
    ui_permanent: std::collections::HashSet<Uuid>,
    /// When each of those was last asked for.
    ui_asked: HashMap<Uuid, Instant>,
    /// Only the currently displayed large outfit portrait requests HD UI pixels.
    outfit_portrait: Option<Uuid>,
    ui_ready: HashMap<Uuid, (u32, u32, Vec<u8>)>,
    ui_previews: super::texture_ui::Images,
    pub stats: TextureStats,
    last_maintenance: Instant,
    /// Unused textures are evicted after this long (shortened by the
    /// AURORA_DEMO_TEXTURES_CHURN test).
    pub evict_after: Duration,
    /// What the place one is in shows, and what the next one is to show.
    places: Places,
    /// Textures whose last reference went away, oldest first, with the
    /// time it did (an entry used again since has another `unused_since`).
    unused: VecDeque<(Instant, Uuid)>,
    /// Textures with downloaded data not known to be in the disk cache yet
    /// (`Entry::dirty_cache`), each once.
    dirty: Vec<Uuid>,
    /// Textures whose bytes the disk has as well, and when to look whether
    /// they may leave the memory (`let_files_go`).
    idle: Vec<(Instant, Uuid)>,
    missing: Missing,
    /// Refreshed textures whose files the next `update` removes from the
    /// disk cache.
    forgotten: Vec<(Uuid, CacheChange)>,
    cache_writes: CacheWrites,
    /// Those of the grids left this session, by their store
    /// (`change_grid`): one folder has one queue, so that what a first visit
    /// still saves never lands after a removal of the next one.
    left_writes: HashMap<PathBuf, CacheWrites>,
    waiting_reads: Vec<WaitingReads>,
    /// What evicted textures leave to free (`evict`), handed to the trash
    /// thread by `maintain`.
    evicted: Vec<Evicted>,
    /// Textures in use that have no slot (`acquire`, with the table full),
    /// and those the log was not told of yet (one line for all of them,
    /// `report_slotless`).
    slotless: usize,
    slotless_unreported: usize,
    /// The textures without a slot, given one as soon as the table has
    /// room (`give_slots`), and those that got theirs since the scene last
    /// took them (`take_reslotted`): what draws them still holds the white
    /// texture and is built again. Without it a texture worn or in sight
    /// stayed white for as long as it was used, until the next login
    /// (#2822).
    slotless_ids: Vec<Uuid>,
    /// The textures whose slot still shows pixels of the grid left
    /// (`change_grid`, without the renderer at hand), until
    /// `clear_grid_left`.
    grid_left: Vec<Uuid>,
    reslotted: Vec<Uuid>,
    last_reslot: Instant,
    /// Textures that just became unavailable (`is_unavailable`): `upload`
    /// points their slot at the missing grey, so that their faces leave the
    /// rez grid (`textures::MISSING`).
    unavailable: Vec<Uuid>,
    /// Host bakes to ask of their simulator this frame (`TexSource::Host`).
    host_wants: Vec<aurora_net::image_udp::Want>,
    /// The previous frame had host bakes in flight, so an empty list still
    /// goes out and the simulator is told to stop.
    host_live: bool,
    /// Decoded levels the uploads are done with and download bodies once
    /// merged, freed off this thread.
    trash: Trash<Vec<u8>>,
    /// Measure of the loading episodes (`texture load:` in the log): what
    /// the decode jobs spent, what the main thread counts, and the episode
    /// under way.
    meter: Arc<DecodeMeter>,
    load: LoadTotals,
    watch: LoadWatch,
}

/// One wake-up for a local bake that released its missing textures.
/// A reply can bring bytes after the last user left. The bake must
/// acquire the texture again for the streamer to decode them.
pub(crate) struct BakeWatch {
    ids: HashSet<Uuid>,
    changed: AtomicBool,
}

impl BakeWatch {
    pub(crate) fn changed(&self) -> bool {
        self.changed.load(AtomicOrdering::Relaxed)
    }

    fn notify(watch: &mut Option<Weak<Self>>, id: &Uuid) {
        let Some(weak) = watch else { return };
        if let Some(active) = weak.upgrade() {
            if !active.ids.contains(id) {
                return;
            }
            active.changed.store(true, AtomicOrdering::Relaxed);
        }
        *watch = None;
    }
}

/// Shared image sources for an isolated appearance preview, decoded on a worker.
#[derive(Clone)]
pub struct PreviewSource {
    pub local: Option<Arc<aurora_render::preview::Image>>,
    pub bytes: Arc<Vec<u8>>,
    /// They are its whole file.
    pub whole: bool,
    pub jpeg: PathBuf,
    /// Where it may have a record, which its picture is made from sooner.
    pub pack: Option<Arc<Pack>>,
    /// A refresh or a corrupt source can still be waiting on a disk
    /// worker when a preview job gets its copy of the new bytes.
    pub cache_pending: bool,
    /// The level to decode (`Entry::finished_level`).
    pub decoded: Option<u8>,
    pub size: Option<(u32, u32)>,
    pub procedural: bool,
    pub missing: Missing,
}
pub type PreviewRevision = (usize, Option<u8>, Option<(u32, u32)>, bool);

/// The textures that a window, a bake or a bump map found nothing of: their
/// bytes had left the memory, and the disk has them no more (a cache that was
/// emptied, or too small for what is in use). The loader fetches their files.
#[derive(Clone, Default)]
pub struct Missing {
    asked: Arc<parking_lot::Mutex<Vec<Uuid>>>,
    /// `Entry::returns`, for a revision to change when a file is back.
    returns: usize,
}

/// Only appearance composition may use a verified record while the original
/// JPEG is guarded. Keep that path out of export snapshots.
pub(crate) struct BakeSource {
    source: PreviewSource,
    guard: Option<Arc<Invalidation>>,
    /// `Entry::grows`.
    grows: bool,
}

impl BakeSource {
    pub(crate) fn bake_ready(&self, id: Uuid) -> bool {
        self.source.bake_ready(id)
    }

    /// `bake_ready`, and nothing better is on its way: for what is made of it
    /// only once.
    pub(crate) fn bake_final(&self, id: Uuid) -> bool {
        let streamed = self.source.local.is_none() && !self.source.procedural && reserved_preview(&id).is_none();
        self.bake_ready(id) && !(streamed && self.grows)
    }

    pub(crate) fn bake_revision(&self) -> PreviewRevision {
        let mut revision = self.source.bake_revision();
        if self.guard.is_some() && self.source.bytes.is_empty() {
            // Distinguish the fallback from fresh bytes at the same level.
            revision.0 |= 2;
        }
        revision
    }

    pub(crate) fn bake_image(self, id: Uuid) -> Option<Arc<aurora_render::preview::Image>> {
        self.source.bake_with_guard(id, self.guard.as_deref())
    }
}

fn legacy_bump_diagnostics() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("AURORA_DEBUG_LEGACY_BUMP").is_ok_and(|v| v == "1"));
    *ENABLED
}

#[path = "texture_arrival.rs"]
mod arrival;
#[path = "texture_fit.rs"]
mod fit;
use fit::{Found, Sizes, Turns};
#[path = "legacy_bump_stream.rs"]
mod legacy_bump_stream;
#[cfg(test)]
#[path = "texture_storm.rs"]
mod storm;
#[path = "texture_travel.rs"]
mod travel;
#[cfg(test)]
#[path = "texture_turns.rs"]
mod turns_tests;
pub use arrival::{Arrived, Grows};
use arrival::{LATE, OnItsWay, Reception, Shop, Ticket, View};
pub use travel::Travel;
use travel::{Hold, Places};

impl PreviewSource {
    /// With its file in `cache_dir`.
    pub fn with_files(self, cache_dir: &std::path::Path, id: &Uuid) -> PreviewSource {
        if self.cache_pending {
            return self;
        }
        PreviewSource {
            jpeg: TextureStreamer::cache_path(cache_dir, id, true),
            ..self
        }
    }

    /// Appearance editing can use resident pixels immediately and improve
    /// them as finer levels arrive; export still requires the original data.
    pub fn bake_ready(&self, id: Uuid) -> bool {
        self.local.is_some() || self.decoded.is_some() || self.procedural || reserved_preview(&id).is_some()
    }

    pub fn bake_revision(&self) -> PreviewRevision {
        let mut revision = self.revision();
        if self.local.is_none() {
            // Download packets do not change pixels until a new resident level
            // is ready. Invalidating for every packet would starve the worker.
            revision.0 = self.reading();
        }
        revision
    }

    /// What a revision says of where the pixels are read, whatever the bytes
    /// held.
    fn reading(&self) -> usize {
        4 * self.missing.returns + usize::from(self.cache_pending)
    }

    pub fn bake_image(self, id: Uuid) -> Option<Arc<aurora_render::preview::Image>> {
        self.bake_with_guard(id, None)
    }

    fn bake_with_guard(self, id: Uuid, guard: Option<&Invalidation>) -> Option<Arc<aurora_render::preview::Image>> {
        if let Some(rgba) = reserved_preview(&id) {
            return Some(Arc::new(aurora_render::preview::Image {
                size: [1, 1],
                rgba: rgba.to_vec().into(),
            }));
        }
        if let Some(image) = self.made_here(id) {
            return Some(image);
        }
        Some(image_of(&self.resident(&id, guard)?))
    }

    /// Inspector pixels at the resident resolution, decoded on a worker.
    /// Exports must wait for discard 0.
    pub fn inspector_image(self, id: Uuid) -> Option<Arc<aurora_render::preview::Image>> {
        if let Some(rgba) = reserved_preview(&id) {
            return Some(Arc::new(aurora_render::preview::Image {
                size: [1, 1],
                rgba: rgba.to_vec().into(),
            }));
        }
        if let Some(image) = self.made_here(id) {
            return Some(image);
        }
        let discard = self.decoded?;
        let shown = self.shown(&id, None, |_| discard)?;
        // (an export would take a coarser one for the texture itself)
        (shown.discard <= discard).then(|| image_of(&shown))
    }

    /// The picture of what is no file of the grid.
    fn made_here(&self, id: Uuid) -> Option<Arc<aurora_render::preview::Image>> {
        self.local.clone().or_else(|| {
            let (rgba, width, height) = made_picture(&id)?;
            Some(Arc::new(aurora_render::preview::Image {
                size: [width, height],
                rgba: rgba.into(),
            }))
        })
    }

    /// Its record, on a worker. `guard`: its file is not to be read, nor what
    /// came of the rejected ones.
    fn record(&self, id: &Uuid, guard: Option<&Invalidation>) -> Option<Kept> {
        texture_pack::find(self.pack.as_ref()?, id, guard.map_or(&[], |p| p.recovered.as_slice()))
    }

    /// The picture that the world shows, or the finest that is held.
    fn resident(&self, id: &Uuid, guard: Option<&Invalidation>) -> Option<Shown> {
        match self.decoded {
            Some(discard) => self.shown(id, guard, |_| discard),
            // (its bytes are not enough for a finished one)
            None => self.record(id, guard)?.shown(0),
        }
    }

    /// Its picture at the level that `level` gives for its size, or the finest
    /// that is held: made from its record when that is as fine as what its bytes
    /// give, else from them, in memory or on the disk, else from a coarser
    /// record.
    fn shown(&self, id: &Uuid, guard: Option<&Invalidation>, level: impl Fn(&J2kInfo) -> u8) -> Option<Shown> {
        let kept = self.record(id, guard);
        let of_the_record = |kept: &Kept| kept.shown(level(&kept.head.info));
        // A progressive stream may only hold the coarser level already visible
        // in the world. Never ask these bytes for a finer decode.
        let visible = |info: &J2kInfo| level(info).max(self.decoded.unwrap_or(0));
        let fine = kept.as_ref().filter(|kept| kept.head.finest <= visible(&kept.head.info));
        if let Some(shown) = fine.and_then(of_the_record) {
            return Some(shown);
        }
        let coarse = kept.as_ref().filter(|_| fine.is_none());
        let file = match self.bytes.is_empty() {
            false => Some((self.bytes.clone(), self.whole)),
            true if guard.is_some() => None,
            true => self.stored(id).map(|(bytes, whole)| (Arc::new(bytes), whole)),
        };
        let of_the_file = file.and_then(|(bytes, whole)| {
            let info = aurora_assets::j2k_info(&bytes)?;
            let wanted = visible(&info);
            // (those in memory may have given the level that is visible, by the
            // usual rule. Or its record did, which cannot be read any more, and
            // they are too few)
            let gave = |shown| !self.bytes.is_empty() && shown > 0 && aurora_assets::bytes_for_discard(&info, shown) <= bytes.len();
            let whole = whole || self.decoded.is_some_and(gave);
            // (the first bytes of a file seen from afar would give a blurred
            // picture of that level, and it would stay)
            let coarsest = coarse.map_or(MAX_DISCARD_LEVEL, |kept| kept.head.finest);
            let level = (wanted..=coarsest.max(wanted)).find(|&level| early::enough(&info, &bytes, whole, level))?;
            Some((bytes, level, level == wanted))
        });
        let found = of_the_file.as_ref().is_some_and(|&(.., wanted)| wanted);
        if !found && guard.is_none() && self.decoded.is_some() {
            self.missing.asked.lock().push(*id);
        }
        of_the_file
            .and_then(|(bytes, level, _)| aurora_assets::j2k::decode_shown(&bytes, level).ok())
            .or_else(|| of_the_record(coarse?))
    }

    /// Its file on the disk, or its first bytes, and whether they are all of
    /// them. On a worker.
    fn stored(&self, id: &Uuid) -> Option<(Vec<u8>, bool)> {
        stored_file(self.pack.as_deref(), id, || self.jpeg.clone(), &[])
    }

    /// Its whole file as the disk has it, for an export: what is checked is
    /// what is written. None: it takes more than `most` bytes, or is not there.
    pub(crate) fn original(&self, id: &Uuid, most: usize) -> Option<Vec<u8>> {
        let in_pack = self.pack.as_ref().and_then(|pack| texture_pack::file(pack, id));
        if let Some((bytes, _)) = in_pack.filter(|(bytes, whole)| *whole && bytes.len() <= most) {
            return Some(bytes);
        }
        // Check and read the same open file, even if the cache replaces it.
        let mut reader = crate::cache::reader(&self.jpeg).ok()?;
        if reader.len() > most as u64 {
            return None;
        }
        let mut bytes = vec![0; reader.len() as usize];
        std::io::Read::read_exact(&mut reader, &mut bytes).ok()?;
        Some(bytes)
    }

    /// Who uploaded it and when, by its record ([`Kept::by`]), which names
    /// nobody when its file did not. None: it has no record. On a worker.
    pub(crate) fn recorded(&self, id: &Uuid) -> Option<Metadata> {
        self.record(id, None).map(|kept| kept.by())
    }

    /// Whether [`Self::recorded`] has an answer, from memory alone.
    pub(crate) fn has_record(&self, id: &Uuid) -> bool {
        let Some(pack) = &self.pack else { return false };
        matches!(texture_pack::ask(pack, id, &[]), Ok(Some(_)))
    }

    /// Who uploaded it and when, to be shown: what its file says, or its record
    /// after it. A right is not decided here: a texture that the disk has
    /// nothing of looks like one whose file names nobody. On a worker.
    pub(crate) fn uploaded(&self, id: &Uuid) -> Metadata {
        if !self.bytes.is_empty() {
            return metadata(&self.bytes);
        }
        let by_its_file = || self.stored(id).map(|(bytes, _)| metadata(&bytes));
        self.recorded(id).or_else(by_its_file).unwrap_or_default()
    }

    /// Standard bump presets use the last component of the source asset as
    /// height, here in the alpha of the picture. An ordinary one has 255
    /// there for one- and three-component textures.
    pub fn standard_bump_image(self, id: Uuid, mode: u8) -> Option<Arc<aurora_render::preview::Image>> {
        if self.local.is_some() || self.procedural {
            if legacy_bump_diagnostics() {
                log::info!("legacy bump source: mode={mode} local image");
            }
            return self.inspector_image(id);
        }
        let shown = self.resident(&id, None)?;
        if legacy_bump_diagnostics() {
            log::info!(
                "legacy bump source: mode={mode} components={} size={}x{}",
                shown.components,
                shown.width,
                shown.height
            );
        }
        let mut rgba = shown.rgba().to_vec();
        heights_to_alpha(shown.components, &mut rgba)?;
        Some(Arc::new(aurora_render::preview::Image {
            size: [shown.width, shown.height],
            rgba: rgba.into(),
        }))
    }
    pub fn revision(&self) -> PreviewRevision {
        (
            self.local.as_ref().map_or(self.bytes.len(), |image| Arc::as_ptr(image) as usize),
            self.decoded,
            self.size,
            self.procedural,
        )
    }
    /// What `image` depends on: the level it decodes, never finer than
    /// preview_discard, instead of the exact bytes and level held. The
    /// texture budget lowers and raises the levels held all the time on a
    /// busy region; small previews built again at each move (the shape
    /// editor's hints) cost a hitch every few hundred milliseconds.
    pub fn image_revision(&self) -> PreviewRevision {
        if self.local.is_some() {
            return self.revision();
        }
        let Some((width, height)) = self.size.filter(|_| self.decoded.is_some()) else {
            return self.revision();
        };
        let level = texture_level::preview_discard(width, height).max(self.decoded.unwrap_or(0));
        (self.reading(), Some(level), self.size, self.procedural)
    }
    pub fn image(self, id: Uuid) -> Option<Arc<aurora_render::preview::Image>> {
        self.image_at_size(id, 256)
    }

    pub(crate) fn image_at_size(self, id: Uuid, side: u32) -> Option<Arc<aurora_render::preview::Image>> {
        if let Some(image) = self.local {
            return Some(image);
        }
        let image = |width, height, rgba: Vec<u8>| {
            Arc::new(aurora_render::preview::Image {
                size: [width, height],
                rgba: rgba.into(),
            })
        };
        // Reserved world textures have GPU texels but no fetched asset or
        // cache file. A missing transparent map would expose a white shell
        // over the skin of a layered mesh head.
        if let Some(rgba) = reserved_preview(&id) {
            return Some(image(1, 1, rgba.to_vec()));
        }
        // (a gobo is shown in the picker without a texture of its own)
        if (self.procedural || gobos::find(&id).is_some())
            && let Some((pixels, w, h)) = made_picture(&id)
        {
            return Some(image(w, h, pixels));
        }
        let level = |info: &J2kInfo| texture_level::discard_for_side(info.width, info.height, side);
        Some(image_of(&self.shown(&id, None, level)?))
    }
}

fn image_of(shown: &Shown) -> Arc<aurora_render::preview::Image> {
    Arc::new(aurora_render::preview::Image {
        size: [shown.width, shown.height],
        rgba: shown.rgba().into(),
    })
}

impl TextureStreamer {
    /// At exit: the textures' downloaded bytes (`Entry::data`, up to
    /// thousands of files) are let go without freeing them on the main
    /// thread (`Scene::leak_at_exit`). The entries hold no GPU handle; the
    /// uploads and the staging pool, which do, drop as usual, on the main
    /// thread: the decode jobs that share the pool were waited for first
    /// (`Jobs::finish_with_mesh_saves`). The writes the 2 s housekeeping had
    /// not made yet are lost as before.
    pub(crate) fn leak_at_exit(&mut self) {
        std::mem::forget(std::mem::take(&mut self.entries));
        std::mem::forget(std::mem::take(&mut self.by_fetch_key));
    }

    pub fn new(cache_dir: PathBuf) -> Self {
        let pack = crate::cache::texture_pack().map(|pack| Arc::new(Pack::new(pack, crate::cache::other_grid(&cache_dir))));
        Self::with_pack(cache_dir, pack)
    }

    fn with_pack(cache_dir: PathBuf, pack: Option<Arc<Pack>>) -> Self {
        let _ = std::fs::create_dir_all(cache_dir.join("tex"));
        let mut cache_writes = CacheWrites {
            pack,
            ..Default::default()
        };
        cache_writes.start_recovery(&cache_dir);
        TextureStreamer {
            host_bakes: HashSet::new(),
            // (room for a busy region, ~14,000 textures at BackBone: a
            // table of that size growing moves every entry in one frame)
            entries: HashMap::with_capacity(28_000),
            bake_watch: None,
            asset_epoch: 0,
            todo: Vec::new(),
            unseen: VecDeque::new(),
            counts: Counts::default(),
            checks: 0,
            by_fetch_key: HashMap::new(),
            moved: Vec::new(),
            promote_visible: std::env::var("AURORA_TEXTURE_FETCH_RANK").as_deref() != Ok("cycle"),
            follow_growth: std::env::var("AURORA_TEXTURE_SIZES").as_deref() != Ok("cycle"),
            dropped: Vec::new(),
            own_bakes: String::new(),
            own_agent: Uuid::nil(),
            next_key: 1,
            uploads: PendingUploads::default(),
            staging: None,
            bc7: false,
            uses_pack: true,
            pick_masks: [
                aurora_prim::te::TRANSPARENT_TEXTURE,
                super::avatar::IMG_INVISIBLE,
                aurora_prim::te::WATER_EXCLUSION_TEXTURE,
            ]
            .into_iter()
            .map(|id| {
                let mask = PickMask {
                    width: 1,
                    height: 1,
                    bits: vec![0; 2],
                    open: 1.0,
                };
                (id, mask)
            })
            .collect(),
            alpha_by_slot: builtin_alpha(),
            foliage_by_slot: Vec::new(),
            foliage_by_id: HashMap::new(),
            foliage_excluded: std::collections::HashSet::new(),
            foliage_forced: std::collections::HashSet::new(),
            alpha_channel_by_slot: Vec::new(),
            cache_dir: Arc::new(cache_dir),
            local_slots: HashMap::new(),
            local_refused: Vec::new(),
            local_waiting: HashSet::new(),
            local_procedural: HashSet::new(),
            local_missing: HashSet::new(),
            gobos_made: HashMap::new(),
            local_pending: HashMap::new(),
            local_images: HashMap::new(),
            legacy_bumps: HashMap::new(),
            legacy_bump_entries: HashMap::new(),
            legacy_bump_jobs: 0,
            generation: 0,
            sculpt_parts: 0,
            max_decodes: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).max(2),
            decodes: 0,
            shop: None,
            unfiled: Vec::new(),
            awaited: VecDeque::new(),
            decodes_to_revisit: false,
            finished: None,
            coming: HashMap::new(),
            silent: None,
            hope: None,
            share: fit::share(),
            guards: false,
            mesh_room: None,
            pressure_told: None,
            pressure: Pressure::new(Instant::now()),
            background: texture_budget::Background::default(),
            in_front: true,
            minimized: false,
            film: Film::None,
            film_short: Default::default(),
            film_stops: false,
            stepped_back: false,
            peers: Default::default(),
            video_usage: 0,
            gpu: crate::gpu_load::GpuLoad::new(),
            card_total: None,
            card_luid: 0,
            card_asked: false,
            card_sharing: false,
            relief: Default::default(),
            target_ramp: Default::default(),
            passing: Default::default(),
            last_budget: Instant::now(),
            turns: None,
            passes_at_step: 0,
            reductions: VecDeque::new(),
            over_maximum: false,
            reductions_blocked: false,
            to_lower: u64::MAX,
            bytes_below: 0,
            full_resolution: false,
            max_resolution: crate::settings::MAX_TEXTURE_RESOLUTION,
            adaptive: Default::default(),
            foreground: Foreground::default(),
            pending_scenery: 0,
            reserve: 0,
            scene_priority: false,
            pending_in_view: 0,
            wants_passes: 0,
            wants_dropped: false,
            can_fetch: false,
            demo_source: None,
            ui_wanted: Default::default(),
            memory_waits: Default::default(),
            ui_permanent: Default::default(),
            ui_asked: HashMap::new(),
            outfit_portrait: None,
            ui_ready: HashMap::new(),
            ui_previews: Default::default(),
            stats: TextureStats::default(),
            last_maintenance: Instant::now(),
            evict_after: UNUSED_EVICT,
            places: Places::default(),
            unused: VecDeque::new(),
            dirty: Vec::new(),
            idle: Vec::new(),
            missing: Missing::default(),
            forgotten: Vec::new(),
            cache_writes,
            left_writes: HashMap::new(),
            waiting_reads: Vec::new(),
            evicted: Vec::new(),
            evicted_sizes: HashMap::new(),
            evicted_gone: HashMap::new(),
            slotless: 0,
            slotless_unreported: 0,
            slotless_ids: Vec::new(),
            grid_left: Vec::new(),
            reslotted: Vec::new(),
            last_reslot: Instant::now(),
            unavailable: Vec::new(),
            host_wants: Vec::new(),
            host_live: false,
            trash: Trash::default(),
            alpha_changes: Vec::new(),
            first_texels: Vec::new(),
            meter: Arc::default(),
            load: LoadTotals::default(),
            watch: LoadWatch::default(),
        }
    }

    /// The slots whose texture showed its first pixels since the last
    /// call (appended to `out`).
    pub fn take_first_texels(&mut self, out: &mut Vec<u32>) {
        out.append(&mut self.first_texels);
    }

    /// The slots whose alpha class or alpha channel changed since the last
    /// call (a slot may be listed more than once).
    pub fn take_alpha_changes(&mut self, out: &mut Vec<u32>) {
        out.append(&mut self.alpha_changes);
    }

    /// The same slots, left for the sync to take: what the hover search
    /// must not trust between two syncs (hover.rs).
    pub fn pending_alpha_changes(&self) -> &[u32] {
        &self.alpha_changes
    }

    /// The cache folder the textures' files are in (`tex/` below it).
    pub fn cache_dir(&self) -> &std::path::Path {
        &self.cache_dir
    }

    fn cache_path(cache_dir: &std::path::Path, id: &Uuid, complete: bool) -> PathBuf {
        crate::cache::path(cache_dir, "tex", id, if complete { "j2c" } else { "part" })
    }

    /// Full resolution of a texture once its header is known.
    pub fn full_size(&self, id: &Uuid) -> Option<(u32, u32)> {
        self.entries.get(id).and_then(full_size)
    }

    /// [`full_size`](Self::full_size), or the size the texture had when it
    /// was last evicted: what the complexity counts, steady while the
    /// texture memory comes and goes.
    pub fn known_size(&self, id: &Uuid) -> Option<(u32, u32)> {
        self.full_size(id).or_else(|| self.evicted_sizes.get(id).copied())
    }

    /// Share source bytes and cache locations, never GPU readback or disk IO
    /// on the frame thread. A cache-only load must also invalidate hints.
    pub fn preview_source(&self, id: &Uuid) -> PreviewSource {
        self.preview_source_unnamed(id).with_files(&self.cache_dir, id)
    }

    pub(crate) fn bake_retry_at(&self, id: &Uuid) -> Option<Instant> {
        self.entries.get(id)?.retry_at
    }

    /// Dropping the handle cancels the watch. A notification only means
    /// to check again: the usual bake source guards still apply.
    pub(crate) fn watch_bake_sources(&mut self, ids: HashSet<Uuid>) -> Arc<BakeWatch> {
        let watch = Arc::new(BakeWatch {
            ids,
            changed: AtomicBool::new(false),
        });
        self.bake_watch = Some(Arc::downgrade(&watch));
        watch
    }

    pub(crate) fn bake_source(&self, id: &Uuid) -> BakeSource {
        let mut source = self.preview_source(id);
        let mut guard = None;
        if source.cache_pending
            && source.local.is_none()
            && !source.procedural
            && !self.cache_writes.bypass_reads
            && self.cache_writes.recovery.is_none()
            && let Some(pending) = self.cache_writes.invalidating.get(id)
            && !pending.refreshing()
            && let Some(entry) = self.entries.get(id)
            && !entry.refresh
            && entry.kept.is_some()
            && entry.decoded.is_some()
        {
            source.decoded = entry.finished_level();
            source.pack = self.cache_writes.pack.clone();
            guard = Some(pending.clone());
        }
        let grows = self.entries.get(id).is_some_and(Entry::grows);
        BakeSource { source, guard, grows }
    }

    fn preview_entry(&self, id: &Uuid) -> (Option<&Entry>, bool, Option<J2kInfo>) {
        let entry = self.entries.get(id);
        let cache_pending = entry.is_some_and(|e| e.refresh)
            || self.cache_writes.recovery.is_some()
            || self.cache_writes.bypass_reads
            || self.cache_writes.invalidating.contains_key(id);
        // The GPU can still show the old level. Bakes and exports must wait
        // for a readable source, but can use new bytes before disk cleanup ends.
        let readable = entry.filter(|e| !e.refresh && (!cache_pending || !e.data.is_empty()));
        (readable, cache_pending, entry.and_then(|e| e.info))
    }

    /// Poll for an export source without allocating paths or copying a
    /// snapshot. A comment read before a refresh belongs to the old epoch.
    pub(crate) fn readable_epoch(&self, id: &Uuid) -> Option<u32> {
        self.preview_entry(id)
            .0
            .filter(|e| !e.data.is_empty() || (e.finished_level().is_some() && (e.failures < 2 || e.info.is_some())))
            .map(|e| e.epoch)
    }

    /// An export as JPEG 2000 files writes the file as the grid has it, when the
    /// disk cache may have no more than its record. To be asked for at every
    /// frame until [`Self::export_complete`]: its bytes may leave the memory
    /// again some seconds later.
    pub(crate) fn want_original(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id).filter(|e| !e.original) {
            e.original = true;
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
    }

    /// Only Object Export needs the original even when the GPU already
    /// has discard zero from its record. A partial download can supply a comment
    /// for the window, but never the file or a sculpt's geometry.
    pub(crate) fn export_complete(&self, id: &Uuid) -> bool {
        self.preview_entry(id).0.is_some_and(|e| e.complete && !e.data.is_empty())
    }

    /// [`Self::preview_source`] without its file, for a background job to
    /// name (`PreviewSource::with_files`): thousands of names take a while.
    pub fn preview_source_unnamed(&self, id: &Uuid) -> PreviewSource {
        let (readable, cache_pending, info) = self.preview_entry(id);
        PreviewSource {
            local: self.local_images.get(id).cloned(),
            bytes: readable.map(|e| e.data.clone()).unwrap_or_default(),
            whole: readable.is_some_and(|e| e.complete),
            jpeg: PathBuf::new(),
            pack: self.cache_writes.pack.clone().filter(|_| !cache_pending),
            cache_pending,
            decoded: readable.and_then(Entry::finished_level),
            size: info.map(|i| (i.width, i.height)),
            procedural: self.local_slots.contains_key(id),
            missing: Missing {
                returns: self.entries.get(id).map_or(0, |e| e.returns),
                ..self.missing.clone()
            },
        }
    }

    /// The texture has see-through pixels (None until it is decoded).
    pub fn has_alpha(&self, id: &Uuid) -> Option<bool> {
        if !self.is_loaded(id) {
            return None;
        }
        Some(self.entries.get(id)?.alpha != AlphaKind::Opaque)
    }

    /// The texture has an alpha channel, whatever its texels hold (None until
    /// it is decoded): the build floater's "Alpha mode" is offered then, and
    /// a face without a material defaults to Alpha blending, as
    /// LLPanelFace::LLSelectedTE::getImageFormat reads the image format. A
    /// channel of flat alpha 250-254 or 255 is still classed opaque for the
    /// render passes, `has_alpha`.
    ///
    /// The built-in transparent textures are never downloaded, so they report
    /// an alpha channel before any loaded check. The Legacy Viewer preloads
    /// `transparent.j2c` as RGBA and the alpha ramp as `GL_ALPHA8`
    /// (`LLViewerTextureList::doPreloadImages`, llviewertexturelist.cpp), so
    /// getImageFormat (llpanelface.cpp) reports an alpha channel, the combo
    /// is offered and a new material defaults to Alpha blending. The
    /// invisible bake is not preloaded there (IMG_INVISIBLE is a dataserver
    /// asset, whose alpha comes from the downloaded image); here it is
    /// drawn with the transparent slot and never fetched, so it reports the
    /// alpha of the texture it is drawn with.
    pub fn has_alpha_channel(&self, id: &Uuid) -> Option<bool> {
        if is_builtin_transparent(id) {
            return Some(true);
        }
        // Local previews bypass downloaded entries. Their resident GPU slot
        // carries the same format information, including after a file reload.
        if let Some(slot) = self.local_slots.get(id) {
            return self.alpha_channel_by_slot.get(*slot as usize).copied();
        }
        if !self.is_loaded(id) {
            return None;
        }
        let slot = self.entries.get(id)?.slot as usize;
        Some(self.alpha_channel_by_slot.get(slot).copied().unwrap_or(false))
    }

    /// `has_alpha_channel`, where the pictures this viewer paints itself and
    /// never downloads are always known (the transparent ones have it, blank
    /// and the default grey do not), and one the full texture table draws
    /// white is not known yet.
    pub fn picture_alpha(&self, id: &Uuid) -> Option<bool> {
        if reserved_slot(id).is_some() {
            return Some(is_builtin_transparent(id));
        }
        // (a local picture asked for before its file was there keeps that entry)
        if !self.local_slots.contains_key(id) && self.entries.get(id).is_some_and(|e| e.slot == NO_SLOT) {
            return None;
        }
        self.has_alpha_channel(id)
    }

    /// Alpha mode of a face with no stored material, from the format of its
    /// diffuse (LLPanelFace::createDefaultMaterial): one rule for the build
    /// panel and for a local normal or specular map's material.
    pub fn default_alpha_mode(&self, id: &Uuid) -> u8 {
        if self.has_alpha_channel(id).unwrap_or(false) {
            alpha_mode::BLEND
        } else {
            alpha_mode::NONE
        }
    }

    /// Diagnostic: loading state of a texture.
    pub fn describe(&self, id: &Uuid) -> String {
        match self.entries.get(id) {
            None if is_builtin_transparent(id) => "built-in transparent, never downloaded".into(),
            None if *id == aurora_prim::te::IMG_DEFAULT => "built-in grey, never downloaded".into(),
            None => "not requested".into(),
            Some(e) => format!(
                "{} bytes{}, decoded {:?}{}{}, want {}, alpha {:?}, failures {}{}{}{}{}{}",
                e.data.len(),
                match (e.complete, e.data.is_empty() && e.cache_state == 3) {
                    (true, _) => " (complete)",
                    (_, true) => " (its file is left on the disk)",
                    _ => "",
                },
                e.decoded,
                if e.made_from == FINISHED {
                    String::new()
                } else {
                    format!(" (provisional, from {} bytes)", e.made_from)
                },
                if e.waits { " (nothing shows it)" } else { "" },
                e.want,
                e.alpha,
                e.failures,
                if e.fetching { ", fetching" } else { "" },
                if e.decoding { ", decoding" } else { "" },
                e.retry_at
                    .and_then(|t| t.checked_duration_since(Instant::now()))
                    .map(|d| format!(", retry in {} s", d.as_secs()))
                    .unwrap_or_default(),
                match &e.source {
                    TexSource::Bake { .. } => ", bake service",
                    TexSource::Host { .. } => ", host bake",
                    TexSource::Asset => "",
                },
                e.last_error
                    .as_deref()
                    .map(|err| format!(", last error: {err}"))
                    .unwrap_or_default()
            ),
        }
    }

    /// Diagnostic: up to `max` textures in use that are still not decoded.
    pub fn stuck(&self, max: usize) -> Vec<(Uuid, String)> {
        self.entries
            .iter()
            .filter(|(_, e)| e.refs > 0 && e.decoded.is_none() && !e.waits && !e.only_held())
            .take(max)
            .map(|(id, _)| (*id, self.describe(id)))
            .collect()
    }

    /// Diagnostic: why a face drawn with `slot` for texture `id` would not
    /// show that texture (None when it should).
    pub fn face_problem(&self, id: &Uuid, slot: u32, table: &aurora_render::textures::TextureTable) -> Option<&'static str> {
        if reserved_slot(id).is_some() || self.local_slots.contains_key(id) {
            return None;
        }
        let Some(e) = self.entries.get(id) else {
            return Some("texture not requested");
        };
        if e.slot != slot {
            return Some("drawn with another slot than the streamer's (stale record)");
        }
        if e.slot == NO_SLOT {
            return Some("no slot: the texture table was full when it was first used (drawn white)");
        }
        let Some(discard) = e.decoded else {
            return Some("not loaded yet");
        };
        let expected = e.info.map(|i| ((i.width >> discard).max(1), (i.height >> discard).max(1)));
        match table.size_of(slot) {
            None => Some("slot free in the renderer"),
            Some((1, 1)) if expected.is_some_and(|s| s != (1, 1)) => Some("renderer still holds the 1×1 placeholder"),
            _ => None,
        }
    }

    /// After any change to an entry: its states in the counters, and its
    /// place on the list of `update` when it has work.
    fn settle(todo: &mut Vec<Uuid>, counts: &mut Counts, id: Uuid, e: &mut Entry) {
        if e.users.waiting.is_some() && (e.refs == 0 || !e.needs_decode(e.want)) {
            e.users.waiting = None;
        }
        let bits = e.count_bits();
        if bits != e.counted {
            counts.change(e.counted, bits);
            e.counted = bits;
        }
        if !e.queued && e.has_work() {
            e.queued = true;
            todo.push(id);
        }
        if let Some(view) = &e.view {
            view.follow(e);
        }
        trace::wanted(&id, e.want, e.px_now());
    }

    /// AURORA_TEXTURE_TODO=check: every texture with work must be listed,
    /// and the counters must be those of a walk of every texture.
    fn verify(&self) {
        let mut walked = Counts::default();
        let mut reported = 0;
        for (id, e) in &self.entries {
            walked.change(0, e.count_bits());
            if e.has_work() && !e.queued && reported < 8 {
                reported += 1;
                log::warn!(
                    "texture todo check: {id} has work and is not listed (cache state {}, decoded {:?}, want {}, refs {})",
                    e.cache_state,
                    e.decoded,
                    e.want,
                    e.refs
                );
            }
        }
        if walked != self.counts {
            log::warn!("texture todo check: counters {:?}, a walk gives {walked:?}", self.counts);
        }
    }

    /// Reference a texture; returns its bindless slot (placeholder until loaded).
    pub fn acquire(&mut self, renderer: &mut Renderer, id: Uuid, source: TexSource) -> u32 {
        self.acquire_in(renderer, id, source)
    }

    /// As `acquire`, by a face that reads it as this map.
    pub fn acquire_map(&mut self, renderer: &mut Renderer, id: Uuid, source: TexSource, read_as: ReadAs) -> u32 {
        self.acquire_as(renderer, id, source, read_as)
    }

    fn acquire_in(&mut self, table: &mut impl SlotTable, id: Uuid, source: TexSource) -> u32 {
        self.acquire_as(table, id, source, ReadAs::Color)
    }

    fn acquire_as(&mut self, table: &mut impl SlotTable, id: Uuid, source: TexSource, read_as: ReadAs) -> u32 {
        if let Some(slot) = reserved_slot(&id) {
            return slot;
        }
        let known = self.acquire_known(table, id, &source, read_as);
        let slot = known.unwrap_or_else(|| self.acquire_new(table, id, source, read_as));
        if slot == NO_SLOT && read_as != ReadAs::Color {
            // (white is a slope, a mirror or a lamp there)
            return read_as.stand_in();
        }
        slot
    }

    fn acquire_new(&mut self, table: &mut impl SlotTable, id: Uuid, source: TexSource, read_as: ReadAs) -> u32 {
        // Made here, never asked of the grid: the photo mode's gobos, and the
        // procedural textures of the offline demo.
        let gobo = gobos::find(&id).is_some();
        // (a worker made the gobo beforehand: `gobo_ready`)
        let ready = self.gobos_made.remove(&id).and_then(|made| Arc::into_inner(made)?.into_inner());
        if let Some(mut made) = ready.or_else(|| LocalMade::make(&id)) {
            // Video memory short (no page for it): it stays a texture made
            // here, in a slot of its own showing the placeholder, and is
            // made again into it after a wait (`take_refused_local`,
            // app/lost_textures.rs). As a streamed entry it waited for a
            // download that no one serves, blank for good.
            let mut slot = table.create(&made.mips());
            // (a full table makes a gobo wait as well)
            let short = slot.is_none() && (gobo || table.refused_for_memory());
            if short {
                slot = self.free_slot(table, read_as);
            }
            if let Some(slot) = slot {
                set_slot_alpha(
                    &mut self.alpha_by_slot,
                    &mut self.generation,
                    &mut self.alpha_changes,
                    slot,
                    made.alpha,
                );
                // (the demo's opaque pictures count as made without the channel)
                set_slot_alpha_channel(
                    &mut self.alpha_channel_by_slot,
                    &mut self.generation,
                    &mut self.alpha_changes,
                    slot,
                    made.alpha != AlphaKind::Opaque,
                );
                if short {
                    // (its pick mask waits with it: clicks hit the solid
                    // placeholder, not holes it does not show; one left from
                    // before a device loss goes too)
                    if let Some(old) = self.pick_masks.remove(&id) {
                        self.trash.push(old.bits);
                    }
                    self.local_refused.push(slot);
                    self.local_waiting.insert(slot);
                    self.local_pending.insert(slot, made);
                } else if let Some(mask) = made.pick_mask.take() {
                    self.pick_masks.insert(id, mask);
                }
                self.local_slots.insert(id, slot);
                self.local_procedural.insert(slot);
                return slot;
            }
            if gobo {
                // no slot to wait in either: its light asks again each frame
                self.gobos_made.insert(id, Arc::new(OnceLock::from(made)));
            }
        }
        if gobo {
            return NO_SLOT;
        }
        self.add(table, id, source, Some(read_as))
    }

    /// A texture met for the first time, with one user, that shows it read as
    /// `shown`, or does not show it.
    fn add(&mut self, table: &mut impl SlotTable, id: Uuid, source: TexSource, shown: Option<ReadAs>) -> u32 {
        // a shared texel until the first ones of its own arrive: no GPU work
        // for a texture met for the first time
        let read_as = shown.unwrap_or_default();
        let slot = self.new_slot(table, read_as);
        set_slot_alpha(
            &mut self.alpha_by_slot,
            &mut self.generation,
            &mut self.alpha_changes,
            slot,
            AlphaKind::Opaque,
        );
        let gone_until = self.evicted_gone.remove(&id);
        if shown.is_some() && source == TexSource::Asset && gone_until.is_none() && !self.ui_wanted.contains(&id) {
            self.adaptive.note_new_asset(Instant::now());
        }
        let e = self.entries.entry(id).or_insert_with(|| {
            let mut entry = Entry::new(slot, source, self.max_resolution);
            entry.read_as = read_as;
            entry.epoch = next_asset_epoch(&mut self.asset_epoch);
            entry.begins(self.bc7, self.share.as_ref());
            entry
        });
        // (an asset server's 404 says nothing of what a simulator has)
        if let Some(at) = gone_until.filter(|_| !matches!(e.source, TexSource::Host { .. })) {
            restore_gone(&mut self.unavailable, id, e, at, Instant::now());
        }
        e.urgent = own_bake(&self.own_bakes, self.own_agent, &e.source);
        if matches!(e.source, TexSource::Host { .. }) && !e.complete {
            self.host_bakes.insert(id);
        }
        Self::settle(&mut self.todo, &mut self.counts, id, e);
        if slot == NO_SLOT {
            self.slotless_ids.push(id);
        }
        slot
    }

    /// Our avatar: its bakes go in the fetcher's urgent lane, as Firestorm
    /// boosts them (`BOOST_AVATAR_BAKED_SELF`).
    pub fn set_agent(&mut self, agent: &Uuid) {
        if *agent != self.own_agent {
            self.own_agent = *agent;
            self.own_bakes = if agent.is_nil() {
                String::new()
            } else {
                format!("/texture/{agent}/")
            };
        }
    }

    /// Rank of a texture's download: its lane, then its size on screen.
    fn rank(e: &Entry, now: Instant) -> (Lane, f32) {
        if e.urgent {
            (Lane::Urgent, fetch_priority::urgent::OWN)
        } else {
            (
                Lane::Bulk,
                fetch_priority::texture(e.priority_pixels(e.rank_px(), now), e.decoded.is_some()),
            )
        }
    }

    pub(super) fn scene_priority(&self) -> bool {
        self.scene_priority
    }

    /// Reorder work already waiting, without restarting a request or
    /// changing the size or contents of an upload.
    pub fn set_scene_priority(&mut self, enabled: bool) {
        if self.scene_priority == enabled {
            return;
        }
        self.scene_priority = enabled;
        let now = Instant::now();
        for e in self.entries.values_mut() {
            e.update_priority(enabled, now);
            if e.fetching && !e.urgent && e.fetch_key != 0 && !e.cancelled && e.refs > 0 {
                Self::rerank_fetch(e, now, &mut self.moved);
            }
        }
        self.uploads.rerank(&self.entries, now);
    }

    fn rerank_fetch(e: &mut Entry, now: Instant, moved: &mut Vec<(u64, f32)>) {
        let (_, rank) = Self::rank(e, now);
        if fetch_priority::changed(e.sent, rank) {
            e.sent = rank;
            moved.push((e.fetch_key, rank));
        }
    }

    /// "Refresh textures" (destroy_texture, llviewermenu.cpp): the texture
    /// is downloaded again, and its files in the disk cache go. What it
    /// holds is forgotten by `update`, at once or, while a disk read, a
    /// decode or a download of it is under way, once that is over (its
    /// result would bring the old data back). Built-in textures (blank,
    /// transparent, the flat grey of IMG_DEFAULT, those of the demo) are
    /// left alone, as the Legacy Viewer leaves IMG_DEFAULT and its default
    /// textures. Returns whether it was asked.
    pub fn refresh(&mut self, id: &Uuid) -> bool {
        if self.legacy_bump_entries.contains_key(id) {
            return false; // The face also refreshes its real height source.
        }
        if reserved_slot(id).is_some() || self.local_slots.contains_key(id) {
            return false;
        }
        self.ui_previews.invalidate(id);
        self.ui_ready.remove(id);
        match self.entries.get_mut(id) {
            Some(e) => {
                if e.other_grid {
                    // (forgotten already, but as the change of grid does it: the files
                    // of this store go too)
                    self.forgotten.push((*id, self.cache_writes.forget(*id)));
                }
                e.refresh = true;
                self.uploads.recount(id, Some(e));
                Self::settle(&mut self.todo, &mut self.counts, *id, e);
            }
            // not held: only its files, as removeFromCache
            None => {
                self.evicted_gone.remove(id);
                self.forgotten.push((*id, self.cache_writes.forget(*id)));
            }
        }
        true
    }

    /// Another grid's store (`Scene::change_store`): what is held came from
    /// the grid left, and the same id can be another texture there. Each
    /// texture is forgotten as `refresh` does, but its files stay in the
    /// store of its grid, and it is read again from the new one, once
    /// something uses it. Its slot does not keep its texels meanwhile, as a
    /// refresh does: the new grid may never give any (`clear_grid_left`).
    /// The derived normal maps are made again from their source.
    pub fn change_grid(&mut self, cache_dir: PathBuf, jobs: &Jobs) {
        let _ = std::fs::create_dir_all(cache_dir.join("tex"));
        // the files still to remove are those of the grid left
        let mut forgotten = std::mem::take(&mut self.forgotten);
        for (id, _) in self.entries.iter().filter(|(_, e)| e.refresh && !e.other_grid) {
            // (a refresh asked for there, still waiting for its turn)
            forgotten.push((*id, self.cache_writes.forget(*id)));
        }
        self.cache_writes.queue(jobs, &self.cache_dir, forgotten);
        // (the writes under way keep their own folder, and their queue)
        let left = std::mem::take(&mut self.cache_writes);
        // (one pack has the textures of every grid, each under its own keys)
        let pack = left
            .pack
            .as_ref()
            .map(|pack| Arc::new(pack.on(crate::cache::other_grid(&cache_dir))));
        self.left_writes.insert(self.cache_dir.to_path_buf(), left);
        self.cache_writes = self.left_writes.remove(&cache_dir).unwrap_or_else(|| {
            let mut writes = CacheWrites {
                pack,
                ..Default::default()
            };
            writes.start_recovery(&cache_dir);
            writes
        });
        self.cache_dir = Arc::new(cache_dir);
        self.dirty.clear();
        self.evicted_sizes.clear();
        // (missing there, not here)
        self.evicted_gone.clear();
        // (its reads go on, but none of this grid's may join them: `advance`)
        self.waiting_reads.clear();
        // (judged from the other grid's pixels)
        self.foliage_by_id.clear();
        // (missing there, not here)
        self.unavailable.clear();
        self.reset_legacy_bumps();
        // (asked of the simulators of the grid left)
        self.host_bakes.clear();
        for (id, e) in self.entries.iter_mut() {
            self.grid_left.push(*id);
            e.decoded = None;
            e.gpu_size = (0, 0);
            e.alpha = AlphaKind::Opaque;
            if self.legacy_bump_entries.contains_key(id) {
                // (one on its way was made from the grid left)
                e.epoch = e.epoch.wrapping_add(1);
                e.gone = false;
                Self::settle(&mut self.todo, &mut self.counts, *id, e);
                continue;
            }
            if e.fetching && e.fetch_key != 0 && !e.cancelled {
                self.dropped.push(e.fetch_key);
                e.cancelled = true;
            }
            e.refresh = true;
            e.other_grid = true;
            e.dirty_cache = false;
            // (a refresh keeps it until the new one replaces it)
            (e.sculpt, e.sculpt_part, e.sculpt_made) = (None, None, false);
            self.uploads.recount(id, Some(e));
            // (a bake names the appearance service or the simulator of the
            // grid left: `acquire` gives this grid's)
            if matches!(e.source, TexSource::Bake { .. } | TexSource::Host { .. }) {
                e.urgent &= !own_bake(&self.own_bakes, self.own_agent, &e.source);
                e.source = TexSource::Asset;
            }
            self.ui_previews.invalidate(id);
            self.ui_ready.remove(id);
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
    }

    /// The slots of the textures held at a change of grid show their
    /// placeholder until the new grid's texels come, however late, or for
    /// good if it has none: never the pixels of the grid left. Before
    /// anything of the frame is uploaded or drawn.
    pub fn clear_grid_left(&mut self, renderer: &mut Renderer) {
        self.clear_grid_left_in(renderer);
    }

    fn clear_grid_left_in(&mut self, table: &mut impl SlotTable) {
        for id in std::mem::take(&mut self.grid_left) {
            if let Some(mask) = self.pick_masks.remove(&id) {
                self.trash.push(mask.bits);
            }
            // (evicted since, it gave its slot back)
            let Some(slot) = self.entries.get(&id).map(|e| e.slot).filter(|s| *s != NO_SLOT) else {
                continue;
            };
            table.show_loading(slot);
            set_slot_alpha(
                &mut self.alpha_by_slot,
                &mut self.generation,
                &mut self.alpha_changes,
                slot,
                AlphaKind::Opaque,
            );
        }
    }

    /// The GPU device is lost (app/gpu_recovery.rs): the slots of the old
    /// renderer are gone. Every texture keeps its bytes, its cache state and
    /// its users, gets a slot of `new` and is uploaded again as it was: from
    /// its record, from the JPEG 2000 data in memory, or read again from the
    /// disk cache. Nothing is downloaded again and the disk cache stays
    /// (unlike `refresh`).
    pub fn gpu_reset(&mut self, new: &mut Renderer) {
        self.gpu_reset_into(new);
    }

    fn gpu_reset_into(&mut self, new: &mut impl SlotTable) {
        // their staged data is in the old device's pool
        self.uploads = Default::default();
        self.share = self.share.take().map(|_| Share::default());
        self.turns = None;
        self.guards = false;
        self.mesh_room = None;
        self.foreground = Foreground::default();
        self.reserve = 0;
        self.pending_scenery = 0;
        self.alpha_by_slot = builtin_alpha();
        self.alpha_channel_by_slot.clear();
        self.alpha_changes.clear();
        self.first_texels.clear();
        self.reductions.clear();
        self.reductions_blocked = false;
        self.local_slots.clear();
        self.local_refused.clear();
        self.local_waiting.clear();
        self.local_procedural.clear();
        self.local_missing.clear();
        self.local_pending.clear();
        self.reset_legacy_bumps();
        // The slots that they have are the old renderer's. A full table evicts
        // unused textures on the way, and none of them may give back as its own
        // one that another texture was just given.
        for e in self.entries.values_mut() {
            e.slot = NO_SLOT;
        }
        self.slotless = self.entries.len();
        self.slotless_unreported = 0;
        self.slotless_ids.clear();
        // (their new slots show the placeholder)
        self.grid_left.clear();
        // (the scene builds everything again on the new renderer)
        self.reslotted.clear();
        // Old jobs still hold the previous device's staging pool. Never
        // exchange requests across the device boundary. (The workers at the
        // decodes let go of it before the next one: `Hands::outdated`.)
        self.waiting_reads.clear();
        self.set_staging(None);
        self.generation = self.generation.wrapping_add(1);
        let ids: Vec<Uuid> = self.entries.keys().copied().collect();
        for id in ids {
            // (evicted on the way)
            let Some(read_as) = self.entries.get(&id).map(|e| e.read_as) else {
                continue;
            };
            let slot = self.free_slot(new, read_as);
            let Some(e) = self.entries.get_mut(&id) else {
                if let Some(slot) = slot {
                    new.free(slot);
                }
                continue;
            };
            match slot {
                Some(_) => self.slotless -= 1,
                None => self.slotless_unreported += 1,
            }
            let slot = slot.unwrap_or(NO_SLOT);
            set_slot_alpha(
                &mut self.alpha_by_slot,
                &mut self.generation,
                &mut self.alpha_changes,
                slot,
                AlphaKind::Opaque,
            );
            if slot == NO_SLOT {
                self.slotless_ids.push(id);
            }
            e.slot = slot;
            e.decoded = None;
            e.gpu_size = (0, 0);
            e.alpha = AlphaKind::Opaque;
            if self.legacy_bump_entries.contains_key(&id) {
                e.cache_state = 2;
            } else if !e.busy() {
                // (2 with the data in memory: made again from it, or from its
                // record)
                e.cache_state = if e.cache_state == 3 || e.data.is_empty() { 0 } else { 2 };
            }
            if e.unavailable() {
                self.unavailable.push(id);
            }
            Self::settle(&mut self.todo, &mut self.counts, id, e);
        }
    }

    /// The renderer could not stage the texels of these slots
    /// (`Renderer::take_lost_textures`, video memory full): they still show
    /// their older texels, or what stood in for them. The textures holding
    /// them keep their slot and are uploaded again as after a GPU recovery
    /// (`gpu_reset_into`): decoded again from the data in memory, or read
    /// again from the cache. The demo's procedural textures are made again.
    /// Returns the slots no texture of the streamer holds, for the other
    /// producers.
    /// The demo's procedural textures sent again that video memory refused
    /// a layer for go to `refused`, to be sent again later; `made` counts
    /// those made.
    pub fn send_again(&mut self, slots: &[u32], renderer: &mut Renderer, refused: &mut Vec<u32>, made: &mut usize) -> Vec<u32> {
        let mut left = self.send_again_entries(slots);
        let lost: HashSet<u32> = slots.iter().copied().collect();
        // AURORA_DEMO_TEXTURES: the stress textures have no data to load
        // again from; their texels come again, as a download would bring
        // them (as `refeed_demo_stress`)
        if crate::demo::texture_stress_count().is_some() {
            let stress: Vec<u32> = self
                .entries
                .iter()
                .filter(|(_, e)| e.slot != NO_SLOT && lost.contains(&e.slot))
                .filter_map(|(id, _)| crate::demo::stress_index(id))
                .collect();
            for i in stress {
                self.feed_demo_stress(i);
            }
        }
        // AURORA_DEMO_ANIMESH: its texture is made, not loaded
        if self
            .entries
            .get(&crate::demo::ANIMESH_TEXTURE)
            .is_some_and(|e| e.slot != NO_SLOT && lost.contains(&e.slot))
        {
            self.feed_demo_animesh();
        }
        *made += self.send_again_local(&mut left, renderer, refused);
        left
    }

    /// The demo's procedural textures part of `send_again`: those holding
    /// one of `left` are made again into their slot and leave it. Video
    /// memory refusing their layer puts them in `refused`; refused for good
    /// (size, a full page table), one still showing the placeholder shows
    /// the missing grey and is not coming (`local_missing`), as a streamed
    /// texture no download brings: nothing waits for it. Returns how many
    /// were made.
    fn send_again_local(&mut self, left: &mut Vec<u32>, table: &mut impl SlotTable, refused: &mut Vec<u32>) -> usize {
        let mut made_now = 0;
        left.retain(|&slot| {
            // (a local file or a media texture is its owner's to send again)
            if !self.local_procedural.contains(&slot) {
                return true;
            }
            let Some((&id, _)) = self.local_slots.iter().find(|(_, s)| **s == slot) else {
                return true;
            };
            // (made once while it waits; made again after a lost write)
            let Some(made) = self.local_pending.remove(&slot).or_else(|| LocalMade::make(&id)) else {
                return true;
            };
            if table.replace(slot, &made.mips()) {
                made_now += 1;
                set_slot_alpha(
                    &mut self.alpha_by_slot,
                    &mut self.generation,
                    &mut self.alpha_changes,
                    slot,
                    made.alpha,
                );
                if let Some(mask) = made.pick_mask
                    && let Some(old) = self.pick_masks.insert(id, mask)
                {
                    self.trash.push(old.bits);
                }
                // (drawn from now on: the rez effect fades it in, as a
                // streamed texture's first texels, after the missing grey too)
                let was_missing = self.local_missing.remove(&slot);
                if self.local_waiting.remove(&slot) || was_missing {
                    self.first_texels.push(slot);
                }
            } else if table.refused_for_memory() {
                self.local_pending.insert(slot, made);
                refused.push(slot);
            } else if self.local_waiting.remove(&slot) {
                if table.show_missing(slot) {
                    // (the grey is opaque, and clicks find it all)
                    log::warn!("texture {id}: made here, refused for good when made again, shows the missing grey");
                    self.local_missing.insert(slot);
                    set_slot_alpha(
                        &mut self.alpha_by_slot,
                        &mut self.generation,
                        &mut self.alpha_changes,
                        slot,
                        AlphaKind::Opaque,
                    );
                    if let Some(mask) = self.pick_masks.remove(&id) {
                        self.trash.push(mask.bits);
                    }
                } else {
                    // (texels of its own still there: a lost-write list
                    // named its slot after it was made; drawn, so its pick
                    // mask is back)
                    log::warn!("texture {id}: made here, refused for good when made again, keeps the texels it has");
                    if let Some(mask) = made.pick_mask
                        && let Some(old) = self.pick_masks.insert(id, mask)
                    {
                        self.trash.push(old.bits);
                    }
                }
            }
            false
        });
        made_now
    }

    /// The demo's procedural textures whose first page video memory refused
    /// (`acquire`): their slots show the placeholder until `send_again`
    /// makes them, after a wait of their own (app/lost_textures.rs).
    pub fn take_refused_local(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.local_refused)
    }

    /// The renderer's lost writes (`take_lost_textures`): a procedural demo
    /// texture among them shows the placeholder again until `send_again`
    /// makes it again, so it waits, as after a refused page. (The list may
    /// name a slot given to this texture since the lost write, made at
    /// once: it then waits for the next turn, 2 to 30 s, for nothing.)
    /// Its pick mask goes until it is made again: clicks hit the placeholder.
    pub fn note_lost_local(&mut self, slots: &[u32]) {
        if slots.is_empty() {
            return;
        }
        // (a local file or a media texture is its owner's to send again; one
        // refused for good stays missing)
        let lost: Vec<Uuid> = self
            .local_slots
            .iter()
            .filter(|(_, s)| slots.contains(s) && self.local_procedural.contains(s) && !self.local_missing.contains(s))
            .map(|(id, _)| *id)
            .collect();
        for id in lost {
            if let Some(&slot) = self.local_slots.get(&id) {
                self.local_waiting.insert(slot);
            }
            if let Some(mask) = self.pick_masks.remove(&id) {
                self.trash.push(mask.bits);
            }
        }
    }

    /// How many of `slots` hold a procedural demo texture refused for good
    /// when made again (`send_again`), for the log.
    pub fn count_missing_local(&self, slots: &[u32]) -> usize {
        slots.iter().filter(|s| self.local_missing.contains(s)).count()
    }

    /// A procedural demo texture still showing the placeholder.
    fn is_waiting_local(&self, id: &Uuid) -> bool {
        self.local_slots.get(id).is_some_and(|slot| self.local_waiting.contains(slot))
    }

    /// The entries part of `send_again`: those holding one of `slots` are
    /// loaded again into it. Returns the slots none holds.
    fn send_again_entries(&mut self, slots: &[u32]) -> Vec<u32> {
        let mut left: HashSet<u32> = slots.iter().copied().filter(|&s| s != aurora_render::writes::NO_SLOT).collect();
        if left.is_empty() {
            return Vec::new();
        }
        for (&id, e) in self.entries.iter_mut() {
            // a texture without a slot draws the white one, which is the
            // renderer's to send again
            if e.slot == NO_SLOT {
                continue;
            }
            if !left.remove(&e.slot) {
                continue;
            }
            // its staged upload, if any, is the newer one: it lands as usual
            e.decoded = None;
            self.uploads.recount(&id, Some(e));
            if self.legacy_bump_entries.contains_key(&id) {
                e.cache_state = 2;
            } else if !e.busy() {
                e.cache_state = if e.cache_state == 3 || e.data.is_empty() { 0 } else { 2 };
            }
            Self::settle(&mut self.todo, &mut self.counts, id, e);
            if left.is_empty() {
                break;
            }
        }
        left.into_iter().collect()
    }

    /// The slot of a texture met for the first time. With the table full,
    /// the textures nothing uses any more give theirs back at once, oldest
    /// release first, instead of after `evict_after`: on arrival in a region
    /// they are those of the region just left, and a texture in use is
    /// never the one that goes without. [`NO_SLOT`], counted for the log,
    /// when every slot holds a texture in use (`give_slots` gives it one
    /// later).
    fn new_slot(&mut self, table: &mut impl SlotTable, read_as: ReadAs) -> u32 {
        self.free_slot(table, read_as).unwrap_or_else(|| self.note_slotless())
    }

    fn note_slotless(&mut self) -> u32 {
        // The face keeps its fallback and upload waits for a slot.
        self.slotless += 1;
        self.slotless_unreported += 1;
        NO_SLOT
    }

    /// A slot showing what stands in for its texture, after the unused ones
    /// gave theirs back if the table is full (`new_slot`).
    fn free_slot(&mut self, table: &mut impl SlotTable, read_as: ReadAs) -> Option<u32> {
        if let Some(slot) = table.stand_in(read_as) {
            return Some(slot);
        }
        let entries = &self.entries;
        let unused = eviction_round(&mut self.unused, Instant::now(), Duration::ZERO, |id, since| {
            evictable(entries, id, since)
        });
        self.evict(table, unused);
        table.stand_in(read_as)
    }

    /// The textures in use that went without a slot get one, as soon as the
    /// table has room or holds unused textures (a region left, objects
    /// gone): they are loaded again into it, from what they hold (as after a
    /// device loss), and listed for the scene (`take_reslotted`). The
    /// Legacy Viewer has no such table: a texture always has its own GL
    /// name (LLImageGL::createGLTexture). Unused ones wait: met again, they
    /// are given one first; else they are evicted. At most every
    /// [`RESLOT_EVERY`]: each round makes the scene look for their users.
    fn give_slots(&mut self, table: &mut impl SlotTable, now: Instant) {
        if self.slotless_ids.is_empty() || now.duration_since(self.last_reslot) < RESLOT_EVERY {
            return;
        }
        self.last_reslot = now;
        let mut waiting = std::mem::take(&mut self.slotless_ids);
        let (mut i, mut given) = (0, 0);
        while i < waiting.len() {
            let id = waiting[i];
            let read_as = match self.entries.get(&id) {
                // (evicted, or given a slot through a device loss)
                None => {
                    waiting.swap_remove(i);
                    continue;
                }
                Some(e) if e.slot != NO_SLOT => {
                    waiting.swap_remove(i);
                    continue;
                }
                Some(e) if e.refs == 0 => {
                    i += 1;
                    continue;
                }
                Some(e) => e.read_as,
            };
            let derived = self.legacy_bump_entries.contains_key(&id);
            let Some(slot) = self.free_slot(table, read_as) else {
                break;
            };
            let Some(e) = self.entries.get_mut(&id) else {
                table.free(slot);
                waiting.swap_remove(i);
                continue;
            };
            waiting.swap_remove(i);
            self.slotless = self.slotless.saturating_sub(1);
            set_slot_alpha(
                &mut self.alpha_by_slot,
                &mut self.generation,
                &mut self.alpha_changes,
                slot,
                AlphaKind::Opaque,
            );
            e.slot = slot;
            e.decoded = None;
            e.gpu_size = (0, 0);
            self.uploads.recount(&id, Some(e));
            e.alpha = AlphaKind::Opaque;
            if derived {
                // Local derived identities are never fetched as assets.
                e.cache_state = 2;
            } else if !e.busy() {
                // as `gpu_reset_into`: read again, or decoded from memory
                e.cache_state = if e.cache_state == 3 || e.data.is_empty() { 0 } else { 2 };
            }
            if e.unavailable() {
                self.unavailable.push(id);
            }
            Self::settle(&mut self.todo, &mut self.counts, id, e);
            self.reslotted.push(id);
            given += 1;
        }
        if given > 0 {
            log::info!(
                "texture table: {given} textures in use have a slot again, {} still without",
                waiting.len()
            );
        }
        self.slotless_ids = waiting;
    }

    /// The textures that got a slot since the last call (`give_slots`):
    /// the faces drawing them still hold the white texture.
    pub fn take_reslotted(&mut self, out: &mut Vec<Uuid>) {
        out.append(&mut self.reslotted);
    }

    /// Forget evicted textures: their slots go back to the table, and what
    /// they held (J2C data, sculpt map) waits in `evicted` to be freed off
    /// this thread.
    fn evict(&mut self, table: &mut impl SlotTable, ids: Vec<Uuid>) {
        self.evicted.reserve(ids.len());
        for id in ids {
            let Some(e) = self.entries.remove(&id) else {
                continue;
            };
            self.uploads.recount(&id, None);
            if let Some(size) = full_size(&e) {
                self.evicted_sizes.insert(id, size);
            }
            // (not a damaged file whose start decodes: that start is shown
            // again when it is used again)
            if e.gone
                && (e.decoded.is_none() || e.rejected <= 1)
                && let Some(at) = e.retry_at
            {
                remember_gone(&mut self.evicted_gone, id, at, Instant::now());
            }
            self.forget_legacy_bump(id);
            self.counts.change(e.counted, 0);
            if let Some(mask) = self.pick_masks.remove(&id) {
                self.trash.push(mask.bits);
            }
            if e.slot == NO_SLOT {
                self.slotless = self.slotless.saturating_sub(1);
            } else {
                table.free(e.slot);
                set_slot_alpha(
                    &mut self.alpha_by_slot,
                    &mut self.generation,
                    &mut self.alpha_changes,
                    e.slot,
                    AlphaKind::Opaque,
                );
            }
            let map = e.sculpt.or(e.sculpt_part.map(|(_, part)| part));
            self.evicted.push((e.data, map, e.last_error));
        }
    }

    /// The textures that became unavailable show the missing grey, as the
    /// Legacy Viewer binds its default image for a missing asset
    /// (LLViewerTexture::bindDefaultImage): with the rez effect on, a face
    /// still showing the loading grey is the grid, which would stay for as
    /// long as the texture is in use. One still unavailable only (it may
    /// have loaded since), in its own slot (an evicted one gave it back). A
    /// relief stays flat: that grey, read as a normal map, turns the light
    /// inside out.
    fn show_unavailable(&mut self, table: &mut impl SlotTable) {
        for id in std::mem::take(&mut self.unavailable) {
            if let Some(e) = self.entries.get(&id).filter(|e| e.unavailable() && e.slot != NO_SLOT)
                && e.read_as != ReadAs::Relief
            {
                table.show_missing(e.slot);
            }
        }
    }

    /// One line of the log for the textures left without a slot since the
    /// last one (not one each: they come by the thousand).
    fn report_slotless(&mut self, capacity: u32) {
        let new = std::mem::take(&mut self.slotless_unreported);
        if new > 0 {
            log::warn!(
                "texture table full ({capacity} slots, all holding a texture in use): {new} more textures have none, {} in all; they are drawn white until a slot is free",
                self.slotless
            );
        }
    }

    fn acquire_known(&mut self, table: &mut impl SlotTable, id: Uuid, source: &TexSource, read_as: ReadAs) -> Option<u32> {
        // A saved material can request its maps before local-file restoration
        // finishes. Once restored, the local slot wins over that placeholder.
        if let Some(slot) = self.local_slots.get(&id) {
            return Some(*slot);
        }
        let e = self.entries.get_mut(&id)?;
        let unheld = e.refs == 0;
        let shown = e.refs > 0 && !e.only_held();
        let read_as = if shown && e.read_as != read_as { ReadAs::Color } else { read_as };
        if e.read_as != read_as {
            e.read_as = read_as;
            if e.slot != NO_SLOT {
                table.show_stand_in(e.slot, read_as);
            }
            if e.unavailable() {
                self.unavailable.push(id);
            }
        }
        e.refs += 1;
        e.unused_since = None;
        if e.source == TexSource::Asset && *source != TexSource::Asset {
            e.source = source.clone();
            e.urgent = own_bake(&self.own_bakes, self.own_agent, &e.source);
            if matches!(source, TexSource::Host { .. }) && !e.complete {
                // What the asset server said of it no longer counts, and its
                // download there is dropped: its answer would mark the bake
                // gone or retry it over HTTP.
                if e.fetching && e.fetch_key != 0 {
                    self.by_fetch_key.remove(&e.fetch_key);
                    self.dropped.push(e.fetch_key);
                }
                e.fetching = false;
                e.fetch_key = 0;
                e.cancelled = false;
                e.clear_failures();
                e.host_retry = true;
            }
        } else if let (
            TexSource::Host { region, avatar },
            TexSource::Host {
                region: now,
                avatar: wearer,
            },
        ) = (&mut e.source, source)
        {
            *avatar = *wearer;
            // (one we wear too stays urgent while something holds it)
            e.urgent = own_bake(&self.own_bakes, self.own_agent, source) || (e.urgent && !unheld);
            if !e.complete {
                if *region != *now {
                    // The avatar's simulator changed (a teleport or a
                    // crossing): an unfinished bake is asked of the new one,
                    // and one the old region did not have may be there.
                    *region = *now;
                    e.host_generation = next_host_generation();
                    e.clear_failures();
                } else if unheld || e.gone {
                    // Acquired again (a rebuild, an appearance applied),
                    // held or not: a missing bake is asked again, as
                    // LLVOAvatar::getBakedTextureImage clears the missing
                    // flag on each setTETexture whoever holds the texture
                    // (llvoavatar.cpp). Rebuilds come from events, so this
                    // is no per-frame storm.
                    e.clear_failures();
                    e.host_retry = true;
                }
            }
        }
        if matches!(e.source, TexSource::Host { .. }) && !e.complete {
            self.host_bakes.insert(id);
        }
        Self::settle(&mut self.todo, &mut self.counts, id, e);
        Some(e.slot)
    }

    /// Each unfinished host bake is asked of the simulator its avatar is on
    /// now (`region_of`, from the avatar's object), not of the one it was on
    /// when its faces were last built: a crossing or a teleport rebuilds
    /// them only when the new region sends the appearance again, and a
    /// rebake held back behind the shown one is never rebuilt. One the old
    /// region did not have is asked again there. Only the few host bakes in
    /// flight are visited: one whose file was left to the disk (`let_go`) is
    /// listed again when it is asked for.
    pub fn retarget_host_bakes(&mut self, region_of: impl Fn(&Uuid) -> Option<u64>) {
        let (entries, todo, counts) = (&mut self.entries, &mut self.todo, &mut self.counts);
        self.host_bakes.retain(|id| {
            let Some(e) = entries.get_mut(id) else {
                return false;
            };
            // (one that leaves the list is no longer asked for: `host_want`)
            let asked = std::mem::take(&mut e.host_asked);
            if e.complete {
                return false;
            }
            let TexSource::Host { region, avatar } = &mut e.source else {
                return false;
            };
            if let Some(now) = region_of(avatar)
                && now != *region
            {
                *region = now;
                e.host_generation = next_host_generation();
                e.clear_failures();
                Self::settle(todo, counts, *id, e);
            }
            let unfinished = e.decoded.is_none() || e.needs_decode(e.want) || e.wants_original();
            e.host_asked = asked && unfinished;
            // (one its simulator does not have stays, a coarser part of it
            // being enough for now: only the next region clears that)
            unfinished || e.gone
        });
    }

    fn set_local_slot(&mut self, id: Uuid, slot: u32) {
        let previous = self.local_slots.insert(id, slot).or_else(|| self.entries.get(&id).map(|e| e.slot));
        if previous.is_some_and(|previous| previous != slot) {
            // Reuse the scene's texture-user rebuild path for placeholders
            // acquired before local-file restoration, even without a GPU slot.
            self.reslotted.push(id);
        }
    }

    /// Aurora Weather: the textures never taken as foliage (the Weather
    /// settings' exclusion list). One newly listed loses its mark at once,
    /// its faces with it, not only when it is next uploaded.
    pub fn set_foliage_excluded(&mut self, list: &[Uuid]) {
        if self.foliage_excluded.len() == list.len() && list.iter().all(|id| self.foliage_excluded.contains(id)) {
            return;
        }
        let new: Vec<Uuid> = list.iter().filter(|id| !self.foliage_excluded.contains(id)).copied().collect();
        self.foliage_excluded = list.iter().copied().collect();
        for id in new {
            let Some(slot) = self.slot_of(&id) else { continue };
            if self.foliage_by_slot.get(slot as usize).copied().unwrap_or(false) && !self.foliage_forced.contains(&id) {
                self.foliage_by_slot[slot as usize] = false;
                self.generation += 1;
                self.alpha_changes.push(slot);
            }
        }
    }

    /// Aurora Weather: `id` (in `slot`) is foliage whatever the classifier
    /// says (a Linden tree's texture); its faces are marked at once.
    pub fn force_foliage(&mut self, id: Uuid, slot: u32) {
        if !self.foliage_forced.insert(id) {
            return;
        }
        let i = slot as usize;
        if i >= self.foliage_by_slot.len() {
            self.foliage_by_slot.resize(i + 1024, false);
        }
        if !self.foliage_by_slot[i] {
            self.foliage_by_slot[i] = true;
            self.generation += 1;
            self.alpha_changes.push(slot);
        }
    }

    /// A texture drawn by the viewer itself (media): `acquire` returns its slot.
    pub fn register_local(&mut self, id: Uuid, slot: u32) {
        set_slot_alpha(
            &mut self.alpha_by_slot,
            &mut self.generation,
            &mut self.alpha_changes,
            slot,
            AlphaKind::Opaque,
        );
        if let Some(c) = self.alpha_channel_by_slot.get_mut(slot as usize)
            && *c
        {
            *c = false;
            self.generation += 1;
            self.alpha_changes.push(slot);
        }
        self.set_local_slot(id, slot);
    }

    pub fn unregister_local(&mut self, id: &Uuid) {
        if let Some(slot) = self.local_slots.remove(id) {
            self.local_waiting.remove(&slot);
            self.local_procedural.remove(&slot);
            self.local_missing.remove(&slot);
            self.local_pending.remove(&slot);
            self.reslotted.push(*id);
        }
        self.local_images.remove(id);
    }

    /// Whether a light can take the texture `id` now: any but a gobo that a
    /// worker is still making. Reading its file and making its smaller sizes
    /// takes longer than a frame has to spare: the light keeps what it shows
    /// meanwhile, and asks again each frame. A frame of a `photo` makes it
    /// itself (`acquire`): between two parts of the photo, it would light
    /// only some of them.
    pub fn gobo_ready(&mut self, id: &Uuid, photo: bool) -> bool {
        if photo || gobos::find(id).is_none() || self.local_slots.contains_key(id) {
            return true;
        }
        let made = self.gobos_made.entry(*id).or_insert_with(|| {
            let made = Arc::new(OnceLock::new());
            let (id, out) = (*id, Arc::clone(&made));
            rayon::spawn(move || {
                if let Some(gobo) = LocalMade::make(&id) {
                    let _ = out.set(gobo);
                }
            });
            made
        });
        // (the worker has let go of it once it is done)
        Arc::get_mut(made).is_some_and(|made| made.get().is_some())
    }

    /// The gobos that no light uses give their video memory back (about 6 MB
    /// each), and those made for a light that has left are dropped: one is
    /// made again from its file.
    pub fn free_idle_gobos(&mut self, renderer: &mut Renderer, used: impl Fn(&Uuid) -> bool) {
        self.free_idle_gobos_in(renderer, used);
    }

    fn free_idle_gobos_in(&mut self, table: &mut impl SlotTable, used: impl Fn(&Uuid) -> bool) {
        self.gobos_made.retain(|id, _| used(id));
        let idle = |id: &&Uuid| gobos::find(id).is_some() && !used(id);
        while let Some(id) = self.local_slots.keys().find(idle).copied() {
            let slot = self.local_slots.get(&id).copied();
            self.unregister_local(&id);
            if let Some(slot) = slot {
                table.free(slot);
            }
        }
    }

    pub fn set_local_pixels(&mut self, id: Uuid, image: Arc<aurora_render::preview::Image>) {
        self.local_images.insert(id, image);
        BakeWatch::notify(&mut self.bake_watch, &id);
    }
    pub fn register_local_image(&mut self, id: Uuid, slot: u32, alpha: AlphaKind, has_alpha: bool) {
        set_slot_alpha(&mut self.alpha_by_slot, &mut self.generation, &mut self.alpha_changes, slot, alpha);
        // (the list is empty at start-up and after a device loss, and grows here)
        set_slot_alpha_channel(
            &mut self.alpha_channel_by_slot,
            &mut self.generation,
            &mut self.alpha_changes,
            slot,
            has_alpha,
        );
        self.set_local_slot(id, slot);
    }

    pub fn release(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            let held = e.refs > 0;
            e.refs = e.refs.saturating_sub(1);
            if e.refs == 0 && (held || e.unused_since.is_none()) {
                // queued for eviction, in release order
                let now = Instant::now();
                e.unused_since = Some(now);
                self.unused.push_back((now, *id));
            }
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
    }

    /// Mark a texture as a sculpt map (pixels are kept for geometry).
    pub fn want_sculpt(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            e.keep_pixels = true;
            e.users.waiting = None;
            e.loading_limit = None;
            e.want = 0;
            e.need_px = e.need_px.max(4096.0);
            e.wake();
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
    }

    /// The pixels of a sculpt map, once its whole file has come. A texture that
    /// the viewer paints itself has none: its one colour gives the sphere, as any
    /// flat picture does but at the lowest detail (LLVolume::sculpt,
    /// SCULPT_MIN_AREA).
    pub fn sculpt_map(&self, id: &Uuid) -> Option<Arc<SculptMap>> {
        match self.entries.get(id) {
            Some(e) => e.sculpt.clone(),
            None => painted_map(id),
        }
    }

    /// The pixels that came of a map so far. When its rest does not come
    /// (`sculpt_unavailable`), their blurred shape stands in for its own, as the
    /// Second Life viewer keeps the level that it has
    /// (LLViewerFetchedTexture::updateFetch). None: the sphere does.
    pub fn sculpt_part(&self, id: &Uuid) -> Option<Arc<SculptMap>> {
        let (_, part) = self.entries.get(id)?.sculpt_part.as_ref()?;
        Some(part.clone())
    }

    /// Which pixels `sculpt_part` gives, 0 without any: more of the map may come
    /// once something stands in for it, and gives another shape.
    pub(super) fn sculpt_part_number(&self, id: &Uuid) -> u32 {
        let part = self.entries.get(id).and_then(|e| e.sculpt_part.as_ref());
        part.map_or(0, |(number, _)| *number)
    }

    /// State only, for the explicitly selected avatar's attachment diagnostic.
    pub(super) fn sculpt_watch_status(&self, id: &Uuid) -> String {
        let Some(e) = self.entries.get(id) else {
            return format!("no-entry null={}", id.is_nil());
        };
        format!(
            "refs={} keep_pixels={} complete={} bytes={} info={:?} decoded={:?} want={} cache={} fetching={} decoding={} failures={} gone={} queued={}",
            e.refs,
            e.keep_pixels,
            e.complete,
            e.data.len(),
            e.info,
            e.decoded,
            e.want,
            e.cache_state,
            e.fetching,
            e.decoding,
            e.failures,
            e.gone,
            e.queued,
        )
    }

    /// Keep a texture resident and deliver a small RGBA copy for the UI,
    /// until nothing asks for it any more (`keep_ui_image` once the copy is
    /// taken): the copy lives on in egui, and a texture window that streams
    /// the same texture finer goes on asking.
    pub fn want_ui_image(&mut self, renderer: &mut Renderer, id: Uuid, jobs: &Jobs) {
        if !id.is_nil() {
            self.ui_permanent.insert(id);
            self.ui_asked.insert(id, Instant::now());
        }
        self.want_transient_ui_image(renderer, id, jobs);
    }

    /// A UI user still shows `id`, whose copy it has. A window opened again
    /// on a copy that outlived its interest takes the texture back: a
    /// preview only streams finer what something references.
    pub fn keep_ui_image(&mut self, renderer: &mut Renderer, id: Uuid) {
        if id.is_nil() || self.renew_ui_image(&id) {
            return;
        }
        self.ui_permanent.insert(id);
        self.ui_asked.insert(id, Instant::now());
        self.take_ui_interest(renderer, id);
        self.note_usage_fixed(&id, self.ui_side(&id) as f32);
    }

    /// Renews the interest in `id` and its UI size, if it has one: each
    /// `recompute_wants` halves the fixed demand, and a picture shown for
    /// minutes whose interest only was renewed stopped loading finer (#5453).
    pub fn renew_ui_image(&mut self, id: &Uuid) -> bool {
        if !self.hold_ui_image(id) {
            return false;
        }
        self.note_usage_fixed(id, self.ui_side(id) as f32);
        true
    }

    /// Renews the interest in `id`, if it has one.
    fn hold_ui_image(&mut self, id: &Uuid) -> bool {
        let asked = self.ui_asked.get_mut(id);
        let held = asked.is_some();
        if let Some(asked) = asked {
            *asked = Instant::now();
        }
        held
    }

    /// The UI users that stopped asking let go of their textures, which
    /// then live as any other: lowered under memory pressure, evicted once
    /// unused, read again from the disk cache at the next `want_ui_image`.
    fn lapse_ui_images(&mut self, now: Instant) {
        let lapsed: Vec<Uuid> = self
            .ui_asked
            .iter()
            .filter(|(_, asked)| now.duration_since(**asked) >= UI_ASK_LAPSE)
            .map(|(id, _)| *id)
            .collect();
        for id in lapsed {
            self.release_ui_image(&id);
        }
    }

    /// The UI's copy of `id` is gone: the next `want_ui_image` delivers one
    /// again, which a texture still wanted would not.
    pub fn release_ui_image(&mut self, id: &Uuid) {
        self.ui_asked.remove(id);
        self.ui_permanent.remove(id);
        self.release_transient_ui_image(id);
    }

    /// The inventory hover cache owns one bounded, releasable UI interest.
    /// All UI users share one streamer reference per asset; a permanent
    /// consumer can adopt an asset first requested by the hover cache.
    pub fn want_transient_ui_image(&mut self, renderer: &mut Renderer, id: Uuid, jobs: &Jobs) {
        if id.is_nil() {
            return;
        }
        if self.take_ui_interest(renderer, id) {
            return;
        }
        if !self.ui_ready.contains_key(&id) {
            let source = self.preview_source(&id);
            self.ui_previews.request(id, source, self.ui_side(&id), jobs);
        }
        self.note_usage_fixed(&id, self.ui_side(&id) as f32);
    }

    /// The one streamer reference of the UI. True for an image that is not
    /// streamed, whose pixels are ready at once.
    fn take_ui_interest(&mut self, renderer: &mut Renderer, id: Uuid) -> bool {
        if !self.ui_wanted.insert(id) {
            return false;
        }
        // Reserved textures bypass asset streaming and therefore never
        // reach the upload callback that normally prepares UI images.
        if let Some(rgba) = reserved_preview(&id) {
            self.ui_ready.insert(id, (1, 1, rgba.to_vec()));
            return true;
        }
        // a gobo's picture is read by the worker of `request`: a tab full of
        // them neither holds the frame nor takes a texture for each
        if gobos::find(&id).is_some() {
            return false;
        }
        // procedural textures of the offline demo are never streamed
        if let Some((px, w, h)) = crate::demo::local_texture(&id) {
            self.ui_ready.insert(id, (w, h, px));
            return true;
        }
        let _ = self.acquire(renderer, id, TexSource::Asset);
        if let Some(e) = self.entries.get_mut(&id) {
            e.urgent = true;
            e.users.waiting = None;
        }
        false
    }

    pub fn release_transient_ui_image(&mut self, id: &Uuid) {
        if !self.ui_permanent.contains(id) && self.ui_wanted.remove(id) {
            self.ui_ready.remove(id);
            self.release(id);
            // (the world may go on with it, at the rank of the others)
            if let Some(entry) = self.entries.get_mut(id) {
                entry.urgent = own_bake(&self.own_bakes, self.own_agent, &entry.source);
                Self::settle(&mut self.todo, &mut self.counts, *id, entry);
            }
        }
    }

    /// The pixels of an interface image already shown, asked again for a
    /// window that makes a picture of its own from them (About Land's
    /// blurred band): they come through `take_ui_image`, the image's own
    /// texture untouched.
    pub fn request_ui_pixels(&mut self, id: Uuid, jobs: &Jobs) {
        if id.is_nil() || self.ui_ready.contains_key(&id) {
            return;
        }
        if let Some(rgba) = reserved_preview(&id) {
            self.ui_ready.insert(id, (1, 1, rgba.to_vec()));
            return;
        }
        if let Some((px, w, h)) = crate::demo::local_texture(&id) {
            self.ui_ready.insert(id, (w, h, px));
            return;
        }
        let source = self.preview_source(&id);
        self.ui_previews.request(id, source, self.ui_side(&id), jobs);
    }

    /// Decoded UI copy, once available (taken by the caller).
    pub fn take_ui_image(&mut self, id: &Uuid) -> Option<(u32, u32, Vec<u8>)> {
        self.ui_previews.poll(&mut self.ui_ready, &self.ui_wanted);
        self.ui_ready.remove(id)
    }

    pub fn show_outfit_portrait(&mut self, image: Option<Uuid>) {
        self.outfit_portrait = image;
    }

    fn ui_side(&self, id: &Uuid) -> u32 {
        if self.outfit_portrait == Some(*id) { 1024 } else { 256 }
    }

    /// Width of the finest UI copy of a texture (its full size halved until
    /// it fits 256 px), once its header is known.
    pub fn ui_image_width(&self, id: &Uuid) -> Option<u32> {
        self.ui_image_size(id).map(|(width, _)| width)
    }

    /// Dimensions of the finest copy requested for an interface image.
    pub fn ui_image_size(&self, id: &Uuid) -> Option<(u32, u32)> {
        let (width, height) = self.full_size(id)?;
        let discard = texture_level::discard_for_side(width, height, self.ui_side(id));
        Some(texture_level::discard_size(width, height, discard))
    }

    /// Keep loading a texture whose UI copy came out `have` px wide, from
    /// the first levels of a progressive download: a copy taken once and
    /// kept stays blurred, its texture no longer being asked for. The finer
    /// copy comes through `take_ui_image`, from the next upload, or from a
    /// worker when a finer level is already resident.
    pub fn refine_ui_image(&mut self, id: Uuid, have: u32, jobs: &Jobs) {
        self.refine_ui_image_size(id, (have, have), jobs);
    }

    pub fn refine_ui_image_size(&mut self, id: Uuid, have: (u32, u32), jobs: &Jobs) {
        self.hold_ui_image(&id);
        let side = self.ui_side(&id);
        self.note_usage_fixed(&id, side as f32);
        if self.ui_ready.contains_key(&id) {
            return;
        }
        let finer = self
            .entries
            .get(&id)
            .and_then(full_size)
            .zip(self.entries.get(&id).and_then(Entry::finished_level))
            .is_some_and(|((width, height), decoded)| {
                let discard = texture_level::discard_for_side(width, height, side).max(decoded);
                let target = texture_level::discard_size(width, height, discard);
                target.0 > have.0 || target.1 > have.1
            });
        if finer {
            let source = self.preview_source(&id);
            self.ui_previews.request(id, source, side, jobs);
        }
    }

    /// Something uses this texture (it is streamed). An entry nothing
    /// references any more only waits for its eviction: it is not fetched.
    /// A procedural demo texture still showing the placeholder is wanted too
    /// (an avatar's bake counts as loading until it is made).
    pub fn is_wanted(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.refs > 0) || self.is_waiting_local(id)
    }

    /// Never loaded and not coming for now: missing on the asset server
    /// (asked again in ten minutes), or failing again and again.
    pub fn is_unavailable(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(Entry::unavailable)
            || self.local_slots.get(id).is_some_and(|slot| self.local_missing.contains(slot))
    }

    /// This map does not come whole for now, whatever the card shows of it: it
    /// is missing, or fails again and again.
    pub(super) fn sculpt_unavailable(&self, id: &Uuid) -> bool {
        match self.entries.get(id) {
            Some(e) => e.sculpt.is_none() && (e.gone || e.failures > 3),
            None => self.is_unavailable(id),
        }
    }

    /// A face with this texture shows what it will show for now: loaded,
    /// not coming (`is_unavailable`), or drawn without a download (the
    /// blank, the flat grey of IMG_DEFAULT and the built-in transparent
    /// textures, local ones), which never have an entry and so never count
    /// as loaded. So does one that is out of view, and whose first picture
    /// waits for that to change.
    pub fn is_settled(&self, id: &Uuid) -> bool {
        reserved_slot(id).is_some()
            || self.is_local(id)
            || self.is_loaded(id)
            || self.is_unavailable(id)
            || self.entries.get(id).is_some_and(|e| e.waits)
    }

    /// Discard level on the GPU (None until the first upload).
    pub fn decoded_level(&self, id: &Uuid) -> Option<u8> {
        self.entries.get(id)?.decoded
    }

    /// The slot a texture currently draws with (it changes when a texture
    /// met with the table full finally gets one). None: not tracked.
    pub fn slot_of(&self, id: &Uuid) -> Option<u32> {
        self.entries.get(id).map(|e| e.slot).or_else(|| self.local_slots.get(id).copied())
    }

    /// The slot `acquire` would give a texture that something holds already,
    /// in its order: a built-in one, a local image, a streamed one.
    pub(super) fn drawn_slot(&self, id: &Uuid) -> Option<u32> {
        reserved_slot(id)
            .or_else(|| self.local_slots.get(id).copied())
            .or_else(|| self.entries.get(id).map(|e| e.slot))
    }

    /// The slot a particle shows its picture with, or `None` while it has none
    /// to show: no picture asked, or one still on its way. The pictures this
    /// viewer paints itself ("Blank", the transparent one) never load, and are
    /// there from the start. A picture met with the table full has no slot of
    /// its own (`NO_SLOT`, the white): it waits too.
    pub(super) fn particle_slot(&self, id: &Uuid) -> Option<u32> {
        if id.is_nil() {
            return None;
        }
        reserved_slot(id).or_else(|| {
            let slot = self.drawn_slot(id).filter(|slot| *slot != NO_SLOT)?;
            self.is_ready(id).then_some(slot)
        })
    }

    /// Whether the slot `acquire` gave shows the picture itself, for what draws
    /// something else until then (the water's own waves, a plain particle).
    /// The flat normal map is the viewer's own: it never loads.
    pub fn is_ready(&self, id: &Uuid) -> bool {
        self.is_loaded(id) || self.is_local(id) || *id == aurora_prim::te::BLANK_NORMAL
    }

    pub fn is_loaded(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(|e| e.decoded.is_some())
    }

    /// `is_loaded`, and not by the provisional picture of a download on its
    /// way: what takes the place of a sharp texture waits for that.
    pub fn is_sharp(&self, id: &Uuid) -> bool {
        self.entries.get(id).is_some_and(Entry::sharp)
    }

    /// A procedural texture of the offline demo, resident as soon as acquired
    /// (once made, when video memory refused its first page; never, when
    /// refused for good then: `is_unavailable`).
    pub fn is_local(&self, id: &Uuid) -> bool {
        self.local_slots
            .get(id)
            .is_some_and(|slot| !self.local_waiting.contains(slot) && !self.local_missing.contains(slot))
    }

    /// Record that a texture covers about `px` pixels on screen (capped to
    /// the maximum resolution as it is read, `Entry::capped`).
    #[inline]
    pub fn note_usage(&mut self, id: &Uuid, px: f32) {
        self.note_visible_usage(id, px, TextureUsers::SCENE);
    }

    #[inline]
    pub(super) fn note_scenery_usage(&mut self, id: &Uuid, px: f32) {
        self.note_visible_usage(id, px, TextureUsers::SCENERY_FACE);
    }

    #[inline]
    fn note_visible_usage(&mut self, id: &Uuid, px: f32, user: u8) {
        self.note_ranked_usage(id, px, 0.0, user, true);
    }

    /// Like `note_usage` for something that no camera sees yet: loaded at
    /// `px` for when it comes into view. The memory does not take it for
    /// what shows, so one that was in view fades as an object's does, with
    /// `note_usage_away`, instead of falling to `px` at once.
    #[inline]
    pub fn note_usage_unseen(&mut self, id: &Uuid, px: f32) {
        self.note_ranked_usage(id, px, 0.0, TextureUsers::SCENE, false);
    }

    /// `waited`: the pixels of `Entry::waited_px`. `in_view`: something shows
    /// it over `px` pixels now.
    #[inline]
    fn note_ranked_usage(&mut self, id: &Uuid, px: f32, waited: f32, user: u8, in_view: bool) {
        let at_once = self.follow_growth && self.follows();
        let Some(e) = self.entries.get_mut(id) else { return };
        let first = e.users.current == 0;
        e.users.current |= user;
        if in_view {
            e.sight.tell(px);
        }
        let shared = user != TextureUsers::REMOTE && e.users.waiting.take().is_some();
        if first && user == TextureUsers::REMOTE && self.scene_priority && e.users.waiting.is_none() {
            e.update_priority(true, Instant::now());
        }
        if px <= e.need_px && waited <= e.waited_px && !shared {
            return;
        }
        e.need_px = e.need_px.max(px);
        e.waited_px = e.waited_px.max(waited);
        // (what a teleport has loaded is seen: its decode was among the last)
        self.decodes_to_revisit |= e.hold.is_some() && e.decoding;
        // The first size of a texture looked for in the disk cache before it
        // was known, or a larger one: the finer level is read or decoded at
        // the next frame, instead of after the next pass.
        if e.comes_into_view() || (at_once && e.sharpen()) {
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
        // A turn can reveal a grey face whose first request is still
        // waiting at the back of the HTTP queue. Raise its rank with
        // the new size or shared use without waiting another 30 frames.
        // Drops still need the complete usage pass over all its faces.
        if e.fetching
            && self.promote_visible
            && e.decoded.is_none()
            && !e.urgent
            && !e.cancelled
            && e.fetch_key != 0
            && e.refs > 0
            && !e.keep_pixels
        {
            let (_, rank) = Self::rank(e, Instant::now());
            if rank > e.sent && fetch_priority::changed(e.sent, rank) {
                e.sent = rank;
                self.moved.push((e.fetch_key, rank));
            }
        }
    }

    /// First pixels of distinct, recently used textures. Count shared
    /// maps with the scenery. No asset or resident IDs in the profile.
    fn loading_sample(&self) -> [[usize; 2]; 2] {
        let mut totals = [[0; 2]; 2];
        for e in self.entries.values().filter(|e| e.refs > 0 && !e.unavailable()) {
            let group = match e.users.current | e.users.previous {
                bits if bits & TextureUsers::SCENERY_FACE != 0 => 0,
                TextureUsers::REMOTE => 1,
                _ => continue,
            };
            totals[group][0] += usize::from(e.decoded.is_some());
            totals[group][1] += 1;
        }
        totals
    }

    pub(super) fn log_loading_sample(&self, mode: u8, deferred: usize) {
        let [[world, all_world], [remote, all_remote]] = self.loading_sample();
        log::info!(
            "first pixels: scenery={world}/{all_world} other_avatars={remote}/{all_remote} scenery_priority={} avatar_loading_mode={mode} deferred={deferred}",
            self.scene_priority,
        );
    }

    /// A face of another resident or what they wear, including a texture
    /// their loading indicator waits for before their faces are drawn.
    #[inline]
    pub fn note_remote_usage(&mut self, id: &Uuid, px: f32) {
        self.note_visible_usage(id, px, TextureUsers::REMOTE);
    }

    /// An avatar that does not show yet waits for it: its turn is that of
    /// the `rank` pixels that the avatar covers, its level that of the `px`
    /// that it will cover itself once it shows.
    pub fn note_usage_waited(&mut self, id: &Uuid, px: f32, rank: f32, remote: bool) {
        let user = if remote { TextureUsers::REMOTE } else { TextureUsers::SCENE };
        self.note_ranked_usage(id, px, rank, user, true);
    }

    /// Like `note_usage`, beyond the maximum resolution: what the Legacy
    /// Viewer boosts over BOOST_HIGH (BOOST_PREVIEW: the texture and profile
    /// picture windows, the wearable editor's preview).
    #[inline]
    pub fn note_usage_boosted(&mut self, id: &Uuid, px: f32) {
        if let Some(e) = self.entries.get_mut(id) {
            e.boosted = true;
            e.sight.tell(px);
            e.users.current |= TextureUsers::SCENE | TextureUsers::PREVIEW;
            e.users.waiting = None;
            e.loading_limit = None;
            if px > e.need_px {
                e.need_px = px;
            }
            if e.comes_into_view() {
                Self::settle(&mut self.todo, &mut self.counts, *id, e);
            }
        }
    }

    /// Record that a texture would cover about `px` pixels from where the
    /// camera is, on an object out of view: not loaded for it, but under
    /// memory pressure it is not lowered further than that (Firestorm's
    /// pixel area does not depend on the view either: turning round does
    /// not show blurred textures).
    #[inline]
    pub fn note_usage_away(&mut self, id: &Uuid, px: f32) {
        if let Some(e) = self.entries.get_mut(id)
            && px > e.away_px
        {
            e.away_px = px;
        }
    }

    /// Like `note_usage`, for what memory pressure never lowers (as
    /// Firestorm's boosted textures: HUDs, sky, terrain).
    #[inline]
    pub fn note_usage_fixed(&mut self, id: &Uuid, px: f32) {
        if let Some(e) = self.entries.get_mut(id)
            && px > e.fixed_px
        {
            e.fixed_px = px;
            e.users.waiting = None;
            e.loading_limit = None;
            if e.comes_into_view() {
                Self::settle(&mut self.todo, &mut self.counts, *id, e);
            }
        }
    }

    /// Nothing holds the levels back: they follow the sizes on screen.
    fn roomy(&self) -> bool {
        let short = match &self.share {
            Some(share) => share.short(),
            None => self.pressure.step() > 0 || self.foreground.stage != Recovery::Normal,
        };
        !(short || self.wants_dropped)
    }

    /// A camera pick need not wait for the next 30-frame pass. Keep the
    /// pressure-adjusted demand from the last pass, if there was one.
    pub(super) fn refine_focus(&mut self) {
        if self.foreground.stage != Recovery::Normal {
            return;
        }
        for id in &self.adaptive.focus {
            if let Some(e) = self.entries.get_mut(id)
                && e.loading_limit.take().is_some()
            {
                if e.seen_px > 0.0 {
                    if full_size(e).is_some() {
                        e.want = e.level_for(e.seen_px);
                    }
                } else {
                    e.want_before_the_first_pass();
                }
                Self::settle(&mut self.todo, &mut self.counts, *id, e);
            }
        }
    }

    /// Recompute desired discard levels from accumulated usage, once every
    /// object was seen. Under memory pressure (texture_budget.rs), also
    /// list the loaded textures to lower, done a few per frame by
    /// `maintain`: those clearly finer than their size on screen (half a
    /// level of margin, so that a texture at the edge of a level is not
    /// lowered then loaded again as the camera sways). Those loaded finer
    /// than the maximum resolution are listed too, pressure or not.
    pub fn recompute_wants(&mut self) {
        self.turns = None;
        self.recompute_wants_with(true, Instant::now());
    }

    /// `recompute_wants` for the frames of a scene, each of which calls this;
    /// `begins`: a pass is due. With very many textures (a crowd in its
    /// clothes) it takes some of them in each frame: 10,000 of them at once took
    /// about 5 ms of a frame on a fast processor, up to 13, twice a second.
    pub fn recompute_wants_in_turns(&mut self, begins: bool) {
        self.recompute_wants_in_turns_at(begins, Instant::now());
    }

    fn recompute_wants_in_turns_at(&mut self, begins: bool, now: Instant) {
        if begins {
            if !self.takes_turns() || self.entries.len() <= fit::IN_TURN {
                // (one in turns that a pause in the drawing broke off is over)
                self.recompute_wants();
                return;
            }
            self.turns = Some(Turns::of(self.entries.keys().copied().collect()));
        }
        let Some(mut turns) = self.turns.take() else { return };
        if !self.takes_turns() {
            // (a photo, gaming mode: at once, from the sizes as they are)
            self.recompute_wants_with(false, now);
        } else if !turns.looked() {
            self.look_in_turn(&mut turns, now);
            self.turns = Some(turns);
        } else if !self.give_levels(true, now, &[], Some(&mut turns)) {
            self.turns = Some(turns);
        }
    }

    /// Nothing asks for every texture at once.
    fn takes_turns(&self) -> bool {
        let rest = self.pressure.step() == 0 && self.foreground.stage == Recovery::Normal;
        rest && self.share.is_some() && !self.full_resolution && !self.drops_all()
    }

    /// Its first picture could be made, and nothing shows it: not now.
    fn wait(unseen: &mut VecDeque<Uuid>, load: &mut LoadTotals, id: Uuid, e: &mut Entry) {
        if !std::mem::replace(&mut e.waits, true) {
            unseen.push_back(id);
            load.first_waited += 1;
        }
        // (what it waits for is not its download any more)
        e.asked_at = None;
    }

    /// Workers with nothing else to do make the first pictures that wait
    /// (`unseen`), some in each frame, in the order they came: in a place at
    /// rest, a turn of the camera uncovers nothing grey. On a card short of
    /// memory too: a last level costs next to nothing, and what is out of view
    /// still casts its shadow and shows in the water. Not while every texture
    /// goes to its last level (gaming mode, or a window behind on a full card:
    /// nothing is drawn), nor while the driver refuses pages. Returns how many
    /// more this frame may make, of those that it comes across.
    fn let_some_out(&mut self, jobs: &Jobs) -> usize {
        // (one that was shown leaves its place in the list, and may have
        // another one: no more of those than there are textures)
        if self.unseen.len() > 2 * self.entries.len() + 1000 {
            let entries = &self.entries;
            let mut met = HashSet::new();
            self.unseen.retain(|id| entries.get(id).is_some_and(|e| e.waits) && met.insert(*id));
        }
        // (half of the workers: where people move, there is always a job
        // under way, and they would never have their turn)
        let spare = jobs.spare_workers();
        let rest = self.decodes == 0 && 2 * spare >= jobs.workers();
        if !rest || self.wants_dropped || self.in_crisis() {
            return 0;
        }
        let mut left = UNSEEN_EACH.max(UNSEEN_A_WORKER * spare);
        for _ in 0..Self::ASKED_AT_ONCE {
            if left == 0 {
                break;
            }
            let Some(id) = self.unseen.pop_front() else { break };
            let Some(e) = self.entries.get_mut(&id) else { continue };
            // (one that nothing uses any more waits again if it is used again)
            if !std::mem::take(&mut e.waits) || e.refs == 0 {
                continue;
            }
            e.let_out = true;
            self.load.first_let_out += 1;
            Self::settle(&mut self.todo, &mut self.counts, id, e);
            left -= 1;
        }
        left
    }

    /// The decodes that nobody has taken follow what the last pass of
    /// `recompute_wants` found. (One that the frame has not heard of yet,
    /// `on_arrival`, stays as it is.)
    fn revisit_decodes(&mut self, now: Instant) {
        if !self.decodes_to_revisit {
            return;
        }
        let (entries, uploads) = (&self.entries, &self.uploads);
        // (what the frame files has no number: its epoch tells one of before
        // a refresh)
        let last = |e: &Entry, w: &DecodeWork| e.decoding && (e.epoch, e.filed) == (w.epoch, w.number);
        let mut coarser = Vec::new();
        let revisit = |w: &Filed<DecodeWork>| match entries.get(&w.id) {
            Some(e) if last(e, &w.work) && (e.refs == 0 || !e.needs_decode(w.level.max(e.want))) => Again::Withdraw,
            Some(e) => {
                // (a picture shown finer than that is made again as fine)
                let level = e.decoded.map_or(e.want, |shown| shown.min(e.want));
                if last(e, &w.work) && level > w.level {
                    coarser.push((w.id, level));
                }
                Again::Keep {
                    first: e.decoded.is_none() && !uploads.hold(&w.id, e.epoch) && !e.only_held(),
                    pixels: e.priority_pixels(e.rank_px(), now),
                    level,
                }
            }
            None => Again::Keep {
                first: false,
                pixels: 0.0,
                level: w.level,
            },
        };
        let gone = self
            .shop
            .as_ref()
            .map_or_else(|| Some(Vec::new()), |shop| shop.queue.revisit(revisit));
        // (None: the next frame asks again)
        let Some(gone) = gone else { return };
        self.decodes_to_revisit = false;
        for (id, level) in coarser {
            if let Some(e) = self.entries.get_mut(&id) {
                e.making = level;
            }
        }
        self.decodes = self.decodes.saturating_sub(gone.len());
        for Filed { id, work, .. } in gone {
            if let DecodeSource::File(data) = work.source
                && let Ok(data) = Arc::try_unwrap(data)
            {
                self.trash.push(data);
            }
            if let Some(e) = self.entries.get_mut(&id) {
                e.decode_over();
                Self::settle(&mut self.todo, &mut self.counts, id, e);
            }
        }
    }

    /// The staging memory of the workers from now on, None between the loss
    /// of the device and the new one.
    pub fn set_staging(&mut self, pool: Option<Arc<StagingPool>>) {
        if let Some(shop) = &self.shop {
            shop.stage_in(pool.as_ref());
        }
        self.staging = pool;
    }

    /// `recompute_wants` while the 3D drawing is paused: nothing notes the
    /// sizes on screen then, so they are not halved either; the wants
    /// follow the budget and the pause (`drops_all`) from the sizes as the
    /// last drawn frames left them.
    pub fn recompute_wants_frozen(&mut self) {
        // (a pass in turns that was under way is over)
        self.turns = None;
        self.recompute_wants_with(false, Instant::now());
    }

    /// (A pass in turns that is under way goes on: each texture's sizes are
    /// halved in its turn, once, whatever comes in between.)
    fn recompute_wants_with(&mut self, decay: bool, now: Instant) {
        // (in the order of the table; none with the steps)
        let looks = self.share_out(decay, now);
        self.give_levels(decay, now, &looks, None);
    }

    /// The second half of a pass: every texture has its level, those of this
    /// frame alone with `turns`. True once the pass is over.
    fn give_levels(&mut self, decay: bool, now: Instant, looks: &[Look], mut turns: Option<&mut Turns>) -> bool {
        let step = self.pressure.step();
        // (the 3D drawing paused behind, or gaming mode: nothing is drawn,
        // every texture down to its last level at once rather than as its
        // size on screen decays, the avatars' bakes too, those of a fixed
        // size, HUDs and the interface excepted,
        // texture_budget::Background::drops_all)
        let drops_all = self.drops_all();
        self.wants_dropped = drops_all;
        let dropped = if drops_all {
            (PAUSED_DROPPED, PAUSED_DROPPED)
        } else {
            texture_budget::dropped(step)
        };
        let below = texture_budget::dropped(step.saturating_sub(1));
        // the photo quality: every texture in view at full resolution, while
        // the memory allows it (under pressure the budget decides, as always)
        let full = self.full_resolution && step == 0;
        let can_fetch = self.can_fetch;
        let max_resolution = self.max_resolution;
        // (loaded finer than the maximum resolution allows, and than what the
        // share leaves, with their turns)
        let found = turns.as_mut().map(|turns| std::mem::take(&mut turns.found));
        let Found {
            mut over_max,
            mut over_share,
            mut bytes_below,
            mut pending,
            mut pending_scenery,
        } = found.unwrap_or_default();
        let TextureStreamer {
            entries,
            share,
            reductions,
            ui_wanted,
            todo,
            counts,
            moved,
            dropped: dropped_fetches,
            legacy_bump_entries,
            ..
        } = self;
        let stage = self.foreground.stage;
        // (what follows is for thousands of textures in one frame: nothing is
        // worked out or looked up that is not used)
        let steps = step > 0 || stage != Recovery::Normal;
        let (alone, in_turns) = (share.as_ref(), turns.is_some());
        let mut listed = Vec::new();
        let mut give = |shared: Option<(&Share, &Look)>, id: &Uuid, e: &mut Entry| {
            let on_ui = ui_wanted.contains(id);
            if decay {
                e.users.finish_pass();
            }
            if e.keep_pixels {
                e.want = 0;
                bytes_below += bytes_at(e, 0, self.bc7);
                Self::settle(todo, counts, *id, e);
                return;
            }
            // A budget change can revisit this frame's completed pass.
            // Keep its preview protection without consuming a new boost.
            let boosted = e.boosted;
            e.boosted |= !decay && e.users.previous & TextureUsers::PREVIEW != 0;
            let full_px = full_size(e).map_or(512, |(w, h)| w.max(h)) as f32;
            let levels = e.info.map(|i| i.levels);
            let (want, keep) = if shared.is_none() || steps {
                wanted(full_px, levels, e, dropped)
            } else {
                (0, 0)
            };
            let in_view = e.need_px > 0.0 || e.fixed_px > 0.0;
            // (`share_out` has given it its limit)
            if shared.is_none() {
                e.set_loading_limit(self.adaptive.limit_for(id).filter(|_| !self.full_resolution && !on_ui));
            }
            if stage != Recovery::Normal && !self.full_resolution && !on_ui && !legacy_bump_entries.contains_key(id) {
                e.apply_recovery(stage, self.reserve > 0);
            }
            // (what a teleport has loaded stays at the level that it asks)
            let held = e.held_level().filter(|_| !drops_all);
            let as_held = |level: u8| held.map_or(level, |held| level.min(held));
            e.want = if let Some((share, look)) = shared {
                e.cut = share.cut_of(look);
                share.level(look)
            } else if full && in_view && e.source == TexSource::Asset {
                0
            } else {
                as_held(e.loading_discard(want))
            };
            if self.scene_priority {
                e.update_priority(true, now);
            }
            // (still on its way: there is somewhere to download it from, or
            // what is held of it has more to give; a bake comes from its own
            // service or its simulator, never through ViewerAsset)
            let reachable = can_fetch
                || e.source.is_bake()
                || e.fetching
                || e.decoding
                || !e.data.is_empty()
                || e.cache_state != 2
                || legacy_bump_entries.contains_key(id);
            // (the avatars' bakes too, from the bake service or their
            // simulator: dropped with the rest in gaming mode or paused
            // behind, a photo taken then waits for them, #4155; the same
            // sources as the drop below)
            if in_view
                && e.refs > 0
                && (e.source == TexSource::Asset || e.source.is_bake())
                && (e.decoded.is_none_or(|d| d > e.want) || e.provisional(e.want))
                && !e.gone
                && e.failures <= 3
                && reachable
            {
                pending += 1;
                if e.decoded.is_none() && (e.users.current | e.users.previous) & TextureUsers::SCENERY_FACE != 0 {
                    pending_scenery += 1;
                }
            }
            if shared.is_none() {
                e.seen_px = e.fixed_px.max(e.capped(e.need_px / dropped.0));
            }
            // Lowered to the maximum resolution, under memory pressure or
            // not, as LLViewerLODTexture::processTextureStats scales a
            // texture down once it holds a finer level than it wants (the
            // maximum lowered in Preferences, a preview closed). Only what
            // the maximum takes off: a level finer than the size on screen
            // asks stays until the memory needs it (below), so nothing
            // chases the camera. Bakes are left alone, as there.
            if let Some(d) = e.decoded
                && e.want > d
                && e.source == TexSource::Asset
                && !e.urgent
                && e.refs > 0
                && !e.decoding
                && !on_ui
                && full_size(e).is_some()
            {
                let keep = capped_discard(full_px, max_resolution, levels).min(e.want);
                if keep > d {
                    over_max.push(Reduction {
                        id: *id,
                        keep,
                        held: bytes_at(e, d, self.bc7),
                        reason: ReductionReason::MaxResolution,
                        waiting_for: None,
                    });
                }
            }
            if let Some((share, look)) = shared
                && let Some((keep, turn)) = share.lowers(look)
                && let Some(d) = e.decoded
                && e.refs > 0
                && !e.decoding
            {
                let request = Reduction {
                    id: *id,
                    keep,
                    held: bytes_at(e, d, self.bc7),
                    reason: ReductionReason::Pressure,
                    waiting_for: None,
                };
                over_share.push((turn, request));
            }
            if steps {
                let (want_below, keep_below) = wanted(full_px, levels, e, below);
                let (want_below, keep_below) = (as_held(want_below), as_held(keep_below));
                // (there it would be lowered to `keep`, or loaded up to `want`)
                bytes_below += bytes_at(e, e.decoded.map_or(want_below, |d| d.clamp(keep_below, want_below)), self.bc7);
                // (bakes and interface images are left alone, as the Legacy
                // Viewer's boosted textures; unused ones are evicted instead.
                // Paused behind or in gaming mode, the bakes go too: in a
                // crowd they were the 1 GB of pages the window still held,
                // and nothing is drawn, #4155)
                let recovering = stage != Recovery::Normal && e.loading_limit.is_some();
                let keep = as_held(if recovering { e.loading_discard(keep).min(e.want) } else { keep });
                if self.to_lower > 0
                    && let Some(d) = e.decoded
                    && keep > d
                    && e.refs > 0
                    && !e.decoding
                    && (recovering || (step > 0 && (e.source == TexSource::Asset || drops_all)))
                    && !on_ui
                {
                    listed.push(Reduction {
                        id: *id,
                        keep,
                        held: bytes_at(e, d, self.bc7),
                        reason: if recovering {
                            ReductionReason::Recovery
                        } else {
                            ReductionReason::Pressure
                        },
                        waiting_for: None,
                    });
                }
            }
            // A download waiting for a slot follows what is seen now: it
            // moves with its size on screen, and goes when nothing uses the
            // texture any more (a region left, an object gone). Firestorm
            // drops every texture request at a teleport
            // (LLViewerTextureList::updateImages); one already sent ends,
            // and what it brings is kept, as LLViewerFetchedTexture::
            // updateFetch keeps a request whose priority fell to 0. Its
            // answer was thrown away: a picture of a scripted slideshow
            // whose download took longer than its turn on the face was
            // downloaded again at each turn and never shown (#2830).
            if e.fetching && !e.urgent && e.fetch_key != 0 && !e.cancelled {
                if e.refs == 0 {
                    dropped_fetches.push(e.fetch_key);
                    e.cancelled = true;
                } else {
                    Self::rerank_fetch(e, now, moved);
                }
            }
            // decay so textures that shrank on screen can be lowered later
            if decay {
                e.need_px *= 0.5;
                if !in_turns {
                    e.away_px *= 0.5;
                }
                e.fixed_px *= 0.5;
                e.waited_px *= 0.5;
            }
            // (a preview closed: what it noted is capped from now on)
            e.boosted = !decay && boosted;
            // (whatever has it shown)
            e.wake();
            // (a finer level wanted: `update` hears of it)
            Self::settle(todo, counts, *id, e);
        };
        if let Some(turns) = turns {
            let sizes = Sizes {
                drops_all,
                short: alone.is_some_and(Share::short),
                full: self.full_resolution,
                uploads: &self.uploads,
                adaptive: &self.adaptive,
                ui_wanted,
                decay,
                now,
            };
            turns.next(entries, &sizes, |look, id, e| give(alone.map(|share| (share, look)), id, e));
            if !turns.turned() {
                turns.found = Found {
                    over_max,
                    over_share,
                    bytes_below,
                    pending,
                    pending_scenery,
                };
                return false;
            }
            if self.scene_priority {
                self.uploads.rerank(entries, now);
            }
            if turns.listed {
                self.pass_over(decay && !drops_all, now);
                return true;
            }
        } else {
            for (n, (id, e)) in entries.iter_mut().enumerate() {
                give(alone.zip(looks.get(n)), id, e);
            }
            if self.scene_priority {
                self.uploads.rerank(entries, now);
            }
        }
        let resume = reductions.back().filter(|_| self.reductions_blocked).copied();
        reductions.clear();
        reductions.extend(listed);
        // (memory comes back soonest from the largest; the id settles ties,
        // the table has no order of its own)
        if stage == Recovery::Normal {
            reductions.make_contiguous().sort_unstable_by_key(|r| (r.held, r.id));
        } else {
            // Pop the least visible layers first. Among visible ones keep
            // the scenery longest while it still needs its first pixels.
            reductions.make_contiguous().sort_by_cached_key(|r| {
                let users = &entries[&r.id].users;
                let seen = users.current | users.previous;
                (seen == 0, self.reserve > 0 && seen & TextureUsers::SCENERY_FACE == 0, r.held, r.id)
            });
        }
        // (what shows least for its bytes goes first)
        over_share.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        reductions.extend(over_share.into_iter().map(|(_, request)| request));
        // Keep smaller fallbacks until enough copies actually have a layer.
        // what the maximum resolution takes off, whatever the memory: the
        // largest first, done before the rest
        over_max.sort_unstable_by_key(|r| (r.held, r.id));
        self.over_maximum = !over_max.is_empty();
        reductions.extend(over_max);
        if let Some(next) = resume
            && let Some(index) = reductions.iter().rposition(|r| r.id == next.id && r.keep == next.keep)
        {
            reductions.rotate_left(index + 1);
        }
        self.bytes_below = bytes_below;
        self.pending_in_view = pending;
        self.pending_scenery = pending_scenery;
        self.pass_over(decay && !drops_all, now);
        true
    }

    fn pass_over(&mut self, looks_around: bool, now: Instant) {
        self.wants_passes += 1;
        self.passes_at_step = self.passes_at_step.saturating_add(1);
        self.decodes_to_revisit = true;
        self.revisit_decodes(now);
        if looks_around {
            self.look_around(now);
        }
    }

    /// The maximum texture resolution of Preferences, each frame; a change
    /// is logged.
    pub fn set_max_resolution(&mut self, px: u32) {
        if px != self.max_resolution {
            log::info!("textures: maximum resolution {} -> {px} px", self.max_resolution);
            self.max_resolution = px;
            for e in self.entries.values_mut() {
                e.max_px = cap_px(px);
            }
        }
    }

    pub fn max_resolution(&self) -> u32 {
        self.max_resolution
    }

    /// Textures in view still loading towards the level they want (the
    /// photo quality waits for them, `app::snapshot`).
    pub fn pending_in_view(&self) -> usize {
        self.pending_in_view
    }

    /// How many times the wants were computed: `pending_in_view` is from
    /// the last of them.
    pub fn wants_passes(&self) -> u64 {
        self.wants_passes
    }

    /// The last pass dropped every texture to its last level (gaming mode,
    /// or paused behind): a photo started then waits, as for the pause,
    /// until a pass that does not and its textures in view loaded
    /// (`snapshot::PausedWait`). Gaming mode stops at once for a photo
    /// (`App::gaming_mode_pauses`), but its textures were all at their
    /// last level, the avatars' bakes too (#4155).
    pub fn wants_dropped(&self) -> bool {
        self.wants_dropped
    }

    fn bytes_needed(e: &Entry) -> usize {
        match &e.info {
            // full resolution: the whole file (LLTextureFetch::createRequest),
            // the size estimate would miss the last quality layers
            Some(_) if e.want == 0 => usize::MAX,
            // the start of the file did not decode: the same start again
            // would not either, its rest may be what it lacks
            _ if e.rejected > 0 => usize::MAX,
            Some(info) => aurora_assets::bytes_for_discard(info, e.want),
            // the map of a shape: the whole file too, whose first bytes alone
            // give none (`handed`) and would only cost one more round trip
            None if e.keep_pixels => usize::MAX,
            None => first_bytes(e.px_now().min(e.limit().map_or(f32::INFINITY, |side| side as f32))),
        }
    }

    fn url_for(&self, id: &Uuid, e: &Entry, viewer_asset: Option<&str>) -> Option<String> {
        match &e.source {
            TexSource::Bake { url } => Some(url.clone()),
            // The simulator is asked over UDP (`note_host_image`), never HTTP.
            TexSource::Host { .. } => None,
            TexSource::Asset => viewer_asset.map(|base| asset_url(base, "texture_id", id)),
        }
    }

    /// Host-bake requests gathered by the last `update`. `Some` when the list
    /// is non-empty, or when the previous frame had one, so a bake that
    /// dropped out is cancelled.
    pub fn take_host_wants(&mut self) -> Option<Vec<aurora_net::image_udp::Want>> {
        let wants = std::mem::take(&mut self.host_wants);
        let live = !wants.is_empty();
        let send = live || self.host_live;
        self.host_live = live;
        send.then_some(wants)
    }

    /// What the session says of a host bake.
    pub fn host_image_told(&mut self, told: HostImage) {
        let HostImage {
            id,
            region,
            generation,
            answer,
        } = told;
        match answer {
            HostAnswer::File(bytes) => self.note_host_image(id, region, generation, Some(bytes)),
            HostAnswer::Missing => self.note_host_image(id, region, generation, None),
            HostAnswer::Reopened => self.reopen_host_image(id, region, generation),
        }
    }

    /// A bake its simulator did not have (`note_host_image`), whose region
    /// is on another circuit now: asked again there.
    fn reopen_host_image(&mut self, id: Uuid, region: u64, generation: u64) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let asked = matches!(&e.source, TexSource::Host { region: current, .. } if *current == region);
        if !asked || e.host_generation != generation || !e.gone {
            return;
        }
        e.clear_failures();
        e.host_retry = true;
        Self::settle(&mut self.todo, &mut self.counts, id, e);
    }

    /// Bytes of a host bake, or `None` when the simulator does not have it.
    /// Missing is sticky: no ten-minute retry (that retry is the HTTP 404
    /// path). The bytes take the same decode path as a finished HTTP body.
    fn note_host_image(&mut self, id: Uuid, region: u64, generation: u64, bytes: Option<Vec<u8>>) {
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        let TexSource::Host { region: current, .. } = &e.source else {
            return;
        };
        if *current != region || e.host_generation != generation {
            return;
        }
        e.fetching = false;
        let mut unavailable = false;
        let mut dirty = false;
        match bytes {
            None => {
                let was = e.unavailable();
                e.gone = true;
                e.retry_at = None;
                e.failures = e.failures.max(1);
                unavailable = !was && e.unavailable();
                // (it may have left the list, its last wish being coarse)
                self.host_bakes.insert(id);
                // ImageNotInDatabase, or packets that never added up (the
                // session's own line says which)
                log::info!("texture {id} host bake missing: the simulator does not have it, or its packets never added up");
            }
            Some(bytes) => {
                // (the failure of a decode of what the cache held is not
                // this file's)
                self.load.fetched_bytes += bytes.len() as u64;
                self.load.replies += 1;
                e.source_changed();
                let old = std::mem::replace(&mut e.data, Arc::new(bytes));
                if let Ok(old) = Arc::try_unwrap(old)
                    && !old.is_empty()
                {
                    self.trash.push(old);
                }
                e.complete = true;
                if !e.refresh {
                    BakeWatch::notify(&mut self.bake_watch, &id);
                }
                e.gone = false;
                e.retry_at = None;
                e.failures = 0;
                e.last_error = None;
                e.error_logged = false;
                e.info = aurora_assets::j2k_info(&e.data);
                e.want_for_its_size();
                e.file_came();
                if !e.dirty_cache {
                    e.dirty_cache = true;
                    dirty = true;
                }
            }
        }
        Self::settle(&mut self.todo, &mut self.counts, id, e);
        if unavailable {
            self.unavailable.push(id);
        }
        if dirty {
            self.dirty.push(id);
        }
    }

    /// Drive fetches and decodes, for the textures that have work (`todo`):
    /// the others are not visited. While most of them have some (a region
    /// arriving), the table is walked in its own order instead, without a
    /// lookup each. A texture is visited at each frame while it waits for a
    /// retry delay, for the disk cache (its index, or a disk that has just
    /// stopped answering), for room in a memory that is short or for its
    /// upload.
    pub fn update(&mut self, jobs: &Jobs, fetcher: &Fetcher, viewer_asset: Option<&str>) {
        if !self.cache_writes.recovery_ready() {
            return;
        }
        self.update_legacy_bumps(jobs);
        self.waiting_reads.retain_mut(|batch| batch.revisit(&self.entries));
        self.can_fetch = viewer_asset.is_some();
        for key in self.dropped.drain(..) {
            fetcher.cancel(key);
        }
        for (key, priority) in self.moved.drain(..) {
            fetcher.reprioritise(key, priority);
        }
        let now = Instant::now();
        self.revisit_decodes(now);
        // first pictures of what nothing shows that this frame may make
        let mut spare = self.let_some_out(jobs);
        let mut one_more = move || {
            let left = spare > 0;
            spare -= usize::from(left);
            left
        };
        // the size on screen alone decides the level, as `recompute_wants`
        // would have it
        let by_size = !self.full_resolution && self.pressure.step() == 0 && !self.wants_dropped;
        // a memory that is short has no room now for any finer picture
        let no_room = self.share.as_ref().is_some_and(Share::full);
        let mode = todo_mode();
        if mode == TodoMode::Check {
            self.checks = self.checks.wrapping_add(1);
            // (a thirtieth of the frames: the check walks every texture)
            if self.checks.is_multiple_of(30) {
                self.verify();
            }
        }
        let TextureStreamer {
            entries,
            share,
            bake_watch,
            by_fetch_key,
            next_key,
            cache_dir,
            decodes,
            max_decodes,
            shop,
            unfiled,
            awaited,
            finished,
            coming,
            silent,
            hope,
            staging,
            meter,
            load,
            uploads,
            bc7,
            uses_pack,
            ui_wanted,
            demo_source,
            adaptive,
            foreground,
            reserve,
            scene_priority,
            full_resolution,
            todo,
            unseen,
            counts,
            dirty,
            missing,
            forgotten,
            cache_writes,
            asset_epoch,
            trash,
            legacy_bump_entries,
            host_wants,
            host_bakes,
            ..
        } = self;
        let bc7 = *bc7;
        let pack = cache_writes.pack.clone().filter(|_| *uses_pack);
        let shop = &*shop.get_or_insert_with(|| {
            let (shop, results) = Shop::new(jobs, meter);
            shop.stage_in(staging.as_ref());
            // (not those of a test for the other tests)
            if !cfg!(test) {
                shop.help_others();
            }
            *finished = Some(results);
            shop
        });
        // As soon as the disk answers, what waits for it is read. (Only while
        // something may wait: past that, one that answers but is too slow for
        // each read would have them all start again for ever.)
        let hopes = silent.is_some() && hope.is_some_and(|until| now < until);
        if hopes && pack.as_ref().is_some_and(|pack| shop.disk_answers(pack)) {
            log::info!("textures: the disk of the cache answers again");
            *silent = None;
        }
        let silent = silent.is_some_and(|until| now < until);
        fetcher.tap(|| {
            let shop = shop.clone();
            Box::new(Reception(shop))
        });
        for id in std::mem::take(&mut *missing.asked.lock()) {
            if let Some(e) = entries.get_mut(&id) {
                e.original = true;
                e.file_came();
                Self::settle(todo, counts, id, e);
            }
        }
        cache_writes.retire_invalidations_with(|id| {
            BakeWatch::notify(bake_watch, id);
            // (what the disk took of it meanwhile is still to be confirmed)
            if let Some(e) = entries.get_mut(id).filter(|e| !e.data.is_empty() && !e.dirty_cache) {
                e.dirty_cache = true;
                dirty.push(*id);
            }
        });
        // files to read on the disk, queued in one go
        let mut cache_reads = Vec::new();
        // what the workers are to decode, of its record or of its file
        let mut to_decode = ToDecode {
            now,
            bc7,
            waiting: shop.queue.cost(),
            workers: jobs.workers(),
            new: Vec::new(),
        };
        let moment = shop.moment();
        // what a teleport asked for and the disk does not have
        let mut given_up = Vec::new();
        while let Some((_, key)) = awaited.pop_front_if(|(due, _)| *due <= now) {
            unfiled.extend(shop.show_held(key));
        }
        {
            let mut visit = |id: Uuid, e: &mut Entry| {
                // Derived normals have no network or disk-cache identity.
                if legacy_bump_entries.contains_key(&id) {
                    return;
                }
                if e.refresh {
                    // (listed only once nothing of it is under way)
                    if e.busy() {
                        return;
                    }
                    if let Ok(old) = Arc::try_unwrap(e.forget(next_asset_epoch(asset_epoch)))
                        && !old.is_empty()
                    {
                        trash.push(old);
                    }
                    if std::mem::take(&mut e.other_grid) {
                        e.cache_state = 0;
                    } else {
                        forgotten.push((id, cache_writes.forget(id)));
                    }
                    if matches!(e.source, TexSource::Host { .. }) {
                        host_bakes.insert(id);
                    }
                }
                if e.refs == 0 {
                    return;
                }
                if e.retry_at.is_some_and(|t| now < t) {
                    return;
                }
                if *scene_priority {
                    e.update_priority(true, now);
                }
                // 1. disk cache
                if e.cache_state == 0 {
                    if e.seen_px <= 0.0 {
                        e.set_loading_limit(adaptive.limit_for(&id).filter(|_| !*full_resolution && !ui_wanted.contains(&id)));
                        if !*full_resolution && !ui_wanted.contains(&id) {
                            e.apply_recovery(foreground.stage, *reserve > 0);
                        }
                    }
                    e.want_before_the_first_pass();
                    trace::mark(trace::Step::Known, &id, e.want, 0);
                    e.cache_state = 3;
                }
                // (before looking at the data, which is behind a pointer: most
                // textures stop here, every frame; those whose picture waits
                // for its turn to the GPU too)
                let wants_file = e.wants_original();
                let wants_picture = e.needs_decode(e.want) && (e.needs_sculpt_pixels(e.want) || !uploads.covers(&id, e.epoch, e.want));
                if e.busy() || !(wants_picture || wants_file) {
                    return;
                }
                // (the next frame looks again)
                if no_room && !wants_file && e.waits_for_room(e.want) {
                    return;
                }
                // It may have been acquired again while its old files are
                // still being removed. Go straight to the network.
                let guard = cache_writes.invalidating.get(&id);
                let unread = cache_writes.bypass_reads || guard.is_some_and(|p| p.refreshing());
                if unread {
                    e.cache_state = 2;
                }
                let rejected = guard.map_or(&[][..], |p| p.recovered.as_slice());
                let asked = pack.as_ref().filter(|_| wants_picture && !unread);
                let kept = match asked.map(|pack| texture_pack::ask(pack, &id, rejected)) {
                    Some(Ok(kept)) => kept,
                    Some(Err(NotYet)) => return,
                    None => None,
                };
                if wants_picture {
                    // (one that a silent disk has is not at hand, see `there` below)
                    let at_hand = kept.as_ref().filter(|kept| !silent || kept.in_memory());
                    e.kept = at_hand.map(|kept| kept.head.finest);
                }
                let last = wants_picture && e.unseen();
                e.waits &= last;
                let mut shows = false;
                if let Some(kept) = kept {
                    let head = kept.head;
                    e.keep_rgba |= head.harmed;
                    if e.info.is_none() {
                        e.info = Some(head.info);
                        if e.loading_limit.is_some() || by_size {
                            e.want_for_its_size();
                        }
                    }
                    // A record of a coarser level than the one wanted is worth
                    // its picture as long as nothing is shown. (Not to what
                    // takes the pixels once, for a shape.) Nor does a coarser
                    // one than the picture shown take its place, however
                    // blurred that is: only its file makes it better. (Before a
                    // teleport, which has no file fetched, a finer one does.)
                    let want = match e.decoded {
                        Some(shown) if !e.needs_sculpt_pixels(e.want) => shown.min(e.want),
                        _ => e.want,
                    };
                    let (serves, level) = (head.finest <= want, head.level(want));
                    // The disk does not answer. What it has all that is wanted
                    // of waits for it a moment, unless some of its file is here
                    // already. The network does better for the others, and for
                    // that one too past that moment.
                    let there = !silent || kept.in_memory();
                    if !there && hopes && serves && e.data.is_empty() {
                        return;
                    }
                    let finer = e.decoded.is_none_or(|shown| e.hold.is_some() && level < shown);
                    shows = there && (serves || (finer && !e.keep_pixels && !uploads.covers(&id, e.epoch, level)));
                    if shows && last && !one_more() {
                        return Self::wait(unseen, load, id, e);
                    }
                    if shows {
                        // (a level that its file is to make finer is not worth
                        // two pictures)
                        let grey = Grey {
                            is: e.decoded.is_none() && !uploads.hold(&id, e.epoch),
                            may_be_small: serves,
                        };
                        to_decode.push(id, e, grey, Picture::finished(level), Some(&head.info), Some(kept));
                    }
                    // (one decode of it at a time)
                    if shows && (serves || !e.data.is_empty()) {
                        return;
                    }
                }
                if silent && e.cache_state == 3 {
                    e.cache_state = 2;
                    load.cache_misses += 1;
                }
                if e.cache_state == 3 {
                    // A texture that the disk cache is known not to hold goes
                    // straight to the network. (Before its size on screen is
                    // known it takes the usual way, whose frame or two let the
                    // size come before the first request.)
                    let in_pack = pack.as_ref().is_some_and(|pack| texture_pack::may_have_file(pack, &id));
                    if in_pack && last {
                        if !one_more() {
                            return Self::wait(unseen, load, id, e);
                        }
                        // (nor does it wait once its file is read)
                        e.let_out = true;
                    }
                    let too_early = e.px_now() <= 0.0 && e.hold.is_none();
                    if in_pack || too_early || !crate::cache::lacks(cache_dir, "tex", &id, &["j2c", "part"]) {
                        e.cache_state = 1;
                        cache_reads.push(CacheRead::new(id, e));
                        return;
                    }
                    e.cache_state = 2;
                    load.cache_misses += 1;
                }
                if let Some(source) = demo_source.filter(|s| e.data.is_empty() && (s.has)(&id)) {
                    // (its first texels come from the scenario)
                    if wants_picture && e.decoded.is_some() && *decodes < *max_decodes {
                        (e.decoding, e.making) = (true, e.want);
                        *decodes += 1;
                        let (want, pool) = (e.want, staging.clone());
                        jobs.spawn_texture_or(
                            move || {
                                texture_result(
                                    id,
                                    want,
                                    (source.texels)(&id, want),
                                    (AlphaKind::Opaque, false),
                                    None,
                                    pool.as_deref(),
                                )
                            },
                            move || JobResult::TextureFailed { id, rejection: None },
                        );
                    }
                    return;
                }
                let after_failure = e.info.is_some()
                    && e.decoded.is_none()
                    && !e.data.is_empty()
                    && (e.failures > 0 || e.decode_attempt == DecodeAttempt::Retry);
                // (after a failure, the usual rule: whatever the bytes give)
                let early = (wants_picture && !after_failure && e.may_show_early(ui_wanted.contains(&id)))
                    .then(|| e.held())
                    .flatten();
                let needed = early.as_ref().map_or_else(|| Self::bytes_needed(e), |held| held.needed(e.want));
                let have_enough = !e.data.is_empty() && (e.complete || e.data.len() >= needed);
                // First pixels in one round trip: what the first reply holds
                // is decoded while the range of the wanted level is asked
                // for, instead of showing nothing until that second reply
                // (as Firestorm does). One more decode, of a small level by
                // the usual rule, of the size wanted by ours.
                let first_pixels = !have_enough && !after_failure && early.is_none() && e.holds_first_pixels(needed);
                // (what nothing shows has none of a part of its file: the rest
                // of what it needs is asked for all the same)
                let waits = last && !((have_enough || after_failure) && one_more());
                if have_enough || after_failure || first_pixels || early.is_some() {
                    'decode: {
                        if !wants_picture || waits {
                            break 'decode;
                        }
                        let picture = match &early {
                            Some(held) => {
                                // (as late as can be when nobody may ask for it)
                                let comes = (viewer_asset.is_some() && !e.only_held()) || e.source.is_bake();
                                let (late, rests) = (moment.late || !comes, moment.rests || !comes);
                                held.next(e.want, e.shown(), Moment { late, rests, ..moment })
                            }
                            // Decode at the best level the data allows.
                            None => {
                                let mut picture = e.usual_picture();
                                // (that rule ends a lossless file with a quarter
                                // of the bytes that the early one asks for: the
                                // others still come, once this picture is shown)
                                if after_failure
                                    && e.may_show_early(ui_wanted.contains(&id))
                                    && e.info.is_some_and(|info| !early::enough(&info, &e.data, e.complete, picture.level))
                                {
                                    picture.from = e.data.len();
                                }
                                e.needs_decode(picture.level).then_some(picture)
                            }
                        };
                        let Some(picture) = picture else { break 'decode };
                        // That level, or a finer one, is already decoded and waits
                        // for its turn to the GPU (`decoded` only follows once it is
                        // sent).
                        if !e.needs_sculpt_pixels(picture.level) && uploads.covers_picture(&id, e.epoch, picture) {
                            break 'decode;
                        }
                        let grey = Grey {
                            is: e.decoded.is_none() && !uploads.hold(&id, e.epoch),
                            may_be_small: !after_failure,
                        };
                        to_decode.push(id, e, grey, picture, e.info.as_ref(), None);
                    }
                    if after_failure || (have_enough && !wants_file) {
                        if waits {
                            Self::wait(unseen, load, id, e);
                        }
                        return;
                    }
                }
                let needed = if wants_file { usize::MAX } else { needed };
                let gives_a_picture = early.is_some();
                // A teleport has nothing downloaded: it makes do with what the
                // disk has, or does without the texture.
                if e.hold.is_some() && !wants_file {
                    let filed = to_decode.new.last().filter(|new| new.id == id);
                    let filed = filed.map(|new| new.picture.level).or_else(|| uploads.level(&id, e.epoch));
                    let asks_less = match filed.into_iter().chain(e.decoded).min() {
                        Some(level) => e.hold_at(level),
                        None => {
                            given_up.push(id);
                            true
                        }
                    };
                    if asks_less {
                        e.want = e.want.max(e.level_for(e.px_now()));
                    }
                    if asks_less || e.only_held() {
                        return;
                    }
                }
                // 2. fetch more
                // LLVOAvatar::getBakedTextureImage (Firestorm, llvoavatar.cpp): no
                // appearance URL, so the bake is RequestImage to the object
                // host, not ViewerAsset. fetching stays false: a host bake's
                // priority is sent again as the view changes (`host_want`).
                if matches!(e.source, TexSource::Host { .. }) {
                    if !e.gone && !e.complete {
                        e.host_asked = true;
                        host_bakes.insert(id);
                    }
                    return;
                }
                let Some(url) = (match &e.source {
                    TexSource::Bake { url } => Some(url.clone()),
                    TexSource::Host { .. } => None,
                    TexSource::Asset => viewer_asset.map(|base| asset_url(base, "texture_id", &id)),
                }) else {
                    return;
                };
                let range = next_range(e.data.len(), needed);
                let key = FETCH_KIND_TEXTURE | *next_key;
                *next_key += 1;
                e.fetch_key = key;
                e.fetching = true;
                if e.decoded.is_none() && e.data.is_empty() && e.asked_at.is_none() && !shows {
                    e.asked_at = Some(now);
                    load.first_blind += u64::from(e.px_now() <= 0.0);
                }
                let (lane, priority) = Self::rank(e, now);
                e.sent = priority;
                by_fetch_key.insert(key, id);
                trace::mark(trace::Step::Asked, &id, e.want, key);
                let view = e.view.take().unwrap_or_else(|| Arc::new(View::of(e)));
                e.view = Some(view.clone());
                shop.expect(
                    key,
                    Ticket {
                        id,
                        epoch: e.epoch,
                        asked: now,
                        held: e.data.clone(),
                        info: e.info,
                        view,
                        keep_pixels: e.keep_pixels,
                        early: e.may_show_early(ui_wanted.contains(&id)),
                        bc7: bc7 && !e.keep_rgba,
                        harmed: e.keep_rgba,
                        nonblocking_rgba: e.stage_rgba_without_waiting(jobs.workers()),
                        cache: pack.clone().filter(|_| guard.is_none()),
                        way: Default::default(),
                    },
                );
                if gives_a_picture {
                    awaited.push_back((now + LATE, key));
                }
                fetcher.request(FetchRequest {
                    key,
                    url,
                    range: Some(range),
                    priority,
                    lane,
                    accept: "image/x-j2c",
                });
            };
            let walk_all = mode == TodoMode::Walk;
            let mut listed = std::mem::take(todo);
            if walk_all || listed.len() * 2 > entries.len() {
                listed.clear();
                for (&id, e) in entries.iter_mut() {
                    if !(walk_all || e.queued) {
                        continue;
                    }
                    e.queued = false;
                    visit(id, e);
                    Self::settle(todo, counts, id, e);
                }
            } else {
                for id in listed.drain(..) {
                    let Some(e) = entries.get_mut(&id) else {
                        continue;
                    };
                    e.queued = false;
                    visit(id, e);
                    Self::settle(todo, counts, id, e);
                }
            }
            // (the emptied list keeps its room when nothing was listed again)
            if todo.is_empty() {
                *todo = listed;
            }
        }
        for id in host_bakes.iter() {
            host_wants.extend(entries.get_mut(id).and_then(|e| e.host_want(*id)));
        }
        // (those that show the most first have the room of a memory that is
        // short)
        if share.as_ref().is_some_and(|share| share.cut() > f32::NEG_INFINITY) {
            to_decode.new.sort_unstable_by_key(|new| std::cmp::Reverse(new.turn));
        }
        // (and those that a frame could not file)
        let mut filed = std::mem::take(unfiled);
        for decode in to_decode.new {
            let NewDecode {
                turn,
                id,
                picture,
                small,
                kept,
            } = decode;
            let Some(e) = entries.get_mut(&id) else {
                continue;
            };
            let discard = picture.level;
            // (it is listed still: the next frame asks again)
            if share.as_mut().is_some_and(|share| !e.has_room(share, discard, bc7)) {
                continue;
            }
            // (the page of the layer that it will take, if it takes one, is made
            // meanwhile: `expect_pages`)
            let chain = kept.as_ref().map(|kept| kept.head.chain(discard, bc7));
            if let Some(chain) = chain.filter(|&chain| e.takes_layer(chain)) {
                *coming.entry(chain).or_default() += 1;
            }
            (e.decoding, e.making) = (true, discard);
            e.filed = 0;
            *decodes += 1;
            load.again += u64::from(e.decoded.is_some());
            load.small += u64::from(small);
            let info = kept.as_ref().map_or(e.info, |kept| Some(kept.head.info));
            // (the record of a picture made small first is that of the next one)
            let cache = e
                .info
                .filter(|_| kept.is_none() && !small && !cache_writes.invalidating.contains_key(&id))
                .filter(|info| early::enough(info, &e.data, e.complete, discard))
                .zip(pack.clone());
            let retry = (kept.is_none() && e.decode_attempt == DecodeAttempt::Retry).then(|| cache_dir.clone());
            let source = kept.map_or_else(|| DecodeSource::File(e.data.clone()), DecodeSource::Record);
            let job = DecodeJob {
                id,
                discard,
                from: picture.from,
                keep_pixels: e.keep_pixels,
                bc7: bc7 && !e.keep_rgba,
                harmed: e.keep_rgba,
                nonblocking_rgba: e.stage_rgba_without_waiting(jobs.workers()),
                cache,
            };
            trace::mark(trace::Step::Queued, &id, discard, source.held() as u64);
            filed.push(Filed {
                turn,
                id,
                level: discard,
                bytes: staging_bytes(info.as_ref(), discard, job.bc7),
                on_disk: matches!(source, DecodeSource::Record(_)),
                work: DecodeWork {
                    job,
                    source,
                    epoch: e.epoch,
                    retry,
                    number: 0,
                    way: None,
                },
            });
            Self::settle(todo, counts, id, e);
        }
        *unfiled = shop.file_soon(filed);
        let (dir, shop) = (cache_dir.clone(), shop.clone());
        if !cache_writes.invalidating.is_empty() {
            for read in &mut cache_reads {
                read.rejected = cache_writes.invalidating.get(&read.id).cloned();
            }
        }
        let read = move |request: CacheRead| {
            // A failed read is a cache miss. The texture is downloaded.
            let result = super::jobs::caught(|| read_job(&dir, pack.as_deref(), &request)).unwrap_or(JobResult::TextureCache {
                id: request.id,
                data: None,
                complete: false,
            });
            // (with the decodes: one read while this frame is prepared is
            // decoded from the next one on)
            shop.finish(result);
            JobResult::Done
        };
        if CacheRead::prioritize(&mut cache_reads) {
            self.waiting_reads.push(WaitingReads::submit(jobs, cache_reads, read));
        } else {
            let mut advanced = 0;
            for batch in &self.waiting_reads {
                if !cache_reads.get(advanced).is_some_and(|r| r.ordinary && r.pixels > 0.0) {
                    break;
                }
                advanced += batch.advance(&mut cache_reads[advanced..], &self.entries);
            }
            if advanced > 0 {
                log::debug!("texture read order: advanced {advanced} of {} new requests", cache_reads.len());
            }
            jobs.spawn_many(cache_reads, read);
        }
        if !forgotten.is_empty() {
            log::info!("refreshing {} textures: downloaded again", forgotten.len());
            cache_writes.queue(jobs, cache_dir, forgotten.drain(..));
        }
        for id in given_up {
            self.unhold(&id);
        }
        self.stats.total = self.entries.len();
        let Counts {
            loaded,
            fetching,
            failing,
            reading,
        } = self.counts;
        self.stats.loaded = loaded;
        self.stats.fetching = fetching;
        self.stats.failing = failing;
        self.stats.listed = self.todo.len();
        self.stats.decoding = self.decodes;
        self.stats.pending_upload = self.uploads.len();
        let _ = Self::url_for;
        let busy = reading > 0 || fetching > 0 || self.decodes > 0 || self.uploads.len() > 0;
        // (totals: the main thread's counters and what the jobs have spent so far)
        let (counted, meter) = (self.load, &self.meter);
        let totals = || {
            let mut totals = counted;
            meter.read_into(&mut totals);
            totals
        };
        if let Some(r) = self.watch.step(now, busy, totals) {
            log::info!("{}", r.added.describe(r.took, !r.done, (loaded, self.entries.len())));
        }
    }

    /// Begin limiting requests as soon as the destination is known, even
    /// if its objects arrive before AgentMovementComplete.
    pub fn start_arrival(&mut self) {
        self.adaptive.arrive(Instant::now());
    }

    /// Arrival in a region (login, teleport, crossing by teleport): the
    /// loading episode under way ends there, so the next `texture load:`
    /// line counts the new region alone.
    pub fn mark_arrival(&mut self) {
        self.start_arrival();
        let (counted, meter) = (self.load, &self.meter);
        let totals = || {
            let mut totals = counted;
            meter.read_into(&mut totals);
            totals
        };
        if let Some(r) = self.watch.cut(Instant::now(), totals) {
            log::info!(
                "{} (cut by an arrival)",
                r.added.describe(r.took, false, (self.stats.loaded, self.stats.total))
            );
        }
    }

    pub fn on_fetch(&mut self, r: FetchResult) {
        let Some(id) = self.by_fetch_key.remove(&r.key) else {
            return;
        };
        let Some(e) = self.entries.get_mut(&id) else {
            return;
        };
        e.fetching = false;
        e.fetch_key = 0;
        e.cancelled = false;
        if r.cancelled {
            // (never sent: asked again if it is used again, from the bytes
            // it holds)
            Self::settle(&mut self.todo, &mut self.counts, id, e);
            return;
        }
        if let Ok(bytes) = &r.data {
            self.load.fetched_bytes += bytes.len() as u64;
            self.load.replies += 1;
            trace::mark(trace::Step::Taken, &id, e.want, bytes.len() as u64);
        }
        // LLTextureFetchWorker::callbackHttpGet / WAIT_HTTP_REQ: a 200 is the
        // whole asset, a 206 continues our data, a 416 completes it.
        let outcome = match r.data {
            Ok(bytes) if bytes.is_empty() => {
                if r.complete && !e.data.is_empty() {
                    e.complete = true;
                    Ok(())
                } else {
                    Err(format!("status {} with no data", r.status))
                }
            }
            Ok(bytes) if r.status != 206 => {
                // (what it replaces is freed off this thread, as the body
                // of a merged reply below)
                e.source_changed();
                e.info = None;
                let old = std::mem::replace(&mut e.data, Arc::new(bytes));
                if let Ok(old) = Arc::try_unwrap(old)
                    && !old.is_empty()
                {
                    self.trash.push(old);
                }
                e.complete = true;
                Ok(())
            }
            Ok(bytes) => {
                let before = e.data.len();
                let merged = merge_reply(Arc::make_mut(&mut e.data), r.offset, &bytes);
                let len = bytes.len();
                self.trash.push(bytes);
                if merged {
                    if e.data.len() != before {
                        e.source_changed();
                    }
                    e.complete |= r.complete;
                    Ok(())
                } else {
                    Err(format!(
                        "status 206 at byte {} ({len} bytes) does not continue our {} bytes",
                        r.offset,
                        e.data.len()
                    ))
                }
            }
            Err(err) => Err(err),
        };
        match outcome {
            Ok(()) => {
                if !e.refresh {
                    BakeWatch::notify(&mut self.bake_watch, &id);
                }
                if e.info.is_none() {
                    e.info = aurora_assets::j2k_info(&e.data);
                    e.want_for_its_size();
                }
                e.file_came();
                e.failures = 0;
                if !e.dirty_cache {
                    e.dirty_cache = true;
                    self.dirty.push(id);
                }
                e.last_error = None;
                e.error_logged = false;
                e.gone = false;
            }
            Err(err) => {
                let was_unavailable = e.unavailable();
                e.failures += 1;
                let backoff = 2u64.pow(e.failures.min(6));
                e.retry_at = Some(Instant::now() + Duration::from_secs(backoff));
                // the asset CDN answers 403 for a missing asset (S3);
                // LLTextureFetchWorker gives up on it as on any failed GET
                // (WAIT_HTTP_REQ, "Fail harder")
                e.gone = aurora_net::fetch::asset_missing(r.status);
                if e.gone {
                    e.retry_at = Some(Instant::now() + Duration::from_secs(600));
                }
                if !was_unavailable && e.unavailable() {
                    self.unavailable.push(id);
                }
                let source = match e.source {
                    TexSource::Bake { .. } => " (bake service)",
                    TexSource::Host { .. } => " (host bake)",
                    TexSource::Asset => "",
                };
                if e.error_logged {
                    log::debug!("texture {id} fetch failed{source}: {err} (failure {})", e.failures);
                } else {
                    e.error_logged = true;
                    log::info!("texture {id} fetch failed{source}: {err}");
                }
                e.last_error = Some(err);
                // Another viewer may have replaced a rejected source
                // since our miss. Check once at the next network retry.
                if e.data.is_empty() && !e.decoding && self.cache_writes.invalidating.get(&id).is_some_and(|p| !p.refreshing()) {
                    e.cache_state = 0;
                }
            }
        }
        Self::settle(&mut self.todo, &mut self.counts, id, e);
    }

    /// The texture disk cache since the start: JPEG 2000 data found and
    /// missed, and pictures made from a record of the pack.
    pub fn cache_counts(&self) -> [u64; 3] {
        [self.load.cache_hits, self.load.cache_misses, self.meter.kept()]
    }

    pub fn on_job(&mut self, r: JobResult) {
        match r {
            JobResult::TextureGrows(grows) => self.on_growth(*grows),
            JobResult::TextureArrived(arrived) => self.on_arrival(*arrived),
            JobResult::TextureReply(reply) => self.on_fetch(*reply),
            JobResult::TextureMade { id, epoch, made } => {
                if self.entries.get(&id).is_some_and(|e| e.epoch != epoch) {
                    // (a refresh has forgotten what it was made from, and
                    // the entry knows nothing of this decode)
                    self.decodes = self.decodes.saturating_sub(1);
                    return;
                }
                self.on_job(*made);
            }
            JobResult::TextureLost { id, why } => {
                self.decodes = self.decodes.saturating_sub(1);
                if why == Missed::Silence {
                    let now = Instant::now();
                    if self.silent.is_none_or(|until| until <= now) {
                        log::warn!("textures: the disk of the cache does not answer, they come from the network meanwhile");
                    }
                    if self.hope.is_none_or(|until| until + HOPE_EACH <= now) {
                        self.hope = Some(now + HOPE);
                    }
                    self.silent = Some(now + SILENCE);
                }
                if let Some(e) = self.entries.get_mut(&id) {
                    e.decode_over();
                    // (that says nothing of its file)
                    if e.decode_attempt == DecodeAttempt::Superseded {
                        e.decode_attempt = DecodeAttempt::First;
                    }
                    e.kept = None;
                    Self::settle(&mut self.todo, &mut self.counts, id, e);
                }
            }
            JobResult::TextureCache { id, data, complete } => {
                if data.is_some() {
                    self.load.cache_hits += 1;
                } else {
                    self.load.cache_misses += 1;
                }
                if let Some(e) = self.entries.get_mut(&id) {
                    e.cache_state = 2;
                    if let Some(d) = data
                        && d.len() > e.data.len()
                    {
                        e.info = aurora_assets::j2k_info(&d);
                        e.source_changed();
                        e.data = Arc::new(d);
                        e.complete = complete;
                        e.stored = false;
                        e.file_came();
                        self.idle.push((Instant::now() + RESTS, id));
                        if !e.refresh {
                            BakeWatch::notify(&mut self.bake_watch, &id);
                        }
                        if e.last_error.take().is_some() {
                            e.failures = 0;
                            e.retry_at = None;
                            e.gone = false;
                            e.error_logged = false;
                        }
                        e.want_for_its_size();
                    }
                    Self::settle(&mut self.todo, &mut self.counts, id, e);
                }
            }
            JobResult::Texture {
                id,
                discard,
                from,
                mips,
                staged,
                alpha,
                alpha_channel,
                pick_mask,
                sculpt,
            } => {
                self.decodes = self.decodes.saturating_sub(1);
                trace::mark(trace::Step::Picked, &id, discard, 0);
                // staged in the pool of a GPU device lost since (`gpu_reset`):
                // decoded again into the new one
                let stale = staged
                    .as_ref()
                    .is_some_and(|s| self.staging.as_ref().is_none_or(|pool| !s.data.is_from(pool)));
                let Some(e) = self.entries.get_mut(&id) else {
                    return;
                };
                e.decode_over();
                e.decode_attempt = DecodeAttempt::First;
                if stale {
                    Self::settle(&mut self.todo, &mut self.counts, id, e);
                    return;
                }
                // (a picture of a part of the file says nothing of its rest)
                if from == FINISHED && discard <= e.want {
                    e.rejected = 0;
                }
                // (a map of the grid left would shape the sculpts of this one)
                match sculpt.filter(|_| !e.other_grid) {
                    Some((map, true)) => {
                        (e.sculpt, e.sculpt_part, e.sculpt_made) = (Some(map), None, true);
                        self.generation += 1;
                    }
                    Some((part, false)) if !e.sculpt_made => {
                        self.sculpt_parts += 1;
                        e.sculpt_part = Some((self.sculpt_parts, part));
                    }
                    _ => {}
                }
                let original_pixels = e.capped(e.need_px.max(e.waited_px)).max(e.fixed_px);
                let pixels = if self.scene_priority {
                    e.priority_pixels(original_pixels, Instant::now())
                } else {
                    original_pixels
                };
                self.uploads.push(
                    PendingUpload {
                        id,
                        discard,
                        from,
                        staged,
                        mips,
                        alpha,
                        alpha_channel,
                        pick_mask,
                        turn: Turn::default(),
                        original_pixels,
                        epoch: e.epoch,
                        derived: self.legacy_bump_entries.contains_key(&id),
                        #[cfg(test)]
                        held: false,
                    },
                    Turn {
                        ahead: e.ahead(),
                        first: e.decoded.is_none() && !e.only_held(),
                        pixels,
                        ..Default::default()
                    },
                );
                self.uploads.recount(&id, Some(e));
                Self::settle(&mut self.todo, &mut self.counts, id, e);
            }
            JobResult::TextureFailed { id, rejection } => {
                self.decodes = self.decodes.saturating_sub(1);
                if let Some(e) = self.entries.get_mut(&id) {
                    e.decode_over();
                    if e.decode_attempt == DecodeAttempt::Superseded || e.other_grid {
                        // The failed result belongs to an older prefix, or to
                        // the file of the grid left (nothing to remove here).
                        // Do not make the new source wait for its retry.
                        e.decode_attempt = DecodeAttempt::First;
                        Self::settle(&mut self.todo, &mut self.counts, id, e);
                        return;
                    }
                    let was_unavailable = e.unavailable();
                    e.failures += 1;
                    let mut wait = Duration::from_secs(2u64.pow(e.failures.min(6)));
                    // Corrupt cached data: drop it and refetch.
                    if let Some(record) = rejection {
                        // Once only: what the server sends then does not
                        // decode either, and it is given up as a missing
                        // asset (LLTextureFetchWorker::doWork,
                        // DECODE_IMAGE_UPDATE, Second Life viewer, retries
                        // the cached file alone). The start of a file proves
                        // nothing, whether its rest was not asked for or
                        // could not be downloaded: the whole file is next.
                        if !e.complete {
                            e.rejected = e.rejected.max(1);
                        } else if e.last_error.is_none() {
                            e.rejected = e.rejected.saturating_add(1);
                            if e.rejected > 1 {
                                if e.rejected == 2 {
                                    log::info!("texture {id}: what the server sends does not decode");
                                }
                                // (a coarser level already shown stays, and
                                // who waits for more of it is told)
                                e.gone = true;
                                wait = Duration::from_secs(600);
                            }
                        }
                        e.decode_attempt = DecodeAttempt::First;
                        e.data = Arc::default();
                        e.complete = false;
                        if matches!(e.source, TexSource::Host { .. }) {
                            self.host_bakes.insert(id);
                            e.host_retry = true;
                        }
                        e.info = None;
                        e.dirty_cache = false;
                        e.kept = None;
                        e.keep_rgba = false;
                        let change = self.cache_writes.reject(id, record);
                        self.forgotten.push((id, change));
                    } else if !e.data.is_empty() {
                        e.decode_attempt = DecodeAttempt::Retry;
                    }
                    if !was_unavailable && e.unavailable() {
                        self.unavailable.push(id);
                    }
                    e.retry_at = Some(Instant::now() + wait);
                    Self::settle(&mut self.todo, &mut self.counts, id, e);
                }
            }
            _ => {}
        }
    }

    /// AURORA_DEMO_TEXTURES: the stress textures arrive as decoded jobs, a
    /// low-resolution level first then the full one, so they take the
    /// streaming path of grid textures (placeholder, then upgrades).
    pub fn install_demo_stress(&mut self, renderer: &mut Renderer, textures: impl Iterator<Item = u32>) {
        for i in textures {
            let _ = self.acquire(renderer, crate::demo::stress_texture(i), TexSource::Asset);
            self.feed_demo_stress(i);
        }
    }

    /// AURORA_DEMO_TEXTURES with a full table (AURORA_TEXTURE_SLOTS): the
    /// stress textures given a slot again (`give_slots`) have no data to
    /// load from; their texels come again, as a download would bring them.
    pub fn refeed_demo_stress(&mut self, textures: impl Iterator<Item = u32>) {
        for i in textures {
            if self.demo_needs_data(&crate::demo::stress_texture(i)) {
                self.feed_demo_stress(i);
            }
        }
    }

    /// AURORA_DEMO_TEXTURES with AURORA_GPU_OOM: the stress textures whose
    /// upload waits for video memory (`memory_waits`) have no data to
    /// decode again, unlike a grid texture; once their wait is over their
    /// texels come again, as a download would bring them. So does the
    /// animesh demo's texture (`feed_demo_animesh`).
    pub fn refeed_demo_memory_waits(&mut self) {
        let now = Instant::now();
        let ids: Vec<Uuid> = self
            .memory_waits
            .ids()
            .copied()
            .filter(|id| self.demo_needs_data(id) && self.entries.get(id).is_some_and(|e| e.retry_at.is_none_or(|t| now >= t)))
            .collect();
        for id in ids {
            if let Some(i) = crate::demo::stress_index(&id) {
                self.feed_demo_stress(i);
            } else if id == crate::demo::ANIMESH_TEXTURE {
                self.feed_demo_animesh();
            }
        }
    }

    fn feed_demo_stress(&mut self, i: u32) {
        let id = crate::demo::stress_texture(i);
        for discard in [2, 0] {
            let mips = crate::demo::stress_texture_mips(i, discard);
            // staged without waiting: this runs on the main thread, which
            // never waits for the pool. While the texture pages are refused
            // (AURORA_GPU_OOM), the uploads waiting for them hold the whole
            // pool, and a refeed of the set waited 100 ms per texture,
            // minutes without a frame. Not staged, it is written directly.
            let staged = self.staging.as_deref().and_then(|pool| StagedTexture::try_new(pool, &mips));
            let mut result = texture_result(id, discard as u8, mips, (AlphaKind::Opaque, false), None, None);
            if let (Some(texture), JobResult::Texture { mips, staged: slot, .. }) = (staged, &mut result) {
                // as texture_result keeps them once staged
                mips.retain(|m| m.0.max(m.1) <= 256);
                *slot = Some(texture);
            }
            self.on_job(result);
        }
    }

    /// AURORA_DEMO_ANIMESH: the animesh's texture (`demo::animesh_texture`)
    /// arrives, as a download would bring it; it has no data to load again
    /// from, so it is fed again when sent again (`send_again`).
    pub fn feed_demo_animesh(&mut self) {
        let rgba = crate::demo::animesh_texture();
        self.on_job(JobResult::Texture {
            id: crate::demo::ANIMESH_TEXTURE,
            discard: 0,
            from: FINISHED,
            pick_mask: PickMask::from_rgba(32, 32, &rgba),
            mips: vec![(32, 32, rgba)],
            staged: None,
            alpha: AlphaKind::Blend,
            alpha_channel: true,
            sculpt: None,
        });
    }

    /// AURORA_DEMO_STREAM with `j2k=`: the texture is in use, the disk
    /// cache was looked up and it has no JPEG 2000 data (nothing there, or a
    /// record that does not hold the level wanted): on the grid, a download
    /// would start; the scenario brings the file instead.
    pub fn demo_needs_data(&self, id: &Uuid) -> bool {
        self.entries
            .get(id)
            .is_some_and(|e| e.refs > 0 && e.cache_state == 2 && e.data.is_empty() && !e.decoding)
    }

    /// Weight in the streamer's priority order, and whether the GPU has
    /// any level and the requested level. Only for the offline stream log.
    pub fn demo_progress(&self, id: &Uuid) -> Option<(f32, bool, bool)> {
        let e = self.entries.get(id)?;
        let pixels = e.px_now();
        let done = e.decoded.is_some_and(|level| level <= e.want) && !e.provisional(e.want);
        (pixels > 0.0).then_some((pixels, e.decoded.is_some(), done))
    }

    /// AURORA_DEMO_SCULPT_MISSING: the asset server has no such texture, as
    /// a 404 answers. Returns whether it was not known missing already.
    pub fn demo_missing(&mut self, id: &Uuid) -> bool {
        let Some(e) = self.entries.get_mut(id).filter(|e| !e.gone) else {
            return false;
        };
        if !e.unavailable() {
            self.unavailable.push(*id);
        }
        e.gone = true;
        e.retry_at = Some(Instant::now() + Duration::from_secs(600));
        Self::settle(&mut self.todo, &mut self.counts, *id, e);
        true
    }

    /// For the tests of its users: a texture the asset server does not have.
    #[cfg(test)]
    pub(super) fn test_missing(&mut self, id: Uuid) {
        let mut e = tests::entry(None, 0.0);
        e.gone = true;
        self.entries.insert(id, e);
    }

    /// For the tests of its users: a texture used `refs` times, shown at
    /// the discard level `decoded` (None: nothing on the GPU yet).
    #[cfg(test)]
    pub(crate) fn test_used(&mut self, id: Uuid, refs: u32, decoded: Option<u8>) {
        let mut e = tests::entry(decoded, 0.0);
        e.refs = refs;
        self.entries.insert(id, e);
    }

    /// For the tests of its users: where the records are.
    #[cfg(test)]
    pub(crate) fn test_pack(&mut self, pack: Arc<Pack>) {
        self.cache_writes.pack = Some(pack);
    }

    /// For the tests of its users: the pixels that give a texture its level,
    /// and those that give it its rank.
    #[cfg(test)]
    pub(super) fn test_pixels(&self, id: &Uuid) -> (f32, f32) {
        self.entries.get(id).map_or((0.0, 0.0), |e| (e.px_now(), e.rank_px()))
    }

    #[cfg(test)]
    pub(crate) fn test_bake_backoff(&mut self, id: Uuid, until: Instant) {
        self.entries.get_mut(&id).unwrap().retry_at = Some(until);
    }

    /// For the tests of its users: an interface image streamed with the
    /// UI's interest (as `want_ui_image` leaves it), its header known or not.
    #[cfg(test)]
    pub(crate) fn test_ui_image(&mut self, id: Uuid, size: Option<(u32, u32)>) {
        let mut e = tests::entry(None, 0.0);
        e.info = size.map(|(width, height)| J2kInfo {
            width,
            height,
            components: 3,
            levels: 5,
        });
        self.entries.insert(id, e);
        self.ui_wanted.insert(id);
        self.ui_permanent.insert(id);
        self.ui_asked.insert(id, Instant::now());
    }

    /// For the tests of its users: the header of an interface image read.
    #[cfg(test)]
    pub(crate) fn test_ui_header(&mut self, id: Uuid, width: u32, height: u32) {
        if let Some(e) = self.entries.get_mut(&id) {
            e.info = Some(J2kInfo {
                width,
                height,
                components: 3,
                levels: 5,
            });
        }
    }

    /// For the tests of its users: a decoded UI copy waiting to be taken.
    #[cfg(test)]
    pub(crate) fn test_ui_copy(&mut self, id: Uuid, width: u32, height: u32) {
        self.ui_ready.insert(id, (width, height, vec![200; (width * height * 4) as usize]));
    }

    /// For the tests of its users: the fixed demand on a texture, and
    /// whether the UI still holds it.
    #[cfg(test)]
    pub(crate) fn test_ui_demand(&self, id: &Uuid) -> (f32, bool) {
        (self.entries.get(id).map_or(0.0, |e| e.fixed_px), self.ui_asked.contains_key(id))
    }

    /// For the tests of its users: the texture's sculpt map decoded.
    #[cfg(test)]
    pub(super) fn test_sculpt_map(&mut self, id: Uuid) {
        let e = self.entries.entry(id).or_insert_with(|| tests::entry(None, 0.0));
        e.decoded = Some(0);
        e.gone = false;
        e.sculpt = Some(Arc::new(SculptMap {
            width: 1,
            height: 1,
            components: 3,
            pixels: vec![128; 3],
        }));
        e.sculpt_made = true;
    }

    /// The same with some of its sculpt map only.
    #[cfg(test)]
    pub(crate) fn test_sculpt_part(&mut self, id: Uuid) {
        self.on_job(JobResult::Texture {
            id,
            discard: 2,
            from: 600,
            mips: Vec::new(),
            staged: None,
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            sculpt: Some((sculpt_map(3, 1, 1, &[200, 90, 40, 255]), false)),
        });
    }

    /// AURORA_DEMO_SCULPT_MISSING=late: the texture's file is in the disk
    /// cache now; it is read again, as a retry would find it on the server.
    pub fn demo_reread(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id) {
            drop(e.forget(next_asset_epoch(&mut self.asset_epoch)));
            if matches!(e.source, TexSource::Host { .. }) {
                self.host_bakes.insert(*id);
            }
            self.uploads.recount(id, Some(e));
            e.cache_state = 0;
            Self::settle(&mut self.todo, &mut self.counts, *id, e);
        }
    }

    /// AURORA_DEMO_STREAM: the downloaded data a texture loaded at full
    /// resolution holds (the demo textures arrive decoded, without any).
    pub fn demo_attach_data(&mut self, id: &Uuid, data: Vec<u8>) {
        if let Some(e) = self.entries.get_mut(id)
            && e.decoded == Some(0)
        {
            e.source_changed();
            e.data = Arc::new(data);
            e.complete = true;
        }
    }

    /// Has the pages made meanwhile for what `update` just asked of the disk
    /// cache and will take a layer: it can then be copied as soon as it is
    /// read.
    pub fn expect_pages(&mut self, renderer: &mut Renderer) {
        if !self.coming.is_empty() {
            renderer.textures.expect_pages(self.coming.drain());
        }
    }

    /// Uploads wait for their staging memory, and none can go.
    pub fn uploads_starved(&self) -> bool {
        self.uploads.starved()
    }

    /// Send decoded textures to the GPU, each in its turn (texture_turn.rs),
    /// within the frame's budget (at least one a frame, so a slow one still
    /// goes).
    pub fn upload(&mut self, renderer: &mut Renderer, jobs: &Jobs, budget: UploadBudget) {
        self.upload_in(renderer, jobs, budget);
    }

    fn upload_in(&mut self, card: &mut impl PagedTable, jobs: &Jobs, budget: UploadBudget) {
        self.show_unavailable(card);
        let t0 = Instant::now();
        let mut spent = 0u64;
        let mut done = 0usize;
        // uploads whose texture page is not there yet, put back at the end,
        // and their sizes
        let mut waiting: Vec<PendingUpload> = Vec::new();
        let mut waiting_sizes: HashSet<ChainSize> = HashSet::new();
        let mut walk_started: Option<Instant> = None;
        self.uploads.promote_ready();
        // (not in a stage of `foreground`, which has most of them cut to a
        // smaller size at their turn, below: the pages of the sizes that they
        // have now would be made for nothing, of a memory that is short)
        if self.uploads.len() > 0 && self.foreground.stage == Recovery::Normal {
            card.expect_pages(self.uploads.chains.iter().map(|(&size, &n)| (size, n)));
        }
        while budget.allows(done, spent, t0.elapsed(), self.uploads.next_is_first()) {
            let Some(mut u) = self.uploads.pop(&mut self.trash) else {
                break;
            };
            let Some(e) = self.entries.get_mut(&u.id) else {
                u.retire(&mut self.trash);
                continue;
            };
            if !u.picture().beats(e.shown()) && !self.legacy_bump_entries.contains_key(&u.id) {
                u.retire(&mut self.trash);
                continue;
            }
            if e.refresh || u.epoch != e.epoch {
                // decoded from what a refresh forgot (its level no longer
                // waits: `update` may decode the new data at it)
                let id = u.id;
                u.retire(&mut self.trash);
                Self::settle(&mut self.todo, &mut self.counts, id, e);
                continue;
            }
            if !u.ready() {
                // (never expected: only copyable uploads are in the heap)
                self.uploads.requeue(u);
                continue;
            }
            if self.foreground.stage != Recovery::Normal
                && e.loading_limit.is_some()
                && !self.full_resolution
                && !self.ui_wanted.contains(&u.id)
                && e.allows_recovery_limit()
                && !u.derived
            {
                e.set_loading_limit(self.adaptive.limit_for(&u.id));
                e.apply_recovery(self.foreground.stage, self.reserve > 0);
                if let Some(side) = e.loading_limit {
                    u.fit_memory(
                        side,
                        e.info.map_or(aurora_assets::j2k::MAX_DISCARD_LEVEL, |i| i.levels),
                        &mut self.trash,
                    );
                }
                // A former refinement may now be no better than the layer
                // we kept. Never overwrite it or declare missing data ready.
                if !u.picture().beats(e.shown()) {
                    u.retire(&mut self.trash);
                    continue;
                }
            }
            // a new texture page is made by the renderer's page thread
            // (0.4 to 1.5 ms here when the device took a new block of video
            // memory), ahead of the uploads that will take a layer of it: only
            // the first of a size waits a frame or two, and the others go
            // meanwhile (a texture without a slot has nowhere to go, and asks
            // for no page)
            let placed = e.slot != NO_SLOT;
            let queued = &self.uploads;
            if placed
                && let Some(chain) = u.chain()
                && !card.prepare_page(e.slot, chain, queued.queued(chain))
            {
                trace::mark(trace::Step::NoPage, &u.id, u.discard, u64::from(chain.1) << 16 | u64::from(chain.2));
                waiting_sizes.insert(chain);
                waiting.push(u);
                let walk = *walk_started.get_or_insert_with(Instant::now);
                if waiting_sizes.len() >= PAGE_WAITS || walk.elapsed() >= PAGE_WAIT_WALK {
                    break;
                }
                continue;
            }
            // The frame takes ownership of large direct writes. Charge
            // their original size against the same budget as before.
            let bytes = u.bytes();
            let preview_side = if self.outfit_portrait == Some(u.id) { 1024 } else { 256 };
            let (level0, levels) = match &u.staged {
                Some(staged) => (staged.levels.first().map(|l| (l.width, l.height)), staged.levels.len()),
                None => (u.mips.first().map(|(w, h, _)| (*w, *h)), u.mips.len()),
            };
            let accepted = placed && card.send(e.slot, &mut u, preview_side);
            done += usize::from(placed);
            if !accepted
                && placed
                && let Some(at) = card.retry_after_refusal()
            {
                // video memory full (another program took it, or the
                // scene outgrew it): the slot keeps its texels and the
                // level is decoded and sent again once the renderer tries
                // its pages again, instead of being settled as loaded,
                // which left the texture blurred or grey after the memory
                // came back. Not a failure: it would end as unavailable.
                if self.memory_waits.refused(u.id) {
                    log::warn!("textures: uploads wait for video memory or page bindings");
                }
                e.retry_at = Some(memory_retry_at(at, Instant::now()));
                Self::settle(&mut self.todo, &mut self.counts, u.id, e);
                u.retire(&mut self.trash);
                continue;
            }
            // Both paths below make this level available to bake_source.
            BakeWatch::notify(&mut self.bake_watch, &u.id);
            if !accepted {
                // keep the current texels, and do not decode it again in a loop
                if placed {
                    log::warn!(
                        "texture {}: upload refused by the renderer (slot {}, {levels} levels, level 0 {level0:?}, staged {})",
                        u.id,
                        e.slot,
                        u.staged.is_some(),
                    );
                    e.failures += 1;
                }
                // (without a slot it is loaded as far as the streamer goes:
                // what waits for it, a sculpt map or an avatar's bakes, does
                // not wait for ever; `report_slotless` told the log)
                (e.decoded, e.made_from) = (Some(u.discard), u.from);
                Self::settle(&mut self.todo, &mut self.counts, u.id, e);
                u.retire(&mut self.trash);
                continue;
            }
            if self.memory_waits.uploaded(u.id) {
                log::info!("textures: all uploads waiting for pages succeeded");
            }
            spent += bytes;
            trace::mark(trace::Step::Copied, &u.id, u.discard, bytes);
            if u.from != FINISHED {
                trace::mark(trace::Step::Early, &u.id, u.discard, u.from as u64);
            }
            if u.staged.is_some() {
                self.stats.uploads_staged += 1;
            } else {
                self.stats.uploads_direct += 1;
            }
            e.gpu_size = level0.unwrap_or_default();
            e.gpu_format = u.staged.as_ref().map_or(TexelFormat::Rgba8, |staged| staged.format);
            // (a provisional picture is not one to keep: the next one, or
            // `refine_ui_image`, brings the interface its copy)
            if u.from == FINISHED && self.ui_wanted.contains(&u.id) {
                // Reuse the mip already decoded for the upload.
                let at = u
                    .mips
                    .iter()
                    .position(|m| m.0.max(m.1) <= preview_side)
                    .or(u.mips.len().checked_sub(1));
                if let Some((w, h, d)) = at.and_then(|i| u.mips.get_mut(i))
                    && self.ui_ready.get(&u.id).is_none_or(|r| r.0 <= *w)
                {
                    self.ui_ready.insert(u.id, (*w, *h, std::mem::take(d)));
                }
            }
            if let Some(asked) = e.asked_at.take()
                && e.decoded.is_none()
            {
                self.load.first_pixels(asked.elapsed(), e.px_now());
            }
            if let Some(woken) = e.woken_at.take()
                && e.decoded.is_none()
            {
                self.load.woken(woken.elapsed());
            }
            if e.decoded.is_none() {
                self.first_texels.push(e.slot);
            }
            if e.shows(u.picture()) {
                self.idle.push((t0, u.id));
            }
            e.alpha = u.alpha;
            // (a finer level may still be wanted: `update` hears of it)
            Self::settle(&mut self.todo, &mut self.counts, u.id, e);
            let old = if let Some(mask) = u.pick_mask.take() {
                self.pick_masks.insert(u.id, mask)
            } else {
                self.pick_masks.remove(&u.id)
            };
            if let Some(mask) = old {
                self.trash.push(mask.bits);
            }
            set_slot_alpha(
                &mut self.alpha_by_slot,
                &mut self.generation,
                &mut self.alpha_changes,
                e.slot,
                u.alpha,
            );
            // foliage: a Linden tree's texture, or one with holes in its
            // alpha the classifier takes, judged once per id (from a level
            // of 32 px or more; a smaller one is judged again later)
            let foliage = self.foliage_forced.contains(&u.id)
                || u.alpha != AlphaKind::Opaque
                    && !self.foliage_excluded.contains(&u.id)
                    && match self.foliage_by_id.get(&u.id) {
                        Some(&known) => known,
                        None => super::jobs::foliage_level(&u.mips).is_some_and(|(px, w, h)| {
                            let leafy = super::jobs::classify_foliage(&px, w, h);
                            if w.max(h) >= 32 && u.from == FINISHED {
                                self.foliage_by_id.insert(u.id, leafy);
                            }
                            leafy
                        }),
                    };
            let slot = e.slot as usize;
            if slot >= self.foliage_by_slot.len() {
                self.foliage_by_slot.resize(slot + 1024, false);
            }
            if self.foliage_by_slot[slot] != foliage {
                self.foliage_by_slot[slot] = foliage;
                self.generation += 1;
                self.alpha_changes.push(e.slot);
            }
            set_slot_alpha_channel(
                &mut self.alpha_channel_by_slot,
                &mut self.generation,
                &mut self.alpha_changes,
                e.slot,
                u.alpha_channel,
            );
            u.retire(&mut self.trash);
        }
        if self.uploads.len() > 0 {
            trace::mark(trace::Step::Unready, &Uuid::nil(), 0, self.uploads.unready.len() as u64);
            trace::mark(trace::Step::Left, &Uuid::nil(), 0, self.uploads.heap.len() as u64);
        }
        for u in waiting {
            let id = u.id;
            self.uploads.requeue(u);
            // (its slot may have the layer by now: the page came in between, and
            // a blurred picture of that size went ahead of this one)
            self.uploads.recount(&id, self.entries.get(&id));
        }
        self.trash.empty(jobs);
        self.stats.uploaded_bytes_frame = spent;
        self.stats.uploads_frame = done;
    }

    /// Keep the memory budget, evict unused textures and persist downloaded
    /// data. Every frame: a few of those unused for `evict_after`,
    /// taken from the front of the release queue; a few times a second: the
    /// budget and the pressure step (`press`); every two seconds: the data
    /// downloaded since, written to the disk cache by the jobs. No pass
    /// over every texture of its own (with ~9,000 of them, and a region's
    /// worth evicted at once 45 s after a teleport, that pass took 5 to
    /// 65 ms): `press` has the one of `recompute_wants` made before its
    /// time when the memory asks for it (a page refused, the window behind
    /// or back in front, or textures to lower and no pass for a second).
    pub fn maintain(&mut self, renderer: &mut Renderer, jobs: &Jobs, budget_bytes: u64) {
        let now = Instant::now();
        self.press(renderer, now, budget_bytes);
        let entries = &self.entries;
        // (under memory pressure, what nothing uses goes sooner)
        let evict_after = if self.in_crisis() {
            Duration::ZERO
        } else if self.foreground.stage == Recovery::Guard || self.share.as_ref().is_some_and(Share::short) {
            self.evict_after.min(Duration::from_secs(1))
        } else if self.pressure.step() > 0 {
            self.evict_after.min(texture_budget::PRESSURE_EVICT)
        } else {
            self.evict_after
        };
        let evict = eviction_round(&mut self.unused, now, evict_after, |id, since| evictable(entries, id, since));
        self.evict(renderer, evict);
        self.give_slots(renderer, now);
        if !self.evicted.is_empty() {
            // the J2C data and sculpt maps go with the entries (those a
            // full table took since the last frame too): freed off this
            // thread
            jobs.discard(std::mem::take(&mut self.evicted));
        }
        if now.duration_since(self.last_maintenance) < HOUSEKEEPING_EVERY {
            return;
        }
        self.last_maintenance = now;
        self.lapse_ui_images(now);
        self.report_slotless(renderer.textures.capacity());
        // (a texture refused by a full video memory that is no longer
        // wanted at that level, or gone, waits no more)
        let entries = &self.entries;
        if self
            .memory_waits
            .retain(|id| entries.get(id).is_some_and(|e| e.refs > 0 && e.needs_decode(e.want)))
        {
            log::info!("textures: no upload waits for pages any more");
        }
        self.save_files(jobs, now);
        self.let_files_go(now);
    }

    /// A pass asks the pack for no more textures than this: half a
    /// millisecond of the frame's thread at worst.
    const ASKED_AT_ONCE: usize = 1000;

    /// Downloaded data to persist: shared, not copied, and queued in one go.
    /// With the pack, a texture stays listed until the pack itself says that
    /// it has as much: a full queue or a failing disk may have refused it.
    fn save_files(&mut self, jobs: &Jobs, now: Instant) {
        let mut writes = Vec::new();
        let mut later = Vec::new();
        let mut dirty = std::mem::take(&mut self.dirty);
        self.dirty = dirty.split_off(dirty.len().min(Self::ASKED_AT_ONCE));
        let pack = self.cache_writes.pack.clone().filter(|_| self.uses_pack);
        let has = pack.as_ref().map(|pack| texture_pack::has(pack, &dirty));
        for (n, id) in dirty.into_iter().enumerate() {
            let Some(e) = self.entries.get_mut(&id).filter(|e| e.dirty_cache) else {
                continue;
            };
            if e.data.is_empty() {
                e.dirty_cache = false;
                continue;
            }
            if e.other_grid {
                // the last bytes of the grid left: not for this store
                e.dirty_cache = false;
                continue;
            }
            if e.fetching {
                // more bytes are on their way: written with them
                later.push(id);
                continue;
            }
            let guarded = self.cache_writes.invalidating.contains_key(&id);
            match has.as_ref().filter(|_| !guarded).map(|has| &has[n]) {
                Some(Ok(has)) if e.kept_by(has) => {
                    (e.dirty_cache, e.stored) = (false, true);
                    let shown_whole = e.complete && e.decoded == Some(0);
                    self.idle.push((if shown_whole { now } else { now + RESTS }, id));
                }
                Some(answer) => {
                    // (the record that a decode under way gives may do
                    // without its file)
                    if answer.is_ok() && !e.decoding {
                        let to = pack.clone().map(|pack| (pack, None));
                        writes.extend(self.cache_writes.save(e.complete, &e.data, to).map(|save| (id, save)));
                    }
                    later.push(id);
                }
                // (a guarded one is listed again when its guard goes)
                None => {
                    if self.cache_writes.save_source(id, e.complete, &e.data, pack.as_ref(), &mut writes) {
                        e.dirty_cache = false;
                    } else {
                        // Retry from the entry's latest data at the next
                        // maintenance pass. An eviction meanwhile can free it
                        // immediately.
                        later.push(id);
                    }
                }
            }
        }
        self.dirty.extend(later);
        self.cache_writes.retry_publications(now, &mut writes);
        self.cache_writes.queue(jobs, &self.cache_dir, writes);
    }

    /// The bytes held of a texture serve no more once nothing is to be made of
    /// them and the pack has as much. Its texels, after the memory lowered it,
    /// and its pixels for a window or a bake come from its record; the rest of
    /// its file is asked for from where the pack's part of it ends, or from its
    /// first byte when the pack has the record alone. The files of a busy region
    /// take two gigabytes otherwise, for as long as their textures are in use.
    fn let_files_go(&mut self, now: Instant) {
        let writes = &self.cache_writes;
        if writes.recovery.is_some() {
            return;
        }
        let Some(pack) = writes.pack.as_ref().filter(|_| self.uses_pack && !writes.bypass_reads) else {
            self.idle.clear();
            return;
        };
        // (a disk that does not answer has nothing for a window: it would have
        // the whole file downloaded again, each time that its bytes leave)
        if self.shop.as_ref().is_some_and(|shop| !shop.disk_answers(pack)) {
            return;
        }
        let (mut due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.idle).into_iter().partition(|(at, _)| *at <= now);
        self.idle = later;
        self.idle.extend(due.split_off(due.len().min(Self::ASKED_AT_ONCE)));
        let ids: Vec<Uuid> = due.into_iter().map(|(_, id)| id).collect();
        for (&id, has) in ids.iter().zip(texture_pack::has(pack, &ids)) {
            let Some(e) = self.entries.get_mut(&id) else { continue };
            // (a dirty one is listed again once it is saved)
            if e.data.is_empty() || e.dirty_cache {
                continue;
            }
            let asked_for = e.original;
            // (as long as it is on its way, who asked for it waits for it)
            e.original = e.wants_original();
            match has {
                Ok(has) if e.rests() && !asked_for && !writes.invalidating.contains_key(&id) => {
                    if e.kept_by(&has) {
                        if let Ok(old) = Arc::try_unwrap(e.let_go(has.finest)) {
                            self.trash.push(old);
                        }
                    } else if !e.stored {
                        // (read in a file of the versions before the pack)
                        e.dirty_cache = true;
                        self.dirty.push(id);
                    }
                }
                _ => self.idle.push((now + RESTS, id)),
            }
            Self::settle(&mut self.todo, &mut self.counts, id, e);
        }
    }

    /// Only after the UI has registered this frame's uses and the render
    /// thread has accepted the frame. A skipped frame reserves no layers.
    pub fn reduce_for_render(&mut self, renderer: &mut Renderer, frame: Duration) {
        self.reduce(frame, |slot, levels, waiting_for| {
            if waiting_for.is_some() && renderer.textures.revision_of(slot) != waiting_for {
                return ShrinkResult::Invalid;
            }
            renderer.textures.try_shrink(&renderer.device, slot, levels)
        });
    }

    /// Lower a few of the textures listed by the last pass (memory
    /// pressure, maximum resolution): the levels they keep are copied on
    /// the GPU to a smaller layer (`TextureTable::try_shrink`). Recheck
    /// each request while it waits for a destination layer.
    fn reduce(&mut self, frame: Duration, mut shrink: impl FnMut(u32, u32, Option<u64>) -> ShrinkResult) {
        let most = if self.background.drops_all(self.stepped_back) {
            PAUSED_REDUCTIONS_PER_FRAME
        } else if self.in_crisis() {
            // Same GPU copies as the paused path, spread over visible
            // frames so the old PC still draws and processes input.
            256
        } else {
            ((frame.as_secs_f32() * REDUCTIONS_PER_SECOND) as usize).clamp(*REDUCTIONS_PER_FRAME.start(), *REDUCTIONS_PER_FRAME.end())
        };
        // (those of the maximum resolution that wait for a page are behind the
        // others, which the share keeps there until their room is needed)
        if self.over_maximum && self.to_lower == 0 && self.share.is_some() {
            let last = self.reductions.iter().rposition(|r| r.reason == ReductionReason::MaxResolution);
            self.over_maximum = last.is_some();
            self.reductions.rotate_left(last.map_or(0, |last| last + 1));
        }
        // A full table must neither spin on one size nor starve other sizes.
        // Count attempts against the frame budget and visit each at most once.
        let had_goal = self.to_lower > 0;
        self.reductions_blocked = self.reductions.len() > most;
        for _ in 0..most.min(self.reductions.len()) {
            let Some(mut request) = self.reductions.pop_back() else { break };
            let Reduction { id, mut keep, reason, .. } = request;
            if self.to_lower == 0 && reason != ReductionReason::MaxResolution {
                // (the share lowers nothing before its room is needed: at the
                // next reading, maybe)
                if self.share.is_some() {
                    self.reductions.push_back(request);
                    self.reductions_blocked = false;
                    break;
                }
                continue;
            }
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            if e.keep_pixels || self.ui_wanted.contains(&id) {
                continue;
            }
            if reason == ReductionReason::Recovery {
                if self.foreground.stage == Recovery::Normal
                    || self.full_resolution
                    || e.loading_limit.is_none()
                    || !e.allows_recovery_limit()
                    || self.legacy_bump_entries.contains_key(&id)
                {
                    continue;
                }
                // A wall can start sharing a remote avatar's map while the
                // smaller page is in flight. Drop the old cap before applying
                // the current users' limit, preserving the original detail floor.
                e.set_loading_limit(self.adaptive.limit_for(&id));
                e.apply_recovery(self.foreground.stage, self.reserve > 0);
                let Some((w, h)) = full_size(e) else { continue };
                let (_, current) = wanted(
                    w.max(h) as f32,
                    e.info.map(|i| i.levels),
                    e,
                    texture_budget::dropped(self.pressure.step()),
                );
                keep = keep.min(e.loading_discard(current));
            }
            // (something may show it larger since that pass)
            if self.share.is_some() {
                keep = keep.min(e.want);
            }
            // (one that found no slot has nothing on the card)
            let Some(d) = e.decoded.filter(|&d| keep > d && e.slot != NO_SLOT && e.refs > 0 && !e.decoding) else {
                continue;
            };
            // A HUD or preview can start sharing a texture that was also
            // queued for an ordinary resolution or memory limit.
            let levels = u32::from(keep - d);
            let protected_px = if e.boosted { e.fixed_px.max(e.need_px) } else { e.fixed_px };
            if protected_px > (e.gpu_size.0.max(e.gpu_size.1) >> levels) as f32 {
                continue;
            }
            let levels = match shrink(e.slot, levels, request.waiting_for) {
                ShrinkResult::Wait(revision) => {
                    request.waiting_for = Some(revision);
                    self.reductions.push_front(request);
                    continue;
                }
                ShrinkResult::Invalid => continue,
                ShrinkResult::Applied(levels) => levels as u8,
            };
            let held = bytes_at(e, d, self.bc7);
            e.decoded = Some(d + levels);
            e.gpu_size = ((e.gpu_size.0 >> levels).max(1), (e.gpu_size.1 >> levels).max(1));
            self.uploads.recount(&id, Some(e));
            let saved = held.saturating_sub(bytes_at(e, d + levels, self.bc7));
            self.to_lower = self.to_lower.saturating_sub(saved);
            Self::settle(&mut self.todo, &mut self.counts, id, e);
            self.stats.reduced += 1;
            self.reductions_blocked = false;
        }
        if had_goal && self.to_lower == 0 && self.share.is_none() {
            self.reductions.retain(|r| r.reason == ReductionReason::MaxResolution);
        }
    }

    /// The window's state, each frame: whether it has the focus, whether it
    /// is minimised (`press` gives the textures back behind,
    /// texture_budget::Background), and what the Director makes of its view.
    pub fn set_window_state(&mut self, in_front: bool, minimized: bool, film: Film) {
        self.in_front = in_front;
        self.minimized = minimized;
        self.film = film;
        if film != Film::Live {
            // (here and not at the next reading: a recording begun before it
            // would go on counting from the last one's)
            self.film_short = Default::default();
            self.film_stops = false;
        }
    }

    /// The live recording is to stop: behind, the viewer stays past the
    /// driver's budget (`texture_budget::FilmShort`).
    pub fn film_stops(&self) -> bool {
        self.film_stops
    }

    /// Gaming mode is on (app/gaming_mode.rs): the world is not drawn, and
    /// the textures give their video memory back after a minimised
    /// window's second (`texture_budget::MINIMIZED_AFTER`), in front or
    /// not, until it ends: at the next computation of the wants (every 30
    /// frames, so up to 15 s at gaming mode's 2 fps), every one to its last
    /// level, the avatars' bakes too, those of a fixed size, HUDs and the
    /// interface excepted, as the window paused behind
    /// (`Background::drops_all`, #4155).
    /// Not in the Legacy Viewer, whose rule is the minimised one.
    pub fn set_stepped_back(&mut self, on: bool) {
        self.stepped_back = on;
    }

    /// The other viewers running now (instances.rs).
    pub fn set_peers(&mut self, peers: &crate::instances::Peers) {
        if self.peers != *peers {
            self.peers = peers.clone();
        }
    }

    /// Whether the card is read as every program uses it (gpu_load.rs): off
    /// in demo and timed runs, whose textures must not follow what other
    /// programs do on the PC.
    pub fn set_card_sharing(&mut self, on: bool) {
        self.card_sharing = on;
    }

    /// Bytes of the card's memory every program holds, from the counters
    /// of gpu_load.rs (Windows, once read); None while the card is not read
    /// as shared (demo and timed runs) or elsewhere.
    pub fn card_used(&self) -> Option<u64> {
        self.card_sharing.then(|| self.gpu.get().adapter_used).flatten()
    }

    /// The card's own memory and what every program holds of it, where
    /// [`Self::card_used`] is read.
    pub fn card_memory(&self) -> Option<(u64, u64)> {
        self.card_total.zip(self.card_used())
    }

    /// Bytes of video memory the driver counts for this viewer, as of the
    /// last budget pass (what the other viewers are told).
    pub fn video_usage(&self) -> u64 {
        self.video_usage
    }

    /// The card this viewer draws on, 0 until known (instances.rs).
    pub fn card_luid(&self) -> u64 {
        self.card_luid
    }

    /// The window is behind and the viewer was past the driver's budget
    /// there: the 3D drawing pauses (texture_budget::Background::paused).
    pub fn drawing_paused(&self) -> bool {
        self.background.paused()
    }

    pub(super) fn in_crisis(&self) -> bool {
        match &self.share {
            Some(share) => share.refuses(Instant::now()),
            None => self.foreground.stage == Recovery::Reclaim,
        }
    }

    /// The window is behind, and its textures went for that.
    pub(super) fn behind(&self) -> bool {
        self.background.away()
    }

    pub(super) fn guarding_memory(&self) -> bool {
        self.guards || self.foreground.stage != Recovery::Normal
    }

    /// Memory budget, a few times a second: what the textures may hold now
    /// and the pressure step for what they hold (texture_budget.rs).
    fn press(&mut self, renderer: &mut Renderer, now: Instant, setting: u64) {
        if now.duration_since(self.last_budget) < BUDGET_EVERY {
            return;
        }
        self.last_budget = now;
        let (used, live) = (renderer.textures.page_bytes(), renderer.textures.bytes());
        let video = renderer.video_memory.read(&renderer.device);
        self.video_usage = video.map_or(0, |v| v.usage);
        let video = video.map(|v| self.passing.left_out(v, used, renderer.geometry.passing_bytes()));
        if self.card_sharing && !self.card_asked {
            self.card_asked = true;
            if let Some((luid, total, dedicated)) = renderer.video_memory.card() {
                self.card_luid = luid;
                // (an integrated GPU has no memory of its own to measure
                // the counters against, but its engines are read all the same)
                self.card_total = dedicated.then_some(total);
                self.gpu.start(luid);
            }
        }
        // (the viewers on this PC share the budget, instances.rs, and the
        // card is shared with every program that uses it, gpu_load.rs;
        // "crowded" below stays on the driver's own figure)
        let shared = video.map(|v| aurora_render::vram::VideoMemory {
            budget: crate::instances::share_cap(v.budget, &self.peers),
            shared_budget: crate::instances::share_cap(v.shared_budget, &self.peers),
            ..v
        });
        let load = self.gpu.get();
        let programs = self.card_total.zip(load.adapter_used).filter(|_| self.card_sharing);
        let over = programs.map_or(0, |(total, held)| crate::gpu_load::oversubscribed(total, held, self.video_usage));
        let steady = self.share.is_some() && renderer.geometry.grows_in_place();
        let target = texture_budget::forced_target().unwrap_or_else(|| {
            let target = texture_budget::texture_target(setting, used, shared, steady);
            let cap = self.relief.update(load.seq, used, over);
            self.target_ramp.update(texture_budget::relieve(target, cap), now)
        });
        let before = self.pressure.step();
        let was_away = self.background.away();
        // a window behind for a minute or minimised for a second gives its
        // textures back, at once while the memory is short, and takes up
        // again once in front (LLViewerTexture::updateClass,
        // texture_budget::Background)
        let crowded = video.is_some_and(|v| v.usage > v.budget);
        let (in_front, minimized) = self.background.shown_as(self.in_front, self.minimized, self.film, crowded);
        let recorded_behind = self.film == Film::Live && (!self.in_front || self.minimized);
        self.film_stops = self.film_short.update(now, recorded_behind.then_some(crowded));
        // (gaming mode counts as minimised, `set_stepped_back`)
        let minimized = minimized || self.stepped_back;
        let away = self.background.update(now, in_front, minimized, crowded);
        if away && !was_away {
            let place = if self.stepped_back {
                "in gaming mode"
            } else if self.minimized {
                "minimised"
            } else {
                "in the background"
            };
            if crowded {
                log::info!(
                    "texture memory: the window is {place} with the video memory short, freeing up video memory; the 3D drawing pauses until it is in front"
                );
            } else {
                let after = if minimized {
                    texture_budget::MINIMIZED_AFTER
                } else {
                    texture_budget::BACKGROUNDED_AFTER
                };
                log::info!(
                    "texture memory: the window was {place} for {} s, freeing up video memory",
                    after.as_secs()
                );
            }
        } else if !away && was_away {
            log::info!(
                "texture memory: the window is {}, textures load as before",
                if self.in_front && !self.minimized {
                    "in front again"
                } else {
                    "filmed"
                }
            );
        }
        // (the memory short now, not `Background::paused`: that stays set
        // until the window is in front, and a game starting under gaming
        // mode can push the viewer past the budget for a moment)
        self.stats.stepped_back = texture_budget::stepped_back(away, crowded, self.stepped_back, self.minimized);
        if self.share.is_some() {
            let card = fit::Card {
                target,
                pages: used,
                live,
                usage: video.map_or(0, |v| v.usage.max(v.allocated)),
                budget: shared.map_or(0, |v| v.budget),
                refused: renderer.textures.page_failures(),
            };
            let short = self.press_share(now, card);
            let wants = self.share.as_ref().map_or(0, Share::wants);
            let left = programs.map(|(total, held)| crate::gpu_load::left(total, held));
            self.mesh_room = texture_budget::room_for_meshes(used, wants, shared, steady, left);
            renderer.textures.set_recovery_target(short.then_some(self.stats.target_bytes));
            renderer.textures.set_eager_compaction(short);
            // (by the card and not by the setting: what the meshes give back
            // is then for the textures)
            renderer.geometry.set_short(short && target < setting);
            return;
        }
        if away {
            self.pressure.hold_max(now);
        } else {
            self.pressure.release(now);
        }
        let enabled = self.adaptive.enabled && !self.full_resolution && !away;
        let reserve = Foreground::reserve(target, enabled && self.scene_priority && self.pending_scenery > 0);
        let target = target.saturating_sub(reserve);
        let previous = self.foreground.stage;
        let failures = renderer.textures.page_failures();
        let below = texture_budget::below_estimate(self.bytes_below, used, live);
        let stage = self.foreground.update(
            now,
            enabled,
            texture_budget::Demand {
                pages: used,
                target,
                below,
                usage: video.map_or(0, |v| v.usage.max(v.allocated)),
                budget: shared.map_or(0, |v| v.budget),
                failures,
                uploads: self.uploads.len(),
            },
        );
        let changed = stage != previous || (reserve > 0) != (self.reserve > 0);
        self.reserve = reserve;
        renderer.textures.set_recovery_target((stage != Recovery::Normal).then_some(target));
        if changed {
            log::info!(
                "texture recovery: stage={stage:?} reserve_mb={} scenery_wait={} pending={} page_failures={failures} pages_mb={} target_mb={}",
                reserve >> 20,
                self.pending_scenery,
                self.uploads.len(),
                used >> 20,
                target >> 20
            );
        }
        // what the pages would hold one step below, from step 1 too
        // (texture_budget::below_estimate)
        let step = self.pressure.update(
            now,
            texture_budget::Reading {
                used,
                target,
                settled: self.passes_at_step >= 2 && self.reductions.is_empty() && !renderer.textures.settling(),
                below,
            },
        );
        // (behind: everything the highest step allows, not only what brings
        // the pages under the target)
        self.to_lower = if self.pressure.held() || stage == Recovery::Reclaim {
            u64::MAX
        } else {
            texture_budget::lowering_goal(used, live, target)
        };
        if step != before {
            self.passes_at_step = 0;
            log::info!(
                "texture memory: pressure {before} -> {step} ({} MB in pages for a target of {} MB, {} MB of textures{}; {} lowered so far)",
                used >> 20,
                target >> 20,
                live >> 20,
                video.map_or(String::new(), |v| format!(
                    ", video memory: {} MB of resources, {} MB taken from the driver, budget {} MB",
                    v.allocated >> 20,
                    v.usage >> 20,
                    v.budget >> 20
                )),
                self.stats.reduced,
            );
        }
        self.stats.target_bytes = target;
        self.stats.pressure = step;
        renderer.geometry.set_short(step > 0 && target < setting);
        if step != before || changed {
            renderer.textures.set_eager_compaction(step > 0 || stage != Recovery::Normal);
        }
        if changed && !away {
            // A whole visibility pass takes 30 frames. Reuse its sizes
            // immediately without ageing them or losing shared-map usage.
            self.recompute_wants_frozen();
        }
    }
}

/// Whether the texture at the front of the unused queue can be evicted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Evictable {
    Yes,
    /// Still unused but a fetch or a decode is in flight: asked again later.
    Busy,
    /// Used again since it was queued, or already gone.
    No,
}

/// Most missing textures remembered across their eviction: past it, the
/// ones whose wait is over are dropped first.
const EVICTED_GONE_MAX: usize = 4096;

/// A missing texture (403, 404) evicted before `retry_at`: kept until then,
/// so that the entry made when it is used again does not fetch it at once.
fn remember_gone(evicted_gone: &mut HashMap<Uuid, Instant>, id: Uuid, retry_at: Instant, now: Instant) {
    if retry_at <= now {
        return;
    }
    if evicted_gone.len() >= EVICTED_GONE_MAX {
        evicted_gone.retain(|_, at| *at > now);
    }
    if evicted_gone.len() < EVICTED_GONE_MAX {
        evicted_gone.insert(id, retry_at);
    }
}

/// The fresh entry of a texture evicted while missing: missing again until
/// its wait is over (LLTextureFetchWorker gives up on a missing asset), and
/// shown with the missing grey meanwhile.
fn restore_gone(unavailable: &mut Vec<Uuid>, id: Uuid, e: &mut Entry, retry_at: Instant, now: Instant) {
    if retry_at <= now || e.gone {
        return;
    }
    e.gone = true;
    e.retry_at = Some(retry_at);
    log::debug!(
        "texture {id} used again after its eviction, still missing: asked again in {} s",
        retry_at.saturating_duration_since(now).as_secs()
    );
    if e.unavailable() {
        unavailable.push(id);
    }
}

/// What became of the texture `id`, queued as unused when it was released
/// at `since`.
fn evictable(entries: &HashMap<Uuid, Entry>, id: &Uuid, since: Instant) -> Evictable {
    match entries.get(id) {
        Some(e) if e.refs == 0 && e.unused_since == Some(since) => {
            if e.busy() || e.refresh {
                Evictable::Busy
            } else {
                Evictable::Yes
            }
        }
        // used again since (a later release queues it again), or gone
        _ => Evictable::No,
    }
}

/// One frame of eviction: the textures at the front of `unused` (oldest
/// release first) whose time has come, at most [`EVICT_PER_FRAME`] of them
/// and [`EVICT_LOOKS_PER_FRAME`] queue entries looked at. `state` tells
/// what became of each entry; busy ones go back to the end of the queue.
fn eviction_round(
    unused: &mut VecDeque<(Instant, Uuid)>,
    now: Instant,
    evict_after: Duration,
    mut state: impl FnMut(&Uuid, Instant) -> Evictable,
) -> Vec<Uuid> {
    let mut evict = Vec::new();
    let mut busy = Vec::new();
    let mut looks = 0;
    while evict.len() < EVICT_PER_FRAME && looks < EVICT_LOOKS_PER_FRAME {
        let Some(&(since, id)) = unused.front() else {
            break;
        };
        if now.saturating_duration_since(since) <= evict_after {
            break;
        }
        unused.pop_front();
        looks += 1;
        match state(&id, since) {
            Evictable::Yes => evict.push(id),
            Evictable::Busy => busy.push((since, id)),
            Evictable::No => {}
        }
    }
    unused.extend(busy);
    evict
}

/// A decoded mip chain as a finished job. When the renderer's staging
/// memory has room, the job writes the chain there itself (the main thread
/// then only records the GPU copies) and keeps only the levels up to 256 px
/// (UI copies); else the whole chain stays in memory for a main-thread
/// write.
pub fn texture_result(
    id: Uuid,
    discard: u8,
    mips: Vec<(u32, u32, Vec<u8>)>,
    alpha: (AlphaKind, bool),
    sculpt: Option<Arc<SculptMap>>,
    pool: Option<&StagingPool>,
) -> JobResult {
    let mips = owned_levels(mips);
    let pick_mask = pick_mask_of(alpha.0, &mips);
    let shown = Picture::finished(discard);
    let sculpt = sculpt.map(|map| (map, true));
    texture_result_from(id, shown, mips, None, alpha, pick_mask, sculpt, pool, false)
}

/// A decoded level under this size says nothing of how BC7 treats the
/// larger ones: its record does not say that they were refused.
const KEEP_RGBA_FROM: u32 = 128;

/// A level: (width, height, blocks or texels).
type Level<'a> = (u32, u32, Cow<'a, [u8]>);

/// The mips of a texture whose alpha is a mask keep what the alpha test
/// draws at every level (`aurora_render::preserve_alpha_coverage`), so that
/// foliage, grass, fences and hair cut out of a texture do not thin out with
/// the distance. The Legacy Viewer leaves the box-filtered mips of the
/// driver (LLImageGL), which do; this is a deliberate improvement.
/// Coverage restoration only raises alpha: lowering it could erase a HUD
/// panel whose creator chose a higher cutoff than the automatic 0.5.
/// `AURORA_ALPHA_COVERAGE=0` keeps the plain mips, to compare.
pub(crate) fn alpha_coverage_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_ALPHA_COVERAGE").map_or(true, |v| v.trim() != "0"))
}

/// `AURORA_MIP_FILTER=weighted`: the colour of the mips averaged by the
/// alpha (`aurora_render::build_mips_alpha_weighted`), to compare with the
/// reference viewers' plain average. Only for the textures that the demo
/// makes: those of a file have their mips from the decoder, always by the
/// plain average.
fn mips_alpha_weighted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_MIP_FILTER").is_ok_and(|v| v.trim() == "weighted"))
}

/// The picture of a texture made here, never asked of the grid: a gobo of the
/// photo mode's spots, or a procedural one of the offline demo.
fn made_picture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    gobos::picture(id).or_else(|| crate::demo::local_texture(id))
}

/// A texture made here (`made_picture`), ready to send (`acquire`,
/// `send_again`).
struct LocalMade {
    levels: Vec<(u32, u32, Vec<u8>)>,
    alpha: AlphaKind,
    pick_mask: Option<PickMask>,
}

impl LocalMade {
    /// None for an id that is not made here.
    fn make(id: &Uuid) -> Option<Self> {
        let (px, w, h) = made_picture(id)?;
        let alpha = super::jobs::classify_alpha(&px);
        let pick_mask = (alpha != AlphaKind::Opaque).then(|| PickMask::from_rgba(w, h, &px)).flatten();
        // (a spot's blur reads the smaller sizes of a gobo)
        let mips = gobos::find(id).is_some() || crate::demo::local_texture_mips(id);
        let levels = mips_for(w, h, px, if mips { 16 } else { 1 }, alpha);
        Some(Self { levels, alpha, pick_mask })
    }

    fn mips(&self) -> Vec<MipLevel<'_>> {
        self.levels
            .iter()
            .map(|(width, height, data)| MipLevel {
                width: *width,
                height: *height,
                data,
            })
            .collect()
    }
}

/// The mip chain of a texture that the demo makes, with its alpha coverage
/// kept when its alpha is a mask. The texture does not know the cutoff of the
/// faces that will use it: the default one (0.5) is taken. The adjustment may
/// never lower alpha, preserving what plain mips draw at every cutoff.
fn mips_for(width: u32, height: u32, rgba: Vec<u8>, levels: u32, alpha: AlphaKind) -> Vec<(u32, u32, Vec<u8>)> {
    let mut mips = if mips_alpha_weighted() {
        aurora_render::build_mips_alpha_weighted(width, height, rgba, levels)
    } else {
        build_mips(width, height, rgba, levels)
    };
    if alpha == AlphaKind::Mask && alpha_coverage_on() {
        aurora_render::preserve_alpha_coverage(&mut mips, aurora_render::MASK_CUTOFF);
    }
    mips
}

/// The last component of a file of `components`, as the alpha of its RGBA8
/// pixels.
fn heights_to_alpha(components: u8, rgba: &mut [u8]) -> Option<()> {
    let last = match components {
        1 => 0,
        2 | 4 => 3,
        3 => 2,
        _ => return None,
    };
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = pixel[last];
    }
    Some(())
}

fn legacy_bump_image(source: Arc<aurora_render::preview::Image>, mode: u8) -> Option<Arc<aurora_render::preview::Image>> {
    let [width, height] = source.size;
    let pixels = width.checked_mul(height)? as usize;
    if !(1..=17).contains(&mode) || width == 0 || height == 0 || source.rgba.len() != pixels.checked_mul(4)? {
        return None;
    }
    let normals = if mode <= 2 {
        super::legacy_bump::normal_from_brightness(width as usize, height as usize, &source.rgba, mode == 2)?
    } else {
        let heights: Vec<_> = source.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[3]).collect();
        super::legacy_bump::normal_from_height(width as usize, height as usize, &heights, 64.0)?
    };
    // PASS_BUMP (deferred/bumpF.glsl) uses vertex Shininess, ignoring bump
    // alpha. Our shared material shader multiplies gloss by normal alpha;
    // opaque derived alpha preserves that reference behavior without changing
    // the alpha of explicit normal maps or the face's transparency.
    let rgba = normals.into_iter().flat_map(|[r, g, b, _]| [r, g, b, 255]).collect::<Vec<_>>();
    Some(Arc::new(aurora_render::preview::Image {
        size: [width, height],
        rgba: rgba.into(),
    }))
}

/// Generated on the decode worker, before staging may release CPU levels.
fn pick_mask_of(alpha: AlphaKind, mips: &[Level]) -> Option<PickMask> {
    let (w, h, rgba) = mips.first().filter(|_| alpha != AlphaKind::Opaque)?;
    PickMask::from_rgba(*w, *h, rgba)
}

/// [`texture_result`], staging the BC7 blocks of the chain (`compressed`)
/// instead of its RGBA8 levels when the job has them. Without room in the
/// staging memory, the RGBA8 chain stays for the main-thread write, as an
/// uncompressed texture.
fn texture_result_from<'a>(
    id: Uuid,
    Picture { level: discard, from }: Picture,
    mut mips: Vec<Level<'a>>,
    compressed: Option<Vec<Level<'a>>>,
    (alpha, alpha_channel): (AlphaKind, bool),
    pick_mask: Option<PickMask>,
    sculpt: Option<(Arc<SculptMap>, bool)>,
    pool: Option<&StagingPool>,
    nonblocking_rgba: bool,
) -> JobResult {
    trace::mark(trace::Step::Decoded, &id, discard, 0);
    let staged = pool.and_then(|pool| {
        let (format, chain) = match &compressed {
            Some(blocks) => (TexelFormat::Bc7, blocks),
            None => (TexelFormat::Rgba8, &mips),
        };
        if nonblocking_rgba && format == TexelFormat::Rgba8 {
            // The frame can take the RGBA levels directly if staging is
            // busy. BC7 blocks still need a staging region.
            StagedTexture::try_new(pool, chain)
        } else {
            StagedTexture::with_format(pool, format, chain)
        }
    });
    trace::mark(
        trace::Step::Staged,
        &id,
        discard,
        staged.as_ref().map_or(0, |s: &StagedTexture| s.bytes()),
    );
    if staged.is_some() {
        mips.retain(|m| m.0.max(m.1) <= 256);
    }
    JobResult::Texture {
        id,
        discard,
        from,
        mips: mips.into_iter().map(|(w, h, level)| (w, h, level.into_owned())).collect(),
        staged,
        alpha,
        alpha_channel,
        pick_mask,
        sculpt,
    }
}

/// Levels that own their bytes, as [`texture_result_from`] takes them.
fn owned_levels<'a>(levels: Vec<(u32, u32, Vec<u8>)>) -> Vec<Level<'a>> {
    levels.into_iter().map(|(w, h, level)| (w, h, Cow::Owned(level))).collect()
}

/// The number of a new request of a host bake, never given before: neither
/// an entry evicted since nor one refreshed takes the answer to an older one.
fn next_host_generation() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

fn next_asset_epoch(epoch: &mut u32) -> u32 {
    *epoch = epoch.wrapping_add(1);
    *epoch
}

pub struct RejectedSource {
    digest: [u8; 32],
    marker: Arc<RejectionMarker>,
    published: bool,
}

struct RejectionMarker {
    path: PathBuf,
    version: std::sync::OnceLock<[u8; 32]>,
}

impl RejectionMarker {
    // Both operations use the same stable lock, separate from the
    // atomically replaced file. Never lock a normal texture read or save.
    fn lock(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
        let file = std::fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("tex/.rejections.lock.tmp"))?;
        file.try_lock().map_err(std::io::Error::other)?;
        Ok(file)
    }

    fn retire(&self, dir: &std::path::Path) -> std::io::Result<bool> {
        let _lock = Self::lock(dir)?;
        match crate::cache::read_versioned(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            Err(e) => return Err(e),
            Ok((_, current)) if self.version.get() != Some(&current) => return Ok(false),
            Ok(_) => {}
        }
        crate::cache::remove(&self.path)?;
        Ok(true)
    }
}

struct RecordRetry {
    id: Uuid,
    digest: [u8; 32],
    marker: std::sync::Weak<RejectionMarker>,
    result: crossbeam_channel::Receiver<bool>,
    at: Instant,
    delay: Duration,
}

enum RecordChange {
    Retry([u8; 32], std::sync::Weak<RejectionMarker>, crossbeam_channel::Sender<bool>),
    RemoveDuplicate(Arc<RejectionMarker>),
}

/// Where the bytes of a texture go: in the pack, unless they are those that
/// a guard rejects. None: in a file of their own, without the pack.
type Destination = Option<(Arc<Pack>, Option<Arc<Invalidation>>)>;

enum CacheChange {
    Save(bool, Arc<Vec<u8>>, crate::cache::Reservation, Destination),
    Forget(Arc<Invalidation>),
    CheckReplacement(Arc<Invalidation>, Option<RecordChange>),
}

#[derive(Default)]
struct Invalidation {
    done: AtomicBool,
    /// Something that was to go is still there: a file, or the marker of one that
    /// was rejected.
    #[cfg(test)]
    refused: AtomicBool,
    // At most one record is needed per rejected digest. Interrupted
    // sessions can leave several. Transfer ownership to a later removal
    // or to the worker that finished this one, never both.
    rejections: Mutex<HashMap<[u8; 32], Arc<RejectionMarker>>>,
    // Empty for an explicit refresh, which invalidates every version.
    recovered: Vec<[u8; 32]>,
    // Keep only the original refresh token until its removal succeeds.
    refresh: Option<Arc<Invalidation>>,
    /// What was made of the source is there.
    pack: Option<Arc<Pack>>,
}

impl Invalidation {
    fn refreshing(&self) -> bool {
        self.recovered.is_empty() || self.refresh.as_ref().is_some_and(|p| !p.done.load(AtomicOrdering::Acquire))
    }

    fn digest(mut reader: impl std::io::Read) -> std::io::Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut buffer = [0; 8192];
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                return Ok(hash.finalize().into());
            }
            hash.update(&buffer[..n]);
        }
    }

    /// The cache is shared. Never unlink a source by name on restart:
    /// a different viewer may already have published good bytes. Even a
    /// good full file can be evicted before a rejected partial one.
    fn check_replacement(&self, dir: &std::path::Path, id: &Uuid) {
        if self.refreshing() {
            return;
        }
        // (rejected bytes in the pack give their place to the good ones)
        let in_pack = self
            .pack
            .as_ref()
            .is_some_and(|pack| texture_pack::has_good_file(pack, id, &self.recovered));
        let mut found = in_pack;
        for complete in [true, false] {
            let path = TextureStreamer::cache_path(dir, id, complete);
            let reader = match crate::cache::reader(&path) {
                Ok(reader) => reader,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) if crate::cache::size(&path) == Some(0) => continue,
                Err(_) => return,
            };
            if reader.is_empty() {
                continue;
            }
            let Ok(digest) = Self::digest(reader) else { return };
            if self.recovered.contains(&digest) {
                // (with good bytes in the pack, nothing else replaces a file
                // of the versions before it)
                if in_pack && CacheWrites::reclaim_rejected(dir, id, &digest) {
                    continue;
                }
                return;
            }
            found = true;
        }
        // An empty cache is not proof of replacement. Another viewer
        // may still have the rejected bytes in its write queue.
        if found {
            if let Some(pack) = &self.pack {
                texture_pack::forget_rejected(pack, id, &self.recovered);
            }
            self.finish(dir, true);
        }
    }

    fn take_records(&self) -> HashMap<[u8; 32], Arc<RejectionMarker>> {
        std::mem::take(&mut *self.rejections.lock().unwrap())
    }

    /// An explicit refresh covers the versions present when removal
    /// starts. A later publication still wins the locked check in retire.
    fn refresh_markers(&self, id: &Uuid) {
        // The frame can transfer ownership to another refresh. Never
        // hold the shared map over disk I/O or reclaim a moved marker.
        let markers = self.rejections.lock().unwrap().clone();
        for (digest, marker) in markers {
            let Ok((bytes, version)) = crate::cache::read_versioned(&marker.path) else {
                continue;
            };
            if marker.version.get() == Some(&version) || bytes.len() != 48 || &bytes[..16] != id.as_bytes() || bytes[16..] != digest {
                continue;
            }
            let mut records = self.rejections.lock().unwrap();
            if let Some(current) = records.get_mut(&digest)
                && Arc::ptr_eq(current, &marker)
            {
                *current = Arc::new(RejectionMarker {
                    path: marker.path.clone(),
                    version: version.into(),
                });
            }
        }
    }

    fn finish(&self, dir: &std::path::Path, removed: bool) {
        #[cfg(test)]
        self.refused.store(!removed, AtomicOrdering::Release);
        if removed {
            let mut records = self.take_records();
            records.retain(|_, marker| match marker.retire(dir) {
                Ok(retired) => !retired,
                Err(e) => {
                    log::warn!("texture cache: could not retire a rejected source: {e}");
                    true
                }
            });
            if records.is_empty() {
                self.done.store(true, AtomicOrdering::Release);
            } else {
                #[cfg(test)]
                self.refused.store(true, AtomicOrdering::Release);
                *self.rejections.lock().unwrap() = records;
            }
        }
    }
}

impl CacheChange {
    fn apply(self, dir: &std::path::Path, id: &Uuid) {
        match self {
            Self::Forget(pending) => {
                pending.refresh_markers(id);
                pending.finish(dir, remove_cached(dir, pending.pack.as_deref(), id));
            }
            Self::CheckReplacement(pending, change) => {
                match change {
                    Some(RecordChange::Retry(digest, marker, result)) => {
                        let Some(marker) = marker.upgrade() else { return };
                        let _ = result.send(CacheWrites::publish_rejection(dir, *id, &digest, &marker, true));
                    }
                    Some(RecordChange::RemoveDuplicate(marker)) => {
                        let _ = marker.retire(dir);
                    }
                    None => {}
                }
                pending.check_replacement(dir, id);
            }
            Self::Save(complete, bytes, _charge, Some((pack, guard))) => {
                let rejected = guard.as_ref().map_or(&[][..], |p| p.recovered.as_slice());
                texture_pack::keep_file(&pack, id, &bytes, complete, rejected);
            }
            Self::Save(complete, bytes, _charge, None) => {
                let mut path = TextureStreamer::cache_path(dir, id, complete);
                // Both paths seal and publish atomically. Keep a
                // usable partial file if publishing the full one fails.
                if crate::cache::write_queued(&path, &bytes).is_ok() && complete {
                    path.set_extension("part");
                    let _ = crate::cache::remove(path);
                }
            }
        }
    }
}

/// A housekeeping pass can have hundreds of JPEG 2000 files to save.
/// Queue at most two jobs ahead of the next reads and decodes. A texture
/// always goes to the same worker, including across passes and refreshes.
#[derive(Default)]
struct CacheWrites {
    /// The store's pack of decoded textures (`texture_pack.rs`).
    pack: Option<Arc<Pack>>,
    recovery: Option<crossbeam_channel::Receiver<HashMap<Uuid, Arc<Invalidation>>>>,
    // Recovery failed. Fetch from the grid and use in-memory sources
    // until the next session can verify the cache.
    bypass_reads: bool,
    lanes: [Arc<Mutex<CacheLane>>; 2],
    invalidating: HashMap<Uuid, Arc<Invalidation>>,
    // At most one timer and one in-flight write per unpublished digest.
    retries: VecDeque<RecordRetry>,
    queued: Arc<std::sync::atomic::AtomicU64>,
}

#[derive(Default)]
struct CacheLane {
    running: bool,
    batches: VecDeque<Vec<(Uuid, CacheChange)>>,
}

impl CacheWrites {
    // At most two full-sized source images, or many smaller ones.
    // Charge the allocation, including spare capacity for the next range.
    const LIMIT: u64 = 2 * MAX_IMAGE_DATA_SIZE;

    fn save(&self, complete: bool, bytes: &Arc<Vec<u8>>, to: Destination) -> Option<CacheChange> {
        let charge = crate::cache::Reservation::claim(&self.queued, bytes.capacity().max(1024), Self::LIMIT)?;
        Some(CacheChange::Save(complete, bytes.clone(), charge, to))
    }

    /// In `pack` when it serves, then with a look at the guard, if any.
    fn save_source(
        &self,
        id: Uuid,
        complete: bool,
        bytes: &Arc<Vec<u8>>,
        pack: Option<&Arc<Pack>>,
        writes: &mut Vec<(Uuid, CacheChange)>,
    ) -> bool {
        let guard = self.invalidating.get(&id);
        let to = pack.map(|pack| (pack.clone(), guard.cloned()));
        let Some(save) = self.save(complete, bytes, to) else { return false };
        writes.push((id, save));
        if let Some(pending) = guard.filter(|p| !p.recovered.is_empty()) {
            writes.push((id, CacheChange::CheckReplacement(pending.clone(), None)));
        }
        true
    }

    /// Protect against reacquisition during a refresh or removal of a
    /// corrupt source. The newest token covers earlier ones on this lane.
    /// A failed or interrupted removal leaves the disk entry untrusted
    /// until a successful refresh. Each new removal gets a new flag so
    /// completing a previous operation cannot clear a later one.
    fn invalidate(&mut self, id: Uuid, rejections: HashMap<[u8; 32], Arc<RejectionMarker>>) -> Arc<Invalidation> {
        let pending = Arc::new(Invalidation {
            rejections: Mutex::new(rejections),
            pack: self.pack.clone(),
            ..Default::default()
        });
        self.invalidating.insert(id, pending.clone());
        pending
    }

    fn forget(&mut self, id: Uuid) -> CacheChange {
        let records = self.invalidating.get(&id).map(|p| p.take_records()).unwrap_or_default();
        CacheChange::Forget(self.invalidate(id, records))
    }

    const REJECTED: &str = "tex/rejected";

    /// One installation-private name per asset and digest. All viewers
    /// publish atomically to the same path, including delayed retries.
    fn marker_path(dir: &std::path::Path, id: Uuid, digest: &[u8; 32]) -> PathBuf {
        use sha2::{Digest, Sha256};
        let tag = Sha256::new().chain_update(id.as_bytes()).chain_update(digest).finalize();
        let name = crate::cache::keyed_name(&Uuid::from_slice(&tag[..16]).unwrap());
        dir.join(Self::REJECTED).join(format!("{name}.tmp"))
    }

    /// A late save can republish the same bytes under a new cache key
    /// salt. Identify the rejected bytes independently of their encoding.
    fn record_rejection(dir: &std::path::Path, id: Uuid, bytes: &[u8]) -> RejectedSource {
        use sha2::{Digest, Sha256};
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        let path = Self::marker_path(dir, id, &digest);
        let marker = Arc::new(RejectionMarker {
            path,
            version: Default::default(),
        });
        let published = Self::publish_rejection(dir, id, &digest, &marker, false);
        RejectedSource { digest, marker, published }
    }

    fn publish_rejection(dir: &std::path::Path, id: Uuid, digest: &[u8; 32], marker: &RejectionMarker, retry: bool) -> bool {
        let mut record = [0; 48];
        record[..16].copy_from_slice(id.as_bytes());
        record[16..].copy_from_slice(digest);
        let publish = |retry: bool| -> std::io::Result<()> {
            std::fs::create_dir_all(dir.join(Self::REJECTED))?;
            let _lock = RejectionMarker::lock(dir)?;
            // A newer publication already protects this digest. A late
            // retry must neither replace it nor own its eventual cleanup.
            if retry {
                match crate::cache::read_versioned(&marker.path) {
                    Ok((bytes, _)) if bytes == record => return Ok(()),
                    Ok(_) => return Err(std::io::ErrorKind::InvalidData.into()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
            let version = crate::cache::write_versioned(&marker.path, &record)?;
            let _ = marker.version.set(version);
            Ok(())
        };
        match publish(retry) {
            Ok(()) => true,
            Err(e) => {
                if matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded)
                    && Self::reclaim_rejected(dir, &id, digest)
                    && publish(true).is_ok()
                {
                    return true;
                }
                log::warn!("texture {id}: could not record a rejected source: {e}");
                false
            }
        }
    }

    fn reclaim_rejected(dir: &std::path::Path, id: &Uuid, digest: &[u8; 32]) -> bool {
        let mut reclaimed = false;
        for complete in [true, false] {
            let path = TextureStreamer::cache_path(dir, id, complete);
            reclaimed |= crate::cache::reclaim_if(&path, |reader| Ok(Invalidation::digest(reader)? == *digest)).unwrap_or(false);
        }
        reclaimed
    }

    /// A maintenance pass never waits for the writer, nor does a failed
    /// file occupy a worker while backing off. Bound work after a full disk.
    fn retry_publications(&mut self, now: Instant, writes: &mut Vec<(Uuid, CacheChange)>) {
        // Rotate even when a write is slow. An earlier failure cannot
        // keep the rest of a full disk's backlog from getting a turn.
        for _ in 0..self.retries.len().min(8) {
            let mut retry = self.retries.pop_front().unwrap();
            let Some(pending) = self.invalidating.get(&retry.id) else {
                continue;
            };
            if pending.done.load(AtomicOrdering::Acquire) || retry.marker.strong_count() == 0 {
                continue;
            }
            if now < retry.at {
                self.retries.push_back(retry);
                continue;
            }
            match retry.result.try_recv() {
                Ok(true) => continue,
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    self.retries.push_back(retry);
                    continue;
                }
                _ => {}
            }
            let (tx, rx) = crossbeam_channel::bounded(1);
            retry.result = rx;
            retry.delay = (retry.delay * 2).min(Duration::from_secs(60));
            retry.at = now + retry.delay;
            let change = RecordChange::Retry(retry.digest, retry.marker.clone(), tx);
            writes.push((retry.id, CacheChange::CheckReplacement(pending.clone(), Some(change))));
            self.retries.push_back(retry);
        }
    }

    fn reject(&mut self, id: Uuid, record: RejectedSource) -> CacheChange {
        let previous = self.invalidating.get(&id);
        // A refresh already queued its removal. Issuing another one here
        // could delete a good replacement published between the two.
        let refresh = previous.and_then(|p| {
            if p.recovered.is_empty() {
                Some(p.clone())
            } else {
                p.refresh.clone()
            }
        });
        let mut records = previous.map(|p| p.take_records()).unwrap_or_default();
        let change = if record.published {
            records
                .insert(record.digest, record.marker.clone())
                .filter(|old| old.path != record.marker.path)
                .map(RecordChange::RemoveDuplicate)
        } else if let std::collections::hash_map::Entry::Vacant(slot) = records.entry(record.digest) {
            // Transfer ownership across refreshes. Once the marker is
            // retired, even a queued retry can no longer recreate it.
            let marker = Arc::downgrade(slot.insert(record.marker));
            let (tx, rx) = crossbeam_channel::bounded(1);
            self.retries.push_back(RecordRetry {
                id,
                digest: record.digest,
                marker: marker.clone(),
                result: rx,
                at: Instant::now() + HOUSEKEEPING_EVERY,
                delay: HOUSEKEEPING_EVERY,
            });
            Some(RecordChange::Retry(record.digest, marker, tx))
        } else {
            // Already recorded, or the same digest is backing off.
            None
        };
        let mut recovered = previous.map(|p| p.recovered.clone()).unwrap_or_default();
        if !recovered.contains(&record.digest) {
            recovered.push(record.digest);
        }
        let pending = Arc::new(Invalidation {
            rejections: Mutex::new(records),
            recovered,
            refresh,
            pack: self.pack.clone(),
            ..Default::default()
        });
        self.invalidating.insert(id, pending.clone());
        CacheChange::CheckReplacement(pending, change)
    }

    fn start_recovery(&mut self, dir: &std::path::Path) {
        if matches!(dir.join(Self::REJECTED).try_exists(), Ok(false)) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (dir, pack) = (dir.to_owned(), self.pack.clone());
        match std::thread::Builder::new().name("texture-recovery".into()).spawn(move || {
            super::jobs::background_pool_thread();
            match Self::resume_rejections(&dir, pack.as_ref()) {
                Ok(records) => {
                    let _ = tx.send(records);
                }
                Err(e) => log::warn!("texture cache: could not recover rejected sources: {e}"),
            }
        }) {
            Ok(_) => self.recovery = Some(rx),
            Err(e) => {
                self.bypass_reads = true;
                log::warn!("texture cache: could not start recovery, bypassing disk reads: {e}");
            }
        }
    }

    fn recovery_ready(&mut self) -> bool {
        let Some(rx) = &self.recovery else { return true };
        match rx.try_recv() {
            Ok(records) => {
                for (id, pending) in records {
                    // A refresh of an unheld ID can already be in the
                    // queue, but update cannot dispatch it before this
                    // handoff. Its removal must own the recovered paths.
                    if let Some(refresh) = self.invalidating.get(&id) {
                        refresh.rejections.lock().unwrap().extend(pending.take_records());
                    } else {
                        self.invalidating.insert(id, pending);
                    }
                }
            }
            Err(crossbeam_channel::TryRecvError::Empty) => return false,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.bypass_reads = true;
                log::warn!("texture cache recovery stopped, bypassing disk reads");
            }
        }
        self.recovery = None;
        true
    }

    /// Restore the guard before the first preview or fetch. Only this
    /// small directory is listed, never the texture cache. Pending records
    /// are temporary so LRU trimming cannot evict them ahead of the source.
    fn resume_rejections(dir: &std::path::Path, pack: Option<&Arc<Pack>>) -> std::io::Result<HashMap<Uuid, Arc<Invalidation>>> {
        let mut records = HashMap::<Uuid, Invalidation>::new();
        // Scan legacy UUID names first. A canonical name always wins,
        // including when two viewers recover an interrupted migration.
        let mut files = crate::cache::pending_files(dir, Self::REJECTED)?;
        files.sort_unstable();
        files.sort_by_key(|(path, _)| path.file_stem().is_some_and(|s| s.len() == aurora_assets::sealed::NAME_LEN));
        for (path, len) in files {
            // Ignore atomic_file's unpublished .aurora-*.tmp files.
            if len != aurora_assets::sealed::sealed_len(48)
                || !path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| Uuid::try_parse(s).is_ok())
            {
                continue;
            }
            match crate::cache::read_versioned(&path) {
                Ok((bytes, version)) => {
                    if let Some((id, hash)) = bytes.split_at_checked(16)
                        && let (Ok(id), Ok(hash)) = (Uuid::from_slice(id), hash.try_into())
                    {
                        let pending = records.entry(id).or_insert_with(|| Invalidation {
                            pack: pack.cloned(),
                            ..Default::default()
                        });
                        let marker = Arc::new(RejectionMarker {
                            path,
                            version: version.into(),
                        });
                        if let Some(duplicate) = pending.rejections.get_mut().unwrap().insert(hash, marker) {
                            let _ = duplicate.retire(dir);
                        } else {
                            pending.recovered.push(hash);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
        let mut active = HashMap::new();
        for (id, pending) in records {
            pending.check_replacement(dir, &id);
            if !pending.done.load(AtomicOrdering::Acquire) {
                active.insert(id, Arc::new(pending));
            }
        }
        Ok(active)
    }

    #[cfg(test)]
    fn retire_invalidations(&mut self) {
        self.retire_invalidations_with(|_| {});
    }

    fn retire_invalidations_with(&mut self, mut retired: impl FnMut(&Uuid)) {
        if !self.invalidating.is_empty() {
            self.invalidating.retain(|id, pending| {
                let done = pending.done.load(AtomicOrdering::Acquire);
                if done {
                    retired(id);
                }
                !done
            });
        }
    }

    fn queue(&self, jobs: &Jobs, dir: &std::path::Path, changes: impl IntoIterator<Item = (Uuid, CacheChange)>) {
        let mut batches = [Vec::new(), Vec::new()];
        let mask = usize::from(jobs.workers() >= 4);
        for (id, change) in changes {
            batches[id.as_bytes()[15] as usize & mask].push((id, change));
        }
        let mut start = Vec::new();
        for (lane, batch) in self.lanes.iter().zip(batches) {
            if !batch.is_empty() {
                let mut state = lane.lock().unwrap();
                state.batches.push_back(batch);
                if !state.running {
                    state.running = true;
                    start.push(lane.clone());
                }
            }
        }
        if start.is_empty() {
            return;
        }
        let dir = dir.to_owned();
        jobs.kept().spawn_many(start, move |lane| {
            loop {
                // Never hold the lock over a file operation. Switch to
                // idle under this same lock so no submission is stranded.
                let batch = {
                    let mut state = lane.lock().unwrap();
                    let Some(batch) = state.batches.pop_front() else {
                        state.running = false;
                        break;
                    };
                    batch
                };
                for (id, change) in batch {
                    super::jobs::caught(|| change.apply(&dir, &id));
                }
            }
            JobResult::Done
        });
    }
}

fn remove_source(dir: &std::path::Path, id: &Uuid) -> bool {
    let mut removed = true;
    for complete in [true, false] {
        if let Err(e) = crate::cache::remove(TextureStreamer::cache_path(dir, id, complete)) {
            log::warn!("texture {id}: its cached file could not be removed: {e}");
            removed = false;
        }
    }
    removed
}

/// A refresh (LLTextureCache::removeFromCache) forgets both the source
/// and what was made of it.
fn remove_cached(dir: &std::path::Path, pack: Option<&Pack>, id: &Uuid) -> bool {
    if let Some(pack) = pack {
        texture_pack::forget(pack, id);
    }
    remove_source(dir, id)
}

/// One decode: the texture, the level, and what to do with the result.
struct DecodeJob {
    id: Uuid,
    discard: u8,
    /// `Picture::from` of what it makes.
    from: usize,
    keep_pixels: bool,
    /// Compress to BC7 when the texture comes out of it unharmed.
    bc7: bool,
    /// It does not: its record said so.
    harmed: bool,
    nonblocking_rgba: bool,
    /// Where to keep what is read in the file, with the header of the image.
    cache: Option<(J2kInfo, Arc<Pack>)>,
}

/// What a texture is decoded from: its JPEG 2000 bytes, as many as are held,
/// or its record in the disk cache.
enum DecodeSource {
    File(Arc<Vec<u8>>),
    Record(Kept),
}

impl DecodeSource {
    /// Bytes that are in memory for it already.
    fn held(&self) -> usize {
        match self {
            Self::File(data) => data.len(),
            Self::Record(_) => 0,
        }
    }

    /// What the headers of the file say.
    fn info(&self) -> Option<J2kInfo> {
        match self {
            Self::File(data) => aurora_assets::j2k_info(data),
            Self::Record(kept) => Some(kept.head.info),
        }
    }

    /// Channels of the file: grey, grey and alpha, colours, or colours and
    /// alpha.
    fn components(&self) -> u8 {
        self.info().map_or(4, |info| info.components.clamp(1, 4))
    }
}

/// A decode that waits for a worker, with what it needs.
struct DecodeWork {
    /// (its level is that of the queue, which may have lowered it)
    job: DecodeJob,
    source: DecodeSource,
    /// `Entry::epoch`.
    epoch: u32,
    /// Decoded once already without success: a second failure condemns the data,
    /// in this store (that of the grid it was filed on, #7068).
    retry: Option<Arc<PathBuf>>,
    /// `Entry::filed`.
    number: u64,
    /// Made of a part of a download on its way.
    way: Option<OnItsWay>,
}

/// Staging memory a decode should take, its mips included: a byte a pixel
/// in BC7, four in RGBA8.
fn staging_bytes(info: Option<&J2kInfo>, discard: u8, bc7: bool) -> u64 {
    // (as `full_size`: what a header claims is added up here too)
    let (w, h) = info.filter(|i| i.is_of_a_texture()).map_or((1024, 1024), |i| (i.width, i.height));
    let pixels = u64::from((w >> discard).max(1)) * u64::from((h >> discard).max(1));
    pixels * if bc7 { 4 } else { 16 } / 3 + aurora_render::upload::STAGING_ALIGN
}

/// `picture`, for a texture that shows nothing, or a smaller one to begin
/// with when it is a large one and much `waiting` for the workers
/// (`turn::first_level`).
fn small_first(picture: Picture, info: &J2kInfo, bc7: bool, waiting: (u64, usize)) -> Picture {
    if picture.from != FINISHED {
        return picture;
    }
    let coarsest = info.levels.min(MAX_DISCARD_LEVEL);
    let staged = staging_bytes(Some(info), picture.level, bc7);
    Picture::finished(turn::first_level(picture.level, coarsest, staged, waiting))
}

/// What a decode at `level` costs (`Turn::cost`), of a file of which `held`
/// bytes are there, or of a record (0).
fn decode_cost(info: Option<&J2kInfo>, level: u8, bc7: bool, held: usize) -> u64 {
    let read = info.map_or(held, |info| held.min(aurora_assets::bytes_for_discard(info, level)));
    turn::decode_cost(staging_bytes(info, level, bc7), read)
}

/// A decode that a frame is about to file.
struct NewDecode {
    turn: Turn,
    id: Uuid,
    picture: Picture,
    /// Made smaller than wanted to begin with (`small_first`).
    small: bool,
    /// Made of its record, not of its file.
    kept: Option<Kept>,
}

/// Those of a frame.
struct ToDecode {
    now: Instant,
    bc7: bool,
    /// What waits for the workers costs so much, these included.
    waiting: u64,
    workers: usize,
    new: Vec<NewDecode>,
}

/// A texture shows nothing, and no picture of it is on its way to the GPU;
/// it may then be shown small to begin with.
struct Grey {
    is: bool,
    may_be_small: bool,
}

impl ToDecode {
    /// Adds the decode of `picture`, or of a smaller one to begin with.
    fn push(&mut self, id: Uuid, e: &Entry, grey: Grey, picture: Picture, info: Option<&J2kInfo>, kept: Option<Kept>) {
        let bc7 = self.bc7 && !e.keep_rgba;
        let wanted = picture.level;
        let picture = match info {
            Some(info) if grey.is && grey.may_be_small && !e.ahead() && !e.keep_pixels && !e.only_held() => {
                small_first(picture, info, bc7, (self.waiting, self.workers))
            }
            _ => picture,
        };
        let held = if kept.is_some() { 0 } else { e.data.len() };
        let turn = Turn {
            ahead: e.ahead(),
            first: grey.is && !e.only_held(),
            pixels: e.priority_pixels(e.rank_px(), self.now),
            cost: decode_cost(info, picture.level, bc7, held),
            seq: e.held_turn().unwrap_or(self.new.len() as u64),
        };
        self.waiting = self.waiting.saturating_add(turn.cost);
        self.new.push(NewDecode {
            turn,
            id,
            picture,
            small: picture.level > wanted,
            kept,
        });
    }
}

/// The JPEG 2000 data of a texture from the disk cache, whole or in part.
fn read_job(dir: &std::path::Path, pack: Option<&Pack>, request: &CacheRead) -> JobResult {
    let id = request.id;
    trace::mark(trace::Step::Looking, &id, 0, 0);
    let rejected = request.rejected.as_deref().map_or(&[][..], |p| p.recovered.as_slice());
    let found = stored_file(pack, &id, || TextureStreamer::cache_path(dir, &id, true), rejected);
    let (data, complete) = found.map_or((None, false), |(data, complete)| (Some(data), complete));
    trace::mark(trace::Step::Looked, &id, 0, data.as_ref().map_or(0, Vec::len) as u64);
    JobResult::TextureCache { id, data, complete }
}

/// The file of a texture in the disk cache, or its first bytes, and whether
/// they are all of them: in the pack, or in the two files that it had before
/// the pack, and has without it (`path`: the whole one). `rejected`: digests of
/// bytes that are not to be used.
fn stored_file(pack: Option<&Pack>, id: &Uuid, path: impl FnOnce() -> PathBuf, rejected: &[[u8; 32]]) -> Option<(Vec<u8>, bool)> {
    use sha2::{Digest, Sha256};
    let usable = |data: &[u8]| !data.is_empty() && (rejected.is_empty() || !rejected.contains(&Sha256::digest(data).into()));
    let in_pack = pack.and_then(|pack| texture_pack::file(pack, id)).filter(|(data, _)| usable(data));
    if in_pack.as_ref().is_some_and(|(_, whole)| *whole) {
        return in_pack;
    }
    let mut path = path();
    if let Ok(data) = crate::cache::read_touch_if(&path, usable) {
        return Some((data, true));
    }
    path.set_extension("part");
    let part = crate::cache::read_touch_if(&path, usable).ok();
    let held = in_pack.as_ref().map_or(0, |(data, _)| data.len());
    match part.filter(|part| part.len() > held) {
        Some(part) => Some((part, false)),
        None => in_pack,
    }
}

/// The map of a sculpt in the format of its file, out of the RGBA pixels made
/// from it: [`to_rgba`] undone, which loses nothing.
fn sculpt_map(components: u8, width: usize, height: usize, rgba: &[u8]) -> Arc<SculptMap> {
    let texels = rgba.as_chunks::<4>().0.iter();
    let pixels = match components {
        1 => texels.map(|t| t[0]).collect(),
        2 => texels.flat_map(|t| [t[0], t[3]]).collect(),
        3 => texels.flat_map(|t| [t[0], t[1], t[2]]).collect(),
        _ => rgba.to_vec(),
    };
    Arc::new(SculptMap {
        width: width as u32,
        height: height as u32,
        components,
        pixels,
    })
}

/// When a decode began, for the load's totals and the profile.
#[derive(Clone, Copy)]
struct Began {
    at: Instant,
    timer: Option<Instant>,
}

impl Began {
    fn now() -> Self {
        Self {
            at: Instant::now(),
            timer: crate::deep_profile::timer(),
        }
    }

    /// No earlier than when its worker `ended` the one before it. A worker has
    /// several small ones in hand at once: what it did until then is in the time
    /// of that one, and would count once more in that of each of the others.
    fn no_earlier_than(self, ended: Option<Instant>) -> Self {
        let Some(ended) = ended else { return self };
        Self {
            at: self.at.max(ended),
            timer: self.timer.map(|timer| timer.max(ended)),
        }
    }
}

/// One decode, from the bytes to the staging memory, on this thread alone.
#[cfg(test)]
fn decoded(mut job: DecodeJob, data: &[u8], pool: Option<&StagingPool>, meter: &DecodeMeter) -> JobResult {
    let (id, began, mut result) = (job.id, Began::now(), None);
    let source = DecodeSource::File(Arc::new(data.to_vec()));
    let order = workshop::Order {
        want: want_of(&mut job, pool.is_some()),
        ..workshop::Order::new(Arc::new(data.to_vec()), job.discard.into())
    };
    let mut made = workshop::Workshop::new().one(order, &workshop::Nobody);
    handed(job, &source, made.as_mut().map_err(|e| &*e), pool, meter, began, &mut |made| {
        result = Some(made)
    });
    result.unwrap_or(JobResult::TextureFailed { id, rejection: None })
}

/// What to make for a job, `staged` when the staging memory is there. The job
/// says from then on whether blocks are asked for: whoever ends it may have
/// other memory, or none.
fn want_of(job: &mut DecodeJob, staged: bool) -> workshop::Want {
    job.bc7 &= staged;
    // (a provisional picture would show blurred for good on the next visits)
    let kept = job.cache.as_ref().filter(|_| job.from == FINISHED);
    workshop::Want {
        bc7: job.bc7,
        cutoff: alpha_coverage_on().then_some(aurora_render::MASK_CUTOFF),
        record: kept.is_some_and(|(_, pack)| texture_pack::wants(pack, &job.id, job.discard)),
        ..Default::default()
    }
}

/// Hands the result of a decode, whose levels and blocks were made along with
/// the pixels, then gives its record to the disk cache.
fn handed(
    job: DecodeJob,
    source: &DecodeSource,
    made: Result<&mut workshop::Made, &aurora_j2k::picture::Error>,
    pool: Option<&StagingPool>,
    meter: &DecodeMeter,
    began: Began,
    hand: &mut dyn FnMut(JobResult),
) {
    let DecodeJob {
        id,
        discard,
        from,
        keep_pixels,
        bc7,
        harmed,
        nonblocking_rgba,
        cache,
    } = job;
    let took = began.at.elapsed();
    let made = match made {
        Ok(made) => made,
        Err(e) => {
            log::debug!("texture {id} decode failed at discard {discard}: {e:?}");
            hand(JobResult::TextureFailed { id, rejection: None });
            return;
        }
    };
    let picture = made.picture();
    let alpha = match picture.alpha {
        aurora_j2k::Class::Opaque => AlphaKind::Opaque,
        aurora_j2k::Class::Mask => AlphaKind::Mask,
        aurora_j2k::Class::Blend => AlphaKind::Blend,
    };
    let size = |l: &aurora_j2k::picture::Mip| (l.width as u32, l.height as u32);
    let compressed: Option<Vec<Level>> = picture.packed.map(|blocks| {
        let mut rest = blocks;
        let level = |l| {
            let (w, h) = size(l);
            let (level, left) = rest.split_at((w.div_ceil(4) * h.div_ceil(4)) as usize * 16);
            rest = left;
            (w, h, Cow::Borrowed(level))
        };
        picture.levels.iter().map(level).collect()
    });
    let mips = picture.levels.iter().map(|l| {
        let (w, h) = size(l);
        (w, h, Cow::Borrowed(&picture.pixels[l.start..l.start + 4 * l.width * l.height]))
    });
    let mips: Vec<Level> = mips.collect();
    let pixels = picture.levels.first().map_or(0, |l| l.width * l.height);
    // Only the whole file, or its record, gives a shape: who takes one takes it
    // once, and would keep a blurred one. Its first bytes give what stands in for
    // it. (By the level asked: those of a file that is not halved give level 0
    // whatever they are asked.)
    let whole = (discard, from) == (0, FINISHED);
    let sculpt = picture.levels.first().filter(|_| keep_pixels).map(|l| {
        let texels = &picture.pixels[l.start..l.start + 4 * pixels];
        (sculpt_map(source.components(), l.width, l.height, texels), whole)
    });
    let applied = picture.discard as u8;
    let alpha = (alpha, picture.has_alpha_channel);
    let pick_mask = pick_mask_of(alpha.0, &mips);
    // BC7 was tried (`want_of`), and harms this texture. A small level alone
    // cannot tell us about the larger ones.
    let refused = bc7
        && compressed.is_none()
        && mips
            .first()
            .is_some_and(|&(w, h, _)| TexelFormat::Bc7.fits(w, h) && w.max(h) >= KEEP_RGBA_FROM);
    let shown = Picture { level: applied, from };
    let result = texture_result_from(id, shown, mips, compressed, alpha, pick_mask, sculpt, pool, nonblocking_rgba);
    let as_blocks = matches!(&result, JobResult::Texture { staged: Some(s), .. } if s.format == TexelFormat::Bc7);
    meter.add(applied, pixels as u64, took, began.at.elapsed() - took, as_blocks);
    if matches!(source, DecodeSource::Record(_)) {
        meter.of_a_record();
    }
    crate::deep_profile::texture_decoded(began.timer);
    // (before the frame has it: `texture_pack::forget`)
    let _keeping = cache.is_some().then(texture_pack::keeping);
    hand(result);
    if let Some((info, pack)) = cache
        && let DecodeSource::File(file) = source
        && let Some(record) = made.record()
    {
        let head = texture_pack::Head {
            info,
            finest: applied,
            harmed: harmed || refused,
        };
        texture_pack::write(&pack, &id, &head, file, record);
    }
}

#[cfg(test)]
mod tests {
    use super::super::jobs::classify_texture_alpha;
    use super::*;

    #[test]
    fn only_a_single_worker_with_a_cached_rgba_decision_skips_the_staging_wait() {
        let mut e = entry(None, 100.0);
        assert!(!e.stage_rgba_without_waiting(1));
        // (as its record says)
        e.keep_rgba = true;
        assert!(e.stage_rgba_without_waiting(1));
        for workers in [2, 8, 22] {
            assert!(!e.stage_rgba_without_waiting(workers));
        }
        drop(e.forget(1));
        assert!(!e.stage_rgba_without_waiting(1));
    }

    #[test]
    fn a_size_that_no_texture_has_counts_as_not_known() {
        let told = |side| {
            let mut e = entry(None, 0.0);
            e.info = Some(J2kInfo { levels: 0, ..file(side) });
            (full_size(&e), bytes_at(&e, 0, false), staging_bytes(e.info.as_ref(), 0, false))
        };
        let (size, card, staged) = told(8192);
        assert!(size == Some((8192, 8192)) && card > 256 << 20 && staged > 256 << 20);
        let not_known = (None, 0, staging_bytes(None, 0, false));
        assert_eq!([8193, 1 << 20, 1 << 31, u32::MAX].map(told), [not_known; 4]);
    }

    #[test]
    fn the_map_of_a_sculpt_has_the_channels_of_its_file() {
        let bytes: Vec<u8> = (1..=24).collect();
        for components in 1..=4 {
            let file = &bytes[..6 * usize::from(components)];
            let map = sculpt_map(components, 3, 2, &super::super::jobs::to_rgba(components, file, 6));
            assert_eq!((map.width, map.height, map.components), (3, 2, components));
            assert_eq!(map.pixels, file);
        }
    }

    #[test]
    fn lossless_rgba_decode_keeps_texels_mips_and_pick_planes_with_or_without_a_sculpt() {
        // Top-down JPEG 2000 rows. Swap the hits on each side of the
        // picking cutoff halfway down so both planes expose a flipped row.
        let mut pixels = vec![0u8; 32 * 16 * 4];
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % 32, i / 32);
            let alpha = if y < 8 { [32, 33, 0, 255] } else { [33, 32, 255, 0] };
            *p = [x as u8, y as u8, (x + y) as u8, alpha[x % 4]];
        }
        let data = aurora_assets::j2k::encode_texture_j2k(32, 16, 4, &pixels, true).expect("lossless RGBA");
        for keep_pixels in [false, true] {
            let job = DecodeJob {
                id: Uuid::from_u128(874),
                discard: 0,
                from: FINISHED,
                keep_pixels,
                bc7: false,
                harmed: false,
                nonblocking_rgba: false,
                cache: None,
            };
            let JobResult::Texture {
                mips,
                alpha,
                alpha_channel,
                pick_mask,
                sculpt,
                ..
            } = decoded(job, &data, None, &DecodeMeter::default())
            else {
                panic!("lossless RGBA decode failed");
            };
            assert!(alpha_channel);
            assert_eq!(alpha, AlphaKind::Blend);
            assert_eq!(mips.len(), 6);
            assert_eq!((mips[0].0, mips[0].1), (32, 16));
            assert_eq!(mips[0].2, pixels);
            // Alpha rounds up at each level under either RGB filter.
            assert_eq!((mips[1].2[3], mips[1].2[7]), (33, 128));
            assert_eq!(mips[5].2[3], 81);
            let mask = pick_mask.expect("blend pick mask");
            assert_eq!(mask.open(), 0.5);
            // Coarse plane first, then full resolution. Both start at the bottom.
            assert_eq!(&mask.bits[..8], &[255; 8]);
            assert_eq!(&mask.bits[8..16], &[0; 8]);
            assert_eq!(&mask.bits[16..48], &[0x55; 32]);
            assert_eq!(&mask.bits[48..], &[0xaa; 32]);
            assert_eq!(sculpt.is_some(), keep_pixels);
            if let Some((map, whole)) = sculpt {
                assert!(whole);
                assert_eq!((map.width, map.height, map.components), (32, 16, 4));
                assert_eq!(map.pixels, pixels);
            }
        }
    }

    #[test]
    fn saved_material_local_maps_replace_earlier_asset_placeholders_and_reload_in_place() {
        let mut textures = TextureStreamer::new(PathBuf::new());
        let mut table = Slots::default();
        // (the maps of a material, in the order it reads them)
        let maps = [ReadAs::Color, ReadAs::Relief, ReadAs::Surface, ReadAs::Glow];
        let ids = std::array::from_fn::<_, 4, _>(|i| Uuid::from_u128(900 + i as u128));
        for (i, id) in ids.into_iter().enumerate() {
            let mut pending = entry(None, 100.0);
            pending.slot = 20 + i as u32;
            textures.entries.insert(id, pending);
            assert_eq!(
                textures.acquire_known(&mut table, id, &TexSource::Asset, maps[i]),
                Some(20 + i as u32)
            );
            textures.register_local_image(id, 30 + i as u32, AlphaKind::Opaque, false);
            assert_eq!(
                textures.acquire_known(&mut table, id, &TexSource::Asset, maps[i]),
                Some(30 + i as u32)
            );
        }
        let mut changed = Vec::new();
        textures.take_reslotted(&mut changed);
        assert_eq!(changed, ids, "already-built material users are rebuilt with the local maps");
        for (i, id) in ids.into_iter().enumerate() {
            textures.register_local_image(id, 30 + i as u32, AlphaKind::Opaque, false);
        }
        changed.clear();
        textures.take_reslotted(&mut changed);
        assert!(changed.is_empty(), "pixel-only reloads keep the same GPU bindings");
        // what a projector asks each frame (`Scene::projected_texture`)
        assert_eq!(textures.drawn_slot(&ids[0]), Some(30), "the local image first");
        textures.unregister_local(&ids[0]);
        textures.take_reslotted(&mut changed);
        assert_eq!(changed, [ids[0]]);
        assert_eq!(textures.acquire_known(&mut table, ids[0], &TexSource::Asset, maps[0]), Some(20));
        assert_eq!(textures.drawn_slot(&ids[0]), Some(20));
        textures.entries.get_mut(&ids[0]).unwrap().slot = 25;
        assert_eq!(textures.drawn_slot(&ids[0]), Some(25), "the slot it was given since");
        assert_eq!(textures.drawn_slot(&aurora_prim::te::BLANK_TEXTURE), Some(NO_SLOT));
        assert_eq!(textures.drawn_slot(&Uuid::from_u128(1)), None);
    }

    /// Only a particle with no picture is the soft dot (`picture` in
    /// particles.rs says whose rule it is). "Blank" is a white picture, so a
    /// ribbon of it (a car's skid marks) is one line, not a dot per link; an
    /// invisible one shows nothing.
    #[test]
    fn a_blank_particle_is_plain_white_and_only_one_without_picture_is_a_dot() {
        use aurora_prim::te::{BLANK_NORMAL, BLANK_TEXTURE, IMG_DEFAULT, TRANSPARENT_TEXTURE};
        use aurora_render::textures::{FLAT_NORMAL, MISSING, TRANSPARENT, WHITE};
        let mut textures = TextureStreamer::new(PathBuf::new());
        assert_eq!(textures.particle_slot(&Uuid::nil()), None);
        assert_eq!(textures.particle_slot(&BLANK_TEXTURE), Some(WHITE));
        assert_eq!(textures.particle_slot(&BLANK_NORMAL), Some(FLAT_NORMAL));
        assert_eq!(textures.particle_slot(&TRANSPARENT_TEXTURE), Some(TRANSPARENT));
        assert_eq!(textures.particle_slot(&IMG_DEFAULT), Some(MISSING));
        // a picture of the grid, or of the disk: once it is there
        let id = Uuid::from_u128(77);
        assert_eq!(textures.particle_slot(&id), None);
        textures.register_local_image(id, 30, AlphaKind::Opaque, false);
        assert_eq!(textures.particle_slot(&id), Some(30));
        // the table was full: no slot, so not the white of "Blank" either
        textures.register_local_image(id, NO_SLOT, AlphaKind::Opaque, false);
        assert_eq!(textures.particle_slot(&id), None);
    }

    #[test]
    fn a_refused_upload_waits_for_the_page_try_and_at_least_a_second() {
        let now = Instant::now();
        let s = Duration::from_secs;
        assert_eq!(memory_retry_at(now + s(8), now), now + s(8));
        // a try already due: no decode again in the same second
        assert_eq!(memory_retry_at(now, now), now + MEMORY_RETRY_MIN);
        assert_eq!(memory_retry_at(now - s(3), now), now + MEMORY_RETRY_MIN);
    }

    #[test]
    fn the_memory_waits_warn_once_and_say_when_none_waits() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut w = MemoryWaits::default();
        assert!(w.refused(a), "the first refusal warns");
        assert!(!w.refused(a), "refused again: no second warning");
        assert!(!w.refused(b));
        assert!(!w.uploaded(a), "one still waits");
        assert!(!w.uploaded(a), "not waiting any more");
        assert!(w.uploaded(b), "the last one went");
        // a texture no longer wanted waits no more, and says so once
        assert!(w.refused(a));
        assert!(!w.retain(|_| true));
        assert!(w.retain(|_| false));
        assert!(!w.retain(|_| false), "nothing was waiting");
        assert!(!w.uploaded(a), "a pruned texture is not counted");
    }

    #[test]
    fn alpha_just_under_opaque_is_kept_though_classed_opaque() {
        let flat = |a: u8| [90, 120, 200, a].repeat(16 * 16);
        for a in 250..255 {
            assert_eq!(classify_texture_alpha(&flat(a), true), (AlphaKind::Opaque, true), "alpha {a}");
        }
        // Really opaque, or an alpha that JPEG 2000 did not carry.
        assert_eq!(classify_texture_alpha(&flat(255), true), (AlphaKind::Opaque, false));
        assert_eq!(classify_texture_alpha(&flat(250), false), (AlphaKind::Opaque, false));
        assert_eq!(classify_texture_alpha(&flat(0), true), (AlphaKind::Mask, true));
        assert_eq!(classify_texture_alpha(&flat(128), true), (AlphaKind::Blend, true));
    }

    #[test]
    fn standard_bump_height_uses_the_last_source_component() {
        for (components, source) in [
            (1, vec![17, 203]),
            (2, vec![8, 17, 9, 203]),
            (3, vec![8, 9, 17, 10, 11, 203]),
            (4, vec![8, 9, 10, 17, 11, 12, 13, 203]),
        ] {
            let mut rgba = super::super::jobs::to_rgba(components, &source, 2);
            heights_to_alpha(components, &mut rgba).expect("a file has 1 to 4");
            assert_eq!([rgba[3], rgba[7]], [17, 203], "{components} components");
        }
        assert!(heights_to_alpha(0, &mut []).is_none() && heights_to_alpha(5, &mut []).is_none());

        let mono = [0, 80, 200, 20, 180, 40, 100, 255, 60];
        let mut rgba = super::super::jobs::to_rgba(1, &mono, 9);
        heights_to_alpha(1, &mut rgba).expect("one-component height");
        let normal = legacy_bump_image(
            Arc::new(aurora_render::preview::Image {
                size: [3, 3],
                rgba: rgba.into(),
            }),
            9,
        )
        .expect("generated normal");
        assert!(normal.rgba.as_chunks::<4>().0.iter().any(|p| p[0] != 128 || p[1] != 128));
        assert_eq!(
            normal.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>(),
            vec![255; mono.len()],
            "texture-entry bump does not modulate Shininess"
        );
    }

    #[test]
    fn standard_bump_worker_keeps_last_component_of_real_j2k() {
        let source_pixels: Vec<u8> = (0..64 * 64).flat_map(|i| [30, 90, ((i % 64) * 3) as u8]).collect();
        let encoded = aurora_assets::j2k::encode_texture_j2k(64, 64, 3, &source_pixels, true).expect("lossless source");
        let source = PreviewSource {
            local: None,
            bytes: Arc::new(encoded),
            whole: true,
            jpeg: PathBuf::new(),
            pack: None,
            decoded: Some(0),
            size: Some((64, 64)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        let image = source.standard_bump_image(Uuid::new_v4(), 9).expect("preset source");
        assert_eq!(image.size, [64, 64]);
        for (source, pixel) in source_pixels.as_chunks::<3>().0.iter().zip(image.rgba.as_chunks::<4>().0) {
            assert_eq!(pixel[3], source[2]);
        }
    }

    #[test]
    fn legacy_bump_revision_tracks_levels_finer_than_the_preview() {
        let source = |decoded| PreviewSource {
            local: None,
            bytes: Arc::new(Vec::new()),
            whole: false,
            jpeg: PathBuf::new(),
            pack: None,
            decoded: Some(decoded),
            size: Some((1024, 1024)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        assert_eq!(source(0).image_revision(), source(1).image_revision());
        assert_ne!(source(0).bake_revision(), source(1).bake_revision());
    }

    #[test]
    fn generated_legacy_bumps_use_diffuse_luminance_or_standard_alpha() {
        let pixels: Arc<[u8]> = (0u8..9)
            .flat_map(|i| [i.wrapping_mul(27), i.wrapping_mul(13), i.wrapping_mul(41), i.wrapping_mul(17)])
            .collect::<Vec<_>>()
            .into();
        let source = Arc::new(aurora_render::preview::Image {
            size: [3, 3],
            rgba: pixels,
        });
        let brightness = legacy_bump_image(source.clone(), 1).expect("brightness map");
        let darkness = legacy_bump_image(source.clone(), 2).expect("darkness map");
        let standard = legacy_bump_image(source.clone(), 9).expect("standard map");
        assert_ne!(&*brightness.rgba, &*darkness.rgba);
        assert_ne!(&*brightness.rgba, &*standard.rgba);
        for (((src, standard), brightness), darkness) in source
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(standard.rgba.as_chunks::<4>().0)
            .zip(brightness.rgba.as_chunks::<4>().0)
            .zip(darkness.rgba.as_chunks::<4>().0)
        {
            let _ = src;
            assert_eq!([standard[3], brightness[3], darkness[3]], [255; 3]);
        }
    }

    #[test]
    fn wearable_bakes_use_the_record_without_the_file_and_upgrade_progressively() {
        let id = Uuid::new_v4();
        let cache = texture_pack::Bench::new();
        let file = Arc::new(textured(512));
        cache.keep(id, &file, 0, false);
        let source = |decoded, bytes| PreviewSource {
            local: None,
            bytes: Arc::new(vec![0; bytes]),
            whole: false,
            jpeg: PathBuf::new(),
            pack: Some(cache.textures()),
            decoded,
            size: Some((512, 512)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        assert!(
            source(Some(1), 0).bake_ready(id),
            "coarse resident maps must not block all wearables"
        );
        for (level, side) in [(1, 256), (0, 512)] {
            let image = source(Some(level), 0).bake_image(id).expect("made from its record");
            assert_eq!(
                image.size, [side; 2],
                "bakes retain full source resolution above the UI thumbnail limit"
            );
            let expected = aurora_assets::j2k::decode_shown(&file, level).unwrap();
            assert!(*image.rgba == *expected.rgba(), "what the file gives, to the bit");
        }
        assert_ne!(source(Some(0), 0).bake_revision(), source(Some(1), 0).bake_revision());
        assert_eq!(
            source(Some(1), 0).bake_revision(),
            source(Some(1), 500).bake_revision(),
            "packets do not restart an unchanged bake"
        );
        let transparent = aurora_prim::te::TRANSPARENT_TEXTURE;
        assert!(source(None, 0).bake_ready(transparent));
        assert_eq!(
            source(None, 0).bake_image(transparent).expect("built-in transparent").rgba.as_ref(),
            &[0; 4]
        );
        assert!(!source(None, 0).bake_ready(id));
    }

    #[test]
    fn a_picture_comes_from_a_fine_record_then_from_the_file_then_from_a_coarse_record() {
        let id = Uuid::new_v4();
        let cache = texture_pack::Bench::new();
        let file = Arc::new(textured(512));
        let source = |decoded, bytes: &Arc<Vec<u8>>| PreviewSource {
            local: None,
            bytes: bytes.clone(),
            whole: true,
            jpeg: PathBuf::new(),
            pack: Some(cache.textures()),
            decoded,
            size: None,
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        let side = |image: Option<Arc<aurora_render::preview::Image>>| image.map(|image| image.size[0]);
        let nothing = Arc::default();
        cache.keep(id, &file, 2, false);
        // (its bytes are finer, and used only once a finished level is said to
        // be in them)
        assert_eq!(side(source(Some(0), &file).bake_image(id)), Some(512));
        assert_eq!(side(source(None, &file).bake_image(id)), Some(128));
        assert_eq!(side(source(Some(0), &nothing).bake_image(id)), Some(128));
        assert_eq!(side(source(Some(0), &nothing).image(id)), Some(128));
        assert_eq!(side(source(Some(0), &nothing).standard_bump_image(id, 9)), Some(128));
        // an export never takes a coarser one for the texture
        for (level, expected) in [(0, None), (2, Some(128)), (3, Some(64))] {
            assert_eq!(side(source(Some(level), &nothing).inspector_image(id)), expected, "{level}");
        }
        assert_eq!(side(source(Some(0), &file).inspector_image(id)), Some(512));
        // a window has a finer one than what the world shows, if there is one
        assert_eq!(side(source(Some(3), &file).image(id)), Some(128));
        cache.keep(id, &file, 0, false);
        assert_eq!(side(source(Some(3), &nothing).image(id)), Some(256));
        assert_eq!(side(source(Some(3), &nothing).bake_image(id)), Some(64));
        // a record that turns out damaged is as if it was not there
        cache.damage(id, &file, 0);
        assert_eq!(side(source(Some(1), &file).bake_image(id)), Some(256));
        assert!(cache.kept(id).is_none());
    }

    #[test]
    fn local_pixels_are_shared_refreshed_and_released_without_a_download() {
        let mut textures = TextureStreamer::new(PathBuf::new());
        let id = Uuid::new_v4();
        let image = |color: [u8; 4]| {
            Arc::new(aurora_render::preview::Image {
                size: [1, 1],
                rgba: color.to_vec().into(),
            })
        };
        let first = image([255, 0, 0, 100]);
        textures.set_local_pixels(id, first.clone());
        let source = textures.preview_source(&id);
        let revision = source.image_revision();
        assert!(Arc::ptr_eq(&source.inspector_image(id).expect("bake pixels"), &first));
        assert!(Arc::ptr_eq(&textures.preview_source(&id).image(id).expect("UI pixels"), &first));
        let second = image([0, 0, 255, 200]);
        textures.set_local_pixels(id, second.clone());
        assert_ne!(textures.preview_source(&id).image_revision(), revision);
        assert!(Arc::ptr_eq(
            &textures.preview_source(&id).inspector_image(id).expect("reloaded pixels"),
            &second
        ));
        textures.unregister_local(&id);
        assert!(textures.preview_source(&id).local.is_none());
        assert!(
            !textures.entries.contains_key(&id),
            "no asset fetch or disk cache entry for local pixels"
        );
    }

    #[test]
    fn preview_images_ignore_the_budget_moving_finer_levels() {
        let source = |bytes: usize, decoded: Option<u8>| PreviewSource {
            local: None,
            bytes: Arc::new(vec![0; bytes]),
            whole: false,
            jpeg: PathBuf::new(),
            pack: None,
            decoded,
            size: Some((1024, 1024)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        // 1024 px: the previews decode level 2 (256 px)
        let held = source(90_000, Some(0)).image_revision();
        assert_eq!(held, source(40_000, Some(1)).image_revision());
        assert_eq!(held, source(20_000, Some(2)).image_revision());
        assert_ne!(held, source(5_000, Some(3)).image_revision(), "a coarser level shows");
        assert_ne!(source(5_000, None).image_revision(), source(9_000, None).image_revision());
        assert_ne!(source(90_000, Some(0)).revision(), source(40_000, Some(1)).revision());
    }

    #[test]
    fn builtin_transparent_texture_has_an_alpha_channel_before_it_is_loaded() {
        let textures = TextureStreamer::new(PathBuf::new());
        for id in [
            aurora_prim::te::TRANSPARENT_TEXTURE,
            super::super::avatar::IMG_INVISIBLE,
            aurora_prim::te::WATER_EXCLUSION_TEXTURE,
        ] {
            assert_eq!(textures.has_alpha_channel(&id), Some(true), "{id}");
            assert_eq!(textures.default_alpha_mode(&id), alpha_mode::BLEND, "{id}");
        }
        for id in [Uuid::nil(), aurora_prim::te::BLANK_TEXTURE] {
            assert_eq!(textures.has_alpha_channel(&id), None, "{id}");
            assert_eq!(textures.default_alpha_mode(&id), alpha_mode::NONE, "{id}");
        }
    }

    #[test]
    fn packed_pick_planes_match_bottom_up_texels() {
        for (w, h) in [(16usize, 1usize), (32, 3), (64, 4), (31, 5)] {
            let mut rgba = vec![255; w * h * 4];
            for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                pixel[3] = [32, 0, 33, 255, 31, 34, 32][i % 7];
            }
            let mask = PickMask::from_rgba(w as u32, h as u32, &rgba).unwrap();
            let coarse = (w.div_ceil(2) * h.div_ceil(2)).div_ceil(8);
            let mut expected = vec![0; coarse + (w * h).div_ceil(8)];
            let mut solid = 0;
            for y in 0..h {
                for x in 0..w {
                    if rgba[((h - 1 - y) * w + x) * 4 + 3] > 32 {
                        solid += 1;
                        let bit = y * w + x;
                        expected[coarse + bit / 8] |= 1 << (bit % 8);
                        if x % 2 == 0 && y % 2 == 0 {
                            let bit = y / 2 * w.div_ceil(2) + x / 2;
                            expected[bit / 8] |= 1 << (bit % 8);
                        }
                    }
                }
            }
            assert_eq!(mask.bits, expected);
            assert_eq!(mask.open().to_bits(), (1.0 - solid as f32 / (w * h) as f32).to_bits());
        }
    }

    #[test]
    fn pick_mask_threshold_repeated_uvs_and_invalid_pixels() {
        let mut rgba = vec![0; 4 * 4 * 4];
        rgba[(3 * 4) * 4 + 3] = 32;
        rgba[(3 * 4 + 2) * 4 + 3] = 33;
        rgba[4 * 4 + 3] = 255;
        let mask = PickMask::from_rgba(4, 4, &rgba).unwrap();
        let holes = rgba.chunks(4).filter(|p| p[3] <= PICK_ALPHA_CUTOFF).count() as f32 / 16.0;
        assert!((mask.open() - holes).abs() < 1e-6, "{} {holes}", mask.open());
        assert!(!mask.hits(glam::Vec2::new(0.2, 0.3)));
        assert!(mask.hits(glam::Vec2::new(0.7, 0.3)));
        assert!(mask.hits(glam::Vec2::new(-0.3, 2.3)));
        assert!(mask.hits(glam::Vec2::new(0.2, 0.7)));
        assert!(!mask.hits(glam::Vec2::new(0.7, 0.7)));
        assert!(!mask.hits(glam::Vec2::splat(f32::NAN)));
        assert!(PickMask::from_rgba(0, 2, &rgba).is_none());
        assert!(PickMask::from_rgba(4, 4, &rgba[..4]).is_none());
        let textures = TextureStreamer::new(PathBuf::new());
        assert!(!textures.pick_masks[&aurora_prim::te::TRANSPARENT_TEXTURE].hits(glam::Vec2::splat(0.5)));
        assert!(!textures.pick_masks[&super::super::avatar::IMG_INVISIBLE].hits(glam::Vec2::splat(0.5)));
        assert!(!textures.pick_masks[&aurora_prim::te::WATER_EXCLUSION_TEXTURE].hits(glam::Vec2::splat(0.5)));
        assert!(is_builtin_transparent(&aurora_prim::te::WATER_EXCLUSION_TEXTURE));
    }

    #[test]
    fn exact_pick_mask_uses_legacy_threshold_and_repeats() {
        let mut rgba = vec![255; 3 * 3 * 4];
        for (pixel, alpha) in [(0, 0), (1, 1), (2, 32), (3, 33), (4, 0), (5, 127), (6, 255), (7, 0), (8, 1)] {
            rgba[pixel * 4 + 3] = alpha;
        }
        let mask = PickMask::from_rgba(3, 3, &rgba).unwrap();
        for y in 0..3 {
            for x in 0..3 {
                let uv = glam::Vec2::new((x as f32 + 0.5) / 3.0, (2.5 - y as f32) / 3.0);
                let blocks = rgba[(y * 3 + x) * 4 + 3] > 32;
                assert_eq!(mask.hits_exact(uv), blocks);
                assert_eq!(mask.hits_exact(uv + glam::Vec2::new(-2.0, 3.0)), blocks);
            }
        }
    }

    fn rgba(width: u32, height: u32, levels: u32) -> ChainSize {
        (TexelFormat::Rgba8, width, height, levels)
    }

    /// At exit the textures' bytes are let go, not freed on the main thread.
    #[test]
    fn the_texture_bytes_are_let_go_at_exit() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let bytes = Arc::new(vec![7u8; 64]);
        s.entries.insert(
            Uuid::from_u128(0x2894),
            Entry {
                data: bytes.clone(),
                ..entry(None, 100.0)
            },
        );
        s.leak_at_exit();
        drop(s);
        assert_eq!(Arc::strong_count(&bytes), 2, "left behind, not freed");
    }

    /// A 1024 × 1024 texture in use, loaded at `decoded`, covering `need_px`
    /// pixels in view.
    pub(super) fn entry(decoded: Option<u8>, need_px: f32) -> Entry {
        Entry {
            slot: 9,
            refs: 1,
            read_as: ReadAs::Color,
            source: TexSource::Asset,
            data: Arc::default(),
            complete: false,
            info: None,
            decoded,
            made_from: FINISHED,
            want: 0,
            need_px,
            away_px: 0.0,
            fixed_px: 0.0,
            waited_px: 0.0,
            seen_px: 0.0,
            sight: Seen::default(),
            cut: f32::NEG_INFINITY,
            max_px: cap_px(crate::settings::MAX_TEXTURE_RESOLUTION),
            loading_limit: None,
            users: TextureUsers::default(),
            boosted: false,
            asked_at: None,
            gpu_size: decoded.map_or((0, 0), |d| (1024 >> d, 1024 >> d)),
            gpu_format: TexelFormat::Rgba8,
            fetching: false,
            decoding: false,
            making: 0,
            growing: false,
            filed: 0,
            decode_attempt: DecodeAttempt::First,
            cache_state: 2,
            kept: None,
            keep_rgba: false,
            failures: 0,
            rejected: 0,
            retry_at: None,
            keep_pixels: false,
            sculpt: None,
            sculpt_made: false,
            sculpt_part: None,
            alpha: AlphaKind::Opaque,
            unused_since: None,
            fetch_key: 0,
            sent: 0.0,
            cancelled: false,
            urgent: false,
            dirty_cache: false,
            stored: false,
            original: false,
            returns: 0,
            last_error: None,
            error_logged: false,
            gone: false,
            queued: false,
            counted: 0,
            refresh: false,
            other_grid: false,
            epoch: 0,
            host_retry: false,
            host_generation: 0,
            host_asked: false,
            view: None,
            hold: None,
            waits: false,
            let_out: false,
            woken_at: None,
        }
    }

    #[test]
    fn inventory_hover_cache_releases_only_its_ui_interest_and_preserves_other_users() {
        for (permanent, world_refs) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
            let image = Uuid::from_u128(0x7e57);
            let mut e = entry(Some(2), 256.0);
            e.refs = 1 + world_refs;
            e.urgent = true;
            let mut streamer = pressed(0, vec![(image.as_u128(), e)]);
            streamer.ui_wanted.insert(image);
            if permanent {
                // A profile/editor can adopt a texture first loaded by hover.
                streamer.ui_permanent.insert(image);
            }
            streamer.ui_ready.insert(image, (1, 1, vec![255; 4]));
            streamer.release_transient_ui_image(&image);
            let refs = if permanent { 1 + world_refs } else { world_refs };
            assert_eq!(streamer.entries[&image].refs, refs);
            assert_eq!(streamer.ui_wanted.contains(&image), permanent);
            assert_eq!(streamer.ui_ready.contains_key(&image), permanent);
            assert_eq!(streamer.entries[&image].unused_since.is_some(), refs == 0);
            // (what the world goes on with is at the rank of the others)
            assert_eq!(streamer.entries[&image].urgent, permanent);
            streamer.release_transient_ui_image(&image);
            assert_eq!(streamer.entries[&image].refs, refs, "release is idempotent");
        }
    }

    #[test]
    fn a_ui_image_nothing_asks_for_any_more_lets_go_of_its_texture() {
        let now = Instant::now();
        let (kept, left, in_world) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let e = |refs| {
            let mut e = entry(Some(2), 256.0);
            e.refs = refs;
            e.urgent = true;
            e
        };
        let mut streamer = pressed(0, vec![(kept.as_u128(), e(1)), (left.as_u128(), e(1)), (in_world.as_u128(), e(2))]);
        let asked = now - UI_ASK_LAPSE;
        for id in [kept, left, in_world] {
            streamer.ui_wanted.insert(id);
            streamer.ui_permanent.insert(id);
            streamer.ui_asked.insert(id, asked);
            streamer.ui_ready.insert(id, (1, 1, vec![255; 4]));
        }
        streamer.ui_asked.insert(kept, now);
        streamer.lapse_ui_images(now);
        assert!(streamer.ui_wanted.contains(&kept) && streamer.ui_permanent.contains(&kept));
        assert_eq!(streamer.entries[&kept].refs, 1);
        assert!(streamer.ui_ready.contains_key(&kept));
        for id in [left, in_world] {
            assert!(!streamer.ui_wanted.contains(&id) && !streamer.ui_permanent.contains(&id));
            assert!(!streamer.ui_asked.contains_key(&id) && !streamer.ui_ready.contains_key(&id));
        }
        let (gone, seen) = (&streamer.entries[&left], &streamer.entries[&in_world]);
        assert!(gone.refs == 0 && gone.unused_since.is_some() && !gone.urgent);
        assert!(seen.refs == 1 && seen.unused_since.is_none(), "a world user keeps it");
        assert!(!seen.urgent, "as any other");
        assert!(streamer.hold_ui_image(&kept));
        assert!(!streamer.hold_ui_image(&left), "lapsed: keep_ui_image takes the texture back");
        assert!(!streamer.ui_asked.contains_key(&left));
        streamer.release_ui_image(&kept);
        assert!(!streamer.ui_wanted.contains(&kept), "the next want_ui_image delivers a copy again");
        assert_eq!(streamer.entries[&kept].refs, 0);
        // one of our own bakes comes first without the interface
        streamer.own_bakes = "/texture/me/".to_owned();
        let own = streamer.entries.get_mut(&in_world).unwrap();
        own.source = TexSource::Bake {
            url: "https://offline.invalid/texture/me/head".to_owned(),
        };
        (own.refs, own.urgent) = (2, true);
        streamer.ui_wanted.insert(in_world);
        streamer.release_ui_image(&in_world);
        let own = &streamer.entries[&in_world];
        assert!(own.refs == 1 && own.urgent);
    }

    /// A picture still shown keeps its UI size: `recompute_wants` halves the
    /// fixed demand at each pass, and each renewal of its interest (the
    /// `keep_ui_image` of a window that still shows it) notes it again (#5453).
    #[test]
    fn a_kept_ui_image_keeps_its_fixed_demand_across_recomputes() {
        let image = Uuid::from_u128(0x5453);
        let mut streamer = pressed(0, vec![(image.as_u128(), entry(None, 0.0))]);
        assert!(!streamer.renew_ui_image(&image), "no interest yet: keep_ui_image takes it");
        streamer.ui_wanted.insert(image);
        streamer.ui_permanent.insert(image);
        streamer.ui_asked.insert(image, Instant::now());
        for _ in 0..6 {
            assert!(streamer.renew_ui_image(&image));
            assert_eq!(streamer.entries[&image].fixed_px, 256.0);
            streamer.recompute_wants();
        }
        assert!(streamer.entries[&image].fixed_px < 256.0, "unrenewed, it decays");
        streamer.show_outfit_portrait(Some(image));
        assert!(streamer.renew_ui_image(&image));
        assert_eq!(streamer.entries[&image].fixed_px, 1024.0, "the large outfit portrait's own size");
    }

    #[test]
    fn late_sculpt_pixel_request_decodes_even_when_the_gpu_is_full_resolution() {
        let id = Uuid::from_u128(587);
        for cache_state in [2, 3] {
            let mut s = pressed(
                0,
                vec![(
                    587,
                    Entry {
                        cache_state,
                        ..entry(Some(0), 64.0)
                    },
                )],
            );
            s.want_sculpt(&id);
            let e = &s.entries[&id];
            assert!(e.keep_pixels);
            assert_eq!(e.want, 0);
            assert!(s.sculpt_map(&id).is_none());
            assert!(e.has_work(), "a GPU texture does not supply a CPU sculpt map");
            assert!(e.needs_decode(0));
        }
    }

    #[test]
    fn color_decode_started_before_sculpt_request_schedules_the_missing_cpu_pixels() {
        let id = Uuid::from_u128(587);
        let mut s = pressed(
            0,
            vec![(
                587,
                Entry {
                    decoding: true,
                    ..entry(None, 64.0)
                },
            )],
        );
        s.want_sculpt(&id);
        // The worker captured keep_pixels=false before want_sculpt was called.
        s.on_job(texture_result(
            id,
            0,
            vec![(1, 1, vec![255; 4])],
            (AlphaKind::Opaque, false),
            None,
            None,
        ));
        // The next upload commits this level to Entry::decoded.
        s.entries.get_mut(&id).unwrap().decoded = Some(0);
        assert!(s.sculpt_map(&id).is_none());
        assert!(s.entries[&id].has_work());
        assert!(s.entries[&id].needs_decode(0));
        let pixels = vec![128; 64 * 64 * 3];
        let data = aurora_assets::j2k::encode_texture_j2k(64, 64, 3, &pixels, true).unwrap();
        let result = decoded(
            DecodeJob {
                id,
                discard: 0,
                from: FINISHED,
                keep_pixels: true,
                bc7: false,
                harmed: false,
                nonblocking_rgba: false,
                cache: None,
            },
            &data,
            None,
            &DecodeMeter::default(),
        );
        s.on_job(result);
        assert_eq!(s.sculpt_map(&id).unwrap().width, 64);
        assert!(!s.entries[&id].has_work(), "fulfilled CPU requests must stop decoding");
    }

    #[test]
    fn discard_follows_the_size_on_screen() {
        assert_eq!(discard_for(1024.0, 1024.0, None), 0);
        assert_eq!(discard_for(1024.0, 2000.0, None), 0);
        assert_eq!(discard_for(1024.0, 300.0, None), 1);
        assert_eq!(discard_for(1024.0, 256.0, None), 2);
        // never past level 5, nor past the levels of the file
        assert_eq!(discard_for(1024.0, 0.0, None), 5);
        assert_eq!(discard_for(1024.0, 0.0, Some(3)), 3);
        assert_eq!(discard_for(64.0, 8.0, Some(5)), 3);
    }

    #[test]
    fn the_maximum_resolution_is_the_finest_level_left() {
        assert_eq!(capped_discard(2048.0, 2048, None), 0);
        assert_eq!(capped_discard(2048.0, 1024, None), 1);
        assert_eq!(capped_discard(2048.0, 512, None), 2);
        assert_eq!(capped_discard(1024.0, 1024, None), 0);
        assert_eq!(capped_discard(512.0, 512, None), 0);
        // clamped to 512..2048, as RenderMaxTextureResolution
        assert_eq!(capped_discard(2048.0, 64, None), 2);
        assert_eq!(capped_discard(4096.0, 8192, None), 1);
        // never past the levels of the file
        assert_eq!(capped_discard(2048.0, 512, Some(1)), 1);
    }

    /// A 2048 texture, its file known, in use.
    fn large(decoded: Option<u8>) -> Entry {
        Entry {
            info: Some(file(2048)),
            gpu_size: decoded.map_or((0, 0), |d| (2048 >> d, 2048 >> d)),
            ..entry(decoded, 0.0)
        }
    }

    /// The level each texture wants under a maximum resolution once each
    /// was noted at 4000 px on screen through `note`.
    fn wants_under(max_resolution: u32, note: fn(&mut TextureStreamer, &Uuid), urgent: bool) -> u8 {
        let mut s = pressed(0, vec![(1, Entry { urgent, ..large(None) })]);
        s.set_max_resolution(max_resolution);
        let id = Uuid::from_u128(1);
        note(&mut s, &id);
        s.recompute_wants();
        s.entries[&id].want
    }

    #[test]
    fn the_maximum_resolution_caps_ordinary_textures_and_no_boosted_one() {
        let world = |s: &mut TextureStreamer, id: &Uuid| s.note_usage(id, 4000.0);
        // LLViewerLODTexture::processTextureStats: a 2048 texture right in
        // front of the camera loads at 1024 under 1024, 512 under 512
        assert_eq!(wants_under(2048, world, false), 0);
        assert_eq!(wants_under(1024, world, false), 1);
        assert_eq!(wants_under(512, world, false), 2);
        // out of view too (what memory pressure lowers it to)
        let mut s = pressed(0, vec![(1, large(Some(0)))]);
        s.set_max_resolution(512);
        s.note_usage_away(&Uuid::from_u128(1), 4000.0);
        let e = &s.entries[&Uuid::from_u128(1)];
        assert_eq!(
            wanted(2048.0, None, e, (1.0, 1.0)).1,
            discard_for(2048.0, 512.0 * std::f32::consts::SQRT_2, None)
        );
        // smaller on screen than the maximum: as before
        let small = |s: &mut TextureStreamer, id: &Uuid| s.note_usage(id, 300.0);
        assert_eq!(wants_under(512, small, false), 2);
        assert_eq!(wants_under(2048, small, false), 2);
        // boosted over BOOST_HIGH: our own bakes and the interface's images
        // (the urgent lane), the previews, HUDs and sky
        assert_eq!(wants_under(512, world, true), 0);
        let preview = |s: &mut TextureStreamer, id: &Uuid| s.note_usage_boosted(id, 4000.0);
        assert_eq!(wants_under(512, preview, false), 0);
        let hud = |s: &mut TextureStreamer, id: &Uuid| s.note_usage_fixed(id, 4000.0);
        assert_eq!(wants_under(512, hud, false), 0);
    }

    #[test]
    fn adaptive_texture_loading_limits_the_first_range_and_refines_to_the_saved_maximum() {
        let id = Uuid::from_u128(1);
        let now = Instant::now();
        let mut s = pressed(0, vec![(1, entry(None, 4000.0))]);
        s.set_max_resolution(1024);
        s.adaptive.arrive(now);
        s.adaptive.tick(now, true, false);
        let e = s.entries.get_mut(&id).unwrap();
        e.set_loading_limit(s.adaptive.limit_for(&id));
        e.want_before_the_first_pass();
        assert_eq!(TextureStreamer::bytes_needed(e), first_bytes(256.0));
        assert!(TextureStreamer::bytes_needed(e) < first_bytes(1024.0));
        e.info = Some(file(2048));
        e.want_for_its_size();
        assert_eq!(e.want, 3);
        assert_eq!(TextureStreamer::bytes_needed(e), aurora_assets::bytes_for_discard(&file(2048), 3));
        e.decoded = Some(3);
        s.recompute_wants();
        assert!(!s.entries[&id].has_work());
        s.adaptive.tick(now + Duration::from_secs(8), true, false);
        s.note_usage(&id, 4000.0);
        s.recompute_wants();
        assert_eq!(s.entries[&id].want, 1);
        assert!(s.entries[&id].queued);
        assert_eq!(s.max_resolution(), 1024);
    }

    #[test]
    fn adaptive_texture_loading_preserves_resident_detail_and_exempts_special_uses() {
        let mut s = pressed(0, (1..=7).map(|id| (id, large((id == 1).then_some(0)))).collect());
        let now = Instant::now();
        s.adaptive.arrive(now);
        s.adaptive.tick(now, true, false);
        let id = Uuid::from_u128;
        for i in 1..=7 {
            s.note_usage(&id(i), 4096.0);
        }
        s.note_usage_fixed(&id(2), 4096.0);
        s.note_usage_boosted(&id(3), 4096.0);
        s.entries.get_mut(&id(4)).unwrap().urgent = true;
        s.entries.get_mut(&id(5)).unwrap().source = TexSource::Bake { url: String::new() };
        s.want_sculpt(&id(6));
        s.recompute_wants();
        assert!(s.reductions.is_empty());
        assert!(!s.entries[&id(1)].has_work());
        for i in 2..=6 {
            assert_eq!(s.entries[&id(i)].want, 0);
        }
        assert_eq!(s.entries[&id(7)].want, 3);
        s.full_resolution = true;
        s.recompute_wants();
        assert_eq!(s.entries[&id(7)].want, 0);
    }

    #[test]
    fn adaptive_texture_loading_refines_the_camera_pick_within_the_users_limit() {
        let id = Uuid::from_u128(1);
        let now = Instant::now();
        let mut s = pressed(0, vec![(1, large(Some(3)))]);
        s.set_max_resolution(512);
        s.adaptive.arrive(now);
        s.adaptive.tick(now, true, false);
        s.note_usage(&id, 4096.0);
        s.recompute_wants();
        assert_eq!(s.entries[&id].want, 3);
        s.adaptive.focus.insert(id);
        s.refine_focus();
        assert_eq!(s.entries[&id].want, 2);
        assert!(s.entries[&id].queued);
    }

    #[test]
    fn the_maximum_resolution_caps_after_the_memory_pressure() {
        // LLViewerTextureList::updateImageDecodePriority divides the size
        // by the memory bias, then processTextureStats clamps it: a 2048
        // texture seen close (8192 px) under pressure step 5 (in view
        // halved) wants what it wanted without the maximum resolution
        let at = |max_resolution: u32, step: u8| {
            let mut s = pressed(step, vec![(1, large(Some(0)))]);
            s.set_max_resolution(max_resolution);
            let id = Uuid::from_u128(1);
            s.note_usage(&id, 8192.0);
            s.note_usage_away(&id, 8192.0);
            let e = &s.entries[&id];
            wanted(2048.0, None, e, texture_budget::dropped(step))
        };
        let uncapped = |step: u8| {
            let (in_view, away) = texture_budget::dropped(step);
            let near = (8192.0 / in_view).max(8192.0 / away);
            (
                discard_for(2048.0, 8192.0 / in_view, None),
                discard_for(2048.0, near * std::f32::consts::SQRT_2, None),
            )
        };
        assert_eq!(at(2048, 5), uncapped(5));
        assert_eq!(at(2048, 5), (0, 0));
        for step in 0..=texture_budget::MAX_PRESSURE {
            assert_eq!(at(2048, step), uncapped(step), "step {step}");
        }
        // under a lower maximum, the cap or the pressure, whichever is less
        assert_eq!(at(1024, 0).0, 1);
        assert_eq!(at(512, 5).0, 2);
        assert_eq!(
            at(1024, texture_budget::MAX_PRESSURE).0,
            uncapped(texture_budget::MAX_PRESSURE).0.max(1)
        );
        // what was noted stays whole
        let mut s = pressed(0, vec![(1, large(None))]);
        s.set_max_resolution(512);
        s.note_usage(&Uuid::from_u128(1), 8192.0);
        assert_eq!(s.entries[&Uuid::from_u128(1)].need_px, 8192.0);
        // a preview closed: what it noted is capped from the next pass
        s.note_usage_boosted(&Uuid::from_u128(1), 8192.0);
        s.recompute_wants();
        assert_eq!(s.entries[&Uuid::from_u128(1)].want, 0);
        s.recompute_wants();
        assert_eq!(s.entries[&Uuid::from_u128(1)].want, 2);
    }

    #[test]
    fn interface_image_resolution_is_not_lowered_by_memory_pressure() {
        let id = Uuid::from_u128(2);
        for step in 0..=texture_budget::MAX_PRESSURE {
            let mut s = pressed(step, vec![(2, large(Some(0)))]);
            s.set_max_resolution(512);
            s.note_usage_fixed(&id, 256.0);
            let (want, _) = wanted(2048.0, None, &s.entries[&id], texture_budget::dropped(step));
            assert_eq!(want, discard_for(2048.0, 256.0, None), "pressure step {step}");
        }
    }

    #[test]
    fn textures_finer_than_the_maximum_are_lowered_without_memory_pressure() {
        let id = |n| Uuid::from_u128(n);
        let mut s = pressed(
            0,
            vec![
                // loaded in full, right in front of the camera
                (1, large(Some(0))),
                // already at 1024
                (2, large(Some(1))),
                // our own bake, and an image of the interface
                (
                    3,
                    Entry {
                        urgent: true,
                        ..large(Some(0))
                    },
                ),
                (4, large(Some(0))),
                // a 1024 texture, small on screen: never lowered for that
                (5, entry(Some(0), 20.0)),
            ],
        );
        s.ui_wanted.insert(id(4));
        s.set_max_resolution(1024);
        for n in 1..=4 {
            s.note_usage(&id(n), 4000.0);
        }
        s.recompute_wants();
        assert_eq!(s.reductions.iter().map(|r| (r.id, r.keep)).collect::<Vec<_>>(), [(id(1), 1)]);
        // the photo quality keeps the textures in view in full
        s.full_resolution = true;
        s.note_usage(&id(1), 4000.0);
        s.recompute_wants();
        assert!(s.reductions.is_empty());
        // under 2048 nothing is lowered
        s.full_resolution = false;
        s.set_max_resolution(2048);
        s.note_usage(&id(1), 4000.0);
        s.recompute_wants();
        assert!(s.reductions.is_empty());
    }

    #[test]
    fn lowering_stops_half_a_level_above_loading() {
        // in view at 512 px: loaded to level 1, not lowered while at 0
        let e = entry(Some(0), 512.0);
        assert_eq!(wanted(1024.0, None, &e, (1.0, 1.0)), (1, 0));
        // clearly smaller on screen: lowered
        let e = entry(Some(0), 300.0);
        assert_eq!(wanted(1024.0, None, &e, (1.0, 1.0)), (1, 1));
        // whatever the sizes and the levels dropped, never lowered past
        // what would load again
        for need in [0.0, 5.0, 40.0, 181.0, 182.0, 362.0, 363.0, 724.0, 725.0, 3000.0] {
            for away in [0.0, 90.0, 400.0, 1500.0] {
                for step in 0..=texture_budget::MAX_PRESSURE {
                    let mut e = entry(Some(0), need);
                    e.away_px = away;
                    let (want, keep) = wanted(1024.0, Some(5), &e, texture_budget::dropped(step));
                    assert!(keep <= want, "need {need} away {away} step {step}: keep {keep} want {want}");
                }
            }
        }
    }

    #[test]
    fn out_of_view_textures_keep_what_their_distance_asks() {
        // behind the camera, 500 px from where it is: not loaded for that
        // (level 5 wanted), but not lowered either while memory allows
        let mut e = entry(Some(0), 0.0);
        e.away_px = 500.0;
        let at = |e: &Entry, step: u8| wanted(1024.0, None, e, texture_budget::dropped(step));
        assert_eq!(at(&e, 1), (5, 0));
        // then half a level at a time under it, down to two levels
        assert_eq!([2, 3, 4, 5, 6, 7].map(|s| at(&e, s).1), [1, 1, 2, 2, 2, 2]);
        // in view: nothing until those out of view have lost a level
        let seen = entry(Some(0), 500.0);
        assert_eq!([1, 2, 3].map(|s| at(&seen, s)), [(1, 0); 3]);
        assert_eq!([4, 5, 6, 7].map(|s| at(&seen, s)), [(1, 1), (2, 1), (2, 2), (3, 2)]);
        // HUDs, sky and terrain: whatever the pressure
        let mut fixed = entry(Some(0), 0.0);
        fixed.fixed_px = 500.0;
        assert_eq!(at(&fixed, texture_budget::MAX_PRESSURE), (1, 0));
    }

    /// Bytes of a whole chain in RGBA.
    fn chain(side: u64) -> u64 {
        (4 * side * side - 1) / 3 * 4
    }

    #[test]
    fn bytes_follow_the_discard_level() {
        // a demo texture (no file): its full size from what the GPU holds
        let e = entry(Some(2), 0.0);
        assert_eq!(full_size(&e), Some((1024, 1024)));
        assert_eq!(bytes_at(&e, 0, false), chain(1024));
        assert_eq!(bytes_at(&e, 2, true), chain(256));
        // nothing known yet
        assert_eq!(bytes_at(&entry(None, 0.0), 0, true), 0);
        let mut pending = large(None);
        // (blocks of 16 bytes, from 64 by 64 to one)
        assert_eq!(bytes_at(&pending, 3, true), (4096 + 1024 + 256 + 64 + 16 + 4 + 3) * 16);
        pending.keep_rgba = true;
        assert_eq!(bytes_at(&pending, 3, true), chain(256));
        pending.keep_rgba = false;
        pending.info = Some(J2kInfo { height: 36, ..file(1024) });
        assert_eq!(bytes_at(&pending, 2, true), (256 * 9 + 128 * 4 + 64 * 2 + 63) * 4);
    }

    #[test]
    fn a_guard_releases_for_bc7_but_keeps_an_oversized_rgba_scene_capped() {
        for (format, expected) in [(TexelFormat::Bc7, Recovery::Normal), (TexelFormat::Rgba8, Recovery::Guard)] {
            let mut e = entry(Some(2), 256.0);
            e.gpu_format = format;
            let mut s = pressed(0, vec![(1, e)]);
            s.bc7 = true;
            (s.share, s.foreground.stage) = (None, Recovery::Guard);
            s.recompute_wants();
            // Project a thousand such textures, with 20% page overhead.
            let below = texture_budget::below_estimate(s.bytes_below * 1000, 120, 100);
            let sample = || texture_budget::Demand {
                pages: 120 << 20,
                target: 256 << 20,
                below,
                budget: 0,
                usage: 0,
                failures: 0,
                uploads: 0,
            };
            let now = Instant::now();
            assert_eq!(s.foreground.update(now, true, sample()), Recovery::Guard);
            assert_eq!(s.foreground.update(now + Duration::from_secs(10), true, sample()), expected);
        }
    }

    /// A file that the grid could send, `side` pixels square.
    pub(super) fn textured(side: u32) -> Vec<u8> {
        textured_as(side, false)
    }

    fn textured_as(side: u32, lossless: bool) -> Vec<u8> {
        let pixels: Vec<u8> = (0..side * side * 3)
            .map(|i| (i / 9 % 180) as u8 + (i.wrapping_mul(2_654_435_761) >> 26) as u8)
            .collect();
        aurora_assets::j2k::encode_texture_j2k(side, side, 3, &pixels, lossless).expect("a texture")
    }

    /// The file of a square texture of `side` pixels.
    pub(super) fn file(side: u32) -> J2kInfo {
        J2kInfo {
            width: side,
            height: side,
            components: 3,
            levels: 5,
        }
    }

    /// By the usual rule, a picture made of fewer bytes than its level takes
    /// is not that level's last one.
    #[test]
    fn a_picture_by_the_usual_rule_is_finished_only_when_its_bytes_are_there() {
        let info = file(1024);
        let needs = |level| aurora_assets::bytes_for_discard(&info, level);
        let made = |len: usize, want, complete| {
            let e = Entry {
                data: Arc::new(vec![0; len]),
                info: Some(info),
                want,
                complete,
                ..entry(None, 500.0)
            };
            e.usual_picture()
        };
        assert_eq!(made(needs(1), 1, false), Picture::finished(1));
        assert_eq!(
            made(needs(1) - 1, 1, false),
            Picture::finished(2),
            "the finest one that they finish"
        );
        assert_eq!(made(needs(1), 3, false), Picture::finished(3), "no finer than wanted");
        // the end of a file is not known before it is there
        assert_eq!(made(10_000_000, 0, false), Picture::finished(1));
        assert_eq!(made(700, 0, true), Picture::finished(0));
        // too few for any: shown all the same, and made again
        let few = needs(5) - 1;
        assert_eq!(made(few, 2, false), Picture { level: 5, from: few });
        // so is the smallest size of a file that is halved twice only
        let short = J2kInfo { levels: 2, ..info };
        assert_eq!(usual_picture(&short, needs(3), 2), Picture { level: 3, from: needs(3) });
        assert_eq!(usual_picture(&short, needs(2), 2), Picture::finished(2));
    }

    #[test]
    fn the_first_request_follows_the_size_on_screen() {
        let level = |discard| aurora_assets::bytes_for_discard(&TYPICAL, discard);
        // not seen yet, or small on screen: the least
        assert_eq!(first_bytes(0.0), INITIAL_BYTES);
        assert_eq!(first_bytes(40.0), INITIAL_BYTES);
        assert_eq!(first_bytes(128.0), INITIAL_BYTES);
        // larger: what a 1024 texture needs to show that many pixels
        assert_eq!(first_bytes(200.0), level(2));
        assert_eq!(first_bytes(256.0), level(2));
        assert_eq!(first_bytes(300.0), level(1));
        assert_eq!((level(2), level(1)), (45_656, 176_728));
        // never the whole file before its size is known
        assert_eq!(first_bytes(600.0), level(1));
        assert_eq!(first_bytes(4096.0), level(1));
    }

    #[test]
    fn the_map_of_a_shape_is_asked_for_whole() {
        let mut e = entry(None, 4096.0);
        assert_eq!(TextureStreamer::bytes_needed(&e), first_bytes(4096.0));
        e.keep_pixels = true;
        assert_eq!(next_range(0, TextureStreamer::bytes_needed(&e)), ByteRange { start: 0, end: None });
    }

    #[test]
    fn the_level_decoded_is_the_finest_the_bytes_hold() {
        let info = file(1024);
        let needs = |discard| aurora_assets::bytes_for_discard(&info, discard);
        // the first reply of a texture wanted at a quarter of its size
        assert_eq!(level_held(&info, INITIAL_BYTES, 2), 3);
        assert_eq!(level_held(&info, needs(2), 2), 2);
        assert_eq!(level_held(&info, needs(2) - 1, 2), 3);
        // never finer than wanted
        assert_eq!(level_held(&info, needs(1), 4), 4);
        // full resolution only from the complete file
        assert_eq!(level_held(&info, needs(1), 0), 1);
        // too little for anything: the coarsest is tried
        assert_eq!(level_held(&info, 100, 2), 5);
    }

    #[test]
    fn first_pixels_are_decoded_while_the_wanted_level_downloads() {
        let info = file(1024);
        let needed = aurora_assets::bytes_for_discard(&info, 2);
        let mut e = entry(None, 200.0);
        e.info = Some(info);
        e.data = Arc::new(vec![0; INITIAL_BYTES]);
        assert!(e.holds_first_pixels(needed));
        // enough for the level wanted: that one is decoded, nothing first
        assert!(!e.holds_first_pixels(INITIAL_BYTES));
        // already showing something: the wanted level alone follows
        e.decoded = Some(5);
        assert!(!e.holds_first_pixels(needed));
        e.decoded = None;
        // the whole file is there
        e.complete = true;
        assert!(!e.holds_first_pixels(needed));
        e.complete = false;
        // not even the coarsest level, or a file whose size is unknown
        e.data = Arc::new(vec![0; 100]);
        assert!(!e.holds_first_pixels(needed));
        e.data = Arc::new(vec![0; INITIAL_BYTES]);
        e.info = None;
        assert!(!e.holds_first_pixels(needed));
    }

    #[test]
    fn the_level_wanted_follows_the_size_of_the_file_once_known() {
        // 200 pixels on screen, wanted as for a file of 512 until it is read
        let level = |side: u32| {
            let mut e = entry(None, 200.0);
            e.want_before_the_first_pass();
            assert_eq!(e.want, 1);
            e.info = Some(file(side));
            e.want_for_its_size();
            e.want
        };
        assert_eq!([256, 512, 1024, 2048].map(level), [0, 1, 2, 3]);
        // what `recompute_wants` saw counts, although `need_px` has decayed
        let mut e = entry(None, 100.0);
        e.seen_px = 200.0;
        assert_eq!(e.px_now(), 200.0);
        e.info = Some(file(1024));
        e.want_for_its_size();
        assert_eq!(e.want, 2);
        // not seen: left as it is, as is a texture whose pixels are kept
        let mut unseen = entry(None, 0.0);
        unseen.want = 2;
        unseen.info = Some(file(1024));
        unseen.want_before_the_first_pass();
        unseen.want_for_its_size();
        assert_eq!(unseen.want, 2);
        // but a small one has the level that the pass gives it, once and for
        // all, whoever reads its size: the frame or a worker
        for (side, level) in [(1024, 5), (256, 5), (128, 4), (64, 3), (8, 0)] {
            let mut unseen = entry(None, 0.0);
            unseen.want = aurora_assets::j2k::MAX_DISCARD_LEVEL;
            unseen.info = Some(file(side));
            let read_by_a_worker = arrival::View::of(&unseen).wanted(&file(side), false);
            unseen.want_for_its_size();
            let pass = wanted(side as f32, Some(5), &unseen, (1.0, 1.0)).0;
            assert_eq!((unseen.want, read_by_a_worker, pass), (level, level, level), "{side}");
        }
        let mut kept = entry(None, 50.0);
        kept.keep_pixels = true;
        kept.info = Some(file(1024));
        kept.want_before_the_first_pass();
        kept.want_for_its_size();
        assert_eq!(kept.want, 0);
        // a level already computed by the pass is not computed again from
        // what was noted since
        let mut passed = entry(None, 20.0);
        passed.seen_px = 300.0;
        passed.want = 0;
        passed.want_before_the_first_pass();
        assert_eq!(passed.want, 0);
    }

    #[test]
    fn reads_prioritize_visible_pixels_and_leave_other_requests_in_order() {
        let read = |id: u8, e: Entry| CacheRead::new(Uuid::from_u128(id.into()), &e);
        let mut away = entry(None, 0.0);
        away.away_px = 2048.0;
        let mut previous = entry(None, 0.0);
        previous.seen_px = 512.0;
        let mut urgent = entry(None, 0.0);
        urgent.urgent = true;
        let mut fixed = entry(None, 0.0);
        fixed.fixed_px = 4.0;
        let mut boosted = entry(None, 256.0);
        boosted.boosted = true;
        let mut sculpt = entry(None, 0.0);
        sculpt.keep_pixels = true;
        let mut reads = [
            read(0, entry(Some(4), 0.0)),
            read(1, away),
            read(2, entry(Some(3), 1024.0)),
            read(3, entry(None, 64.0)),
            read(4, previous),
            read(5, entry(None, 64.0)),
            read(6, entry(Some(2), 8.0)),
            read(7, sculpt),
            read(8, entry(None, 128.0)),
            read(9, entry(None, 512.0)),
            read(10, urgent),
            read(11, fixed),
            read(12, boosted),
            read(13, entry(None, 2048.0)),
        ];
        CacheRead::visible_first(&mut reads);
        for (r, id) in reads.iter().zip([4u8, 3, 5, 2, 6, 0, 1, 7, 9, 8, 10, 11, 12, 13]) {
            assert_eq!(r.id, Uuid::from_u128(id.into()));
        }
    }

    #[test]
    fn a_record_gives_at_once_the_level_that_the_next_pass_wants() {
        for side in [4u32, 16, 64, 128, 256, 512] {
            let head = texture_pack::Head {
                info: file(side),
                finest: 0,
                harmed: false,
            };
            for px in [0.0, 5.0, 20.0, 60.0, 300.0, 2000.0] {
                let mut e = entry(None, 0.0);
                (e.need_px, e.want) = (px, aurora_assets::j2k::MAX_DISCARD_LEVEL);
                e.want_before_the_first_pass();
                e.info = Some(head.info);
                e.want_for_its_size();
                let (want, _) = wanted(side as f32, Some(head.info.levels), &e, (1.0, 1.0));
                assert_eq!(head.level(e.want), head.level(want), "{side} texels on {px} pixels");
            }
        }
    }

    #[test]
    fn a_late_screen_size_promotes_only_still_waiting_reads() {
        let mut entries = HashMap::new();
        let mut queue = VecDeque::new();
        for i in 1..=7 {
            let mut e = entry(None, 0.0);
            e.cache_state = 1;
            e.keep_pixels = i == 5;
            queue.push_back(CacheRead::new(id(i), &e));
            entries.insert(id(i), e);
        }
        let mut batch = WaitingReads {
            queue: Arc::new(Mutex::new(queue)),
            age: 0,
        };
        let claimed = batch.queue.lock().unwrap().pop_front().unwrap();
        for (i, px) in [(1, 512.0), (3, 64.0), (4, 256.0), (7, 1024.0)] {
            entries.get_mut(&id(i)).unwrap().need_px = px;
        }
        assert!(batch.revisit(&entries));
        assert_eq!(claimed.id, id(1));
        let reads = batch.queue.lock().unwrap();
        let order: Vec<_> = reads.iter().map(|r| r.id.as_u128()).collect();
        assert_eq!(order, [4, 3, 2, 5, 7, 6]);
    }

    #[test]
    fn a_late_turn_reorders_visible_reads_even_on_a_slow_worker() {
        let mut entries = HashMap::new();
        let mut queue = VecDeque::new();
        for i in 1..=3 {
            let mut e = entry(None, 64.0);
            e.cache_state = 1;
            queue.push_back(CacheRead::new(id(i), &e));
            entries.insert(id(i), e);
        }
        let mut batch = WaitingReads {
            queue: Arc::new(Mutex::new(queue)),
            age: 0,
        };
        for _ in 0..80 {
            assert!(batch.revisit(&entries));
        }
        entries.get_mut(&id(1)).unwrap().need_px = 0.0;
        entries.get_mut(&id(3)).unwrap().need_px = 512.0;
        for _ in 0..16 {
            assert!(batch.revisit(&entries));
        }
        let reads = batch.queue.lock().unwrap();
        assert_eq!(reads.iter().map(|r| r.id).collect::<Vec<_>>(), [id(3), id(2), id(1)]);
    }

    #[test]
    fn late_visible_reads_exchange_whole_requests_without_moving_special_slots() {
        let read = |i, pixels, special| {
            let mut e = entry(None, pixels);
            e.keep_pixels = special;
            CacheRead::new(id(i), &e)
        };
        let batch = WaitingReads {
            queue: Arc::new(Mutex::new(VecDeque::from([
                read(1, 32.0, false),
                read(2, 0.0, false),
                read(3, 0.0, true),
                read(4, 0.0, false),
            ]))),
            age: 0,
        };
        let mut incoming = [read(5, 256.0, false), read(6, 128.0, false), read(7, 0.0, true)];
        let mut entries = HashMap::from([(id(2), entry(None, 64.0))]);
        let queued = batch.queue.lock().unwrap();
        assert_eq!(batch.advance(&mut incoming, &entries), 0);
        drop(queued);
        assert_eq!(batch.advance(&mut incoming, &entries), 0);
        entries.get_mut(&id(2)).unwrap().need_px = 0.0;
        // A sculpt may have claimed this texture since the batch began.
        entries.get_mut(&id(2)).unwrap().keep_pixels = true;
        assert_eq!(batch.advance(&mut incoming, &entries), 0);
        entries.get_mut(&id(2)).unwrap().keep_pixels = false;
        assert_eq!(batch.advance(&mut incoming, &entries), 1);
        let mut queued = batch.queue.lock().unwrap();
        let order: Vec<_> = queued.iter().chain(&incoming).map(|r| r.id).collect();
        assert_eq!(order, [1, 5, 3, 4, 2, 6, 7].map(id));
        assert_eq!(queued[1].pixels, 256.0);
        assert_eq!(incoming[0].pixels, 0.0);
        queued.drain(..3);
        drop(queued);
        assert_eq!(batch.advance(&mut incoming, &entries), 0);
        assert_eq!(batch.advance(&mut incoming[2..], &entries), 0);
        assert_eq!(batch.advance(&mut incoming[1..], &entries), 1);
    }

    #[test]
    fn the_workers_claim_every_read_exactly_once_even_while_priorities_change() {
        let (jobs, results) = Jobs::new();
        let mut entries = HashMap::new();
        let reads = (1..=1024)
            .map(|i| {
                let mut e = entry(None, 0.0);
                let request = CacheRead::new(id(i), &e);
                e.cache_state = 1;
                e.need_px = (i % 7) as f32 * 25.0;
                entries.insert(id(i), e);
                request
            })
            .collect();
        let mut batch = WaitingReads::submit(&jobs, reads, |request| JobResult::TextureCache {
            id: request.id,
            data: None,
            complete: false,
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        while batch.revisit(&entries) {
            assert!(Instant::now() < deadline, "workers did not claim the queue");
            std::thread::yield_now();
        }
        for _ in 0..1024 {
            let JobResult::TextureCache { id, .. } = results.recv_timeout(Duration::from_secs(10)).unwrap() else {
                panic!("unexpected job result")
            };
            assert!(entries.remove(&id).is_some());
        }
        assert!(entries.is_empty());
        assert!(batch.queue.lock().unwrap().is_empty());
    }

    #[test]
    fn the_pass_keeps_the_size_it_saw() {
        let mut s = pressed(0, vec![(1, entry(None, 300.0))]);
        s.recompute_wants();
        let e = &s.entries[&Uuid::from_u128(1)];
        assert_eq!((e.seen_px, e.need_px), (300.0, 150.0));
        assert_eq!(e.px_now(), 300.0);
    }

    #[test]
    fn what_an_avatar_waits_for_has_the_rank_of_the_avatar_and_the_level_of_its_own_size() {
        let id = Uuid::from_u128(1);
        let mut shoe = entry(None, 0.0);
        (shoe.info, shoe.cache_state, shoe.want) = (Some(file(1024)), 2, 5);
        let mut s = pressed(0, vec![(1, shoe)]);
        s.note_usage_waited(&id, 100.0, 512.0, true);
        let e = &s.entries[&id];
        assert_eq!((e.px_now(), e.cache_rank(), e.want), (100.0, 512.0, 3));
        // its download moves up at once when the avatar comes closer
        let e = s.entries.get_mut(&id).unwrap();
        (e.fetching, e.fetch_key, e.sent) = (true, 7, fetch_priority::texture(512.0, false));
        s.moved.clear();
        s.note_usage_waited(&id, 100.0, 512.0, true);
        assert!(s.moved.is_empty());
        s.note_usage_waited(&id, 100.0, 2000.0, true);
        assert_eq!(s.moved, [(7, fetch_priority::texture(2000.0, false))]);
        // once the avatar shows, the rank is that of its size too
        for pass in 0..6 {
            s.recompute_wants();
            assert_eq!(s.entries[&id].want, 3, "after {pass} passes");
            s.note_remote_usage(&id, 100.0);
        }
        assert_eq!(s.entries[&id].rank_px(), 100.0);
    }

    #[test]
    fn terrain_material_maps_request_the_reference_two_kilopixel_resolution() {
        let mut e = entry(Some(2), 0.0);
        e.info = Some(file(2048));
        e.gpu_size = (512, 512);
        let id = Uuid::from_u128(1);
        let mut s = pressed(0, vec![(1, e)]);
        s.note_usage_fixed(&id, super::super::terrain_surface::DECODE_PIXELS);
        s.recompute_wants();
        assert_eq!(s.entries[&id].want, 0, "terrain normal maps must upgrade beyond the 512 px preview");
    }

    #[test]
    fn hud_textures_load_at_full_resolution_even_under_memory_pressure() {
        let id = Uuid::from_u128(1);
        for step in [0, 2] {
            // a 1024 atlas on a 30 px button, three levels coarse on the GPU
            let mut e = entry(Some(3), 30.0);
            e.info = Some(file(1024));
            e.gpu_size = (128, 128);
            let mut s = pressed(step, vec![(1, e)]);
            s.note_usage_fixed(&id, super::super::hud::TEXTURE_PIXELS);
            s.recompute_wants();
            assert_eq!(s.entries[&id].want, 0, "pressure step {step}");
        }
    }

    /// The streamer under memory pressure step `step`, holding `entries`. (One
    /// that has steps shares nothing, `AURORA_TEXTURE_SHARE=steps`.)
    pub(super) fn pressed(step: u8, entries: Vec<(u128, Entry)>) -> TextureStreamer {
        let mut s = TextureStreamer::new(PathBuf::new());
        if step > 0 {
            s.share = None;
        }
        let t0 = Instant::now();
        for i in 0..step as u32 {
            s.pressure.update(
                t0 + Duration::from_secs(2 * i as u64),
                texture_budget::Reading {
                    used: 2,
                    target: 1,
                    settled: true,
                    below: 2,
                },
            );
        }
        assert_eq!(s.pressure.step(), step);
        s.entries.extend(entries.into_iter().map(|(id, e)| (Uuid::from_u128(id), e)));
        s
    }

    /// Alpha mode follows the format, the passes follow the texels: flat
    /// alpha 250-254 is an alpha channel classed opaque.
    #[test]
    fn an_alpha_channel_of_opaque_texels_is_an_alpha_channel() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let (id, slot) = (Uuid::from_u128(1), entry(None, 0.0).slot as usize);
        s.alpha_channel_by_slot = vec![false; slot + 1];
        s.entries.insert(id, entry(None, 0.0));
        assert_eq!(s.has_alpha_channel(&id), None, "not decoded yet");
        assert_eq!(s.default_alpha_mode(&id), alpha_mode::NONE, "not decoded yet");
        s.entries.insert(id, entry(Some(0), 0.0));
        assert_eq!(s.has_alpha_channel(&id), Some(false), "RGB");
        assert_eq!(s.default_alpha_mode(&id), alpha_mode::NONE, "RGB");
        s.alpha_channel_by_slot[slot] = true;
        assert_eq!(s.entries[&id].alpha, AlphaKind::Opaque);
        assert_eq!(s.has_alpha_channel(&id), Some(true), "RGBA, opaque texels");
        assert_eq!(s.has_alpha(&id), Some(false));
        assert_eq!(s.default_alpha_mode(&id), alpha_mode::BLEND, "RGBA, opaque texels");
        assert_eq!(s.has_alpha_channel(&Uuid::from_u128(2)), None, "unknown");
    }

    #[test]
    fn the_alpha_of_a_picture_without_a_slot_is_not_known() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(1);
        let mut full = entry(Some(0), 0.0);
        full.slot = NO_SLOT;
        s.entries.insert(id, full);
        assert_eq!(s.picture_alpha(&id), None);
        s.entries.insert(id, entry(Some(0), 0.0));
        assert_eq!(s.picture_alpha(&id), Some(false));
        assert_eq!(s.picture_alpha(&aurora_prim::te::BLANK_TEXTURE), Some(false));
        assert_eq!(s.picture_alpha(&aurora_prim::te::TRANSPARENT_TEXTURE), Some(true));
    }

    #[test]
    fn the_alpha_of_a_local_picture_is_known_over_an_entry_without_a_slot() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(1);
        s.alpha_channel_by_slot = vec![false; 40];
        let mut full = entry(None, 0.0);
        full.slot = NO_SLOT;
        s.entries.insert(id, full);
        assert_eq!(s.picture_alpha(&id), None, "its file is not there yet");
        for has_alpha in [true, false] {
            s.register_local_image(id, 30, AlphaKind::Opaque, has_alpha);
            assert_eq!(s.picture_alpha(&id), Some(has_alpha));
        }
        s.unregister_local(&id);
        assert_eq!(s.picture_alpha(&id), None, "its file is gone again");
    }

    #[test]
    fn the_alpha_of_a_local_picture_is_known_in_a_slot_past_the_end_of_the_list() {
        for has_alpha in [true, false] {
            let mut s = TextureStreamer::new(PathBuf::new());
            assert!(s.alpha_channel_by_slot.is_empty());
            let id = Uuid::from_u128(1);
            s.register_local_image(id, 30, AlphaKind::Opaque, has_alpha);
            let before = s.picture_alpha(&id);
            // another upload, into a later slot, makes the list longer
            set_slot_alpha_channel(&mut s.alpha_channel_by_slot, &mut s.generation, &mut s.alpha_changes, 5000, true);
            assert_eq!((before, s.picture_alpha(&id)), (Some(has_alpha), Some(has_alpha)));
        }
    }

    #[test]
    fn creator_local_alpha_format_follows_gpu_registration_and_reload() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(1);
        s.alpha_channel_by_slot = vec![false; 2];
        s.entries.insert(id, entry(None, 0.0));
        assert_eq!(s.has_alpha_channel(&id), None);
        s.register_local_image(id, 1, AlphaKind::Opaque, true);
        assert_eq!(s.has_alpha_channel(&id), Some(true));
        assert_eq!(s.default_alpha_mode(&id), alpha_mode::BLEND);
        s.register_local_image(id, 1, AlphaKind::Opaque, false);
        assert_eq!(s.has_alpha_channel(&id), Some(false));
        assert_eq!(s.default_alpha_mode(&id), alpha_mode::NONE);
        s.unregister_local(&id);
        assert_eq!(s.has_alpha_channel(&id), None);
    }

    #[test]
    fn a_newly_visible_placeholder_can_move_up_before_the_usage_pass_ends() {
        let waiting = |key| {
            let mut e = entry(None, 0.0);
            e.fetching = true;
            e.fetch_key = key;
            e.sent = fetch_priority::texture(0.0, false);
            e
        };
        let mut s = pressed(0, (1..=5).map(|key| (u128::from(key), waiting(key))).collect());
        s.promote_visible = true;
        s.entries.get_mut(&id(2)).unwrap().cancelled = true;
        s.entries.get_mut(&id(3)).unwrap().urgent = true;
        s.entries.get_mut(&id(4)).unwrap().refs = 0;
        s.entries.get_mut(&id(5)).unwrap().decoded = Some(4);
        for i in 1..=5 {
            s.note_usage_away(&id(i), 500.0);
            s.note_usage(&id(i), 128.0);
            s.note_usage(&id(i), 140.0);
        }
        assert_eq!(s.moved, [(1, fetch_priority::texture(128.0, false))]);
        s.note_usage(&id(1), 256.0);
        assert_eq!(s.moved[1], (1, fetch_priority::texture(256.0, false)));
        s.note_usage(&id(1), 16.0);
        assert_eq!(s.moved.len(), 2);
        let mut s = pressed(0, vec![(1, waiting(1))]);
        s.promote_visible = true;
        s.set_scene_priority(true);
        s.note_remote_usage(&id(1), 2048.0);
        assert_eq!(s.moved, [(1, fetch_priority::texture(512.0, false))]);
        assert_eq!(CacheRead::new(id(1), &s.entries[&id(1)]).pixels, 512.0);
        // A smaller wall shares the map. Promote it even though the
        // resident was already asking for more pixels.
        s.note_scenery_usage(&id(1), 128.0);
        assert_eq!(s.moved[1], (1, fetch_priority::texture(2048.0, false)));
        assert_eq!(CacheRead::new(id(1), &s.entries[&id(1)]).pixels, 2048.0);
    }

    #[test]
    fn a_larger_size_on_screen_asks_for_its_level_before_the_next_pass() {
        let mut s = pressed(0, vec![(1, large(Some(4)))]);
        let want = |s: &TextureStreamer| s.entries[&id(1)].want;
        s.note_usage(&id(1), 128.0);
        s.recompute_wants();
        assert_eq!(want(&s), 4);
        assert!(!s.entries[&id(1)].has_work());
        // the camera came closer, or another face shows it larger
        s.note_usage(&id(1), 512.0);
        assert_eq!(want(&s), 2);
        assert!(s.entries[&id(1)].has_work() && s.entries[&id(1)].queued);
        // a smaller face noted after it changes nothing, nor does the pass
        s.note_usage(&id(1), 300.0);
        assert_eq!(want(&s), 2);
        s.recompute_wants();
        assert_eq!(want(&s), 2);
        // the passes alone go back to a coarser level
        s.note_usage(&id(1), 128.0);
        assert_eq!(want(&s), 2);
        s.recompute_wants();
        assert_eq!(want(&s), 3);
    }

    #[test]
    fn a_larger_size_on_screen_leaves_alone_what_holds_the_levels_back() {
        // the maximum resolution
        let mut s = pressed(0, vec![(1, large(Some(4)))]);
        s.set_max_resolution(512);
        s.note_usage(&id(1), 128.0);
        s.recompute_wants();
        s.note_usage(&id(1), 4000.0);
        assert_eq!(s.entries[&id(1)].want, 2);
        // the memory: a pass weighs all the textures together
        let mut s = pressed(1, vec![(1, large(Some(4)))]);
        s.note_usage(&id(1), 128.0);
        s.recompute_wants();
        let held = s.entries[&id(1)].want;
        s.note_usage(&id(1), 2048.0);
        assert_eq!(s.entries[&id(1)].want, held);
        s.recompute_wants();
        assert!(s.entries[&id(1)].want < held);
        // the 3D drawing paused
        let mut s = pressed(0, vec![(1, large(Some(4)))]);
        s.note_usage(&id(1), 128.0);
        s.recompute_wants();
        s.wants_dropped = true;
        s.note_usage(&id(1), 2048.0);
        assert_eq!(s.entries[&id(1)].want, 4);
    }

    #[test]
    fn loading_sample_counts_shared_textures_with_the_scenery_once() {
        let mut s = pressed(0, vec![]);
        s.test_used(id(1), 2, Some(0));
        s.test_used(id(2), 1, None);
        s.test_used(id(3), 1, None);
        s.note_scenery_usage(&id(1), 64.0);
        s.note_remote_usage(&id(1), 128.0);
        s.note_remote_usage(&id(2), 64.0);
        s.note_usage(&id(3), 64.0);
        assert_eq!(s.loading_sample(), [[1, 1], [0, 1]]);
    }

    #[test]
    fn scene_priority_reorders_queued_bakes_and_uploads_without_changing_demand() {
        let mut bake = entry(None, 800.0);
        bake.source = TexSource::Bake { url: String::new() };
        bake.fetching = true;
        bake.fetch_key = 19;
        bake.sent = fetch_priority::texture(800.0, false);
        let mut s = pressed(0, vec![(1, entry(None, 0.0)), (2, entry(None, 0.0)), (3, bake)]);
        let decoded = |n| texture_result(id(n), 0, vec![(1, 1, vec![255; 4])], (AlphaKind::Opaque, false), None, None);
        // A larger worn texture is already waiting when the wall arrives.
        s.note_remote_usage(&id(1), 800.0);
        s.on_job(decoded(1));
        s.note_scenery_usage(&id(2), 600.0);
        s.on_job(decoded(2));
        let first = |s: &TextureStreamer| s.uploads.heap.peek().unwrap().id;
        assert_eq!(first(&s), id(1));
        let bytes = TextureStreamer::bytes_needed(&s.entries[&id(1)]);
        s.set_scene_priority(true);
        assert_eq!(first(&s), id(2));
        assert_eq!(s.moved, [(19, fetch_priority::texture(200.0, false))]);
        let worn = &s.entries[&id(1)];
        assert_eq!(TextureStreamer::bytes_needed(worn), bytes);
        let start = worn.users.waiting.unwrap();
        let later = start + TextureUsers::AGE;
        assert_eq!(worn.priority_pixels(worn.px_now(), start), 200.0);
        assert_eq!(worn.priority_pixels(worn.px_now(), later), 400.0);
        assert!(TextureStreamer::rank(worn, start).1 > fetch_priority::texture(2048.0, true));
        s.uploads.rerank(&s.entries, later);
        assert_eq!(first(&s), id(2));
        assert_eq!(s.uploads.heap.iter().find(|u| u.id == id(1)).unwrap().turn.pixels, 400.0);
        s.set_scene_priority(false);
        assert_eq!(first(&s), id(1));
        assert_eq!(s.moved.last(), Some(&(19, fetch_priority::texture(800.0, false))));
        assert_eq!(s.uploads.heap.peek().unwrap().turn.pixels, 800.0);
    }

    #[test]
    fn scene_priority_protects_shared_maps_our_bakes_and_fixed_or_boosted_uses() {
        let mut s = pressed(0, (1..=7).map(|n| (n, entry(None, 0.0))).collect());
        s.set_scene_priority(true);
        s.note_usage(&id(1), 10.0);
        for n in 1..=7 {
            s.note_remote_usage(&id(n), 800.0);
        }
        s.note_usage(&id(2), 10.0);
        let own = s.entries.get_mut(&id(3)).unwrap();
        own.source = TexSource::Bake { url: String::new() };
        own.urgent = true;
        s.note_usage_fixed(&id(4), 2048.0);
        s.note_usage_boosted(&id(5), 1024.0);
        s.want_sculpt(&id(6));
        s.recompute_wants();
        for n in 1..=6 {
            assert!(s.entries[&id(n)].users.waiting.is_none(), "special use {n}");
        }
        let now = Instant::now();
        assert_eq!(
            TextureStreamer::rank(&s.entries[&id(3)], now),
            (Lane::Urgent, fetch_priority::urgent::OWN)
        );
        assert_eq!(
            TextureStreamer::rank(&s.entries[&id(7)], now).1,
            fetch_priority::texture(200.0, false)
        );
        assert_eq!(s.entries[&id(7)].want, s.entries[&id(1)].want);
        // The second pass has not reached the wall yet. Its earlier use
        // still protects the map until a full pass sees only the wearer.
        s.note_remote_usage(&id(1), 800.0);
        s.entries.get_mut(&id(1)).unwrap().update_priority(true, now);
        assert!(s.entries[&id(1)].users.waiting.is_none());
        s.recompute_wants();
        assert!(s.entries[&id(1)].users.waiting.is_some());
        s.release(&id(1));
        assert!(s.entries[&id(1)].users.waiting.is_none());
    }

    #[test]
    fn a_waiting_download_follows_the_view_and_goes_with_its_last_user() {
        let waiting = |key: u64, refs: u32, sent_px: f32| {
            let mut e = entry(None, 300.0);
            e.refs = refs;
            e.fetching = true;
            e.fetch_key = key;
            e.sent = fetch_priority::texture(sent_px, false);
            e
        };
        // asked for while far, now large on screen; nothing uses the second
        // any more; the third has not moved
        let mut s = pressed(
            0,
            vec![(1, waiting(11, 1, 10.0)), (2, waiting(12, 0, 300.0)), (3, waiting(13, 1, 300.0))],
        );
        for (key, n) in [(11, 1), (12, 2), (13, 3)] {
            s.by_fetch_key.insert(key, Uuid::from_u128(n));
        }
        s.recompute_wants();
        assert_eq!(s.moved, [(11, fetch_priority::texture(300.0, false))]);
        assert_eq!(s.dropped, [12]);
        // (its answer is still awaited: the queue's, or the reply's)
        assert!(s.entries[&Uuid::from_u128(2)].fetching);
        assert!(s.by_fetch_key.contains_key(&12));
        assert!(s.by_fetch_key.contains_key(&13));
        // cancelled once only
        s.dropped.clear();
        s.recompute_wants();
        assert!(s.dropped.is_empty());
        // taken out of the queue before it was sent: asked again once used
        s.on_fetch(FetchResult {
            key: 12,
            status: 0,
            complete: false,
            total: None,
            offset: 0,
            data: Err("cancelled before it was sent".to_owned()),
            cancelled: true,
        });
        let e = &s.entries[&Uuid::from_u128(2)];
        assert!(!e.fetching && !e.cancelled && e.failures == 0 && e.last_error.is_none());
        assert!(!s.by_fetch_key.contains_key(&12));
    }

    #[test]
    fn a_released_bake_source_wakes_only_on_its_own_reply() {
        let waiting = |key| {
            let mut e = entry(None, 100.0);
            e.fetching = true;
            e.fetch_key = key;
            e
        };
        let mut s = pressed(0, vec![(1, waiting(11)), (2, waiting(12))]);
        s.by_fetch_key.extend([(11, id(1)), (12, id(2))]);
        let watch = s.watch_bake_sources(HashSet::from([id(1)]));
        s.release(&id(1));
        let reply = |key| FetchResult {
            key,
            status: 200,
            complete: true,
            total: None,
            offset: 0,
            data: Ok(vec![7; 600]),
            cancelled: false,
        };
        s.on_fetch(reply(12));
        assert!(!watch.changed());
        s.on_fetch(reply(11));
        assert!(watch.changed());
        assert!(s.bake_watch.is_none());
        assert_eq!(s.entries[&id(1)].refs, 0);
    }

    #[test]
    fn a_download_already_sent_keeps_its_bytes_when_its_last_user_goes() {
        // #2830: a slideshow picture whose download outlasts its turn on
        // the face; its bytes were thrown away and asked for again at each
        // turn, so it never showed
        let mut e = entry(None, 300.0);
        e.refs = 0;
        e.fetching = true;
        e.fetch_key = 21;
        e.sent = fetch_priority::texture(300.0, false);
        let mut s = pressed(0, vec![(1, e)]);
        s.by_fetch_key.insert(21, Uuid::from_u128(1));
        s.recompute_wants();
        assert_eq!(s.dropped, [21]);
        let body = vec![7u8; 600];
        s.on_fetch(FetchResult {
            key: 21,
            status: 206,
            complete: false,
            total: None,
            offset: 0,
            data: Ok(body.clone()),
            cancelled: false,
        });
        let e = &s.entries[&Uuid::from_u128(1)];
        assert_eq!(*e.data, body);
        assert!(!e.fetching && !e.cancelled && e.failures == 0);
        // and the next turn of the picture starts from them
        assert_eq!(next_range(e.data.len(), 2000).start, 599);
    }

    #[test]
    fn our_own_bakes_are_urgent() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let me = Uuid::from_u128(0xA1);
        s.set_agent(&me);
        let bake = |avatar: Uuid| TexSource::Bake {
            url: format!("https://appearance.example/texture/{avatar}/head/{}", Uuid::from_u128(7)),
        };
        assert!(own_bake(&s.own_bakes, s.own_agent, &bake(me)));
        assert!(!own_bake(&s.own_bakes, s.own_agent, &bake(Uuid::from_u128(0xB2))));
        assert!(!own_bake(&s.own_bakes, s.own_agent, &TexSource::Asset));
        // before login, nothing is ours
        assert!(!own_bake("", Uuid::nil(), &bake(me)));
    }

    #[test]
    fn nothing_is_lowered_without_memory_pressure() {
        let mut s = pressed(0, vec![(1, entry(Some(0), 20.0)), (2, entry(Some(0), 0.0))]);
        s.recompute_wants();
        assert!(s.reductions.is_empty());
        // (loading still follows the size on screen)
        assert_eq!(s.entries[&Uuid::from_u128(1)].want, 5);
    }

    #[test]
    fn a_texture_has_work_until_it_shows_the_level_it_wants() {
        // (the test entry: in use, disk cache looked up, level 0 wanted)
        let mut e = entry(None, 100.0);
        assert!(e.has_work(), "never loaded");
        e.cache_state = 0;
        assert!(e.has_work(), "its first disk read");
        // a read, a download or a decode under way: their result is awaited
        e.cache_state = 1;
        assert!(!e.has_work());
        e.cache_state = 2;
        e.fetching = true;
        assert!(!e.has_work());
        e.fetching = false;
        e.decoding = true;
        assert!(!e.has_work());
        e.decoding = false;
        // shown at a coarser level than wanted, then at that level
        e.decoded = Some(2);
        assert!(e.has_work());
        e.decoded = Some(0);
        assert!(!e.has_work());
        // a coarser level wanted is nothing to load
        e.want = 3;
        assert!(!e.has_work());
        // nothing uses it: it only waits for its eviction
        e.decoded = None;
        assert!(e.has_work());
        e.refs = 0;
        assert!(!e.has_work());
    }

    /// The counters a walk of every texture gives.
    pub(super) fn walked(s: &TextureStreamer) -> Counts {
        let mut c = Counts::default();
        for e in s.entries.values() {
            c.change(0, e.count_bits());
        }
        c
    }

    #[test]
    fn textures_are_listed_once_and_counted_as_they_change() {
        let mut s = pressed(0, vec![(1, entry(None, 100.0)), (2, entry(Some(0), 100.0))]);
        let (new, shown) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let settle = |s: &mut TextureStreamer, id: Uuid, change: &dyn Fn(&mut Entry)| {
            let e = s.entries.get_mut(&id).expect("entry");
            change(e);
            TextureStreamer::settle(&mut s.todo, &mut s.counts, id, e);
        };
        // the one to load is listed, once; the one shown is only counted
        for _ in 0..2 {
            settle(&mut s, new, &|_| {});
            settle(&mut s, shown, &|_| {});
        }
        assert_eq!(s.todo, [new]);
        assert_eq!(
            s.counts,
            Counts {
                loaded: 1,
                ..Default::default()
            }
        );
        // its download starts, then fails
        settle(&mut s, new, &|e| e.fetching = true);
        assert_eq!((s.counts.fetching, s.counts.failing), (1, 0));
        settle(&mut s, new, &|e| {
            e.fetching = false;
            e.last_error = Some("status 503".into());
        });
        assert_eq!((s.counts.fetching, s.counts.failing), (0, 1));
        assert_eq!(s.counts, walked(&s));
        // nothing uses it any more: no longer failing, as for the walk
        s.release(&new);
        assert_eq!(s.counts.failing, 0);
        assert_eq!(s.counts, walked(&s));
        // a finer level wanted of the one shown lists it; shown, it is done
        settle(&mut s, shown, &|e| e.decoded = Some(3));
        assert_eq!(s.todo, [new, shown]);
        settle(&mut s, shown, &|e| e.decoded = Some(0));
        assert_eq!(s.counts.loaded, 1);
        // the pass over every texture keeps both right
        s.recompute_wants();
        assert_eq!(s.counts, walked(&s));
        for (id, e) in &s.entries {
            assert!(!e.has_work() || e.queued, "{id}");
        }
    }

    #[test]
    fn pressure_lists_what_is_finer_than_its_size_on_screen() {
        let bake = Entry {
            source: TexSource::Bake { url: String::new() },
            ..entry(Some(0), 20.0)
        };
        let sculpt = Entry {
            keep_pixels: true,
            ..entry(Some(0), 20.0)
        };
        let unused = Entry {
            refs: 0,
            ..entry(Some(0), 20.0)
        };
        let decoding = Entry {
            decoding: true,
            ..entry(Some(0), 20.0)
        };
        let mut s = pressed(
            1,
            vec![
                (1, entry(Some(0), 200.0)),
                (2, entry(Some(0), 900.0)),
                (3, entry(Some(3), 200.0)),
                (4, entry(None, 0.0)),
                (5, bake),
                (6, sculpt),
                (7, unused),
                (8, decoding),
                (9, entry(Some(0), 20.0)),
                (10, entry(Some(1), 40.0)),
            ],
        );
        s.ui_wanted.insert(Uuid::from_u128(9));
        s.recompute_wants();
        // only the textures loaded finer than their size on screen asks
        // for: the one at 200 px to level 1 (level 2 would load it again
        // at 256 px), the one at 40 px to level 4; the largest is last
        // (taken first)
        assert_eq!(
            s.reductions.iter().map(|r| (r.id, r.keep, r.held)).collect::<Vec<_>>(),
            [(id(10), 4, chain(512)), (id(1), 1, chain(1024))]
        );
        // bytes one step below: the same textures at the same levels
        assert!(s.bytes_below > 0);
        // the sizes decay for the next pass
        assert_eq!(s.entries[&Uuid::from_u128(1)].need_px, 100.0);
    }

    /// While the 3D drawing is paused nothing notes the sizes on screen:
    /// the paused pass keeps them as they were, and gaming mode still drops
    /// every texture, bakes included, from there (#4155).
    #[test]
    fn the_paused_pass_keeps_the_sizes_and_still_gives_gaming_modes_memory_back() {
        let bake = Entry {
            source: TexSource::Bake { url: String::new() },
            ..entry(Some(0), 200.0)
        };
        let mut s = pressed(texture_budget::MAX_PRESSURE, vec![(1, entry(Some(0), 200.0)), (2, bake)]);
        let t0 = Instant::now();
        s.background.update(t0, true, true, false);
        s.background.update(t0 + texture_budget::MINIMIZED_AFTER, true, true, false);
        s.stepped_back = true;
        s.recompute_wants_frozen();
        s.recompute_wants_frozen();
        assert_eq!(s.entries[&Uuid::from_u128(1)].need_px, 200.0, "not halved while paused");
        assert!(s.wants_dropped());
        let lowered = |id: u128| s.reductions.iter().find(|r| r.id == Uuid::from_u128(id)).map(|r| r.keep);
        assert!(lowered(1).is_some(), "the object's texture is lowered");
        assert_eq!(lowered(2), lowered(1), "the bake to the same last level");
    }

    /// Gaming mode lowers the avatars' bakes with the rest, which a window
    /// only minimised keeps (#4155), and a photo started then sees the
    /// textures dropped until a pass that does not drop them; the bakes
    /// count among what it waits for.
    #[test]
    fn gaming_mode_lowers_the_bakes_and_a_photo_waits_for_them() {
        let bake = || Entry {
            source: TexSource::Bake { url: String::new() },
            ..entry(Some(0), 200.0)
        };
        let streamer = |stepped_back: bool| {
            let mut s = pressed(
                texture_budget::MAX_PRESSURE,
                vec![
                    (1, entry(Some(0), 200.0)),
                    (2, bake()),
                    (
                        3,
                        Entry {
                            source: host(0xB0),
                            ..entry(Some(0), 200.0)
                        },
                    ),
                ],
            );
            let t0 = Instant::now();
            // (gaming mode counts as minimised, `press`)
            s.background.update(t0, true, true, false);
            s.background.update(t0 + texture_budget::MINIMIZED_AFTER, true, true, false);
            s.stepped_back = stepped_back;
            s.recompute_wants();
            s
        };
        let lowered = |s: &TextureStreamer, id: u128| s.reductions.iter().find(|r| r.id == Uuid::from_u128(id)).map(|r| r.keep);
        let mut gaming = streamer(true);
        assert!(gaming.wants_dropped());
        let object = lowered(&gaming, 1).expect("the object's texture is lowered");
        assert_eq!(lowered(&gaming, 2), Some(object), "the bake to the same last level");
        assert_eq!(lowered(&gaming, 3), Some(object), "a host bake too");
        let minimised = streamer(false);
        assert!(!minimised.wants_dropped());
        assert!(lowered(&minimised, 1).is_some());
        assert_eq!(lowered(&minimised, 2), None, "a minimised window keeps its bakes");
        assert_eq!(lowered(&minimised, 3), None, "its host bakes too");
        // a photo ends gaming mode: the next pass no longer drops
        gaming.stepped_back = false;
        gaming.recompute_wants();
        assert!(!gaming.wants_dropped());
        // and, back in front, a bake in view still at its last level counts
        // among the textures the photo waits for, whether it comes from the
        // bake service or from its simulator
        let mut photo = pressed(
            0,
            vec![
                (
                    2,
                    Entry {
                        source: TexSource::Bake { url: String::new() },
                        ..entry(Some(object), 200.0)
                    },
                ),
                (
                    3,
                    Entry {
                        source: host(0xB0),
                        ..entry(Some(object), 200.0)
                    },
                ),
            ],
        );
        photo.can_fetch = true;
        photo.recompute_wants();
        assert_eq!(photo.pending_in_view(), 2);
        // neither comes through ViewerAsset: they count without it, even
        // with nothing held of them yet
        photo.can_fetch = false;
        for e in photo.entries.values_mut() {
            e.decoded = None;
            e.cache_state = 2;
        }
        photo.recompute_wants();
        assert_eq!(photo.pending_in_view(), 2);
    }

    #[test]
    fn pressure_lowers_only_what_brings_the_memory_under_its_goal() {
        // three 1024 textures loaded whole, 200 px on screen: each would
        // give back three quarters of its bytes at level 1
        let mb = chain(1024);
        let lower = |to_lower: u64| {
            let mut s = pressed(1, (1..=3).map(|id| (id, entry(Some(0), 200.0))).collect());
            s.to_lower = to_lower;
            s.recompute_wants();
            s.reduce(Duration::ZERO, |_, levels, _| ShrinkResult::Applied(levels));
            assert!(s.reductions.is_empty());
            (1..=3).filter(|&n| s.entries[&id(n)].decoded == Some(1)).collect::<Vec<_>>()
        };
        // a little more than one gives back: two of them, taken from the end
        assert_eq!(lower(mb), vec![2, 3]);
        // under the goal: nothing lowered
        assert!(lower(0).is_empty());
        // far over it: all of them
        assert_eq!(lower(10 * mb), vec![1, 2, 3]);
    }

    #[test]
    fn a_skipped_frame_leaves_the_original_level_for_a_new_hud() {
        let mut s = pressed(0, vec![(1, entry(Some(0), 1024.0))]);
        (s.share, s.foreground.stage) = (None, Recovery::Guard);
        s.note_scenery_usage(&id(1), 1024.0);
        s.recompute_wants();
        assert_eq!(s.reductions.len(), 1);
        // The busy render thread skipped the previous frame's callback.
        // On the next frame the UI registers its use before that callback.
        s.note_usage_fixed(&id(1), 1024.0);
        s.reduce(Duration::ZERO, |_, _, _| panic!("the HUD still needs this layer"));
        assert!(s.reductions.is_empty());
        assert_eq!(s.entries[&id(1)].gpu_size, (1024, 1024));
        assert_eq!(s.entries[&id(1)].decoded, Some(0));
    }

    #[test]
    fn a_full_page_keeps_smaller_recovery_candidates_until_the_goal_is_met() {
        let mut s = pressed(0, (1..=3).map(|n| (n, entry(Some(0), 1024.0))).collect());
        (s.share, s.foreground.stage) = (None, Recovery::Guard);
        s.entries.get_mut(&id(3)).unwrap().slot = 30;
        s.entries.get_mut(&id(2)).unwrap().gpu_size = (512, 512);
        s.entries.get_mut(&id(1)).unwrap().gpu_size = (512, 512);
        for n in 1..=3 {
            s.note_scenery_usage(&id(n), 1024.0);
        }
        s.to_lower = 1024;
        s.recompute_wants();
        let mut attempts = Vec::new();
        s.reduce(Duration::ZERO, |slot, levels, _| {
            attempts.push(slot);
            if slot == 30 {
                ShrinkResult::Wait(7)
            } else {
                ShrinkResult::Applied(levels)
            }
        });
        assert_eq!(attempts, [30, 9]);
        assert_eq!(s.entries[&id(3)].decoded, Some(0));
        assert_eq!(s.entries[&id(2)].decoded, Some(1));
        assert_eq!(s.entries[&id(1)].decoded, Some(0));
        assert_eq!(s.to_lower, 0);
        assert!(s.reductions.is_empty());
    }

    #[test]
    fn waiting_recovery_uses_the_current_scenery_limit_for_a_newly_shared_map() {
        let mut s = pressed(0, (1..=2).map(|n| (n, entry(Some(0), 1024.0))).collect());
        (s.share, s.foreground.stage) = (None, Recovery::Guard);
        s.reserve = 1;
        for n in 1..=2 {
            s.note_remote_usage(&id(n), 1024.0);
        }
        s.recompute_wants();
        s.reduce(Duration::ZERO, |_, levels, _| {
            assert_eq!(levels, 4);
            ShrinkResult::Wait(42)
        });
        s.note_scenery_usage(&id(1), 1024.0);
        s.reduce(Duration::ZERO, |_, levels, revision| {
            assert_eq!(revision, Some(42));
            ShrinkResult::Applied(levels)
        });
        assert_eq!(s.entries[&id(1)].gpu_size, (256, 256));
        assert_eq!(s.entries[&id(2)].gpu_size, (64, 64));
    }

    /// The turn of a texture that covers so many pixels.
    fn shows(first: bool, pixels: f32) -> Turn {
        Turn {
            first,
            pixels,
            ..Default::default()
        }
    }

    fn pending(id: u128, discard: u8) -> PendingUpload {
        PendingUpload {
            id: Uuid::from_u128(id),
            discard,
            from: FINISHED,
            staged: None,
            mips: vec![(1, 1, vec![0; 4])],
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            turn: Turn::default(),
            original_pixels: 0.0,
            epoch: 0,
            derived: false,
            held: false,
        }
    }

    #[test]
    fn foreground_recovery_shrinks_remote_bakes_and_protects_shared_and_fixed_maps() {
        let mut s = pressed(0, (1..=8).map(|id| (id, entry((id != 8).then_some(0), 1024.0))).collect());
        s.can_fetch = true;
        (s.share, s.foreground.stage) = (None, Recovery::Reclaim);
        s.reserve = 32 << 20;
        for n in [1, 2] {
            s.entries.get_mut(&id(n)).unwrap().source = TexSource::Bake { url: String::new() };
        }
        s.entries.get_mut(&id(2)).unwrap().urgent = true;
        s.note_remote_usage(&id(1), 1024.0);
        s.note_remote_usage(&id(3), 1024.0);
        s.note_scenery_usage(&id(3), 1024.0);
        s.note_usage_fixed(&id(4), 1024.0);
        s.note_usage_boosted(&id(5), 1024.0);
        s.want_sculpt(&id(6));
        s.note_usage_away(&id(7), 1024.0);
        s.note_scenery_usage(&id(8), 1024.0);
        s.recompute_wants();
        s.recompute_wants_frozen();
        assert!(s.in_crisis());
        assert_eq!(s.pending_scenery, 1);
        assert_eq!(s.entries[&id(1)].want, 5);
        assert_eq!(s.entries[&id(3)].want, 3);
        assert_eq!(s.entries[&id(8)].loading_limit, Some(128));
        for n in [2, 4, 5, 6] {
            assert_eq!(s.entries[&id(n)].loading_limit, None);
        }
        assert_eq!(
            s.reductions.iter().rev().map(|r| r.id).collect::<Vec<_>>(),
            vec![id(7), id(1), id(3)]
        );
        s.foreground.stage = Recovery::Normal;
        s.reserve = 0;
        s.note_remote_usage(&id(1), 1024.0);
        s.recompute_wants();
        assert_eq!(s.entries[&id(1)].want, 0);
        assert!(s.reductions.is_empty());
    }

    #[test]
    fn a_waiting_resolution_limit_rechecks_the_size_of_new_huds_and_previews() {
        let mut s = pressed(0, (1..=3).map(|i| (i, entry(Some(0), 1024.0))).collect());
        (s.share, s.foreground.stage) = (None, Recovery::Guard);
        s.set_max_resolution(512);
        for i in 1..=3 {
            s.note_scenery_usage(&id(i), 1024.0);
        }
        s.recompute_wants();
        assert!(s.reductions.iter().any(|r| r.reason == ReductionReason::Recovery));
        assert!(s.reductions.iter().any(|r| r.reason == ReductionReason::MaxResolution));
        let frame = Duration::from_millis(32);
        s.reduce(frame, |_, _, _| ShrinkResult::Wait(42));
        s.note_usage_fixed(&id(1), 1024.0);
        s.note_usage_boosted(&id(2), 1024.0);
        s.note_usage_fixed(&id(3), 512.0);
        s.reduce(frame, |_, levels, _| ShrinkResult::Applied(levels));
        assert_eq!(s.entries[&id(1)].gpu_size, (1024, 1024));
        assert_eq!(s.entries[&id(2)].gpu_size, (1024, 1024));
        assert_eq!(s.entries[&id(3)].gpu_size, (512, 512));
        assert!(s.reductions.is_empty());
    }

    #[test]
    fn blocked_reductions_do_not_starve_smaller_pages_across_wants_passes() {
        let most = *REDUCTIONS_PER_FRAME.start() as u128;
        let mut s = pressed(0, (1..=most + 1).map(|i| (i, entry(Some(0), 1024.0))).collect());
        s.set_max_resolution(512);
        s.recompute_wants();
        let mut attempts = 0;
        s.reduce(Duration::ZERO, |_, _, _| {
            attempts += 1;
            ShrinkResult::Wait(42)
        });
        assert_eq!(attempts, most);
        assert_eq!(s.reductions.back().unwrap().id, id(1));
        s.recompute_wants();
        assert_eq!(s.reductions.back().unwrap().id, id(1));
        s.reduce(Duration::ZERO, |_, levels, _| ShrinkResult::Applied(levels));
        assert_eq!(s.entries[&id(1)].gpu_size, (512, 512));
    }

    #[test]
    fn a_recovery_shrink_waits_for_a_layer_and_rechecks_hud_and_preview_users() {
        let mut s = pressed(
            0,
            (1..=4)
                .map(|i| {
                    (
                        i,
                        Entry {
                            slot: i as u32 + 10,
                            ..entry(Some(0), 1024.0)
                        },
                    )
                })
                .collect(),
        );
        (s.share, s.foreground.stage) = (None, Recovery::Guard);
        for i in 1..=4 {
            s.note_scenery_usage(&id(i), 1024.0);
        }
        s.recompute_wants();
        assert_eq!(s.reductions.len(), 4);
        let frame = Duration::from_millis(32);
        s.reduce(frame, |slot, levels, revision| {
            assert_eq!(revision, None, "only one attempt per frame");
            assert_eq!(levels, 2);
            ShrinkResult::Wait(u64::from(slot) + 100)
        });
        assert_eq!(s.reductions.len(), 4);
        assert_eq!(s.stats.reduced, 0);
        for e in s.entries.values() {
            assert_eq!((e.decoded, e.gpu_size), (Some(0), (1024, 1024)));
        }
        s.note_usage_fixed(&id(1), 1024.0);
        s.note_usage_boosted(&id(2), 1024.0);
        s.reduce(frame, |slot, levels, revision| {
            assert_eq!(revision, Some(u64::from(slot) + 100));
            match slot {
                13 => ShrinkResult::Applied(levels),
                14 => ShrinkResult::Invalid,
                _ => panic!("a protected texture was retried"),
            }
        });
        assert!(s.reductions.is_empty());
        assert_eq!(s.entries[&id(1)].decoded, Some(0));
        assert_eq!(s.entries[&id(2)].decoded, Some(0));
        assert_eq!(s.entries[&id(3)].decoded, Some(2));
        assert_eq!(s.entries[&id(3)].gpu_size, (256, 256));
        assert_eq!(s.entries[&id(4)].decoded, Some(0));
        assert_eq!(s.stats.reduced, 1);
    }

    #[test]
    fn a_queued_chain_fits_a_smaller_page_without_another_decode() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        let mut u = pending(42, 1);
        u.mips = [512, 256, 128, 64].map(|n| (n, n / 2, vec![1])).into();
        q.push(u, shows(true, 512.0));
        let mut u = q.pop(&mut trash).unwrap();
        u.fit_memory(128, 5, &mut trash);
        assert_eq!(u.discard, 3);
        assert_eq!(u.chain(), Some((TexelFormat::Rgba8, 128, 64, 2)));
        q.requeue(u);
        assert_eq!(q.queued((TexelFormat::Rgba8, 512, 256, 4)), 0);
        assert_eq!(q.queued((TexelFormat::Rgba8, 128, 64, 2)), 1);
        assert!(q.covers(&id(42), 0, 3));
        assert!(!q.covers(&id(42), 0, 2));
        let mut u = q.pop(&mut trash).unwrap();
        u.fit_memory(32, 3, &mut trash);
        assert_eq!(u.discard, 3, "the source has no coarser discard");
        u.fit_memory(32, 5, &mut trash);
        assert_eq!(u.discard, 4);
        assert_eq!(u.mips.len(), 1);
    }

    #[test]
    fn uploads_not_copyable_yet_wait_apart() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        // texture 1 is the most urgent, but a job still writes in its chunk
        let mut held = pending(1, 0);
        held.held = true;
        q.push(held, shows(true, 900.0));
        q.push(pending(2, 0), shows(true, 50.0));
        q.push(pending(3, 0), shows(false, 400.0));
        assert_eq!(q.len(), 3);
        assert!(!q.starved() && q.next_is_first());
        q.promote_ready();
        // the copyable ones go, in their order, without meeting the other
        assert_eq!(q.pop(&mut trash).map(|u| u.id.as_u128()), Some(2));
        assert_eq!(q.pop(&mut trash).map(|u| u.id.as_u128()), Some(3));
        assert!(q.pop(&mut trash).is_none());
        assert_eq!(q.len(), 1);
        assert!(q.starved(), "its chunk is wanted now");
        // its chunk is closed: it takes its place among the newer ones
        q.push(pending(4, 0), shows(true, 100.0));
        q.unready[0].held = false;
        assert!(!q.starved());
        q.promote_ready();
        assert!(q.unready.is_empty());
        let order: Vec<u128> = std::iter::from_fn(|| q.pop(&mut trash)).map(|u| u.id.as_u128()).collect();
        assert_eq!(order, [1, 4]);
        // a coarser level waiting apart is dropped for a finer one in the heap
        let mut coarse = pending(5, 2);
        coarse.held = true;
        q.push(coarse, shows(true, 10.0));
        q.push(pending(5, 0), shows(true, 10.0));
        q.unready[0].held = false;
        q.promote_ready();
        let got: Vec<u8> = std::iter::from_fn(|| q.pop(&mut trash)).map(|u| u.discard).collect();
        assert_eq!(got, [0]);
        assert!(q.finest.is_empty() && q.len() == 0);
    }

    #[test]
    fn waiting_uploads_are_counted_per_chain_size() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        let sized = |id, discard, mips: &[(u32, u32)]| {
            let mut u = pending(id, discard);
            u.mips = mips.iter().map(|&(w, h)| (w, h, vec![0; (w * h * 4) as usize])).collect();
            u
        };
        let (big, small) = ([(4, 4), (2, 2), (1, 1)], [(2, 2), (1, 1)]);
        // copyable or not, both wait for a layer of their size
        let mut held = sized(1, 0, &big);
        held.held = true;
        q.push(held, shows(true, 10.0));
        q.push(sized(2, 0, &big), shows(true, 20.0));
        q.push(sized(3, 0, &small), shows(true, 30.0));
        assert_eq!(
            (q.queued(rgba(4, 4, 3)), q.queued(rgba(2, 2, 2)), q.queued(rgba(8, 8, 4))),
            (2, 1, 0)
        );
        // the one popped no longer counts; put back, it does again
        let u = q.pop(&mut trash).expect("upload");
        assert_eq!((u.id.as_u128(), q.queued(rgba(2, 2, 2))), (3, 0));
        q.requeue(u);
        assert_eq!(q.queued(rgba(2, 2, 2)), 1);
        // a texture takes one layer, for its finest level: the others, before
        // it or after it, are retired at their turn
        q.push(sized(4, 2, &small), shows(true, 90.0));
        assert_eq!(q.queued(rgba(2, 2, 2)), 2);
        q.push(sized(4, 0, &big), shows(true, 90.0));
        q.push(sized(4, 2, &small), shows(true, 90.0));
        assert_eq!((q.queued(rgba(4, 4, 3)), q.queued(rgba(2, 2, 2))), (3, 1));
        q.unready[0].held = false;
        q.promote_ready();
        while q.pop(&mut trash).is_some() {}
        assert!(q.chains.is_empty());
    }

    /// The level `level` of texture 1, of 1024 pixels, waits for its turn while
    /// that one is `e`.
    fn waits(e: Entry, level: u8) -> TextureStreamer {
        let mut s = pressed(0, vec![(1, e)]);
        s.on_job(JobResult::Texture {
            id: id(1),
            discard: level,
            from: FINISHED,
            mips: (level..=10).map(|level| (1024 >> level, 1024 >> level, Vec::new())).collect(),
            staged: None,
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            sculpt: None,
        });
        assert_eq!(s.uploads.len(), 1);
        s
    }

    #[test]
    fn a_page_is_made_only_for_a_picture_that_takes_a_layer() {
        let shown = |gpu_format, made_from| Entry {
            gpu_format,
            made_from,
            ..entry(Some(0), 1024.0)
        };
        for (its_slot_shows, e, layers) in [
            ("nothing", entry(None, 1024.0), 1),
            ("a smaller one", entry(Some(1), 1024.0), 1),
            ("a blurred one of its size", shown(TexelFormat::Rgba8, 8_000), 0),
            ("the same in the other format", shown(TexelFormat::Bc7, 8_000), 1),
            // (what waits is dropped at its turn)
            ("one that is as good", shown(TexelFormat::Bc7, FINISHED), 0),
        ] {
            let s = waits(e, 0);
            assert_eq!(s.uploads.queued(rgba(1024, 1024, 11)), layers, "{its_slot_shows}");
        }
    }

    #[test]
    fn the_layers_to_be_taken_follow_what_becomes_of_the_textures() {
        let layers = |s: &TextureStreamer| s.uploads.chains.values().sum::<u32>();
        // what waits is dropped at its turn
        let mut s = waits(entry(None, 1024.0), 0);
        assert_eq!(layers(&s), 1);
        assert!(s.refresh(&id(1)));
        assert_eq!(layers(&s), 0, "refreshed");
        let mut s = waits(entry(None, 1024.0), 0);
        s.demo_reread(&id(1));
        assert_eq!(layers(&s), 0, "read again");
        let mut s = waits(entry(None, 1024.0), 0);
        s.evict(&mut Slots::default(), vec![id(1)]);
        assert_eq!(layers(&s), 0, "evicted");
        // written where a blurred one is, until that one is made smaller
        let blurred = Entry {
            made_from: 8_000,
            ..entry(Some(0), 1024.0)
        };
        let mut s = waits(blurred, 0);
        assert_eq!(layers(&s), 0);
        s.share = None;
        s.reductions.push_back(Reduction {
            id: id(1),
            keep: 1,
            held: 0,
            reason: ReductionReason::MaxResolution,
            waiting_for: None,
        });
        s.reduce(Duration::ZERO, |_, levels, _| ShrinkResult::Applied(levels));
        assert_eq!(layers(&s), 1, "lowered");
        // coarser than the one shown, until the card loses that one
        let mut s = waits(entry(Some(0), 1024.0), 1);
        assert_eq!(layers(&s), 0);
        assert!(s.send_again_entries(&[9]).is_empty());
        assert_eq!(layers(&s), 1, "lost");
        // nowhere to go, until the table has room
        let slotless = Entry {
            slot: NO_SLOT,
            ..entry(None, 1024.0)
        };
        let mut s = waits(slotless, 0);
        assert_eq!(layers(&s), 0);
        (s.slotless, s.slotless_ids) = (1, vec![id(1)]);
        let mut table = Slots {
            left: vec![30],
            ..Default::default()
        };
        let now = s.last_reslot + RESLOT_EVERY;
        s.give_slots(&mut table, now);
        assert_eq!(layers(&s), 1, "given a slot");
    }

    #[test]
    fn retired_uploads_leave_their_pixels_to_the_trash() {
        let mut trash = Trash::default();
        let mut u = pending(1, 0);
        u.mips = vec![(2, 2, vec![0; 16]), (1, 1, vec![0; 4]), (1, 1, Vec::new())];
        u.retire(&mut trash);
        // (a level taken for the UI copy left an empty one behind)
        assert_eq!(trash.len(), 2);
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn eviction_takes_the_oldest_unused_textures_first() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut unused: VecDeque<(Instant, Uuid)> = (0..5).map(|i| (t0 + s(i), id(i as u128))).collect();
        // at 47.5 s with 45 s of grace: released at 0, 1 and 2 s
        let evict = eviction_round(&mut unused, t0 + Duration::from_millis(47_500), s(45), |_, _| Evictable::Yes);
        assert_eq!(evict, [id(0), id(1), id(2)]);
        assert_eq!(unused.len(), 2);
        // nothing is due before its time
        assert!(eviction_round(&mut unused, t0 + s(48), s(45), |_, _| Evictable::Yes).is_empty());
        assert_eq!(unused.front().map(|u| u.1), Some(id(3)));
    }

    #[test]
    fn eviction_skips_textures_used_again_and_retries_busy_ones() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut unused: VecDeque<(Instant, Uuid)> = (0..6).map(|i| (t0 + s(i), id(i as u128))).collect();
        let mut asked = Vec::new();
        let evict = eviction_round(&mut unused, t0 + s(100), s(45), |id, since| {
            asked.push((*id, since));
            match id.as_u128() {
                // acquired again since, or already gone
                1 | 4 => Evictable::No,
                // a fetch still in flight
                2 => Evictable::Busy,
                _ => Evictable::Yes,
            }
        });
        assert_eq!(evict, [id(0), id(3), id(5)]);
        // each entry was asked once, with the time it was released
        assert_eq!(asked.len(), 6);
        assert_eq!(asked[3], (id(3), t0 + s(3)));
        // the busy one waits at the end with its release time
        assert_eq!(unused, [(t0 + s(2), id(2))]);
        let evict = eviction_round(&mut unused, t0 + s(101), s(45), |_, _| Evictable::Yes);
        assert_eq!(evict, [id(2)]);
        assert!(unused.is_empty());
    }

    #[test]
    fn eviction_is_spread_over_frames() {
        let t0 = Instant::now();
        let n = 5 * EVICT_PER_FRAME + 7;
        let mut unused: VecDeque<(Instant, Uuid)> = (0..n).map(|i| (t0, id(i as u128))).collect();
        let now = t0 + Duration::from_secs(60);
        let mut frames = 0;
        let mut total = 0;
        while !unused.is_empty() {
            let evict = eviction_round(&mut unused, now, UNUSED_EVICT, |_, _| Evictable::Yes);
            assert!(!evict.is_empty() && evict.len() <= EVICT_PER_FRAME);
            total += evict.len();
            frames += 1;
        }
        assert_eq!((total, frames), (n, 6));
        // entries used again since are only looked at, a bounded number a frame
        let mut unused: VecDeque<(Instant, Uuid)> = (0..3 * EVICT_LOOKS_PER_FRAME).map(|i| (t0, id(i as u128))).collect();
        assert!(eviction_round(&mut unused, now, UNUSED_EVICT, |_, _| Evictable::No).is_empty());
        assert_eq!(unused.len(), 2 * EVICT_LOOKS_PER_FRAME);
        // all busy: they are not asked twice in the same frame
        let mut unused: VecDeque<(Instant, Uuid)> = (0..10).map(|i| (t0, id(i as u128))).collect();
        let mut asked = 0;
        let evict = eviction_round(&mut unused, now, UNUSED_EVICT, |_, _| {
            asked += 1;
            Evictable::Busy
        });
        assert!(evict.is_empty());
        assert_eq!((asked, unused.len()), (10, 10));
    }

    /// A gobo of the photo mode's spots is made here, with the smaller sizes
    /// that a spot's blur reads: the grid is never asked for it.
    #[test]
    fn a_gobo_is_made_here_and_never_fetched() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![30],
            create_takes: true,
            ..Default::default()
        };
        let id = gobos::Gobo::Window.asset();
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
        assert!(!s.entries.contains_key(&id), "not a texture of the grid");
        assert!(s.is_local(&id) && s.is_settled(&id) && !s.is_wanted(&id));
        let made = LocalMade::make(&id).expect("made here");
        let sizes: Vec<u32> = made.levels.iter().map(|(w, ..)| *w).collect();
        assert_eq!(sizes, [1024, 512, 256, 128, 64, 32, 16, 8, 4, 2, 1]);
        // its picture in the picker, with no texture of its own
        let other = gobos::Gobo::SoftCircle.asset();
        let shown = s.preview_source(&other).image_at_size(other, 256).expect("shown");
        assert_eq!(shown.size, [512, 512]);
        assert!(!s.is_local(&other));
    }

    /// With no slot left at all, a gobo waits for one: as a texture of the
    /// grid, it would be asked of the server, which does not have it.
    #[test]
    fn a_gobo_met_with_the_table_full_is_not_asked_of_the_grid() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            create_takes: true,
            ..Default::default()
        };
        let id = gobos::Gobo::Window.asset();
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), NO_SLOT);
        assert!(!s.entries.contains_key(&id) && !s.is_settled(&id), "no texture of the grid");
        // asked again each frame by its light: there once a slot is free
        table.left.push(30);
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
        assert!(s.is_local(&id) && s.is_settled(&id));
    }

    /// Nothing of a gobo is read in a frame: a worker makes it, then its
    /// light takes it. One whose light has left meanwhile is dropped.
    #[test]
    fn a_worker_makes_a_gobo_before_its_light_takes_it() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![30],
            create_takes: true,
            ..Default::default()
        };
        let [id, left] = [gobos::Gobo::Window, gobos::Gobo::SharpCircle].map(gobos::Gobo::asset);
        assert!(s.gobo_ready(&crate::demo::TEX_BUMPS, false), "only a gobo is waited for");
        let start = Instant::now();
        while !s.gobo_ready(&id, false) {
            assert!(start.elapsed() < Duration::from_secs(60), "made");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!s.is_local(&id) && s.gobos_made[&id].get().is_some());
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
        assert!(s.gobos_made.is_empty() && s.is_local(&id) && s.gobo_ready(&id, false));
        s.gobo_ready(&left, false);
        assert!(s.gobos_made.contains_key(&left));
        s.free_idle_gobos_in(&mut table, |used| *used == id);
        assert!(s.gobos_made.is_empty() && s.is_local(&id) && table.freed.is_empty());
    }

    /// A photo is drawn over several frames: a gobo that came between two of
    /// them would light only some of its parts. Its frame makes the gobo
    /// itself, whether a worker was asked or not.
    #[test]
    fn a_photo_does_not_leave_a_gobo_to_the_worker() {
        for asked in [false, true] {
            let mut s = TextureStreamer::new(PathBuf::new());
            let mut table = Slots {
                left: vec![30],
                create_takes: true,
                ..Default::default()
            };
            let id = gobos::Gobo::Window.asset();
            if asked {
                s.gobo_ready(&id, false);
            }
            assert!(s.gobo_ready(&id, true), "taken in this frame");
            assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
            assert!(s.is_local(&id) && s.is_settled(&id) && s.gobos_made.is_empty());
        }
    }

    /// With the table full, a spot's next gobo gets the place of its last
    /// one, which must have left first.
    #[test]
    fn the_next_gobo_takes_the_place_of_the_last() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![30],
            create_takes: true,
            ..Default::default()
        };
        let [last, next] = [gobos::Gobo::Window, gobos::Gobo::SharpCircle].map(gobos::Gobo::asset);
        assert_eq!(s.acquire_in(&mut table, last, TexSource::Asset), 30);
        // kept while the next one waits, it leaves it nowhere to go
        for _ in 0..3 {
            assert_eq!(s.acquire_in(&mut table, next, TexSource::Asset), NO_SLOT);
            s.free_idle_gobos_in(&mut table, |id| [last, next].contains(id));
        }
        assert!(!s.is_local(&next));
        s.free_idle_gobos_in(&mut table, |id| *id == next);
        assert_eq!(s.acquire_in(&mut table, next, TexSource::Asset), 30);
        assert!(s.is_local(&next) && !s.is_local(&last));
    }

    #[test]
    fn a_gobo_that_no_light_uses_gives_its_slot_back() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![32, 31, 30],
            create_takes: true,
            ..Default::default()
        };
        let [kept, idle] = [gobos::Gobo::Window, gobos::Gobo::SharpCircle].map(gobos::Gobo::asset);
        assert_eq!(s.acquire_in(&mut table, kept, TexSource::Asset), 30);
        assert_eq!(s.acquire_in(&mut table, idle, TexSource::Asset), 31);
        // (what the demo makes is not a light's to give back)
        assert_eq!(s.acquire_in(&mut table, crate::demo::TEX_BUMPS, TexSource::Asset), 32);
        s.free_idle_gobos_in(&mut table, |id| *id == kept);
        assert_eq!(table.freed, [31]);
        assert!(s.is_local(&kept) && !s.is_local(&idle) && s.is_local(&crate::demo::TEX_BUMPS));
        assert!(s.local_procedural.contains(&30) && !s.local_procedural.contains(&31));
        // chosen again: made again
        assert_eq!(s.acquire_in(&mut table, idle, TexSource::Asset), 31);
        assert!(s.is_local(&idle));
    }

    /// A texture table with these slots left, which notes those given back.
    #[derive(Default)]
    pub(super) struct Slots {
        pub(super) left: Vec<u32>,
        freed: Vec<u32>,
        missing: Vec<u32>,
        loading: Vec<u32>,
        /// `create` refuses every texture; this says whether video memory
        /// was short (else refused for good: size, table full).
        memory_short: bool,
        /// `replace` takes the texels (else refused, as `create`).
        replace_takes: bool,
        replaced: Vec<u32>,
        /// Slots holding texels of their own: `show_missing` refuses them.
        own_texels: Vec<u32>,
        /// What stands in for the texture of each slot.
        stands: HashMap<u32, ReadAs>,
        /// `create` takes the texels, into a slot of `left`.
        create_takes: bool,
        /// The widths of the top level `replace` was given, by slot.
        sent_widths: Vec<(u32, u32)>,
    }

    impl SlotTable for Slots {
        fn stand_in(&mut self, read_as: ReadAs) -> Option<u32> {
            let slot = self.left.pop()?;
            self.stands.insert(slot, read_as);
            Some(slot)
        }

        fn show_stand_in(&mut self, slot: u32, read_as: ReadAs) {
            self.stands.insert(slot, read_as);
        }

        fn free(&mut self, slot: u32) {
            self.freed.push(slot);
            self.left.push(slot);
        }

        fn show_loading(&mut self, slot: u32) -> bool {
            self.own_texels.retain(|s| *s != slot);
            self.loading.push(slot);
            true
        }

        fn show_missing(&mut self, slot: u32) -> bool {
            if self.own_texels.contains(&slot) {
                return false;
            }
            self.missing.push(slot);
            true
        }

        fn create(&mut self, _mips: &[MipLevel]) -> Option<u32> {
            if self.create_takes { self.left.pop() } else { None }
        }

        fn replace(&mut self, slot: u32, mips: &[MipLevel]) -> bool {
            if let Some(top) = mips.first() {
                self.sent_widths.push((slot, top.width));
            }
            if self.replace_takes {
                self.replaced.push(slot);
            }
            self.replace_takes
        }

        fn refused_for_memory(&self) -> bool {
            self.memory_short
        }
    }

    #[test]
    fn a_demo_texture_video_memory_refused_is_made_again_not_waited_for() {
        // the demo panels' gradient (see-through along x), 64×64: its page
        // refused while AURORA_GPU_OOM ran, the panel stayed blank for good
        let id = crate::demo::TEX_GRADIENT;
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![31, 30],
            memory_short: true,
            ..Default::default()
        };
        let slot = s.acquire_in(&mut table, id, TexSource::Asset);
        assert_eq!(slot, 30);
        // still the demo's texture, never an entry waiting for a download
        // the demo does not serve
        assert!(!s.entries.contains_key(&id), "a made texture is not streamed");
        assert_eq!(s.local_slots.get(&id), Some(&30));
        // classed from its pixels already: its faces are built right
        assert_ne!(s.alpha_by_slot[30], AlphaKind::Opaque);
        // the placeholder is not the texture: not ready to be drawn or
        // counted as loaded (the sky's halo, the loading bar, the rez effect)
        assert!(!s.is_local(&id));
        assert!(!s.is_settled(&id));
        // still to come: an avatar's bake counts as loading (scene/loading.rs)
        assert!(s.is_wanted(&id));
        // listed once, to be made again into its slot (app/lost_textures.rs);
        // its mip chain kept, not made again at every turn
        assert_eq!(s.take_refused_local(), [30]);
        assert!(s.local_pending.contains_key(&30));
        assert!(s.take_refused_local().is_empty());
        // another face asks for it: the same slot, nothing listed again
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
        assert!(s.take_refused_local().is_empty());
        assert!(!s.entries.contains_key(&id));
        // made again while memory is still short: refused again, still
        // waiting
        let mut refused = Vec::new();
        let mut left = vec![30, 99];
        assert_eq!(s.send_again_local(&mut left, &mut table, &mut refused), 0);
        assert_eq!(left, [99], "a slot the demo's textures do not hold is left to others");
        assert_eq!(refused, [30]);
        assert!(!s.is_local(&id));
        // its pick mask still waits with its mips
        assert!(!s.pick_masks.contains_key(&id));
        assert!(s.local_pending.get(&30).is_some_and(|m| m.pick_mask.is_some()));
        assert!(s.local_pending.contains_key(&30));
        // once memory frees: made into its slot, drawn and settled; the mip
        // chain sent is the one kept (made smaller here to tell them apart)
        if let Some(kept) = s.local_pending.get_mut(&30) {
            kept.levels = vec![(1, 1, vec![255; 4])];
        }
        table.replace_takes = true;
        refused.clear();
        assert_eq!(s.send_again_local(&mut vec![30], &mut table, &mut refused), 1);
        assert_eq!(table.sent_widths.last(), Some(&(30, 1)));
        assert!(refused.is_empty());
        assert!(s.local_pending.is_empty());
        assert_eq!(table.replaced, [30]);
        assert!(s.is_local(&id));
        assert!(s.is_settled(&id));
        assert!(!s.is_wanted(&id));
        // the pick mask kept with the mips comes with the picture
        assert!(s.pick_masks.contains_key(&id));
        // its first texels: the rez effect fades its faces in
        let mut first = Vec::new();
        s.take_first_texels(&mut first);
        assert_eq!(first, [30]);
        // its write's staging buffer refused (the renderer's lost writes):
        // the placeholder again, waiting until made again
        s.note_lost_local(&[30, 99]);
        assert!(!s.is_local(&id));
        assert!(s.is_wanted(&id));
        s.send_again_local(&mut vec![30], &mut table, &mut refused);
        assert!(s.is_local(&id));
        first.clear();
        s.take_first_texels(&mut first);
        assert_eq!(first, [30]);
        // a lost write of a texture already made again, not waiting: no
        // second fade
        s.send_again_local(&mut vec![30], &mut table, &mut refused);
        first.clear();
        s.take_first_texels(&mut first);
        assert!(first.is_empty());
        // refused for good when made again (a stale memory flag gave it its
        // slot): it waits no more turns, shows the missing grey and is not
        // coming, so nothing waits for it (an avatar's bake, the rez effect)
        let other = crate::demo::TEX_HOLES;
        assert_eq!(s.acquire_in(&mut table, other, TexSource::Asset), 31);
        assert_eq!(s.take_refused_local(), [31]);
        let mut for_good = Slots::default();
        let see_through = s.alpha_by_slot[31];
        assert_ne!(see_through, AlphaKind::Opaque);
        // waiting, its pick mask waits too: clicks hit the solid placeholder
        assert!(!s.pick_masks.contains_key(&other));
        assert!(s.local_pending.get(&31).is_some_and(|m| m.pick_mask.is_some()));
        // (a mask left in place all the same, as from before a device loss,
        // goes with the missing grey)
        let mut rgba = vec![0; 4 * 4 * 4];
        rgba[3] = 255;
        s.pick_masks.insert(other, PickMask::from_rgba(4, 4, &rgba).expect("a 4×4 mask"));
        assert_eq!(s.send_again_local(&mut vec![31], &mut for_good, &mut refused), 0);
        assert!(refused.is_empty());
        assert_eq!(for_good.missing, [31]);
        assert!(!s.is_local(&other));
        assert!(s.is_unavailable(&other));
        assert!(s.is_settled(&other));
        assert!(!s.is_wanted(&other));
        assert_eq!(s.count_missing_local(&[30, 31]), 1);
        // the grey is opaque and clicks find it all, as a streamed texture's
        assert_eq!(s.alpha_by_slot[31], AlphaKind::Opaque);
        assert!(!s.pick_masks.contains_key(&other));
        // a lost write naming it does not set it waiting again
        s.note_lost_local(&[31]);
        assert!(!s.is_wanted(&other));
        // made after all (sent again for another lost write): drawn, faded
        // in from the grey, see-through again
        first.clear();
        s.take_first_texels(&mut first);
        assert_eq!(s.send_again_local(&mut vec![31], &mut table, &mut refused), 1);
        assert!(s.is_local(&other));
        assert!(!s.is_unavailable(&other));
        s.take_first_texels(&mut first);
        assert_eq!(first, [31]);
        assert_eq!(s.alpha_by_slot[31], see_through);
        assert!(s.pick_masks.contains_key(&other));
        // a lost write: the placeholder again, its pick mask gone until it
        // is made again
        s.note_lost_local(&[31]);
        assert!(!s.pick_masks.contains_key(&other));
        s.send_again_local(&mut vec![31], &mut table, &mut refused);
        assert!(s.pick_masks.contains_key(&other));
        // a lost-write list naming a slot made since sets it waiting; refused
        // for good then, with its texels still there: drawn, not missing,
        // see-through and its pick mask back
        s.note_lost_local(&[31]);
        let mut kept = Slots {
            own_texels: vec![31],
            ..Default::default()
        };
        s.send_again_local(&mut vec![31], &mut kept, &mut refused);
        assert!(kept.missing.is_empty());
        assert!(s.is_local(&other));
        assert!(!s.is_unavailable(&other));
        assert!(!s.is_wanted(&other));
        assert_eq!(s.alpha_by_slot[31], see_through);
        assert!(s.pick_masks.contains_key(&other));
        // a device loss forgets them with the old renderer's slots: one
        // waiting with its mips kept, one missing
        let third = crate::demo::TEX_BUMPS;
        table.left.push(32);
        assert_eq!(s.acquire_in(&mut table, third, TexSource::Asset), 32);
        s.note_lost_local(&[31]);
        s.send_again_local(&mut vec![31], &mut Slots::default(), &mut refused);
        assert!(!s.local_pending.is_empty() && !s.local_missing.is_empty());
        assert!(s.pick_masks.contains_key(&id));
        s.gpu_reset_into(&mut Slots::default());
        assert!(s.take_refused_local().is_empty());
        assert!(s.local_waiting.is_empty());
        assert!(s.local_pending.is_empty());
        assert!(s.local_missing.is_empty());
        assert!(s.local_procedural.is_empty());
        assert!(s.local_slots.is_empty());
        // asked for again on the new renderer, its page refused (memory is
        // often still short after such a loss): the placeholder, and no pick
        // mask left from the old renderer's picture
        let mut after = Slots {
            left: vec![40],
            memory_short: true,
            ..Default::default()
        };
        assert_eq!(s.acquire_in(&mut after, id, TexSource::Asset), 40);
        assert!(!s.is_local(&id));
        assert!(!s.pick_masks.contains_key(&id));
        assert!(s.local_pending.get(&40).is_some_and(|m| m.pick_mask.is_some()));
    }

    #[test]
    fn a_demo_texture_made_at_once_waits_again_after_a_lost_write() {
        // the panel with holes, its page given at once: drawn, settled, its
        // pick mask in place
        let id = crate::demo::TEX_HOLES;
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![30],
            create_takes: true,
            replace_takes: true,
            ..Default::default()
        };
        assert_eq!(s.acquire_in(&mut table, id, TexSource::Asset), 30);
        assert!(s.take_refused_local().is_empty());
        assert!(s.local_pending.is_empty());
        assert!(s.is_local(&id));
        assert!(s.is_settled(&id));
        assert!(s.pick_masks.contains_key(&id));
        // its write's staging buffer refused: the placeholder, waiting and
        // wanted, clicks on it all
        s.note_lost_local(&[30]);
        assert!(!s.is_local(&id));
        assert!(s.is_wanted(&id));
        assert!(!s.pick_masks.contains_key(&id));
        // sent again (app/lost_textures.rs): made again, faded in, its mask back
        let mut refused = Vec::new();
        assert_eq!(s.send_again_local(&mut vec![30], &mut table, &mut refused), 1);
        assert!(s.is_local(&id));
        assert!(s.pick_masks.contains_key(&id));
        let mut first = Vec::new();
        s.take_first_texels(&mut first);
        assert_eq!(first, [30]);
    }

    #[test]
    fn a_demo_texture_refused_for_good_is_streamed_as_before() {
        // refused for its size or a full table, not for memory: no slot of
        // its own, the shared placeholder of a streamed entry as before
        let id = crate::demo::TEX_BUMPS;
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![40],
            ..Default::default()
        };
        let slot = s.acquire_in(&mut table, id, TexSource::Asset);
        assert_eq!(slot, 40);
        assert!(s.entries.contains_key(&id));
        assert!(!s.local_slots.contains_key(&id));
        assert!(s.take_refused_local().is_empty());
    }

    #[test]
    fn a_gpu_recovery_keeps_the_transparent_texture_invisible() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let transparent = aurora_render::textures::TRANSPARENT as usize;
        assert_eq!(s.alpha_by_slot[transparent], AlphaKind::Mask);
        let mut e = entry(None, 100.0);
        e.slot = 20;
        s.entries.insert(id(1), e);
        let mut table = Slots {
            left: vec![30],
            ..Default::default()
        };
        s.gpu_reset_into(&mut table);
        // the textures got slots of the new table, the built-in ones kept
        // their class: the shine layers of mesh heads stay see-through
        assert_eq!(s.entries[&id(1)].slot, 30);
        assert_eq!(s.alpha_by_slot[transparent], AlphaKind::Mask);
        assert_eq!(s.alpha_by_slot[30], AlphaKind::Opaque);
    }

    #[test]
    fn a_texture_the_renderer_could_not_stage_is_loaded_again_in_its_slot() {
        let mut s = TextureStreamer::new(PathBuf::new());
        // one with its file in memory, one shown from its record alone
        let mut e = entry(Some(0), 100.0);
        e.slot = 20;
        e.cache_state = 2;
        e.data = Arc::new(vec![1, 2, 3]);
        s.entries.insert(id(1), e);
        let mut e = entry(Some(0), 100.0);
        e.slot = 21;
        e.cache_state = 3;
        s.entries.insert(id(2), e);
        let mut e = entry(Some(0), 100.0);
        e.slot = 22;
        s.entries.insert(id(3), e);
        let mut e = entry(Some(0), 100.0);
        e.slot = NO_SLOT;
        s.entries.insert(id(4), e);
        let mut left = s.send_again_entries(&[20, 21, 40, aurora_render::writes::NO_SLOT, NO_SLOT]);
        // the slots nobody here holds are left for the other producers: the
        // white one is the renderer's, even with a slotless texture drawing it
        left.sort_unstable();
        assert_eq!(left, [NO_SLOT, 40]);
        assert_eq!(s.entries[&id(4)].decoded, Some(0));
        for (n, slot, cache_state) in [(1, 20, 2), (2, 21, 0)] {
            let e = &s.entries[&id(n)];
            assert_eq!((e.slot, e.decoded, e.cache_state), (slot, None, cache_state));
            assert!(e.queued, "texture {n} has work again");
        }
        assert_eq!(s.entries[&id(3)].decoded, Some(0));
    }

    /// A failed download of texture `n` (in slot `10 + n`, never loaded).
    fn fail(s: &mut TextureStreamer, n: u128, status: u16) {
        let key = 1000 + n as u64;
        let e = s.entries.entry(id(n)).or_insert_with(|| {
            let mut e = entry(None, 100.0);
            e.slot = 10 + n as u32;
            e
        });
        e.fetching = true;
        e.fetch_key = key;
        s.by_fetch_key.insert(key, id(n));
        s.on_fetch(FetchResult {
            key,
            status,
            complete: false,
            total: None,
            offset: 0,
            data: Err(format!("status {status}")),
            cancelled: false,
        });
    }

    #[test]
    fn a_texture_missing_on_the_asset_server_leaves_the_rez_grid() {
        let mut s = pressed(0, Vec::new());
        let mut table = Slots::default();
        // the asset CDN answers 403 for a missing asset, as 404: given up
        // at once, asked again in ten minutes
        fail(&mut s, 1, 403);
        fail(&mut s, 2, 404);
        for n in [1, 2] {
            let e = &s.entries[&id(n)];
            assert!(e.gone && s.is_unavailable(&id(n)));
            assert!(e.retry_at.is_some_and(|t| t > Instant::now() + Duration::from_secs(500)));
        }
        // a server error is retried; only the fourth failure in a row gives up
        for _ in 0..3 {
            fail(&mut s, 3, 503);
        }
        assert!(!s.entries[&id(3)].gone && !s.is_unavailable(&id(3)));
        s.show_unavailable(&mut table);
        assert_eq!(table.missing, [11, 12]);
        fail(&mut s, 3, 503);
        assert!(s.is_unavailable(&id(3)));
        // told once; one that loaded meanwhile keeps its texels
        fail(&mut s, 3, 503);
        fail(&mut s, 4, 404);
        s.entries.get_mut(&id(4)).expect("entry").decoded = Some(2);
        table.missing.clear();
        s.show_unavailable(&mut table);
        assert_eq!(table.missing, [13]);
    }

    /// The streamer with texture `n` in slot `10 + n` for each of `used`
    /// and of `unused`, the latter released in that order a while ago.
    fn full_table(used: &[u128], unused: &[u128]) -> TextureStreamer {
        let held = |n: &u128| {
            let mut e = entry(Some(0), 100.0);
            e.slot = 10 + *n as u32;
            (*n, e)
        };
        let mut s = pressed(0, used.iter().chain(unused).map(held).collect());
        let t0 = Instant::now() - Duration::from_secs(5);
        for (i, n) in unused.iter().enumerate() {
            let since = t0 + Duration::from_millis(i as u64);
            let e = s.entries.get_mut(&id(*n)).expect("entry");
            (e.refs, e.unused_since) = (0, Some(since));
            s.unused.push_back((since, id(*n)));
        }
        s
    }

    #[test]
    fn an_eviction_after_refresh_cannot_reuse_an_old_upload_epoch() {
        let mut s = full_table(&[], &[1]);
        let since = s.unused[0].0;
        let id = id(1);
        let e = s.entries.get_mut(&id).unwrap();
        e.epoch = next_asset_epoch(&mut s.asset_epoch);
        let mut stale = pending(1, 0);
        stale.epoch = e.epoch;
        s.uploads.push(stale, shows(true, 10.0));
        e.refresh = true;
        assert!(matches!(evictable(&s.entries, &id, since), Evictable::Busy));
        let e = s.entries.get_mut(&id).unwrap();
        drop(e.forget(next_asset_epoch(&mut s.asset_epoch)));
        assert!(matches!(evictable(&s.entries, &id, since), Evictable::Yes));
        s.evict(&mut Slots::default(), vec![id]);
        let fresh = next_asset_epoch(&mut s.asset_epoch);
        assert!(!s.uploads.covers(&id, fresh, 0));
        let mut current = pending(1, 3);
        current.epoch = fresh;
        s.uploads.push(current, shows(true, 1.0));
        assert_eq!(s.uploads.pop(&mut s.trash).unwrap().epoch, fresh);
    }

    #[test]
    fn a_recording_begun_right_after_a_stopped_one_counts_its_own_time() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let t0 = Instant::now();
        let reading = |s: &mut TextureStreamer, n: u32| {
            s.film_stops = s.film_short.update(t0 + BUDGET_EVERY * n, Some(true));
            s.film_stops()
        };
        s.set_window_state(false, false, Film::Live);
        let stopped = (0..).find(|&n| reading(&mut s, n)).expect("it stops");
        s.set_window_state(false, false, Film::Live);
        assert!(s.film_stops(), "until the recording has ended");
        // it ends and the next one begins, no reading of the memory between
        s.set_window_state(false, false, Film::None);
        assert!(!s.film_stops());
        s.set_window_state(false, false, Film::Live);
        assert!(!reading(&mut s, stopped + 1));
    }

    #[test]
    fn what_stands_in_for_a_texture_follows_the_map_it_is_read_as() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let mut table = Slots {
            left: vec![32, 31, 30],
            ..Default::default()
        };
        let asks = |s: &mut TextureStreamer, table: &mut Slots, n: u128, read_as: ReadAs| {
            let slot = s.acquire_as(table, id(n), TexSource::Asset, read_as);
            (slot, table.stands.get(&slot).copied())
        };
        // flat for all those that read it as a normal map, grey as soon as a face
        // reads it as its color too, and until nobody shows it any more
        for (read_as, stands) in [
            (ReadAs::Relief, ReadAs::Relief),
            (ReadAs::Relief, ReadAs::Relief),
            (ReadAs::Color, ReadAs::Color),
            (ReadAs::Relief, ReadAs::Color),
        ] {
            assert_eq!(asks(&mut s, &mut table, 1, read_as), (30, Some(stands)));
        }
        for _ in 0..4 {
            s.release(&id(1));
        }
        assert_eq!(asks(&mut s, &mut table, 1, ReadAs::Glow), (30, Some(ReadAs::Glow)));
        // held for a teleport, it is a color; the first face that shows it tells
        assert_eq!(s.add(&mut table, id(2), TexSource::Asset, None), 31);
        assert_eq!(table.stands[&31], ReadAs::Color);
        s.entries.get_mut(&id(2)).unwrap().hold = Some(travel::Hold::default());
        assert_eq!(asks(&mut s, &mut table, 2, ReadAs::Shine), (31, Some(ReadAs::Shine)));
        // on another card, what they were
        let mut after = Slots {
            left: vec![41, 40],
            ..Default::default()
        };
        s.gpu_reset_into(&mut after);
        for (n, read_as) in [(1, ReadAs::Glow), (2, ReadAs::Shine)] {
            assert_eq!(after.stands[&s.entries[&id(n)].slot], read_as);
        }
        // no slot left: white would be a slope, a mirror or a lamp
        assert_eq!(asks(&mut s, &mut after, 3, ReadAs::Relief).0, aurora_render::textures::FLAT_NORMAL);
        assert_eq!(asks(&mut s, &mut after, 3, ReadAs::Relief).0, aurora_render::textures::FLAT_NORMAL);
        assert_eq!(asks(&mut s, &mut after, 4, ReadAs::Color).0, NO_SLOT);
        // then one comes back, for the relief
        after.left.push(50);
        s.last_reslot = Instant::now().checked_sub(RESLOT_EVERY).unwrap();
        s.give_slots(&mut after, Instant::now());
        assert_eq!(after.stands[&50], ReadAs::Relief);
        // those that will not come show the missing grey, and a relief stays flat
        for n in 1..=3 {
            s.entries.get_mut(&id(n)).unwrap().gone = true;
            s.unavailable.push(id(n));
        }
        s.show_unavailable(&mut after);
        after.missing.sort_unstable();
        assert_eq!(after.missing, [40, 41]);
        // unless a face reads it as its color
        assert_eq!(asks(&mut s, &mut after, 3, ReadAs::Color), (50, Some(ReadAs::Color)));
        s.show_unavailable(&mut after);
        assert_eq!(after.missing, [40, 41, 50]);
    }

    #[test]
    fn a_full_table_gives_the_slots_of_unused_textures_to_new_ones() {
        // the region just left (2, 3 and 4, released 5 s ago: 40 s before
        // their eviction) holds every slot the textures in use (1, 5) do not
        let mut s = full_table(&[1, 5], &[2, 3, 4]);
        let mut table = Slots::default();
        // 3 is in use again; 2 is still being decoded, it cannot go yet
        s.entries.get_mut(&id(3)).expect("entry").refs = 1;
        s.entries.get_mut(&id(3)).expect("entry").unused_since = None;
        s.entries.get_mut(&id(2)).expect("entry").decoding = true;
        // a new texture takes the slot of the oldest one that can go
        assert_eq!(s.new_slot(&mut table, ReadAs::Color), 14);
        assert_eq!(table.freed, [14]);
        assert!(!s.entries.contains_key(&id(4)));
        assert_eq!((s.slotless, s.evicted.len()), (0, 1));
        // those in use and the one being decoded were left alone
        for n in [1, 2, 3, 5] {
            assert_eq!(s.entries[&id(n)].slot, 10 + n as u32);
        }
        assert_eq!(s.unused.iter().map(|u| u.1).collect::<Vec<_>>(), [id(2)]);
        // a table with room evicts nothing before its time
        let mut s = full_table(&[1], &[2, 3]);
        let mut table = Slots {
            left: vec![40],
            ..Default::default()
        };
        assert_eq!(s.new_slot(&mut table, ReadAs::Color), 40);
        assert!(table.freed.is_empty());
        assert_eq!((s.entries.len(), s.unused.len()), (3, 2));
    }

    /// A full table evicts unused textures while the others are given their
    /// slots of the new card: those that they have themselves are of the old one,
    /// and may be another texture's by now.
    #[test]
    fn a_new_card_with_a_full_table_gives_no_slot_twice() {
        for slots in [60_u32, 30] {
            let (used, unused): (Vec<u128>, Vec<u128>) = ((60..120).collect(), (0..60).collect());
            let mut s = full_table(&used, &unused);
            let mut table = Slots {
                left: (10..10 + slots).collect(),
                ..Default::default()
            };
            s.gpu_reset_into(&mut table);
            // each slot is a texture's or nobody's, once
            let given = s.entries.values().map(|e| e.slot).filter(|slot| *slot != NO_SLOT);
            let mut all: Vec<u32> = given.chain(table.left).collect();
            all.sort_unstable();
            assert_eq!(all, (10..10 + slots).collect::<Vec<_>>());
            // and those in use have them all: what goes without is counted
            let without = s.entries.values().filter(|e| e.slot == NO_SLOT).count();
            assert_eq!(without, 60 - slots as usize);
            assert_eq!([s.slotless, s.slotless_unreported, s.slotless_ids.len()], [without; 3]);
        }
    }

    #[test]
    fn textures_without_a_slot_are_counted_and_reported_together() {
        // every slot holds a texture in use
        let mut s = full_table(&[1, 2], &[]);
        let mut table = Slots::default();
        assert_eq!(s.new_slot(&mut table, ReadAs::Color), NO_SLOT);
        assert_eq!(s.new_slot(&mut table, ReadAs::Relief), NO_SLOT);
        assert_eq!((s.slotless, s.slotless_unreported), (2, 2));
        assert!(table.freed.is_empty());
        assert_eq!(s.entries.len(), 2);
        // one line of the log for both, then nothing until there are more
        s.report_slotless(16384);
        assert_eq!((s.slotless, s.slotless_unreported), (2, 0));
        // evicted once nothing uses it: it had no slot to give back, and
        // the white texture its faces drew is not freed
        let since = Instant::now() - Duration::from_secs(60);
        s.entries.insert(
            id(9),
            Entry {
                slot: NO_SLOT,
                refs: 0,
                unused_since: Some(since),
                ..entry(None, 0.0)
            },
        );
        s.unused.push_back((since, id(9)));
        let (entries, now) = (&s.entries, Instant::now());
        let due = eviction_round(&mut s.unused, now, UNUSED_EVICT, |id, since| evictable(entries, id, since));
        assert_eq!(due, [id(9)]);
        s.evict(&mut table, due);
        assert_eq!(s.slotless, 1);
        assert!(table.freed.is_empty());
    }

    #[test]
    fn an_evicted_texture_keeps_its_known_size() {
        // #3381: the complexity counts it the same once it is gone
        let mut s = full_table(&[], &[]);
        let mut table = Slots::default();
        s.entries.insert(id(5), entry(Some(2), 0.0));
        s.entries.insert(id(6), entry(None, 0.0));
        assert_eq!(s.known_size(&id(5)), Some((1024, 1024)));
        s.evict(&mut table, vec![id(5), id(6)]);
        assert_eq!(s.full_size(&id(5)), None);
        assert_eq!(s.known_size(&id(5)), Some((1024, 1024)));
        // a size never known stays unknown
        assert_eq!(s.known_size(&id(6)), None);
    }

    #[test]
    fn a_missing_texture_evicted_is_not_asked_again_before_its_wait() {
        // #1859: a 404 waits ten minutes; leaving the view (eviction) and
        // coming back made a fresh entry that fetched it at once
        let mut s = pressed(0, Vec::new());
        let mut table = Slots::default();
        fail(&mut s, 1, 404);
        let at = s.entries[&id(1)].retry_at.expect("waits");
        s.evict(&mut table, vec![id(1)]);
        assert!(!s.entries.contains_key(&id(1)));
        assert_eq!(s.evicted_gone.get(&id(1)), Some(&at));
        // used again: the entry acquire makes comes back missing, its wait kept
        let mut e = entry(None, 100.0);
        let now = Instant::now();
        let gone_until = s.evicted_gone.remove(&id(1)).expect("remembered");
        s.unavailable.clear();
        restore_gone(&mut s.unavailable, id(1), &mut e, gone_until, now);
        assert!(e.gone && e.retry_at == Some(at) && e.unavailable());
        assert_eq!(s.unavailable, [id(1)]);
        // once the wait is over, a fresh entry is asked for as usual
        let mut later = entry(None, 100.0);
        restore_gone(&mut s.unavailable, id(1), &mut later, at, at + Duration::from_secs(1));
        assert!(!later.gone && later.retry_at.is_none());
        // a server error (not missing) is not remembered
        fail(&mut s, 2, 503);
        s.evict(&mut table, vec![id(2)]);
        assert!(!s.evicted_gone.contains_key(&id(2)));
    }

    #[test]
    fn remembered_missing_textures_stay_bounded() {
        let now = Instant::now();
        let mut kept = HashMap::new();
        for n in 0..EVICTED_GONE_MAX as u128 {
            // half of them already past their wait when the map is full
            let at = if n % 2 == 0 {
                now + Duration::from_secs(600)
            } else {
                now + Duration::from_millis(1)
            };
            kept.insert(id(n), at);
        }
        let later = now + Duration::from_secs(1);
        remember_gone(&mut kept, id(99_999), later + Duration::from_secs(600), later);
        assert!(kept.contains_key(&id(99_999)));
        assert!(kept.len() <= EVICTED_GONE_MAX);
        // one already due is not kept at all
        remember_gone(&mut kept, id(100_000), now, later);
        assert!(!kept.contains_key(&id(100_000)));
    }

    #[test]
    fn textures_left_without_a_slot_get_one_once_the_table_has_room() {
        // every slot holds a texture in use (1) or one of the region just
        // left (2): a worn texture (7) and one nothing uses now (8) went
        // without, drawn white, "loaded" as far as the streamer goes
        let mut s = full_table(&[1], &[]);
        let mut table = Slots::default();
        for (n, refs) in [(7, 1), (8, 0)] {
            let mut e = entry(Some(0), 100.0);
            (e.slot, e.refs, e.data) = (NO_SLOT, refs, Arc::new(vec![0; 64]));
            s.entries.insert(id(n), e);
            s.slotless_ids.push(id(n));
        }
        s.slotless = 2;
        let later = |s: &TextureStreamer| s.last_reslot + RESLOT_EVERY;
        // the table still full of textures in use: nothing changes
        let now = later(&s);
        s.give_slots(&mut table, now);
        assert_eq!(s.entries[&id(7)].slot, NO_SLOT);
        assert_eq!((s.slotless_ids.len(), s.slotless), (2, 2));
        // a slot frees up: not before the next round
        table.left.push(30);
        s.give_slots(&mut table, now);
        assert_eq!(s.entries[&id(7)].slot, NO_SLOT);
        // the texture in use takes it, loads again from its data, and the
        // scene hears of it to build its faces again
        let now = later(&s);
        s.give_slots(&mut table, now);
        let e = &s.entries[&id(7)];
        assert_eq!((e.slot, e.decoded, e.cache_state, e.queued), (30, None, 2, true));
        let mut out = Vec::new();
        s.take_reslotted(&mut out);
        assert_eq!(out, [id(7)]);
        s.take_reslotted(&mut out);
        assert_eq!(out.len(), 1);
        // the unused one waits, and still counts
        assert_eq!((s.slotless_ids.as_slice(), s.slotless), ([id(8)].as_slice(), 1));
        assert_eq!(s.entries[&id(8)].slot, NO_SLOT);
        // used again while the table is full: an unused texture (2) gives
        // its slot back at once, as to a texture met for the first time
        let t0 = Instant::now() - Duration::from_secs(5);
        let mut e = entry(Some(0), 100.0);
        (e.slot, e.refs, e.unused_since) = (12, 0, Some(t0));
        s.entries.insert(id(2), e);
        s.unused.push_back((t0, id(2)));
        s.entries.get_mut(&id(8)).expect("entry").refs = 1;
        let now = later(&s);
        s.give_slots(&mut table, now);
        assert_eq!(table.freed, [12]);
        assert!(!s.entries.contains_key(&id(2)));
        assert_eq!(s.entries[&id(8)].slot, 12);
        assert!(s.slotless_ids.is_empty());
        assert_eq!(s.slotless, 0);
        // one evicted meanwhile simply leaves the list
        s.slotless_ids.push(id(99));
        let now = later(&s);
        s.give_slots(&mut table, now);
        assert!(s.slotless_ids.is_empty());
    }

    #[test]
    fn placeholders_then_largest_on_screen_then_oldest() {
        let mut q = PendingUploads::default();
        q.push(pending(1, 0), shows(false, 900.0)); // upgrade, large
        q.push(pending(2, 2), shows(true, 10.0)); // first texels, small
        q.push(pending(3, 2), shows(true, 400.0)); // first texels, large
        q.push(pending(4, 0), shows(false, 50.0)); // upgrade, small
        q.push(pending(5, 2), shows(true, 400.0)); // same as 3, queued later
        assert_eq!(q.len(), 5);
        let mut trash = Trash::default();
        let order: Vec<u128> = std::iter::from_fn(|| q.pop(&mut trash)).map(|u| u.id.as_u128()).collect();
        assert_eq!(order, [3, 5, 2, 1, 4]);
    }

    #[test]
    fn coarser_level_is_dropped_when_a_finer_one_waits() {
        let mut q = PendingUploads::default();
        q.push(pending(1, 2), shows(true, 100.0));
        q.push(pending(2, 2), shows(true, 50.0));
        // the full resolution of texture 1 arrives before its level 2 went
        q.push(pending(1, 0), shows(true, 100.0));
        let mut trash = Trash::default();
        let got: Vec<(u128, u8)> = std::iter::from_fn(|| q.pop(&mut trash))
            .map(|u| (u.id.as_u128(), u.discard))
            .collect();
        assert_eq!(got, [(1, 0), (2, 2)]);
        assert!(q.finest.is_empty());
        // the pixels of the level dropped on the way are left to the trash
        assert_eq!(trash.len(), 1);
        // a coarser level queued after a finer one comes after it (the
        // caller drops it: the texture is finer by then)
        q.push(pending(3, 0), shows(true, 1.0));
        q.push(pending(3, 2), shows(true, 1.0));
        assert_eq!(q.pop(&mut trash).map(|u| u.discard), Some(0));
        assert_eq!(q.pop(&mut trash).map(|u| u.discard), Some(2));
        assert!(q.pop(&mut trash).is_none() && q.finest.is_empty());
    }

    #[test]
    fn waiting_upload_covers_its_level_and_the_coarser_ones() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        assert!(!q.covers(&id(1), 0, 5));
        q.push(pending(1, 2), shows(true, 100.0));
        // no decode again at 2 or coarser while it waits; a finer one may go
        assert!(q.covers(&id(1), 0, 2) && q.covers(&id(1), 0, 5));
        assert!(!q.covers(&id(1), 0, 1) && !q.covers(&id(2), 0, 5));
        // once it left for the GPU, the texture's `decoded` level takes over
        assert!(q.pop(&mut trash).is_some());
        assert!(!q.covers(&id(1), 0, 5));
    }

    #[test]
    fn a_waiting_upload_made_from_more_bytes_takes_the_place_of_the_others_of_its_level() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        let made_from = |discard, from| {
            let mut u = pending(1, discard);
            u.from = from;
            u
        };
        q.push(made_from(1, 8_000), shows(true, 100.0));
        // no decode again from those bytes or fewer; more of them, or its
        // last picture, are worth one
        assert!(q.covers_picture(&id(1), 0, Picture { level: 1, from: 8_000 }));
        assert!(!q.covers_picture(&id(1), 0, Picture { level: 1, from: 20_000 }));
        assert!(!q.covers(&id(1), 0, 1) && q.covers(&id(1), 0, 2));
        q.push(made_from(1, FINISHED), shows(true, 100.0));
        q.push(made_from(1, 20_000), shows(true, 100.0));
        assert!(q.covers(&id(1), 0, 1) && !q.covers(&id(1), 0, 0));
        // the one that came first is retired on the way to the best; the
        // last one meets a texture that is better by then (`upload`)
        let left: Vec<usize> = std::iter::from_fn(|| q.pop(&mut trash)).map(|u| u.from).collect();
        assert_eq!(left, [FINISHED, 20_000]);
        assert!(q.finest.is_empty());
    }

    #[test]
    fn a_texture_shown_from_part_of_its_bytes_has_work_until_its_last_picture() {
        let pixels: Vec<u8> = (0..256 * 256 * 3)
            .map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let whole = aurora_assets::j2k::encode_texture_j2k(256, 256, 3, &pixels, false).unwrap();
        let mut e = entry(Some(1), 128.0);
        e.info = aurora_assets::j2k_info(&whole);
        e.want = 1;
        assert!(!e.provisional(1) && !e.needs_decode(1), "its last picture");
        e.data = Arc::new(whole[..whole.len() / 8].to_vec());
        e.made_from = e.data.len();
        assert!(e.provisional(1) && e.needs_decode(1) && e.has_work());
        // the camera went away: these bytes are more than the size needs
        let small = e.info.unwrap().levels;
        assert!(!e.provisional(small) && !e.needs_decode(small));
        // the whole file came, and the decode that it gives
        e.data = Arc::new(whole);
        e.complete = true;
        assert!(e.has_work());
        e.made_from = FINISHED;
        assert!(!e.has_work());
    }

    #[test]
    fn a_picture_from_part_of_the_bytes_is_never_written_to_the_disk_cache() {
        let pixels: Vec<u8> = (0..128 * 128u32).flat_map(|i| [(i % 128) as u8, (i / 128) as u8, 90]).collect();
        let data = aurora_assets::j2k::encode_texture_j2k(128, 128, 3, &pixels, false).unwrap();
        let info = aurora_assets::j2k_info(&data).unwrap();
        let cache = texture_pack::Bench::new();
        let written = [data.len() * 3 / 4, FINISHED].map(|from| {
            let id = Uuid::from_u128(from as u128);
            let job = DecodeJob {
                id,
                discard: 0,
                from,
                keep_pixels: false,
                bc7: true,
                harmed: false,
                nonblocking_rgba: false,
                cache: Some((info, cache.textures())),
            };
            let made = decoded(job, &data[..from.min(data.len())], None, &DecodeMeter::default());
            assert!(matches!(made, JobResult::Texture { from: made, .. } if made == from));
            cache.kept(id).is_some()
        });
        assert_eq!(written, [false, true]);
    }

    /// What was asked of the workshop decides. That whoever ends the texture has
    /// staging memory or not, as here, says nothing.
    #[test]
    fn a_record_says_that_blocks_harm_a_texture_only_if_they_were_tried() {
        use sha2::{Digest, Sha256};
        let noise = |i: u32| {
            let digest: [u8; 32] = Sha256::digest(i.to_le_bytes()).into();
            [digest[0], digest[1], digest[2]]
        };
        let noise: Vec<u8> = (0..128 * 128).flat_map(noise).collect();
        let smooth: Vec<u8> = (0..128 * 128u32).flat_map(|i| [(i % 128) as u8, (i / 128) as u8, 90]).collect();
        let cache = texture_pack::Bench::new();
        let harmed = [(&noise, true), (&noise, false), (&smooth, true)].map(|(pixels, is_tried)| {
            let data = Arc::new(aurora_assets::j2k::encode_texture_j2k(128, 128, 3, pixels, true).unwrap());
            let id = Uuid::new_v4();
            let mut job = DecodeJob {
                id,
                discard: 0,
                from: FINISHED,
                keep_pixels: false,
                bc7: true,
                harmed: false,
                nonblocking_rgba: false,
                cache: Some((aurora_assets::j2k_info(&data).unwrap(), cache.textures())),
            };
            let order = workshop::Order {
                want: want_of(&mut job, is_tried),
                ..workshop::Order::new(data.clone(), 0)
            };
            let mut made = workshop::Workshop::new().one(order, &workshop::Nobody).expect("a picture");
            let source = DecodeSource::File(data);
            let meter = DecodeMeter::default();
            handed(job, &source, Ok(&mut made), None, &meter, Began::now(), &mut |_| {});
            cache.kept(id).expect("its record").head.harmed
        });
        assert_eq!(harmed, [true, false, false]);
    }

    #[test]
    fn who_reads_a_file_is_given_a_level_that_its_bytes_finish() {
        // 512 pixels shown at full size from the first 20,000 bytes
        let mut s = pressed(0, vec![(1, entry(Some(0), 700.0))]);
        let whole = textured(512);
        let info = aurora_assets::j2k_info(&whole).unwrap();
        let set = |s: &mut TextureStreamer, change: &dyn Fn(&mut Entry)| change(s.entries.get_mut(&id(1)).unwrap());
        let level = |s: &TextureStreamer| s.preview_source_unnamed(&id(1)).decoded;
        set(&mut s, &|e| (e.info, e.made_from) = (Some(info), 20_000));
        assert!(s.is_loaded(&id(1)) && !s.is_sharp(&id(1)));
        // they are still with the network: nothing to read
        assert_eq!((level(&s), s.readable_epoch(&id(1))), (None, None));
        assert!(!s.preview_source_unnamed(&id(1)).bake_ready(id(1)));
        // (the pack may have what was shown before)
        set(&mut s, &|e| e.kept = Some(4));
        assert_eq!(level(&s), Some(4));
        // the reply is there: the level that it finishes, or that of the record
        // when it is a finer one
        set(&mut s, &|e| e.data = Arc::new(whole[..20_000].to_vec()));
        let held = level_held(&info, 20_000, 0);
        assert!((1..4).contains(&held) && aurora_assets::bytes_for_discard(&info, held) <= 20_000);
        for (kept, given) in [(Some(held - 1), held - 1), (None, held), (Some(4), held)] {
            set(&mut s, &|e| e.kept = kept);
            assert_eq!(level(&s), Some(given), "{kept:?} in the pack");
        }
        let revision = s.preview_source_unnamed(&id(1)).bake_revision();
        set(&mut s, &|e| e.made_from = 40_000);
        assert_eq!(
            s.preview_source_unnamed(&id(1)).bake_revision(),
            revision,
            "the same pixels for who reads"
        );
        // the whole file: all of it, before the picture that it gives is shown
        set(&mut s, &|e| e.complete = true);
        assert_eq!(level(&s), Some(0));
        assert!(!s.is_sharp(&id(1)));
        set(&mut s, &|e| (e.made_from, e.complete) = (FINISHED, false));
        assert_eq!(level(&s), Some(0));
        assert!(s.is_sharp(&id(1)));
    }

    /// A bake that is uploaded is made once: not of a small picture, nor of a
    /// blurred one, while a better one comes.
    #[test]
    fn what_is_made_only_once_waits_for_the_finest_picture() {
        let mut s = pressed(0, vec![(1, entry(Some(2), 128.0)), (2, entry(None, 128.0))]);
        let told = |s: &TextureStreamer, n| {
            let source = s.bake_source(&id(n));
            (source.bake_ready(id(n)), source.bake_final(id(n)))
        };
        assert_eq!([told(&s, 1), told(&s, 2)], [(true, true), (false, false)]);
        // as many pixels as it has are wanted now
        s.note_usage(&id(1), f32::MAX);
        assert_eq!(told(&s, 1), (true, false));
        let set = |s: &mut TextureStreamer, change: &dyn Fn(&mut Entry)| change(s.entries.get_mut(&id(1)).unwrap());
        for (gone, failures) in [(true, 0), (false, 4)] {
            set(&mut s, &|e| (e.gone, e.failures) = (gone, failures));
            assert_eq!(told(&s, 1), (true, true), "the rest does not come");
        }
        set(&mut s, &|e| (e.gone, e.failures, e.decoded) = (false, 0, Some(0)));
        assert_eq!(told(&s, 1), (true, true));
        // full size, from the first bytes of a download
        set(&mut s, &|e| (e.info, e.made_from, e.kept) = (Some(file(512)), 20_000, Some(3)));
        assert_eq!(told(&s, 1), (true, false));
        // (one of the user's own files is there whole)
        let image = aurora_render::preview::Image {
            size: [1, 1],
            rgba: vec![255; 4].into(),
        };
        s.set_local_pixels(id(1), Arc::new(image));
        assert_eq!(told(&s, 1), (true, true));
    }

    #[test]
    fn a_bake_whose_download_never_ends_is_shown_as_it_is() {
        let mut s = pressed(0, vec![(1, entry(Some(0), 700.0))]);
        let e = s.entries.get_mut(&id(1)).unwrap();
        (e.info, e.made_from) = (Some(file(512)), 9_000);
        assert!(!s.is_sharp(&id(1)));
        s.entries.get_mut(&id(1)).unwrap().failures = 4;
        assert!(s.is_sharp(&id(1)) && !s.is_unavailable(&id(1)));
        assert!(!s.is_sharp(&id(2)), "not even asked for");
    }

    #[test]
    fn an_interface_image_goes_on_from_a_provisional_picture() {
        let _inline = super::super::jobs::execute_inline_on_this_thread();
        let (jobs, _results) = Jobs::new();
        let pixels: Vec<u8> = (0..1024 * 1024 * 3)
            .map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let whole = aurora_assets::j2k::encode_texture_j2k(1024, 1024, 3, &pixels, false).unwrap();
        let info = aurora_assets::j2k_info(&whole).unwrap();
        // enough for 128 pixels, not for the 256 of the interface
        let held = aurora_assets::bytes_for_discard(&info, 3);
        assert!(held < aurora_assets::bytes_for_discard(&info, 2));
        let mut e = entry(Some(0), 256.0);
        (e.info, e.made_from) = (Some(info), held);
        e.data = Arc::new(whole[..held].to_vec());
        let mut s = pressed(0, vec![(1, e)]);
        s.ui_wanted.insert(id(1));
        s.refine_ui_image_size(id(1), (128, 128), &jobs);
        assert!(s.take_ui_image(&id(1)).is_none(), "nothing finer than what it has");
        s.refine_ui_image_size(id(1), (64, 64), &jobs);
        let copy = s.take_ui_image(&id(1)).expect("the level that is finished");
        assert_eq!((copy.0, copy.1), (128, 128));
        let e = s.entries.get_mut(&id(1)).unwrap();
        (e.data, e.complete) = (Arc::new(whole), true);
        s.refine_ui_image_size(id(1), (128, 128), &jobs);
        let copy = s.take_ui_image(&id(1)).expect("the last one");
        assert_eq!((copy.0, copy.1), (256, 256));
    }

    #[test]
    fn bump_new_source_epoch_replaces_a_finer_pending_old_upload() {
        let mut q = PendingUploads::default();
        let mut trash = Trash::default();
        let mut old = pending(1, 0);
        old.derived = true;
        q.push(old, shows(true, 100.0));
        let mut current = pending(1, 3);
        current.epoch = 1;
        current.derived = true;
        q.push(current, shows(true, 100.0));
        assert_eq!(q.derived, 2);
        assert!(!q.covers(&id(1), 0, 0));
        assert!(q.covers(&id(1), 1, 3));
        let upload = q.pop(&mut trash).unwrap();
        assert_eq!((upload.epoch, upload.discard), (1, 3));
        assert_eq!(q.derived, 0);
        assert!(q.pop(&mut trash).is_none());
    }

    #[test]
    fn requeued_upload_keeps_its_place() {
        let mut q = PendingUploads::default();
        q.push(pending(1, 0), shows(true, 100.0));
        q.push(pending(2, 0), shows(true, 50.0));
        // texture 1 is not ready (its staging chunk is still written)
        let mut trash = Trash::default();
        let first = q.pop(&mut trash).expect("upload");
        assert_eq!(first.id.as_u128(), 1);
        q.requeue(first);
        q.push(pending(3, 0), shows(true, 75.0));
        let order: Vec<u128> = std::iter::from_fn(|| q.pop(&mut trash)).map(|u| u.id.as_u128()).collect();
        assert_eq!(order, [1, 3, 2]);
    }

    #[test]
    fn budget_follows_the_frame_time() {
        let ms = |v: f32| Duration::from_secs_f32(v / 1000.0);
        // fast frames: the floor
        assert_eq!(UploadBudget::for_frame(ms(2.0)).time, Duration::from_micros(800));
        assert_eq!(UploadBudget::for_frame(ms(6.5)).time, Duration::from_micros(800));
        // 30 frames a second: 5 % of the frame
        let t = UploadBudget::for_frame(ms(33.3)).time;
        assert!((t.as_secs_f32() * 1000.0 - 1.665).abs() < 0.01, "{t:?}");
        // 15 frames a second and slower: capped
        assert_eq!(UploadBudget::for_frame(ms(66.7)).time, Duration::from_millis(3));
        assert_eq!(UploadBudget::for_frame(ms(100.0)).time, Duration::from_millis(3));
        // what shows nothing yet has more of a slow frame, never less
        let first = |v| UploadBudget::for_frame(ms(v)).first.as_micros();
        assert_eq!((first(2.0), first(6.4), first(16.0), first(100.0)), (800, 800, 2000, 3000));
        // so have the copies: as much a second at 15 frames as at 60
        let copied = |v| UploadBudget::for_frame(ms(v)).bytes >> 20;
        assert_eq!(
            (copied(2.0), copied(16.0), copied(33.4), copied(66.7), copied(500.0)),
            (24, 24, 48, 96, 96)
        );
        assert_eq!(frame_share(ms(10.0), Duration::from_millis(1)), Duration::from_millis(1));
    }

    #[test]
    fn budget_always_lets_one_upload_through() {
        let b = UploadBudget {
            time: Duration::from_millis(1),
            first: Duration::from_millis(2),
            bytes: 1000,
        };
        // nothing done yet: even over time (a slow frame start)
        assert!(b.allows(0, 0, Duration::from_millis(5), false));
        assert!(b.allows(3, 999, Duration::from_micros(999), false));
        // either budget spent stops the frame's uploads
        assert!(!b.allows(1, 1000, Duration::ZERO, true));
        assert!(!b.allows(1, 10, Duration::from_millis(1), false));
        // a texture that shows nothing yet has more time
        assert!(b.allows(1, 10, Duration::from_millis(1), true) && !b.allows(1, 10, Duration::from_millis(2), true));
    }

    #[test]
    fn abandoned_preview_requests_keep_their_slots_until_the_fetcher_replies() {
        let mut originals = ExportOriginals::default();
        let base = "https://example.invalid/";
        let id = Uuid::new_v4();
        let (stale, abandoned) = originals.request(base, id).unwrap();
        let (live, rx) = originals.request(base, id).unwrap();
        let (queued, _) = originals.request(base, id).unwrap();
        let mut cancelled = HashSet::new();
        originals.cancel_unused(
            |key| key == live.key,
            |key| {
                cancelled.insert(key);
            },
        );
        assert_eq!(cancelled, HashSet::from([stale.key, queued.key]));
        originals.cancel_unused(|key| key == live.key, |_| panic!("already cancelled"));
        assert_eq!(abandoned.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected));
        assert!(originals.request(base, id).is_none());
        originals.on_fetch(FetchResult {
            key: queued.key,
            status: 0,
            offset: 0,
            complete: false,
            total: None,
            data: Err("cancelled".into()),
            cancelled: true,
        });
        let (save, result) = originals.request(base, id).unwrap();
        assert_ne!(save.key, stale.key);
        assert!(originals.request(base, id).is_none());
        let rejected = originals.on_fetch(FetchResult {
            key: stale.key,
            status: 200,
            offset: 0,
            complete: true,
            total: None,
            data: Ok(vec![1]),
            cancelled: false,
        });
        assert_eq!(rejected, Some(vec![1]));
        assert!(rx.is_empty() && result.is_empty());
        assert!(originals.request(base, id).is_some());
        assert!(originals.request(base, id).is_none());
    }

    #[test]
    fn terminal_worker_failures_return_all_original_slots_even_after_cancellation() {
        let mut originals = ExportOriginals::default();
        let base = "https://example.invalid/";
        let id = Uuid::new_v4();
        for cancel in [false, true] {
            let requests: Vec<_> = (0..EXPORT_TRANSFERS).map(|_| originals.request(base, id).unwrap()).collect();
            if cancel {
                originals.cancel_unused(|_| false, |_| {});
            }
            assert!(originals.request(base, id).is_none());
            for (request, reply) in requests {
                originals.on_fetch(FetchResult {
                    key: request.key,
                    status: 0,
                    complete: false,
                    total: None,
                    offset: 0,
                    data: Err("worker stopped".into()),
                    cancelled: false,
                });
                assert_eq!(reply.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected));
            }
            assert!(originals.pending.is_empty());
        }
        assert!(originals.request(base, id).is_some());
    }

    #[test]
    fn logout_drops_every_export_recipient_and_late_data_cannot_reach_the_next_login() {
        let mut originals = ExportOriginals::default();
        let base = "https://example.invalid/";
        let id = Uuid::new_v4();
        let (old, dropped) = originals.request(base, id).unwrap();
        let mut cancelled = Vec::new();
        originals.cancel_unused(|_| false, |key| cancelled.push(key));
        assert_eq!(cancelled, [old.key]);
        assert_eq!(dropped.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected));
        let (new, reply) = originals.request(base, id).unwrap();
        let answer = |key, value| FetchResult {
            key,
            status: 200,
            offset: 0,
            complete: true,
            total: None,
            data: Ok(vec![value]),
            cancelled: false,
        };
        assert_eq!(originals.on_fetch(answer(old.key, 1)), Some(vec![1]));
        assert!(reply.is_empty());
        assert_eq!(originals.on_fetch(answer(new.key, 2)), None);
        assert_eq!(reply.try_recv().unwrap(), vec![2]);
        assert!(originals.pending.is_empty());
    }

    #[test]
    fn export_originals_are_bounded_complete_and_routed_to_their_own_request() {
        let id = Uuid::new_v4();
        let base = "https://example.invalid/";
        for (status, offset, complete) in [(206, 0, true), (200, 12, true), (200, 0, false), (416, 0, true)] {
            let mut originals = ExportOriginals::default();
            let (request, rx) = originals.request(base, id).unwrap();
            assert_eq!(request.range, None);
            assert_eq!(request.accept, "image/x-j2c");
            let answer = FetchResult {
                key: request.key,
                status,
                offset,
                complete,
                total: None,
                data: Ok(vec![1]),
                cancelled: false,
            };
            let (_, other) = originals.request(base, id).unwrap();
            let (fresh, ready) = originals.request(base, id).unwrap();
            assert!(originals.request(base, id).is_none());
            assert_eq!(originals.on_fetch(answer), Some(vec![1]));
            assert!(rx.try_recv().is_err());
            originals.on_fetch(FetchResult {
                key: fresh.key,
                status: 200,
                offset: 0,
                complete: true,
                total: None,
                data: Ok(vec![2]),
                cancelled: false,
            });
            assert_eq!(ready.try_recv().unwrap(), vec![2]);
            assert!(other.is_empty());
        }
    }

    #[test]
    fn first_request_starts_at_zero() {
        assert_eq!(
            next_range(0, INITIAL_BYTES),
            ByteRange {
                start: 0,
                end: Some(16383)
            }
        );
    }

    #[test]
    fn resumed_request_overlaps_one_byte() {
        // 16 KB held, 40 KB wanted: bytes=16383-40959
        assert_eq!(
            next_range(16384, 40960),
            ByteRange {
                start: 16383,
                end: Some(40959)
            }
        );
    }

    #[test]
    fn whole_file_requests_are_open_ended() {
        // usize::MAX = full resolution: MAX_IMAGE_DATA_SIZE, past the 20 MB end
        assert_eq!(next_range(16384, usize::MAX), ByteRange { start: 16383, end: None });
        assert_eq!(next_range(0, usize::MAX), ByteRange { start: 0, end: None });
        // a large partial wish stays bounded below the limit
        assert_eq!(
            next_range(0, 20_000_000),
            ByteRange {
                start: 0,
                end: Some(19_999_999)
            }
        );
        assert_eq!(
            next_range(1, 20_000_000),
            ByteRange {
                start: 0,
                end: Some(19_999_999)
            }
        );
        assert_eq!(next_range(0, 20_000_001), ByteRange { start: 0, end: None });
    }

    /// A profile picture's UI copy is 256 px wide at most, and a coarser
    /// resident level gives a coarser copy (still to be refined).
    #[test]
    fn ui_copy_width_follows_the_level_held() {
        assert_eq!(
            texture_level::discard_size(1024, 768, texture_level::preview_discard(1024, 768)),
            (256, 192)
        );
        assert_eq!(texture_level::discard_size(1024, 768, 4), (64, 48));
        assert_eq!(texture_level::discard_size(128, 128, 0), (128, 128));
        assert_eq!(texture_level::discard_size(128, 128, 1), (64, 64));
        assert_eq!(texture_level::discard_size(300, 200, 1), (150, 100));
    }

    #[test]
    fn request_always_asks_for_new_bytes() {
        assert_eq!(next_range(100, 50), ByteRange { start: 99, end: Some(100) });
    }

    #[test]
    fn replies_merge_over_the_overlapping_byte() {
        let mut data = vec![1, 2, 3, 4];
        assert!(merge_reply(&mut data, 3, &[4, 5, 6]));
        assert_eq!(data, [1, 2, 3, 4, 5, 6]);
        // contiguous reply (server ignored the overlap)
        assert!(merge_reply(&mut data, 6, &[7]));
        assert_eq!(data, [1, 2, 3, 4, 5, 6, 7]);
        // from the start: only the new tail is kept
        assert!(merge_reply(&mut data, 0, &[1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(data, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn replies_that_leave_a_gap_are_refused() {
        let mut data = vec![1, 2, 3, 4];
        assert!(!merge_reply(&mut data, 5, &[6]));
        assert!(!merge_reply(&mut data, 0, &[1, 2]));
        assert_eq!(data, [1, 2, 3, 4]);
        let mut empty = Vec::new();
        assert!(merge_reply(&mut empty, 0, &[9]));
        assert_eq!(empty, [9]);
    }

    /// A streamer over a cache folder of its own, removed when dropped.
    pub(super) struct RefreshBench {
        pub(super) dir: PathBuf,
        pub(super) s: TextureStreamer,
        pub(super) jobs: Jobs,
        pub(super) results: crossbeam_channel::Receiver<JobResult>,
        _rt: tokio::runtime::Runtime,
        pub(super) fetcher: Fetcher,
        /// Its records, for the tests that need some. (Last: its folder goes
        /// once nothing else has it open.)
        cache: Option<texture_pack::Bench>,
    }

    impl RefreshBench {
        fn new() -> Self {
            Self::over(None)
        }

        pub(super) fn with_pack() -> Self {
            Self::over(Some(texture_pack::Bench::new()))
        }

        pub(super) fn over(cache: Option<texture_pack::Bench>) -> Self {
            let dir = std::env::temp_dir().join(format!("aurora-refresh-{}", Uuid::new_v4()));
            let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
            let (fetcher, _results) = Fetcher::new(rt.handle(), reqwest::Client::new(), 1, Default::default());
            let (jobs, results) = Jobs::new();
            RefreshBench {
                s: TextureStreamer::with_pack(dir.clone(), cache.as_ref().map(|c| c.textures())),
                dir,
                jobs,
                results,
                _rt: rt,
                fetcher,
                cache,
            }
        }

        pub(super) fn cache(&self) -> &texture_pack::Bench {
            self.cache.as_ref().expect("made with a pack")
        }

        /// Keeps the record of a texture of `side` texels as the decode of
        /// `source` at `discard` would.
        pub(super) fn keep(&self, id: Uuid, side: u32, discard: u8, source: &[u8]) {
            self.cache().keep_of(id, &textured(side), (discard, false), source);
        }

        /// A texture of 1024 texels comes into view, `px` pixels wide.
        fn comes(&mut self, id: Uuid, px: f32) {
            let mut e = entry(None, px);
            (e.cache_state, e.want) = (0, aurora_assets::j2k::MAX_DISCARD_LEVEL);
            TextureStreamer::settle(&mut self.s.todo, &mut self.s.counts, id, &mut e);
            self.s.entries.insert(id, e);
        }

        /// The frames go on with a texture until it rests, without a network.
        /// The pictures that it shows on the way: their level, and whether they
        /// are made from its record.
        fn shows(&mut self, id: Uuid) -> Vec<(u8, bool)> {
            let mut shown = Vec::new();
            for _ in 0..20 {
                self.cache().written();
                let kept = self.s.meter.kept();
                self.s.update(&self.jobs, &self.fetcher, None);
                if !self.s.entries[&id].busy() {
                    return shown;
                }
                while self.s.entries[&id].busy() {
                    let result = self.finished();
                    self.s.on_job(result);
                }
                let of_its_record = self.s.meter.kept() > kept;
                // (others may be made meanwhile)
                let its_own = self.copied().into_iter().filter(|(of, _)| *of == id);
                shown.extend(its_own.map(|(_, level)| (level, of_its_record)));
            }
            panic!("decoded again and again: {shown:?}");
        }

        /// The pictures that wait go to the card, as `upload` sends them:
        /// their textures and their levels.
        pub(super) fn copied(&mut self) -> Vec<(Uuid, u8)> {
            let mut copied = Vec::new();
            while let Some(u) = self.s.uploads.pop(&mut self.s.trash) {
                let e = self.s.entries.get_mut(&u.id).unwrap();
                if !u.picture().beats(e.shown()) {
                    continue;
                }
                if e.shows(u.picture()) {
                    self.s.idle.push((Instant::now(), u.id));
                }
                TextureStreamer::settle(&mut self.s.todo, &mut self.s.counts, u.id, e);
                copied.push((u.id, u.discard));
            }
            copied
        }

        /// The disk of its records answers from now on, or does not. (Once an
        /// update made the workers' side of it.)
        fn disk_answers(&self, answers: bool) {
            let shop = self.s.shop.as_ref().expect("an update made it");
            shop.mute.store(!answers, AtomicOrdering::Relaxed);
        }

        /// What the workers decode is done.
        fn decodes_end(&mut self) {
            while self.s.entries.values().any(|e| e.decoding) {
                let done = self.finished();
                self.s.on_job(done);
            }
        }

        /// Its workers have nothing to do any more.
        fn at_rest(&self) {
            let until = Instant::now() + Duration::from_secs(60);
            while self.jobs.idle_workers() == 0 {
                assert!(Instant::now() < until, "they have something to do");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        /// Only one worker for the textures that come next.
        pub(super) fn one_worker(&mut self) {
            (self.jobs, self.results) = Jobs::single_worker();
        }

        /// A worker is at something else until what this returns is dropped.
        /// (Once it has begun: a decode filed before would go first.)
        pub(super) fn keeps_busy(&self) -> crossbeam_channel::Sender<()> {
            let (go_on, waits) = crossbeam_channel::bounded::<()>(0);
            let (begins, begun) = crossbeam_channel::bounded::<()>(1);
            self.jobs.run(move || {
                let _ = begins.send(());
                let _ = waits.recv();
            });
            begun.recv_timeout(Duration::from_secs(60)).expect("a worker");
            go_on
        }

        /// The network has brought the whole file of a texture, `px` pixels
        /// wide on screen.
        fn downloaded(&mut self, id: Uuid, file: &[u8], px: f32) {
            self.received(id, (file, true), px);
        }

        /// The first bytes of a file, or all of them.
        fn received(&mut self, id: Uuid, (bytes, complete): (&[u8], bool), px: f32) {
            self.comes(id, px);
            let e = self.s.entries.get_mut(&id).unwrap();
            (e.data, e.complete, e.info) = (Arc::new(bytes.to_vec()), complete, aurora_assets::j2k_info(bytes));
            (e.cache_state, e.dirty_cache) = (2, true);
            e.want_for_its_size();
            self.s.dirty.push(id);
        }

        /// One pass, as it is made at `now`, and what it gave the workers.
        fn housekeeping_at(&mut self, now: Instant) {
            self.cache().written();
            self.s.save_files(&self.jobs, now);
            let until = Instant::now() + Duration::from_secs(60);
            while self.jobs.pending() > 0 && Instant::now() < until {
                let _ = self.results.recv_timeout(Duration::from_millis(20));
            }
            self.cache().written();
            self.s.let_files_go(now);
        }

        /// The passes of a while: one gives the disk what it lacks, the next
        /// one sees that it has it, and the last that nothing is made of it.
        fn housekeeping(&mut self) {
            let now = Instant::now();
            for pass in 0..3 {
                self.housekeeping_at(now + pass * 2 * RESTS);
            }
        }

        /// The disk, then the network, answers what is asked for a texture:
        /// `file`, or the rest of it. Returns the first byte that the network
        /// is asked for.
        fn answers(&mut self, id: Uuid, file: &[u8]) -> usize {
            let online = Some("https://offline.invalid/");
            self.cache().written();
            self.s.update(&self.jobs, &self.fetcher, online);
            if self.s.entries[&id].cache_state == 1 {
                let read = self.finished();
                self.s.on_job(read);
                self.s.update(&self.jobs, &self.fetcher, online);
            }
            let e = &self.s.entries[&id];
            assert!(e.fetching, "its file is asked for");
            let (key, offset) = (e.fetch_key, next_range(e.data.len(), usize::MAX).start as usize);
            self.s.on_fetch(FetchResult {
                key,
                status: 206,
                offset: offset as u64,
                total: None,
                complete: true,
                data: Ok(file[offset..].to_vec()),
                cancelled: false,
            });
            offset
        }

        /// The memory lowers it on the card (`try_shrink`).
        fn lowered(&mut self, id: Uuid, level: u8) {
            let e = self.s.entries.get_mut(&id).unwrap();
            e.decoded = Some(level);
            TextureStreamer::settle(&mut self.s.todo, &mut self.s.counts, id, e);
        }

        /// It covers `px` pixels from now on.
        fn covers(&mut self, id: Uuid, px: f32) {
            self.s.entries.get_mut(&id).unwrap().need_px = px;
            self.s.recompute_wants();
        }

        fn restart(&mut self, id: Uuid) {
            self.s = TextureStreamer::with_pack(self.dir.clone(), self.cache.as_ref().map(|c| c.textures()));
            assert!(self.s.preview_source(&id).cache_pending);
            let until = Instant::now() + Duration::from_secs(60);
            while !self.s.cache_writes.recovery_ready() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn reacquire(&mut self, id: Uuid) {
            let mut e = entry(None, 100.0);
            e.cache_state = 0;
            TextureStreamer::settle(&mut self.s.todo, &mut self.s.counts, id, &mut e);
            self.s.entries.insert(id, e);
            self.s.update(&self.jobs, &self.fetcher, None);
            let until = Instant::now() + Duration::from_secs(60);
            while (self.s.entries[&id].cache_state == 1 || self.jobs.pending() > 0) && Instant::now() < until {
                if let Ok(result) = self.results.recv_timeout(Duration::from_millis(20)) {
                    self.s.on_job(result);
                }
                self.s.take_finished(Duration::from_secs(1));
            }
            for result in self.results.try_iter() {
                self.s.on_job(result);
            }
            self.s.take_finished(Duration::from_secs(1));
            assert_eq!(self.s.entries[&id].cache_state, 2);
        }

        /// What the workers' queue was too busy to take goes there at the next
        /// frame, and a test that waits for them plays none.
        fn files_the_rest(&mut self) {
            while !self.s.unfiled.is_empty() {
                let rest = std::mem::take(&mut self.s.unfiled);
                self.s.unfiled = self.s.shop.as_ref().expect("an update made it").file_soon(rest);
            }
        }

        /// The next texture decoded or read from the disk cache: the workers
        /// hand it to the streamer themselves (`Shop`), not through the
        /// results of the jobs.
        pub(super) fn finished(&mut self) -> JobResult {
            self.files_the_rest();
            let finished = self.s.finished.as_ref().expect("an update made it");
            finished.recv_timeout(Duration::from_secs(60)).expect("a worker's result")
        }

        fn range_error(&mut self, id: Uuid) {
            self.s.by_fetch_key.insert(1, id);
            self.s.on_fetch(FetchResult {
                key: 1,
                status: 503,
                offset: 0,
                complete: false,
                total: None,
                data: Err("range failed".into()),
                cancelled: false,
            });
        }

        /// A texture shown from its downloaded data, with its files and what
        /// was made of them.
        fn loaded(&mut self, id: Uuid) {
            let mut e = entry(Some(2), 100.0);
            e.data = Arc::new(vec![1, 2, 3]);
            e.complete = true;
            e.cache_state = 3;
            e.kept = Some(2);
            e.failures = 2;
            self.s.entries.insert(id, e);
            for name in self.files(id) {
                std::fs::write(name, b"old").expect("cache file");
            }
            if let Some(cache) = &self.cache {
                self.keep(id, 16, 0, b"old");
                cache.keep_file(id, b"old", true);
            }
        }

        fn files(&self, id: Uuid) -> [PathBuf; 2] {
            [true, false].map(|complete| TextureStreamer::cache_path(&self.dir, &id, complete))
        }

        /// Nothing of it is on the disk.
        fn gone(&self, id: Uuid) -> bool {
            let packed = |cache: &texture_pack::Bench| cache.kept(id).is_some() || cache.file(id).is_some();
            self.files(id).iter().all(|file| !file.exists()) && !self.cache.as_ref().is_some_and(packed)
        }

        /// One `update`, then its jobs to the end (their results are
        /// dropped: these tests look at the entries and the files).
        fn update(&mut self) {
            self.s.update(&self.jobs, &self.fetcher, None);
            self.files_the_rest();
            let until = Instant::now() + Duration::from_secs(60);
            while self.jobs.pending() > 0 && Instant::now() < until {
                let _ = self.results.recv_timeout(Duration::from_millis(20));
            }
            while self.results.try_recv().is_ok() {}
            while self.s.finished.as_ref().is_some_and(|finished| finished.try_recv().is_ok()) {}
        }
    }

    impl Drop for RefreshBench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Nothing shows it, and all is there for its first picture.
    fn waiting() -> Entry {
        let mut e = entry(None, 0.0);
        (e.cache_state, e.want, e.waits) = (3, MAX_DISCARD_LEVEL, true);
        e
    }

    #[test]
    fn what_nothing_shows_has_its_first_picture_when_something_does() {
        let mut b = RefreshBench::with_pack();
        b.keep(id(1), 1024, 0, b"a file");
        b.comes(id(1), 0.0);
        // (another texture is being decoded, all along)
        b.s.decodes = 1;
        for _ in 0..2 {
            b.s.update(&b.jobs, &b.fetcher, None);
            assert!(b.s.entries[&id(1)].waits && b.s.todo.is_empty());
        }
        assert_eq!((b.s.decodes, b.s.load.first_waited), (1, 1));
        // nobody waits for it meanwhile, and nothing is wrong with it
        assert!(b.s.is_settled(&id(1)) && b.s.stuck(9).is_empty());
        assert!(b.s.describe(&id(1)).contains("(nothing shows it)"));
        // out of view, a size shows nothing
        b.s.note_usage_away(&id(1), 300.0);
        b.s.recompute_wants();
        assert!(b.s.entries[&id(1)].waits && b.s.todo.is_empty());
        // in view: one decode, of the level that its size asks
        b.s.note_usage(&id(1), 300.0);
        assert_eq!(b.shows(id(1)), [(1, true)]);
        assert!(!b.s.entries[&id(1)].waits && !b.s.entries[&id(1)].has_work());
    }

    #[test]
    fn whatever_shows_a_texture_or_takes_it_wakes_its_first_picture() {
        type Way = (&'static str, fn(&mut TextureStreamer, &Uuid));
        let ways: [Way; 8] = [
            ("a face", |s, id| s.note_usage(id, 300.0)),
            ("a face of the scenery", |s, id| s.note_scenery_usage(id, 300.0)),
            ("another resident", |s, id| s.note_remote_usage(id, 300.0)),
            ("an avatar that waits for it", |s, id| s.note_usage_waited(id, 0.0, 300.0, true)),
            ("a HUD, the sky or the ground", |s, id| s.note_usage_fixed(id, 300.0)),
            ("a preview", |s, id| s.note_usage_boosted(id, 300.0)),
            ("a shape", |s, id| s.want_sculpt(id)),
            // (`take_ui_interest`, then the size that its callers note)
            ("a window", |s, id| {
                s.entries.get_mut(id).unwrap().urgent = true;
                s.note_usage_fixed(id, 256.0);
            }),
        ];
        for (who, takes) in ways {
            let mut s = pressed(0, vec![(1, waiting())]);
            assert!(!s.entries[&id(1)].has_work());
            takes(&mut s, &id(1));
            let e = &s.entries[&id(1)];
            assert!(!e.waits && e.woken_at.is_some() && s.todo == [id(1)], "{who}");
        }
        // a way that would not say so: the next pass finds it
        let mut s = pressed(0, vec![(1, waiting()), (2, waiting())]);
        s.entries.get_mut(&id(1)).unwrap().need_px = 300.0;
        s.recompute_wants();
        assert_eq!(s.todo, [id(1)]);
    }

    #[test]
    fn only_what_the_world_alone_could_show_is_unseen() {
        assert!(entry(None, 0.0).unseen() && waiting().unseen());
        let others: [(&str, fn(&mut Entry)); 9] = [
            ("on the card", |e| e.decoded = Some(5)),
            ("a face shows it", |e| e.need_px = 1.0),
            ("a HUD shows it", |e| e.fixed_px = 1.0),
            ("an avatar waits for it", |e| e.waited_px = 1.0),
            ("a shape", |e| e.keep_pixels = true),
            ("a window shows it", |e| e.urgent = true),
            ("a preview shows it", |e| e.boosted = true),
            ("its file is asked for", |e| e.original = true),
            ("its turn came", |e| e.let_out = true),
        ];
        for (why, change) in others {
            let mut e = entry(None, 0.0);
            change(&mut e);
            assert!(!e.unseen(), "{why}");
        }
        // one that was on its way when it began to wait, and a refresh
        let mut e = waiting();
        e.shows(Picture::finished(5));
        assert!(!e.waits && !e.has_work());
        let mut e = waiting();
        drop(e.forget(1));
        assert!(!e.waits && e.has_work());
        // (nothing shows it yet)
        let mut e = waiting();
        e.wake();
        assert!(e.waits && e.woken_at.is_none());
    }

    /// Nothing changes there: no turn of the camera uncovers a grey texture.
    #[test]
    fn workers_at_rest_make_the_first_picture_of_what_nothing_shows_at_once() {
        let mut b = RefreshBench::with_pack();
        b.keep(id(1), 1024, 0, b"a file");
        b.comes(id(1), 0.0);
        assert_eq!(b.shows(id(1)), [(MAX_DISCARD_LEVEL, true)]);
        // with its bytes in memory, then with its file in the pack alone
        let file = textured(256);
        b.at_rest();
        b.downloaded(id(2), &file, 0.0);
        assert_eq!(b.shows(id(2)), [(MAX_DISCARD_LEVEL, false)]);
        b.at_rest();
        b.cache().keep_file(id(3), &file, true);
        b.comes(id(3), 0.0);
        assert_eq!(b.shows(id(3)), [(MAX_DISCARD_LEVEL, false)]);
        assert_eq!(b.s.load.first_waited, 0);
    }

    /// A shadow, the water or a mirror may show it.
    #[test]
    fn a_full_card_has_the_last_level_of_what_is_out_of_view() {
        let mut b = RefreshBench::with_pack();
        b.s.share = Some(Share::default());
        b.s.crowd(Instant::now());
        assert!(!b.s.roomy());
        b.keep(id(1), 1024, 0, b"a file");
        b.comes(id(1), 0.0);
        // (nothing is drawn: nobody misses it)
        b.s.wants_dropped = true;
        assert_eq!(b.shows(id(1)), []);
        b.s.wants_dropped = false;
        assert_eq!(b.shows(id(1)), [(MAX_DISCARD_LEVEL, true)]);
    }

    #[test]
    fn workers_that_come_to_rest_make_those_that_wait_in_their_order() {
        let (jobs, _results) = Jobs::with_parallelism(4);
        let all = UNSEEN_EACH as u128 + 28;
        let mut s = pressed(0, (0..all).map(|n| (n, waiting())).collect());
        s.unseen = (0..all).map(id).collect();
        // shown since, used no more, and gone
        s.note_usage(&id(3), 300.0);
        s.release(&id(4));
        s.entries.remove(&id(5));
        s.todo.clear();
        // a decode under way, nothing drawn, no worker free
        s.decodes = 1;
        assert_eq!(s.let_some_out(&jobs), 0);
        s.decodes = 0;
        s.wants_dropped = true;
        assert_eq!(s.let_some_out(&jobs), 0);
        s.wants_dropped = false;
        let (only, _results) = Jobs::single_worker();
        let (go_on, waits) = crossbeam_channel::bounded::<()>(0);
        only.run(move || {
            let _ = waits.recv();
        });
        assert_eq!(s.let_some_out(&only), 0);
        drop(go_on);
        assert_eq!(s.unseen.len(), UNSEEN_EACH + 28);
        // at rest
        assert_eq!(s.let_some_out(&jobs), 0);
        assert_eq!(s.todo, (0..3).chain(6..all - 25).map(id).collect::<Vec<_>>());
        // the others next, then those that come in that same frame
        assert_eq!(s.let_some_out(&jobs), UNSEEN_EACH - 25);
        assert_eq!(s.todo.len(), UNSEEN_EACH + 25);
        assert!(s.unseen.is_empty() && s.load.first_let_out == UNSEEN_EACH as u64 + 25);
        // used again, it waits again
        assert!(!s.entries[&id(4)].waits && s.entries[&id(4)].unseen());
    }

    /// Or a camera that turns right after a return finds them grey.
    #[test]
    fn the_more_workers_are_at_rest_the_more_of_them_they_make() {
        let made = |processors| {
            let (jobs, _results) = Jobs::with_parallelism(processors);
            let mut s = pressed(0, (0..200).map(|n| (n, waiting())).collect());
            s.unseen = (0..200).map(id).collect();
            s.let_some_out(&jobs);
            200 - s.unseen.len()
        };
        assert_eq!([4, 12, 20, 24].map(made), [UNSEEN_EACH, UNSEEN_EACH, 144, 176]);
    }

    #[test]
    fn the_list_of_those_that_wait_forgets_the_others() {
        let (jobs, _results) = Jobs::new();
        let mut s = pressed(0, (0..10).map(|n| (n, waiting())).collect());
        s.note_usage(&id(7), 300.0);
        // (never at rest)
        s.decodes = 1;
        s.unseen = (0..1020).map(|n| id(n % 20)).collect();
        s.let_some_out(&jobs);
        assert_eq!(s.unseen.len(), 1020);
        s.unseen.push_back(id(0));
        s.let_some_out(&jobs);
        assert_eq!(s.unseen, (0..7).chain(8..10).map(id).collect::<Vec<_>>());
    }

    #[test]
    fn a_download_that_nothing_shows_waits_on_the_disk() {
        let mut b = RefreshBench::with_pack();
        let file = textured(1024);
        b.comes(id(1), 0.0);
        b.s.decodes = 1;
        // the download itself does not wait
        assert_eq!(b.answers(id(1), &file), 0);
        b.s.update(&b.jobs, &b.fetcher, None);
        let e = &b.s.entries[&id(1)];
        assert!(e.waits && e.complete && e.asked_at.is_none() && !e.busy());
        // the memory lets go of its bytes, and the disk is not read for it
        b.housekeeping();
        b.s.update(&b.jobs, &b.fetcher, None);
        let e = &b.s.entries[&id(1)];
        assert!(e.waits && e.data.is_empty() && e.cache_state == 3);
        b.s.note_usage(&id(1), 300.0);
        assert_eq!(b.shows(id(1)), [(1, false)]);
        // of another one, the pack has the file alone
        b.cache().keep_file(id(2), &file, true);
        b.comes(id(2), 0.0);
        b.s.update(&b.jobs, &b.fetcher, None);
        let e = &b.s.entries[&id(2)];
        assert!(e.waits && e.cache_state == 3 && !e.busy());
        assert_eq!(b.s.load.first_waited, 2);
    }

    /// The first bytes of a file make no picture of it, and bring the others.
    #[test]
    fn the_rest_of_a_file_is_asked_for_before_something_shows_it() {
        let mut b = RefreshBench::new();
        let file = textured(1024);
        let info = aurora_assets::j2k_info(&file).unwrap();
        let enough = Held::of(&info, &file, file.len(), false).unwrap().needed(MAX_DISCARD_LEVEL);
        b.received(id(1), (&file[..enough - 1], false), 0.0);
        b.s.decodes = 1;
        b.s.update(&b.jobs, &b.fetcher, Some("https://offline.invalid/"));
        let e = &b.s.entries[&id(1)];
        assert!(e.fetching && !e.decoding && !e.waits);
    }

    /// Shown whole from too few bytes, then the camera went away: a window
    /// that holds it must not have its smaller level decoded for nothing,
    /// again and again.
    #[test]
    fn a_blurred_texture_that_a_window_holds_is_made_again_once() {
        let mut b = RefreshBench::new();
        let pixels: Vec<u8> = (0..1024 * 1024 * 3)
            .map(|i: u32| (i / 9 % 180) as u8 + (i.wrapping_mul(2_654_435_761) >> 26) as u8)
            .collect();
        let whole = aurora_assets::j2k::encode_texture_j2k(1024, 1024, 3, &pixels, false).unwrap();
        let info = aurora_assets::j2k_info(&whole).unwrap();
        let enough = Held::of(&info, &whole, whole.len(), false).unwrap().needed(2);
        let id = Uuid::from_u128(5);
        let mut e = entry(Some(0), 256.0);
        (e.info, e.want) = (Some(info), 2);
        (e.data, e.made_from) = (Arc::new(whole[..enough].to_vec()), enough - 5_000);
        assert!(e.provisional(2));
        TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id, &mut e);
        b.s.entries.insert(id, e);
        b.s.ui_wanted.insert(id);
        b.s.update(&b.jobs, &b.fetcher, None);
        let JobResult::TextureMade { made, .. } = b.finished() else {
            panic!("a decode")
        };
        let JobResult::Texture { discard, from, .. } = *made else {
            panic!("a picture")
        };
        let e = b.s.entries.get_mut(&id).unwrap();
        assert_eq!((discard, from), (0, enough));
        assert!(Picture { level: discard, from }.beats(e.shown()), "it takes the place of the other");
        (e.decoded, e.made_from) = (Some(discard), from);
        e.decode_over();
        assert!(!e.has_work());
    }

    /// The same once the disk has a record of it: a smaller level than the one
    /// shown never takes its place.
    #[test]
    fn a_blurred_texture_takes_nothing_coarser_from_its_record() {
        let mut b = RefreshBench::with_pack();
        let whole = textured(1024);
        let info = aurora_assets::j2k_info(&whole).unwrap();
        let enough = Held::of(&info, &whole, whole.len(), false).unwrap().needed(3);
        for finest in 0..=4 {
            let id = Uuid::from_u128(0x7e90 + u128::from(finest));
            b.cache().keep(id, &whole, finest, false);
            let mut e = entry(Some(1), 100.0);
            (e.info, e.want, e.cache_state) = (Some(info), 3, 2);
            (e.data, e.made_from) = (Arc::new(whole[..enough].to_vec()), enough - 500);
            assert!(e.provisional(3));
            TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id, &mut e);
            b.s.entries.insert(id, e);
            assert_eq!(b.shows(id), [(1, finest <= 1)], "with a record of level {finest}");
            assert!(!b.s.entries[&id].has_work());
        }
    }

    #[test]
    fn only_a_large_texture_of_the_world_that_shows_nothing_is_made_small_first() {
        const MUCH: u64 = 1 << 30;
        let info = file(1024);
        let filed = |e: &Entry, (is, may_be_small), waiting| {
            let mut frame = ToDecode {
                now: Instant::now(),
                bc7: true,
                waiting,
                workers: 2,
                new: Vec::new(),
            };
            let grey = Grey { is, may_be_small };
            frame.push(Uuid::from_u128(1), e, grey, Picture::finished(0), Some(&info), None);
            let new = &frame.new[0];
            let level = new.picture.level;
            assert_eq!((new.picture, new.small, new.turn.first), (Picture::finished(level), level > 0, is));
            assert_eq!(frame.waiting, waiting + new.turn.cost);
            level
        };
        let world = || entry(None, 900.0);
        assert_eq!(filed(&world(), (true, true), MUCH), 2);
        assert_eq!(filed(&world(), (true, true), 0), 0, "nothing else waits");
        assert_eq!(filed(&world(), (false, true), MUCH), 0, "it shows something");
        assert_eq!(filed(&world(), (true, false), MUCH), 0, "a second try");
        let of_the_interface = Entry { urgent: true, ..world() };
        assert_eq!(filed(&of_the_interface, (true, true), MUCH), 0);
        let of_our_avatar = Entry { boosted: true, ..world() };
        assert_eq!(filed(&of_our_avatar, (true, true), MUCH), 0);
        let of_a_shape = Entry {
            keep_pixels: true,
            ..world()
        };
        assert_eq!(filed(&of_a_shape, (true, true), MUCH), 0);
    }

    /// The disk keeps the record of its size, not that of the small picture.
    #[test]
    fn a_large_texture_shows_a_small_picture_while_another_is_made() {
        let mut b = RefreshBench::with_pack();
        b.one_worker();
        let bytes = textured(1024);
        let both = [1, 2].map(Uuid::from_u128);
        for id in both {
            b.downloaded(id, &bytes, 1000.0);
        }
        b.s.update(&b.jobs, &b.fetcher, None);
        assert_eq!((b.s.decodes, b.s.load.small), (2, 1));
        for _ in both {
            let made = b.finished();
            b.s.on_job(made);
        }
        let mut copied = b.copied();
        copied.sort_by_key(|c| c.1);
        let [(whole, 0), (small, 2)] = copied[..] else {
            panic!("{copied:?}")
        };
        assert_eq!(b.cache().kept(whole).unwrap().head.finest, 0);
        assert!(b.cache().kept(small).is_none());
        // (the pack may be writing, on a slow PC: the next frame asks it again)
        for _ in 0..1000 {
            b.s.update(&b.jobs, &b.fetcher, None);
            if b.s.decodes > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((b.s.decodes, b.s.load.small, b.s.load.again), (1, 1, 1));
        let made = b.finished();
        b.s.on_job(made);
        assert_eq!(b.copied(), [(small, 0)]);
        assert_eq!(b.cache().kept(small).unwrap().head.finest, 0);
    }

    /// The next frame files it, whatever else it has to do.
    #[test]
    fn a_decode_that_the_queue_had_no_time_to_take_goes_there_at_the_next_frame() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(1);
        b.keep(id, 256, 0, &textured(256));
        // (the first frame makes the shop)
        b.s.update(&b.jobs, &b.fetcher, None);
        b.comes(id, 256.0);
        let shop = b.s.shop.clone().expect("an update made it");
        let held = shop.queue.hold();
        for frame in 0..3 {
            b.s.update(&b.jobs, &b.fetcher, None);
            // (the frame that files a decode has listed the texture before)
            assert!(b.s.entries[&id].decoding && (frame == 0 || b.s.todo.is_empty()));
            assert_eq!((b.s.unfiled.len(), shop.queue.len()), (1, 0));
        }
        drop(held);
        b.s.update(&b.jobs, &b.fetcher, None);
        assert!(b.s.unfiled.is_empty());
        let made = b.finished();
        b.s.on_job(made);
        assert_eq!(b.copied(), [(id, 0)]);
    }

    #[test]
    fn a_page_is_expected_for_the_picture_that_is_made_first() {
        let mut b = RefreshBench::with_pack();
        b.one_worker();
        let bytes = textured(1024);
        for id in [1, 2, 3].map(Uuid::from_u128) {
            b.cache().keep(id, &bytes, 0, false);
            b.comes(id, 1000.0);
        }
        b.cache().settle();
        b.s.update(&b.jobs, &b.fetcher, None);
        let small = b.s.load.small as u32;
        assert!(b.s.decodes == 3 && (1..3).contains(&small), "{small}");
        let mut pages: Vec<_> = b.s.coming.iter().map(|(size, n)| (size.1, *n)).collect();
        pages.sort_unstable();
        assert_eq!(pages, [(256, small), (1024, 3 - small)]);
    }

    #[test]
    fn no_page_is_expected_for_a_picture_that_is_written_in_place() {
        let mut b = RefreshBench::with_pack();
        let bytes = textured(128);
        for id in [1, 2].map(Uuid::from_u128) {
            b.cache().keep(id, &bytes, 0, false);
            b.comes(id, 1000.0);
        }
        // a blurred picture of the second one is shown, of that size already
        let e = b.s.entries.get_mut(&id(2)).unwrap();
        (e.decoded, e.made_from, e.gpu_size) = (Some(0), 3_000, (128, 128));
        b.cache().settle();
        b.s.update(&b.jobs, &b.fetcher, None);
        assert_eq!((b.s.decodes, b.s.coming.values().sum::<u32>()), (2, 1));
    }

    /// What is held of a texture while its rest is asked for.
    #[test]
    fn the_first_bytes_are_shown_when_the_rest_is_late_or_does_not_come() {
        let mut b = RefreshBench::new();
        let pixels: Vec<u8> = (0..1024 * 1024 * 3)
            .map(|i: u32| (i / 9 % 180) as u8 + (i.wrapping_mul(2_654_435_761) >> 26) as u8)
            .collect();
        let whole = aurora_assets::j2k::encode_texture_j2k(1024, 1024, 3, &pixels, false).unwrap();
        let held = whole.len() / 5;
        let online = Some("https://offline.invalid/");
        // (the first frame makes the shop)
        b.s.update(&b.jobs, &b.fetcher, online);
        b.s.shop.as_ref().unwrap().on_a_line(1e-9, 0.0);
        let mut picture = |n: u128, asset: Option<&str>| {
            let id = Uuid::from_u128(n);
            let mut e = entry(None, 1024.0);
            (e.info, e.want) = (aurora_assets::j2k_info(&whole), 0);
            e.data = Arc::new(whole[..held].to_vec());
            TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id, &mut e);
            b.s.entries.insert(id, e);
            b.s.update(&b.jobs, &b.fetcher, asset);
            let asked = (b.s.entries[&id].fetching, b.s.entries[&id].decoding, b.s.awaited.len());
            if let Some((due, _)) = b.s.awaited.front_mut() {
                *due = Instant::now();
                b.s.update(&b.jobs, &b.fetcher, asset);
                assert!(
                    matches!(b.finished(), JobResult::TextureGrows(_)),
                    "without the frame, which has it asked for"
                );
            }
            let JobResult::TextureMade { made, .. } = b.finished() else {
                panic!("a decode")
            };
            let JobResult::Texture { discard, from, .. } = *made else {
                panic!("a picture")
            };
            assert_eq!((discard, from), (0, held));
            assert!(b.s.awaited.is_empty());
            asked
        };
        assert_eq!(picture(5, online), (true, false, 1), "nothing before it is late");
        assert_eq!(picture(6, None), (false, true, 0), "at once: nobody asks for the rest");
    }

    #[test]
    fn a_full_decode_queue_still_fetches_the_next_range_and_retains_ready_work() {
        let mut b = RefreshBench::new();
        // The current-thread runtime never runs the fetcher.
        let frame = |b: &mut RefreshBench| b.s.update(&b.jobs, &b.fetcher, Some("https://offline.invalid/"));
        // (the first one makes the shop)
        frame(&mut b);
        let shop = b.s.shop.clone().expect("an update made it");
        let held = shop.queue.hold();
        let s = &mut b.s;
        let partial = Uuid::new_v4();
        let complete = Uuid::new_v4();
        for id in [partial, complete] {
            let mut e = entry(None, 200.0);
            e.info = Some(file(1024));
            e.want = 2;
            e.data = Arc::new(vec![0; INITIAL_BYTES]);
            e.complete = id == complete;
            TextureStreamer::settle(&mut s.todo, &mut s.counts, id, &mut e);
            s.entries.insert(id, e);
        }
        for _ in 0..3 {
            frame(&mut b);
            // the queue takes nothing, and the rest of the file comes all the same
            assert_eq!((b.s.unfiled.len(), shop.queue.len()), (2, 0));
            assert!(b.s.entries[&partial].fetching && !b.s.entries[&complete].fetching);
        }
        drop(held);
        frame(&mut b);
        // then it takes both
        assert!(b.s.unfiled.is_empty() && b.s.decodes == 2);
        assert!(b.s.entries[&partial].decoding && b.s.entries[&complete].decoding);
    }

    #[test]
    fn cold_cache_probes_prefer_the_complete_source_over_a_partial_file() {
        let b = RefreshBench::with_pack();
        let id = Uuid::new_v4();
        let [full, part] = b.files(id);
        let pack = b.cache().textures();
        let read = || match read_job(&b.dir, Some(&pack), &CacheRead::new(id, &entry(None, 0.0))) {
            JobResult::TextureCache { data, complete, .. } => (data, complete),
            _ => panic!("a read"),
        };
        assert_eq!(read(), (None, false));
        crate::cache::write(&part, b"partial").unwrap();
        assert_eq!(read(), (Some(b"partial".to_vec()), false));
        // the most of it, wherever that is
        b.cache().keep_file(id, b"part", false);
        assert_eq!(read(), (Some(b"partial".to_vec()), false));
        b.cache().keep_file(id, b"partial, more", false);
        assert_eq!(read(), (Some(b"partial, more".to_vec()), false));
        crate::cache::write(&full, b"complete").unwrap();
        assert_eq!(read(), (Some(b"complete".to_vec()), true));
        b.cache().keep_file(id, b"whole", true);
        assert_eq!(read(), (Some(b"whole".to_vec()), true));
    }

    #[test]
    fn a_texture_that_the_disk_is_known_to_lack_counts_as_missed() {
        for listed in [true, false] {
            let mut b = RefreshBench::with_pack();
            let id = Uuid::from_u128(0x7e75);
            b.comes(id, 1024.0);
            b.cache().written();
            crate::cache::KNOWN_EMPTY.set(listed);
            b.s.update(&b.jobs, &b.fetcher, None);
            crate::cache::KNOWN_EMPTY.set(false);
            let counted = |b: &RefreshBench| (b.s.load.cache_hits, b.s.load.cache_misses);
            if !listed {
                // (a worker looks for it, and says so)
                assert_eq!((b.s.entries[&id].cache_state, counted(&b)), (1, (0, 0)));
                let result = b.finished();
                b.s.on_job(result);
            }
            assert_eq!((b.s.entries[&id].cache_state, counted(&b)), (2, (0, 1)));
        }
    }

    /// The disk stops. What it has waits for it a moment, and is read as soon
    /// as it answers; the others, and those too past that moment, come from the
    /// network.
    #[test]
    fn a_texture_does_without_a_disk_that_does_not_answer() {
        let mut b = RefreshBench::with_pack();
        let [first, known, again, late, later, last] = [1, 2, 3, 4, 5, 6].map(Uuid::from_u128);
        let [coarse, unknown, fresh] = [7, 8, 9].map(Uuid::from_u128);
        for id in [first, known, again, late, later, last] {
            b.keep(id, 256, 0, &textured(256));
        }
        b.keep(coarse, 256, 1, &textured(256));
        b.update();
        let online = Some("https://offline.invalid/");
        let state = |b: &RefreshBench, id: Uuid| (b.s.entries[&id].decoding, b.s.entries[&id].fetching);
        let comes = |b: &mut RefreshBench, id: Uuid| {
            b.comes(id, 256.0);
            b.cache().written();
            b.s.update(&b.jobs, &b.fetcher, online);
            state(b, id)
        };
        let (made, downloaded, waits) = ((true, false), (false, true), (false, false));
        // (the PC may be as slow as it likes)
        let far = Some(Instant::now() + Duration::from_secs(3600));
        b.disk_answers(false);
        assert_eq!(comes(&mut b, first), made);
        b.decodes_end();
        assert!(b.s.silent.is_some() && b.s.hope.is_some());
        (b.s.silent, b.s.hope) = (far, far);
        assert_eq!(comes(&mut b, known), waits);
        assert_eq!(state(&b, first), waits);
        // what it has gives less than what is wanted, or it has nothing
        let missed = b.s.load.cache_misses;
        assert_eq!(comes(&mut b, coarse), downloaded);
        assert_eq!(comes(&mut b, unknown), downloaded);
        assert_eq!(b.s.load.cache_misses, missed + 2);
        // what is still to be written is read from memory (at the first frame
        // that the pack answers)
        b.cache().gives(fresh, &textured(256), (0, false), &textured(256));
        b.comes(fresh, 256.0);
        let in_memory = |b: &RefreshBench| b.cache().kept(fresh).is_some_and(|kept| kept.in_memory());
        let mut read = waits;
        for _ in 0..1000 {
            b.s.update(&b.jobs, &b.fetcher, online);
            read = state(&b, fresh);
            if read != waits || !in_memory(&b) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if in_memory(&b) {
            assert_eq!(read, made);
        }
        b.decodes_end();
        assert_eq!([first, known].map(|id| state(&b, id)), [waits; 2]);
        b.disk_answers(true);
        b.cache().written();
        b.s.update(&b.jobs, &b.fetcher, online);
        assert_eq!([first, known].map(|id| state(&b, id)), [made; 2]);
        assert!(b.s.silent.is_none());
        b.decodes_end();
        // it stops again soon after: nothing waits for it any more
        b.disk_answers(false);
        b.s.hope = Some(Instant::now());
        assert_eq!(comes(&mut b, again), made);
        b.decodes_end();
        assert!(b.s.silent.is_some());
        b.s.silent = far;
        assert_eq!(comes(&mut b, late), downloaded);
        assert_eq!(state(&b, again), downloaded);
        // (nor does a window count on their records)
        assert_eq!([late, again].map(|id| b.s.entries[&id].kept), [None; 2]);
        // nor does a disk that answers, but late each time, make them begin again
        b.disk_answers(true);
        assert_eq!(comes(&mut b, later), downloaded);
        // a while later it is asked again
        b.s.silent = Some(Instant::now());
        assert_eq!(comes(&mut b, last), made);
        // much later it is waited for again
        let now = Instant::now();
        b.s.hope = Some(now - HOPE_EACH);
        b.s.on_job(JobResult::TextureLost {
            id: last,
            why: Missed::Silence,
        });
        assert!(b.s.hope.is_some_and(|until| until >= now + HOPE));
        // a record that was damaged says nothing of the others
        (b.s.silent, b.s.hope) = (None, None);
        b.s.on_job(JobResult::TextureLost {
            id: last,
            why: Missed::Damaged,
        });
        assert!(b.s.silent.is_none() && b.s.hope.is_none());
    }

    #[test]
    fn a_texture_that_the_memory_lowered_comes_back_from_its_record() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::new_v4();
        let [full, _] = b.files(id);
        crate::cache::write(&full, &textured(1024)).unwrap();
        // seen for the first time: its file is read, and leaves its record
        b.comes(id, 1024.0);
        assert_eq!(b.shows(id), [(0, false)]);
        assert_eq!(b.cache().kept(id).map(|kept| kept.head.finest), Some(0));
        assert_eq!((b.s.load.cache_hits, b.s.load.cache_misses), (1, 0));
        for level in [1, 3] {
            b.lowered(id, level);
            assert_eq!(b.shows(id), [(0, true)]);
        }
        // gone from the memory, then back in view
        b.comes(id, 1024.0);
        assert_eq!(b.shows(id), [(0, true)]);
        assert_eq!((b.s.load.cache_hits, b.s.load.cache_misses), (1, 0), "without its file");
    }

    #[test]
    fn a_texture_shown_whole_needs_its_file_no_more() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7e70), textured(256));
        let held = |b: &RefreshBench| b.s.entries[&id].data.len();
        b.downloaded(id, &file, 256.0);
        assert_eq!(b.shows(id), [(0, false)]);
        b.s.let_files_go(Instant::now());
        assert_eq!(held(&b), file.len(), "the disk is not known to have it");
        b.housekeeping_at(Instant::now());
        assert_eq!(held(&b), 0);
        let e = &b.s.entries[&id];
        assert!(e.decoded == Some(0) && !e.complete && !e.has_work());
        // its record does for it: it is written nowhere
        assert!(b.cache().file(id).is_none() && b.files(id).iter().all(|file| !file.exists()));
        let source = b.s.preview_source(&id);
        assert!(source.pack.is_some() && source.decoded == Some(0) && !b.s.export_complete(&id));
        assert!(source.inspector_image(id).is_some());
        b.lowered(id, 2);
        assert_eq!(b.shows(id), [(0, true)]);
        assert_eq!(held(&b), 0);
        // the pack has it no more: it comes from the network again
        texture_pack::forget(&b.cache().textures(), &id);
        b.lowered(id, 2);
        assert_eq!(b.answers(id, &file), 0);
        assert_eq!(b.shows(id), [(0, false)]);
        assert_eq!(held(&b), file.len());
        b.housekeeping();
        assert_eq!(held(&b), 0);
    }

    #[test]
    fn a_texture_held_in_part_goes_on_from_where_its_file_ends() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ea0), textured(1024));
        let info = aurora_assets::j2k_info(&file).unwrap();
        // (they give a finer level than the one that the screen asks)
        let part = Held::of(&info, &file, file.len(), false).unwrap().needed(2);
        b.received(id, (&file[..part], false), 100.0);
        assert_eq!(b.shows(id), [(3, false)]);
        let now = Instant::now();
        b.housekeeping_at(now);
        b.housekeeping_at(now);
        assert_eq!(b.s.entries[&id].data.len(), part, "it may be refined at once");
        assert_eq!(b.cache().file(id), Some((file[..part].to_vec(), false)));
        b.housekeeping_at(now + 2 * RESTS);
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && e.decoded == Some(3) && !e.has_work());
        // away and back: its record does
        b.lowered(id, 5);
        assert_eq!(b.shows(id), [(3, true)]);
        // closer: the rest of its file, then its place in the pack is the
        // record's alone
        b.covers(id, 1024.0);
        assert_eq!(b.answers(id, &file), part - 1);
        assert!(*b.s.entries[&id].data == file && b.s.export_complete(&id));
        // (what the first bytes give may come before the rest does)
        let shown = b.shows(id);
        assert_eq!(shown.last(), Some(&(0, false)));
        assert!(shown.iter().all(|&(level, of_its_record)| level < 3 && !of_its_record), "{shown:?}");
        b.housekeeping();
        assert!(b.s.entries[&id].data.is_empty());
        assert_eq!(b.cache().kept(id).map(|kept| kept.head.finest), Some(0));
        assert_eq!(b.cache().file(id).map(|(bytes, whole)| (bytes.len(), whole)), Some((part, false)));
    }

    #[test]
    fn first_bytes_that_give_no_more_than_the_record_are_not_kept() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ea1), textured(1024));
        let info = aurora_assets::j2k_info(&file).unwrap();
        let part = Held::of(&info, &file, file.len(), false).unwrap().needed(3);
        b.received(id, (&file[..part], false), 100.0);
        assert_eq!(b.shows(id), [(3, false)]);
        b.housekeeping_at(Instant::now());
        assert_eq!((b.s.entries[&id].data.len(), b.s.dirty.len()), (part, 0));
        b.housekeeping();
        assert!(b.s.entries[&id].data.is_empty() && b.cache().file(id).is_none());
        b.lowered(id, 5);
        assert_eq!(b.shows(id), [(3, true)]);
        // closer: its file from the first byte
        b.covers(id, 1024.0);
        assert_eq!(b.answers(id, &file), 0);
        assert_eq!(b.shows(id), [(0, false)]);
    }

    #[test]
    fn bytes_that_may_still_serve_stay_in_memory() {
        let mut b = RefreshBench::with_pack();
        let file = textured(256);
        let mut n = 0x7e80;
        let mut stays = |b: &mut RefreshBench, px, change: &dyn Fn(&mut RefreshBench, Uuid)| {
            n += 1;
            let id = Uuid::from_u128(n);
            b.downloaded(id, &file, px);
            assert_eq!(b.shows(id).len(), 1);
            change(b, id);
            b.housekeeping();
            let stays = !b.s.entries[&id].data.is_empty();
            (stays, b.cache().file(id).is_some())
        };
        let entry = |change: fn(&mut Entry)| move |b: &mut RefreshBench, id: Uuid| change(b.s.entries.get_mut(&id).unwrap());
        assert_eq!(stays(&mut b, 256.0, &|_, _| ()), (false, false));
        assert_eq!(
            stays(&mut b, 60.0, &|_, _| ()),
            (false, true),
            "its record has no finer level than the one shown"
        );
        assert!(
            stays(&mut b, 256.0, &entry(|e| e.made_from = 5_000)).0,
            "a better picture is on its way"
        );
        assert!(stays(&mut b, 256.0, &entry(|e| e.decoding = true)).0);
        assert!(
            stays(&mut b, 256.0, &entry(|e| e.keep_pixels = true)).0,
            "a sculpt will take its pixels"
        );
        assert!(stays(&mut b, 256.0, &entry(|e| e.refresh = true)).0);
        let guarded = |b: &mut RefreshBench, id| drop(b.s.cache_writes.invalidate(id, HashMap::new()));
        assert!(stays(&mut b, 256.0, &guarded).0, "its files are being removed");
        let unused = |b: &mut RefreshBench, _| b.s.uses_pack = false;
        assert_eq!(stays(&mut b, 256.0, &unused), (true, false), "nothing would come of a record");
        assert!(b.files(Uuid::from_u128(n))[0].exists(), "it has its own, as without a pack");
    }

    #[test]
    fn a_disk_that_takes_nothing_is_given_the_bytes_again() {
        let mut b = RefreshBench::over(Some(texture_pack::Bench::stuck()));
        let (id, file) = (Uuid::from_u128(0x7eb0), textured(256));
        b.downloaded(id, &file, 256.0);
        assert_eq!(b.shows(id), [(0, false)]);
        b.housekeeping();
        let e = &b.s.entries[&id];
        assert!(e.data.len() == file.len() && e.dirty_cache && b.s.dirty == [id]);
        // it works again
        let pack = b.cache.replace(texture_pack::Bench::new());
        b.s.cache_writes.pack = Some(b.cache().textures());
        b.housekeeping();
        assert!(b.s.entries[&id].data.is_empty() && b.s.dirty.is_empty());
        assert!(b.cache().file(id).is_some_and(|(bytes, whole)| whole && bytes == file));
        drop(pack);
    }

    #[test]
    fn an_export_has_the_file_of_a_texture_for_as_long_as_it_asks() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ec0), textured(256));
        b.downloaded(id, &file, 256.0);
        assert_eq!(b.shows(id), [(0, false)]);
        b.housekeeping();
        assert!(!b.s.export_complete(&id) && !b.s.entries[&id].has_work());
        b.s.want_original(&id);
        assert_eq!(b.answers(id, &file), 0);
        let now = Instant::now();
        for pass in 0..4 {
            b.s.want_original(&id);
            b.housekeeping_at(now + pass * 2 * RESTS);
            let source = b.s.preview_source(&id);
            assert!(b.s.export_complete(&id) && source.whole && *source.bytes == file);
        }
        // (nobody asked since the last pass)
        b.housekeeping_at(now + 10 * RESTS);
        assert!(!b.s.export_complete(&id) && !b.s.entries[&id].has_work());
        assert!(!b.s.preview_source(&id).whole);
        // one that the grid does not have is asked for once
        b.s.want_original(&id);
        b.s.entries.get_mut(&id).unwrap().gone = true;
        assert!(!b.s.entries[&id].has_work());
    }

    #[test]
    fn a_window_that_finds_nothing_of_a_texture_has_its_file_fetched() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ed0), textured(256));
        b.downloaded(id, &file, 256.0);
        assert_eq!(b.shows(id), [(0, false)]);
        b.housekeeping();
        let look = |b: &RefreshBench| {
            let source = b.s.preview_source(&id);
            let revisions = (source.image_revision(), source.bake_revision());
            (revisions, source.inspector_image(id).is_some())
        };
        let (before, there) = look(&b);
        assert!(there && b.s.missing.asked.lock().is_empty());
        // the cache is emptied
        texture_pack::forget(&b.cache().textures(), &id);
        assert_eq!(look(&b), (before, false));
        assert_eq!(b.answers(id, &file), 0);
        let (after, there) = look(&b);
        assert!(
            there && after.0 != before.0 && after.1 != before.1,
            "whoever found nothing looks again"
        );
        // it stays on the disk this time, and that changes nothing
        b.housekeeping();
        assert!(b.s.entries[&id].data.is_empty() && b.cache().file(id).is_some());
        assert_eq!(look(&b), (after, true));
        assert!(b.s.missing.asked.lock().is_empty());
        // the disk loses it again, and another window looks just before it comes
        texture_pack::forget(&b.cache().textures(), &id);
        assert_eq!(look(&b), (after, false));
        b.answers(id, &file);
        let before = look(&b).0;
        b.s.missing.asked.lock().push(id);
        b.update();
        let (after, there) = look(&b);
        assert!(there && after.0 != before.0);
        // what comes the next time is no picture, though a record has told its
        // size: there is nothing to look at again
        b.housekeeping();
        texture_pack::forget(&b.cache().textures(), &id);
        assert_eq!(look(&b), (after, false));
        b.answers(id, b"no picture");
        assert!(b.s.entries[&id].complete && b.s.entries[&id].info.is_some());
        for _ in 0..2 {
            assert_eq!(look(&b), (after, false), "it would be asked for without end");
            b.update();
        }
    }

    #[test]
    fn a_file_asked_for_is_not_forgotten_on_its_way() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ed2), textured(1024));
        let info = aurora_assets::j2k_info(&file).unwrap();
        let part = Held::of(&info, &file, file.len(), false).unwrap().needed(3);
        b.received(id, (&file[..part], false), 100.0);
        assert_eq!(b.shows(id), [(3, false)]);
        // the disk has its first bytes, which may leave the memory in a while
        let now = Instant::now();
        b.housekeeping_at(now);
        b.housekeeping_at(now);
        assert!(b.s.idle.iter().any(|(_, listed)| *listed == id));
        // a window asks for the others: they are long to come
        b.s.missing.asked.lock().push(id);
        b.s.update(&b.jobs, &b.fetcher, Some("https://offline.invalid/"));
        let before = b.s.preview_source(&id).bake_revision();
        b.housekeeping_at(now + 2 * RESTS);
        let e = &b.s.entries[&id];
        assert!(e.fetching && e.original && !e.data.is_empty());
        b.answers(id, &file);
        assert_ne!(b.s.preview_source(&id).bake_revision(), before, "it looks again");
        // (and its bytes leave in their turn)
        for pass in 2..6 {
            b.housekeeping_at(now + pass * 2 * RESTS);
        }
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && !e.original);
    }

    #[test]
    fn nothing_leaves_the_memory_for_a_disk_that_does_not_answer() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ed3), textured(256));
        b.downloaded(id, &file, 256.0);
        assert_eq!(b.shows(id), [(0, false)]);
        b.disk_answers(false);
        b.housekeeping();
        assert_eq!(*b.s.entries[&id].data, file);
        b.disk_answers(true);
        b.housekeeping();
        assert!(b.s.entries[&id].data.is_empty());
    }

    /// The usual bytes of a level leave a lossless file blurred there. Who takes a
    /// picture once, as a window does, takes the finest that the bytes finish.
    #[test]
    fn a_picture_taken_once_is_of_a_level_that_the_bytes_finish() {
        for (lossless, finest) in [(false, 2), (true, 3)] {
            let file = textured_as(512, lossless);
            let info = aurora_assets::j2k_info(&file).unwrap();
            let held = Held::of(&info, &file, file.len(), false).unwrap().needed(finest);
            assert!(aurora_assets::bytes_for_discard(&info, 2) <= held && held < file.len());
            let mut e = entry(Some(2), 128.0);
            (e.info, e.made_from) = (Some(info), 700);
            e.data = Arc::new(file[..held].to_vec());
            assert_eq!(e.finished_level(), Some(finest), "lossless: {lossless}");
            e.data = Arc::new(file);
            e.complete = true;
            assert_eq!(e.finished_level(), Some(2));
        }
    }

    /// A failed request leaves a lossless file with the blurred picture of the
    /// usual rule, rather than with nothing. Its rest is still asked for, and
    /// makes the last one.
    #[test]
    fn a_lossless_file_is_finished_once_its_rest_comes_after_a_failure() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::from_u128(0x7ea2), textured_as(1024, true));
        let info = aurora_assets::j2k_info(&file).unwrap();
        let part = aurora_assets::bytes_for_discard(&info, 2);
        assert!(!early::enough(&info, &file[..part], false, 2));
        b.received(id, (&file[..part], false), 256.0);
        for failures in 1..=4 {
            b.range_error(id);
            b.s.entries.get_mut(&id).unwrap().retry_at = None;
            let first = if failures == 1 { vec![(2, false)] } else { vec![] };
            assert_eq!(b.shows(id), first, "made once, and kept");
            assert_eq!(b.s.entries[&id].sharp(), failures > 3, "what waits for it goes on in the end");
        }
        assert_eq!(b.answers(id, &file), part - 1);
        assert_eq!(b.shows(id), [(2, false)]);
        assert!(b.s.entries[&id].made_from == FINISHED && !b.s.entries[&id].has_work());
    }

    #[test]
    fn the_first_bytes_of_a_file_make_no_blurred_picture_for_a_window() {
        let cache = texture_pack::Bench::new();
        let (id, file) = (Uuid::from_u128(0x7ee0), textured(512));
        let info = aurora_assets::j2k_info(&file).unwrap();
        let part = Held::of(&info, &file, file.len(), false).unwrap().needed(3);
        cache.keep_file(id, &file[..part], false);
        let source = |decoded| PreviewSource {
            local: None,
            bytes: Arc::default(),
            whole: false,
            jpeg: PathBuf::new(),
            pack: Some(cache.textures()),
            decoded: Some(decoded),
            size: Some((512, 512)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        for (shown, size) in [(0, None), (2, None), (3, Some([64, 64])), (4, Some([32, 32]))] {
            let source = source(shown);
            let missing = source.missing.clone();
            let image = source.inspector_image(id);
            assert_eq!(image.map(|image| image.size), size, "shown at level {shown}");
            assert_eq!(missing.asked.lock().is_empty(), size.is_some());
        }
        // a small picture takes the finest that they give, or the record, and
        // the file is asked for
        for (record, bytes, size) in [(None, part, 64), (Some(4), part, 64), (Some(4), 400, 32), (Some(3), 400, 64)] {
            texture_pack::forget(&cache.textures(), &id);
            cache.keep_file(id, &file[..bytes], false);
            if let Some(finest) = record {
                cache.keep(id, &file, finest, false);
            }
            let source = source(0);
            let missing = source.missing.clone();
            assert_eq!(
                source.image(id).unwrap().size,
                [size, size],
                "a record of level {record:?}, {bytes} bytes"
            );
            assert_eq!(*missing.asked.lock(), [id]);
        }
        // nor do those in memory that no picture was made of yet: the window
        // follows the small one that they finish
        texture_pack::forget(&cache.textures(), &id);
        for (bytes, size) in [(part, 64), (file.len(), 256)] {
            let source = PreviewSource {
                bytes: Arc::new(file[..bytes].to_vec()),
                whole: bytes == file.len(),
                decoded: None,
                ..source(0)
            };
            assert_eq!(source.image(id).unwrap().size, [size, size], "{bytes} bytes");
        }
        // nor those of a texture whose level shown came from a record that is
        // lost since: the file is asked for
        let in_memory = |bytes: &[u8], shown| PreviewSource {
            bytes: Arc::new(bytes.to_vec()),
            ..source(shown)
        };
        for damaged in [true, false] {
            for (once, size) in [(true, None), (false, Some([64, 64]))] {
                texture_pack::forget(&cache.textures(), &id);
                if damaged {
                    cache.keep(id, &file, 0, false);
                    cache.damage(id, &file, 0);
                }
                let source = in_memory(&file[..part], 0);
                let missing = source.missing.clone();
                let image = if once { source.inspector_image(id) } else { source.bake_image(id) };
                assert_eq!(image.map(|image| image.size), size, "a damaged record: {damaged}");
                assert_eq!(*missing.asked.lock(), [id]);
            }
        }
        // what the usual rule gave the world after a failure, a window has too
        let lossless = textured_as(512, true);
        let info = aurora_assets::j2k_info(&lossless).unwrap();
        let held = aurora_assets::bytes_for_discard(&info, 2);
        assert!(!early::enough(&info, &lossless[..held], false, 2));
        // (so few bytes gave nothing: that level came from a record)
        for (bytes, shown, size) in [(held, 2, Some([128, 128])), (400, 5, None)] {
            let source = in_memory(&lossless[..bytes], shown);
            let missing = source.missing.clone();
            assert_eq!(source.inspector_image(id).map(|image| image.size), size, "{bytes} bytes");
            assert_eq!(missing.asked.lock().is_empty(), size.is_some());
        }
    }

    #[test]
    fn a_window_names_who_uploaded_a_texture_with_or_without_its_file() {
        use crate::ui::texture_library::texture_view::marked;
        let cache = texture_pack::Bench::new();
        let (id, by) = (Uuid::from_u128(0x7ef0), Uuid::from_u128(0xa1));
        let file = marked(&textured(64), &format!("a={by}&z=20261223183000"));
        let source = |bytes: &[u8]| PreviewSource {
            local: None,
            bytes: Arc::new(bytes.to_vec()),
            whole: true,
            jpeg: PathBuf::new(),
            pack: Some(cache.textures()),
            decoded: Some(0),
            size: Some((64, 64)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        let expected = metadata(&file);
        assert!(expected.uploader == Some(by) && expected.date.is_some());
        assert_eq!(source(&[]).uploaded(&id), Metadata::default());
        assert_eq!(source(&file).uploaded(&id), expected);
        cache.keep_file(id, &file, true);
        assert_eq!(source(&[]).uploaded(&id), expected);
        assert!(!source(&[]).has_record(&id) && source(&[]).recorded(&id).is_none());
        texture_pack::forget_file(&cache.textures(), &id);
        cache.keep(id, &file, 0, false);
        assert_eq!(source(&[]).uploaded(&id), expected);
        assert!(source(&[]).has_record(&id));
        assert_eq!(source(&[]).recorded(&id), Some(expected));
        // (one that names nobody is an answer too)
        cache.keep(id, &textured(64), 0, false);
        assert_eq!(source(&[]).recorded(&id), Some(Metadata::default()));
        // an export is given its file, or nothing
        assert!(source(&[]).original(&id, usize::MAX).is_none());
        cache.keep_file(id, &file[..500], false);
        assert!(source(&[]).original(&id, usize::MAX).is_none(), "not all of it");
        cache.keep_file(id, &file, true);
        assert!(source(&[]).original(&id, file.len() - 1).is_none());
        assert_eq!(source(&[]).original(&id, file.len()), Some(file));
    }

    #[test]
    fn good_bytes_in_the_pack_end_the_guard_of_a_rejected_source() {
        let mut b = RefreshBench::with_pack();
        let (id, fresh) = (Uuid::from_u128(0x7ef1), textured(64));
        // (as long as the good ones: no better, for the pack)
        let stale = vec![7; fresh.len()];
        b.cache().keep_file(id, &stale, true);
        b.keep(id, 64, 0, &stale);
        let record = CacheWrites::record_rejection(&b.dir, id, &stale);
        b.s.cache_writes.reject(id, record).apply(&b.dir, &id);
        assert!(b.cache().file(id).is_none() && b.cache().kept(id).is_some());
        b.downloaded(id, &fresh, 64.0);
        assert_eq!(b.shows(id), [(0, false)]);
        assert!(b.s.preview_source(&id).cache_pending);
        b.housekeeping_at(Instant::now());
        b.update();
        assert!(!b.s.preview_source(&id).cache_pending);
        assert_eq!(b.cache().file(id), Some((fresh, true)));
        assert!(b.cache().kept(id).is_none(), "it came of the rejected bytes");
        b.housekeeping();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && e.cache_state == 3, "its file is left on the disk");
    }

    #[test]
    fn a_record_is_made_a_picture_of_the_level_that_the_real_size_asks() {
        let file = textured(1024);
        let mut b = RefreshBench::with_pack();
        let mut n = 0;
        let mut first = |b: &mut RefreshBench, finest, px, change: &dyn Fn(&mut TextureStreamer, Uuid)| {
            n += 1;
            let id = id(n);
            b.cache().keep(id, &file, finest, false);
            crate::cache::write(&b.files(id)[0], &file).unwrap();
            change(&mut b.s, id);
            b.comes(id, px);
            (id, b.shows(id))
        };
        // (level 1 for a file of 512 texels, as an unknown one is taken for)
        let (id, shown) = first(&mut b, 0, 200.0, &|_, _| ());
        assert_eq!(shown, [(2, true)]);
        assert_eq!(b.s.entries[&id].cache_state, 3, "its file stays on the disk");
        // closer, then away: finer from the record too, and nothing to do
        b.covers(id, 800.0);
        assert_eq!(b.shows(id), [(0, true)]);
        b.covers(id, 100.0);
        assert!(b.shows(id).is_empty());
        // too coarse: shown until its file gives better, for the next visit too
        let (id, shown) = first(&mut b, 3, 200.0, &|_, _| ());
        assert_eq!(shown, [(3, true), (2, false)]);
        assert_eq!(b.cache().kept(id).map(|kept| kept.head.finest), Some(2));
        // the same for an image of the interface
        let (id, shown) = first(&mut b, 2, 200.0, &|s, id| assert!(s.ui_wanted.insert(id)));
        assert_eq!((shown, b.s.entries[&id].cache_state), (vec![(2, true)], 3));
        // a photo asks for all of it, at the next pass over the sizes
        let mut b = RefreshBench::with_pack();
        let (id, shown) = first(&mut b, 1, 400.0, &|s, _| s.full_resolution = true);
        assert_eq!(shown, [(1, true)]);
        b.covers(id, 400.0);
        assert_eq!(b.shows(id), [(0, false)]);
    }

    #[test]
    fn a_damaged_record_gives_way_to_the_file_at_once() {
        let mut b = RefreshBench::with_pack();
        let (id, file) = (Uuid::new_v4(), textured(64));
        b.cache().damage(id, &file, 0);
        crate::cache::write(&b.files(id)[0], &file).unwrap();
        b.comes(id, 64.0);
        assert_eq!(b.shows(id), [(0, false)]);
        let e = &b.s.entries[&id];
        assert!(e.failures == 0 && e.retry_at.is_none() && e.last_error.is_none());
        assert_eq!(b.s.decodes, 0);
        // a good one has its place
        b.comes(id, 64.0);
        assert_eq!(b.shows(id), [(0, true)]);
    }

    #[test]
    fn a_sculpt_takes_the_pixels_of_its_record_if_it_has_them_all() {
        let mut b = RefreshBench::with_pack();
        let file = textured(64);
        let shown = aurora_assets::j2k::decode_shown(&Arc::new(file.clone()), 0).unwrap();
        let expected = sculpt_map(3, 64, 64, shown.rgba());
        for (finest, made) in [(0, (0, true)), (2, (0, false))] {
            let id = Uuid::new_v4();
            b.cache().keep(id, &file, finest, finest == 0);
            crate::cache::write(&b.files(id)[0], &file).unwrap();
            b.comes(id, 64.0);
            let e = b.s.entries.get_mut(&id).unwrap();
            (e.keep_pixels, e.want) = (true, 0);
            // (no blurred shape on the way to the right one)
            assert_eq!(b.shows(id), [made]);
            let e = &b.s.entries[&id];
            let map = e.sculpt.as_ref().expect("its shape");
            assert_eq!((map.width, map.height, map.components), (64, 64, 3));
            assert!(map.pixels == expected.pixels);
            assert_eq!(e.keep_rgba, finest == 0, "as its record says");
        }
    }

    /// A grey file whose header says that it is halved, and that of its only tile
    /// that it is not.
    fn not_halved(side: u32) -> Vec<u8> {
        let grey = vec![128; (side * side * 3) as usize];
        let mut file = aurora_assets::j2k::encode_texture_j2k(side, side, 3, &grey, true).unwrap();
        let at = |marker| file.windows(2).position(|two| *two == [0xff, marker]).unwrap();
        let (style, tile) = (at(0x52), at(0x90));
        let mut own = file[style..style + 14].to_vec();
        own[9] = 0;
        // (the bytes of the tile, then its header)
        let length = u32::from_be_bytes(file[tile + 6..tile + 10].try_into().unwrap()) + own.len() as u32;
        file[tile + 6..tile + 10].copy_from_slice(&length.to_be_bytes());
        file.splice(tile + 12..tile + 12, own);
        file
    }

    /// Whatever comes last, and whatever the card has.
    #[test]
    fn only_the_whole_file_gives_a_shape() {
        let (file, odd) = (textured(64), not_halved(64));
        let made = |file: &[u8], discard, from| {
            let job = DecodeJob {
                id: id(1),
                discard,
                from,
                keep_pixels: true,
                bc7: false,
                harmed: false,
                nonblocking_rgba: false,
                cache: None,
            };
            decoded(job, file, None, &DecodeMeter::default())
        };
        let mut e = entry(None, 64.0);
        (e.keep_pixels, e.want) = (true, 0);
        let mut s = pressed(0, vec![(1, e)]);
        let shape = |s: &TextureStreamer| (s.sculpt_map(&id(1)).map(|map| map.width), s.generation);
        let part = |s: &TextureStreamer| s.sculpt_part(&id(1)).map(|map| map.width);
        // first what its first bytes give, which only stands in for it
        let begins = s.generation;
        for (file, level, from, side) in [
            (&file, 2, FINISHED, 16),
            (&file, 1, FINISHED, 32),
            (&file, 0, 900, 64),
            (&odd, 1, FINISHED, 64),
        ] {
            s.on_job(made(file, level, from));
            assert_eq!((shape(&s), part(&s)), ((None, begins), Some(side)));
        }
        let e = s.entries.get_mut(&id(1)).unwrap();
        (e.decoded, e.made_from) = (Some(0), FINISHED);
        assert!(e.needs_decode(0), "the card has it whole, its shape is still to be made");
        assert!(!e.needs_decode(1), "a coarser one gives none");
        // then the whole file, and its first bytes again
        for level in [0, 1] {
            s.on_job(made(&file, level, FINISHED));
            assert_eq!((shape(&s), part(&s)), ((Some(64), begins + 1), None));
            assert!(!s.entries[&id(1)].needs_decode(0));
        }
        // that of the version before stays until the new one gives its own
        s.entries.get_mut(&id(1)).unwrap().forget(7);
        for (level, shapes, stands_in) in [(2, 1, Some(16)), (0, 2, None)] {
            assert!(s.entries[&id(1)].needs_sculpt_pixels(0));
            s.on_job(made(&file, level, FINISHED));
            assert_eq!((shape(&s), part(&s)), ((Some(64), begins + shapes), stands_in));
        }
    }

    /// Its picture may wait long for the card: its pixels are there meanwhile.
    #[test]
    fn a_shape_is_made_once_of_what_is_held() {
        let mut b = RefreshBench::with_pack();
        let file = textured(256);
        let side = |b: &RefreshBench, id| b.s.sculpt_map(&id).map(|map| map.width);
        // whether each of two frames begins a decode
        let begun = |b: &mut RefreshBench, id| {
            [(); 2].map(|()| {
                b.cache().written();
                b.s.update(&b.jobs, &b.fetcher, None);
                let begun = b.s.entries[&id].decoding;
                b.decodes_end();
                begun
            })
        };
        // its first bytes give what stands in for it, then the whole file its shape
        let one = id(1);
        b.received(one, (&file[..file.len() / 2], false), 256.0);
        b.s.want_sculpt(&one);
        assert_eq!((begun(&mut b, one), side(&b, one)), ([true, false], None));
        assert!(b.s.sculpt_part(&one).is_some());
        let e = b.s.entries.get_mut(&one).unwrap();
        (e.data, e.complete) = (Arc::new(file.clone()), true);
        b.s.want_sculpt(&one);
        assert_eq!((begun(&mut b, one), side(&b, one)), ([true, false], Some(256)));
        // of its record
        let other = id(2);
        b.keep(other, 256, 0, &file);
        b.comes(other, 256.0);
        b.s.want_sculpt(&other);
        assert_eq!((begun(&mut b, other), side(&b, other)), ([true, false], Some(256)));
    }

    /// None would keep the object, and the avatar that wears it, waiting for ever.
    #[test]
    fn a_map_that_the_viewer_paints_itself_gives_the_sphere() {
        use aurora_prim::{
            params::{LL_SCULPT_TYPE_PLANE, SculptParams, VolumeParams},
            te::{BLANK_TEXTURE, IMG_DEFAULT, TRANSPARENT_TEXTURE},
        };
        let s = TextureStreamer::new(PathBuf::new());
        for texture in [BLANK_TEXTURE, IMG_DEFAULT, TRANSPARENT_TEXTURE] {
            let map = s.sculpt_map(&texture).expect("its colour");
            assert!(Arc::ptr_eq(&map, &s.sculpt_map(&texture).unwrap()));
            let sculpt = SculptParams {
                texture,
                sculpt_type: LL_SCULPT_TYPE_PLANE,
            };
            let volume = VolumeParams {
                sculpt: Some(sculpt),
                ..Default::default()
            };
            let made = aurora_prim::generate_sculpt(&volume, 4.0, map.width, map.height, map.components, &map.pixels);
            assert_eq!(made.grid_area, aurora_prim::sculpt_placeholder(&volume, 4.0).grid_area);
        }
        assert!(s.sculpt_map(&Uuid::nil()).is_none());
    }

    #[test]
    fn a_map_whose_rest_is_missing_gives_no_shape_whatever_the_card_shows_of_it() {
        let map = id(1);
        let mut s = pressed(0, vec![(1, entry(Some(3), 64.0))]);
        assert!(!s.sculpt_unavailable(&map), "its rest may come");
        for (gone, failures) in [(true, 1), (false, 4)] {
            let e = s.entries.get_mut(&map).unwrap();
            (e.gone, e.failures) = (gone, failures);
            assert!(s.sculpt_unavailable(&map) && !s.is_unavailable(&map));
        }
        // the shape held stays, whatever becomes of its file
        s.test_sculpt_map(map);
        assert!(s.entries[&map].failures > 3 && !s.sculpt_unavailable(&map));
    }

    #[test]
    fn a_slow_cache_cannot_publish_stale_data_after_a_refresh() {
        let mut b = RefreshBench::new();
        let writes = &mut b.s.cache_writes;
        let save = |writes: &CacheWrites, value| writes.save(true, &Arc::new(vec![value; 100]), None).unwrap();
        let ids = (1..=64).map(Uuid::from_u128);
        writes.queue(&b.jobs, &b.dir, ids.clone().map(|id| (id, save(writes, 1))));
        let remove: Vec<_> = ids.clone().map(|id| (id, writes.forget(id))).collect();
        writes.queue(&b.jobs, &b.dir, remove);
        writes.queue(&b.jobs, &b.dir, ids.clone().take(32).map(|id| (id, save(writes, 2))));
        assert!(b.jobs.finish_for_exit(Duration::from_secs(30)));
        writes.retire_invalidations();
        assert!(writes.invalidating.is_empty());
        for id in ids {
            let [full, _] = b.files(id);
            if id.as_u128() <= 32 {
                assert_eq!(crate::cache::read(full).unwrap(), [2; 100]);
            } else {
                assert!(!full.exists());
            }
        }
    }

    #[test]
    fn a_refresh_before_reacquiring_an_id_bypasses_its_old_files() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(0x71a1);
        assert!(b.s.refresh(&id));
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).unwrap();
        e.cache_state = 0;
        e.data = Arc::default();
        e.info = None;
        e.complete = false;
        e.decoded = None;
        e.kept = None;
        e.failures = 0;
        TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id, e);
        b.update();
        assert_eq!(b.s.entries[&id].cache_state, 2);
        assert!(b.gone(id));
    }

    #[test]
    fn source_saves_charge_capacity_until_completion_without_blocking_removals() {
        let mut writes = CacheWrites::default();
        let bytes = Arc::new(Vec::with_capacity(4096));
        let held = crate::cache::Reservation::claim(&writes.queued, CacheWrites::LIMIT as usize - 4096, CacheWrites::LIMIT).unwrap();
        let first = writes.save(false, &bytes, None).unwrap();
        assert!(writes.save(true, &bytes, None).is_none());
        assert_eq!(Arc::strong_count(&bytes), 2);
        let id = Uuid::from_u128(17);
        let removal = writes.forget(id);
        writes.retire_invalidations();
        assert!(writes.invalidating.contains_key(&id));
        drop(first);
        assert!(writes.save(true, &bytes, None).is_some());
        drop((held, removal));
        writes.retire_invalidations();
        assert!(
            writes.invalidating.contains_key(&id),
            "a cancelled removal must not expose stale files"
        );
        assert_eq!(writes.queued.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn a_reacquired_texture_cannot_reread_a_corrupt_source_awaiting_removal() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(42);
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).unwrap();
        e.decoding = true;
        e.failures = 1;
        let record = CacheWrites::record_rejection(&b.dir, id, b"old");
        b.s.on_job(JobResult::TextureFailed {
            id,
            rejection: Some(record),
        });
        let delayed = b.s.preview_source_unnamed(&id);
        assert!(b.s.preview_source(&id).jpeg.as_os_str().is_empty());
        // Reacquired before the submission at the end of update.
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        assert!(b.s.preview_source(&id).cache_pending);
        let delayed = delayed.with_files(&b.dir, &id);
        assert!(delayed.jpeg.as_os_str().is_empty() && delayed.pack.is_none());
        // An explicit refresh still clears the original and what was made of it.
        assert!(b.s.refresh(&id));
        b.update();
        assert!(b.gone(id));
    }

    /// Of a decode that failed.
    fn rejection_of(result: &JobResult) -> Option<&RejectedSource> {
        let JobResult::TextureMade { made, .. } = result else {
            panic!("a decode")
        };
        let JobResult::TextureFailed { rejection, .. } = &**made else {
            panic!("invalid JPEG 2000")
        };
        rejection.as_ref()
    }

    #[test]
    fn a_restart_before_cleanup_cannot_replay_a_rejected_source_or_a_late_save() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        b.loaded(id);
        let late = b.s.cache_writes.save(true, &b.s.entries[&id].data, None).unwrap();
        let e = b.s.entries.get_mut(&id).unwrap();
        e.cache_state = 2;
        e.decoding = true;
        e.failures = 0;
        b.s.on_job(JobResult::TextureFailed { id, rejection: None });
        assert!(!b.dir.join(CacheWrites::REJECTED).exists(), "no disk work on the first failure");
        b.s.entries.get_mut(&id).unwrap().retry_at = None;
        b.s.update(&b.jobs, &b.fetcher, None);
        let retry = b.finished();
        assert!(rejection_of(&retry).is_some_and(|r| r.published));
        b.s.on_job(retry);
        // A save already in flight can republish the same bytes with a new salt.
        late.apply(&b.dir, &id);
        b.restart(id);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        assert!(b.s.preview_source(&id).cache_pending);
        let [full, _] = b.files(id);
        // Another instance can fix the file while this viewer stays open.
        crate::cache::write(&full, b"fresh").unwrap();
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
        b.restart(id);
        assert_eq!(crate::cache::read(b.s.preview_source(&id).jpeg).unwrap(), b"fresh");
    }

    #[test]
    fn recovery_before_a_different_viewers_queued_save_keeps_the_rejection() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let other = CacheWrites::default();
        let late = other.save(true, &Arc::new(b"stale".to_vec()), None).unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        b.restart(id);
        assert!(record.marker.path.exists());
        late.apply(&b.dir, &id);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        b.restart(id);
        assert!(record.marker.path.exists());
        crate::cache::write(&b.files(id)[0], b"fresh").unwrap();
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
    }

    #[test]
    fn a_failed_marker_retries_after_space_returns_without_holding_a_worker() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, _] = b.files(id);
        crate::cache::write(&full, b"stale").unwrap();
        let folder = b.dir.join(CacheWrites::REJECTED);
        std::fs::write(&folder, b"blocked").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        let path = record.marker.path.clone();
        let writes = &mut b.s.cache_writes;
        let first = writes.reject(id, record);
        let mut batch = Vec::new();
        let due = writes.retries[0].at;
        let duplicate = CacheWrites::record_rejection(&b.dir, id, b"stale");
        writes.reject(id, duplicate).apply(&b.dir, &id);
        assert_eq!(writes.retries.len(), 1);
        assert_eq!(writes.retries[0].at, due);
        writes.retry_publications(due, &mut batch);
        assert!(batch.is_empty(), "still in flight");
        first.apply(&b.dir, &id);
        writes.retry_publications(due - Duration::from_millis(1), &mut batch);
        assert!(batch.is_empty());
        writes.retry_publications(due, &mut batch);
        assert_eq!(batch.len(), 1);
        batch.pop().unwrap().1.apply(&b.dir, &id);
        let next = writes.retries[0].at;
        assert_eq!(next - due, 2 * HOUSEKEEPING_EVERY);
        std::fs::remove_file(&folder).unwrap();
        writes.retry_publications(next, &mut batch);
        batch.pop().unwrap().1.apply(&b.dir, &id);
        assert!(path.exists());
        writes.retry_publications(next + Duration::from_secs(60), &mut batch);
        assert!(writes.retries.is_empty() && batch.is_empty());
        b.restart(id);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty() && !b.s.cache_writes.bypass_reads);
    }

    #[test]
    fn checked_replacements_cancel_the_backoff_and_bound_each_pass() {
        let mut b = RefreshBench::new();
        let folder = b.dir.join(CacheWrites::REJECTED);
        std::fs::write(&folder, b"blocked").unwrap();
        let writes = &mut b.s.cache_writes;
        let ids = (1..=12).map(Uuid::from_u128);
        for id in ids.clone() {
            let record = CacheWrites::record_rejection(&b.dir, id, b"stale");
            writes.reject(id, record).apply(&b.dir, &id);
        }
        std::fs::remove_file(&folder).unwrap();
        let now = Instant::now() + Duration::from_secs(5);
        let mut batch = Vec::new();
        writes.retry_publications(now, &mut batch);
        assert_eq!(batch.len(), 8);
        writes.retry_publications(now, &mut batch);
        assert_eq!(batch.len(), 12, "later records get their turn before the first eight repeat");
        for id in ids {
            let full = TextureStreamer::cache_path(&b.dir, &id, true);
            crate::cache::write(&full, b"fresh").unwrap();
            writes.invalidating[&id].check_replacement(&b.dir, &id);
        }
        for (id, change) in batch.drain(..) {
            change.apply(&b.dir, &id);
        }
        for _ in 0..2 {
            writes.retry_publications(now + Duration::from_secs(70), &mut batch);
        }
        assert!(writes.retries.is_empty() && batch.is_empty());
        assert!(!folder.exists(), "an obsolete retry did not publish");
    }

    #[test]
    fn a_replaced_digest_cannot_reappear_through_a_retry_for_the_same_id() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let folder = b.dir.join(CacheWrites::REJECTED);
        std::fs::write(&folder, b"blocked").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"first");
        let first = record.marker.path.clone();
        let writes = &mut b.s.cache_writes;
        writes.reject(id, record).apply(&b.dir, &id);
        std::fs::remove_file(folder).unwrap();
        writes.forget(id).apply(&b.dir, &id);
        writes.retire_invalidations();
        let second = CacheWrites::record_rejection(&b.dir, id, b"second");
        writes.reject(id, second).apply(&b.dir, &id);
        let mut batch = Vec::new();
        writes.retry_publications(Instant::now() + Duration::from_secs(60), &mut batch);
        assert!(writes.retries.is_empty() && batch.is_empty() && !first.exists());
    }

    #[test]
    fn reclaiming_a_full_volume_only_invalidates_the_matching_open_source() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, part] = b.files(id);
        crate::cache::write(&full, b"stale").unwrap();
        crate::cache::write(&part, b"fresh").unwrap();
        let digest = Invalidation::digest(&b"stale"[..]).unwrap();
        assert!(CacheWrites::reclaim_rejected(&b.dir, &id, &digest));
        assert_eq!(crate::cache::size(&full), Some(0));
        assert_eq!(crate::cache::read(&part).unwrap(), b"fresh");
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
        crate::cache::write(&full, b"stale").unwrap();
        assert!(
            crate::cache::reclaim_if(&full, |reader| {
                crate::cache::write(&full, b"newer")?;
                Ok(Invalidation::digest(reader)? == digest)
            })
            .unwrap()
        );
        assert_eq!(crate::cache::read(&full).unwrap(), b"newer");
    }

    #[test]
    fn an_early_unheld_refresh_owns_the_recovered_marker_until_removal_succeeds() {
        for fail in [false, true] {
            let mut b = RefreshBench::new();
            let id = Uuid::new_v4();
            let [full, part] = b.files(id);
            crate::cache::write(&full, b"stale").unwrap();
            let marker = CacheWrites::record_rejection(&b.dir, id, b"stale").marker.path.clone();
            let (tx, rx) = crossbeam_channel::bounded(1);
            b.s.cache_writes.recovery = Some(rx);
            assert!(b.s.refresh(&id));
            b.update();
            assert!(full.exists() && marker.exists());
            if fail {
                std::fs::create_dir(&part).unwrap();
            }
            tx.send(CacheWrites::resume_rejections(&b.dir, None).unwrap()).unwrap();
            b.update();
            b.s.cache_writes.retire_invalidations();
            assert!(!full.exists());
            assert_eq!(marker.exists(), fail);
            assert_eq!(b.s.preview_source(&id).cache_pending, fail);
            if fail {
                std::fs::remove_dir(&part).unwrap();
                assert!(b.s.refresh(&id));
                b.update();
                assert!(!marker.exists());
            }
        }
    }

    #[test]
    fn an_older_cleanup_or_retry_cannot_remove_a_newer_publication_at_the_same_path() {
        for retry in [false, true] {
            let mut b = RefreshBench::new();
            let id = Uuid::new_v4();
            let [full, _] = b.files(id);
            crate::cache::write(&full, b"fresh").unwrap();
            let lock = retry.then(|| RejectionMarker::lock(&b.dir).unwrap());
            let first = CacheWrites::record_rejection(&b.dir, id, b"stale");
            assert_ne!(first.published, retry);
            let old = b.s.cache_writes.reject(id, first);
            drop(lock);
            let newer = CacheWrites::record_rejection(&b.dir, id, b"stale");
            let path = &newer.marker.path;
            let published = std::fs::read(path).unwrap();
            old.apply(&b.dir, &id);
            assert_eq!(std::fs::read(path).unwrap(), published);
            b.s.cache_writes.retire_invalidations();
            assert!(b.s.preview_source(&id).cache_pending);
            // The other viewer's save can land after the old cleanup.
            crate::cache::write(&full, b"stale").unwrap();
            b.restart(id);
            b.reacquire(id);
            assert!(b.s.entries[&id].data.is_empty() && path.exists());
        }
    }

    #[test]
    fn a_refresh_adopts_only_the_marker_present_before_removal() {
        for publish_during in [false, true] {
            let mut b = RefreshBench::new();
            let id = Uuid::new_v4();
            let [full, _] = b.files(id);
            crate::cache::write(&full, b"stale").unwrap();
            let first = CacheWrites::record_rejection(&b.dir, id, b"stale");
            b.s.cache_writes.reject(id, first).apply(&b.dir, &id);
            let second = CacheWrites::record_rejection(&b.dir, id, b"stale");
            let path = &second.marker.path;
            if publish_during {
                // Pause after the worker's snapshot. A concurrent publication
                // must survive this removal but not the next explicit refresh.
                let CacheChange::Forget(pending) = b.s.cache_writes.forget(id) else {
                    unreachable!()
                };
                pending.refresh_markers(&id);
                assert_eq!(
                    pending.rejections.lock().unwrap()[&second.digest].version.get(),
                    second.marker.version.get()
                );
                let newer = CacheWrites::record_rejection(&b.dir, id, b"stale");
                pending.finish(&b.dir, remove_cached(&b.dir, None, &id));
                assert_eq!(Some(&crate::cache::read_versioned(path).unwrap().1), newer.marker.version.get());
                b.s.cache_writes.retire_invalidations();
                assert!(b.s.preview_source(&id).cache_pending);
            }
            assert!(b.s.refresh(&id));
            b.update();
            b.s.cache_writes.retire_invalidations();
            assert!(!path.exists() && !full.exists() && !b.s.preview_source(&id).cache_pending);
        }
    }

    #[test]
    fn concurrent_rejections_and_legacy_duplicates_leave_one_canonical_record() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        crate::cache::write(&b.files(id)[0], b"stale").unwrap();
        let first = CacheWrites::record_rejection(&b.dir, id, b"stale");
        let canonical = first.marker.path.clone();
        let legacy = canonical.with_file_name(format!("{}.tmp", Uuid::max()));
        crate::cache::write(&legacy, &crate::cache::read(&canonical).unwrap()).unwrap();
        let a = b.s.cache_writes.reject(id, first);
        let second = CacheWrites::record_rejection(&b.dir, id, b"stale");
        assert_eq!(second.marker.path, canonical);
        let c = b.s.cache_writes.reject(id, second);
        let recovered = CacheWrites::resume_rejections(&b.dir, None).unwrap();
        a.apply(&b.dir, &id);
        c.apply(&b.dir, &id);
        assert!(recovered.contains_key(&id) && canonical.exists() && !legacy.exists());
        b.restart(id);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
    }

    #[test]
    fn guarded_wearables_verify_the_record_on_the_worker_without_exposing_exports() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::new_v4();
        CacheWrites::record_rejection(&b.dir, id, b"stale");
        b.keep(id, 16, 0, b"fresh");
        b.restart(id);
        let mut e = entry(Some(1), 100.0);
        e.kept = Some(0);
        e.info = Some(file(16));
        b.s.entries.insert(id, e);
        let coarse = b.s.bake_source(&id);
        let revision = coarse.bake_revision();
        assert_eq!(coarse.bake_image(id).unwrap().size, [8, 8]);
        b.s.entries.get_mut(&id).unwrap().decoded = Some(0);
        let full = b.s.bake_source(&id);
        assert!(full.bake_ready(id));
        assert_ne!(revision, full.bake_revision());
        let image = full.bake_image(id).unwrap();
        assert_eq!(image.size, [16, 16]);
        assert_eq!(image.rgba[3], 255);
        let export = b.s.preview_source(&id);
        assert!(export.decoded.is_none() && export.jpeg.as_os_str().is_empty() && export.pack.is_none());
        assert!(export.inspector_image(id).is_none() && b.s.readable_epoch(&id).is_none());
        let queued = b.s.bake_source(&id);
        b.s.entries.get_mut(&id).unwrap().data = Arc::new(vec![0xff, 0x4f]);
        let partial = b.s.bake_source(&id);
        assert_ne!(queued.bake_revision(), partial.bake_revision());
        assert_eq!(partial.bake_image(id).unwrap().size, [16, 16]);
        b.keep(id, 16, 0, b"stale");
        assert!(queued.bake_image(id).is_none());
        b.s.entries.get_mut(&id).unwrap().refresh = true;
        assert!(!b.s.bake_source(&id).bake_ready(id));
    }

    #[test]
    fn a_guarded_texture_keeps_the_picture_of_its_record_until_its_file_is_back() {
        for reset in [false, true] {
            let mut b = RefreshBench::with_pack();
            let (id, fresh) = (Uuid::new_v4(), textured(16));
            CacheWrites::record_rejection(&b.dir, id, b"stale");
            b.keep(id, 16, 1, &fresh);
            b.restart(id);
            let mut e = entry(Some(1), 100.0);
            (e.info, e.cache_state) = (Some(file(16)), 3);
            TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id, &mut e);
            b.s.entries.insert(id, e);
            if reset {
                b.s.gpu_reset_into(&mut Slots {
                    left: vec![30],
                    ..Default::default()
                });
            }
            // (made again only if the card lost it)
            assert_eq!(b.shows(id), if reset { vec![(1, true)] } else { vec![] });
            assert_eq!(b.s.entries[&id].cache_state, 2, "its file is not there");
            crate::cache::write(&b.files(id)[0], &fresh).unwrap();
            b.range_error(id);
            assert!(b.s.entries.get_mut(&id).unwrap().retry_at.take().is_some());
            assert_eq!(b.shows(id), [(0, false)]);
        }
    }

    #[test]
    fn a_verified_record_survives_without_its_file_but_a_rejected_one_cannot_return() {
        for restarted in [false, true] {
            let mut b = RefreshBench::with_pack();
            let id = Uuid::new_v4();
            let [full, _] = b.files(id);
            let rejection = CacheWrites::record_rejection(&b.dir, id, b"stale");
            b.keep(id, 16, 1, b"fresh");
            b.restart(id);
            let pending = &b.s.cache_writes.invalidating[&id];
            assert!(b.cache().usable(id, &pending.recovered).is_some());
            assert!(!full.exists() && rejection.marker.path.exists());
            crate::cache::write(&full, b"fresh").unwrap();
            b.keep(id, 16, 1, b"stale");
            if restarted {
                b.restart(id);
            } else {
                b.s.cache_writes.reject(id, rejection).apply(&b.dir, &id);
                b.s.cache_writes.retire_invalidations();
            }
            assert!(b.cache().kept(id).is_none() && !b.s.preview_source(&id).cache_pending);
            b.reacquire(id);
            assert_eq!(&**b.s.entries[&id].data, b"fresh");
        }
    }

    #[test]
    fn the_cache_lane_retries_an_unpublished_rejection_before_restart() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, _] = b.files(id);
        crate::cache::write(&full, b"stale").unwrap();
        let folder = b.dir.join(CacheWrites::REJECTED);
        std::fs::write(&folder, b"blocked").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        assert!(!record.published);
        let retry = b.s.cache_writes.reject(id, record);
        std::fs::remove_file(&folder).unwrap();
        std::fs::create_dir(&folder).unwrap();
        assert!(crate::cache::pending_files(&b.dir, CacheWrites::REJECTED).unwrap().is_empty());
        retry.apply(&b.dir, &id);
        b.restart(id);
        assert!(!b.s.cache_writes.bypass_reads);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        assert_eq!(crate::cache::read(&full).unwrap(), b"stale");
    }

    #[test]
    fn only_the_accepted_partial_source_gets_lru_credit() {
        use std::{fs, time::SystemTime};
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, part] = b.files(id);
        for (path, bytes) in [(&full, b"stale"), (&part, b"fresh")] {
            crate::cache::write(path, bytes).unwrap();
            fs::File::options()
                .append(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(3600))
                .unwrap();
        }
        let modified = |path: &PathBuf| fs::metadata(path).unwrap().modified().unwrap();
        let before = (modified(&full), modified(&part));
        let _record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        b.restart(id);
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
        assert_eq!(modified(&full), before.0);
        assert!(modified(&part) > before.1);
    }

    #[test]
    fn recovery_preserves_a_replacement_from_another_viewer_even_at_the_same_length() {
        let mut b = RefreshBench::new();
        for complete in [true, false] {
            let id = Uuid::new_v4();
            let source = TextureStreamer::cache_path(&b.dir, &id, complete);
            crate::cache::write(&source, b"stale").unwrap();
            let record = CacheWrites::record_rejection(&b.dir, id, b"stale").marker.path.clone();
            b.restart(id);
            assert!(b.s.preview_source(&id).cache_pending && record.exists());
            crate::cache::write(&source, b"fresh").unwrap();
            b.restart(id);
            assert!(!b.s.preview_source(&id).cache_pending && !record.exists());
            assert_eq!(crate::cache::read(&source).unwrap(), b"fresh");
        }
    }

    #[test]
    fn eviction_of_a_valid_full_file_cannot_expose_a_rejected_partial_file() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, part] = b.files(id);
        crate::cache::write(&part, b"stale").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale").marker.path.clone();
        crate::cache::write(&full, b"fresh").unwrap();
        b.restart(id);
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
        assert!(record.exists());
        crate::cache::remove(&full).unwrap();
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        assert!(record.exists());
    }

    #[test]
    fn repeated_rejections_keep_one_record_per_digest_across_a_restart() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        crate::cache::write(&b.files(id)[0], b"bad").unwrap();
        for _ in 0..4 {
            let record = CacheWrites::record_rejection(&b.dir, id, b"bad");
            b.s.cache_writes.reject(id, record).apply(&b.dir, &id);
            assert_eq!(crate::cache::files(&b.dir, CacheWrites::REJECTED, "tmp").len(), 1);
        }
        let _interrupted = CacheWrites::record_rejection(&b.dir, id, b"bad");
        b.restart(id);
        assert_eq!(crate::cache::files(&b.dir, CacheWrites::REJECTED, "tmp").len(), 1);
        assert!(b.s.preview_source(&id).cache_pending);
    }

    #[test]
    fn a_partial_replacement_can_lift_the_guard_without_a_full_download() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [_, part] = b.files(id);
        crate::cache::write(&part, b"stale").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale").marker.path.clone();
        b.restart(id);
        for bytes in [b"stale", b"fresh"] {
            let mut writes = Vec::new();
            let bytes_of = Arc::new(bytes.to_vec());
            assert!(b.s.cache_writes.save_source(id, false, &bytes_of, None, &mut writes));
            for (key, change) in writes {
                change.apply(&b.dir, &key);
            }
            b.s.cache_writes.retire_invalidations();
            assert_eq!(record.exists(), bytes == b"stale");
            assert_eq!(b.s.preview_source(&id).cache_pending, bytes == b"stale");
        }
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"fresh");
    }

    #[test]
    fn a_failed_removal_and_an_older_completion_cannot_clear_a_new_rejection() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, part] = b.files(id);
        let record = CacheWrites::record_rejection(&b.dir, id, b"late");
        let first = b.s.cache_writes.reject(id, record);
        let second = b.s.cache_writes.forget(id);
        first.apply(&b.dir, &id);
        crate::cache::write(&full, b"late").unwrap();
        std::fs::create_dir(&part).unwrap();
        second.apply(&b.dir, &id);
        assert!(!full.exists());
        b.s.cache_writes.retire_invalidations();
        assert!(b.s.preview_source(&id).cache_pending);
        crate::cache::write(&full, b"late").unwrap();
        std::fs::remove_dir(&part).unwrap();
        b.restart(id);
        assert!(b.s.preview_source(&id).cache_pending);
        assert!(b.s.refresh(&id));
        b.update();
        b.restart(id);
        assert!(!b.s.preview_source(&id).cache_pending);
    }

    #[test]
    fn a_failed_rejection_record_still_protects_the_current_session_and_a_later_replacement() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        b.loaded(id);
        let [full, _] = b.files(id);
        std::fs::write(b.dir.join(CacheWrites::REJECTED), b"not a directory").unwrap();
        let record = CacheWrites::record_rejection(&b.dir, id, b"old");
        assert!(!record.published);
        b.s.on_job(JobResult::TextureFailed {
            id,
            rejection: Some(record),
        });
        assert!(b.s.preview_source(&id).cache_pending);
        crate::cache::write(&full, b"replacement").unwrap();
        b.update();
        assert_eq!(crate::cache::read(&full).unwrap(), b"replacement");
        b.reacquire(id);
        assert_eq!(&**b.s.entries[&id].data, b"replacement");
    }

    #[test]
    fn interrupted_recovery_bypasses_disk_without_blocking_a_fresh_download() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::new_v4();
        let [full, _] = b.files(id);
        crate::cache::write(&full, b"stale").unwrap();
        // Simulate a worker which could not enumerate the pending records.
        std::fs::write(b.dir.join(CacheWrites::REJECTED), b"not a directory").unwrap();
        b.restart(id);
        assert!(b.s.cache_writes.bypass_reads);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        assert_eq!(b.s.cache_counts(), [0, 0, 0]);
        let preview = b.s.preview_source(&id);
        assert!(preview.cache_pending && preview.jpeg.as_os_str().is_empty() && preview.pack.is_none());
        b.s.by_fetch_key.insert(1, id);
        b.s.on_fetch(FetchResult {
            key: 1,
            status: 200,
            offset: 0,
            complete: true,
            total: None,
            data: Ok(b"fresh".to_vec()),
            cancelled: false,
        });
        assert_eq!(&**b.s.preview_source(&id).bytes, b"fresh");
        assert!(b.s.readable_epoch(&id).is_some());
    }

    #[test]
    fn a_rejection_during_refresh_waits_for_the_original_removal_without_repeating_it() {
        let mut b = RefreshBench::new();
        for fail in [false, true] {
            let id = Uuid::new_v4();
            let [full, part] = b.files(id);
            if fail {
                std::fs::create_dir(&part).unwrap();
            }
            let writes = &mut b.s.cache_writes;
            let refresh = writes.forget(id);
            let check = writes.reject(id, CacheWrites::record_rejection(&b.dir, id, b"stale"));
            assert!(writes.invalidating[&id].refreshing());
            refresh.apply(&b.dir, &id);
            crate::cache::write(&full, b"fresh").unwrap();
            check.apply(&b.dir, &id);
            writes.retire_invalidations();
            assert_eq!(crate::cache::read(&full).unwrap(), b"fresh");
            assert_eq!(writes.invalidating.contains_key(&id), fail);
            if fail {
                assert!(writes.invalidating[&id].refreshing());
            }
        }
    }

    #[test]
    fn a_network_retry_can_find_a_late_replacement_after_a_guarded_miss() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let [full, _] = b.files(id);
        crate::cache::write(&full, b"stale").unwrap();
        let _record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        b.restart(id);
        b.reacquire(id);
        assert!(b.s.entries[&id].data.is_empty());
        b.range_error(id);
        crate::cache::write(&full, b"fresh").unwrap();
        let e = b.s.entries.get_mut(&id).unwrap();
        assert_eq!(e.cache_state, 0);
        assert!(e.retry_at.take().is_some());
        b.s.update(&b.jobs, &b.fetcher, None);
        let read = b.finished();
        b.s.on_job(read);
        let e = &b.s.entries[&id];
        assert_eq!(&**e.data, b"fresh");
        assert!(e.last_error.is_none() && e.failures == 0 && !e.gone);
    }

    #[test]
    fn a_range_error_before_the_first_decode_cannot_confirm_a_rejection() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        let mut e = entry(None, 200.0);
        e.info = Some(file(1024));
        e.data = Arc::new(vec![0; INITIAL_BYTES]);
        assert!(e.holds_first_pixels(TextureStreamer::bytes_needed(&e)));
        b.s.entries.insert(id, e);
        b.range_error(id);
        for retry in [false, true] {
            assert!(b.s.entries.get_mut(&id).unwrap().retry_at.take().is_some());
            b.s.update(&b.jobs, &b.fetcher, None);
            let result = b.finished();
            assert_eq!(rejection_of(&result).is_some(), retry);
            b.s.on_job(result);
            assert_eq!(b.dir.join(CacheWrites::REJECTED).exists(), retry);
            assert_eq!(b.s.entries[&id].data.is_empty(), retry);
        }
    }

    #[test]
    fn new_bytes_reset_the_decode_retry_even_when_the_older_job_finishes_later() {
        let mut b = RefreshBench::new();
        for (status, offset, bytes, changed) in [
            (200, 0, vec![4, 5, 6], true),
            (206, 2, vec![3, 4], true),
            (206, 2, vec![3], false),
            (416, 3, vec![], false),
        ] {
            for in_flight in [false, true] {
                let id = Uuid::new_v4();
                let mut e = entry(None, 200.0);
                e.data = Arc::new(vec![1, 2, 3]);
                e.decoding = true;
                b.s.entries.insert(id, e);
                if !in_flight {
                    b.s.on_job(JobResult::TextureFailed { id, rejection: None });
                    assert!(b.s.entries[&id].retry_at.is_some());
                }
                b.s.by_fetch_key.insert(1, id);
                b.s.on_fetch(FetchResult {
                    key: 1,
                    status,
                    offset,
                    complete: true,
                    total: None,
                    data: Ok(bytes.clone()),
                    cancelled: false,
                });
                if in_flight {
                    b.s.on_job(JobResult::TextureFailed { id, rejection: None });
                }
                let e = &b.s.entries[&id];
                assert_eq!(e.decode_attempt == DecodeAttempt::First, changed);
                if changed {
                    assert!(e.failures == 0 && e.retry_at.is_none());
                }
            }
        }
    }

    /// A file the server sends damaged is downloaded twice, then waits like
    /// a missing one, each later download too; one cut by the network is not
    /// taken for damaged, and a decode that succeeds starts the count again.
    #[test]
    fn a_texture_that_never_decodes_is_given_up_as_missing() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(17);
        b.s.entries.insert(id, entry(None, 200.0));
        let round = |b: &mut RefreshBench, cut: bool| {
            b.s.by_fetch_key.insert(1, id);
            b.s.on_fetch(FetchResult {
                key: 1,
                status: 200,
                offset: 0,
                complete: true,
                total: None,
                data: Ok(vec![1, 2, 3]),
                cancelled: false,
            });
            assert!(!b.s.entries[&id].gone && b.s.entries[&id].failures == 0);
            if cut {
                b.s.entries.get_mut(&id).unwrap().last_error = Some("cut".into());
            }
            b.s.on_job(JobResult::TextureFailed { id, rejection: None });
            let record = CacheWrites::record_rejection(&b.dir, id, &[1, 2, 3]);
            b.s.on_job(JobResult::TextureFailed {
                id,
                rejection: Some(record),
            });
            let e = &b.s.entries[&id];
            assert!(e.data.is_empty());
            let waits = e.retry_at.is_some_and(|t| t > Instant::now() + Duration::from_secs(500));
            assert_eq!(waits, e.gone);
            e.gone
        };
        assert!(!round(&mut b, true), "cut by the network");
        assert!(!round(&mut b, false), "downloaded once more");
        assert!(b.s.unavailable.is_empty());
        assert!(round(&mut b, false));
        assert!(b.s.is_unavailable(&id) && b.s.unavailable == [id]);
        assert!(round(&mut b, false), "once each ten minutes from then on");
        let made = |from| JobResult::Texture {
            id,
            discard: 0,
            from,
            mips: Vec::new(),
            staged: None,
            alpha: AlphaKind::Opaque,
            alpha_channel: false,
            pick_mask: None,
            sculpt: None,
        };
        b.s.on_job(made(600));
        assert!(round(&mut b, false), "a part of it decoded, not its rest");
        b.s.on_job(made(FINISHED));
        assert!(!round(&mut b, false), "it decoded since");
    }

    /// The start of a file that does not decode proves nothing: the whole
    /// file is asked for next. Nor is a texture already shown coarser given
    /// up for its finer levels.
    #[test]
    fn a_partial_texture_that_does_not_decode_is_asked_whole() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(18);
        b.s.entries.insert(id, entry(None, 200.0));
        assert!(TextureStreamer::bytes_needed(&b.s.entries[&id]) < usize::MAX);
        let reject = |b: &mut RefreshBench, complete: bool| {
            let e = b.s.entries.get_mut(&id).unwrap();
            e.data = Arc::new(vec![1, 2, 3]);
            e.complete = complete;
            let record = CacheWrites::record_rejection(&b.dir, id, &[1, 2, 3]);
            b.s.on_job(JobResult::TextureFailed {
                id,
                rejection: Some(record),
            });
        };
        for _ in 0..3 {
            reject(&mut b, false);
            let e = &b.s.entries[&id];
            assert!(e.rejected == 1 && !e.gone);
            assert_eq!(TextureStreamer::bytes_needed(e), usize::MAX);
        }
        b.s.entries.get_mut(&id).unwrap().decoded = Some(3);
        reject(&mut b, true);
        let e = &b.s.entries[&id];
        // it stays shown, nothing waits for more of it, and a sculpt made of
        // it gets its placeholder
        assert!(e.gone && !e.unavailable() && e.sharp() && !e.grows());
        assert!(e.retry_at.is_some_and(|t| t > Instant::now() + Duration::from_secs(500)));
        assert!(b.s.sculpt_unavailable(&id) && !b.s.is_unavailable(&id) && b.s.unavailable.is_empty());
        // used again after its eviction, its start is asked for at once
        let mut shown = entry(Some(3), 200.0);
        (shown.gone, shown.rejected, shown.retry_at) = (true, 2, e.retry_at);
        let evicted = Uuid::from_u128(19);
        b.s.entries.insert(evicted, shown);
        b.s.evict(&mut Slots::default(), vec![evicted]);
        assert!(b.s.evicted_gone.is_empty());
        b.s.entries.get_mut(&id).unwrap().decoded = None;
        reject(&mut b, true);
        assert!(b.s.entries[&id].gone && b.s.is_unavailable(&id));
    }

    #[test]
    fn a_range_error_during_the_first_decode_cannot_confirm_a_rejection() {
        let mut b = RefreshBench::new();
        let id = Uuid::new_v4();
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).unwrap();
        e.failures = 1;
        e.decoding = true;
        b.s.on_job(JobResult::TextureFailed { id, rejection: None });
        assert_eq!(b.s.entries[&id].failures, 2);
        assert!(!b.s.entries[&id].data.is_empty());
        assert!(!b.s.preview_source(&id).cache_pending);
        assert!(b.s.forgotten.is_empty());
    }

    #[test]
    fn a_failed_removal_stays_invalid_until_a_later_refresh_succeeds() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(17);
        let [full, part] = b.files(id);
        std::fs::create_dir(&part).unwrap();
        crate::cache::write(&full, b"old").unwrap();
        let writes = &mut b.s.cache_writes;
        writes.forget(id).apply(&b.dir, &id);
        writes.retire_invalidations();
        assert!(writes.invalidating.contains_key(&id));
        assert!(!full.exists());
        std::fs::remove_dir(&part).unwrap();
        let first = writes.forget(id);
        let second = writes.forget(id);
        first.apply(&b.dir, &id);
        writes.retire_invalidations();
        assert!(writes.invalidating.contains_key(&id));
        second.apply(&b.dir, &id);
        writes.retire_invalidations();
        assert!(writes.invalidating.is_empty());
    }

    #[test]
    fn a_failed_full_publication_preserves_the_partial_texture() {
        let b = RefreshBench::with_pack();
        let id = Uuid::from_u128(17);
        let [full, partial] = b.files(id);
        let large = Arc::new(vec![2; (1 << 20) + 37]);
        let save = |complete| {
            let data = if complete { large.clone() } else { Arc::new(vec![1; 16]) };
            b.s.cache_writes.save(complete, &data, None).unwrap().apply(&b.dir, &id);
        };
        save(false);
        std::fs::create_dir(&full).unwrap();
        save(true);
        assert_eq!(crate::cache::read(&partial).unwrap(), [1; 16]);
        std::fs::remove_dir(&full).unwrap();
        save(true);
        assert_eq!(crate::cache::read(&full).unwrap(), *large);
        assert!(!partial.exists());
        b.keep(id, 16, 0, &large);
        assert!(remove_source(&b.dir, &id));
        assert!(!full.exists() && b.cache().kept(id).is_some());
    }

    #[test]
    fn a_host_bake_is_not_fetched_over_http() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x2860);
        let mut e = entry(None, 100.0);
        e.source = TexSource::Host {
            region: 42,
            avatar: Uuid::from_u128(0xB0),
        };
        e.host_retry = true;
        e.want = 3;
        e.cache_state = 2;
        e.queued = true;
        b.s.entries.insert(id, e);
        b.s.todo.push(id);
        b.s.update(&b.jobs, &b.fetcher, Some("https://assets.example/"));
        let e = &b.s.entries[&id];
        assert_eq!(e.fetch_key, 0);
        assert!(b.s.by_fetch_key.is_empty());
        assert!(!e.fetching);
        let wants = b.s.take_host_wants().expect("a host bake is asked of its simulator");
        assert_eq!(wants.len(), 1);
        assert_eq!(wants[0].region, 42);
        assert_eq!(wants[0].image, id);
        assert!(wants[0].bake);
        // a new entry asks afresh once, then no more
        assert!(wants[0].fresh);
        assert_eq!(wants[0].priority, b.s.entries[&id].px_now());
        b.s.update(&b.jobs, &b.fetcher, Some("https://assets.example/"));
        let next = b.s.take_host_wants().expect("still wanted");
        assert!(!next[0].fresh);
        // the whole file, whatever level the view wants: a simulator stops at
        // the level asked and the bytes are decoded only once complete
        assert_eq!(wants[0].discard, 0);
        let generation = wants[0].generation;
        b.s.note_host_image(id, 42, generation - 1, None);
        assert!(!b.s.entries[&id].gone, "an older request's reply is ignored");
        b.s.note_host_image(id, 43, generation, None);
        assert!(!b.s.entries[&id].gone, "another region's reply is ignored");
        b.s.note_host_image(id, 42, generation, None);
        let e = &b.s.entries[&id];
        assert!(e.gone);
        assert!(e.retry_at.is_none());
        b.s.update(&b.jobs, &b.fetcher, Some("https://assets.example/"));
        let again = b.s.take_host_wants().unwrap_or_default();
        assert!(again.is_empty());
        assert_eq!(b.s.entries[&id].fetch_key, 0);
        assert!(b.s.refresh(&id));
        b.s.update(&b.jobs, &b.fetcher, Some("https://assets.example/"));
        let refreshed = b.s.take_host_wants().expect("refresh asks again");
        assert!(refreshed[0].fresh);
        assert!(refreshed[0].generation > generation);
        assert!(b.s.host_bakes.contains(&id), "invalidation re-registers the host bake");
    }

    fn host(avatar: u128) -> TexSource {
        TexSource::Host {
            region: 42,
            avatar: Uuid::from_u128(avatar),
        }
    }

    #[test]
    fn our_own_host_bakes_are_urgent_and_sent_at_the_boosted_priority() {
        let mut b = RefreshBench::new();
        let me = Uuid::from_u128(0xA1);
        b.s.set_agent(&me);
        assert!(own_bake(&b.s.own_bakes, b.s.own_agent, &host(0xA1)));
        assert!(!own_bake(&b.s.own_bakes, b.s.own_agent, &host(0xB2)));
        assert!(!own_bake("", Uuid::nil(), &host(0)));
        let id = Uuid::from_u128(0x2861);
        let e = Entry {
            source: host(0xA1),
            urgent: true,
            want: 3,
            cache_state: 2,
            queued: true,
            ..entry(None, 100.0)
        };
        b.s.entries.insert(id, e);
        b.s.todo.push(id);
        b.s.update(&b.jobs, &b.fetcher, Some("https://assets.example/"));
        let wants = b.s.take_host_wants().expect("our bake is asked of the simulator");
        assert_eq!(wants[0].priority, OWN_HOST_BAKE_PRIORITY);
    }

    #[test]
    fn a_paused_window_lowers_host_bakes_like_the_other_bakes() {
        let reduced = |paused: bool| {
            let bake = Entry {
                source: TexSource::Bake { url: String::new() },
                ..entry(Some(0), 20.0)
            };
            let host_bake = Entry {
                source: host(0xB2),
                ..entry(Some(0), 20.0)
            };
            let mut s = pressed(1, vec![(1, bake), (2, host_bake)]);
            if paused {
                s.background.update(Instant::now(), false, false, true);
                assert!(s.background.paused());
            }
            s.recompute_wants();
            let mut ids: Vec<u128> = s.reductions.iter().map(|r| r.id.as_u128()).collect();
            ids.sort_unstable();
            ids
        };
        // left alone under pressure, as the boosted textures
        assert!(reduced(false).is_empty());
        // paused behind, the bakes go, from the simulator as from the service
        assert_eq!(reduced(true), vec![1, 2]);
    }

    #[test]
    fn a_texture_that_becomes_a_host_bake_forgets_its_http_state() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let me = Uuid::from_u128(0xA1);
        s.set_agent(&me);
        let id = Uuid::from_u128(0x2862);
        let e = Entry {
            gone: true,
            failures: 2,
            retry_at: Some(Instant::now() + Duration::from_secs(600)),
            last_error: Some("status 404".into()),
            fetching: true,
            fetch_key: 77,
            ..entry(None, 100.0)
        };
        s.entries.insert(id, e);
        s.by_fetch_key.insert(77, id);
        assert!(s.acquire_known(&mut Slots::default(), id, &host(0xA1), ReadAs::Color).is_some());
        let e = &s.entries[&id];
        assert_eq!(e.source, host(0xA1));
        assert!(!e.gone && e.failures == 0 && e.retry_at.is_none() && e.last_error.is_none());
        assert!(!e.fetching && e.fetch_key == 0);
        assert!(e.urgent, "our own bake");
        assert!(e.host_retry);
        // its HTTP download is dropped, and its answer, if it comes, ignored
        assert!(s.by_fetch_key.is_empty());
        assert_eq!(s.dropped, vec![77]);
    }

    #[test]
    fn a_missing_host_bake_is_asked_again_once_acquired_afresh() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(0x2863);
        let missing = |refs: u32| Entry {
            source: host(0xB2),
            gone: true,
            failures: 1,
            refs,
            ..entry(None, 100.0)
        };
        // still held (the avatar built again, an appearance applied): asked
        // again too, as getBakedTextureImage clears the missing flag on each
        // setTETexture, whoever holds the texture
        s.entries.insert(id, missing(1));
        assert!(s.acquire_known(&mut Slots::default(), id, &host(0xB2), ReadAs::Color).is_some());
        assert!(!s.entries[&id].gone && s.entries[&id].host_retry);
        // nothing held it any more: asked again
        s.entries.insert(id, missing(0));
        assert!(s.acquire_known(&mut Slots::default(), id, &host(0xB2), ReadAs::Color).is_some());
        let e = &s.entries[&id];
        assert!(!e.gone && e.failures == 0 && e.host_retry);
        // its avatar's region changed: asked of the new one
        s.entries.insert(id, missing(1));
        let moved = TexSource::Host {
            region: 43,
            avatar: Uuid::from_u128(0xB2),
        };
        assert!(s.acquire_known(&mut Slots::default(), id, &moved, ReadAs::Color).is_some());
        let e = &s.entries[&id];
        assert!(!e.gone && e.source == moved);
    }

    /// The region is on another circuit: what the first one did not have is
    /// asked again, once, and only for the want it answered.
    #[test]
    fn a_missing_host_bake_is_reopened_for_its_own_want_only() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(0x2865);
        let missing = Entry {
            source: host(0xB2),
            host_generation: 4,
            gone: true,
            failures: 1,
            refs: 1,
            ..entry(None, 100.0)
        };
        s.entries.insert(id, missing);
        s.reopen_host_image(id, 43, 4);
        s.reopen_host_image(id, 42, 3);
        assert!(s.entries[&id].gone, "another region's, or an older want's");
        s.reopen_host_image(id, 42, 4);
        let e = &s.entries[&id];
        assert!(!e.gone && e.failures == 0 && e.host_retry);
    }

    /// The whole file arrived while a part of it, read from the cache, was
    /// decoding: that decode's failure does not hold the file back.
    #[test]
    fn a_host_bake_is_not_delayed_by_the_failure_of_an_older_decode() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(0x2866);
        let partial = Entry {
            source: host(0xB2),
            decoding: true,
            data: Arc::new(vec![1; 10]),
            refs: 1,
            ..entry(None, 100.0)
        };
        s.entries.insert(id, partial);
        s.decodes = 1;
        s.note_host_image(id, 42, 0, Some(vec![2; 20]));
        s.on_job(JobResult::TextureFailed { id, rejection: None });
        let e = &s.entries[&id];
        assert!(e.complete && e.failures == 0 && e.retry_at.is_none());
    }

    /// A shown bake whose file was left to the disk is no longer visited; if
    /// a finer level is wanted and the disk has it no more, it is asked for
    /// and follows its avatar again.
    #[test]
    fn a_host_bake_asked_again_after_its_file_was_let_go_follows_its_avatar() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x2868);
        let mut e = Entry {
            source: host(0xB2),
            want: 2,
            ..entry(Some(2), 100.0)
        };
        e.complete = true;
        e.data = Arc::new(vec![1; 10]);
        drop(e.let_go(Some(2)));
        assert!(!e.complete);
        b.s.entries.insert(id, e);
        b.s.host_bakes.insert(id);
        b.s.retarget_host_bakes(|_| Some(42));
        assert!(b.s.host_bakes.is_empty());
        let e = b.s.entries.get_mut(&id).unwrap();
        (e.want, e.cache_state, e.queued) = (0, 2, true);
        b.s.todo.push(id);
        b.s.update(&b.jobs, &b.fetcher, None);
        let wants = b.s.take_host_wants().expect("the finer level");
        assert_eq!((wants[0].region, wants[0].discard), (42, 0));
        b.s.retarget_host_bakes(|_| Some(43));
        assert!(b.s.host_bakes.contains(&id));
        assert!(matches!(b.s.entries[&id].source, TexSource::Host { region: 43, .. }));
    }

    /// A part of a bake from the disk, enough for now, whose simulator does
    /// not have the bake: the avatar's next region is asked once a finer level
    /// is wanted.
    #[test]
    fn a_missing_host_bake_shown_in_part_still_follows_its_avatar() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x286A);
        let e = Entry {
            source: host(0xB2),
            want: 2,
            cache_state: 2,
            ..entry(Some(2), 100.0)
        };
        b.s.entries.insert(id, e);
        b.s.host_bakes.insert(id);
        let (region, generation) = match &b.s.entries[&id] {
            Entry {
                source: TexSource::Host { region, .. },
                host_generation,
                ..
            } => (*region, *host_generation),
            _ => unreachable!(),
        };
        // coarse enough: left, then the answer comes
        b.s.retarget_host_bakes(|_| Some(region));
        assert!(b.s.host_bakes.is_empty());
        b.s.host_image_told(HostImage {
            id,
            region,
            generation,
            answer: HostAnswer::Missing,
        });
        b.s.retarget_host_bakes(|_| Some(region));
        assert!(b.s.entries[&id].gone && b.s.host_bakes.contains(&id));
        b.s.retarget_host_bakes(|_| Some(region + 1));
        assert!(!b.s.entries[&id].gone);
        let e = b.s.entries.get_mut(&id).unwrap();
        (e.want, e.queued) = (0, true);
        b.s.todo.push(id);
        b.s.update(&b.jobs, &b.fetcher, None);
        let wants = b.s.take_host_wants().expect("asked of the new region");
        assert_eq!((wants[0].region, wants[0].discard), (region + 1, 0));
    }

    /// Its transfer goes on while a part of its file, from the disk, is
    /// decoded or waits to be tried again: left out of one frame's wants, it
    /// would start again from nothing. It ends once nothing finer is needed.
    #[test]
    fn a_host_bake_is_still_asked_for_while_a_part_of_it_decodes() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x2869);
        let e = Entry {
            source: host(0xB2),
            want: 1,
            cache_state: 2,
            queued: true,
            ..entry(None, 100.0)
        };
        b.s.entries.insert(id, e);
        b.s.todo.push(id);
        let wants = |b: &mut RefreshBench| {
            b.s.retarget_host_bakes(|_| Some(42));
            b.s.update(&b.jobs, &b.fetcher, None);
            b.s.take_host_wants().unwrap_or_default()
        };
        let first = wants(&mut b);
        assert_eq!(first.len(), 1);
        b.s.entries.get_mut(&id).unwrap().decoding = true;
        let decoding = wants(&mut b);
        assert_eq!((decoding.len(), decoding[0].generation), (1, first[0].generation));
        assert!(!decoding[0].fresh);
        let e = b.s.entries.get_mut(&id).unwrap();
        (e.decoding, e.retry_at) = (false, Some(Instant::now() + Duration::from_secs(60)));
        assert_eq!(wants(&mut b).len(), 1, "waiting to be tried again");
        // all of it asked for (an export), a level of it shown: still followed
        let e = b.s.entries.get_mut(&id).unwrap();
        (e.decoded, e.made_from, e.original, e.decoding) = (Some(1), FINISHED, true, true);
        assert_eq!(wants(&mut b).len(), 1);
        let e = b.s.entries.get_mut(&id).unwrap();
        (e.original, e.decoding) = (false, false);
        assert!(wants(&mut b).is_empty(), "shown as finely as wanted");
        assert!(!b.s.entries[&id].host_asked);
    }

    /// A bake asked again on its region's new circuit may be missing there
    /// too, in the same frame: the last word counts.
    #[test]
    fn what_is_said_of_a_host_bake_is_taken_in_its_order() {
        let id = Uuid::from_u128(0x286A);
        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (region, generation) = (42, 4);
        world.apply(aurora_net::NetEvent::HostImageReopened { id, region, generation });
        world.apply(aurora_net::NetEvent::HostImage {
            id,
            region,
            generation,
            bytes: None,
        });
        let mut s = TextureStreamer::new(PathBuf::new());
        let missing = Entry {
            source: host(0xB2),
            host_generation: generation,
            gone: true,
            failures: 1,
            refs: 1,
            ..entry(None, 100.0)
        };
        s.entries.insert(id, missing);
        for told in world.take_host_images() {
            s.host_image_told(told);
        }
        assert!(s.entries[&id].gone);
    }

    /// An answer that was already here when its entry was evicted, or
    /// refreshed, is not taken for that of the next request.
    #[test]
    fn a_host_bake_never_takes_the_answer_to_an_older_request() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(0x286B);
        let ask = |s: &mut TextureStreamer| {
            let e = s.entries.get_mut(&id).expect("entry");
            (e.host_asked, e.want, e.refs) = (true, 0, 1);
            e.host_want(id).expect("asked for").generation
        };
        s.acquire_in(&mut Slots::default(), id, host(0xB2));
        let evicted = ask(&mut s);
        s.entries.remove(&id);
        s.acquire_in(&mut Slots::default(), id, host(0xB2));
        let refreshed = ask(&mut s);
        s.note_host_image(id, 42, evicted, None);
        assert!(!s.entries[&id].gone, "the evicted entry's answer");
        drop(s.entries.get_mut(&id).expect("entry").forget(1));
        s.note_host_image(id, 42, refreshed, Some(vec![1; 20]));
        assert!(!s.entries[&id].complete, "the answer of before the refresh");
        let now = ask(&mut s);
        s.note_host_image(id, 42, now, None);
        assert!(s.entries[&id].gone, "its own answer");
    }

    /// An asset server's 404 kept from an evicted entry does not mark the
    /// same bake missing at its simulator.
    #[test]
    fn a_new_host_bake_does_not_take_an_evicted_404() {
        for (source, gone) in [(TexSource::Asset, true), (host(0xB2), false)] {
            let mut s = TextureStreamer::new(PathBuf::new());
            let id = Uuid::from_u128(0x2867);
            s.evicted_gone.insert(id, Instant::now() + Duration::from_secs(600));
            s.acquire_in(&mut Slots::default(), id, source);
            assert_eq!(s.entries[&id].gone, gone);
            assert!(s.evicted_gone.is_empty());
        }
    }

    /// A bake still in flight follows its avatar to another simulator with
    /// no rebuild of its faces (a rebake held back behind the shown one): it
    /// is asked there, even after the old region said it had none.
    #[test]
    fn an_unfinished_host_bake_follows_its_avatar_without_a_rebuild() {
        let mut s = TextureStreamer::new(PathBuf::new());
        let id = Uuid::from_u128(0x2864);
        let avatar = Uuid::from_u128(0xB2);
        s.entries.insert(
            id,
            Entry {
                source: host(0xB2),
                gone: true,
                failures: 1,
                refs: 1,
                ..entry(None, 100.0)
            },
        );
        s.host_bakes.insert(id);
        let TexSource::Host { region: before, .. } = s.entries[&id].source else {
            unreachable!()
        };
        // same region: nothing changes
        s.retarget_host_bakes(|_| Some(before));
        assert!(s.entries[&id].gone);
        // its avatar crossed: asked of the new region, its failures forgotten
        s.retarget_host_bakes(|a| (*a == avatar).then_some(before + 1));
        let e = &s.entries[&id];
        assert_eq!(
            e.source,
            TexSource::Host {
                region: before + 1,
                avatar
            }
        );
        assert!(!e.gone && e.failures == 0);
        // an unknown region (the avatar out of view) keeps the last one
        s.retarget_host_bakes(|_| None);
        assert_eq!(
            s.entries[&id].source,
            TexSource::Host {
                region: before + 1,
                avatar
            }
        );
        // finished: no longer visited
        s.entries.get_mut(&id).unwrap().complete = true;
        s.retarget_host_bakes(|_| Some(before + 2));
        assert!(!s.host_bakes.contains(&id));
        assert_eq!(
            s.entries[&id].source,
            TexSource::Host {
                region: before + 1,
                avatar
            }
        );
    }

    #[test]
    fn a_refresh_forgets_the_texture_and_its_files() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(0x7e57);
        b.loaded(id);
        assert!(b.s.refresh(&id));
        b.update();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && !e.complete && e.info.is_none());
        // shown again from what is downloaded, not read from the disk
        assert_eq!((e.decoded, e.cache_state, e.kept), (None, 2, None));
        assert_eq!((e.failures, e.epoch, e.refresh), (0, 1, false));
        // the slot still holds the texels until the new ones come
        assert_eq!(e.slot, 9);
        assert!(b.gone(id));
    }

    /// The next grid reads its own store, and the files of the one left stay
    /// in theirs (#7068).
    #[test]
    fn another_grid_forgets_the_texture_but_leaves_its_files() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e59);
        b.loaded(id);
        b.s.evicted_gone
            .insert(Uuid::from_u128(1), Instant::now() + Duration::from_secs(600));
        b.s.entries.get_mut(&id).expect("entry").source = TexSource::Bake {
            url: "https://bakes.example/texture/a/head/b".into(),
        };
        let next = b.dir.join("grids").join("b");
        b.s.change_grid(next.clone(), &b.jobs);
        assert_eq!(b.s.entries[&id].source, TexSource::Asset, "never asked of the grid left");
        assert_eq!(b.s.readable_epoch(&id), None, "nothing of it is given meanwhile");
        b.update();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && !e.complete && !e.refresh && !e.other_grid);
        // (read from the new store: `update` has just asked for it)
        assert_eq!((e.decoded, e.cache_state, e.epoch), (None, 1, 1));
        assert!(b.s.evicted_gone.is_empty(), "missing there, perhaps not here");
        assert!(b.s.forgotten.is_empty());
        assert!(b.files(id).iter().all(|f| f.exists()));
        assert!(b.s.cache_dir().starts_with(&next));
    }

    /// A host bake is asked of a simulator of the grid left: no longer, and
    /// a late answer of that one is ignored.
    #[test]
    fn another_grid_asks_no_simulator_of_the_one_left() {
        let mut b = RefreshBench::new();
        let me = Uuid::from_u128(0xA1);
        b.s.set_agent(&me);
        let id = Uuid::from_u128(0x2864);
        b.s.entries.insert(id, entry(None, 100.0));
        assert!(b.s.acquire_known(&mut Slots::default(), id, &host(0xA1), ReadAs::Color).is_some());
        assert!(b.s.host_bakes.contains(&id) && b.s.entries[&id].urgent);
        let TexSource::Host { region, .. } = b.s.entries[&id].source else {
            panic!("a host bake");
        };
        let generation = b.s.entries[&id].host_generation;
        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        assert_eq!(b.s.entries[&id].source, TexSource::Asset);
        assert!(b.s.host_bakes.is_empty() && !b.s.entries[&id].urgent);
        b.s.note_host_image(id, region, generation, Some(vec![1; 64]));
        assert!(b.s.entries[&id].data.is_empty(), "an answer of the grid left");
        b.update();
        assert!(b.s.host_bakes.is_empty() && !b.s.entries[&id].host_asked);
    }

    /// One pack has the textures of every grid (#7068).
    #[test]
    fn another_grid_never_reads_the_record_of_the_one_left() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(0x7e63);
        b.loaded(id);
        let there = |b: &RefreshBench| {
            let pack = b.s.cache_writes.pack.as_ref().expect("a pack");
            (
                texture_pack::find(pack, &id, &[]).is_some(),
                texture_pack::file(pack, &id).is_some(),
            )
        };
        assert_eq!(there(&b), (true, true));
        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        assert_eq!(there(&b), (false, false));
        b.update();
        assert_eq!((b.s.entries[&id].kept, b.s.entries[&id].decoded), (None, None));
        // a refresh there takes nothing of the first one's
        assert!(b.s.refresh(&id));
        b.update();
        b.s.change_grid(b.dir.clone(), &b.jobs);
        assert_eq!(there(&b), (true, true));
    }

    /// To another grid and back while the first visit's save still waits:
    /// what is removed since goes after it, on the same queue.
    #[test]
    fn the_writes_of_a_grid_stay_in_order_across_a_visit_elsewhere() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e62);
        // (an even last byte: the first queue, however many workers)
        let lane = |s: &TextureStreamer| s.cache_writes.lanes[0].clone();
        // (a write under way, which never ends)
        let first = lane(&b.s);
        first.lock().unwrap().running = true;
        let mut writes = Vec::new();
        assert!(b.s.cache_writes.save_source(id, true, &Arc::new(vec![1; 100]), None, &mut writes));
        b.s.cache_writes.queue(&b.jobs, &b.dir, writes);

        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        assert!(!Arc::ptr_eq(&lane(&b.s), &first), "the other grid does not wait for it");
        b.s.change_grid(b.dir.clone(), &b.jobs);
        assert!(b.s.refresh(&id));
        let forgotten = std::mem::take(&mut b.s.forgotten);
        b.s.cache_writes.queue(&b.jobs, &b.dir, forgotten);
        let waiting = first.lock().unwrap();
        let order: Vec<_> = waiting.batches.iter().flatten().map(|(id, change)| (*id, change)).collect();
        assert!(
            matches!(order[..], [(a, CacheChange::Save(..)), (b, CacheChange::Forget(..))] if a == id && b == id),
            "{} waiting",
            order.len()
        );
    }

    /// The slot is handed out again for the same id: it must not show the
    /// other grid's pixels, whether or not this one ever gives any.
    #[test]
    fn another_grid_never_shows_the_pixels_of_the_one_left() {
        let mut b = RefreshBench::new();
        let mut table = Slots {
            left: vec![42, 41, 40],
            ..Default::default()
        };
        let ids = [0x7e60, 0x7e61].map(Uuid::from_u128);
        let slots = ids.map(|id| b.s.acquire_in(&mut table, id, TexSource::Asset));
        let normal = b.s.reserve_legacy_bump(&mut table, ids[0], 9).expect("normal");
        let normal_slot = b.s.entries[&normal].slot;
        for id in [ids[0], ids[1], normal] {
            let e = b.s.entries.get_mut(&id).expect("entry");
            (e.decoded, e.gpu_size, e.alpha) = (Some(0), (64, 64), AlphaKind::Blend);
            table.own_texels.push(e.slot);
        }
        let epoch = b.s.entries[&normal].epoch;
        // the first is let go by the logout, the second stays in use
        b.s.release(&ids[0]);
        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        assert_ne!(b.s.entries[&normal].epoch, epoch, "a normal on its way is of the grid left");
        b.s.clear_grid_left_in(&mut table);
        table.loading.sort_unstable();
        let mut all = [slots[0], slots[1], normal_slot];
        all.sort_unstable();
        assert_eq!(table.loading, all);
        assert!(table.own_texels.is_empty());
        assert_eq!(
            b.s.acquire_in(&mut table, ids[0], TexSource::Asset),
            slots[0],
            "the same slot, shown as loading"
        );
        for id in [ids[0], ids[1], normal] {
            let e = &b.s.entries[&id];
            assert_eq!((e.decoded, e.gpu_size, e.alpha), (None, (0, 0), AlphaKind::Opaque));
        }
        // once only: what this grid uploads stays
        b.s.clear_grid_left_in(&mut table);
        assert_eq!(table.loading.len(), 3);
    }

    #[test]
    fn another_grid_never_takes_the_sculpt_map_of_the_one_left() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e5b);
        b.loaded(id);
        b.s.test_sculpt_map(id);
        let map = b.s.sculpt_map(&id).expect("map");
        // decoded for the grid left, done after the change
        b.s.entries.get_mut(&id).expect("entry").decoding = true;
        b.s.waiting_reads.push(WaitingReads {
            queue: Default::default(),
            age: 0,
        });
        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        assert!(b.s.sculpt_map(&id).is_none());
        assert!(b.s.waiting_reads.is_empty(), "no read of this grid joins those of the other");
        let pixels = vec![(1, 1, vec![255; 4])];
        let late = texture_result(id, 0, pixels, (AlphaKind::Opaque, false), Some(map), None);
        b.s.on_job(late);
        assert!(b.s.sculpt_map(&id).is_none());
        // (nor its first bytes)
        b.s.test_sculpt_part(id);
        assert!(b.s.sculpt_part(&id).is_none());
        b.update();
        let e = &b.s.entries[&id];
        assert!(!e.other_grid && e.sculpt.is_none() && e.data.is_empty());
    }

    /// The workers outlive a change of grid.
    #[test]
    fn a_file_that_cannot_be_decoded_is_rejected_in_the_store_of_its_grid() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e64);
        b.loaded(id);
        b.update();
        assert!(b.s.shop.is_some(), "made on the first grid");
        let next = b.dir.join("grids").join("b");
        b.s.change_grid(next.clone(), &b.jobs);
        b.update();
        // the bytes of this grid fail twice
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).expect("entry");
        // (its file is read: what comes back is the decode)
        (e.cache_state, e.decoding, e.failures) = (2, true, 0);
        b.s.on_job(JobResult::TextureFailed { id, rejection: None });
        b.s.entries.get_mut(&id).expect("entry").retry_at = None;
        b.s.update(&b.jobs, &b.fetcher, None);
        let retry = b.finished();
        let record = rejection_of(&retry).expect("a second failure");
        assert!(record.published && record.marker.path.starts_with(&next));
        assert!(!b.dir.join(CacheWrites::REJECTED).exists(), "nothing for the grid left");
    }

    #[test]
    fn a_file_rejected_for_the_grid_left_is_not_rejected_for_this_one() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e5c);
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).expect("entry");
        e.decoding = true;
        e.failures = 0;
        let record = CacheWrites::record_rejection(&b.dir, id, b"stale");
        b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
        b.s.on_job(JobResult::TextureFailed {
            id,
            rejection: Some(record),
        });
        assert!(b.s.forgotten.is_empty() && !b.s.cache_writes.invalidating.contains_key(&id));
        let e = &b.s.entries[&id];
        assert!(!e.decoding && e.failures == 0 && e.retry_at.is_none());
    }

    /// "Refresh textures" around a change of grid still removes the files of
    /// the grid it was asked on, and those only.
    #[test]
    fn a_refresh_asked_around_a_change_of_grid_keeps_its_store() {
        for before in [true, false] {
            let mut b = RefreshBench::new();
            let id = Uuid::from_u128(0x7e5d);
            b.loaded(id);
            // under way: neither the refresh nor the change can end yet
            b.s.entries.get_mut(&id).expect("entry").decoding = true;
            if before {
                assert!(b.s.refresh(&id));
            }
            b.s.change_grid(b.dir.join("grids").join("b"), &b.jobs);
            if !before {
                assert!(b.s.refresh(&id));
            }
            assert_eq!(b.s.forgotten.len(), usize::from(!before));
            assert_eq!(b.s.cache_writes.invalidating.contains_key(&id), !before);
            let until = Instant::now() + Duration::from_secs(10);
            while b.jobs.pending() > 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(b.files(id).iter().all(|f| f.exists() != before));
        }
    }

    #[test]
    fn another_grid_never_stores_the_last_download_of_the_one_left() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e5a);
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).expect("entry");
        e.fetching = true;
        e.fetch_key = 78;
        b.s.by_fetch_key.insert(78, id);
        let next = b.dir.join("grids").join("b");
        b.s.change_grid(next.clone(), &b.jobs);
        assert_eq!(b.s.dropped, [78], "cancelled");
        // sent already, it ends all the same
        b.s.on_fetch(FetchResult {
            key: 78,
            status: 200,
            complete: true,
            offset: 0,
            total: None,
            data: Ok(vec![4, 5, 6, 7]),
            cancelled: false,
        });
        b.update();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && !e.dirty_cache);
        assert_eq!(std::fs::read_dir(next.join("tex")).expect("folder").count(), 0);
    }

    #[test]
    fn a_refresh_withholds_the_old_level_until_a_source_is_readable() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::new_v4();
        b.loaded(id);
        b.s.entries.get_mut(&id).unwrap().decoded = Some(0);
        assert_eq!(b.s.preview_source(&id).decoded, Some(0));
        assert_eq!(b.s.readable_epoch(&id), Some(0));
        assert!(b.s.refresh(&id));
        assert_eq!(b.s.readable_epoch(&id), None);
        let waiting = b.s.preview_source_unnamed(&id);
        assert!(waiting.cache_pending && waiting.bytes.is_empty());
        assert!(waiting.decoded.is_none() && !waiting.bake_ready(id));

        // Disk removal is still pending. A cache-only level is unusable,
        // but fresh data in memory can already supply bakes and exports.
        let _pending = b.s.cache_writes.invalidate(id, HashMap::new());
        let e = b.s.entries.get_mut(&id).unwrap();
        e.refresh = false;
        e.data = Arc::default();
        e.epoch = 1;
        assert_eq!(b.s.readable_epoch(&id), None);
        assert!(b.s.preview_source(&id).decoded.is_none());
        b.s.entries.get_mut(&id).unwrap().data = Arc::new(vec![4, 5, 6]);
        assert_eq!(b.s.readable_epoch(&id), Some(1));
        let fresh = b.s.preview_source(&id);
        assert!(fresh.cache_pending && fresh.bake_ready(id));
        assert_eq!(fresh.decoded, Some(0));
        assert_eq!(&fresh.bytes[..], &[4, 5, 6]);
        assert!(fresh.jpeg.as_os_str().is_empty() && fresh.pack.is_none());
    }

    #[test]
    fn a_refresh_waits_for_the_download_under_way() {
        let mut b = RefreshBench::with_pack();
        let id = Uuid::from_u128(0x7e58);
        b.loaded(id);
        let e = b.s.entries.get_mut(&id).expect("entry");
        e.fetching = true;
        e.fetch_key = 77;
        b.s.by_fetch_key.insert(77, id);
        assert!(b.s.refresh(&id));
        b.update();
        // nothing forgotten while the reply may still bring old bytes
        assert_eq!(b.s.entries[&id].data.len(), 3);
        let source = b.s.preview_source(&id);
        assert!(source.cache_pending && source.bytes.is_empty());
        assert!(source.decoded.is_none() && !source.bake_ready(id));
        assert!(source.jpeg.as_os_str().is_empty() && source.pack.is_none());
        assert!(b.files(id).iter().all(|f| f.exists()) && b.cache().kept(id).is_some());
        b.s.on_fetch(FetchResult {
            key: 77,
            status: 200,
            complete: true,
            total: None,
            offset: 0,
            data: Ok(vec![4, 5, 6, 7]),
            cancelled: false,
        });
        b.update();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty());
        assert_eq!(e.epoch, 1);
        assert!(b.gone(id));
    }

    #[test]
    fn only_streamed_textures_are_refreshed() {
        let mut b = RefreshBench::with_pack();
        assert!(!b.s.refresh(&Uuid::nil()));
        assert!(!b.s.refresh(&aurora_prim::te::BLANK_TEXTURE));
        // the flat normal map, the viewer's own, bends nothing
        let flat = aurora_prim::te::BLANK_NORMAL;
        assert!(!b.s.refresh(&flat));
        assert_eq!(reserved_slot(&flat), Some(aurora_render::textures::FLAT_NORMAL));
        assert_eq!(reserved_preview(&flat), Some([128, 128, 255, 255]));
        assert!(b.s.is_ready(&flat), "still water stays still, without waiting for a download");
        assert!(!b.s.is_ready(&Uuid::from_u128(77)));
        assert!(!b.s.refresh(&aurora_prim::te::TRANSPARENT_TEXTURE));
        assert!(!b.s.refresh(&aurora_prim::te::WATER_EXCLUSION_TEXTURE));
        // the invisible bake is never downloaded, so never refreshed either
        assert!(!b.s.refresh(&super::super::avatar::IMG_INVISIBLE));
        assert!(b.s.entries.is_empty());
        // IMG_DEFAULT is painted locally (llviewertexture.cpp), so a refresh
        // neither downloads it nor drops a cache file for it.
        let grey = aurora_prim::te::IMG_DEFAULT;
        assert_eq!(reserved_slot(&grey), Some(aurora_render::textures::MISSING));
        assert!(!b.s.refresh(&grey));
        assert!(b.s.forgotten.is_empty() && b.s.todo.is_empty() && !b.s.entries.contains_key(&grey));
        assert!(b.s.is_settled(&grey));
        let source = PreviewSource {
            local: None,
            bytes: Arc::default(),
            whole: false,
            jpeg: PathBuf::new(),
            pack: None,
            decoded: None,
            size: None,
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        assert!(source.clone().bake_ready(grey));
        let baked = source.clone().bake_image(grey).expect("built-in grey");
        assert_eq!(baked.size, [1, 1]);
        assert_eq!(baked.rgba.as_ref(), &[0x7f, 0x7f, 0x7f, 0xff]);
        assert_eq!(source.image(grey).expect("built-in grey").rgba.as_ref(), &[0x7f, 0x7f, 0x7f, 0xff]);
        assert_eq!(b.s.describe(&grey), "built-in grey, never downloaded");
        // a texture not held: only its files go
        let id = Uuid::from_u128(0x7e59);
        for file in b.files(id) {
            std::fs::write(file, b"old").expect("cache file");
        }
        b.keep(id, 16, 0, b"old");
        assert!(b.s.refresh(&id));
        b.update();
        assert!(!b.s.entries.contains_key(&id));
        assert!(b.gone(id));
    }

    #[test]
    fn an_unused_texture_is_forgotten_but_not_downloaded() {
        let mut b = RefreshBench::new();
        let id = Uuid::from_u128(0x7e5a);
        b.loaded(id);
        b.s.entries.get_mut(&id).expect("entry").refs = 0;
        assert!(b.s.refresh(&id));
        b.update();
        let e = &b.s.entries[&id];
        assert!(e.data.is_empty() && !e.fetching);
        assert!(!e.has_work());
    }
}
#[cfg(test)]
mod legacy_bump_cache_tests {
    use super::*;

    #[test]
    fn brightness_and_darkness_can_use_sources_with_only_a_record() {
        let id = Uuid::new_v4();
        let cache = texture_pack::Bench::new();
        let pixels = [25, 100, 200].repeat(16 * 16);
        let file = aurora_assets::j2k::encode_texture_j2k(16, 16, 3, &pixels, true).expect("fixture file");
        cache.keep(id, &file, 0, false);
        let source = PreviewSource {
            local: None,
            bytes: Arc::new(Vec::new()),
            whole: false,
            jpeg: PathBuf::new(),
            pack: Some(cache.textures()),
            decoded: Some(0),
            size: Some((16, 16)),
            cache_pending: false,
            procedural: false,
            missing: Default::default(),
        };
        assert!(source.clone().bake_image(id).is_some(), "existing resident source works");
        assert!(source.clone().standard_bump_image(id, 9).is_some(), "standard source works");
        let result = source.clone().bake_image(id).and_then(|pixels| legacy_bump_image(pixels, 1));
        let dark = source.bake_image(id).and_then(|pixels| legacy_bump_image(pixels, 2));
        assert!(result.is_some(), "brightness/darkness worker must also read the record");
        assert!(dark.is_some());
        assert!(result.unwrap().rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }
}

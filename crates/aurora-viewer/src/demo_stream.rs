//! AURORA_DEMO_STREAM=<n>[,<wave>]: streaming hitch test. As when arriving
//! in a busy region or turning the camera toward a full shop, `n` textured
//! objects keep arriving in waves (`wave` every 250 ms; 100 by default,
//! ~400 a second as measured on Agni; `wave` = `n` sends everything at
//! once, as a teleport arrival), each with its own texture and its own
//! shape. Each texture is
//! decoded on the background pool at a quarter of its size right after
//! its object arrives, then at full size 1.5 s later (a discard upgrade),
//! and goes through the real path from there: finished job, upload queue,
//! texture pages. The sizes are those of a grid region (mostly 512 and
//! 1024, a few small ones, one not a power of two), so the uploads weigh
//! what they weigh on the grid. The log tells when everything is loaded
//! (`demo stream: fully loaded`), to check that smoothing the uploads does
//! not slow loading down.
//!
//! With `,leave` after the counts, the region is then left as by a
//! teleport: a second after the loading, every object is removed at once
//! and its texture, now holding downloaded data of the size of its J2C
//! file, is no longer used; two seconds later they are all due for
//! eviction (`demo stream: textures evicted`).
//!
//! With `,j2k=<folder>` after the counts, the textures are the `.j2c` files
//! of that folder (cycled if there are fewer than objects; plain files, or in
//! a development build also a store's `tex`, as for `AURORA_DEMO_ARRIVAL`)
//! instead of drawn checkers: each file is handed to the streamer
//! as a disk cache hit, when it looks for the JPEG 2000 data and has
//! none, and goes through the real path from the JPEG 2000 decode on, at
//! the level its size on screen asks for. This is the return to a region
//! already in the cache; the streamer's `texture load:` line gives what it
//! cost. Run twice, the second run makes the textures from the records that
//! the first one left in the demo's store and asks for almost no file.
//!
//! With `,net=<ms>` after `j2k=`, the files are downloaded instead: a local
//! asset server (demo_asset_server.rs) answers each request after `ms`
//! milliseconds, the round trip to a distant grid, and the textures go
//! through the whole path of a region seen for the first time — first
//! range, more ranges, decodes. Their ids change at each run, so the disk
//! cache never holds them. The log tells when half, nine tenths and all of
//! the textures showed their first pixels (`demo stream: … shown after`),
//! then when nothing is left to download or decode. With `,bw=<Mb/s>` too,
//! the replies share that many megabits a second, in turns of 16 KB.
//!
//! With `,size=<m>`, the objects are that large instead of half a metre,
//! spaced accordingly: their textures cover more of the screen and ask for
//! finer levels, as the walls and floors of a region do.

use super::{HANDLE, height, prim, shape, te};
use crate::scene::jobs::{AlphaKind, JobResult, Jobs};
use crate::scene::textures::{DemoSource, TexSource, TextureStreamer, texture_result};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use aurora_render::{Renderer, StagingPool};
use glam::{Quat, Vec3};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Default objects per wave, and time between waves.
const WAVE: u32 = 100;
const WAVE_EVERY: Duration = Duration::from_millis(250);
/// First wave once the loading fade is over: not before this frame, nor
/// before this long after the scenario was first driven (at several
/// hundred frames a second, frame 300 comes while the loading screen still
/// covers the view).
const FIRST_FRAME: u64 = 300;
const FIRST_AFTER: Duration = Duration::from_secs(4);
/// Full resolution this long after the quarter-size level.
const UPGRADE_AFTER: Duration = Duration::from_millis(1500);
/// Local ids of the objects (apart from the other demo objects).
const FIRST_LOCAL_ID: u32 = 80_000;

/// Level-0 sizes, cycled: what a busy grid region holds.
const SIZES: [(u32, u32); 8] = [
    (1024, 1024),
    (512, 512),
    (512, 512),
    (256, 256),
    (1024, 512),
    (512, 256),
    (128, 128),
    (384, 384),
];

/// The region is left this long after it is loaded (`,leave`), and its
/// textures are evicted this long after that.
const LEAVE_AFTER: Duration = Duration::from_secs(1);
const EVICT_AFTER: Duration = Duration::from_secs(2);

/// Object count, objects per wave and whether the region is left at the
/// end, from the variable's value (2000 objects for a count that is not a
/// number, 100 per wave by default).
fn parse(value: &str) -> (u32, u32, bool) {
    let leave = value.split(',').any(|p| p.trim() == "leave");
    let mut parts = value
        .split(',')
        .filter(|p| p.trim() != "leave")
        .map(|p| p.trim().parse::<u32>().ok());
    let n = parts.next().flatten().unwrap_or(2000).clamp(1, 20_000);
    let wave = parts.next().flatten().unwrap_or(WAVE).clamp(1, n);
    (n, wave, leave)
}

/// `j2k=<folder>` in the variable's value: the `.j2c` files of the folder,
/// in name order (none: the option is ignored, with a line in the log).
fn j2k_files(value: &str) -> Option<Arc<Vec<PathBuf>>> {
    let folder = value.split(',').find_map(|p| p.trim().strip_prefix("j2k="))?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| log::warn!("demo stream: j2k folder: {e}"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "j2c") && super::source::usable(p))
        .collect();
    files.sort();
    if files.is_empty() {
        log::warn!("demo stream: no .j2c file in the j2k folder");
        return None;
    }
    log::info!("demo stream: textures from {} J2C files", files.len());
    Some(Arc::new(files))
}

/// `net=<ms>` in the variable's value: the round trip of the local asset
/// server the files are downloaded from.
fn net_delay(value: &str) -> Option<Duration> {
    let ms = value.split(',').find_map(|p| p.trim().strip_prefix("net="))?;
    ms.trim().parse().ok().map(Duration::from_millis)
}

/// `bw=<Mb/s>`: what the server's replies share.
fn bandwidth(value: &str) -> Option<f64> {
    let mbps = value.split(',').find_map(|p| p.trim().strip_prefix("bw="))?;
    mbps.trim().parse().ok().filter(|m: &f64| *m > 0.0)
}

/// Size of the objects without `size=`, and the room each one takes for
/// one metre of its size.
const OBJECT_SIZE: f32 = 0.5;
const SPACING: f32 = 1.6;

/// `size=<m>` in the variable's value: the size of the objects.
fn object_size(value: &str) -> f32 {
    value
        .split(',')
        .find_map(|p| p.trim().strip_prefix("size=")?.trim().parse::<f32>().ok())
        .filter(|s| s.is_finite())
        .map_or(OBJECT_SIZE, |s| s.clamp(0.1, 16.0))
}

/// Bytes of downloaded data held by texture `i` once loaded: about what
/// its J2C file weighs on the grid (2 bits a pixel).
fn data_len(i: u32) -> usize {
    let (w, h) = SIZES[i as usize % SIZES.len()];
    (w * h / 4) as usize
}

const TEXTURE_IDS: u128 = 0xDE57_4EA0_0000_0000_0000_0000_0000_0000;

/// Part of the texture ids proper to this run (`net=`: textures the disk
/// cache has never seen); 0 otherwise, the ids of every run.
static RUN: AtomicU32 = AtomicU32::new(0);

fn run_ids() -> u128 {
    TEXTURE_IDS | (RUN.load(Ordering::Relaxed) as u128) << 32
}

pub fn texture(i: u32) -> Uuid {
    Uuid::from_u128(run_ids() | i as u128)
}

/// The scenario's texture number of `id`, if it is one of them.
fn texture_index(id: &Uuid) -> Option<u32> {
    let n = id.as_u128();
    (n & !(u32::MAX as u128) == run_ids()).then_some(n as u32)
}

/// The scenario's textures for the streamer, when it wants one finer than
/// it is: only under a forced memory budget (AURORA_TEXTURE_BUDGET_MB),
/// where they are lowered and must be able to load again. Without it the
/// scenario alone decides what is decoded, as before.
fn source() -> Option<DemoSource> {
    crate::scene::texture_budget::forced_target().map(|_| DemoSource {
        has: |id| texture_index(id).is_some(),
        texels: |id, discard| texture_index(id).map_or(Vec::new(), |i| texture_mips(i, discard as u32)),
    })
}

/// Mip chain of texture `i` at a discard level, down to 1×1: an 8 × 8
/// checker of a color proper to the texture and its inverse, drawn at each
/// level (the same picture at every level and discard, so a level shown in
/// the wrong place, or a missing one, is visible).
pub fn texture_mips(i: u32, discard: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let (w, h) = SIZES[i as usize % SIZES.len()];
    let base = [(i * 73 % 256) as u8, (i * 151 % 256) as u8, (i * 29 % 256) as u8];
    let inverse = base.map(|v| 255 - v);
    let mut out = Vec::new();
    let mut level = discard;
    loop {
        let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
        let mut px = Vec::with_capacity((lw * lh * 4) as usize);
        for y in 0..lh {
            let row = y * 8 / lh;
            for x in 0..lw {
                let c = if (x * 8 / lw + row) % 2 == 0 { base } else { inverse };
                px.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        out.push((lw, lh, px));
        if lw == 1 && lh == 1 {
            break;
        }
        level += 1;
    }
    out
}

/// Objects `first..first + count` of `n`: a square field east of the plaza,
/// facing the start position. Shapes cycle through cylinders, spheres and
/// tori with a hollow proper to each object, so each one has its own
/// geometry to build and upload, as the varied prims of a shop.
fn wave_events(n: u32, first: u32, count: u32, size: f32) -> Vec<NetEvent> {
    let side = (n as f32).sqrt().ceil().max(1.0) as u32;
    let step = size * SPACING;
    let objects = (first..first + count)
        .map(|i| {
            let (x, y) = (
                146.0 + (i / side) as f32 * step,
                126.0 + ((i % side) as f32 - side as f32 * 0.5) * step,
            );
            let hollow = (i * 37 % 450) as u16 * 100;
            let volume = match i % 3 {
                0 => shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, hollow, 0),
                1 => shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, hollow, 0),
                _ => shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE, 50, hollow, 0),
            };
            let mut t = (*te([1.0; 4], 0, false, 0.0)).clone();
            for f in &mut t.faces {
                f.texture = texture(i);
            }
            prim(
                FIRST_LOCAL_ID + i,
                Vec3::new(x, y, height(x, y) + size * 0.5),
                Quat::IDENTITY,
                Vec3::splat(size),
                volume,
                Arc::new(t),
                ExtraParams::default(),
                "",
            )
        })
        .collect();
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Decodes of textures at a discard level, on the background pool: they
/// come back as finished jobs, staged like JPEG 2000 decodes.
fn spawn_decodes(jobs: &Jobs, pool: Option<Arc<StagingPool>>, textures: Vec<u32>, discard: u8) {
    jobs.spawn_many(textures, move |i| {
        texture_result(
            texture(i),
            discard,
            texture_mips(i, discard as u32),
            (AlphaKind::Opaque, false),
            None,
            pool.as_deref(),
        )
    });
}

/// Asked again after this long if the data still has not come.
const FEED_AGAIN: Duration = Duration::from_secs(2);

/// `j2k=<folder>`: the J2C file of each texture, read on the background
/// pool and handed over as a disk cache hit. The streamer decodes it at the
/// level its size on screen asks for, as a texture of the grid.
fn spawn_cache_hits(jobs: &Jobs, files: Arc<Vec<PathBuf>>, textures: Vec<u32>) {
    jobs.spawn_many(textures, move |i| JobResult::TextureCache {
        id: texture(i),
        data: super::source::read(&files[i as usize % files.len()]).ok(),
        complete: true,
    });
}

/// The scenario, driven once a frame.
pub struct StreamDemo {
    n: u32,
    wave: u32,
    next: u32,
    /// First call of `tick`.
    armed: Option<Instant>,
    started: Option<Instant>,
    last_wave: Option<Instant>,
    upgrades: VecDeque<(Instant, u32)>,
    loaded_logged: bool,
    /// `,leave`: the region is left once loaded.
    leave: bool,
    loaded_at: Option<Instant>,
    /// Textures given their downloaded data so far.
    with_data: u32,
    left_at: Option<Instant>,
    evicted_logged: bool,
    /// `,j2k=<folder>`: the files the textures are decoded from.
    j2k: Option<Arc<Vec<PathBuf>>>,
    /// When each texture was last given its file.
    fed: Vec<Option<Instant>>,
    /// `,net=<ms>`: the files are downloaded from the local asset server,
    /// which answers after this long.
    net: Option<Duration>,
    /// `,bw=<Mb/s>`: what its replies share.
    mbps: Option<f64>,
    /// Shares of the textures shown that the log has told (`SHOWN_STEPS`).
    shown_told: usize,
    /// `,size=<m>`: size of the objects.
    size: f32,
    /// Nothing was under way at the previous look.
    idle_before: bool,
    /// A GPU recovery happened since the last `tick` ([`Self::gpu_reset`]).
    gpu_lost: bool,
    /// Texture writes were refused their staging buffer since the last
    /// `tick` ([`Self::textures_lost`]).
    refused: bool,
    /// Since this GPU recovery (or refusal), textures of the lost device are
    /// not shown again yet: the scenario keeps feeding them after its
    /// loading too.
    recovering: Option<Instant>,
    /// What `recovering` follows, for the log.
    recovering_from: &'static str,
}

/// Shares of the textures showing their first pixels the log tells, in
/// tenths (`net=`).
const SHOWN_STEPS: [u32; 3] = [5, 9, 10];

/// What brought textures back to decode, for the log.
const GPU_RECOVERY: &str = "GPU recovery";
const STAGING_REFUSED: &str = "staging refusal";

/// Texture `i` is used and shows nothing yet (after `,leave`, the textures
/// nothing uses any more are not brought back).
fn lost_on_the_gpu(textures: &TextureStreamer, i: u32) -> bool {
    textures.is_wanted(&texture(i)) && textures.decoded_level(&texture(i)).is_none()
}

impl StreamDemo {
    pub fn from_env() -> Option<Self> {
        std::env::var("AURORA_DEMO_STREAM").ok().map(|value| Self::from_value(&value))
    }

    fn from_value(value: &str) -> Self {
        let (n, wave, leave) = parse(value);
        let j2k = j2k_files(value);
        let net = net_delay(value).filter(|_| j2k.is_some());
        if net.is_some() {
            // (never 0: the ids of the runs without `net=`)
            let nanos = std::time::UNIX_EPOCH.elapsed().map_or(1, |t| t.subsec_nanos());
            RUN.store(nanos.max(1), Ordering::Relaxed);
        }
        StreamDemo {
            j2k,
            net,
            mbps: bandwidth(value),
            shown_told: 0,
            size: object_size(value),
            idle_before: false,
            fed: vec![None; n as usize],
            n,
            wave,
            next: 0,
            armed: None,
            started: None,
            last_wave: None,
            upgrades: VecDeque::new(),
            loaded_logged: false,
            leave,
            loaded_at: None,
            with_data: 0,
            left_at: None,
            evicted_logged: false,
            gpu_lost: false,
            refused: false,
            recovering: None,
            recovering_from: GPU_RECOVERY,
        }
    }

    /// The GPU device was lost and the scene moved to a new one
    /// (app/gpu_recovery.rs). The streamer keeps every texture and loads it
    /// again from the data it holds, but the scenario's checkers arrive
    /// decoded, without data: only the scenario can bring them back, at the
    /// next `tick`, as on their arrival.
    pub fn gpu_reset(&mut self) {
        self.gpu_lost = true;
    }

    /// Video memory refused the staging of texture writes and the streamer
    /// was asked to send them again (app/lost_textures.rs): its own data
    /// brings back the others, but the checkers arrive decoded, without
    /// data, so they are decoded again here at the next `tick`, as after a
    /// GPU recovery.
    pub fn textures_lost(&mut self) {
        self.refused = true;
    }

    /// After a GPU recovery: the textures the new device lacks, decoded
    /// again (a quarter of their size, then full size, as on arrival).
    /// With `j2k=`, the streamer looks for their data again and the files
    /// are given at once where it finds none; with `net=`, it downloads
    /// them again from the local server by itself.
    fn give_again(&mut self, textures: &TextureStreamer, jobs: &Jobs, now: Instant, from: &'static str) {
        let lost: Vec<u32> = (0..self.next).filter(|&i| lost_on_the_gpu(textures, i)).collect();
        // (a refusal of other textures than these is not logged here)
        if lost.is_empty() && from == STAGING_REFUSED {
            return;
        }
        log::info!("demo stream: {from}, {} textures to show again", lost.len());
        if lost.is_empty() {
            return;
        }
        self.recovering = Some(now);
        self.recovering_from = from;
        if self.j2k.is_some() {
            for &i in &lost {
                self.fed[i as usize] = None;
            }
        } else {
            self.upgrades.extend(lost.iter().map(|&i| (now + UPGRADE_AFTER, i)));
            spawn_decodes(jobs, textures.staging.clone(), lost, 2);
        }
    }

    /// Every texture shows again after the recovery: the end is logged.
    fn recovery_over(&mut self, textures: &TextureStreamer, now: Instant) {
        let Some(since) = self.recovering else {
            return;
        };
        if (0..self.next).any(|i| lost_on_the_gpu(textures, i)) {
            return;
        }
        self.recovering = None;
        log::info!(
            "demo stream: textures shown again {:.2} s after the {}",
            now.duration_since(since).as_secs_f32(),
            self.recovering_from
        );
    }

    /// `,leave`: the objects removed and their textures released a second
    /// after the loading, then the wait for their eviction.
    fn leave_region(&mut self, frame: u64, world: &mut crate::world::World, textures: &mut TextureStreamer) {
        let now = Instant::now();
        let Some(loaded_at) = self.loaded_at else {
            return;
        };
        let Some(left_at) = self.left_at else {
            // what a downloaded texture keeps in memory, a few per frame
            // (so that the scenario's own work does not show as a hitch)
            for i in self.with_data..(self.with_data + 64).min(self.n) {
                textures.demo_attach_data(&texture(i), vec![0x5A; data_len(i)]);
            }
            self.with_data = (self.with_data + 64).min(self.n);
            if self.with_data < self.n || now.duration_since(loaded_at) < LEAVE_AFTER {
                return;
            }
            self.left_at = Some(now);
            textures.evict_after = EVICT_AFTER;
            for i in 0..self.n {
                textures.release(&texture(i));
            }
            world.apply(NetEvent::ObjectsKilled {
                handle: HANDLE,
                local_ids: (0..self.n).map(|i| FIRST_LOCAL_ID + i).collect(),
            });
            log::info!("demo stream: region left ({} objects removed, their textures unused)", self.n);
            return;
        };
        if !self.evicted_logged && frame.is_multiple_of(10) && !(0..self.n).any(|i| textures.is_wanted(&texture(i))) {
            self.evicted_logged = true;
            log::info!(
                "demo stream: textures evicted {:.2} s after the region was left ({} textures)",
                now.duration_since(left_at).as_secs_f32(),
                self.n
            );
        }
    }

    pub fn tick(
        &mut self,
        frame: u64,
        world: &mut crate::world::World,
        textures: &mut TextureStreamer,
        renderer: &mut Renderer,
        jobs: &Jobs,
        geom_pending: usize,
    ) {
        let armed = *self.armed.get_or_insert_with(|| {
            textures.demo_source = source();
            if let (Some(delay), Some(files)) = (self.net, &self.j2k) {
                let link = super::asset_server::Link::new(delay, self.mbps);
                match super::asset_server::start(files.clone(), link, texture_index) {
                    Ok(url) => {
                        log::info!(
                            "demo stream: textures downloaded from a local server, {} ms a request",
                            delay.as_millis()
                        );
                        let mut caps = world.main().map(|r| (*r.caps).clone()).unwrap_or_default();
                        caps.insert("ViewerAsset".to_owned(), url);
                        world.apply(NetEvent::Capabilities {
                            handle: HANDLE,
                            caps: Arc::new(caps),
                        });
                    }
                    Err(e) => {
                        log::warn!("demo stream: no local asset server ({e}): files handed over as cache hits");
                        self.net = None;
                    }
                }
            }
            Instant::now()
        });
        if frame < FIRST_FRAME || armed.elapsed() < FIRST_AFTER {
            return;
        }
        let now = Instant::now();
        if std::mem::take(&mut self.gpu_lost) {
            self.refused = false;
            self.give_again(textures, jobs, now, GPU_RECOVERY);
        } else if std::mem::take(&mut self.refused) {
            self.give_again(textures, jobs, now, STAGING_REFUSED);
        }
        if self.recovering.is_some() && frame.is_multiple_of(10) {
            self.recovery_over(textures, now);
        }
        if self.loaded_logged {
            if self.leave {
                self.leave_region(frame, world, textures);
            }
            // (after a GPU recovery, the textures are fed below again)
            if self.recovering.is_none() && self.upgrades.is_empty() {
                return;
            }
        }
        let started = *self.started.get_or_insert(now);
        if self.next < self.n && self.last_wave.is_none_or(|t| now.duration_since(t) >= WAVE_EVERY) {
            self.last_wave = Some(now);
            let count = self.wave.min(self.n - self.next);
            // the textures are referenced before their objects are synced
            // (never evicted: the scenario holds them)
            for i in self.next..self.next + count {
                let _ = textures.acquire(renderer, texture(i), TexSource::Asset);
            }
            let arrived: Vec<u32> = (self.next..self.next + count).collect();
            // (with `j2k=`, the files are brought below, when asked for)
            if self.j2k.is_none() {
                self.upgrades.extend(arrived.iter().map(|&i| (now + UPGRADE_AFTER, i)));
                spawn_decodes(jobs, textures.staging.clone(), arrived, 2);
            }
            for ev in wave_events(self.n, self.next, count, self.size) {
                world.apply(ev);
            }
            self.next += count;
            if self.next == self.n {
                log::info!(
                    "demo stream: all {} objects sent in {:.1} s",
                    self.n,
                    now.duration_since(started).as_secs_f32()
                );
            }
        }
        // `j2k=`: the file of each texture whose disk cache lookup found no
        // JPEG 2000 data, where the grid would start a download (not the
        // textures shown from the texture pack)
        if let Some(files) = &self.j2k
            && self.net.is_none()
            && frame.is_multiple_of(4)
        {
            let fed = &mut self.fed;
            let ask: Vec<u32> = (0..self.next)
                .filter(|&i| fed[i as usize].is_none_or(|t| now.duration_since(t) >= FEED_AGAIN) && textures.demo_needs_data(&texture(i)))
                .collect();
            for &i in &ask {
                fed[i as usize] = Some(now);
            }
            if !ask.is_empty() {
                spawn_cache_hits(jobs, files.clone(), ask);
            }
        }
        let mut due = Vec::new();
        while self.upgrades.front().is_some_and(|(at, _)| *at <= now) {
            due.extend(self.upgrades.pop_front().map(|(_, i)| i));
        }
        spawn_decodes(jobs, textures.staging.clone(), due, 0);
        // A whole batch completing says little about the textures that
        // matter most on screen. Sample the resident levels and weights
        // together until the stream settles, only on request.
        if self.j2k.is_some() && self.next == self.n && !self.loaded_logged && log::log_enabled!(log::Level::Debug) {
            let (mut visible, mut total, mut shown, mut ready) = (0, 0.0, 0.0, 0.0);
            for i in 0..self.n {
                if let Some((weight, present, full)) = textures.demo_progress(&texture(i)) {
                    visible += 1;
                    total += weight;
                    if present {
                        shown += weight;
                    }
                    if full {
                        ready += weight;
                    }
                }
            }
            let ms = now.duration_since(started).as_secs_f64() * 1e3;
            log::debug!("demo stream: {ms:.2} ms, {visible} visible, weight {total:.1}, shown {shown:.1}, ready {ready:.1}");
        }
        if self.net.is_some() && self.shown_told < SHOWN_STEPS.len() && self.next == self.n && frame.is_multiple_of(2) {
            let shown = (0..self.n).filter(|&i| textures.decoded_level(&texture(i)).is_some()).count() as u32;
            while self.shown_told < SHOWN_STEPS.len() && shown * 10 >= self.n * SHOWN_STEPS[self.shown_told] {
                log::info!(
                    "demo stream: {} of {} textures shown after {:.2} s",
                    shown,
                    self.n,
                    now.duration_since(started).as_secs_f32()
                );
                self.shown_told += 1;
            }
        }
        if !self.loaded_logged && self.next == self.n && self.upgrades.is_empty() && frame.is_multiple_of(10) {
            if self.j2k.is_some() {
                // every texture shown at some level and nothing under way:
                // the levels follow the size on screen from there
                let shown = (0..self.n).all(|i| textures.decoded_level(&texture(i)).is_some());
                // (nothing downloading either, twice in a row: a reply and
                // the request that follows it are a frame apart)
                let idle = textures.stats.decoding == 0 && textures.stats.pending_upload == 0 && textures.stats.fetching == 0;
                let settled = std::mem::replace(&mut self.idle_before, shown && idle);
                if shown && idle && settled && geom_pending == 0 {
                    self.loaded_logged = true;
                    self.loaded_at = Some(now);
                    log::info!(
                        "demo stream: loaded in {:.2} s ({} textures {} J2C files, geometry built)",
                        now.duration_since(started).as_secs_f32(),
                        self.n,
                        if self.net.is_some() { "downloaded as" } else { "decoded from" },
                    );
                }
                return;
            }
            let full = (0..self.n).filter(|&i| textures.decoded_level(&texture(i)) == Some(0)).count();
            if full == self.n as usize && geom_pending == 0 {
                self.loaded_logged = true;
                self.loaded_at = Some(now);
                let pages = renderer.textures.pages_made();
                log::info!(
                    "demo stream: fully loaded in {:.2} s ({} textures at full resolution, geometry built; uploads {} staged / {} direct; texture pages {} by the page thread in {:.1} ms (longest {:.2}, {} unused) / {} by the main thread in {:.1} ms)",
                    now.duration_since(started).as_secs_f32(),
                    self.n,
                    textures.stats.uploads_staged,
                    textures.stats.uploads_direct,
                    pages.threaded,
                    pages.threaded_ms,
                    pages.threaded_max_ms,
                    pages.unused,
                    pages.inline,
                    pages.inline_ms,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mips_go_down_to_one_pixel_at_every_discard() {
        for i in 0..SIZES.len() as u32 {
            let (w, h) = SIZES[i as usize];
            for discard in [0, 2] {
                let mips = texture_mips(i, discard);
                assert_eq!((mips[0].0, mips[0].1), ((w >> discard).max(1), (h >> discard).max(1)));
                assert_eq!(mips.last().map(|m| (m.0, m.1)), Some((1, 1)));
                for (lw, lh, px) in &mips {
                    assert_eq!(px.len(), (lw * lh * 4) as usize);
                }
            }
        }
    }

    #[test]
    fn variable_gives_count_and_wave() {
        assert_eq!(parse("3000"), (3000, 100, false));
        assert_eq!(parse("1"), (1, 1, false));
        assert_eq!(parse("oui"), (2000, 100, false));
        assert_eq!(parse("500, 500"), (500, 500, false));
        // a wave larger than the count is the whole count
        assert_eq!(parse("50,9999"), (50, 50, false));
        // the region left at the end, wherever the word is
        assert_eq!(parse("3000,leave"), (3000, 100, true));
        assert_eq!(parse("3000, 3000, leave"), (3000, 3000, true));
        assert_eq!(parse("leave"), (2000, 100, true));
        // the folder of J2C files does not change the counts before it
        assert_eq!(parse("3000,3000,j2k=some folder"), (3000, 3000, false));
        assert_eq!(parse("3000,3000,j2k=some folder,net=200"), (3000, 3000, false));
    }

    #[test]
    fn the_size_of_the_objects_is_read() {
        assert_eq!(object_size("3000"), OBJECT_SIZE);
        assert_eq!(object_size("300,300,size=4"), 4.0);
        assert_eq!(object_size("300, size=2.5, leave"), 2.5);
        assert_eq!(object_size("300,size=1000"), 16.0);
        assert_eq!(object_size("300,size=big"), OBJECT_SIZE);
    }

    #[test]
    fn the_round_trip_of_the_asset_server_is_read() {
        assert_eq!(net_delay("3000,3000,j2k=some folder,net=200"), Some(Duration::from_millis(200)));
        assert_eq!(net_delay("3000, net=0"), Some(Duration::ZERO));
        assert_eq!(net_delay("3000,3000,j2k=network"), None);
        assert_eq!(net_delay("3000,net=soon"), None);
        assert_eq!(bandwidth("3000,3000,j2k=some folder,net=70,bw=300"), Some(300.0));
        assert_eq!(
            (bandwidth("3000,net=70"), bandwidth("3000,bw=0"), bandwidth("bw=a")),
            (None, None, None)
        );
    }

    #[test]
    fn downloaded_data_weighs_like_a_j2c_file() {
        assert_eq!(data_len(0), 1024 * 1024 / 4);
        assert_eq!(data_len(6), 128 * 128 / 4);
    }

    /// The streamer after a GPU recovery, textures 0–3 sent: 0 and 3 show
    /// nothing on the new device, 1 shows again already, 2 was released by
    /// `,leave`; 5 is used but not sent yet.
    fn recovered_streamer() -> TextureStreamer {
        let mut textures = TextureStreamer::new(PathBuf::new());
        textures.test_used(texture(0), 1, None);
        textures.test_used(texture(1), 1, Some(2));
        textures.test_used(texture(2), 0, None);
        textures.test_used(texture(3), 1, None);
        textures.test_used(texture(5), 1, None);
        textures
    }

    #[test]
    fn a_gpu_recovery_decodes_again_the_used_textures_the_new_device_lacks() {
        let mut textures = recovered_streamer();
        let (jobs, results) = Jobs::new();
        let mut demo = StreamDemo::from_value("8,8");
        demo.next = 4;
        demo.gpu_reset();
        assert!(demo.gpu_lost, "handled at the next tick");
        demo.give_again(&textures, &jobs, Instant::now(), GPU_RECOVERY);
        // a quarter of their size at once, full size after UPGRADE_AFTER
        let mut decoded: Vec<(Uuid, u8)> = (0..2)
            .map(|_| match results.recv_timeout(Duration::from_secs(10)) {
                Ok(JobResult::Texture { id, discard, .. }) => (id, discard),
                _ => panic!("a decoded texture"),
            })
            .collect();
        decoded.sort();
        assert_eq!(decoded, vec![(texture(0), 2), (texture(3), 2)]);
        assert_eq!(demo.upgrades.iter().map(|u| u.1).collect::<Vec<_>>(), vec![0, 3]);
        // the recovery lasts until both show again
        assert!(demo.recovering.is_some());
        demo.recovery_over(&textures, Instant::now());
        assert!(demo.recovering.is_some());
        textures.test_used(texture(0), 1, Some(2));
        textures.test_used(texture(3), 1, Some(0));
        demo.recovery_over(&textures, Instant::now());
        assert!(demo.recovering.is_none());
    }

    #[test]
    fn a_staging_refusal_decodes_again_the_checkers_the_streamer_lost() {
        let textures = recovered_streamer();
        let (jobs, results) = Jobs::new();
        let mut demo = StreamDemo::from_value("8,8");
        demo.next = 4;
        demo.textures_lost();
        assert!(demo.refused, "handled at the next tick");
        demo.give_again(&textures, &jobs, Instant::now(), STAGING_REFUSED);
        let mut decoded: Vec<Uuid> = (0..2)
            .map(|_| match results.recv_timeout(Duration::from_secs(10)) {
                Ok(JobResult::Texture { id, .. }) => id,
                _ => panic!("a decoded texture"),
            })
            .collect();
        decoded.sort();
        assert_eq!(decoded, vec![texture(0), texture(3)]);
        assert_eq!(demo.recovering_from, STAGING_REFUSED);
        // a refusal that cost none of them: nothing to do, nothing logged
        let mut shown = recovered_streamer();
        shown.test_used(texture(0), 1, Some(0));
        shown.test_used(texture(3), 1, Some(0));
        let mut idle = StreamDemo::from_value("8,8");
        idle.next = 4;
        idle.give_again(&shown, &jobs, Instant::now(), STAGING_REFUSED);
        assert!(idle.recovering.is_none());
    }

    #[test]
    fn a_gpu_recovery_with_j2k_files_hands_them_over_again() {
        let textures = recovered_streamer();
        let (jobs, results) = Jobs::new();
        let mut demo = StreamDemo::from_value("8,8");
        demo.j2k = Some(Arc::new(Vec::new()));
        demo.next = 4;
        let fed = Instant::now();
        demo.fed = vec![Some(fed); 8];
        demo.give_again(&textures, &jobs, Instant::now(), GPU_RECOVERY);
        // asked again at once by the feeding of `tick`, nothing decoded here
        assert_eq!(demo.fed[..4], [None, Some(fed), Some(fed), None]);
        assert!(demo.upgrades.is_empty());
        assert!(demo.recovering.is_some());
        assert!(results.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn nothing_to_show_again_ends_no_recovery() {
        let mut textures = recovered_streamer();
        textures.test_used(texture(0), 1, Some(0));
        textures.test_used(texture(3), 1, Some(0));
        let (jobs, _results) = Jobs::new();
        let mut demo = StreamDemo::from_value("8,8");
        demo.next = 4;
        demo.give_again(&textures, &jobs, Instant::now(), GPU_RECOVERY);
        assert!(demo.recovering.is_none());
        assert!(demo.upgrades.is_empty());
    }

    #[test]
    fn waves_give_each_object_its_texture() {
        let events = wave_events(250, 100, 50, OBJECT_SIZE);
        let [NetEvent::ObjectUpdates { objects, .. }] = events.as_slice() else {
            panic!("one update");
        };
        assert_eq!(objects.len(), 50);
        assert_eq!(objects[0].local_id, FIRST_LOCAL_ID + 100);
        assert!(
            objects[0]
                .texture_entry
                .as_ref()
                .is_some_and(|t| t.faces.iter().all(|f| f.texture == texture(100)))
        );
    }
}

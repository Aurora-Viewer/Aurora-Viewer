// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llrender/llimagegl.cpp, llrender/llimagegl.h, newview/llviewertexture.cpp,
//   newview/llviewertexture.h, newview/llviewertexturelist.cpp,
//   newview/llviewertexturelist.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Texture memory budget: how much video memory the streamed textures may
//! hold now, and how hard to press on them when they hold more.
//!
//! How hard: only with `AURORA_TEXTURE_SHARE=steps` ([`Pressure`],
//! [`Foreground`], [`lowering_goal`]). By default the textures share what they
//! are left by what each byte shows (`texture_share.rs`, `texture_fit.rs`), and
//! of this file only the target and the window in the background count.
//!
//! What Firestorm does (LLViewerTexture::updateClass and
//! LLViewerTextureList::updateImageDecodePriority in
//! indra/newview/llviewertexture.cpp and llviewertexturelist.cpp,
//! LLImageGL::scaleDown in indra/llrender/llimagegl.cpp, originally LGPL
//! 2.1), kept here:
//! - without memory pressure nothing loaded is lowered (its virtual size is a
//!   running maximum);
//! - the target is the video memory budget less 512 MB (but see `steady` at
//!   [`texture_target`]), at most 80 % of it, never under 768 MB; the pressure
//!   rises only after a second above it and falls only under 90 % of it;
//! - under pressure textures come down to the size they have on screen now,
//!   then lose up to two more levels, those out of view first;
//! - a loaded texture is lowered on the GPU from the levels it already
//!   holds, a few per frame, never decoded again; avatar bakes, HUDs, the
//!   interface, sculpt maps and the terrain are left alone;
//! - a window in the background for a minute, or minimised for a second,
//!   goes to the highest pressure and gives its video memory back
//!   ("freeing up video memory", TextureDiscardBackgroundedTime 60 s,
//!   TextureDiscardMinimizedTime 1 s), then takes up again where it was
//!   once in front ([`Background`]): with two viewers on one card, the one
//!   behind leaves room to the one in front (#1808; on the grid, 6.6 and
//!   5.9 GB on a 12 GB card overfilled it, GPU frames of 1 s). On purpose,
//!   a window behind gives them back at once while the memory is short,
//!   without waiting its minute, and keeps them while the Director films
//!   its view ([`Background::filmed`]). A live recording is drawn past the
//!   driver's budget too, for [`FILM_SHORT_FOR`] at the most ([`FilmShort`]).
//!
//! What differs, on purpose:
//! - the budget is read from the driver as it is now and the use is what
//!   the driver counts for the viewer (aurora_render::vram), where the
//!   Legacy Viewer doubles the texture and vertex bytes it tracks as an
//!   estimate against the memory size read at startup;
//! - steps of half a level instead of a bias that drifts with the frame
//!   time, and a step is only taken back once the memory the textures would
//!   then hold fits: Firestorm lowers its bias as soon as memory is free,
//!   the textures load again and the memory fills again, in a loop;
//! - textures nothing uses any more are evicted after a few seconds under
//!   pressure instead of waiting their full time;
//! - a step lowers only what brings the pages back under 85 % of the target
//!   ([`lowering_goal`]), the largest textures first, instead of every
//!   texture finer than its size on screen. On the grid, a busy region
//!   13 MB over a 4.2 GB target lost 2.6 GB of textures at step 1, was back
//!   at step 0 five seconds later, and loaded them again as the camera
//!   moved, every few minutes.

use crate::scene::texture_share::GOAL;
use aurora_render::vram::VideoMemory;
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;

/// Highest pressure step.
pub const MAX_PRESSURE: u8 = 7;

/// Half levels taken from the textures in view and from those out of view
/// at each pressure step, below the size they have on screen. Step 1 only
/// brings every texture down to that size; then those out of view lose a
/// level before those in view lose any, up to two levels each. Firestorm's
/// bias divides the virtual size by up to 16 (two levels), the faces of
/// little importance to the camera from a bias of 1.9 and the others from
/// 2.4.
///
/// Half levels, because a whole one is a lot at once: half the textures
/// change level at each step, not all of them. With whole levels, on the
/// grid, a shop that held 1,037 MB for a target of 1,024 lost a second
/// level in view to end at 812 MB.
const DROPPED: [(u8, u8); MAX_PRESSURE as usize + 1] = [(0, 0), (0, 0), (0, 1), (0, 2), (1, 3), (2, 4), (3, 4), (4, 4)];

/// A step up needs this long above the target (sEvaluationTimer), a step
/// down this long since the last change (what the bias takes to fall by
/// half a level at RenderHighMemMinDiscardDecrement, 0.1 a second).
const RAISE_AFTER: Duration = Duration::from_secs(1);
const LOWER_AFTER: Duration = Duration::from_secs(5);

/// A step up without waiting for the last one to be done, still above the
/// target this long after it. Textures keep arriving in a busy place and
/// the camera keeps moving: each pass lists new reductions, so the step
/// was never done and the pressure stayed at 1, the video memory past the
/// driver's budget until the driver reset (#1561; in demo, a 6,000-texture
/// arrival held step 1 for 14 s at 2.4 GB for a 2 GB budget). The Legacy
/// Viewer raises its bias all the while it is above the target, done or
/// not (LLViewerTexture::updateClass).
const RAISE_UNSETTLED_AFTER: Duration = Duration::from_secs(3);

/// Under pressure, textures nothing uses are evicted after this long.
pub const PRESSURE_EVICT: Duration = Duration::from_secs(5);

/// The least that the textures are given of the card, whatever else fills it
/// and with a smaller setting too: what those of a crowd take there for 256 MB
/// of texels (aurora_render's texture_costs.rs). Less where the driver's
/// budget, or the part of it that another viewer in front leaves
/// (`instances::share_cap`), leaves less (`texture_share::under_budget`), and
/// where the driver refuses pages. Where it gives no figures, the setting alone
/// counts.
const MIN_TEXTURE_BYTES: u64 = 384 * MB;

/// What divides the size on screen of the textures at a pressure step: (in
/// view, out of view), a factor of √2 per half level dropped.
pub fn dropped(pressure: u8) -> (f32, f32) {
    let (in_view, away) = DROPPED[pressure.min(MAX_PRESSURE) as usize];
    let divisor = |half_levels: u8| std::f32::consts::SQRT_2.powi(half_levels as i32);
    (divisor(in_view), divisor(away))
}

/// Bytes of the textures to lower under pressure: what brings the pages
/// down to 85 % of the target, under the 90 % a step down waits for, told in
/// bytes of textures (`live`) rather than of pages, which hold free room on
/// top that compaction gives back.
pub fn lowering_goal(used: u64, live: u64, target: u64) -> u64 {
    let goal = target / 100 * 85;
    (used.saturating_sub(goal) as f64 * live as f64 / used.max(1) as f64) as u64
}

/// Bytes the pages would hold one step below ([`Reading::below`]): the
/// textures' bytes there (`bytes_below`, each between the level it would be
/// lowered to and the one it would load) with the free room the pages have
/// now. From step 1 too: its lowering takes the largest textures under the
/// level step 0 loads, so they load again there. Counted as nothing taken
/// back, as it was, the step down came as soon as the pages were under
/// 90 % of the target, and the pressure went 0 -> 1 -> 0 every 5 to 20 s on
/// the grid with a steady budget, 45 to 900 textures lowered each time.
pub fn below_estimate(bytes_below: u64, used: u64, live: u64) -> u64 {
    (bytes_below as f64 * (used as f64 / live.max(1) as f64)) as u64
}

/// AURORA_TEXTURE_BUDGET_MB: the texture memory target forced to this many
/// megabytes, whatever the setting says (tests of the budget on any machine).
/// With the share, what the driver leaves the viewer still bounds it
/// (`texture_share::under_budget`).
pub fn forced_target() -> Option<u64> {
    static FORCED: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let mb: u64 = std::env::var("AURORA_TEXTURE_BUDGET_MB").ok()?.trim().parse().ok()?;
        Some(mb.clamp(1, 1 << 20) * MB)
    })
}

/// Bytes the texture pages may hold now: the setting (manual, or the share
/// of the video memory found at startup), less when the rest of what the
/// process holds on the card leaves less under the target of the whole
/// process. The rest is what the driver counts for the process besides the
/// pages: render targets and geometry, and the free room of wgpu's memory
/// blocks, which the driver counts too (see aurora_render::vram).
///
/// Counted from the live resources only, as it was, the viewer could stay
/// past the driver's budget with its pages under their target, the driver
/// counting more than a gigabyte of free room in blocks. That room was
/// mostly left by freed pages, and counting it then would have fed on
/// itself (pages lowered, more room left, a lower target); the pages now
/// hold memory of their own, given back to the driver as they shrink
/// (aurora_render's dedicated.rs), and the room left belongs to the other
/// resources.
///
/// `steady`: nothing of the rest takes a large amount at once, since the
/// meshes' memory grows by blocks (aurora_render's geometry_memory.rs), and
/// the textures are lowered as soon as they pass their target
/// (texture_share.rs). A card of 2 GB then leaves a fifth of its budget, as
/// the larger ones do. The reference viewers leave it half a gigabyte, for
/// what they cannot count and for the other programs, which the driver's
/// budget has already set aside: a third of what such a card gives us, that
/// the textures stayed blurred for.
pub fn texture_target(setting: u64, pages: u64, video: Option<VideoMemory>, steady: bool) -> u64 {
    let Some(v) = video else {
        return setting;
    };
    // target = max(min(budget - 512, budget * 0.8), MIN_VRAM_BUDGET)
    let left = if steady { 0 } else { 512 * MB };
    let process = v.budget.saturating_sub(left).min(v.budget / 5 * 4).max(768 * MB);
    let others = v.usage.max(v.allocated).saturating_sub(pages);
    let target = setting.min(process.saturating_sub(others)).max(MIN_TEXTURE_BYTES);
    if v.shared_budget > 0 && v.budget > v.shared_budget {
        // A separate system heap was added to an integrated GPU's carve-out:
        // keep texture pages to half of that heap's budget, after room for
        // the rest of this process, so the system keeps its memory. A
        // unified heap (Intel, RADV on APUs) is the one the budget always
        // counted: its target stays as on a discrete card. Never under the
        // minimum.
        target.min((v.shared_budget / 2).saturating_sub(others)).max(MIN_TEXTURE_BYTES)
    } else {
        target
    }
}

/// Past this much of the driver's budget the memory is guarded: a tenth of it
/// is to stay free (`TextureStreamer::press_share`).
pub fn guarded_from(budget: u64) -> u64 {
    budget - budget / 10
}

/// What the meshes may take more before the memory is guarded for it, once
/// the textures, which hold `pages`, have all that they want (`wants`,
/// `texture_share::Share::wants`). `left`: what all the programs leave of the
/// card (`gpu_load::left`), if it is known. None when the driver tells nothing.
pub fn room_for_meshes(pages: u64, wants: u64, video: Option<VideoMemory>, steady: bool, left: Option<u64>) -> Option<u64> {
    let v = video.filter(|v| v.budget > 0)?;
    let coming = wants.saturating_sub(pages);
    let room = guarded_from(v.budget).saturating_sub(v.usage.max(v.allocated) + coming);
    // The target that these textures need. The meshes and the other programs
    // ([`Relief`]) take from it down to its minimum only.
    let needs = (pages.max(wants) as f64 / GOAL) as u64;
    if needs <= MIN_TEXTURE_BYTES {
        return Some(room);
    }
    let target = texture_target(u64::MAX, pages, video, steady).saturating_sub(needs);
    Some(room.min(target).min(left.map_or(u64::MAX, |left| left.saturating_sub(coming))))
}

/// What the viewer takes besides the textures, without what it takes for a
/// moment only: a buffer that grows by copies is there twice for a few frames.
/// Seen by one reading out of four a second, that was enough to lower the
/// textures by 60 MB on a card of 2 GB, and to load them again for 8 s.
#[derive(Debug)]
pub struct Passing {
    /// Of the two readings before, by the driver's count and by ours.
    last: [[u64; 2]; 2],
}

impl Default for Passing {
    fn default() -> Self {
        Passing { last: [[u64::MAX; 2]; 2] }
    }
}

impl Passing {
    /// The reading `v`, taken while the textures hold `pages` and the meshes
    /// `twice` more than they will in a moment, without that and with the least
    /// that the last three found besides the textures. (The driver was asked a
    /// moment ago: its figure has what they held twice then.)
    pub fn left_out(&mut self, mut v: VideoMemory, pages: u64, twice: u64) -> VideoMemory {
        v.usage = v.usage.saturating_sub(std::mem::take(&mut v.passing));
        v.allocated = v.allocated.saturating_sub(twice);
        let rest = [v.usage, v.allocated].map(|taken| taken.saturating_sub(pages));
        let least = [0, 1].map(|n| self.last.iter().fold(rest[n], |least, before| least.min(before[n])));
        self.last = [rest, self.last[0]];
        VideoMemory {
            usage: v.usage - (rest[0] - least[0]),
            allocated: v.allocated - (rest[1] - least[1]),
            ..v
        }
    }
}

/// The target with the card oversubscribed by `over` bytes (gpu_load.rs):
/// the pages hold that much less, no less than the minimum. Nothing while
/// the programs fit.
pub fn relieve(target: u64, cap: Option<u64>) -> u64 {
    cap.map_or(target, |cap| target.min(cap))
}

/// The pages' limit that gives the card `over` bytes back, fixed at each
/// reading of the card's load. The reading changes every few seconds, the
/// budget pass runs four times a second: taking `over` off the pages of
/// every pass would take it off again and again for as long as the reading
/// lasts, and the pressure would climb to its last step. The pages of the
/// reading less `over`, once, and the next reading sees what that freed.
#[derive(Debug, Default)]
pub struct Relief {
    seq: u64,
    cap: Option<u64>,
}

impl Relief {
    /// The limit for the reading `seq` (gpu_load::Load::seq) that found
    /// `over` bytes to give back while `pages` were held; None while the
    /// card has room.
    pub fn update(&mut self, seq: u64, pages: u64, over: u64) -> Option<u64> {
        if seq != self.seq {
            self.seq = seq;
            self.cap = (over > 0).then(|| pages.saturating_sub(over).max(MIN_TEXTURE_BYTES));
        }
        self.cap
    }
}

/// The ordinary bias follows the texture budget in the reference viewers.
/// Aurora can also run out of room for a single array page, even below
/// that budget. React to those failures without pausing a visible window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Recovery {
    #[default]
    Normal,
    Guard,
    Reclaim,
}

#[derive(Default)]
pub struct Foreground {
    pub stage: Recovery,
    failures: u64,
    since: Option<Instant>,
}

pub struct Demand {
    pub pages: u64,
    pub target: u64,
    /// What the visible textures would cost without the temporary caps.
    pub below: u64,
    pub budget: u64,
    pub usage: u64,
    pub failures: u64,
    pub uploads: usize,
}

impl Foreground {
    /// Leave room for the first scenery layers while their requests are
    /// outstanding. One large page at most. A reserve is headroom, never
    /// a dummy allocation on an already crowded device.
    pub fn reserve(target: u64, pending: bool) -> u64 {
        if pending { (target / 8).min(32 * MB) } else { 0 }
    }

    /// Sampled with the ordinary budget. A refused page counts immediately,
    /// including when the driver reports no budget. Mere queue length can
    /// be a normal cache hit burst, so it only counts under pressure.
    pub fn update(&mut self, now: Instant, enabled: bool, d: Demand) -> Recovery {
        let failed = d.failures > self.failures;
        self.failures = d.failures;
        let near = d.budget > 0 && d.usage >= d.budget - d.budget / 10;
        let over = d.budget > 0 && d.usage >= d.budget;
        let wanted = if failed || (over && (d.pages >= d.target || d.uploads >= 64 || self.stage == Recovery::Reclaim)) {
            Recovery::Reclaim
        } else if near || d.pages >= d.target || (self.stage == Recovery::Guard && d.below > d.target) {
            Recovery::Guard
        } else {
            Recovery::Normal
        };
        if !enabled {
            self.stage = Recovery::Normal;
            self.since = None;
        } else if wanted >= self.stage {
            self.stage = wanted;
            self.since = None;
        } else if now.saturating_duration_since(*self.since.get_or_insert(now)) >= LOWER_AFTER {
            // Return one level at a time. The ordinary pressure controller
            // still decides how much detail can return after that.
            self.stage = if self.stage == Recovery::Reclaim {
                Recovery::Guard
            } else {
                Recovery::Normal
            };
            self.since = None;
        }
        self.stage
    }
}

/// Most the texture target rises in a second, in bytes. A drop counts at
/// once, a rise takes this long: when another program frees the card the
/// driver's budget jumps by gigabytes, and a target that follows lets
/// thousands of lowered textures load again together, in the second the
/// card is shared with that program. A tester's device was lost 1 s after
/// the target went from 1.6 to 4.4 GB (budget 3.9 -> 7.3 GB, 2.9 GB used).
const RISE_PER_SECOND: u64 = 256 * MB;

/// The target given to the pressure: down at once, up by
/// [`RISE_PER_SECOND`] at most.
#[derive(Debug, Default)]
pub struct TargetRamp {
    last: Option<(Instant, u64)>,
}

impl TargetRamp {
    pub fn update(&mut self, target: u64, now: Instant) -> u64 {
        let eased = match self.last {
            Some((_, last)) if target <= last => target,
            Some((at, last)) => {
                let rise = (RISE_PER_SECOND as f64 * now.saturating_duration_since(at).as_secs_f64()) as u64;
                target.min(last.saturating_add(rise))
            }
            None => target,
        };
        self.last = Some((now, eased));
        eased
    }
}

/// What the pressure is decided on, a few times a second.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    /// Bytes of the texture pages, and what they may hold.
    pub used: u64,
    pub target: u64,
    /// Everything the current step asks for is done: no reduction waits and
    /// the pages have given back what they could.
    pub settled: bool,
    /// Bytes the pages would hold one step below (the textures load again
    /// what that step gives back).
    pub below: u64,
}

/// LLViewerTexture::updateClass: how long the window stays in the background
/// (not in front) or minimised before its textures go
/// (TextureDiscardBackgroundedTime, TextureDiscardMinimizedTime).
pub const BACKGROUNDED_AFTER: Duration = Duration::from_secs(60);
pub const MINIMIZED_AFTER: Duration = Duration::from_secs(1);

/// What divides the sizes on screen of a window behind that gave its textures
/// back, with the share: two levels, as at the highest step.
const BEHIND: f32 = 4.0;

/// Why the highest step is held on purpose: the window stepped back and
/// gives its textures' video memory back, the memory is not short (the
/// resource monitor says so rather than warn, `ui/monitor/overview.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteppedBack {
    /// Gaming mode (`Textures::set_stepped_back`).
    GamingMode,
    Minimized,
    /// Not in front for a minute (`BACKGROUNDED_AFTER`).
    Behind,
}

/// Why a window in the background gave its textures back
/// ([`Background::away`]); None when it did not, or when the viewer is past
/// the driver's budget now (`crowded`, the reading of this pass): the memory
/// is short then, as the monitor's warning says.
pub fn stepped_back(away: bool, crowded: bool, gaming_mode: bool, minimized: bool) -> Option<SteppedBack> {
    if !away || crowded {
        return None;
    }
    Some(if gaming_mode {
        SteppedBack::GamingMode
    } else if minimized {
        SteppedBack::Minimized
    } else {
        SteppedBack::Behind
    })
}

/// What the Director makes of the window's view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Film {
    #[default]
    None,
    /// Its offline render: past the driver's budget behind it waits, and
    /// loses nothing by it.
    Render,
    /// A live recording: what is not drawn is missing from it.
    Live,
}

/// How long a live recording goes on behind past the driver's budget. The
/// textures come down meanwhile, as in front (`texture_fit.rs`). Counted from
/// the budget and not from the smallest textures: those are never reached
/// when it is not the textures that take the memory. Two viewers filled a
/// card in 25 to 40 s (#1808), and a device was lost where the memory stayed
/// past the budget (#1561).
pub const FILM_SHORT_FOR: Duration = Duration::from_secs(10);

/// The longest time one reading counts for: past it the computer slept.
const READING_FOR: Duration = Duration::from_secs(2);

/// How long the memory has been short during a live recording behind. The
/// time under the budget is taken off again: a card that is short most of
/// the time counts as short.
#[derive(Debug, Default)]
pub struct FilmShort {
    short: Duration,
    last: Option<Instant>,
}

impl FilmShort {
    /// A reading: past the driver's budget or not; `None` without a live
    /// recording, or in front, where the viewer keeps drawing whatever the
    /// card has. Whether the recording is to stop.
    pub fn update(&mut self, now: Instant, crowded: Option<bool>) -> bool {
        let Some(crowded) = crowded else {
            *self = FilmShort::default();
            return false;
        };
        let passed = self
            .last
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last))
            .min(READING_FOR);
        self.short = if crowded {
            self.short + passed
        } else {
            self.short.saturating_sub(passed)
        };
        self.short >= FILM_SHORT_FOR
    }
}

/// Whether the window has been in the background long enough to give its
/// textures back, see the module.
#[derive(Debug, Default)]
pub struct Background {
    /// Since when the window is not in front.
    since: Option<Instant>,
    /// Its textures went, since it is behind.
    away: bool,
    /// They went with the viewer past the driver's budget: its 3D drawing
    /// pauses too ([`Background::paused`]).
    crowded: bool,
}

impl Background {
    /// The window's state now (`in_front`: it has the focus and is not
    /// minimised; `crowded`: the viewer is past the driver's budget);
    /// whether its textures should go. Once gone they stay gone until the
    /// window is in front again (their going brings the viewer back under
    /// the budget).
    ///
    /// Crowded, a window behind gives them back at once, which the Legacy
    /// Viewer does not: two viewers arriving in a busy region within the
    /// same minute overfilled a 12 GB card in 25 to 40 s, before the one
    /// behind had waited its minute, and one lost its device (#1808). Past
    /// the budget only, not under mere pressure: one viewer holds step 1 for
    /// minutes in a busy region, and a glance at another program would have
    /// cost it every texture.
    pub fn update(&mut self, now: Instant, in_front: bool, minimized: bool, crowded: bool) -> bool {
        if in_front && !minimized {
            self.since = None;
            self.away = false;
            self.crowded = false;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let after = if minimized { MINIMIZED_AFTER } else { BACKGROUNDED_AFTER };
        self.crowded |= crowded;
        self.away |= crowded || now.duration_since(since) >= after;
        self.away
    }

    /// The textures of the window went, since it is behind ([`Self::update`]).
    pub fn away(&self) -> bool {
        self.away
    }

    /// The window's state for [`Background::update`] (`in_front`,
    /// `minimized`): while the Director films the view it counts as in
    /// front, or a film whose viewer waits behind another window would lose
    /// its textures a minute in. Not past the driver's budget, nor once the
    /// textures went for it: the card is then as short as without a film.
    /// (A live recording: [`Background::shown_as`].)
    /// Asked anew each time: the minute behind begins when the film ends.
    /// Neither the Second Life viewer nor Firestorm records films.
    pub fn filmed(&self, in_front: bool, minimized: bool, filming: bool, crowded: bool) -> (bool, bool) {
        if filming && !crowded && !self.crowded {
            (true, false)
        } else {
            (in_front, minimized)
        }
    }

    /// The window's state for [`Background::update`] with the `film` being
    /// made of it. A live recording counts as in front past the driver's
    /// budget too, or it would film the sky alone from there on: its
    /// textures come down with the pressure's steps, as in front, and it
    /// stops if that is not enough ([`FilmShort`]). One begun with the
    /// drawing already paused has the world back.
    pub fn shown_as(&self, in_front: bool, minimized: bool, film: Film, crowded: bool) -> (bool, bool) {
        match film {
            Film::Live => (true, false),
            Film::Render => self.filmed(in_front, minimized, true, crowded),
            Film::None => self.filmed(in_front, minimized, false, crowded),
        }
    }

    /// The window is behind and was past the driver's budget there: it
    /// stops drawing its 3D scene and its 3D targets shrink until it is in
    /// front again (the app's frame, #1808). Its textures alone were not
    /// enough on the grid: at 4K in a busy region the window behind still
    /// held 6.1 GB (2.1 of textures at the highest step, 1.35 of geometry,
    /// the rest render targets and allocator room) beside the 7.6 GB of the
    /// one in front on a 12 GB card, and drew its scene at 15 fps, 30 ms of
    /// GPU each: both fell to 1 or 2 fps.
    pub fn paused(&self) -> bool {
        self.crowded
    }

    /// Whether every texture goes down to its last level, the avatars'
    /// bakes too (those of a fixed size, HUDs and the interface excepted),
    /// rather than only the objects' as at the highest step:
    /// the window paused behind ([`Background::paused`]), or gaming mode
    /// (`stepped_back`) once its textures went. Gaming mode draws nothing
    /// either, and the bakes were what it kept in a crowd: about 1.6 GB of
    /// textures with 58 avatars around, under 1 GB in a quiet region
    /// (#4155). They load back from the disk cache once it ends. Not in the
    /// Legacy Viewer, which has no gaming mode.
    pub fn drops_all(&self, stepped_back: bool) -> bool {
        self.crowded || (stepped_back && self.away)
    }

    /// What divides the sizes on screen at least, whatever room there is
    /// (`texture_share::Room::least`): infinity for every texture at its last
    /// level.
    pub fn least(&self, stepped_back: bool) -> f32 {
        if self.drops_all(stepped_back) {
            f32::INFINITY
        } else if self.away {
            BEHIND
        } else {
            1.0
        }
    }
}

/// The pressure step, see the module.
#[derive(Debug)]
pub struct Pressure {
    step: u8,
    over_since: Option<Instant>,
    changed: Instant,
    /// The step before the window went to the background, while it is held
    /// at the highest ([`Pressure::hold_max`]).
    held: Option<u8>,
}

impl Pressure {
    pub fn new(now: Instant) -> Self {
        Pressure {
            step: 0,
            over_since: None,
            changed: now,
            held: None,
        }
    }

    pub fn step(&self) -> u8 {
        self.step
    }

    /// The step that the memory calls for: held at the highest behind, the one
    /// it was at before.
    pub fn called_for(&self) -> u8 {
        self.held.unwrap_or(self.step)
    }

    /// Held at the highest step for a window in the background.
    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    /// The window went to the background: the highest step, the one it was
    /// at kept for [`Pressure::release`].
    pub fn hold_max(&mut self, now: Instant) {
        if self.held.is_none() {
            self.held = Some(self.step);
            self.step = MAX_PRESSURE;
            self.changed = now;
            self.over_since = None;
        }
    }

    /// The window is in front again: back to the step it was at, the usual
    /// rules taking over from there (the Legacy Viewer restores its bias).
    pub fn release(&mut self, now: Instant) {
        if let Some(step) = self.held.take() {
            self.step = step;
            self.changed = now;
            self.over_since = None;
        }
    }

    /// The step for this reading. Up: at once from none (textures only come
    /// down to their size on screen), then one step each time the memory is
    /// still above the target a second after the step was fully applied,
    /// or [`RAISE_UNSETTLED_AFTER`] after it if it never is. Down: under
    /// 90 % of the target for a while, and only if the textures would still
    /// fit there one step below.
    pub fn update(&mut self, now: Instant, r: Reading) -> u8 {
        if self.held.is_some() {
            return self.step;
        }
        let free = r.target / 10 * 9;
        if r.used > r.target {
            let since = *self.over_since.get_or_insert(now);
            let at_step = now.duration_since(self.changed);
            let waited = now.duration_since(since) >= RAISE_AFTER && at_step >= RAISE_AFTER;
            let done = r.settled || at_step >= RAISE_UNSETTLED_AFTER;
            if self.step == 0 || (self.step < MAX_PRESSURE && done && waited) {
                self.step += 1;
                self.changed = now;
            }
        } else {
            self.over_since = None;
            if self.step > 0 && r.used < free && r.below < free && now.duration_since(self.changed) >= LOWER_AFTER {
                self.step -= 1;
                self.changed = now;
            }
        }
        self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn recovery_anticipates_pressure_and_waits_for_stable_readings() {
        let t = Instant::now();
        let mut f = Foreground::default();
        let sample = |usage: u64, uploads| Demand {
            pages: 210 * MB,
            target: 256 * MB,
            below: 220 * MB,
            budget: 1600 * MB,
            usage: usage * MB,
            failures: 0,
            uploads,
        };
        assert_eq!(f.update(t, true, sample(900, 2000)), Recovery::Normal);
        assert_eq!(f.update(t, true, sample(1500, 3)), Recovery::Guard);
        assert_eq!(f.update(t, true, sample(1630, 90)), Recovery::Reclaim);
        assert_eq!(f.update(t, true, sample(1350, 0)), Recovery::Reclaim);
        assert_eq!(f.update(t + LOWER_AFTER, true, sample(1350, 0)), Recovery::Guard);
        assert_eq!(f.update(t + LOWER_AFTER * 2, true, sample(1350, 0)), Recovery::Guard);
        assert_eq!(f.update(t + LOWER_AFTER * 3, true, sample(1350, 0)), Recovery::Normal);
    }

    #[test]
    fn a_reserve_does_not_trigger_reclaim_or_refill_the_same_pages_in_a_loop() {
        let t = Instant::now();
        let mut f = Foreground::default();
        let sample = |pages: u64, below: u64| Demand {
            pages: pages * MB,
            target: GB - Foreground::reserve(GB, true),
            below: below * MB,
            budget: 8 * GB,
            usage: 2 * GB,
            failures: 0,
            uploads: 512,
        };
        assert_eq!(f.update(t, true, sample(1010, 0)), Recovery::Guard);
        for i in 1..=4 {
            assert_eq!(f.update(t + LOWER_AFTER * i, true, sample(600, 1010)), Recovery::Guard);
        }
        assert_eq!(f.update(t + LOWER_AFTER * 5, true, sample(600, 800)), Recovery::Guard);
        assert_eq!(f.update(t + LOWER_AFTER * 6, true, sample(600, 800)), Recovery::Normal);
    }

    #[test]
    fn a_page_failure_without_driver_counters_counts_once_and_obeys_the_switch() {
        let t = Instant::now();
        let mut f = Foreground::default();
        let reading = |failures| Demand {
            pages: MB,
            target: GB,
            below: MB,
            budget: 0,
            usage: 0,
            failures,
            uploads: 500,
        };
        assert_eq!(f.update(t, false, reading(1)), Recovery::Normal);
        assert_eq!(f.update(t, true, reading(1)), Recovery::Normal);
        assert_eq!(f.update(t, true, reading(2)), Recovery::Reclaim);
        assert_eq!(f.update(t, true, reading(2)), Recovery::Reclaim);
        assert_eq!(f.update(t + LOWER_AFTER, true, reading(2)), Recovery::Guard);
        assert_eq!(f.update(t + LOWER_AFTER, false, reading(3)), Recovery::Normal);
        assert_eq!(Foreground::reserve(GB, false), 0);
        assert_eq!(Foreground::reserve(GB, true), 32 * MB);
        assert_eq!(Foreground::reserve(64 * MB, true), 8 * MB);
    }

    /// The driver's budget and the live resources of the process, which the
    /// driver counts as they are.
    fn video(budget: u64, allocated: u64) -> Option<VideoMemory> {
        Some(VideoMemory {
            budget,
            usage: allocated,
            allocated,
            shared_budget: 0,
            passing: 0,
        })
    }

    #[test]
    fn target_is_the_setting_while_the_card_has_room() {
        // 24 GB card, 16.8 GB for textures, 1 GB of render targets
        assert_eq!(texture_target(16 * GB, 4 * GB, video(23 * GB, 5 * GB), false), 16 * GB);
        // no figures from the driver: the setting alone
        assert_eq!(texture_target(3 * GB, 9 * GB, None, false), 3 * GB);
    }

    #[test]
    fn an_integrated_gpu_keeps_its_setting_until_the_shared_memory_runs_short() {
        // a Radeon 610M under RADV: 21,982 MB of budget for 522 MB used
        // (the system's memory) leaves the 2 GB of auto_texture_budget
        let setting = 2 * GB;
        assert_eq!(texture_target(setting, 4 * MB, video(21_982 * MB, 522 * MB), false), setting);
        // the other programs fill the memory: the budget says so
        assert_eq!(texture_target(setting, GB, video(2 * GB, GB + GB / 2), false), GB);
    }

    #[test]
    fn target_leaves_room_for_the_rest_of_the_process() {
        // 8 GB card: the process may hold 80 % of the 7.5 GB it is given;
        // with 1.5 GB of render targets and geometry, textures get the rest
        let t = texture_target(6 * GB, 4 * GB, video(7 * GB + GB / 2, 5 * GB + GB / 2), false);
        assert_eq!(t, 6 * GB - GB / 2 - GB);
        // another program takes the card: the budget given to us falls,
        // the textures follow
        let t = texture_target(6 * GB, 4 * GB, video(4 * GB, 5 * GB + GB / 2), false);
        assert_eq!(t, (4 * GB / 5 * 4) - (GB + GB / 2));
        // small budgets: 512 MB are left free rather than 20 %, never
        // under 768 MB for the process nor 384 MB for the textures
        assert_eq!(texture_target(6 * GB, 0, video(2 * GB, 0), false), 2 * GB - 512 * MB);
        assert_eq!(texture_target(6 * GB, 100 * MB, video(GB, 900 * MB), false), 384 * MB);
    }

    /// A GTX 660 on the grid: 1,640 MB for the viewer, 700 of them for the
    /// meshes and the rest.
    #[test]
    fn a_small_card_leaves_a_fifth_once_nothing_grows_at_once() {
        let card = video(1640 * MB, 1116 * MB);
        assert_eq!(texture_target(6 * GB, 416 * MB, card, false), 1640 * MB - 512 * MB - 700 * MB);
        assert_eq!(texture_target(6 * GB, 416 * MB, card, true), 1640 * MB / 5 * 4 - 700 * MB);
        // the least of each stays, and a larger card has the same as before
        assert_eq!(texture_target(6 * GB, 0, video(900 * MB, 300 * MB), true), 468 * MB);
        assert_eq!(texture_target(6 * GB, 0, video(GB, GB), true), MIN_TEXTURE_BYTES);
        for budget in [2560, 4000, 7000, 23_000] {
            let card = video(budget * MB, 900 * MB);
            let of = |steady| texture_target(16 * GB, 300 * MB, card, steady);
            assert_eq!(of(true), of(false), "{budget} MB");
        }
    }

    #[test]
    fn what_is_there_twice_for_a_moment_lowers_no_texture() {
        let read = |usage: u64, allocated: u64| VideoMemory {
            budget: 1640 * MB,
            usage: usage * MB,
            allocated: allocated * MB,
            shared_budget: 0,
            passing: 0,
        };
        let mut passing = Passing::default();
        let mut taken = |usage, allocated, pages: u64| {
            let v = passing.left_out(read(usage, allocated), pages * MB, 0);
            assert_eq!(v.budget, 1640 * MB);
            (v.usage / MB, v.allocated / MB)
        };
        assert_eq!(taken(1295, 1200, 242), (1295, 1200));
        // the old buffer and the new one, in one reading or two
        assert_eq!(taken(1887, 1790, 242), (1295, 1200));
        assert_eq!(taken(1887, 1790, 242), (1295, 1200));
        assert_eq!(taken(1373, 1280, 242), (1373, 1280));
        // what lasts counts at the third, and what goes at once
        assert_eq!(taken(1500, 1400, 242), (1373, 1280));
        assert_eq!(taken(1500, 1400, 242), (1373, 1280));
        assert_eq!(taken(1500, 1400, 242), (1500, 1400));
        assert_eq!(taken(1100, 1000, 242), (1100, 1000));
        // the textures' own part counts at once, whatever the rest does
        assert_eq!(taken(1200, 1100, 342), (1200, 1100));
        assert_eq!(taken(1400, 1300, 342), (1200, 1100));
        // (pages that the driver has not counted yet)
        assert_eq!(taken(300, 200, 342), (300, 200));
        // meshes on their way to memory of their size never count twice,
        // however long that takes, nor for nothing: the driver's figure is of a
        // moment ago, when others were
        let mut passing = Passing::default();
        for (then, now) in [(0, 32), (32, 32), (32, 32), (32, 32), (32, 9), (9, 0), (9, 0), (0, 0)] {
            let v = VideoMemory {
                passing: then * MB,
                ..read(1200 + then, 1100 + now)
            };
            let v = passing.left_out(v, 342 * MB, now * MB);
            assert_eq!((v.usage, v.allocated), (1200 * MB, 1100 * MB), "{then} MB twice then, {now} now");
        }
    }

    #[test]
    fn apu_combines_distinct_heaps_and_caps_texture_pages_to_shared_ram() {
        let apu = VideoMemory {
            budget: 8 * GB + 300 * MB,
            usage: 1800 * MB,
            allocated: 1800 * MB,
            shared_budget: 7800 * MB,
            passing: 0,
        };
        assert_eq!(texture_target(12 * GB, GB, Some(apu), false), 3124 * MB);

        let discrete = VideoMemory { shared_budget: 0, ..apu };
        assert_eq!(
            texture_target(12 * GB, GB, Some(discrete), false),
            (apu.budget / 5 * 4).min(apu.budget.saturating_sub(512 * MB)) - (apu.usage - GB)
        );

        let tight_shared = VideoMemory {
            budget: 2 * GB,
            usage: 0,
            allocated: 0,
            shared_budget: 100 * MB,
            passing: 0,
        };
        // never under the minimum, however tight the shared heap
        assert_eq!(texture_target(2 * GB, 0, Some(tight_shared), false), MIN_TEXTURE_BYTES);

        // a unified heap (Intel, RADV on APUs) is all "shared": it is the heap
        // the budget always counted, so the target stays as on main
        let unified = VideoMemory {
            budget: 7800 * MB,
            usage: 1800 * MB,
            allocated: 1800 * MB,
            shared_budget: 7800 * MB,
            passing: 0,
        };
        let as_before = VideoMemory {
            shared_budget: 0,
            ..unified
        };
        assert_eq!(
            texture_target(12 * GB, GB, Some(unified), false),
            texture_target(12 * GB, GB, Some(as_before), false)
        );
    }

    #[test]
    fn lowering_gives_back_only_what_is_over_the_goal() {
        // the grid case: 13 MB over a 4,167 MB target, pages 5 % larger
        // than the textures in them; 85 % of the target is 3,541 MB
        let lower = lowering_goal(4180 * MB, 3971 * MB, 4167 * MB);
        assert!(lower > 600 * MB && lower < 620 * MB, "{}", lower / MB);
        // under the goal: nothing
        assert_eq!(lowering_goal(3000 * MB, 2900 * MB, 4167 * MB), 0);
        assert_eq!(lowering_goal(0, 0, 4167 * MB), 0);
    }

    #[test]
    fn room_the_driver_counts_beyond_the_resources_leaves_less() {
        // 8 GB card: 3 GB of pages, 1.5 GB of render targets and geometry,
        // and 1 GB of free room in wgpu's blocks the driver counts too
        let v = |usage| {
            Some(VideoMemory {
                budget: 7 * GB + GB / 2,
                usage,
                allocated: 4 * GB + GB / 2,
                shared_budget: 0,
                passing: 0,
            })
        };
        assert_eq!(texture_target(6 * GB, 3 * GB, v(5 * GB + GB / 2), false), 6 * GB - GB / 2 - GB - GB);
        // the driver behind the counters (a buffer just created): the live
        // resources at least
        assert_eq!(texture_target(6 * GB, 3 * GB, v(4 * GB), false), 6 * GB - GB / 2 - GB);
    }

    #[test]
    fn an_oversubscribed_card_takes_its_excess_from_the_pages() {
        let mut relief = Relief::default();
        assert_eq!(relieve(4000 * MB, relief.update(1, 3000 * MB, 0)), 4000 * MB);
        assert_eq!(relieve(4000 * MB, relief.update(2, 3000 * MB, 500 * MB)), 2500 * MB);
        // the target when it is lower already
        assert_eq!(relieve(2000 * MB, relief.update(3, 3000 * MB, 500 * MB)), 2000 * MB);
        // the minimum when little is left
        assert_eq!(relieve(4000 * MB, relief.update(4, 300 * MB, 500 * MB)), MIN_TEXTURE_BYTES);
    }

    #[test]
    fn a_reading_is_taken_off_the_pages_once() {
        let mut relief = Relief::default();
        // the reading 5 found 500 MB to give back with 3000 MB held
        assert_eq!(relief.update(5, 3000 * MB, 500 * MB), Some(2500 * MB));
        // the passes until the next reading hold 2900, 2700, 2500 MB: the
        // limit stays where the reading put it instead of falling by 500 MB
        // each time
        for pages in [2900, 2700, 2500] {
            assert_eq!(relief.update(5, pages * MB, 500 * MB), Some(2500 * MB));
        }
        // the next reading sees what was freed
        assert_eq!(relief.update(6, 2500 * MB, 200 * MB), Some(2300 * MB));
        // and the card with room again
        assert_eq!(relief.update(7, 2300 * MB, 0), None);
        assert_eq!(relief.update(7, 2300 * MB, 400 * MB), None);
    }

    #[test]
    fn the_target_drops_at_once_and_rises_slowly() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = TargetRamp::default();
        // the first figure is taken as it is
        assert_eq!(r.update(4400 * MB, t0), 4400 * MB);
        assert_eq!(r.update(1600 * MB, t0 + s(1)), 1600 * MB);
        // the budget jumps: 256 MB a second
        assert_eq!(r.update(4400 * MB, t0 + s(2)), 1600 * MB + 256 * MB);
        assert_eq!(r.update(4400 * MB, t0 + s(4)), 1856 * MB + 512 * MB);
        // a dip counts at once and the climb starts from it
        assert_eq!(r.update(2000 * MB, t0 + s(5)), 2000 * MB);
        // never past the target itself
        assert_eq!(r.update(2100 * MB, t0 + s(60)), 2100 * MB);
    }

    #[test]
    fn steps_drop_levels_out_of_view_first() {
        let close = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4;
        let r2 = std::f32::consts::SQRT_2;
        assert!(close(dropped(0), (1.0, 1.0)));
        // down to the size on screen, nothing more
        assert!(close(dropped(1), (1.0, 1.0)));
        // out of view: half a level, a level, before anything in view
        assert!(close(dropped(2), (1.0, r2)));
        assert!(close(dropped(3), (1.0, 2.0)));
        assert!(close(dropped(4), (r2, 2.0 * r2)));
        // two levels at most, as Firestorm's bias
        assert!(close(dropped(MAX_PRESSURE), (4.0, 4.0)));
        assert!(close(dropped(99), dropped(MAX_PRESSURE)));
        // never more in view than out of view, never less than the step
        // before, half a level at a time
        for s in 1..=MAX_PRESSURE {
            let ((v, a), (pv, pa)) = (dropped(s), dropped(s - 1));
            assert!(v <= a + 1e-4 && v >= pv && a >= pa, "step {s}");
            assert!(v / pv < r2 + 1e-4 && a / pa < r2 + 1e-4, "step {s}");
        }
    }

    fn reading(used: u64, settled: bool, below: u64) -> Reading {
        Reading {
            used,
            target: 1000,
            settled,
            below,
        }
    }

    #[test]
    fn pressure_rises_while_reductions_never_end() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(1200, false, 1200)), 1);
        // a busy place: new reductions at every pass, never settled
        assert_eq!(p.update(t0 + ms(2900), reading(1200, false, 1200)), 1);
        assert_eq!(p.update(t0 + ms(3000), reading(1200, false, 1200)), 2);
        assert_eq!(p.update(t0 + ms(5900), reading(1200, false, 1200)), 2);
        assert_eq!(p.update(t0 + ms(6000), reading(1200, false, 1200)), 3);
        // settled again: back to a second
        assert_eq!(p.update(t0 + ms(7000), reading(1200, true, 1200)), 4);
    }

    #[test]
    fn pressure_starts_at_once_and_rises_a_step_at_a_time() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(900, true, 900)), 0);
        // above the target: textures come down to their size on screen
        assert_eq!(p.update(t0 + s(1), reading(1200, true, 1200)), 1);
        // not again before a second, nor while reductions are still waiting
        assert_eq!(p.update(t0 + Duration::from_millis(1500), reading(1200, true, 1200)), 1);
        assert_eq!(p.update(t0 + s(3), reading(1200, false, 1200)), 1);
        assert_eq!(p.update(t0 + s(4), reading(1100, true, 1200)), 2);
        assert_eq!(p.update(t0 + Duration::from_millis(4500), reading(1100, true, 1200)), 2);
        assert_eq!(p.update(t0 + s(6), reading(1100, true, 1200)), 3);
        assert_eq!(p.update(t0 + s(8), reading(1100, true, 1200)), 4);
        // up to the last step, no further
        for i in 0..10 {
            p.update(t0 + s(10 + 2 * i), reading(1100, true, 1200));
        }
        assert_eq!(p.step(), MAX_PRESSURE);
    }

    #[test]
    fn a_dip_under_the_target_restarts_the_wait() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(1200, true, 0)), 1);
        assert_eq!(p.update(t0 + ms(1900), reading(950, true, 2000)), 1);
        // above again: a full second from here
        assert_eq!(p.update(t0 + ms(2000), reading(1200, true, 0)), 1);
        assert_eq!(p.update(t0 + ms(2900), reading(1200, true, 0)), 1);
        assert_eq!(p.update(t0 + ms(3100), reading(1200, true, 0)), 2);
    }

    #[test]
    fn pressure_falls_only_when_the_step_below_fits() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        p.update(t0, reading(1200, true, 0));
        p.update(t0 + s(2), reading(1200, true, 0));
        assert_eq!(p.step(), 2);
        // between 90 % and the target: held
        assert_eq!(p.update(t0 + s(30), reading(950, true, 100)), 2);
        // free, but the textures would fill the memory again one step below
        assert_eq!(p.update(t0 + s(31), reading(600, true, 1300)), 2);
        assert_eq!(p.update(t0 + s(32), reading(600, true, 950)), 2);
        // they fit: one step, then the next after the same wait
        assert_eq!(p.update(t0 + s(33), reading(600, true, 800)), 1);
        assert_eq!(p.update(t0 + s(35), reading(800, true, 800)), 1);
        assert_eq!(p.update(t0 + s(38), reading(800, true, 800)), 0);
        assert_eq!(p.update(t0 + s(60), reading(800, true, 800)), 0);
    }

    #[test]
    fn step_one_waits_while_the_textures_would_load_back_over_the_target() {
        // run D on the grid, scaled to a target of 1000: step 1 brought the
        // pages to 869 (under the 900 a step down waits for), but the
        // textures lowered there want 1000 again at step 0
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(1007, true, 1007)), 1);
        let below = below_estimate(1000, 869, 869);
        assert_eq!(below, 1000);
        for t in [6, 20, 60] {
            assert_eq!(p.update(t0 + s(t), reading(869, true, below)), 1, "at {t} s");
        }
        // the scene shrinks (the camera turned away): it fits one step down
        assert_eq!(p.update(t0 + s(70), reading(800, true, below_estimate(850, 800, 800))), 0);
        // the free room of the pages counts as it is now
        assert_eq!(below_estimate(850, 1000, 800), 1062);
    }

    #[test]
    fn the_step_held_for_a_window_stepped_back_says_why_unless_the_memory_is_short() {
        assert_eq!(stepped_back(false, false, true, false), None, "nothing held");
        assert_eq!(stepped_back(true, false, true, true), Some(SteppedBack::GamingMode));
        assert_eq!(stepped_back(true, false, false, true), Some(SteppedBack::Minimized));
        assert_eq!(stepped_back(true, false, false, false), Some(SteppedBack::Behind));
        assert_eq!(
            stepped_back(true, true, true, false),
            None,
            "past the driver's budget: a real shortage"
        );
    }

    #[test]
    fn a_window_behind_for_a_minute_or_minimised_for_a_second_gives_its_textures_back() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut b = Background::default();
        assert!(!b.update(t0, true, false, false));
        // in the background: a minute, as TextureDiscardBackgroundedTime
        assert!(!b.update(t0 + s(1), false, false, false));
        assert!(!b.update(t0 + s(60), false, false, false));
        assert!(b.update(t0 + s(61), false, false, false));
        // in front again: at once, and the minute starts over
        assert!(!b.update(t0 + s(62), true, false, false));
        assert!(!b.update(t0 + s(63), false, false, false));
        assert!(!b.update(t0 + s(100), false, false, false));
        // minimised: a second, as TextureDiscardMinimizedTime
        let mut m = Background::default();
        assert!(!m.update(t0, false, true, false));
        assert!(m.update(t0 + s(1), false, true, false));
        // minimised even with the focus (restored, not yet in front)
        let mut f = Background::default();
        assert!(!f.update(t0, true, true, false));
        assert!(f.update(t0 + s(2), true, true, false));
        // gaming mode counts as minimised, in front (Textures::set_stepped_back):
        // a second, then back once it ends
        let mut g = Background::default();
        assert!(!g.update(t0, true, true, false));
        assert!(g.update(t0 + MINIMIZED_AFTER, true, true, false));
        assert!(g.update(t0 + s(30), true, true, false), "they stay gone while it lasts");
        assert!(!g.update(t0 + s(31), true, false, false), "it ended: textures load again");
    }

    /// Gaming mode lets every texture go, the bakes too, as the pause
    /// behind does (#4155); a window only minimised or behind keeps its
    /// bakes, as in the Legacy Viewer, and its 3D drawing.
    #[test]
    fn gaming_mode_drops_every_texture_without_pausing_the_drawing() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        // gaming mode: its second, then everything goes until it ends
        let mut g = Background::default();
        g.update(t0, true, true, false);
        assert!(!g.drops_all(true), "not before its textures go");
        assert_eq!((g.away(), g.least(true)), (false, 1.0));
        g.update(t0 + MINIMIZED_AFTER, true, true, false);
        assert!(g.drops_all(true));
        assert_eq!((g.away(), g.least(true)), (true, f32::INFINITY));
        assert!(!g.paused(), "gaming mode pauses the drawing itself, under budget");
        g.update(t0 + s(30), true, false, false);
        assert!(!g.drops_all(true), "it ended");
        assert_eq!((g.away(), g.least(true)), (false, 1.0));
        // minimised alone: the objects' textures go, the bakes stay
        let mut m = Background::default();
        m.update(t0, false, true, false);
        assert!(m.update(t0 + MINIMIZED_AFTER, false, true, false));
        assert!(!m.drops_all(false));
        assert_eq!(m.least(false), BEHIND);
        // past the driver's budget behind: everything goes, gaming mode or not
        let mut c = Background::default();
        c.update(t0, false, false, true);
        assert!(c.paused());
        assert!(c.drops_all(false) && c.drops_all(true));
        assert_eq!(c.least(false), f32::INFINITY);
    }

    #[test]
    fn a_held_window_stays_at_the_highest_step_and_comes_back_to_its_own() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(1007, true, 1007)), 1);
        p.hold_max(t0 + s(1));
        assert!(p.held());
        assert_eq!((p.step(), p.called_for()), (MAX_PRESSURE, 1));
        // readings change nothing while held, under the target or over it
        assert_eq!(p.update(t0 + s(20), reading(100, true, 100)), MAX_PRESSURE);
        assert_eq!(p.update(t0 + s(30), reading(2000, true, 2000)), MAX_PRESSURE);
        // holding again keeps the step it came from
        p.hold_max(t0 + s(31));
        p.release(t0 + s(40));
        assert!(!p.held());
        assert_eq!(p.step(), 1);
        // then the usual rules: no step down before LOWER_AFTER
        assert_eq!(p.update(t0 + s(42), reading(100, true, 100)), 1);
        assert_eq!(p.update(t0 + s(46), reading(100, true, 100)), 0);
        // releasing what is not held changes nothing
        p.release(t0 + s(50));
        assert_eq!(p.step(), 0);
        // behind with room for all: the memory calls for nothing
        p.hold_max(t0 + s(51));
        assert_eq!((p.step(), p.called_for()), (MAX_PRESSURE, 0));
    }

    /// `Textures::press` one pass: the state as filmed, then the update.
    fn pass(b: &mut Background, now: Instant, window: (bool, bool), filming: bool, crowded: bool) -> bool {
        let (in_front, minimized) = b.filmed(window.0, window.1, filming, crowded);
        b.update(now, in_front, minimized, crowded)
    }

    #[test]
    fn a_window_filmed_behind_keeps_its_textures_until_the_film_ends() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let (behind, minimized) = ((false, false), (false, true));
        let mut b = Background::default();
        for at in 0..300 {
            assert!(!pass(&mut b, t0 + s(at), behind, true, false), "behind at {at} s");
            assert!(!pass(&mut b, t0 + s(at), minimized, true, false), "minimised at {at} s");
        }
        // the film over (finished, stopped or failed): the usual minute from
        // there, the usual second when minimised
        assert!(!pass(&mut b, t0 + s(300), behind, false, false));
        assert!(!pass(&mut b, t0 + s(359), behind, false, false));
        assert!(pass(&mut b, t0 + s(360), behind, false, false));
        let mut m = Background::default();
        assert!(!pass(&mut m, t0, minimized, true, false));
        assert!(!pass(&mut m, t0 + s(1), minimized, false, false));
        assert!(pass(&mut m, t0 + s(2), minimized, false, false));
        // a film begun with the textures gone has them back
        assert!(!pass(&mut b, t0 + s(361), behind, true, false));
    }

    #[test]
    fn a_window_filmed_behind_past_the_budget_gives_way_as_without_a_film() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let behind = (false, false);
        let mut b = Background::default();
        assert!(!pass(&mut b, t0, behind, true, false));
        assert!(pass(&mut b, t0 + s(1), behind, true, true));
        assert!(b.paused());
        // their going brings the viewer under the budget: not back at once,
        // or they would come and go for the whole film
        assert!(pass(&mut b, t0 + s(2), behind, true, false));
        assert!(b.paused());
        // in front, as ever
        assert!(!pass(&mut b, t0 + s(3), (true, false), true, true));
        assert!(!b.paused());
    }

    #[test]
    fn a_live_recording_behind_is_drawn_past_the_budget() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let pass = |b: &mut Background, at, (in_front, minimized), film, crowded| {
            let (in_front, minimized) = b.shown_as(in_front, minimized, film, crowded);
            b.update(t0 + s(at), in_front, minimized, crowded)
        };
        let (behind, minimized) = ((false, false), (false, true));
        let mut b = Background::default();
        for at in 0..5 {
            assert!(!pass(&mut b, at, behind, Film::Live, true), "behind at {at} s");
            assert!(!pass(&mut b, at, minimized, Film::Live, true), "minimised at {at} s");
            assert!(!b.paused());
        }
        // it ends, or is stopped: the textures go and the drawing pauses at
        // once, as without a film
        assert!(pass(&mut b, 5, behind, Film::None, true));
        assert!(b.paused());
        // begun with the drawing paused, whatever the memory does since: back
        assert!(!pass(&mut b, 6, behind, Film::Live, true));
        assert!(!b.paused());
        // the offline render gives way and waits
        assert!(pass(&mut b, 7, behind, Film::Render, true));
        assert!(b.paused());
        assert!(pass(&mut b, 8, behind, Film::Render, false));
        assert!(b.paused());
    }

    #[test]
    fn a_live_recording_stops_once_the_memory_stays_short() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // four readings a second, all past the budget: 10 s
        let stops = |crowded: &dyn Fn(u64) -> bool| {
            let mut short = FilmShort::default();
            (0..240).map(|n| n * 250).find(|&ms| short.update(at(ms), Some(crowded(ms))))
        };
        assert_eq!(stops(&|_| true), Some(10_000));
        // the textures make room in time, and later once more
        assert_eq!(stops(&|ms| ms % 30_000 < 9_000), None);
        // short three quarters of the time, no single stretch long enough
        assert_eq!(stops(&|ms| ms % 4_000 < 3_000).map(|ms| ms / 1000), Some(18));
        // in front for a moment, or the film over: counted anew
        let mut short = FilmShort::default();
        for n in 0..39 {
            assert!(!short.update(at(n * 250), Some(true)));
        }
        assert!(!short.update(at(9_750), None));
        assert!(!short.update(at(10_000), Some(true)));
        assert!(!short.update(at(19_750), Some(true)), "a long stall counts for 2 s");
    }

    #[test]
    fn a_window_behind_gives_its_textures_back_at_once_while_the_memory_is_short() {
        // run F: the second viewer arrives while the first is behind;
        // the card was full long before the minute
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut b = Background::default();
        assert!(!b.update(t0, false, false, false));
        assert!(!b.paused());
        assert!(b.update(t0 + s(5), false, false, true));
        assert!(b.paused(), "past the budget behind: the 3D drawing pauses");
        // back under the budget once they went: still gone while behind
        assert!(b.update(t0 + s(6), false, false, false));
        assert!(b.paused());
        // in front, crowded or not: its textures stay, the drawing resumes
        assert!(!b.update(t0 + s(7), true, false, true));
        assert!(!b.paused());
        // behind again, not crowded: the Legacy minute again, still drawing
        assert!(!b.update(t0 + s(8), false, false, false));
        assert!(!b.update(t0 + s(60), false, false, false));
        assert!(b.update(t0 + s(69), false, false, false));
        assert!(!b.paused(), "the Legacy minute alone does not pause");
        // minimised and crowded: at once too
        let mut m = Background::default();
        assert!(m.update(t0, true, true, true));
    }
}

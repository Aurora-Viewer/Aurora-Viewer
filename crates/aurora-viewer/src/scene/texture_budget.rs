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
//! What Firestorm does (LLViewerTexture::updateClass and
//! LLViewerTextureList::updateImageDecodePriority in
//! indra/newview/llviewertexture.cpp and llviewertexturelist.cpp,
//! LLImageGL::scaleDown in indra/llrender/llimagegl.cpp, originally LGPL
//! 2.1), kept here:
//! - without memory pressure nothing loaded is lowered (its virtual size is a
//!   running maximum);
//! - the target is the video memory budget less 512 MB, at most 80 % of it,
//!   never under 768 MB; the pressure rises only after a second above it and
//!   falls only under 90 % of it;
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
//!   without waiting its minute.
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

/// Half levels that can be added below the highest step's own, when the
/// textures are still over their target once that step has settled: a
/// close 2048 texture otherwise keeps its level for ever (the highest step
/// takes at most two levels under the size on screen), and a dense scene
/// held far more than a manual budget, the card spilling into system
/// memory. Not in Firestorm or the Second Life viewer.
pub const MAX_EXHAUSTED: u8 = 6;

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

/// The textures keep at least this much, whatever else fills the memory.
const MIN_TEXTURE_BYTES: u64 = 256 * MB;

/// What divides the size on screen of the textures at a pressure step: (in
/// view, out of view), a factor of √2 per half level dropped.
pub fn dropped(pressure: u8) -> (f32, f32) {
    let (in_view, away) = DROPPED[pressure.min(MAX_PRESSURE) as usize];
    let divisor = |half_levels: u8| std::f32::consts::SQRT_2.powi(half_levels as i32);
    (divisor(in_view), divisor(away))
}

/// [`dropped`] with `extra` more half levels in view and out of view, only
/// at the highest step (the exhausted state of [`Pressure::exhausted`]);
/// steps 0 to 6 are as [`dropped`] gives them.
pub fn dropped_exhausted(pressure: u8, extra: u8) -> (f32, f32) {
    if pressure < MAX_PRESSURE || extra == 0 {
        return dropped(pressure);
    }
    let (in_view, away) = DROPPED[MAX_PRESSURE as usize];
    let extra = extra.min(MAX_EXHAUSTED);
    let divisor = |half_levels: u8| std::f32::consts::SQRT_2.powi(half_levels as i32);
    (divisor(in_view + extra), divisor(away + extra))
}

/// Bytes of the textures to lower under pressure: what brings the pages
/// down to 85 % of the target, under the 90 % a step down waits for, told in
/// bytes of textures (`live`) rather than of pages, which hold free room on
/// top that compaction gives back.
pub fn lowering_goal(used: u64, live: u64, target: u64) -> u64 {
    let goal = target / 100 * 85;
    (used.saturating_sub(goal) as f64 * live as f64 / used.max(1) as f64) as u64
}

/// Uploads smaller than this may always take a new page: their pages are
/// small, and holding them back would starve the little textures (names,
/// icons, distant detail) for little memory.
const SMALL_UPLOAD_BYTES: u64 = 256 * 1024;

/// Whether an upload that needs a new page waits for the pages to come back
/// under their target. The pressure steps lower what the pages hold, but
/// each one waits for the one before to settle, and a dense arrival loads
/// textures far faster than that: the pages grew 40 % past the target before
/// step 7, the driver stalled for seconds and the card stopped answering.
/// Uploads that reuse a free layer are never held (they add nothing), nor
/// are small ones, nor `essential` ones (the avatar's own bakes, interface
/// images, textures that nothing can load without). Waiting costs only the
/// decoded texels in memory: lowering frees layers, the uploads that wait
/// fill them, and the pages stay at the target instead of past it. Not in
/// Firestorm or the Second Life viewer, which reduce discard levels only.
pub fn holds_new_page(used: u64, target: u64, upload_bytes: u64, essential: bool) -> bool {
    // Same boundary as a pressure rise: hold only once past the target, not
    // when used equals it.
    !essential && upload_bytes > SMALL_UPLOAD_BYTES && used > target
}

/// A held upload finer than the level the texture wants now cannot go
/// (it needs a new page while the pages are over the target) and would
/// keep the streamer from decoding the coarser level: the waiting upload
/// covers that coarser want. Drop it so the coarser decode can proceed.
/// An upload that still fits a free layer is not held and still goes,
/// even when the want has become coarser.
pub fn held_upload_obsolete(discard: u8, want: u8) -> bool {
    discard < want
}

/// Held-by-budget uploads wait for lowering to free layers, not for a
/// page the page thread is making. Counting them as page waits would
/// stop the upload walk after a few sizes and starve essential uploads
/// behind them (bakes, the interface, boosted and urgent textures).
pub fn held_upload_counts_as_page_wait() -> bool {
    false
}

/// Whether an upload that would be held if it needed a new page may
/// still ask for a spare page. Over the target, a free matching layer
/// lets the upload go, but a speculative spare would grow the pages
/// past the budget. Existing free layers and already-created spares
/// stay usable.
pub fn speculate_spare_page(held_class: bool) -> bool {
    !held_class
}

/// The viewer's own memory is over its budget as of the last budget
/// pass: past the driver's budget, or the pages over their target.
/// The highest pressure step can stay after the pages fall back under
/// the target (the step comes down only under 90 % of it); that retained
/// pressure is not a current overage.
pub fn memory_over_budget(crowded: bool, used: u64, target: u64) -> bool {
    crowded || used > target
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
/// megabytes, whatever the setting and the driver say (tests of the budget
/// on any machine).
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
pub fn texture_target(setting: u64, pages: u64, video: Option<VideoMemory>) -> u64 {
    let Some(v) = video else {
        return setting;
    };
    // target = max(min(budget - 512, budget * 0.8), MIN_VRAM_BUDGET)
    let process = v.budget.saturating_sub(512 * MB).min(v.budget / 5 * 4).max(768 * MB);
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

/// The step held for a window in the background ([`Pressure::held`]),
/// and why; None when nothing holds it, or when the viewer is past the
/// driver's budget now (`crowded`, the reading of this pass): the memory
/// is short then, as the monitor's warning says.
pub fn stepped_back(held: bool, crowded: bool, gaming_mode: bool, minimized: bool) -> Option<SteppedBack> {
    if !held || crowded {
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
    /// Half levels added to the highest step while the pages stay over the
    /// target ([`Pressure::exhausted`]).
    extra: u8,
    /// When the step or `extra` last changed.
    extra_changed: Instant,
}

impl Pressure {
    pub fn new(now: Instant) -> Self {
        Pressure {
            step: 0,
            over_since: None,
            changed: now,
            held: None,
            extra: 0,
            extra_changed: now,
        }
    }

    /// Half levels taken below the highest step's own: 0 except when the
    /// textures are still over their target at the highest step, not held
    /// for a window in the background.
    pub fn exhausted(&self) -> u8 {
        self.extra
    }

    pub fn step(&self) -> u8 {
        self.step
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
            self.extra = 0;
            self.extra_changed = now;
            self.over_since = None;
        }
    }

    /// The window is in front again: back to the step it was at, the usual
    /// rules taking over from there (the Legacy Viewer restores its bias).
    pub fn release(&mut self, now: Instant) {
        if let Some(step) = self.held.take() {
            self.step = step;
            self.changed = now;
            self.extra = 0;
            self.extra_changed = now;
            self.over_since = None;
        }
    }

    /// The step for this reading. Up: at once from none (textures only come
    /// down to their size on screen), then one step each time the memory is
    /// still above the target a second after the step was fully applied,
    /// or [`RAISE_UNSETTLED_AFTER`] after it if it never is. Down: under
    /// 90 % of the target for a while, and only if the textures would still
    /// fit there one step below. At the highest step, still above the target
    /// once it has settled (or [`RAISE_UNSETTLED_AFTER`] after the last
    /// change), one or two more half levels each time up to
    /// [`MAX_EXHAUSTED`] (two when 25 % over); given back one at a time,
    /// [`LOWER_AFTER`] apart, under 90 % of the target, before the step
    /// itself falls.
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
                self.extra_changed = now;
            } else if self.step == MAX_PRESSURE && self.extra < MAX_EXHAUSTED && waited {
                let since = now.duration_since(self.extra_changed);
                if (r.settled && since >= RAISE_AFTER) || since >= RAISE_UNSETTLED_AFTER {
                    let more = if r.used > r.target / 4 * 5 { 2 } else { 1 };
                    self.extra = (self.extra + more).min(MAX_EXHAUSTED);
                    self.extra_changed = now;
                }
            }
        } else {
            self.over_since = None;
            if self.extra > 0 {
                if r.used < free && now.duration_since(self.extra_changed) >= LOWER_AFTER {
                    self.extra -= 1;
                    self.extra_changed = now;
                    self.changed = now;
                }
            } else if self.step > 0 && r.used < free && r.below < free && now.duration_since(self.changed) >= LOWER_AFTER {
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
        })
    }

    #[test]
    fn target_is_the_setting_while_the_card_has_room() {
        // 24 GB card, 16.8 GB for textures, 1 GB of render targets
        assert_eq!(texture_target(16 * GB, 4 * GB, video(23 * GB, 5 * GB)), 16 * GB);
        // no figures from the driver: the setting alone
        assert_eq!(texture_target(3 * GB, 9 * GB, None), 3 * GB);
    }

    #[test]
    fn an_integrated_gpu_keeps_its_setting_until_the_shared_memory_runs_short() {
        // a Radeon 610M under RADV: 21,982 MB of budget for 522 MB used
        // (the system's memory) leaves the 2 GB of auto_texture_budget
        let setting = 2 * GB;
        assert_eq!(texture_target(setting, 4 * MB, video(21_982 * MB, 522 * MB)), setting);
        // the other programs fill the memory: the budget says so
        assert_eq!(texture_target(setting, GB, video(2 * GB, GB + GB / 2)), GB);
    }

    #[test]
    fn target_leaves_room_for_the_rest_of_the_process() {
        // 8 GB card: the process may hold 80 % of the 7.5 GB it is given;
        // with 1.5 GB of render targets and geometry, textures get the rest
        let t = texture_target(6 * GB, 4 * GB, video(7 * GB + GB / 2, 5 * GB + GB / 2));
        assert_eq!(t, 6 * GB - GB / 2 - GB);
        // another program takes the card: the budget given to us falls,
        // the textures follow
        let t = texture_target(6 * GB, 4 * GB, video(4 * GB, 5 * GB + GB / 2));
        assert_eq!(t, (4 * GB / 5 * 4) - (GB + GB / 2));
        // small budgets: 512 MB are left free rather than 20 %, never
        // under 768 MB for the process nor 256 MB for the textures
        assert_eq!(texture_target(6 * GB, 0, video(2 * GB, 0)), 2 * GB - 512 * MB);
        assert_eq!(texture_target(6 * GB, 100 * MB, video(GB, 900 * MB)), 256 * MB);
    }

    #[test]
    fn apu_combines_distinct_heaps_and_caps_texture_pages_to_shared_ram() {
        let apu = VideoMemory {
            budget: 8 * GB + 300 * MB,
            usage: 1800 * MB,
            allocated: 1800 * MB,
            shared_budget: 7800 * MB,
        };
        assert_eq!(texture_target(12 * GB, GB, Some(apu)), 3124 * MB);

        let discrete = VideoMemory { shared_budget: 0, ..apu };
        assert_eq!(
            texture_target(12 * GB, GB, Some(discrete)),
            (apu.budget / 5 * 4).min(apu.budget.saturating_sub(512 * MB)) - (apu.usage - GB)
        );

        let tight_shared = VideoMemory {
            budget: 2 * GB,
            usage: 0,
            allocated: 0,
            shared_budget: 100 * MB,
        };
        // never under the minimum, however tight the shared heap
        assert_eq!(texture_target(2 * GB, 0, Some(tight_shared)), MIN_TEXTURE_BYTES);

        // a unified heap (Intel, RADV on APUs) is all "shared": it is the heap
        // the budget always counted, so the target stays as on main
        let unified = VideoMemory {
            budget: 7800 * MB,
            usage: 1800 * MB,
            allocated: 1800 * MB,
            shared_budget: 7800 * MB,
        };
        let as_before = VideoMemory {
            shared_budget: 0,
            ..unified
        };
        assert_eq!(
            texture_target(12 * GB, GB, Some(unified)),
            texture_target(12 * GB, GB, Some(as_before))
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
            })
        };
        assert_eq!(texture_target(6 * GB, 3 * GB, v(5 * GB + GB / 2)), 6 * GB - GB / 2 - GB - GB);
        // the driver behind the counters (a buffer just created): the live
        // resources at least
        assert_eq!(texture_target(6 * GB, 3 * GB, v(4 * GB)), 6 * GB - GB / 2 - GB);
    }

    #[test]
    fn an_oversubscribed_card_takes_its_excess_from_the_pages() {
        let mut relief = Relief::default();
        assert_eq!(relieve(4000 * MB, relief.update(1, 3000 * MB, 0)), 4000 * MB);
        assert_eq!(relieve(4000 * MB, relief.update(2, 3000 * MB, 500 * MB)), 2500 * MB);
        // the target when it is lower already
        assert_eq!(relieve(2000 * MB, relief.update(3, 3000 * MB, 500 * MB)), 2000 * MB);
        // the minimum when little is left
        assert_eq!(relieve(4000 * MB, relief.update(4, 300 * MB, 500 * MB)), 256 * MB);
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
    fn new_pages_wait_while_the_pages_are_over_their_target() {
        let big = 4 * MB;
        // under the target: nothing waits
        assert!(!holds_new_page(5000 * MB, 6000 * MB, big, false));
        // at the target: still goes (same boundary as a pressure rise)
        assert!(!holds_new_page(6000 * MB, 6000 * MB, big, false));
        // over it (the report: 8,126 MB of pages for 5,787 MB): held
        assert!(holds_new_page(8126 * MB, 5787 * MB, big, false));
        // little textures and essential ones always go
        assert!(!holds_new_page(8126 * MB, 5787 * MB, SMALL_UPLOAD_BYTES, false));
        assert!(!holds_new_page(8126 * MB, 5787 * MB, big, true));
        // lowering brings the pages under the target: the waiting uploads go
        assert!(!holds_new_page(5786 * MB, 5787 * MB, big, false));
    }

    #[test]
    fn a_held_upload_finer_than_the_want_is_obsolete() {
        // discard 0 waiting, want now 2: the held fine upload is obsolete
        assert!(held_upload_obsolete(0, 2));
        assert!(held_upload_obsolete(1, 2));
        // still the wanted level, or coarser: keep it
        assert!(!held_upload_obsolete(2, 2));
        assert!(!held_upload_obsolete(3, 2));
    }

    #[test]
    fn held_uploads_do_not_count_as_page_waits() {
        // 16 distinct held sizes would otherwise exhaust PAGE_WAITS and
        // stop the walk before essential uploads behind them
        assert!(!held_upload_counts_as_page_wait());
    }

    #[test]
    fn speculative_spare_pages_wait_with_held_class_uploads() {
        assert!(speculate_spare_page(false), "under the target, ask ahead as before");
        assert!(!speculate_spare_page(true), "over the target, no speculative spare");
    }

    #[test]
    fn memory_over_budget_follows_the_current_reading_not_retained_pressure() {
        let target = 1000 * MB;
        // pages over the target, or the driver over its budget
        assert!(memory_over_budget(false, target + 1, target));
        assert!(memory_over_budget(true, target - 1, target));
        // 95 % of the target: the highest step can still be held, but the
        // memory is not over budget
        assert!(!memory_over_budget(false, target / 100 * 95, target));
        assert!(!memory_over_budget(false, target, target));
    }

    #[test]
    fn holding_new_pages_leaves_the_highest_step_lowering_unchanged() {
        // the highest step still adds its extra half levels over the target
        // (the gate only decides uploads, not what is lowered)
        assert!(dropped_exhausted(MAX_PRESSURE, 2).0 > dropped(MAX_PRESSURE).0);
        assert_eq!(dropped_exhausted(4, 2), dropped(4));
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
        g.update(t0 + MINIMIZED_AFTER, true, true, false);
        assert!(g.drops_all(true));
        assert!(!g.paused(), "gaming mode pauses the drawing itself, under budget");
        g.update(t0 + s(30), true, false, false);
        assert!(!g.drops_all(true), "it ended");
        // minimised alone: the objects' textures go, the bakes stay
        let mut m = Background::default();
        m.update(t0, false, true, false);
        assert!(m.update(t0 + MINIMIZED_AFTER, false, true, false));
        assert!(!m.drops_all(false));
        // past the driver's budget behind: everything goes, gaming mode or not
        let mut c = Background::default();
        c.update(t0, false, false, true);
        assert!(c.paused());
        assert!(c.drops_all(false) && c.drops_all(true));
    }

    #[test]
    fn a_held_window_stays_at_the_highest_step_and_comes_back_to_its_own() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        assert_eq!(p.update(t0, reading(1007, true, 1007)), 1);
        p.hold_max(t0 + s(1));
        assert!(p.held());
        assert_eq!(p.step(), MAX_PRESSURE);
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

    /// A pressure at the highest step since `t0`, the pages over the target.
    fn at_highest(t0: Instant) -> Pressure {
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        let mut i = 0;
        while p.step() < MAX_PRESSURE {
            p.update(t0 + s(2 * i), reading(1100, true, 1200));
            i += 1;
        }
        assert_eq!(p.exhausted(), 0, "nothing extra by the step itself");
        p
    }

    #[test]
    fn extra_half_levels_come_only_at_the_highest_step_while_over_the_target() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = Pressure::new(t0);
        // steps 0 to 6: however long above the target, nothing extra
        for i in 0..2 * MAX_PRESSURE as u64 {
            p.update(t0 + s(2 * i), reading(1100, true, 1200));
            if p.step() < MAX_PRESSURE {
                assert_eq!(p.exhausted(), 0, "step {}", p.step());
            }
        }
        assert_eq!(p.step(), MAX_PRESSURE);
        let t = t0 + s(100);
        let mut p = at_highest(t);
        // settled and a second since the step: one more half level
        let ms = Duration::from_millis;
        assert_eq!(p.update(t + s(40), reading(1100, true, 1200)), MAX_PRESSURE);
        assert_eq!(p.exhausted(), 1);
        // not again before a second
        p.update(t + ms(40_500), reading(1100, true, 1200));
        assert_eq!(p.exhausted(), 1);
        // not settled: it waits the three seconds
        p.update(t + ms(42_900), reading(1100, false, 1200));
        assert_eq!(p.exhausted(), 1);
        p.update(t + s(43), reading(1100, false, 1200));
        assert_eq!(p.exhausted(), 2);
        // far over (25 %): two at a time, up to the ceiling and no more
        p.update(t + s(46), reading(1400, true, 1200));
        assert_eq!(p.exhausted(), 4);
        for i in 0..10 {
            p.update(t + s(48 + 2 * i), reading(1400, true, 1200));
        }
        assert_eq!(p.exhausted(), MAX_EXHAUSTED);
    }

    #[test]
    fn no_extra_half_levels_under_the_target_or_held() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = at_highest(t0);
        for i in 0..10 {
            p.update(t0 + s(40 + 2 * i), reading(900, true, 900));
        }
        assert_eq!(p.exhausted(), 0);
        // held for a window in the background: none, whatever the readings
        p.update(t0 + s(100), reading(1100, true, 1200));
        p.hold_max(t0 + s(101));
        for i in 0..10 {
            p.update(t0 + s(102 + 2 * i), reading(2000, true, 2000));
        }
        assert_eq!(p.exhausted(), 0);
        p.release(t0 + s(130));
        assert_eq!(p.exhausted(), 0);
    }

    #[test]
    fn extra_half_levels_are_given_back_slowly_under_90_percent() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = at_highest(t0);
        let t = t0 + s(40);
        p.update(t, reading(1400, true, 1200));
        p.update(t + s(2), reading(1400, true, 1200));
        assert_eq!(p.exhausted(), 4);
        // under the target but over 90 %: held
        p.update(t + s(30), reading(950, true, 950));
        assert_eq!(p.exhausted(), 4);
        // under 90 %: one at a time, LOWER_AFTER apart, the step stays
        p.update(t + s(31), reading(800, true, 800));
        assert_eq!(p.exhausted(), 3);
        p.update(t + s(33), reading(800, true, 800));
        assert_eq!(p.exhausted(), 3);
        for i in 0..3 {
            p.update(t + s(37 + 5 * i), reading(800, true, 800));
            assert_eq!(p.step(), MAX_PRESSURE);
        }
        assert_eq!(p.exhausted(), 0);
        // only then the step itself falls, after its own wait
        assert_eq!(p.update(t + s(46), reading(800, true, 800)), MAX_PRESSURE);
        assert_eq!(p.update(t + s(52), reading(800, true, 800)), MAX_PRESSURE - 1);
    }

    #[test]
    fn exhausted_dropped_adds_to_the_highest_step_only() {
        let close = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-3 && (b - d).abs() < 1e-3;
        for step in 0..MAX_PRESSURE {
            assert!(close(dropped_exhausted(step, 4), dropped(step)), "step {step}");
        }
        assert!(close(dropped_exhausted(MAX_PRESSURE, 0), dropped(MAX_PRESSURE)));
        // two half levels more: a factor of 2 on top of 4
        assert!(close(dropped_exhausted(MAX_PRESSURE, 2), (8.0, 8.0)));
        let ceiling = 4.0 * std::f32::consts::SQRT_2.powi(MAX_EXHAUSTED as i32);
        assert!(close(dropped_exhausted(MAX_PRESSURE, 99), (ceiling, ceiling)));
    }
}

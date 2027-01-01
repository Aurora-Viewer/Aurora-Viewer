// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llviewertexturelist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Fits the textures to a card that has no room for all of them: what
//! `texture_share.rs` finds from what each byte shows, plugged where the
//! streamer chooses a level, makes a picture and lowers one.
//!
//! - Each pass of `recompute_wants` shows it every texture
//!   ([`TextureStreamer::share_out`]) and takes the level of each from it.
//! - A few times a second it is told what the card has left
//!   ([`TextureStreamer::press_share`]), and tells how much is to be lowered.
//! - Between two passes, a size that grows, a header that arrives and the
//!   first bytes of a file stay under the cut of the last one
//!   ([`Entry::limit`]).
//! - A first picture is made at once; a finer one once there is room for it
//!   ([`Entry::has_room`]).
//!
//! With room for everything nothing of this shows: each texture has the level
//! of the viewer's own rule, nothing waits and nothing is lowered.
//!
//! `AURORA_TEXTURE_SHARE=steps` goes back to the rule of before, to compare:
//! the pressure steps and the stages of `texture_budget.rs`, which divide all
//! the sizes on screen by one number. They stay at rest otherwise.

use super::*;
use crate::scene::texture_share::{Look, Room, under_budget};
use aurora_render::texture_costs;

/// The log tells how the pressure moves no more often than this: at the edge
/// of the memory it may come and go at each reading.
const TOLD_EVERY: Duration = Duration::from_secs(2);

/// The share, unless `AURORA_TEXTURE_SHARE=steps`.
pub(super) fn share() -> Option<Share> {
    static STEPS: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("AURORA_TEXTURE_SHARE").is_ok_and(|v| v.trim() == "steps"));
    (!*STEPS).then(Share::default)
}

/// The card, as `TextureStreamer::press` reads it, in bytes.
#[derive(Clone, Copy)]
pub(super) struct Card {
    /// What the pages of the textures may take, what they take, and what the
    /// textures in them do.
    pub target: u64,
    pub pages: u64,
    pub live: u64,
    /// What the driver counts for the whole viewer, and what it leaves it: 0
    /// when it says nothing.
    pub usage: u64,
    pub budget: u64,
    /// Pages that it refused so far.
    pub refused: u64,
}

impl Entry {
    /// Just made: the format that its pictures should have, and the cut of now
    /// for the first level that it asks.
    pub(super) fn begins(&mut self, bc7: bool, share: Option<&Share>) {
        if bc7 {
            self.gpu_format = TexelFormat::Bc7;
        }
        if let Some(share) = share {
            self.cut = share.cut_of(&self.look());
        }
    }

    /// Not for the memory to lower: what gives its pixels to a shape, HUDs,
    /// the sky, the interface, our own avatar and what a window shows.
    fn spared(&self) -> bool {
        self.keep_pixels || self.fixed_px > 0.0 || self.ahead()
    }

    fn noted(&self) -> Noted {
        (
            [self.need_px, self.fixed_px, self.away_px, self.seen_px, self.sight.px()],
            (self.decoded, self.making, self.slot, self.refs, self.epoch),
            [self.decoding, self.boosted, self.sight.again()],
            (self.loading_limit, self.held_level()),
            self.info,
        )
    }

    /// As the share looks at it between two passes. (What the streamer alone
    /// knows is added by `share_out`.)
    fn look(&self) -> Look {
        let (width, height) = full_size(self).unwrap_or((512, 512));
        Look {
            width,
            height,
            levels: self.info.map_or(MAX_DISCARD_LEVEL, |info| info.levels),
            bc7: self.gpu_format == TexelFormat::Bc7 && (self.decoded.is_some() || !self.keep_rgba),
            costs: texture_costs::of_card(),
            wish: 0,
            seen: self.sight.px().max(self.fixed_px),
            away: self.away_px,
            gone: Duration::ZERO,
            held: self.decoded,
            coming: None,
            floor: self.held_level(),
            kept: self.spared(),
            bake: self.source.is_bake(),
            own: self.slot,
            shows: None,
        }
    }

    /// No side of what is loaded is longer than this: the shortest of what it
    /// has while much arrives (`loading_limit`) and of what the memory leaves
    /// it.
    pub(super) fn limit(&self) -> Option<u32> {
        let share = (self.cut > f32::NEG_INFINITY).then(|| self.look().side(self.cut));
        self.loading_limit.into_iter().chain(share).min()
    }

    /// A picture of this level only makes it finer, while the memory is short.
    pub(super) fn waits_for_room(&self, level: u8) -> bool {
        self.cut > f32::NEG_INFINITY && self.decoded.is_some_and(|shown| level < shown) && !self.spared()
    }

    /// Its picture of this level may be made now. The share counts it then.
    pub(super) fn has_room(&self, share: &mut Share, level: u8, bc7: bool) -> bool {
        let shown = self.decoded.map_or(0, |shown| bytes_at(self, shown, bc7));
        share.starts(!self.waits_for_room(level), bytes_at(self, level, bc7).saturating_sub(shown))
    }
}

/// What a pass needs to look at a texture as the share does.
pub(super) struct Sizes<'a> {
    pub drops_all: bool,
    pub short: bool,
    pub full: bool,
    pub uploads: &'a PendingUploads,
    pub adaptive: &'a crate::scene::texture_loading::Adaptive,
    pub ui_wanted: &'a HashSet<Uuid>,
    pub decay: bool,
    pub now: Instant,
}

impl Sizes<'_> {
    pub(super) fn look(&self, id: &Uuid, e: &mut Entry) -> Look {
        // (a preview keeps its size, as in the pass itself)
        let boosted = e.boosted;
        e.boosted |= !self.decay && e.users.previous & TextureUsers::PREVIEW != 0;
        let shown = self.ui_wanted.contains(id);
        let mut wish = 0;
        if !e.keep_pixels {
            e.set_loading_limit(self.adaptive.limit_for(id).filter(|_| !(self.full || shown)));
            let in_view = e.need_px > 0.0 || e.fixed_px > 0.0;
            if !(self.full && in_view && e.source == TexSource::Asset) {
                let side = full_size(e).map_or(512, |(w, h)| w.max(h)) as f32;
                wish = e.loading_discard(discard_for(side, e.px_now(), e.info.map(|info| info.levels)));
            }
        }
        let used = Look {
            wish,
            gone: e.sight.gone(self.now),
            coming: self.uploads.level(id, e.epoch).or(e.decoding.then_some(e.making)),
            floor: e.held_level().filter(|_| !self.drops_all),
            // (our own avatar goes too when everything does)
            kept: shown
                || if self.drops_all {
                    e.keep_pixels || e.fixed_px > 0.0
                } else {
                    e.spared()
                },
            ..e.look()
        };
        e.boosted = boosted;
        let look = if e.refs > 0 {
            used
        } else {
            // (nothing uses it: it leaves the card soon, `maintain`)
            Look {
                seen: 0.0,
                held: None,
                coming: None,
                floor: None,
                kept: false,
                ..used
            }
        };
        if self.short { look.scored() } else { look }
    }
}

/// So many textures at least are looked at in each frame of a pass in turns:
/// with no more than that, a pass takes one frame.
pub(super) const IN_TURN: usize = 4000;
/// A pass in turns is over after about twice as many frames, long before the
/// next one begins (30).
const TURNS: usize = 12;

/// A pass over very many textures, some of them in each frame: first a look at
/// each, for the cut that is found from them all, then its level to each.
///
/// The passes stay 30 frames apart for each texture, and each step of the pass
/// is done once for it. Its level comes from what is known in its turn, not
/// from what was seen some frames before.
pub(super) struct Turns {
    ids: Vec<Uuid>,
    /// And what each was then. (None: gone since)
    looks: Vec<Option<(Look, Noted)>>,
    each: usize,
    /// Those that have their level.
    pub done: usize,
    pub found: Found,
    /// All were looked at again since the first of them had theirs: what is
    /// to be lowered was found there, from the cut of then.
    pub listed: bool,
}

/// What a pass finds, put together once it is over.
#[derive(Default)]
pub(super) struct Found {
    pub over_max: Vec<Reduction>,
    pub over_share: Vec<(f32, Reduction)>,
    pub bytes_below: u64,
    pub pending: usize,
    pub pending_scenery: usize,
}

impl Turns {
    pub(super) fn of(ids: Vec<Uuid>) -> Self {
        Self {
            each: IN_TURN.max(ids.len().div_ceil(TURNS)),
            looks: Vec::with_capacity(ids.len()),
            ids,
            done: 0,
            found: Found::default(),
            listed: false,
        }
    }

    pub(super) fn looked(&self) -> bool {
        self.looks.len() == self.ids.len()
    }

    /// The next ones to have their level, each with its look, a new one where
    /// something changed since.
    pub(super) fn next(&self, entries: &mut HashMap<Uuid, Entry>, sizes: &Sizes, mut give: impl FnMut(&Look, &Uuid, &mut Entry)) {
        let to = (self.done + self.each).min(self.ids.len());
        in_table(entries, &self.ids[self.done..to], self.done, |n, id, e| {
            let (Some(e), Some((mut look, noted))) = (e, self.looks[self.done + n]) else {
                return;
            };
            if !e.keep_pixels {
                e.seen_px = e.fixed_px.max(e.capped(e.need_px));
            }
            if e.noted() != noted {
                // (what it would cover was halved after its look)
                let away = e.away_px;
                e.away_px = away.max(look.away);
                look = sizes.look(id, e);
                e.away_px = away;
            }
            give(&look, id, e);
        });
    }

    /// True once each of them has it.
    pub(super) fn turned(&mut self) -> bool {
        self.done = (self.done + self.each).min(self.ids.len());
        self.done == self.ids.len()
    }
}

/// What a texture's look comes from that changes from frame to frame.
type Noted = (
    [f32; 5],
    (Option<u8>, u8, u32, u32, u32),
    [bool; 3],
    (Option<u32>, Option<u8>),
    Option<J2kInfo>,
);

/// Each of these textures, the first of them the one at `from` in the table
/// when they were listed. The table is walked as long as it is still in that
/// order: looking each one up takes longer than what is done with it.
fn in_table(entries: &mut HashMap<Uuid, Entry>, ids: &[Uuid], from: usize, mut each: impl FnMut(usize, &Uuid, Option<&mut Entry>)) {
    if entries.keys().skip(from).take(ids.len()).eq(ids) {
        let there = entries.iter_mut().skip(from).take(ids.len());
        there.enumerate().for_each(|(n, (id, e))| each(n, id, Some(e)));
    } else {
        ids.iter().enumerate().for_each(|(n, id)| each(n, id, entries.get_mut(id)));
    }
}

impl TextureStreamer {
    /// Every texture as the share looks at it, in the order of the table, once
    /// it has found the cut again from them all. None with the steps.
    ///
    /// The level that a texture wishes is that of the viewer without a share:
    /// from its size on screen, under the limits of the arrival, the maximum
    /// resolution and what a photo asks.
    pub(super) fn share_out(&mut self, decay: bool, now: Instant) -> Vec<Look> {
        let Some(share) = &mut self.share else {
            return Vec::new();
        };
        let sizes = Sizes {
            drops_all: share.drops_all(),
            short: share.short(),
            full: self.full_resolution,
            uploads: &self.uploads,
            adaptive: &self.adaptive,
            ui_wanted: &self.ui_wanted,
            decay,
            now,
        };
        let look = |(id, e): (&Uuid, &mut Entry)| {
            if decay {
                e.sight.pass(now);
            }
            // (halved since the last pass, the sizes noted say nothing to
            // one that comes in between: that is what `seen_px` is for)
            if decay && !e.keep_pixels {
                e.seen_px = e.fixed_px.max(e.capped(e.need_px));
            }
            sizes.look(id, e)
        };
        let looks: Vec<Look> = self.entries.iter_mut().map(look).collect();
        if share.settle(now, &looks) {
            self.drop_trip();
        }
        looks
    }

    /// The same for the next textures of a pass in turns, and the cut once
    /// each of them was looked at. A size noted between this look and the
    /// texture's turn to have its level counts for both (`Turns`).
    pub(super) fn look_in_turn(&mut self, turns: &mut Turns, now: Instant) {
        let Some(share) = &mut self.share else { return };
        let sizes = Sizes {
            drops_all: share.drops_all(),
            short: share.short(),
            full: self.full_resolution,
            uploads: &self.uploads,
            adaptive: &self.adaptive,
            ui_wanted: &self.ui_wanted,
            decay: true,
            now,
        };
        let (from, looks) = (turns.looks.len(), &mut turns.looks);
        let to = (from + turns.each).min(turns.ids.len());
        in_table(&mut self.entries, &turns.ids[from..to], from, |_, id, e| {
            looks.push(e.map(|e| {
                let again = e.sight.again();
                e.sight.pass(now);
                // (`need_px` was halved at its turn in the last pass, and some
                // of the faces told their size before that: `sight` has them
                // all. What is of a fixed size keeps the one of the last pass)
                let before = e.seen_px;
                if !e.keep_pixels {
                    let told = if again { e.sight.px() } else { 0.0 };
                    let fixed = if e.fixed_px > 0.0 { before } else { 0.0 };
                    e.seen_px = e.capped(e.need_px.max(told)).max(e.fixed_px).max(fixed);
                }
                let look = sizes.look(id, e);
                e.away_px *= 0.5;
                let noted = e.noted();
                e.seen_px = before;
                (look, noted)
            }));
        });
        if turns.looks.len() < turns.ids.len() {
            return;
        }
        let looks: Vec<Look> = turns.looks.iter().flatten().map(|(look, _)| *look).collect();
        if share.settle(now, &looks) {
            self.drop_trip();
        }
    }

    /// What the card has left, a few times a second. True while it is short of
    /// memory: small pages, emptied as soon as they can be.
    pub(super) fn press_share(&mut self, now: Instant, card: Card) -> bool {
        let room = Room {
            target: under_budget(card.target, card.pages, card.usage, card.budget),
            pages: card.pages,
            live: card.live,
            refused: card.refused,
            least: self.background.least(self.stepped_back),
        };
        if self.share.as_mut().is_some_and(|share| share.read(now, room)) {
            // A whole visibility pass takes 30 frames. Reuse its sizes
            // immediately without ageing them.
            self.recompute_wants_with(false, now);
            if let Some(turns) = &mut self.turns {
                turns.listed = turns.done > 0;
            }
        }
        let Some(share) = &self.share else { return false };
        let (short, step) = (share.short(), share.step());
        self.to_lower = share.to_lower();
        self.stats.target_bytes = room.target;
        self.stats.pressure = step;
        // (`texture_budget::room_for_meshes` says how far both are)
        let near = card.budget > 0 && card.usage >= texture_budget::guarded_from(card.budget);
        self.guards = self.adaptive.enabled && !self.full_resolution && !self.background.away() && (short || near);
        let (before, at) = self.pressure_told.unzip();
        let before = before.unwrap_or(0);
        if step != before && at.is_none_or(|at| now.saturating_duration_since(at) >= TOLD_EVERY) {
            self.pressure_told = Some((step, now));
            log::info!(
                "texture memory: pressure {before} -> {step}, sizes on screen divided by {:.2} ({} MB in pages for a target of {} MB, {} MB of textures, video memory: {} MB taken from the driver, budget {} MB; {} lowered so far)",
                share.divider(),
                card.pages >> 20,
                room.target >> 20,
                card.live >> 20,
                card.usage >> 20,
                card.budget >> 20,
                self.stats.reduced,
            );
        }
        short
    }

    /// The session ends. The next one begins without the cut that this place
    /// needed: it would come down seconds after the first pictures. True when
    /// the card had no room for all that was shown. (A window behind gives its
    /// textures back whatever the card has: a sign of that only where it was
    /// past the driver's budget.)
    pub fn leave_share(&mut self) -> bool {
        let short = match &self.share {
            Some(share) => share.short_of_memory(),
            None => self.pressure.called_for() > 0 || self.foreground.stage != Recovery::Normal,
        } || self.background.paused();
        if let Some(share) = &mut self.share {
            share.restart();
        }
        self.entries.values_mut().for_each(|e| e.cut = f32::NEG_INFINITY);
        short
    }

    /// The card has no room left.
    #[cfg(test)]
    pub fn crowd(&mut self, now: Instant) {
        let bytes = 1 << 30;
        self.press_share(
            now,
            Card {
                target: bytes / 2,
                pages: bytes,
                live: bytes,
                usage: 0,
                budget: 0,
                refused: 0,
            },
        );
    }

    /// The window behind long enough for its textures to go, on a card with
    /// room for them unless it `crowds` the driver's budget.
    #[cfg(test)]
    pub fn step_behind(&mut self, now: Instant, crowds: bool) {
        self.background.update(now, false, false, false);
        let long = now + texture_budget::BACKGROUNDED_AFTER;
        self.background.update(long, false, false, crowds);
        let room = Card {
            target: 1 << 30,
            pages: 0,
            live: 0,
            usage: 0,
            budget: 0,
            refused: 0,
        };
        self.press_share(long, room);
    }

    /// Every texture goes to its last level: nothing is drawn
    /// (`texture_budget::Background::drops_all`).
    pub(super) fn drops_all(&self) -> bool {
        match &self.share {
            Some(share) => share.drops_all(),
            None => self.background.drops_all(self.stepped_back),
        }
    }

    /// A size that grows between two passes has its level at once. (The steps
    /// have no level for it until the next pass while they hold something back.)
    pub(super) fn follows(&self) -> bool {
        match self.share {
            Some(_) => !self.wants_dropped,
            None => self.roomy(),
        }
    }

    /// The textures of the place where a teleport leads may be loaded. Not only
    /// while the card has room for everything, which a small one never has: the
    /// share gives them what they need, and lets them go when they would cost
    /// the screen a level more (`Share::settle`).
    pub(super) fn may_hold(&self) -> bool {
        match &self.share {
            Some(share) => !(self.wants_dropped || share.refuses(Instant::now())),
            None => self.roomy(),
        }
    }

    /// What is near the camera and in the middle of the view is sized larger
    /// (`texture_importance::texture_pixels`). Under pressure too with the
    /// share, which compares the sizes: they must not move with what it finds.
    /// Not under the steps, as the Second Life viewer divides it out with its
    /// discard bias (LLViewerTextureList::updateImageDecodePriority).
    pub fn boosts(&self) -> bool {
        self.share.is_some() || self.stats.pressure == 0
    }
}

#[cfg(test)]
#[path = "texture_fit/tests.rs"]
mod tests;

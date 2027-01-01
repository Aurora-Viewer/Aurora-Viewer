//! What the textures hold of a card that has no room for all of them: one cut for all, found from what each of their bytes shows, in place of
//! steps taken one after the other.
//!
//! **What a byte shows.** The level `k` of a texture that covers `px` × `px` pixels takes `bytes(k)` by itself: its score is
//! `log2(px / √bytes(k))`. The best use of a number of bytes is one cut for every texture, the levels over it on the card and no other: any
//! other choice gives up bytes that show more for bytes that show less (a test tries them all). For a square BC7 texture of 128 pixels or
//! more, the cut divides the size on screen by `2^(cut + 1)`: that is the divider of the log.
//!
//! The bytes are those of the card ([`TextureCosts`]), as for the pages: the small levels take several times their texels.
//!
//! **With room for everything** there is no cut: every texture has the level that the viewer's own rule gives it ([`Look::wish`]), and
//! nothing is lowered.
//!
//! What made a small card load, lower and load again, and what prevents it here:
//! - the cut is found at once, up or down, from the bytes of each score: no step to wait for, and none too many;
//! - a level on the card stays until its score is [`BAND`] under the cut;
//! - the cut comes down only once some room was free for a while ([`SLACK`], [`CALM`]);
//! - nothing is lowered before its room is needed ([`Share::to_lower`]), and what shows least goes first;
//! - textures of one size do not cross the cut together ([`SPREAD`]);
//! - a texture out of view fades: it loses a level each time its absence doubles ([`FADES`]). Of the textures that come back into view, half do
//!   within two seconds and nine in ten within 25 (counted on a trace of sixteen minutes).

use crate::scene::texture_level::discard_size;
use aurora_render::texture_costs::TextureCosts;
use aurora_render::upload::TexelFormat;
use std::time::{Duration, Instant};

/// The coarsest level.
pub const COARSEST: u8 = 5;

/// A level on the card stays that far under the cut, one that is not there comes over it only.
const BAND: f32 = 0.5;
/// Part of a level that is a texture's own.
const SPREAD: f32 = 0.25;
/// A texture out of view for that long loses a level, then one more each time its absence doubles.
const FADES: f32 = 4.0;
/// Faces tell their size once in 30 frames: until then, nothing says that a texture left the view.
const GRACE: Duration = Duration::from_secs(3);

/// Part of the target that the pages are to take, and the one that finer pictures do not pass.
pub const GOAL: f64 = 0.95;
const CEILING: f64 = 0.975;
/// The cut comes down once it can by this part of the room, and could for so long.
const SLACK: f64 = 0.06;
const CALM: Duration = Duration::from_secs(4);
/// Part of the pages that textures fill: measured, within these bounds.
const FILL: std::ops::RangeInclusive<f64> = 0.75..=0.97;
/// Over its room, the card has the textures looked at again no more often than this.
const EVERY: Duration = Duration::from_secs(1);
/// After a page that the driver refused, the pages keep under nine tenths of what they held, until it has refused none for so long: twice as
/// long each time that the memory is short again soon after.
const REFUSED: Duration = Duration::from_secs(10);
const REFUSED_MOST: Duration = Duration::from_secs(320);
/// Textures held for the place where one goes are let go once they cost the ones on screen more than so many levels.
const COSTS: f32 = 1.0;

/// The scores that are told apart: from `LOWEST`, `BINS` parts of a level.
const LOWEST: f32 = -24.0;
const PARTS: f32 = 128.0;
const BINS: usize = 36 * 128;
/// The cut under which every level is.
const NONE: f32 = f32::NEG_INFINITY;

fn bin(score: f32) -> usize {
    (((score - LOWEST) * PARTS) as usize).min(BINS - 1)
}

/// What a texture last covered in view, and when: one in each entry.
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    px: f32,
    /// Told since the last pass.
    told: f32,
    at: Option<Instant>,
}

impl Seen {
    /// A face in view shows it over `px` × `px` pixels.
    pub fn tell(&mut self, px: f32) {
        self.told = self.told.max(px);
    }

    /// Every face had its turn to tell since the last pass.
    pub fn pass(&mut self, now: Instant) {
        if self.told > 0.0 {
            (self.px, self.at) = (self.told, Some(now));
        }
        self.told = 0.0;
    }

    /// Seen since the last pass.
    pub fn again(&self) -> bool {
        self.told > 0.0
    }

    /// Pixels that it covers in view, or covered when it last was.
    pub fn px(&self) -> f32 {
        if self.told > 0.0 { self.told.max(self.px) } else { self.px }
    }

    /// How long it has been out of view.
    pub fn gone(&self, now: Instant) -> Duration {
        if self.told > 0.0 {
            return Duration::ZERO;
        }
        self.at.map_or(Duration::MAX, |at| now.saturating_duration_since(at))
    }
}

/// A texture, as the share looks at it.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// Pixels of its file, and how many times it can be halved.
    pub width: u32,
    pub height: u32,
    pub levels: u8,
    /// A byte for each texel (BC7), four otherwise; and what that takes of the card.
    pub bc7: bool,
    pub costs: &'static TextureCosts,
    /// The level that it would load with room for everything, by the viewer's own rule.
    pub wish: u8,
    /// Pixels that it covers in view or covered when it last was ([`Seen`]), and those that it would cover on an object out of view.
    pub seen: f32,
    pub away: f32,
    pub gone: Duration,
    /// The level on the card, and the one on its way there.
    pub held: Option<u8>,
    pub coming: Option<u8>,
    /// Held for the place where one goes: no coarser than this level, whatever it shows here.
    pub floor: Option<u8>,
    /// Not for the memory to lower: the interface, HUDs, the sky, our own avatar, sculpts.
    pub kept: bool,
    /// The skin or the clothes of an avatar: a window behind keeps them, unless every texture goes to its last level.
    pub bake: bool,
    /// A number of its own, the same at each look.
    pub own: u32,
    /// What it shows, where that was worked out before ([`Look::scored`]).
    pub shows: Option<f32>,
}

impl Look {
    fn last(&self) -> u8 {
        self.levels.min(COARSEST)
    }

    /// The card has nothing of it, nor soon will: nothing showed it yet.
    fn absent(&self) -> bool {
        self.held.is_none() && self.coming.is_none() && self.floor.is_none() && self.seen <= 0.0 && !self.kept
    }

    /// The finest level that is there or asked for.
    fn finest(&self) -> u8 {
        let last = self.last();
        self.wish.min(self.held.unwrap_or(last)).min(self.floor.unwrap_or(last)).min(last)
    }

    fn at(&self, level: u8) -> (TexelFormat, u32, u32) {
        let format = if self.bc7 { TexelFormat::Bc7 } else { TexelFormat::Rgba8 };
        let (width, height) = discard_size(self.width, self.height, level);
        (format, width, height)
    }

    /// Bytes of a level with those under it.
    fn chain(&self, level: u8) -> u64 {
        let (format, width, height) = self.at(level);
        self.costs.chain(format, width, height)
    }

    /// With what it shows, which a pass asks several times while the memory is short.
    pub fn scored(self) -> Look {
        Look {
            shows: Some(self.shows()),
            ..self
        }
    }

    /// The score of a level: less for a finer one, or the same.
    fn score(&self, level: u8) -> f32 {
        let (format, width, height) = self.at(level);
        self.shows() - self.costs.weight(format, width, height)
    }

    /// `log2` of the pixels that it covers, less as it stays out of view.
    fn shows(&self) -> f32 {
        if let Some(shows) = self.shows {
            return shows;
        }
        let gone = self.gone.saturating_sub(GRACE).as_secs_f32();
        let px = if gone > 0.0 { self.seen.max(self.away) } else { self.seen };
        if px <= 0.0 {
            return LOWEST;
        }
        px.log2() - (1.0 + gone / FADES).log2() + self.spread()
    }

    fn spread(&self) -> f32 {
        (self.own.wrapping_mul(0x9e37_79b9) >> 16) as f32 / 65536.0 * SPREAD
    }

    /// The longest side that it may have under `cut` ([`Share::cut_of`]) while it covers its `seen` pixels: between two passes, for a size
    /// just noted, and for a worker that learns the size of its file. The level that keeps under it is the one of [`Share::level`].
    pub fn side(&self, cut: f32) -> u32 {
        if self.kept || cut == NONE {
            return u32::MAX;
        }
        let side = |level: u8| {
            let (_, width, height) = self.at(level);
            width.max(height)
        };
        // by the texels, for a file of any size: this one passes for 512 pixels while its own are not known
        let root = (f64::from(self.width) * f64::from(self.height) * if self.bc7 { 1.0 } else { 4.0 }).sqrt() as f32;
        let texels = (self.seen * (self.spread() - cut).exp2() * side(0) as f32 / root) as u32;
        // then as the levels cost
        let level = self.over(cut, 0);
        let least = if level < self.last() { side(level) } else { 1 };
        let most = if level > 0 { side(level - 1) - 1 } else { u32::MAX };
        texels.clamp(least, most.max(least))
    }

    /// The finest level, from `from` on, whose score is over `cut`, with those under it.
    fn over(&self, cut: f32, from: u8) -> u8 {
        let mut level = self.last();
        while level > from && self.score(level - 1) > cut {
            level -= 1;
        }
        level
    }
}

/// The target of the pages once the rest of the viewer fills the card: under 98 % of what the driver leaves the viewer (`usage` of its
/// `budget`, 0 when it says nothing), where the least that the textures are always left would be too much. Never under 192 MB.
pub fn under_budget(target: u64, pages: u64, usage: u64, budget: u64) -> u64 {
    if budget == 0 {
        return target;
    }
    let rest = usage.saturating_sub(pages);
    target.min((budget / 100 * 98).saturating_sub(rest).max(192 << 20))
}

/// The card, as read a few times a second.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Bytes that the pages may take, that they take, and of the textures in them.
    pub target: u64,
    pub pages: u64,
    pub live: u64,
    /// Pages that the driver refused so far.
    pub refused: u64,
    /// The sizes on screen are divided by that much at least: 1, more behind another window that gives memory back, infinity for every
    /// texture at its last level.
    pub least: f32,
}

#[derive(Clone, Copy, Debug)]
struct Refusal {
    until: Instant,
    lasts: Duration,
    most: u64,
}

impl Refusal {
    /// The driver refuses a page `now`, when the textures have so many bytes of them.
    ///
    /// It is asked again once a second for each size that waits for a page (textures.rs `PageRequests`): what it refuses before the wait is
    /// over is the same shortage. Each of these tries made the wait twice as long once, and a few seconds without memory left the textures
    /// blurred for five minutes.
    fn after(last: Option<Refusal>, now: Instant, pages: u64) -> Refusal {
        let most = pages / 10 * 9;
        let (lasts, most) = match last {
            // (still over what the last one leaves them, the pages have not given that room back yet: nothing says that it is not enough)
            Some(last) if now < last.until => (last.lasts, if pages > last.most { most.max(last.most) } else { most }),
            Some(last) if now < last.until + last.lasts => ((last.lasts * 2).min(REFUSED_MOST), most),
            _ => (REFUSED, most),
        };
        Refusal {
            until: now + lasts,
            lasts,
            most,
        }
    }
}

/// The cut, and what it is found from.
#[derive(Debug)]
pub struct Share {
    cut: f32,
    room: Room,
    /// Part of the pages that the textures fill.
    fill: f64,
    /// Bytes of the textures in use with room for all of them, on their way to the card, and to lower.
    all: u64,
    coming: u64,
    to_lower: u64,
    /// Textures may be held for a place.
    holds: bool,
    /// Since when the cut could come down, and when the textures were last looked at.
    calm: Option<Instant>,
    looked: Option<Instant>,
    refusal: Option<Refusal>,
}

impl Default for Share {
    fn default() -> Self {
        Self {
            cut: NONE,
            room: Room {
                target: u64::MAX,
                pages: 0,
                live: 0,
                refused: 0,
                least: 1.0,
            },
            fill: 0.9,
            all: 0,
            coming: 0,
            to_lower: 0,
            holds: true,
            calm: None,
            looked: None,
            refusal: None,
        }
    }
}

impl Share {
    /// The card now, a few times a second. True: every texture is to be looked at ([`Self::settle`]) without waiting for the next pass.
    pub fn read(&mut self, now: Instant, mut room: Room) -> bool {
        let before = self.room;
        let refused = room.refused > before.refused;
        if refused {
            self.refusal = Some(Refusal::after(self.refusal, now, room.pages));
        }
        if let Some(refusal) = self.refusal.filter(|_| self.refuses(now)) {
            room.target = room.target.min(refusal.most);
        }
        if room.pages > room.target / 2 {
            let fill = room.live as f64 / room.pages as f64;
            self.fill = (self.fill + (fill - self.fill) / 20.0).clamp(*FILL.start(), *FILL.end());
        }
        // (what landed is no longer on its way)
        self.coming = self.coming.saturating_sub(room.live.saturating_sub(before.live));
        self.room = room;
        self.to_lower = if room.least > 1.0 {
            u64::MAX
        } else {
            (room.live + self.coming).saturating_sub(self.budget(GOAL))
        };
        let over = self.to_lower > 0 && self.looked.is_none_or(|at| now.saturating_duration_since(at) >= EVERY);
        refused || room.least != before.least || over
    }

    /// Another place comes, with nothing of the last one: its cut is found
    /// from its own textures. (What the driver has refused so far is no
    /// refusal of now.)
    pub fn restart(&mut self) {
        let refused = self.room.refused;
        *self = Self::default();
        self.room.refused = refused;
    }

    /// Bytes of textures in pages that take this part of the target.
    fn budget(&self, part: f64) -> u64 {
        (self.room.target as f64 * part * self.fill) as u64
    }

    /// Bytes of pages that the textures in use come to with room for all of them. There is a cut from the target that this passes on.
    pub fn wants(&self) -> u64 {
        (self.all as f64 / self.fill) as u64
    }

    /// Finds the cut again from every texture in use. (The others leave the card within a second while the memory is short.) True: those held
    /// for a place cost the screen too much, and are all to be let go now.
    pub fn settle(&mut self, now: Instant, looks: &[Look]) -> bool {
        let there = || looks.iter().filter(|look| !look.absent());
        let (mut all, mut coming) = (0, 0);
        for look in there() {
            all += look.chain(look.finest());
            if let Some(level) = look.coming {
                coming += look.chain(level).saturating_sub(look.held.map_or(0, |held| look.chain(held)));
            }
        }
        (self.all, self.coming, self.looked) = (all, coming, Some(now));
        let budget = self.budget(GOAL);
        if self.cut == NONE && all <= budget {
            // (room for everything: on most cards, that is all there is to it)
            self.holds = true;
            return false;
        }
        // the bytes of each score, those that no cut gives back, and those held for a place
        let mut at = [0u64; BINS];
        let (mut fixed, mut place) = (0, 0);
        for look in there() {
            let last = look.last();
            let mut under = look.chain(last);
            fixed += under;
            for level in (look.finest()..last).rev() {
                let all = look.chain(level).max(under);
                let bytes = all - std::mem::replace(&mut under, all);
                if look.kept {
                    fixed += bytes;
                } else if look.floor.is_some_and(|floor| level >= floor) {
                    place += bytes;
                } else {
                    let stays = if look.held.is_some_and(|held| level >= held) { BAND } else { 0.0 };
                    at[bin(look.score(level) + stays)] += bytes;
                }
            }
        }
        // the lowest cut whose levels take no more than `room`
        let fits = |room: u64| {
            let mut left = room;
            let full = (0..BINS).rev().find(|&bin| match left.checked_sub(at[bin]) {
                Some(rest) => {
                    left = rest;
                    false
                }
                None => true,
            });
            full.map_or(NONE, |bin| LOWEST + (bin + 1) as f32 / PARTS)
        };
        let but = |part: f64, held: u64| fits(((budget as f64 * (1.0 - part)) as u64).saturating_sub(held));
        self.holds = but(0.0, fixed + place) <= but(0.0, fixed).max(-1.0) + COSTS;
        if self.holds {
            fixed += place;
        }
        if but(0.0, fixed) > self.cut {
            (self.cut, self.calm) = (but(SLACK / 2.0, fixed), None);
        } else {
            let lower = but(SLACK, fixed);
            if lower >= self.cut {
                self.calm = None;
            } else if now.saturating_duration_since(*self.calm.get_or_insert(now)) >= CALM {
                (self.cut, self.calm) = (lower, None);
            }
        }
        !self.holds
    }

    /// The cut of now, the one of a window behind included: minus infinity with room for everything.
    pub fn cut(&self) -> f32 {
        let least = if self.room.least > 1.0 {
            self.room.least.log2() - 1.0
        } else {
            NONE
        };
        self.cut.max(least)
    }

    /// The cut for this texture.
    pub fn cut_of(&self, look: &Look) -> f32 {
        if look.kept {
            NONE
        } else if look.bake && !self.drops_all() {
            self.cut
        } else {
            self.cut()
        }
    }

    /// Every texture goes to its last level ([`Room::least`]).
    pub fn drops_all(&self) -> bool {
        self.room.least == f32::INFINITY
    }

    /// The level to load: when its size on screen is told or grows, and at each pass.
    pub fn level(&self, look: &Look) -> u8 {
        let cut = self.cut_of(look);
        let level = if cut == NONE { look.wish } else { look.over(cut, look.wish) };
        self.floor(look, level)
    }

    /// A texture on the card that is to give levels back once their room is needed ([`Self::to_lower`]): the level to leave it, and its
    /// turn, the lowest first.
    pub fn lowers(&self, look: &Look) -> Option<(u8, f32)> {
        let cut = self.cut_of(look);
        let held = look.held.filter(|_| cut > NONE)?;
        let keep = self.floor(look, look.over(cut - BAND, 0));
        (keep > held).then(|| (keep, look.score(held)))
    }

    fn floor(&self, look: &Look, level: u8) -> u8 {
        look.floor.filter(|_| self.holds).map_or(level, |floor| floor.min(level))
    }

    /// Bytes of textures to lower now, as of the last reading.
    pub fn to_lower(&self) -> u64 {
        self.to_lower
    }

    /// A picture that takes so many bytes more is about to be made. False: it only makes a texture finer, and waits for room.
    pub fn starts(&mut self, first: bool, bytes: u64) -> bool {
        let after = self.room.live + self.coming + bytes;
        // (alone on its way, it goes: one larger than the room left would wait for ever)
        let starts = first || self.cut == NONE || self.coming == 0 || after <= self.budget(CEILING);
        self.coming += if starts { bytes } else { 0 };
        starts
    }

    /// No room is left for a finer picture, however small it is: [`Self::starts`] would refuse them all.
    pub fn full(&self) -> bool {
        self.cut > NONE && self.coming > 0 && self.room.live + self.coming > self.budget(CEILING)
    }

    /// The driver refused a page lately.
    pub fn refuses(&self, now: Instant) -> bool {
        self.refusal.is_some_and(|refusal| now < refusal.until)
    }

    /// A refusal is over once it is `now`, whoever asks. (The clock of a storm
    /// runs ahead of the one that the streamer reads by itself, for which it
    /// would last for ever.)
    #[cfg(test)]
    pub fn forget_refusal(&mut self, now: Instant) {
        self.refusal = self.refusal.filter(|refusal| now < refusal.until);
    }

    /// Something is given up: small pages, emptied as soon as they can be, and no texture kept that nothing uses.
    pub fn short(&self) -> bool {
        self.cut() > NONE || self.over()
    }

    /// Something is given up for the memory, not only because the window is behind.
    pub fn short_of_memory(&self) -> bool {
        self.cut > NONE || self.over()
    }

    fn over(&self) -> bool {
        self.room.pages as f64 > self.room.target as f64 * GOAL
    }

    /// What divides the sizes on screen, for the log.
    pub fn divider(&self) -> f32 {
        (self.cut() + 1.0).exp2().max(1.0)
    }

    /// The pressure that the interface shows: 0 to 7, 1 while no BC7 texture that covers 128 pixels or more loses anything on screen
    /// (smaller ones, and those in RGBA8, may already), then one more for each half level.
    pub fn step(&self) -> u8 {
        if self.short() {
            (1.0 + 2.0 * self.divider().log2()).ceil().min(7.0) as u8
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests;

//! What each place showed, kept from one visit to the next, so that a teleport
//! to a known place has its textures on the card before its objects arrive.
//!
//! A return asks for what the visit before it showed: 96 and 99 % of the
//! textures that two returns asked for in their first five seconds (2026-12-23,
//! a trial on the main grid). The trace of that trial played again, with a card
//! that takes 1 GB/s: put there three seconds before the arrival, nine tenths
//! of the screen are at their right size after 0.01 and 0.06 s instead of 1.4
//! and 0.22; one second before is enough to show something everywhere.
//!
//! [`Visit`] notes what a place shows and gives the list to keep. [`Ahead`]
//! says what to load from that list during a teleport, then what to let go.
//! Nothing here knows of a file, of the card, of a thread or of a clock.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::{Duration, Instant};

/// The textures kept of a place, at most: 377 KB. The places of that trial had
/// 7,943 and 15,874. A third of them were never in view and weighed 0.3 % of
/// the whole, but nearly all were asked for again: with 8,192 kept, the screen
/// of the second place lacked half as much again at the arrival.
const MOST: usize = 16_384;

/// A visit shorter than this leaves the list of the place as it is.
const PASSAGE: Duration = Duration::from_secs(10);

/// A shorter one adds to the list, but does not say what the place no longer
/// has: seen for the first time, that second place had shown three quarters of
/// its textures after a minute.
const LONG: Duration = Duration::from_secs(60);

/// How many long visits in a row may miss a texture; the next one drops it.
const MISSES: u8 = 2;

/// What is in use so soon after an arrival is around the landing point, where
/// the next one lands as a rule: it is kept wherever the visit goes then.
const LANDING: Duration = Duration::from_secs(60);

/// What was in use so long before the last look is still in use at the end:
/// the objects of a place may be gone before the visit is said to be over.
const END: Duration = Duration::from_secs(30);

/// A look goes over every texture in use: often enough for the side on screen,
/// which changes as one walks.
const LOOKS: Duration = Duration::from_secs(2);

/// The coarsest discard level.
const COARSEST: u8 = 5;

/// A heavier picture is loaded at a coarser size first, once for all of them.
/// With a quarter of a gigabyte on the card, the screens of those two returns
/// lacked 4 and 5 % of what an empty one lacks; 45 and 41 % when each picture
/// came at its size at once. (A BC7 one of 256 by 256 weighs 87 KB.)
const LIGHT: u32 = 50_000;

/// That first pass is made at a quarter of the size when all of it weighs less
/// than this (a quarter of a second for the card) and than half of the budget,
/// at an eighth otherwise.
const FIRST_PASS: u64 = 256 << 20;

/// What a picture costs besides its bytes, counted in bytes.
const PICTURE: u64 = 4096;

/// How long after the arrival the textures that nothing uses yet stay: 95 to
/// 99.9 % of what the returns asked for came within ten seconds, by the side.
const STAY: Duration = Duration::from_secs(10);

/// The same when the teleport failed or was cancelled: many try again at once.
const RETRY: Duration = Duration::from_secs(30);

/// A teleport that nobody spoke of again is over.
const NO_NEWS: Duration = Duration::from_secs(120);

/// A texture in use in a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub id: u128,
    /// The discard level on the card, or a finer one on its way: 0 is the full
    /// size, each next one half of it.
    pub level: u8,
    /// What that level and the coarser ones weigh on the card.
    pub bytes: u32,
    /// Its side on screen in pixels, 0 out of view.
    pub side: u16,
    /// Only other residents wear it: they may not be there the next time.
    pub worn: bool,
}

impl Shown {
    /// Whether others wear it, when they did `before`: out of view, nobody
    /// knows any more.
    fn still_worn(&self, before: bool) -> bool {
        if self.side > 0 { self.worn } else { before }
    }
}

/// A texture of the list of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    shown: Shown,
    /// The long visits in a row that did not see it.
    missed: u8,
}

impl Line {
    const SIZE: usize = 23;

    fn new(shown: Shown) -> Self {
        let level = shown.level.min(COARSEST);
        Self {
            shown: Shown { level, ..shown },
            missed: 0,
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        let Shown {
            id,
            level,
            bytes,
            side,
            worn,
        } = self.shown;
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&bytes.to_le_bytes());
        out.extend_from_slice(&side.to_le_bytes());
        out.push(level | self.missed << 3 | u8::from(worn) << 5);
    }

    fn read(line: &[u8; Self::SIZE]) -> Option<Self> {
        let (id, rest) = line.split_first_chunk()?;
        let (bytes, rest) = rest.split_first_chunk()?;
        let (side, rest) = rest.split_first_chunk()?;
        let &[last] = rest else { return None };
        let shown = Shown {
            id: u128::from_le_bytes(*id),
            level: last & 7,
            bytes: u32::from_le_bytes(*bytes),
            side: u16::from_le_bytes(*side),
            worn: last >> 5 == 1,
        };
        let missed = last >> 3 & 3;
        (shown.level <= COARSEST && missed <= MISSES && last < 1 << 6).then_some(Self { shown, missed })
    }

    /// The same texture seen in a short visit, maybe from afar or before it was
    /// loaded: the finer of the two, with the larger side.
    fn finer(&self, seen: Shown) -> Self {
        let old = self.shown;
        let finest = if old.level < seen.level { old } else { seen };
        Self::new(Shown {
            side: old.side.max(seen.side),
            worn: seen.still_worn(old.worn),
            ..finest
        })
    }

    /// The side on screen to count on the next time: half of it for each visit
    /// that missed it, a quarter on somebody else.
    fn side(&self) -> u16 {
        self.shown.side >> (self.missed + 2 * u8::from(self.shown.worn))
    }

    /// Its place in the order of the loads, the largest first, when it weighs
    /// so much.
    fn turn(&self, bytes: u32) -> u64 {
        (u64::from(self.side().max(8)) << 32) / (u64::from(bytes) + PICTURE)
    }

    /// The level that a first pass loads, `steps` coarser for a heavy one, and
    /// what it weighs.
    fn first(&self, steps: u8) -> (u8, u32) {
        let Shown { level, bytes, .. } = self.shown;
        let coarser = if bytes > LIGHT { (level + steps).min(COARSEST) } else { level };
        (coarser, bytes >> (2 * (coarser - level)))
    }
}

/// What begins the list of a place: the format, then the place.
fn head(place: &[u8]) -> Vec<u8> {
    let size = (place.len() as u64).to_le_bytes();
    [b"places 1", &size[..], place].concat()
}

/// The list of a place, None when these bytes are not one that `Visit::to_keep`
/// gave for it.
fn read(place: &[u8], kept: &[u8]) -> Option<Vec<Line>> {
    let (lines, []) = kept.strip_prefix(&*head(place))?.as_chunks() else {
        return None;
    };
    if lines.len() > MOST {
        return None;
    }
    let lines = lines.iter().map(Line::read).collect::<Option<Vec<_>>>()?;
    // (in the order of their names, so that none comes twice)
    lines.is_sorted_by(|a, b| a.shown.id < b.shown.id).then_some(lines)
}

#[derive(Clone, Copy, Debug)]
struct Seen {
    /// As the last look found it, with the largest side of them all.
    shown: Shown,
    /// Since the visit began.
    at: Duration,
    landing: bool,
}

/// A visit of a place, from the arrival on.
#[derive(Clone, Debug)]
pub struct Visit {
    place: Box<[u8]>,
    began: Instant,
    looked: Option<Duration>,
    /// What the visits before this one left. It stays as it was: the list may
    /// be asked for many times during a visit, which counts once.
    before: HashMap<u128, Line>,
    seen: HashMap<u128, Seen>,
}

impl Visit {
    /// `place` is what tells it from all others, `kept` the list written at the
    /// last visit; one that cannot be read counts for nothing.
    pub fn begin(place: &[u8], kept: Option<&[u8]>, now: Instant) -> Self {
        let before = kept.and_then(|kept| read(place, kept)).unwrap_or_default();
        Self {
            place: place.into(),
            began: now,
            looked: None,
            before: before.into_iter().map(|line| (line.shown.id, line)).collect(),
            seen: HashMap::new(),
        }
    }

    /// Whether it is time for another [`look`](Self::look).
    pub fn due(&self, now: Instant) -> bool {
        self.looked
            .is_none_or(|last| now.saturating_duration_since(self.began) >= last + LOOKS)
    }

    /// How far into the visit the last [`look`](Self::look) was.
    pub fn looked(&self) -> Option<Duration> {
        self.looked
    }

    /// Notes every texture that the place has in use now.
    ///
    /// Not while the viewer holds all of them low (its window behind another):
    /// they would come back as coarse the next time.
    pub fn look(&mut self, now: Instant, in_use: impl IntoIterator<Item = Shown>) {
        let at = now.saturating_duration_since(self.began);
        self.looked = Some(at);
        if self.seen.len() > MOST {
            self.seen.retain(|_, seen| seen.landing || seen.at + END >= at);
        }
        let mut room = (2 * MOST).saturating_sub(self.seen.len());
        for shown in in_use {
            match self.seen.entry(shown.id) {
                Entry::Occupied(mut entry) => {
                    let seen = entry.get_mut();
                    let worn = shown.still_worn(seen.shown.worn);
                    let side = shown.side.max(seen.shown.side);
                    seen.shown = Shown { side, worn, ..shown };
                    seen.at = at;
                }
                Entry::Vacant(entry) if room > 0 => {
                    room -= 1;
                    let landing = at <= LANDING;
                    entry.insert(Seen { shown, at, landing });
                }
                Entry::Vacant(_) => {}
            }
        }
    }

    /// The list to write for the place: at the end of the visit, and from time
    /// to time before. None when there is nothing to write.
    pub fn to_keep(&self) -> Option<Vec<u8>> {
        let last = self.looked.filter(|&last| last >= PASSAGE)?;
        let long = last >= LONG;
        let stays = |seen: &Seen| seen.landing || seen.at + END >= last;
        let seen = self.seen.iter().filter(|(_, seen)| stays(seen)).map(|(id, seen)| {
            let old = self.before.get(id).filter(|_| !long);
            old.map_or(Line::new(seen.shown), |old| old.finer(seen.shown))
        });
        let missed = self.before.iter().filter_map(|(id, old)| {
            let missed = match self.seen.get(id) {
                Some(seen) if stays(seen) => return None,
                Some(_) => 0,
                None => old.missed + u8::from(long),
            };
            let most = if old.shown.worn { 0 } else { MISSES };
            (missed <= most).then_some(Line { missed, ..*old })
        });
        let mut lines: Vec<Line> = seen.chain(missed).collect();
        if lines.len() > MOST {
            lines.select_nth_unstable_by_key(MOST, |line| (Reverse(line.side()), line.shown.id));
            lines.truncate(MOST);
        }
        lines.sort_unstable_by_key(|line| line.shown.id);
        let mut out = head(&self.place);
        lines.iter().for_each(|line| line.write(&mut out));
        // (an empty one too, in place of a list whose last texture leaves: the old
        // one would come back at each visit)
        let nothing = lines.is_empty() && self.before.is_empty();
        (!nothing).then_some(out)
    }
}

/// A texture to load before the arrival, and to hold though nothing uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: u128,
    /// The level to load first; then, once every texture has its first, the one
    /// to end with: the same for a light picture, and when the budget is spent.
    pub first: u8,
    pub level: u8,
    /// The side on screen to give it for its rank among the others.
    pub side: u16,
}

/// What becomes of a texture held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub id: u128,
    /// It is held at that level and no finer one is loaded for it any more;
    /// None: it is let go, and stays only where something uses it.
    pub hold: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// The teleport is under way.
    Leaving,
    /// It is over, one way or the other: nothing more is to be begun.
    Ended,
    /// And that was said.
    Settled,
}

/// What a teleport to a known place has loaded before the arrival.
#[derive(Debug)]
pub struct Ahead {
    place: Box<[u8]>,
    asks: Vec<Ask>,
    stage: Stage,
    /// When everything is let go.
    until: Instant,
}

impl Ahead {
    /// A teleport to `place` was asked for: what to load from the list `kept`
    /// at its last visit, for `budget` bytes on the card at most. `on_card`
    /// gives the level that the card has of a texture. None when nothing is
    /// known of the place.
    pub fn new(place: &[u8], kept: &[u8], budget: u64, now: Instant, on_card: impl Fn(u128) -> Option<u8>) -> Option<Self> {
        // (what nothing showed there is not loaded; what the card has already is
        // held too, and costs nothing)
        let seen = |line: &Line| line.shown.side > 0;
        let there = |line: &Line| on_card(line.shown.id).is_some_and(|level| level <= line.shown.level);
        let (there, mut lines): (Vec<Line>, Vec<Line>) = read(place, kept)?.into_iter().filter(seen).partition(there);
        let quarters: u64 = lines.iter().map(|line| u64::from(line.first(2).1)).sum();
        let steps = if quarters <= FIRST_PASS.min(budget / 2) { 2 } else { 3 };
        lines.sort_unstable_by_key(|line| (Reverse(line.turn(line.first(steps).1)), line.shown.id));
        let ask = |line: &Line, level| Ask {
            id: line.shown.id,
            first: level,
            level,
            side: line.side(),
        };
        let mut asks: Vec<Ask> = there.iter().map(|line| ask(line, line.shown.level)).collect();
        let mut left = budget;
        let mut spend = |bytes: u32| {
            let rest = left.checked_sub(bytes.into());
            left = rest.unwrap_or(left);
            rest.is_some()
        };
        let mut finer = Vec::new();
        for line in &lines {
            let Shown { level, bytes, .. } = line.shown;
            let (first, light) = line.first(steps);
            if spend(light) {
                finer.push((Reverse(line.turn(bytes)), asks.len(), level, bytes - light));
                asks.push(ask(line, first));
            }
        }
        finer.sort_unstable();
        for (_, at, level, more) in finer {
            if spend(more) {
                asks[at].level = level;
            }
        }
        (!asks.is_empty()).then(|| Self {
            place: place.into(),
            asks,
            stage: Stage::Leaving,
            until: now + NO_NEWS,
        })
    }

    /// The textures held, in the order of their first loads.
    pub fn asks(&self) -> &[Ask] {
        &self.asks
    }

    /// The teleport ended in `place`, the one that was asked for or another.
    pub fn arrived(&mut self, place: &[u8], now: Instant) {
        let there = *self.place == *place;
        self.end(now + if there { STAY } else { Duration::ZERO });
    }

    /// The teleport failed or was cancelled. `short`: the place that was not
    /// left misses the memory that this holds.
    pub fn stayed(&mut self, short: bool, now: Instant) {
        self.end(now + if short { Duration::ZERO } else { RETRY });
    }

    fn end(&mut self, until: Instant) {
        if self.stage == Stage::Leaving {
            (self.stage, self.until) = (Stage::Ended, until);
        }
    }

    /// What to change now in what is held, to ask for several times a second.
    /// Once the teleport is over, what is not on the card (`on_card`, as in
    /// [`new`](Self::new); a picture on its way there may count) is let go, the
    /// rest a little later.
    pub fn changes(&mut self, now: Instant, on_card: impl Fn(u128) -> Option<u8>) -> Vec<Change> {
        if now >= self.until {
            return self.asks.drain(..).map(|ask| Change { id: ask.id, hold: None }).collect();
        }
        let mut changes = Vec::new();
        if self.stage == Stage::Ended {
            self.stage = Stage::Settled;
            self.asks.retain_mut(|ask| {
                let hold = on_card(ask.id);
                if hold.is_none_or(|level| level > ask.level) {
                    changes.push(Change { id: ask.id, hold });
                }
                ask.level = ask.level.max(hold.unwrap_or(0));
                hold.is_some()
            });
        }
        changes
    }

    /// Nothing is held any more.
    pub fn is_over(&self) -> bool {
        self.asks.is_empty()
    }
}

#[cfg(test)]
mod tests;

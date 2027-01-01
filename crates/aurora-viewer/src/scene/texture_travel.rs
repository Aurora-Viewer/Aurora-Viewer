//! Loads the textures of a known place before the arrival there, from the
//! request of the teleport on (`texture_places.rs` says which ones).
//!
//! What it loads is held: one more user of the texture, which gives it no size
//! on screen. So it comes after all that the place one is still in shows, and
//! once let go it leaves as what nothing uses any more does. Only what the disk
//! has is loaded: nothing is downloaded for a place where one may never arrive.
//!
//! A worker reads the list of a place, makes out what to load of it, and writes
//! it again after the visit: a small file for each place, sealed like the rest
//! of the disk cache.

use super::*;
use crate::scene::texture_places::{Ahead, Ask, Change, Shown, Visit};
use aurora_net::RegionHandle;
use crossbeam_channel::{Receiver, TryRecvError};
use std::path::Path;

/// Textures that a frame begins to hold at most, and lets go of.
const TAKEN: usize = 500;
const LET_GO: usize = 1000;

/// The list of the place one is in is written this often, for a viewer that
/// ends without a word.
const WRITTEN_EVERY: Duration = Duration::from_secs(120);

/// A step of a teleport, and the region that it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Travel {
    /// To there, when it is known.
    Asked(Option<RegionHandle>),
    Granted(RegionHandle),
    /// On foot too, from a region to the next one.
    Arrived(RegionHandle),
    Refused,
}

impl Travel {
    /// For the trace (`texture_trace::Step::Travel`).
    pub fn number(self) -> u64 {
        match self {
            Self::Asked(_) => 0,
            Self::Granted(_) => 1,
            Self::Arrived(_) => 2,
            Self::Refused => 3,
        }
    }
}

/// A teleport has this texture loaded: one of its users (`Entry::refs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Hold {
    /// The level that it asks while nothing is shown, then the one to end with.
    first: u8,
    level: u8,
    /// Which teleport, and its turn among those that it has loaded.
    trip: u32,
    turn: u32,
}

impl Entry {
    /// The level that a teleport asks of it.
    pub(super) fn held_level(&self) -> Option<u8> {
        let shown = self.decoded.is_some();
        self.hold.map(|hold| if shown { hold.level } else { hold.first })
    }

    /// Nothing else than a teleport uses it.
    pub(super) fn only_held(&self) -> bool {
        self.hold.is_some() && self.refs == 1
    }

    /// Its turn among those: each has its first picture before any has a finer
    /// one.
    pub(super) fn held_turn(&self) -> Option<u64> {
        let hold = self.hold.filter(|_| self.only_held())?;
        Some(u64::from(self.decoded.is_some()) << 32 | u64::from(hold.turn))
    }

    /// A teleport asks less of it: no finer level is wanted for that any more.
    /// (The next pass of `recompute_wants` alone knows which one the photo
    /// quality asks.)
    fn want_as_seen(&mut self, full_resolution: bool) {
        if !self.keep_pixels && !full_resolution {
            self.want = self.want.max(self.level_for(self.px_now()));
        }
    }

    /// The teleport asks for nothing finer than `level` any more. False when
    /// it did not.
    pub(super) fn hold_at(&mut self, level: u8) -> bool {
        match &mut self.hold {
            Some(hold) if hold.first.min(hold.level) < level => {
                (hold.first, hold.level) = (hold.first.max(level), hold.level.max(level));
                true
            }
            _ => false,
        }
    }
}

/// The place one is in.
struct Here {
    region: RegionHandle,
    file: PathBuf,
    /// What it shows, once the list of the last visit is read.
    visit: Option<Arc<Visit>>,
    coming: Option<Receiver<Visit>>,
    written: Instant,
    /// How far the visit was in the list that the file has.
    saved: Arc<Mutex<Option<Duration>>>,
}

/// The textures that a teleport has loaded.
struct Trip {
    number: u32,
    region: RegionHandle,
    ahead: Ahead,
    began: Instant,
    /// So many of them are asked for.
    taken: usize,
    /// It ended, one way or another: no more is asked for.
    over: bool,
}

#[derive(Default)]
pub(super) struct Places {
    /// What tells the grid from the others; empty when nothing is noted.
    grid: String,
    here: Option<Here>,
    /// Where a teleport leads, until its list is read.
    next: Option<RegionHandle>,
    reading: Option<(RegionHandle, Receiver<Option<Ahead>>)>,
    trip: Option<Trip>,
    /// Teleports since the viewer began.
    trips: u32,
    /// What becomes of the textures held, by a few at each frame.
    changes: VecDeque<(u32, Change)>,
}

/// What the card has for them.
#[derive(Clone, Copy)]
pub(super) struct Room {
    pub(super) slots: usize,
    /// Bytes of the textures there now.
    pub(super) bytes: u64,
}

/// Writes the list of a place, after a visit or during it. Two workers may be at
/// it at once: the list of a moment before does not replace the newer one.
fn keep(visit: &Visit, file: &Path, saved: &Mutex<Option<Duration>>) {
    let Some(list) = visit.to_keep() else { return };
    let mut saved = saved.lock().unwrap_or_else(|e| e.into_inner());
    if *saved > visit.looked() {
        return;
    }
    match crate::cache::write(file, &list) {
        Ok(()) => *saved = visit.looked(),
        Err(e) => log::warn!("texture places: a list was not written: {e}"),
    }
}

/// What tells a place from all others, and the file of its list.
fn place(grid: &str, cache_dir: &Path, region: RegionHandle) -> Option<(Vec<u8>, PathBuf)> {
    (!grid.is_empty()).then(|| {
        // (FNV-1a; the list itself says whose it is)
        let grid_number = grid.bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        });
        // (in the store itself: its name has the grid in it, and no grid has
        // an `objects` folder of its own)
        let store = crate::cache::shared_store(cache_dir);
        let file = crate::cache::path(store, "objects", &Uuid::from_u64_pair(grid_number, region), "places");
        ([grid.as_bytes(), &region.to_le_bytes()].concat(), file)
    })
}

impl TextureStreamer {
    /// A session begins on this grid, whose places are its own.
    /// `AURORA_TEXTURE_PLACES=0` notes nothing and loads nothing ahead; 1 does
    /// so in the demo too.
    pub fn enter_grid(&mut self, grid: &str, demo: bool) {
        let on = std::env::var("AURORA_TEXTURE_PLACES").map_or(!demo, |v| v.trim() != "0");
        self.places.grid = if on { grid.to_owned() } else { String::new() };
    }

    /// The session ends, or the viewer: the visit is written, and nothing is
    /// held any more.
    pub fn leave_places(&mut self, jobs: &Jobs) {
        self.leave(jobs);
        self.places = Places {
            trips: self.places.trips,
            ..Default::default()
        };
        let held: Vec<Uuid> = self.entries.iter().filter(|(_, e)| e.hold.is_some()).map(|(id, _)| *id).collect();
        held.iter().for_each(|id| self.unhold(id));
    }

    /// A teleport reaches this step.
    pub fn travels(&mut self, step: Travel, jobs: &Jobs, now: Instant) {
        match step {
            Travel::Asked(to) => {
                if let Some(to) = to {
                    self.heads_for(to);
                }
            }
            Travel::Granted(to) => {
                // (from now on the objects of the place left go)
                if self.places.here.as_ref().is_some_and(|here| here.region != to) {
                    self.leave(jobs);
                }
                self.heads_for(to);
            }
            Travel::Arrived(at) => self.arrive(at, jobs, now),
            Travel::Refused => {
                // (after a grant the session is with the other region already:
                // nothing is noted until an arrival says where one is)
                (self.places.next, self.places.reading) = (None, None);
                let short = !self.roomy();
                if let Some(trip) = &mut self.places.trip {
                    trip.ahead.stayed(short, now);
                    trip.over = true;
                }
            }
        }
    }

    fn heads_for(&mut self, to: RegionHandle) {
        let places = &mut self.places;
        let here = places.here.as_ref().is_some_and(|here| here.region == to);
        let under_way = places.trip.as_ref().is_some_and(|trip| trip.region == to && !trip.over);
        let read = places.reading.as_ref().is_some_and(|reading| reading.0 == to);
        if !(here || under_way || read) {
            (places.next, places.reading) = (Some(to), None);
        }
    }

    fn arrive(&mut self, at: RegionHandle, jobs: &Jobs, now: Instant) {
        let Some((place, file)) = place(&self.places.grid, &self.cache_dir, at) else {
            return;
        };
        (self.places.next, self.places.reading) = (None, None);
        if let Some(trip) = self.places.trip.as_mut().filter(|trip| !trip.over) {
            trip.ahead.arrived(&place, now);
            trip.over = true;
            let asks = trip.ahead.asks();
            let there = asks.iter().filter_map(|ask| self.entries.get(&Uuid::from_u128(ask.id)));
            log::info!(
                "texture places: arrived after {:.1} s, {} of {} textures are on the card",
                now.saturating_duration_since(trip.began).as_secs_f32(),
                there.filter(|e| e.decoded.is_some()).count(),
                asks.len()
            );
        }
        if self.places.here.as_ref().is_some_and(|here| here.region == at) {
            return;
        }
        self.leave(jobs);
        let (tell, coming) = crossbeam_channel::bounded(1);
        let read = file.clone();
        jobs.run(move || {
            let kept = crate::cache::read_touch(&read).ok();
            let _ = tell.send(Visit::begin(&place, kept.as_deref(), now));
        });
        self.places.here = Some(Here {
            region: at,
            file,
            visit: None,
            coming: Some(coming),
            written: now,
            saved: Arc::default(),
        });
    }

    /// The visit is over: its list is written.
    fn leave(&mut self, jobs: &Jobs) {
        if let Some(here) = self.places.here.take()
            && let Some(visit) = here.visit
        {
            jobs.run(move || keep(&visit, &here.file, &here.saved));
        }
    }

    /// Goes on with the teleport under way and with the visit, once a frame.
    pub fn travel(&mut self, renderer: &mut Renderer, jobs: &Jobs) {
        let table = &renderer.textures;
        // (an eighth of the slots is left to what else comes into view)
        let taken = table.live().saturating_add(table.capacity() / 8);
        let room = Room {
            slots: table.capacity().saturating_sub(taken) as usize,
            bytes: table.bytes(),
        };
        self.travel_on(renderer, jobs, room, Instant::now());
    }

    pub(super) fn travel_on(&mut self, table: &mut impl SlotTable, jobs: &Jobs, room: Room, now: Instant) {
        self.go_on_visiting(jobs, now);
        self.read_lists(jobs, room.bytes, now);
        if self.in_crisis() || self.wants_dropped {
            (self.places.next, self.places.reading) = (None, None);
            self.drop_trip();
        }
        // (a frame does one or the other)
        if !self.take_asks(table, room.slots) {
            self.make_changes(now);
        }
    }

    fn go_on_visiting(&mut self, jobs: &Jobs, now: Instant) {
        let Some(here) = &mut self.places.here else { return };
        if let Some(visit) = here.coming.as_ref().and_then(|coming| coming.try_recv().ok()) {
            (here.visit, here.coming) = (Some(Arc::new(visit)), None);
        }
        if now.saturating_duration_since(here.written) >= WRITTEN_EVERY
            && let Some(visit) = here.visit.clone()
        {
            here.written = now;
            let (file, saved) = (here.file.clone(), here.saved.clone());
            jobs.run(move || keep(&visit, &file, &saved));
        }
    }

    /// The list of the place where a teleport leads is read by a worker, which
    /// makes out what to load of it.
    fn read_lists(&mut self, jobs: &Jobs, on_card: u64, now: Instant) {
        if let Some((region, answer)) = &self.places.reading {
            let region = *region;
            match answer.try_recv() {
                Err(TryRecvError::Empty) => return,
                // (a worker that ended in a panic)
                Err(TryRecvError::Disconnected) => self.places.reading = None,
                Ok(ahead) => {
                    self.places.reading = None;
                    self.drop_trip();
                    if let Some(ahead) = ahead {
                        self.begin(ahead, region, now);
                    }
                }
            }
        }
        let target = self.stats.target_bytes;
        if self.places.next.is_none() || target == 0 || !self.may_hold() {
            return;
        }
        let Some((region, (place, file))) = self
            .places
            .next
            .take()
            .and_then(|to| Some((to, place(&self.places.grid, &self.cache_dir, to)?)))
        else {
            return;
        };
        // (once there, what the place left alone shows goes first)
        let budget = (target / 100 * 85).saturating_sub(on_card).max(target / 4);
        let shown: Vec<(u128, u8)> = self
            .entries
            .iter()
            .filter_map(|(id, e)| Some((id.as_u128(), e.decoded.filter(|_| e.source == TexSource::Asset)?)))
            .collect();
        let (tell, answer) = crossbeam_channel::bounded(1);
        jobs.run(move || {
            let ahead = crate::cache::read_touch(&file).ok().and_then(|kept| {
                let shown: HashMap<u128, u8> = shown.into_iter().collect();
                Ahead::new(&place, &kept, budget, now, |id| shown.get(&id).copied())
            });
            let _ = tell.send(ahead);
        });
        self.places.reading = Some((region, answer));
    }

    fn begin(&mut self, ahead: Ahead, region: RegionHandle, now: Instant) {
        log::info!(
            "texture places: {} textures of the last visit to have on the card before the arrival",
            ahead.asks().len()
        );
        self.places.trips = self.places.trips.wrapping_add(1);
        self.places.trip = Some(Trip {
            number: self.places.trips,
            region,
            ahead,
            began: now,
            taken: 0,
            over: false,
        });
    }

    /// Begins to hold some of what the teleport is to load. False: nothing
    /// more to begin, or not now.
    fn take_asks(&mut self, table: &mut impl SlotTable, slots: usize) -> bool {
        if !self.may_hold() {
            return false;
        }
        let Some(trip) = self.places.trip.as_mut().filter(|trip| !trip.over) else {
            return false;
        };
        let asks: Vec<Ask> = trip.ahead.asks().iter().skip(trip.taken).take(TAKEN.min(slots)).copied().collect();
        let (number, from) = (trip.number, trip.taken as u32);
        trip.taken += asks.len();
        for (turn, ask) in (from..).zip(&asks) {
            self.hold(table, ask, number, turn);
        }
        !asks.is_empty()
    }

    fn hold(&mut self, table: &mut impl SlotTable, ask: &Ask, trip: u32, turn: u32) {
        let id = Uuid::from_u128(ask.id);
        let ours = self.local_slots.contains_key(&id) || self.legacy_bump_entries.contains_key(&id);
        if ours || reserved_slot(&id).is_some() || self.evicted_gone.contains_key(&id) {
            return;
        }
        match self.entries.get_mut(&id) {
            Some(e) if e.source != TexSource::Asset || e.keep_pixels || e.refresh || e.unavailable() => return,
            // (one of a teleport before this one stays held, for this one)
            Some(e) if e.hold.is_some() => {}
            Some(e) => {
                e.refs += 1;
                e.unused_since = None;
            }
            None => {
                self.add(table, id, TexSource::Asset, None);
            }
        }
        let Some(e) = self.entries.get_mut(&id) else { return };
        let (first, level) = (ask.first, ask.level);
        e.hold = Some(Hold { first, level, trip, turn });
        // (its first picture is made for the arrival, shown or not)
        e.waits = false;
        e.want = e.held_level().map_or(e.want, |held| held.min(e.want));
        trace::mark(trace::Step::Held, &id, e.want, ask.side.into());
        Self::settle(&mut self.todo, &mut self.counts, id, e);
    }

    /// Nothing is held for that teleport any more.
    pub(super) fn drop_trip(&mut self) {
        if let Some(trip) = self.places.trip.take() {
            let all = trip.ahead.asks().iter().map(|ask| Change { id: ask.id, hold: None });
            self.places.changes.extend(all.map(|change| (trip.number, change)));
        }
    }

    fn make_changes(&mut self, now: Instant) {
        if let Some(trip) = &mut self.places.trip {
            let (entries, uploads) = (&self.entries, &self.uploads);
            // (or on its way there)
            let on_card = |id: u128| {
                let id = Uuid::from_u128(id);
                let e = entries.get(&id)?;
                uploads.level(&id, e.epoch).into_iter().chain(e.decoded).min()
            };
            let changes = trip.ahead.changes(now, on_card);
            self.places.changes.extend(changes.into_iter().map(|change| (trip.number, change)));
            if trip.ahead.is_over() {
                self.places.trip = None;
            }
        }
        for _ in 0..LET_GO {
            let Some((trip, change)) = self.places.changes.pop_front() else {
                return;
            };
            let id = Uuid::from_u128(change.id);
            let Some(e) = self.entries.get_mut(&id) else { continue };
            // (a teleport asked for since may hold it)
            if e.hold.is_none_or(|hold| hold.trip != trip) {
                continue;
            }
            match change.hold {
                None => self.unhold(&id),
                Some(level) => {
                    e.hold_at(level);
                    e.want_as_seen(self.full_resolution);
                    self.decodes_to_revisit |= e.decoding;
                    Self::settle(&mut self.todo, &mut self.counts, id, e);
                }
            }
        }
    }

    /// It stays only where something else uses it.
    pub(super) fn unhold(&mut self, id: &Uuid) {
        if let Some(e) = self.entries.get_mut(id)
            && e.hold.take().is_some()
        {
            e.want_as_seen(self.full_resolution);
            self.decodes_to_revisit |= e.decoding;
            self.release(id);
        }
    }

    /// Notes what the place shows, once every size on screen is known.
    pub(super) fn look_around(&mut self, now: Instant) {
        let visit = self.places.here.as_mut().and_then(|here| here.visit.as_mut());
        // (the photo quality shows everything finer than the screen asks)
        let Some(visit) = visit.filter(|visit| visit.due(now) && !self.full_resolution) else {
            return;
        };
        let in_use = self.entries.iter().filter_map(|(id, e)| {
            let used = e.refs > u32::from(e.hold.is_some());
            let of_the_place = e.source == TexSource::Asset && !e.urgent && !e.keep_pixels && !e.gone;
            if !(used && of_the_place) || self.ui_wanted.contains(id) || self.legacy_bump_entries.contains_key(id) {
                return None;
            }
            let level = e.decoded.map_or(e.want, |shown| shown.min(e.want));
            let bytes = u32::try_from(bytes_at(e, level, self.bc7)).unwrap_or(u32::MAX);
            (bytes > 0).then(|| Shown {
                id: id.as_u128(),
                level,
                bytes,
                side: e.seen_px as u16,
                worn: e.users.remote_only(false),
            })
        });
        Arc::make_mut(visit).look(now, in_use);
    }
}

#[cfg(test)]
#[path = "texture_travel/tests.rs"]
mod tests;

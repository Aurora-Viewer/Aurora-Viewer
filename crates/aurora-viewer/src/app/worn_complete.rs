//! Avatars left without what they wear (issue #1858): found, and completed.
//!
//! In a busy region the simulator stops sending before every avatar around
//! has all it wears, and does not catch up by itself, even once they are
//! looked at. What it lists for an avatar (world/worn_listed.rs) tells which
//! objects never came; asking for the avatar again only brings the root prim
//! of each, so the one thing that brings the rest is the interest list's
//! `360` mode (app/interest_list.rs), what Area Search and the 360° photo
//! ask for. Nobody should have to open one of them to see people dressed.
//!
//! **What a change of mode does**, read in the logs of 2026-12-23 to 25 (the
//! simulator's own rules are not public). The region starts its sending all
//! over again at each one, the request and its end alike, from where the
//! camera is at that moment: the nearest avatars first, each with all it
//! wears, those the viewer has already included. In a crowd it stops by
//! itself 45 to 65 s later, once it has sent about 16 000 worn prims; the
//! avatars beyond have next to nothing. In the usual mode, most of those out
//! of the camera's view are passed over, however near (3 to 17 m, at each of
//! the three arrivals of 2026-12-25). So:
//!
//! - asked again from the same place, it sends the same ones, in either mode:
//!   five sendings brought 11 % of what was missing, and nothing at all of 6
//!   avatars passed over at 5 to 17 m. Asked once the camera had moved (some
//!   3 m; less was not measured), it sent those 6 within 11 s, in view or
//!   not, as it did 45 of 47 others within 20 m;
//! - coming closer is not enough by itself: nothing more comes until the next
//!   change of mode;
//! - a request made while the region is sending cuts it, and it goes through
//!   what the viewer has again.
//!
//! So, once a second, the avatars within the draw distance, on every side,
//! are compared with their lists, which asks nothing of anyone. Each region
//! is followed apart ([`Sender`]). While it sends ([`Flow`]), it is left to
//! it. Once it has done, some still missing something, it is asked for
//! everything only once the camera has moved since that sending started
//! ([`MOVED`]) and has stopped ([`STANDS`]), for an avatar that is well
//! closer than it was then ([`CLOSER`], [`STEP`]), or nearer than half of
//! those dressed ([`half_way`]): that one was passed over, and nobody comes
//! 5 m closer to someone 3 m away. A place too small for the region to have
//! stopped short ([`FULL`]) is asked once without that: what is missing there
//! was lost.
//! However the camera moves, none is made again around a spot the region was
//! asked from, or told the usual mode again ([`SPOT`]). Away from those there
//! is no other wait: the region having done, the usual mode's own sending
//! included, already keeps two requests a minute or two apart in a crowd.
//!
//! The request lasts until nothing is missing and their prims have stopped
//! coming ([`SETTLED`]), or until the region has nothing more to send; then it
//! is told the usual mode again. Ended by a clock, in a place of 75 avatars,
//! it left 14 of them without what was on its way. What did not come though
//! its avatar was within reach is asked for again three times at most while
//! that avatar stays ([`TRIES`]), so that a list naming an object already
//! detached does not cost a request at each stop.
//!
//! No other viewer asks for this by itself: the Second Life viewer sends the
//! `360` mode for its 360° photo and from its Advanced menu only, Firestorm
//! and Alchemy for a window that lists the objects around as well.
//!
//! Meanwhile an avatar of which less than three quarters has come is not
//! shown undressed (`Scene::set_awaited`, scene/loading.rs): those still
//! expected are told to the scene, until given up.
//!
//! How many prims an object has is not known: one that came without its
//! linked prims looks complete. "Reload avatar" makes the same request
//! whatever is missing.
use super::*;
use aurora_net::RegionHandle;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use uuid::Uuid;

const LOOK: Duration = Duration::from_secs(1);
/// Missing as many objects for this long: they are not on their way.
const STUCK: Duration = Duration::from_secs(10);
/// The others still arriving are waited for no longer than this: in a busy
/// place someone always is.
const STUCK_LONG: Duration = Duration::from_secs(25);
/// No prim of theirs came for this long: they are complete.
const SETTLED: Duration = Duration::from_secs(5);
/// What the regions send is counted over this long ([`Flow`]).
const SPAN: Duration = Duration::from_secs(10);
/// A pause no longer than this is not the end of what a region sends.
const LULL: Duration = Duration::from_secs(5);
/// Fewer objects than this are not a region at work, nor an answer.
const TRICKLE: usize = 30;
/// A region that has sent nothing new yet is waited for longer: one of 85
/// avatars took 16 to 31 s to answer (2026-12-01).
const UNANSWERED: Duration = Duration::from_secs(45);
/// A region at work that dresses nobody is left to it no longer than this:
/// going again through the 30 000 objects of a busy place takes 80 s, and one
/// whose scripts change its objects all the time never looks done.
const PATIENCE: Duration = Duration::from_secs(90);
/// A request lasts no longer, should the region never be quiet.
const LONGEST: Duration = Duration::from_secs(300);
/// A region is not asked this near (m) to where it was told a mode, for that
/// long: it would send the same avatars again.
const SPOT: f32 = 10.0;
const SPOT_KEPT: Duration = Duration::from_secs(300);
/// An avatar left out is well closer at this share of the distance it was at
/// when the region last started sending...
const CLOSER: f32 = 2.0 / 3.0;
/// ...and by this at least (m): a few steps change nothing.
const STEP: f32 = 5.0;
/// Nearer than this (m) to where it was when a region last started sending, a
/// request brings next to nothing: none of the 6 avatars at 5 to 17 m, twice.
/// All 6 came from 3 m away, whatever the view (2026-12-25).
const MOVED: f32 = 3.0;
/// The camera of an arrival finds its place in this long.
const PLACED: Duration = Duration::from_secs(5);
/// The camera has stopped: within this (m) for that long. What the region
/// sends next goes by where it is when asked.
const STANDING: f32 = 1.0;
const STANDS: Duration = Duration::from_secs(3);
/// The avatars of a region wearing as many prims in all, it may have stopped
/// before the others (crowds left incomplete: 15 600 to 19 500 worn prims
/// known, those of the agent and of the avatars beyond included).
const FULL: usize = 12_000;
/// The requests made for the same objects of an avatar, at most.
const TRIES: u32 = 4;
/// Requests that failed before an avatar is shown as it is...
const SHOWN_AFTER: u32 = 3;
/// ...or how long after it first missed something.
const HOLD: Duration = Duration::from_secs(300);
/// A reloaded avatar misses nothing that is known of: what may come is
/// waited for at least this long.
const RELOADED: Duration = Duration::from_secs(20);
/// The HUDs, never sent to anyone but their wearer.
const HUD_POINTS: std::ops::RangeInclusive<u8> = 31..=38;

/// An avatar around (not ours).
pub(super) struct Around {
    pub(super) id: Uuid,
    pub(super) region: RegionHandle,
    pub(super) listed: usize,
    /// Listed objects that do not hang from it, with their points.
    pub(super) missing: Vec<(Uuid, u8)>,
    pub(super) pos: glam::Vec3,
    pub(super) distance: f32,
    /// Beyond the draw distance: not drawn, nothing to ask for.
    pub(super) beyond: bool,
}

/// One avatar within the draw distance.
#[derive(Debug, Clone, PartialEq)]
struct Near {
    id: Uuid,
    region: RegionHandle,
    /// From the camera (m).
    distance: f32,
    missing: Vec<Uuid>,
}

/// One that misses objects not given up.
struct Wanting<'a> {
    avatar: &'a Near,
    missing: usize,
    /// Some of them were never asked for.
    never: bool,
}

/// What a look is told besides the avatars.
#[derive(Debug, Clone)]
struct Now {
    at: Instant,
    /// The objects each region sent in full since the login, known already
    /// or not (`NetStats::objects_full_of`: not those found in the object
    /// cache, which come much faster than any region sends).
    received: HashMap<RegionHandle, u64>,
    /// A window already asks for everything.
    everything: bool,
    /// Where the camera is.
    eye: glam::Vec3,
}

/// Whether a region is still going through what it has to send.
///
/// The measure is relative, as connections differ: a pass keeps its pace,
/// new objects or not, and drops to a third of it or less once done, to what
/// changes around (busy regions, 2026-12-23 and 24: 52 % of the pass's best
/// at the least during one, 38 % at the most after).
#[derive(Debug, Default)]
struct Flow {
    /// Received, and gained by the avatars, at the looks of the last [`SPAN`].
    seen: VecDeque<(Instant, u64, usize)>,
    /// Objects received in the last [`SPAN`], and at the most since the mode
    /// last changed.
    rate: u64,
    pass: u64,
    /// Missing objects that came to the avatars, in all and in that time.
    gained: usize,
    gaining: usize,
    /// What each avatar missed at the last look.
    missed: HashMap<Uuid, usize>,
    /// Enough of them came for more to be on their way.
    dressing: bool,
    /// The last look that found the region at its pace, or the last change
    /// of mode.
    sending: Option<Instant>,
    turned: Option<Instant>,
    /// The last look that found it dressing someone.
    dressed: Option<Instant>,
}

impl Flow {
    /// `here`: its avatars; `missing`: the objects they wait for, those
    /// given up apart; `received`: what it has sent.
    fn see(&mut self, here: &[&Near], missing: usize, received: u64, now: Instant) {
        let gained: usize = here
            .iter()
            .filter_map(|a| Some(self.missed.get(&a.id)?.saturating_sub(a.missing.len())))
            .sum();
        self.gained += gained;
        self.missed = here.iter().map(|a| (a.id, a.missing.len())).collect();
        self.seen.push_back((now, received, self.gained));
        while self.seen.get(1).is_some_and(|(t, ..)| now.saturating_duration_since(*t) >= SPAN) {
            self.seen.pop_front();
        }
        if let Some((_, before, gained)) = self.seen.front() {
            (self.rate, self.gaining) = (received.saturating_sub(*before), self.gained - gained);
        }
        self.pass = self.pass.max(self.rate);
        if self.rate >= TRICKLE as u64 && self.rate * 2 >= self.pass {
            self.sending = Some(now);
        }
        // (one in twenty in that time: a few strays do not count)
        self.dressing = self.gaining > 0 && self.gaining * 20 >= missing;
        if self.dressing {
            self.dressed = Some(now);
        }
    }

    /// The region was told another mode: it starts all over again.
    fn starts_again(&mut self, now: Instant) {
        self.seen.drain(..self.seen.len().saturating_sub(1));
        (self.rate, self.gaining, self.pass, self.dressing) = (0, 0, 0, false);
        (self.sending, self.turned) = (Some(now), Some(now));
    }

    fn at_work(&self, now: Instant) -> bool {
        self.dressing || self.sending.is_some_and(|t| now.saturating_duration_since(t) < LULL)
    }

    /// It has been long enough in this mode to have gone through it all, and
    /// dressed nobody for as long.
    fn had_its_time(&self, now: Instant) -> bool {
        let long_ago = |t: Option<Instant>| t.is_none_or(|t| now.saturating_duration_since(t) >= PATIENCE);
        long_ago(self.turned) && long_ago(self.dressed)
    }

    /// It sent something since: the change of mode reached it.
    fn heard(&self) -> bool {
        self.pass >= TRICKLE as u64
    }
}

/// Where a region was asked from, or told the usual mode again.
#[derive(Debug, Clone, Copy)]
struct Spot {
    at: glam::Vec3,
    when: Instant,
    /// The camera had moved ([`MOVED`]) since the sending before. If not, it
    /// brought nothing, and says nothing of what a request from there would.
    moved: bool,
}

/// One region: neighbours are told their modes apart, and send apart.
#[derive(Debug, Default)]
struct Sender {
    flow: Flow,
    /// Whether it may have stopped short, once it has done.
    full: Option<bool>,
    /// Where the camera was when it last started sending.
    place: glam::Vec3,
    /// First seen then, and told no mode since: the camera of an arrival is
    /// still being placed for a moment ([`PLACED`]).
    arrived: Option<Instant>,
    /// From where it was told a mode, and when.
    spots: Vec<Spot>,
    /// [`Change::LeftToIt`] and [`Change::TooFar`] were told.
    left_to_it: bool,
    too_far: bool,
}

#[derive(Debug)]
struct Request {
    since: Instant,
    /// It does not end before.
    least: Duration,
    avatars: HashMap<Uuid, RegionHandle>,
    /// Those it is made for: the others are too far to count on it.
    aimed: HashSet<Uuid>,
    /// Their worn prims, and when one last came.
    prims: usize,
    came: Instant,
    /// The objects of the regions asked, when [`TRICKLE`] more last came...
    objects: Option<usize>,
    flowed: Instant,
    /// ...which they did at least once.
    answered: bool,
}

impl Request {
    fn new(avatars: HashMap<Uuid, RegionHandle>, aimed: HashSet<Uuid>, least: Duration, now: Instant) -> Request {
        Request {
            since: now,
            least,
            avatars,
            aimed,
            prims: 0,
            came: now,
            objects: None,
            flowed: now,
            answered: false,
        }
    }

    /// `objects`: those of the regions asked, now.
    fn see(&mut self, prims: usize, objects: usize, now: Instant) {
        if prims != self.prims {
            (self.prims, self.came) = (prims, now);
        }
        let before = *self.objects.get_or_insert(objects);
        if objects >= before + TRICKLE {
            (self.objects, self.flowed, self.answered) = (Some(objects), now, true);
        } else {
            self.objects = Some(before.min(objects));
        }
    }

    /// `at_work`: one of the regions asked is (`Flow::at_work`).
    fn over(&self, missing: usize, at_work: bool, now: Instant) -> bool {
        let since = |t: Instant| now.saturating_duration_since(t);
        let settled = missing == 0 && since(self.came) >= SETTLED;
        // it has no more: the usual mode brings some of the rest, sooner
        // than waiting here for the few objects that change
        let done = !at_work && (self.answered || since(self.since) >= UNANSWERED);
        let nothing_new = since(self.flowed) >= PATIENCE;
        self.avatars.is_empty() || (since(self.since) >= self.least && (settled || done || nothing_new)) || since(self.since) >= LONGEST
    }
}

/// What a look changed, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// `closer`: those the camera has come closer to; `gone`: how far (m) it
    /// is from where their region last started sending.
    Started {
        avatars: usize,
        missing: usize,
        closer: usize,
        gone: u32,
    },
    /// Some have waited long enough, but their region is at work (told once
    /// until the mode changes).
    LeftToIt {
        avatars: usize,
        missing: usize,
        received: u64,
    },
    /// Their region has done, and nobody left out is near enough to ask
    /// again (told once until the mode changes).
    TooFar {
        avatars: usize,
        missing: usize,
    },
    Ended {
        avatars: usize,
        missing: usize,
        prims: usize,
    },
}

/// The avatars of a region wear so much that it may have stopped sending
/// before the others ([`FULL`]).
fn stopped_short(near: &[Near], prims: impl Fn(&Uuid) -> usize, region: RegionHandle) -> bool {
    near.iter().filter(|a| a.region == region).map(|a| prims(&a.id)).sum::<usize>() >= FULL
}

/// Half of the avatars of a region that miss nothing are farther (m). One
/// that misses something nearer than this was not beyond what the region
/// sends: it was passed over, out of the camera's view.
fn half_way(near: &[Near], region: RegionHandle) -> f32 {
    let dressed = near.iter().filter(|a| a.region == region && a.missing.is_empty());
    let mut distances: Vec<f32> = dressed.map(|a| a.distance).collect();
    distances.sort_unstable_by(f32::total_cmp);
    distances.get(distances.len() / 2).copied().unwrap_or(0.0)
}

/// The camera is well closer to an avatar than it was.
fn well_closer(from: f32, distance: f32) -> bool {
    distance <= from * CLOSER && from - distance >= STEP
}

/// What was asked for and did not come, though its avatar was near (the
/// objects: of a region that answered, or the last time). Another region
/// was not asked.
#[derive(Debug, Default)]
struct GivenUp {
    region: RegionHandle,
    objects: HashSet<Uuid>,
    requests: u32,
}

#[derive(Default)]
pub(super) struct WornComplete {
    looked: Option<Instant>,
    /// Number of missing attachment roots at the last survey, for profiling.
    pub(super) missing_roots: Option<usize>,
    /// How many objects each incomplete avatar misses, since when.
    watched: HashMap<Uuid, (usize, Instant)>,
    /// The regions around that sent something.
    senders: HashMap<RegionHandle, Sender>,
    /// A window asked for everything at the last look.
    everything: bool,
    /// What was asked for and did not come, by avatar.
    asked: HashMap<Uuid, GivenUp>,
    /// How far each avatar was when its region last started sending, or
    /// when it came there.
    from: HashMap<Uuid, (RegionHandle, f32)>,
    /// Where the camera is, since when.
    eye: Option<(glam::Vec3, Instant)>,
    /// When each avatar first missed something.
    first: HashMap<Uuid, Instant>,
    request: Option<Request>,
    /// The longest look of the current request, for the log.
    slowest: Duration,
}

/// `AURORA_WORN_COMPLETE=0`: nothing is asked for, to compare.
fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_WORN_COMPLETE").as_deref() != Ok("0"))
}

impl WornComplete {
    /// The regions everything is asked of, sorted.
    pub(super) fn regions(&self) -> Vec<RegionHandle> {
        let mut regions: Vec<RegionHandle> = self.request.iter().flat_map(|r| r.avatars.values().copied()).collect();
        regions.sort_unstable();
        regions.dedup();
        regions
    }

    /// "Reload avatar": the same request, whatever is known to be missing.
    pub(super) fn reload(&mut self, id: Uuid, region: RegionHandle, now: Instant) {
        self.asked.remove(&id);
        let told = self.regions().contains(&region);
        let (mut avatars, mut aimed) = self.request.take().map(|r| (r.avatars, r.aimed)).unwrap_or_default();
        avatars.insert(id, region);
        aimed.insert(id);
        self.request = Some(Request::new(avatars, aimed, RELOADED, now));
        if !told {
            self.starts_again(&[region], self.eye.map(|(at, _)| at), true, now);
        }
    }

    /// A border crossing changed what positions are relative to.
    pub(super) fn shift(&mut self, delta: glam::Vec3) {
        let eye = self.eye.iter_mut().map(|(at, _)| at);
        let senders = self.senders.values_mut();
        for at in senders
            .flat_map(|s| s.spots.iter_mut().map(|spot| &mut spot.at).chain([&mut s.place]))
            .chain(eye)
        {
            *at += delta;
        }
    }

    /// These regions start their sending again, from where the camera is
    /// (`eye`); `asked`: for what an avatar misses. The others do not. (Their
    /// avatars count from where the next look finds them.)
    fn starts_again(&mut self, regions: &[RegionHandle], eye: Option<glam::Vec3>, asked: bool, now: Instant) {
        for region in regions {
            let s = self.senders.entry(*region).or_default();
            s.flow.starts_again(now);
            (s.left_to_it, s.too_far, s.full) = (false, false, None);
            let Some(at) = eye else { continue };
            if asked {
                // (or it had for the request that ends there)
                let there = |spot: &Spot| spot.moved && spot.at.distance(at) < MOVED;
                let moved = s.place.distance(at) >= MOVED || s.spots.last().is_some_and(there);
                s.spots.push(Spot { at, when: now, moved });
            }
            (s.place, s.arrived) = (at, None);
        }
        self.from.retain(|_, (region, _)| !regions.contains(region));
    }

    fn at_work(&self, region: RegionHandle, now: Instant) -> bool {
        self.senders.get(&region).is_some_and(|s| s.flow.at_work(now))
    }

    /// Every [`LOOK`]. `near`: the avatars within the draw distance; `here`:
    /// an avatar is still in the scene; `prims`: the worn prims of one;
    /// `objects`: the objects of these regions.
    fn look(
        &mut self,
        near: &[Near],
        here: impl Fn(&Uuid) -> bool,
        prims: impl Fn(&Uuid) -> usize,
        objects: impl Fn(&[RegionHandle]) -> usize,
        told: Now,
    ) -> Option<Change> {
        let now = told.at;
        let around = near.iter().map(|a| &a.region).chain(told.received.keys());
        for region in around {
            self.senders.entry(*region).or_insert_with(|| Sender {
                arrived: Some(now),
                ..Default::default()
            });
        }
        // (one we left starts all over again if we come back)
        let around = |r: &RegionHandle| told.received.contains_key(r) || near.iter().any(|a| a.region == *r);
        self.senders.retain(|region, _| around(region));
        if self.everything != told.everything {
            self.everything = told.everything;
            let all: Vec<RegionHandle> = self.senders.keys().copied().collect();
            self.starts_again(&all, Some(told.eye), false, now);
        }
        if self.eye.is_none_or(|(at, _)| at.distance(told.eye) > STANDING) {
            self.eye = Some((told.eye, now));
        }
        self.asked
            .retain(|id, g| here(id) && !near.iter().any(|a| a.id == *id && a.region != g.region));
        self.from.retain(|id, _| here(id));
        let wanting: Vec<Wanting> = near
            .iter()
            .map(|a| {
                let asked = self.asked.get(&a.id);
                let new = a.missing.iter().filter(|id| !asked.is_some_and(|g| g.objects.contains(id))).count();
                let given_up = asked.is_some_and(|g| g.requests >= TRIES);
                Wanting {
                    avatar: a,
                    missing: if given_up { new } else { a.missing.len() },
                    never: new > 0,
                }
            })
            .filter(|w| w.missing > 0)
            .collect();
        for (region, s) in &mut self.senders {
            if s.arrived.is_some_and(|t| now.saturating_duration_since(t) < PLACED) {
                s.place = told.eye;
            }
            let there: Vec<&Near> = near.iter().filter(|a| a.region == *region).collect();
            let missing = wanting.iter().filter(|w| w.avatar.region == *region).map(|w| w.missing).sum();
            s.flow.see(&there, missing, told.received.get(region).copied().unwrap_or(0), now);
            if s.flow.at_work(now) {
                // (counted again as it changes, then kept once it has done)
                s.full = None;
            }
        }
        for a in near {
            let from = self.from.entry(a.id).or_insert((a.region, a.distance));
            if from.0 != a.region {
                *from = (a.region, a.distance);
            }
        }
        let regions = self.regions();
        let at_work = regions.iter().any(|r| self.at_work(*r, now));
        if let Some(r) = &mut self.request {
            r.avatars.retain(|id, _| near.iter().any(|a| a.id == *id));
            // (those that came since are being sent as well)
            let more = || wanting.iter().filter(|w| regions.contains(&w.avatar.region));
            r.avatars.extend(more().map(|w| (w.avatar.id, w.avatar.region)));
            r.see(r.avatars.keys().map(&prims).sum(), objects(&regions), now);
            let missing: usize = more().map(|w| w.missing).sum();
            if !r.over(missing, at_work, now) {
                return None;
            }
            // The nearest come first: how far the sending went is told by those
            // it dressed. One beyond them was not refused anything, unless the
            // region did not stop short.
            let from = |a: &Near| self.from.get(&a.id).map_or(f32::MAX, |(_, d)| *d);
            let asked = || near.iter().filter(|a| r.avatars.contains_key(&a.id));
            let within = |region: RegionHandle| {
                if !stopped_short(near, &prims, region) {
                    return f32::MAX;
                }
                let dressed = asked().filter(|a| a.region == region && a.missing.is_empty()).map(from);
                let first = asked().filter(|a| a.region == region && r.aimed.contains(&a.id)).map(from);
                dressed.fold(0.0, f32::max).max(first.fold(f32::MAX, f32::min))
            };
            let reached: HashMap<RegionHandle, f32> = regions.iter().map(|r| (*r, within(*r))).collect();
            let refused = |a: &&Near| !a.missing.is_empty() && reached.get(&a.region).is_some_and(|d| from(a) <= *d);
            for a in asked().filter(|a| r.aimed.contains(&a.id)).filter(refused) {
                let g = self.asked.entry(a.id).or_default();
                g.region = a.region;
                g.requests += 1;
                // (a request the region did not get says nothing of them)
                if self.senders.get(&a.region).is_some_and(|s| s.flow.heard()) || g.requests >= TRIES {
                    g.objects.extend(&a.missing);
                }
            }
            let change = Change::Ended {
                avatars: r.avatars.len(),
                missing,
                prims: r.prims,
            };
            self.watched.retain(|id, _| !r.avatars.contains_key(id));
            self.request = None;
            self.starts_again(&regions, Some(told.eye), true, now);
            return Some(change);
        }
        self.watched.retain(|id, _| wanting.iter().any(|w| w.avatar.id == *id));
        for w in &wanting {
            let seen = self.watched.entry(w.avatar.id).or_insert((w.missing, now));
            if seen.0 != w.missing {
                *seen = (w.missing, now);
            }
        }
        let since = |t: Instant| now.saturating_duration_since(t);
        if told.everything || !self.eye.is_some_and(|(_, t)| since(t) >= STANDS) {
            return None;
        }
        let waited = |w: &Wanting, d: Duration| self.watched.get(&w.avatar.id).is_some_and(|(_, t)| since(*t) >= d);
        let mut places: Vec<RegionHandle> = wanting.iter().map(|w| w.avatar.region).collect();
        places.sort_unstable();
        places.dedup();
        let (mut aimed, mut regions, mut closer, mut nearest) = (HashSet::new(), Vec::new(), 0, f32::MAX);
        // (what there is to say of a region that is not asked)
        let mut note = None;
        for region in places {
            let Some(s) = self.senders.get_mut(&region) else { continue };
            let there: Vec<&Wanting> = wanting.iter().filter(|w| w.avatar.region == region).collect();
            let waits = |d: Duration| there.iter().filter(|w| waited(w, d)).count();
            let too_long = waits(PATIENCE) > 0 && s.flow.had_its_time(now);
            let wait = s.flow.at_work(now) && !too_long;
            let stuck = waits(STUCK);
            if stuck == 0 || (stuck < there.len() && waits(STUCK_LONG) == 0) || (wait && s.left_to_it) {
                continue;
            }
            s.spots.retain(|spot| since(spot.when) < SPOT_KEPT);
            let mut around = s.spots.iter().filter(|spot| spot.at.distance(told.eye) < SPOT).peekable();
            let elsewhere = around.peek().is_none();
            let gone = s.place.distance(told.eye);
            let moved = gone >= MOVED && !around.any(|spot| spot.moved);
            let half_way = half_way(near, region);
            let (mut those, mut came) = (Vec::new(), 0);
            for w in there.iter().filter(|w| waited(w, STUCK)) {
                let came_closer = self
                    .from
                    .get(&w.avatar.id)
                    .is_some_and(|(_, from)| well_closer(*from, w.avatar.distance));
                let mut full = || *s.full.get_or_insert_with(|| stopped_short(near, &prims, region));
                if (moved && (came_closer || w.avatar.distance < half_way)) || (elsewhere && w.never && !full()) {
                    those.push(w.avatar.id);
                    came += usize::from(came_closer);
                }
            }
            let (avatars, missing) = (there.len(), there.iter().map(|w| w.missing).sum());
            if those.is_empty() {
                if !wait && !s.too_far {
                    note = note.or(Some((region, Change::TooFar { avatars, missing })));
                }
            } else if !wait {
                aimed.extend(those);
                regions.push(region);
                closer += came;
                nearest = nearest.min(gone);
            } else {
                let received = s.flow.rate;
                let left = Change::LeftToIt {
                    avatars,
                    missing,
                    received,
                };
                note = note.or(Some((region, left)));
            }
        }
        if aimed.is_empty() {
            let (region, note) = note?;
            let s = self.senders.entry(region).or_default();
            (s.left_to_it, s.too_far) = match note {
                Change::LeftToIt { .. } => (true, s.too_far),
                _ => (s.left_to_it, true),
            };
            return Some(note);
        }
        // (those still arriving, or too far, as well: the region is asked anyway)
        let asked = || wanting.iter().filter(|w| regions.contains(&w.avatar.region));
        let avatars: HashMap<Uuid, RegionHandle> = asked().map(|w| (w.avatar.id, w.avatar.region)).collect();
        let change = Change::Started {
            avatars: avatars.len(),
            missing: asked().map(|w| w.missing).sum(),
            closer,
            gone: nearest.round() as u32,
        };
        self.request = Some(Request::new(avatars, aimed, Duration::ZERO, now));
        self.starts_again(&regions, Some(told.eye), true, now);
        Some(change)
    }

    /// Those of `near` whose missing objects may still come, after a look.
    fn awaited(&mut self, near: &[Near], now: Instant) -> Vec<Uuid> {
        let missing = || near.iter().filter(|a| !a.missing.is_empty());
        self.first.retain(|id, _| missing().any(|a| a.id == *id));
        for a in missing() {
            self.first.entry(a.id).or_insert(now);
        }
        let awaits = |a: &&Near| {
            let given_up = self.asked.get(&a.id).is_some_and(|g| g.requests >= SHOWN_AFTER);
            !given_up && self.first.get(&a.id).is_some_and(|t| now.saturating_duration_since(*t) < HOLD)
        };
        missing().filter(awaits).map(|a| a.id).collect()
    }
}

impl App {
    /// Every avatar around, ours and the local copies apart (one whose list
    /// did not come misses nothing that is known of).
    pub(super) fn avatars_around(&self, now: Instant) -> Vec<Around> {
        let mut out = Vec::new();
        for (idx, o) in self.world.objects.avatars() {
            if o.full_id == self.world.agent_id || self.world.is_local_copy(&o.full_id) {
                continue;
            }
            let listed = self.world.listed_attachments(&o.full_id).len();
            let Some(worn) = self.world.worn_vs_listed(idx) else { continue };
            let Some((pos, _, _)) = Scene::object_transform(&self.world, idx, now, 0) else {
                continue;
            };
            // (not `build.cam`, which is the HUD's while one is edited)
            let distance = pos.distance(self.camera.position);
            out.push(Around {
                id: o.full_id,
                region: o.key.region,
                listed,
                missing: worn.missing.into_iter().filter(|(_, p)| !HUD_POINTS.contains(p)).collect(),
                pos,
                distance,
                beyond: distance.is_nan() || distance > self.settings.draw_distance,
            });
        }
        out
    }

    /// The prims of what an avatar wears.
    fn worn_prims(&self, id: &Uuid) -> usize {
        super::inspect::worn_roots(&self.world, id)
            .iter()
            .filter_map(|root| self.world.objects.get(self.world.objects.index_of_uuid(root)?))
            .map(|root| 1 + self.world.objects.children_of(&root.key).len())
            .sum()
    }

    /// What these regions sent that is in the scene (not the copies drawn
    /// from the cache, which come and go meanwhile).
    fn objects_of(&self, regions: &[RegionHandle]) -> usize {
        self.world.objects.iter().filter(|(_, o)| regions.contains(&o.key.region)).count()
    }

    /// "Reload avatar" of someone else.
    pub(super) fn worn_complete_reload(&mut self, id: Uuid) {
        let key = self
            .world
            .objects
            .index_of_uuid(&id)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| o.key);
        if let Some(key) = key.filter(|_| enabled()) {
            self.worn_complete.reload(id, key.region, Instant::now());
        }
    }

    /// Every frame, before the interest list's (which tells the regions).
    pub(super) fn worn_complete_frame(&mut self) {
        let covered = matches!(self.screen, Screen::Loading { .. }) || self.tp_overlay.as_ref().is_some_and(|o| o.end.is_none());
        if !self.in_world() || covered || !enabled() {
            self.worn_complete = Default::default();
            self.scene.set_awaited(Default::default());
            return;
        }
        self.demo_worn_complete(false);
        let now = Instant::now();
        if self.worn_complete.looked.is_some_and(|t| now.saturating_duration_since(t) < LOOK) {
            return;
        }
        let (beyond, around): (Vec<Around>, Vec<Around>) = self.avatars_around(now).into_iter().partition(|a| a.beyond);
        // (one that is not drawn is not given up: it may come closer)
        let mut awaited: HashSet<Uuid> = beyond.iter().filter(|a| !a.missing.is_empty()).map(|a| a.id).collect();
        let near: Vec<Near> = around
            .into_iter()
            .map(|a| {
                // (one kept out of the world, or worn by someone else, came)
                let came = |id: &Uuid| self.world.derender.contains(id) || self.world.objects.index_of_uuid(id).is_some();
                Near {
                    id: a.id,
                    region: a.region,
                    distance: a.distance,
                    missing: a.missing.into_iter().map(|(id, _)| id).filter(|id| !came(id)).collect(),
                }
            })
            .collect();
        self.worn_complete.missing_roots = Some(near.iter().map(|a| a.missing.len()).sum());
        let mut state = std::mem::take(&mut self.worn_complete);
        state.looked = Some(now);
        let change = state.look(
            &near,
            |id| self.world.objects.index_of_uuid(id).is_some(),
            |id| self.worn_prims(id),
            |regions| self.objects_of(regions),
            Now {
                at: now,
                // (every region since the login is counted there)
                received: {
                    let of = self.net.stats.objects_full_of.lock();
                    of.iter()
                        .filter(|(r, _)| self.world.regions.contains_key(r))
                        .map(|(r, n)| (*r, *n))
                        .collect()
                },
                everything: self.interest_list.everything(),
                eye: self.camera.position,
            },
        );
        awaited.extend(state.awaited(&near, now));
        state.slowest = state.slowest.max(now.elapsed());
        match change {
            Some(Change::Started {
                avatars,
                missing,
                closer,
                gone,
            }) => {
                state.slowest = Duration::ZERO;
                log::info!(
                    "avatars without what they wear: {avatars} within the draw distance, {missing} objects missing, {closer} closer than at the last sending, {gone} m from where it started, everything asked of {} region(s)",
                    state.regions().len()
                );
            }
            Some(Change::LeftToIt {
                avatars,
                missing,
                received,
            }) => log::info!(
                "avatars without what they wear: {avatars} within the draw distance, {missing} objects missing, the regions still send ({received} objects in {} s): left to it",
                SPAN.as_secs()
            ),
            Some(Change::TooFar { avatars, missing }) => log::info!(
                "avatars without what they wear: {avatars} within the draw distance, {missing} objects missing, the regions have done: asked for once the camera has moved near them"
            ),
            Some(Change::Ended { avatars, missing, prims }) => {
                log::info!(
                    "avatars without what they wear: request over, {avatars} avatars, {prims} worn prims, {missing} objects still missing, looked at in {:.2} ms at most",
                    state.slowest.as_secs_f64() * 1e3
                );
            }
            None => {}
        }
        self.scene.set_awaited(awaited);
        self.worn_complete = state;
    }

    /// AURORA_DEMO_WORN_COMPLETE=1: Violet Wolf's list names its two objects
    /// and three that come 3 s after everything is asked; =<n>: and n prims
    /// high above, for how long the looks take (docs/TESTING.md).
    /// With =arrival announce the missing items before the first render
    /// so the test exercises the logo instead of a later outfit change.
    pub(super) fn demo_worn_complete(&mut self, setup: bool) {
        if !self.demo {
            return;
        }
        let Ok(arg) = std::env::var("AURORA_DEMO_WORN_COMPLETE") else {
            return;
        };
        let announce = if arg == "arrival" {
            setup
        } else {
            !setup && self.frame_count == 300
        };
        if !announce && (setup || self.worn_complete.request.is_none()) {
            return;
        }
        let wolf = crate::demo::wolf_attachments(false);
        let Some(first) = wolf.first() else { return };
        let missing: Vec<aurora_net::objects::ObjectUpdate> = (0u32..3)
            .map(|n| {
                let mut o = first.clone();
                o.full_id = Uuid::from_u128(0xD0D0_C0BE + u128::from(n));
                o.local_id = 9520 + n;
                o
            })
            .collect();
        if announce {
            let Some(NetEvent::Appearance(mut look)) = crate::demo::classic_events(&self.world.avatar_lib.shape_params).into_iter().nth(1)
            else {
                return;
            };
            look.attachments = wolf.iter().chain(&missing).map(|o| (o.full_id, 5)).collect();
            let _ = self.world.apply(NetEvent::Appearance(look));
            log::info!("demo worn complete: {} of Violet Wolf's objects are missing", missing.len());
            let many = arg.parse().unwrap_or(0).min(100_000);
            if many > 1 {
                let objects = (0..many)
                    .map(|n: u32| {
                        let mut o = first.clone();
                        o.full_id = Uuid::from_u128(0xD0D1_0000_0000 + u128::from(n));
                        o.local_id = 1_000_000 + n;
                        o.parent_id = 0;
                        o.state = 0;
                        o.position = glam::Vec3::new(128.0, 128.0, 4000.0);
                        o
                    })
                    .collect();
                let handle = self.world.main_region.unwrap_or_default();
                self.world.apply(NetEvent::ObjectUpdates { handle, objects });
                log::info!("demo worn complete: {many} prims high above");
            }
        }
        let now = Instant::now();
        let due = |r: &Request| now.saturating_duration_since(r.since) >= Duration::from_secs(3);
        if self.worn_complete.request.as_ref().is_some_and(due) && self.world.objects.index_of_uuid(&missing[0].full_id).is_none() {
            let region = self.world.main_region.unwrap_or_default();
            self.world.apply(NetEvent::ObjectUpdates {
                handle: region,
                objects: missing,
            });
            log::info!("demo worn complete: the region sent them");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn near(n: u128, region: RegionHandle, missing: std::ops::Range<u128>) -> Near {
        Near {
            id: id(n),
            region,
            distance: 30.0,
            missing: missing.map(|m| id(n * 1000 + m)).collect(),
        }
    }

    fn told(at: Instant, received: u64) -> Now {
        Now {
            at,
            received: [(7, received), (9, received)].into(),
            everything: false,
            eye: glam::Vec3::ZERO,
        }
    }

    /// Looks every second for `seconds`, the world unchanged and the region
    /// silent.
    fn looks(w: &mut WornComplete, near: &[Near], prims: usize, t: &mut Instant, seconds: u32) -> Vec<(u32, Change)> {
        looks_from(w, 0.0, near, prims, t, seconds)
    }

    /// ...from another place.
    fn looks_from(w: &mut WornComplete, x: f32, near: &[Near], prims: usize, t: &mut Instant, seconds: u32) -> Vec<(u32, Change)> {
        let eye = glam::Vec3::new(x, 0.0, 0.0);
        (1..=seconds)
            .filter_map(|s| {
                *t += SECOND;
                w.look(near, |_| true, |_| prims, |_| 1000, Now { eye, ..told(*t, 1000) })
                    .map(|c| (s, c))
            })
            .collect()
    }

    /// ...the region sending what it has again, known already, at each
    /// request.
    fn looks_answered(
        w: &mut WornComplete,
        x: f32,
        near: &[Near],
        prims: usize,
        (t, received): (&mut Instant, &mut u64),
        seconds: u32,
    ) -> Vec<(u32, Change)> {
        let eye = glam::Vec3::new(x, 0.0, 0.0);
        (1..=seconds)
            .filter_map(|s| {
                if w.request.as_ref().is_some_and(|r| r.since == *t) {
                    *received += 40;
                }
                *t += SECOND;
                w.look(
                    near,
                    |_| true,
                    |_| prims,
                    |_| 1000,
                    Now {
                        eye,
                        ..told(*t, *received)
                    },
                )
                .map(|c| (s, c))
            })
            .collect()
    }

    #[test]
    fn nothing_is_asked_while_objects_come_or_nothing_is_missing() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        assert!(looks(&mut w, &[near(1, 7, 0..0)], 4, &mut t, 120).is_empty());
        for left in (1..40).rev() {
            assert!(
                looks(&mut w, &[near(1, 7, 0..left)], 4, &mut t, 5).is_empty(),
                "one comes every 5 s"
            );
        }
        assert!(w.regions().is_empty());
    }

    #[test]
    fn a_stuck_avatar_has_its_region_asked_until_its_prims_stop_coming() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..3), near(2, 9, 0..0)];
        let started = looks(&mut w, &all, 1, &mut t, 11);
        assert_eq!(
            started,
            [(
                11,
                Change::Started {
                    avatars: 1,
                    missing: 3,
                    closer: 0,
                    gone: 0
                }
            )]
        );
        assert_eq!(w.regions(), [7], "the region of the complete one is left alone");
        assert!(looks(&mut w, &all, 1, &mut t, 12).is_empty(), "still missing");
        // every root is there, their linked prims still come
        let whole = [near(1, 7, 0..0), near(2, 9, 0..0)];
        for prims in 0..10 {
            assert!(looks(&mut w, &whole, 3 + prims * 20, &mut t, 1).is_empty());
        }
        let over = looks(&mut w, &whole, 183, &mut t, 10);
        assert_eq!(
            over,
            [(
                5,
                Change::Ended {
                    avatars: 1,
                    missing: 0,
                    prims: 183
                }
            )]
        );
        assert!(w.regions().is_empty());
        assert!(looks(&mut w, &whole, 183, &mut t, 600).is_empty());
    }

    #[test]
    fn what_did_not_come_is_asked_for_four_times_at_most_while_its_avatar_stays() {
        let (mut w, mut t, mut received) = (WornComplete::default(), Instant::now(), 1000);
        // (it stands 90 m from where the camera arrives)
        let mut from = |w: &mut WornComplete, x: f32, missing: u128, seconds: u32| {
            let all = [Near {
                distance: 90.0 - x,
                ..near(1, 7, 0..missing)
            }];
            looks_answered(w, x, &all, 4, (&mut t, &mut received), seconds)
        };
        let ended = Change::Ended {
            avatars: 1,
            missing: 2,
            prims: 4,
        };
        let started = |closer, gone| Change::Started {
            avatars: 1,
            missing: 2,
            closer,
            gone,
        };
        let too_far = Change::TooFar { avatars: 1, missing: 2 };
        assert_eq!(
            from(&mut w, 0.0, 2, 3600),
            [(11, started(0, 0)), (56, ended), (67, too_far)],
            "a quiet place: once from where the camera is"
        );
        assert_eq!(from(&mut w, 30.0, 2, 600), [(4, started(1, 30)), (49, ended), (60, too_far)]);
        assert_eq!(from(&mut w, 50.0, 2, 600), [(4, started(1, 20)), (49, ended), (60, too_far)]);
        assert_eq!(from(&mut w, 65.0, 2, 600), [(4, started(1, 15)), (49, ended)]);
        assert!(from(&mut w, 84.0, 2, 3600).is_empty(), "four times");
        // it puts on two more that do not come: those two, once
        assert_eq!(from(&mut w, 84.0, 4, 600), [(11, started(1, 19)), (56, ended)]);
        // gone, then back: asked again
        w.look(&[], |_| false, |_| 0, |_| 0, told(Instant::now(), 1000));
        assert!(w.asked.is_empty() && w.from.is_empty());
    }

    /// The change of mode was lost on its way: nothing was refused, and the
    /// request is made again, 5 minutes later from the same place.
    #[test]
    fn a_region_that_did_not_get_the_request_is_asked_again() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let log = looks(&mut w, &[near(1, 7, 0..2)], 4, &mut t, 7200);
        let at: Vec<u32> = log
            .iter()
            .filter(|(_, c)| matches!(c, Change::Started { .. }))
            .map(|(s, _)| *s)
            .collect();
        assert_eq!(at, [11, 356, 701, 1046], "four times at most as well");
    }

    /// The arrival whose request ended before the region answered
    /// (2026-12-01): 1 object in 15 s, then 2500 in 30 s.
    #[test]
    fn a_region_slow_to_answer_is_waited_for() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..20)];
        looks(&mut w, &all, 4, &mut t, 11);
        for s in 0..40 {
            t += SECOND;
            let sent = 1000 + s / 5;
            assert_eq!(w.look(&all, |_| true, |_| 4, |_| sent, told(t, sent as u64)), None, "{s} s");
        }
        // it answers: until it has done
        let mut over = None;
        for s in 1..=30 {
            t += SECOND;
            let sent = 1010 + s.min(10) * 80;
            if w.look(&all, |_| true, |_| 4, |_| sent, told(t, sent as u64)).is_some() {
                over = Some(s);
                break;
            }
        }
        assert_eq!(over, Some(19), "9 s after its last");
    }

    #[test]
    fn an_avatar_is_awaited_until_given_up() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..2), near(2, 7, 0..0)];
        let mut shown = None;
        for s in 1..=600 {
            looks(&mut w, &all, 4, &mut t, 1);
            let awaited = w.awaited(&all, t);
            if awaited != [id(1)] {
                assert!(awaited.is_empty(), "the complete one never is");
                shown = Some(s);
                break;
            }
        }
        assert_eq!(shown, Some(301), "after HOLD, asked for once and no closer");
        // three requests failed as the camera came closer
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        for (x, seconds) in [(0.0, 125), (30.0, 125), (50.0, 49)] {
            assert_eq!(w.awaited(&all, t).len(), 1, "{x} m");
            let distance = 90.0 - x;
            looks_from(
                &mut w,
                x,
                &[Near {
                    distance,
                    ..all[0].clone()
                }],
                4,
                &mut t,
                seconds,
            );
        }
        assert_eq!(w.awaited(&all, t).len(), 0);
        // whatever is being asked, no longer than HOLD
        let (mut w, t) = (WornComplete::default(), Instant::now());
        assert_eq!(w.awaited(&all, t).len(), 1);
        assert_eq!(w.awaited(&all, t + HOLD - SECOND).len(), 1);
        assert_eq!(w.awaited(&all, t + HOLD).len(), 0);
        // complete, then something else missing: from there
        w.awaited(&[], t + HOLD);
        assert_eq!(w.awaited(&all, t + HOLD + SECOND).len(), 1);
    }

    #[test]
    fn one_that_arrives_meanwhile_is_completed_as_well() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        looks(&mut w, &[near(1, 7, 0..2)], 4, &mut t, 11);
        looks(&mut w, &[near(1, 7, 0..2), near(2, 7, 0..9)], 4, &mut t, 5);
        // the first one leaves: the request goes on
        assert!(looks(&mut w, &[near(2, 7, 0..9)], 4, &mut t, 10).is_empty());
        assert_eq!(w.regions(), [7]);
    }

    /// The arrival that the first version cut at 60 s (2026-12-01): the last
    /// avatars get nothing for long while the region sends the others.
    #[test]
    fn a_region_that_still_sends_is_not_cut_off() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..20), near(2, 7, 0..20)];
        looks(&mut w, &all, 4, &mut t, 11);
        assert_eq!(w.regions(), [7]);
        for s in 0..120 {
            t += SECOND;
            let look = w.look(&all, |_| true, |_| 4, |_| 1000 + s * 100, told(t, 1000 + s as u64 * 100));
            assert_eq!(look, None, "{s} s");
        }
        // nearly nothing more comes: it has done
        let ended = (1..=20).find(|s| {
            t += SECOND;
            w.look(&all, |_| true, |_| 4, |_| 12_900 + s, told(t, 12_900 + *s as u64)).is_some()
        });
        assert_eq!(ended, Some(10));
        // never quiet: LONGEST
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        looks(&mut w, &all, 4, &mut t, 11);
        let ended = (1..=400).find(|s| {
            t += SECOND;
            w.look(&all, |_| true, |_| 4, |_| 1000 + s * 100, told(t, 1000 + *s as u64 * 100))
                .is_some()
        });
        assert_eq!(ended, Some(300));
    }

    /// The request kept open for nothing (2026-12-01): the worn prims changed
    /// with the avatars that came and left, the region sent nothing more.
    #[test]
    fn a_silent_region_is_not_waited_for_because_avatars_come_and_go() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..20)];
        looks(&mut w, &all, 4, &mut t, 11);
        let ended = (1..=60).find(|s| {
            t += SECOND;
            let sent = 1000 + (*s).min(5) * 100;
            w.look(&all, |_| true, |_| 4 + s % 3, |_| sent, told(t, sent as u64)).is_some()
        });
        assert_eq!(ended, Some(17));
    }

    /// "Reload avatar" of one, the others still missing theirs.
    #[test]
    fn a_reload_does_not_end_while_others_are_being_sent() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..0), near(2, 7, 0..20)];
        w.reload(id(1), 7, t);
        for s in 0..60 {
            t += SECOND;
            let sent = 1000 + s * 100;
            assert_eq!(w.look(&all, |_| true, |_| 4, |_| sent, told(t, sent as u64)), None, "{s} s");
        }
        let whole = [near(1, 7, 0..0), near(2, 7, 0..0)];
        t += SECOND;
        assert!(w.look(&whole, |_| true, |_| 4, |_| 7000, told(t, 7000)).is_some());
    }

    #[test]
    fn those_arriving_are_waited_for_a_while() {
        // (the second one gets an object now and then; in a neighbour, it is
        // no reason to wait)
        for (region, at, avatars, missing) in [(7, 25, 2, 102), (8, 10, 1, 5)] {
            let (mut w, mut t) = (WornComplete::default(), Instant::now());
            let started = (0..60).find_map(|s| {
                let all = [near(1, 7, 0..5), near(2, region, 0..(100 - s / 8))];
                looks(&mut w, &all, 4, &mut t, 1).pop().map(|(_, c)| (s, c))
            });
            let asked = Change::Started {
                avatars,
                missing,
                closer: 0,
                gone: 0,
            };
            assert_eq!(started, Some((at, asked)));
            assert_eq!(w.regions(), [7]);
        }
    }

    #[test]
    fn requests_leave_the_spots_already_asked_and_the_windows_theirs() {
        let other = [near(2, 7, 0..1)];
        // (the first one takes from 11 to 17 s)
        for (x, next) in [(0.0, 317), (9.0, 317), (20.0, 28)] {
            let (mut w, mut t) = (WornComplete::default(), Instant::now());
            looks(&mut w, &[near(1, 7, 0..1)], 4, &mut t, 11);
            assert!(w.request.is_some());
            looks(&mut w, &[near(1, 7, 0..0)], 4, &mut t, 6);
            assert!(w.request.is_none());
            let log = looks_from(&mut w, x, &other, 4, &mut t, 400);
            let asked = log.iter().find(|(_, c)| matches!(c, Change::Started { .. })).map(|(s, _)| s + 17);
            assert_eq!(asked, Some(next), "{x} m from there");
        }
        // (a border crossed meanwhile: what positions are relative to moved)
        for (x, next) in [(256.0, 317), (0.0, 28)] {
            let (mut w, mut t) = (WornComplete::default(), Instant::now());
            looks(&mut w, &[near(1, 7, 0..1)], 4, &mut t, 11);
            looks(&mut w, &[near(1, 7, 0..0)], 4, &mut t, 6);
            w.shift(glam::Vec3::X * 256.0);
            assert_eq!(w.eye.map(|(at, _)| at), Some(glam::Vec3::X * 256.0));
            let log = looks_from(&mut w, x, &other, 4, &mut t, 400);
            let asked = log.iter().find(|(_, c)| matches!(c, Change::Started { .. })).map(|(s, _)| s + 17);
            assert_eq!(asked, Some(next), "{x} m across the border");
        }
        let (mut w, t) = (WornComplete::default(), Instant::now());
        for s in 0..60 {
            assert!(
                w.look(
                    &other,
                    |_| true,
                    |_| 4,
                    |_| 0,
                    Now {
                        everything: true,
                        ..told(t + SECOND * s, 0)
                    }
                )
                .is_none(),
                "Area Search asks already"
            );
        }
    }

    #[test]
    fn a_request_ends_when_its_avatars_leave() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        looks(&mut w, &[near(1, 7, 0..1)], 4, &mut t, 11);
        assert_eq!(looks(&mut w, &[], 0, &mut t, 1).len(), 1, "beyond the draw distance, or gone");
        assert!(w.regions().is_empty());
    }

    #[test]
    fn a_reloaded_avatar_is_asked_for_whatever_is_missing() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..0), near(2, 9, 0..0)];
        assert!(looks(&mut w, &all, 1, &mut t, 60).is_empty());
        w.reload(id(1), 7, t);
        assert_eq!(w.regions(), [7]);
        assert!(looks(&mut w, &all, 17, &mut t, 10).is_empty());
        // another meanwhile: both, and the wait starts again
        w.reload(id(2), 9, t);
        assert_eq!(w.regions(), [7, 9]);
        w.reload(id(1), 7, t);
        let spots = |region: RegionHandle| w.senders[&region].spots.len();
        assert_eq!((spots(7), spots(9)), (1, 1), "a region already told is not told again");
        assert!(looks(&mut w, &all, 17, &mut t, 19).is_empty());
        assert_eq!(looks(&mut w, &all, 17, &mut t, 1).len(), 1);
        // what had been given up is asked for again
        w.asked.insert(id(1), GivenUp::default());
        w.reload(id(1), 7, t);
        assert!(w.asked.is_empty());
    }

    /// A busy region: 100 avatars of 20 objects, 0.6 m apart in a line, among
    /// 25 000 objects. Told a mode, it goes through what it sent already, then
    /// through what that pass brings: the scenery, and what the `reach`
    /// avatars the nearest to the camera at that moment wear. Then it sends
    /// what changes only.
    struct Region {
        handle: RegionHandle,
        now: Instant,
        reach: usize,
        eye: f32,
        /// Those behind the camera are passed over in the usual mode, and
        /// whatever the mode while it stays where the last pass started.
        ahead: bool,
        /// Where one stands whose list names 20 objects that never come.
        stale: Option<f32>,
        /// Objects a second during each pass, and after them.
        pace: [usize; 3],
        idle: usize,
        /// Of these, new ones.
        idle_new: usize,
        passes: usize,
        /// Where the last one started.
        place: f32,
        wide: bool,
        known: Vec<bool>,
        pass: std::collections::VecDeque<usize>,
        count: usize,
        received: u64,
    }

    impl Region {
        const OBJECTS: usize = 25_000;
        const AVATARS: usize = 100;

        fn busy(reach: usize) -> Region {
            let mut r = Region {
                handle: 7,
                now: Instant::now(),
                reach,
                eye: 0.0,
                ahead: false,
                stale: None,
                pace: [370; 3],
                idle: 80,
                idle_new: 3,
                passes: 0,
                place: 0.0,
                wide: false,
                known: vec![false; Region::OBJECTS],
                pass: Default::default(),
                count: 0,
                received: 0,
            };
            r.start_pass();
            r
        }

        /// The wearer of an object: one in twelve is worn.
        fn wearer(object: usize) -> Option<usize> {
            let avatar = object / 12 / 20;
            (object.is_multiple_of(12) && avatar < Region::AVATARS).then_some(avatar)
        }

        fn distance(&self, avatar: usize) -> f32 {
            (avatar as f32 * 0.6 - self.eye).abs()
        }

        fn start_pass(&mut self) {
            let still = self.passes > 0 && (self.eye - self.place).abs() < MOVED;
            self.place = self.eye;
            let seen = |a: &usize| !self.ahead || (self.wide && !still) || *a as f32 * 0.6 >= self.eye;
            let mut order: Vec<usize> = (0..Region::AVATARS).filter(seen).collect();
            order.sort_by(|a, b| self.distance(*a).total_cmp(&self.distance(*b)));
            order.truncate(self.reach);
            let brings = |o: &usize| !self.known[*o] && Region::wearer(*o).is_none_or(|a| order.contains(&a));
            let again = (0..Region::OBJECTS).filter(|o| self.known[*o]);
            self.pass = again.chain((0..Region::OBJECTS).filter(brings)).collect();
            self.passes += 1;
        }

        fn second(&mut self, wide: bool) {
            self.now += SECOND;
            if wide != self.wide {
                self.wide = wide;
                self.start_pass();
            }
            if self.pass.is_empty() {
                self.count += self.idle_new;
                self.received += self.idle as u64;
            }
            let pace = self.pace[(self.passes - 1).min(2)];
            for o in self.pass.drain(..pace.min(self.pass.len())) {
                self.count += usize::from(!std::mem::replace(&mut self.known[o], true));
                self.received += 1;
            }
        }

        fn id(&self, n: usize) -> u128 {
            self.handle as u128 * 100_000_000 + n as u128
        }

        fn near(&self) -> Vec<Near> {
            let mut all: Vec<Near> = (0..Region::AVATARS)
                .map(|a| Near {
                    distance: self.distance(a),
                    ..near(self.id(a) + 1, self.handle, 0..0)
                })
                .collect();
            for o in (0..Region::OBJECTS).filter(|o| !self.known[*o]) {
                if let Some(a) = Region::wearer(o) {
                    all[a].missing.push(id(1_000_000 + self.id(o)));
                }
            }
            all.extend(self.stale.map(|x| Near {
                distance: (x - self.eye).abs(),
                ..near(500, 7, 0..20)
            }));
            all
        }

        fn prims(near: &[Near], id: &Uuid) -> usize {
            // (300 each, in proportion to the objects that came)
            300 - near.iter().find(|a| a.id == *id).map_or(300, |a| a.missing.len() * 15)
        }

        /// `seconds` of it, told what `w` asks: the changes, and when every
        /// avatar had all it wears.
        fn run(&mut self, w: &mut WornComplete, seconds: u32) -> (Vec<(u32, Change)>, Option<u32>) {
            let (mut log, mut dressed) = (Vec::new(), None);
            for s in 1..=seconds {
                self.second(!w.regions().is_empty());
                let near = self.near();
                if dressed.is_none() && near.iter().all(|a| a.missing.is_empty()) {
                    dressed = Some(s);
                }
                let prims = |id: &Uuid| Region::prims(&near, id);
                let now = Now {
                    eye: glam::Vec3::new(self.eye, 0.0, 0.0),
                    ..told(self.now, self.received)
                };
                let change = w.look(&near, |_| true, prims, |_| self.count, now);
                log.extend(change.map(|c| (s, c)));
            }
            (log, dressed)
        }

        fn undressed(&self) -> usize {
            self.near().iter().filter(|a| !a.missing.is_empty()).count()
        }
    }

    /// `seconds` of two neighbours seen from the same place: the changes, and
    /// the regions asked after each.
    fn both(a: &mut Region, b: &mut Region, w: &mut WornComplete, seconds: u32) -> Vec<(u32, Change, Vec<RegionHandle>)> {
        let mut log = Vec::new();
        for s in 1..=seconds {
            let asked = w.regions();
            a.second(asked.contains(&a.handle));
            b.second(asked.contains(&b.handle));
            let near = [a.near(), b.near()].concat();
            let now = Now {
                received: [(a.handle, a.received), (b.handle, b.received)].into(),
                eye: glam::Vec3::new(a.eye, 0.0, 0.0),
                ..told(a.now, 0)
            };
            let objects = |of: &[RegionHandle]| [&*a, &*b].iter().filter(|r| of.contains(&r.handle)).map(|r| r.count).sum();
            let change = w.look(&near, |_| true, |id| Region::prims(&near, id), objects, now);
            log.extend(change.map(|c| (s, c, w.regions())));
        }
        log
    }

    fn requests(log: &[(u32, Change)]) -> Vec<(u32, Change)> {
        let asked = |c: &Change| matches!(c, Change::Started { .. } | Change::Ended { .. });
        log.iter().filter(|(_, c)| asked(c)).copied().collect()
    }

    /// The arrival of 2026-12-24: the request came after 27 s, in the best of
    /// the sending, and the region went through 8000 objects again first.
    #[test]
    fn a_region_that_dresses_the_avatars_is_not_asked() {
        let mut region = Region::busy(100);
        let mut w = WornComplete::default();
        let (log, dressed) = region.run(&mut w, 300);
        assert_eq!(dressed, Some(65), "the time of one pass");
        assert!(
            matches!(log[..], [(11, Change::LeftToIt { avatars: 83, .. })]),
            "told once: {log:?}"
        );
    }

    /// The arrivals of 2026-12-25: the region stops before the farthest
    /// avatars, and sends the same ones for as long as the camera stays.
    #[test]
    fn a_region_that_stopped_short_is_not_asked_from_the_same_place() {
        let mut region = Region::busy(50);
        let mut w = WornComplete::default();
        let (log, _) = region.run(&mut w, 600);
        assert!(
            matches!(
                log[..],
                [
                    (_, Change::LeftToIt { .. }),
                    (
                        70..=80,
                        Change::TooFar {
                            avatars: 50,
                            missing: 1000
                        }
                    )
                ]
            ),
            "{log:?}"
        );
        // the first one left out is 30 m away: 5 m are nothing, nor are 9
        for eye in [5.0, 9.0] {
            region.eye = eye;
            let (log, _) = region.run(&mut w, 300);
            assert!(log.is_empty(), "{eye} m: {log:?}");
        }
        assert_eq!(region.undressed(), 50);
    }

    /// ...then the camera comes well closer, and stops: they are dressed.
    #[test]
    fn those_the_camera_came_closer_to_are_asked_for_once_it_stops() {
        let mut region = Region::busy(50);
        let mut w = WornComplete::default();
        region.run(&mut w, 120);
        for _ in 0..12 {
            region.eye += 1.5;
            assert!(region.run(&mut w, 1).0.is_empty(), "it moves: {} m", region.eye);
        }
        let (log, _) = region.run(&mut w, 200);
        let [(3, Change::Started { avatars: 50, closer, .. }), (over, Change::Ended { .. })] = requests(&log)[..] else {
            panic!("one request: {log:?}");
        };
        assert_eq!(closer, 41, "those now within two thirds of what they were");
        assert!((75..=85).contains(&over), "its pass went to its end: {over}");
        assert_eq!(region.undressed(), 45, "the 50 nearest have all they wear");
        // the sending did not reach the others: they keep their tries, and the
        // camera going on to them, everyone is dressed
        assert!(w.asked.is_empty(), "{:?}", w.asked);
        for eye in [36.0, 54.0] {
            region.eye = eye;
            region.run(&mut w, 200);
        }
        assert_eq!(region.undressed(), 0);
    }

    /// The camera comes closer while the region still sends: it is left to
    /// it, then asked.
    #[test]
    fn a_region_at_work_is_not_cut_for_a_camera_that_came_closer() {
        // (then with a mode more than twice as fast as the other)
        for pace in [[370; 3], [370, 800, 350], [800, 350, 800]] {
            let mut region = Region::busy(50);
            region.pace = pace;
            let mut w = WornComplete::default();
            region.run(&mut w, 20);
            region.eye = 20.0;
            let (log, _) = region.run(&mut w, 400);
            let [(asked, Change::Started { .. }), (over, Change::Ended { .. })] = requests(&log)[..] else {
                panic!("one request: {log:?}");
            };
            // the scenery and 50 avatars, then the same again and 33 more
            let [first, second] = [(24_000, 0), (24_660, 1)].map(|(n, p)| u32::div_ceil(n, pace[p] as u32));
            assert!((first - 20 + 5..=first - 20 + 12).contains(&asked), "asked at {asked}");
            assert!((second + 5..=second + 12).contains(&(over - asked)), "over at {over}");
        }
    }

    #[test]
    fn well_closer_is_a_third_of_the_way_and_five_metres() {
        for (from, distance, closer) in [
            (30.0, 25.0, false),
            (30.0, 20.5, false),
            (30.0, 20.0, true),
            (90.0, 70.0, false),
            (90.0, 60.0, true),
            (12.0, 7.5, false),
            (12.0, 7.0, true),
            (4.0, 0.0, false),
        ] {
            assert_eq!(well_closer(from, distance), closer, "from {from} m to {distance} m");
        }
    }

    /// The avatars of an arrival are told one after another, the far ones
    /// perhaps first: the camera did not come closer to the others.
    #[test]
    fn those_told_during_the_arrival_count_from_where_they_are() {
        let (mut w, mut t, mut received) = (WornComplete::default(), Instant::now(), 0);
        for s in 0..200 {
            t += SECOND;
            received += if s < 40 { 370 } else { 5 };
            let far = Near {
                distance: 60.0,
                ..near(1, 7, 0..5)
            };
            let all = [far, near(2, 7, 0..5)];
            let look = w.look(&all[..if s < 15 { 1 } else { 2 }], |_| true, |_| FULL, |_| 1000, told(t, received));
            assert!(!matches!(look, Some(Change::Started { .. })), "{s} s");
        }
    }

    /// Someone comes, once the region has done, and stays undressed: asked
    /// for once, if near, when the camera moves.
    #[test]
    fn a_newcomer_nearer_than_most_is_asked_for_once() {
        for (at, asked) in [(4.0, 1), (25.0, 0)] {
            let mut region = Region::busy(50);
            let mut w = WornComplete::default();
            region.run(&mut w, 120);
            region.stale = Some(at);
            let (log, _) = region.run(&mut w, 60);
            assert!(requests(&log).is_empty(), "{at} m, without moving: {log:?}");
            region.eye = 3.5;
            let (log, _) = region.run(&mut w, 1200);
            let started = log.iter().filter(|(_, c)| matches!(c, Change::Started { .. })).count();
            assert_eq!(started, asked, "{at} m: {log:?}");
        }
    }

    /// A list that names an object already detached: the sending went past
    /// its avatar, which has one try less.
    #[test]
    fn one_the_sending_went_past_loses_a_try() {
        let mut region = Region::busy(50);
        region.stale = Some(24.0);
        let mut w = WornComplete::default();
        region.run(&mut w, 120);
        region.eye = 18.0;
        region.run(&mut w, 100);
        assert_eq!(region.undressed(), 45 + 1);
        assert_eq!(w.asked.keys().collect::<Vec<_>>(), [&id(500)]);
        assert_eq!(w.asked[&id(500)].requests, 1);
    }

    /// The camera goes from one place to another for 20 minutes, stopping
    /// for 5 s or for 30.
    #[test]
    fn a_camera_that_keeps_moving_does_not_ask_all_the_time() {
        let (two, five) = (&[0.0, 18.0][..], &[0.0, 14.0, 30.0, 45.0, 60.0][..]);
        // (then a region that sends all it has in 10 s, then one that has
        // dressed everyone but those whose list is wrong)
        for (pace, reach, places, stop, most) in [
            (370, 45, two, 5, 4),
            (370, 45, two, 30, 4),
            (370, 45, five, 5, 10),
            (370, 45, five, 30, 10),
            (2500, 45, two, 5, 4),
            (2500, 45, two, 30, 4),
            (2500, 45, five, 5, 12),
            (2500, 45, five, 30, 12),
            (2500, 100, two, 5, 4),
            (2500, 100, five, 30, 4),
        ] {
            let mut region = Region::busy(reach);
            (region.pace, region.stale) = ([pace; 3], Some(25.0));
            let (mut w, mut started) = (WornComplete::default(), Vec::new());
            for n in 0..1200 / stop {
                region.eye = places[n as usize % places.len()];
                let log = region.run(&mut w, stop).0;
                let asked = log.iter().filter(|(_, c)| matches!(c, Change::Started { .. }));
                started.extend(asked.map(|(s, _)| (n * stop + s, region.eye)));
            }
            assert!(
                (1..=most).contains(&started.len()),
                "{pace}/s, {reach}, {places:?}, {stop} s: {started:?}"
            );
            for (n, (at, eye)) in started.iter().enumerate() {
                let again = started[..n].iter().find(|(t, e)| at - t < 300 && (e - eye).abs() < SPOT);
                assert!(again.is_none(), "the same spot: {started:?}");
            }
        }
    }

    #[test]
    fn a_quiet_place_is_asked_once_for_all_whose_lists_are_wrong() {
        let (mut w, mut t, mut received) = (WornComplete::default(), Instant::now(), 1000);
        let mut started = 0;
        for x in [0.0, 12.0, 24.0, 36.0, 48.0] {
            let all: Vec<Near> = (0..5)
                .map(|a| Near {
                    distance: 100.0 + a as f32,
                    ..near(a + 1, 7, 0..2)
                })
                .collect();
            let log = looks_answered(&mut w, x, &all, 40, (&mut t, &mut received), 100);
            started += log.iter().filter(|(_, c)| matches!(c, Change::Started { .. })).count();
        }
        assert_eq!(started, 1);
    }

    /// The arrival of 2026-12-25, 03:53: 6 avatars behind the camera, passed
    /// over. A request without moving brought none of them; one made from a
    /// few metres away brought them all.
    #[test]
    fn those_passed_over_behind_the_camera_are_asked_for_once_it_moved() {
        for (to, asked) in [(20.0, false), (14.0, true), (22.0, true)] {
            let mut region = Region::busy(45);
            (region.eye, region.ahead) = (18.0, true);
            region.start_pass();
            let mut w = WornComplete::default();
            let (log, _) = region.run(&mut w, 200);
            assert!(requests(&log).is_empty(), "the camera did not move: {log:?}");
            region.eye = to;
            let (log, _) = region.run(&mut w, 200);
            if !asked {
                assert!(requests(&log).is_empty(), "to {to} m: {log:?}");
                continue;
            }
            assert!(
                matches!(requests(&log)[..], [(4, Change::Started { .. }), (_, Change::Ended { .. })]),
                "to {to} m: {log:?}"
            );
            let near = region.near();
            let left = near.iter().filter(|a| !a.missing.is_empty()).map(|a| a.distance);
            assert!(left.fold(f32::MAX, f32::min) > 12.0, "nobody near is left out");
            // (those left are too far: from there, nothing more)
            let (log, _) = region.run(&mut w, 1200);
            assert!(requests(&log).is_empty(), "{log:?}");
        }
    }

    /// Where the region did not stop short, it is asked once at first. From
    /// the same place, that changes nothing for those passed over: it does
    /// not count once the camera has moved, 4 m being enough.
    #[test]
    fn a_request_made_without_moving_does_not_stand_in_the_way() {
        let mut region = Region::busy(30);
        (region.eye, region.ahead) = (18.0, true);
        region.start_pass();
        let mut w = WornComplete::default();
        let (log, _) = region.run(&mut w, 250);
        assert!(
            matches!(requests(&log)[..], [(_, Change::Started { .. }), (_, Change::Ended { .. })]),
            "{log:?}"
        );
        let behind = |r: &Region| r.near()[20..30].iter().filter(|a| !a.missing.is_empty()).count();
        assert_eq!(behind(&region), 10);
        region.eye = 14.0;
        let (log, _) = region.run(&mut w, 1200);
        assert!(
            matches!(requests(&log)[..], [(4, Change::Started { .. }), (_, Change::Ended { .. })]),
            "{log:?}"
        );
        assert_eq!(behind(&region), 0);
    }

    /// The 5 minutes count from the end of a request as well, though the
    /// camera did not move while it lasted.
    #[test]
    fn a_request_leaves_its_spot_from_its_end() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let mut from = |w: &mut WornComplete, x: f32, seconds| {
            let all = [Near {
                distance: 30.0 - x,
                ..near(1, 7, 0..3)
            }];
            looks_from(w, x, &all, FULL, &mut t, seconds)
        };
        assert!(requests(&from(&mut w, 0.0, 30)).is_empty());
        let log = from(&mut w, 20.0, 304);
        assert!(
            matches!(requests(&log)[..], [(4, Change::Started { .. }), (49, Change::Ended { .. })]),
            "{log:?}"
        );
        // (300 s after the start: 45 s are left)
        let log = from(&mut w, 26.0, 200);
        assert!(matches!(requests(&log)[0], (45, Change::Started { .. })), "{log:?}");
    }

    /// A region that did not send what an avatar misses says nothing of the
    /// next one it walks into.
    #[test]
    fn what_one_region_did_not_send_is_asked_of_the_next() {
        let (mut w, mut t, mut received) = (WornComplete::default(), Instant::now(), 1000);
        let mut asked = |region| {
            let log = looks_answered(&mut w, 0.0, &[near(1, region, 0..3)], 4, (&mut t, &mut received), 100);
            let given_up = w.asked.get(&id(1)).map(|g| (g.region, g.requests, g.objects.len()));
            (requests(&log).len(), given_up)
        };
        // (asked, then over: they are given up)
        assert_eq!(asked(7), (2, Some((7, 1, 3))));
        assert_eq!(asked(7), (0, Some((7, 1, 3))));
        assert_eq!(asked(9), (2, Some((9, 1, 3))));
        assert_eq!(asked(9), (0, Some((9, 1, 3))));
    }

    #[test]
    fn a_region_we_left_is_forgotten() {
        let (mut w, t) = (WornComplete::default(), Instant::now());
        let mut look = |s, near: &[Near], of: &[RegionHandle]| {
            let now = Now {
                received: of.iter().map(|r| (*r, 1000)).collect(),
                ..told(t + SECOND * s, 0)
            };
            w.look(near, |_| true, |_| 4, |_| 1000, now);
            let mut known: Vec<RegionHandle> = w.senders.keys().copied().collect();
            known.sort_unstable();
            known
        };
        assert_eq!(look(0, &[], &[7, 9]), [7, 9]);
        assert_eq!(look(1, &[], &[9, 11]), [9, 11]);
        // (someone still there)
        assert_eq!(look(2, &[near(1, 9, 0..1)], &[11]), [9, 11]);
    }

    /// What positions are relative to changes, the camera stays where it is.
    #[test]
    fn a_border_crossed_does_not_move_the_camera() {
        let at = |n, distance, missing| Near {
            distance,
            ..near(n, 7, 0..missing)
        };
        let all = [at(1, 5.0, 3), at(2, 20.0, 0), at(3, 30.0, 0)];
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let mut asked = |w: &mut WornComplete, x| {
            let log = looks_from(w, x, &all, FULL, &mut t, 60);
            log.iter().any(|(_, c)| matches!(c, Change::Started { .. }))
        };
        assert!(!asked(&mut w, 0.0));
        w.shift(glam::Vec3::X * 256.0);
        assert!(!asked(&mut w, 256.0));
        assert!(asked(&mut w, 260.0));
    }

    /// The camera goes from the login's place to ours in the first seconds.
    #[test]
    fn the_camera_of_an_arrival_being_placed_has_not_moved() {
        let mut region = Region::busy(45);
        let mut w = WornComplete::default();
        region.run(&mut w, 3);
        (region.eye, region.ahead) = (18.0, true);
        region.start_pass();
        let (log, _) = region.run(&mut w, 300);
        assert!(requests(&log).is_empty(), "{log:?}");
    }

    /// Two crowds side by side. The camera came closer to both while the
    /// slow one was still sending: the other one is asked without waiting
    /// for it, and it is asked in its turn once it has done, from there.
    #[test]
    fn neighbours_are_asked_each_in_its_time() {
        let (mut a, mut b) = (Region::busy(45), Region::busy(45));
        (b.handle, b.pace) = (9, [120; 3]);
        let mut w = WornComplete::default();
        let log = both(&mut a, &mut b, &mut w, 90);
        assert!(!log.iter().any(|(_, c, _)| matches!(c, Change::Started { .. })), "{log:?}");
        (a.eye, b.eye) = (18.0, 18.0);
        let log = both(&mut a, &mut b, &mut w, 400);
        let started: Vec<_> = log.iter().filter(|(_, c, _)| matches!(c, Change::Started { .. })).collect();
        assert!(
            matches!(started[..], [(s, _, one), (then, _, other)] if *s <= 5 && *one == [7] && *then <= 200 && *other == [9]),
            "{started:?}"
        );
    }

    /// One that walked into the neighbour counts from there: that region
    /// sends it by itself.
    #[test]
    fn an_avatar_that_changed_regions_did_not_come_closer() {
        let mut t = Instant::now();
        for (region, asked) in [(7, true), (9, false)] {
            let mut w = WornComplete::default();
            let at = |distance, region| Near {
                distance,
                ..near(1, region, 0..1)
            };
            assert!(looks(&mut w, &[at(60.0, 7)], FULL, &mut t, 6).is_empty());
            let log = looks_from(&mut w, 40.0, &[at(20.0, region)], FULL, &mut t, 60);
            let started = log.iter().any(|(_, c)| matches!(c, Change::Started { .. }));
            assert_eq!(started, asked, "seen last in region {region}");
        }
    }

    /// A neighbour that stops sending says nothing of the region asked, which
    /// goes on: ended there, its avatars were left without the rest.
    #[test]
    fn a_neighbour_that_stops_does_not_end_the_request() {
        let (mut a, mut b) = (Region::busy(45), Region::busy(100));
        (b.handle, b.pace) = (9, [1500; 3]);
        let mut w = WornComplete::default();
        both(&mut a, &mut b, &mut w, 120);
        (a.eye, b.eye) = (18.0, 18.0);
        let started = both(&mut a, &mut b, &mut w, 4);
        assert!(matches!(started[..], [(4, Change::Started { .. }, _)]), "{started:?}");
        b.start_pass();
        let log = both(&mut a, &mut b, &mut w, 200);
        let ended = log.iter().find(|(_, c, _)| matches!(c, Change::Ended { .. })).map(|(s, ..)| *s);
        assert!(ended.is_some_and(|s| s >= 60), "its pass takes 60 s or more: {ended:?}");
    }

    /// The camera came closer to avatars of one region: the other is left
    /// alone, and its avatars keep their tries.
    #[test]
    fn only_the_region_of_those_that_are_near_is_asked() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let at = |distance: f32| {
            [
                Near {
                    distance,
                    ..near(1, 7, 0..5)
                },
                near(2, 9, 0..5),
            ]
        };
        assert!(requests(&looks(&mut w, &at(30.0), FULL, &mut t, 60)).is_empty());
        let log = looks_from(&mut w, 18.0, &at(12.0), FULL, &mut t, 60);
        assert!(
            matches!(
                requests(&log)[..],
                [
                    (
                        4,
                        Change::Started {
                            avatars: 1,
                            missing: 5,
                            closer: 1,
                            gone: 18
                        }
                    ),
                    (_, Change::Ended { .. })
                ]
            ),
            "{log:?}"
        );
        assert_eq!(w.asked.keys().collect::<Vec<_>>(), [&id(1)]);
    }

    /// The scenery first, at full pace, then what is worn, far slower.
    #[test]
    fn a_region_that_slows_down_but_dresses_them_is_not_asked() {
        let (mut w, mut t, mut received) = (WornComplete::default(), Instant::now(), 0);
        for s in 0..150_u32 {
            t += SECOND;
            let left = 1000 - 10 * u128::from(s.saturating_sub(30)).min(100);
            received += if s < 30 { 400 } else { 60 };
            let all: Vec<Near> = (0..50).map(|a| near(a + 1, 7, 0..left.saturating_sub(a * 20).min(20))).collect();
            let change = w.look(&all, |_| true, |_| 4, |_| 1000, told(t, received));
            assert!(!matches!(change, Some(Change::Started { .. })), "at {s} s, {left} missing");
        }
    }

    #[test]
    fn a_region_never_done_is_asked_all_the_same() {
        // its scripts change its objects all the time
        let mut region = Region::busy(50);
        (region.idle, region.idle_new) = (region.pace[0], 0);
        let mut w = WornComplete::default();
        region.run(&mut w, 20);
        region.eye = 20.0;
        let (log, _) = region.run(&mut w, 600);
        let started = requests(&log).first().map(|(s, _)| *s);
        // (it dresses the last one it reaches after 32 s, and what it dresses
        // is counted over 10 s)
        assert_eq!(started.map(|s| s + 20), Some(40 + PATIENCE.as_secs() as u32), "{log:?}");
        assert!(region.undressed() < 50, "{} left: {log:?}", region.undressed());
        assert!(w.regions().is_empty(), "and told the usual mode again");
    }

    /// The pace is the connection's: four times slower, the same decision.
    #[test]
    fn a_slow_connection_is_not_a_region_that_has_done() {
        let mut region = Region::busy(100);
        (region.pace, region.idle, region.idle_new) = ([100; 3], 20, 1);
        let mut w = WornComplete::default();
        let (log, dressed) = region.run(&mut w, 400);
        assert_eq!(dressed, Some(240));
        assert!(!log.iter().any(|(_, c)| matches!(c, Change::Started { .. })), "{log:?}");
    }

    #[test]
    fn a_window_that_closes_starts_the_region_again() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..20)];
        let mut received = 0;
        let mut look = |w: &mut WornComplete, sent: u64, everything: bool| {
            (t, received) = (t + SECOND, received + sent);
            let now = Now {
                everything,
                ..told(t, received)
            };
            w.look(&all, |_| true, |_| 4, |_| 1000, now)
        };
        // Area Search: its rush, then nothing more
        assert!((0..60).all(|s| look(&mut w, if s < 30 { 400 } else { 5 }, true).is_none()));
        // closed: what the region sends again is not cut
        let told = (0..40).filter_map(|_| look(&mut w, 350, false)).collect::<Vec<_>>();
        assert!(matches!(told[..], [Change::LeftToIt { .. }]), "{told:?}");
        let asked = (1..=20).find(|_| matches!(look(&mut w, 5, false), Some(Change::Started { .. })));
        assert_eq!(asked, Some(10));
    }
}

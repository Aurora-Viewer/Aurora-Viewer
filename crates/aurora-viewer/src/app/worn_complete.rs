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
//! So, once a second, the avatars within the draw distance, on every side,
//! are compared with their lists, which asks nothing of anyone. When some
//! have missed as many objects for [`STUCK`], the others are not arriving
//! any more and the regions have done sending ([`Flow`]), their region alone
//! is asked for everything, until nothing is missing and their prims have
//! stopped coming ([`SETTLED`]), or until the region has nothing more to send;
//! then it is told the usual mode again. The region stops at once when it is:
//! ended by a clock, in a place of 75 avatars, the request left 14 of them
//! without what was on its way. What did not come is asked for again three
//! times at most while its avatar stays ([`RETRY`]), so that a list naming an
//! object already detached does not cost a request a minute.
//!
//! **A change of mode is not free.** The region starts its sending all over
//! again at each one, the request and its end alike: 11 000 to 19 000 objects
//! the viewer has already, 20 to 50 s in a busy region, before the next new
//! one. Told by clocks alone (until 2026-12-24), every one of 17 requests cut
//! a region that was sending at full speed, half of what then came was known,
//! and the request made 30 s after another ended cut the usual mode's own
//! pass before it reached what was missing. So a region at work is left to
//! it, before a request, during one and after, and what it sends is counted
//! whether new or not: only that tells a pass going on from its end. No other
//! viewer asks for this by itself: the Second Life viewer sends the `360`
//! mode for its 360° photo and from its Advanced menu only, Firestorm and
//! Alchemy for a window that lists the objects around as well.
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
/// And another does not follow before this.
const REST: Duration = Duration::from_secs(30);
/// After each request that left an avatar without something, how long before
/// the next for the same things; after the last one, none.
const RETRY: [Duration; 3] = [REST, REST, Duration::from_secs(240)];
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
#[derive(Debug, Clone, PartialEq, Eq)]
struct Near {
    id: Uuid,
    region: RegionHandle,
    missing: Vec<Uuid>,
}

/// What a look is told besides the avatars.
#[derive(Debug, Clone, Copy)]
struct Now {
    at: Instant,
    /// The objects received in full since the login, known already or not
    /// (`Stats::objects_full`: not those found in the object cache, which
    /// come much faster than any region sends).
    received: u64,
    /// A window already asks for everything.
    everything: bool,
}

/// Whether the regions are still going through what they have to send.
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
    /// The last look that found the regions at their pace, or the last
    /// change of mode.
    sending: Option<Instant>,
    turned: Option<Instant>,
}

impl Flow {
    /// `missing`: the objects the avatars wait for, those given up apart.
    fn see(&mut self, near: &[Near], missing: usize, now: Now) {
        let gained: usize = near
            .iter()
            .filter_map(|a| Some(self.missed.get(&a.id)?.saturating_sub(a.missing.len())))
            .sum();
        self.gained += gained;
        self.missed = near.iter().map(|a| (a.id, a.missing.len())).collect();
        self.seen.push_back((now.at, now.received, self.gained));
        while self.seen.get(1).is_some_and(|(t, ..)| now.at.saturating_duration_since(*t) >= SPAN) {
            self.seen.pop_front();
        }
        if let Some((_, received, gained)) = self.seen.front() {
            (self.rate, self.gaining) = (now.received.saturating_sub(*received), self.gained - gained);
        }
        self.pass = self.pass.max(self.rate);
        if self.rate >= TRICKLE as u64 && self.rate * 2 >= self.pass {
            self.sending = Some(now.at);
        }
        // (one in twenty in that time: a few strays do not count)
        self.dressing = self.gaining > 0 && self.gaining * 20 >= missing;
    }

    /// The regions were told another mode: they start all over again.
    fn starts_again(&mut self, now: Instant) {
        self.seen.drain(..self.seen.len().saturating_sub(1));
        (self.rate, self.gaining, self.pass, self.dressing) = (0, 0, 0, false);
        (self.sending, self.turned) = (Some(now), Some(now));
    }

    fn at_work(&self, now: Instant) -> bool {
        self.dressing || self.sending.is_some_and(|t| now.saturating_duration_since(t) < LULL)
    }

    /// They have been long enough in this mode to have gone through it all.
    fn had_its_time(&self, now: Instant) -> bool {
        self.turned.is_none_or(|t| now.saturating_duration_since(t) >= PATIENCE)
    }
}

#[derive(Debug)]
struct Request {
    since: Instant,
    /// It does not end before.
    least: Duration,
    avatars: HashMap<Uuid, RegionHandle>,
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
    fn new(avatars: HashMap<Uuid, RegionHandle>, least: Duration, now: Instant) -> Request {
        Request {
            since: now,
            least,
            avatars,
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

    /// `at_work`: the regions are (`Flow::at_work`).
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
    Started {
        avatars: usize,
        missing: usize,
    },
    /// Some have waited long enough, but the regions are at work (told once
    /// until the mode changes).
    LeftToIt {
        avatars: usize,
        missing: usize,
        received: u64,
    },
    Ended {
        avatars: usize,
        missing: usize,
        prims: usize,
    },
}

/// What was asked for and did not come.
#[derive(Debug)]
struct GivenUp {
    objects: HashSet<Uuid>,
    requests: u32,
    last: Instant,
}

impl GivenUp {
    fn new(now: Instant) -> GivenUp {
        GivenUp {
            objects: HashSet::new(),
            requests: 0,
            last: now,
        }
    }

    /// One of them may be asked for now.
    fn again(&self, now: Instant) -> bool {
        let wait = RETRY.get(self.requests.saturating_sub(1) as usize);
        wait.is_some_and(|w| now.saturating_duration_since(self.last) >= *w)
    }
}

#[derive(Default)]
pub(super) struct WornComplete {
    looked: Option<Instant>,
    /// Number of missing attachment roots at the last survey, for profiling.
    pub(super) missing_roots: Option<usize>,
    /// How many objects each incomplete avatar misses, since when.
    watched: HashMap<Uuid, (usize, Instant)>,
    /// What the regions send, and whether [`Change::LeftToIt`] was told.
    flow: Flow,
    left_to_it: bool,
    /// A window asked for everything at the last look.
    everything: bool,
    /// What was asked for and did not come, by avatar.
    asked: HashMap<Uuid, GivenUp>,
    /// When each avatar first missed something.
    first: HashMap<Uuid, Instant>,
    request: Option<Request>,
    ended: Option<Instant>,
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
        let mut avatars = self.request.take().map_or_else(HashMap::new, |r| r.avatars);
        avatars.insert(id, region);
        self.request = Some(Request::new(avatars, RELOADED, now));
        self.starts_again(now);
    }

    fn starts_again(&mut self, now: Instant) {
        self.flow.starts_again(now);
        self.left_to_it = false;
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
        if self.everything != told.everything {
            self.everything = told.everything;
            self.starts_again(now);
        }
        self.asked.retain(|id, _| here(id));
        let wanting: Vec<(&Near, usize)> = near
            .iter()
            .map(|a| {
                let asked = self.asked.get(&a.id).filter(|g| !g.again(now));
                (
                    a,
                    a.missing.iter().filter(|id| !asked.is_some_and(|g| g.objects.contains(id))).count(),
                )
            })
            .filter(|(_, missing)| *missing > 0)
            .collect();
        self.flow.see(near, wanting.iter().map(|(_, m)| m).sum(), told);
        let at_work = self.flow.at_work(now);
        let regions = self.regions();
        if let Some(r) = &mut self.request {
            r.avatars.retain(|id, _| near.iter().any(|a| a.id == *id));
            // (those that came since are being sent as well)
            let more = wanting.iter().filter(|(a, _)| regions.contains(&a.region));
            r.avatars.extend(more.map(|(a, _)| (a.id, a.region)));
            r.see(r.avatars.keys().map(prims).sum(), objects(&regions), now);
            let missing: usize = wanting.iter().filter(|(a, _)| regions.contains(&a.region)).map(|(_, m)| m).sum();
            if !r.over(missing, at_work, now) {
                return None;
            }
            let given_up = |a: &&Near| regions.contains(&a.region) && !a.missing.is_empty() && !r.avatars.is_empty();
            for a in near.iter().filter(given_up) {
                let g = self.asked.entry(a.id).or_insert_with(|| GivenUp::new(now));
                g.objects.extend(&a.missing);
                (g.requests, g.last) = (g.requests + 1, now);
            }
            let change = Change::Ended {
                avatars: r.avatars.len(),
                missing,
                prims: r.prims,
            };
            self.request = None;
            self.watched.clear();
            self.ended = Some(now);
            self.starts_again(now);
            return Some(change);
        }
        self.watched.retain(|id, _| wanting.iter().any(|(a, _)| a.id == *id));
        for (a, missing) in &wanting {
            let w = self.watched.entry(a.id).or_insert((*missing, now));
            if w.0 != *missing {
                *w = (*missing, now);
            }
        }
        let waits = |d: Duration| {
            self.watched
                .values()
                .filter(move |(_, t)| now.saturating_duration_since(*t) >= d)
                .count()
        };
        let stuck = waits(STUCK);
        let rested = self.ended.is_none_or(|t| now.saturating_duration_since(t) >= REST);
        if told.everything || !rested || stuck == 0 || (stuck < wanting.len() && waits(STUCK_LONG) == 0) {
            return None;
        }
        // (those still arriving as well: the region is asked anyway)
        let avatars: HashMap<Uuid, RegionHandle> = wanting.iter().map(|(a, _)| (a.id, a.region)).collect();
        let missing: usize = wanting.iter().map(|(_, m)| m).sum();
        let too_long = waits(PATIENCE) > 0 && self.flow.had_its_time(now) && !self.flow.dressing;
        if at_work && !too_long {
            let first = !std::mem::replace(&mut self.left_to_it, true);
            return first.then_some(Change::LeftToIt {
                avatars: avatars.len(),
                missing,
                received: self.flow.rate,
            });
        }
        let change = Change::Started {
            avatars: avatars.len(),
            missing,
        };
        self.request = Some(Request::new(avatars, Duration::ZERO, now));
        self.starts_again(now);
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
            let distance = pos.distance(self.build.cam.eye);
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
                received: self.net.stats.objects_full.load(std::sync::atomic::Ordering::Relaxed),
                everything: self.interest_list.everything(),
            },
        );
        awaited.extend(state.awaited(&near, now));
        state.slowest = state.slowest.max(now.elapsed());
        match change {
            Some(Change::Started { avatars, missing }) => {
                state.slowest = Duration::ZERO;
                log::info!(
                    "avatars without what they wear: {avatars} within the draw distance, {missing} objects missing, everything asked of {} region(s)",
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
            missing: missing.map(|m| id(n * 1000 + m)).collect(),
        }
    }

    fn told(at: Instant, received: u64) -> Now {
        Now {
            at,
            received,
            everything: false,
        }
    }

    /// Looks every second for `seconds`, the world unchanged and the region
    /// silent.
    fn looks(w: &mut WornComplete, near: &[Near], prims: usize, t: &mut Instant, seconds: u32) -> Vec<(u32, Change)> {
        (1..=seconds)
            .filter_map(|s| {
                *t += SECOND;
                w.look(near, |_| true, |_| prims, |_| 1000, told(*t, 1000)).map(|c| (s, c))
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
        assert_eq!(started, [(11, Change::Started { avatars: 1, missing: 3 })]);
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
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let stale = [near(1, 7, 0..2)];
        let log = looks(&mut w, &stale, 4, &mut t, 3600);
        let ended = Change::Ended {
            avatars: 1,
            missing: 2,
            prims: 4,
        };
        let started = Change::Started { avatars: 1, missing: 2 };
        assert_eq!(
            log,
            [
                (11, started),
                (56, ended),
                (96, started),
                (141, ended),
                (181, started),
                (226, ended),
                (476, started),
                (521, ended)
            ],
            "until the region is given up, 30 s twice then 4 minutes apart"
        );
        // it puts on two more that do not come: those two, once
        let more = [near(1, 7, 0..4)];
        let log = looks(&mut w, &more, 4, &mut t, 600);
        assert_eq!(log[0], (11, started));
        assert_eq!(log.len(), 2);
        // gone, then back: asked again
        assert!(w.look(&[], |_| false, |_| 0, |_| 0, told(t, 1000)).is_none());
        assert_eq!(looks(&mut w, &stale, 4, &mut t, 20).len(), 1);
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
        assert_eq!(shown, Some(226), "the third request over");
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
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let mut started = None;
        for s in 0..60 {
            // (the second one gets an object now and then)
            let all = [near(1, 7, 0..5), near(2, 8, 0..(100 - s / 8))];
            if let Some((_, c)) = looks(&mut w, &all, 4, &mut t, 1).pop() {
                started = Some((s, c));
                break;
            }
        }
        assert_eq!(
            started,
            Some((
                25,
                Change::Started {
                    avatars: 2,
                    missing: 5 + 97
                }
            ))
        );
        assert_eq!(w.regions(), [7, 8]);
    }

    #[test]
    fn requests_rest_and_leave_the_windows_theirs() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        looks(&mut w, &[near(1, 7, 0..1)], 4, &mut t, 11);
        assert!(w.request.is_some());
        looks(&mut w, &[near(1, 7, 0..0)], 4, &mut t, 6);
        assert!(w.request.is_none());
        let other = [near(2, 7, 0..1)];
        assert!(looks(&mut w, &other, 4, &mut t, 29).is_empty());
        assert_eq!(looks(&mut w, &other, 4, &mut t, 1).len(), 1);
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
        assert!(looks(&mut w, &all, 17, &mut t, 19).is_empty());
        assert_eq!(looks(&mut w, &all, 17, &mut t, 1).len(), 1);
        // what had been given up is asked for again
        w.asked.insert(id(1), GivenUp::new(t));
        w.reload(id(1), 7, t);
        assert!(w.asked.is_empty());
    }

    /// A busy region: 100 avatars of 20 objects among 25 000, sent one avatar
    /// after another. Told a mode, it goes through what it sent already, then
    /// through what that pass still brings, then sends what changes only.
    struct Region {
        now: Instant,
        /// The avatars dressed by the first pass, the `360` one, and the
        /// usual one that follows.
        dresses: [u32; 3],
        /// Objects a second during each pass, and after them.
        pace: [usize; 3],
        idle: usize,
        /// Of these, new ones.
        idle_new: usize,
        passes: usize,
        wide: bool,
        known: Vec<bool>,
        pass: std::collections::VecDeque<usize>,
        count: usize,
        received: u64,
    }

    impl Region {
        const OBJECTS: usize = 25_000;
        const AVATARS: u32 = 100;

        fn busy(dresses: [u32; 3]) -> Region {
            let mut r = Region {
                now: Instant::now(),
                dresses,
                pace: [370; 3],
                idle: 80,
                idle_new: 3,
                passes: 0,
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
        fn wearer(object: usize) -> Option<u32> {
            let avatar = (object / 12 / 20) as u32;
            (object.is_multiple_of(12) && avatar < Region::AVATARS).then_some(avatar)
        }

        fn start_pass(&mut self) {
            let dressed = self.dresses[self.passes.min(2)];
            let brings = |o: &usize| !self.known[*o] && Region::wearer(*o).is_none_or(|a| a < dressed);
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

        fn near(&self) -> Vec<Near> {
            let mut all: Vec<Near> = (0..Region::AVATARS).map(|a| near(u128::from(a) + 1, 7, 0..0)).collect();
            for o in (0..Region::OBJECTS).filter(|o| !self.known[*o]) {
                if let Some(a) = Region::wearer(o) {
                    all[a as usize].missing.push(id(1_000_000 + o as u128));
                }
            }
            all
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
                let change = w.look(&near, |_| true, |_| 4, |_| self.count, told(self.now, self.received));
                log.extend(change.map(|c| (s, c)));
            }
            (log, dressed)
        }
    }

    /// The arrival of 2026-12-24: the request came after 27 s, in the best of
    /// the sending, and the region went through 8000 objects again first.
    #[test]
    fn a_region_that_dresses_the_avatars_is_not_asked() {
        let mut region = Region::busy([100; 3]);
        let mut w = WornComplete::default();
        let (log, dressed) = region.run(&mut w, 300);
        assert_eq!(dressed, Some(65), "the time of one pass");
        assert!(
            matches!(log[..], [(11, Change::LeftToIt { avatars: 83, .. })]),
            "told once: {log:?}"
        );
    }

    /// The region that stops before the end (2026-12-23: 31 avatars left
    /// after two requests): it is asked once it has done, for as long as it
    /// brings something, and its pass in the usual mode is not cut by another
    /// request 40 s later, which it was before it reached them.
    #[test]
    fn each_pass_goes_to_its_end_and_no_further() {
        // (then with a mode more than twice as fast as the other)
        for pace in [[370; 3], [370, 800, 350], [800, 350, 800]] {
            let mut region = Region::busy([60, 85, 100]);
            region.pace = pace;
            let mut w = WornComplete::default();
            let (log, dressed) = region.run(&mut w, 600);
            let requests: Vec<&(u32, Change)> = log.iter().filter(|(_, c)| !matches!(c, Change::LeftToIt { .. })).collect();
            let [
                (asked, Change::Started { avatars: 40, missing: 800 }),
                (over, Change::Ended { missing: 300, .. }),
            ] = requests[..]
            else {
                panic!("one request, for the last 40 avatars, then the last 15: {log:?}");
            };
            // the first pass, then the same again and 500 more, then all
            let [first, second, third] = [(24_200, 0), (24_700, 1), (25_000, 2)].map(|(n, p)| u32::div_ceil(n, pace[p] as u32));
            assert!((first + 9..=first + 12).contains(asked), "asked at {asked}");
            assert!((second + 9..=second + 12).contains(&(over - asked)), "over at {over}");
            assert!(dressed.is_some_and(|s| s <= over + third + 1), "dressed at {dressed:?}");
        }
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
        let mut region = Region::busy([60, 100, 100]);
        (region.idle, region.idle_new) = (region.pace[0], 0);
        let mut w = WornComplete::default();
        let (log, dressed) = region.run(&mut w, 600);
        let started = log.iter().find(|(_, c)| matches!(c, Change::Started { .. })).map(|(s, _)| *s);
        assert_eq!(started, Some(PATIENCE.as_secs() as u32 + 1));
        assert!(dressed.is_some(), "{log:?}");
        assert!(w.regions().is_empty(), "and told the usual mode again");
    }

    /// The pace is the connection's: four times slower, the same decision.
    #[test]
    fn a_slow_connection_is_not_a_region_that_has_done() {
        let mut region = Region::busy([100; 3]);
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

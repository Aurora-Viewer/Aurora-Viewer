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
//! have missed as many objects for [`STUCK`] and the others are not arriving
//! any more, their region alone is asked for everything, until nothing is
//! missing and their prims have stopped coming ([`SETTLED`]), or until the
//! region has nothing more to send ([`QUIET`]); then it is told the usual
//! mode again. The region stops at once when it is: ended by a clock, in a
//! place of 75 avatars, the request left 14 of them without what was on its
//! way. What did not come is asked for again three times at most while its
//! avatar stays ([`RETRY`]), so that a list naming an object already detached
//! does not cost a request a minute.
//!
//! First appearances held behind a logo or hidden in the camera's view
//! get a shorter observation period. An InterestList change covers a
//! whole region, so only expedite a batch when every affected region has
//! such a resident. RequestMultipleObjects needs region-local IDs, which
//! the list of missing roots does not supply.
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
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

const LOOK: Duration = Duration::from_secs(1);
/// Missing as many objects for this long: they are not on their way.
const STUCK: Duration = Duration::from_secs(10);
/// The others still arriving are waited for no longer than this: in a busy
/// place someone always is.
const STUCK_LONG: Duration = Duration::from_secs(25);
/// Five seconds of arriving objects can separate two parts of one outfit.
/// Once a visible resident has seen no progress for longer, start early.
/// While other outfits are still arriving, allow a little more time.
const VISIBLE_STUCK: Duration = Duration::from_secs(6);
const VISIBLE_BUSY: Duration = Duration::from_secs(10);
/// No prim of theirs came for this long: they are complete.
const SETTLED: Duration = Duration::from_secs(5);
/// The region sent fewer than [`TRICKLE`] new objects for this long: it has
/// no more (an avatar's first objects came up to 20 s after the request, the
/// region sending others meanwhile, over 100 a second). Asking again is what
/// brings the rest, 15 to 30 s after a request ended: one is not kept open
/// because avatars come and go (2026-12-01).
const QUIET: Duration = Duration::from_secs(15);
/// A region that has sent nothing yet is waited for longer: one of 85
/// avatars took 16 to 31 s to answer (2026-12-01).
const UNANSWERED: Duration = Duration::from_secs(45);
const TRICKLE: usize = 30;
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
    /// A first appearance hidden in the camera's view.
    visible_wait: bool,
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

    fn over(&self, missing: usize, now: Instant) -> bool {
        let since = |t: Instant| now.saturating_duration_since(t);
        let settled = missing == 0 && since(self.came) >= SETTLED;
        let patience = if self.answered { QUIET } else { UNANSWERED };
        let quiet = since(self.flowed) >= patience;
        self.avatars.is_empty() || (since(self.since) >= self.least && (settled || quiet)) || since(self.since) >= LONGEST
    }
}

/// What a look changed, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Started { avatars: usize, missing: usize },
    Ended { avatars: usize, missing: usize, prims: usize },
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
    /// Last count of listed attachments not yet in the scene. None until
    /// the first survey, or when outfit requests are disabled.
    pub(super) missing_roots: Option<usize>,
    /// Arrival confirmed, but the loading screen still covers the world.
    observing: bool,
    /// How many objects each incomplete avatar misses, since when.
    watched: HashMap<Uuid, (usize, Instant)>,
    /// Missing roots in view, including during the rest between requests.
    /// Start again when the wearer moves regions or the count changes.
    visible: HashMap<Uuid, (RegionHandle, usize, Instant)>,
    /// What was asked for and did not come, by avatar.
    asked: HashMap<Uuid, GivenUp>,
    /// When each avatar first missed something.
    first: HashMap<Uuid, Instant>,
    request: Option<Request>,
    ended: Option<Instant>,
    /// The longest look of the current request, for the log.
    slowest: Duration,
    last_sample: Option<Instant>,
}

/// `AURORA_WORN_COMPLETE=0`: nothing is asked for, to compare.
fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_WORN_COMPLETE").as_deref() != Ok("0"))
}

impl WornComplete {
    /// Keep watching during a retry's cooldown. A visible outfit that
    /// made no progress for those 30 s need not wait another 10 to 25 s.
    /// Only observe here: the region and per-resident backoffs still apply.
    fn watch_visible(&mut self, near: &[Near], now: Instant) {
        self.visible
            .retain(|id, _| near.iter().any(|a| a.id == *id && a.visible_wait && !a.missing.is_empty()));
        for a in near.iter().filter(|a| a.visible_wait && !a.missing.is_empty()) {
            let gap = self.visible.entry(a.id).or_insert((a.region, a.missing.len(), now));
            if gap.0 != a.region || gap.1 != a.missing.len() {
                *gap = (a.region, a.missing.len(), now);
            }
        }
    }

    /// Count time spent waiting behind the loading screen only for the
    /// visible replacements. No region is asked until the screen lifts.
    fn observe_arrival(&mut self, near: &[Near], now: Instant) {
        self.looked = Some(now);
        self.watch_visible(near, now);
        self.watched.clear();
    }

    /// Counts for the same interval as the avatar waiting diagnostics.
    /// Only listed roots still missing from the world, within draw distance.
    fn report(&mut self, now: Instant) {
        let age = |at| now.saturating_duration_since(at).as_secs();
        if self.visible.is_empty() || self.last_sample.is_some_and(|last| age(last) < 10) {
            return;
        }
        self.last_sample = Some(now);
        let roots = self.missing_roots.unwrap_or_default();
        let visible_roots: usize = self.visible.values().map(|(_, count, _)| count).sum();
        let stalled = self.visible.values().map(|(_, _, since)| age(*since)).max().unwrap_or_default();
        log::info!(
            "outfit requests: missing_roots={roots} visible_avatars={} visible_roots={visible_roots} stalled_s={stalled} active_regions={} active_s={}",
            self.visible.len(),
            self.regions().len(),
            self.request.as_ref().map_or(0, |r| age(r.since)),
        );
    }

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
    }

    /// Every [`LOOK`]. `near`: the avatars within the draw distance; `here`:
    /// an avatar is still in the scene; `prims`: the worn prims of one;
    /// `objects`: the objects of these regions; `everything`: a window
    /// already asks for everything.
    fn look(
        &mut self,
        near: &[Near],
        here: impl Fn(&Uuid) -> bool,
        prims: impl Fn(&Uuid) -> usize,
        objects: impl Fn(&[RegionHandle]) -> usize,
        everything: bool,
        now: Instant,
    ) -> Option<Change> {
        self.asked.retain(|id, _| here(id));
        self.watch_visible(near, now);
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
        let regions = self.regions();
        if let Some(r) = &mut self.request {
            r.avatars.retain(|id, _| near.iter().any(|a| a.id == *id));
            // (those that came since are being sent as well)
            let more = wanting.iter().filter(|(a, _)| regions.contains(&a.region));
            r.avatars.extend(more.map(|(a, _)| (a.id, a.region)));
            r.see(r.avatars.keys().map(prims).sum(), objects(&regions), now);
            let missing: usize = wanting.iter().filter(|(a, _)| regions.contains(&a.region)).map(|(_, m)| m).sum();
            if !r.over(missing, now) {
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
        let rested = self.ended.is_none_or(|t| now.saturating_duration_since(t) >= REST);
        if everything || !rested || wanting.is_empty() {
            return None;
        }
        let usual = waits(STUCK) == wanting.len() || waits(STUCK_LONG) > 0;
        if !usual {
            // Only a replacement still in view in the same region gets
            // credit for observation under the loading screen.
            let quiet = self.watched.iter().all(|(id, &(_, since))| {
                now.saturating_duration_since(since) >= VISIBLE_STUCK
                    || self
                        .visible
                        .get(id)
                        .is_some_and(|&(_, _, since)| now.saturating_duration_since(since) >= VISIBLE_STUCK)
            });
            let delay = if quiet { VISIBLE_STUCK } else { VISIBLE_BUSY };
            // The simulator cannot send just one avatar's linked prims.
            // Do not widen a neighbouring region's list early, nor hold
            // its normal request behind a long-running early one.
            let ready: HashSet<_> = wanting
                .iter()
                .filter_map(|(a, _)| {
                    let &(region, _, since) = self.visible.get(&a.id)?;
                    (now.saturating_duration_since(since) >= delay).then_some(region)
                })
                .collect();
            if !wanting.iter().all(|(a, _)| ready.contains(&a.region)) {
                return None;
            }
        }
        // (those still arriving as well: the region is asked anyway)
        let avatars: HashMap<Uuid, RegionHandle> = wanting.iter().map(|(a, _)| (a.id, a.region)).collect();
        let change = Change::Started {
            avatars: avatars.len(),
            missing: wanting.iter().map(|(_, m)| m).sum(),
        };
        self.request = Some(Request::new(avatars, Duration::ZERO, now));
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
        let overlay = self.tp_overlay.as_ref().filter(|o| o.end.is_none());
        let covered = matches!(self.screen, Screen::Loading { .. }) || overlay.is_some();
        let arrived = self.world.movement_complete && overlay.is_none_or(|o| o.arrived.is_some());
        if !self.in_world() || !enabled() || (covered && (!arrived || self.settings.avatar_loading_mode == 0)) {
            self.worn_complete = Default::default();
            self.scene.set_awaited(Default::default());
            return;
        }
        if covered != self.worn_complete.observing {
            if covered {
                self.worn_complete = Default::default();
                self.scene.set_awaited(Default::default());
            }
            self.worn_complete.observing = covered;
            self.worn_complete.looked = None;
        }
        if !covered {
            self.demo_worn_complete(false);
        }
        let now = Instant::now();
        if self.worn_complete.looked.is_some_and(|t| now.saturating_duration_since(t) < LOOK) {
            return;
        }
        let (beyond, around): (Vec<Around>, Vec<Around>) = self.avatars_around(now).into_iter().partition(|a| a.beyond);
        let near: Vec<Near> = around
            .into_iter()
            .map(|a| {
                // (one kept out of the world, or worn by someone else, came)
                let came = |id: &Uuid| self.world.derender.contains(id) || self.world.objects.index_of_uuid(id).is_some();
                let visible_wait = self.settings.avatar_loading_mode != 0
                    && self.scene.last_cull.is_some_and(|view| view.sphere_visible(a.pos, 1.6))
                    && self.world.objects.index_of_uuid(&a.id).is_some_and(|idx| {
                        self.scene.defers_avatar(idx) && self.world.parcel_object_visible(idx) && self.world.rlva_object_visible(idx)
                    });
                Near {
                    id: a.id,
                    region: a.region,
                    missing: a.missing.into_iter().map(|(id, _)| id).filter(|id| !came(id)).collect(),
                    visible_wait,
                }
            })
            .collect();
        self.worn_complete.missing_roots = Some(near.iter().map(|a| a.missing.len()).sum());
        if covered {
            self.worn_complete.observe_arrival(&near, now);
            return;
        }
        // (one that is not drawn is not given up: it may come closer)
        let mut awaited: HashSet<Uuid> = beyond.iter().filter(|a| !a.missing.is_empty()).map(|a| a.id).collect();
        let mut state = std::mem::take(&mut self.worn_complete);
        state.looked = Some(now);
        let change = state.look(
            &near,
            |id| self.world.objects.index_of_uuid(id).is_some(),
            |id| self.worn_prims(id),
            |regions| self.objects_of(regions),
            self.interest_list.everything(),
            now,
        );
        awaited.extend(state.awaited(&near, now));
        state.slowest = state.slowest.max(now.elapsed());
        state.report(now);
        match change {
            Some(Change::Started { avatars, missing }) => {
                state.slowest = Duration::ZERO;
                log::info!(
                    "avatars without what they wear: {avatars} within the draw distance, {missing} objects missing, everything asked of {} region(s)",
                    state.regions().len()
                );
            }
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
            visible_wait: false,
        }
    }

    fn visible(n: u128, region: RegionHandle, missing: std::ops::Range<u128>) -> Near {
        Near {
            visible_wait: true,
            ..near(n, region, missing)
        }
    }

    /// Looks every second for `seconds`, the world unchanged and the region
    /// silent.
    fn looks(w: &mut WornComplete, near: &[Near], prims: usize, t: &mut Instant, seconds: u32) -> Vec<(u32, Change)> {
        (1..=seconds)
            .filter_map(|s| {
                *t += SECOND;
                w.look(near, |_| true, |_| prims, |_| 1000, false, *t).map(|c| (s, c))
            })
            .collect()
    }

    #[test]
    fn arrival_observes_visible_replacements_but_sends_nothing_behind_the_screen() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [visible(1, 7, 0..4), near(2, 7, 0..0)];
        for _ in 0..6 {
            w.observe_arrival(&all, t);
            assert!(w.regions().is_empty());
            t += SECOND;
        }
        assert_eq!(
            w.look(&all, |_| true, |_| 1, |_| 1, false, t),
            Some(Change::Started { avatars: 1, missing: 4 })
        );
        let all = [near(1, 7, 0..4)];
        let mut w = WornComplete::default();
        w.observe_arrival(&all, t);
        assert!(w.look(&all, |_| true, |_| 1, |_| 1, false, t + STUCK_LONG).is_none());
    }

    #[test]
    fn turning_away_before_uncovering_starts_the_ordinary_wait_from_zero() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        w.observe_arrival(&[visible(1, 7, 0..4)], t);
        t += 2 * SECOND;
        let away = [near(1, 7, 0..4)];
        assert!(w.look(&away, |_| true, |_| 1, |_| 1, false, t).is_none());
        assert_eq!(
            looks(&mut w, &away, 1, &mut t, 10),
            [(10, Change::Started { avatars: 1, missing: 4 })]
        );
    }

    #[test]
    fn a_visible_first_appearance_gets_one_early_request_for_the_whole_region() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [visible(1, 7, 0..8), near(2, 7, 0..6), near(3, 9, 0..0)];
        assert_eq!(
            looks(&mut w, &all, 1, &mut t, 15),
            [(7, Change::Started { avatars: 2, missing: 14 })]
        );
        assert_eq!(w.regions(), [7]);
        assert_eq!(w.awaited(&all, t).len(), 2, "starting the request releases nobody");
        let done = [visible(1, 7, 0..0), near(2, 7, 0..0)];
        assert!(looks(&mut w, &done, 40, &mut t, 1).is_empty(), "linked prims can still come");
        assert!(w.visible.is_empty());
        assert_eq!(looks(&mut w, &done, 40, &mut t, 5).len(), 1);
        assert!(w.regions().is_empty());
    }

    #[test]
    fn visible_progress_and_changes_of_region_or_view_reset_the_shorter_wait() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        for left in (1..=5).rev() {
            assert!(looks(&mut w, &[visible(1, 7, 0..left)], 1, &mut t, 5).is_empty());
        }
        assert!(looks(&mut w, &[near(1, 7, 0..1)], 1, &mut t, 1).is_empty());
        assert!(w.visible.is_empty());
        assert!(looks(&mut w, &[visible(1, 7, 0..2)], 1, &mut t, 5).is_empty());
        assert!(looks(&mut w, &[visible(1, 8, 0..2)], 1, &mut t, 2).is_empty());
        assert!(w.regions().is_empty(), "time in the old region does not expedite the new one");
    }

    #[test]
    fn other_arrivals_do_not_hold_up_a_visible_outfit_or_ask_a_neighbour_early() {
        for neighbour in [false, true] {
            let (mut w, mut t) = (WornComplete::default(), Instant::now());
            let started = (1..=26).find(|s| {
                let all = [visible(1, 7, 0..6), near(2, if neighbour { 8 } else { 7 }, 0..100 - *s)];
                !looks(&mut w, &all, 1, &mut t, 1).is_empty()
            });
            assert_eq!(started, Some(if neighbour { 26 } else { 11 }));
        }
    }

    #[test]
    fn visible_retries_use_the_cooldown_without_another_observation_delay() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [visible(1, 7, 0..4)];
        let log = looks(&mut w, &all, 1, &mut t, 1200);
        let times: Vec<_> = log.iter().map(|(s, _)| *s).collect();
        assert_eq!(times, [7, 52, 82, 127, 157, 202, 442, 487], "same four attempts and backoffs");
        let mut w = WornComplete::default();
        for s in 0..60 {
            assert!(w.look(&all, |_| true, |_| 1, |_| 1000, true, t + SECOND * s).is_none());
        }
        assert!(w.regions().is_empty(), "Area Search already asks");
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
        assert!(w.look(&[], |_| false, |_| 0, |_| 0, false, t).is_none());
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
            assert_eq!(w.look(&all, |_| true, |_| 4, |_| 1000 + s / 5, false, t), None, "{s} s");
        }
        // it answers: until it is quiet
        let mut over = None;
        for s in 1..=30 {
            t += SECOND;
            let sent = 1010 + s.min(10) * 80;
            if w.look(&all, |_| true, |_| 4, |_| sent, false, t).is_some() {
                over = Some(s);
                break;
            }
        }
        assert_eq!(over, Some(25));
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
            let look = w.look(&all, |_| true, |_| 4, |_| 1000 + s * 100, false, t);
            assert_eq!(look, None, "{s} s");
        }
        // nearly nothing more comes: quiet
        let ended = (1..=20).find(|s| {
            t += SECOND;
            w.look(&all, |_| true, |_| 4, |_| 12_900 + s, false, t).is_some()
        });
        assert_eq!(ended, Some(15));
        // never quiet: LONGEST
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        looks(&mut w, &all, 4, &mut t, 11);
        let ended = (1..=400).find(|s| {
            t += SECOND;
            w.look(&all, |_| true, |_| 4, |_| 1000 + s * 100, false, t).is_some()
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
            w.look(&all, |_| true, |_| 4 + s % 3, |_| sent, false, t).is_some()
        });
        assert_eq!(ended, Some(20));
    }

    /// "Reload avatar" of one, the others still missing theirs.
    #[test]
    fn a_reload_does_not_end_while_others_are_being_sent() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let all = [near(1, 7, 0..0), near(2, 7, 0..20)];
        w.reload(id(1), 7, t);
        for s in 0..60 {
            t += SECOND;
            assert_eq!(w.look(&all, |_| true, |_| 4, |_| 1000 + s * 100, false, t), None, "{s} s");
        }
        let whole = [near(1, 7, 0..0), near(2, 7, 0..0)];
        t += SECOND;
        assert!(w.look(&whole, |_| true, |_| 4, |_| 7000, false, t).is_some());
    }

    #[test]
    fn those_arriving_are_waited_for_a_while() {
        let (mut w, mut t) = (WornComplete::default(), Instant::now());
        let mut started = None;
        for s in 0..60 {
            // (the second one gets an object every second)
            let all = [near(1, 7, 0..5), near(2, 8, 0..(100 - s))];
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
                    missing: 5 + 75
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
                w.look(&other, |_| true, |_| 4, |_| 0, true, t + SECOND * s).is_none(),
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
}

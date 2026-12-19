// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsareasearch.cpp, newview/fsareasearch.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//   newview/llagent.cpp, newview/llagent.h, newview/llfloater360capture.cpp,
//   newview/llfloater360capture.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What the regions send of themselves: the camera's view by default,
//! everything around while the 360° photo or Area Search is open, and, of
//! their region alone, while avatars left without what they wear are
//! completed (app/worn_complete.rs).
//! Port of LLAgent::changeInterestListMode (indra/newview/llagent.cpp) and of
//! its two holders, LLFloater360Capture and FSAreaSearch (indra/newview/
//! llfloater360capture.cpp, fsareasearch.cpp, originally LGPL 2.1): closing
//! one leaves the mode to the other.
//!
//! What then comes is drawn in by the usual budgets: the full syncs of a
//! frame (`FullSyncBudget`), the downloads by size on screen
//! (`scene/fetch_priority.rs`). Applying the messages themselves is eased
//! here for the first seconds ([`event_budget`]).
use super::*;
use aurora_net::{InterestListMode, RegionHandle};
use std::time::Duration;

/// How long after everything was asked for (Area Search, the incomplete
/// avatars) its rush is eased.
const RUSH: Duration = Duration::from_secs(30);
/// What a frame gives the network's messages during the rush.
const RUSH_BUDGET: Duration = Duration::from_millis(2);
/// A message that waited this long is a queue the eased budget does not
/// empty: back to the usual one, so that moves and chat are never more than
/// about this late (they may be that late during the rush).
const RUSH_LAG: Duration = Duration::from_millis(150);
/// Start timing real insertions immediately. Waiting until the sync backlog
/// clears first can miss the gap between two requests for missing outfits.
const NO_ADDITIONS: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct InterestList {
    mode: InterestListMode,
    /// Area Search is why, since when.
    searching: Option<Instant>,
    /// Everything is asked of these for the incomplete avatars, since when.
    regions: Vec<RegionHandle>,
    completing: Option<Instant>,
    /// Last positive hint sent to the network. The network owns the retry
    /// window and also checks traffic and camera motion before acting.
    sparse: Option<(RegionHandle, Instant)>,
    /// All insertions count, including those from a neighbouring region.
    /// An arrival outside our view can only delay the optional request.
    progress: Option<(RegionHandle, u64, Instant)>,
}

/// Anchors are a lower bound on objects worn by avatars. Everything else,
/// even a HUD or a neighboring region, counts against the suspicion that
/// little scenery came. Never walk the object store for this check.
fn sparse_scene(objects: usize, anchored: usize, avatars: usize, backlog: usize) -> bool {
    avatars >= 12
        && anchored >= 4096
        && backlog <= 256
        && objects
            .checked_sub(anchored)
            .is_some_and(|other| other <= 2048 && other <= objects.saturating_mul(3) / 10)
}

/// The mode the open windows ask for.
fn wanted(in_world: bool, pano: bool, area_search: bool) -> InterestListMode {
    if in_world && (pano || area_search) {
        InterestListMode::Capture360
    } else {
        InterestListMode::Default
    }
}

/// `AURORA_AREA_SEARCH_360=0`: Area Search leaves the mode alone, to compare.
fn area_search_asks() -> bool {
    static ASKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKS.get_or_init(|| std::env::var("AURORA_AREA_SEARCH_360").as_deref() != Ok("0"))
}

/// The time a frame may spend on the network's messages, `usual` outside
/// the rush; `lag` is how long the message just applied had waited. Gaming
/// mode's longer budget (few frames a second) is never shortened.
fn eased(usual: Duration, rush: bool, lag: Duration) -> Duration {
    if rush && lag < RUSH_LAG && usual <= Duration::from_millis(8) {
        usual.min(RUSH_BUDGET)
    } else {
        usual
    }
}

impl InterestList {
    fn stalled(&mut self, current: Option<RegionHandle>, inserted: u64, now: Instant) -> bool {
        let Some(region) = current else {
            self.progress = None;
            return false;
        };
        if let Some((last, count, since)) = self.progress
            && last == region
            && count == inserted
        {
            return now.saturating_duration_since(since) >= NO_ADDITIONS;
        }
        self.progress = Some((region, inserted, now));
        false
    }

    fn scenery_hint(&mut self, current: Option<RegionHandle>, now: Instant) -> Option<(RegionHandle, bool)> {
        match (self.sparse, current) {
            (Some((last, sent)), Some(region)) if last == region && now.saturating_duration_since(sent) < Duration::from_secs(10) => None,
            (_, Some(region)) => {
                self.sparse = Some((region, now));
                Some((region, true))
            }
            (Some((region, _)), None) => {
                self.sparse = None;
                Some((region, false))
            }
            (None, None) => None,
        }
    }

    /// A window asks for everything around.
    pub(super) fn everything(&self) -> bool {
        self.mode == InterestListMode::Capture360
    }

    fn rush(&self, now: Instant) -> bool {
        let rush = |t: Option<Instant>| t.is_some_and(|t| now.saturating_duration_since(t) < RUSH);
        rush(self.searching) || rush(self.completing)
    }

    /// `covered`: a login or teleport screen hides the world, whose frames
    /// may be long and whose loading must not slow down.
    pub(super) fn event_budget(&self, usual: Duration, lag: Duration, covered: bool, now: Instant) -> Duration {
        eased(usual, !covered && self.rush(now), lag)
    }
}

impl App {
    /// Every frame: the mode the open windows ask for, told to the regions
    /// when it changes.
    pub(super) fn interest_list_frame(&mut self) {
        let in_world = self.in_world();
        let st = &self.scene.stats;
        let region = self
            .world
            .main_region
            .filter(|_| !self.demo && matches!(self.screen, Screen::World) && self.world.movement_complete && self.tp_overlay.is_none());
        let now = Instant::now();
        let stalled = self.interest_list.stalled(region, self.world.objects.insertion_count(), now);
        let sparse = region.filter(|_| stalled && sparse_scene(st.objects, st.anchored, st.avatars.total, st.sync_backlog));
        if (sparse.is_some() || self.interest_list.sparse.is_some())
            && let Some((handle, sparse)) = self.interest_list.scenery_hint(sparse, now)
        {
            self.send(NetCommand::ScenerySparse { handle, sparse });
        }
        let searching = in_world && self.panels.area_search && area_search_asks();
        if searching != self.interest_list.searching.is_some() {
            self.interest_list.searching = searching.then(Instant::now);
        }
        let regions = self.worn_complete.regions();
        if regions != self.interest_list.regions {
            self.interest_list.completing = (!regions.is_empty()).then(Instant::now);
            self.interest_list.regions.clone_from(&regions);
            self.send(NetCommand::SetInterestListRegions(regions));
        }
        let mode = wanted(in_world, self.pano_open(), searching);
        if mode != self.interest_list.mode {
            self.interest_list.mode = mode;
            log::info!(
                "interest list mode {} asked of the regions (360° photo {}, area search {searching})",
                mode.as_str(),
                self.pano_open()
            );
            self.send(NetCommand::SetInterestListMode(mode));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sparse_scene_requires_a_large_settled_crowd_and_limited_scenery() {
        assert!(sparse_scene(11185, 10699, 45, 0));
        assert!(sparse_scene(6030, 5422, 21, 0));
        assert!(sparse_scene(7143, 5117, 22, 0));
        assert!(!sparse_scene(7143, 4999, 22, 0));
        assert!(!sparse_scene(11822, 9700, 45, 0));
        assert!(!sparse_scene(11185, 10699, 45, 512));
        assert!(!sparse_scene(11185, 10699, 2, 0));
        assert!(!sparse_scene(4096, 4095, 50, 0));
        assert!(!sparse_scene(0, 10000, 50, 0));
        assert!(!sparse_scene(6000, 4096, 45, 0));
    }

    #[test]
    fn insertion_progress_precedes_the_scene_hint_and_restarts_on_arrival() {
        let mut list = InterestList::default();
        let at = Instant::now();
        let quiet = at + NO_ADDITIONS;
        assert!(!list.stalled(Some(1), 7143, at));
        assert!(!list.stalled(Some(1), 7143, quiet - Duration::from_millis(1)));
        assert!(list.stalled(Some(1), 7143, quiet));
        assert!(!list.stalled(Some(1), 7144, quiet));
        assert!(!list.stalled(Some(2), 7144, quiet + NO_ADDITIONS));
        assert!(!list.stalled(None, 7144, quiet + NO_ADDITIONS));
        assert!(!list.stalled(Some(2), 7144, quiet + 2 * NO_ADDITIONS));
    }

    #[test]
    fn sparse_hints_expire_and_clear_once_on_departure_or_recovery() {
        let now = Instant::now();
        let mut list = InterestList::default();
        assert_eq!(list.scenery_hint(None, now), None);
        assert_eq!(list.scenery_hint(Some(1), now), Some((1, true)));
        assert_eq!(list.scenery_hint(Some(1), now + Duration::from_secs(9)), None);
        assert_eq!(list.scenery_hint(Some(1), now + Duration::from_secs(10)), Some((1, true)));
        let later = now + Duration::from_secs(11);
        assert_eq!(list.scenery_hint(Some(2), later), Some((2, true)));
        assert_eq!(list.scenery_hint(None, later), Some((2, false)));
        assert_eq!(list.scenery_hint(None, later), None);
    }

    #[test]
    fn closing_one_window_leaves_the_mode_to_the_other() {
        use InterestListMode::{Capture360, Default};
        assert_eq!(wanted(true, false, false), Default);
        assert_eq!(wanted(true, true, false), Capture360);
        assert_eq!(wanted(true, false, true), Capture360);
        assert_eq!(wanted(true, true, true), Capture360);
        assert_eq!(wanted(false, true, true), Default, "nothing is asked of a region we left");
    }

    #[test]
    fn the_rush_is_eased_until_messages_wait() {
        let ms = Duration::from_millis;
        assert_eq!(eased(ms(8), true, ms(0)), RUSH_BUDGET);
        assert_eq!(eased(ms(8), true, RUSH_LAG), ms(8), "a late queue gets the usual budget");
        assert_eq!(eased(ms(8), false, ms(0)), ms(8));
        assert_eq!(eased(ms(60), true, ms(0)), ms(60), "gaming mode keeps its own");
    }

    #[test]
    fn the_rush_ends_by_itself_and_the_photo_starts_none() {
        let t = Instant::now();
        let list = InterestList {
            mode: InterestListMode::Capture360,
            searching: Some(t),
            ..Default::default()
        };
        assert!(list.rush(t) && list.rush(t + RUSH - Duration::from_millis(1)));
        assert!(!list.rush(t + RUSH));
        let ms = Duration::from_millis;
        assert_eq!(list.event_budget(ms(8), ms(0), false, t), RUSH_BUDGET);
        assert_eq!(list.event_budget(ms(8), ms(0), true, t), ms(8), "behind a loading screen");
        let photo = InterestList {
            mode: InterestListMode::Capture360,
            ..Default::default()
        };
        assert!(!photo.rush(t));
        let completing = InterestList {
            completing: Some(t),
            ..Default::default()
        };
        assert!(completing.rush(t) && !completing.rush(t + RUSH) && !completing.everything());
    }
}

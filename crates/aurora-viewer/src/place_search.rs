// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcommon/indra_constants.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfloaterworldmap.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llworldmapview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed here
// under GPL-3.0-or-later.
// Ported from MCD Next (MCDSLCore/include/mcdsl/place_search.h,
// MCDSLCore/src/place_search.cpp, MCDSLCore/src/destinations.cpp,
// tests/test_place_search.cpp, tests/test_destinations.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! One place search over every source the viewer knows: the places visited
//! lately (the saved teleport history and this session's back / forward
//! list, one entry per place), the landmarks, the region names of the world
//! map and the Destination Guide. The location field's suggestions (Aurora
//! style), the quick place search (Ctrl+J) and Discover show the same hits,
//! in sections in that order, with the region named exactly like the text
//! above them all. Matching is `fuzzy` (typos, word starts, any order).
//! Port of MCD Next's `mcdsl::psearch` (search, score, boost, recentPlaces,
//! isDirectLocation) and of `dest::match`.
//!
//! Firestorm keeps these apart: the location field (LLLocationInputCtrl)
//! lists the teleport history and the landmarks by substring, the world map
//! asks region names (MapNameRequest), search asks the directory; none of
//! them ranks across them. The Legacy style keeps that field as it is
//! (`ui/bars/location_suggest.rs`).
//!
//! The candidates are made once when a source changes (`Index`), with their
//! texts folded; a keystroke only matches them (a few hundred places).

pub mod fuzzy;
pub mod planet;
pub mod regions;
#[cfg(test)]
mod tests;
pub mod themes;

use crate::world::tphistory::{HistoryItem, TpEntry};
use aurora_net::RegionHandle;
use fuzzy::{Field, Outcome, Query, Text};
use glam::{DVec3, Vec3};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The sections, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Recent,
    Saved,
    Region,
    Destination,
}

pub const SOURCES: [Source; 4] = [Source::Recent, Source::Saved, Source::Region, Source::Destination];

/// Where a hit goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A place of the saved teleport history.
    History(HistoryItem),
    /// A place of this session's back / forward list.
    Session {
        region: String,
        handle: RegionHandle,
        position: Vec3,
    },
    /// TeleportLandmarkRequest with the landmark's asset.
    Landmark(Uuid),
    /// A region by name, its centre (as a region name typed in the field).
    Region(String),
    /// A place of the Destination Guide: its teleport link's region and
    /// position, and its slug (Discover opens it).
    Guide { region: String, pos: Vec3, slug: String },
}

/// One place that may be found.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub source: Source,
    /// What its row shows first (a place's title, a region, a destination).
    pub name: String,
    /// Its region (searched too; a region exactly like the text goes first).
    pub region: String,
    /// Further words that match more weakly (a destination's categories).
    pub extra: String,
    /// A destination's text, matched without typos.
    pub description: String,
    /// People there now (None unknown).
    pub population: Option<u32>,
    /// How often the agent was there.
    pub visits: u32,
    /// 0 = the newest recent place.
    pub recency: Option<usize>,
    /// SIM_ACCESS_* when known.
    pub rating: Option<u8>,
    /// A destination's card picture.
    pub picture: Option<String>,
    pub target: Target,
    texts: Texts,
}

#[derive(Debug, Clone, Default)]
struct Texts {
    name: Text,
    region: Text,
    extra: Text,
    description: Text,
}

impl Candidate {
    pub fn new(source: Source, name: impl Into<String>, region: impl Into<String>, target: Target) -> Candidate {
        Candidate {
            source,
            name: name.into(),
            region: region.into(),
            extra: String::new(),
            description: String::new(),
            population: None,
            visits: 0,
            recency: None,
            rating: None,
            picture: None,
            target,
            texts: Texts::default(),
        }
    }

    /// Folds its texts: call once its fields are set.
    pub fn prepared(mut self) -> Candidate {
        self.texts = Texts {
            name: Text::new(&self.name),
            region: Text::new(&self.region),
            extra: Text::new(&self.extra),
            description: Text::new(&self.description),
        };
        self
    }

    fn prepare_if_needed(&mut self) {
        if self.texts.name.words.is_empty() && !self.name.trim().is_empty() {
            *self = self.clone().prepared();
        }
    }
}

/// A destination's fields (MCD's dest::match): the name 100 %, the region
/// 90 %, the categories 60 %, the text 20 % (no typos in the text: too many
/// false hits in long descriptions).
pub fn match_destination(q: &Query, name: &Text, region: &Text, categories: &Text, text: &Text) -> Outcome {
    fuzzy::match_fields(
        q,
        &[
            Field::new(name, 100, true),
            Field::new(region, 90, true),
            Field::new(categories, 60, true),
            Field::new(text, 20, false),
        ],
    )
}

/// The most a place gains for being recent, visited often or busy: a word
/// start stays above a typo.
pub const MAX_BOOST: i32 = 25;

/// Places visited lately and often, and busy places, a little higher.
pub fn boost(c: &Candidate) -> i32 {
    let mut b = 0i32;
    if let Some(r) = c.recency {
        b += (12 - 2 * r.min(6) as i32).max(0);
    }
    if c.visits > 1 {
        b += (2 * (c.visits as i32 - 1)).min(8);
    }
    if let Some(p) = c.population
        && p > 0
    {
        b += ((2.0 * (1.0 + p as f64).log2()) as i32).min(10);
    }
    b.min(MAX_BOOST)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hit {
    /// Into the candidates.
    pub index: usize,
    pub score: i32,
    /// Every word matched (partial hits come after the full ones of their
    /// section).
    pub full: bool,
    /// The text is exactly this candidate's region.
    pub exact_region: bool,
}

/// None = no match.
pub fn score(q: &Query, c: &Candidate) -> Option<Hit> {
    let t = &c.texts;
    let r = if c.source == Source::Destination {
        match_destination(q, &t.name, &t.region, &t.extra, &t.description)
    } else {
        let mut fields = vec![Field::new(&t.name, 100, true)];
        if !t.region.folded.is_empty() && t.region.folded != t.name.folded {
            fields.push(Field::new(&t.region, 90, true));
        }
        if !t.extra.folded.is_empty() {
            fields.push(Field::new(&t.extra, 50, true));
        }
        fuzzy::match_fields(q, &fields)
    };
    if !r.found() {
        return None;
    }
    Some(Hit {
        index: 0,
        score: r.score + boost(c),
        full: r.full,
        exact_region: !q.is_empty() && !t.region.folded.is_empty() && t.region.folded == q.folded,
    })
}

/// The most hits shown per section.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub recent: usize,
    pub saved: usize,
    pub region: usize,
    pub destination: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            recent: 4,
            saved: 3,
            region: 4,
            destination: 6,
        }
    }
}

impl Limits {
    pub fn of(&self, s: Source) -> usize {
        match s {
            Source::Recent => self.recent,
            Source::Saved => self.saved,
            Source::Region => self.region,
            Source::Destination => self.destination,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Results {
    /// By section, best first in each.
    pub hits: Vec<Hit>,
    /// The hit shown above all ("Teleport to London"): the region named like
    /// the text, else a recent or saved place or a destination in it.
    pub top: Option<usize>,
}

impl Results {
    #[cfg(test)]
    pub fn count(&self, s: Source, all: &[Candidate]) -> usize {
        self.hits.iter().filter(|h| all.get(h.index).is_some_and(|c| c.source == s)).count()
    }

    pub fn of(&self, s: Source, all: &[Candidate]) -> impl Iterator<Item = (usize, &Hit)> {
        self.hits
            .iter()
            .enumerate()
            .filter(move |(_, h)| all.get(h.index).is_some_and(|c| c.source == s))
    }
}

/// The search. An empty text lists the recent places and the landmarks
/// (recent first) and nothing else.
pub fn search(all: &[Candidate], text: &str, limits: &Limits) -> Results {
    let q = Query::smart(text);
    let mut out = Results::default();
    for s in SOURCES {
        if q.is_empty() && !matches!(s, Source::Recent | Source::Saved) {
            continue;
        }
        let mut v: Vec<Hit> = all
            .iter()
            .enumerate()
            .filter(|(_, c)| c.source == s)
            .filter_map(|(i, c)| score(&q, c).map(|h| Hit { index: i, ..h }))
            .collect();
        // an empty text keeps the order of the source (the newest first)
        if !q.is_empty() {
            v.sort_by(|a, b| b.full.cmp(&a.full).then(b.score.cmp(&a.score)));
        }
        v.truncate(limits.of(s));
        out.hits.extend(v);
    }
    for s in [Source::Region, Source::Recent, Source::Saved, Source::Destination] {
        out.top = out.hits.iter().position(|h| h.exact_region && all[h.index].source == s);
        if out.top.is_some() {
            break;
        }
    }
    out
}

/// A place visited lately.
#[derive(Debug, Clone, PartialEq)]
pub struct RecentPlace {
    /// The parcel, else the region.
    pub title: String,
    pub region: String,
    pub global: DVec3,
    /// Seconds since the epoch (None: only in this session's list).
    pub time: Option<f64>,
    /// Entries of this region in the history or the session's list.
    pub visits: u32,
    pub target: Target,
}

/// "Parcel, Region" → ("Parcel", "Region"); a title without a comma is the
/// region.
pub fn split_title(title: &str) -> (&str, &str) {
    match title.rsplit_once(", ") {
        Some((parcel, region)) => (parcel, region),
        None => (title, title),
    }
}

fn same_region(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The saved teleport history (oldest first, as kept) and this session's
/// back / forward list (oldest first) as one list, newest first: the history,
/// then the places of the session that it does not have; the same place
/// (same region and closer than 32 m, or the same title) once.
pub fn recent_places(history: &[HistoryItem], session: &[TpEntry], max: usize) -> Vec<RecentPlace> {
    let mut out: Vec<RecentPlace> = Vec::new();
    let known = |out: &[RecentPlace], region: &str, title: &str, global: DVec3| {
        out.iter().any(|p| {
            same_region(&p.region, region)
                && ((p.global.x - global.x).powi(2) + (p.global.y - global.y).powi(2) < 32.0 * 32.0
                    || (!title.is_empty() && p.title == title))
        })
    };
    for item in history.iter().rev() {
        let (parcel, region) = split_title(&item.title);
        if region.trim().is_empty() {
            continue;
        }
        let title = if parcel.trim().is_empty() { region } else { parcel };
        if known(&out, region, title, item.global) {
            continue;
        }
        out.push(RecentPlace {
            title: title.to_owned(),
            region: region.to_owned(),
            global: item.global,
            time: Some(item.date),
            visits: 1,
            target: Target::History(item.clone()),
        });
    }
    for e in session.iter().rev() {
        // an arrival under RLVa @showloc keeps no place: it leads nowhere
        // and is no place to offer (LLTeleportHistoryItem with a zero
        // global position, LLTeleportHistory::updateCurrentLocation)
        if e.region.trim().is_empty() || e.is_hidden() {
            continue;
        }
        let (ox, oy) = aurora_net::handle_to_origin(e.handle);
        let global = DVec3::new(
            ox as f64 + e.position.x as f64,
            oy as f64 + e.position.y as f64,
            e.position.z as f64,
        );
        if known(&out, &e.region, "", global) {
            continue;
        }
        let title = if e.parcel.trim().is_empty() {
            e.region.clone()
        } else {
            e.parcel.clone()
        };
        out.push(RecentPlace {
            title,
            region: e.region.clone(),
            global,
            time: None,
            visits: 1,
            target: Target::Session {
                region: e.region.clone(),
                handle: e.handle,
                position: e.position,
            },
        });
    }
    for p in &mut out {
        let in_history = history.iter().filter(|h| same_region(split_title(&h.title).1, &p.region)).count();
        let in_session = session.iter().filter(|e| same_region(&e.region, &p.region)).count();
        p.visits = in_history.max(in_session).max(1) as u32;
    }
    out.truncate(max);
    out
}

/// The name a region lookup sends for a text typed in a place search, as
/// the world map's search does (LLFloaterWorldMap::onLocationCommit):
/// trimmed and lowercased, "#" added to a name shorter than three letters
/// (the server's prefix search needs it). None for an empty text, a SLURL
/// or coordinates, or what cannot be a region name (longer than the 35
/// characters a region name may have, or holding a '/').
pub fn map_search_name(text: &str) -> Option<String> {
    let t = text.trim();
    if !could_be_region(t) {
        return None;
    }
    let mut name = t.to_lowercase();
    if name.chars().count() < 3 {
        name.push('#');
    }
    Some(name)
}

/// Whether a text could be (the start of) a region name.
pub fn could_be_region(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && t.chars().count() <= MAX_REGION_NAME && !t.contains('/') && !is_direct_location(t)
}

/// The longest region name the grid accepts (LLRegionNameValidator: 35).
const MAX_REGION_NAME: usize = 35;

/// True when the text is a place to go to as it is: a SLURL or
/// `secondlife://` link, "Region/x/y/z", "Region (x, y, z)", "Region, x, y,
/// z", "Region x y z" or "x, y, z" alone. A plain name (a region or anything
/// else) is searched.
pub fn is_direct_location(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let l = t.to_lowercase();
    if l.contains("://") || l.starts_with("secondlife:") || l.contains("maps.secondlife.com/") || l.contains("slurl.com/") {
        return true;
    }
    let nums =
        |parts: &[&str]| parts.len() >= 2 && parts.len() <= 3 && parts.iter().all(|p| p.trim().parse::<f32>().is_ok_and(f32::is_finite));
    // "x, y, z" or "<x, y, z>"
    let bare = t.trim_start_matches('<').trim_end_matches('>');
    let parts: Vec<&str> = bare.split(',').collect();
    if parts.len() == 3 && nums(&parts) {
        return true;
    }
    // "Region/x/y/z"
    if let Some((region, rest)) = t.split_once('/') {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if !region.trim().is_empty() && nums(&parts) {
            return true;
        }
    }
    // "Region (x, y, z)"
    if let (Some(open), Some(close)) = (t.rfind('('), t.rfind(')'))
        && open < close
    {
        let parts: Vec<&str> = t[open + 1..close].split(',').collect();
        if !t[..open].trim().is_empty() && nums(&parts) {
            return true;
        }
    }
    // "Region, x, y, z"
    let parts: Vec<&str> = t.split(',').collect();
    if parts.len() >= 3 && !parts[0].trim().is_empty() && nums(&parts[1..parts.len().min(4)]) {
        return true;
    }
    // "Region x y z"
    let words: Vec<&str> = t.split_whitespace().collect();
    words.len() >= 4 && nums(&words[words.len() - 3..])
}

/// What the index is made of.
pub struct Sources<'a> {
    /// The saved teleport history, oldest first.
    pub history: &'a [HistoryItem],
    /// This session's back / forward list, oldest first.
    pub session: &'a [TpEntry],
    pub landmarks: &'a [crate::world::landmarks::Named],
    /// The regions the world map knows: name, SIM_ACCESS_*, people there.
    pub regions: Vec<(String, u8, Option<u32>)>,
    pub guide: &'a [crate::destination_guide::Category],
    /// A destination or region rated above the account's access is left
    /// out (LLAgentAccess::canAccessMature / canAccessAdult).
    pub access: aurora_net::search::AgentAccess,
}

/// The recent places kept as candidates.
const MAX_RECENT: usize = 30;

/// Whether a rating may be offered: Moderate and Adult only within the
/// account's access and the maturity it prefers (LLAgentAccess::
/// canAccessMature / canAccessAdult, preference included). An unknown
/// rating (SIM_ACCESS_MIN, 0) counts as General, as LLSimInfo::isPG does.
fn allowed(access: aurora_net::search::AgentAccess, rating: u8) -> bool {
    match rating {
        42 => access.can_access_adult(),
        21 => access.can_access_mature(),
        _ => true,
    }
}

/// A region the map knows that is no place to go: down (SIM_ACCESS_DOWN,
/// which the Legacy Viewer's map neither tracks nor teleports to,
/// LLFloaterWorldMap::trackLocation, LLWorldMapView::handleDoubleClick) or
/// the "no such region" terminator of a name search (255).
fn unreachable(access: u8) -> bool {
    access == SIM_ACCESS_DOWN || access == 255
}

/// SIM_ACCESS_DOWN (indra_constants.h).
const SIM_ACCESS_DOWN: u8 = 254;

/// Every candidate of `s`.
pub fn candidates(s: &Sources) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (i, r) in recent_places(s.history, s.session, MAX_RECENT).into_iter().enumerate() {
        let mut c = Candidate::new(Source::Recent, r.title, r.region, r.target);
        c.recency = Some(i);
        c.visits = r.visits;
        out.push(c.prepared());
    }
    for lm in s.landmarks {
        out.push(Candidate::new(Source::Saved, lm.name.clone(), String::new(), Target::Landmark(lm.asset)).prepared());
    }
    let mut seen = std::collections::HashSet::new();
    for (name, rating, people) in &s.regions {
        if name.trim().is_empty() || unreachable(*rating) || !allowed(s.access, *rating) || !seen.insert(name.to_lowercase()) {
            continue;
        }
        let mut c = Candidate::new(Source::Region, name.clone(), name.clone(), Target::Region(name.clone()));
        c.rating = Some(*rating);
        c.population = *people;
        out.push(c.prepared());
    }
    // each place of the guide once, with the names of every category that
    // lists it (What's Hot Now is no category of its own)
    let mut listed: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for cat in s.guide.iter().filter(|c| c.key != crate::destination_guide::HOT) {
        for p in &cat.places {
            let names = listed.entry(p.slug.as_str()).or_default();
            names.push_str(&cat.name);
            names.push(' ');
        }
    }
    let mut seen = std::collections::HashSet::new();
    for p in s.guide.iter().flat_map(|c| c.places.iter()) {
        if !allowed(s.access, p.rating) || !seen.insert(p.slug.as_str()) {
            continue;
        }
        let mut c = Candidate::new(
            Source::Destination,
            p.name.clone(),
            p.region.clone(),
            Target::Guide {
                region: p.region.clone(),
                pos: p.pos,
                slug: p.slug.clone(),
            },
        );
        c.extra = listed.get(p.slug.as_str()).cloned().unwrap_or_default();
        c.description = p.description.clone();
        c.population = Some(p.population);
        c.rating = Some(p.rating);
        c.picture = p.card.clone();
        out.push(c.prepared());
    }
    out
}

/// Every candidate of the viewer, made again when a source changes.
#[derive(Debug, Clone, Default)]
pub struct Index {
    pub candidates: Vec<Candidate>,
    /// Bumped on each rebuild: the UI's caches of results follow it.
    pub revision: u64,
}

impl Index {
    pub fn new(mut candidates: Vec<Candidate>, revision: u64) -> Index {
        for c in &mut candidates {
            c.prepare_if_needed();
        }
        Index { candidates, revision }
    }

    pub fn search(&self, text: &str, limits: &Limits) -> Results {
        search(&self.candidates, text, limits)
    }
}

/// The app's index, and what it was last made from.
#[derive(Default)]
pub struct Latest {
    pub index: Arc<Index>,
    /// A hash of its sources other than the regions.
    sources: u64,
    /// The map's `regions_stamp`.
    regions: (u64, usize, usize),
    made: Option<Instant>,
}

impl Latest {
    /// The map's answers alone make the index again at most this often: they
    /// come several a second while regions are looked up, and it holds every
    /// region the map knows.
    const REGIONS_EVERY: Duration = Duration::from_secs(1);

    /// Whether the index has to be made again.
    pub fn stale(&self, sources: u64, regions: (u64, usize, usize), now: Instant) -> bool {
        let rested = |t: Instant| now.saturating_duration_since(t) >= Self::REGIONS_EVERY;
        self.made.is_none() || self.sources != sources || (self.regions != regions && self.made.is_none_or(rested))
    }

    pub fn put(&mut self, candidates: Vec<Candidate>, sources: u64, regions: (u64, usize, usize), now: Instant) {
        *self = Latest {
            index: Arc::new(Index::new(candidates, self.index.revision + 1)),
            sources,
            regions,
            made: Some(now),
        };
    }
}

/// A place of a list shown on the world map ("Show on map" above the
/// Destinations' list): its name and global position, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct MapMark {
    pub name: String,
    pub x: f64,
    pub y: f64,
}

/// The places of a list shown on the world map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapMarks {
    /// Those whose region is known.
    pub places: Vec<MapMark>,
    /// Others are being looked up.
    pub coming: bool,
}

fn marks_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_map_marks")
}

fn fit_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_map_fit")
}

/// Marks a list's places on the world map, until the map closes.
pub fn publish_map_marks(ctx: &egui::Context, marks: MapMarks) {
    ctx.data_mut(|d| d.insert_temp(marks_id(), Arc::new(marks)));
}

/// The places marked on the world map; None: no list is shown there.
pub fn map_marks(ctx: &egui::Context) -> Option<Arc<MapMarks>> {
    ctx.data(|d| d.get_temp(marks_id()))
}

/// The world map closed: the marks go with it.
pub fn clear_map_marks(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<Arc<MapMarks>>(marks_id());
        d.remove::<bool>(fit_id());
    });
}

/// Asks the world map for a view that holds every mark, those still to come
/// included.
pub fn fit_map_marks(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(fit_id(), true));
}

/// Whether that view was asked for since the last call.
pub fn take_map_fit(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp(fit_id())).unwrap_or(false)
}

fn index_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_index")
}

/// The app's index for this frame's windows.
pub fn publish(ctx: &egui::Context, index: Arc<Index>) {
    ctx.data_mut(|d| d.insert_temp(index_id(), index));
}

pub fn index(ctx: &egui::Context) -> Arc<Index> {
    ctx.data(|d| d.get_temp::<Arc<Index>>(index_id())).unwrap_or_default()
}

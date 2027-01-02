// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llavataractions.cpp,
//   newview/llavataractions.h, newview/llcallingcard.cpp,
//   newview/llfloaterlandholdings.cpp, newview/llfloaterlandholdings.h,
//   newview/llfloaterworldmap.cpp, newview/llfloaterworldmap.h,
//   newview/llpanellandmarks.cpp, newview/llpanelplaces.cpp,
//   newview/llpanelplaces.h, newview/lltracker.cpp, newview/lltracker.h,
//   newview/llurldispatcher.cpp, newview/llurldispatcher.h,
//   newview/llviewermessage.cpp, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llviewerparceloverlay.cpp,
//   newview/llviewerparceloverlay.h, newview/llvoavatar.cpp,
//   newview/llvoavatar.h, newview/llworldmap.cpp, newview/llworldmap.h,
//   newview/llworldmapmessage.cpp, newview/llworldmapmessage.h,
//   newview/llworldmapview.cpp, newview/llworldmapview.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Tonya Souther (FS:TS, teleport offset to avatars) and
//     Kitty Barnett (RLVa:KB, @showloc and @tploc on the map)
//   newview/fsradar.cpp
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! World map data (LLWorldMap / LLWorldMapMessage): regions known by grid
//! position, map items (hubs, people, land for sale, events), the tracked
//! location (LLTracker), the friend the map follows (LLAvatarTracker) and
//! the parcel overlays used for the mini-map's property lines
//! (LLViewerParcelOverlay).
//!
//! Ported from Firestorm's llworldmap.cpp / llworldmapmessage.cpp /
//! llcallingcard.cpp (originally LGPL 2.1, Linden Research, Inc.).

use aurora_net::{MapBlock, MapItem, NetCommand, RegionHandle, map_item};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// LLWorldMap: regions are asked by blocks of 16 x 16 (Firestorm MAP_BLOCK_SIZE).
const MAP_BLOCK_SIZE: u32 = 16;
/// MAP_MAX_SIZE / MAP_BLOCK_SIZE.
const MAP_BLOCK_RES: u32 = 1024;
/// Regions of one MapBlockRequest at most (MAX_REQUEST_REGIONS, "Server side
/// enforced limit", LLWorldMap::updateRegions).
const MAX_REQUEST_REGIONS: u32 = 64;
/// The requests a block takes: strips of 16 x 4 regions, the southern first.
const STRIPS: usize = (MAP_BLOCK_SIZE * MAP_BLOCK_SIZE / MAX_REQUEST_REGIONS) as usize;
const STRIP_HEIGHT: u32 = MAP_BLOCK_SIZE / STRIPS as u32;
/// The far terrain's blocks: one at most this often, each once an hour but for
/// the retries (`AROUND_RETRY`). Far under what the open map asks (every block
/// in view, each minute).
const AROUND_EVERY: Duration = Duration::from_secs(1);
const AROUND_UPDATE: Duration = Duration::from_secs(3600);
/// A strip no region came back for is asked again after the first of these,
/// then after the second, then waits for the hourly refresh: open sea has no
/// region to answer with, and looks the same as a request that was lost.
const AROUND_RETRY: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(30)];
/// A block is asked again after this long (BLOCK_UPDATE_TIMER).
const BLOCK_UPDATE: Duration = Duration::from_secs(60);
/// Agent counts of a region are refreshed this often (AGENTS_UPDATE_TIMER).
const AGENTS_UPDATE: Duration = Duration::from_secs(60);
/// Grid-wide items (hubs, land for sale, events) are reloaded after this long
/// (REQUEST_ITEMS_TIMER).
const ITEMS_UPDATE: Duration = Duration::from_secs(600);
/// A followed friend is asked again this often (FIND_FREQUENCY: each
/// FindAgent is a database query of the grid).
pub const FIND_AGENT_EVERY: Duration = Duration::from_millis(29_700);
/// FSTeleportToOffsetVertical: "Teleport To" lands this far above the
/// avatar (FSTeleportToOffsetLateral, 0 by default, moves nothing).
const TELEPORT_TO_ABOVE: f32 = 2.0;

pub const SIM_ACCESS_PG: u8 = 13;
pub const SIM_ACCESS_MATURE: u8 = 21;
pub const SIM_ACCESS_ADULT: u8 = 42;
pub const SIM_ACCESS_DOWN: u8 = 254;
/// Non-existent slot (MapBlockReply with MAP_SIM_RETURN_NULL_SIMS).
pub const SIM_ACCESS_NONE: u8 = 255;

/// REGION_FLAGS_SANDBOX / REGION_FLAGS_ALLOW_DAMAGE (LLSimInfo tooltip).
const REGION_FLAGS_SANDBOX: u32 = 1 << 8;
const REGION_FLAGS_ALLOW_DAMAGE: u32 = 1 << 0;

#[derive(Debug, Clone)]
pub struct SimInfo {
    pub name: String,
    pub access: u8,
    pub flags: u32,
    /// Land-for-sale overlay (MapImageID), not drawn yet.
    #[allow(dead_code)]
    pub image: Uuid,
    /// Size in meters (variable regions).
    pub size_x: u32,
    pub size_y: u32,
}

impl SimInfo {
    pub fn is_down(&self) -> bool {
        self.access == SIM_ACCESS_DOWN
    }

    /// LLSimInfo::getAccessString, Firestorm wording in French.
    pub fn access_label(&self) -> &'static str {
        access_label(self.access)
    }

    /// "Sandbox", "Unsecured" (LLWorldMapView tooltip flags).
    pub fn flag_labels(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.flags & REGION_FLAGS_SANDBOX != 0 {
            v.push(aurora_i18n::tr!("world-worldmap-sandbox"));
        }
        if self.flags & REGION_FLAGS_ALLOW_DAMAGE != 0 {
            v.push(aurora_i18n::tr!("world-worldmap-unsecured"));
        }
        v
    }
}

pub fn access_label(access: u8) -> &'static str {
    match access {
        0..=SIM_ACCESS_PG => aurora_i18n::tr!("common-general"),
        SIM_ACCESS_MATURE => aurora_i18n::tr!("common-moderate"),
        SIM_ACCESS_ADULT => aurora_i18n::tr!("common-adult"),
        SIM_ACCESS_DOWN => aurora_i18n::tr!("common-offline"),
        _ => aurora_i18n::tr!("common-unknown"),
    }
}

/// The tracked location (LLTracker TRACKING_LOCATION).
#[derive(Debug, Clone)]
pub struct Track {
    /// Global position (meters).
    pub x: f64,
    pub y: f64,
    pub z: f32,
    pub label: String,
    pub tooltip: String,
    /// The region at that spot is not known yet (asked with
    /// MAP_SIM_RETURN_NULL_SIMS); teleport on arrival when `teleport`.
    pub pending: bool,
    pub teleport: bool,
    /// No region there, or it is down.
    pub invalid: bool,
}

/// The parcel of the tracked spot (LLFloaterWorldMap::requestParcelInfo):
/// RemoteParcelRequest for the point, then ParcelInfoRequest for its id,
/// once per spot as Firestorm (mRequestedGlobalPos).
#[derive(Debug, Clone, PartialEq)]
pub struct TrackParcel {
    pub x: f64,
    pub y: f64,
    handle: RegionHandle,
    position: glam::Vec3,
    /// The parcel's id once RemoteParcelRequest answered.
    pub id: Option<Uuid>,
}

/// The friend the map follows (LLAvatarTracker's LLTrackingData,
/// TRACKING_AVATAR): asked with FindAgent, the tracked location follows
/// their answers.
#[derive(Debug, Clone)]
pub struct AvatarTrack {
    pub id: Uuid,
    pub name: String,
    /// Answered at least once: `WorldMap::track` points at them.
    pub found: bool,
    /// FindAgent supplies X/Y only; never present a ground fallback as the
    /// friend's measured altitude.
    pub altitude_known: bool,
    /// An explicit edit of Z on the map, scoped to this friend.
    altitude_override: Option<f32>,
    asked: Instant,
    /// One explicit remote teleport, consumed by the first matching reply.
    teleport: Option<Instant>,
}

/// Where an avatar around us is, in render space.
#[derive(Clone, Copy)]
struct AvatarPlace {
    position: glam::Vec3,
    /// A coarse location at 0 or 1020 m has no height (`radar::coarse_in`).
    height_known: bool,
    /// In our own region.
    ours: bool,
}

impl super::World {
    /// Loaded or coarse avatar position in render space. Remote friends
    /// require FindAgent instead; map rights alone cannot enable a camera zoom.
    pub fn avatar_map_position(&self, id: Uuid) -> Option<glam::Vec3> {
        self.avatar_place(id).map(|place| place.position)
    }

    /// `avatar_map_position`, with what a teleport to the avatar needs.
    fn avatar_place(&self, id: Uuid) -> Option<AvatarPlace> {
        // a seated avatar's position is relative to its seat: resolve the
        // chain, as LLVOAvatar::getPositionGlobal does, or a radar Teleport
        // To lands near the region's corner, or in the tile next to it
        if let Some(o) = self.objects.index_of_uuid(&id).and_then(|i| self.objects.get(i))
            && let Some(position) = super::radar::native_position(self, o)
        {
            return Some(AvatarPlace {
                position,
                height_known: true,
                ours: Some(o.key.region) == self.main_region,
            });
        }
        self.coarse.iter().find_map(|(h, list)| {
            let p = *list.iter().find(|(i, _)| *i == id).map(|(_, p)| p)?;
            Some(AvatarPlace {
                position: self.region_offset(*h)? + p,
                height_known: p.z != 0.0 && p.z != 1020.0,
                ours: Some(*h) == self.main_region,
            })
        })
    }

    pub fn can_locate_avatar(&self, id: Uuid) -> bool {
        self.avatar_map_position(id).is_some() || self.social.can_map_friend(id)
    }

    /// LLAvatarActions::showOnMap uses LLFloaterWorldMap::trackAvatar for
    /// remote friends. Extend the nearby radar's Teleport To through that
    /// same lookup when the friend explicitly grants us location rights.
    pub fn locate_avatar(&mut self, id: Uuid, teleport: bool) -> bool {
        self.locate_avatar_from(id, teleport, None)
    }

    /// `locate_avatar`, with where the radar has the avatar when it knows
    /// its height (`radar`: the bridge's, for a coarse location that has
    /// none). A teleport to an avatar around us follows
    /// FSRadar::teleportToAvatar (indra/newview/fsradar.cpp, originally
    /// LGPL 2.1): it lands FSTeleportToOffsetVertical above the avatar,
    /// and one whose height nobody knows is refused (false, for
    /// TeleportToAvatarNotPossible), where it used to land on the ground
    /// under it, or at 1020 m, and say nothing. Our own extension stays:
    /// a friend who shows us where they are, in another region than ours,
    /// is joined there at the height the server gives.
    pub fn locate_avatar_from(&mut self, id: Uuid, teleport: bool, radar: Option<glam::Vec3>) -> bool {
        let can_map = self.social.can_map_friend(id);
        let place = self.avatar_place(id);
        let landing = place.and_then(|place| match place {
            _ if !teleport => Some(place.position),
            AvatarPlace { height_known: true, .. } => Some(place.position + glam::Vec3::Z * TELEPORT_TO_ABOVE),
            _ if radar.is_some() => radar.map(|at| at + glam::Vec3::Z * TELEPORT_TO_ABOVE),
            AvatarPlace { ours: false, .. } if can_map => Some(place.position),
            _ => None,
        });
        if can_map && !teleport {
            // LLAvatarActions::showOnMap (indra/newview/llavataractions.cpp)
            // tracks under the name of the cache, with no RLVa test
            let name = self.social.name_in(super::names::NameScope::Roster, &id);
            self.map.track_avatar(id, &name);
            self.map.focus_track = true;
        } else if let Some(p) = landing {
            let (ox, oy) = self.main_origin().unwrap_or((0, 0));
            self.map
                .track_location(ox as f64 + p.x as f64, oy as f64 + p.y as f64, p.z, teleport);
            if teleport && can_map {
                self.map.friend_teleport = Some(id);
            }
        } else if place.is_some() {
            // around us, at a height nobody knows
            return false;
        } else if can_map {
            // LLAvatarActions::showOnMap (indra/newview/llavataractions.cpp)
            // tracks under the name of the cache, with no RLVa test
            let name = self.social.name_in(super::names::NameScope::Roster, &id);
            self.map.teleport_to_avatar(id, &name);
        } else {
            return false;
        }
        true
    }

    /// LLAgent::teleportViaLocation (indra/newview/llagent.cpp): a point
    /// inside our current region uses its real handle and full local XY.
    /// Only remote destinations keep the map's 256-metre tile addressing.
    pub(crate) fn normalize_map_teleport(&self, command: &mut NetCommand) {
        let NetCommand::TeleportTo { handle, position, look_at } = command else {
            return;
        };
        let Some(main) = self.main_region else {
            return;
        };
        let Some(region) = self.regions.get(&main) else {
            return;
        };
        let (x, y) = aurora_net::handle_to_origin(*handle);
        let (ox, oy) = aurora_net::handle_to_origin(main);
        let local_x = f64::from(x) + f64::from(position.x) - f64::from(ox);
        let local_y = f64::from(y) + f64::from(position.y) - f64::from(oy);
        if !position.is_finite()
            || !look_at.is_finite()
            || local_x < 0.0
            || local_y < 0.0
            || local_x >= f64::from(region.heightmap.size_x)
            || local_y >= f64::from(region.heightmap.size_y)
        {
            return;
        }
        let offset = glam::Vec3::new((f64::from(x) - f64::from(ox)) as f32, (f64::from(y) - f64::from(oy)) as f32, 0.0);
        *handle = main;
        position.x = local_x as f32;
        position.y = local_y as f32;
        // Map teleports use position + X as the native look field: move it
        // into the same region frame without changing height or direction.
        *look_at += offset;
    }

    /// Recheck rights/presence before sending a delayed lookup or teleport:
    /// a menu may have been opened before the friend revoked permission.
    pub fn take_map_commands(&mut self) -> Vec<NetCommand> {
        let allowed = self.map.avatar.as_ref().is_none_or(|a| self.social.can_map_friend(a.id));
        if !allowed {
            self.map.clear_track();
        }
        let mut out = self.map.take_commands();
        if !allowed {
            out.retain(|c| {
                !matches!(
                    c,
                    NetCommand::FindAgent(_) | NetCommand::TrackAgent(_) | NetCommand::TeleportTo { .. }
                ) || matches!(c, NetCommand::TrackAgent(id) if id.is_nil())
            });
        }
        out
    }
}

/// Parcel the agent may not enter, near it (LLViewerParcelMgr collision
/// parcel): drawn as ban lines in the world and on the mini-map.
#[derive(Debug, Clone)]
pub struct Collision {
    pub handle: RegionHandle,
    /// 1 banned, 2 not in the group, 3 not on the access list (BA_*).
    pub kind: u8,
    /// The parcel sells passes (NoEntryPassLines).
    pub use_pass: bool,
    /// One bit per 4 m cell (x + y * cells per edge).
    pub bitmap: Vec<u8>,
    /// Last collision message (ShowBanLines "on proximity" shows 1 s).
    pub received: Instant,
}

impl Collision {
    pub fn cell(&self, x: u32, y: u32, per_edge: u32) -> bool {
        let i = (x + y * per_edge) as usize;
        self.bitmap.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0)
    }

    pub fn refusal(&self) -> Refusal {
        Refusal::of(self.kind, self.use_pass)
    }

    /// Where a mark for the whole parcel goes, in metres from the region's
    /// south-west corner: the middle of all its cells when that is on the
    /// parcel, the middle of its nearest cell otherwise (an L, a ring), so
    /// that the mark stands on the parcel whatever its shape. `None` for a
    /// parcel with no cell.
    pub fn anchor(&self, per_edge: u32) -> Option<(f32, f32)> {
        let cells = || {
            (0..per_edge)
                .flat_map(move |y| (0..per_edge).map(move |x| (x, y)))
                .filter(move |&(x, y)| self.cell(x, y, per_edge))
        };
        let (count, sum_x, sum_y) = cells().fold((0u64, 0u64, 0u64), |(n, sx, sy), (x, y)| {
            (n + 1, sx + u64::from(x), sy + u64::from(y))
        });
        if count == 0 {
            return None;
        }
        // (in cells, from the middle of the first one)
        let (mx, my) = (sum_x as f32 / count as f32, sum_y as f32 / count as f32);
        let on_parcel = self.cell((mx + 0.5) as u32, (my + 0.5) as u32, per_edge);
        let (x, y) = if on_parcel {
            (mx, my)
        } else {
            let away = |&(x, y): &(u32, u32)| (x as f32 - mx).powi(2) + (y as f32 - my).powi(2);
            let (x, y) = cells().min_by(|a, b| away(a).total_cmp(&away(b)))?;
            (x as f32, y as f32)
        };
        Some(((x + 0.5) * PARCEL_CELL_M, (y + 0.5) * PARCEL_CELL_M))
    }
}

/// The side of a cell of the parcel bitmaps (PARCEL_GRID_STEP_METERS).
const PARCEL_CELL_M: f32 = 4.0;

/// Why the collision parcel refuses the agent
/// (LLViewerParcelMgr::mCollisionBanned, BA_*). Firestorm tells two cases
/// apart on the wall (renderCollisionSegments: the pass image when the
/// parcel sells passes and the agent is only missing from its access list,
/// the blocked image for the rest) and none on its mini-map
/// (LLNetMap::renderPropertyLinesForRegion, one color). Aurora tells the
/// four apart, each with its color and its icon, the same on the wall in
/// the world (`scene/banlines.rs`) and on the mini-map (`ui/minimap.rs`): a
/// deliberate difference (the human, 2026-12-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    Banned,
    Group,
    List,
    Pass,
}

impl Refusal {
    /// The dark ink drawn over a refusal's color (sRGB): the words of the
    /// wall's ribbon, the icon of the mini-map's mark.
    pub const INK: [u8; 3] = [18, 14, 32];

    /// `kind`: 1 banned, 2 not in the group, 3 not on the access list;
    /// `use_pass`: PF_USE_PASS_LIST.
    pub fn of(kind: u8, use_pass: bool) -> Self {
        match kind {
            1 => Self::Banned,
            2 => Self::Group,
            _ if use_pass => Self::Pass,
            _ => Self::List,
        }
    }

    /// Its color (sRGB). Aurora's own, as Firestorm's yellow and green are
    /// its images': told apart over any scenery and any map tile, whatever
    /// the interface's theme.
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Banned => [255, 86, 110],
            Self::List => [255, 180, 70],
            Self::Group => [110, 160, 255],
            Self::Pass => [60, 220, 150],
        }
    }

    /// Its icon, by its name in the interface's set (`ui/icons.rs`): the
    /// ones the interface already has for a block, a group, a lock and a
    /// pass (Tabler; the filled ones where they exist).
    pub fn icon(self) -> &'static str {
        match self {
            Self::Banned => "ban",
            Self::Group => "users-group",
            Self::List => "lock-filled",
            Self::Pass => "ticket-filled",
        }
    }
}

/// ShowBanLines (0 hidden, 1 on collision, 2 on proximity): how long the
/// lines stay after their trigger (PARCEL_BAN_LINES_DRAW_SECS_ON_COLLISION,
/// PARCEL_COLLISION_DRAW_SECS_ON_PROXIMITY).
pub const BAN_LINES_ON_COLLISION_SECS: f32 = 10.0;
pub const BAN_LINES_ON_PROXIMITY_SECS: f32 = 1.0;

/// The map's regions, by the grid position of their south-west corner
/// (region units). It reads as the table it holds (`get`, `iter`, `len`…)
/// and changes only through `insert`, `or_insert_with`, `remove` and
/// `clear`, which keep `large` in step: no caller can leave it behind.
#[derive(Default)]
pub struct Sims {
    by_corner: HashMap<(u32, u32), SimInfo>,
    /// The regions that span several 256 m cells (OpenSim's variable
    /// regions), with their size in cells: the only ones that hold a cell
    /// other than their corner's. A cell with no region of its own looks at
    /// these alone, so at nothing on Second Life; a walk over every region
    /// the map knows costs a list of thousands of places milliseconds a
    /// frame.
    large: BTreeMap<(u32, u32), (u32, u32)>,
    /// The widest of `large`, in cells from west to east: how far west of a
    /// cell the corner of its region can be. Kept as it is when that region
    /// leaves (a wider look than needed, never a wrong one), back to 0 with
    /// the last of them.
    widest: u32,
}

impl std::ops::Deref for Sims {
    type Target = HashMap<(u32, u32), SimInfo>;

    fn deref(&self) -> &Self::Target {
        &self.by_corner
    }
}

impl<'a> IntoIterator for &'a Sims {
    type Item = (&'a (u32, u32), &'a SimInfo);
    type IntoIter = std::collections::hash_map::Iter<'a, (u32, u32), SimInfo>;

    fn into_iter(self) -> Self::IntoIter {
        self.by_corner.iter()
    }
}

impl Sims {
    /// Add a region, or replace the one known at this corner.
    pub fn insert(&mut self, corner: (u32, u32), sim: SimInfo) {
        let cells = (sim.size_x / 256, sim.size_y / 256);
        // under 256 m on a side, a region holds no cell but its corner's
        if cells.0.max(cells.1) > 1 && cells.0.min(cells.1) > 0 {
            self.large.insert(corner, cells);
            self.widest = self.widest.max(cells.0);
        } else {
            self.forget_large(&corner);
        }
        self.by_corner.insert(corner, sim);
    }

    /// Add a region the map does not know yet; one it knows stays as it is.
    pub fn or_insert_with(&mut self, corner: (u32, u32), sim: impl FnOnce() -> SimInfo) {
        if !self.by_corner.contains_key(&corner) {
            self.insert(corner, sim());
        }
    }

    pub fn remove(&mut self, corner: &(u32, u32)) -> Option<SimInfo> {
        self.forget_large(corner);
        self.by_corner.remove(corner)
    }

    pub fn clear(&mut self) {
        self.by_corner.clear();
        self.large.clear();
        self.widest = 0;
    }

    fn forget_large(&mut self, corner: &(u32, u32)) {
        if self.large.remove(corner).is_some() && self.large.is_empty() {
            self.widest = 0;
        }
    }

    /// Region holding a grid cell: the one whose corner it is, else the
    /// large one that spans it.
    pub fn at(&self, gx: u32, gy: u32) -> Option<((u32, u32), &SimInfo)> {
        if let Some(sim) = self.by_corner.get(&(gx, gy)) {
            return Some(((gx, gy), sim));
        }
        // the large regions whose corner is no further west than the widest
        // of them reaches, the nearest column first
        let west = gx.saturating_sub(self.widest.saturating_sub(1));
        self.large
            .range((west, 0)..=(gx, gy))
            .rev()
            .find(|&(&(x, y), &(width, height))| gx - x < width && gy >= y && gy - y < height)
            .and_then(|(corner, _)| Some((*corner, self.by_corner.get(corner)?)))
    }
}

/// The last request for a strip of a block, the far terrain's or the map's.
#[derive(Debug, Clone, Copy)]
struct StripAsked {
    at: Instant,
    /// Times the far terrain asked since the last refresh (0: the map alone).
    tries: usize,
    /// A region of it came.
    answered: bool,
}

/// Why the far terrain asks for a strip, the most urgent first: a retry never
/// holds up land not asked yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    New,
    Retry,
    Refresh,
}

impl StripAsked {
    fn due(strip: Option<Self>, now: Instant) -> Option<Due> {
        let Some(strip) = strip else {
            return Some(Due::New);
        };
        let since = now.duration_since(strip.at);
        if since >= AROUND_UPDATE {
            return Some(Due::Refresh);
        }
        let wait = AROUND_RETRY.get(strip.tries.saturating_sub(1))?;
        // asked by the map alone, maybe before the agent arrived: still new
        // to the far terrain, once the answer has had its time
        let due = if strip.tries == 0 { Due::New } else { Due::Retry };
        (!strip.answered && since >= *wait).then_some(due)
    }
}

#[derive(Default)]
pub struct WorldMap {
    /// By grid position of the region's south-west corner (region units).
    pub sims: Sims,
    /// Slots known to hold no region.
    pub null_sims: HashSet<(u32, u32)>,
    /// Raised at each map answer (the far terrain follows it).
    pub generation: u64,
    /// The last block asked for the far terrain.
    around_asked: Option<Instant>,
    blocks: HashMap<(u32, u32), Instant>,
    /// The requests of each block, for the far terrain.
    strips: HashMap<(u32, u32), [Option<StripAsked>; STRIPS]>,
    /// Grid-wide items by type (telehubs/infohubs, land for sale, events).
    pub items: HashMap<u32, Vec<MapItem>>,
    items_loaded: Option<Instant>,
    /// MAP_ITEM_AGENT_LOCATIONS by region: (global x, y, count).
    pub agents: HashMap<(u32, u32), Vec<(u32, u32, i32)>>,
    agents_asked: HashMap<(u32, u32), Instant>,
    named_region_asked: HashMap<String, Instant>,
    pub track: Option<Track>,
    /// The friend `track` follows, if any.
    pub avatar: Option<AvatarTrack>,
    /// Friend targeted by a direct position-based Teleport To.
    pub(super) friend_teleport: Option<Uuid>,
    pub(super) friend_join: Option<super::friend_join::FriendJoin>,
    pub(super) friend_join_flight: Option<super::friend_join::FriendJoinFlight>,
    /// The parcel asked for the tracked spot.
    pub track_parcel: Option<TrackParcel>,
    /// Centre the open map on `track` once its region is known
    /// (llMapDestination's BEACON_FOCUS_MAP, LLFloaterWorldMap autofocus).
    pub focus_track: bool,
    /// RLVa `@showloc`, set by the app each frame: a spot tracked from now on
    /// is labelled "(Hidden)" (LLFloaterWorldMap::trackLocation,
    /// indra/newview/llfloaterworldmap.cpp: Hidden::Generic). The label is
    /// taken when the spot is tracked, as LLTracker keeps it.
    pub hide_location_labels: bool,
    /// Region name search in progress (lowercase) and when it was sent.
    pub search: Option<(String, Instant)>,
    /// Place link waiting for its region by name (lowercase name, position in
    /// the region): tracked when the MapNameRequest answer arrives.
    wanted_place: Option<(String, glam::Vec3)>,
    /// Home location from the login response (global meters).
    pub home: Option<(f64, f64, f32)>,
    /// Parcel overlay of each connected region: (cells per side x, y, bytes).
    pub overlays: HashMap<RegionHandle, (u32, u32, Vec<u8>)>,
    /// Bumped when an overlay changes (mini-map property lines redraw).
    pub overlay_generation: u64,
    /// Latest collision parcel and the last "Cannot enter parcel" alert.
    pub collision: Option<Collision>,
    pub blocked_alert: Option<Instant>,
    /// The rating of each region known by name (lowercase), for the badges
    /// of the place links.
    pub ratings: RegionRatings,
    out: Vec<NetCommand>,
}

/// The rating (SIM_ACCESS_*) of regions by name, for the badges of place
/// links: what the map, the connected regions and the searches taught,
/// and the names to ask the server.
///
/// Deliberately more than Firestorm, which never looks a region up to show
/// a link (only when it is clicked, LLURLDispatcher → sendNamedRegionRequest):
/// a region not known yet is asked once per session with MapNameRequest,
/// at most `RATING_REQUESTS_PER_SECOND` names a second, and only for the
/// links shown on screen.
#[derive(Default)]
pub struct RegionRatings {
    by_name: HashMap<String, u8>,
    /// Names already asked (or queued), never asked again.
    asked: HashSet<String>,
    queue: std::collections::VecDeque<String>,
    last_sent: Option<Instant>,
}

/// Region name lookups sent per second at most (a burst of links in the
/// chat waits in the queue).
pub const RATING_REQUESTS_PER_SECOND: u32 = 4;
/// Names waiting at most; older ones are dropped (they are asked again
/// the next time their link is shown).
const RATING_QUEUE_MAX: usize = 64;

impl RegionRatings {
    pub fn learn(&mut self, name: &str, access: u8) {
        if !name.trim().is_empty() {
            self.by_name.insert(name.trim().to_lowercase(), access);
        }
    }

    /// The rating of a region by name, if known.
    pub fn get(&self, name: &str) -> Option<u8> {
        self.by_name.get(&name.trim().to_lowercase()).copied()
    }

    /// A link to this region is on screen: its rating, or None while it is
    /// unknown (then asked once).
    pub fn want(&mut self, name: &str) -> Option<u8> {
        let key = name.trim().to_lowercase();
        if let Some(access) = self.by_name.get(&key) {
            return Some(*access);
        }
        if !key.is_empty() && self.asked.insert(key.clone()) {
            if self.queue.len() >= RATING_QUEUE_MAX
                && let Some(old) = self.queue.pop_front()
            {
                self.asked.remove(&old);
            }
            self.queue.push_back(key);
        }
        None
    }

    /// The next lookup to send, when the rate allows it.
    pub fn next_request(&mut self, now: Instant) -> Option<NetCommand> {
        let interval = std::time::Duration::from_secs(1) / RATING_REQUESTS_PER_SECOND;
        if self.last_sent.is_some_and(|t| now.duration_since(t) < interval) {
            return None;
        }
        let name = self.queue.pop_front()?;
        self.last_sent = Some(now);
        // LLWorldMapMessage::sendNamedRegionRequest, as the map's search
        Some(NetCommand::MapNameRequest { name })
    }
}

impl WorldMap {
    pub fn apply_collision(&mut self, handle: RegionHandle, kind: u8, use_pass: bool, bitmap: Vec<u8>) {
        self.collision = Some(Collision {
            handle,
            kind,
            use_pass,
            bitmap,
            received: Instant::now(),
        });
        self.overlay_generation += 1;
    }

    /// process_alert_message: being pushed out of a parcel shows the ban
    /// lines in the "on collision" mode.
    pub fn on_alert(&mut self, message: &str) {
        if message.contains("Cannot enter parcel") {
            self.blocked_alert = Some(Instant::now());
        }
    }

    /// LLViewerParcelMgr::renderParcelCollision: are the ban lines drawn now?
    pub fn ban_lines_visible(&self, mode: u8) -> bool {
        let Some(c) = &self.collision else {
            return false;
        };
        match mode {
            1 => self
                .blocked_alert
                .is_some_and(|t| t.elapsed().as_secs_f32() < BAN_LINES_ON_COLLISION_SECS),
            2 => c.received.elapsed().as_secs_f32() < BAN_LINES_ON_PROXIMITY_SECS,
            _ => false,
        }
    }

    /// Queue a command for the network (sent by the app each frame).
    pub fn push(&mut self, c: NetCommand) {
        self.out.push(c);
    }

    /// LLTracker: stop tracking once within 3 m of the spot (a friend keeps
    /// being followed).
    pub fn check_arrival(&mut self, x: f64, y: f64, z: f32) {
        if let Some(t) = &self.track
            && self.avatar.is_none()
            && !t.pending
            && !t.invalid
            && (t.x - x).hypot(t.y - y) < 3.0
            && (t.z - z).abs() * 0.5 < 3.0
        {
            self.clear_track();
        }
    }

    pub fn take_commands(&mut self) -> Vec<NetCommand> {
        let now = Instant::now();
        while let Some(c) = self.ratings.next_request(now) {
            self.out.push(c);
        }
        // LLTrackingData::haveTrackingInfo: the followed friend asked again
        if let Some(a) = self.avatar.as_mut()
            && now.duration_since(a.asked) >= FIND_AGENT_EVERY
        {
            a.asked = now;
            self.out.push(NetCommand::FindAgent(a.id));
        }
        std::mem::take(&mut self.out)
    }

    /// Home position from the login "home" string:
    /// `{'region_handle':[r256000, r256000], 'position':[r128, r128, r30], ...}`.
    pub fn set_home_from_login(&mut self, home: &str) {
        let nums = |key: &str| -> Vec<f64> {
            let Some(i) = home.find(key) else {
                return Vec::new();
            };
            let rest = &home[i + key.len()..];
            let Some(a) = rest.find('[') else {
                return Vec::new();
            };
            let Some(b) = rest[a..].find(']') else {
                return Vec::new();
            };
            rest[a + 1..a + b]
                .split(',')
                .filter_map(|s| s.trim().trim_start_matches('r').parse::<f64>().ok())
                .collect()
        };
        let h = nums("region_handle");
        let p = nums("position");
        if h.len() == 2 && p.len() == 3 {
            self.home = Some((h[0] + p[0], h[1] + p[1], p[2] as f32));
        }
    }

    /// Region holding a grid slot (variable regions span several).
    pub fn sim_at(&self, gx: u32, gy: u32) -> Option<((u32, u32), &SimInfo)> {
        self.sims.at(gx, gy)
    }

    /// Region under a global position; none under a negative one, nor under
    /// one that is not a number.
    pub fn sim_at_global(&self, x: f64, y: f64) -> Option<((u32, u32), &SimInfo)> {
        if x.is_nan() || y.is_nan() || x < 0.0 || y < 0.0 {
            return None;
        }
        self.sim_at((x / 256.0) as u32, (y / 256.0) as u32)
    }

    /// A global position in its region's metres: from the region's own
    /// corner, so a spot in the east half of a 512 m OpenSim region reads
    /// 300, not 44. A region not on the map yet falls back to the 256 m slot.
    pub fn local_xy(&self, x: f64, y: f64) -> (f64, f64) {
        match self.sim_at_global(x, y) {
            Some(((sx, sy), _)) => (x - f64::from(sx) * 256.0, y - f64::from(sy) * 256.0),
            None => (x.rem_euclid(256.0), y.rem_euclid(256.0)),
        }
    }

    pub fn apply_blocks(&mut self, blocks: Vec<MapBlock>) {
        self.generation += 1;
        // slots of this reply with no region, named or not: a tracked spot
        // in one of them is invalid (insertRegion)
        let mut no_region = Vec::new();
        // a name search, which ends on such a block (below), answers none of
        // the requests of an area
        let area = blocks.iter().all(|b| b.access != SIM_ACCESS_NONE);
        for b in blocks {
            let key = (b.x as u32, b.y as u32);
            // a non-existent slot is never a region (insertRegion), whatever
            // its name: a name search ends on a block that repeats the
            // requested name with this access, away from the real region
            if b.access == SIM_ACCESS_NONE {
                no_region.push(key);
                if b.name.is_empty() {
                    self.null_sims.insert(key);
                    self.sims.remove(&key);
                }
                continue;
            }
            if b.name.is_empty() {
                continue;
            }
            self.null_sims.remove(&key);
            if area
                && let Some(strips) = self.strips.get_mut(&(key.0 / MAP_BLOCK_SIZE, key.1 / MAP_BLOCK_SIZE))
                && let Some(strip) = &mut strips[(key.1 % MAP_BLOCK_SIZE / STRIP_HEIGHT) as usize]
            {
                strip.answered = true;
            }
            self.ratings.learn(&b.name, b.access);
            self.sims.insert(
                key,
                SimInfo {
                    name: b.name,
                    access: b.access,
                    flags: b.region_flags,
                    image: b.map_image_id,
                    size_x: b.size_x as u32,
                    size_y: b.size_y as u32,
                },
            );
        }
        // a tracked spot waiting for its region (LLWorldMap::insertRegion)
        let mut teleport = None;
        if let Some(t) = self.track.as_mut().filter(|t| t.pending) {
            let (gx, gy) = ((t.x / 256.0) as u32, (t.y / 256.0) as u32);
            let found = self.sims.at(gx, gy).map(|(k, s)| (k, s.clone()));
            if let Some(((sx, sy), s)) = found {
                t.pending = false;
                t.invalid = s.is_down();
                if t.label.is_empty() {
                    t.label = if self.hide_location_labels {
                        aurora_i18n::tr!("rlva-hidden-generic").to_owned()
                    } else {
                        location_label(&s.name, t.x - sx as f64 * 256.0, t.y - sy as f64 * 256.0, t.z)
                    };
                }
                if t.teleport && !t.invalid {
                    teleport = Some((t.x, t.y, t.z));
                }
                t.teleport = false;
            } else if self.null_sims.contains(&(gx, gy)) || no_region.contains(&(gx, gy)) {
                t.pending = false;
                t.invalid = true;
                t.teleport = false;
            }
        }
        if let Some((x, y, z)) = teleport {
            self.out.push(teleport_command(x, y, z));
        }
        // a place link waiting for its region by name
        if let Some((name, pos)) = self.wanted_place.take()
            && !self.track_known_region(&name, pos)
        {
            self.wanted_place = Some((name, pos));
        }
    }

    pub fn apply_items(&mut self, item_type: u32, items: Vec<MapItem>) {
        if item_type == map_item::AGENT_LOCATIONS {
            // replaces the counts of the region(s) the reply covers
            let mut by_sim: HashMap<(u32, u32), Vec<(u32, u32, i32)>> = HashMap::new();
            for it in items {
                let key = self
                    .sim_at(it.x / 256, it.y / 256)
                    .map(|(k, _)| k)
                    .unwrap_or((it.x / 256, it.y / 256));
                let list = by_sim.entry(key).or_default();
                if it.extra > 0 {
                    list.push((it.x, it.y, it.extra));
                }
            }
            self.agents.extend(by_sim);
            return;
        }
        let list = self.items.entry(item_type).or_default();
        for it in items {
            if !list.iter().any(|o| o.id == it.id && o.x == it.x && o.y == it.y) {
                list.push(it);
            }
        }
    }

    /// LLWorldMap::reloadItems: grid-wide items, at most every 10 min
    /// unless forced.
    pub fn reload_items(&mut self, force: bool) {
        let now = Instant::now();
        if !force && self.items_loaded.is_some_and(|t| now.duration_since(t) < ITEMS_UPDATE) {
            return;
        }
        self.items_loaded = Some(now);
        self.items.clear();
        for t in [
            map_item::TELEHUB,
            map_item::PG_EVENT,
            map_item::MATURE_EVENT,
            map_item::ADULT_EVENT,
            map_item::LAND_FOR_SALE,
            map_item::LAND_FOR_SALE_ADULT,
        ] {
            self.out.push(NetCommand::MapItemRequest { item_type: t, handle: 0 });
        }
    }

    /// LLWorldMap::updateRegions: ask the 16 x 16 blocks covering a range of
    /// grid positions (region units), each at most once a minute.
    pub fn want_regions(&mut self, x0: i64, y0: i64, x1: i64, y1: i64) {
        let clamp = |v: i64| (v.max(0) as u32 / MAP_BLOCK_SIZE).min(MAP_BLOCK_RES - 1);
        let now = Instant::now();
        let (bx0, by0, bx1, by1) = (clamp(x0), clamp(y0), clamp(x1), clamp(y1));
        // a world map zoomed far out stops asking (level > 3 never gets here)
        if (bx1 - bx0 + 1) * (by1 - by0 + 1) > 64 {
            return;
        }
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                let fresh = self.blocks.get(&(bx, by)).is_some_and(|t| now.duration_since(*t) < BLOCK_UPDATE);
                if fresh {
                    continue;
                }
                self.ask_block((bx, by), now);
            }
        }
    }

    /// LLWorldMap::updateRegions: one block, in requests the server takes
    /// whole (MAX_REQUEST_REGIONS).
    fn ask_block(&mut self, block: (u32, u32), now: Instant) {
        self.blocks.insert(block, now);
        for strip in 0..STRIPS {
            self.ask_strip(block, strip, 0, now);
        }
    }

    /// `tries`: what it adds to the far terrain's count.
    fn ask_strip(&mut self, block: (u32, u32), strip: usize, tries: usize, now: Instant) {
        let asked = &mut self.strips.entry(block).or_default()[strip];
        let (before, answered) = match *asked {
            Some(last) if now.duration_since(last.at) < AROUND_UPDATE => (last.tries, last.answered),
            _ => (0, false),
        };
        let tries = before + tries;
        *asked = Some(StripAsked { at: now, tries, answered });
        let (x, y) = (block.0 * MAP_BLOCK_SIZE, block.1 * MAP_BLOCK_SIZE + strip as u32 * STRIP_HEIGHT);
        self.out.push(NetCommand::MapBlockRequest {
            min_x: x as u16,
            min_y: y as u16,
            max_x: (x + MAP_BLOCK_SIZE - 1) as u16,
            max_y: (y + STRIP_HEIGHT - 1) as u16,
            null_sims: false,
        });
    }

    /// The regions within `reach` (regions) of `centre`, for the far terrain:
    /// one block at a time (`AROUND_EVERY`), the nearest not asked yet, then
    /// the nearest with strips to retry (`AROUND_RETRY`), those alone.
    pub fn want_around(&mut self, centre: (u32, u32), reach: f32, now: Instant) {
        if self.around_asked.is_some_and(|t| now.duration_since(t) < AROUND_EVERY) {
            return;
        }
        let size = f64::from(MAP_BLOCK_SIZE);
        let (cx, cy, reach) = (f64::from(centre.0), f64::from(centre.1), f64::from(reach));
        let span = |c: f64| {
            let last = MAP_BLOCK_RES - 1;
            let at = |v: f64| ((v / size).max(0.0) as u32).min(last);
            (at(c - reach), at(c + reach))
        };
        let ((x0, x1), (y0, y1)) = (span(cx), span(cy));
        let distance = |(bx, by): (u32, u32)| {
            let off = |b: u32, c: f64| {
                let lo = f64::from(b) * size;
                (lo - c).max(c - (lo + size)).max(0.0)
            };
            off(bx, cx).hypot(off(by, cy))
        };
        let next = (y0..=y1)
            .flat_map(|by| (x0..=x1).map(move |bx| (bx, by)))
            .filter(|b| distance(*b) <= reach)
            .filter_map(|b| {
                let strips = self.strips.get(&b).copied().unwrap_or_default();
                let due = strips.map(|s| StripAsked::due(s, now));
                Some((due.into_iter().flatten().min()?, b, due))
            })
            .min_by(|a, b| a.0.cmp(&b.0).then_with(|| distance(a.1).total_cmp(&distance(b.1))));
        let Some((first, block, due)) = next else {
            return;
        };
        self.around_asked = Some(now);
        if first == Due::New {
            self.blocks.entry(block).or_insert(now);
        }
        // (`blocks` stays otherwise: the open map asks the block in its time)
        for strip in (0..STRIPS).filter(|&i| due[i] == Some(first)) {
            self.ask_strip(block, strip, 1, now);
        }
    }

    /// LLSimInfo::updateAgentCount: people dots of a visible region.
    pub fn want_agents(&mut self, key: (u32, u32)) {
        let now = Instant::now();
        if self.agents_asked.get(&key).is_some_and(|t| now.duration_since(*t) < AGENTS_UPDATE) {
            return;
        }
        self.agents_asked.insert(key, now);
        self.out.push(NetCommand::MapItemRequest {
            item_type: map_item::AGENT_LOCATIONS,
            handle: aurora_net::origin_to_handle(key.0 * 256, key.1 * 256),
        });
    }

    /// Ask for a tracked region by name no more than once a minute.
    pub fn want_named_region(&mut self, name: &str) {
        let lower = name.trim().to_lowercase();
        if lower.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .named_region_asked
            .get(&lower)
            .is_some_and(|t| now.duration_since(*t) < AGENTS_UPDATE)
        {
            return;
        }
        self.named_region_asked.insert(lower.clone(), now);
        self.out.push(NetCommand::MapNameRequest { name: lower });
    }

    /// LLFloaterWorldMap::trackAvatar: follow a friend who lets us see them
    /// on the map; the track points at them once the grid answers, and the
    /// open map centres on it.
    pub fn track_avatar(&mut self, id: Uuid, name: &str) {
        // a place link still asked by name gives way to the friend
        self.wanted_place = None;
        self.friend_teleport = None;
        self.friend_join = None;
        self.friend_join_flight = None;
        if let Some(a) = self.avatar.as_mut().filter(|a| a.id == id) {
            a.teleport = None;
            if let Some(t) = self.track.as_mut() {
                t.teleport = false;
            }
            return;
        }
        self.avatar = Some(AvatarTrack {
            id,
            name: name.to_owned(),
            found: false,
            altitude_known: false,
            altitude_override: None,
            asked: Instant::now(),
            teleport: None,
        });
        self.track = None;
        self.focus_track = true;
        // LLAvatarTracker::track: TrackAgent, then findAgent
        self.out.push(NetCommand::TrackAgent(id));
        self.out.push(NetCommand::FindAgent(id));
    }

    /// A remote Teleport To waits for a fresh FindAgent reply, at most one
    /// normal lookup interval. Subsequent periodic replies never teleport.
    pub fn teleport_to_avatar(&mut self, id: Uuid, name: &str) {
        let tracked = self.avatar.as_ref().is_some_and(|a| a.id == id);
        self.track_avatar(id, name);
        if let Some(a) = self.avatar.as_mut() {
            a.teleport = Some(Instant::now());
            a.found = false;
            a.altitude_override = None;
        }
        self.track = None;
        if tracked {
            self.out.push(NetCommand::FindAgent(id));
            if let Some(a) = self.avatar.as_mut() {
                a.asked = Instant::now();
            }
        }
    }

    /// LLAvatarTracker::untrack.
    fn stop_avatar(&mut self) {
        self.friend_teleport = None;
        self.friend_join = None;
        self.friend_join_flight = None;
        if self.avatar.take().is_some() {
            self.out.push(NetCommand::TrackAgent(Uuid::nil()));
        }
    }

    /// LLAvatarTracker::agentFound / setTrackedCoarseLocation: FindAgent
    /// has no Z. Use the target's observed height when available, otherwise
    /// ground level, never our own height or a previous destination's Z.
    pub fn agent_found(&mut self, prey: Uuid, x: f64, y: f64, altitude: Option<f32>) {
        let Some(a) = self.avatar.as_mut().filter(|a| a.id == prey) else {
            return;
        };
        a.found = true;
        a.altitude_known = altitude.is_some_and(f32::is_finite);
        let name = a.name.clone();
        let teleport = a.teleport.take().is_some_and(|started| started.elapsed() < FIND_AGENT_EVERY);
        let z = a.altitude_override.or(altitude.filter(|z| z.is_finite())).unwrap_or(0.0);
        // A duplicate reply must not cancel an outstanding region lookup.
        if self.track.as_ref().is_some_and(|t| t.teleport) {
            return;
        }
        self.place_track(x, y, z, teleport);
        if let Some(t) = self.track.as_mut() {
            t.label = name;
        }
    }

    /// Editing only Z keeps following the friend, but the teleport height
    /// remains the resident's choice until another friend/action is selected.
    pub fn set_track_altitude(&mut self, z: f32) {
        if !z.is_finite() {
            return;
        }
        self.friend_teleport = None;
        self.friend_join = None;
        self.friend_join_flight = None;
        if let Some(t) = self.track.as_mut() {
            t.z = z;
            if let Some(a) = self.avatar.as_mut() {
                a.altitude_override = Some(z);
            }
        }
    }

    pub(super) fn unknown_height_teleport_avatar(&self, command: &NetCommand) -> Option<Uuid> {
        self.avatar.as_ref().filter(|a| !a.altitude_known)?;
        self.friend_teleport_avatar(command)
    }

    pub(super) fn friend_teleport_avatar(&self, command: &NetCommand) -> Option<Uuid> {
        let NetCommand::TeleportTo { handle, position, .. } = command else {
            return None;
        };
        let avatar = self.friend_teleport.or_else(|| {
            self.avatar
                .as_ref()
                .filter(|a| a.found && a.altitude_override.is_none())
                .map(|a| a.id)
        })?;
        let t = self.track.as_ref().filter(|t| !t.pending && !t.invalid)?;
        let NetCommand::TeleportTo {
            handle: expected,
            position: at,
            ..
        } = teleport_command(t.x, t.y, t.z)
        else {
            return None;
        };
        (*handle == expected && *position == at).then_some(avatar)
    }

    pub(super) fn cancel_avatar_teleport(&mut self) {
        self.friend_teleport = None;
        if let Some(a) = &mut self.avatar {
            a.teleport = None;
        }
        if let Some(t) = &mut self.track {
            t.teleport = false;
        }
        self.out.retain(|c| !matches!(c, NetCommand::TeleportTo { .. }));
    }

    /// LLFloaterWorldMap::trackLocation → requestParcelInfo: ask the parcel
    /// of the tracked spot, once per spot (the open map calls it each frame
    /// for a spot, not for a landmark nor a friend).
    pub fn want_track_parcel(&mut self) {
        let Some(t) = self.track.as_ref().filter(|t| !t.pending && !t.invalid) else {
            return;
        };
        if self.track_parcel.as_ref().is_some_and(|p| p.x == t.x && p.y == t.y) {
            return;
        }
        let slot = |g: f64| ((g.max(0.0) / 256.0).floor() as u32) * 256;
        let handle = aurora_net::origin_to_handle(slot(t.x), slot(t.y));
        let position = glam::Vec3::new(t.x.rem_euclid(256.0) as f32, t.y.rem_euclid(256.0) as f32, t.z);
        self.track_parcel = Some(TrackParcel {
            x: t.x,
            y: t.y,
            handle,
            position,
            id: None,
        });
        self.out.push(NetCommand::RemoteParcelRequest {
            handle,
            position,
            region_id: Uuid::nil(),
        });
    }

    /// RemoteParcelRequest answered: the tracked spot's parcel is asked
    /// (LLWorldMapParcelInfoObserver::setParcelID → sendParcelInfoRequest).
    pub fn apply_remote_parcel(&mut self, handle: RegionHandle, position: glam::Vec3, id: Option<Uuid>) {
        if let Some(p) = self
            .track_parcel
            .as_mut()
            .filter(|p| p.handle == handle && p.position == position && p.id.is_none())
            && let Some(id) = id
        {
            p.id = Some(id);
            self.out.push(NetCommand::ParcelInfoRequest(id));
        }
    }

    /// The parcel id of the tracked spot, once known.
    pub fn track_parcel_id(&self) -> Option<Uuid> {
        let t = self.track.as_ref()?;
        self.track_parcel.as_ref().filter(|p| p.x == t.x && p.y == t.y)?.id
    }

    /// Forget the destination and its followed friend or pending place
    /// lookup, so a later reply cannot recreate the dismissed beacon.
    pub fn clear_track(&mut self) {
        self.stop_avatar();
        self.track = None;
        self.wanted_place = None;
        self.focus_track = false;
    }

    /// Track a spot set by hand (a region of the search): no friend is
    /// followed any more.
    pub fn set_track(&mut self, t: Track) {
        self.stop_avatar();
        self.wanted_place = None;
        self.track = Some(t);
    }

    /// LLFloaterWorldMap::trackLocation: point at a global position; an
    /// unknown region is asked first (MAP_SIM_RETURN_NULL_SIMS). A place
    /// link still asked by name is dropped: its late answer must not replace
    /// this newer track.
    pub fn track_location(&mut self, x: f64, y: f64, z: f32, teleport: bool) {
        self.stop_avatar();
        self.wanted_place = None;
        self.place_track(x, y, z, teleport);
    }

    /// Show a place on the map: tracked, and the map centred on it as soon
    /// as its region is known. The map's opening puts it back on the agent
    /// (LLFloaterWorldMap::onOpen), so this is what shows the place, on every
    /// path of `trackLocation` then `showInstance("world_map", "center")`:
    /// LLPanelPlaces::onShowOnMapButtonClicked (indra/newview/llpanelplaces.cpp),
    /// LLLandmarksPanel::doShowOnMap, the favorites bar, search, picks, group
    /// land, My Land (LLFloaterLandHoldings::buttonCore,
    /// indra/newview/llfloaterlandholdings.cpp) and the inventory landmark.
    /// Visible difference: the Legacy Viewer jumps straight to the place
    /// (`onOpen("center")`, `centerOnTarget(false)`); Aurora opens on the
    /// agent and slides there (`PAN_TAU_CENTER`), which shows where the
    /// place is from here.
    pub fn show_location(&mut self, x: f64, y: f64, z: f32) {
        self.track_location(x, y, z, false);
        self.focus_track = true;
    }

    /// Show a place given by region name (a place link, a SLurl, a
    /// `secondlife:///app/worldmap` link): LLWorldMapHandler::handle
    /// (indra/newview/llfloaterworldmap.cpp), `trackURL` then
    /// `showInstance("world_map", "center")`. The map centres on this place
    /// once its region answers, never on the previous track kept meanwhile
    /// (`focus_target`); the Legacy Viewer centres at once on whatever is
    /// tracked, the previous place included.
    pub fn show_region(&mut self, name: &str, pos: glam::Vec3) {
        self.track_region(name, pos);
        self.focus_track = true;
    }

    /// Where the open map centres now, if it has to (`focus_track`): the
    /// tracked spot once its region is known (LLFloaterWorldMap::centerOnTarget
    /// and its `mWaitingForTracker`). Not while a place link's region is
    /// still asked by name: `track` is then the previous place.
    pub fn focus_target(&self) -> Option<(f64, f64)> {
        if !self.focus_track || self.wanted_place.is_some() {
            return None;
        }
        self.track.as_ref().filter(|t| !t.pending).map(|t| (t.x, t.y))
    }

    fn place_track(&mut self, x: f64, y: f64, z: f32, teleport: bool) {
        let (gx, gy) = ((x.max(0.0) / 256.0) as u32, (y.max(0.0) / 256.0) as u32);
        let mut t = Track {
            x,
            y,
            z,
            label: String::new(),
            tooltip: String::new(),
            pending: false,
            teleport: false,
            invalid: false,
        };
        match self.sim_at(gx, gy).map(|(k, s)| (k, s.clone())) {
            Some(((sx, sy), s)) => {
                t.invalid = s.is_down();
                t.label = if self.hide_location_labels {
                    aurora_i18n::tr!("rlva-hidden-generic").to_owned()
                } else {
                    location_label(&s.name, x - sx as f64 * 256.0, y - sy as f64 * 256.0, z)
                };
                if teleport && !t.invalid {
                    self.out.push(teleport_command(x, y, z));
                }
            }
            None if self.null_sims.contains(&(gx, gy)) => t.invalid = true,
            None => {
                t.pending = true;
                t.teleport = teleport;
                self.out.push(NetCommand::MapBlockRequest {
                    min_x: gx as u16,
                    min_y: gy as u16,
                    max_x: gx as u16,
                    max_y: gy as u16,
                    null_sims: true,
                });
            }
        }
        self.track = Some(t);
    }

    /// LLFloaterWorldMap::trackURL: track a position of a region given by
    /// name, asking the region with MapNameRequest when it is not known yet
    /// (LLWorldMapMessage::sendNamedRegionRequest).
    pub fn track_region(&mut self, name: &str, pos: glam::Vec3) {
        let lower = name.trim().to_lowercase();
        if lower.is_empty() {
            return;
        }
        if !self.track_known_region(&lower, pos) {
            self.out.push(NetCommand::MapNameRequest { name: lower.clone() });
            self.wanted_place = Some((lower, pos));
        }
    }

    /// llMapDestination (process_script_teleport_request, then trackURL):
    /// whole metres, the height kept within Second Life's 0..4096 m. Returns
    /// whether the map opens (BEACON_SHOW_MAP); it centres on the place with
    /// BEACON_FOCUS_MAP. Nothing teleports until the resident asks to.
    pub fn map_destination(&mut self, region: &str, pos: glam::Vec3, flags: u32) -> bool {
        use aurora_net::beacon;
        let show = flags & beacon::SHOW_MAP != 0;
        self.track_region(
            region,
            glam::Vec3::new(pos.x.trunc(), pos.y.trunc(), pos.z.trunc().clamp(0.0, 4096.0)),
        );
        self.focus_track = show && flags & beacon::FOCUS_MAP != 0;
        show
    }

    fn track_known_region(&mut self, lower: &str, pos: glam::Vec3) -> bool {
        let Some((sx, sy)) = self.region_by_name(lower) else {
            return false;
        };
        self.track_location(sx as f64 * 256.0 + pos.x as f64, sy as f64 * 256.0 + pos.y as f64, pos.z, false);
        true
    }

    /// Grid position (region units) of a known region, by name, ignoring case.
    pub fn region_by_name(&self, name: &str) -> Option<(u32, u32)> {
        let lower = name.trim().to_lowercase();
        self.sims.iter().find(|(_, s)| s.name.to_lowercase() == lower).map(|(k, _)| *k)
    }

    /// LLFloaterWorldMap::onLocationCommit: MapNameRequest (a "#" is
    /// appended under 3 characters).
    pub fn search_region(&mut self, text: &str) {
        let s = text.trim().to_lowercase();
        if s.is_empty() {
            return;
        }
        let name = if s.chars().count() < 3 { format!("{s}#") } else { s.clone() };
        self.out.push(NetCommand::MapNameRequest { name });
        self.search = Some((s, Instant::now()));
    }

    /// LLFloaterWorldMap::updateSims: known regions whose name contains the
    /// search, sorted by name.
    pub fn search_results(&self) -> Vec<((u32, u32), &SimInfo)> {
        let Some((s, _)) = &self.search else {
            return Vec::new();
        };
        let mut v: Vec<_> = self
            .sims
            .iter()
            .filter(|(_, i)| i.name.to_lowercase().contains(s.as_str()))
            .map(|(k, i)| (*k, i))
            .collect();
        v.sort_by_key(|a| crate::natural_order::key(&a.1.name));
        v
    }

    /// LLViewerParcelOverlay::uncompressLandOverlay: store one chunk. A chunk
    /// is 1024 cells whatever the region's size, so 256 m regions have four
    /// and a 512 m one sixteen.
    pub fn apply_overlay(&mut self, handle: RegionHandle, size: (u32, u32), sequence: i32, data: &[u8]) {
        let (cx, cy) = (size.0 / 4, size.1 / 4);
        let total = (cx * cy) as usize;
        let e = self.overlays.entry(handle).or_insert_with(|| (cx, cy, vec![0; total]));
        if e.2.len() != total {
            *e = (cx, cy, vec![0; total]);
        }
        let start = (sequence.max(0) as usize).saturating_mul(OVERLAY_CHUNK);
        if start < total {
            let n = data.len().min(OVERLAY_CHUNK).min(total - start);
            e.2[start..start + n].copy_from_slice(&data[..n]);
        }
        self.overlay_generation += 1;
    }
}

/// Cells of a ParcelOverlay message: (128 m / 4 m) squared, the Legacy
/// Viewer's chunks being the region's area over 128 x 128 m.
const OVERLAY_CHUNK: usize = 1024;

/// "Region (x, y, z)" (LLFloaterWorldMap::trackLocation).
pub fn location_label(region: &str, x: f64, y: f64, z: f32) -> String {
    format!("{region} ({}, {}, {})", x.round() as i64, y.round() as i64, z.round() as i64)
}

/// Remote form of LLAgent::teleportViaLocation: handle of the 256 m slot,
/// position inside it. Map commands use this frame until friend intents are
/// resolved; normalize_map_teleport restores current-region coordinates
/// before the app's teleport preflight and send.
pub fn teleport_command(x: f64, y: f64, z: f32) -> NetCommand {
    let (gx, gy) = ((x / 256.0).floor().max(0.0) as u32, (y / 256.0).floor().max(0.0) as u32);
    let lx = (x - gx as f64 * 256.0) as f32;
    let ly = (y - gy as f64 * 256.0) as f32;
    NetCommand::TeleportTo {
        handle: aurora_net::origin_to_handle(gx * 256, gy * 256),
        position: glam::Vec3::new(lx, ly, z),
        look_at: glam::Vec3::new(lx + 1.0, ly, z),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_region_tracker_refresh_is_limited_to_once_per_minute() {
        let mut map = WorldMap::default();
        map.want_named_region(" Ahern ");
        map.want_named_region("ahern");
        assert!(matches!(map.take_commands().as_slice(), [NetCommand::MapNameRequest { name }] if name == "ahern"));
    }

    const REFUSALS: [Refusal; 4] = [Refusal::Banned, Refusal::Group, Refusal::List, Refusal::Pass];

    #[test]
    fn the_refusal_follows_the_collision_and_the_pass_list() {
        assert_eq!(Refusal::of(1, false), Refusal::Banned);
        // a ban stays a ban on a parcel that sells passes
        assert_eq!(Refusal::of(1, true), Refusal::Banned);
        assert_eq!(Refusal::of(2, false), Refusal::Group);
        assert_eq!(Refusal::of(2, true), Refusal::Group);
        assert_eq!(Refusal::of(3, false), Refusal::List);
        // the pass look only when the agent is just missing from the list
        assert_eq!(Refusal::of(3, true), Refusal::Pass);
    }

    #[test]
    fn every_refusal_has_its_own_color_and_its_own_icon() {
        for (i, a) in REFUSALS.iter().enumerate() {
            for b in &REFUSALS[i + 1..] {
                assert_ne!(a.color(), b.color());
                assert_ne!(a.icon(), b.icon());
            }
            // bright enough for the dark ink drawn over it
            let light = |c: [u8; 3]| c.iter().map(|c| u32::from(*c)).sum::<u32>();
            assert!(light(a.color()) > 5 * light(Refusal::INK), "{a:?}");
            // an icon the interface's set has, and the wall's label can draw
            assert!(crate::ui::icons::svg(a.icon()).is_some(), "{a:?}: {}", a.icon());
        }
    }

    /// A collision parcel of a 64-cell region with these cells.
    fn collision(cells: &[(u32, u32)]) -> Collision {
        let mut bitmap = vec![0u8; 64 * 64 / 8];
        for (x, y) in cells {
            let i = (x + y * 64) as usize;
            bitmap[i / 8] |= 1 << (i % 8);
        }
        Collision {
            handle: 1,
            kind: 3,
            use_pass: true,
            bitmap,
            received: Instant::now(),
        }
    }

    #[test]
    fn the_mark_of_a_collision_parcel_stands_on_it() {
        assert_eq!(collision(&[]).anchor(64), None);
        assert_eq!(collision(&[(5, 9)]).anchor(64), Some((22.0, 38.0)));
        assert_eq!(collision(&[(5, 9)]).refusal(), Refusal::Pass);
        // a rectangle: its middle, between cells when it has an even count
        let block: Vec<(u32, u32)> = (0..16).flat_map(|y| (48..64).map(move |x| (x, y))).collect();
        assert_eq!(collision(&block).anchor(64), Some((224.0, 32.0)));
        // an L: the middle of its cells is off the parcel, so its nearest cell
        let corner: Vec<(u32, u32)> = (0..10).map(|x| (x, 0)).chain((1..10).map(|y| (0, y))).collect();
        let parcel = collision(&corner);
        let (x, y) = parcel.anchor(64).expect("a mark");
        assert!(parcel.cell((x / 4.0) as u32, (y / 4.0) as u32, 64), "{x}, {y}");
        assert_eq!((x.rem_euclid(4.0), y.rem_euclid(4.0)), (2.0, 2.0));
    }

    fn remote_friend() -> (super::super::World, Uuid) {
        let mut w = super::super::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.agent_id = Uuid::from_u128(1);
        let id = Uuid::from_u128(7);
        w.social.friends.push(super::super::social::Friend {
            id,
            online: true,
            rights_given: 0,
            rights_has: super::super::social::rights::MAP_LOCATION,
        });
        w.social.names.insert(id, "Remote friend".into());
        (w, id)
    }

    #[test]
    fn radar_map_teleport_preserves_full_current_region_coordinates() {
        for (width, height) in [(256, 256), (512, 256), (256, 1024), (1024, 512)] {
            for loaded in [false, true] {
                for delayed_map in [false, true] {
                    let (mut w, id) = remote_friend();
                    let mut block = yiff();
                    block.name = "Test region".into();
                    block.size_x = width;
                    block.size_y = height;
                    let main = aurora_net::origin_to_handle(u32::from(block.x) * 256, u32::from(block.y) * 256);
                    w.main_region = Some(main);
                    w.ensure_region(main, (u32::from(width), u32::from(height)));
                    let position = glam::Vec3::new(f32::from(width) - 5.5, f32::from(height) - 7.25, 40.0);
                    if loaded {
                        let mut avatar = crate::demo::action_avatar(false);
                        avatar.full_id = id;
                        avatar.position = position;
                        w.objects.upsert_at(main, avatar, Some(Instant::now()), Instant::now());
                    } else {
                        w.coarse.insert(main, vec![(id, position)]);
                    }
                    if !delayed_map {
                        w.map.apply_blocks(vec![block.clone()]);
                    }
                    assert_eq!(w.avatar_map_position(id), Some(position));
                    assert!(w.locate_avatar(id, true));
                    if delayed_map {
                        assert!(w.map.track.as_ref().unwrap().pending);
                        w.map.apply_blocks(vec![block]);
                    }
                    let mut commands = w.take_map_commands();
                    let command = commands.iter_mut().find(|c| matches!(c, NetCommand::TeleportTo { .. })).unwrap();
                    // The app identifies the friend before changing frames,
                    // preserving arrival-flight and unknown-height handling.
                    assert_eq!(w.friend_teleport_avatar(command), Some(id));
                    assert!(w.prepare_friend_join(command).is_none());
                    w.normalize_map_teleport(command);
                    // FSTeleportToOffsetVertical: 2 m above the avatar
                    let landing = position + glam::Vec3::Z * TELEPORT_TO_ABOVE;
                    assert!(matches!(command, NetCommand::TeleportTo { handle, position: at, look_at }
                        if *handle == main && *at == landing && *look_at == landing + glam::Vec3::X));
                    w.normalize_map_teleport(command);
                    assert!(
                        matches!(command, NetCommand::TeleportTo { handle, position: at, look_at }
                        if *handle == main && *at == landing && *look_at == landing + glam::Vec3::X),
                        "idempotent"
                    );
                }
            }
        }
    }

    /// A friend sitting 30 m away: the avatar's position is relative to its
    /// seat. Resolved through the seat (LLVOAvatar::getPositionGlobal), the
    /// radar teleport stays in our region; read as a region position it went
    /// to the tile west of the region's corner, in another region.
    #[test]
    fn radar_teleport_to_a_seated_friend_goes_to_the_seat_not_the_corner() {
        let (mut w, id) = remote_friend();
        let mut block = yiff();
        block.size_x = 1024;
        block.size_y = 1024;
        let main = aurora_net::origin_to_handle(u32::from(block.x) * 256, u32::from(block.y) * 256);
        w.main_region = Some(main);
        w.ensure_region(main, (1024, 1024));
        w.map.apply_blocks(vec![block]);
        let mut seat = crate::demo::action_avatar(false);
        seat.local_id = 970;
        seat.full_id = Uuid::from_u128(970);
        seat.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        seat.position = glam::Vec3::new(650.0, 400.0, 30.0);
        seat.rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        w.objects.upsert_at(main, seat.clone(), Some(Instant::now()), Instant::now());
        let mut avatar = crate::demo::action_avatar(true);
        avatar.full_id = id;
        avatar.position = glam::Vec3::new(-0.4, 0.2, 1.2);
        w.objects.upsert_at(main, avatar.clone(), Some(Instant::now()), Instant::now());
        let expected = seat.position + seat.rotation * avatar.position;
        let found = w.avatar_map_position(id).expect("seated friend");
        assert!(found.distance(expected) < 1e-3, "{found:?} != {expected:?}");
        assert!(w.locate_avatar(id, true));
        let expected = expected + glam::Vec3::Z * TELEPORT_TO_ABOVE;
        let mut commands = w.take_map_commands();
        let command = commands
            .iter_mut()
            .find(|c| matches!(c, NetCommand::TeleportTo { .. }))
            .expect("teleport");
        w.normalize_map_teleport(command);
        let NetCommand::TeleportTo { handle, position, .. } = command else {
            unreachable!();
        };
        assert_eq!(*handle, main, "our own region, not the one west of its corner");
        assert!(position.distance(expected) < 1e-2, "{position:?} != {expected:?}");
    }

    #[test]
    fn radar_map_teleport_keeps_remote_tiles_and_region_edges() {
        let (mut w, _) = remote_friend();
        let (ox, oy) = (256_000, 256_256);
        let main = aurora_net::origin_to_handle(ox, oy);
        w.main_region = Some(main);
        w.ensure_region(main, (1024, 512));
        for (x, y) in [(-0.5, 100.0), (100.0, -0.5), (1024.0, 100.0), (100.0, 512.0), (2048.0, 1536.0)] {
            let mut command = teleport_command(f64::from(ox) + x, f64::from(oy) + y, 25.0);
            let NetCommand::TeleportTo { handle, position, look_at } = command else {
                unreachable!();
            };
            w.normalize_map_teleport(&mut command);
            assert!(
                matches!(command, NetCommand::TeleportTo { handle: h, position: p, look_at: l }
                if h == handle && p == position && l == look_at),
                "outside ({x}, {y}) stays remote"
            );
        }
    }

    #[test]
    fn radar_map_teleport_does_not_guess_an_unknown_current_region_size() {
        let (mut w, _) = remote_friend();
        let mut command = teleport_command(256_800.0, 256_600.0, 40.0);
        let NetCommand::TeleportTo { handle, position, look_at } = command else {
            unreachable!();
        };
        for main in [None, Some(aurora_net::origin_to_handle(256_000, 256_256))] {
            w.main_region = main;
            w.normalize_map_teleport(&mut command);
            assert!(matches!(command, NetCommand::TeleportTo { handle: h, position: p, look_at: l }
                if h == handle && p == position && l == look_at));
        }
    }

    #[test]
    fn remote_friend_location_uses_received_rights_and_current_presence() {
        let (mut w, id) = remote_friend();
        for online in [false, true] {
            for given in 0..8 {
                for received in 0..8 {
                    let f = &mut w.social.friends[0];
                    (f.online, f.rights_given, f.rights_has) = (online, given, received);
                    let allowed = online && received & 2 != 0;
                    assert_eq!(w.can_locate_avatar(id), allowed);
                    assert_eq!(w.locate_avatar(id, false), allowed);
                    let out = w.take_map_commands();
                    assert_eq!(out.iter().any(|c| matches!(c, NetCommand::FindAgent(i) if *i == id)), allowed);
                    assert!(w.avatar_map_position(id).is_none(), "map rights do not enable nearby actions");
                    w.map.clear_track();
                    w.map.take_commands();
                }
            }
        }
        w.social.friends.clear();
        assert!(!w.locate_avatar(id, true));
        assert!(w.take_map_commands().is_empty());
    }

    #[test]
    fn remote_friend_map_action_tracks_without_teleporting() {
        let (mut w, id) = remote_friend();
        assert!(w.locate_avatar(id, false));
        assert!(matches!(&w.take_map_commands()[..], [NetCommand::TrackAgent(a), NetCommand::FindAgent(b)] if *a == id && *b == id));
        w.apply(aurora_net::NetEvent::AgentFound {
            prey: id,
            x: 256_010.0,
            y: 256_266.0,
        });
        w.map.apply_blocks(vec![yiff()]);
        let t = w.map.track.as_ref().expect("remote friend located");
        assert_eq!((t.x, t.y, t.label.as_str()), (256_010.0, 256_266.0, "Remote friend"));
        assert!(w.take_map_commands().iter().all(|c| !matches!(c, NetCommand::TeleportTo { .. })));
        w.map.focus_track = false;
        assert!(w.locate_avatar(id, false));
        assert!(w.map.focus_track, "an explicit map action recenters an already tracked friend");
        assert!(w.take_map_commands().is_empty(), "reuse the active lookup without another request");
    }

    #[test]
    fn remote_friend_altitude_never_inherits_our_skybox_or_previous_destination() {
        for teleport in [false, true] {
            for known_region in [false, true] {
                let (mut w, id) = remote_friend();
                w.agent.position.z = 3000.0;
                if known_region {
                    w.map.apply_blocks(vec![yiff()]);
                }
                w.map.track_location(256_010.0, 256_266.0, 3500.0, false);
                w.take_map_commands();
                assert!(w.locate_avatar(id, teleport));
                w.take_map_commands();
                w.apply(aurora_net::NetEvent::AgentFound {
                    prey: id,
                    x: 256_010.0,
                    y: 256_266.0,
                });
                let mut out = w.take_map_commands();
                w.map.apply_blocks(vec![yiff()]);
                out.extend(w.take_map_commands());
                assert_eq!(w.map.track.as_ref().map(|t| t.z), Some(0.0));
                assert!(!w.map.avatar.as_ref().unwrap().altitude_known);
                let heights: Vec<_> = out
                    .iter()
                    .filter_map(|c| match c {
                        NetCommand::TeleportTo { position, .. } => Some(position.z),
                        _ => None,
                    })
                    .collect();
                assert_eq!(heights, if teleport { vec![0.0] } else { vec![] });
            }
        }
    }

    /// A friend followed on the map, around us in a region that is not ours:
    /// the world, the friend and that region.
    fn followed_friend_next_door() -> (super::super::World, Uuid, aurora_net::RegionHandle) {
        let (mut w, id) = remote_friend();
        w.main_region = Some(aurora_net::origin_to_handle(256_000, 256_000));
        let handle = aurora_net::origin_to_handle(256_000, 256_256);
        assert!(w.locate_avatar(id, false));
        (w, id, handle)
    }

    /// The tracked point after a coarse update that has the friend at `at`.
    fn tracked_after_coarse(w: &mut super::super::World, id: Uuid, handle: aurora_net::RegionHandle, at: glam::Vec3) -> (f64, f64, f32) {
        w.apply(aurora_net::NetEvent::CoarseLocations {
            handle,
            positions: vec![(id, at)],
        });
        let t = w.map.track.as_ref().expect("the friend is on the map");
        (t.x, t.y, t.z)
    }

    /// Issue #7221: a seated avatar's position is relative to the seat. Used
    /// as a place in the region, it took the marker to the region's corner.
    #[test]
    fn a_followed_friend_who_sits_stays_at_the_seat_after_a_coarse_update() {
        let (mut w, id, handle) = followed_friend_next_door();
        let mut seat = crate::demo::action_avatar(false);
        seat.local_id = 970;
        seat.full_id = Uuid::from_u128(970);
        seat.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        seat.position = glam::Vec3::new(200.0, 180.0, 2500.0);
        seat.rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let mut avatar = crate::demo::action_avatar(false);
        avatar.full_id = id;
        avatar.parent_id = seat.local_id;
        avatar.position = glam::Vec3::new(2.0, -1.0, 0.5);
        let coarse = glam::Vec3::new(201.0, 182.0, 1020.0);

        // the seat is not loaded: only the coarse position is a place
        w.objects.upsert_at(handle, avatar, Some(Instant::now()), Instant::now());
        assert_eq!(tracked_after_coarse(&mut w, id, handle, coarse), (256_201.0, 256_438.0, 1020.0));

        // the seat is there: the exact place, through its rotation
        w.objects.upsert_at(handle, seat, Some(Instant::now()), Instant::now());
        let (x, y, z) = tracked_after_coarse(&mut w, id, handle, coarse);
        assert!((x - 256_201.0).abs() < 0.01 && (y - 256_438.0).abs() < 0.01, "at the seat: {x} {y}");
        assert!((z - 2500.5).abs() < 0.01, "the exact height, above the coarse ceiling: {z}");
    }

    /// A vehicle that crosses to another region is sent by the new one before
    /// its riders, who keep their old key until then: the place is in the
    /// vehicle's region, never in the one the rider's key still names.
    #[test]
    fn a_rider_whose_vehicle_crossed_first_is_in_the_vehicles_region() {
        let (mut w, id, left) = followed_friend_next_door();
        let entered = aurora_net::origin_to_handle(256_256, 256_256);
        let vehicle = |local_id: u32, x: f32| {
            let mut v = crate::demo::action_avatar(false);
            v.local_id = local_id;
            v.full_id = Uuid::from_u128(970);
            v.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            v.position = glam::Vec3::new(x, 100.0, 30.0);
            v.rotation = glam::Quat::IDENTITY;
            v
        };
        let mut rider = crate::demo::action_avatar(false);
        rider.full_id = id;
        rider.parent_id = 970;
        rider.position = glam::Vec3::new(1.0, 0.0, 0.5);
        w.objects.upsert_at(left, vehicle(970, 254.0), Some(Instant::now()), Instant::now());
        w.objects.upsert_at(left, rider, Some(Instant::now()), Instant::now());
        w.objects.upsert_at(entered, vehicle(50, 2.0), Some(Instant::now()), Instant::now());

        // the radar and the map teleports: 3 m into the region entered
        assert_eq!(w.avatar_map_position(id), Some(glam::Vec3::new(259.0, 356.0, 30.5)));
        // the region entered names the friend: the exact place, in it
        let coarse = glam::Vec3::new(4.0, 100.0, 28.0);
        assert_eq!(tracked_after_coarse(&mut w, id, entered, coarse), (256_259.0, 256_356.0, 30.5));
        // a late word of the region left: its own coarse place, never the
        // place in the region entered counted from the wrong corner
        let coarse = glam::Vec3::new(255.0, 100.0, 28.0);
        assert_eq!(tracked_after_coarse(&mut w, id, left, coarse), (256_255.0, 256_356.0, 28.0));
    }

    #[test]
    fn a_followed_friend_who_stands_keeps_the_exact_place_after_a_coarse_update() {
        for height in [25.5, 2048.0] {
            let (mut w, id, handle) = followed_friend_next_door();
            let mut avatar = crate::demo::action_avatar(false);
            avatar.full_id = id;
            avatar.position = glam::Vec3::new(12.5, 10.25, height);
            w.objects.upsert_at(handle, avatar, Some(Instant::now()), Instant::now());
            let coarse = glam::Vec3::new(12.0, 10.0, f32::min(height, 1020.0));
            assert_eq!(tracked_after_coarse(&mut w, id, handle, coarse), (256_012.5, 256_266.25, height));
        }
    }

    #[test]
    fn mapped_friend_uses_target_altitude_and_updates_from_coarse_locations() {
        let (mut w, id) = remote_friend();
        let handle = aurora_net::origin_to_handle(256_000, 256_256);
        w.main_region = Some(handle);
        w.agent.position.z = 3000.0;
        w.coarse.insert(handle, vec![(id, glam::Vec3::new(10.0, 10.0, 20.0))]);
        w.locate_avatar(id, false);
        w.apply(aurora_net::NetEvent::AgentFound {
            prey: id,
            x: 256_010.0,
            y: 256_266.0,
        });
        assert_eq!(w.map.track.as_ref().map(|t| t.z), Some(20.0));
        assert!(w.map.avatar.as_ref().unwrap().altitude_known);
        w.apply(aurora_net::NetEvent::CoarseLocations {
            handle,
            positions: vec![(id, glam::Vec3::new(12.0, 10.0, 24.0))],
        });
        assert_eq!(w.map.track.as_ref().map(|t| (t.x, t.z)), Some((256_012.0, 24.0)));
        let mut avatar = crate::demo::action_avatar(false);
        avatar.full_id = id;
        avatar.position = glam::Vec3::new(12.0, 10.0, 2048.0);
        w.objects.upsert_at(handle, avatar, Some(Instant::now()), Instant::now());
        w.apply(aurora_net::NetEvent::CoarseLocations {
            handle,
            positions: vec![(id, glam::Vec3::new(12.0, 10.0, 1020.0))],
        });
        assert_eq!(
            w.map.track.as_ref().map(|t| t.z),
            Some(2048.0),
            "a coarse update cannot lower a known exact height"
        );
        // A distant reply cannot borrow Z from an old local position.
        w.apply(aurora_net::NetEvent::AgentFound {
            prey: id,
            x: 300_010.0,
            y: 300_266.0,
        });
        assert_eq!(w.map.track.as_ref().map(|t| t.z), Some(0.0));
        assert!(!w.map.avatar.as_ref().unwrap().altitude_known);
    }

    #[test]
    fn friend_altitude_override_is_scoped_to_the_friend_and_explicit_action() {
        let mut m = WorldMap::default();
        let id = Uuid::from_u128(7);
        m.track_avatar(id, "Remote friend");
        m.agent_found(id, 256_010.0, 256_266.0, None);
        m.set_track_altitude(2000.0);
        m.agent_found(id, 256_010.0, 256_266.0, None);
        assert_eq!(m.track.as_ref().map(|t| t.z), Some(2000.0));
        m.teleport_to_avatar(id, "Remote friend");
        m.agent_found(id, 256_010.0, 256_266.0, None);
        assert_eq!(m.track.as_ref().map(|t| t.z), Some(0.0));
        m.set_track_altitude(3000.0);
        let other = Uuid::from_u128(8);
        m.track_avatar(other, "Other friend");
        m.agent_found(other, 256_010.0, 256_266.0, None);
        assert_eq!(m.track.as_ref().map(|t| t.z), Some(0.0));
    }

    #[test]
    fn contact_teleport_with_known_position_retains_the_friend_for_arrival_flight() {
        let target = aurora_net::origin_to_handle(256_000, 256_256);
        for main in [target, aurora_net::origin_to_handle(256_000, 256_000)] {
            let (mut w, id) = remote_friend();
            w.main_region = Some(main);
            w.map.apply_blocks(vec![yiff()]);
            w.coarse.insert(target, vec![(id, glam::Vec3::new(10.0, 10.0, 25.0))]);
            assert!(w.locate_avatar(id, true));
            assert!(w.map.avatar.is_none(), "the direct action tracks a position");
            let out = w.take_map_commands();
            let command = out.iter().find(|c| matches!(c, NetCommand::TeleportTo { .. })).unwrap();
            assert_eq!(w.friend_teleport_avatar(command), Some(id));
            assert!(w.prepare_friend_join(command).is_none(), "a known height needs no second hop");
            assert!(out.iter().all(|c| !matches!(c, NetCommand::FindAgent(_))));
            w.social.friends[0].rights_has = 0;
            assert_eq!(w.friend_teleport_avatar(command), None, "recheck received rights");
            w.social.friends[0].rights_has = super::super::social::rights::MAP_LOCATION;
            w.map.set_track_altitude(30.0);
            assert_eq!(w.friend_teleport_avatar(command), None, "an explicit height ends the friend intent");
            w.locate_avatar(id, true);
            w.map.clear_track();
            assert_eq!(
                w.friend_teleport_avatar(command),
                None,
                "a cleared destination cannot retain the friend"
            );
        }
    }

    #[test]
    fn mapped_friend_with_known_height_keeps_flight_intent_until_an_explicit_destination() {
        let (mut w, id) = remote_friend();
        w.main_region = Some(aurora_net::origin_to_handle(256_000, 256_000));
        w.map.apply_blocks(vec![yiff()]);
        w.map.track_avatar(id, "Remote friend");
        w.map.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
        let command = teleport_command(256_010.0, 256_266.0, 25.0);
        assert_eq!(w.friend_teleport_avatar(&command), Some(id));
        assert!(w.prepare_friend_join(&command).is_none());
        assert_eq!(w.friend_teleport_avatar(&teleport_command(256_020.0, 256_266.0, 25.0)), None);
        assert_eq!(
            w.friend_teleport_avatar(&NetCommand::AcceptLure {
                lure_id: id,
                godlike: false
            }),
            None
        );
        w.map.set_track_altitude(25.0);
        assert_eq!(w.friend_teleport_avatar(&command), None);
    }

    #[test]
    fn remote_friend_teleport_waits_for_the_matching_reply_and_region_only_once() {
        for known in [false, true] {
            let (mut w, id) = remote_friend();
            if known {
                w.map.apply_blocks(vec![yiff()]);
            }
            assert!(w.locate_avatar(id, true));
            assert!(matches!(&w.take_map_commands()[..], [NetCommand::TrackAgent(a), NetCommand::FindAgent(b)] if *a == id && *b == id));
            w.map.agent_found(Uuid::from_u128(8), 256_010.0, 256_266.0, Some(25.0));
            assert!(w.map.track.is_none());
            w.map.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
            let mut out = w.take_map_commands();
            // Duplicate replies cannot cancel or repeat a pending teleport.
            w.map.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
            w.map.apply_blocks(vec![yiff()]);
            out.extend(w.take_map_commands());
            let teleports: Vec<_> = out.iter().filter(|c| matches!(c, NetCommand::TeleportTo { .. })).collect();
            assert_eq!(teleports.len(), 1, "known region: {known}: {out:?}");
            assert!(matches!(teleports[0], NetCommand::TeleportTo { position, .. } if *position == glam::Vec3::new(10.0, 10.0, 25.0)));
            w.map.agent_found(id, 256_020.0, 256_270.0, Some(25.0));
            assert!(w.take_map_commands().iter().all(|c| !matches!(c, NetCommand::TeleportTo { .. })));
        }
    }

    #[test]
    fn remote_friend_revocation_cancels_pending_and_queued_teleports() {
        for phase in 0..3 {
            for offline in [false, true] {
                let (mut w, id) = remote_friend();
                w.map.apply_blocks(vec![yiff()]);
                w.locate_avatar(id, true);
                if phase > 0 {
                    w.take_map_commands();
                }
                if phase == 2 {
                    w.map.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
                }
                if offline {
                    w.social.set_online(&[id], false);
                } else {
                    w.apply(aurora_net::NetEvent::UserRights {
                        agent: id,
                        rights: vec![(w.agent_id, 0)],
                    });
                }
                let out = w.take_map_commands();
                assert!(
                    out.iter()
                        .all(|c| !matches!(c, NetCommand::TeleportTo { .. } | NetCommand::FindAgent(_)))
                );
                assert!(w.map.avatar.is_none() && w.map.track.is_none());
                w.map.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
                assert!(w.map.track.is_none(), "late reply must not recreate a revoked track");
            }
        }
    }

    #[test]
    fn remote_friend_teleport_expires_or_is_cancelled_by_map_navigation() {
        let id = Uuid::from_u128(7);
        for cancel in 0..4 {
            let mut m = WorldMap::default();
            m.apply_blocks(vec![yiff()]);
            m.teleport_to_avatar(id, "Remote friend");
            m.take_commands();
            match cancel {
                0 => *m.avatar.as_mut().unwrap().teleport.as_mut().unwrap() -= FIND_AGENT_EVERY,
                1 => m.track_avatar(id, "Remote friend"),
                2 => m.clear_track(),
                _ => m.track_location(256_010.0, 256_266.0, 25.0, false),
            }
            m.agent_found(id, 256_010.0, 256_266.0, Some(25.0));
            assert!(m.take_commands().iter().all(|c| !matches!(c, NetCommand::TeleportTo { .. })));
        }
    }

    #[test]
    fn nearby_avatar_location_still_works_without_friendship() {
        let (mut w, id) = remote_friend();
        let handle = aurora_net::origin_to_handle(256_000, 256_256);
        let p = glam::Vec3::new(20.0, 40.0, 25.0);
        w.main_region = Some(handle);
        w.coarse.insert(handle, vec![(id, p)]);
        w.social.friends.clear();
        assert_eq!(w.avatar_map_position(id), Some(p));
        let (ox, oy) = w.main_origin().unwrap();
        assert!(w.can_locate_avatar(id));
        for teleport in [false, true] {
            assert!(w.locate_avatar(id, teleport));
            let t = w.map.track.as_ref().unwrap();
            // a teleport lands 2 m above the avatar, as Firestorm's does
            let z = if teleport { p.z + TELEPORT_TO_ABOVE } else { p.z };
            assert_eq!((t.x, t.y, t.z), (ox as f64 + p.x as f64, oy as f64 + p.y as f64, z));
            assert!(w.map.avatar.is_none());
            assert!(w.take_map_commands().iter().all(|c| !matches!(c, NetCommand::FindAgent(_))));
        }
    }

    /// #4231. A coarse location at 0 or 1020 m has no height: the teleport
    /// used to go to the ground under the avatar, or to 1020 m, and say
    /// nothing. It is refused, as FSRadar::teleportToAvatar refuses it,
    /// unless the radar has the height from the bridge.
    #[test]
    fn a_teleport_to_an_avatar_whose_height_nobody_knows_is_refused() {
        let teleports = |w: &mut super::super::World| {
            w.take_map_commands()
                .into_iter()
                .filter_map(|c| match c {
                    NetCommand::TeleportTo { position, .. } => Some(position),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let ours = aurora_net::origin_to_handle(256_000, 256_256);
        for unknown in [0.0, 1020.0] {
            for friend in [false, true] {
                let (mut w, id) = remote_friend();
                w.main_region = Some(ours);
                w.map.apply_blocks(vec![yiff()]);
                w.coarse.insert(ours, vec![(id, glam::Vec3::new(20.0, 40.0, unknown))]);
                if !friend {
                    w.social.friends.clear();
                }
                assert!(!w.locate_avatar(id, true), "height {unknown}, friend {friend}");
                assert!(teleports(&mut w).is_empty());
                assert!(w.map.track.is_none() && w.map.avatar.is_none(), "nothing is tracked instead");
                // the radar has it from the bridge: 2 m above that
                let seen = glam::Vec3::new(20.5, 40.5, 2500.0);
                assert!(w.locate_avatar_from(id, true, Some(seen)));
                assert_eq!(teleports(&mut w), [seen + glam::Vec3::Z * TELEPORT_TO_ABOVE]);
                // and its place on the map needs no height
                w.social.friends.clear();
                assert!(w.locate_avatar(id, false));
                assert!(w.map.track.as_ref().is_some_and(|t| t.z == unknown));
            }
        }
    }

    /// Our own extension stays as it was: a friend who shows us where they
    /// are is joined in the region next to ours at the height the server
    /// gives, and anyone else there is refused like in our own region.
    #[test]
    fn a_friend_in_the_next_region_is_joined_at_the_height_the_server_gives() {
        let ours = aurora_net::origin_to_handle(256_000, 256_000);
        let next = aurora_net::origin_to_handle(256_000, 256_256);
        for friend in [false, true] {
            let (mut w, id) = remote_friend();
            w.main_region = Some(ours);
            w.map.apply_blocks(vec![yiff()]);
            w.coarse.insert(next, vec![(id, glam::Vec3::new(20.0, 40.0, 1020.0))]);
            if !friend {
                w.social.friends.clear();
            }
            assert_eq!(w.locate_avatar(id, true), friend);
            let out = w.take_map_commands();
            let teleport = out.iter().find(|c| matches!(c, NetCommand::TeleportTo { .. }));
            assert_eq!(teleport.is_some(), friend);
            if let Some(command) = teleport {
                assert!(matches!(command, NetCommand::TeleportTo { position, .. } if position.z == 1020.0));
                assert_eq!(w.friend_teleport_avatar(command), Some(id));
            }
        }
    }

    #[test]
    fn showing_a_place_centres_the_map_and_tracking_alone_does_not() {
        let mut m = WorldMap::default();
        m.track_location(256_010.0, 256_266.0, 25.0, false);
        assert!(!m.focus_track, "a beacon set from the minimap leaves the map where it is");
        m.show_location(256_010.0, 256_266.0, 25.0);
        assert!(m.focus_track);
        assert!(m.track.as_ref().is_some_and(|t| t.pending), "its region is still unknown");
        assert!(
            m.out.iter().all(|c| !matches!(c, NetCommand::TeleportTo { .. })),
            "showing a place never teleports"
        );
        m.apply_blocks(vec![yiff()]);
        assert!(m.focus_track, "still to centre, now that the region is known");
        assert!(m.track.as_ref().is_some_and(|t| !t.pending));
    }

    #[test]
    fn a_place_link_waits_for_its_region_before_centring() {
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        m.show_location(256_010.0, 256_266.0, 25.0);
        assert_eq!(m.focus_target(), Some((256_010.0, 256_266.0)));
        // trackURL of a region not known yet: the previous place stays
        // tracked meanwhile, the map must not centre on it
        m.show_region("Elsewhere", glam::Vec3::new(10.0, 20.0, 30.0));
        assert!(m.track.as_ref().is_some_and(|t| (t.x, t.y) == (256_010.0, 256_266.0)));
        assert_eq!(m.focus_target(), None);
        let mut elsewhere = yiff();
        elsewhere.x += 1;
        elsewhere.name = "Elsewhere".into();
        m.apply_blocks(vec![elsewhere]);
        assert_eq!(m.focus_target(), Some((256_266.0, 256_276.0)));
    }

    #[test]
    fn a_newer_track_drops_a_place_link_still_asked_by_name() {
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        m.show_region("Elsewhere", glam::Vec3::new(10.0, 20.0, 30.0));
        m.show_location(256_010.0, 256_266.0, 25.0);
        assert_eq!(m.focus_target(), Some((256_010.0, 256_266.0)));
        // the late answer to the link does not replace the newer place
        let mut elsewhere = yiff();
        elsewhere.x += 1;
        elsewhere.name = "Elsewhere".into();
        m.apply_blocks(vec![elsewhere]);
        assert!(m.track.as_ref().is_some_and(|t| (t.x, t.y) == (256_010.0, 256_266.0)));
    }

    #[test]
    fn clearing_a_pending_place_does_not_recreate_it_when_the_reply_arrives() {
        let mut m = WorldMap::default();
        m.map_destination("YIFF", glam::Vec3::new(10.0, 20.0, 30.0), aurora_net::beacon::FOCUS_MAP);
        m.clear_track();
        m.apply_blocks(vec![yiff()]);
        assert!(m.track.is_none());
        assert!(!m.focus_track);
    }

    #[test]
    fn arrival_keeps_the_existing_horizontal_and_vertical_thresholds() {
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        m.track_region("YIFF", glam::Vec3::new(10.0, 20.0, 30.0));
        let t = m.track.as_ref().expect("tracked").clone();
        m.check_arrival(t.x + 3.0, t.y, t.z);
        assert!(m.track.is_some());
        m.check_arrival(t.x, t.y, t.z + 6.0);
        assert!(m.track.is_some());
        m.check_arrival(t.x + 2.9, t.y, t.z + 5.9);
        assert!(m.track.is_none());
    }

    #[test]
    fn home_from_login() {
        let mut m = WorldMap::default();
        m.set_home_from_login("{'region_handle':[r256000, r256512], 'position':[r33.5, r40, r22.75], 'look_at':[r1, r0, r0]}");
        assert_eq!(m.home, Some((256033.5, 256552.0, 22.75)));
    }

    #[test]
    fn place_link_waits_for_its_region() {
        let mut m = WorldMap::default();
        assert_eq!(m.region_by_name("Ahern"), None);
        m.track_region("Ahern", glam::Vec3::new(10.0, 20.0, 30.0));
        assert!(matches!(&m.take_commands()[..], [NetCommand::MapNameRequest { name }] if name == "ahern"));
        assert!(m.track.is_none());
        m.apply_blocks(vec![MapBlock {
            x: 1000,
            y: 1001,
            name: "Ahern".into(),
            access: 13,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: uuid::Uuid::nil(),
            size_x: 256,
            size_y: 256,
        }]);
        let t = m.track.as_ref().expect("tracked");
        assert_eq!((t.x, t.y, t.z), (256010.0, 256276.0, 30.0));
        assert_eq!(m.region_by_name(" AHERN "), Some((1000, 1001)));
        // known now: tracked at once
        m.track = None;
        m.track_region("ahern", glam::Vec3::new(1.0, 2.0, 3.0));
        assert!(m.take_commands().iter().all(|c| !matches!(c, NetCommand::MapNameRequest { .. })));
        assert!(m.track.is_some());
    }

    #[test]
    fn the_name_search_terminator_is_not_a_region() {
        let block = |x, y, name: &str, access| MapBlock {
            x,
            y,
            name: name.into(),
            access,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: uuid::Uuid::nil(),
            size_x: 256,
            size_y: 256,
        };
        let mut m = WorldMap::default();
        m.track_region("alphatribe island", glam::Vec3::new(168.0, 34.0, 21.0));
        m.take_commands();
        // the reply to MapNameRequest: the match, then the closing block
        // that repeats the requested name with access 255
        m.apply_blocks(vec![
            block(1000, 1001, "Alphatribe Island", SIM_ACCESS_PG),
            block(0, 0, "alphatribe island", SIM_ACCESS_NONE),
        ]);
        assert_eq!(m.sims.len(), 1);
        assert!(!m.sims.contains_key(&(0, 0)));
        assert!(!m.null_sims.contains(&(0, 0)), "a named block says nothing of its slot");
        assert_eq!(m.region_by_name("alphatribe island"), Some((1000, 1001)));
        let t = m.track.as_ref().expect("tracked");
        assert_eq!((t.x, t.y), (256_168.0, 256_290.0));
        // nor does it replace a region already known at its slot
        m.apply_blocks(vec![block(1000, 1001, "alphatribe island", SIM_ACCESS_NONE)]);
        assert_eq!(m.sims[&(1000, 1001)].access, SIM_ACCESS_PG);
        // a spot waiting for its slot is invalid when a named block of this
        // access answers for it, as for an unnamed one
        m.track_location(2000.0 * 256.0 + 10.0, 2000.0 * 256.0 + 20.0, 30.0, true);
        m.take_commands();
        m.apply_blocks(vec![block(2000, 2000, "somewhere", SIM_ACCESS_NONE)]);
        let t = m.track.as_ref().expect("tracked");
        assert!(!t.pending && t.invalid);
        assert!(!t.teleport);
        assert!(m.take_commands().is_empty(), "no teleport to a missing region");
    }

    #[test]
    fn a_followed_friend_is_asked_again_and_dropped_by_a_new_track() {
        let friend = Uuid::from_u128(7);
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        m.track_avatar(friend, "Nova");
        assert!(matches!(
            &m.take_commands()[..],
            [NetCommand::TrackAgent(a), NetCommand::FindAgent(b)] if *a == friend && *b == friend
        ));
        // asked once: the same friend again sends nothing
        m.track_avatar(friend, "Nova");
        assert!(m.take_commands().is_empty());
        assert!(m.track.is_none() && m.focus_track);
        // somebody else's answer is not ours
        m.agent_found(Uuid::from_u128(8), 256_010.0, 256_266.0, Some(25.0));
        assert!(m.track.is_none());
        m.agent_found(friend, 256_010.0, 256_266.0, Some(25.0));
        let t = m.track.as_ref().expect("following");
        assert_eq!((t.x, t.y, t.z, t.label.as_str()), (256_010.0, 256_266.0, 25.0, "Nova"));
        assert!(m.avatar.as_ref().is_some_and(|a| a.found));
        // a friend is not dropped on arrival, the height of the card stays
        m.check_arrival(256_010.0, 256_266.0, 25.0);
        assert!(m.track.is_some());
        m.set_track_altitude(40.0);
        m.agent_found(friend, 256_020.0, 256_270.0, Some(25.0));
        assert_eq!(m.track.as_ref().map(|t| (t.x, t.z)), Some((256_020.0, 40.0)));
        // FIND_FREQUENCY: asked again later
        m.avatar.as_mut().expect("following").asked -= FIND_AGENT_EVERY;
        assert!(matches!(&m.take_commands()[..], [NetCommand::FindAgent(a)] if *a == friend));
        assert!(m.take_commands().is_empty());
        // a spot clicked on the map ends the following
        m.track_location(256_100.0, 256_300.0, 20.0, false);
        assert!(m.avatar.is_none());
        assert!(matches!(&m.take_commands()[..], [NetCommand::TrackAgent(a)] if a.is_nil()));
        m.track_avatar(friend, "Nova");
        m.take_commands();
        m.clear_track();
        assert!(m.track.is_none() && m.avatar.is_none());
        assert!(matches!(&m.take_commands()[..], [NetCommand::TrackAgent(a)] if a.is_nil()));
    }

    #[test]
    fn the_parcel_of_a_spot_is_asked_once_like_firestorm() {
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        m.track_location(256_010.0, 256_266.0, 25.0, false);
        m.take_commands();
        m.want_track_parcel();
        m.want_track_parcel();
        let asked = m.take_commands();
        let [NetCommand::RemoteParcelRequest { handle, position, .. }] = &asked[..] else {
            panic!("one RemoteParcelRequest: {asked:?}");
        };
        assert_eq!(*handle, aurora_net::origin_to_handle(256_000, 256_256));
        assert_eq!(*position, glam::Vec3::new(10.0, 10.0, 25.0));
        let parcel = Uuid::from_u128(9);
        // another point's answer is not ours
        m.apply_remote_parcel(*handle, glam::Vec3::ZERO, Some(parcel));
        assert_eq!(m.track_parcel_id(), None);
        m.apply_remote_parcel(*handle, *position, Some(parcel));
        assert!(matches!(&m.take_commands()[..], [NetCommand::ParcelInfoRequest(p)] if *p == parcel));
        assert_eq!(m.track_parcel_id(), Some(parcel));
        // another spot: asked again, the former parcel is not its
        m.track_location(256_100.0, 256_300.0, 25.0, false);
        assert_eq!(m.track_parcel_id(), None);
        m.want_track_parcel();
        assert!(matches!(&m.take_commands()[..], [NetCommand::RemoteParcelRequest { .. }]));
    }

    fn yiff() -> MapBlock {
        MapBlock {
            x: 1000,
            y: 1001,
            name: "YIFF".into(),
            access: 21,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: uuid::Uuid::nil(),
            size_x: 256,
            size_y: 256,
        }
    }

    #[test]
    fn map_destination_tracks_whole_metres_and_only_shows_the_map() {
        use aurora_net::beacon::{FOCUS_MAP, SHOW_MAP};
        let mut m = WorldMap::default();
        m.apply_blocks(vec![yiff()]);
        // trackURL: (S32) of each coordinate, height within 0..4096 m
        assert!(m.map_destination("yiff", glam::Vec3::new(168.9, 149.6, 5000.7), SHOW_MAP | FOCUS_MAP));
        let t = m.track.as_ref().expect("tracked");
        assert_eq!((t.x, t.y, t.z, t.teleport), (256168.0, 256405.0, 4096.0, false));
        assert!(m.focus_track);
        assert!(m.take_commands().iter().all(|c| !matches!(c, NetCommand::TeleportTo { .. })));
        // without BEACON_SHOW_MAP the place is tracked, the map stays closed
        assert!(!m.map_destination("YIFF", glam::Vec3::new(10.0, 20.0, 30.0), FOCUS_MAP));
        assert!(!m.focus_track);
        assert_eq!(m.track.as_ref().map(|t| (t.x, t.y)), Some((256010.0, 256276.0)));
        assert!(m.map_destination("YIFF", glam::Vec3::new(10.0, 20.0, -3.0), SHOW_MAP));
        assert!(!m.focus_track);
        assert_eq!(m.track.as_ref().map(|t| t.z), Some(0.0));
    }

    #[test]
    fn map_destination_in_an_unknown_region_waits_for_it_before_centring() {
        let mut m = WorldMap::default();
        assert!(m.map_destination(
            "YIFF",
            glam::Vec3::new(168.0, 149.0, 118.0),
            aurora_net::beacon::SHOW_MAP | aurora_net::beacon::FOCUS_MAP
        ));
        assert!(matches!(&m.take_commands()[..], [NetCommand::MapNameRequest { name }] if name == "yiff"));
        assert!(m.track.is_none() && m.focus_track);
        m.apply_blocks(vec![yiff()]);
        let t = m.track.as_ref().expect("tracked once the region is known");
        assert_eq!((t.x, t.y, t.z), (256168.0, 256405.0, 118.0));
        assert!(m.focus_track, "the open map centres on it next frame");
    }

    fn lookups(m: &mut WorldMap) -> Vec<String> {
        m.take_commands()
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::MapNameRequest { name } => Some(name),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_region_rating_is_asked_once_and_learnt_from_the_answer() {
        let mut m = WorldMap::default();
        assert_eq!(m.ratings.want("YIFF"), None);
        assert_eq!(m.ratings.want(" yiff "), None);
        assert_eq!(lookups(&mut m), vec!["yiff".to_owned()]);
        // shown again before and after the answer: never asked again
        assert_eq!(m.ratings.want("Yiff"), None);
        assert!(lookups(&mut m).is_empty());
        m.apply_blocks(vec![yiff()]);
        assert_eq!(m.ratings.want("yiff"), Some(21));
        assert_eq!(m.ratings.get("YIFF"), Some(21));
        assert!(lookups(&mut m).is_empty());
    }

    #[test]
    fn known_regions_are_never_asked() {
        let mut m = WorldMap::default();
        m.ratings.learn("Aurora Démo", 13);
        m.apply_blocks(vec![yiff()]);
        assert_eq!(m.ratings.want("aurora démo"), Some(13));
        assert_eq!(m.ratings.want("Yiff"), Some(21));
        assert_eq!(m.ratings.want(""), None);
        assert!(lookups(&mut m).is_empty());
    }

    #[test]
    fn a_burst_of_links_is_asked_a_few_a_second() {
        let mut r = RegionRatings::default();
        for i in 0..10 {
            r.want(&format!("Region {i}"));
        }
        let t0 = Instant::now();
        let step = Duration::from_secs(1) / RATING_REQUESTS_PER_SECOND;
        assert!(r.next_request(t0).is_some());
        assert!(r.next_request(t0).is_none());
        assert!(r.next_request(t0 + step / 2).is_none());
        // over one second, RATING_REQUESTS_PER_SECOND names at most
        let sent = (1..=RATING_REQUESTS_PER_SECOND)
            .filter(|k| r.next_request(t0 + step * *k).is_some())
            .count() as u32;
        assert_eq!(sent, RATING_REQUESTS_PER_SECOND);
        let Some(NetCommand::MapNameRequest { name }) = r.next_request(t0 + step * 10) else {
            panic!("the queue keeps its order");
        };
        assert_eq!(name, format!("region {}", RATING_REQUESTS_PER_SECOND + 1));
    }

    #[test]
    fn a_full_queue_drops_its_oldest_names_which_may_be_asked_again() {
        let mut r = RegionRatings::default();
        for i in 0..RATING_QUEUE_MAX + 2 {
            r.want(&format!("r{i}"));
        }
        assert_eq!(r.queue.len(), RATING_QUEUE_MAX);
        assert_eq!(r.queue.front().map(String::as_str), Some("r2"));
        // dropped before being asked: its link asks it again
        r.want("r0");
        assert_eq!(r.queue.back().map(String::as_str), Some("r0"));
        assert_eq!(r.queue.len(), RATING_QUEUE_MAX);
    }

    #[test]
    fn overlay_quarters() {
        let mut m = WorldMap::default();
        m.apply_overlay(1, (256, 256), 2, &[7; 1024]);
        let o = &m.overlays[&1];
        assert_eq!((o.0, o.1, o.2.len()), (64, 64, 4096));
        assert_eq!(o.2[2047], 0);
        assert_eq!(o.2[2048], 7);
        assert_eq!(o.2[3071], 7);
        assert_eq!(o.2[3072], 0);
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::*;

    #[test]
    fn every_chunk_of_a_large_region_lands_in_its_place() {
        let mut map = WorldMap::default();
        for sequence in 0..16u8 {
            map.apply_overlay(1, (512, 512), i32::from(sequence), &[sequence + 1; 1024]);
        }
        let (cx, cy, cells) = &map.overlays[&1];
        assert_eq!((*cx, *cy, cells.len()), (128, 128, 16384));
        assert_eq!((cells[0], cells[1024], cells[15 * 1024], cells[16383]), (1, 2, 16, 16));
    }

    #[test]
    fn a_place_in_a_large_region_is_measured_from_its_corner() {
        let mut map = WorldMap::default();
        map.apply_blocks(vec![MapBlock {
            x: 1000,
            y: 1000,
            name: "Large".into(),
            access: 13,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: uuid::Uuid::nil(),
            size_x: 768,
            size_y: 512,
        }]);
        // the third 256 m slot east, the second north: 600 m and 300 m in
        assert_eq!(map.local_xy(256_600.0, 256_300.5), (600.0, 300.5));
        // a region not on the map yet: its 256 m slot, as before
        assert_eq!(map.local_xy(512_600.0, 512_300.5), (88.0, 44.5));
    }

    #[test]
    fn a_chunk_past_the_region_is_ignored() {
        let mut map = WorldMap::default();
        map.apply_overlay(1, (256, 256), 4, &[9; 1024]);
        map.apply_overlay(1, (256, 256), -1, &[7; 1024]);
        assert!(map.overlays[&1].2[1024..].iter().all(|cell| *cell == 0));
    }

    /// LLFloaterWorldMap::trackLocation (indra/newview/llfloaterworldmap.cpp):
    /// under RLVa `@showloc` the tracked spot is labelled "(Hidden)", on a
    /// known region and on one that answers later; the label stays as taken.
    #[test]
    fn showloc_labels_a_tracked_spot_hidden() {
        let block = MapBlock {
            x: 1000,
            y: 1001,
            name: "Track Test".into(),
            access: 21,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: uuid::Uuid::nil(),
            size_x: 256,
            size_y: 256,
        };
        let mut m = WorldMap {
            hide_location_labels: true,
            ..Default::default()
        };
        m.apply_blocks(vec![block.clone()]);
        m.track_location(1000.0 * 256.0 + 10.0, 1001.0 * 256.0 + 20.0, 30.0, false);
        assert_eq!(
            m.track.as_ref().map(|t| t.label.as_str()),
            Some(aurora_i18n::tr!("rlva-hidden-generic"))
        );
        let mut m = WorldMap {
            hide_location_labels: true,
            ..Default::default()
        };
        m.track_location(1000.0 * 256.0 + 10.0, 1001.0 * 256.0 + 20.0, 30.0, false);
        m.apply_blocks(vec![block.clone()]);
        assert_eq!(
            m.track.as_ref().map(|t| t.label.as_str()),
            Some(aurora_i18n::tr!("rlva-hidden-generic"))
        );
        m.hide_location_labels = false;
        m.apply_blocks(vec![block.clone()]);
        assert_eq!(
            m.track.as_ref().map(|t| t.label.as_str()),
            Some(aurora_i18n::tr!("rlva-hidden-generic"))
        );
        let mut m = WorldMap::default();
        m.apply_blocks(vec![block]);
        m.track_location(1000.0 * 256.0 + 10.0, 1001.0 * 256.0 + 20.0, 30.0, false);
        assert_eq!(m.track.as_ref().map(|t| t.label.as_str()), Some("Track Test (10, 20, 30)"));
    }
}

#[cfg(test)]
mod lookup_tests {
    use super::*;

    fn sim(name: &str, size_x: u32, size_y: u32) -> SimInfo {
        SimInfo {
            name: name.into(),
            access: SIM_ACCESS_PG,
            flags: 0,
            image: Uuid::nil(),
            size_x,
            size_y,
        }
    }

    fn block(x: u16, y: u16, name: &str, access: u8, size_x: u16, size_y: u16) -> MapBlock {
        MapBlock {
            x,
            y,
            name: name.into(),
            access,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: Uuid::nil(),
            size_x,
            size_y,
        }
    }

    /// The lookup before the large regions were kept apart: the cell's own
    /// region, else a walk over every region for one that spans the cell.
    fn walk(sims: &Sims, gx: u32, gy: u32) -> Option<(u32, u32)> {
        if sims.contains_key(&(gx, gy)) {
            return Some((gx, gy));
        }
        sims.iter()
            .find(|((x, y), s)| gx >= *x && gy >= *y && gx < x + s.size_x / 256 && gy < y + s.size_y / 256)
            .map(|(corner, _)| *corner)
    }

    /// `large` holds exactly the regions that span several cells, `widest`
    /// reaches them all, and every cell around reads as the walk reads it.
    fn check(sims: &Sims) {
        let expected: BTreeMap<(u32, u32), (u32, u32)> = sims
            .iter()
            .map(|(corner, s)| (*corner, (s.size_x / 256, s.size_y / 256)))
            .filter(|(_, cells)| cells.0.max(cells.1) > 1 && cells.0.min(cells.1) > 0)
            .collect();
        assert_eq!(sims.large, expected);
        assert!(expected.values().all(|cells| cells.0 <= sims.widest));
        assert!(!expected.is_empty() || sims.widest == 0, "nothing large: nothing to look at");
        for gy in 990..1050 {
            for gx in 990..1050 {
                assert_eq!(sims.at(gx, gy).map(|(corner, _)| corner), walk(sims, gx, gy), "cell ({gx}, {gy})");
            }
        }
    }

    /// No two of these span the same cell without one of them owning it,
    /// so the walk has one answer whatever the order of its table.
    fn grid() -> Sims {
        let mut sims = Sims::default();
        sims.insert((1000, 1001), sim("Small", 256, 256));
        sims.insert((1010, 1010), sim("Square", 1024, 1024));
        sims.insert((1020, 1000), sim("Wide", 768, 512));
        sims.insert((1030, 1005), sim("Tall", 256, 1024));
        // a region of its own inside the square one's span
        sims.insert((1012, 1011), sim("Inside", 256, 256));
        // wide and under 256 m north to south: no cell but its corner's
        sims.insert((1040, 1040), sim("Flat", 512, 128));
        // 272 m is still one cell
        sims.insert((1044, 1044), sim("Odd", 272, 272));
        sims
    }

    #[test]
    fn a_cell_reads_as_the_walk_over_every_region_read_it() {
        let sims = grid();
        check(&sims);
        let at = |gx, gy| sims.at(gx, gy).map(|(corner, s)| (corner, s.name.as_str()));
        // the cell's own region
        assert_eq!(at(1000, 1001), Some(((1000, 1001), "Small")));
        // a square large region: its corner, its far corner, and past it
        assert_eq!(at(1010, 1010), Some(((1010, 1010), "Square")));
        assert_eq!(at(1013, 1013), Some(((1010, 1010), "Square")));
        assert_eq!(at(1014, 1013), None);
        assert_eq!(at(1013, 1014), None);
        assert_eq!(at(1009, 1010), None);
        // rectangular ones: three cells by two, one by four
        assert_eq!(at(1022, 1001), Some(((1020, 1000), "Wide")));
        assert_eq!(at(1023, 1001), None);
        assert_eq!(at(1022, 1002), None);
        assert_eq!(at(1030, 1008), Some(((1030, 1005), "Tall")));
        assert_eq!(at(1031, 1006), None);
        // the exact cell wins over the large region that spans it
        assert_eq!(at(1012, 1011), Some(((1012, 1011), "Inside")));
        assert_eq!(at(1013, 1011), Some(((1010, 1010), "Square")));
        // no region at all
        assert_eq!(at(1041, 1040), None);
        assert_eq!(at(1045, 1044), None);
        assert_eq!(at(0, 0), None);
        assert_eq!(at(u32::MAX, u32::MAX), None);
    }

    #[test]
    fn a_position_reads_its_region_and_none_when_negative_or_not_a_number() {
        let map = WorldMap {
            sims: grid(),
            ..Default::default()
        };
        let at = |x, y| map.sim_at_global(x, y).map(|(corner, _)| corner);
        assert_eq!(at(256_010.0, 256_266.0), Some((1000, 1001)));
        // 1,000 m east and 900 m north of the square region's corner
        assert_eq!(at(259_560.0, 259_460.0), Some((1010, 1010)));
        assert_eq!(map.local_xy(259_560.0, 259_460.0), (1000.0, 900.0));
        assert_eq!(at(259_585.0, 259_460.0), None, "one metre past its east edge");
        for (x, y) in [
            (-1.0, 259_460.0),
            (259_560.0, -0.5),
            (f64::NAN, 259_460.0),
            (259_560.0, f64::NAN),
            (f64::NEG_INFINITY, 259_460.0),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert_eq!(at(x, y), None, "({x}, {y})");
        }
    }

    #[test]
    fn nothing_is_kept_apart_where_no_region_is_larger_than_256_m() {
        let mut map = WorldMap::default();
        map.apply_blocks(
            (0..40)
                .map(|i| block(1000 + i, 1000, &format!("Region {i}"), SIM_ACCESS_PG, 256, 256))
                .collect(),
        );
        assert_eq!(map.sims.len(), 40);
        assert!(map.sims.large.is_empty());
        assert_eq!(map.sims.widest, 0);
        assert!(map.sim_at(1005, 1001).is_none());
        check(&map.sims);
    }

    #[test]
    fn the_large_regions_follow_every_change_of_the_map() {
        let mut map = WorldMap {
            sims: grid(),
            ..Default::default()
        };
        // a map reply: a new large region, and one that replaces a small one
        map.apply_blocks(vec![
            block(995, 995, "New", SIM_ACCESS_PG, 512, 512),
            block(1000, 1001, "Grown", SIM_ACCESS_PG, 512, 256),
        ]);
        check(&map.sims);
        assert_eq!(map.sim_at(996, 996).map(|(corner, _)| corner), Some((995, 995)));
        assert_eq!(map.sim_at(1001, 1001).map(|(_, s)| s.name.as_str()), Some("Grown"));
        // a reply that makes a large region a 256 m one: its other cells are free
        map.apply_blocks(vec![block(1010, 1010, "Shrunk", SIM_ACCESS_PG, 256, 256)]);
        check(&map.sims);
        assert_eq!(map.sim_at(1010, 1010).map(|(_, s)| s.name.as_str()), Some("Shrunk"));
        assert!(map.sim_at(1011, 1010).is_none());
        assert!(map.sim_at(1012, 1011).is_some(), "the region inside its former span stays");
        // a slot the grid says is empty: its large region leaves the map
        map.apply_blocks(vec![block(1020, 1000, "", SIM_ACCESS_NONE, 256, 256)]);
        check(&map.sims);
        assert!(map.sim_at(1020, 1000).is_none() && map.sim_at(1021, 1001).is_none());
        // a named block of that access removes nothing
        map.apply_blocks(vec![block(1030, 1005, "tall", SIM_ACCESS_NONE, 256, 256)]);
        check(&map.sims);
        assert_eq!(map.sim_at(1030, 1008).map(|(corner, _)| corner), Some((1030, 1005)));
        // a connected region the map has not answered for is added once,
        // and never replaces what the map said
        map.sims.or_insert_with((1046, 990), || sim("Connected", 1024, 512));
        map.sims.or_insert_with((1046, 990), || sim("Again", 256, 256));
        map.sims.or_insert_with((995, 995), || sim("Not this one", 256, 256));
        check(&map.sims);
        assert_eq!(map.sim_at(1049, 991).map(|(_, s)| s.name.as_str()), Some("Connected"));
        assert_eq!(map.sim_at(996, 996).map(|(_, s)| s.name.as_str()), Some("New"));
        // direct changes of the table
        map.sims.insert((1046, 990), sim("Replaced", 256, 256));
        check(&map.sims);
        assert!(map.sim_at(1049, 991).is_none());
        assert_eq!(map.sims.remove(&(995, 995)).map(|s| s.name), Some("New".to_owned()));
        assert!(map.sims.remove(&(995, 995)).is_none());
        check(&map.sims);
        assert!(map.sim_at(996, 996).is_none());
        // the last large ones gone, nothing is looked at any more
        map.sims.remove(&(1000, 1001));
        map.sims.remove(&(1030, 1005));
        check(&map.sims);
        assert!(map.sims.large.is_empty() && !map.sims.is_empty());
        map.sims.insert((1010, 1010), sim("Back", 512, 2048));
        check(&map.sims);
        assert_eq!(map.sim_at(1011, 1017).map(|(_, s)| s.name.as_str()), Some("Back"));
        map.sims.clear();
        check(&map.sims);
        assert!(map.sims.is_empty() && map.sim_at(1011, 1017).is_none());
    }

    /// A spot tracked before its region is known is found in a large region
    /// by the cell it is in, not only at the region's corner.
    #[test]
    fn a_pending_track_finds_the_large_region_that_answers() {
        let mut map = WorldMap::default();
        map.track_location(259_560.0, 259_460.0, 30.0, false);
        assert!(map.track.as_ref().is_some_and(|t| t.pending));
        map.apply_blocks(vec![block(1010, 1010, "Square", SIM_ACCESS_PG, 1024, 1024)]);
        let t = map.track.as_ref().expect("tracked");
        assert!(!t.pending && !t.invalid);
        assert_eq!(t.label, "Square (1000, 900, 30)");
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    /// The regions each request sent covers: (x, y, width, height).
    fn sent(map: &mut WorldMap) -> Vec<(u16, u16, u16, u16)> {
        std::mem::take(&mut map.out)
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::MapBlockRequest {
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                    ..
                } => Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)),
                _ => None,
            })
            .collect()
    }

    /// LLWorldMap::updateRegions: 64 regions a request, the block whole.
    #[test]
    fn a_block_is_asked_in_requests_the_server_takes_whole() {
        let mut map = WorldMap::default();
        map.want_regions(1000, 1000, 1000, 1000);
        let asked = sent(&mut map);
        assert_eq!(asked.len(), 4);
        let mut cells = HashSet::new();
        for (x, y, w, h) in asked {
            assert!(u32::from(w) * u32::from(h) <= MAX_REQUEST_REGIONS);
            for dy in 0..h {
                for dx in 0..w {
                    assert!(cells.insert((x + dx, y + dy)), "asked twice");
                }
            }
        }
        assert_eq!(cells.len(), 256);
        assert!((992..1008).all(|y| (992..1008).all(|x| cells.contains(&(x, y)))));
        map.want_regions(1000, 1000, 1000, 1000);
        assert!(sent(&mut map).is_empty(), "once a minute");
    }

    /// The answer to a request: one region at its corner.
    fn answer(map: &mut WorldMap, (x, y, ..): (u16, u16, u16, u16)) {
        map.apply_blocks(vec![MapBlock {
            x,
            y,
            name: format!("Region {x} {y}"),
            access: SIM_ACCESS_PG,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: Uuid::nil(),
            size_x: 256,
            size_y: 256,
        }]);
    }

    /// Every request sent for the regions around over `seconds`, looked at
    /// twice a second: (second, request). `answered`: which get an answer.
    fn run(
        map: &mut WorldMap,
        start: Instant,
        seconds: std::ops::Range<u64>,
        reach: f32,
        answered: impl Fn((u16, u16, u16, u16)) -> bool,
    ) -> Vec<(u64, (u16, u16, u16, u16))> {
        let mut all = Vec::new();
        for half in seconds.start * 2..seconds.end * 2 {
            map.want_around((1000, 1000), reach, start + Duration::from_millis(half * 500));
            for request in sent(map) {
                all.push((half / 2, request));
                if answered(request) {
                    answer(map, request);
                }
            }
        }
        all
    }

    /// The strips of the block of (1000, 1000).
    const OURS: [(u16, u16, u16, u16); 4] = [(992, 992, 16, 4), (992, 996, 16, 4), (992, 1000, 16, 4), (992, 1004, 16, 4)];

    fn at(second: u64, strips: &[(u16, u16, u16, u16)]) -> Vec<(u64, (u16, u16, u16, u16))> {
        strips.iter().map(|s| (second, *s)).collect()
    }

    #[test]
    fn the_regions_around_are_asked_slowly_the_nearest_first_and_once() {
        let mut map = WorldMap::default();
        let start = Instant::now();
        let asked = run(&mut map, start, 0..200, 32.0, |_| true);
        assert_eq!(asked[..4], at(0, &OURS), "our own block");
        let mut last = 0.0f64;
        for (k, block) in asked.chunks(4).enumerate() {
            assert!(block.iter().all(|(second, _)| *second == k as u64), "one block a second");
            let (x, y, ..) = block[0].1;
            let off = |v: u16| {
                let lo = f64::from(v / 16 * 16);
                (lo - 1000.0).max(1000.0 - lo - 16.0).max(0.0)
            };
            let d = off(x).hypot(off(y));
            assert!(d >= last && d <= 32.0, "{d} after {last}");
            last = d;
        }
        // 5 x 5 blocks without the corners out of reach, each once
        assert!((21 * 4..=25 * 4).contains(&asked.len()), "{}", asked.len());
        assert_eq!(asked.iter().map(|(_, r)| r).collect::<HashSet<_>>().len(), asked.len());
        // not again within the hour, then again
        assert!(run(&mut map, start, 200..3600, 1.0, |_| true).is_empty());
        assert_eq!(run(&mut map, start, 3600..3700, 1.0, |_| true), at(3600, &OURS));
    }

    #[test]
    fn an_unanswered_request_is_retried_twice_then_waits_for_the_hour() {
        let mut map = WorldMap::default();
        let start = Instant::now();
        let asked = run(&mut map, start, 0..3700, 1.0, |_| false);
        // (the hour counts from the last request)
        let expected = [0, 10, 40, 3640, 3650, 3680].map(|second| at(second, &OURS)).concat();
        assert_eq!(asked, expected);
    }

    #[test]
    fn only_the_missing_request_of_a_block_is_asked_again() {
        let mut map = WorldMap::default();
        let start = Instant::now();
        let asked = run(&mut map, start, 0..12, 1.0, |r| r != OURS[2]);
        assert_eq!(asked, [at(0, &OURS), at(10, &OURS[2..3])].concat());
        // answered at last: nothing more
        answer(&mut map, OURS[2]);
        assert!(run(&mut map, start, 12..3600, 1.0, |_| true).is_empty());
    }

    #[test]
    fn retries_do_not_hold_up_the_blocks_not_asked_yet() {
        let mut map = WorldMap::default();
        let start = Instant::now();
        let asked = run(&mut map, start, 0..60, 32.0, |_| false);
        let new = asked.iter().map(|(_, r)| r).collect::<HashSet<_>>().len();
        assert!(new / 4 > 20, "more blocks than the first retry's wait");
        let first: HashSet<_> = asked[..new].iter().map(|(_, r)| r).collect();
        assert_eq!(first.len(), new, "every block once before any retry");
        assert_eq!(asked[new - 1].0, new as u64 / 4 - 1, "at one a second");
        assert_eq!(asked[new..new + 4], at(new as u64 / 4, &OURS), "then the nearest again");
    }

    /// A block that comes into reach goes before a nearer one to retry.
    #[test]
    fn a_block_that_comes_into_reach_goes_before_the_retries() {
        let mut map = WorldMap::default();
        let start = Instant::now();
        assert_eq!(run(&mut map, start, 0..1, 7.0, |_| false), at(0, &OURS));
        // (a region further east: the next block is 7 away, ours still around)
        map.want_around((1001, 1000), 7.0, start + AROUND_RETRY[0]);
        let new = sent(&mut map);
        assert!(new.len() == 4 && new.iter().all(|r| r.0 == 1008), "the new block: {new:?}");
        map.want_around((1001, 1000), 7.0, start + AROUND_RETRY[0] + AROUND_EVERY);
        assert_eq!(sent(&mut map), OURS, "then the retry");
    }

    /// Only a region of the area itself, from an area's reply, is an answer.
    #[test]
    fn other_replies_do_not_answer_a_request() {
        let region = |x, y, name: &str, access| MapBlock {
            x,
            y,
            name: name.to_owned(),
            access,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: Uuid::nil(),
            size_x: 256,
            size_y: 256,
        };
        let mut map = WorldMap::default();
        let start = Instant::now();
        assert_eq!(run(&mut map, start, 0..1, 1.0, |_| false), at(0, &OURS));
        // the next block, no region, and a name search that found one here
        map.apply_blocks(vec![region(1008, 1000, "Next", SIM_ACCESS_PG)]);
        map.apply_blocks(vec![region(1000, 1000, "", SIM_ACCESS_NONE)]);
        map.apply_blocks(vec![
            region(1000, 1000, "Here", SIM_ACCESS_PG),
            region(0, 0, "here", SIM_ACCESS_NONE),
        ]);
        assert_eq!(run(&mut map, start, 1..12, 1.0, |_| true), at(10, &OURS));
    }

    /// A block the map asked in vain (a login favourite, before the arrival)
    /// is still new to the far terrain, with all its retries, and the map's
    /// own minute is left alone.
    #[test]
    fn a_block_the_map_asked_in_vain_is_still_new() {
        let mut map = WorldMap::default();
        map.want_regions(1000, 1000, 1000, 1000);
        assert_eq!(sent(&mut map).len(), 4);
        let asked = map.blocks[&(62, 62)];
        assert!(run(&mut map, asked, 0..10, 1.0, |_| false).is_empty(), "the answer has its time");
        let all = run(&mut map, asked, 10..70, 32.0, |_| false);
        assert_eq!(all[..4], at(10, &OURS), "before the blocks around");
        assert_eq!(all.iter().filter(|(_, r)| *r == OURS[0]).count(), 3, "and retried twice");
        assert_eq!(map.blocks[&(62, 62)], asked);
    }
}

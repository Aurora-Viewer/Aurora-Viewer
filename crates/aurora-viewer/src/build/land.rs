// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llglsandbox.cpp, newview/llpanelland.cpp,
//   llinventory/llparcel.cpp, llinventory/llparcel.h, newview/llagent.cpp,
//   newview/lltoolbrush.cpp, newview/lltoolbrush.h, newview/lltoolselectland.cpp,
//   newview/lltoolselectland.h, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerregion.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_tools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Terraforming (LLToolBrushLand) and land selection (LLToolSelectLand).
//!
//! The brush sends one ModifyLand per frame and per region under it while
//! the mouse is held (Seconds = force / smoothed frame rate). "Select land"
//! drags a rectangle on the 4 m parcel grid; "Apply" then works on it.

use super::draw::{Painter3d, rgba};
use super::geom::Cam;
use super::{BuildSettings, REGION_FLAGS_BLOCK_TERRAFORM};
use crate::world::World;
use crate::world::land::{AgentRights, owned_by_agent, powers};
use aurora_net::build::{BuildCmd, land_action};
use aurora_net::{ParcelInfo, RegionHandle, parcel_flags};
use glam::{Vec2, Vec3};
use std::time::Instant;
use uuid::Uuid;

/// LLParcel PARCEL_GRID_STEP_METERS.
const PARCEL_GRID: f32 = 4.0;
/// LLViewerParcelMgr PARCEL_POST_HEIGHT.
const POST_HEIGHT: f32 = 0.666;

/// Labels of the land radio (floater_tools.xml, French skin).
pub fn action_names() -> [&'static str; 6] {
    [
        aurora_i18n::tr!("build-land-flatten"),
        aurora_i18n::tr!("build-land-raise"),
        aurora_i18n::tr!("build-land-lower"),
        aurora_i18n::tr!("build-land-smooth"),
        aurora_i18n::tr!("build-land-bump"),
        aurora_i18n::tr!("build-land-cancel-edit"),
    ]
}

/// ParcelPropertiesRequest sequence ids of the land selection (the build
/// floater's capacity line uses the 1000 before them).
const PARCEL_SEQ: i32 = aurora_net::build::BUILD_PARCEL_SEQ + 1000;

#[derive(Debug, Default)]
pub struct LandTool {
    /// Brush held: terrain height where it started (mStartingZ).
    brushing: Option<f32>,
    /// Point under the mouse (render space, rounded to the meter).
    pub hover: Option<Vec3>,
    /// gFPSClamped of LL, smoothed.
    fps: f32,
    /// Regions touched by the last stroke (UndoLand).
    pub last_regions: Vec<RegionHandle>,
    /// Land selection being dragged / made (render-space x, y corners).
    dragging: Option<(Vec2, Vec2)>,
    pub selection: Option<(Vec2, Vec2)>,
    message: Option<String>,
    /// Parcel properties of the selected land (LLViewerParcelMgr's
    /// selection), asked for when the selection changes.
    pub parcel: Option<(RegionHandle, std::sync::Arc<aurora_net::ParcelInfo>)>,
    parcel_seq: i32,
    request_parcel: bool,
    /// The 4 m cell under the brush last asked about, and when
    /// (LLViewerParcelMgr::setHoverParcel), as the hover tips ask theirs.
    hover_asked: crate::hover_tips::ParcelCellAsk,
}

/// Where the mouse ray meets the terrain (marching the height maps).
pub fn terrain_hit(world: &World, o: Vec3, d: Vec3) -> Option<Vec3> {
    let mut prev = o;
    let mut t = 0.0;
    let step = 0.5;
    while t < 512.0 {
        t += step;
        let p = o + d * t;
        if let Some(h) = world.ground_height(p)
            && p.z <= h
        {
            // refine between the last two samples
            let (mut a, mut b) = (prev, p);
            for _ in 0..12 {
                let m = (a + b) * 0.5;
                match world.ground_height(m) {
                    Some(hm) if m.z <= hm => b = m,
                    _ => a = m,
                }
            }
            return Some(b);
        }
        prev = p;
    }
    None
}

/// Region containing a render-space point, and that region's offset.
fn region_at(world: &World, p: Vec3) -> Option<(RegionHandle, Vec3)> {
    world.regions.iter().find_map(|(&h, r)| {
        let off = world.region_offset(h)?;
        let (x, y) = (p.x - off.x, p.y - off.y);
        (x >= 0.0 && y >= 0.0 && x < r.heightmap.size_x as f32 && y < r.heightmap.size_y as f32).then_some((h, off))
    })
}

/// LLToolBrushLand::determineAffectedRegions: the regions under the brush corners.
fn affected_regions(world: &World, spot: Vec3, size: f32) -> Vec<(RegionHandle, Vec3)> {
    let mut out: Vec<(RegionHandle, Vec3)> = Vec::new();
    let h = size * 0.5;
    for (dx, dy) in [(-h, -h), (h, -h), (-h, h), (h, h)] {
        if let Some(r) = region_at(world, spot + Vec3::new(dx, dy, 0.0))
            && !out.iter().any(|(x, _)| *x == r.0)
        {
            out.push(r);
        }
    }
    out
}

fn region_name(world: &World, h: RegionHandle) -> String {
    world.regions.get(&h).map(|r| r.name.clone()).unwrap_or_default()
}

/// Port of LLToolBrushLand::canTerraformRegion (indra/newview/lltoolbrush.cpp):
/// whoever can manage the estate terraforms even a region that blocks it.
/// A region whose handshake has not come yet is not refused here: the
/// simulator decides.
fn can_terraform_region(world: &World, h: RegionHandle) -> bool {
    let flags = world.regions.get(&h).and_then(|r| r.info.as_ref()).map(|i| i.region_flags);
    terraform_region_allowed(flags, world.can_manage_estate(h))
}

fn terraform_region_allowed(region_flags: Option<u32>, manages_estate: bool) -> bool {
    manages_estate || region_flags.is_none_or(|f| f & REGION_FLAGS_BLOCK_TERRAFORM == 0)
}

/// Port of LLToolBrushLand::canTerraformParcel (indra/newview/lltoolbrush.cpp):
/// no warning when the agent can manage the estate of the brushed region
/// (`regionp->canManageEstate()`, the region of the click), when the parcel
/// belongs to the owner of its region, when the agent owns it, itself or
/// through a group role with the Edit Terrain power (isParcelOwnedByAgent,
/// GP_LAND_ALLOW_EDIT_LAND), or when the parcel's "Edit terrain" option is
/// open to everyone (getAllowTerraform). The warning is only a hint: the
/// simulator decides.
fn terraform_parcel_allowed(parcel: &ParcelInfo, region_owner: Option<Uuid>, manages_estate: bool, agent: &AgentRights) -> bool {
    manages_estate
        || region_owner == Some(parcel.owner_id)
        || owned_by_agent(parcel, agent, powers::LAND_ALLOW_EDIT_LAND)
        || parcel.flags & parcel_flags::ALLOW_TERRAFORM != 0
}

/// The parcel under the brush, at `local` of the brushed region `handle`,
/// when it warns (LLToolBrushLand::canTerraformParcel with that region's
/// `regionp`); None when it does not, or while it is not known.
fn parcel_refusing_terraform(world: &World, handle: RegionHandle, local: Vec3) -> Option<&ParcelInfo> {
    let region_owner = world.regions.get(&handle).and_then(|r| r.info.as_ref()).map(|i| i.owner);
    parcel_under(world, handle, local)
        .filter(|parcel| !terraform_parcel_allowed(parcel, region_owner, world.can_manage_estate(handle), &world.agent_rights()))
}

/// The parcel holding `local` of region `handle`, among those the viewer
/// knows (ours, About Land's, those asked about under the pointer): the
/// Legacy Viewer's hover parcel.
fn parcel_under(world: &World, handle: RegionHandle, local: Vec3) -> Option<&ParcelInfo> {
    world.known_parcel_at(handle, local, world.seen_parcel_at(handle, local))
}

/// LLToolSelectLand::handleHover / handleMouseUp (indra/newview/lltoolselectland.cpp):
/// show the same 4 m cells while dragging and after release. Keep the raw anchor.
fn parcel_rect(a: Vec2, b: Vec2) -> (Vec2, Vec2) {
    if (a - b).length() < 0.5 {
        let lo = (a / PARCEL_GRID).floor() * PARCEL_GRID;
        return (lo, lo + Vec2::splat(PARCEL_GRID));
    }
    let lo = (a.min(b) / PARCEL_GRID).floor() * PARCEL_GRID;
    let hi = (a.max(b) / PARCEL_GRID).ceil() * PARCEL_GRID;
    (lo, hi.max(lo + Vec2::splat(PARCEL_GRID)))
}

impl LandTool {
    pub fn cancel(&mut self) {
        self.brushing = None;
        self.dragging = None;
    }

    /// The main region changed (`follow_origin`): the selected land stays
    /// the same land, as LLViewerParcelMgr keeps its corners (mWestSouth,
    /// mEastNorth) in global coordinates.
    pub(super) fn shift(&mut self, by: Vec2) {
        for (a, b) in self.selection.iter_mut().chain(&mut self.dragging) {
            *a += by;
            *b += by;
        }
    }

    /// LLViewerParcelMgr::deselectLand: the land selected and its parcel.
    pub(super) fn forget_selection(&mut self) {
        self.selection = None;
        self.dragging = None;
        self.parcel = None;
        self.request_parcel = false;
    }

    /// Land selected in a region no longer here is let go of: the reference
    /// viewers call deselectLand as a teleport starts
    /// (LLAgent::teleportCore, indra/newview/llagent.cpp).
    pub(super) fn drop_unreachable(&mut self, world: &World) {
        if self.selection.is_some() && self.selection_local(world).is_none() {
            self.forget_selection();
        }
    }

    /// Feedback still held by the land tool, including pending join refusals.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    pub fn mouse_up(&mut self) {
        self.brushing = None;
        if let Some((a, b)) = self.dragging.take() {
            self.request_parcel = true;
            self.parcel = None;
            self.selection = Some(parcel_rect(a, b));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mouse_down(
        &mut self,
        world: &World,
        s: &BuildSettings,
        cam: &Cam,
        hit: Option<Vec3>,
        target: Option<usize>,
        cursor: (f32, f32),
        _out: &mut Vec<BuildCmd>,
    ) -> bool {
        self.message = None;
        let (o, d) = cam.ray(cursor.0, cursor.1);
        // land under the mouse: the picked point when it is not an object
        let p = match (hit, target) {
            (Some(h), None) => Some(h),
            _ => terrain_hit(world, o, d),
        };
        let Some(p) = p else {
            return true;
        };
        if s.land_action > land_action::REVERT {
            // select land
            // the last selection's parcel goes with it: left there, a drag
            // cancelled would leave a parcel no selection shows
            self.selection = None;
            self.parcel = None;
            self.dragging = Some((p.truncate(), p.truncate()));
            return true;
        }
        let spot = Vec3::new((p.x + 0.5).floor(), (p.y + 0.5).floor(), p.z);
        let Some((handle, off)) = region_at(world, spot) else {
            return true;
        };
        if !can_terraform_region(world, handle) {
            self.message = Some(aurora_i18n::tr!(
                "build-land-region-does-not-allow-terraforming",
                value0 = region_name(world, handle).to_string()
            ));
            return true;
        }
        // LLToolBrushLand::handleMouseDown: a warning on the parcel under the
        // brush (getHoverParcel), the stroke still goes; none while that
        // parcel is not known (alertNoTerraformParcel).
        if let Some(parcel) = parcel_refusing_terraform(world, handle, spot - off) {
            self.message = Some(aurora_i18n::tr!(
                "build-land-you-are-not-allowed-to-edit-terrain-on-parcel",
                value0 = parcel.name.to_string()
            ));
        }
        self.brushing = Some(world.ground_height(spot).unwrap_or(p.z));
        self.hover = Some(spot);
        self.last_regions.clear();
        true
    }

    /// Hover point, and one brush stroke per frame while held.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        world: &World,
        s: &BuildSettings,
        cam: &Cam,
        cursor: (f32, f32),
        over_ui: bool,
        dt: f32,
        out: &mut Vec<BuildCmd>,
    ) {
        // gFPSClamped: frame rate clamped to 1..200, smoothed (fps + 4 old) / 5
        let fps = (1.0 / dt.max(1e-4)).clamp(1.0, 200.0);
        self.fps = if self.fps <= 0.0 { 10.0 } else { (fps + 4.0 * self.fps) / 5.0 };
        if std::mem::take(&mut self.request_parcel) {
            self.ask_parcel(world, out);
        }
        let (o, d) = cam.ray(cursor.0, cursor.1);
        let hit = if over_ui && self.brushing.is_none() && self.dragging.is_none() {
            None
        } else {
            terrain_hit(world, o, d)
        };
        self.hover = hit.map(|p| Vec3::new((p.x + 0.5).floor(), (p.y + 0.5).floor(), p.z));
        if s.land_action <= land_action::REVERT
            && let Some(spot) = self.hover
            && let Some(cmd) = self.ask_hover_parcel(world, spot, Instant::now())
        {
            out.push(cmd);
        }
        if let (Some((a, _)), Some(p)) = (self.dragging, hit) {
            self.dragging = Some((a, p.truncate()));
        }
        let (Some(start_z), Some(spot)) = (self.brushing, self.hover) else {
            return;
        };
        let action = s.land_action.min(land_action::REVERT);
        let size = s.land_brush_size.clamp(1.0, 11.0);
        let seconds = s.land_brush_force.clamp(0.1, 100.0) / self.fps;
        for (handle, off) in affected_regions(world, spot, size) {
            if !can_terraform_region(world, handle) {
                continue;
            }
            let local = spot - off;
            out.push(BuildCmd::ModifyLand {
                handle,
                action,
                brush_size: size,
                seconds,
                height: start_z,
                parcel_local_id: -1,
                west: local.x,
                south: local.y,
                east: local.x,
                north: local.y,
            });
            if !self.last_regions.contains(&handle) {
                self.last_regions.push(handle);
            }
        }
    }

    /// "Apply" on the selected land (LLToolBrushLand::modifyLandInSelectionGlobal).
    pub fn apply_to_selection(&mut self, world: &World, s: &BuildSettings, out: &mut Vec<BuildCmd>) {
        let Some((lo, hi)) = self.selection else {
            self.message = Some(aurora_i18n::tr!("build-land-select-land-first-the-select-land-tool").into());
            return;
        };
        let action = s.land_action.min(land_action::REVERT);
        let force = s.land_brush_force.clamp(0.1, 100.0);
        let seconds = match action {
            land_action::SMOOTH => force * 5.0,
            land_action::ROUGHEN => force * 0.5,
            land_action::REVERT => 0.5,
            _ => force * 0.25,
        };
        let mid = ((lo + hi) * 0.5).extend(0.0);
        let height = world.ground_height(mid).unwrap_or(0.0);
        let mut regions: Vec<(RegionHandle, Vec3)> = Vec::new();
        for c in [
            lo,
            Vec2::new(hi.x - 0.01, lo.y),
            Vec2::new(lo.x, hi.y - 0.01),
            hi - Vec2::splat(0.01),
        ] {
            if let Some(r) = region_at(world, c.extend(0.0))
                && !regions.iter().any(|(h, _)| *h == r.0)
            {
                regions.push(r);
            }
        }
        if let Some((h, _)) = regions.iter().find(|(h, _)| !can_terraform_region(world, *h)) {
            self.message = Some(aurora_i18n::tr!(
                "build-land-region-does-not-allow-terraforming",
                value0 = region_name(world, *h).to_string()
            ));
            return;
        }
        self.last_regions.clear();
        for (handle, off) in regions {
            let Some(r) = world.regions.get(&handle) else { continue };
            let (w, h) = (r.heightmap.size_x as f32, r.heightmap.size_y as f32);
            let a = (lo - off.truncate()).clamp(Vec2::ZERO, Vec2::new(w, h));
            let b = (hi - off.truncate()).clamp(Vec2::ZERO, Vec2::new(w, h));
            out.push(BuildCmd::ModifyLand {
                handle,
                action,
                brush_size: s.land_brush_size.clamp(1.0, 11.0),
                seconds,
                height,
                parcel_local_id: -1,
                west: a.x,
                south: a.y,
                east: b.x,
                north: b.y,
            });
            self.last_regions.push(handle);
        }
    }

    /// LLToolBrushLand::handleHover / LLViewerParcelMgr::setHoverParcel
    /// (indra/newview/llviewerparcelmgr.cpp): the parcel under the brush,
    /// asked for its 4 m cell with HOVERED_PARCEL_SEQ_ID when the viewer does
    /// not know it, for the warning of `mouse_down`. The answer joins the
    /// parcels seen under the pointer (`World::note_seen_parcel`).
    fn ask_hover_parcel(&mut self, world: &World, spot: Vec3, now: Instant) -> Option<BuildCmd> {
        let (handle, off) = region_at(world, spot)?;
        let local = spot - off;
        if parcel_under(world, handle, local).is_some() {
            return None;
        }
        self.hover_asked.request(handle, local, now)
    }

    /// ParcelPropertiesRequest for the selected land, in the region of its
    /// south-west corner (LLViewerParcelMgr::selectLand).
    fn ask_parcel(&mut self, world: &World, out: &mut Vec<BuildCmd>) {
        let Some((lo, hi)) = self.selection else { return };
        let Some((handle, off)) = region_at(world, lo.extend(0.0) + Vec3::new(0.01, 0.01, 0.0)) else {
            return;
        };
        let (a, b) = (lo - off.truncate(), hi - off.truncate());
        self.parcel_seq = PARCEL_SEQ + (self.parcel_seq + 1 - PARCEL_SEQ).rem_euclid(1000);
        out.push(BuildCmd::ParcelRequest {
            handle,
            sequence: self.parcel_seq,
            snap: false,
            west: a.x,
            south: a.y,
            east: b.x,
            north: b.y,
        });
    }

    /// The answer to `ask_parcel`.
    pub fn on_selected_parcel(&mut self, handle: RegionHandle, sequence: i32, parcel: std::sync::Arc<aurora_net::ParcelInfo>) {
        if sequence == self.parcel_seq && !self.request_parcel && self.dragging.is_none() && self.selection.is_some() {
            self.parcel = Some((handle, parcel));
        }
    }

    /// The selection, in its region's coordinates: (region, west, south, east, north).
    pub fn selection_local(&self, world: &World) -> Option<(RegionHandle, f32, f32, f32, f32)> {
        let (lo, hi) = self.selection?;
        let (handle, off) = region_at(world, lo.extend(0.0) + Vec3::new(0.01, 0.01, 0.0))?;
        let (a, b) = (lo - off.truncate(), hi - off.truncate());
        Some((handle, a.x, a.y, b.x, b.y))
    }

    /// Area of the selection (m²).
    pub fn selection_area(&self) -> f32 {
        self.selection.map(|(a, b)| (b.x - a.x) * (b.y - a.y)).unwrap_or(0.0)
    }

    /// LLPanelLandInfo::refresh (indra/newview/llpanelland.cpp): a dragged
    /// rectangle larger than one cell. These requests use SnapSelection=false,
    /// so an equal area does not mean that a whole parcel was selected.
    /// Ownership of an aggregate reply is not a join permission check; the
    /// simulator checks the parcels' rights, as in the Legacy Viewer.
    pub fn can_join(&self, world: &World) -> bool {
        if self.request_parcel || self.dragging.is_some() || self.selection_area() <= PARCEL_GRID * PARCEL_GRID {
            return false;
        }
        let Some((handle, west, south, east, north)) = self.selection_local(world) else {
            return false;
        };
        let Some(region) = world.regions.get(&handle) else { return false };
        // selectLand rejects a rectangle crossing a region boundary. Wait for
        // this rectangle's reply instead of borrowing the avatar's parcel.
        [west, south, east, north].iter().all(|v| v.is_finite())
            && west >= 0.0
            && south >= 0.0
            && east > west
            && north > south
            && east <= region.heightmap.size_x as f32
            && north <= region.heightmap.size_y as f32
            && self.parcel.as_ref().is_some_and(|(h, p)| {
                *h == handle
                    && matches!(
                        p.request_result,
                        aurora_net::land::PARCEL_RESULT_SUCCESS | aurora_net::land::PARCEL_RESULT_MULTIPLE
                    )
            })
    }

    /// LLViewerParcelMgr::startJoinLand / callbackJoinLand
    /// (indra/newview/llviewerparcelmgr.cpp). Used before confirmation and again
    /// before sending, so a stale or single-parcel selection cannot be joined.
    pub fn join_command(&mut self, world: &World) -> Option<BuildCmd> {
        if !self.can_join(world)
            || !self
                .parcel
                .as_ref()
                .is_some_and(|(_, p)| p.request_result == aurora_net::land::PARCEL_RESULT_MULTIPLE)
        {
            self.message = Some(aurora_i18n::tr!("build-land-join-select-multiple-parcels").into());
            return None;
        }
        let (handle, west, south, east, north) = self.selection_local(world)?;
        self.message = None;
        Some(BuildCmd::ParcelJoin {
            handle,
            west,
            south,
            east,
            north,
        })
    }

    /// Undo the last stroke (UndoLand to every region it touched).
    pub fn undo(&mut self, out: &mut Vec<BuildCmd>) {
        // LLToolBrushLand::undo keeps the touched regions: another Ctrl+Z
        // asks the simulator for the next step in its terrain history.
        for handle in self.last_regions.iter().copied() {
            out.push(BuildCmd::UndoLand { handle });
        }
    }

    // ---- drawing

    pub fn draw(&self, p: &mut Painter3d, world: &World, s: &BuildSettings) {
        // brush (LLToolBrushLand::renderOverlay): white vertical lines on
        // every meter of the brush, taller in the middle and with the force
        if s.land_action <= land_action::REVERT
            && let Some(spot) = self.hover
        {
            let half = s.land_brush_size.clamp(1.0, 11.0).floor() as i32;
            let force = s.land_brush_force;
            let tic = 0.075;
            let white = rgba(1.0, 1.0, 1.0, 1.0);
            let a = s.land_action;
            for di in -half..=half {
                for dj in -half..=half {
                    let x = spot.x + di as f32;
                    let y = spot.y + dj as f32;
                    let Some(z) = world.ground_height(Vec3::new(x, y, 0.0)) else {
                        continue;
                    };
                    let z = z + 1.0;
                    let norm = ((di * di + dj * dj) as f32).sqrt() / half.max(1) as f32;
                    let z2 = z + 0.2 + (0.2 + force / 100.0) * (std::f32::consts::SQRT_2 - norm);
                    let (b, t) = (Vec3::new(x, y, z), Vec3::new(x, y, z2));
                    p.line(b, t, white, 1.0);
                    if a == land_action::RAISE || a == land_action::ROUGHEN {
                        p.line(t, t + Vec3::new(tic, 0.0, -tic), white, 1.0);
                        p.line(t, t + Vec3::new(-tic, 0.0, -tic), white, 1.0);
                    }
                    if a == land_action::LOWER || a == land_action::ROUGHEN {
                        p.line(b, b + Vec3::new(tic, 0.0, tic), white, 1.0);
                        p.line(b, b + Vec3::new(-tic, 0.0, tic), white, 1.0);
                    }
                    if a == land_action::REVERT || a == land_action::SMOOTH {
                        p.line(t - Vec3::X * tic, t + Vec3::X * tic, white, 1.0);
                    }
                    if a == land_action::FLATTEN || a == land_action::SMOOTH {
                        p.line(b - Vec3::X * tic, b + Vec3::X * tic, white, 1.0);
                    }
                }
            }
        }
        // land selection: yellow walls around it (renderRect / renderHighlightSegments);
        // a selected parcel only with RenderParcelSelection
        // (LLViewerParcelMgr::render), the rectangle being dragged always
        let rect = self
            .dragging
            .map(|(a, b)| parcel_rect(a, b))
            .or(self.selection.filter(|_| s.parcel_selection_outline));
        if let Some((a, b)) = rect {
            let (lo, hi) = (a.min(b), a.max(b));
            let yellow = rgba(1.0, 1.0, 0.0, 1.0);
            let wall = rgba(1.0, 1.0, 0.0, 0.2);
            let ground = |x: f32, y: f32| world.ground_height(Vec3::new(x, y, 0.0)).unwrap_or(0.0);
            let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
            for k in 0..4 {
                let (c0, c1) = (corners[k], corners[(k + 1) % 4]);
                let len = c0.distance(c1);
                let n = ((len / PARCEL_GRID).ceil() as usize).clamp(1, 256);
                for i in 0..n {
                    let (q0, q1) = (c0.lerp(c1, i as f32 / n as f32), c0.lerp(c1, (i + 1) as f32 / n as f32));
                    let (z0, z1) = (ground(q0.x, q0.y), ground(q1.x, q1.y));
                    let (b0, b1) = (q0.extend(z0), q1.extend(z1));
                    let up = Vec3::Z * POST_HEIGHT;
                    p.quad([b0, b1, b1 + up, b0 + up], wall);
                }
                let z = ground(c0.x, c0.y);
                p.line(c0.extend(z), c0.extend(z + POST_HEIGHT), yellow, 2.0);
            }
            p.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join_fixture() -> (World, LandTool, RegionHandle) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let handle = world.main_region.expect("demo region");
        let off = world.region_offset(handle).expect("region offset").truncate();
        let tool = LandTool {
            selection: Some((off + Vec2::new(4.0, 4.0), off + Vec2::new(12.0, 8.0))),
            parcel: Some((
                handle,
                std::sync::Arc::new(aurora_net::ParcelInfo {
                    request_result: aurora_net::land::PARCEL_RESULT_MULTIPLE,
                    owner_id: uuid::Uuid::nil(),
                    area: 32,
                    ..Default::default()
                }),
            )),
            ..Default::default()
        };
        (world, tool, handle)
    }

    #[test]
    fn parcel_join_uses_the_aggregate_reply_and_region_local_rectangle() {
        let (world, mut tool, handle) = join_fixture();
        assert!(tool.can_join(&world));
        let Some(BuildCmd::ParcelJoin {
            handle: h,
            west,
            south,
            east,
            north,
        }) = tool.join_command(&world)
        else {
            panic!("multi-parcel selection can be joined");
        };
        assert_eq!((h, west, south, east, north), (handle, 4.0, 4.0, 12.0, 8.0));
        // Matching the parcel's area is not SnapSelection=true.
        assert_eq!(tool.selection_area(), tool.parcel.as_ref().unwrap().1.area as f32);
    }

    #[test]
    fn parcel_join_rechecks_single_pending_stale_and_cross_region_selections() {
        let (world, mut tool, handle) = join_fixture();
        std::sync::Arc::make_mut(&mut tool.parcel.as_mut().unwrap().1).request_result = aurora_net::land::PARCEL_RESULT_SUCCESS;
        assert!(tool.can_join(&world)); // Legacy enables the button, then explains.
        assert!(tool.join_command(&world).is_none());
        assert!(tool.take_message().is_some());
        std::sync::Arc::make_mut(&mut tool.parcel.as_mut().unwrap().1).request_result = aurora_net::land::PARCEL_RESULT_MULTIPLE;
        tool.request_parcel = true;
        assert!(!tool.can_join(&world));
        assert!(tool.join_command(&world).is_none());
        tool.request_parcel = false;
        tool.parcel.as_mut().unwrap().0 = handle.wrapping_add(1);
        assert!(!tool.can_join(&world));
        tool.parcel.as_mut().unwrap().0 = handle;
        let (lo, hi) = tool.selection.unwrap();
        tool.selection = Some((lo, lo + Vec2::splat(4.0)));
        assert!(!tool.can_join(&world));
        tool.selection = Some((lo, hi + Vec2::new(world.regions[&handle].heightmap.size_x as f32, 0.0)));
        assert!(!tool.can_join(&world));
        assert!(tool.join_command(&world).is_none());
        tool.selection = None;
        assert!(tool.join_command(&world).is_none());
    }

    #[test]
    fn parcel_join_ignores_a_previous_selection_reply_before_the_new_request() {
        let (world, mut tool, handle) = join_fixture();
        let parcel = tool.parcel.as_ref().unwrap().1.clone();
        let mut commands = Vec::new();
        tool.ask_parcel(&world, &mut commands);
        let old_seq = tool.parcel_seq;
        tool.dragging = tool.selection;
        tool.mouse_up();
        tool.on_selected_parcel(handle, old_seq, parcel.clone());
        assert!(tool.parcel.is_none());
        tool.update(
            &world,
            &BuildSettings::default(),
            &Cam::default(),
            (0.0, 0.0),
            true,
            0.016,
            &mut commands,
        );
        tool.on_selected_parcel(handle, old_seq, parcel.clone());
        assert!(tool.parcel.is_none());
        tool.on_selected_parcel(handle, tool.parcel_seq, parcel);
        assert!(tool.can_join(&world));
    }

    #[test]
    fn selection_rounds_to_parcel_grid() {
        let mut t = LandTool {
            dragging: Some((Vec2::new(5.0, 9.0), Vec2::new(13.5, 3.0))),
            ..Default::default()
        };
        t.mouse_up();
        let (lo, hi) = t.selection.unwrap();
        assert_eq!(lo, Vec2::new(4.0, 0.0));
        assert_eq!(hi, Vec2::new(16.0, 12.0));
    }

    #[test]
    fn selection_preview_stays_on_cells_until_the_cursor_crosses_the_grid() {
        let a = Vec2::new(5.0, 9.0);
        let bounds = (Vec2::new(4.0, 0.0), Vec2::new(16.0, 12.0));
        for b in [Vec2::new(12.1, 0.1), Vec2::new(13.5, 3.0), Vec2::new(15.9, 3.9)] {
            assert_eq!(parcel_rect(a, b), bounds);
            assert_eq!(parcel_rect(b, a), bounds);
        }
        assert_eq!(parcel_rect(a, Vec2::new(16.1, 3.0)), (bounds.0, Vec2::new(20.0, 12.0)));
    }

    #[test]
    fn selection_preview_matches_release_in_every_direction_and_for_clicks() {
        let a = Vec2::new(-5.0, 9.0);
        for b in [
            a,
            a + Vec2::splat(0.1),
            Vec2::new(-13.5, 3.0),
            Vec2::new(1.5, 3.0),
            Vec2::new(-13.5, 17.0),
            Vec2::new(1.5, 17.0),
            Vec2::new(-4.0, 12.0),
            Vec2::new(-5.0, 17.0),
        ] {
            let preview = parcel_rect(a, b);
            let (lo, hi) = preview;
            assert_eq!(lo % PARCEL_GRID, Vec2::ZERO);
            assert_eq!(hi % PARCEL_GRID, Vec2::ZERO);
            assert!(hi.cmpge(lo + Vec2::splat(PARCEL_GRID)).all());
            let mut t = LandTool {
                dragging: Some((a, b)),
                ..Default::default()
            };
            t.mouse_up();
            assert_eq!(t.selection, Some(preview));
        }
        assert_eq!(parcel_rect(a, a), (Vec2::new(-8.0, 8.0), Vec2::new(-4.0, 12.0)));
    }

    #[test]
    fn selection_draws_the_final_cell_walls_during_the_drag() {
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let cam = Cam {
            eye: Vec3::new(12.0, -20.0, 24.0),
            view_proj: glam::Mat4::from_scale(Vec3::splat(0.04)) * glam::Mat4::from_rotation_x(0.7),
            width: 640.0,
            height: 640.0,
            ..Default::default()
        };
        let draw = |tool: &LandTool, outline| {
            let ctx = egui::Context::default();
            let settings = BuildSettings {
                land_action: 6,
                parcel_selection_outline: outline,
                ..Default::default()
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 640.0))),
                    ..Default::default()
                },
                |_| {
                    let mut painter = Painter3d::new(
                        ctx.layer_painter(egui::LayerId::background()),
                        &cam,
                        crate::theme::Theme::default().palette(),
                    );
                    tool.draw(&mut painter, &world, &settings);
                },
            );
            crate::ui::login::test_output(output).shapes
        };
        let committed = LandTool {
            selection: Some((Vec2::new(4.0, 0.0), Vec2::new(16.0, 12.0))),
            ..Default::default()
        };
        let expected = draw(&committed, true);
        let empty = draw(&LandTool::default(), true);
        assert_ne!(expected, empty);
        for b in [Vec2::new(12.1, 0.1), Vec2::new(15.9, 3.9)] {
            let dragging = LandTool {
                dragging: Some((Vec2::new(5.0, 9.0), b)),
                ..Default::default()
            };
            assert_eq!(draw(&dragging, true), expected);
            assert_eq!(draw(&dragging, false), expected);
        }
        assert_eq!(draw(&committed, false), empty);
    }

    fn demo_world() -> (World, RegionHandle) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let handle = world.main_region.expect("demo region");
        (world, handle)
    }

    fn set_region(world: &mut World, handle: RegionHandle, edit: impl FnOnce(&mut aurora_net::RegionInfo)) {
        let region = world.regions.get_mut(&handle).expect("demo region");
        edit(std::sync::Arc::make_mut(region.info.as_mut().expect("demo handshake")));
    }

    /// The land selected stays that land when the main region changes, and
    /// goes with its region.
    #[test]
    fn a_land_selection_never_names_the_same_place_of_another_region() {
        let (mut world, handle) = demo_world();
        let corner = world.region_offset(handle).expect("offset").truncate();
        let selection = (corner + Vec2::new(8.0, 12.0), corner + Vec2::new(16.0, 20.0));
        let mut tool = super::super::BuildTool::default();
        tool.land.selection = Some(selection);
        let origin = world.main_origin().expect("origin");
        tool.follow_frame(Some(origin));
        tool.land.drop_unreachable(&world);
        assert_eq!(tool.land.selection, Some(selection), "the same region");
        // the region to the east becomes the main one: ours is 256 m west
        tool.follow_frame(Some((origin.0 + 256, origin.1)));
        let west = Vec2::new(-256.0, 0.0);
        assert_eq!(tool.land.selection, Some((selection.0 + west, selection.1 + west)));
        // that land is in no region known here
        world.regions.clear();
        tool.land.drop_unreachable(&world);
        assert_eq!(tool.land.selection, None);
        assert!(tool.land.parcel.is_none());
    }

    #[test]
    fn estate_managers_terraform_a_region_that_blocks_terraforming() {
        // LLToolBrushLand::canTerraformRegion
        assert!(terraform_region_allowed(Some(0), false));
        assert!(!terraform_region_allowed(Some(REGION_FLAGS_BLOCK_TERRAFORM), false));
        assert!(terraform_region_allowed(Some(REGION_FLAGS_BLOCK_TERRAFORM), true));
        assert!(terraform_region_allowed(None, false), "no handshake yet: the simulator decides");

        let (mut world, handle) = demo_world();
        let agent = world.agent_id;
        set_region(&mut world, handle, |i| {
            i.region_flags |= REGION_FLAGS_BLOCK_TERRAFORM;
            i.is_estate_manager = false;
            i.owner = Uuid::from_u128(77);
        });
        world.god_level = 0;
        assert!(!can_terraform_region(&world, handle));
        set_region(&mut world, handle, |i| i.is_estate_manager = true);
        assert!(can_terraform_region(&world, handle), "estate manager");
        set_region(&mut world, handle, |i| {
            i.is_estate_manager = false;
            i.owner = agent;
        });
        assert!(can_terraform_region(&world, handle), "region owner");
        set_region(&mut world, handle, |i| i.owner = Uuid::from_u128(77));
        world.god_level = 200;
        assert!(can_terraform_region(&world, handle), "god");
    }

    #[test]
    fn the_parcel_warning_follows_the_legacy_terraform_rule() {
        let (me, region_owner, other, group) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(9));
        let member = |powers: u64| aurora_net::GroupMembership {
            id: group,
            name: String::new(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        };
        let parcel = |owner: Uuid, flags: u32| ParcelInfo {
            owner_id: owner,
            group_id: group,
            is_group_owned: owner == group,
            flags,
            ..Default::default()
        };
        let none: [aurora_net::GroupMembership; 0] = [];
        let resident = AgentRights {
            id: me,
            groups: &none,
            god: false,
        };
        let allowed = |p: &ParcelInfo, manager: bool, a: &AgentRights| terraform_parcel_allowed(p, Some(region_owner), manager, a);

        // #3843: an estate manager on land that is not theirs gets no warning
        assert!(allowed(&parcel(other, 0), true, &resident));
        // land of the region's owner
        assert!(allowed(&parcel(region_owner, 0), false, &resident));
        // own land, or group land with the Edit Terrain power
        assert!(allowed(&parcel(me, 0), false, &resident));
        let editor = [member(powers::LAND_ALLOW_EDIT_LAND)];
        assert!(allowed(
            &parcel(group, 0),
            false,
            &AgentRights {
                id: me,
                groups: &editor,
                god: false
            }
        ));
        let plain = [member(powers::LAND_EDIT)];
        assert!(!allowed(
            &parcel(group, 0),
            false,
            &AgentRights {
                id: me,
                groups: &plain,
                god: false
            }
        ));
        // someone else's land warns, unless its "Edit terrain" option is open
        // to everyone (getAllowTerraform)
        assert!(!allowed(&parcel(other, 0), false, &resident));
        assert!(allowed(&parcel(other, parcel_flags::ALLOW_TERRAFORM), false, &resident));
        // public land is only a god's
        assert!(!allowed(&parcel(Uuid::nil(), 0), false, &resident));
        assert!(allowed(
            &parcel(other, 0),
            false,
            &AgentRights {
                id: me,
                groups: &none,
                god: true
            }
        ));
        // the region's owner unknown: only the agent's rights count
        assert!(!terraform_parcel_allowed(&parcel(region_owner, 0), None, false, &resident));
    }

    #[test]
    fn the_parcel_warning_asks_about_the_brushed_region_not_the_agents() {
        // canTerraformParcel's regionp->canManageEstate(): the region of the
        // click, not gAgent's
        let (mut world, here) = demo_world();
        let (mut source, there) = demo_world();
        assert_eq!(here, there);
        let (x, y) = aurora_net::handle_to_origin(here);
        let next = ((u64::from(x) + 256) << 32) | u64::from(y);
        let mut region = source.regions.remove(&there).expect("demo region");
        region.handle = next;
        world.regions.insert(next, region);
        world.god_level = 0;
        world.land.seen_parcels.clear();
        let (owner, other) = (Uuid::from_u128(77), Uuid::from_u128(78));
        // the parcel at (21, 34) of the next region: someone else's
        let mut bitmap = vec![0u8; 64 * 64 / 8];
        let cell = 8 * 64 + 5;
        bitmap[cell / 8] |= 1 << (cell % 8);
        world.note_seen_parcel(
            next,
            std::sync::Arc::new(ParcelInfo {
                local_id: 5,
                bitmap,
                owner_id: other,
                ..Default::default()
            }),
        );
        let local = Vec3::new(21.0, 34.0, 20.0);
        let manages = |world: &mut World, handle: RegionHandle, yes: bool| {
            set_region(world, handle, |i| {
                i.is_estate_manager = yes;
                i.owner = owner;
            })
        };
        assert_eq!(world.main_region, Some(here));
        // managing the region the agent stands in does not cover the next one
        manages(&mut world, here, true);
        manages(&mut world, next, false);
        assert!(parcel_refusing_terraform(&world, next, local).is_some());
        // managing the brushed region is enough, wherever the agent stands
        manages(&mut world, here, false);
        manages(&mut world, next, true);
        assert!(parcel_refusing_terraform(&world, next, local).is_none());
    }

    #[test]
    fn the_brush_asks_once_for_an_unknown_parcel_under_it() {
        let (mut world, handle) = demo_world();
        world.parcel = None;
        world.land.sel = None;
        world.land.seen_parcels.clear();
        let off = world.region_offset(handle).expect("region offset");
        let spot = off + Vec3::new(21.0, 34.0, 20.0);
        let mut tool = LandTool::default();
        let now = Instant::now();
        let Some(BuildCmd::ParcelRequest {
            handle: h,
            sequence,
            snap,
            west,
            south,
            east,
            north,
        }) = tool.ask_hover_parcel(&world, spot, now)
        else {
            panic!("the parcel under the brush is asked for");
        };
        assert_eq!((h, sequence, snap), (handle, aurora_net::land::HOVERED_PARCEL_SEQ_ID, false));
        assert_eq!((west, south, east, north), (20.0, 32.0, 24.0, 36.0));
        // same cell: not again before the retry delay
        assert!(tool.ask_hover_parcel(&world, spot + Vec3::new(1.0, 1.0, 0.0), now).is_none());
        assert!(tool.ask_hover_parcel(&world, spot, now + crate::hover_tips::PARCEL_RETRY).is_some());
        // a known parcel is not asked for
        let mut bitmap = vec![0u8; 64 * 64 / 8];
        let cell = 8 * 64 + 5;
        bitmap[cell / 8] |= 1 << (cell % 8);
        world.note_seen_parcel(
            handle,
            std::sync::Arc::new(ParcelInfo {
                local_id: 5,
                bitmap,
                ..Default::default()
            }),
        );
        assert!(
            tool.ask_hover_parcel(&world, spot, now + crate::hover_tips::PARCEL_RETRY * 3)
                .is_none()
        );
    }
}

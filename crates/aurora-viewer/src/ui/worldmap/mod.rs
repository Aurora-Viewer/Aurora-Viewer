// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h, llui/llfloaterreg.cpp,
//   llui/llfloaterreg.h, newview/llfloaterworldmap.cpp,
//   newview/llfloaterworldmap.h, newview/llworldmapview.cpp,
//   newview/llworldmapview.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! World map floater (LLFloaterWorldMap + LLWorldMapView): map server tiles
//! by mip level with coarser levels shown while the current one loads,
//! region names and access, people, hubs, land for sale and events,
//! home, our position and camera cone, the tracked location; wheel zoom
//! around the pointer, drag pan, click to track, double-click to teleport.
//! Two layouts (Preferences › Aurora › World map): the map filling the
//! window with its controls floating over it (`overlay.rs`, the default),
//! or Firestorm's right panel with the legend, landmarks, region search,
//! the coordinates and the teleport / SLurl buttons. Discover's "Legacy
//! map" shows the second one, flat at every zoom (`open_legacy`).
//!
//! Ported from Firestorm's llworldmapview.cpp / llfloaterworldmap.cpp
//! (originally LGPL 2.1, Linden Research, Inc.).

// its projection also lays the grid on Destinations' globe (place_search)
pub(crate) mod globe;
mod overlay;
mod projection;
mod sectors;
// Discover's planet stands in the same sky, and shows the same map up close
pub(crate) mod sky;

use super::map_tiles::{MAP_LEVELS, MapTiles, scale_to_level, tile_origin};
use super::minimap::{MapCamera, TRACK_COLOR, View, draw_directions, draw_self, draw_tracking, text_shadow, to_global};
use super::widgets::{self, Floater};
use crate::place_search::{MapMark, MapMarks};
use crate::settings::{MapSettings, WorldMapStyle};
use crate::theme::Palette;
use crate::world::World;
use crate::world::place_details::Source;
use crate::world::worldmap::{SIM_ACCESS_NONE, SimInfo, Track, access_label, location_label, teleport_command};
use aurora_net::{NetCommand, map_item};
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Ocean under the tiles (#1D475F).
pub(crate) const OCEAN: Color32 = Color32::from_rgb(0x1D, 0x47, 0x5F);
const DOWN_FILL: Color32 = Color32::from_rgba_premultiplied(20, 0, 0, 102);
/// Labels from this zoom (DRAW_TEXT_THRESHOLD, px per region).
const DRAW_TEXT_THRESHOLD: f32 = 96.0;
/// Region info, people and items up to this mip level (DRAW_SIMINFO_THRESHOLD).
const DRAW_SIMINFO_THRESHOLD: u32 = 3;
/// Zoom slider: log2(scale / 256), up to 4096 px per region.
const ZOOM_MAX: f32 = 4.0;
const ZOOM_MIN: f32 = -8.0;
/// Zoom animation (MAP_ZOOM_ACCELERATION_TIME / MAP_ZOOM_MAX_INTERP).
const ZOOM_TIME: f32 = 0.3;
const ZOOM_MAX_INTERP: f32 = 0.5;
/// Pan smoothing time constants (MAP_ITERP_TIME_CONSTANT, centering).
const PAN_TAU: f32 = 0.75;
/// The side panel layout's column, and the least room its map keeps beside it.
const SIDE_W: f32 = 236.0;
const SIDE_MAP_MIN: (f32, f32) = (120.0, 160.0);
const PAN_TAU_CENTER: f32 = 0.1;
/// A move of the camera's global position by more than this in one frame,
/// during a teleport or just after it (`TELEPORT_SETTLE`), is the teleport's
/// jump: with `world_keep_place_on_teleport` the map stays on its place.
const JUMP_M: f64 = 32.0;
/// Frames after a teleport finished during which the camera may still land
/// on the arrival (a camera placed the frame after the agent).
const TELEPORT_SETTLE: u32 = 30;
/// Items clickable within this many points.
const ITEM_PICK: f32 = 6.0;
/// A list's places shown together (Discover's "Legacy map" above its list)
/// take this much of the map: the rest is for their pins.
const MARKS_FILL: f64 = 0.75;
/// The regions across the legacy map at its widest (`open_legacy`): the
/// square the mainland lies in (`globe::GRID_CENTER`).
const GRID_ACROSS: f32 = 2048.0;
/// The names of its pins under the pointer, at most.
const MARK_NAMES: usize = 8;
/// What makes the map fluid, Aurora's own (the reference viewers show
/// tiles, names and icons at once, and stop a drag where it is let go);
/// none of the timed ones with "Reduce animations":
/// - a tile that has just come fades in over this long (seconds);
pub(crate) const TILE_FADE: f32 = 0.25;
/// - a drag let go faster than this (points a second) carries on, slowing
///   with this time constant (seconds; it runs speed × TAU further), up to
///   that speed, and stops below the last;
const FLING_MIN: f32 = 150.0;
const FLING_TAU: f32 = 0.3;
const FLING_MAX: f32 = 5000.0;
const FLING_STOP: f32 = 10.0;
/// - the regions' names fade in from this zoom (pixels per region) up to
///   DRAW_TEXT_THRESHOLD, where the reference viewers show them;
const TEXT_FADE_FROM: f32 = 80.0;
/// - the icons and people, shown from DRAW_SIMINFO_THRESHOLD's level (more
///   than 32 pixels per region), fade in up to this zoom.
const INFO_FADE_TO: f32 = 48.0;

/// Kinds of map items drawn as icons.
#[derive(Clone, Copy, PartialEq)]
enum ItemKind {
    Infohub,
    Telehub,
    ForSale,
    ForSaleAdult,
    EventPg,
    EventMature,
    EventAdult,
}

pub struct WorldMapUi {
    /// Pan in points (y down) and its smoothed target.
    pan: Vec2,
    target_pan: Vec2,
    pan_tau: f32,
    /// A drag let go fast, still going: points a second, slowing down
    /// (FLING_TAU); it slides the flat map or turns the globe.
    fling: Vec2,
    /// The map's body was drawn this frame: a fling stops when it was not
    /// (the map minimized or hidden with the interface), so that it does not
    /// carry on when the map shows again.
    body_drawn: bool,
    /// The global position the pan is relative to (the camera's) last
    /// frame, while the map is open (`keep_place`).
    anchor: Option<(f64, f64)>,
    /// `World::teleports_finished` last frame: a teleport finished since.
    teleports_seen: u64,
    /// Frames left of the last teleport's `TELEPORT_SETTLE`.
    settling: u32,
    /// log2(pixels per region / 256), animated towards `target_zoom`.
    zoom: f32,
    target_zoom: f32,
    /// Pointer the zoom keeps fixed, relative to the view center.
    zoom_pivot: Option<Vec2>,
    was_open: bool,
    /// The legacy map (`open_legacy`), until the window closes.
    legacy: bool,
    /// A list's places are kept in view until the map is moved.
    follow_marks: bool,
    /// What the map was last moved to for them: their view (`marks_view`),
    /// or the whole grid (None) while some are still to come.
    marks_shown: Option<Option<((f64, f64), f32)>>,
    focus_search: bool,
    tiles_complete: bool,
    search: String,
    selected: Option<(u32, u32)>,
    /// Inventory landmark picked in the list (item id, asset id, name).
    landmark: Option<(Uuid, Uuid, String)>,
    last_scale: f32,
    /// The floating panels of the full-frame layout.
    ov: overlay::Overlay,
    /// Inventory thumbnails, avatar pictures and landmark folders to load
    /// (drained by the app).
    pub wanted_images: HashSet<Uuid>,
    pub wanted_pics: HashSet<Uuid>,
    pub want_folders: HashSet<Uuid>,
    /// AURORA_DEMO_MAP=legacy: the side panel without touching the setting.
    pub demo_style: Option<WorldMapStyle>,
    /// AURORA_DEMO_MAP=keep-place: "Keep the place after a teleport" on
    /// without touching the setting.
    pub demo_keep_place: bool,
    /// AURORA_DEMO_MAP=scale:<pixels per region>: the map's zoom for this
    /// launch, never written to the setting (`maps.world_scale`).
    pub demo_scale: Option<f32>,
    /// The teleport history's days in the drawer: the zone of Places
    /// (`tp_history_zone`), set by the app before each frame.
    pub history_zone: crate::settings::HistoryZone,
    /// The session's grid is Second Life's, set by the app before each
    /// frame: the globe seen whole is then around the mainland, on another
    /// grid around the place the map shows (`globe::middle_for`).
    pub second_life: bool,
    /// The session's grid is Second Life's main grid (Agni), set by the app
    /// before each frame: the only one the sectors' atlas maps
    /// (`sectors.rs`).
    pub agni: bool,
    /// The globe, shown in place of the flat map once zoomed out past its
    /// widest view (`globe.rs`); `globe_pending` opens it at the next frame.
    globe: Option<globe::Globe>,
    globe_pending: bool,
    /// AURORA_DEMO_MAP=globe: the pending globe opens seen whole.
    demo_whole: bool,
    /// The globe's smallest zoom for the map's last size (seen whole).
    globe_min: f32,
    /// AURORA_DEMO_MAP=globe-terminator: the globe turns to where day meets
    /// night, once the sun is known.
    demo_terminator: bool,
    /// AURORA_DEMO_MAP=globe-zoom:<zoom>: the globe pinned for this launch
    /// (the saved switch untouched), at that zoom.
    demo_pin: Option<f32>,
    demo_pinned: bool,
    /// The night sky behind the globe (its texture, once baked).
    sky: sky::Sky,
    /// The flat map's widest zoom for the map's last size.
    zoom_min: f32,
}

impl Default for WorldMapUi {
    fn default() -> Self {
        WorldMapUi {
            pan: Vec2::ZERO,
            target_pan: Vec2::ZERO,
            pan_tau: PAN_TAU,
            fling: Vec2::ZERO,
            body_drawn: false,
            anchor: None,
            teleports_seen: 0,
            settling: 0,
            zoom: -1.0,
            target_zoom: -1.0,
            zoom_pivot: None,
            was_open: false,
            legacy: false,
            follow_marks: false,
            marks_shown: None,
            focus_search: false,
            tiles_complete: false,
            search: String::new(),
            selected: None,
            landmark: None,
            last_scale: 0.0,
            ov: Default::default(),
            wanted_images: HashSet::new(),
            wanted_pics: HashSet::new(),
            want_folders: HashSet::new(),
            demo_style: None,
            demo_keep_place: false,
            demo_scale: None,
            history_zone: crate::settings::HistoryZone::default(),
            second_life: true,
            // the app says so before each frame; no atlas built until then
            agni: false,
            globe: None,
            globe_pending: false,
            demo_whole: false,
            globe_min: ZOOM_MIN,
            demo_terminator: false,
            demo_pin: None,
            demo_pinned: false,
            sky: Default::default(),
            zoom_min: ZOOM_MIN,
        }
    }
}

pub enum WorldMapAction {
    TrackRegion(String),
    TeleportHome,
    TeleportLandmark(Uuid),
    /// A place of the history, by its global position: on another OpenSim
    /// grid the app goes through its gatekeeper.
    TeleportHistory(glam::DVec3),
    /// The place card's "Info": the profile of the place.
    OpenPlace(Source),
}

/// Pictures the full-frame map shows, by id: inventory thumbnails
/// (`wanted_images`) and avatar pictures (`wanted_pics`).
pub struct MapPictures<'a> {
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    pub avatars: &'a HashMap<Uuid, egui::TextureHandle>,
}

/// What the resident did on the map itself this frame.
#[derive(Default)]
struct MapInput {
    /// A click, a drag or the wheel: the search lets go of its suggestions.
    touched: bool,
    dragging: bool,
    /// A landmark pin clicked (its index in the pins), double-clicked.
    pin: Option<(usize, bool)>,
}

impl WorldMapUi {
    /// How the map open last frame is shown again, read once per frame
    /// drawn: true when a script without BEACON_FOCUS_MAP showed it last
    /// (`widgets::show_floater_quietly`) and no show of the user's came
    /// since the last frame (`widgets::take_floater_keyboard`).
    /// A show by a button or a link (`widgets::show_floater`) puts the
    /// keyboard in its search again, LLFloater::openFloater running
    /// LLFloaterWorldMap::onOpen on every showInstance; so does an expand of
    /// the minimized map by its toolbar button or Ctrl+M
    /// (LLFloaterReg::toggleInstance opens a floater that is not shown).
    /// Its title button only unminimizes (LLFloater::setMinimized) and takes
    /// nothing. A minimized map hidden with the interface expands when the
    /// interface comes back: a script's show waits with it, until a show by
    /// the user replaces it. A script's show after the user's leaves the
    /// keyboard that show gave the search (LLFloaterWorldMap::onOpen has
    /// focused it already; setVisibleAndFrontmost(false) takes nothing back),
    /// also while it waits for the map to draw.
    fn take_show(&mut self, ctx: &egui::Context) -> bool {
        let shown = widgets::take_floater_shown(ctx, "worldmap");
        let users = widgets::take_floater_keyboard(ctx, "worldmap");
        let expanding = widgets::floater_expand_asked(ctx, "worldmap") && widgets::floater_minimized(ctx, "worldmap");
        let quiet = if expanding {
            widgets::floater_shown_quietly(ctx, "worldmap")
        } else {
            widgets::take_floater_quiet(ctx, "worldmap")
        };
        let by_script = quiet && !users;
        if self.was_open && (shown || expanding) {
            self.focus_search |= !by_script;
        }
        by_script
    }

    /// AURORA_DEMO_MAP=search:<text>: the region search, as if typed.
    pub fn demo_search(&mut self, world: &mut World, text: &str) {
        self.search = text.to_owned();
        self.selected = None;
        world.map.search_region(text);
        self.ov.demo_search(text);
    }

    /// AURORA_DEMO_MAP=drawer:<landmarks|history|friends>: the drawer open
    /// on that tab.
    pub fn demo_drawer(&mut self, tab: &str) {
        self.ov.demo_drawer(tab);
    }

    /// The pan is relative to the camera, as LLWorldMapView::draw centres
    /// on getCameraPositionGlobal plus sPanX / sPanY: walking or flying,
    /// the map follows the camera. When a teleport finishes, the map
    /// centres on the agent again (LLFloaterWorldMap::onTeleportFinished,
    /// setPan(0, 0, true)); a failed or cancelled one leaves it. With
    /// `keep` (Aurora's own option, `world_keep_place_on_teleport`) a jump
    /// of the camera's global position (`JUMP_M`) while `teleporting` or
    /// just after a teleport moves the pan by the same distance the other
    /// way instead, so the map keeps showing the place it showed; any other
    /// move of the camera, a snap back from a far Alt view included, is
    /// followed. "Me" still centres on the agent.
    fn keep_place(&mut self, anchor: (f64, f64), keep: bool, teleporting: bool, teleport_done: bool) {
        let last = self.anchor.replace(anchor);
        self.settling = if teleport_done {
            TELEPORT_SETTLE
        } else {
            self.settling.saturating_sub(1)
        };
        if !keep {
            if teleport_done {
                self.follow_marks = false;
                self.pan = Vec2::ZERO;
                self.target_pan = Vec2::ZERO;
                self.fling = Vec2::ZERO;
            }
            return;
        }
        let Some(last) = last.filter(|_| teleporting || self.settling > 0) else {
            return;
        };
        let (dx, dy) = (anchor.0 - last.0, anchor.1 - last.1);
        if dx.hypot(dy) > JUMP_M {
            let s = f64::from(self.zoom.exp2());
            let d = vec2((dx * s) as f32, -(dy * s) as f32);
            self.pan += d;
            self.target_pan += d;
        }
    }

    /// AURORA_DEMO_MAP=…,globe: the map opens on the globe, with made-up
    /// tiles (the offline demo has no map server).
    pub fn demo_globe(&mut self, ctx: &egui::Context, tiles: &mut MapTiles, terminator: bool, zoom: Option<f32>) {
        self.demo_terminator = terminator;
        self.demo_pin = zoom;
        for ((x, y), image) in globe::demo_tiles() {
            let tex = ctx.load_texture(format!("demo-globe-{x}-{y}"), image, egui::TextureOptions::LINEAR);
            tiles.insert_ready(MAP_LEVELS, x, y, tex);
        }
        self.globe_pending = true;
        self.demo_whole = zoom.is_none();
    }

    /// The zoom buttons: on the flat map at its widest, zooming out goes
    /// on to the globe; on the globe they run down to it seen whole.
    fn zoom_step(&mut self, step: f32) {
        self.zoom_chosen();
        if self.globe.is_none() && step < 0.0 && self.target_zoom <= self.zoom_min + 1e-3 {
            self.globe_pending = true;
        }
        let lo = if self.globe.is_some() || self.globe_pending {
            self.globe_min
        } else {
            ZOOM_MIN
        };
        self.target_zoom = (self.target_zoom + step).clamp(lo, ZOOM_MAX);
        self.zoom_pivot = None;
    }

    /// The side column's slider.
    fn zoom_to(&mut self, zoom: f32) {
        self.zoom_chosen();
        self.target_zoom = zoom;
        self.zoom_pivot = None;
    }

    /// The resident chose a zoom (the buttons, the wheel, the slider, a
    /// region of the search): a list is no longer followed, and a flight of
    /// the globe, which sets the zoom too, ends.
    fn zoom_chosen(&mut self) {
        self.follow_marks = false;
        if let Some(g) = &mut self.globe {
            g.cancel_flight();
        }
    }

    fn can_zoom_in(&self) -> bool {
        self.target_zoom < ZOOM_MAX
    }

    fn can_zoom_out(&self) -> bool {
        self.globe.is_none() || self.target_zoom > self.globe_min + 1e-3
    }

    /// A globe on the place the map shows, around the grid's land.
    fn new_globe(&self, world: &World, cam: &MapCamera, pinned: bool) -> globe::Globe {
        let focus = self.view_center_grid(world, cam);
        globe::Globe::new(focus, self.second_life, pinned)
    }

    /// Where a globe that takes over starts (regions): the flat map's
    /// middle once it has slid to its target, so that a place shown as the
    /// map opens (Show on map, a place link) is where the globe opens.
    fn view_center_grid(&self, world: &World, cam: &MapCamera) -> glam::DVec2 {
        if let Some(g) = &self.globe {
            return g.focus();
        }
        let (cx, cy) = to_global(world, cam.pos);
        let ppm = self.zoom.exp2() as f64;
        glam::DVec2::new(cx - self.target_pan.x as f64 / ppm, cy + self.target_pan.y as f64 / ppm) / 256.0
    }

    /// "Center on my position" (the overlay's button): the globe turns to
    /// face us; the flat map pans back.
    fn center_on_me(&mut self, world: &World) {
        self.follow_marks = false;
        self.fling = Vec2::ZERO;
        if let Some(g) = self.globe.as_mut() {
            let (x, y) = to_global(world, world.agent.position);
            g.turn_to(glam::DVec2::new(x, y) / 256.0, self.target_zoom);
        } else {
            self.target_pan = Vec2::ZERO;
            self.pan_tau = PAN_TAU_CENTER;
        }
    }

    /// Center the map on a global position (centerOnTarget).
    fn center_on(&mut self, world: &World, cam: &MapCamera, x: f64, y: f64) {
        self.follow_marks = false;
        self.fling = Vec2::ZERO;
        if let Some(g) = self.globe.as_mut() {
            // the globe flies to it, landing at the zoom asked for (a
            // search's -1, else the zoom of the moment)
            g.turn_to(glam::DVec2::new(x, y) / 256.0, self.target_zoom);
            return;
        }
        let (cx, cy) = to_global(world, cam.pos);
        let s = 256.0 * self.zoom.exp2() / 256.0;
        let pan = vec2(-((x - cx) as f32 * s), (y - cy) as f32 * s);
        // in whole points, unless a zoom to come would magnify what they cut
        self.target_pan = if self.zoom == self.target_zoom { pan.floor() } else { pan };
        self.pan_tau = PAN_TAU_CENTER;
    }

    /// Show on map, llMapDestination's BEACON_FOCUS_MAP, a followed friend:
    /// centre on the place as soon as its region is known
    /// (LLFloaterWorldMap autofocus, centerOnTarget). On the legacy map, no
    /// further away than a search's result (`select_region`).
    fn focus(&mut self, world: &mut World, cam: &MapCamera) {
        if let Some((x, y)) = world.map.focus_target() {
            world.map.focus_track = false;
            if self.legacy && self.target_zoom < -1.0 {
                self.target_zoom = -1.0;
                self.zoom_pivot = None;
            }
            self.center_on(world, cam, x, y);
        }
    }

    /// Discover's "Legacy map": the map to show is the flat one with the
    /// side panel, at every zoom, whatever the settings say of the globe and
    /// of the layout. It is until the window closes, and leaves the settings
    /// as they are, the zoom included.
    pub fn open_legacy(&mut self) {
        self.legacy = true;
    }

    /// The flat map takes over from the globe, on the globe's middle or
    /// where it was going (a search from the globe zooms in on its place).
    fn leave_globe(&mut self, world: &World, cam: &MapCamera) {
        if let Some(g) = self.globe.take() {
            let at = g.destination() * 256.0;
            self.zoom = self.zoom.max(self.zoom_min);
            self.center_on(world, cam, at.x, at.y);
            self.pan = self.target_pan;
        }
    }

    /// "Legacy map" above a list of places: all of them in view, in a map of
    /// `size` points. While some are still being looked up, the grid seen
    /// whole: they come in on it, then the map moves to them.
    fn show_marks(&mut self, world: &World, cam: &MapCamera, size: Vec2, marks: &MapMarks) {
        let view = if marks.coming {
            None
        } else {
            let view = marks_view(&marks.places, size);
            if view.is_none() {
                return;
            }
            view
        };
        if self.marks_shown == Some(view) {
            return;
        }
        self.marks_shown = Some(view);
        let ((x, y), zoom) = view.unwrap_or_else(|| {
            let middle = globe::middle_for(self.second_life, self.view_center_grid(world, cam)) * 256.0;
            ((middle.x, middle.y), self.zoom_min)
        });
        self.target_zoom = zoom.max(self.zoom_min);
        self.zoom_pivot = None;
        self.center_on(world, cam, x, y);
        self.follow_marks = true;
    }

    /// Whether the map's body was drawn last (open, not minimized).
    pub fn drawn(&self) -> bool {
        self.body_drawn
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        tiles: &mut MapTiles,
        cam: &MapCamera,
        opts: &mut MapSettings,
        style: WorldMapStyle,
        pictures: &MapPictures,
        open: &mut bool,
    ) -> Vec<WorldMapAction> {
        let mut actions = Vec::new();
        // RlvUIEnabler::onToggleShowWorldMap (rlvui.cpp) closes the floater
        // and its generic floater filter (filterFloaterGeneric) refuses to
        // show it while @showworldmap holds, whatever asked for it: no frame
        // is drawn and no map item is asked for.
        *open &= !world.rlva.has("showworldmap");
        self.body_drawn = false;
        // a new World (a relog) counts from 0 again: no teleport there
        let teleport_done = world.teleports_finished > std::mem::replace(&mut self.teleports_seen, world.teleports_finished);
        if !*open {
            self.legacy = false;
            if std::mem::take(&mut self.was_open) || world.rlva.has("showworldmap") {
                // the places of a list leave with the map
                crate::place_search::clear_map_marks(ctx);
                self.follow_marks = false;
            }
            self.focus_search = false;
            self.fling = Vec2::ZERO;
            widgets::take_floater_quiet(ctx, "worldmap");
            widgets::take_floater_shown(ctx, "worldmap");
            widgets::take_floater_keyboard(ctx, "worldmap");
            return actions;
        }
        let by_script = self.take_show(ctx);
        if !self.was_open {
            // LLFloaterWorldMap::onOpen: back on our position, items reloaded,
            // and the location editor takes the keyboard when the floater
            // opens focused: always for the user (toolbar, menus, Ctrl+M, "show
            // on map"), with BEACON_FOCUS_MAP for a script
            self.was_open = true;
            self.focus_search = !by_script;
            self.pan = Vec2::ZERO;
            self.target_pan = Vec2::ZERO;
            let scale = self.demo_scale.unwrap_or(opts.world_scale);
            self.zoom = (scale.max(1.0) / 256.0).log2().clamp(ZOOM_MIN, ZOOM_MAX);
            self.target_zoom = self.zoom;
            self.anchor = None;
            self.globe = None;
            self.ov.reopen_card();
            world.map.reload_items(false);
        }
        let keep = opts.world_keep_place_on_teleport || self.demo_keep_place;
        self.keep_place(to_global(world, cam.pos), keep, world.teleporting, teleport_done);
        if teleport_done && !keep && self.globe.is_some() {
            // the globe, like the flat map, goes back to us after a teleport
            self.center_on_me(world);
        }
        self.focus(world, cam);
        // the globe, or one opening this frame (the switch, a zoom out past
        // the flat map's widest view, the demo)
        let globe_soon =
            !self.legacy && (self.globe.is_some() || opts.world_globe || self.globe_pending || self.demo_pinned || self.demo_pin.is_some());
        if globe_soon {
            // the region sky's sun and moon textures, as interface images
            let b = world.sky_bodies;
            for id in [b.sun, b.moon] {
                if !id.is_nil() {
                    self.wanted_images.insert(id);
                }
            }
            self.sky.bodies = sky::Bodies {
                sun: pictures.images.get(&b.sun).cloned(),
                moon: pictures.images.get(&b.moon).cloned(),
                sun_scale: b.sun_scale,
                moon_scale: b.moon_scale,
                moon_brightness: b.moon_brightness,
            };
        }
        let screen = ctx.content_rect();
        let aurora = self.demo_style.unwrap_or(style) == WorldMapStyle::Aurora;
        // the mockup's window: a map twice the side panel layout's. The
        // window keeps one size, so the legacy map opens in that of the
        // layout chosen
        let size = if aurora { vec2(1040.0, 640.0) } else { vec2(700.0, 600.0) };
        let default_pos = pos2((screen.width() - size.x).max(0.0) * 0.5, 60.0);
        if aurora && !self.legacy {
            let mut floater = Floater::new("worldmap", aurora_i18n::tr!("common-world-map"), default_pos, size).help(aurora_i18n::tr!(
                "ui-worldmap-click-place-marker-double-click-teleport-wheel-zoom-drag"
            ));
            floater.min_size = vec2(330.0, 300.0);
            floater.show(ctx, p, open, |ui| {
                self.full_frame(ui, p, world, tiles, cam, opts, pictures, &mut actions);
            });
            self.stop_fling_unless_drawn();
            return actions;
        }
        let title = if self.legacy {
            aurora_i18n::tr!("common-legacy-map")
        } else {
            aurora_i18n::tr!("common-world-map")
        };
        let mut floater = Floater::new("worldmap", title, default_pos, size);
        floater.min_size = side_panel_min_size(ctx);
        floater
            .help(aurora_i18n::tr!(
                "ui-worldmap-click-place-marker-double-click-teleport-wheel-zoom-drag"
            ))
            // The side column's rows (X / Y / Z, the buttons) can measure
            // wider than `side` with a wide font or a larger text, and the
            // map takes all the rest: egui's frame followed the body, so the
            // window grew by that excess at every frame up to the screen's
            // width, and snapped back after each drag of an edge (#2669).
            // The body is laid out in the window's rect instead.
            .steady_size()
            .show(ctx, p, open, |ui| {
                let avail = ui.available_size();
                let gap = ui.spacing().item_spacing.x;
                ui.horizontal_top(|ui| {
                    let map_size = vec2(
                        (avail.x - SIDE_W - gap).max(SIDE_MAP_MIN.0).floor(),
                        avail.y.max(SIDE_MAP_MIN.1).floor(),
                    );
                    self.map(ui, p, world, tiles, cam, opts, map_size, None);
                    ui.vertical(|ui| {
                        ui.set_width(SIDE_W);
                        ui.set_max_width(SIDE_W);
                        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                        let footer_height = side_footer_height(ui.ctx());
                        let scroll_height = (avail.y - footer_height - ui.spacing().item_spacing.y).max(0.0);
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt("worldmap-side")
                            .auto_shrink([false, false])
                            .max_height(scroll_height)
                            .show(ui, |ui| {
                                self.side_panel(ui, p, world, cam, opts, &mut actions);
                            });
                        let footer = ui.vertical(|ui| self.position_panel(ui, p, world, cam, &mut actions));
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(side_footer_id(), footer.response.rect.height()));
                    });
                });
            });
        self.stop_fling_unless_drawn();
        actions
    }

    /// A fling stops on a frame the map's body was not drawn (the map
    /// minimized, or hidden with the interface): `map` slows it down only
    /// while it draws, and it would carry on when the map shows again.
    fn stop_fling_unless_drawn(&mut self) {
        if !self.body_drawn {
            self.fling = Vec2::ZERO;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn map(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &mut World,
        tiles: &mut MapTiles,
        cam: &MapCamera,
        opts: &mut MapSettings,
        size: Vec2,
        full_frame: Option<&[overlay::Pin<'_>]>,
    ) -> MapInput {
        // the full-frame layout: its labels, and the landmarks as pins
        let aurora = full_frame.is_some();
        let pins = full_frame.unwrap_or(&[]);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        self.body_drawn = true;
        let painter = ui.painter_at(rect);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        // "Reduce animations" (`theme::apply_motion`): no fade in time, no fling
        let still = ui.style().animation_time <= 0.0;
        let had_globe = self.globe.is_some();
        // a press on the map stops a fling; a drag let go fast starts one,
        // at the pointer's speed as it was let go
        if resp.is_pointer_button_down_on() || still {
            self.fling = Vec2::ZERO;
        }
        if resp.drag_stopped() && !still {
            let v = ui.input(|i| i.pointer.velocity());
            let speed = v.length();
            self.fling = if speed >= FLING_MIN {
                v * (FLING_MAX / speed).min(1.0)
            } else {
                Vec2::ZERO
            };
        }

        // --- zoom (wheel around the pointer, animated) and pan ---
        let mut zoom_min = {
            // adjustZoomSliderBounds: at most 512 regions across
            let ppr = ((rect.width().min(rect.height()) / 512.0 / 0.2).floor() * 0.2).clamp(1.0, 128.0);
            (ppr / 256.0).log2().max(ZOOM_MIN)
        };
        if self.legacy {
            // on to the whole grid, a list's places lying all over it: it has
            // no globe for that
            zoom_min = zoom_min.min((rect.width().min(rect.height()) / GRID_ACROSS / 256.0).log2());
        }
        let mut input = MapInput {
            touched: resp.drag_started() || resp.clicked(),
            dragging: resp.dragged(),
            pin: None,
        };
        self.zoom_min = zoom_min;
        let globe_min = globe::min_zoom(rect);
        self.globe_min = globe_min;
        // the map's Globe switch: on, the globe at every zoom; off, the flat
        // map, whose widest view goes on to an unpinned globe
        if let Some(z) = self.demo_pin.take() {
            self.globe = Some(self.new_globe(world, cam, true));
            self.zoom = z.clamp(globe_min, ZOOM_MAX);
            self.target_zoom = self.zoom;
            self.demo_pinned = true;
        }
        if self.legacy {
            self.globe_pending = false;
            self.leave_globe(world, cam);
        } else if opts.world_globe || self.demo_pinned {
            match &mut self.globe {
                Some(g) => g.pinned = true,
                None => self.globe = Some(self.new_globe(world, cam, true)),
            }
        } else if let Some(g) = &mut self.globe {
            g.pinned = false;
        }
        if std::mem::take(&mut self.globe_pending) && self.globe.is_none() {
            self.globe = Some(self.new_globe(world, cam, opts.world_globe));
            if std::mem::take(&mut self.demo_whole) {
                // opened on the globe (the demo): seen whole
                self.zoom = globe_min + 0.6;
                self.target_zoom = self.zoom;
            }
        }
        if crate::place_search::take_map_fit(ui.ctx()) {
            self.follow_marks = true;
            self.marks_shown = None;
        } else if input.touched {
            self.follow_marks = false;
        }
        if self.follow_marks
            && let Some(marks) = crate::place_search::map_marks(ui.ctx())
        {
            self.show_marks(world, cam, rect.size(), &marks);
        }
        let lo = if self.globe.is_some() { globe_min } else { zoom_min };
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                input.touched = true;
                self.zoom_chosen();
                let widest = self.target_zoom <= zoom_min + 1e-3 && self.zoom <= zoom_min + 0.01;
                if scroll < 0.0 && self.globe.is_none() && widest && !self.legacy {
                    // zooming out past the widest flat view: the globe
                    self.globe = Some(self.new_globe(world, cam, false));
                }
                let lo = if self.globe.is_some() { globe_min } else { zoom_min };
                self.target_zoom = (self.target_zoom + scroll / 50.0 / 3.0).clamp(lo, ZOOM_MAX);
                self.zoom_pivot = resp.hover_pos().map(|m| m - rect.center());
            }
        }
        self.target_zoom = self.target_zoom.clamp(lo, ZOOM_MAX);
        if let Some(g) = &self.globe
            && !g.pinned
            && self.target_zoom > zoom_min + 1e-3
        {
            // an unpinned globe zoomed back in past the flat map's widest
            // view: the flat map
            self.leave_globe(world, cam);
        }
        // a flight to a place (search, landmark, Show on map, our
        // position): it sets the zoom while it lasts
        if let Some(g) = &mut self.globe
            && let Some(z) = g.fly(dt, self.zoom, rect.width())
        {
            self.zoom = z.clamp(lo, ZOOM_MAX);
            self.target_zoom = self.zoom;
            self.zoom_pivot = None;
            self.fling = Vec2::ZERO;
            ui.ctx().request_repaint();
        }
        if self.globe.is_some() != had_globe {
            // a fling's points do not carry from the flat map to the globe
            self.fling = Vec2::ZERO;
        }
        let old_zoom = self.zoom;
        let old_scale = 256.0 * self.zoom.exp2();
        if (self.zoom - self.target_zoom).abs() > 0.005 {
            let k = (dt / ZOOM_TIME).min(ZOOM_MAX_INTERP);
            self.zoom += (self.target_zoom - self.zoom) * k;
        } else {
            self.zoom = self.target_zoom;
            self.zoom_pivot = None;
        }
        let scale = 256.0 * self.zoom.exp2();
        if let Some(g) = &mut self.globe {
            // the globe: the point under the pivot stays put, a drag turns
            // it
            if scale != old_scale {
                let at = rect.center() + self.zoom_pivot.unwrap_or(Vec2::ZERO);
                let v = g.view(rect, old_zoom);
                if let Some(under) = v.to_grid(at) {
                    g.zoom_about(&v, under, (scale / old_scale) as f64);
                }
            }
            if resp.dragged() {
                let v = g.view(rect, self.zoom);
                g.drag(&v, resp.drag_delta());
            } else if self.fling != Vec2::ZERO {
                // let go fast: it keeps turning, slowing down
                let v = g.view(rect, self.zoom);
                g.drag(&v, self.fling * dt);
            }
            if self.demo_scale.is_none() {
                opts.world_scale = scale.max(256.0 * zoom_min.exp2());
            }
        } else {
            if scale != old_scale {
                // LLWorldMapView::setScale: the point under the pivot stays put
                let kk = scale / old_scale;
                let rel = self.zoom_pivot.unwrap_or(Vec2::ZERO);
                self.pan = self.pan * kk + rel * (1.0 - kk);
                self.target_pan = self.target_pan * kk + rel * (1.0 - kk);
            }
            if self.demo_scale.is_none() && !self.legacy {
                opts.world_scale = scale;
            }
            if resp.dragged() {
                self.pan += resp.drag_delta();
                self.target_pan = self.pan;
                self.pan_tau = PAN_TAU;
            } else if self.fling != Vec2::ZERO {
                // let go fast: it keeps sliding, slowing down
                self.pan += self.fling * dt;
                self.target_pan = self.pan;
            } else {
                let k = 1.0 - (-dt / self.pan_tau).exp2();
                self.pan += (self.target_pan - self.pan) * k;
            }
        }
        if self.fling != Vec2::ZERO {
            self.fling = fling_after(self.fling, dt);
            ui.ctx().request_repaint();
        }
        if scale != self.last_scale {
            self.tiles_complete = false;
            self.last_scale = scale;
        }

        let ppm = scale / 256.0;
        let me = to_global(world, world.agent.position);
        let proj = match &mut self.globe {
            Some(g) => {
                let v = g.view(rect, self.zoom);
                // the region's sun and moon over our position
                let (sun, moon) = world.sky_directions;
                let light = (sun.is_finite() && moon.is_finite() && sun.length_squared() > 1e-6).then(|| {
                    let sun = sun.normalize();
                    globe::Light::from_region(v.cap(), glam::DVec2::new(me.0, me.1) / 256.0, sun, moon.normalize_or(-sun))
                });
                if let Some(l) = light.filter(|_| std::mem::take(&mut self.demo_terminator)) {
                    // between us and the point under the sun: day and night
                    // both in view
                    let up = globe::to_local(v.cap(), glam::DVec2::new(me.0, me.1) / 256.0);
                    g.turn_to(globe::from_local(v.cap(), up + l.sun.as_dvec3()), self.zoom);
                }
                let v = v.with_light(light.as_ref());
                v.paint_backdrop(&painter, rect, &mut self.sky, light.as_ref());
                projection::Projection::Globe(v)
            }
            None => {
                painter.rect_filled(rect, 0.0, OCEAN);
                projection::Projection::Flat(View::new(rect.center() + self.pan, to_global(world, cam.pos), ppm, 0.0))
            }
        };
        let level = scale_to_level(scale);
        let info = level <= DRAW_SIMINFO_THRESHOLD;
        // the regions' names, and the icons and people, fade in with the
        // zoom (TEXT_FADE_FROM, INFO_FADE_TO)
        let text_fade = zoom_in_fade(scale, TEXT_FADE_FROM, DRAW_TEXT_THRESHOLD);
        let mut info_painter = painter.clone();
        info_painter.multiply_opacity(zoom_in_fade(scale, 32.0, INFO_FADE_TO));

        // --- tiles (coarser levels under the loading one, and under one
        // still fading in) ---
        if let Some((gmin, gmax)) = proj.bounds(rect) {
            let fade = if still { 0.0 } else { TILE_FADE };
            if !self.tiles_complete {
                for l in (level + 1..=MAP_LEVELS).rev() {
                    draw_level(&painter, tiles, &proj, gmin, gmax, l, false, fade);
                }
                if level > 1 {
                    draw_level(&painter, tiles, &proj, gmin, gmax, level - 1, false, fade);
                }
            }
            self.tiles_complete = draw_level(&painter, tiles, &proj, gmin, gmax, level, true, fade);
        }

        // --- regions: down ones, labels, people counts ---
        let my_sim = {
            let g = to_global(world, world.agent.position);
            world.map.sim_at_global(g.0, g.1).map(|(k, _)| k)
        };
        let mut visible = Vec::new();
        let mut shown = Vec::new();
        for (key, s) in &world.map.sims {
            let x0 = key.0 as f64 * 256.0;
            let y0 = key.1 as f64 * 256.0;
            let Some(r) = proj.box_rect(x0, y0, x0 + s.size_x as f64, y0 + s.size_y as f64) else {
                continue;
            };
            if !r.intersects(rect) {
                continue;
            }
            visible.push(*key);
            shown.push((*key, r));
        }
        // --- the regions' faint borders, then the sectors of Agni's
        // community atlas, under the regions' names and the marks ---
        if opts.world_region_borders {
            sectors::paint_region_borders(&painter, &proj, &visible, &world.map.sims, scale);
        }
        if self.agni
            && opts.world_sectors
            && let Some(atlas) = sectors::agni(painter.ctx())
        {
            sectors::paint_sectors(&painter, &proj, rect, atlas, scale, !world.rlva.has("showloc"));
        }
        for (key, r) in shown.iter().map(|(k, r)| (k, *r)) {
            let Some(s) = world.map.sims.get(key) else {
                continue;
            };
            if s.is_down() {
                painter.rect_filled(r, 0.0, DOWN_FILL);
            }
            if text_fade <= 0.0 || world.rlva.has("showloc") {
                continue;
            }
            let mut lp = painter.with_clip_rect(r.intersect(rect));
            lp.multiply_opacity(text_fade);
            if aurora {
                let n: i32 = world.map.agents.get(key).map(|v| v.iter().map(|a| a.2).sum()).unwrap_or(0) + i32::from(my_sim == Some(*key));
                let coords = opts.world_grid_coords.then_some(*key);
                region_label(&lp, p, r, s, n, coords);
            } else {
                let mut y = r.bottom() - 2.0;
                if opts.world_grid_coords {
                    text_shadow(
                        &lp,
                        pos2(r.left() + 3.0, y - 28.0),
                        egui::Align2::LEFT_BOTTOM,
                        &format!("({}, {})", key.0, key.1),
                        11.0,
                        Color32::WHITE,
                    );
                }
                let n: i32 = world.map.agents.get(key).map(|v| v.iter().map(|a| a.2).sum()).unwrap_or(0) + i32::from(my_sim == Some(*key));
                let second = if s.is_down() || n == 0 {
                    format!("({})", s.access_label())
                } else {
                    format!("({n} - {})", s.access_label())
                };
                text_shadow(
                    &lp,
                    pos2(r.left() + 3.0, y),
                    egui::Align2::LEFT_BOTTOM,
                    &second,
                    11.0,
                    Color32::WHITE,
                );
                y -= 14.0;
                lp.text(
                    pos2(r.left() + 4.0, y + 1.0),
                    egui::Align2::LEFT_BOTTOM,
                    &s.name,
                    egui::FontId::proportional(12.5),
                    Color32::from_black_alpha(200),
                );
                lp.text(
                    pos2(r.left() + 3.0, y),
                    egui::Align2::LEFT_BOTTOM,
                    &s.name,
                    egui::FontId::proportional(12.5),
                    Color32::WHITE,
                );
            }
        }
        if info && opts.world_people {
            for key in &visible {
                if !world.map.sims.get(key).is_some_and(|s| s.is_down()) {
                    world.map.want_agents(*key);
                }
            }
        }

        // --- items: hubs, land for sale, events ---
        let mut hits: Vec<(Pos2, ItemKind, usize)> = Vec::new();
        if info {
            for (kind, ty, on) in [
                (ItemKind::ForSale, map_item::LAND_FOR_SALE, opts.world_land_for_sale),
                (ItemKind::ForSaleAdult, map_item::LAND_FOR_SALE_ADULT, opts.world_land_for_sale),
                (ItemKind::EventPg, map_item::PG_EVENT, opts.world_events),
                (
                    ItemKind::EventMature,
                    map_item::MATURE_EVENT,
                    opts.world_events && opts.world_mature_events,
                ),
                (
                    ItemKind::EventAdult,
                    map_item::ADULT_EVENT,
                    opts.world_events && opts.world_adult_events,
                ),
                (ItemKind::Telehub, map_item::TELEHUB, true),
            ] {
                if !on {
                    continue;
                }
                let Some(list) = world.map.items.get(&ty) else {
                    continue;
                };
                for (i, it) in list.iter().enumerate() {
                    let kind = if ty == map_item::TELEHUB {
                        if it.extra2 != 0 { ItemKind::Infohub } else { ItemKind::Telehub }
                    } else {
                        kind
                    };
                    if (kind == ItemKind::Infohub && !opts.world_infohubs) || (kind == ItemKind::Telehub && !opts.world_telehubs) {
                        continue;
                    }
                    let Some(sp) = proj.to_screen(it.x as f64, it.y as f64) else {
                        continue;
                    };
                    if !rect.contains(sp) {
                        continue;
                    }
                    let (icon, col) = item_icon(kind, p);
                    draw_icon(&info_painter, icon, sp, 16.0, col);
                    hits.push((sp, kind, i));
                }
            }
        }

        // --- landmarks of the inventory (the full-frame layout's layer) ---
        let mut pin_hits: Vec<(Pos2, usize)> = Vec::new();
        for (i, pin) in pins.iter().enumerate() {
            if let Some(sp) = proj.to_screen(pin.x, pin.y)
                && rect.expand(8.0).contains(sp)
            {
                pin_hits.push((draw_pin(&painter, p, sp), i));
            }
        }

        // --- the places of a list (Discover's "Legacy map" above its list) ---
        let hover_at = painter.ctx().pointer_hover_pos();
        let marks = crate::place_search::map_marks(painter.ctx()).unwrap_or_default();
        let mut names = Vec::new();
        for mark in &marks.places {
            let Some(sp) = proj.to_screen(mark.x, mark.y).filter(|sp| rect.contains(*sp)) else {
                continue;
            };
            draw_icon(&painter, "map-pin-filled", sp, 18.0, p.violet_light);
            if hover_at.is_some_and(|h| h.distance(sp) < 12.0) {
                names.push(&mark.name);
            }
        }
        // the names under the pointer, one below the other: seen from afar,
        // several pins share a spot
        if let Some(h) = hover_at {
            let mut at = h + vec2(14.0, -13.5);
            for name in names.into_iter().take(MARK_NAMES) {
                at.y = text_shadow(&painter, at, egui::Align2::LEFT_TOP, name, 12.5, Color32::WHITE).bottom();
            }
        }

        // --- home ---
        if let Some((hx, hy, _)) = world.map.home
            && let Some(sp) = proj.to_screen(hx, hy)
            && rect.contains(sp)
        {
            draw_icon(&painter, "home-filled", sp, 16.0, Color32::from_rgb(255, 214, 102));
        }

        // --- camera cone: white, fading out ---
        let dir = cam.dir.truncate();
        let dir = if dir.length() < 1e-3 { glam::Vec2::X } else { dir.normalize() };
        let cam_at = to_global(world, cam.pos);
        if let Some(apex) = proj.to_screen(cam_at.0, cam_at.1) {
            let len = cam.far * ppm;
            let half = cam.far * (cam.hfov * 0.5).tan() * ppm;
            let fwd = vec2(dir.x, -dir.y);
            let left = vec2(-fwd.y, fwd.x);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(apex, Color32::from_white_alpha(64));
            mesh.colored_vertex(apex + fwd * len + left * half, Color32::from_white_alpha(5));
            mesh.colored_vertex(apex + fwd * len - left * half, Color32::from_white_alpha(5));
            mesh.add_triangle(0, 1, 2);
            painter.add(egui::Shape::mesh(mesh));
        }

        // --- people (MAP_ITEM_AGENT_LOCATIONS, stacked dots) ---
        if info && opts.world_people {
            let k = super::colors::get();
            let col = super::colors::c(k.map_other);
            for key in &visible {
                for (x, y, n) in world.map.agents.get(key).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let Some(sp) = proj.to_screen(*x as f64, *y as f64) else {
                        continue;
                    };
                    for i in 0..(*n).clamp(1, 20) {
                        info_painter.circle(
                            sp - vec2(0.0, 3.0 * i as f32),
                            3.0,
                            col,
                            Stroke::new(1.0, Color32::from_black_alpha(160)),
                        );
                    }
                }
            }
        }

        // --- ourselves (on the globe's far side: not drawn) ---
        let me_col = super::colors::c(super::colors::get().map_me);
        if let Some(sp) = proj.to_screen(me.0, me.1) {
            if aurora && rect.shrink(2.0).contains(sp) {
                draw_heading(&painter, p, sp, dir);
            } else if rect.shrink(2.0).contains(sp) {
                draw_self(&painter, sp, 4.5, me_col);
            } else {
                draw_tracking(
                    &painter,
                    rect,
                    sp,
                    Color32::from_rgb(255, 204, 0),
                    0.0,
                    Some(aurora_i18n::tr!("ui-worldmap-you-are-here")),
                );
            }
        }

        // --- tracking ---
        if let Some(t) = &world.map.track
            && let Some(sp) = proj.to_screen(t.x, t.y)
        {
            if aurora && rect.shrink(2.0).contains(sp) {
                // the full-frame layout's pin: its card says the rest
                let color = if t.pending {
                    ui.ctx().request_repaint();
                    let v = 0.5 + 0.5 * (std::f32::consts::PI * (ui.input(|i| i.time) as f32 % 2.0)).cos();
                    p.danger.gamma_multiply(0.4 + 0.6 * v)
                } else if t.invalid {
                    p.muted
                } else {
                    p.danger
                };
                draw_destination(&painter, sp, color);
            } else if t.pending {
                let v = 0.5 + 0.5 * (std::f32::consts::PI * (ui.input(|i| i.time) as f32 % 2.0)).cos();
                let col = Color32::from_rgb(0, (v * 127.0) as u8, (v * 255.0) as u8);
                draw_tracking(&painter, rect, sp, col, 0.0, Some(aurora_i18n::tr!("common-loading-2")));
                ui.ctx().request_repaint();
            } else if t.invalid {
                draw_tracking(
                    &painter,
                    rect,
                    sp,
                    Color32::from_rgb(0, 128, 255),
                    0.0,
                    Some(aurora_i18n::tr!("ui-worldmap-invalid-location")),
                );
            } else {
                draw_tracking(&painter, rect, sp, TRACK_COLOR, 0.0, Some(&t.label));
                // the rating of the region there (a llMapDestination, a
                // place link), left of its label as in the navigation bar
                if rect.shrink(2.0).contains(sp)
                    && let Some((_, sim)) = world.map.sim_at_global(t.x, t.y)
                {
                    let font = egui::FontId::proportional(11.0);
                    let label = painter.layout_no_wrap(t.label.clone(), font.clone(), Color32::WHITE);
                    let row = ui.fonts_mut(|f| f.row_height(&font));
                    let side = 12.0;
                    let at = pos2(sp.x - label.size().x * 0.5 - side - 4.0, sp.y + 9.0 + (row - side) * 0.5);
                    let badge = Rect::from_min_size(at, Vec2::splat(side));
                    widgets::paint_maturity_badge(&painter, p, super::bars::maturity_name(sim.access), badge, 2);
                }
            }
        }

        if !aurora {
            draw_directions(&painter, rect, 0.0);
        }
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, p.raised), egui::StrokeKind::Inside);

        // --- ask the regions on screen (updateVisibleBlocks, level <= 3) ---
        if info && let Some(c) = proj.to_global(rect.center()) {
            let (cx, cy) = (c.0 / 256.0, c.1 / 256.0);
            let hw = (rect.width() * 0.5 / scale) as f64;
            let hh = (rect.height() * 0.5 / scale) as f64;
            world.map.want_regions(
                (cx - hw - 1.0) as i64,
                (cy - hh - 1.0) as i64,
                (cx + hw + 1.0) as i64,
                (cy + hh + 1.0) as i64,
            );
        }

        // --- tooltip ---
        let pointer = resp.hover_pos();
        let pin_at = |m: Pos2| pin_hits.iter().rev().find(|h| h.0.distance(m) < ITEM_PICK + 2.0).map(|h| h.1);
        if let Some(m) = pointer.filter(|_| !resp.dragged()) {
            let item = hits.iter().find(|h| h.0.distance(m) < ITEM_PICK).copied();
            let text = if let Some(i) = pin_at(m) {
                Some(pins[i].name.to_owned())
            } else if let Some((_, kind, i)) = item {
                world_ref_items(&world.map.items, item_type(kind), i).map(|it| item_tooltip_of(it, kind))
            } else {
                let at = proj.to_global(m);
                // the sector's name, over the sea too (not under RLVa @showloc)
                let sector = at
                    .filter(|_| self.agni && opts.world_sectors && !world.rlva.has("showloc"))
                    .and_then(|g| sectors::agni(painter.ctx()).and_then(|a| sectors::tooltip(a, g.0 / 256.0, g.1 / 256.0)));
                let region = at.and_then(|g| world.map.sim_at_global(g.0, g.1)).map(|(key, s)| {
                    let name = if world.rlva.has("showloc") {
                        aurora_i18n::tr!("rlva-hidden-region")
                    } else {
                        &s.name
                    };
                    let mut t = format!("{} ({})", name, s.access_label());
                    if !s.is_down() {
                        let n: i32 =
                            world.map.agents.get(&key).map(|v| v.iter().map(|a| a.2).sum()).unwrap_or(0) + i32::from(my_sim == Some(key));
                        if n > 0 {
                            t.push('\n');
                            t.push_str(&aurora_i18n::tr!("person-count", count = n));
                        }
                    }
                    for f in s.flag_labels() {
                        t.push('\n');
                        t.push_str(f);
                    }
                    t
                });
                match (region, sector) {
                    (Some(region), Some(sector)) => Some(format!("{region}\n{sector}")),
                    (region, sector) => region.or(sector),
                }
            };
            if let Some(t) = text {
                resp.clone().on_hover_text_at_pointer(t);
            }
        }

        // --- click: track an item or the spot; double-click: teleport ---
        let picked = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.double_clicked());
        if let Some(i) = picked.and_then(pin_at) {
            input.pin = Some((i, resp.double_clicked()));
        } else if let Some(m) = picked {
            self.landmark = None;
            let item = if info {
                hits.iter().find(|h| h.0.distance(m) < ITEM_PICK).copied()
            } else {
                None
            };
            let teleport = resp.double_clicked() && opts.world_double_click_tp;
            // a god arrives at 200 m (GODLY_TELEPORT_HEIGHT, LLWorldMapView)
            let z = if world.god_level > 0 { 200.0 } else { world.agent.position.z };
            match item.filter(|h| !matches!(h.1, ItemKind::Infohub | ItemKind::Telehub)) {
                Some((_, kind, i)) => {
                    let ty = item_type(kind);
                    if let Some(it) = world.map.items.get(&ty).and_then(|l| l.get(i)).cloned() {
                        let z = if matches!(kind, ItemKind::EventPg | ItemKind::EventMature | ItemKind::EventAdult) {
                            it.extra2 as f32
                        } else {
                            z
                        };
                        world.map.track_location(it.x as f64, it.y as f64, z, teleport);
                        if let Some(t) = world.map.track.as_mut() {
                            t.label = it.name.clone();
                            t.tooltip = item_tooltip_of(&it, kind);
                        }
                    }
                }
                None => {
                    if let Some((x, y)) = proj.to_global(m) {
                        world.map.track_location(x, y, z, teleport);
                    }
                }
            }
        }
        input
    }

    fn clear_button(&mut self, ui: &mut egui::Ui, world: &mut World) -> egui::Response {
        let response = ui
            .add_enabled(
                world.map.track.is_some() || self.landmark.is_some(),
                egui::Button::new(aurora_i18n::tr!("ui-waypoint-remove")),
            )
            .on_hover_text(aurora_i18n::tr!("ui-waypoint-remove-help"));
        if response.clicked() {
            world.map.clear_track();
            // Cancel the old search too: clearing its selection alone lets
            // the exact-match result create the beacon again next frame.
            world.map.search = None;
            self.search.clear();
            self.landmark = None;
            self.selected = None;
            self.center_on_me(world);
        }
        response
    }

    /// LLFloaterWorldMap::onCoordinatesCommit: editing a position creates
    /// a destination. Without tracking, use our current region / position
    /// (onClearBtn's mSetToUserPosition), with editable fields throughout.
    fn coordinates(&mut self, ui: &mut egui::Ui, p: &Palette, world: &mut World) -> Option<[egui::Response; 3]> {
        if world.rlva.has("showloc") {
            return None;
        }
        let tracked = world.map.track.clone();
        let (x, y, z) = if let Some(t) = &tracked {
            (t.x, t.y, t.z)
        } else {
            let (ox, oy) = world.main_origin()?;
            let pos = world.agent.position;
            (ox as f64 + pos.x as f64, oy as f64 + pos.y as f64, pos.z)
        };
        let ((ox, oy), name) = if let Some(((sx, sy), sim)) = world.map.sim_at_global(x, y) {
            ((sx as f64 * 256.0, sy as f64 * 256.0), sim.name.clone())
        } else {
            match &tracked {
                Some(t) => (
                    ((x / 256.0).floor() * 256.0, (y / 256.0).floor() * 256.0),
                    if t.pending {
                        aurora_i18n::tr!("common-loading-2")
                    } else {
                        aurora_i18n::tr!("ui-worldmap-invalid-location")
                    }
                    .to_owned(),
                ),
                None => {
                    let (ox, oy) = world.main_origin()?;
                    ((ox as f64, oy as f64), world.region_name())
                }
            }
        };
        ui.label(RichText::new(&name).size(12.5).color(p.ink));
        let (mut lx, mut ly, mut lz) = ((x - ox) as f32, (y - oy) as f32, z);
        let before = (lx, ly, lz);
        // each axis keeps its letter beside its field when the row wraps
        let width = SIDE_W.min(ui.available_width());
        let responses = column_row(ui, width, |ui| {
            [("X", &mut lx, 8191.0), ("Y", &mut ly, 8191.0), ("Z", &mut lz, 10000.0)].map(|(label, value, max)| {
                column_item(ui, egui::Id::unique(("worldmap-axis", label)), |ui| {
                    let pair = ui.horizontal(|ui| {
                        ui.label(RichText::new(label).size(12.0).color(p.muted));
                        ui.add(
                            egui::DragValue::new(value)
                                .custom_parser(aurora_i18n::parse_number)
                                .range(0.0..=max)
                                .speed(1.0)
                                .max_decimals(0)
                                .update_while_editing(false),
                        )
                    });
                    let width = pair.response.rect.width();
                    (pair.inner, width)
                })
            })
        });
        // TextEdit reports a change while a DragValue is still typing.
        // Track only a committed numeric change (or a drag of the value).
        if (lx, ly, lz) != before {
            self.landmark = None;
            world.map.track_location(ox + lx as f64, oy + ly as f64, lz, false);
            // Named events keep their title; a coordinate destination gets
            // the freshly formatted region / coordinates from track_location.
            if let Some(old) = tracked.filter(|t| !t.label.is_empty() && !t.label.starts_with(&name))
                && let Some(t) = &mut world.map.track
            {
                t.label = old.label;
            }
        }
        Some(responses)
    }

    fn friend_altitude_hint(ui: &mut egui::Ui, p: &Palette, world: &World) {
        if !world.rlva.has("showloc") && world.map.avatar.as_ref().is_some_and(|a| a.found && !a.altitude_known) {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-worldmap-friend-altitude-unknown"))
                    .size(12.0)
                    .color(p.muted),
            );
        }
    }

    fn side_panel(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &mut World,
        cam: &MapCamera,
        opts: &mut MapSettings,
        actions: &mut Vec<WorldMapAction>,
    ) {
        let heading = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(t).size(12.0).strong().color(p.violet_light));
            widgets::divider(ui, p);
        };
        let level = scale_to_level(256.0 * self.zoom.exp2());
        heading(ui, aurora_i18n::tr!("ui-worldmap-legend"));
        ui.horizontal(|ui| {
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-me"))
                .on_hover_text(aurora_i18n::tr!("ui-worldmap-center-map-on-my-position"))
                .clicked()
            {
                self.center_on_me(world);
            }
            // LLFloaterWorldMap's Go Home button: greyed under RLVa @tplm + @tploc
            let home = ui
                .add_enabled_ui(world.rlva_home_button_enabled(), |ui| {
                    widgets::flat_button(ui, p, aurora_i18n::tr!("common-home"))
                        .on_hover_text(aurora_i18n::tr!("common-go-home"))
                        .clicked()
                })
                .inner;
            if home {
                actions.push(WorldMapAction::TeleportHome);
            }
        });
        ui.add_enabled_ui(level <= DRAW_SIMINFO_THRESHOLD, |ui| {
            legend_check(
                ui,
                p,
                &mut opts.world_people,
                aurora_i18n::tr!("common-people"),
                None,
                super::colors::c(super::colors::get().map_other),
            );
            legend_check(
                ui,
                p,
                &mut opts.world_infohubs,
                aurora_i18n::tr!("ui-worldmap-infohubs"),
                Some("info-circle-filled"),
                item_icon(ItemKind::Infohub, p).1,
            );
            legend_check(
                ui,
                p,
                &mut opts.world_telehubs,
                aurora_i18n::tr!("ui-worldmap-telehubs"),
                Some("building-broadcast-tower-filled"),
                item_icon(ItemKind::Telehub, p).1,
            );
            legend_check(
                ui,
                p,
                &mut opts.world_land_for_sale,
                aurora_i18n::tr!("common-land-for-sale"),
                Some("tag-filled"),
                item_icon(ItemKind::ForSale, p).1,
            );
            legend_check(
                ui,
                p,
                &mut opts.world_events,
                aurora_i18n::tr!("ui-worldmap-events"),
                Some("calendar-event-filled"),
                item_icon(ItemKind::EventPg, p).1,
            );
            ui.add_enabled_ui(opts.world_events, |ui| {
                ui.indent("wm-ev", |ui| {
                    legend_check(
                        ui,
                        p,
                        &mut opts.world_mature_events,
                        aurora_i18n::tr!("ui-worldmap-moderate"),
                        None,
                        item_icon(ItemKind::EventMature, p).1,
                    );
                    legend_check(
                        ui,
                        p,
                        &mut opts.world_adult_events,
                        aurora_i18n::tr!("ui-worldmap-adult"),
                        None,
                        item_icon(ItemKind::EventAdult, p).1,
                    );
                });
            });
        });
        // the sectors of Agni's community atlas (sectors.rs), greyed on
        // another grid
        ui.add_enabled_ui(self.agni, |ui| {
            legend_check(
                ui,
                p,
                &mut opts.world_sectors,
                aurora_i18n::tr!("ui-worldmap-sectors"),
                Some("polygon"),
                p.violet_light,
            );
        })
        .response
        .on_hover_text(aurora_i18n::tr!("ui-worldmap-sectors-hint"))
        .on_disabled_hover_text(aurora_i18n::tr!("ui-worldmap-sectors-agni-only"));
        legend_check(
            ui,
            p,
            &mut opts.world_region_borders,
            aurora_i18n::tr!("ui-worldmap-region-borders"),
            Some("border-inner"),
            p.ink,
        );
        if !self.legacy {
            legend_check(
                ui,
                p,
                &mut opts.world_globe,
                aurora_i18n::tr!("ui-worldmap-globe"),
                Some("globe-filled"),
                p.teal,
            );
        }
        if level > DRAW_SIMINFO_THRESHOLD {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-worldmap-zoom-in-to-see-details"))
                    .size(11.0)
                    .color(p.muted),
            );
        }

        super::widgets::checkbox(
            ui,
            p,
            &mut opts.world_keep_place_on_teleport,
            aurora_i18n::tr!("ui-worldmap-keep-place-on-teleport"),
        )
        .on_hover_text(aurora_i18n::tr!("ui-worldmap-keep-place-on-teleport-help"));

        heading(ui, aurora_i18n::tr!("ui-worldmap-find-on-map"));
        // landmarks of the inventory, sorted
        let mut lms: Vec<(Uuid, Uuid, String)> = world
            .inventory
            .items
            .values()
            .filter(|i| i.asset_type == 3 && !i.asset_id.is_nil())
            .map(|i| (i.id, i.asset_id, i.name.clone()))
            .collect();
        lms.sort_by_key(|l| crate::natural_order::key(&l.2));
        let current = self
            .landmark
            .as_ref()
            .map(|l| l.2.clone())
            .unwrap_or_else(|| aurora_i18n::tr!("ui-worldmap-my-landmarks").into());
        egui::ComboBox::from_id_salt("worldmap-landmarks")
            .selected_text(current)
            .width(ui.available_width() - 4.0)
            .show_ui(ui, |ui| {
                if lms.is_empty() {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-worldmap-no-landmarks-in-inventory")).color(p.muted));
                }
                for l in lms {
                    let sel = self.landmark.as_ref().is_some_and(|c| c.0 == l.0);
                    if ui.selectable_label(sel, &l.2).clicked() {
                        world.map.clear_track();
                        self.landmark = Some(l);
                    }
                }
            });
        ui.add_space(4.0);
        let mut go = false;
        ui.horizontal(|ui| {
            // asked by id before the field is drawn, so that it has the
            // keyboard in the very frame it takes it; not in the window's
            // sizing pass (its first frame), whose widgets cannot keep it
            let focus_now = self.focus_search && !ui.is_sizing_pass();
            if focus_now {
                self.focus_search = false;
                ui.memory_mut(|m| m.request_focus(side_search_id()));
            }
            let width = ui.available_width() - 84.0;
            let r = widgets::search_text_edit(ui, p, &mut self.search, |edit| {
                edit.id(side_search_id())
                    .hint_text(aurora_i18n::tr!("ui-worldmap-regions-by-name"))
                    .desired_width(width)
            });
            // Firestorm's panel is tall enough to show its location field
            // under the landmarks; ours scrolls above the Position footer,
            // and in a short window the field that takes the keyboard sat
            // below the fold, unseen (#5823): bring it into view with it.
            if focus_now {
                r.scroll_to_me(Some(egui::Align::Center));
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            if widgets::flat_button(ui, p, aurora_i18n::tr!("ui-worldmap-search")).clicked() {
                go = true;
            }
        });
        if go && !self.search.trim().is_empty() {
            self.selected = None;
            world.map.search_region(&self.search);
        }
        if let Some((s, sent)) = world.map.search.clone() {
            let results: Vec<((u32, u32), String, u8)> = world
                .map
                .search_results()
                .into_iter()
                .map(|(k, i)| (k, i.name.clone(), i.access))
                .collect();
            if results.is_empty() {
                if sent.elapsed().as_secs_f32() > 3.0 {
                    ui.label(RichText::new(aurora_i18n::tr!("common-no-results")).size(12.0).color(p.muted));
                } else {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-worldmap-searching")).size(12.0).color(p.muted));
                }
            }
            // an exact name match is selected at once (updateSims)
            if self.selected.is_none()
                && let Some(r) = results.iter().find(|r| r.1.to_lowercase() == s).or(results.first())
            {
                let exact = r.1.to_lowercase() == s;
                self.selected = Some(r.0);
                if exact {
                    self.select_region(world, cam, r.0);
                }
            }
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("worldmap-results")
                .max_height(120.0)
                .show(ui, |ui| {
                    for (key, name, access) in &results {
                        let sel = self.selected == Some(*key);
                        // the navigation bar's badge, else the state in text
                        // (offline, unknown)
                        let clicked = ui
                            .horizontal(|ui| {
                                let badge = super::widgets::maturity_badge_of(ui, p, *access, 14.0).is_some();
                                let text = if badge {
                                    name.to_string()
                                } else {
                                    format!("{name}  ·  {}", access_label(*access))
                                };
                                widgets::search_list_item(ui, sel, RichText::new(text).size(12.5).color(p.ink)).clicked()
                            })
                            .inner;
                        if clicked {
                            self.selected = Some(*key);
                            self.select_region(world, cam, *key);
                        }
                    }
                });
        }

        heading(ui, aurora_i18n::tr!("common-zoom"));
        let mut z = self.target_zoom;
        if ui
            .add(
                egui::Slider::new(&mut z, self.zoom_min.min(ZOOM_MIN)..=ZOOM_MAX)
                    // its steps are its own: at rest it leaves the zoom of
                    // the wheel, a flight or a list as it is
                    .clamping(egui::SliderClamping::Edits)
                    .custom_parser(aurora_i18n::parse_number)
                    .step_by(0.2)
                    .show_value(false),
            )
            .changed()
        {
            self.zoom_to(z);
        }
    }

    fn position_panel(&mut self, ui: &mut egui::Ui, p: &Palette, world: &mut World, cam: &MapCamera, actions: &mut Vec<WorldMapAction>) {
        // the column's own width: the rows above (the list's, the X / Y / Z
        // fields) can have widened the layout past it
        let width = SIDE_W.min(ui.available_width());
        ui.add_space(4.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-worldmap-position"))
                .size(12.0)
                .strong()
                .color(p.violet_light),
        );
        widgets::divider(ui, p);
        if let Some((_, _, name)) = &self.landmark {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-worldmap-landmark", name = name.to_string()))
                    .size(12.0)
                    .color(p.ink),
            );
        }
        if self.coordinates(ui, p, world).is_none() {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-worldmap-click-on-the-map-to-choose-a-location"))
                    .size(12.0)
                    .color(p.muted),
            );
        }
        Self::friend_altitude_hint(ui, p, world);
        let tp_target = if let Some((_, asset, _)) = &self.landmark {
            Some(NetCommand::TeleportLandmark(*asset))
        } else {
            world
                .map
                .track
                .as_ref()
                .filter(|t| !t.pending && !t.invalid)
                .map(|t| teleport_command(t.x, t.y, t.z))
        };
        // greyed when RLVa would refuse it (the same check as the send)
        let tp_allowed = tp_target.as_ref().is_some_and(|c| world.rlva_allows_command(c, Uuid::nil()));
        ui.add_space(4.0);
        let id = |button: &str| egui::Id::unique(("worldmap-footer", button));
        column_row(ui, width, |ui| {
            if column_widget(ui, id("teleport"), |ui| {
                ui.add_enabled(tp_allowed, egui::Button::new(aurora_i18n::tr!("common-teleport-3")))
            })
            .clicked()
                && let Some(c) = tp_target.clone()
            {
                match c {
                    NetCommand::TeleportLandmark(a) => actions.push(WorldMapAction::TeleportLandmark(a)),
                    c => world.map.push(c),
                }
            }
            let slurl = self.current_slurl(world);
            if column_widget(ui, id("slurl"), |ui| {
                ui.add_enabled(slurl.is_some(), egui::Button::new(aurora_i18n::tr!("common-copy-slurl")))
            })
            .clicked()
                && let Some(u) = slurl
            {
                ui.ctx().copy_text(u);
            }
            let tracked = world.map.track.as_ref().map(|t| (t.x, t.y));
            if column_widget(ui, id("show"), |ui| {
                ui.add_enabled(tracked.is_some(), egui::Button::new(aurora_i18n::tr!("ui-worldmap-show-selection")))
            })
            .clicked()
                && let Some((x, y)) = tracked
            {
                self.center_on(world, cam, x, y);
            }
            // LLFloaterWorldMap::onTrackRegion; the name stays hidden under
            // RLVa @showloc
            let track_name = world
                .map
                .track
                .as_ref()
                .filter(|_| !world.rlva.has("showloc"))
                .and_then(|t| world.map.sim_at_global(t.x, t.y).map(|(_, s)| s.name.clone()));
            if column_widget(ui, id("track"), |ui| {
                ui.add_enabled(
                    track_name.is_some(),
                    egui::Button::new(aurora_i18n::tr!("region-tracker-track-region")),
                )
            })
            .clicked()
                && let Some(name) = track_name
            {
                actions.push(WorldMapAction::TrackRegion(name));
            }
            column_widget(ui, id("clear"), |ui| self.clear_button(ui, world));
        });
    }

    /// A search result: track its middle and center the map on it.
    fn select_region(&mut self, world: &mut World, cam: &MapCamera, key: (u32, u32)) {
        let Some(s) = world.map.sims.get(&key).cloned() else {
            return;
        };
        self.landmark = None;
        let x = key.0 as f64 * 256.0 + s.size_x as f64 * 0.5;
        let y = key.1 as f64 * 256.0 + s.size_y as f64 * 0.5;
        world.map.set_track(Track {
            x,
            y,
            z: 0.0,
            label: location_label(&s.name, s.size_x as f64 * 0.5, s.size_y as f64 * 0.5, 0.0),
            tooltip: String::new(),
            pending: false,
            teleport: false,
            invalid: s.is_down(),
        });
        if self.target_zoom < -1.0 {
            self.zoom_chosen();
            self.target_zoom = -1.0;
        }
        self.center_on(world, cam, x, y);
    }

    /// The SLURL of the map's current location: the tracked spot, or our own
    /// position when nothing is tracked (LLFloaterWorldMap::updateLocation's
    /// mSetToUserPosition, and the copy_slurl tool tip of
    /// floater_world_map.xml). A landmark or a followed friend still being
    /// resolved has no SLURL yet.
    fn current_slurl(&self, world: &World) -> Option<String> {
        if self.landmark.is_some() || world.map.avatar.is_some() {
            world.map.track.as_ref().and_then(|t| map_slurl(world, Some(t)))
        } else {
            map_slurl(world, world.map.track.as_ref())
        }
    }
}

/// The SLURL of `track`, or of our own position when nothing is tracked.
/// None under RLVa `@showloc`, or when no region is known yet.
fn map_slurl(world: &World, track: Option<&Track>) -> Option<String> {
    if world.rlva.has("showloc") {
        return None;
    }
    let (x, y, z, region) = match track {
        Some(t) => (t.x, t.y, t.z, world.map.sim_at_global(t.x, t.y).map(|(k, s)| (k, s.clone()))),
        None => {
            let (x, y, z, region) = own_place(world)?;
            (x, y, z, Some(region))
        }
    };
    // a tracked place is disabled until the map knows its region; our own
    // position is already named from the connected region
    let ((sx, sy), s) = region?;
    let local = glam::Vec3::new((x - sx as f64 * 256.0) as f32, (y - sy as f64 * 256.0) as f32, z);
    Some(crate::slurl::make(&s.name, local))
}

/// Our own position in global meters and the region it is in
/// (LLFloaterWorldMap::updateLocation's mSetToUserPosition): the map's own
/// region once it knows it, otherwise the connected region named from the
/// world, so both layouts can show and copy it before the map metadata
/// arrives. Difference from the Legacy Viewer, which takes the position once
/// (mSetToUserPosition is cleared after the first updateLocation) and keeps
/// that SLURL while we walk: here it follows our current position, like the
/// copy_slurl tool tip ("Copies current location as SLurl").
fn own_place(world: &World) -> Option<(f64, f64, f32, ((u32, u32), SimInfo))> {
    let (ox, oy) = world.main_origin()?;
    let p = world.agent.position;
    let (x, y) = (ox as f64 + p.x as f64, oy as f64 + p.y as f64);
    let region = match world.map.sim_at_global(x, y) {
        Some((k, s)) => (k, s.clone()),
        None => {
            let name = world.region_name();
            if name.is_empty() {
                return None;
            }
            (
                (ox / 256, oy / 256),
                SimInfo {
                    name,
                    access: SIM_ACCESS_NONE,
                    flags: 0,
                    image: Uuid::nil(),
                    size_x: 256,
                    size_y: 256,
                },
            )
        }
    };
    Some((x, y, p.z, region))
}

/// A region's label in the full-frame layout, at its bottom left: the
/// rating's badge before its name, then its people or its state, the grid
/// position above when asked.
fn region_label(
    painter: &egui::Painter,
    p: &Palette,
    r: Rect,
    s: &crate::world::worldmap::SimInfo,
    people: i32,
    coords: Option<(u32, u32)>,
) {
    let mid = r.bottom() - 12.0;
    let mut x = r.left() + 5.0;
    let badge = Rect::from_center_size(pos2(x + 6.5, mid), Vec2::splat(13.0));
    if !s.is_down() && widgets::paint_maturity_badge(painter, p, super::bars::maturity_name(s.access), badge, 2) {
        x = badge.right() + 4.0;
    }
    let font = egui::FontId::new(11.5, super::fonts::semibold(painter.ctx()));
    let name = painter.layout_no_wrap(s.name.clone(), font, Color32::WHITE);
    let top = mid - name.size().y / 2.0;
    painter.galley_with_override_text_color(pos2(x, top + 1.0), name.clone(), Color32::from_black_alpha(200));
    let end = x + name.size().x;
    painter.galley(pos2(x, top), name, Color32::WHITE);
    let state = if s.is_down() {
        format!(" · {}", s.access_label())
    } else if people > 0 {
        format!(" · {people}")
    } else {
        String::new()
    };
    if !state.is_empty() {
        text_shadow(
            painter,
            pos2(end, mid),
            egui::Align2::LEFT_CENTER,
            &state,
            10.5,
            Color32::from_white_alpha(190),
        );
    }
    if let Some((gx, gy)) = coords {
        text_shadow(
            painter,
            pos2(r.left() + 5.0, mid - 16.0),
            egui::Align2::LEFT_CENTER,
            &format!("({gx}, {gy})"),
            10.5,
            Color32::from_white_alpha(190),
        );
    }
}

/// Ourselves on the full-frame map: an arrow pointing where we look (the
/// camera cone's direction), in the navigation icon's shape.
fn draw_heading(painter: &egui::Painter, p: &Palette, at: Pos2, dir: glam::Vec2) {
    // screen axes: forward as the cone's, and its right
    let fwd = vec2(dir.x, -dir.y);
    let right = vec2(-fwd.y, fwd.x);
    let arrow = |scale: f32, color: Color32| {
        let pt = |f: f32, r: f32| at + fwd * f * scale + right * r * scale;
        // tip, right wing, notch, left wing
        let pts = [pt(9.0, 0.0), pt(-7.0, 6.5), pt(-3.5, 0.0), pt(-7.0, -6.5)];
        let mut mesh = egui::Mesh::default();
        for q in pts {
            mesh.colored_vertex(q, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        egui::Shape::mesh(mesh)
    };
    painter.add(arrow(1.25, Color32::from_black_alpha(150)));
    painter.add(arrow(1.0, p.teal));
}

/// The tracked spot on the full-frame map: a red pin whose tip is on it.
fn draw_destination(painter: &egui::Painter, at: Pos2, color: Color32) {
    let size = 24.0;
    let center = at - vec2(0.0, size * 0.42);
    if let Some(t) = super::icons::global("map-pin-filled") {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(
            t.id(),
            Rect::from_center_size(center + vec2(0.0, 1.5), Vec2::splat(size + 2.0)),
            uv,
            Color32::from_black_alpha(130),
        );
        painter.image(t.id(), Rect::from_center_size(center, Vec2::splat(size)), uv, color);
    }
}

/// A landmark of the inventory on the full-frame map: a pin whose tip is
/// on the spot. Returns the middle of the pin (where it is picked).
fn draw_pin(painter: &egui::Painter, p: &Palette, at: Pos2) -> Pos2 {
    let size = 14.0;
    let center = at - vec2(0.0, size * 0.45);
    if let Some(t) = super::icons::global("map-pin-filled") {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // a dark edge, so that it reads over any tile
        painter.image(
            t.id(),
            Rect::from_center_size(center, Vec2::splat(size + 3.0)),
            uv,
            Color32::from_black_alpha(150),
        );
        painter.image(t.id(), Rect::from_center_size(center, Vec2::splat(size)), uv, p.rose);
    }
    center
}

/// Draw the tiles of one mip level over the view; true when every one is
/// loaded or known missing (LLWorldMapView::drawMipmapLevel), and whole: a
/// tile that came less than `fade` seconds ago fades in over the coarser
/// levels, which stay drawn under it until then (Aurora's own: the
/// reference viewers show a tile at once; `fade` 0 does too).
#[allow(clippy::too_many_arguments)]
fn draw_level(
    painter: &egui::Painter,
    tiles: &mut MapTiles,
    proj: &projection::Projection,
    gmin: (f64, f64),
    gmax: (f64, f64),
    level: u32,
    load: bool,
    fade: f32,
) -> bool {
    let tile_m = 256.0 * (1u32 << (level - 1)) as f64;
    let mut complete = true;
    let x0 = (gmin.0.max(0.0) / tile_m).floor() * tile_m;
    let y0 = (gmin.1.max(0.0) / tile_m).floor() * tile_m;
    let mut y = y0;
    while y < gmax.1 {
        let mut x = x0;
        while x < gmax.0 {
            if !proj.tile_shows(x, y, tile_m) {
                // behind the globe's rim: neither drawn nor downloaded
                x += tile_m;
                continue;
            }
            let (gx, gy) = tile_origin((x / 256.0) as u32, (y / 256.0) as u32, level);
            match tiles.get_with_age(level, gx, gy, load) {
                Ok((t, age)) => {
                    let a = fade_in(age.as_secs_f32(), fade);
                    if a >= 1.0 {
                        proj.paint_tile(painter, t.id(), x, y, tile_m);
                    } else {
                        complete = false;
                        let mut faded = painter.clone();
                        faded.multiply_opacity(a);
                        proj.paint_tile(&faded, t.id(), x, y, tile_m);
                        painter.ctx().request_repaint();
                    }
                }
                Err(missing) => complete &= missing,
            }
            x += tile_m;
        }
        y += tile_m;
    }
    complete
}

/// The opacity of something `age` seconds old that fades in over `time`
/// seconds, eased at both ends; whole (exactly 1) once past it, or at once
/// when `time` is 0.
pub(crate) fn fade_in(age: f32, time: f32) -> f32 {
    if time <= 0.0 || age >= time {
        return 1.0;
    }
    ease((age / time).max(0.0))
}

/// A fling's speed (points a second) `dt` seconds on: slowed by FLING_TAU,
/// stopped below FLING_STOP.
fn fling_after(v: Vec2, dt: f32) -> Vec2 {
    let v = v * (-dt / FLING_TAU).exp();
    if v.length() < FLING_STOP { Vec2::ZERO } else { v }
}

/// Smoothstep of `t` in 0..1.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 0 below `lo`, 1 from `hi`, eased between: what appears with the zoom
/// (pixels per region) fades in over that range instead of at one step.
fn zoom_in_fade(scale: f32, lo: f32, hi: f32) -> f32 {
    ease((scale - lo) / (hi - lo))
}

/// The middle of `marks` (metres) and the zoom that has them all in a map of
/// `size` points; a single place, or close ones, no nearer than a search's
/// result (`select_region`).
fn marks_view(marks: &[MapMark], size: Vec2) -> Option<((f64, f64), f32)> {
    let first = marks.first()?;
    let (mut lo, mut hi) = ((first.x, first.y), (first.x, first.y));
    for m in marks {
        lo = (lo.0.min(m.x), lo.1.min(m.y));
        hi = (hi.0.max(m.x), hi.1.max(m.y));
    }
    // points a region, for the regions they span
    let (across, down) = (((hi.0 - lo.0) / 256.0).max(1.0), ((hi.1 - lo.1) / 256.0).max(1.0));
    let points = (f64::from(size.x) * MARKS_FILL / across).min(f64::from(size.y) * MARKS_FILL / down);
    let zoom = ((points / 256.0).log2() as f32).min(-1.0);
    Some((((lo.0 + hi.0) * 0.5, (lo.1 + hi.1) * 0.5), zoom))
}

fn item_type(kind: ItemKind) -> u32 {
    match kind {
        ItemKind::Infohub | ItemKind::Telehub => map_item::TELEHUB,
        ItemKind::ForSale => map_item::LAND_FOR_SALE,
        ItemKind::ForSaleAdult => map_item::LAND_FOR_SALE_ADULT,
        ItemKind::EventPg => map_item::PG_EVENT,
        ItemKind::EventMature => map_item::MATURE_EVENT,
        ItemKind::EventAdult => map_item::ADULT_EVENT,
    }
}

fn item_icon(kind: ItemKind, p: &Palette) -> (&'static str, Color32) {
    match kind {
        ItemKind::Infohub => ("info-circle-filled", Color32::from_rgb(120, 200, 255)),
        ItemKind::Telehub => ("building-broadcast-tower-filled", Color32::from_rgb(200, 200, 255)),
        ItemKind::ForSale => ("tag-filled", Color32::from_rgb(255, 230, 0)),
        ItemKind::ForSaleAdult => ("tag-filled", Color32::from_rgb(255, 140, 0)),
        ItemKind::EventPg => ("calendar-event-filled", p.success),
        ItemKind::EventMature => ("calendar-event-filled", p.amber),
        ItemKind::EventAdult => ("calendar-event-filled", p.rose),
    }
}

fn draw_icon(painter: &egui::Painter, name: &str, at: Pos2, size: f32, tint: Color32) {
    let r = Rect::from_center_size(at, Vec2::splat(size));
    painter.circle_filled(at, size * 0.62, Color32::from_black_alpha(150));
    match super::icons::global(name) {
        Some(t) => {
            painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        }
        None => {
            painter.circle_filled(at, size * 0.35, tint);
        }
    }
}

fn world_ref_items(items: &std::collections::HashMap<u32, Vec<aurora_net::MapItem>>, ty: u32, i: usize) -> Option<&aurora_net::MapItem> {
    items.get(&ty).and_then(|l| l.get(i))
}

/// Item tooltips (LLWorldMapView::handleToolTip).
fn item_tooltip_of(it: &aurora_net::MapItem, kind: ItemKind) -> String {
    match kind {
        ItemKind::ForSale | ItemKind::ForSaleAdult => {
            let area = it.extra;
            let price = it.extra2;
            if area > 0 {
                aurora_i18n::tr!(
                    "status-area-m-l-price-l-m",
                    value0 = it.name.to_string(),
                    area = format!("{}", area),
                    price = format!("{}", price),
                    value1 = aurora_i18n::number_text(&format!("{:.1}", price as f32 / area as f32))
                )
            } else {
                aurora_i18n::tr!(
                    "ui-worldmap-l-unknown-area",
                    value0 = it.name.to_string(),
                    price = format!("{}", price)
                )
            }
        }
        ItemKind::EventPg | ItemKind::EventMature | ItemKind::EventAdult => {
            // Extra = start time (Unix, UTC), shown in local 24 h time
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(it.extra.max(0) as u64);
            let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let (h, m) = ((secs / 3600) % 24, (secs / 60) % 60);
            aurora_i18n::tr!(
                "ui-worldmap-at-utc",
                value0 = it.name.to_string(),
                h = format!("{:02}", h),
                m = format!("{:02}", m)
            )
        }
        ItemKind::Infohub => aurora_i18n::tr!("ui-worldmap-infohub", value0 = it.name.to_string()),
        ItemKind::Telehub => aurora_i18n::tr!("ui-worldmap-telehub", value0 = it.name.to_string()),
    }
}

fn legend_check(ui: &mut egui::Ui, p: &Palette, on: &mut bool, label: &str, icon: Option<&str>, col: Color32) {
    ui.horizontal(|ui| {
        super::widgets::checkbox(ui, p, on, "");
        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        match icon {
            Some(name) => draw_icon(ui.painter(), name, r.center(), 14.0, col),
            None => {
                ui.painter()
                    .circle(r.center(), 4.0, col, Stroke::new(1.0, Color32::from_black_alpha(160)));
            }
        }
        // cut to the column, whose width is fixed (SIDE_W): a longer label
        // (a translation, a larger text) widened the side list past its
        // window; egui shows the whole label on hover
        ui.add(egui::Label::new(RichText::new(label).size(12.5).color(p.ink)).truncate());
    });
}

#[cfg(test)]
mod coordinate_tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::sync::Arc;

    struct Bench {
        ctx: egui::Context,
        map: WorldMapUi,
        world: World,
        fields: [Rect; 3],
        enabled: [bool; 3],
        remove: Rect,
        time: f64,
    }

    impl Bench {
        fn new() -> Self {
            let mut world = World::new(Arc::new(AvatarLibrary::load()));
            world.main_region = Some(aurora_net::origin_to_handle(256000, 256000));
            world.agent.position = glam::Vec3::new(32.0, 48.0, 70.0);
            world.map.apply_blocks(vec![aurora_net::MapBlock {
                x: 1000,
                y: 1000,
                name: "Coordinate Region".into(),
                access: 13,
                region_flags: 0,
                water_height: 20,
                agents: 0,
                map_image_id: Uuid::nil(),
                size_x: 256,
                size_y: 256,
            }]);
            let mut bench = Self {
                ctx: egui::Context::default(),
                map: WorldMapUi::default(),
                world,
                fields: [Rect::NOTHING; 3],
                enabled: [false; 3],
                remove: Rect::NOTHING,
                time: 0.0,
            };
            bench.frame(vec![]);
            bench
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let p = crate::theme::Theme::default().palette();
            let ctx = self.ctx.clone();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let fields = self.map.coordinates(ui, &p, &mut self.world).expect("in-world coordinates");
                    self.fields = std::array::from_fn(|i| fields[i].rect);
                    self.enabled = std::array::from_fn(|i| fields[i].enabled());
                    self.remove = self.map.clear_button(ui, &mut self.world).rect;
                },
            );
            // This headless bench intentionally has no GPU texture consumer.
            output.textures_delta.clear();
        }

        fn type_value(&mut self, field: usize, value: &str) {
            let pos = self.fields[field].center();
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            self.frame(vec![]);
            self.frame(vec![egui::Event::Text(value.into())]);
        }

        fn commit(&mut self) {
            self.frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]);
            self.frame(vec![]);
        }

        fn clear(&mut self) {
            let pos = self.remove.center();
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            self.frame(vec![]);
        }
    }

    #[test]
    fn coordinates_are_editable_without_a_beacon_and_commit_without_teleporting() {
        let mut b = Bench::new();
        assert!(b.enabled.into_iter().all(|enabled| enabled));
        assert!(b.world.map.track.is_none());
        b.type_value(2, "120");
        assert!(b.world.map.track.is_none(), "typing does not track partial input");
        b.commit();
        let t = b.world.map.track.as_ref().expect("typed destination");
        assert_eq!((t.x, t.y, t.z), (256032.0, 256048.0, 120.0));
        assert!(!t.pending && !t.invalid);
        assert!(b.world.map.take_commands().is_empty(), "coordinate entry does not teleport");
    }

    #[test]
    fn removing_the_beacon_cancels_search_and_allows_coordinate_entry_again() {
        let mut b = Bench::new();
        b.world.map.track_location(256100.0, 256110.0, 90.0, false);
        b.map.search = "Coordinate Region".into();
        b.map.selected = Some((1000, 1000));
        b.world.map.search = Some(("coordinate region".into(), std::time::Instant::now()));
        b.frame(vec![]);
        b.clear();
        assert!(b.world.map.track.is_none());
        assert!(b.world.map.search.is_none() && b.map.search.is_empty());
        assert!(b.enabled.into_iter().all(|enabled| enabled));
        b.type_value(0, "64");
        b.commit();
        let t = b.world.map.track.as_ref().expect("new typed destination");
        assert_eq!((t.x, t.y, t.z), (256064.0, 256048.0, 70.0));
        assert!(b.world.map.take_commands().is_empty());
    }

    fn camera() -> MapCamera {
        MapCamera {
            pos: glam::Vec3::new(32.0, 48.0, 70.0),
            dir: glam::Vec3::X,
            hfov: 1.0,
            far: 64.0,
            detached: false,
        }
    }

    /// The pan `center_on` aims at for a place `dx`, `dy` metres from the
    /// camera, at the map's zoom.
    fn pan_to(map: &WorldMapUi, dx: f32, dy: f32) -> Vec2 {
        let s = map.zoom.exp2();
        vec2(-(dx * s).floor(), (dy * s).floor())
    }

    #[test]
    fn show_on_map_centres_on_the_place_and_a_beacon_alone_does_not() {
        let mut b = Bench::new();
        let cam = camera();
        b.world.map.track_location(256_132.0, 256_148.0, 70.0, false);
        b.map.focus(&mut b.world, &cam);
        assert_eq!(b.map.target_pan, Vec2::ZERO, "the minimap's beacon leaves the map on the agent");
        b.world.map.show_location(256_132.0, 256_148.0, 70.0);
        b.map.focus(&mut b.world, &cam);
        assert_eq!(b.map.target_pan, pan_to(&b.map, 100.0, 100.0));
        assert!(!b.world.map.focus_track, "centred once, then the map is the resident's");
    }

    #[test]
    fn a_place_link_centres_on_the_new_place_not_the_previous_track() {
        let mut b = Bench::new();
        let cam = camera();
        b.world.map.show_location(256_132.0, 256_148.0, 70.0);
        b.map.focus(&mut b.world, &cam);
        let first = b.map.target_pan;
        // a link to a region not known yet: the previous place stays tracked
        // until the MapNameRequest answer, and the map must not go back to it
        b.world.map.show_region("Far Region", glam::Vec3::new(10.0, 20.0, 30.0));
        assert!(b.world.map.track.as_ref().is_some_and(|t| (t.x, t.y) == (256_132.0, 256_148.0)));
        b.map.target_pan = Vec2::ZERO;
        b.map.focus(&mut b.world, &cam);
        assert_eq!(b.map.target_pan, Vec2::ZERO, "waits for the region named in the link");
        b.world.map.apply_blocks(vec![aurora_net::MapBlock {
            x: 1001,
            y: 1000,
            name: "Far Region".into(),
            access: 13,
            region_flags: 0,
            water_height: 20,
            agents: 0,
            map_image_id: Uuid::nil(),
            size_x: 256,
            size_y: 256,
        }]);
        b.map.focus(&mut b.world, &cam);
        assert_eq!(b.map.target_pan, pan_to(&b.map, 256.0 + 10.0 - 32.0, 20.0 - 48.0));
        assert_ne!(b.map.target_pan, first);
    }

    #[test]
    fn coordinates_keep_the_main_region_origin_before_map_metadata_arrives() {
        let mut b = Bench::new();
        b.world.map.sims.clear();
        b.world.agent.position = glam::Vec3::new(500.0, 700.0, 30.0);
        b.frame(vec![]);
        b.type_value(0, "600");
        b.commit();
        let t = b.world.map.track.as_ref().expect("typed destination awaiting metadata");
        assert_eq!((t.x, t.y, t.z), (256600.0, 256700.0, 30.0));
        assert!(t.pending && !t.teleport);
    }

    #[test]
    fn the_slurl_without_a_beacon_is_our_own_position() {
        let mut b = Bench::new();
        let ours = b.map.current_slurl(&b.world).expect("our own SLURL");
        assert!(ours.ends_with("Coordinate%20Region/32/48/70"), "{ours}");
        b.world.map.track_location(256_100.0, 256_110.0, 90.0, false);
        let tracked = b.map.current_slurl(&b.world).expect("the tracked place's SLURL");
        assert!(tracked.ends_with("Coordinate%20Region/100/110/90"), "{tracked}");
    }

    #[test]
    fn editing_only_the_height_of_our_own_position_sets_a_destination() {
        let mut b = Bench::new();
        // our own card: our position is the Bench's (32, 48, 70) in its
        // region, and a height alone still commits all three fields
        // (LLFloaterWorldMap::onCoordinatesCommit → trackURL)
        b.map.commit_coordinates(&mut b.world, true, 256_032.0, 256_048.0, 90.0, false);
        let t = b.world.map.track.as_ref().expect("the edited height becomes a destination");
        assert_eq!((t.x, t.y, t.z), (256_032.0, 256_048.0, 90.0));
        assert!(t.label.starts_with("Coordinate Region"), "{}", t.label);
        assert!(b.world.map.take_commands().is_empty(), "editing coordinates does not teleport");
    }
}

/// The side panel layout's region search.
fn side_search_id() -> egui::Id {
    egui::Id::unique("worldmap-side-search")
}

/// Where the side column's position footer keeps its measured height.
fn side_footer_id() -> egui::Id {
    egui::Id::unique("worldmap-position-height")
}

/// The position footer's height until it has been measured once.
const SIDE_FOOTER_GUESS: f32 = 180.0;

/// A row of the side column that wraps within `width`, as
/// `horizontal_wrapped` would within the column. egui widens a layout's
/// rect to whatever it holds: with the text twice as large, the scrolled
/// list (its widest rows) and the X / Y / Z fields measured wider than the
/// column and gave the rows under them that extra room, so they no longer
/// wrapped and the column cut them. A button wider than `width` wraps its
/// label on two lines. Its items sit at the top of their line: centred,
/// a group taller than the line's first height (an axis and its field at
/// a large text) came out lower than the one before it.
fn column_row<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let layout = egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true);
    ui.allocate_ui_with_layout(vec2(width, ui.spacing().interact_size.y), layout, add)
        .inner
}

/// One item of a `column_row`: it starts a new line when its width on one
/// line, as `add` measured it last frame (a float kept under `id`, stored
/// again only when it changes), does not fit what is left of the current
/// one. egui's own wrap makes a new line as tall as the tallest line above
/// it (a label on two lines spread the buttons under it apart), and moves
/// an axis' letter without its field; a line started here
/// (`Ui::end_row`) is as tall as its own items.
fn column_item<R>(ui: &mut egui::Ui, id: egui::Id, add: impl FnOnce(&mut egui::Ui) -> (R, f32)) -> R {
    let width = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    if ui.cursor().min.x > ui.max_rect().min.x && ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
    let (inner, measured) = add(ui);
    if measured != width {
        ui.data_mut(|d| d.insert_temp(id, measured));
    }
    inner
}

/// A widget as a `column_item`, measured by its unwrapped width (a button
/// whose label wraps on two lines reports its label on one).
fn column_widget(ui: &mut egui::Ui, id: egui::Id, add: impl FnOnce(&mut egui::Ui) -> egui::Response) -> egui::Response {
    column_item(ui, id, |ui| {
        let response = add(ui);
        let width = response.intrinsic_size().map_or(response.rect.width(), |s| s.x);
        (response, width)
    })
}

/// The position footer's height as last measured.
fn side_footer_height(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(side_footer_id())).unwrap_or(SIDE_FOOTER_GUESS)
}

/// The side panel layout's smallest window: the map's floor beside the
/// whole column, and the position footer whole under the title, at the
/// interface's text size. Before `steady_size` (#2669), egui's frame
/// followed the body and kept that room by accident; without a minimum the
/// column and its buttons could be dragged out of the window. The Legacy
/// Viewer's floater keeps 263 x 386 (floater_world_map.xml); its column
/// is narrower, so ours needs more width.
fn side_panel_min_size(ctx: &egui::Context) -> Vec2 {
    let style = ctx.global_style();
    let spacing = &style.spacing;
    let footer = side_footer_height(ctx);
    let chrome = widgets::floater_chrome(ctx);
    // a few rows of the column's scrolled list (search, landmarks, layers)
    // stay reachable above the footer
    let list = 3.0 * (spacing.interact_size.y + spacing.item_spacing.y);
    vec2(
        SIDE_MAP_MIN.0 + spacing.item_spacing.x + SIDE_W + chrome.x,
        (list + spacing.item_spacing.y + footer + chrome.y)
            .max(SIDE_MAP_MIN.1 + chrome.y)
            .max(386.0),
    )
}

#[cfg(test)]
mod size_tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::ui::widgets::elide_tests::{Frames, Text};
    use std::sync::Arc;

    struct Map {
        ui: WorldMapUi,
        world: World,
        tiles: MapTiles,
        opts: MapSettings,
    }

    impl Map {
        /// The map with a tracked place, so that the position panel shows
        /// its every button.
        fn new(library: &Arc<AvatarLibrary>) -> Self {
            let mut world = World::new(library.clone());
            world.main_region = Some(aurora_net::origin_to_handle(256000, 256000));
            world.map.track_location(256200.0, 256150.0, 25.0, false);
            Map {
                ui: WorldMapUi::default(),
                world,
                tiles: MapTiles::new(),
                // the flat map (the globe has its own tests)
                opts: MapSettings {
                    world_globe: false,
                    ..MapSettings::default()
                },
            }
        }

        fn show(&mut self, ctx: &egui::Context, p: &Palette, style: WorldMapStyle) {
            let cam = MapCamera {
                pos: glam::Vec3::new(128.0, 128.0, 30.0),
                dir: glam::Vec3::X,
                hfov: 1.2,
                far: 128.0,
                detached: false,
            };
            let images = HashMap::new();
            let pictures = MapPictures {
                images: &images,
                avatars: &images,
            };
            let mut open = true;
            self.ui.show(
                ctx,
                p,
                &mut self.world,
                &mut self.tiles,
                &cam,
                &mut self.opts,
                style,
                &pictures,
                &mut open,
            );
        }
    }

    /// Both layouts at the default size, at the full-frame layout's (the
    /// size the side panel inherits when the setting changes with the map
    /// open, #2669) and at a small one: the window never grows by itself,
    /// whatever the interface scale and text size.
    fn assert_steady(style: WorldMapStyle, bottom: &str) {
        let library = Arc::new(AvatarLibrary::load());
        crate::ui::widgets::steady_tests::assert_window_steady(
            "worldmap",
            &[vec2(700.0, 600.0), vec2(1040.0, 640.0), vec2(420.0, 420.0)],
            bottom,
            || Map::new(&library),
            |m, ctx, p| m.show(ctx, p, style),
        );
    }

    #[test]
    fn the_side_panel_layout_keeps_its_size() {
        assert_steady(WorldMapStyle::Legacy, aurora_i18n::tr!("ui-waypoint-remove"));
    }

    #[test]
    fn the_full_frame_layout_keeps_its_size() {
        // the place card's bottom line: Copy SLurl is an icon there
        assert_steady(WorldMapStyle::Aurora, aurora_i18n::tr!("region-tracker-track-region"));
    }

    /// With no place selected, both layouts still offer the SLURL of our own
    /// position (LLFloaterWorldMap's mSetToUserPosition): the side panel's
    /// button and the full-frame layout's place card.
    #[test]
    fn the_copy_slurl_button_copies_our_position_with_nothing_selected() {
        let library = Arc::new(AvatarLibrary::load());
        for style in [WorldMapStyle::Legacy, WorldMapStyle::Aurora] {
            let mut map = Map::new(&library);
            map.world.map.clear_track();
            map.world.agent.position = glam::Vec3::new(128.0, 128.0, 25.0);
            map.world.map.apply_blocks(vec![aurora_net::MapBlock {
                x: 1000,
                y: 1000,
                name: "Home Region".into(),
                access: 13,
                region_flags: 0,
                water_height: 20,
                agents: 0,
                map_image_id: Uuid::nil(),
                size_x: 256,
                size_y: 256,
            }]);
            let mut frames = Frames::new();
            // the full-frame layout's button is an icon: found by its name
            frames.ctx.enable_accesskit();
            let theme = crate::theme::Theme::default();
            theme.apply(&frames.ctx, 1.0);
            crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
            let p = theme.palette();
            let mut platform = egui::PlatformOutput::default();
            for _ in 0..3 {
                platform = frames.run_with_output(vec![], |ui| map.show(ui.ctx(), &p, style)).1;
            }
            let label = aurora_i18n::tr!("common-copy-slurl");
            let pos = platform
                .accesskit_update
                .as_ref()
                .and_then(|update| {
                    update.nodes.iter().find_map(|(_, n)| {
                        let b = n
                            .bounds()
                            .filter(|_| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))?;
                        Some(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
                    })
                })
                .unwrap_or_else(|| panic!("{style:?}: {label:?} is shown"));
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let (_, out) = frames.run_with_output(vec![egui::Event::PointerMoved(pos), press(true), press(false)], |ui| {
                map.show(ui.ctx(), &p, style)
            });
            let copied = out
                .commands
                .iter()
                .find_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{style:?}: {label:?} copies"));
            assert!(copied.ends_with("Home%20Region/128/128/25"), "{style:?}: {copied}");
        }
    }

    /// The side panel layout in a window placed at (40, 40) with `size`,
    /// the interface at `zoom` and `text` size, shown frame after frame.
    struct SidePanel {
        frames: Frames,
        map: Map,
        p: Palette,
    }

    impl SidePanel {
        fn new(library: &Arc<AvatarLibrary>, zoom: f32, text: f32, size: Vec2) -> Self {
            let frames = Frames::new();
            let theme = crate::theme::Theme::default();
            theme.apply(&frames.ctx, text);
            crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::DEFAULT);
            frames.ctx.set_zoom_factor(zoom);
            crate::ui::widgets::place_floater(&frames.ctx, "worldmap", pos2(40.0, 40.0), size);
            SidePanel {
                frames,
                map: Map::new(library),
                p: theme.palette(),
            }
        }

        /// One frame with `events`: the window's rect and the texts drawn.
        fn frame(&mut self, events: Vec<egui::Event>) -> (Rect, Vec<Text>) {
            let (map, p) = (&mut self.map, &self.p);
            let texts = self.frames.run(events, |ui| map.show(ui.ctx(), p, WorldMapStyle::Legacy));
            let rect = self
                .frames
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("worldmap")))
                .expect("the window is shown");
            (rect, texts)
        }

        /// Ten frames without input: the window's settled rect.
        fn settle(&mut self) -> Rect {
            (0..10).map(|_| self.frame(vec![]).0).last().expect("ten frames")
        }

        /// `grip` dragged to `target` in ten steps and let go, as a user
        /// resizing the window by an edge or a corner, then 30 frames
        /// without input: the window's rect at each, the texts of the last.
        fn drag(&mut self, grip: Pos2, target: Pos2) -> (Vec<Rect>, Vec<Text>) {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(grip)]);
            self.frame(vec![button(grip, true)]);
            for i in 1..=10 {
                self.frame(vec![egui::Event::PointerMoved(grip.lerp(target, i as f32 / 10.0))]);
            }
            self.frame(vec![button(target, false)]);
            let mut texts = Vec::new();
            let rects = (0..30)
                .map(|_| {
                    let (rect, shown) = self.frame(vec![]);
                    texts = shown;
                    rect
                })
                .collect();
            (rects, texts)
        }
    }

    /// The side panel layout made as small as it goes: the position footer's
    /// buttons and coordinates stay whole inside the window, across and
    /// down, at every interface scale and text size. Without a minimum,
    /// `steady_size` let the column slide out of the window's right edge;
    /// with the text twice as large, the list's widest rows and the X / Y / Z
    /// row widened the column's layout and the buttons ran past the column.
    #[test]
    fn the_side_panel_layout_at_its_smallest_keeps_its_buttons_whole() {
        let library = Arc::new(AvatarLibrary::load());
        let labels = [
            aurora_i18n::tr!("common-copy-slurl"),
            aurora_i18n::tr!("common-teleport-3"),
            aurora_i18n::tr!("ui-worldmap-show-selection"),
        ];
        for (zoom, text) in [(1.0f32, 1.0f32), (1.25, 1.0), (1.5, 1.0), (1.0, 1.4), (1.0, 2.0)] {
            let mut side = SidePanel::new(&library, zoom, text, vec2(700.0, 600.0));
            let rect = side.settle();
            // the bottom-right corner dragged far up and to the left, as a
            // user shrinking the window as far as it goes
            let (rects, texts) = side.drag(rect.right_bottom() - vec2(1.0, 1.0), rect.left_top() + vec2(20.0, 20.0));
            let window = rects[rects.len() - 1];
            assert!(
                window.width() < rect.width() - 100.0,
                "the drag made the window smaller: {rect:?} then {window:?}"
            );
            let case = format!("zoom {zoom}, text {text}, window {window:?}");
            // inside the body (the frame's margin and outline), with room for
            // the button's own padding around its text
            let ctx = &side.frames.ctx;
            let across = crate::ui::widgets::floater_chrome(ctx).x / 2.0;
            let padding = ctx.global_style().spacing.button_padding;
            let room = window.shrink(across).shrink2(padding).expand(0.5);
            // a label wider than the column (French at text × 2) wraps on
            // two lines inside it; the X / Y / Z fields of the tracked place
            // (200, 150, 25) wrap with their letter instead of running out of
            // the column, at that size in every language
            for label in labels.into_iter().chain(["X", "Y", "Z", "200", "150", "25"]) {
                let found: Vec<_> = texts.iter().filter(|t| t.source == label).collect();
                assert!(!found.is_empty(), "{case}: {label:?} is drawn");
                for t in found {
                    assert!(room.contains_rect(t.rect), "{case}: {label:?} at {:?} out of {room:?}", t.rect);
                }
            }
            // the column's list keeps a few rows above the footer: its first
            // row, or those around the region search it scrolls to when the
            // map opens (#5823)
            let footer = aurora_i18n::tr!("ui-worldmap-position");
            let footer_top = texts
                .iter()
                .find(|t| t.source == footer)
                .map(|t| t.rect.top())
                .expect("the footer's Position heading is drawn");
            let rows = [
                aurora_i18n::tr!("common-me"),
                aurora_i18n::tr!("ui-worldmap-find-on-map"),
                aurora_i18n::tr!("ui-worldmap-my-landmarks"),
            ];
            assert!(
                texts
                    .iter()
                    .any(|t| rows.iter().any(|r| t.source == *r) && room.contains_rect(t.rect) && t.rect.top() < footer_top),
                "{case}: a row of the side list ({rows:?}) is shown above the footer"
            );
        }
    }

    /// #5823: the map opened in a short window scrolls its side list to the
    /// region search, which takes the keyboard: the field's Search button
    /// is inside the window and above the Position footer, not under the
    /// fold. egui animates the scroll, so the frames run long enough for it.
    #[test]
    fn the_side_panel_shows_its_search_when_the_map_opens_in_a_short_window() {
        let library = Arc::new(AvatarLibrary::load());
        let search = aurora_i18n::tr!("ui-worldmap-search");
        let footer = aurora_i18n::tr!("ui-worldmap-position");
        for (zoom, text, height) in [(1.0f32, 1.0f32, 420.0f32), (1.0, 1.0, 480.0), (1.25, 1.0, 480.0), (1.0, 1.4, 520.0)] {
            let mut side = SidePanel::new(&library, zoom, text, vec2(700.0, height));
            let (mut window, mut texts) = side.frame(vec![]);
            for _ in 0..120 {
                (window, texts) = side.frame(vec![]);
            }
            let case = format!("zoom {zoom}, text {text}, window {window:?}");
            let across = crate::ui::widgets::floater_chrome(&side.frames.ctx).x / 2.0;
            let room = window.shrink(across).expand(0.5);
            let footer_top = texts
                .iter()
                .find(|t| t.source == footer)
                .map(|t| t.rect.top())
                .unwrap_or_else(|| panic!("{case}: the footer's Position heading is drawn"));
            let button = texts
                .iter()
                .find(|t| t.source == search)
                .unwrap_or_else(|| panic!("{case}: {search:?} is drawn (under the fold, the list leaves it out)"));
            assert!(
                room.contains_rect(button.rect) && button.rect.bottom() <= footer_top,
                "{case}: {search:?} at {:?} is in view above the footer at {footer_top}",
                button.rect
            );
        }
    }

    /// #2669: with a side column wider than its room (the text twice as
    /// large), the right edge dragged in stays where it was let go.
    #[test]
    fn the_side_panel_layout_narrows_by_its_edge() {
        let library = Arc::new(AvatarLibrary::load());
        let mut side = SidePanel::new(&library, 1.0, 2.0, vec2(1040.0, 640.0));
        let rect = side.settle();
        let grip = pos2(rect.right() - 1.0, rect.center().y);
        let (rects, _) = side.drag(grip, grip - vec2(400.0, 0.0));
        let last = rects[rects.len() - 1];
        assert!(
            rects.iter().all(|r| *r == last),
            "the window moved or grew after the drag: {rects:?}"
        );
        assert!(
            (last.width() - (rect.width() - 400.0)).abs() <= 2.0,
            "narrowed by the drag: {rect:?} then {last:?}"
        );
        assert_eq!(last.left(), rect.left(), "the left edge stays");
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::sync::Arc;

    struct Bench {
        ctx: egui::Context,
        map: WorldMapUi,
        world: World,
        tiles: MapTiles,
        camera: MapCamera,
        settings: MapSettings,
        images: HashMap<Uuid, egui::TextureHandle>,
        avatars: HashMap<Uuid, egui::TextureHandle>,
        style: WorldMapStyle,
        time: f64,
    }

    impl Bench {
        fn new(style: WorldMapStyle) -> Self {
            let mut world = World::new(Arc::new(AvatarLibrary::load()));
            world.main_region = Some(aurora_net::origin_to_handle(256000, 256000));
            let mut bench = Self {
                ctx: egui::Context::default(),
                map: WorldMapUi::default(),
                world,
                tiles: MapTiles::new(),
                camera: MapCamera {
                    pos: glam::Vec3::new(128.0, 128.0, 70.0),
                    dir: glam::Vec3::X,
                    hfov: 1.0,
                    far: 128.0,
                    detached: false,
                },
                // the flat map (the globe has its own tests)
                settings: MapSettings {
                    world_globe: false,
                    ..MapSettings::default()
                },
                images: HashMap::new(),
                avatars: HashMap::new(),
                style,
                time: 0.0,
            };
            bench.frame(false, vec![]);
            bench
        }

        /// One frame, and what it drew.
        fn frame(&mut self, open: bool, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
            self.time += 0.1;
            let ctx = self.ctx.clone();
            let p = crate::theme::Theme::default().palette();
            let pictures = MapPictures {
                images: &self.images,
                avatars: &self.avatars,
            };
            let mut open = open;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |_| {
                    self.map.show(
                        &ctx,
                        &p,
                        &mut self.world,
                        &mut self.tiles,
                        &self.camera,
                        &mut self.settings,
                        self.style,
                        &pictures,
                        &mut open,
                    );
                },
            );
            output.textures_delta.clear();
            output.shapes
        }

        /// Frames until the zoom has come to rest, and what the last one drew.
        fn settle(&mut self) -> Vec<egui::epaint::ClippedShape> {
            for _ in 0..3 {
                self.frame(true, vec![]);
            }
            for _ in 0..500 {
                let drawn = self.frame(true, vec![]);
                if self.map.zoom == self.map.target_zoom {
                    return drawn;
                }
            }
            panic!("still at {} on the way to {}", self.map.zoom, self.map.target_zoom);
        }

        /// The search of the map's layout.
        fn query(&self) -> &str {
            match self.style {
                WorldMapStyle::Legacy => &self.map.search,
                WorldMapStyle::Aurora => &self.map.ov.query,
            }
        }
    }

    #[test]
    fn opening_the_map_focuses_search_and_types_in_both_layouts() {
        for style in [WorldMapStyle::Legacy, WorldMapStyle::Aurora] {
            let mut bench = Bench::new(style);
            // opened by the user (toolbar, menu, Ctrl+M); the side panel
            // window's first frame is a sizing pass
            bench.frame(true, vec![]);
            bench.frame(true, vec![]);
            let search = match style {
                WorldMapStyle::Legacy => side_search_id(),
                WorldMapStyle::Aurora => overlay::search_id(),
            };
            assert!(
                bench.ctx.memory(|memory| memory.has_focus(search)),
                "map search should receive focus for {style:?}"
            );
            bench.frame(true, vec![egui::Event::Text("ab".into())]);
            assert_eq!(bench.query(), "ab", "typed text should reach {style:?} map search");
        }
    }

    #[test]
    fn programmatic_map_open_does_not_take_keyboard_focus() {
        for style in [WorldMapStyle::Legacy, WorldMapStyle::Aurora] {
            let mut bench = Bench::new(style);
            // llMapDestination without BEACON_FOCUS_MAP
            widgets::show_floater_quietly(&bench.ctx, "worldmap", &mut false);
            bench.frame(true, vec![]);
            assert!(
                bench.ctx.memory(|memory| memory.focused().is_none()),
                "a programmatic {style:?} map open must not take focus"
            );
            bench.frame(true, vec![egui::Event::Text("ab".into())]);
            assert_eq!(bench.query(), "", "typed text must not reach {style:?} map search");
        }
    }

    /// The global place the map settles on (its target pan's centre).
    fn place(bench: &Bench) -> (f64, f64) {
        let (cx, cy) = to_global(&bench.world, bench.camera.pos);
        let s = f64::from(bench.map.zoom.exp2());
        let t = bench.map.target_pan;
        (cx - f64::from(t.x) / s, cy + f64::from(t.y) / s)
    }

    /// Where the flat map lies in what a frame drew: its sea.
    fn map_rect(drawn: &[egui::epaint::ClippedShape]) -> Rect {
        let sea = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Rect(r) if r.fill == OCEAN => Some(r.rect),
            _ => None,
        };
        drawn.iter().find_map(sea).expect("the flat map")
    }

    fn assert_near(a: (f64, f64), b: (f64, f64), what: &str) {
        assert!((a.0 - b.0).abs() < 0.1 && (a.1 - b.1).abs() < 0.1, "{what}: {a:?} then {b:?}");
    }

    /// The map open and panned away from the agent.
    fn panned(style: WorldMapStyle, keep: bool) -> Bench {
        let mut bench = Bench::new(style);
        bench.settings.world_keep_place_on_teleport = keep;
        bench.frame(true, vec![]);
        bench.frame(true, vec![]);
        bench.map.pan = vec2(120.0, -80.0);
        bench.map.target_pan = bench.map.pan;
        bench
    }

    /// A teleport to another region: TeleportFinish changes the main region
    /// before the arrival places the camera, then the teleport ends.
    fn teleport_away(bench: &mut Bench) {
        bench.world.teleporting = true;
        bench.frame(true, vec![]);
        bench.world.main_region = Some(aurora_net::origin_to_handle(512000, 768000));
        bench.frame(true, vec![]);
        bench.camera.pos = glam::Vec3::new(30.0, 220.0, 25.0);
        bench.world.teleporting = false;
        bench.world.teleports_finished += 1;
        bench.frame(true, vec![]);
    }

    /// By default a teleport finished centres the map on the agent, in both
    /// layouts (LLFloaterWorldMap::onTeleportFinished, setPan(0, 0, true)).
    #[test]
    fn a_teleport_centres_the_map_on_the_agent_by_default() {
        for style in [WorldMapStyle::Legacy, WorldMapStyle::Aurora] {
            let mut bench = panned(style, false);
            teleport_away(&mut bench);
            assert_eq!((bench.map.pan, bench.map.target_pan), (Vec2::ZERO, Vec2::ZERO), "{style:?}");
        }
    }

    /// A failed teleport leaves the map where the resident put it.
    #[test]
    fn a_failed_teleport_leaves_the_map() {
        let mut bench = panned(WorldMapStyle::Aurora, false);
        let pan = bench.map.target_pan;
        bench.world.teleporting = true;
        bench.frame(true, vec![]);
        bench.world.teleporting = false;
        bench.world.tp_failed = true;
        bench.frame(true, vec![]);
        assert_eq!(bench.map.target_pan, pan);
    }

    /// A zoom chosen while the globe flies to a place ends the flight, which
    /// sets the zoom too.
    #[test]
    fn a_zoom_chosen_ends_the_globes_flight() {
        type Move = fn(&mut Bench);
        let moves: [(&str, Move); 2] = [
            ("the zoom button", |b| b.map.zoom_step(1.0)),
            ("the zoom slider", |b| b.map.zoom_to(b.map.target_zoom + 0.6)),
        ];
        for (what, moved) in moves {
            let mut bench = Bench::new(WorldMapStyle::Legacy);
            bench.settings.world_globe = true;
            bench.frame(true, vec![]);
            bench.world.map.show_location(1240.0 * 256.0, 1150.0 * 256.0, 20.0);
            bench.world.map.track.as_mut().expect("tracked").pending = false;
            for _ in 0..5 {
                bench.frame(true, vec![]);
            }
            let flying = |b: &Bench| b.map.globe.as_ref().is_some_and(|g| g.destination() != g.focus());
            assert!(flying(&bench), "{what}: on its way");
            moved(&mut bench);
            assert!(!flying(&bench), "{what}");
            let chosen = bench.map.target_zoom;
            for _ in 0..80 {
                bench.frame(true, vec![]);
            }
            assert!((bench.map.zoom - chosen).abs() < 0.01, "{what}: {} {chosen}", bench.map.zoom);
        }
    }

    /// The side panel's slider has steps of its own: at rest it leaves the
    /// zoom of the wheel alone.
    #[test]
    fn the_wheel_zooms_between_the_sliders_steps() {
        let mut bench = Bench::new(WorldMapStyle::Legacy);
        for _ in 0..3 {
            bench.frame(true, vec![]);
        }
        let before = bench.map.target_zoom;
        bench.frame(true, vec![egui::Event::PointerMoved(pos2(500.0, 300.0)), wheel(1.0)]);
        for _ in 0..40 {
            bench.frame(true, vec![]);
        }
        let notch = bench.ctx.options(|o| o.input_options.line_scroll_speed) / 150.0;
        let zoomed = bench.map.target_zoom - before;
        assert!((zoomed - notch).abs() < 0.01, "{zoomed} for {notch}");
    }

    fn wheel(lines: f32) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    /// Discover's "Legacy map" on a place: the flat map with the side panel,
    /// near enough to make the place out, whatever the settings say and the
    /// map showed. The wheel brings no globe. Closed, the map is the
    /// settings' again, at the zoom it had.
    #[test]
    fn the_legacy_map_is_flat_until_it_closes() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        for open_before in [false, true] {
            let mut bench = Bench::new(WorldMapStyle::Aurora);
            bench.settings.world_globe = true;
            bench.settings.world_scale = 2.0;
            if open_before {
                for _ in 0..3 {
                    bench.frame(true, vec![]);
                }
                assert!(bench.map.globe.is_some());
            }
            let at = (1240.5 * 256.0, 1150.5 * 256.0);
            bench.map.open_legacy();
            bench.world.map.show_location(at.0, at.1, 20.0);
            bench.world.map.track.as_mut().expect("tracked").pending = false;
            let drawn = bench.settle();
            assert!(bench.map.globe.is_none());
            assert!((bench.map.zoom + 1.0).abs() < 0.01, "{}", bench.map.zoom);
            let to = place(&bench);
            assert!((to.0 - at.0).abs() < 4.0 && (to.1 - at.1).abs() < 4.0, "{to:?} for {at:?}");
            // the side panel, without the globe's switch
            let mut labels = Vec::new();
            drawn.iter().for_each(|s| texts(&s.shape, &mut labels));
            let named = |text: &str| labels.iter().any(|t| t == text);
            assert!(named(aurora_i18n::tr!("common-legacy-map")), "{labels:?}");
            assert!(named(aurora_i18n::tr!("ui-worldmap-region-borders")), "{labels:?}");
            assert!(!named(aurora_i18n::tr!("ui-worldmap-globe")), "{labels:?}");
            // out to the whole grid
            for _ in 0..30 {
                bench.frame(true, vec![egui::Event::PointerMoved(pos2(500.0, 300.0)), wheel(-3.0)]);
            }
            bench.settle();
            assert!(bench.map.globe.is_none());
            assert!((bench.map.zoom - bench.map.zoom_min).abs() < 0.01 && bench.map.zoom < ZOOM_MIN);
            bench.frame(false, vec![]);
            assert_eq!(bench.settings.world_scale, 2.0);
            bench.frame(true, vec![]);
            bench.frame(true, vec![]);
            assert!(bench.map.globe.is_some());
            assert!((bench.map.zoom + 7.0).abs() < 0.01, "{}", bench.map.zoom);
        }
    }

    /// "Legacy map" above a list of places: the flat map, whatever the Globe
    /// switch says, moves to all of them at once, all over the grid too. It
    /// drops them as it closes, and the settings keep the zoom they had.
    #[test]
    fn a_list_of_places_is_shown_whole_until_the_map_closes() {
        let near = [(1000.0, 1004.0), (1240.0, 1150.0), (700.0, 1300.0)];
        let far = [(300.0, 500.0), (1700.0, 1000.0), (1100.0, 1650.0)];
        for (list, globe, zoomed) in [(near, false, false), (near, true, false), (near, true, true), (far, false, false)] {
            let marks = marks_at(&list);
            let mut bench = Bench::new(WorldMapStyle::Aurora);
            bench.settings.world_globe = globe;
            bench.settings.world_scale = 128.0;
            bench.map.open_legacy();
            crate::place_search::publish_map_marks(&bench.ctx, list_of(&marks));
            crate::place_search::fit_map_marks(&bench.ctx);
            let map = map_rect(&bench.settle());
            assert!(bench.map.globe.is_none());
            // every pin in view, and the list fills most of the map: how far
            // from the middle the furthest is, 1 being the map's edge
            let (middle, scale) = (place(&bench), f64::from(bench.map.zoom.exp2()));
            let reach = |m: &MapMark| {
                let x = (m.x - middle.0).abs() * scale / f64::from(map.width() * 0.5);
                let y = (m.y - middle.1).abs() * scale / f64::from(map.height() * 0.5);
                x.max(y)
            };
            let furthest = marks.iter().map(reach).fold(0.0, f64::max);
            assert!((0.7..0.8).contains(&furthest), "{list:?}: {furthest} of {map:?}");
            if zoomed {
                bench.map.zoom_to(bench.map.target_zoom + 1.0);
                for _ in 0..20 {
                    bench.frame(true, vec![]);
                }
            }
            bench.frame(false, vec![]);
            assert_eq!(crate::place_search::map_marks(&bench.ctx), None);
            assert_eq!(bench.settings.world_scale, 128.0, "{list:?}, globe: {globe}");
            bench.frame(true, vec![]);
            bench.frame(true, vec![]);
            assert_eq!(bench.map.globe.is_some(), globe);
        }
    }

    /// The regions of a list are looked up while it is shown: its places
    /// come in on the grid seen whole, then the map moves to them. Moved by
    /// hand meanwhile, it stays. Closed, it goes back to its own zoom.
    #[test]
    fn the_places_still_to_come_show_on_the_whole_grid_first() {
        let all = marks_at(&[(1000.0, 1000.0), (1010.0, 1004.0), (1030.0, 990.0)]);
        let show = |bench: &mut Bench, places: &[MapMark], coming: bool| {
            crate::place_search::publish_map_marks(
                &bench.ctx,
                MapMarks {
                    places: places.to_vec(),
                    coming,
                },
            );
            bench.settle()
        };
        let middle = |bench: &Bench| (place(bench).0 / 256.0, place(bench).1 / 256.0);
        let opened = || {
            let mut bench = Bench::new(WorldMapStyle::Aurora);
            bench.settings.world_scale = 128.0;
            bench.map.open_legacy();
            // asked for before the app says what is to come
            crate::place_search::publish_map_marks(&bench.ctx, MapMarks::default());
            crate::place_search::fit_map_marks(&bench.ctx);
            bench.frame(true, vec![]);
            assert_eq!(bench.map.marks_shown, None);
            show(&mut bench, &[], true);
            bench
        };
        let mut bench = opened();
        let whole = bench.map.zoom_min;
        for known in 0..=all.len() {
            show(&mut bench, &all[..known], true);
            let at = middle(&bench);
            assert!(
                (bench.map.zoom - whole).abs() < 0.01,
                "{known} places: {} for {whole}",
                bench.map.zoom
            );
            assert!((at.0 - 1024.0).abs() < 2.0 && (at.1 - 1024.0).abs() < 2.0, "{at:?}");
        }
        let map = map_rect(&show(&mut bench, &all, false));
        let at = middle(&bench);
        assert!((at.0 - 1015.0).abs() < 1.0 && (at.1 - 997.0).abs() < 1.0, "{at:?}");
        // 30 regions across
        let across = 30.0 * 256.0 * bench.map.zoom.exp2();
        assert!((0.7..0.8).contains(&(across / map.width())), "{across} of {map:?}");
        bench.frame(false, vec![]);
        assert_eq!(bench.settings.world_scale, 128.0);
        assert!(!bench.map.drawn());

        type Move = fn(&mut Bench);
        let moves: [(&str, Move); 4] = [
            ("the zoom slider", |b| b.map.zoom_to(b.map.target_zoom + 1.0)),
            ("our position", |b| b.map.center_on_me(&b.world)),
            ("a place", |b| b.map.center_on(&b.world, &b.camera, 256_000.0, 256_000.0)),
            ("a teleport", |b| b.world.teleports_finished += 1),
        ];
        for (what, moved) in moves {
            let mut bench = opened();
            assert!(bench.map.follow_marks);
            moved(&mut bench);
            for _ in 0..40 {
                bench.frame(true, vec![]);
            }
            let (at, zoom) = (middle(&bench), bench.map.target_zoom);
            show(&mut bench, &all, false);
            assert_near(middle(&bench), at, what);
            assert_eq!(bench.map.target_zoom, zoom, "{what}");
            bench.frame(false, vec![]);
            assert_eq!(bench.settings.world_scale, 128.0, "{what}");
        }
    }

    /// A list whose places are all known.
    fn list_of(places: &[MapMark]) -> MapMarks {
        MapMarks {
            places: places.to_vec(),
            coming: false,
        }
    }

    fn marks_at(places: &[(f64, f64)]) -> Vec<MapMark> {
        let mark = |&(x, y): &(f64, f64)| MapMark {
            name: "Place".into(),
            x: x * 256.0,
            y: y * 256.0,
        };
        places.iter().map(mark).collect()
    }

    /// One place alone is shown as near as a search's result.
    #[test]
    fn the_view_of_a_list_holds_every_place() {
        let mark = |x: f64, y: f64| MapMark { name: String::new(), x, y };
        assert_eq!(marks_view(&[], vec2(800.0, 600.0)), None);
        assert_eq!(
            marks_view(&[mark(256_100.0, 256_200.0)], vec2(800.0, 600.0)),
            Some(((256_100.0, 256_200.0), -1.0))
        );
        for size in [vec2(1040.0, 640.0), vec2(330.0, 300.0)] {
            let marks = [mark(200_000.0, 300_000.0), mark(260_000.0, 210_000.0), mark(255_000.0, 330_000.0)];
            let ((x, y), zoom) = marks_view(&marks, size).expect("a view");
            let scale = f64::from(zoom.exp2());
            for m in &marks {
                assert!(((m.x - x) * scale).abs() <= f64::from(size.x) * 0.5, "{size:?}");
                assert!(((m.y - y) * scale).abs() <= f64::from(size.y) * 0.5, "{size:?}");
            }
        }
    }

    /// With the option on, a teleport to another region, then one inside
    /// it, leave the map on the place it showed instead of moving it with
    /// the camera.
    #[test]
    fn with_the_option_a_teleport_keeps_the_map_on_its_place_in_both_layouts() {
        for style in [WorldMapStyle::Legacy, WorldMapStyle::Aurora] {
            let mut bench = panned(style, true);
            let before = place(&bench);
            bench.world.teleporting = true;
            bench.frame(true, vec![]);
            bench.world.main_region = Some(aurora_net::origin_to_handle(512000, 768000));
            bench.frame(true, vec![]);
            assert_near(before, place(&bench), &format!("{style:?}, new region"));
            bench.camera.pos = glam::Vec3::new(30.0, 220.0, 25.0);
            bench.world.teleporting = false;
            bench.world.teleports_finished += 1;
            bench.frame(true, vec![]);
            assert_near(before, place(&bench), &format!("{style:?}, arrival"));
            // a local teleport (TeleportLocal) inside the region
            bench.world.teleporting = true;
            bench.camera.pos = glam::Vec3::new(200.0, 40.0, 25.0);
            bench.frame(true, vec![]);
            bench.world.teleporting = false;
            bench.world.teleports_finished += 1;
            bench.frame(true, vec![]);
            assert_near(before, place(&bench), &format!("{style:?}, local teleport"));
            assert_ne!(bench.map.target_pan, Vec2::ZERO);
        }
    }

    /// With the option on, a jump of the camera that is no teleport (Esc
    /// after a far Alt view) is followed like walking, and so is a jump long
    /// after the last teleport.
    #[test]
    fn with_the_option_a_camera_snap_without_a_teleport_follows_the_camera() {
        let mut bench = panned(WorldMapStyle::Aurora, true);
        let pan = bench.map.target_pan;
        bench.camera.pos.x += 60.0;
        bench.frame(true, vec![]);
        assert_eq!(bench.map.target_pan, pan, "no teleport: the map follows");
        // a teleport, then the settling frames, then another snap
        bench.world.teleporting = true;
        bench.frame(true, vec![]);
        bench.world.teleporting = false;
        bench.world.teleports_finished += 1;
        bench.frame(true, vec![]);
        for _ in 0..TELEPORT_SETTLE {
            bench.frame(true, vec![]);
        }
        bench.camera.pos.x -= 60.0;
        bench.frame(true, vec![]);
        assert_eq!(bench.map.target_pan, pan, "long after the teleport: the map follows");
    }

    /// With the option on, a camera landing on the arrival the frame after
    /// the teleport finished still keeps the place.
    #[test]
    fn with_the_option_a_camera_landing_late_keeps_the_place() {
        let mut bench = panned(WorldMapStyle::Aurora, true);
        let before = place(&bench);
        bench.world.teleporting = true;
        bench.frame(true, vec![]);
        bench.world.teleporting = false;
        bench.world.teleports_finished += 1;
        bench.frame(true, vec![]);
        bench.camera.pos = glam::Vec3::new(10.0, 230.0, 25.0);
        bench.frame(true, vec![]);
        assert_near(before, place(&bench), "camera placed a frame late");
    }

    /// A relog makes a new World, whose count starts again: no teleport.
    #[test]
    fn a_relog_is_no_teleport() {
        let mut bench = panned(WorldMapStyle::Aurora, false);
        bench.world.teleports_finished = 3;
        bench.frame(true, vec![]);
        bench.map.target_pan = vec2(50.0, 20.0);
        bench.world.teleports_finished = 0;
        bench.frame(true, vec![]);
        assert_eq!(bench.map.target_pan, vec2(50.0, 20.0));
    }

    /// Walking or flying, the map follows the camera either way
    /// (LLWorldMapView::draw centres on the camera every frame), and a
    /// region crossing whose positions follow the new region in the same
    /// frame moves nothing.
    #[test]
    fn walking_and_crossing_follow_the_camera() {
        for keep in [false, true] {
            let mut bench = panned(WorldMapStyle::Aurora, keep);
            let (x, y) = place(&bench);
            let pan = bench.map.target_pan;
            bench.camera.pos.x += 3.0;
            bench.frame(true, vec![]);
            assert_eq!(bench.map.target_pan, pan, "the pan stays relative to the camera (keep {keep})");
            assert_near((x + 3.0, y), place(&bench), "walked 3 m east");
            // walking into the eastern neighbour: same global place
            bench.world.main_region = Some(aurora_net::origin_to_handle(256256, 256000));
            bench.camera.pos.x -= 256.0;
            bench.frame(true, vec![]);
            assert_eq!(bench.map.target_pan, pan, "a crossing is no jump (keep {keep})");
        }
    }

    /// Closed during a teleport, the map opens on the agent again
    /// (LLFloaterWorldMap::onOpen), with nothing left of the jump.
    #[test]
    fn a_teleport_while_closed_opens_on_the_agent() {
        let mut bench = panned(WorldMapStyle::Aurora, true);
        bench.frame(false, vec![]);
        bench.world.main_region = Some(aurora_net::origin_to_handle(512000, 768000));
        bench.camera.pos = glam::Vec3::new(30.0, 220.0, 25.0);
        bench.frame(true, vec![]);
        assert_eq!(bench.map.target_pan, Vec2::ZERO);
    }

    #[test]
    fn a_later_user_opening_takes_the_keyboard_again() {
        let mut bench = Bench::new(WorldMapStyle::Aurora);
        widgets::show_floater_quietly(&bench.ctx, "worldmap", &mut false);
        bench.frame(true, vec![]);
        bench.frame(false, vec![]);
        bench.frame(true, vec![]);
        assert!(bench.ctx.memory(|memory| memory.has_focus(overlay::search_id())));
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::ui::widgets::elide_tests::Frames;
    use std::sync::Arc;

    #[test]
    fn the_world_map_is_neither_drawn_nor_asks_items_under_showworldmap() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.rlva.configure(true);
        restrict(&mut world, "@showworldmap=n");
        assert!(world.rlva.has("showworldmap"));
        let (mut map, mut tiles, mut opts) = (WorldMapUi::default(), MapTiles::new(), MapSettings::default());
        let cam = MapCamera {
            pos: glam::Vec3::new(128.0, 128.0, 30.0),
            dir: glam::Vec3::X,
            hfov: 1.2,
            far: 128.0,
            detached: false,
        };
        let images = HashMap::new();
        let pictures = MapPictures {
            images: &images,
            avatars: &images,
        };
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = Frames::new();
        let mut open = true;
        let texts = frames.run(vec![], |ui| {
            map.show(
                ui.ctx(),
                &p,
                &mut world,
                &mut tiles,
                &cam,
                &mut opts,
                WorldMapStyle::Legacy,
                &pictures,
                &mut open,
            );
        });
        assert!(!open, "the window closes whoever opened it");
        assert!(texts.is_empty(), "nothing of the map is drawn");
        assert!(
            !world
                .map
                .take_commands()
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::MapItemRequest { .. })),
            "no map item is asked for"
        );
        restrict(&mut world, "@showworldmap=y");
        let mut open = true;
        frames.run(vec![], |ui| {
            map.show(
                ui.ctx(),
                &p,
                &mut world,
                &mut tiles,
                &cam,
                &mut opts,
                WorldMapStyle::Legacy,
                &pictures,
                &mut open,
            );
        });
        assert!(open, "the released map opens again");
        assert!(
            world
                .map
                .take_commands()
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::MapItemRequest { .. })),
            "the opened map asks its items"
        );
    }
    fn restrict(world: &mut World, command: &str) {
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Privacy fixture".into(),
            source_id: Uuid::from_u128(4),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: command.into(),
        }));
    }
}

#[cfg(test)]
mod reshow_tests {
    use super::*;

    /// A show of the map already open, by a button or a link, puts the
    /// keyboard in its search again (LLFloaterWorldMap::onOpen on every
    /// show), once; a closed map leaves it to its opening.
    #[test]
    fn a_show_of_the_open_map_takes_the_keyboard_again() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi::default();
        let mut open = false;
        widgets::show_floater(&ctx, "worldmap", &mut open);
        assert!(open);
        assert!(!map.take_show(&ctx));
        assert!(!map.focus_search, "a closed map takes it when it opens");
        map.was_open = true;
        widgets::show_floater(&ctx, "worldmap", &mut open);
        assert!(!map.take_show(&ctx));
        assert!(map.focus_search);
        map.focus_search = false;
        map.take_show(&ctx);
        assert!(!map.focus_search, "one show, one focus");
    }

    /// A script without BEACON_FOCUS_MAP shows the open map without moving
    /// the keyboard.
    #[test]
    fn a_script_show_of_the_open_map_leaves_the_keyboard() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        let mut open = true;
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx));
        assert!(!map.focus_search);
        assert!(!map.take_show(&ctx), "nothing waits: the map was not minimized");
    }

    /// A minimized map expanded by its toolbar button takes the keyboard;
    /// not by its title button, which asks no expand.
    #[test]
    fn a_minimized_map_expanded_by_its_button_takes_the_keyboard() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        widgets::minimize_floater(&ctx, "worldmap");
        map.take_show(&ctx);
        assert!(!map.focus_search, "no expand asked: the title button");
        let mut open = true;
        widgets::toggle_floater(&ctx, "worldmap", &mut open);
        assert!(open);
        map.take_show(&ctx);
        assert!(map.focus_search);
    }

    /// A script without BEACON_FOCUS_MAP shows the minimized map while the
    /// interface is hidden: the expand waits for the interface, and the
    /// keyboard stays out of the search on every frame until it is drawn.
    #[test]
    fn a_script_expand_waiting_for_the_interface_leaves_the_keyboard() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        widgets::minimize_floater(&ctx, "worldmap");
        let mut open = true;
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx));
        assert!(map.take_show(&ctx), "the expand still waits");
        assert!(!map.focus_search);
        // the floater, drawn again, applies the expand
        widgets::cancel_expand(&ctx, "worldmap");
        map.take_show(&ctx);
        assert!(!map.take_show(&ctx), "nothing waits any more");
        assert!(!map.focus_search);
    }

    /// A show that may take the keyboard after a script's quiet one, while
    /// the minimized map waits for the hidden interface: the newer one wins
    /// (Ctrl+M, Show on map, llMapDestination with BEACON_FOCUS_MAP).
    #[test]
    fn a_later_show_replaces_a_waiting_script_show() {
        type Show = fn(&egui::Context, &str, &mut bool);
        let shows: [(&str, Show); 2] = [("toggle", widgets::toggle_floater), ("show", widgets::show_floater)];
        for (name, show) in shows {
            let ctx = egui::Context::default();
            let mut map = WorldMapUi {
                was_open: true,
                ..WorldMapUi::default()
            };
            widgets::minimize_floater(&ctx, "worldmap");
            let mut open = true;
            widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
            show(&ctx, "worldmap", &mut open);
            assert!(open, "{name}");
            assert!(!map.take_show(&ctx), "{name}");
            assert!(map.focus_search, "{name}: its search takes the keyboard");
        }
    }

    /// A script's quiet show of the open map leaves nothing behind for the
    /// next show by the user, the map minimized or not.
    #[test]
    fn a_show_after_a_script_expand_takes_the_keyboard() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        widgets::minimize_floater(&ctx, "worldmap");
        let mut open = true;
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx));
        // the floater, drawn, applies the expand
        widgets::cancel_expand(&ctx, "worldmap");
        widgets::show_floater(&ctx, "worldmap", &mut open);
        assert!(!map.take_show(&ctx));
        assert!(map.focus_search);
    }

    /// The user's show of the minimized map waiting for a hidden interface
    /// keeps the keyboard it gave the search when a script without
    /// BEACON_FOCUS_MAP shows the map after it: onOpen focused the search
    /// at once, and the script's show takes nothing back.
    #[test]
    fn a_script_show_after_the_users_leaves_the_search_its_keyboard() {
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        widgets::minimize_floater(&ctx, "worldmap");
        let mut open = true;
        widgets::show_floater(&ctx, "worldmap", &mut open);
        assert!(!map.take_show(&ctx));
        assert!(map.focus_search);
        // a later frame, the map still minimized (its expand not yet drawn)
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx));
        assert!(map.focus_search, "the user's show keeps its keyboard");
    }

    /// The user's show and a script's quiet show before the map draws (a
    /// button drawn after the map, the script's message read before it):
    /// the search has the keyboard the user's show gave it, the map open
    /// or not.
    #[test]
    fn a_script_show_in_the_same_frame_leaves_the_users_keyboard() {
        // (open, minimized: the map waits for a hidden interface)
        for (was_open, minimized) in [(true, false), (true, true), (false, false)] {
            let ctx = egui::Context::default();
            let mut map = WorldMapUi {
                was_open,
                ..WorldMapUi::default()
            };
            if minimized {
                widgets::minimize_floater(&ctx, "worldmap");
            }
            let mut open = was_open;
            widgets::show_floater(&ctx, "worldmap", &mut open);
            widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
            assert!(!map.take_show(&ctx), "open: {was_open}, minimized: {minimized}");
            if was_open {
                assert!(map.focus_search, "minimized: {minimized}: the user's show keeps its keyboard");
            }
        }
        // closed by its toggle, then shown by a script before it draws: quiet
        let ctx = egui::Context::default();
        let mut map = WorldMapUi::default();
        let mut open = true;
        widgets::toggle_floater(&ctx, "worldmap", &mut open);
        assert!(!open);
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx), "the close gave no keyboard");
        // the script's show alone still takes nothing
        let ctx = egui::Context::default();
        let mut map = WorldMapUi {
            was_open: true,
            ..WorldMapUi::default()
        };
        let mut open = true;
        widgets::show_floater_quietly(&ctx, "worldmap", &mut open);
        assert!(map.take_show(&ctx));
        assert!(!map.focus_search);
    }
}

#[cfg(test)]
mod fluid_tests {
    use super::*;

    /// A tile that has just come fades in over TILE_FADE, eased, and is
    /// whole from then on; with no fade time ("Reduce animations") at once.
    #[test]
    fn a_tile_fades_in_once() {
        assert_eq!(fade_in(0.0, TILE_FADE), 0.0);
        assert!((fade_in(TILE_FADE / 2.0, TILE_FADE) - 0.5).abs() < 1e-6);
        assert_eq!(fade_in(TILE_FADE, TILE_FADE), 1.0);
        assert_eq!(fade_in(f32::MAX, TILE_FADE), 1.0);
        assert_eq!(fade_in(0.0, 0.0), 1.0);
    }

    /// The regions' names are whole from DRAW_TEXT_THRESHOLD, where the
    /// reference viewers show them, and fade in below it from
    /// TEXT_FADE_FROM; the icons and people, shown above 32 pixels per
    /// region (DRAW_SIMINFO_THRESHOLD's level), are whole from INFO_FADE_TO.
    #[test]
    fn names_and_icons_fade_in_with_the_zoom() {
        assert_eq!(zoom_in_fade(TEXT_FADE_FROM, TEXT_FADE_FROM, DRAW_TEXT_THRESHOLD), 0.0);
        let between = zoom_in_fade(88.0, TEXT_FADE_FROM, DRAW_TEXT_THRESHOLD);
        assert!(between > 0.0 && between < 1.0, "{between}");
        assert_eq!(zoom_in_fade(DRAW_TEXT_THRESHOLD, TEXT_FADE_FROM, DRAW_TEXT_THRESHOLD), 1.0);
        assert_eq!(scale_to_level(32.0), DRAW_SIMINFO_THRESHOLD + 1);
        assert_eq!(scale_to_level(32.5), DRAW_SIMINFO_THRESHOLD);
        assert!(zoom_in_fade(32.5, 32.0, INFO_FADE_TO) > 0.0);
        assert_eq!(zoom_in_fade(INFO_FADE_TO, 32.0, INFO_FADE_TO), 1.0);
    }

    /// A drag let go at 1,000 points a second carries on about speed ×
    /// FLING_TAU further, slowing down, and stops within two seconds.
    #[test]
    fn a_fling_slows_down_and_stops() {
        let dt = 1.0 / 120.0;
        let mut v = vec2(1000.0, 0.0);
        let (mut run, mut frames) = (0.0f32, 0u32);
        while v != Vec2::ZERO {
            run += v.x * dt;
            v = fling_after(v, dt);
            frames += 1;
            assert!(frames < 10_000, "it stops");
        }
        let expected = 1000.0 * FLING_TAU;
        assert!((run - expected).abs() < 0.05 * expected, "{run} points");
        assert!(frames as f32 * dt < 2.0, "{frames} frames");
        assert_eq!(fling_after(vec2(FLING_STOP * 0.9, 0.0), dt), Vec2::ZERO);
    }

    /// A fling stops on a frame the map's body is not drawn (the map
    /// minimized during it), instead of carrying on when the map shows
    /// again; it goes on while the body draws.
    #[test]
    fn a_fling_stops_when_the_map_is_not_drawn() {
        let mut map = WorldMapUi {
            fling: vec2(800.0, 0.0),
            body_drawn: true,
            ..Default::default()
        };
        map.stop_fling_unless_drawn();
        assert_eq!(map.fling, vec2(800.0, 0.0));
        map.body_drawn = false;
        map.stop_fling_unless_drawn();
        assert_eq!(map.fling, Vec2::ZERO);
    }
}

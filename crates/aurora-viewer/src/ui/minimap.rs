// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llavatarnamecache.cpp, llmessage/llavatarnamecache.h,
//   newview/lldrawpoolavatar.cpp, newview/lldrawpoolavatar.h,
//   newview/llfloatermap.cpp, newview/llfloatermap.h, newview/llnetmap.cpp,
//   newview/llnetmap.h, newview/llpanelpeople.cpp, newview/llpanelpeople.h,
//   newview/lltracker.cpp, newview/lltracker.h,
//   newview/llviewerobjectlist.cpp, newview/llviewerobjectlist.h,
//   newview/llviewerregion.cpp, newview/llworld.cpp, newview/llworld.h,
//   newview/llworldmapview.cpp, newview/llworldmapview.h,
//   llprimitive/object_flags.h
//     Copyright (C) 2001-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fspanelradar.cpp, newview/fspanelradar.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/llnetmap.cpp, newview/llviewerregion.cpp
//     [SL:KB] World-MinimapOverlay patch by Kitty Barnett (Catznip)
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Mini-map (LLNetMap): the map server tile under each connected region,
//! rasterized objects and parcel lines refreshed a few times a second,
//! avatars with above / below markers, the camera cone, chat rings,
//! tracking beacon and cardinal letters; wheel zoom, drag pan with
//! auto-centering, north-up or camera-up rotation, double-click teleport
//! and the Legacy Viewer's context menu, plus a position lock of our own.
//!
//! Ported from Firestorm's llnetmap.cpp, llfloatermap.cpp and
//! LLViewerObjectList::renderObjectsForMap (originally LGPL 2.1, Linden Research, Inc.).

use super::context::{self, AvatarList, CtxAction};
use super::map_tiles::MapTiles;
use super::menu;
use crate::scene::Scene;
use crate::settings::{MapSettings, MiniAvatarNameFormat};
use crate::theme::Palette;
use crate::world::World;
use aurora_net::RegionHandle;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use glam::Vec3;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The window before the user moves or resizes it: the 200 x 200 map of
/// floater_map.xml in the top right corner of the work area
/// (`layout::work_area`). A first launch opens it there, the radar in the
/// opposite corner (`people::default_pos`).
pub(crate) fn default_rect(work: Rect) -> Rect {
    let gap = super::layout::GAP;
    Rect::from_min_size(pos2(work.right() - gap - 200.0, work.top() + gap), Vec2::splat(200.0))
}

pub const MAP_SCALE_MIN: f32 = 32.0;
pub const MAP_SCALE_MAX: f32 = 4096.0;
const MAP_SCALE_FAR: f32 = 32.0;
const MAP_SCALE_MEDIUM: f32 = 128.0;
const MAP_SCALE_CLOSE: f32 = 256.0;
const MAP_SCALE_VERY_CLOSE: f32 = 1024.0;
/// Zoom per wheel click (4 %).
const MAP_SCALE_ZOOM_FACTOR: f32 = 1.04;
const MIN_DOT_RADIUS: f32 = 3.5;
const DOT_SCALE: f32 = 0.75;
/// FSMinimapPickScale.
const PICK_SCALE: f32 = 3.0;
/// MiniMapPrimMaxRadius / MiniMapPrimMaxVertDistance.
const PRIM_MAX_RADIUS: f32 = 16.0;
const PRIM_MAX_VERT_DISTANCE: f32 = 256.0;
/// Above / below markers past this height difference (LLWorldMapView::drawAvatar).
const HEIGHT_THRESHOLD: f32 = 7.0;
/// Objects image refresh period; parcel image re-centered past 3 m.
const OBJECTS_REFRESH: Duration = Duration::from_millis(500);
const PARCEL_RECENTER_M: f64 = 3.0;
/// Coarse locations at this height or above are unknown (COARSEUPDATE_MAX_Z).
const COARSE_MAX_Z: f32 = 1020.0;

// object colors (colors.xml, Firestorm Aurora theme; unset ones use the
// code defaults of renderObjectsForMap)
const OTHER_ABOVE: Color32 = Color32::from_rgb(61, 61, 61);
const OTHER_BELOW: Color32 = Color32::from_rgb(31, 31, 31);
const YOU_ABOVE: Color32 = Color32::from_rgb(0, 255, 255);
const YOU_BELOW: Color32 = Color32::from_rgb(0, 199, 199);
const GROUP_ABOVE: Color32 = Color32::from_rgb(255, 0, 255);
const GROUP_BELOW: Color32 = Color32::from_rgb(199, 0, 199);
const SCRIPTED: Color32 = Color32::from_rgb(255, 128, 0);
const TEMP_ON_REZ: Color32 = Color32::from_rgb(255, 128, 0);
const YOU_PHYSICAL: Color32 = Color32::from_rgb(255, 0, 0);
const OTHER_PHYSICAL: Color32 = Color32::from_rgb(0, 255, 0);
/// FSNetMapPhantomOpacity (used as a raw alpha byte).
const PHANTOM_ALPHA: u8 = 90;
/// MapTrackColor (Red).
pub const TRACK_COLOR: Color32 = Color32::from_rgb(186, 0, 31);
/// MapFrustumColor (White_10).
const FRUSTUM: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26);
/// Cardinal letters (1, 1, 1, 0.7).
const LETTERS: Color32 = Color32::from_rgba_premultiplied(179, 179, 179, 179);
/// MapParcelOutlineColor.
const PARCEL_LINE: [u8; 4] = [255, 255, 255, 255];
const PARCEL_FOR_SALE: [u8; 4] = [255, 255, 128, 192];
const PARCEL_AUCTION: [u8; 4] = [128, 0, 255, 102];
/// Cells of the collision parcel (ban lines), MiniMapCollisionParcels.
const PARCEL_COLLISION: [u8; 4] = [255, 128, 128, 192];

// object flags (object_flags.h)
const FLAGS_USE_PHYSICS: u32 = 1 << 0;
const FLAGS_OBJECT_YOU_OWNER: u32 = 1 << 5;
const FLAGS_SCRIPTED: u32 = 1 << 6;
const FLAGS_PHANTOM: u32 = 1 << 10;
const FLAGS_OBJECT_GROUP_OWNED: u32 = 1 << 18;
const FLAGS_TEMPORARY_ON_REZ: u32 = 1 << 29;

/// Camera seen by the maps (render space).
pub struct MapCamera {
    pub pos: Vec3,
    pub dir: Vec3,
    /// Horizontal field of view (radians) and draw distance.
    pub hfov: f32,
    pub far: f32,
}

pub enum MiniMapAction {
    /// Teleport to a global position (tracking it first).
    Teleport {
        x: f64,
        y: f64,
        z: f32,
    },
    /// Track a global position.
    Track {
        x: f64,
        y: f64,
        z: f32,
    },
    StopTracking,
    OpenWorldMap,
    /// "View profile" (LLNetMap::handleShowProfile).
    Profile(Uuid),
    /// Open the region marker editor (a double click on a marker, or the menu).
    OpenMarkerEditor,
    /// "About Land" on the parcel under the click (popupShowAboutLand).
    AboutLand(f64, f64),
    /// Chat ring options changed (saved with the color settings).
    Colors(crate::settings::ColorSettings),
    /// "Close mini-map" (the floater has no close button).
    Close,
}

/// A CPU raster drawn as a rotated quad (objects, parcel lines).
struct Raster {
    tex: egui::TextureHandle,
    /// Global position of the image center.
    center: (f64, f64),
    /// Texels per meter and image side.
    tpm: f32,
    size: usize,
    built: Instant,
    scale: f32,
    generation: u64,
}

/// Height-shaded terrain shown under a region until (or instead of) its
/// map server tile (offline demo, grids without a map server).
struct LocalTerrain {
    tex: egui::TextureHandle,
    received: u32,
    built: Instant,
}

#[derive(Default)]
pub struct MiniMap {
    /// Pan in screen points (y down).
    pan: Vec2,
    fixed_origin: Option<(f64, f64)>,
    recenter: bool,
    objects: Option<Raster>,
    editor_objects: Option<Raster>,
    editor_parcels: Option<Raster>,
    parcels: Option<Raster>,
    terrain: HashMap<RegionHandle, LocalTerrain>,
    /// Right click: global position and avatars under the pointer.
    popup: Option<((f64, f64), Vec<Uuid>)>,
    /// Shift + drag pan in progress.
    dragging: bool,
    /// Avatars ringed as selected: the People window's map only
    /// (LLNetMap::setSelected), the floater never sets them.
    selected: Vec<Uuid>,
}

/// Map frame: global meters <-> screen points around the camera.
pub struct View {
    pub center: Pos2,
    pub cam: (f64, f64),
    pub ppm: f32,
    cos: f32,
    sin: f32,
}

impl crate::ui::combat_annotate::Project for View {
    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.to_screen(x, y)
    }
    fn ppm(&self) -> f32 {
        self.ppm
    }
}

impl View {
    /// `rot`: map rotation (radians, counter-clockwise).
    pub fn new(center: Pos2, cam: (f64, f64), ppm: f32, rot: f32) -> View {
        View {
            center,
            cam,
            ppm,
            cos: rot.cos(),
            sin: rot.sin(),
        }
    }

    pub fn to_screen(&self, gx: f64, gy: f64) -> Pos2 {
        let dx = (gx - self.cam.0) as f32 * self.ppm;
        let dy = (gy - self.cam.1) as f32 * self.ppm;
        let rx = dx * self.cos - dy * self.sin;
        let ry = dx * self.sin + dy * self.cos;
        pos2(self.center.x + rx, self.center.y - ry)
    }

    pub fn to_global(&self, p: Pos2) -> (f64, f64) {
        let rx = p.x - self.center.x;
        let ry = self.center.y - p.y;
        let dx = rx * self.cos + ry * self.sin;
        let dy = -rx * self.sin + ry * self.cos;
        (self.cam.0 + (dx / self.ppm) as f64, self.cam.1 + (dy / self.ppm) as f64)
    }
}

/// Render-space position -> global meters.
pub fn to_global(world: &World, p: Vec3) -> (f64, f64) {
    let (ox, oy) = world.main_origin().unwrap_or((0, 0));
    (ox as f64 + p.x as f64, oy as f64 + p.y as f64)
}

/// Draw a texture on a quad given by its NW, NE, SE, SW corners.
pub fn textured_quad(painter: &egui::Painter, tex: egui::TextureId, corners: [Pos2; 4], tint: Color32) {
    let mut m = egui::Mesh::with_texture(tex);
    for (p, uv) in corners.iter().zip([pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
        m.vertices.push(egui::epaint::Vertex { pos: *p, uv, color: tint });
    }
    m.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(m));
}

/// Avatars to show: loaded ones at their exact place, the others from the
/// coarse locations. (id, render position, height known).
pub fn avatars(world: &World) -> Vec<(Uuid, Vec3, bool)> {
    let now = Instant::now();
    let mut out: Vec<(Uuid, Vec3, bool)> = Vec::new();
    for (idx, o) in world.objects.avatars() {
        if o.full_id != world.agent_id
            && !world.is_local_copy(&o.full_id)
            && let Some((p, _, _)) = Scene::object_transform(world, idx, now, 0)
        {
            out.push((o.full_id, p, true));
        }
    }
    for (h, list) in &world.coarse {
        let Some(off) = world.region_offset(*h) else {
            continue;
        };
        for (id, p) in list {
            if *id == world.agent_id || out.iter().any(|e| e.0 == *id) {
                continue;
            }
            let known = p.z > 0.0 && p.z < COARSE_MAX_Z;
            out.push((*id, off + *p, known));
        }
    }
    out
}

fn formatted_avatar_name(
    name: &crate::world::names::AvatarName,
    options: &crate::world::names::NameOptions,
    format: MiniAvatarNameFormat,
) -> String {
    if !options.use_display_names {
        return name.display(options);
    }
    let account = if options.legacy_format || name.username.is_empty() {
        name.user_name_for_display(options)
    } else {
        name.username.clone()
    };
    match format {
        MiniAvatarNameFormat::Display => name.display(options),
        MiniAvatarNameFormat::Legacy => account,
        _ if name.display_name == account => account,
        // LLNetMap::handleToolTipAgent uses getCompleteName in the Legacy Viewer.
        MiniAvatarNameFormat::DisplayAndLegacy => name.complete(options),
        MiniAvatarNameFormat::LegacyAndDisplay if name.is_default => account,
        MiniAvatarNameFormat::LegacyAndDisplay if options.legacy_format || options.show_usernames => {
            format!("{account} ({})", name.display_name)
        }
        MiniAvatarNameFormat::LegacyAndDisplay => name.display(options),
    }
}

/// The name of a dot while the display-name cache has none: the avatar's
/// name values when it is loaded, else its legacy name (UUIDNameReply).
/// Every dot counts, loaded or only known by its coarse location: the Legacy
/// Viewer names, colours and offers actions for every avatar
/// LLWorld::getAvatars returns (LLNetMap::draw, handleToolTipAgent and
/// handleRightMouseDown, indra/newview/llnetmap.cpp), a private parcel's or
/// one beyond the draw distance included. Parcel privacy hides the avatar
/// in the world, not on the map (the simulator still sends its location).
fn fallback_name(world: &World, id: &Uuid) -> Option<String> {
    world
        .objects
        .index_of_uuid(id)
        .and_then(|index| world.objects.get(index))
        .filter(|object| object.is_avatar())
        .and_then(|object| object.display_name())
        .filter(|name| !name.is_empty())
        .or_else(|| world.social.names.get(id).filter(|name| !name.is_empty()).cloned())
}

/// The colour of an avatar's dot: LLNetMap::getAvatarColor (its mark, its
/// contact set, its relation), or the others' colour while RLVa or the name
/// settings hide its name (LLNetMap::draw, indra/newview/llnetmap.cpp).
/// The Dev Toolbox's hitboxes take it too, as LLDrawPoolAvatar::renderAvatars
/// does (stricter there: the Legacy Viewer's hitbox does not ask RLVa).
pub(crate) fn avatar_color(world: &World, id: &Uuid) -> Color32 {
    if names_allowed(world, id) {
        super::colors::map_color(world, id, &fallback_name(world, id).unwrap_or_default())
    } else {
        super::colors::c(super::colors::get().map_other)
    }
}

fn names_allowed(world: &World, id: &Uuid) -> bool {
    world.rlva_can_name(*id) && world.social.avatar_names.shows(crate::world::names::NameScope::World, id)
}

/// The mini-map's "Markers" menu of a dot: for any avatar on the map, their
/// name hidden by RLVa or not. LLNetMap::handleRightMouseDown
/// (indra/newview/llnetmap.cpp) shows "MarkAvatar" for any agent under the
/// pointer and leaves it out of the entries `@shownames` greys.
pub(super) fn can_mark(world: &World, id: &Uuid) -> bool {
    on_map(world, id)
}

/// `id` has a dot: a loaded avatar or a coarse location (LLWorld::getAvatars).
fn on_map(world: &World, id: &Uuid) -> bool {
    *id != world.agent_id
        && (world
            .objects
            .index_of_uuid(id)
            .and_then(|index| world.objects.get(index))
            .is_some_and(|object| object.is_avatar())
            || world.coarse.values().any(|list| list.iter().any(|(coarse, _)| coarse == id)))
}

/// LLNetMap::handleToolTipAgent: the name cache's name of any dot, asked
/// for when missing; only RLVa and the name settings hide it.
fn avatar_name(world: &World, id: &Uuid, format: MiniAvatarNameFormat) -> String {
    let names = &world.social.avatar_names;
    if !names_allowed(world, id) {
        return names.anonymous(id).display_name.clone();
    }
    names
        .get(id)
        .map(|name| formatted_avatar_name(name, &names.options, format))
        .or_else(|| fallback_name(world, id))
        .unwrap_or_else(|| "…".into())
}

#[cfg(test)]
mod name_format_tests {
    use super::*;
    use crate::world::names::{AvatarName, NameOptions};

    const FORMATS: [MiniAvatarNameFormat; 4] = [
        MiniAvatarNameFormat::Display,
        MiniAvatarNameFormat::Legacy,
        MiniAvatarNameFormat::DisplayAndLegacy,
        MiniAvatarNameFormat::LegacyAndDisplay,
    ];

    #[test]
    fn existing_map_preferences_default_to_the_complete_name_and_all_formats_round_trip() {
        let mut options: MapSettings = serde_json::from_str(r#"{"mini_scale":256.0}"#).unwrap();
        assert_eq!(options.mini_scale, 256.0);
        assert_eq!(options.mini_avatar_name_format, MiniAvatarNameFormat::DisplayAndLegacy);
        for format in FORMATS {
            options.mini_avatar_name_format = format;
            let saved = serde_json::to_string(&options).unwrap();
            assert_eq!(serde_json::from_str::<MapSettings>(&saved).unwrap(), options);
        }
    }

    fn example_name() -> AvatarName {
        AvatarName {
            username: "john.smith".into(),
            display_name: "Captain Jack".into(),
            legacy_first: "John".into(),
            legacy_last: "Smith".into(),
            ..AvatarName::default()
        }
    }

    #[test]
    fn each_minimap_name_format() {
        let name = example_name();
        let options = NameOptions::default();
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::Display),
            "Captain Jack"
        );
        assert_eq!(formatted_avatar_name(&name, &options, MiniAvatarNameFormat::Legacy), "John Smith");
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::DisplayAndLegacy),
            "Captain Jack (John Smith)"
        );
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::LegacyAndDisplay),
            "John Smith (Captain Jack)"
        );
    }

    #[test]
    fn default_or_identical_names_are_not_repeated() {
        let mut name = example_name();
        let options = NameOptions::default();
        name.is_default = true;
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::DisplayAndLegacy),
            "Captain Jack"
        );
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::LegacyAndDisplay),
            "John Smith"
        );
        name.is_default = false;
        name.display_name = "John Smith".into();
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::DisplayAndLegacy),
            "John Smith"
        );
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::LegacyAndDisplay),
            "John Smith"
        );
    }

    #[test]
    fn minimap_formats_follow_the_global_display_name_preferences() {
        let name = example_name();
        let mut options = NameOptions {
            legacy_format: false,
            ..Default::default()
        };
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::DisplayAndLegacy),
            "Captain Jack (john.smith)"
        );
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::LegacyAndDisplay),
            "john.smith (Captain Jack)"
        );
        options.show_usernames = false;
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::DisplayAndLegacy),
            "Captain Jack"
        );
        assert_eq!(
            formatted_avatar_name(&name, &options, MiniAvatarNameFormat::LegacyAndDisplay),
            "Captain Jack"
        );
        options.use_display_names = false;
        for format in FORMATS {
            assert_eq!(formatted_avatar_name(&name, &options, format), "John Smith");
        }
    }

    fn visible_resident(world: &mut World, id: Uuid, local: u32, first: &str, last: &str) -> usize {
        let mut object = crate::demo::hud::object(32, false);
        object.pcode = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
        object.parent_id = 0;
        object.full_id = id;
        object.local_id = local;
        object.name_values = if first.is_empty() {
            String::new()
        } else {
            format!("FirstName STRING RW SV {first}\nLastName STRING RW SV {last}")
        };
        world.objects.upsert(1, object)
    }

    #[test]
    fn a_visible_avatar_can_receive_its_cached_display_name_before_the_object_name_values() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (first, second) = (Uuid::from_u128(41), Uuid::from_u128(42));
        let name = |id| aurora_net::AvatarNameData {
            id,
            username: "john.smith".into(),
            display_name: "Captain Jack".into(),
            legacy_first: "John".into(),
            legacy_last: "Smith".into(),
            ..Default::default()
        };
        let format = MiniAvatarNameFormat::DisplayAndLegacy;
        world.social.avatar_names.on_display_names(&[name(first)], &[], Some(3600));
        // not on the map yet: nothing to mark
        assert!(!can_mark(&world, &first));
        visible_resident(&mut world, first, 1, "", "");
        visible_resident(&mut world, second, 2, "", "");
        assert_eq!(avatar_name(&world, &second, format), "…");
        assert_eq!(world.social.avatar_names.take_asks(), vec![second]);
        world.social.avatar_names.on_display_names(&[name(second)], &[], Some(3600));
        for id in [first, second] {
            assert!(can_mark(&world, &id));
            assert_eq!(avatar_name(&world, &id, format), "Captain Jack (John Smith)");
        }
        world.social.avatar_names.set_rlva_privacy(true, Default::default());
        for id in [first, second] {
            // a hidden name keeps its "Markers" menu, as in the Legacy Viewer
            assert!(can_mark(&world, &id));
            assert_eq!(
                avatar_name(&world, &id, format),
                world.social.avatar_names.anonymous(&id).display_name
            );
        }
    }

    #[test]
    fn minimap_names_honor_rlva_privacy_in_all_formats() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let known = Uuid::from_u128(42);
        let not_cached = Uuid::from_u128(43);
        let known_index = visible_resident(&mut world, known, 1, "John", "Smith");
        visible_resident(&mut world, not_cached, 2, "", "");
        world.social.avatar_names.on_display_names(
            &[aurora_net::AvatarNameData {
                id: known,
                username: "john.smith".into(),
                display_name: "Captain Jack".into(),
                legacy_first: "John".into(),
                legacy_last: "Smith".into(),
                ..Default::default()
            }],
            &[],
            Some(3600),
        );
        // The legacy fallback has a real name even though the display cache does not.
        world.social.names.insert(not_cached, "Other Resident".into());

        let expected = [
            "Captain Jack",
            "John Smith",
            "Captain Jack (John Smith)",
            "John Smith (Captain Jack)",
        ];
        for (format, name) in FORMATS.into_iter().zip(expected) {
            assert_eq!(avatar_name(&world, &known, format), name);
        }

        // RLVa must win over both a cached real name and the legacy fallback.
        world.social.avatar_names.set_rlva_privacy(true, Default::default());
        for id in [known, not_cached] {
            let anonymous = world.social.avatar_names.anonymous(&id).display_name.as_str();
            for format in FORMATS {
                assert_eq!(avatar_name(&world, &id, format), anonymous, "privacy leak for {id} in {format:?}");
            }
        }

        // An explicit RLVa exception can reveal only that resident's name.
        world
            .social
            .avatar_names
            .set_rlva_privacy(true, std::collections::HashSet::from([known]));
        for (format, name) in FORMATS.into_iter().zip(expected) {
            assert_eq!(avatar_name(&world, &known, format), name);
            assert_eq!(
                avatar_name(&world, &not_cached, format),
                crate::world::rlva::privacy::anonymous(not_cached).display_name
            );
        }

        // Removing the restriction restores the normal formatting and fallback.
        world.social.avatar_names.set_rlva_privacy(false, Default::default());
        for (format, name) in FORMATS.into_iter().zip(expected) {
            assert_eq!(avatar_name(&world, &known, format), name);
            assert_eq!(avatar_name(&world, &not_cached, format), "Other Resident");
        }

        // The live restriction takes effect even before the cache updates its scope.
        world.rlva_configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Name fixture".into(),
            source_id: Uuid::from_u128(4),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        for format in FORMATS {
            assert_eq!(
                avatar_name(&world, &known, format),
                world.social.avatar_names.anonymous(&known).display_name
            );
        }

        // RLVa still hides a dot known only by its coarse location.
        world.objects.remove_idx(known_index);
        world.coarse.insert(1, vec![(known, Vec3::new(1.0, 2.0, 3.0))]);
        for format in FORMATS {
            assert_eq!(
                avatar_name(&world, &known, format),
                world.social.avatar_names.anonymous(&known).display_name
            );
        }
    }

    /// LLNetMap::handleToolTipAgent and handleRightMouseDown name and offer
    /// the actions of every dot, a private parcel's or one beyond the draw
    /// distance included (issues #4271 and #4425).
    #[test]
    fn a_coarse_only_dot_is_named_and_offers_its_actions_like_the_legacy_viewer() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let (cached, legacy_only, unknown) = (Uuid::from_u128(42), Uuid::from_u128(43), Uuid::from_u128(44));
        world.coarse.insert(
            1,
            vec![
                (cached, Vec3::new(1.0, 2.0, 3.0)),
                (legacy_only, Vec3::new(4.0, 5.0, 6.0)),
                (unknown, Vec3::new(7.0, 8.0, 9.0)),
            ],
        );
        world.social.avatar_names.on_display_names(
            &[aurora_net::AvatarNameData {
                id: cached,
                username: "john.smith".into(),
                display_name: "Captain Jack".into(),
                legacy_first: "John".into(),
                legacy_last: "Smith".into(),
                ..Default::default()
            }],
            &[],
            Some(3600),
        );
        world.social.names.insert(legacy_only, "Other Resident".into());
        let _ = world.social.avatar_names.take_asks();

        let expected = [
            "Captain Jack",
            "John Smith",
            "Captain Jack (John Smith)",
            "John Smith (Captain Jack)",
        ];
        for (format, name) in FORMATS.into_iter().zip(expected) {
            assert_eq!(avatar_name(&world, &cached, format), name);
            assert_eq!(avatar_name(&world, &legacy_only, format), "Other Resident");
            assert_eq!(avatar_name(&world, &unknown, format), "…");
        }
        // a missing name is asked for, as LLAvatarNameCache::get does
        let mut asked = world.social.avatar_names.take_asks();
        asked.sort();
        assert_eq!(asked, vec![legacy_only, unknown]);

        for id in [cached, legacy_only, unknown] {
            assert!(on_map(&world, &id));
            assert!(can_mark(&world, &id));
        }
        // the agent and someone who left the map have no dot
        assert!(!on_map(&world, &world.agent_id.clone()));
        world.coarse.clear();
        assert!(!on_map(&world, &cached));
        assert!(!can_mark(&world, &cached));
    }
}

/// LLWorldMapView::drawAvatar: a dot, with a cap above / below when the
/// avatar is more than 7 m higher / lower than the camera.
pub fn draw_avatar(painter: &egui::Painter, c: Pos2, r: f32, color: Color32, dz: Option<f32>) {
    let outline = Stroke::new(1.0, Color32::from_black_alpha(160));
    match dz {
        Some(d) if d > HEIGHT_THRESHOLD => {
            painter.circle(c, r * 0.8, color, outline);
            let t = [
                pos2(c.x - r, c.y - r * 0.55),
                pos2(c.x + r, c.y - r * 0.55),
                pos2(c.x, c.y - r * 1.75),
            ];
            painter.add(egui::Shape::convex_polygon(t.to_vec(), color, outline));
        }
        Some(d) if d < -HEIGHT_THRESHOLD => {
            painter.circle(c, r * 0.8, color, outline);
            let t = [
                pos2(c.x - r, c.y + r * 0.55),
                pos2(c.x, c.y + r * 1.75),
                pos2(c.x + r, c.y + r * 0.55),
            ];
            painter.add(egui::Shape::convex_polygon(t.to_vec(), color, outline));
        }
        Some(_) => {
            painter.circle(c, r, color, outline);
        }
        None => {
            painter.circle(c, r, color.gamma_multiply(0.55), Stroke::new(1.0, color));
        }
    }
}

/// Our own marker (map_avatar_you_32): ringed dot.
pub fn draw_self(painter: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    painter.circle(c, r + 1.0, color, Stroke::new(1.5, Color32::WHITE));
}

/// LLWorldMapView::drawTrackingDot / drawTracking: the beacon in the frame,
/// or an arrow on the border pointing at it.
pub fn draw_tracking(painter: &egui::Painter, frame: Rect, at: Pos2, color: Color32, dz: f32, label: Option<&str>) {
    if frame.shrink(2.0).contains(at) {
        if dz.abs() <= HEIGHT_THRESHOLD {
            painter.circle_stroke(at, 6.0, Stroke::new(2.0, color));
            painter.circle_filled(at, 2.5, color);
        } else {
            // chevron pointing up (target above) or down
            let s = if dz > 0.0 { -1.0 } else { 1.0 };
            let pts = vec![
                pos2(at.x - 5.0, at.y - 2.5 * s),
                pos2(at.x, at.y + 2.5 * s),
                pos2(at.x + 5.0, at.y - 2.5 * s),
            ];
            painter.add(egui::Shape::line(pts, Stroke::new(3.0, color)));
        }
        if let Some(l) = label {
            text_shadow(painter, pos2(at.x, at.y + 9.0), egui::Align2::CENTER_TOP, l, 11.0, Color32::WHITE);
        }
        return;
    }
    // off frame: arrow on the border towards the target
    let c = frame.center();
    let d = at - c;
    if d.length() < 1.0 {
        return;
    }
    let inner = frame.shrink(9.0);
    let t = ((inner.width() * 0.5) / d.x.abs().max(1e-3)).min((inner.height() * 0.5) / d.y.abs().max(1e-3));
    let tip = c + d * t;
    let dir = d.normalized();
    let side = vec2(-dir.y, dir.x);
    let pts = [
        tip + dir * 7.0,
        tip - dir * 5.0 + side * 6.0,
        tip - dir * 2.0,
        tip - dir * 5.0 - side * 6.0,
    ];
    painter.add(egui::Shape::convex_polygon(pts[..3].to_vec(), color, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(vec![pts[0], pts[2], pts[3]], color, Stroke::NONE));
    if let Some(l) = label {
        let pos = (tip - dir * 14.0).clamp(frame.min + vec2(30.0, 8.0), frame.max - vec2(30.0, 18.0));
        text_shadow(painter, pos, egui::Align2::CENTER_CENTER, l, 11.0, Color32::WHITE);
    }
}

/// How an avatar shows on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Its dot; `ring` when it is selected.
    Dot { ring: bool },
    /// Selected and out of view: an arrow on the border.
    Border,
}

/// The mark of an avatar at `at` on a map of `frame` (dot radius `r`):
/// none out of view unless it is selected.
fn avatar_mark(frame: Rect, at: Pos2, r: f32, selected: bool) -> Option<Mark> {
    if frame.expand(r).contains(at) {
        Some(Mark::Dot { ring: selected })
    } else {
        selected.then_some(Mark::Border)
    }
}

/// The ring of a selected avatar (LLWorldMapView::drawTrackingDot at
/// relative z 0), in its own colour, around its dot and its above / below
/// cap (`draw_avatar`). It grows with the dot: the Legacy Viewer's
/// fixed-size ring vanishes into a dot of the same colour when the map is
/// zoomed in.
fn draw_selected(painter: &egui::Painter, c: Pos2, r: f32, color: Color32, dz: Option<f32>) {
    let capped = dz.is_some_and(|d| d.abs() > HEIGHT_THRESHOLD);
    let radius = if capped { r * 1.75 } else { r } + 3.0;
    painter.circle_stroke(c, radius, Stroke::new(3.5, Color32::from_black_alpha(160)));
    painter.circle_stroke(c, radius, Stroke::new(2.0, color));
}

/// White label with a drop shadow (map labels).
pub fn text_shadow(painter: &egui::Painter, pos: Pos2, align: egui::Align2, text: &str, size: f32, color: Color32) -> Rect {
    let font = egui::FontId::proportional(size);
    painter.text(pos + vec2(1.0, 1.0), align, text, font.clone(), Color32::from_black_alpha(200));
    painter.text(pos, align, text, font, color)
}

/// Cardinal letters on the map border (LLFloaterMap::draw, translated like
/// the floater_map_north… labels of floater_map.xml), `rot` = angle of east
/// (radians, counter-clockwise).
pub fn draw_directions(painter: &egui::Painter, rect: Rect, rot: f32) {
    draw_directions_avoiding(painter, rect, rot, 12.0, |_| false);
}

/// Move labels inwards along their bearing until they clear a map overlay.
pub(super) fn draw_directions_avoiding(painter: &egui::Painter, rect: Rect, rot: f32, font_size: f32, blocked: impl Fn(Rect) -> bool) {
    use aurora_i18n::tr;
    let font = egui::FontId::proportional(font_size);
    let pad = painter.layout_no_wrap(tr!("map-dir-n").into(), font.clone(), LETTERS).size().x * 0.5;
    let minor = 12.0 < 0.07 * rect.width().min(rect.height());
    let dirs: [(&str, f32, bool); 8] = [
        (tr!("map-dir-e"), 0.0, true),
        (tr!("map-dir-ne"), FRAC_PI_4, false),
        (tr!("map-dir-n"), FRAC_PI_2, true),
        (tr!("map-dir-nw"), 3.0 * FRAC_PI_4, false),
        (tr!("map-dir-w"), PI, true),
        (tr!("map-dir-sw"), 5.0 * FRAC_PI_4, false),
        (tr!("map-dir-s"), 3.0 * FRAC_PI_2, true),
        (tr!("map-dir-se"), 7.0 * FRAC_PI_4, false),
    ];
    let c = rect.center();
    for (label, a, major) in dirs {
        if !major && !minor {
            continue;
        }
        let g = painter.layout_no_wrap(label.into(), font.clone(), LETTERS);
        let half_w = rect.width() * 0.5 - g.size().x * 0.5 - pad;
        let half_h = rect.height() * 0.5 - g.size().y * 0.5 - pad;
        let ang = (a + rot).rem_euclid(TAU);
        let (s, co) = ang.sin_cos();
        // ray from the center to the shrunk border
        let tx = if co.abs() > 1e-4 { half_w / co.abs() } else { f32::MAX };
        let ty = if s.abs() > 1e-4 { half_h / s.abs() } else { f32::MAX };
        let t = tx.min(ty);
        let p = pos2(c.x + co * t, c.y - s * t);
        let fits = |p| !blocked(Rect::from_center_size(p, g.size()));
        let room = rect.shrink2(g.size() * 0.5);
        let position = if fits(p) {
            Some(p)
        } else {
            // A card can fill the ray towards the middle. First try the
            // narrow strips beside it, keeping the label near its bearing.
            [6.0, 12.0, 18.0]
                .into_iter()
                .find_map(|step| {
                    [vec2(0.0, step), vec2(0.0, -step), vec2(step, 0.0), vec2(-step, 0.0)]
                        .into_iter()
                        .map(|offset| (p + offset).clamp(room.min, room.max))
                        .find(|&at| fits(at))
                })
                .or_else(|| {
                    (1..=(t / 6.0) as usize)
                        .map(|step| p - vec2(co, -s) * (step as f32 * 6.0))
                        .find(|&at| fits(at))
                })
        };
        if let Some(position) = position {
            painter.galley(position - g.size() * 0.5, g, LETTERS);
        }
    }
}

impl MiniMap {
    /// The avatars to ring (LLNetMap::setSelected): the selection of the
    /// People window's list, given before each frame of its map; an empty
    /// one clears the rings.
    pub fn set_selected(&mut self, ids: impl IntoIterator<Item = Uuid>) {
        self.selected.clear();
        self.selected.extend(ids);
    }

    /// The floater (Ctrl+Shift+M).
    #[allow(clippy::too_many_arguments)]
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &World,
        tiles: &mut MapTiles,
        cam: &MapCamera,
        opts: &mut MapSettings,
        open: &mut bool,
    ) -> Vec<MiniMapAction> {
        let mut actions = Vec::new();
        if !*open {
            return actions;
        }
        let id = egui::Id::unique("minimap");
        super::sound_cues::floater_shown(ctx, id);
        // floater_map.xml: no header nor border, DkGray background at
        // FSMiniMapOpacity (0.66); dragged anywhere, resized by its corner
        let default = default_rect(super::layout::work_area(ctx));
        // its shadow lies under the whole map: it fades with the background
        let opacity = super::surface_opacity::minimap();
        let mut frame = super::widgets::overlay_frame(ctx, p);
        frame.shadow.color = frame.shadow.color.gamma_multiply(opacity / super::surface_opacity::MINIMAP);
        let frame = frame
            .fill(Color32::from_rgba_unmultiplied(
                p.panel.r(),
                p.panel.g(),
                p.panel.b(),
                (opacity * 255.0).round() as u8,
            ))
            .inner_margin(egui::Margin::same(2));
        // like the floaters, it keeps its corner when the viewer window
        // changes size and snaps to the other windows
        super::widgets::bare_window(
            ctx,
            p,
            "minimap",
            aurora_i18n::tr!("common-mini-map"),
            frame,
            default,
            vec2(64.0, 64.0),
            opts.mini_locked,
            true,
            |ui| {
                // The Legacy Viewer closes the frontmost visible floater, including
                // LLFloaterMap in mouselook. A map hidden with the UI is kept open.
                if super::close_key::take(ctx, id) {
                    *open = false;
                    return;
                }
                super::close_key::shown(ctx, id);
                let size = ui.available_size().max(vec2(60.0, 60.0));
                actions = self.draw(ui, p, world, tiles, cam, opts, size, true);
            },
        );
        if actions.iter().any(|a| matches!(a, MiniMapAction::Close)) {
            *open = false;
        }
        actions
    }

    /// Draw the map in `size` (`interactive`: wheel, drag, menus).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        tiles: &mut MapTiles,
        cam: &MapCamera,
        opts: &mut MapSettings,
        size: Vec2,
        interactive: bool,
    ) -> Vec<MiniMapAction> {
        let mut actions = Vec::new();
        // FIRE-32339: a plain drag moves the floater, Shift + drag pans the
        // map; a locked floater does not move, so any drag pans it
        if !opts.tactical.enabled || !opts.tactical.available() {
            opts.tactical.stop_editing();
        }
        let drawing = interactive && opts.tactical.session.draw.is_some();
        let editing = interactive && opts.tactical.session.editing && !drawing && !ui.input(|i| i.modifiers.shift);
        let pan_drag = !drawing && !editing && (ui.input(|i| i.modifiers.shift) || opts.mini_locked);
        let sense = if !interactive {
            Sense::hover()
        } else if editing || drawing || pan_drag || self.dragging {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        let painter = ui.painter_at(rect);
        let now = Instant::now();
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        opts.mini_scale = opts.mini_scale.clamp(MAP_SCALE_MIN, MAP_SCALE_MAX);

        // --- input: wheel zoom, drag pan, auto-center ---
        if interactive && resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let old = opts.mini_scale;
                let clicks = -scroll / 50.0;
                opts.mini_scale = (old * MAP_SCALE_ZOOM_FACTOR.powf(-clicks)).clamp(MAP_SCALE_MIN, MAP_SCALE_MAX);
                // keep the pan on the same spot; zoom around the pointer
                // when the map does not re-center itself
                self.pan *= opts.mini_scale / old;
                if (!opts.mini_auto_center || (opts.tactical.available() && opts.tactical.fixed_center))
                    && let Some(m) = resp.hover_pos()
                {
                    let off = m - rect.center();
                    self.pan -= off * (opts.mini_scale / old) - off;
                }
            }
        }
        self.dragging = interactive && !drawing && !editing && resp.dragged();
        if interactive && resp.hovered() && pan_drag {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if self.dragging {
            self.pan += resp.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if !(opts.tactical.available() && opts.tactical.fixed_center) && (opts.mini_auto_center || self.recenter) {
            // LLNetMap::draw: pan = lerp(pan, 0, 1 - 2^(-dt / 0.1))
            let k = 1.0 - (-dt / 0.1f32).exp2();
            self.pan *= 1.0 - k;
            if self.pan.x.abs() < 0.5 && self.pan.y.abs() < 0.5 {
                self.pan = Vec2::ZERO;
                self.recenter = false;
            }
        }

        let scale = opts.mini_scale;
        let ppm = scale / 256.0;
        let rot = if opts.tactical.available() {
            if opts.tactical.rotate_avatar {
                FRAC_PI_2 - world.agent.yaw
            } else {
                0.0
            }
        } else if opts.mini_rotate {
            cam.dir.x.atan2(cam.dir.y)
        } else {
            0.0
        };
        let camera = to_global(world, cam.pos);
        if opts.tactical.available() && opts.tactical.fixed_center {
            if self.recenter {
                self.fixed_origin = Some(to_global(world, world.agent.position));
                self.pan = Vec2::ZERO;
                self.recenter = false;
            }
            let origin = *self.fixed_origin.get_or_insert(camera);
            let frame = View::new(rect.center(), origin, ppm, rot);
            self.fixed_origin = Some(frame.to_global(rect.center() - self.pan));
            self.pan = Vec2::ZERO;
        } else {
            self.fixed_origin = None;
        }
        let view = View::new(rect.center() + self.pan, self.fixed_origin.unwrap_or(camera), ppm, rot);

        // --- region tiles (the floater's background shows elsewhere) ---
        let main = world.main_region;
        let mut regions: Vec<_> = world.regions.values().collect();
        regions.sort_by_key(|r| Some(r.handle) == main);
        for r in regions {
            let (ox, oy) = aurora_net::handle_to_origin(r.handle);
            let (w, h) = (r.heightmap.size_x.max(256), r.heightmap.size_y.max(256));
            let tint = if Some(r.handle) == main {
                Color32::WHITE
            } else {
                Color32::from_gray(204)
            };
            let corners = |x0: f64, y0: f64, sx: f64, sy: f64| {
                [
                    view.to_screen(x0, y0 + sy),
                    view.to_screen(x0 + sx, y0 + sy),
                    view.to_screen(x0 + sx, y0),
                    view.to_screen(x0, y0),
                ]
            };
            let bounds = Rect::from_points(&corners(ox as f64, oy as f64, w as f64, h as f64));
            if !bounds.intersects(rect) {
                continue;
            }
            let mut all = true;
            let mut ready = Vec::new();
            for ty in 0..h / 256 {
                for tx in 0..w / 256 {
                    let (gx, gy) = (ox / 256 + tx, oy / 256 + ty);
                    match tiles.get(1, gx, gy, true) {
                        Ok(t) => ready.push((t, gx, gy)),
                        Err(_) => all = false,
                    }
                }
            }
            if !all && let Some(t) = self.local_terrain(ui.ctx(), world, r, now) {
                textured_quad(&painter, t, corners(ox as f64, oy as f64, w as f64, h as f64), tint);
            }
            for (t, gx, gy) in ready {
                textured_quad(&painter, t.id(), corners(gx as f64 * 256.0, gy as f64 * 256.0, 256.0, 256.0), tint);
            }
        }

        // --- objects and parcel lines (CPU rasters, drawn rotated) ---
        let diag = rect.width().hypot(rect.height());
        let img = ((diag * 0.5).max(1.0).log2().ceil().exp2() as usize).clamp(64, 512);
        let cam_g = view.to_global(rect.center());
        if opts.mini_objects {
            let stale = self
                .objects
                .as_ref()
                .is_none_or(|r| r.scale != scale || r.size != img || now.duration_since(r.built) >= OBJECTS_REFRESH);
            if stale {
                let tpm = img as f32 / (diag / ppm);
                let ci = rasterize_objects(world, cam_g, img, tpm, opts);
                self.objects = Some(store_raster(
                    ui.ctx(),
                    self.objects.take(),
                    "minimap-objects",
                    ci,
                    cam_g,
                    tpm,
                    img,
                    scale,
                    0,
                ));
            }
            if let Some(r) = &self.objects {
                draw_raster(&painter, &view, r);
            }
        } else {
            self.objects = None;
        }
        if opts.mini_property_lines {
            let overlay_gen = world.map.overlay_generation;
            let stale = self.parcels.as_ref().is_none_or(|r| {
                r.scale != scale
                    || r.size != img
                    || r.generation != overlay_gen
                    || (r.center.0 - cam_g.0).hypot(r.center.1 - cam_g.1) > PARCEL_RECENTER_M
            });
            if stale {
                let tpm = img as f32 / (diag / ppm);
                let ci = rasterize_parcels(world, cam_g, img, tpm, opts.mini_for_sale, opts.mini_collision);
                self.parcels = Some(store_raster(
                    ui.ctx(),
                    self.parcels.take(),
                    "minimap-parcels",
                    ci,
                    cam_g,
                    tpm,
                    img,
                    scale,
                    overlay_gen,
                ));
            }
            if let Some(r) = &self.parcels {
                draw_raster(&painter, &view, r);
            }
        } else {
            self.parcels = None;
        }

        // --- avatars ---
        let dot_r = (DOT_SCALE * ppm).max(MIN_DOT_RADIUS)
            * if opts.tactical.available() && opts.tactical.dots_enabled {
                opts.tactical.dot_scale.clamp(0.5, 3.0)
            } else {
                1.0
            };
        let pointer = resp.hover_pos();
        let k = super::colors::get();
        let mut closest: Option<(f32, Uuid, Vec3, bool)> = None;
        let mut under: Vec<Uuid> = Vec::new();
        // Allies (Combat > Allies): their own colour, under a colour picked for one resident.
        let allies = &opts.tactical.allies;
        let ally_ids = if opts.tactical.available() && allies.minimap {
            allies.resolve(world, &opts.tactical.recipients)
        } else {
            Default::default()
        };
        // The group titles worn around, for the colours given to a group.
        let titles: std::collections::HashMap<Uuid, String> =
            if opts.tactical.available() && opts.tactical.dots_enabled && !opts.tactical.title_colors.is_empty() {
                world
                    .objects
                    .avatars()
                    .filter_map(|(_, o)| o.group_title().map(|t| (o.full_id, t)))
                    .collect()
            } else {
                Default::default()
            };
        for (id, pos, known) in avatars(world) {
            let g = to_global(world, pos);
            let sp = view.to_screen(g.0, g.1);
            // the avatars selected in People › Near you (LLNetMap::draw,
            // indra/newview/llnetmap.cpp, fed by FSPanelRadar::onRadarListCommitted,
            // fspanelradar.cpp): a ring in view, an arrow on the border out of
            // it. Deliberate differences: every selected avatar is ringed, as
            // LLPanelPeople::onAvatarListCommitted (llpanelpeople.cpp) did,
            // where the Legacy Viewer rings only the first selected row
            // (getSelectedValue); the rings go when the selection is cleared
            // (the Legacy Viewer keeps the last one); out of view, the
            // beacon's arrow instead of drawTrackingCircle's arc
            let Some(mark) = avatar_mark(rect, sp, dot_r, self.selected.contains(&id)) else {
                continue;
            };
            let col = avatar_color(world, &id);
            // unknown height: shown above while the camera is under 1020 m
            let dz = if known {
                Some(pos.z - cam.pos.z)
            } else if cam.pos.z < COARSE_MAX_Z {
                Some(f32::MAX)
            } else {
                None
            };
            let col = opts
                .tactical
                .group_colors
                .iter()
                .filter(|_| opts.tactical.available() && opts.tactical.dots_enabled)
                .find_map(|(group, color)| {
                    world
                        .group_data
                        .get(group)
                        .filter(|g| g.members.contains_key(&id))
                        .map(|_| crate::combat::tactical::color(*color))
                })
                .unwrap_or(col);
            let col = titles
                .get(&id)
                .and_then(|title| opts.tactical.title_color(title))
                .map(crate::combat::tactical::color)
                .unwrap_or(col);
            let is_ally = ally_ids.contains(&id);
            let col = if is_ally {
                crate::combat::tactical::color(allies.color)
            } else {
                col
            };
            let col = opts
                .tactical
                .player_colors
                .get(&id)
                .filter(|_| opts.tactical.available() && opts.tactical.dots_enabled)
                .map(|c| crate::combat::tactical::color(*c))
                .unwrap_or(col);
            match mark {
                Mark::Border => {
                    draw_tracking(&painter, rect, sp, col, 0.0, None);
                    continue;
                }
                Mark::Dot { ring } => {
                    if opts.tactical.available() && opts.tactical.dots_enabled && opts.tactical.outline_width > 0.0 {
                        painter.circle_filled(
                            sp,
                            dot_r + opts.tactical.outline_width.clamp(0.0, 4.0),
                            crate::combat::tactical::color(opts.tactical.outline),
                        );
                    }
                    draw_avatar(&painter, sp, dot_r, col, dz);
                    if is_ally && allies.ring {
                        painter.circle_stroke(sp, dot_r + 3.0, Stroke::new(1.5, col));
                    }
                    if ring {
                        draw_selected(&painter, sp, dot_r, col, dz);
                    }
                }
            }
            if let Some(m) = pointer {
                let d = sp.distance(m);
                if d < dot_r * PICK_SCALE {
                    under.push(id);
                    if closest.as_ref().is_none_or(|c| d < c.0) {
                        closest = Some((d, id, pos, known));
                    }
                }
            }
        }

        // --- tracking ---
        opts.tactical.prune();
        opts.tactical.map(&painter, &view, world);
        if let Some(t) = &world.map.track {
            let sp = view.to_screen(t.x, t.y);
            draw_tracking(&painter, rect, sp, TRACK_COLOR, t.z - cam.pos.z, None);
        }

        // --- self ---
        let me = world.agent.position;
        let gme = to_global(world, me);
        draw_self(&painter, view.to_screen(gme.0, gme.1), dot_r, super::colors::c(k.map_me));

        // --- chat rings: the region's whisper, say and shout ranges (10,
        // 20 and 100 m unless an OpenSim region says otherwise) ---
        if k.map_ranges {
            let c = view.to_screen(gme.0, gme.1);
            let ranges = crate::world::radar::chat_ranges();
            for (on, r, col) in [
                (k.map_whisper_on, ranges.whisper, k.map_whisper),
                (k.map_say_on, ranges.say, k.map_say),
                (k.map_shout_on, ranges.shout, k.map_shout),
            ] {
                if on {
                    painter.circle_stroke(c, r * ppm - 1.0, Stroke::new(2.0, super::colors::c(col)));
                }
            }
        }

        // --- pick disk ---
        if interactive && let Some(m) = pointer {
            painter.circle_filled(m, dot_r * PICK_SCALE, FRUSTUM);
        }

        // --- camera cone: points up when rotating, else along the camera ---
        let hfov = cam.hfov.clamp(0.1, PI * 0.95);
        let radius = cam.far * ppm;
        let heading = cam.dir.y.atan2(cam.dir.x) + rot;
        let steps = ((hfov * 40.0 / TAU).round() as usize).max(1);
        let apex = view.to_screen(camera.0, camera.1);
        let mut pts = vec![apex];
        for i in 0..=steps {
            let a = heading - hfov * 0.5 + hfov * i as f32 / steps as f32;
            pts.push(pos2(apex.x + a.cos() * radius, apex.y - a.sin() * radius));
        }
        // a fan of triangles (the sector is convex only up to 180°)
        for w in pts[1..].windows(2) {
            painter.add(egui::Shape::convex_polygon(vec![apex, w[0], w[1]], FRUSTUM, Stroke::NONE));
        }

        draw_directions(&painter, rect, rot);

        if !interactive {
            return actions;
        }

        // Drawing claims its primary clicks and drags before teleport/window gestures.
        if drawing {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            text_shadow(
                &painter,
                rect.left_top() + vec2(8.0, 8.0),
                egui::Align2::LEFT_TOP,
                aurora_i18n::tr!("tactical-draw-help"),
                12.0,
                p.ink,
            );
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                opts.tactical.session.draw = None;
                opts.tactical.session.drawing_start = None;
            } else if let Some(pointer) = resp.hover_pos() {
                let (x, y) = view.to_global(pointer);
                let point = [x, y, world.agent.position.z as f64];
                if let (Some(start), Some(shape)) = (opts.tactical.session.drawing_start, opts.tactical.session.draw)
                    && let Some(preview) = crate::combat::tactical::Marker::drawn(shape, start, point, opts.tactical.colors[2])
                {
                    opts.tactical.paint_map(&painter, &view, &preview);
                }
                if resp.clicked_by(egui::PointerButton::Primary) {
                    if let Some(start) = opts.tactical.session.drawing_start {
                        if let Some(shape) = opts.tactical.session.draw
                            && let Some(marker) = crate::combat::tactical::Marker::drawn(shape, start, point, opts.tactical.colors[2])
                            && opts.tactical.markers.len() < 256
                        {
                            opts.tactical.sync_history();
                            let before = opts.tactical.snapshot();
                            opts.tactical.markers.push(marker);
                            opts.tactical.push_undo(before);
                            opts.tactical.session.draw = None;
                            opts.tactical.session.drawing_start = None;
                        }
                    } else {
                        opts.tactical.session.drawing_start = Some(point);
                    }
                }
            }
            return actions;
        }

        if editing {
            let cfg = &mut opts.tactical;
            cfg.sync_history();
            let (shift, command) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cfg.cancel_gesture();
                cfg.session.editing = false;
                return actions;
            }
            let can_edit = |cfg: &crate::combat::tactical::Settings, m: &crate::combat::tactical::Marker| cfg.shown(m) && !cfg.frozen(m);
            if resp.hovered() && cfg.session.edit_drag.is_none() {
                let pressed = |key| ui.input(|i| i.key_pressed(key));
                if command && pressed(egui::Key::Z) && !shift {
                    cfg.undo();
                } else if command && (pressed(egui::Key::Y) || (shift && pressed(egui::Key::Z))) {
                    cfg.redo();
                } else if pressed(egui::Key::Delete) && cfg.markers.iter().any(|m| m.selected && can_edit(cfg, m)) {
                    let before = cfg.snapshot();
                    let keep: Vec<_> = cfg.markers.iter().filter(|m| !(m.selected && can_edit(cfg, m))).cloned().collect();
                    cfg.markers = keep;
                    cfg.push_undo(before);
                }
            }
            let press = (resp.drag_started_by(egui::PointerButton::Primary)
                || resp.clicked_by(egui::PointerButton::Primary)
                || resp.secondary_clicked())
            .then(|| ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()))
            .flatten();
            if let Some(at) = press {
                let primary = !resp.secondary_clicked();
                // a handle of the only selected marker, else a marker, else a miss
                let single = cfg.markers.iter().filter(|m| m.selected).count() == 1;
                let handle = cfg.markers.iter().find(|m| m.selected && single && can_edit(cfg, m)).and_then(|m| {
                    crate::ui::combat_annotate::handle_at(&view, m, at)
                        .filter(|h| !matches!(h, crate::ui::combat_annotate::Handle::Edge(_)))
                        .map(|h| (h, m.clone()))
                });
                if let Some((handle, original)) = handle.filter(|_| primary) {
                    cfg.session.edit_drag = Some(crate::combat::tactical::EditGesture::Handle {
                        handle,
                        original,
                        before: cfg.snapshot(),
                    });
                } else {
                    let hit = crate::ui::combat_annotate::pick(&view, cfg.markers.iter().filter(|m| can_edit(cfg, m)), at);
                    match hit {
                        Some(id) => {
                            let was = cfg.markers.iter().any(|m| m.id == id && m.selected);
                            if shift && primary {
                                if let Some(m) = cfg.markers.iter_mut().find(|m| m.id == id) {
                                    m.selected = !was;
                                }
                            } else if !was {
                                for m in &mut cfg.markers {
                                    m.selected = m.id == id;
                                }
                            }
                            let (x, y) = view.to_global(at);
                            let originals: Vec<_> = cfg.markers.iter().filter(|m| m.selected && can_edit(cfg, m)).cloned().collect();
                            if primary && !originals.is_empty() {
                                cfg.session.edit_drag = Some(crate::combat::tactical::EditGesture::Move {
                                    start: [x, y],
                                    originals,
                                    before: cfg.snapshot(),
                                });
                            }
                        }
                        None if primary && !shift => {
                            for m in &mut cfg.markers {
                                m.selected = false;
                            }
                        }
                        None => {}
                    }
                }
                if resp.double_clicked_by(egui::PointerButton::Primary)
                    && crate::ui::combat_annotate::pick(&view, cfg.markers.iter().filter(|m| can_edit(cfg, m)), at).is_some()
                {
                    cfg.session.edit_drag = None;
                    actions.push(MiniMapAction::OpenMarkerEditor);
                }
            }
            if resp.dragged_by(egui::PointerButton::Primary)
                && let Some(pointer) = resp.interact_pointer_pos()
            {
                let (x, y) = view.to_global(pointer);
                match cfg.session.edit_drag.clone() {
                    Some(crate::combat::tactical::EditGesture::Move { start, originals, .. }) => {
                        for original in &originals {
                            if let Some(m) = cfg.markers.iter_mut().find(|m| m.id == original.id) {
                                *m = original.clone();
                                crate::ui::combat_annotate::translate(m, x - start[0], y - start[1]);
                            }
                        }
                    }
                    Some(crate::combat::tactical::EditGesture::Handle { handle, original, .. }) => {
                        if let Some(m) = cfg.markers.iter_mut().find(|m| m.id == original.id) {
                            crate::ui::combat_annotate::drag_handle(m, &original, handle, [x, y], shift, shift);
                        }
                    }
                    None => {}
                }
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary)
                || (cfg.session.edit_drag.is_some() && resp.clicked_by(egui::PointerButton::Primary))
            {
                if let Some(gesture) = cfg.session.edit_drag.take() {
                    let before = gesture.before().clone();
                    if before.markers != cfg.markers {
                        cfg.push_undo(before);
                    }
                }
                cfg.save_set();
            }
            // the selection: a frame around each, handles on the only one
            for marker in cfg.markers.iter().filter(|m| m.selected) {
                if let Some((lo, hi)) = crate::ui::combat_annotate::bounds(marker) {
                    let r = Rect::from_two_pos(view.to_screen(lo[0], lo[1]), view.to_screen(hi[0], hi[1])).expand(8.0);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, p.violet_light), egui::StrokeKind::Outside);
                }
            }
            if let [marker] = cfg.markers.iter().filter(|m| m.selected).collect::<Vec<_>>().as_slice() {
                for (handle, at) in crate::ui::combat_annotate::handles(&view, marker) {
                    if matches!(handle, crate::ui::combat_annotate::Handle::Edge(_)) {
                        continue;
                    }
                    let r = Rect::from_center_size(at, vec2(8.0, 8.0));
                    painter.rect_filled(r, 0.0, p.ink);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.5, p.violet), egui::StrokeKind::Outside);
                }
            }
            let z = world.agent.position.z as f64;
            let (hx, hy) = resp.hover_pos().map_or((0.0, 0.0), |at| view.to_global(at));
            menu::context_menu(&resp, p, |ui| {
                let mut open_editor = false;
                let mut duplicate = false;
                let mut delete = false;
                if let Some(marker) = cfg.markers.iter_mut().find(|m| m.selected) {
                    ui.add(
                        egui::TextEdit::singleline(&mut marker.name)
                            .char_limit(128)
                            .hint_text(aurora_i18n::tr!("combat-editor-name-hint")),
                    );
                    crate::ui::widgets::color_button(ui, p, "marker-edit-color", &mut marker.color, true);
                    duplicate = menu::item(ui, p, "copy-filled", aurora_i18n::tr!("combat-editor-duplicate"));
                    delete = menu::item(ui, p, "trash-filled", aurora_i18n::tr!("tactical-remove"));
                } else {
                    if menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("combat-minimap-add-pin")) {
                        cfg.place_marker(crate::combat::tactical::Shape::Pin, [hx, hy, z]);
                    }
                    if menu::item(ui, p, "circle-filled", aurora_i18n::tr!("combat-minimap-add-point")) {
                        cfg.place_marker(crate::combat::tactical::Shape::Point, [hx, hy, z]);
                    }
                }
                open_editor |= menu::item(ui, p, "pencil-filled", aurora_i18n::tr!("combat-editor-open"));
                menu::toggle(ui, p, "edit", aurora_i18n::tr!("tactical-edit"), &mut cfg.session.editing);
                if duplicate {
                    let before = cfg.snapshot();
                    let copies: Vec<_> = cfg.markers.iter().filter(|m| m.selected).cloned().collect();
                    for m in &mut cfg.markers {
                        m.selected = false;
                    }
                    for mut m in copies {
                        if cfg.markers.len() >= 256 {
                            break;
                        }
                        m.id = Uuid::new_v4();
                        m.selected = true;
                        crate::ui::combat_annotate::translate(&mut m, 4.0, -4.0);
                        cfg.markers.push(m);
                    }
                    cfg.push_undo(before);
                }
                if delete {
                    let before = cfg.snapshot();
                    cfg.markers.retain(|m| !m.selected);
                    cfg.push_undo(before);
                }
                if open_editor {
                    actions.push(MiniMapAction::OpenMarkerEditor);
                }
            });
            return actions;
        }

        // --- tooltip ---
        if let Some((_, id, pos, known)) = closest.filter(|_| resp.hovered() && !resp.dragged()) {
            let d = if known {
                pos.distance(me)
            } else {
                pos.truncate().distance(me.truncate())
            };
            let name = avatar_name(world, &id, opts.mini_avatar_name_format);
            resp.clone().on_hover_text_at_pointer(aurora_i18n::tr!(
                "status-name-distance-d-m",
                name = name.to_string(),
                d = aurora_i18n::number_text(&format!("{:.2}", d))
            ));
        } else if let Some(m) = pointer.filter(|_| resp.hovered() && !resp.dragged()) {
            let g = view.to_global(m);
            let mut lines = Vec::new();
            let name = world
                .regions
                .values()
                .find(|r| {
                    let (ox, oy) = aurora_net::handle_to_origin(r.handle);
                    g.0 >= ox as f64 && g.1 >= oy as f64 && g.0 < (ox + r.heightmap.size_x) as f64 && g.1 < (oy + r.heightmap.size_y) as f64
                })
                .map(|r| r.name.clone())
                .or_else(|| world.map.sim_at_global(g.0, g.1).map(|(_, s)| s.name.clone()));
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                let n = if world.rlva.has("showloc") {
                    aurora_i18n::tr!("rlva-hidden-region").to_owned()
                } else {
                    n
                };
                lines.push(aurora_i18n::tr!("ui-minimap-region", n = n.to_string()));
            }
            match opts.mini_double_click {
                1 => lines.push(aurora_i18n::tr!("ui-minimap-double-click-to-open-the-map").into()),
                2 => lines.push(aurora_i18n::tr!("ui-minimap-double-click-to-teleport").into()),
                _ => {}
            }
            if !lines.is_empty() {
                resp.clone().on_hover_text_at_pointer(lines.join("\n"));
            }
        }

        // --- double click (FSNetMapDoubleClickAction) ---
        if resp.double_clicked()
            && let Some(m) = resp.interact_pointer_pos()
        {
            let (x, y) = view.to_global(m);
            let z = to_global_z(world, x, y);
            match opts.mini_double_click {
                1 => {
                    if world.map.track.is_none() {
                        actions.push(MiniMapAction::Track { x, y, z });
                    }
                    actions.push(MiniMapAction::OpenWorldMap);
                }
                2 => actions.push(MiniMapAction::Teleport { x, y, z }),
                _ => {}
            }
        }

        // --- context menu (menu_mini_map.xml) ---
        if resp.secondary_clicked()
            && let Some(m) = resp.interact_pointer_pos()
        {
            self.popup = Some((view.to_global(m), under.clone()));
        }
        menu::context_menu(&resp, p, |ui| {
            let Some(((px, py), mut avs)) = self.popup.clone() else {
                ui.close();
                return;
            };
            // Recheck the picked avatars while their menu is open: they can leave.
            avs.retain(|id| on_map(world, id));
            // LLNetMap::handleRightMouseDown greys identity actions for everyone
            // under @shownames, including its exceptions.
            let can_show_names = !world.rlva.has("shownames") && avs.iter().all(|id| names_allowed(world, id));
            // Combat: everything the feature adds, together and first
            if opts.tactical.available() {
                let at = [px, py, world.agent.position.z as f64];
                if opts.tactical.enabled {
                    if menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("combat-minimap-add-pin")) {
                        opts.tactical.place_marker(crate::combat::tactical::Shape::Pin, at);
                    }
                    if menu::item(ui, p, "circle-filled", aurora_i18n::tr!("combat-minimap-add-point")) {
                        opts.tactical.place_marker(crate::combat::tactical::Shape::Point, at);
                    }
                }
                if opts.tactical.pings_enabled {
                    menu::submenu(ui, p, "flag-filled", aurora_i18n::tr!("combat-menu-ping"), true, |ui| {
                        for kind in 0..4 {
                            let icon = opts.tactical.icons[kind].clone();
                            if menu::item(ui, p, &icon, crate::combat::tactical::kind_name(kind)) {
                                opts.tactical.ping(at, kind);
                            }
                        }
                    });
                }
                if opts.tactical.enabled {
                    menu::submenu(ui, p, "pencil-filled", aurora_i18n::tr!("combat-menu-draw"), true, |ui| {
                        for shape in [crate::combat::tactical::Shape::Rectangle, crate::combat::tactical::Shape::Line] {
                            if menu::item(ui, p, crate::ui::combat_editor::shape_icon(shape), shape.label()) {
                                opts.tactical.session.draw = Some(shape);
                                opts.tactical.session.drawing_start = None;
                            }
                        }
                    });
                    menu::toggle(
                        ui,
                        p,
                        "pointer-filled",
                        aurora_i18n::tr!("tactical-edit"),
                        &mut opts.tactical.session.editing,
                    );
                    if menu::item(ui, p, "pencil-filled", aurora_i18n::tr!("combat-editor-open")) {
                        actions.push(MiniMapAction::OpenMarkerEditor);
                    }
                }
                let fixed = menu::toggle(
                    ui,
                    p,
                    "focus-centered",
                    aurora_i18n::tr!("tactical-fixed-center"),
                    &mut opts.tactical.fixed_center,
                );
                let rotate = menu::toggle(
                    ui,
                    p,
                    "compass-filled",
                    aurora_i18n::tr!("tactical-rotate-avatar"),
                    &mut opts.tactical.rotate_avatar,
                );
                if fixed || rotate {
                    opts.tactical.mark_unsaved();
                }
                menu::separator(ui, p);
            }
            if let Some(&first) = avs.first() {
                if avs.len() == 1 {
                    if menu::item_if(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile"), can_show_names) {
                        actions.push(MiniMapAction::Profile(first));
                    }
                } else {
                    // "View profile ▸" lists the avatars under the pointer
                    menu::submenu(
                        ui,
                        p,
                        "user-filled",
                        aurora_i18n::tr!("common-view-profile"),
                        can_show_names,
                        |ui| {
                            for id in &avs {
                                if menu::item(ui, p, "user-filled", &avatar_name(world, id, opts.mini_avatar_name_format)) {
                                    actions.push(MiniMapAction::Profile(*id));
                                }
                            }
                        },
                    );
                }
                menu::todo(ui, p, "users-group", aurora_i18n::tr!("common-add-to-contact-set"));
                if menu::item(ui, p, "zoom-in-filled", aurora_i18n::tr!("common-zoom-2")) {
                    context::request(ui.ctx(), CtxAction::ZoomAvatar(first));
                }
                menu::todo(ui, p, "eye-filled", aurora_i18n::tr!("common-look-toward-avatar"));
                // Mark ▸ (Minimap.Mark): the avatars under the pointer
                super::avatar_marks::submenu(ui, p, world, &avs, AvatarList::MiniMap);
                // "More…": the radar menu of the nearest avatar
                menu::submenu(ui, p, "dots-filled", aurora_i18n::tr!("ui-minimap-more"), can_show_names, |ui| {
                    context::avatar_list_menu(ui, p, world, first, AvatarList::MiniMap)
                });
                menu::separator(ui, p);
            }
            if menu::item(ui, p, "current-location-filled", aurora_i18n::tr!("common-follow")) {
                actions.push(MiniMapAction::Track {
                    x: px,
                    y: py,
                    z: to_global_z(world, px, py),
                });
            }
            if menu::item_if(
                ui,
                p,
                "circle-x-filled",
                aurora_i18n::tr!("ui-minimap-stop-following"),
                world.map.track.is_some(),
            ) {
                actions.push(MiniMapAction::StopTracking);
            }
            menu::separator(ui, p);
            menu::submenu(ui, p, "zoom-filled", aurora_i18n::tr!("common-zoom"), true, |ui| {
                for (label, s) in [
                    (aurora_i18n::tr!("ui-minimap-very-close"), MAP_SCALE_VERY_CLOSE),
                    (aurora_i18n::tr!("ui-minimap-near"), MAP_SCALE_CLOSE),
                    (aurora_i18n::tr!("ui-minimap-medium"), MAP_SCALE_MEDIUM),
                    (aurora_i18n::tr!("ui-minimap-far"), MAP_SCALE_FAR),
                ] {
                    if menu::check(ui, p, "zoom-filled", label, opts.mini_scale == s, true) {
                        self.pan *= s / opts.mini_scale;
                        opts.mini_scale = s;
                    }
                }
            });
            menu::submenu(ui, p, "eye-filled", aurora_i18n::tr!("common-show"), true, |ui| {
                menu::toggle(ui, p, "box", aurora_i18n::tr!("common-objects"), &mut opts.mini_objects);
                menu::toggle(
                    ui,
                    p,
                    "box",
                    aurora_i18n::tr!("ui-minimap-physical-objects"),
                    &mut opts.mini_physical,
                );
                menu::toggle(
                    ui,
                    p,
                    "code",
                    aurora_i18n::tr!("ui-minimap-scripted-objects"),
                    &mut opts.mini_scripted,
                );
                menu::toggle(
                    ui,
                    p,
                    "hourglass-filled",
                    aurora_i18n::tr!("ui-minimap-temporary-objects"),
                    &mut opts.mini_temp_on_rez,
                );
                menu::separator(ui, p);
                menu::toggle(
                    ui,
                    p,
                    "layout-grid-filled",
                    aurora_i18n::tr!("ui-minimap-land-boundaries"),
                    &mut opts.mini_property_lines,
                );
                menu::toggle(
                    ui,
                    p,
                    "tag-filled",
                    aurora_i18n::tr!("common-land-for-sale"),
                    &mut opts.mini_for_sale,
                );
                menu::toggle(
                    ui,
                    p,
                    "forbid-filled",
                    aurora_i18n::tr!("ui-minimap-banned-parcels"),
                    &mut opts.mini_collision,
                );
            });
            menu::submenu(ui, p, "id-filled", aurora_i18n::tr!("radar-opt-name-format"), true, |ui| {
                for (label, icon, choice) in [
                    (aurora_i18n::tr!("radar-name-display"), "user-filled", MiniAvatarNameFormat::Display),
                    (aurora_i18n::tr!("radar-name-user"), "at", MiniAvatarNameFormat::Legacy),
                    (
                        aurora_i18n::tr!("radar-name-display-user"),
                        "id-filled",
                        MiniAvatarNameFormat::DisplayAndLegacy,
                    ),
                    (
                        aurora_i18n::tr!("radar-name-user-display"),
                        "user-square",
                        MiniAvatarNameFormat::LegacyAndDisplay,
                    ),
                ] {
                    if menu::check(ui, p, icon, label, opts.mini_avatar_name_format == choice, true) {
                        opts.mini_avatar_name_format = choice;
                    }
                }
            });
            if menu::check(
                ui,
                p,
                "compass-filled",
                aurora_i18n::tr!("ui-minimap-north-up"),
                if opts.tactical.available() {
                    !opts.tactical.rotate_avatar
                } else {
                    !opts.mini_rotate
                },
                true,
            ) {
                opts.mini_rotate = false;
                if opts.tactical.available() && opts.tactical.rotate_avatar {
                    opts.tactical.rotate_avatar = false;
                    opts.tactical.mark_unsaved();
                }
            }
            if menu::check(
                ui,
                p,
                "camera-filled",
                aurora_i18n::tr!("ui-minimap-camera-up"),
                opts.mini_rotate && !opts.tactical.available(),
                !opts.tactical.available(),
            ) {
                opts.mini_rotate = true;
            }
            if menu::check(
                ui,
                p,
                "focus-centered",
                aurora_i18n::tr!("ui-minimap-auto-centering"),
                opts.mini_auto_center,
                true,
            ) {
                opts.mini_auto_center = !opts.mini_auto_center;
            }
            if menu::item_if(
                ui,
                p,
                "arrows-minimize",
                aurora_i18n::tr!("ui-minimap-center-map"),
                opts.tactical.fixed_center || (!opts.mini_auto_center && self.pan != Vec2::ZERO),
            ) {
                self.recenter = true;
            }
            if menu::check(
                ui,
                p,
                "lock-filled",
                aurora_i18n::tr!("ui-minimap-lock-position"),
                opts.mini_locked,
                true,
            ) {
                opts.mini_locked = !opts.mini_locked;
            }
            menu::submenu(ui, p, "messages-filled", aurora_i18n::tr!("ui-minimap-chat-range"), true, |ui| {
                let mut k = super::colors::get();
                let before = k;
                menu::toggle(
                    ui,
                    p,
                    "messages-filled",
                    aurora_i18n::tr!("ui-minimap-show-chat-ranges"),
                    &mut k.map_ranges,
                );
                menu::separator(ui, p);
                let ranges = k.map_ranges;
                let rings = [
                    (aurora_i18n::tr!("ui-minimap-show-whisper-range-10-m"), &mut k.map_whisper_on),
                    (aurora_i18n::tr!("ui-minimap-show-normal-chat-range-20-m"), &mut k.map_say_on),
                    (aurora_i18n::tr!("ui-minimap-show-shout-range-100-m"), &mut k.map_shout_on),
                ];
                for (label, on) in rings {
                    if ranges {
                        menu::toggle(ui, p, "message-filled", label, on);
                    } else {
                        menu::item_if(ui, p, "message-filled", label, false);
                    }
                }
                if k != before {
                    super::colors::set(&k);
                    actions.push(MiniMapAction::Colors(k));
                }
            });
            // Aurora: what a double click does
            menu::submenu(ui, p, "mouse-filled", aurora_i18n::tr!("ui-minimap-double-click"), true, |ui| {
                for (v, icon, label) in [
                    (0u8, "circle-x-filled", aurora_i18n::tr!("ui-minimap-do-nothing")),
                    (1, "map", aurora_i18n::tr!("ui-minimap-open-world-map")),
                    (2, "location-filled", aurora_i18n::tr!("common-teleport")),
                ] {
                    if menu::check(ui, p, icon, label, opts.mini_double_click == v, true) {
                        opts.mini_double_click = v;
                    }
                }
            });
            menu::separator(ui, p);
            if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-about-land")) {
                actions.push(MiniMapAction::AboutLand(px, py));
            }
            menu::todo(ui, p, "map-pin-filled", aurora_i18n::tr!("common-place-profile"));
            // greyed with the world map itself (RLVa @showworldmap)
            if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-world-map"), !world.rlva.has("showworldmap")) {
                actions.push(MiniMapAction::OpenWorldMap);
            }
            menu::separator(ui, p);
            if menu::item(ui, p, "x", aurora_i18n::tr!("ui-minimap-close-mini-map")) {
                actions.push(MiniMapAction::Close);
            }
        });
        actions
    }

    /// Height-shaded terrain of a region, rebuilt while patches arrive.
    fn local_terrain(&mut self, ctx: &egui::Context, world: &World, r: &crate::world::Region, now: Instant) -> Option<egui::TextureId> {
        let received = (r.heightmap.received_fraction() * 1000.0) as u32;
        if received == 0 {
            return None;
        }
        if let Some(t) = self.terrain.get(&r.handle)
            && (t.received == received || now.duration_since(t.built) < Duration::from_secs(1))
        {
            return Some(t.tex.id());
        }
        let water = r.info.as_ref().map(|i| i.water_height).unwrap_or(20.0);
        let (w, h) = (r.heightmap.size_x / 2, r.heightmap.size_y / 2);
        let mut px = Vec::with_capacity((w * h) as usize);
        for j in 0..h {
            for i in 0..w {
                // image row 0 = north
                let z = r.heightmap.sample(i as f32 * 2.0 + 1.0, (h - 1 - j) as f32 * 2.0 + 1.0);
                px.push(terrain_color(z, water));
            }
        }
        let ci = egui::ColorImage::new([w as usize, h as usize], px);
        let _ = world;
        let tex = match self.terrain.remove(&r.handle) {
            Some(mut t) => {
                t.tex.set(ci, egui::TextureOptions::LINEAR);
                t.tex
            }
            None => ctx.load_texture(format!("minimap-terrain-{}", r.handle), ci, egui::TextureOptions::LINEAR),
        };
        let id = tex.id();
        self.terrain.insert(r.handle, LocalTerrain { tex, received, built: now });
        Some(id)
    }

    /// The mini-map's image of a region for another window (the headers of
    /// About Land and Region/Estate): its map picture, every 256 m cell
    /// stitched (`MapTiles::region_picture`), else the terrain drawn from
    /// the heights received (no map server, or the tile is not there yet).
    /// None under RLVa `@showworldmap` or `@showminimap` (`header_image_shown`).
    pub fn region_image(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        tiles: &mut MapTiles,
        handle: RegionHandle,
    ) -> Option<egui::TextureHandle> {
        if !header_image_shown(world) {
            return None;
        }
        let (ox, oy) = aurora_net::handle_to_origin(handle);
        let (size_x, size_y) = world
            .regions
            .get(&handle)
            .map(|region| (region.heightmap.size_x, region.heightmap.size_y))
            .unwrap_or((256, 256));
        let (cells_x, cells_y) = super::map_tiles::region_cells(size_x, size_y);
        if let Ok(tile) = tiles.region_picture(ox / 256, oy / 256, cells_x, cells_y) {
            return Some(tile);
        }
        let region = world.regions.get(&handle)?;
        self.local_terrain(ctx, world, region, Instant::now())?;
        self.terrain.get(&handle).map(|t| t.tex.clone())
    }

    /// The region editor uses the exact tile, terrain and object/parcel raster
    /// functions of the minimap, with separate raster caches for its wider view.
    pub(crate) fn editor_images(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        tiles: &mut MapTiles,
        opts: &MapSettings,
        view: crate::combat::tactical::MapView,
    ) -> Vec<RegionImage> {
        let _ = opts;
        let Some(region) = world.main() else {
            return Vec::new();
        };
        let (ox, oy) = aurora_net::handle_to_origin(region.handle);
        let (width, height) = (region.heightmap.size_x as f64, region.heightmap.size_y as f64);
        let now = Instant::now();
        let mut images = Vec::new();
        self.local_terrain(ctx, world, region, now);
        if let Some(terrain) = self.terrain.get(&region.handle) {
            images.push(RegionImage {
                origin: (ox as f64, oy as f64),
                size: (width, height),
                texture: terrain.tex.clone(),
                ground: true,
            });
        }
        for y in 0..region.heightmap.size_y.div_ceil(256).min(16) {
            for x in 0..region.heightmap.size_x.div_ceil(256).min(16) {
                if let Ok(texture) = tiles.get(1, ox / 256 + x, oy / 256 + y, true) {
                    images.push(RegionImage {
                        origin: (ox as f64 + x as f64 * 256.0, oy as f64 + y as f64 * 256.0),
                        size: (256.0, 256.0),
                        texture,
                        ground: true,
                    });
                }
            }
        }
        let side = width.max(height) as f32;
        let center = (ox as f64 + width / 2.0, oy as f64 + height / 2.0);
        let tpm = 512.0 / side;
        for (objects, enabled) in [(true, view.objects), (false, view.parcels)] {
            let cache = if objects {
                &mut self.editor_objects
            } else {
                &mut self.editor_parcels
            };
            if !enabled {
                *cache = None;
                continue;
            }
            if cache
                .as_ref()
                .is_none_or(|r| r.center != center || r.scale != side || now.duration_since(r.built) >= OBJECTS_REFRESH)
            {
                let pixels = if objects {
                    rasterize_objects(world, center, 512, tpm, opts)
                } else {
                    rasterize_parcels(world, center, 512, tpm, opts.mini_for_sale, opts.mini_collision)
                };
                *cache = Some(store_raster(
                    ctx,
                    cache.take(),
                    if objects {
                        "combat-editor-objects"
                    } else {
                        "combat-editor-parcels"
                    },
                    pixels,
                    center,
                    tpm,
                    512,
                    side,
                    0,
                ));
            }
            if let Some(raster) = cache {
                images.push(RegionImage {
                    origin: (center.0 - side as f64 / 2.0, center.1 - side as f64 / 2.0),
                    size: (side as f64, side as f64),
                    texture: raster.tex.clone(),
                    ground: false,
                });
            }
        }
        images
    }

    /// Forget per-region data of regions that are gone.
    pub fn prune(&mut self, world: &World) {
        self.terrain.retain(|h, _| world.regions.contains_key(h));
    }
}

/// What the exported map is drawn from, copied out of the world on the main
/// thread so that the picture itself can be made on a worker: the terrain,
/// the objects already picked and coloured, the parcel overlays in reach.
pub(crate) struct ExportInputs {
    heightmap: crate::world::terrain::Heightmap,
    water: f32,
    /// South-west corner of the region, global metres, and its sides.
    origin: (f64, f64),
    size_m: (f32, f32),
    view: crate::combat::tactical::MapView,
    markers_only: bool,
    objects: Option<Vec<ObjectDot>>,
    parcels: Option<ParcelInputs>,
    for_sale: bool,
}

/// Copies what `export_rasters` needs; None without a region.
pub(crate) fn export_inputs(
    world: &World,
    view: crate::combat::tactical::MapView,
    markers_only: bool,
    opts: &MapSettings,
) -> Option<ExportInputs> {
    let region = world.main()?;
    let (ox, oy) = aurora_net::handle_to_origin(region.handle);
    let (w, h) = (region.heightmap.size_x as f32, region.heightmap.size_y as f32);
    let center = (ox as f64 + f64::from(w) / 2.0, oy as f64 + f64::from(h) / 2.0);
    let half_m = f64::from(w.max(h)) * 0.5;
    Some(ExportInputs {
        heightmap: region.heightmap.clone(),
        water: region.info.as_ref().map(|i| i.water_height).unwrap_or(20.0),
        origin: (ox as f64, oy as f64),
        size_m: (w, h),
        view,
        markers_only,
        objects: view.objects.then(|| object_dots(world, center, half_m, opts)),
        parcels: view.parcels.then(|| parcel_inputs(world, center, half_m, opts.mini_collision)),
        for_sale: opts.mini_for_sale,
    })
}

/// The region as pictures `side` pixels wide for the exported map: the ground
/// first (height shaded, or one plain colour, as bright as the view says; left
/// out when the picture is of the markers alone), then the objects and the
/// parcel lines when asked. Pure: it runs on the export's worker.
pub(crate) fn export_rasters(inputs: &ExportInputs, side: usize) -> Vec<egui::ColorImage> {
    use crate::combat::tactical::Ground;
    let dim = inputs.view.dim.clamp(0.2, 1.0);
    let (w, h) = inputs.size_m;
    let side_m = w.max(h);
    let water = inputs.water;
    let heightmap = &inputs.heightmap;
    let metres = |i: usize| i as f32 * side_m / side as f32;
    let mut out = Vec::new();
    if !inputs.markers_only {
        out.push(match inputs.view.ground {
            Ground::Shaded => {
                let mut terrain = Vec::with_capacity(side * side);
                for j in 0..side {
                    for i in 0..side {
                        // image row 0 is north
                        let (x, y) = (metres(i), metres(side - 1 - j));
                        let z = heightmap.sample(x, y);
                        let base = terrain_color(z, water);
                        // light from the north-west: slopes facing it brighten
                        let slope = (heightmap.sample(x - 1.0, y) - heightmap.sample(x + 1.0, y) + heightmap.sample(x, y + 1.0)
                            - heightmap.sample(x, y - 1.0))
                            * 0.12;
                        let shade = if z < water { 1.0 } else { (1.0 + slope).clamp(0.72, 1.28) };
                        let lit = |c: u8| (f32::from(c) * shade * dim).clamp(0.0, 255.0) as u8;
                        terrain.push(Color32::from_rgb(lit(base.r()), lit(base.g()), lit(base.b())));
                    }
                }
                egui::ColorImage::new([side, side], terrain)
            }
            Ground::Flat => egui::ColorImage::filled([side, side], Color32::from_rgb(52, 58, 72)),
        });
    }
    let center = (inputs.origin.0 + f64::from(w) / 2.0, inputs.origin.1 + f64::from(h) / 2.0);
    let tpm = side as f32 / side_m;
    if let Some(dots) = &inputs.objects {
        out.push(draw_object_dots(dots, center, side, tpm));
    }
    if let Some(parcels) = &inputs.parcels {
        out.push(draw_parcels(parcels, center, side, tpm, inputs.for_sale));
    }
    out
}

pub(crate) struct RegionImage {
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub texture: egui::TextureHandle,
    /// Terrain or a map tile (the ground), not objects or parcel lines.
    pub ground: bool,
}

/// The map image of the About Land and Region headers, an Aurora-only
/// picture: the Legacy Viewer's floaters have none, so the rules of the
/// nearest pictures of the region apply, the world map's tiles
/// (`@showworldmap`, RlvActions::canShowWorldMap) and the mini-map's
/// (`@showminimap`, RlvActions::canShowMinimap; rlvactions.cpp).
pub(crate) fn header_image_shown(world: &World) -> bool {
    !world.rlva.has("showworldmap") && !world.rlva.has("showminimap")
}

/// Ground under a global position, else our own height (teleport target).
fn to_global_z(world: &World, x: f64, y: f64) -> f32 {
    let (ox, oy) = world.main_origin().unwrap_or((0, 0));
    let p = Vec3::new((x - ox as f64) as f32, (y - oy as f64) as f32, 0.0);
    world
        .ground_height(p)
        .map(|h| h.max(world.main_water_height()) + 1.0)
        .unwrap_or(world.agent.position.z)
}

fn terrain_color(h: f32, water: f32) -> Color32 {
    if h < water {
        let d = ((water - h) / 12.0).clamp(0.0, 1.0);
        Color32::from_rgb((58.0 - 30.0 * d) as u8, (98.0 - 40.0 * d) as u8, (128.0 - 30.0 * d) as u8)
    } else {
        let t = ((h - water) / 30.0).clamp(0.0, 1.0);
        Color32::from_rgb((96.0 + 40.0 * t) as u8, (118.0 + 20.0 * t) as u8, (78.0 + 30.0 * t) as u8)
    }
}

#[allow(clippy::too_many_arguments)]
fn store_raster(
    ctx: &egui::Context,
    old: Option<Raster>,
    name: &str,
    ci: egui::ColorImage,
    center: (f64, f64),
    tpm: f32,
    size: usize,
    scale: f32,
    generation: u64,
) -> Raster {
    let tex = match old {
        Some(mut r) => {
            r.tex.set(ci, egui::TextureOptions::NEAREST);
            r.tex
        }
        None => ctx.load_texture(name, ci, egui::TextureOptions::NEAREST),
    };
    Raster {
        tex,
        center,
        tpm,
        size,
        built: Instant::now(),
        scale,
        generation,
    }
}

fn draw_raster(painter: &egui::Painter, view: &View, r: &Raster) {
    let half = (r.size as f32 / r.tpm * 0.5) as f64;
    let (cx, cy) = r.center;
    let corners = [
        view.to_screen(cx - half, cy + half),
        view.to_screen(cx + half, cy + half),
        view.to_screen(cx + half, cy - half),
        view.to_screen(cx - half, cy - half),
    ];
    textured_quad(painter, r.tex.id(), corners, Color32::WHITE);
}

/// LLViewerObjectList::renderObjectsForMap into a `size`² image centered on
/// `center` (global), `tpm` texels per meter.
fn rasterize_objects(world: &World, center: (f64, f64), size: usize, tpm: f32, opts: &MapSettings) -> egui::ColorImage {
    let half_m = size as f64 / tpm as f64 * 0.5;
    draw_object_dots(&object_dots(world, center, half_m, opts), center, size, tpm)
}

/// One object on the map: where (global metres), how big (metres) and which
/// colour, in the order they are drawn.
pub(crate) struct ObjectDot {
    gx: f64,
    gy: f64,
    r: f32,
    color: Color32,
}

/// The objects the map shows within `half_m` of `center`, as
/// renderObjectsForMap picks and colours them (own objects, big ones, the
/// highlighted kinds), ready to draw without the world.
fn object_dots(world: &World, center: (f64, f64), half_m: f64, opts: &MapSettings) -> Vec<ObjectDot> {
    let mut dots = Vec::new();
    let Some((ox, oy)) = world.main_origin() else {
        return dots;
    };
    let agent_z = world.agent.position.z;
    let water: HashMap<RegionHandle, f32> = world
        .regions
        .iter()
        .map(|(h, r)| (*h, r.info.as_ref().map(|i| i.water_height).unwrap_or(20.0)))
        .collect();
    for (_, o) in world.objects.iter() {
        if o.pcode != aurora_prim::params::LL_PCODE_VOLUME {
            continue;
        }
        let f = o.update_flags;
        let you = f & FLAGS_OBJECT_YOU_OWNER != 0;
        let physical = f & FLAGS_USE_PHYSICS != 0;
        let scripted = f & FLAGS_SCRIPTED != 0;
        let temp = f & FLAGS_TEMPORARY_ON_REZ != 0;
        let accent = (opts.mini_physical && physical) || (opts.mini_scripted && scripted) || (opts.mini_temp_on_rez && temp);
        // mMapObjects: own objects, big ones, highlighted kinds
        if !(you || o.scale.length() > 7.5 || accent) {
            continue;
        }
        // children follow their root; attachments are left out
        let mut local = o.position;
        if o.parent_id != 0 {
            let Some(par) = world.objects.parent_of(o).and_then(|i| world.objects.get(i)) else {
                continue;
            };
            if par.is_avatar() || par.parent_id != 0 {
                continue;
            }
            local = par.position + par.rotation * o.position;
        }
        if (local.z - agent_z).abs() > PRIM_MAX_VERT_DISTANCE {
            continue;
        }
        let Some(off) = world.region_offset(o.key.region) else {
            continue;
        };
        let gx = ox as f64 + (off.x + local.x) as f64;
        let gy = oy as f64 + (off.y + local.y) as f64;
        if (gx - center.0).abs() > half_m + 16.0 || (gy - center.1).abs() > half_m + 16.0 {
            continue;
        }
        let mut r = ((o.scale.x + o.scale.y) * 0.5 * 0.5 * 1.3).min(PRIM_MAX_RADIUS);
        if you || accent {
            r = r.max(2.0);
        }
        let below = local.z < water.get(&o.key.region).copied().unwrap_or(20.0);
        let mut col = if you {
            if f & FLAGS_OBJECT_GROUP_OWNED != 0 {
                if below { GROUP_BELOW } else { GROUP_ABOVE }
            } else if below {
                YOU_BELOW
            } else {
                YOU_ABOVE
            }
        } else if below {
            OTHER_BELOW
        } else {
            OTHER_ABOVE
        };
        if opts.mini_scripted && scripted {
            col = SCRIPTED;
        }
        if opts.mini_physical && physical {
            col = if you { YOU_PHYSICAL } else { OTHER_PHYSICAL };
        }
        if opts.mini_temp_on_rez && temp {
            col = TEMP_ON_REZ;
        }
        if f & FLAGS_PHANTOM != 0 {
            col = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), PHANTOM_ALPHA);
        }
        dots.push(ObjectDot { gx, gy, r, color: col });
    }
    dots
}

/// `dots` into a `size`² image centered on `center` (global), `tpm` texels
/// per meter: renderPoint, a filled square of round(2 r tpm) texels each.
fn draw_object_dots(dots: &[ObjectDot], center: (f64, f64), size: usize, tpm: f32) -> egui::ColorImage {
    let mut img = egui::ColorImage::filled([size, size], Color32::TRANSPARENT);
    let n = size as i64;
    for dot in dots {
        let d = ((2.0 * dot.r * tpm).round() as i64).max(1);
        let tx = ((dot.gx - center.0) * tpm as f64 + size as f64 * 0.5) as i64;
        let ty = (size as f64 * 0.5 - (dot.gy - center.1) * tpm as f64) as i64;
        let (neg, pos) = (d / 2, d - d / 2);
        for y in (ty - neg).max(0)..(ty + pos).min(n) {
            for x in (tx - neg).max(0)..(tx + pos).min(n) {
                img.pixels[(y * n + x) as usize] = dot.color;
            }
        }
    }
    img
}

/// LLNetMap::renderPropertyLinesForRegion: south / west parcel lines of
/// every 4 m cell, north and east region borders, for sale cells filled.
fn rasterize_parcels(world: &World, center: (f64, f64), size: usize, tpm: f32, for_sale: bool, collision: bool) -> egui::ColorImage {
    let half_m = size as f64 / tpm as f64 * 0.5;
    draw_parcels(&parcel_inputs(world, center, half_m, collision), center, size, tpm, for_sale)
}

/// One region's parcel data for the map: its place, its overlay of 4 m
/// cells and the parcel we may not enter, when it is in that region.
pub(crate) struct ParcelRegion {
    origin: (f64, f64),
    size: (f64, f64),
    overlay: Option<(u32, u32, Vec<u8>)>,
    banned: Option<crate::world::worldmap::Collision>,
}

/// The regions within `half_m` of `center`, ready to draw without the world.
pub(crate) struct ParcelInputs {
    regions: Vec<ParcelRegion>,
}

fn parcel_inputs(world: &World, center: (f64, f64), half_m: f64, collision: bool) -> ParcelInputs {
    let mut regions = Vec::new();
    for (h, r) in &world.regions {
        let (ox, oy) = aurora_net::handle_to_origin(*h);
        let (w, hh) = (r.heightmap.size_x as f64, r.heightmap.size_y as f64);
        let (x0, y0) = (ox as f64, oy as f64);
        if x0 > center.0 + half_m || y0 > center.1 + half_m || x0 + w < center.0 - half_m || y0 + hh < center.1 - half_m {
            continue;
        }
        regions.push(ParcelRegion {
            origin: (x0, y0),
            size: (w, hh),
            overlay: world.map.overlays.get(h).cloned(),
            banned: world.map.collision.as_ref().filter(|c| collision && c.handle == *h).cloned(),
        });
    }
    ParcelInputs { regions }
}

fn draw_parcels(inputs: &ParcelInputs, center: (f64, f64), size: usize, tpm: f32, for_sale: bool) -> egui::ColorImage {
    let mut img = egui::ColorImage::filled([size, size], Color32::TRANSPARENT);
    let n = size as i64;
    let to_tex = |gx: f64, gy: f64| -> (i64, i64) {
        (
            ((gx - center.0) * tpm as f64 + size as f64 * 0.5).floor() as i64,
            (size as f64 * 0.5 - (gy - center.1) * tpm as f64).floor() as i64,
        )
    };
    let mut put = |x: i64, y: i64, c: [u8; 4]| {
        if x >= 0 && y >= 0 && x < n && y < n {
            img.pixels[(y * n + x) as usize] = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
        }
    };
    let half_m = size as f64 / tpm as f64 * 0.5;
    for region in &inputs.regions {
        let (x0, y0) = region.origin;
        let (w, hh) = region.size;
        let banned = region.banned.as_ref();
        if let Some((cx, cy, data)) = &region.overlay {
            for j in 0..*cy {
                for i in 0..*cx {
                    let b = data[(j * cx + i) as usize];
                    let gx = x0 + i as f64 * 4.0;
                    let gy = y0 + j as f64 * 4.0;
                    if gx > center.0 + half_m || gy > center.1 + half_m || gx + 4.0 < center.0 - half_m || gy + 4.0 < center.1 - half_m {
                        continue;
                    }
                    let (ax, ay) = to_tex(gx, gy + 4.0);
                    let (bx, by) = to_tex(gx + 4.0, gy);
                    let kind = b & 0x07;
                    let sale = for_sale && (kind == 4 || kind == 5);
                    if sale || banned.is_some_and(|c| c.cell(i, j, *cx)) {
                        let c = match kind {
                            4 if sale => PARCEL_FOR_SALE,
                            5 if sale => PARCEL_AUCTION,
                            _ => PARCEL_COLLISION,
                        };
                        for y in ay..by {
                            for x in ax..bx {
                                put(x, y, c);
                            }
                        }
                    }
                    if b & 0x80 != 0 {
                        // south line
                        for x in ax..=bx {
                            put(x, by, PARCEL_LINE);
                        }
                    }
                    if b & 0x40 != 0 {
                        // west line
                        for y in ay..=by {
                            put(ax, y, PARCEL_LINE);
                        }
                    }
                }
            }
        }
        // north and east region borders
        let (ax, ay) = to_tex(x0, y0 + hh);
        let (bx, by) = to_tex(x0 + w, y0);
        for x in ax..=bx {
            put(x, ay, PARCEL_LINE);
        }
        for y in ay..=by {
            put(bx, y, PARCEL_LINE);
        }
    }
    img
}

/// Clickable part of the beacon last drawn, tied to that destination so a
/// new map selection cannot be dismissed through the previous one's hit box.
pub struct BeaconHit {
    pub rect: Rect,
    label_rect: Rect,
    target: (f64, f64, f32),
}

impl BeaconHit {
    pub fn contains(&self, at: Pos2, track: &crate::world::worldmap::Track) -> bool {
        !track.pending
            && !track.invalid
            && self.target == (track.x, track.y, track.z)
            && (self.rect.contains(at) || self.label_rect.contains(at))
    }
}

/// LLTracker::renderBeacon / drawMarker (indra/newview/lltracker.cpp): a
/// column and a clickable marker, including a direction arrow off screen.
/// Aurora adds a contrasted pin and a glass label with a dismissal hint.
pub fn draw_beacon(ctx: &egui::Context, p: &Palette, world: &World, proj: &super::hud::Projector, hovered: bool) -> Option<BeaconHit> {
    let t = world.map.track.as_ref().filter(|t| !t.pending && !t.invalid)?;
    let (ox, oy) = world.main_origin()?;
    let base = Vec3::new((t.x - ox as f64) as f32, (t.y - oy as f64) as f32, t.z);
    let painter = super::hud::world_painter(ctx);
    let screen = ctx.content_rect();
    let inner = screen.shrink2(vec2(40.0, 60.0));
    let clip = proj.view_proj * base.extend(1.0);
    let (at, on_screen, direction) = beacon_marker(clip, inner, proj)?;
    // LLTracker::renderBeacon draws two colours: above the destination and
    // below it down to altitude zero. Clip each column before perspective
    // division so a summit or a foot outside the viewport keeps its beam.
    for (end, color) in [(base + Vec3::Z * 200.0, p.danger), (Vec3::new(base.x, base.y, 0.0), p.violet_light)] {
        if end != base
            && let Some([a, b]) = beacon_segment(clip, proj.view_proj * end.extend(1.0), proj)
        {
            painter.line_segment([a, b], Stroke::new(16.0, color.gamma_multiply(0.12)));
            painter.line_segment([a, b], Stroke::new(8.0, color.gamma_multiply(0.25)));
            painter.line_segment([a, b], Stroke::new(3.0, color));
            painter.line_segment([a, b], Stroke::new(1.0, p.on_accent.gamma_multiply(0.85)));
        }
    }
    let icon_center = if on_screen { at - vec2(0.0, 19.0) } else { at };
    let icon_rect = Rect::from_center_size(icon_center, vec2(32.0, 32.0));
    let icon = if on_screen { "map-pin-filled" } else { "arrow-right" };
    if let Some(texture) = super::icons::global(icon) {
        for (size, offset, color) in [
            (36.0, vec2(0.0, 1.0), p.bar),
            (32.0, Vec2::ZERO, if hovered { p.on_accent } else { p.danger }),
        ] {
            let mut mesh = egui::Mesh::with_texture(texture.id());
            mesh.add_rect_with_uv(
                Rect::from_center_size(icon_center + offset, vec2(size, size)),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                color,
            );
            if !on_screen {
                mesh.rotate(egui::emath::Rot2::from_angle(direction.angle()), icon_center);
            }
            painter.add(mesh);
        }
    }
    let name = if t.label.is_empty() {
        aurora_i18n::tr!("ui-minimap-destination")
    } else {
        &t.label
    };
    let distance = aurora_i18n::tr!(
        "ui-waypoint-distance",
        distance = aurora_i18n::integer(base.distance(world.agent.position).round() as i64)
    );
    let text = if hovered {
        format!("{name}\n{distance} · {}", aurora_i18n::tr!("ui-waypoint-click-to-remove"))
    } else {
        format!("{name}\n{distance}")
    };
    let galley = painter.layout(
        text,
        egui::FontId::proportional(13.0),
        p.ink,
        (screen.width() - 32.0).clamp(80.0, 320.0),
    );
    let size = galley.size() + vec2(20.0, 12.0);
    let center = if on_screen {
        at - vec2(0.0, 45.0 + size.y * 0.5)
    } else {
        at - direction * (32.0 + (size.x * direction.x.abs() + size.y * direction.y.abs()) * 0.5)
    };
    let label_rect = Rect::from_center_size(center, size);
    let label_rect = label_rect.translate(
        label_rect
            .min
            .clamp(screen.min + vec2(8.0, 36.0), screen.max - size - vec2(8.0, 48.0))
            - label_rect.min,
    );
    super::widgets::paint_world_label(&painter, p, label_rect);
    painter.galley(label_rect.min + vec2(10.0, 6.0), galley, p.ink);
    Some(BeaconHit {
        rect: icon_rect.expand(5.0),
        label_rect,
        target: (t.x, t.y, t.z),
    })
}

fn beacon_screen(c: glam::Vec4, proj: &super::hud::Projector) -> Pos2 {
    pos2(
        (c.x / c.w * 0.5 + 0.5) * proj.width / proj.ppp,
        (0.5 - c.y / c.w * 0.5) * proj.height / proj.ppp,
    )
}

/// Homogeneous clipping keeps a partially visible column, including one
/// that crosses the camera plane, finite and inside the viewport.
pub(super) fn beacon_segment(a: glam::Vec4, b: glam::Vec4, proj: &super::hud::Projector) -> Option<[Pos2; 2]> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let planes = |c: glam::Vec4| [c.w - 0.05, c.w + c.x, c.w - c.x, c.w + c.y, c.w - c.y];
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for (x, y) in planes(a).into_iter().zip(planes(b)) {
        if x < 0.0 && y < 0.0 {
            return None;
        }
        if x < 0.0 {
            lo = lo.max(x / (x - y));
        } else if y < 0.0 {
            hi = hi.min(x / (x - y));
        }
    }
    (lo <= hi).then(|| [beacon_screen(a.lerp(b, lo), proj), beacon_screen(a.lerp(b, hi), proj)])
}

pub(super) fn beacon_marker(clip: glam::Vec4, inner: Rect, proj: &super::hud::Projector) -> Option<(Pos2, bool, Vec2)> {
    if !clip.is_finite() || !inner.is_positive() {
        return None;
    }
    if clip.w > 0.05 {
        let at = beacon_screen(clip, proj);
        if inner.contains(at) {
            return Some((at, true, Vec2::ZERO));
        }
    }
    let dir = edge_direction(clip, proj);
    Some((edge_point(inner.center(), inner, dir), false, dir))
}

/// On the screen, the way toward a clip-space point, from the screen centre.
/// Camera-space x keeps its sign behind the camera too: the arrow indicates
/// which way to turn. Straight behind defaults to the bottom.
pub(super) fn edge_direction(clip: glam::Vec4, proj: &super::hud::Projector) -> Vec2 {
    let v = vec2(clip.x * proj.width, -clip.y * proj.height);
    if v.length_sq() > 1e-8 { v.normalized() } else { vec2(0.0, 1.0) }
}

/// Where the ray from `from` along `dir` leaves `inner`. `inner` need not
/// be centred on `from`: the bars keep more of one side than of the other.
pub(super) fn edge_point(from: Pos2, inner: Rect, dir: Vec2) -> Pos2 {
    let from = from.clamp(inner.min, inner.max);
    let reach = |d: f32, low: f32, high: f32, at: f32| {
        if d > 0.0 {
            (high - at) / d.max(1e-4)
        } else {
            (at - low) / (-d).max(1e-4)
        }
    };
    let t = reach(dir.x, inner.left(), inner.right(), from.x).min(reach(dir.y, inner.top(), inner.bottom(), from.y));
    from + dir * t
}

#[cfg(test)]
mod dot_tests {
    use super::*;

    #[test]
    fn rlva_hidden_names_keep_the_others_dot_whatever_their_mark() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let (marked, stranger) = (Uuid::from_u128(7), Uuid::from_u128(8));
        world.avatar_marks.set(&[marked], [186, 0, 31]);
        world.rlva_configure(true);
        let dot = |world: &World, id: &Uuid| crate::ui::colors::map_color(world, id, "Somebody Else");
        let red = dot(&world, &marked);
        let plain = dot(&world, &stranger);
        assert_ne!(plain, red);
        let mut restrict = |command: String| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Dot fixture".into(),
                source_id: Uuid::from_u128(4),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: command,
            }));
            (
                dot(&world, &marked),
                dot(&world, &stranger),
                world.rlva_shown_mark(&marked).is_some(),
            )
        };
        assert_eq!(restrict("@shownames=n".into()), (plain, plain, false));
        assert_eq!(
            restrict(format!("@shownames:{marked}=add")),
            (red, plain, true),
            "an exception keeps its mark"
        );
    }
}

#[cfg(test)]
#[path = "../vulpex/minimap_tests.rs"]
mod combat_tests;

#[cfg(test)]
mod beacon_tests {
    use super::*;
    use glam::{Mat4, Vec4};

    fn projector(ppp: f32) -> super::super::hud::Projector {
        super::super::hud::Projector {
            view_proj: Mat4::IDENTITY,
            width: 1600.0,
            height: 900.0,
            ppp,
        }
    }

    #[test]
    fn column_keeps_its_visible_part_above_and_below_the_screen() {
        for ppp in [1.0, 1.5, 2.0] {
            for (end, edge_y) in [(Vec4::new(0.2, 4.0, 0.0, 1.0), 0.0), (Vec4::new(0.2, -4.0, 0.0, 1.0), 900.0)] {
                let [base, edge] = beacon_segment(Vec4::new(0.2, -0.4, 0.0, 1.0), end, &projector(ppp)).expect("visible column");
                assert!((base.x - 960.0 / ppp).abs() < 0.01);
                assert!((base.y - 630.0 / ppp).abs() < 0.01);
                assert!((edge.x - base.x).abs() < 0.01);
                assert!((edge.y - edge_y / ppp).abs() < 0.01);
            }
        }
    }

    #[test]
    fn column_clips_the_camera_plane_and_rejects_fully_hidden_segments() {
        let p = projector(1.0);
        let a = Vec4::new(0.0, 0.0, 0.0, 1.0);
        let behind = Vec4::new(0.0, 0.5, 0.0, -1.0);
        let screen = Rect::from_min_max(Pos2::ZERO, pos2(p.width, p.height)).expand(0.01);
        for point in beacon_segment(a, behind, &p).expect("crossing column") {
            assert!(point.x.is_finite() && point.y.is_finite() && screen.contains(point));
        }
        assert!(beacon_segment(behind, behind * 2.0, &p).is_none());
        assert!(beacon_segment(Vec4::new(2.0, 0.0, 0.0, 1.0), Vec4::new(3.0, 0.0, 0.0, 1.0), &p).is_none());
        assert!(beacon_segment(a, Vec4::splat(f32::NAN), &p).is_none());
    }

    #[test]
    fn marker_stays_on_the_border_even_behind_the_camera() {
        let p = projector(1.0);
        let screen = Rect::from_min_max(Pos2::ZERO, pos2(p.width, p.height));
        let inner = screen.shrink2(vec2(40.0, 60.0));
        for clip in [Vec4::new(3.0, 0.0, 0.0, 1.0), Vec4::new(3.0, 0.0, 0.0, -1.0)] {
            let (at, visible, dir) = beacon_marker(clip, inner, &p).expect("border marker");
            assert!(!visible && at == inner.right_center() && dir.x > 0.0);
        }
        let (at, visible, _) = beacon_marker(Vec4::new(0.0, 0.0, 0.0, -1.0), inner, &p).expect("straight behind");
        assert!(!visible && at == inner.center_bottom());
        let (at, visible, _) = beacon_marker(Vec4::W, inner, &p).expect("visible marker");
        assert!(visible && at == inner.center());
    }

    #[test]
    fn the_edge_point_leaves_a_rectangle_off_centre_along_its_ray() {
        // a screen centred on 800,450 with bars taking more from the bottom
        let inner = Rect::from_min_max(pos2(40.0, 60.0), pos2(1560.0, 700.0));
        let from = pos2(800.0, 450.0);
        assert_eq!(edge_point(from, inner, vec2(1.0, 0.0)), pos2(1560.0, 450.0));
        assert_eq!(edge_point(from, inner, vec2(-1.0, 0.0)), pos2(40.0, 450.0));
        assert_eq!(edge_point(from, inner, vec2(0.0, 1.0)), pos2(800.0, 700.0));
        assert_eq!(edge_point(from, inner, vec2(0.0, -1.0)), pos2(800.0, 60.0));
        let dir = vec2(1.0, 1.0).normalized();
        let at = edge_point(from, inner, dir);
        assert!((at.y - 700.0).abs() < 0.01 && (at.x - 1050.0).abs() < 0.01);
        // the ray from the screen centre stays that ray
        let on_ray = (at - from).normalized();
        assert!((on_ray - dir).length() < 1e-4);
    }

    #[test]
    fn beacon_hit_rejects_a_new_selection_and_the_gap_between_arrow_and_label() {
        let mut track = crate::world::worldmap::Track {
            x: 256010.0,
            y: 256020.0,
            z: 30.0,
            label: String::new(),
            tooltip: String::new(),
            pending: false,
            teleport: false,
            invalid: false,
        };
        let hit = BeaconHit {
            rect: Rect::from_min_max(pos2(10.0, 10.0), pos2(40.0, 40.0)),
            label_rect: Rect::from_min_max(pos2(80.0, 10.0), pos2(180.0, 40.0)),
            target: (track.x, track.y, track.z),
        };
        assert!(hit.contains(hit.rect.center(), &track));
        assert!(hit.contains(hit.label_rect.center(), &track));
        assert!(!hit.contains(pos2(60.0, 25.0), &track));
        track.x += 1.0;
        assert!(!hit.contains(hit.rect.center(), &track));
        track.x -= 1.0;
        track.pending = true;
        assert!(!hit.contains(hit.rect.center(), &track));
        track.pending = false;
        track.invalid = true;
        assert!(!hit.contains(hit.rect.center(), &track));
    }
}

#[cfg(test)]
mod rlva_header_tests {
    use super::*;

    /// The About Land and Region headers' map image follows RLVa's map
    /// pictures: none under `@showworldmap` or `@showminimap`.
    #[test]
    fn map_restrictions_hide_the_header_image() {
        let mut w = crate::world::rlva_location_tests::showloc_world();
        assert!(header_image_shown(&w), "@showloc alone keeps it");
        for rule in ["showworldmap", "showminimap"] {
            w.rlva_console_input(&format!("@{rule}=n"));
            assert!(!header_image_shown(&w), "{rule}");
            w.rlva_console_input(&format!("@{rule}=y"));
            assert!(header_image_shown(&w), "{rule} lifted");
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn a_selected_avatar_is_ringed_in_view_and_pointed_at_out_of_it() {
        let frame = Rect::from_min_max(Pos2::ZERO, pos2(200.0, 150.0));
        let r = 3.5;
        assert_eq!(avatar_mark(frame, pos2(100.0, 75.0), r, false), Some(Mark::Dot { ring: false }));
        assert_eq!(avatar_mark(frame, pos2(100.0, 75.0), r, true), Some(Mark::Dot { ring: true }));
        // a dot cut by the border is still drawn, with its ring
        assert_eq!(avatar_mark(frame, pos2(202.0, 75.0), r, true), Some(Mark::Dot { ring: true }));
        // out of view: an arrow for the selected one only
        assert_eq!(avatar_mark(frame, pos2(400.0, -50.0), r, true), Some(Mark::Border));
        assert_eq!(avatar_mark(frame, pos2(400.0, -50.0), r, false), None);
    }

    #[test]
    fn clearing_the_selection_clears_the_rings() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut map = MiniMap::default();
        assert!(map.selected.is_empty(), "the floater rings nobody");
        map.set_selected([a, b]);
        assert_eq!(map.selected, [a, b]);
        map.set_selected([b]);
        assert_eq!(map.selected, [b]);
        // unlike the Legacy Viewer, an emptied list leaves no ring behind
        map.set_selected([]);
        assert!(map.selected.is_empty());
    }
}

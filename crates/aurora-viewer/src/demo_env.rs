// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llinventory/llsettingsbase.cpp, llinventory/llsettingsbase.h,
//   llinventory/llsettingssky.cpp, llinventory/llsettingssky.h
//     Copyright (C) 2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Environment selector in the offline demo
//! (`AURORA_DEMO_ENV_SELECT=1|lighting`): a small library with an
//! "Environments" folder, a Settings folder in the inventory, and their
//! settings assets known locally (nothing is fetched), then a scripted run.
//!
//! - `1`: the selector opens; a sky is picked (frame 2600), a water on top
//!   (2900), the next sky with the > arrow (3200), a day cycle (3500), then
//!   "Shared environment" (3800, 5 s crossfade back to the region).
//! - `lighting`: the selector and "Personal lighting" open on the region
//!   sky; a sky is picked (2600), then edited (2900: brightness, haze, sun).
//! - `lighting-shared`: as `lighting`, then "Shared environment" is chosen
//!   (3300): Personal lighting closes, with its notice, and the sky is the
//!   region's again instead of a frozen copy of it.
//! - `list`: the selector with its sky list open (2500).
//! - `list-picked`: a sky picked (2400), then its list open (2500): the
//!   "Shared environment" entry can be picked, the sky is the selected row.
//! - `search`: the sky list open (2500), "sunset" typed in its search
//!   field (2510): the two sunsets only. `search-none`: a long text no name
//!   contains: the no-match line, cut to the list's width.
//! - `order`: the items get dates (a later asset is newer), so the sky list
//!   open at 2500 shows the inventory's order, newest first, scattered.
//!   `order-az`: the same with the lists' A–Z switch on (2490).

use crate::world::eep::{Settings, SkyFrame};
use crate::world::env_select::{AT_SETTINGS, SettingsKind};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::inventory::{FolderContents, InvFolder, InvItem};
use glam::{Quat, Vec3};
use std::sync::OnceLock;
use uuid::Uuid;

fn scenario() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| std::env::var("AURORA_DEMO_ENV_SELECT").unwrap_or_default().trim().to_owned())
}

/// The selector's scripted run (`AURORA_DEMO_ENV_SELECT`).
fn select_enabled() -> bool {
    !scenario().is_empty() && scenario() != "0"
}

/// The kind of a demo settings asset.
pub fn kind_of(asset: Uuid) -> Option<SettingsKind> {
    items().iter().find(|(.., a)| u(*a) == asset).map(|(_, _, k, _)| *k)
}

/// `AURORA_DEMO_ENV_EDITOR=sky|clouds|sun|water|item`: the sky or water
/// editor opens on a snapshot (on its Clouds or Sun & Moon tab), or on the
/// user's "My purple sky" item.
pub fn editor() -> Option<&'static str> {
    static S: OnceLock<String> = OnceLock::new();
    let s = S.get_or_init(|| std::env::var("AURORA_DEMO_ENV_EDITOR").unwrap_or_default().trim().to_owned());
    (!s.is_empty() && s != "0").then_some(s.as_str())
}

/// `AURORA_DEMO_ENV_EDITOR=parcel|region|custom` (or `…-refused`,
/// `custom-follow`): the
/// editors' parcel and region scenarios. The avatar owns its parcel (and
/// manages the estate for `region`), the region has an EEP day.
pub fn parcel_scenario() -> bool {
    editor().is_some_and(|s| matches!(s.split('-').next(), Some("parcel" | "region" | "custom")))
}

/// `AURORA_DEMO_ENV_EDITOR=region…`: the avatar manages the demo estate.
pub fn estate_manager() -> bool {
    editor().is_some_and(|s| s.starts_with("region"))
}

/// `AURORA_DEMO_WEATHER_WINDOW=rain|snow|night|auto`: the Aurora Weather
/// window opens at the start on a weather of its own: a thunderstorm with
/// puddles, a snowfall that settles, a clear night with the northern
/// lights, or Aurora deciding (its Auto card on).
pub fn weather_window() -> Option<&'static str> {
    static S: OnceLock<String> = OnceLock::new();
    let s = S.get_or_init(|| std::env::var("AURORA_DEMO_WEATHER_WINDOW").unwrap_or_default().trim().to_owned());
    (!s.is_empty() && s != "0").then_some(s.as_str())
}

/// `AURORA_DEMO_ENV_KEYS=<letter>[:hdr][:<frame>]` (`parse_env_keys`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvKeys {
    /// World › Environment's shortcut pressed (Ctrl+Shift + the letter):
    /// u, y, n, x or j.
    pub letter: char,
    /// The time of day presets' stand-in skies have a reflection probe
    /// ambiance (`preset_stand_in`): their ambient light comes from the
    /// probes.
    pub hdr: bool,
    /// The frame it is pressed at.
    pub frame: u64,
}

pub fn env_keys() -> Option<EnvKeys> {
    static KEYS: OnceLock<Option<EnvKeys>> = OnceLock::new();
    *KEYS.get_or_init(|| std::env::var("AURORA_DEMO_ENV_KEYS").ok().map(|v| parse_env_keys(&v)))
}

/// The letter (y when there is none), then `hdr` and a frame (300 by
/// default) in any order.
fn parse_env_keys(v: &str) -> EnvKeys {
    let mut parts = v.split(':').map(str::trim);
    let letter = parts.next().and_then(|s| s.chars().next()).map_or('y', |c| c.to_ascii_lowercase());
    let mut keys = EnvKeys {
        letter,
        hdr: false,
        frame: 300,
    };
    for part in parts {
        if part.eq_ignore_ascii_case("hdr") {
            keys.hdr = true;
        } else if let Ok(frame) = part.parse() {
            keys.frame = frame;
        }
    }
    keys
}

/// The stand-in of a time of day preset's library sky (nothing to fetch it
/// from offline): the built-in sky with the preset's sun, classic, or with
/// `AURORA_DEMO_ENV_KEYS=…:hdr` a reflection probe ambiance as the
/// library Midday's (`AURORA_DEMO_SKY=midday`), so that a switch shows how
/// the probes follow a new sky.
pub fn preset_stand_in(sun: Vec3) -> SkyFrame {
    let sky = SkyFrame::with_sun(sun);
    if env_keys().is_some_and(|k| k.hdr) {
        SkyFrame {
            probe_ambiance: 1.0,
            can_auto_adjust: false,
            ..sky
        }
    } else {
        sky
    }
}

/// The weather `AURORA_DEMO_WEATHER_WINDOW` opens its window on, set as
/// the window sets it (the variables of the weather no longer apply).
pub fn weather_scene(mode: &str, w: &mut crate::weather::WeatherSettings) {
    use crate::weather::{AuroraColours, Precipitation};
    w.touched = true;
    // its switches on: the night's sky is clear
    w.enabled = true;
    w.precipitation_on = mode != "night";
    w.wind_on = true;
    match mode {
        "auto" => {
            w.auto.on = true;
            w.precipitation = Precipitation::Rain;
            w.aurora = false;
        }
        "snow" => {
            w.precipitation = Precipitation::Snow;
            w.amount = 0.6;
            w.wind_min = 0.1;
            w.wind_max = 0.35;
            w.wind_follow_region = false;
            w.wind_from = 315.0;
            w.snow_settles = true;
            w.snow_footprints = true;
            w.aurora = false;
        }
        "night" => {
            w.amount = 0.0;
            w.wind_min = 0.05;
            w.wind_max = 0.2;
            w.aurora = true;
            w.aurora_intensity = 0.8;
            w.aurora_heading = 20.0;
            w.aurora_height = 0.3;
            w.aurora_colours = AuroraColours::Green;
        }
        // "rain", "1" and anything else: a thunderstorm
        _ => {
            w.precipitation = Precipitation::Rain;
            w.amount = 0.85;
            w.wind_min = 0.25;
            w.wind_max = 0.65;
            w.wind_follow_region = false;
            w.wind_from = 270.0;
            w.thunder = true;
            w.puddles = true;
            w.aurora = true;
            w.aurora_colours = AuroraColours::Violet;
        }
    }
}

/// The library and the user's Settings folder: for the selector's and the
/// editors' scenarios, for About Land's (its environment picker) and for
/// the environments standing on the bars as buttons
/// (`AURORA_DEMO_ITEM_BUTTONS`).
pub fn enabled() -> bool {
    select_enabled()
        || editor().is_some()
        || std::env::var_os("AURORA_DEMO_LAND").is_some()
        || std::env::var_os("AURORA_DEMO_ITEM_BUTTONS").is_some()
        || photo_windlight()
}

/// `AURORA_DEMO_SNAPSHOT=windlight…`: the photo's Light section picks from
/// the library.
fn photo_windlight() -> bool {
    std::env::var("AURORA_DEMO_SNAPSHOT").is_ok_and(|s| s.trim().starts_with("windlight"))
}

/// The photo's demo picks: the library's "Coastal Sunset" sky and "Murky
/// Water".
pub fn photo_picks() -> (Uuid, Uuid) {
    (u(0x204), u(0x302))
}

/// The user's day cycle item the `day` editor scenarios open.
pub fn day_item() -> Uuid {
    u(0x503 + 0x1000)
}

/// The library's no-transfer "Annan Adored Pink Sky" item.
pub fn no_transfer_sky_item() -> Uuid {
    u(0x206 + 0x1000)
}

/// The folder a demo settings item is in.
pub fn folder_of(item: Uuid) -> Uuid {
    let a = (item.as_u128() & 0xFFFF) - 0x1000;
    let f = items().iter().find(|(.., asset)| *asset == a).map_or(USER_SETTINGS, |(f, ..)| *f);
    u(f)
}

/// The library's "Dynamic Day".
pub fn library_day_asset() -> Uuid {
    u(0x402)
}

/// The asset of the user's day cycle item.
pub fn day_asset() -> Uuid {
    u(0x503)
}

/// The item the `item` editor scenario opens.
pub fn editor_item() -> Uuid {
    u(0x501 + 0x1000)
}

/// A demo settings asset as it would be downloaded (notation).
pub fn asset_bytes(asset: Uuid) -> Option<Vec<u8>> {
    let n = asset.as_u128();
    if u(n & 0xFFFF) != asset {
        return None;
    }
    defs()
        .into_iter()
        .find(|(id, _)| *id == n & 0xFFFF)
        .map(|(_, v)| format!("<? llsd/notation ?>\n{}", aurora_llsd::to_notation(&v)).into_bytes())
}

fn u(n: u128) -> Uuid {
    Uuid::from_u128(0xE0E0_0000_0000_0000_0000_0000_0000_0000 | n)
}

/// Library owner, root and folders.
const LIB_OWNER: u128 = 0x100;
const LIB_ROOT: u128 = 0x101;
const LIB_ENVIRONMENTS: u128 = 0x102;
const LIB_SKIES: u128 = 0x103;
const LIB_WATER: u128 = 0x104;
const LIB_DAYS: u128 = 0x105;
const LIB_TEXTURES: u128 = 0x106;
/// The user's Settings folder (FT_SETTINGS), under the demo inventory root.
pub const USER_SETTINGS: u128 = 0x110;

/// (folder, item name, settings type, asset).
fn items() -> &'static Vec<(u128, &'static str, SettingsKind, u128)> {
    static TABLE: aurora_i18n::Localized<Vec<(u128, &'static str, SettingsKind, u128)>> = aurora_i18n::Localized::new();
    TABLE.get(|| {
        vec![
            (LIB_SKIES, "A-12AM", SettingsKind::Sky, 0x201),
            (LIB_SKIES, "A-6PM", SettingsKind::Sky, 0x202),
            (LIB_SKIES, aurora_i18n::tr!("demo-env-midday"), SettingsKind::Sky, 0x203),
            (LIB_SKIES, "Coastal Sunset", SettingsKind::Sky, 0x204),
            (LIB_SKIES, "Nacon's Natural Sunset", SettingsKind::Sky, 0x205),
            (LIB_SKIES, "Annan Adored Pink Sky", SettingsKind::Sky, 0x206),
            (LIB_WATER, "Default Water", SettingsKind::Water, 0x301),
            (LIB_WATER, "Murky Water", SettingsKind::Water, 0x302),
            (LIB_WATER, "Clear Water", SettingsKind::Water, 0x303),
            (LIB_DAYS, "Default Day Cycle", SettingsKind::Day, 0x401),
            (LIB_DAYS, "Dynamic Day", SettingsKind::Day, 0x402),
            (USER_SETTINGS, aurora_i18n::tr!("demo-env-my-purple-sky"), SettingsKind::Sky, 0x501),
            (
                USER_SETTINGS,
                aurora_i18n::tr!("demo-env-turquoise-water"),
                SettingsKind::Water,
                0x502,
            ),
            (USER_SETTINGS, aurora_i18n::tr!("demo-env-my-day-cycle"), SettingsKind::Day, 0x503),
        ]
    })
}

fn folder(id: u128, parent: u128, name: &str, t: i32) -> Llsd {
    let parent = if parent == 0 { Uuid::nil() } else { u(parent) };
    llsd_map! {"folder_id" => u(id), "parent_id" => parent, "name" => name, "type_default" => t, "version" => 1}
}

/// Login keys of the library (inventory-lib-root, -lib-owner, -skel-lib).
pub fn library_login(raw: &mut aurora_llsd::Map) {
    raw.insert(
        "inventory-lib-root".into(),
        Llsd::Array(vec![llsd_map! {"folder_id" => u(LIB_ROOT)}]),
    );
    raw.insert(
        "inventory-lib-owner".into(),
        Llsd::Array(vec![llsd_map! {"agent_id" => u(LIB_OWNER)}]),
    );
    raw.insert(
        "inventory-skel-lib".into(),
        Llsd::Array(vec![
            folder(LIB_ROOT, 0, "Library", 8),
            folder(LIB_ENVIRONMENTS, LIB_ROOT, "Environments", -1),
            folder(LIB_SKIES, LIB_ENVIRONMENTS, "Skies", -1),
            folder(LIB_WATER, LIB_ENVIRONMENTS, "Water", -1),
            folder(LIB_DAYS, LIB_ENVIRONMENTS, "Day Cycles", -1),
            folder(LIB_TEXTURES, LIB_ROOT, aurora_i18n::tr!("common-textures"), 0),
        ]),
    );
}

/// The user's Settings folder for the inventory skeleton.
pub fn settings_folder(root: Uuid) -> Llsd {
    llsd_map! {"folder_id" => u(USER_SETTINGS), "parent_id" => root, "name" => aurora_i18n::tr!("demo-env-settings"), "type_default" => 56, "version" => 1}
}

/// FetchInventoryDescendents2 answer for the demo's environment folders.
pub fn folder_contents(folder_id: Uuid, owner: Uuid) -> Option<FolderContents> {
    let n = folder_id.as_u128() & 0xFFFF;
    if !enabled() || u(n) != folder_id || !(LIB_ROOT..=USER_SETTINGS).contains(&n) {
        return None;
    }
    let sub = |id: u128, name: &str| InvFolder {
        id: u(id),
        parent: folder_id,
        name: name.into(),
        type_default: -1,
        version: 2,
        ..Default::default()
    };
    let folders = match n {
        LIB_ROOT => vec![
            sub(LIB_ENVIRONMENTS, "Environments"),
            sub(LIB_TEXTURES, aurora_i18n::tr!("common-textures")),
        ],
        LIB_ENVIRONMENTS => vec![sub(LIB_SKIES, "Skies"), sub(LIB_WATER, "Water"), sub(LIB_DAYS, "Day Cycles")],
        _ => Vec::new(),
    };
    let mut items: Vec<InvItem> = items()
        .iter()
        .filter(|(f, ..)| *f == n)
        .map(|(_, name, kind, a)| InvItem {
            id: u(a + 0x1000),
            parent: folder_id,
            name: (*name).into(),
            desc: String::new(),
            asset_type: AT_SETTINGS,
            inv_type: 25,
            asset_id: u(*a),
            flags: match kind {
                SettingsKind::Sky => 0,
                SettingsKind::Water => 1,
                SettingsKind::Day => 2,
            },
            favorite: false,
            favorite_known: false,
            creator: Uuid::nil(),
            // dated for `order` only: the other scenarios keep their order
            created_at: if matches!(scenario(), "order" | "order-az") {
                1_700_000_000 + *a as i64
            } else {
                0
            },
            owner,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            thumbnail: Uuid::nil(),
            thumbnail_known: false,
            base_mask: 0x7fffffff,
            // "Annan Adored Pink Sky" cannot be transferred: loaded into a
            // day, it asks to make the day no-transfer (SettingsMakeNoTrans)
            owner_mask: if *a == 0x206 { 0x7fffffff & !0x2000 } else { 0x7fffffff },
            last_owner: uuid::Uuid::nil(),
            group_id: uuid::Uuid::nil(),
            group_owned: false,
            sale_type: 0,
            sale_price: 0,
        })
        .collect();
    // Distinct assets, too: the selector deduplicates inventory copies.
    if scenario() == "photo-list"
        && n == LIB_SKIES
        && let Some(sky) = items.first().cloned()
    {
        items.extend((0..40).map(|i| InvItem {
            id: u(0x6000 + i),
            asset_id: u(0x7000 + i),
            name: format!("{} {:02}", aurora_i18n::tr!("demo-env-midday"), i + 1),
            ..sky.clone()
        }));
    }
    Some(FolderContents {
        folder_id,
        owner_id: owner,
        version: 2,
        folders,
        items,
    })
}

fn arr(v: &[f32]) -> Llsd {
    Llsd::Array(v.iter().map(|x| Llsd::Real(*x as f64)).collect())
}

/// A classic sky (LLSettingsSky keys) with the sun towards `sun`.
fn sky(sun: Vec3, sunlight: [f32; 3], horizon: [f32; 3], density: [f32; 3], haze: f32, gamma: f32) -> Llsd {
    let q = Quat::from_rotation_arc(Vec3::X, sun.normalize());
    let m = Quat::from_rotation_arc(Vec3::X, -sun.normalize());
    llsd_map! {
        "type" => "sky",
        "sun_rotation" => arr(&[q.x, q.y, q.z, q.w]),
        "moon_rotation" => arr(&[m.x, m.y, m.z, m.w]),
        "sunlight_color" => arr(&sunlight),
        "star_brightness" => 250.0,
        "gamma" => gamma,
        "cloud_shadow" => 0.35,
        "legacy_haze" => llsd_map! {
            "blue_horizon" => arr(&horizon),
            "blue_density" => arr(&density),
            "ambient" => arr(&[0.35, 0.33, 0.38]),
            "haze_density" => haze,
            "haze_horizon" => 0.19,
            "density_multiplier" => 0.00018,
            "distance_multiplier" => 0.8,
        },
    }
}

fn water(fog: [f32; 3], density: f32) -> Llsd {
    llsd_map! {
        "type" => "water",
        "water_fog_color" => arr(&fog),
        "water_fog_density" => density,
        "underwater_fog_mod" => 0.25,
        "fresnel_scale" => 0.4,
        "fresnel_offset" => 0.5,
    }
}

fn day(keys: &[(f32, Llsd)], water_frame: Llsd) -> Llsd {
    let mut frames = aurora_llsd::Map::new();
    let mut sky_track = Vec::new();
    for (i, (pos, frame)) in keys.iter().enumerate() {
        let name = format!("sky{i}");
        frames.insert(name.clone(), frame.clone());
        sky_track.push(llsd_map! {"key_keyframe" => *pos, "key_name" => name});
    }
    frames.insert("water".into(), water_frame);
    llsd_map! {
        "type" => "daycycle",
        // as a viewer saves them (LLSettingsBase::saveValuesToLLSD)
        "flags" => 0,
        "frames" => Llsd::Map(frames),
        "tracks" => Llsd::Array(vec![
            Llsd::Array(vec![llsd_map! {"key_keyframe" => 0.0, "key_name" => "water"}]),
            Llsd::Array(sky_track),
        ]),
    }
}

fn midnight() -> Llsd {
    sky(
        Vec3::new(0.2, 0.1, -0.97),
        [0.1, 0.12, 0.25],
        [0.05, 0.08, 0.2],
        [0.02, 0.04, 0.12],
        0.4,
        1.0,
    )
}

fn noon() -> Llsd {
    sky(
        Vec3::new(0.3, 0.2, 0.93),
        [0.9, 0.9, 0.85],
        [0.25, 0.45, 0.8],
        [0.25, 0.45, 0.76],
        0.7,
        1.0,
    )
}

fn sunset() -> Llsd {
    sky(
        Vec3::new(-0.96, 0.1, 0.15),
        [1.6, 0.7, 0.3],
        [0.9, 0.45, 0.3],
        [0.2, 0.25, 0.5],
        0.9,
        1.0,
    )
}

/// Settings assets of the demo items (parsed like downloaded ones), with
/// their settings maps. The editors' scenarios also get a stand-in for
/// Firestorm's default day asset (the library's "Default Day Cycle"): the
/// day cycle editor starts a new day from it.
pub fn settings_assets() -> Vec<(Uuid, Settings, Llsd)> {
    let mut defs = defs();
    if editor().is_some()
        && let Some((_, v)) = defs.iter().find(|(n, _)| *n == 0x401)
    {
        let mut v = v.clone();
        v.insert("name", "Default Day Cycle");
        defs.push((crate::world::eep::DEFAULT_DAY_ASSET.as_u128(), v));
    }
    defs.into_iter()
        .filter_map(|(n, v)| {
            let id = if n > 0xFFFF { Uuid::from_u128(n) } else { u(n) };
            Settings::from_llsd(&v).map(|s| (id, s, v))
        })
        .collect()
}

fn defs() -> Vec<(u128, Llsd)> {
    let mut purple = sky(
        Vec3::new(0.4, -0.3, 0.5),
        [1.0, 0.7, 1.4],
        [0.55, 0.35, 0.95],
        [0.4, 0.2, 0.7],
        0.8,
        1.0,
    );
    // keys the editors do not show, kept when the item is saved
    purple.insert("name", aurora_i18n::tr!("demo-env-my-purple-sky"));
    purple.insert("rayleigh_config", Llsd::Array(vec![llsd_map! {"exp_term" => 1.0, "width" => 0.0}]));
    let mut settings = vec![
        (0x201, midnight()),
        (
            0x202,
            sky(
                Vec3::new(-0.9, -0.2, 0.3),
                [1.4, 0.9, 0.5],
                [0.7, 0.5, 0.45],
                [0.25, 0.35, 0.6],
                0.8,
                1.0,
            ),
        ),
        (0x203, noon()),
        (0x204, sunset()),
        (
            0x205,
            sky(
                Vec3::new(-0.97, 0.0, 0.08),
                [1.8, 0.6, 0.2],
                [1.0, 0.5, 0.2],
                [0.3, 0.2, 0.35],
                1.2,
                1.1,
            ),
        ),
        (
            0x206,
            sky(
                Vec3::new(0.5, 0.5, 0.6),
                [1.2, 0.8, 1.0],
                [1.0, 0.55, 0.8],
                [0.6, 0.3, 0.6],
                1.0,
                1.2,
            ),
        ),
        (0x301, water([0.0156, 0.149, 0.2509], 2.0)),
        (0x302, water([0.2, 0.22, 0.08], 12.0)),
        (0x303, water([0.1, 0.4, 0.5], 0.5)),
        (
            0x401,
            day(
                &[(0.0, midnight()), (0.25, sunset()), (0.5, noon()), (0.75, sunset())],
                water([0.0156, 0.149, 0.2509], 2.0),
            ),
        ),
        (0x402, day(&[(0.0, sunset()), (0.5, noon())], water([0.05, 0.35, 0.4], 3.0))),
        (0x501, purple.clone()),
        (0x502, water([0.05, 0.45, 0.45], 1.5)),
        // the user's day: midnight, the purple sky in the morning, noon, sunset
        (
            0x503,
            day(
                &[(0.0, midnight()), (0.25, purple), (0.5, noon()), (0.75, sunset())],
                water([0.05, 0.45, 0.45], 1.5),
            ),
        ),
    ];
    if scenario() == "photo-list" {
        settings.extend((0..40).map(|i| (0x7000 + i, noon())));
    }
    settings
}

/// A scripted step of the scenario.
#[derive(Debug, Clone, Copy)]
pub enum Step {
    /// Open the selector (and "Personal lighting").
    Open {
        lighting: bool,
    },
    Pick(SettingsKind, Uuid),
    /// The > arrow of a list.
    Next(SettingsKind),
    Shared,
    /// "Personal lighting": brightness and a lower sun.
    EditLighting,
    /// Drop the list down.
    OpenList(SettingsKind),
    /// The photo's own environment list, with enough entries to scroll.
    PhotoList,
    /// Type into the open list's search field.
    Search(SettingsKind, &'static str),
    /// Turn the lists' A–Z switch on.
    ListsByName,
}

pub fn step(frame: u64) -> Option<Step> {
    // the selector's own scenario only (About Land and the editors just
    // need the items)
    if !select_enabled() {
        return None;
    }
    let lighting = matches!(scenario(), "lighting" | "lighting-shared");
    if scenario() == "photo-list" {
        return (frame == 900).then_some(Step::PhotoList);
    }
    let s = match frame {
        30 => Step::Open { lighting },
        2490 if scenario() == "order-az" => Step::ListsByName,
        2400 if scenario() == "list-picked" => Step::Pick(SettingsKind::Sky, u(0x204)),
        2500 if matches!(
            scenario(),
            "list" | "list-picked" | "search" | "search-none" | "search-back" | "order" | "order-az"
        ) =>
        {
            Step::OpenList(SettingsKind::Sky)
        }
        2510 if scenario() == "search" => Step::Search(SettingsKind::Sky, "sunset"),
        2510 if scenario() == "search-none" => Step::Search(SettingsKind::Sky, "zzz no sky has a name as long as this one"),
        2510 if scenario() == "search-back" => Step::Search(SettingsKind::Sky, "zzz"),
        2520 if scenario() == "search-back" => Step::Search(SettingsKind::Sky, ""),
        _ if matches!(
            scenario(),
            "list" | "list-picked" | "search" | "search-none" | "search-back" | "order" | "order-az"
        ) =>
        {
            return None;
        }
        2600 => Step::Pick(SettingsKind::Sky, u(0x204)),
        2900 if lighting => Step::EditLighting,
        3300 if scenario() == "lighting-shared" => Step::Shared,
        2900 => Step::Pick(SettingsKind::Water, u(0x302)),
        3200 if !lighting => Step::Next(SettingsKind::Sky),
        3500 if !lighting => Step::Pick(SettingsKind::Day, u(0x402)),
        3800 if !lighting => Step::Shared,
        _ => return None,
    };
    log::info!("demo environment selector: frame {frame}: {s:?}");
    Some(s)
}

/// The edit of [`Step::EditLighting`].
pub fn edit_lighting(s: &mut SkyFrame) -> bool {
    s.gamma = 1.6;
    s.haze_density = 2.0;
    s.sun_rotation = crate::ui::environment::rotation_from(250.0, 12.0);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_assets_parse_with_the_right_types() {
        let assets = settings_assets();
        assert_eq!(assets.len(), items().len());
        for (_, _, kind, a) in items() {
            let s = assets.iter().find(|(id, ..)| *id == u(*a)).map(|(_, s, _)| s);
            let ok = match (kind, s) {
                (SettingsKind::Sky, Some(Settings::Sky(_))) | (SettingsKind::Water, Some(Settings::Water(_))) => true,
                (SettingsKind::Day, Some(Settings::Day(d))) => d.is_valid(),
                _ => false,
            };
            assert!(ok, "{a:x}");
        }
    }

    #[test]
    fn env_keys_take_a_letter_then_hdr_and_a_frame_in_any_order() {
        let keys = |letter, hdr, frame| EnvKeys { letter, hdr, frame };
        assert_eq!(parse_env_keys("x"), keys('x', false, 300));
        assert_eq!(parse_env_keys("X:hdr"), keys('x', true, 300));
        assert_eq!(parse_env_keys("y:hdr:900"), keys('y', true, 900));
        assert_eq!(parse_env_keys("y: 900 : HDR"), keys('y', true, 900));
        assert_eq!(parse_env_keys("u:soon"), keys('u', false, 300));
        assert_eq!(parse_env_keys(""), keys('y', false, 300));
    }
}

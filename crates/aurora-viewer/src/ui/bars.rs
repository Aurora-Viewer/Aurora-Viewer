// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/fsnearbychathub.cpp, newview/fsnearbychathub.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llagent.cpp, newview/llagent.h, newview/llagentui.cpp,
//   newview/llagentui.h, newview/llfloaterabout.cpp, newview/llfloaterabout.h,
//   newview/llfloatergridstatus.cpp, newview/llfloatergridstatus.h,
//   llui/llfloaterreg.cpp, llui/llfloaterreg.h, newview/llfloaterreporter.cpp,
//   newview/llfloaterreporter.h, newview/llfloaterworldmap.cpp,
//   newview/llfloaterworldmap.h, newview/lllocationinputctrl.cpp,
//   newview/lllocationinputctrl.h, newview/llstatusbar.cpp,
//   newview/llstatusbar.h, llui/lltoolbar.cpp, llui/lltoolbar.h,
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h, llui/llurlregistry.cpp,
//   llui/llurlregistry.h, newview/llviewermenu.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Liny Odell (Phoenix, quickjump), Arrehn Oberlander
//     (fly override), Ansariel Hiller (FS:Ansariel, FIRE-14482, frame rate in
//     the status bar) and Beq Janus (its colors)
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Tonya Souther (auto reply modes) and PanteraPolnocy
//     (refusal modes, ad-hoc conference options)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Firestorm-like chrome: menu/status bar and navigation bar at the top,
//! chat input + feature buttons at the bottom. Flat, skinnable via
//! `skin::Layout` and the theme palette. Aurora's top bar, glass islands
//! over the world, is in `islands.rs` and `place.rs`; these full-width bars
//! are its Firestorm look (Preferences › Aurora).

pub mod chat_bar;
pub(crate) mod chrome;
pub(crate) mod clock;
pub(crate) mod demo;
pub mod dock;
pub mod favorites;
mod graphics;
pub mod islands;
pub(crate) mod location_popup;
mod location_suggest;
pub(crate) mod place;
pub mod side;
pub(crate) mod sizing;
pub(crate) mod top;
mod tp_list;

use super::Panels;
use super::icons::Icons;
use super::menu;
use super::skin::Layout;
use crate::theme::Palette;
use crate::world::tphistory::HistoryItem;
use egui::{Color32, RichText, Vec2};

/// Advanced › Admin's entries (menu_viewer.xml, the Admin menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminAction {
    TakeCopy,
    ForceOwnerToMe,
    ForceOwnerPermissive,
    Delete,
    Lock,
    AssetIds,
    ParcelForceOwnerToMe,
    ClaimPublicLand,
    SaveRegionState,
}

#[derive(Default)]
pub enum BarAction {
    /// The wolf menu's Vehicles entry (`ui::vehicle_hud::submenu`).
    VehicleHud(crate::vehicle_hud::Action),
    ToggleAddressBar,
    VrView(crate::camera::VrView),
    IkEdit,
    Poser,
    /// Build › Edit particles (Object.EditParticles).
    EditParticles,
    /// Build › Save back to object contents (Tools.SaveToObjectInventory).
    SaveToObjectContents,
    /// Build › Options: the switches as the menu left them.
    BuildOptions(crate::build::MenuOptions),
    /// Build › Options › Default permissions (the Legacy Viewer's "Set
    /// Default Permissions...", Floater.ToggleOrBringToFront perms_default).
    DefaultPermissions,
    Portals,
    CheckUpdates,
    ReportBug,
    /// The bug button's right click: the viewer's version to the clipboard,
    /// silently, for a report or a chat.
    CopyVersion,
    /// Help › Report Abuse (LLFloaterReporter::showFromMenu).
    ReportAbuse,
    /// Help › Server release notes (LLFloaterAbout's release notes link).
    ServerReleaseNotes,
    /// Contents › Message of the day: the login message again in the
    /// nearby chat (Advanced.ToggleHUDInfo "motd").
    MessageOfTheDay,
    /// Same import chooser toggle as the configurable Import shortcut.
    Import,
    ImportType(crate::imports::Choice),
    /// The toolbar's "Import bar": the quick import bar, shown or hidden,
    /// whatever the Import menu entry opens.
    ImportBar,
    /// The toolbar's "Advanced import": the import window in its folder
    /// mode, with every option, and no file chooser.
    ImportAdvanced,
    /// The toolbar's "Import settings": the quick import bar's Settings.
    ImportSettings,
    /// Advanced › Media streams backup (Streamlist.xml_import / xml_export).
    ImportStreamList,
    ExportStreamList,
    BlenderLive,
    ShowHuds(bool),
    HudZoom(f32),
    #[default]
    None,
    /// ShowBanLines: 0 hidden, 1 on collision, 2 on proximity.
    BanLines(u8),
    /// Build floater: 0 toggle, 1 edit, 2 create, 3 land, 4 camera, 5 move.
    Build(u8),
    /// A Build toolbar button, as [`BarAction::Build`]: lit, it closes its
    /// window (BuildTool::bar_click).
    BuildButton(u8),
    Logout,
    Quit,
    TeleportHome,
    /// World › Set Home to Here, or the home buttons' right click
    /// (World.SetHomeLocation).
    SetHome,
    ToggleFly,
    /// Me › Fly override (Legacy Viewer FSAlwaysFly, Ctrl+Alt+V).
    ToggleFlyOverride,
    /// The toolbar's Snapshot to disk (File.TakeSnapshotToDisk).
    PhotoToDisk,
    /// The menu's Photo, as its Ctrl+Shift+S (Take Snapshot, `Floater.Show`
    /// snapshot): opens the photo window, or brings it forward.
    PhotoWindow,
    /// The toolbar's Photo button (the snapshot command, `Floater.Toggle`):
    /// the photo window of the chosen style opened or closed.
    PhotoToggle,
    /// The toolbar's Photo roll: the reel's quick view on its newest photo.
    PhotoRoll,
    /// The toolbar's 360° snapshot (Floater.ToggleOrBringToFront
    /// 360capture): the photo window in its 360° format, or closed when it
    /// is already open in it.
    Photo360,
    /// The toolbar's Gaming mode, on or off (app/gaming_mode.rs).
    ToggleGamingMode,
    /// Our profile on its Picks tab, or closed when Picks is shown
    /// (Avatar.TogglePicks, llviewermenu.cpp).
    MyPicks,
    /// The nearby chat bar put away or brought back with the keyboard
    /// (MainChatbarVisible, FSNearbyChat::onDefaultChatBarButtonClicked).
    ToggleChatBar,
    /// Show Friends Only switched (RFO, FSRenderFriendsOnly).
    ToggleFriendsOnly,
    ToggleNameTags,
    /// The toolbar's HUDs button: Show HUDs switched.
    ToggleHuds,
    ToggleMoveLock,
    /// Me › Quickjump (Self.toggleIgnorePreJump, FSIgnoreFinishAnimation).
    ToggleQuickjump,
    /// Toolbar `face_nearest_avatar`, Me › Face nearest avatar
    /// (Avatar.FaceNearest).
    FaceNearestAvatar,
    /// Advanced › Quiet photos (PlayModeUISndSnapshot).
    ToggleQuietSnapshots,
    /// Advanced › Animation Speed: global session-only keyframe rate.
    AnimationSpeed(f32),
    /// Advanced › Animation Speed: local-avatar slow motion.
    ToggleSlowMotionAnimations,
    /// Advanced › Release Keys (Tools.ReleaseKeys).
    ReleaseKeys,
    /// Advanced › Request Admin Status (true) / Leave Admin Status (false).
    AdminStatus(bool),
    Admin(AdminAction),
    ToggleWaterWalk,
    ToggleAoMini,
    ToggleSwimming,
    MoveLockOptions,
    MovementEnhancer,
    ToggleMouselook,
    SitGround,
    StandUp,
    ResetCamera,
    /// Teleport history (navigation bar arrows).
    TeleportBack,
    TeleportForward,
    /// A place of the arrows' list, by its index in the session's history.
    TeleportHistoryItem(usize),
    /// Voice light clicked: open "Sound and voice".
    VoicePrefs,
    /// Location typed or pasted in the navigation bar (SLURL, Region/x/y/z...).
    TeleportTo(String),
    /// A landmark chosen in the location field's suggestions, by its asset.
    TeleportLandmark(uuid::Uuid),
    /// A click on an inventory item's button (`toolbar::items`): what the
    /// item does, a landmark's teleport or an environment for the agent.
    InventoryItem(String),
    /// A place of the teleport history chosen in the location field's
    /// suggestions (teleportViaLocation: the history does not move).
    TeleportPlace {
        region: String,
        handle: aurora_net::RegionHandle,
        position: glam::Vec3,
    },
    /// The exact visit selected in the place menu, including its grid.
    TeleportSavedPlace(HistoryItem),
    /// Communicate > Online status changed.
    SetStatus(crate::world::status::StatusModes),
    /// Open Preferences on the auto-reply texts.
    AutoReplyPrefs,
    /// Me > Profile.
    MyProfile,
    /// The toolbar's Profile: our profile, or closed when it is shown
    /// (Avatar.ToggleMyProfile, llviewermenu.cpp).
    ToggleMyProfile,
    /// The toolbar's Poser, Report abuse and Marketplace listings: the
    /// window, or closed when it is shown (Floater.Toggle,
    /// Floater.ToggleOrBringToFront, Marketplace.Toggle; commands.xml).
    TogglePoser,
    ToggleReportAbuse,
    ToggleMarketplaceListings,
    /// Communicate › Contacts: the Contacts tab of Conversations, or its
    /// torn-off window (menu_viewer.xml, Floater.Toggle imcontacts).
    Contacts,
    /// World › Environment › Use shared environments
    /// (setSharedEnvironment: drops every local choice).
    SharedEnvironment,
    /// The top bar's "Clouds paused" chip: let the clouds move again.
    ResumeClouds,
    /// World › Environment › New sky / water / day cycle (World.EnvPreset
    /// new_sky, new_water, new_day_cycle).
    NewEnvironment(crate::world::env_select::SettingsKind),
    /// World › Environment › Aurora Weather: its window (testers looked
    /// for the weather there, beside Personal lighting).
    AuroraWeather,
    /// World › Teleport history (ToggleTeleportHistory, Alt+H).
    TeleportHistory,
    /// The balance, or Me › Buy L$ (LLStatusBar::onClickBuyCurrency).
    BuyCurrency,
    /// The balance shown or hidden (its right click, the account island's).
    ShowBalance(bool),
    /// "L$ received" and "L$ spent" under the balance, from its menu.
    BalanceRows(super::balance_gains::Shown),
    /// Me › Double-click on the ground (Firestorm's "DoubleClick Teleport"
    /// of its movement menu, Advanced.SetDoubleClickAction).
    SetDoubleClick(crate::autopilot::DoubleClick),
    /// World › SL Marketplace (FSLoadSLMarketplace).
    Marketplace,
    /// Me › Marketplace listings (menu_viewer.xml "MarketplaceListings").
    MarketplaceListings,
    /// World › Landmark this Place (World.CreateLandmark).
    CreateLandmark,
    LandmarkStar(StarAction),
    /// The settings of the place island, from its right-click menu.
    PlaceBar {
        stretch: bool,
        rights_text: bool,
    },
    /// The bug report button shown or hidden (the menu island's right click).
    ShowBugButton(bool),
    /// A click in the favourites (`favorites.rs`).
    Favorite(favorites::FavAction),
    /// The system island's right click: what it shows, the traffic
    /// indicator, a graphics or camera preset, the windows it opens.
    SystemIsland(crate::settings::SystemIsland),
    NetStats(bool),
    GraphicsPreset(crate::graphics_presets::Preset),
    SavedGraphicsPreset(String),
    FpsCap(bool),
    CameraPreset(crate::camera::CameraPreset),
    GraphicsPreferences,
    /// The camera or movement controls (`ui::controls::request`).
    Controls {
        movement: bool,
        toggle: bool,
    },
    /// Performance on its Network section (`perf::show_network`).
    NetworkGraph,
    /// The toolbar's "Toolbar buttons" window.
    CustomizeBars,
    /// The toolbar's Stop Animations (Firestorm's stop_animations command).
    StopAnimations,
    ResyncAnimations,
    /// Show User Interface (Alt+Shift+U), and hiding it once confirmed.
    ToggleInterface,
    HideInterface,
    /// Advanced › Rendering features › UI (Ctrl+Alt+F1): the whole
    /// interface drawn or not (#4092).
    ToggleUiFeature,
    /// Immersive mode (#859): the interface hidden but the chat.
    ToggleImmersive,
    /// The HUDs shown or hidden in immersive mode (#1190).
    ImmersiveHuds(bool),
    /// World › World tooltips: the three checks, as they are now.
    HoverTips(HoverTipsMenu),
    WorldOverlays(crate::world::beacons::Overlays),
    ShowTransparency,
    /// Advanced › Rendering types: what is not drawn, and whether the
    /// particles are hidden (their own switch, World › Show more).
    RenderTypes(crate::scene::render_types::Hidden, bool),
    OwnedLand,
    /// World › My Linden Home (LLWorldLindenHome).
    LindenHome,
}

/// How the islands of Aurora's top bar are set (Preferences › Interface).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IslandsLook {
    /// The place island reaches the account island.
    pub stretch: bool,
    /// The parcel rights are named when there is room.
    pub rights_text: bool,
}

/// The frame rate the frames are held to, for the frame rate's colour: the
/// FPS limit when it is on, or the screen's rate under vsync when that is
/// lower (FIRE-14482, LLStatusBar::refresh, indra/newview/llstatusbar.cpp).
/// None when nothing holds them (#5982). Aurora adds the rate power saving
/// lowers the frames to (`power`, its own limits of Preferences › Graphics,
/// `power_saving::lowering`), which Firestorm has no setting for. Nothing
/// else counts, as in Firestorm: the background cap, `--fps-limit`, another
/// viewer in front and gaming mode slow the frames without changing the
/// colour's target.
pub fn fps_target(cap: bool, limit: u32, vsync: bool, screen_hz: f32, power: Option<u32>) -> Option<f32> {
    let limit = (cap && limit > 0).then_some(limit as f32);
    let screen = (vsync && screen_hz.is_finite() && screen_hz > 0.0).then_some(screen_hz);
    let power = power.map(|fps| fps as f32);
    [limit, screen, power].into_iter().flatten().reduce(f32::min)
}

pub struct StatusInfo<'a> {
    pub location_hidden: bool,
    pub show_bug_report: bool,
    pub show_huds: bool,
    /// The keys of World › HUDs › Show HUDs.
    pub hud_keys: String,
    pub hud_zoom: f32,
    pub region: &'a str,
    /// Parcel the agent stands on (may be empty).
    pub parcel: &'a str,
    /// Destinations of the back / forward arrows (None = disabled).
    pub tp_back: Option<String>,
    pub tp_forward: Option<String>,
    /// Every place of the session, for the arrows' list.
    pub tp_session: crate::world::tphistory::Session<'a>,
    /// The landmarks the location field suggests by name.
    pub landmarks: std::sync::Arc<[crate::world::landmarks::Named]>,
    pub maturity: &'a str,
    pub position: glam::Vec3,
    pub fps: f32,
    /// While DLSS frame generation shows frames: the frames shown and the
    /// frames drawn a second (aurora_render::dlss_fg_status). The bars then
    /// show the frames shown, marked FG, and their hover both.
    pub fg_rates: Option<(f32, f32)>,
    pub flying: bool,
    pub seated: bool,
    /// The clouds are paused (Pause clouds) while the photo window is
    /// closed: a chip that resumes them.
    pub clouds_paused: bool,
    pub ping_ms: u32,
    pub balance: Option<i32>,
    /// The balance shown (`show_balance`, #1340).
    pub show_balance: bool,
    /// The L$ gained and spent, under the balance.
    pub balance_gains: Vec<super::balance_gains::GainRow>,
    /// The balance's colour this frame: it flashes when a row lands.
    pub balance_ink: Color32,
    /// The switches of those rows, for the balance's menu.
    pub balance_rows: super::balance_gains::Shown,
    /// Voice connection light and its explanation.
    pub voice: (crate::voice::VoiceLight, String),
    /// SLURL of the current position (shown when the location is edited).
    pub slurl: String,
    /// Online status modes (away, do not disturb, autoresponse...).
    pub status: crate::world::status::StatusModes,
    /// ShowBanLines mode (World › Ban lines).
    pub ban_lines: u8,
    /// The vehicle instruments' choices (wolf menu › Vehicles).
    pub vehicle_hud: crate::vehicle_hud::Prefs,
    /// Abilities of the current parcel (right end of the location field).
    pub parcel_icons: Vec<super::parcel_icons::ParcelIcon>,
    /// A local environment is shown (selector, preset, personal lighting).
    pub local_env: bool,
    /// The keys of World › Environment's shortcuts, by `Panels::time_of_day`
    /// (0 Use shared environment; the legacy midday has none).
    pub env_keys: [String; 6],
    /// What a double click on the ground does (Me › Double-click on the ground).
    pub double_click: crate::autopilot::DoubleClick,
    /// Quickjump is on (Me › Quickjump).
    pub quickjump: bool,
    /// Show Friends Only is on (World › Show Friends only).
    pub friends_only: bool,
    pub show_name_tags: bool,
    /// The fly override is on (Me › Fly override).
    pub fly_override: bool,
    /// Photos are taken without the shutter sound nor the snapshot
    /// animation (Advanced › Quiet photos).
    pub quiet_snapshots: bool,
    pub animation_speed: f32,
    pub slow_motion_animations: bool,
    /// A script holds a control and no RLVa lock forbids letting it go:
    /// Advanced › Release Keys is enabled (`app::release_keys::enabled`).
    pub release_keys: bool,
    /// The grid has a Marketplace (World › SL Marketplace is shown only on
    /// the Second Life grids, GridCheck "secondlife").
    pub marketplace: bool,
    /// The grid has an Avatar Welcome Pack (Me › Avatar Welcome Pack… is
    /// shown only then, GridFeatureCheck avatar_picker).
    pub avatar_welcome: bool,
    /// World › My Linden Home is shown (GridCheck "secondlife").
    pub linden_home: bool,
    /// The grid has a Destination Guide (World › Destinations is shown only
    /// then, GridFeatureCheck destination_guide).
    pub destinations: bool,
    /// The landmark lying on the agent's parcel (hasParcelLandmark): the
    /// star is lit and World › Landmark this place greyed out.
    pub parcel_landmark: Option<super::landmark_create::ParcelLandmark>,
    /// The agent's region allows setting home there
    /// (World.EnableSetHomeLocation).
    pub can_set_home: bool,
    /// RLVa leaves Teleport Home allowed (the Home buttons of the
    /// navigation bar and of LLFloaterWorldMap).
    pub can_go_home: bool,
    /// The Teleport Home menu entry (LLWorldEnableTeleportHome): greyed
    /// under either @tplm or @tploc.
    pub home_entry: bool,
    /// The agent's region has a ServerReleaseNotes page (Help › Server
    /// release notes) and a SimConsoleAsync console (Advanced › Region
    /// console, estate managers).
    pub release_notes: bool,
    pub region_console: bool,
    /// The god level the region gave us: Advanced › Request / Leave Admin
    /// Status.
    pub god_level: u8,
    /// Objects are selected: Admin › Object's entries act on them.
    pub admin_objects: bool,
    /// The region answers GodlikeMessage and StateSave: OpenSim ignores
    /// both (no handler in LLClientView's subscribers), so Get Asset IDs,
    /// Claim Public Land and Save Region State are left out there.
    pub admin_requests: bool,
    /// The grid sent a message at login (Contents › Message of the day).
    pub motd: bool,
    /// The help page of the grid info (OpenSim), with the grid's name:
    /// Help › Knowledge base shows only with one.
    pub grid_help: Option<GridHelp>,
    /// Firestorm's full-width bars (Preferences › Aurora) instead of the
    /// islands.
    pub classic_bars: bool,
    pub islands: IslandsLook,
    /// Our name and profile picture (the account island).
    pub own_name: &'a str,
    pub own_pic: Option<&'a egui::TextureHandle>,
    /// The last places of the teleport history, newest first, without the
    /// one we are in (the place menu).
    pub recent: Vec<HistoryItem>,
    /// The favourites and where they live.
    pub favorites: &'a favorites::View,
    /// What the system island shows, the traffic indicator, the
    /// network's samples and the share of packets lost last second.
    pub system_island: crate::settings::SystemIsland,
    pub net_stats: bool,
    pub perf: &'a super::perf::PerfData,
    pub net_loss: f32,
    /// The graphics and camera presets in use (None: custom).
    pub graphics_preset: Option<crate::graphics_presets::Preset>,
    pub graphics_saved: Vec<(String, bool)>,
    pub fps_cap: bool,
    pub fps_limit: u32,
    /// The frame rate the frames are held to (`fps_target`): the frame rate's
    /// readout is teal once it reaches it.
    pub fps_target: Option<f32>,
    pub camera_preset: crate::camera::CameraPreset,
    /// The interface hidden (an edge brought the islands back), and the
    /// keys of its shortcut.
    pub interface_hidden: bool,
    pub interface_keys: String,
    pub ik_keys: String,
    /// Build › Edit particles applies: an object we own is selected
    /// (Object.EnableEditParticles).
    pub edit_particles: bool,
    /// Build › Save back to object contents applies: the selection was
    /// rezzed from an object's contents (Tools.EnableSaveToObjectInventory).
    pub save_to_contents: bool,
    /// Build > Options: the selection filters and displays.
    pub build_options: crate::build::MenuOptions,
    pub health: HealthMenu,
    pub hover_tips: HoverTipsMenu,
    pub world_overlays: crate::world::beacons::Overlays,
    pub show_transparency: bool,
    /// Advanced › Rendering types (not saved), and the keys of each row's
    /// shortcut, in the order of `RENDER_TYPE_ACTIONS`.
    pub hidden_types: crate::scene::render_types::Hidden,
    pub render_type_keys: [String; 10],
    /// The keys of Advanced › Rendering features › UI.
    pub ui_feature_keys: String,
    /// The conversations' thumbnails at the top right (#1134): how many,
    /// 0 for none (`thumbnails::reserve_top`).
    pub conversation_thumbnails: usize,
    /// Preferences › Chat: they scroll with arrows (#3552), else a "+N"
    /// slot lists those that do not fit.
    pub conversation_thumbnails_scroll: bool,
    /// The states behind the menu rows of toolbar commands.
    pub toggles: MenuToggles,
}

/// What the toolbar buttons keep in `ToolbarUi` and the menus tick too.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuToggles {
    pub picks: bool,
    pub swimming: bool,
    pub water_walk: bool,
    pub chat_bar: bool,
    pub gaming_mode: bool,
    pub photo_roll_empty: bool,
}

/// Help › Knowledge base, the Legacy Viewer's "[CURRENT_GRID] Help": the
/// grid's name (at the right end of the row) and its help page.
#[derive(Debug, Clone, PartialEq)]
pub struct GridHelp {
    pub grid: String,
    pub url: String,
}

/// World › World tooltips: the Legacy Viewer's Show Tips, Show Land
/// Tooltips and Show Tips On All Objects.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HoverTipsMenu {
    pub enabled: bool,
    pub land: bool,
    pub all_objects: bool,
}

/// What Me › Avatar health needs: our avatar (its skeleton resets) and the
/// keys of its shortcuts, as the menus write them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealthMenu {
    pub me: uuid::Uuid,
    pub stop_keys: String,
    pub rebake_keys: String,
    pub refresh_keys: String,
    pub resync_keys: String,
}

/// The navigation bar's star (LLLocationInputCtrl's add landmark button).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StarAction {
    AddFavorite,
    AddLandmark,
    /// The Create Landmark window.
    MoreOptions,
    /// The lit star: edit the parcel's landmark.
    Edit(uuid::Uuid),
}

pub fn maturity_name(sim_access: u8) -> &'static str {
    match sim_access {
        13 => aurora_i18n::tr!("common-general"),
        21 => aurora_i18n::tr!("common-moderate"),
        42 => aurora_i18n::tr!("common-adult"),
        _ => "",
    }
}

/// Frame of the top and bottom bars: the `bar` color at the panels'
/// opacity, over the windows' blur (`widgets::finish_bar_glass`).
fn bar_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(super::surface_opacity::frame_fill(
            p,
            Color32::from_rgba_unmultiplied(p.bar.r(), p.bar.g(), p.bar.b(), p.panel_alpha),
            super::surface_opacity::bars(),
        ))
        .inner_margin(egui::Margin::symmetric(6, 0))
}

/// Slot and icon size shared by the buttons of the top bar, so they sit at
/// a regular pitch whatever they draw.
const TOP_SLOT: Vec2 = Vec2::new(22.0, 20.0);
const TOP_ICON: f32 = 16.0;

fn icon_button_response(ui: &mut egui::Ui, p: &Palette, icons: &Icons, icon: &str, tip: &str, size: f32) -> egui::Response {
    icon_button_greyable(ui, p, icons, icon, tip, size, true).0
}

/// An icon button whose left click may be greyed (an RLVa restriction)
/// while its right-click menu stays: the response, and whether it was
/// clicked while enabled.
fn icon_button_greyable(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    icon: &str,
    tip: &str,
    size: f32,
    enabled: bool,
) -> (egui::Response, bool) {
    let (rect, resp) = ui.allocate_exact_size(TOP_SLOT, egui::Sense::click());
    let hot = resp.hovered() && enabled;
    if hot {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    if let Some(t) = icons.get(icon) {
        let tint = if !enabled {
            p.muted_dim
        } else if hot {
            p.ink
        } else {
            p.muted
        };
        let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(size));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    let clicked = enabled && resp.clicked();
    (resp.on_hover_text(tip), clicked)
}

/// The right click of a home button: World › Set Home to Here, offered by
/// the same rule; true when chosen.
pub(super) fn home_menu(resp: &egui::Response, p: &Palette, can_set_home: bool) -> bool {
    let p = &p.window();
    let mut set = false;
    menu::context_menu(resp, p, |ui| {
        set = menu::item_if(ui, p, "home-check", aurora_i18n::tr!("world-set-home-here"), can_set_home);
    });
    set
}

/// "Show the L$ balance" alone. The Legacy Viewer keeps it in the status
/// bar's right click (menu_hide_navbar.xml), which is still there once the
/// balance is hidden; here the online status block's right click carries it
/// too (its left click a toggle of its own, `islands::account_part`), since
/// a hidden balance block is not drawn and has no right click.
pub(super) fn balance_switch(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, action: &mut BarAction) {
    let shown = st.show_balance;
    if menu::check(ui, p, "coin-filled", aurora_i18n::tr!("ui-bars-show-balance"), shown, true) {
        *action = BarAction::ShowBalance(!shown);
    }
}

/// The balance's right click (the account island's in the islands): the
/// Legacy Viewer's "Show Currency Balance" of its status bar menu
/// (menu_hide_navbar.xml, FSShowCurrencyBalanceInStatusbar), then Buy L$.
pub(super) fn balance_menu(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, action: &mut BarAction) {
    let p = &p.window();
    let shown = st.show_balance;
    balance_switch(ui, p, st, action);
    // the L$ received and spent under it, each on its own: nowhere to show
    // them while it is hidden
    let rows = st.balance_rows;
    if menu::check(
        ui,
        p,
        "square-rounded-plus-filled",
        aurora_i18n::tr!("ui-bars-balance-received"),
        rows.received,
        shown,
    ) {
        *action = BarAction::BalanceRows(super::balance_gains::Shown {
            received: !rows.received,
            ..rows
        });
    }
    if menu::check(
        ui,
        p,
        "square-rounded-minus-filled",
        aurora_i18n::tr!("ui-bars-balance-spent"),
        rows.spent,
        shown,
    ) {
        *action = BarAction::BalanceRows(super::balance_gains::Shown {
            spent: !rows.spent,
            ..rows
        });
    }
    if menu::toolbar_command(ui, p, "buy_currency") {
        *action = BarAction::BuyCurrency;
    }
    super::toolbar::native_context::fallback(ui, p);
}

/// Copying the version is an explicit action in the common context menu.
pub(super) fn bug_menu(
    resp: &egui::Response,
    p: &Palette,
    toolbar: &mut super::toolbar::ToolbarUi,
    locked: bool,
    action: &mut BarAction,
    also: bool,
) {
    let p = &p.window();
    menu::context_menu_also(resp, p, also, |ui| {
        if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("bug-copy-version")) {
            *action = BarAction::CopyVersion;
        }
        // the menu island's: no block of a bar, no block settings
        let button = top::button("report_bug", "bug-filled");
        // locked, its settings are gone (human request, 2026-11-29)
        if !locked {
            super::toolbar::section(ui, p, aurora_i18n::tr!("toolbar-button-settings"));
            toolbar.button_edit_option(ui, p, &button, locked);
        }
        super::toolbar::native_context::start_group(ui, p);
        toolbar.interface_edit_menu(ui, p, Some("report_bug"));
    });
}

pub(super) fn bell_menu(resp: &egui::Response, p: &Palette, dnd: bool) -> bool {
    let p = &p.window();
    let mut changed = false;
    menu::context_menu_of_button(resp, p, |ui| {
        changed = menu::check(ui, p, "bell-off", aurora_i18n::tr!("common-do-not-disturb"), dnd, true);
        super::toolbar::native_context::fallback(ui, p);
    });
    changed
}

/// Local time of day choices (index = `Panels::time_of_day`; shown in the
/// order of `world::env::TIME_OF_DAY_ORDER`).
pub fn time_of_day() -> [&'static str; 6] {
    [
        aurora_i18n::tr!("ui-bars-shared-environments-region"),
        aurora_i18n::tr!("ui-bars-sunrise"),
        aurora_i18n::tr!("common-midday"),
        aurora_i18n::tr!("ui-bars-sunset"),
        aurora_i18n::tr!("common-midnight"),
        aurora_i18n::tr!("common-midday-legacy"),
    ]
}

/// Icons of the status entries, shared by the "Online status" menu and the
/// menu of the status light.
const AUTO_REPLY: &str = "message-chatbot-filled";
const NO_TELEPORT: &str = "plane-departure-filled";
const NO_INVITE: &str = "users-plus";
const NO_FRIENDSHIP: &str = "user-plus";
const AD_HOC: &str = "messages-filled";
/// "Invisible": the eye of the right to see someone online, barred.
const INVISIBLE: &str = "eye-off";

/// The shape of our own status dot, as the others' (`presence::Shape`):
/// hollow invisible, a bar in do not disturb, a crescent away.
fn status_shape(m: &crate::world::status::StatusModes) -> super::presence::Shape {
    use super::presence::Shape;
    if m.invisible {
        Shape::Ring
    } else if m.dnd {
        Shape::Bar
    } else if m.away {
        Shape::Crescent
    } else {
        Shape::Disc
    }
}

/// The colour of our own status dot, as the others' (`presence::color`):
/// away is the yellow crescent everywhere (#418).
fn status_color(p: &Palette, m: &crate::world::status::StatusModes) -> Color32 {
    if m.invisible {
        p.muted
    } else if m.dnd {
        p.danger
    } else if m.away || m.autorespond || m.autorespond_nonfriends {
        // the shape tells away (a crescent) from an automatic response (a disc)
        p.amber
    } else {
        p.success
    }
}

fn status_name(m: &crate::world::status::StatusModes) -> &'static str {
    if m.invisible {
        aurora_i18n::tr!("ui-bars-invisible")
    } else if m.dnd {
        aurora_i18n::tr!("common-do-not-disturb")
    } else if m.away {
        aurora_i18n::tr!("common-away")
    } else if m.autorespond {
        aurora_i18n::tr!("ui-bars-auto-reply")
    } else if m.autorespond_nonfriends {
        aurora_i18n::tr!("ui-bars-auto-reply-to-non-friends")
    } else {
        aurora_i18n::tr!("ui-bars-available")
    }
}

/// Check row of a menu that flips `on`; true when it was clicked (the menu
/// closes, as it did on a stock checkbox).
/// "Hide the interface" with its keys, "Show the interface" while it is
/// hidden (an edge brought the islands back); true when clicked.
pub(super) fn interface_item(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo) -> bool {
    let (icon, label) = if st.interface_hidden {
        ("eye-filled", aurora_i18n::tr!("ui-bars-show-interface"))
    } else {
        ("eye-off", aurora_i18n::tr!("ui-bars-hide-interface"))
    };
    menu::item_keys(ui, p, icon, label, &st.interface_keys)
}

/// The menus' Immersive mode, after Show User Interface (#859).
pub(super) fn immersive_item(ui: &mut egui::Ui, p: &Palette) -> bool {
    menu::item(ui, p, "maximize", aurora_i18n::tr!("ui-bars-immersive"))
}

fn flip(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, on: &mut bool, enabled: bool) -> bool {
    let clicked = menu::check(ui, p, icon, label, *on, enabled);
    if clicked {
        *on = !*on;
    }
    clicked
}

/// The shortcut of each row of Advanced › Rendering types, in its order
/// (Animesh has none, as in the Legacy Viewer).
pub const RENDER_TYPE_ACTIONS: [Option<crate::keybinds::Action>; 10] = {
    use crate::keybinds::Action as A;
    [
        Some(A::RenderTerrain),
        Some(A::RenderWater),
        Some(A::RenderSky),
        Some(A::RenderClouds),
        Some(A::RenderObjects),
        Some(A::RenderAvatars),
        None,
        Some(A::RenderTrees),
        Some(A::RenderGrass),
        Some(A::HideParticles),
    ]
};

/// The icons of Advanced › Rendering types: its submenu, its rows in the
/// order of `RENDER_TYPE_ACTIONS`, then Show all.
pub const RENDER_TYPE_ICONS: [&str; 12] = [
    "stack-2-filled",
    "mountain-filled",
    "droplet-filled",
    "sun-filled",
    "cloud-filled",
    "box",
    "user-filled",
    "run",
    "tree",
    "seedling-filled",
    "sparkles-filled",
    "eye-filled",
];

/// Advanced › Rendering types: a tick on what is drawn, as the Legacy
/// Viewer's Develop › Rendering Types (render_type_from_string,
/// indra/newview/llviewermenu.cpp); the menu stays open, to turn several
/// off in a row. The Legacy Viewer's material passes (Simple, Alpha,
/// Bump…) are not listed: Aurora does not split its draws that way.
fn render_types_menu(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, action: &mut BarAction) {
    use aurora_i18n::tr;
    let mut h = st.hidden_types;
    let mut particles = st.world_overlays.hide_particles;
    let mut changed = false;
    let rows = [
        (tr!("render-types-terrain"), &mut h.terrain),
        (tr!("render-types-water"), &mut h.water),
        (tr!("render-types-sky"), &mut h.sky),
        (tr!("render-types-clouds"), &mut h.clouds),
        (tr!("render-types-objects"), &mut h.objects),
        (tr!("render-types-avatars"), &mut h.avatars),
        (tr!("render-types-animesh"), &mut h.animesh),
        (tr!("render-types-trees"), &mut h.trees),
        (tr!("render-types-grass"), &mut h.grass),
        (tr!("render-types-particles"), &mut particles),
    ];
    let icons = &RENDER_TYPE_ICONS[1..];
    for (((label, off), keys), icon) in rows.into_iter().zip(&st.render_type_keys).zip(icons) {
        let mut drawn = !*off;
        if menu::identified(ui, format!("type-{icon}"), |ui| {
            menu::toggle_keys(ui, p, icon, label, &mut drawn, keys)
        }) {
            *off = !drawn;
            changed = true;
        }
    }
    // Aurora's own: the objects not loaded at all (render_types::Hidden::unloaded)
    let mut loaded = !h.unloaded;
    if menu::identified(ui, "type-load-objects", |ui| {
        menu::toggle(ui, p, "download", tr!("render-types-load-objects"), &mut loaded)
    }) {
        h.unloaded = !loaded;
        changed = true;
    }
    let any_hidden = h != Default::default() || particles;
    if menu::command(ui, p, "render-types-show-all").item_if(RENDER_TYPE_ICONS[11], tr!("render-types-show-all"), any_hidden) {
        h = Default::default();
        particles = false;
        changed = true;
    }
    if changed {
        *action = BarAction::RenderTypes(h, particles);
    }
}

/// Check row of a menu for the floater `id`, ticked while it is open: it
/// closes the window shown, expands it minimized, opens it closed
/// (LLFloaterReg::toggleInstance, as the toolbar button).
fn flip_window(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, id: &str, open: &mut bool) {
    if menu::check(ui, p, icon, label, *open, true) {
        super::widgets::toggle_floater(ui.ctx(), id, open);
    }
}

/// Entries of Communicate > Online status (Firestorm's menu).
fn status_menu(ui: &mut egui::Ui, p: &Palette, status: crate::world::status::StatusModes, action: &mut BarAction) {
    let mut m = status;
    let mut c = false;
    c |= menu::identified(ui, "common-away", |ui| {
        flip(ui, p, "hourglass-filled", aurora_i18n::tr!("common-away"), &mut m.away, true)
    });
    c |= menu::identified(ui, "common-do-not-disturb", |ui| {
        flip(ui, p, "bell-off", aurora_i18n::tr!("common-do-not-disturb"), &mut m.dnd, true)
    });
    c |= menu::identified(ui, "ui-bars-invisible", |ui| {
        flip(ui, p, INVISIBLE, aurora_i18n::tr!("ui-bars-invisible"), &mut m.invisible, true)
    });
    c |= menu::identified(ui, "ui-bars-auto-reply", |ui| {
        flip(ui, p, AUTO_REPLY, aurora_i18n::tr!("ui-bars-auto-reply"), &mut m.autorespond, true)
    });
    let non_friends = aurora_i18n::tr!("ui-bars-auto-reply-to-non-friends");
    c |= menu::identified(ui, "non_friends", |ui| {
        flip(ui, p, AUTO_REPLY, non_friends, &mut m.autorespond_nonfriends, true)
    });
    menu::separator(ui, p);
    let teleports = aurora_i18n::tr!("ui-bars-reject-teleport-offers-and-requests");
    c |= menu::identified(ui, "teleports", |ui| {
        flip(ui, p, NO_TELEPORT, teleports, &mut m.reject_teleports, true)
    });
    let invites = aurora_i18n::tr!("ui-bars-reject-all-group-invitations");
    c |= menu::identified(ui, "invites", |ui| {
        flip(ui, p, NO_INVITE, invites, &mut m.reject_group_invites, true)
    });
    let friendship = aurora_i18n::tr!("ui-bars-reject-all-friendship-requests");
    c |= menu::identified(ui, "friendship", |ui| {
        flip(ui, p, NO_FRIENDSHIP, friendship, &mut m.reject_friendship, true)
    });
    menu::command(ui, p, "ui-bars-ad-hoc-conferences").submenu(AD_HOC, aurora_i18n::tr!("ui-bars-ad-hoc-conferences"), true, |ui| {
        let ignore = aurora_i18n::tr!("ui-bars-ignore-all-and-exit-automatically");
        c |= menu::identified(ui, "ignore", |ui| flip(ui, p, "message-off", ignore, &mut m.ignore_adhoc, true));
        let enabled = m.ignore_adhoc;
        let report = aurora_i18n::tr!("ui-bars-report-ignored-residents-in-nearby-chat");
        c |= menu::identified(ui, "report", |ui| {
            flip(ui, p, "message-filled", report, &mut m.report_ignored_adhoc, enabled)
        });
        let friends = aurora_i18n::tr!("ui-bars-do-not-ignore-my-friends");
        c |= menu::identified(ui, "friends", |ui| {
            flip(ui, p, "users", friends, &mut m.adhoc_from_friends, enabled)
        });
    });
    menu::separator(ui, p);
    if menu::command(ui, p, "ui-bars-auto-reply-messages").item("settings-filled", aurora_i18n::tr!("ui-bars-auto-reply-messages")) {
        *action = BarAction::AutoReplyPrefs;
        return;
    }
    if c {
        *action = BarAction::SetStatus(m);
    }
}

/// Status dot next to the bell: its color tells the status, a click opens
/// the status choices.
fn status_dot(ui: &mut egui::Ui, p: &Palette, status: crate::world::status::StatusModes, action: &mut BarAction) {
    let (rect, resp) = ui.allocate_exact_size(TOP_SLOT, egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if resp.hovered() || open {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    let col = status_color(p, &status);
    // its shape says it without the colour (hollow when invisible: nobody
    // sees the light), cut in the slot's face
    let face = if resp.hovered() || open { p.raised } else { p.bar };
    super::presence::paint_mark(ui.painter(), rect.center(), 5.0, status_shape(&status), col, face);
    // refusals on: a thin ring around the dot
    if status.reject_teleports || status.reject_group_invites || status.reject_friendship || status.ignore_adhoc {
        ui.painter().circle_stroke(rect.center(), 7.5, egui::Stroke::new(1.0, p.muted));
    }
    let resp = resp.on_hover_text(status_tip(&status));
    // demo captures: AURORA_DEMO_STATUSMENU=1 opens it (=invisible: with
    // that status, set by the viewer)
    static DEMO_OPEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *DEMO_OPEN.get_or_init(|| std::env::var_os("AURORA_DEMO_STATUSMENU").is_some())
        && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == 300
    {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        status_menu_body(ui, p, status, action);
    });
}

/// The tooltip of the status: its name, what invisible means, the refusals.
fn status_tip(status: &crate::world::status::StatusModes) -> String {
    let mut tip = aurora_i18n::tr!("ui-bars-status", value0 = status_name(status).to_string());
    if status.invisible {
        tip.push_str(&format!("\n{}", aurora_i18n::tr!("ui-bars-invisible-tip")));
    }
    for (on, what) in [
        (status.reject_teleports, aurora_i18n::tr!("ui-bars-teleports-rejected")),
        (status.reject_group_invites, aurora_i18n::tr!("ui-bars-group-invitations-rejected")),
        (status.reject_friendship, aurora_i18n::tr!("ui-bars-friendship-requests-rejected")),
        (status.ignore_adhoc, aurora_i18n::tr!("ui-bars-ad-hoc-conferences-ignored")),
    ] {
        if on {
            tip.push_str(&format!("\n• {what}"));
        }
    }
    tip
}

/// The menu of the status light (and of the account island's picture):
/// availability, automatic responses, refusals.
fn status_menu_body(ui: &mut egui::Ui, p: &Palette, status: crate::world::status::StatusModes, action: &mut BarAction) {
    let p = &p.window();
    {
        ui.set_min_width(250.0);
        // availability: one of four, like a presence menu. "Invisible"
        // is Firestorm's button of the friends list that hides our online
        // status from every friend (GlobalOnlineStatusToggle)
        let mut m = status;
        let current = if m.invisible {
            3
        } else if m.dnd {
            2
        } else if m.away {
            1
        } else {
            0
        };
        for (i, label) in [
            aurora_i18n::tr!("ui-bars-available"),
            aurora_i18n::tr!("common-away"),
            aurora_i18n::tr!("common-do-not-disturb"),
            aurora_i18n::tr!("ui-bars-invisible"),
        ]
        .into_iter()
        .enumerate()
        {
            // Preview each choice through the same shape and colour as the account dot.
            let choice = crate::world::status::StatusModes {
                away: i == 1,
                dnd: i == 2,
                invisible: i == 3,
                ..Default::default()
            };
            if menu::status_toggle(ui, p, status_shape(&choice), status_color(p, &choice), label, current == i) && current != i {
                m.away = i == 1;
                m.dnd = i == 2;
                m.invisible = i == 3;
                *action = BarAction::SetStatus(m);
            }
        }
        menu::separator(ui, p);
        let mut sub = BarAction::None;
        // automatic responses and refusals: the same entries as the menu
        let mut rest = status;
        rest.away = m.away;
        rest.dnd = m.dnd;
        rest.invisible = m.invisible;
        let mut c = false;
        c |= menu::toggle(ui, p, AUTO_REPLY, aurora_i18n::tr!("ui-bars-auto-reply"), &mut rest.autorespond);
        let non_friends = aurora_i18n::tr!("ui-bars-auto-reply-to-non-friends");
        c |= menu::toggle(ui, p, AUTO_REPLY, non_friends, &mut rest.autorespond_nonfriends);
        menu::separator(ui, p);
        let teleports = aurora_i18n::tr!("ui-bars-reject-teleports");
        c |= menu::toggle(ui, p, NO_TELEPORT, teleports, &mut rest.reject_teleports);
        let invites = aurora_i18n::tr!("ui-bars-reject-group-invitations");
        c |= menu::toggle(ui, p, NO_INVITE, invites, &mut rest.reject_group_invites);
        let friendship = aurora_i18n::tr!("ui-bars-reject-friendship-requests");
        c |= menu::toggle(ui, p, NO_FRIENDSHIP, friendship, &mut rest.reject_friendship);
        let ad_hoc = aurora_i18n::tr!("ui-bars-ignore-ad-hoc-conferences");
        c |= menu::toggle(ui, p, AD_HOC, ad_hoc, &mut rest.ignore_adhoc);
        if c {
            sub = BarAction::SetStatus(rest);
        }
        menu::separator(ui, p);
        if menu::item(ui, p, "settings-filled", aurora_i18n::tr!("ui-bars-auto-reply-messages")) {
            sub = BarAction::AutoReplyPrefs;
        }
        if !matches!(sub, BarAction::None) {
            *action = sub;
        }
    }
}

/// Me › Appearance is enabled: not while seated with RLVa refusing to stand
/// (`sit_locked`, the app's `rlva_sit_locked_id`, which reads @unsit for a
/// seated avatar). It is menu_viewer.xml's "Outfits", the checked entry
/// that toggles the Appearance window, enabled like "Now wearing…" by
/// Edit.EnableCustomizeAvatar: LLEditEnableCustomizeAvatar
/// (indra/newview/llviewermenu.cpp) asks RlvActions::canStand
/// (indra/newview/rlvactions.cpp). The toolbar button (commands.xml,
/// Floater.Toggle with no enable function) and Edit Shape
/// (Edit.EnableEditShape) do not ask it.
fn customize_avatar_enabled(seated: bool, sit_locked: bool) -> bool {
    !(seated && sit_locked)
}

/// Me › Stand up and its toolbar button are enabled only while seated and
/// allowed to stand (`sit_locked` reads @unsit for a seated avatar):
/// enable_standup_self (indra/newview/llviewermenu.cpp), Self.EnableStandUp
/// in menu_viewer.xml, asks isSitting and RlvActions::canStand. The Legacy
/// Viewer also hides the menu entry while standing; Aurora greys it, so that
/// it can still be added to a toolbar.
fn stand_up_enabled(seated: bool, sit_locked: bool) -> bool {
    seated && !sit_locked
}

/// A toolbar command as a menu row: the catalogue's icon and label, and the
/// button's own handler (`run_command`). `checked`: a tick, set while on.
fn command_entry(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, action: &mut BarAction, id: &'static str, checked: Option<bool>) {
    let row = menu::command(ui, p, id);
    let clicked = match checked {
        Some(on) => row.toolbar_command_check(id, on),
        None => row.toolbar_command(id),
    };
    if clicked {
        *action = run_command(ui.ctx(), id, panels);
    }
}

/// [`command_entry`] of a window, ticked while its toolbar button is lit.
fn window_entry(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, action: &mut BarAction, id: &'static str) {
    let open = command_active(id, panels, false, false, false);
    command_entry(ui, p, panels, action, id, Some(open));
}

/// World > VR view: the choices of the toolbar button's own menu.
fn vr_view_menu(ui: &mut egui::Ui, p: &Palette, action: &mut BarAction) {
    use crate::camera::VrView;
    let Some(command) = super::toolbar::command("vr_view").filter(|command| command.ready) else {
        return;
    };
    menu::command(ui, p, command.id).submenu(command.icon, command.label(), true, |ui| {
        for (key, icon, mode, label) in [
            (
                "vr-first-person",
                "eye-filled",
                VrView::FirstPerson,
                aurora_i18n::tr!("ui-options-camera-vr-view-first-person"),
            ),
            ("vr-avatar", "user-filled", VrView::Avatar, aurora_i18n::tr!("vr-mode-avatar")),
            ("vr-flycam", "video-filled", VrView::Flycam, aurora_i18n::tr!("vr-mode-flycam")),
        ] {
            if menu::command(ui, p, key).item(icon, label) {
                *action = BarAction::VrView(mode);
            }
        }
    });
}

/// Viewer menus: the submenus of the wolf menu button of the navigation bar
/// (without "Advanced" unless `advanced`). An entry carries the icon its
/// function has in the bottom toolbar and in the world menus.
fn main_menus(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, st: &StatusInfo, action: &mut BarAction, advanced: bool) {
    if menu::command(ui, p, "toolbar-interface-edit")
        .item(super::toolbar::drawers::CUSTOMIZE_ICON, aurora_i18n::tr!("toolbar-interface-edit"))
    {
        *action = BarAction::CustomizeBars;
    }
    menu::command(ui, p, "common-me").submenu("user-filled", aurora_i18n::tr!("common-me"), true, |ui| {
        let sit_locked = ui.ctx().data(|d| d.get_temp::<bool>(rlva_sit_locked_id())).unwrap_or(false);
        let appearance = aurora_i18n::tr!("ui-bars-appearance");
        let can_customize = customize_avatar_enabled(st.seated, sit_locked);
        if menu::command(ui, p, "ui-bars-appearance").check("shirt-filled", appearance, panels.appearance, can_customize) {
            super::widgets::toggle_floater(ui.ctx(), "appearance", &mut panels.appearance);
        }
        if menu::command(ui, p, "ui-bars-profile").item("user-filled", aurora_i18n::tr!("ui-bars-profile")) {
            *action = BarAction::MyProfile;
        }
        // menu_viewer.xml: Avatar > Picks
        command_entry(ui, p, panels, action, "picks", Some(st.toggles.picks));
        // menu_viewer.xml: Marketplace listings, before Buy L$
        if st.marketplace
            && menu::command(ui, p, "marketplace-listings-menu").item("tag-filled", aurora_i18n::tr!("marketplace-listings-menu"))
        {
            *action = BarAction::MarketplaceListings;
        }
        // menu_viewer.xml: Avatar › Favorite Wearables, after Marketplace listings
        menu::identified(ui, "toolbar-command-wearable-favorites", |ui| {
            flip_window(
                ui,
                p,
                "hanger-2-filled",
                aurora_i18n::tr!("toolbar-command-wearable-favorites"),
                super::appearance::wearable_favorites::WINDOW,
                &mut panels.wearable_favorites,
            )
        });
        if menu::command(ui, p, "currency-menu").toolbar_command("buy_currency") {
            *action = BarAction::BuyCurrency;
        }
        // menu_viewer.xml: Avatar › Money Tracker
        if menu::command(ui, p, "tracker").toolbar_command_check("money_tracker", panels.money_tracker) {
            super::money_tracker::toggle(ui.ctx(), &mut panels.money_tracker);
        }
        // menu_viewer.xml: Pose Stand... (Floater.Show fs_posestand, enabled
        // by fs_when_not_sitting): it opens the window, or brings it forward
        // when open; the toolbar button is the one that toggles it
        if menu::command(ui, p, "ui-bars-pose-stand").item_if("man-filled", aurora_i18n::tr!("ui-bars-pose-stand"), !st.seated) {
            super::widgets::open_floater(ui.ctx(), super::pose_stand::WINDOW, &mut panels.pose_stand);
            super::widgets::bring_floater_front(ui.ctx(), super::pose_stand::WINDOW);
        }
        // menu_viewer.xml: Me › Experiences (Picks, before it there, has
        // no entry in this menu)
        if menu::command(ui, p, "ui-experiences-title").toolbar_command_check("experiences", panels.experiences) {
            super::widgets::toggle_floater(ui.ctx(), super::experiences::WINDOW, &mut panels.experiences);
        }
        // menu_viewer.xml: Avatar Welcome Pack… (Floater.Toggle
        // avatar_welcome_pack), after the attachments, which this menu does
        // not hold; on a grid with the page
        if st.avatar_welcome
            && menu::command(ui, p, "ui-bars-avatar-welcome-pack").item("user-circle", aurora_i18n::tr!("ui-bars-avatar-welcome-pack"))
        {
            super::widgets::toggle_floater(ui.ctx(), super::avatar_welcome::WINDOW, &mut panels.avatar_welcome);
        }
        menu::separator(ui, p);
        if menu::command(ui, p, "common-go-home").item_if("home-filled", aurora_i18n::tr!("common-go-home"), st.home_entry) {
            *action = BarAction::TeleportHome;
        }
        menu::separator(ui, p);
        // enable_sitdown_self / enable_standup_self: greyed when RLVa would
        // refuse the one that applies (@sit standing, @unsit seated)
        if menu::command(ui, p, "ui-bars-sit-on-ground").item_if(
            "armchair",
            aurora_i18n::tr!("ui-bars-sit-on-ground"),
            st.seated || !sit_locked,
        ) {
            *action = BarAction::SitGround;
        }
        if menu::command(ui, p, "common-stand-up").toolbar_command_tip("stand_up", stand_up_enabled(st.seated, sit_locked), "") {
            *action = BarAction::StandUp;
        }
        let fly = if st.flying {
            aurora_i18n::tr!("ui-bars-stop-flying")
        } else {
            aurora_i18n::tr!("common-fly")
        };
        // enable_fly_land (indra/newview/llviewermenu.cpp): no takeoff under
        // @fly or over a land without flight; landing is never refused
        let grounded = ui.ctx().data(|d| d.get_temp::<bool>(fly_locked_id())).unwrap_or(false);
        if menu::command(ui, p, "fly").item_if("plane-tilt-filled", fly, st.flying || !grounded) {
            *action = BarAction::ToggleFly;
        }
        // menu_viewer.xml: Fly Override (FSAlwaysFly), beside the flight
        if menu::command(ui, p, "fly_override").toolbar_command_check("fly_override", st.fly_override) {
            *action = BarAction::ToggleFlyOverride;
        }
        // Firestorm keeps its double-click teleport beside its movement
        let locked = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(egui::Id::unique("movelock_requested")))
            .unwrap_or(false);
        if menu::command(ui, p, "movelock-title").check("lock-filled", aurora_i18n::tr!("movelock-title"), locked, true) {
            *action = BarAction::ToggleMoveLock;
        }
        if menu::command(ui, p, "movelock-options").toolbar_command("movelock_options") {
            *action = BarAction::MoveLockOptions;
        }
        // menu_viewer.xml: Avatar › Movement › Quickjump, after Movelock
        if menu::command(ui, p, "quickjump").toolbar_command_check("quickjump", st.quickjump) {
            *action = BarAction::ToggleQuickjump;
        }
        // menu_viewer.xml: Avatar › Movement › Face nearest avatar and
        // Avatar alignment (Avatar.FaceNearest, Avatar.AlignToggle), after
        // Quickjump
        if menu::command(ui, p, "toolbar-command-face-nearest").item("user-search", aurora_i18n::tr!("toolbar-command-face-nearest")) {
            *action = BarAction::FaceNearestAvatar;
        }
        let align = aurora_i18n::tr!("toolbar-command-avatar-align");
        if menu::command(ui, p, "toolbar-command-avatar-align").check("user-scan", align, panels.avatar_align, true) {
            super::widgets::toggle_floater(
                ui.ctx(),
                super::avatar_align::window(panels.avatar_align_mini),
                &mut panels.avatar_align,
            );
        }
        if menu::command(ui, p, "movement-title").toolbar_command("movement_enhancer") {
            *action = BarAction::MovementEnhancer;
        }
        command_entry(ui, p, panels, action, "movement", Some(st.toggles.swimming));
        command_entry(ui, p, panels, action, "water_walk", Some(st.toggles.water_walk));
        let ao_open = panels.ao;
        command_entry(ui, p, panels, action, "ao", Some(ao_open));
        window_entry(ui, p, panels, action, "ao_mini");
        // Firestorm keeps its double-click teleport beside its movement
        // entries (Avatar › Movement): the four choices of the preference
        menu::command(ui, p, "ui-options-double-click-ground").submenu(
            "hand-click",
            aurora_i18n::tr!("ui-options-double-click-ground"),
            true,
            |ui| {
                for choice in crate::autopilot::DoubleClick::ALL {
                    if menu::command(ui, p, format!("double-click-{}", choice.icon())).check(
                        choice.icon(),
                        choice.label(),
                        st.double_click == choice,
                        true,
                    ) {
                        *action = BarAction::SetDoubleClick(choice);
                    }
                }
            },
        );
        health_menu(ui, p, &st.health);
        menu::separator(ui, p);
        if menu::command(ui, p, "ui-bars-preferences").item("settings-filled", aurora_i18n::tr!("ui-bars-preferences")) {
            super::widgets::open_floater(ui.ctx(), super::options::WINDOW, &mut panels.settings);
        }
        // menu_viewer.xml: Show User Interface (alt|shift|U), after
        // Preferences, Toolbar Buttons and Show HUD Attachments
        if menu::identified(ui, "interface_item", |ui| interface_item(ui, p, st)) {
            *action = BarAction::ToggleInterface;
        }
        if menu::identified(ui, "immersive_item", |ui| immersive_item(ui, p)) {
            *action = BarAction::ToggleImmersive;
        }
        menu::separator(ui, p);
        if menu::command(ui, p, "ui-bars-log-out").item("logout", aurora_i18n::tr!("ui-bars-log-out")) {
            *action = BarAction::Logout;
        }
        if menu::command(ui, p, "ui-bars-quit-aurora-viewer").item("power", aurora_i18n::tr!("ui-bars-quit-aurora-viewer")) {
            *action = BarAction::Quit;
        }
    });
    menu::command(ui, p, "ui-bars-communicate").submenu("messages-filled", aurora_i18n::tr!("ui-bars-communicate"), true, |ui| {
        menu::identified(ui, "common-conversations", |ui| {
            flip_window(
                ui,
                p,
                "messages-filled",
                aurora_i18n::tr!("common-conversations"),
                "conversations",
                &mut panels.chat,
            )
        });
        command_entry(ui, p, panels, action, "defaultchatbar", Some(st.toggles.chat_bar));
        // menu_viewer.xml: Omnifilter, after Conversations (Floater.Toggle)
        menu::identified(ui, "toolbar-command-omnifilter", |ui| {
            flip_window(
                ui,
                p,
                "filter-filled",
                aurora_i18n::tr!("toolbar-command-omnifilter"),
                super::omnifilter::WINDOW,
                &mut panels.omnifilter,
            )
        });
        let gestures = crate::keybinds::chord_label("KeyG", true, false, false);
        if menu::command(ui, p, "gesture-title").item_keys("hand-move", aurora_i18n::tr!("gesture-title"), &gestures) {
            super::widgets::toggle_floater(ui.ctx(), "gestures", &mut panels.gestures);
        }
        // menu_viewer.xml: Conversation Log… after Gestures (Floater.Toggle
        // conversation, checked while it is open; always enabled, its
        // logging check is left out of the Legacy Viewer's menu)
        if menu::command(ui, p, "ui-bars-conversation-log").check(
            "file-text-filled",
            aurora_i18n::tr!("ui-bars-conversation-log"),
            panels.conversation_log,
            true,
        ) {
            super::widgets::toggle_floater(ui.ctx(), super::conversation_log::WINDOW, &mut panels.conversation_log);
        }
        // menu_viewer.xml: Contacts (Floater.Toggle imcontacts), the first
        // tab of Conversations or its torn-off window
        // (FSFloaterContacts::onOpen), shortcut="control|alt|shift|F"
        let contacts = crate::keybinds::chord_label("KeyF", true, true, true);
        if menu::command(ui, p, "common-contacts").item_keys("users", aurora_i18n::tr!("common-contacts"), &contacts) {
            *action = BarAction::Contacts;
        }
        for (tab, icon, label) in [
            (1, "users", aurora_i18n::tr!("common-friends")),
            (0, "radar-filled", aurora_i18n::tr!("common-nearby-people")),
            (2, "users-group", aurora_i18n::tr!("common-groups")),
            (4, "ban", aurora_i18n::tr!("ui-bars-block-list")),
        ] {
            if menu::command(ui, p, format!("entry-{icon}")).item(icon, label) {
                super::widgets::open_floater(ui.ctx(), "people", &mut panels.people);
                panels.people_tab = tab;
            }
        }
        command_entry(ui, p, panels, action, "contact_sets", None);
        window_entry(ui, p, panels, action, "group_titles");
        window_entry(ui, p, panels, action, "voice");
        menu::separator(ui, p);
        // Firestorm "Online Status" menu
        menu::command(ui, p, "ui-bars-online-status").submenu("circle-filled", aurora_i18n::tr!("ui-bars-online-status"), true, |ui| {
            status_menu(ui, p, st.status, action)
        });
    });
    menu::command(ui, p, "common-world").submenu("world-filled", aurora_i18n::tr!("common-world"), true, |ui| {
        if menu::command(ui, p, "toolbar-command-resync-animations").item_keys(
            "refresh",
            aurora_i18n::tr!("toolbar-command-resync-animations"),
            &st.health.resync_keys,
        ) {
            *action = BarAction::ResyncAnimations;
        }
        menu::separator(ui, p);
        menu::command(ui, p, "-HUDs-").submenu("device-desktop-filled", "HUDs", true, |ui| {
            let label = aurora_i18n::tr!("ui-bars-show-huds");
            if menu::command(ui, p, "ui-bars-show-huds").check_keys("eye-filled", label, st.show_huds, true, &st.hud_keys) {
                *action = BarAction::ShowHuds(!st.show_huds);
            }
            for (zoom, icon, label) in [
                (1.0, "restore", aurora_i18n::tr!("ui-bars-normal-size")),
                (
                    (st.hud_zoom / 1.2).max(0.1),
                    "zoom-out-filled",
                    aurora_i18n::tr!("ui-bars-zoom-out"),
                ),
                ((st.hud_zoom * 1.2).min(1.0), "zoom-in-filled", aurora_i18n::tr!("ui-bars-zoom-in")),
            ] {
                if menu::command(ui, p, format!("entry-{icon}")).item(icon, label) {
                    *action = BarAction::HudZoom(zoom);
                }
            }
        });
        // menu_viewer.xml: Teleport history (Alt+H), Places
        if menu::command(ui, p, "portal-title").item("door-enter", aurora_i18n::tr!("portal-title")) {
            *action = BarAction::Portals;
        }
        let history = crate::keybinds::chord_label("KeyH", false, true, false);
        if menu::command(ui, p, "common-teleport-history").item_keys("history", aurora_i18n::tr!("common-teleport-history"), &history) {
            *action = BarAction::TeleportHistory;
        }
        menu::identified(ui, "common-places", |ui| {
            flip_window(
                ui,
                p,
                "map-pin-filled",
                aurora_i18n::tr!("common-places"),
                "places",
                &mut panels.places,
            )
        });
        // menu_viewer.xml: Destinations, after Places (Floater.Toggle), on a
        // grid with a guide
        if st.destinations
            && menu::command(ui, p, "toolbar-command-destinations").item("map-2", aurora_i18n::tr!("toolbar-command-destinations"))
        {
            super::widgets::toggle_floater(ui.ctx(), super::destinations::WINDOW, &mut panels.destinations);
        }
        // menu_viewer.xml: Parcel Details (About Land), then Region Details
        // (Region / Estate, Alt+R)
        // (About Land's floater has an id per layout: `about_land_classic`)
        if menu::command(ui, p, "common-about-land").check(
            "info-circle-filled",
            aurora_i18n::tr!("common-about-land"),
            panels.about_land,
            true,
        ) {
            let id = super::land::window_id(panels.about_land_classic);
            super::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
        }
        let region = crate::keybinds::chord_label("KeyR", false, true, false);
        if menu::command(ui, p, "region-title").item_keys("building-castle", aurora_i18n::tr!("region-title"), &region) {
            let id = super::region::window_id(panels.region_estate_classic);
            super::widgets::toggle_floater(ui.ctx(), id, &mut panels.region_estate);
        }
        // menu_viewer.xml: Set Home to Here, after Region Details
        if menu::command(ui, p, "world-set-home-here").item_if("home-check", aurora_i18n::tr!("world-set-home-here"), st.can_set_home) {
            *action = BarAction::SetHome;
        }
        // menu_viewer.xml: Search (Ctrl+F)
        let search = crate::keybinds::chord_label("KeyF", true, false, false);
        if menu::command(ui, p, "search-title").item_keys("search-filled", aurora_i18n::tr!("search-title"), &search) {
            super::widgets::toggle_floater(ui.ctx(), super::search::WINDOW, &mut panels.search);
        }
        menu::identified(ui, "toolbar-command-area-search", |ui| {
            flip_window(
                ui,
                p,
                "zoom-scan-filled",
                aurora_i18n::tr!("toolbar-command-area-search"),
                super::area_search::WINDOW,
                &mut panels.area_search,
            )
        });
        // menu_viewer.xml: SL Marketplace, after Search
        if st.marketplace && menu::command(ui, p, "marketplace-menu").item("building-store", aurora_i18n::tr!("marketplace-menu")) {
            *action = BarAction::Marketplace;
        }
        menu::identified(ui, "common-mini-map", |ui| {
            flip(
                ui,
                p,
                "compass-filled",
                aurora_i18n::tr!("common-mini-map"),
                &mut panels.minimap,
                true,
            )
        });
        menu::identified(ui, "common-world-map", |ui| {
            flip_window(
                ui,
                p,
                "map",
                aurora_i18n::tr!("common-world-map"),
                "worldmap",
                &mut panels.world_map,
            )
        });
        menu::identified(ui, "toolbar-command-region-tracker", |ui| {
            flip_window(
                ui,
                p,
                "location-filled",
                aurora_i18n::tr!("toolbar-command-region-tracker"),
                super::region_tracker::WINDOW,
                &mut panels.region_tracker,
            )
        });
        let address = location_popup::is_open(ui.ctx());
        command_entry(ui, p, panels, action, "location_bar", Some(address));
        // menu_viewer.xml: Stream Title (its window keeps the history of
        // the titles), then Landmark this Place, after the maps
        menu::identified(ui, "ui-bars-stream-title", |ui| {
            flip_window(
                ui,
                p,
                "playlist-filled",
                aurora_i18n::tr!("ui-bars-stream-title"),
                super::stream_title::WINDOW,
                &mut panels.stream_title,
            )
        });
        if menu::command(ui, p, "landmark-create-here").item("bookmark-filled", aurora_i18n::tr!("landmark-create-here")) {
            *action = BarAction::CreateLandmark;
        }
        if menu::command(ui, p, "owned-land-title").item("map", aurora_i18n::tr!("owned-land-title")) {
            *action = BarAction::OwnedLand;
        }
        // menu_viewer.xml: My Linden Home after Show Owned Land, Second
        // Life grids only
        if st.linden_home && menu::command(ui, p, "linden-home-menu").item("home-2-filled", aurora_i18n::tr!("linden-home-menu")) {
            *action = BarAction::LindenHome;
        }
        menu::command(ui, p, "world-show-more").submenu("dots-filled", aurora_i18n::tr!("world-show-more"), true, |ui| {
            menu::identified(ui, "beacons-title", |ui| {
                flip_window(
                    ui,
                    p,
                    "bulb-filled",
                    aurora_i18n::tr!("beacons-title"),
                    super::beacons::WINDOW,
                    &mut panels.beacons,
                )
            });
            let mut overlays = st.world_overlays;
            let before = overlays;
            menu::identified(ui, "world-property-lines", |ui| {
                flip(
                    ui,
                    p,
                    "border-all",
                    aurora_i18n::tr!("world-property-lines"),
                    &mut overlays.property_lines,
                    true,
                )
            });
            menu::identified(ui, "world-land-owners", |ui| {
                flip(ui, p, "map", aurora_i18n::tr!("world-land-owners"), &mut overlays.land_owners, true)
            });
            if overlays != before {
                *action = BarAction::WorldOverlays(overlays);
            }
            if menu::command(ui, p, "common-show-transparency").check(
                "layers-subtract",
                aurora_i18n::tr!("common-show-transparency"),
                st.show_transparency,
                true,
            ) {
                *action = BarAction::ShowTransparency;
            }
            if menu::identified(ui, "world-hide-particles", |ui| {
                flip(
                    ui,
                    p,
                    "sparkles-filled",
                    aurora_i18n::tr!("world-hide-particles"),
                    &mut overlays.hide_particles,
                    true,
                )
            }) {
                *action = BarAction::WorldOverlays(overlays);
            }
        });
        menu::command(ui, p, "ui-bars-ban-lines").submenu("barrier-block-filled", aurora_i18n::tr!("ui-bars-ban-lines"), true, |ui| {
            for (v, icon, label) in [
                (0u8, "eye-off", aurora_i18n::tr!("ui-bars-hidden")),
                (1, "alert-triangle-filled", aurora_i18n::tr!("ui-bars-on-collision")),
                (2, "radar-filled", aurora_i18n::tr!("common-nearby")),
            ] {
                if menu::command(ui, p, format!("entry-{icon}")).check(icon, label, st.ban_lines == v, true) {
                    *action = BarAction::BanLines(v);
                }
            }
        });
        // menu_viewer.xml: Show Info › Show Tips (Ctrl+Shift+T), Show Land
        // Tooltips, Show Tips On All Objects
        menu::command(ui, p, "ui-options-hover-tips").submenu("pointer-filled", aurora_i18n::tr!("ui-options-hover-tips"), true, |ui| {
            let mut tips = st.hover_tips;
            let mut changed = menu::command(ui, p, "ui-bars-hover-tips-show").check(
                "pointer-filled",
                aurora_i18n::tr!("ui-bars-hover-tips-show"),
                tips.enabled,
                true,
            );
            if changed {
                tips.enabled = !tips.enabled;
            }
            if menu::command(ui, p, "ui-options-hover-tips-land").check(
                "map-pin-filled",
                aurora_i18n::tr!("ui-options-hover-tips-land"),
                tips.land,
                tips.enabled,
            ) {
                tips.land = !tips.land;
                changed = true;
            }
            if menu::command(ui, p, "ui-bars-hover-tips-all-objects").check(
                "cube",
                aurora_i18n::tr!("ui-bars-hover-tips-all-objects"),
                tips.all_objects,
                tips.enabled,
            ) {
                tips.all_objects = !tips.all_objects;
                changed = true;
            }
            if changed {
                *action = BarAction::HoverTips(tips);
            }
        });
        menu::command(ui, p, "common-environment").submenu("sunset-2-filled", aurora_i18n::tr!("common-environment"), true, |ui| {
            // menu_viewer.xml, RLV.EnableIfNot setenv: every entry here is
            // greyed while RLVa holds the environment
            let free = !ui.ctx().data(|d| d.get_temp::<bool>(rlva_env_locked_id())).unwrap_or(false);
            // back to the region / parcel EEP cycle, in real time
            let shared = !st.local_env;
            if menu::command(ui, p, "ui-bars-use-shared-environments").check_keys(
                "world-filled",
                aurora_i18n::tr!("ui-bars-use-shared-environments"),
                shared,
                free,
                &st.env_keys[0],
            ) {
                panels.time_of_day = 0;
                *action = BarAction::SharedEnvironment;
            }
            menu::separator(ui, p);
            let icons = [
                "",
                "sunrise-filled",
                "sun-high-filled",
                "sunset-2-filled",
                "moon-filled",
                "sun-high-filled",
            ];
            let labels = time_of_day();
            for i in crate::world::env::TIME_OF_DAY_ORDER {
                let n = i as usize;
                if menu::command(ui, p, format!("time-of-day-{i}")).check_keys(
                    icons[n],
                    labels[n],
                    panels.time_of_day == i,
                    free,
                    &st.env_keys[n],
                ) {
                    panels.time_of_day = i;
                }
            }
            menu::separator(ui, p);
            // Firestorm's quick preferences lists, and World > Environment >
            // Personal Lighting...
            if menu::command(ui, p, "ui-bars-environment-picker").item_if(
                "sun-filled",
                aurora_i18n::tr!("ui-bars-environment-picker"),
                free,
            ) {
                super::widgets::open_floater(ui.ctx(), "environment_selector", &mut panels.environment);
            }
            if menu::command(ui, p, "common-personal-lighting").item_if(
                "adjustments-filled",
                aurora_i18n::tr!("common-personal-lighting"),
                free,
            ) {
                super::widgets::open_floater(ui.ctx(), "personal_lighting", &mut panels.personal_lighting);
            }
            // Aurora's own: the weather beside the lighting it rides on; it
            // lights the scene, so @setenv holds it like the rest
            if menu::command(ui, p, "ui-bars-aurora-weather").item_if("umbrella-filled", aurora_i18n::tr!("ui-bars-aurora-weather"), free) {
                *action = BarAction::AuroraWeather;
            }
            // Firestorm's Phototools "New preset" buttons (World.EnvPreset)
            menu::separator(ui, p);
            use crate::world::env_select::SettingsKind;
            for (kind, icon, label) in [
                (SettingsKind::Sky, "sun-filled", aurora_i18n::tr!("ui-bars-new-sky")),
                (SettingsKind::Water, "droplet-filled", aurora_i18n::tr!("ui-bars-new-water")),
                (SettingsKind::Day, "sunset-2-filled", aurora_i18n::tr!("ui-bars-new-day-cycle")),
            ] {
                if menu::command(ui, p, format!("entry-{icon}")).item_if(icon, label, free) {
                    *action = BarAction::NewEnvironment(kind);
                }
            }
        });
        // menu_viewer.xml: World › Asset Blacklist, after the explorers
        menu::identified(ui, "toolbar-command-sound-explorer", |ui| {
            flip_window(
                ui,
                p,
                "music",
                aurora_i18n::tr!("toolbar-command-sound-explorer"),
                super::sound_explorer::WINDOW,
                &mut panels.sound_explorer,
            )
        });
        menu::identified(ui, "ui-bars-animation-explorer", |ui| {
            flip_window(
                ui,
                p,
                "run",
                aurora_i18n::tr!("ui-bars-animation-explorer"),
                super::animation_explorer::WINDOW,
                &mut panels.animation_explorer,
            )
        });
        menu::identified(ui, "blacklist-title", |ui| {
            flip_window(
                ui,
                p,
                "eye-off",
                aurora_i18n::tr!("blacklist-title"),
                super::blacklist::WINDOW,
                &mut panels.asset_blacklist,
            )
        });
        menu::identified(ui, "avatar-render-title", |ui| {
            flip_window(
                ui,
                p,
                "adjustments-horizontal-filled",
                aurora_i18n::tr!("avatar-render-title"),
                super::avatar_render_settings::WINDOW,
                &mut panels.avatar_render_settings,
            )
        });
        // menu_viewer.xml: World › Show Friends only (TogglePerAccountControl
        // FSRenderFriendsOnly), after Avatar Render Settings
        if menu::command(ui, p, "toolbar-command-friends-only").check(
            "user-check",
            aurora_i18n::tr!("toolbar-command-friends-only"),
            st.friends_only,
            true,
        ) {
            *action = BarAction::ToggleFriendsOnly;
        }
        if menu::command(ui, p, "ui-bars-immersive-hide-tags").check(
            "label-off",
            aurora_i18n::tr!("ui-bars-immersive-hide-tags"),
            !st.show_name_tags,
            true,
        ) {
            *action = BarAction::ToggleNameTags;
        }
        menu::separator(ui, p);
        // The Legacy Viewer's View › Camera Controls and Movement Controls: checked
        // while shown, a click toggles them as the toolbar buttons do
        // (View.ToggleCameraFloater, Floater.Toggle "moveview"), compact
        // windows included (#3904); here in the World menu
        let camera = crate::keybinds::chord_label("KeyC", true, false, true);
        if menu::command(ui, p, "controls-camera-title").check_keys(
            "video-filled",
            aurora_i18n::tr!("controls-camera-title"),
            panels.camera_controls,
            true,
            &camera,
        ) {
            *action = BarAction::Controls {
                movement: false,
                toggle: true,
            };
        }
        if menu::command(ui, p, "controls-movement-title").check(
            "walk",
            aurora_i18n::tr!("controls-movement-title"),
            panels.movement_controls,
            true,
        ) {
            *action = BarAction::Controls {
                movement: true,
                toggle: true,
            };
        }
        if menu::command(ui, p, "common-mouselook-m").item("eye-filled", aurora_i18n::tr!("common-mouselook-m")) {
            *action = BarAction::ToggleMouselook;
        }
        if menu::command(ui, p, "ui-bars-reset-camera-esc").item("camera-filled", aurora_i18n::tr!("ui-bars-reset-camera-esc")) {
            *action = BarAction::ResetCamera;
        }
        vr_view_menu(ui, p, action);
        let photo = crate::keybinds::chord_label("KeyS", true, false, true);
        if menu::command(ui, p, "photo-title").item_keys("photo-filled", aurora_i18n::tr!("photo-title"), &photo) {
            *action = BarAction::PhotoWindow;
        }
        command_entry(ui, p, panels, action, "snapshot_to_disk", None);
        window_entry(ui, p, panels, action, "360capture");
        // dimmed while the session has no photo, as its button
        let empty = st.toggles.photo_roll_empty;
        let tip = if empty { aurora_i18n::tr!("photo-reel-none") } else { "" };
        if menu::command(ui, p, "photo_roll").toolbar_command_tip("photo_roll", !empty, tip) {
            *action = BarAction::PhotoRoll;
        }
        // Phototools (menu_viewer.xml `phototools_item_call`, alt|P)
        let phototools = crate::keybinds::chord_label("KeyP", false, true, false);
        if menu::command(ui, p, "toolbar-command-phototools").item_keys(
            "camera-cog",
            aurora_i18n::tr!("toolbar-command-phototools"),
            &phototools,
        ) {
            super::widgets::toggle_floater(ui.ctx(), super::phototools::WINDOW, &mut panels.phototools);
        }
        // the Director (camera tracks and films), Aurora's own, beside the
        // photo: it was only on the toolbar
        if menu::command(ui, p, "toolbar-command-director").item("movie", aurora_i18n::tr!("toolbar-command-director")) {
            super::widgets::toggle_floater(ui.ctx(), super::director::WINDOW, &mut panels.director);
        }
        // Aurora's own: our avatar seen by a camera of its own
        if menu::command(ui, p, "second-camera-title").check(
            "device-cctv-filled",
            aurora_i18n::tr!("second-camera-title"),
            panels.second_camera,
            true,
        ) {
            super::widgets::toggle_floater(ui.ctx(), super::second_camera::WINDOW, &mut panels.second_camera);
        }
    });
    if let Some(chosen) = super::vehicle_hud::submenu(ui, p, &st.vehicle_hud) {
        *action = BarAction::VehicleHud(chosen);
    }
    menu::command(ui, p, "common-build").submenu("box", aurora_i18n::tr!("common-build"), true, |ui| {
        build_menu(
            ui,
            p,
            panels,
            action,
            &st.ik_keys,
            st.edit_particles,
            st.save_to_contents,
            st.build_options,
        );
    });
    menu::command(ui, p, "common-contents").submenu("briefcase-filled", aurora_i18n::tr!("common-contents"), true, |ui| {
        contents_menu(ui, p, panels, action, st.marketplace, st.motd);
    });
    if advanced {
        menu::command(ui, p, "common-advanced").submenu("adjustments-filled", aurora_i18n::tr!("common-advanced"), true, |ui| {
            let perf = aurora_i18n::tr!("ui-bars-performance-ctrl-shift-1");
            menu::identified(ui, "perf", |ui| flip_window(ui, p, "gauge-filled", perf, "perf", &mut panels.perf));
            let graphics = aurora_i18n::tr!("ui-bars-graphics-preferences");
            menu::identified(ui, "graphics", |ui| {
                flip_window(ui, p, "settings-filled", graphics, super::options::WINDOW, &mut panels.settings)
            });
            window_entry(ui, p, panels, action, "quickprefs");
            command_entry(ui, p, panels, action, "gaming_mode", Some(st.toggles.gaming_mode));
            let toolbox = aurora_i18n::tr!("dev-toolbox-menu");
            menu::identified(ui, "toolbox", |ui| {
                flip_window(
                    ui,
                    p,
                    "code-circle-filled",
                    toolbox,
                    crate::ui::dev_toolbox::WINDOW,
                    &mut panels.dev_toolbox,
                )
            });
            // Advanced.ShowDebugSettings
            let debug_settings = aurora_i18n::tr!("toolbar-command-debug-settings");
            menu::identified(ui, "debug-settings", |ui| {
                flip_window(
                    ui,
                    p,
                    "terminal-2",
                    debug_settings,
                    crate::ui::debug_settings::WINDOW,
                    &mut panels.debug_settings,
                )
            });
            // Develop › Rendering Types (LLAdvancedToggleRenderType)
            menu::command(ui, p, "render-types-menu").submenu(RENDER_TYPE_ICONS[0], aurora_i18n::tr!("render-types-menu"), true, |ui| {
                render_types_menu(ui, p, st, action);
            });
            // Advanced › Rendering Features › UI (menu_viewer.xml, ToggleUI:
            // Advanced.CheckFeature / ToggleFeature "ui"), ticked while the
            // interface is drawn, which is whenever this menu shows; its
            // shortcut brings the interface back. The Legacy Viewer's other
            // features (Selected, Highlighted, Dynamic Textures, Foot
            // Shadows, Fog, Test FRInfo, Flexible Objects) are debugging
            // switches of its own pipeline, not ported.
            menu::command(ui, p, "render-features-menu").submenu("stack-filled", aurora_i18n::tr!("render-features-menu"), true, |ui| {
                let label = aurora_i18n::tr!("render-features-ui");
                if menu::command(ui, p, "render-features-ui").check_keys("app-window-filled", label, true, true, &st.ui_feature_keys) {
                    *action = BarAction::ToggleUiFeature;
                }
            });
            // Develop › Consoles › Region Debug Console, for those the
            // region gives the console to
            if st.region_console {
                let console = aurora_i18n::tr!("sim-console-menu");
                menu::identified(ui, "console", |ui| {
                    flip_window(
                        ui,
                        p,
                        "terminal-2",
                        console,
                        crate::ui::sim_console::WINDOW,
                        &mut panels.sim_console,
                    )
                });
            }
            // Advanced › Request Admin Status (Ctrl+Alt+G) / Leave Admin
            // Status (Advanced.RequestAdminStatus / LeaveAdminStatus): asked
            // of the region, which grants it or not
            if st.god_level == 0 {
                // the default chord (⌘⌥G on macOS), as the other menu rows
                let keys = crate::keybinds::chord_label("KeyG", true, true, false);
                if menu::command(ui, p, "god-mode-request").item_keys("crown-filled", aurora_i18n::tr!("god-mode-request"), &keys) {
                    *action = BarAction::AdminStatus(true);
                }
            } else if menu::command(ui, p, "god-mode-leave").item("crown-filled", aurora_i18n::tr!("god-mode-leave")) {
                *action = BarAction::AdminStatus(false);
            }
            // Advanced › Admin (menu_viewer.xml), while the region keeps
            // our god level
            if st.god_level > 0 {
                admin_menu(ui, p, st.admin_objects, st.admin_requests, action);
            }
            // Advanced › Quiet Snapshots (PlayModeUISndSnapshot)
            let quiet = aurora_i18n::tr!("photo-quiet-snapshots");
            if menu::command(ui, p, "quiet").check("camera-off", quiet, st.quiet_snapshots, true) {
                *action = BarAction::ToggleQuietSnapshots;
            }
            menu::command(ui, p, "ui-bars-animation-speed").submenu(
                "player-play-filled",
                aurora_i18n::tr!("ui-bars-animation-speed"),
                true,
                |ui| {
                    if menu::command(ui, p, "ui-bars-animation-faster")
                        .item("player-skip-forward-filled", aurora_i18n::tr!("ui-bars-animation-faster"))
                    {
                        *action = BarAction::AnimationSpeed(crate::scene::anim::adjusted_animation_speed(st.animation_speed, 0.1));
                    }
                    if menu::command(ui, p, "ui-bars-animation-slower")
                        .item("player-skip-back-filled", aurora_i18n::tr!("ui-bars-animation-slower"))
                    {
                        *action = BarAction::AnimationSpeed(crate::scene::anim::adjusted_animation_speed(st.animation_speed, -0.1));
                    }
                    if menu::command(ui, p, "ui-bars-animation-reset").item("refresh", aurora_i18n::tr!("ui-bars-animation-reset")) {
                        *action = BarAction::AnimationSpeed(1.0);
                    }
                    menu::separator(ui, p);
                    if menu::command(ui, p, "ui-bars-slow-motion-animations").check(
                        "player-pause-filled",
                        aurora_i18n::tr!("ui-bars-slow-motion-animations"),
                        st.slow_motion_animations,
                        true,
                    ) {
                        *action = BarAction::ToggleSlowMotionAnimations;
                    }
                },
            );
            // Advanced › Media Streams Backup: the parcel stream list to
            // and from an XML file (Streamlist.xml_import / xml_export)
            menu::command(ui, p, "ui-bars-media-streams-backup").submenu(
                "database-filled",
                aurora_i18n::tr!("ui-bars-media-streams-backup"),
                true,
                |ui| {
                    if menu::command(ui, p, "ui-bars-import-stream-list")
                        .item("database-import", aurora_i18n::tr!("ui-bars-import-stream-list"))
                    {
                        *action = BarAction::ImportStreamList;
                    }
                    if menu::command(ui, p, "ui-bars-export-stream-list")
                        .item("database-export", aurora_i18n::tr!("ui-bars-export-stream-list"))
                    {
                        *action = BarAction::ExportStreamList;
                    }
                },
            );
            // Advanced › Release Keys (Tools.ReleaseKeys), greyed while no
            // script holds a control (Tools.EnableReleaseKeys); no shortcut
            let release = aurora_i18n::tr!("ui-bars-release-keys");
            if menu::command(ui, p, "ui-bars-release-keys").item_if("keyboard-filled", release, st.release_keys) {
                *action = BarAction::ReleaseKeys;
            }
        });
    }
    menu::command(ui, p, "common-help").submenu("help-circle-filled", aurora_i18n::tr!("common-help"), true, |ui| {
        // menu_viewer.xml: the viewer's wiki and the grid's help first, then
        // Check Grid status before the reports. The wiki is the project's
        // own, without the Legacy Viewer's F1 (the favourites' key here).
        // The grid's help shows only when the grid info gives a help page
        // (update_grid_help, llviewermenu.cpp).
        use super::context::{CtxAction, request};
        if menu::command(ui, p, "ui-bars-wiki").item("book-filled", aurora_i18n::tr!("ui-bars-wiki")) {
            request(ui.ctx(), CtxAction::OpenUrl(crate::links::WIKI.into()));
        }
        if let Some(help) = &st.grid_help
            && menu::command(ui, p, "ui-bars-knowledge-base").item_detail(
                "article-filled",
                aurora_i18n::tr!("ui-bars-knowledge-base"),
                &help.grid,
            )
        {
            request(ui.ctx(), CtxAction::OpenUrl(help.url.clone()));
        }
        menu::separator(ui, p);
        let grid_status = aurora_i18n::tr!("toolbar-command-grid-status");
        let tower = "building-broadcast-tower-filled";
        menu::identified(ui, "grid_status", |ui| {
            flip_window(ui, p, tower, grid_status, super::grid_status::WINDOW, &mut panels.grid_status)
        });
        if crate::updater::checks_enabled()
            && menu::command(ui, p, "update-check").item("download-filled", aurora_i18n::tr!("update-check"))
        {
            *action = BarAction::CheckUpdates;
        }
        if menu::command(ui, p, "bug-title").item("bug-filled", aurora_i18n::tr!("bug-title")) {
            *action = BarAction::ReportBug;
        }
        if menu::command(ui, p, "report-abuse-title").item("flag-filled", aurora_i18n::tr!("report-abuse-title")) {
            *action = BarAction::ReportAbuse;
        }
        // menu_viewer.xml: Help › Bumps, Pushes & Hits, after the reports
        let bumps = aurora_i18n::tr!("bumps-title");
        menu::identified(ui, "bumps", |ui| {
            flip_window(ui, p, "bounce-right-filled", bumps, super::bumps::WINDOW, &mut panels.bumps)
        });
        if st.release_notes
            && menu::command(ui, p, "help-server-release-notes").item("file-text-filled", aurora_i18n::tr!("help-server-release-notes"))
        {
            *action = BarAction::ServerReleaseNotes;
        }
        menu::separator(ui, p);
        let about = aurora_i18n::tr!("ui-bars-about");
        menu::identified(ui, "about", |ui| {
            flip_window(ui, p, "info-circle-filled", about, super::about::WINDOW, &mut panels.about)
        });
        let version = aurora_i18n::tr!("common-aurora-viewer", value0 = aurora_version::version().to_string());
        menu::info(ui, p, "info-circle-filled", &version);
        menu::separator(ui, p);
        menu::info(ui, p, "walk", aurora_i18n::tr!("ui-bars-walk-arrow-keys-double-tap-to-run"));
        menu::info(
            ui,
            p,
            "plane-tilt-filled",
            aurora_i18n::tr!("extra-jump-ascend-page-crouch-page-fly-home"),
        );
        menu::info(ui, p, "eye-filled", aurora_i18n::tr!("ui-bars-mouselook-m-chat-enter"));
        menu::info(ui, p, "mouse-filled", aurora_i18n::tr!("ui-bars-right-click-drag-orbit-wheel-zoom"));
        menu::info(
            ui,
            p,
            "keyboard-filled",
            aurora_i18n::tr!("ui-bars-editable-shortcuts-preferences-shortcuts"),
        );
    });
}

/// Me › Avatar health (menu_viewer.xml "avhealth"): the usual fixes of a
/// broken avatar, in the Legacy Viewer's order. Its default avatar resets
/// ("Character Test") and complexity information are left out.
fn health_menu(ui: &mut egui::Ui, p: &Palette, h: &HealthMenu) {
    use super::context::{CtxAction, request};
    menu::command(ui, p, "avatar-health-menu").submenu("medical-cross-filled", aurora_i18n::tr!("avatar-health-menu"), true, |ui| {
        if menu::command(ui, p, "avatar-health-stop-animations").item_keys(
            "player-stop-filled",
            aurora_i18n::tr!("avatar-health-stop-animations"),
            &h.stop_keys,
        ) {
            request(ui.ctx(), CtxAction::StopAnimationsKeepPermissions);
        }
        if menu::command(ui, p, "avatar-health-stop-animations-revoke")
            .item("player-stop-filled", aurora_i18n::tr!("avatar-health-stop-animations-revoke"))
        {
            request(ui.ctx(), CtxAction::StopAnimations);
        }
        if menu::command(ui, p, "avatar-health-undeform").item("stretching", aurora_i18n::tr!("avatar-health-undeform")) {
            request(ui.ctx(), CtxAction::Undeform);
        }
        if menu::command(ui, p, "ui-context-reset-skeleton").item("bone-filled", aurora_i18n::tr!("ui-context-reset-skeleton")) {
            request(
                ui.ctx(),
                CtxAction::ResetSkeleton {
                    avatar: h.me,
                    animations: false,
                },
            );
        }
        if menu::command(ui, p, "ui-context-reset-skeleton-and-animations")
            .item("run", aurora_i18n::tr!("ui-context-reset-skeleton-and-animations"))
        {
            request(
                ui.ctx(),
                CtxAction::ResetSkeleton {
                    avatar: h.me,
                    animations: true,
                },
            );
        }
        if menu::command(ui, p, "ui-context-rebake").item_keys("reload", aurora_i18n::tr!("ui-context-rebake"), &h.rebake_keys) {
            request(ui.ctx(), CtxAction::Rebake);
        }
        if menu::command(ui, p, "avatar-health-refresh-attachments").item_keys(
            "paperclip",
            aurora_i18n::tr!("avatar-health-refresh-attachments"),
            &h.refresh_keys,
        ) {
            request(ui.ctx(), CtxAction::RefreshAttachments);
        }
    });
}

fn build_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    panels: &mut Panels,
    action: &mut BarAction,
    ik_keys: &str,
    edit_particles: bool,
    save_to_contents: bool,
    options: crate::build::MenuOptions,
) {
    if menu::command(ui, p, "avatar-studio-title").check(
        "accessible-filled",
        aurora_i18n::tr!("avatar-studio-title"),
        panels.avatar_studio,
        true,
    ) {
        *action = run_command(ui.ctx(), "avatar_studio", panels);
    }
    if menu::command(ui, p, "poser-title").item("wand", aurora_i18n::tr!("poser-title")) {
        *action = BarAction::Poser;
    }
    if menu::command(ui, p, "ik-edit-title").toolbar_command_keys("ik_edit", ik_keys) {
        *action = BarAction::IkEdit;
    }
    let locked = ui.ctx().data(|d| d.get_temp::<bool>(rlva_build_locked_id())).unwrap_or(false);
    if menu::command(ui, p, "entry-box").item_if("box", aurora_i18n::tr!("ui-bars-build-ctrl-b"), !locked) {
        *action = BarAction::Build(0);
    }
    // the shortcuts in the keys column, so that the toolbar buttons keep
    // the short labels (menu_viewer.xml: Ctrl+1 to Ctrl+5); the menu
    // keys stay those saved interfaces already name
    for (mode, entry, id, label, key) in [
        (
            4,
            "build_focus",
            "build_focus",
            aurora_i18n::tr!("toolbar-command-build-focus"),
            "Digit1",
        ),
        (
            5,
            "build_grab",
            "build_grab",
            aurora_i18n::tr!("toolbar-command-build-grab"),
            "Digit2",
        ),
        (
            1,
            "entry-pencil-filled",
            "build_edit",
            aurora_i18n::tr!("toolbar-command-build-edit"),
            "Digit3",
        ),
        (
            2,
            "entry-circle-plus-filled",
            "build_create",
            aurora_i18n::tr!("toolbar-command-build-create"),
            "Digit4",
        ),
        (
            3,
            "entry-mountain-filled",
            "build_land",
            aurora_i18n::tr!("toolbar-command-build-land"),
            "Digit5",
        ),
    ] {
        let keys = crate::keybinds::chord_label(key, true, false, false);
        if menu::command(ui, p, entry).toolbar_command_keys_if(id, label, !locked, &keys) {
            *action = BarAction::Build(mode);
        }
    }
    // menu_viewer.xml: Build › Object › Edit Particles, greyed out until an
    // object we own is selected (LLEnableEditParticleSource)
    if menu::command(ui, p, "ui-bars-edit-particles").toolbar_command_tip(
        "edit_particles",
        edit_particles,
        if edit_particles {
            ""
        } else {
            aurora_i18n::tr!("particle-editor-menu-tip")
        },
    ) {
        *action = BarAction::EditParticles;
    }
    // menu_viewer.xml: Build › Object › Save Back to Object Contents, right
    // after Edit Particles
    if menu::command(ui, p, "ui-bars-save-to-object-contents").item_tip(
        "package-import",
        aurora_i18n::tr!("ui-bars-save-to-object-contents"),
        save_to_contents,
        if save_to_contents {
            ""
        } else {
            aurora_i18n::tr!("ui-bars-save-to-object-contents-tip")
        },
    ) {
        *action = BarAction::SaveToObjectContents;
    }
    menu::command(ui, p, "build-options-menu").submenu("adjustments-filled", aurora_i18n::tr!("build-options-menu"), true, |ui| {
        build_options_menu(ui, p, action, options);
    });
    menu::separator(ui, p);
    // Build › Import: the quick import bar's imports in its order, then the
    // advanced import, the local files and the import options (human
    // request, 2026-11-26)
    menu::command(ui, p, "import-types").submenu("file-upload-filled", aurora_i18n::tr!("import-menu"), true, |ui| {
        import_menu(ui, p, action);
    });
    if menu::command(ui, p, "blender-live-title").toolbar_command("blender_live") {
        *action = BarAction::BlenderLive;
    }
}

/// Build › Import's entries, each its toolbar command.
fn import_menu(ui: &mut egui::Ui, p: &Palette, action: &mut BarAction) {
    let types = [
        ("import_texture", "import-menu-textures", aurora_i18n::tr!("import-menu-textures")),
        (
            "import_animation",
            "import-menu-animations",
            aurora_i18n::tr!("import-menu-animations"),
        ),
        ("import_sound", "import-menu-sounds", aurora_i18n::tr!("import-menu-sounds")),
        (
            "import_material",
            "import-menu-materials",
            aurora_i18n::tr!("import-menu-materials"),
        ),
        ("import_mesh", "import-menu-meshes", aurora_i18n::tr!("import-menu-meshes")),
    ];
    for (id, key, label) in types {
        if menu::command(ui, p, key).toolbar_command_keys_if(id, label, true, "")
            && let Some(choice) = super::toolbar::presets::import_choice(id)
        {
            *action = BarAction::ImportType(choice);
        }
    }
    menu::separator(ui, p);
    if menu::command(ui, p, "toolbar-import-advanced").toolbar_command_keys_if(
        "import_advanced",
        aurora_i18n::tr!("toolbar-import-advanced"),
        true,
        "",
    ) {
        *action = BarAction::ImportAdvanced;
    }
    if menu::command(ui, p, "toolbar-import-local").toolbar_command_keys_if(
        "import_local",
        aurora_i18n::tr!("toolbar-import-local"),
        true,
        "",
    ) && let Some(choice) = super::toolbar::presets::import_choice("import_local")
    {
        *action = BarAction::ImportType(choice);
    }
    if menu::command(ui, p, "import-menu-options").toolbar_command_keys_if(
        "import_settings",
        aurora_i18n::tr!("import-menu-options"),
        true,
        "",
    ) {
        *action = BarAction::ImportSettings;
    }
}

/// Build › Options of menu_viewer.xml: the selection filters, then what
/// the selection shows. The entries stay open to set several in a row.
fn build_options_menu(ui: &mut egui::Ui, p: &Palette, action: &mut BarAction, options: crate::build::MenuOptions) {
    let mut o = options;
    menu::command(ui, p, "build-compact-owned-only").toggle("user-check", aurora_i18n::tr!("build-compact-owned-only"), &mut o.owned_only);
    menu::command(ui, p, "build-compact-movable-only").toggle(
        "arrows-move",
        aurora_i18n::tr!("build-compact-movable-only"),
        &mut o.movable_only,
    );
    menu::command(ui, p, "build-options-locked-only").toggle(
        "lock-filled",
        aurora_i18n::tr!("build-options-locked-only"),
        &mut o.locked_only,
    );
    menu::command(ui, p, "build-options-copyable-only").toggle(
        "copy-filled",
        aurora_i18n::tr!("build-options-copyable-only"),
        &mut o.copyable_only,
    );
    menu::command(ui, p, "build-compact-probes").toggle("sphere", aurora_i18n::tr!("build-compact-probes"), &mut o.probes);
    menu::command(ui, p, "build-compact-surrounding").toggle("focus-2", aurora_i18n::tr!("build-compact-surrounding"), &mut o.surrounding);
    menu::command(ui, p, "build-options-group-owned").toggle(
        "users-group",
        aurora_i18n::tr!("build-options-group-owned"),
        &mut o.group_owned,
    );
    menu::separator(ui, p);
    menu::command(ui, p, "build-compact-highlight").toggle("eye-filled", aurora_i18n::tr!("build-compact-highlight"), &mut o.highlight);
    menu::command(ui, p, "build-options-hidden-selection").toggle(
        "eye-closed",
        aurora_i18n::tr!("build-options-hidden-selection"),
        &mut o.hidden_selection,
    );
    menu::command(ui, p, "build-options-light-radius").toggle(
        "bulb-filled",
        aurora_i18n::tr!("build-options-light-radius"),
        &mut o.light_radius,
    );
    menu::command(ui, p, "build-options-probe-volumes").toggle(
        "sphere",
        aurora_i18n::tr!("build-options-probe-volumes"),
        &mut o.probe_volumes,
    );
    menu::separator(ui, p);
    // the same window as the inventory's New › Default permissions
    if menu::command(ui, p, "inventory-default-permissions").item("shield-lock-filled", aurora_i18n::tr!("inventory-default-permissions")) {
        *action = BarAction::DefaultPermissions;
        return;
    }
    if o != options {
        *action = BarAction::BuildOptions(o);
    }
}

/// LindenXchange and Script Library of menu_viewer.xml (PromptShowURL).
const LINDEX_MARKET: &str = "https://secondlife.com/my/lindex/market.php";
const SCRIPT_LIBRARY: &str = "https://wiki.secondlife.com/wiki/LSL_Library";

/// Inventory and gestures, then the entries of the Legacy Viewer's Content
/// menu that Aurora's World menu does not hold already (Search and SL
/// Marketplace are there). L$ Market Data shows on the Second Life grids
/// only (GridCheck "secondlife"), as the Marketplace.
///
/// The pages go through the links' usual path (`CtxAction::OpenUrl`): the
/// Legacy Viewer's WebLaunchExternalTarget question is Aurora's link check,
/// which lets the well-known sites through and asks for the others.
/// Message of the day is greyed out when the grid sent none, instead of
/// writing an empty line.
fn contents_menu(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, action: &mut BarAction, marketplace: bool, motd: bool) {
    use super::context::{CtxAction, request};
    menu::identified(ui, "common-inventory", |ui| {
        flip_window(
            ui,
            p,
            "briefcase-filled",
            aurora_i18n::tr!("common-inventory"),
            "inventory",
            &mut panels.inventory,
        )
    });
    window_entry(ui, p, panels, action, "inventory_dual");
    window_entry(ui, p, panels, action, "texture_library");
    let gestures = crate::keybinds::chord_label("KeyG", true, false, false);
    if menu::command(ui, p, "gesture-title").item_keys("hand-move", aurora_i18n::tr!("gesture-title"), &gestures) {
        super::widgets::toggle_floater(ui.ctx(), "gestures", &mut panels.gestures);
    }
    menu::separator(ui, p);
    if marketplace && menu::command(ui, p, "ui-bars-market-data").item("chart-candle-filled", aurora_i18n::tr!("ui-bars-market-data")) {
        request(ui.ctx(), CtxAction::OpenUrl(LINDEX_MARKET.into()));
    }
    if menu::command(ui, p, "ui-bars-script-library").item("code", aurora_i18n::tr!("ui-bars-script-library")) {
        request(ui.ctx(), CtxAction::OpenUrl(SCRIPT_LIBRARY.into()));
    }
    window_entry(ui, p, panels, action, "webbrowser");
    menu::separator(ui, p);
    if menu::command(ui, p, "ui-bars-message-of-the-day").item_if("message-filled", aurora_i18n::tr!("ui-bars-message-of-the-day"), motd) {
        *action = BarAction::MessageOfTheDay;
    }
}

/// Refresh live labels, availability and check marks without any input.
pub(crate) fn collect_menu(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, st: &StatusInfo) {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("main_menu_catalogue").invisible());
    let mut action = BarAction::None;
    let mut catalogue = super::toolbar::commands::scope(&mut child, None, |ui| main_menus(ui, p, panels, st, &mut action, true));
    catalogue
        .entries
        .extend(super::toolbar::COMMANDS.iter().map(|command| super::toolbar::commands::Entry {
            button: super::skin::ToolButton {
                command: command.id.into(),
                icon: command.icon.into(),
                tooltip: String::new(),
            },
            parent: "catalogue".into(),
            group: false,
            info: false,
            separator: false,
            enabled: command.ready,
            checked: None,
            keys: String::new(),
        }));
    super::toolbar::commands::publish(ui.ctx(), catalogue);
}

pub(crate) fn dispatch_menu(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, st: &StatusInfo) -> BarAction {
    let Some(command) = super::toolbar::commands::take_request(ui.ctx()) else {
        return BarAction::None;
    };
    if !command.starts_with(super::toolbar::commands::PREFIX) {
        return run_command(ui.ctx(), &command, panels);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("main_menu_dispatch").invisible());
    let mut action = BarAction::None;
    super::toolbar::commands::scope(&mut child, Some(command), |ui| main_menus(ui, p, panels, st, &mut action, true));
    action
}

/// Draw a (white mask) icon tinted, centered in `rect`.
fn paint_icon(ui: &egui::Ui, icons: &Icons, name: &str, rect: egui::Rect, size: f32, tint: Color32) {
    if let Some(t) = icons.get(name) {
        let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(size));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

/// Back / forward arrow of the navigation bar; `dest` is the history entry
/// it leads to (None = disabled).
/// A back / forward arrow: whether it was clicked, and the place chosen
/// in its list of the session's places.
fn nav_arrow(ui: &mut egui::Ui, p: &Palette, icons: &Icons, left: bool, st: &StatusInfo) -> (bool, Option<BarAction>) {
    let dest = if left { st.tp_back.as_deref() } else { st.tp_forward.as_deref() };
    let (rect, resp) = ui.allocate_exact_size(TOP_SLOT, egui::Sense::click());
    let enabled = dest.is_some();
    let hot = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if enabled && hot {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    let col = if !enabled {
        p.muted_dim.gamma_multiply(0.6)
    } else if hot {
        p.ink
    } else {
        p.muted
    };
    paint_icon(ui, icons, if left { "arrow-left" } else { "arrow-right" }, rect, TOP_ICON, col);
    let resp = resp.on_hover_text(arrow_tip(left, dest, st));
    if left {
        islands::demo_open(ui.ctx(), &resp, demo::Open::TpList);
    }
    let (clicked, chosen) = tp_list::arrow(ui, p, &resp, st, None);
    (clicked && enabled, chosen)
}

/// The tooltip of a back / forward arrow: where it leads, and how to list
/// the session's places when there are some.
fn arrow_tip(left: bool, dest: Option<&str>, st: &StatusInfo) -> String {
    let tip = match dest {
        Some(d) if left => aurora_i18n::tr!("ui-bars-back", d = d.to_string()),
        Some(d) => aurora_i18n::tr!("ui-bars-next", d = d.to_string()),
        None if left => aurora_i18n::tr!("ui-bars-no-previous-destination").to_owned(),
        None => aurora_i18n::tr!("ui-bars-no-next-destination").to_owned(),
    };
    if dest.is_some() && tp_list::has_list(st) {
        format!("{tip}\n{}", aurora_i18n::tr!("ui-bars-tp-list-tip"))
    } else {
        tip
    }
}

/// Circled "i" (About Land) at the start of the location field.
fn info_button(ui: &mut egui::Ui, p: &Palette, icons: &Icons) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), egui::Sense::click());
    let col = if resp.hovered() { p.ink } else { p.muted };
    paint_icon(ui, icons, "info-circle-filled", rect, 16.0, col);
    resp.on_hover_text(aurora_i18n::tr!("common-about-land")).clicked()
}

/// Width kept for the landmark star at the right end of the location field.
const STAR_W: f32 = 22.0;

/// LLLocationInputCtrl's add landmark button: an outline star opening the
/// quick menu (Favorites, Landmarks, the Create Landmark window), lit in
/// amber when a landmark of the Favorites or Landmarks folders lies on the
/// agent's parcel; a click then edits it.
fn landmark_star(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    found: Option<&super::landmark_create::ParcelLandmark>,
) -> Option<StarAction> {
    use super::parcel_icons::{GLYPH, SLOT_HEIGHT, SLOT_WIDTH, glyph_rect};
    // the slot and the glyph of the parcel icons on its left: same size,
    // same centering, same hover face
    let (slot, resp) = ui.allocate_exact_size(Vec2::new(SLOT_WIDTH, SLOT_HEIGHT), egui::Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(slot.expand(1.0), ui.visuals().window_corner_radius, p.raised);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let glyph = glyph_rect(slot);
    if let Some(lm) = found {
        paint_icon(ui, icons, "star-filled", glyph, GLYPH, p.amber);
        let tip = if lm.favorite {
            aurora_i18n::tr!("landmark-star-in-favorites", name = lm.name.clone())
        } else {
            aurora_i18n::tr!("landmark-star-in-landmarks", name = lm.name.clone())
        };
        return resp.on_hover_text(tip).clicked().then_some(StarAction::Edit(lm.item));
    }
    paint_icon(ui, icons, "star", glyph, GLYPH, if resp.hovered() { p.ink } else { p.muted });
    let mut out = None;
    menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        out = star_menu(ui, p);
    });
    resp.on_hover_text(aurora_i18n::tr!("landmark-star-add"));
    out
}

/// The outline star's quick menu: Favorites, Landmarks, the Create Landmark
/// window.
fn star_menu(ui: &mut egui::Ui, p: &Palette) -> Option<StarAction> {
    let p = &p.window();
    let mut out = None;
    if menu::item(ui, p, "star-filled", aurora_i18n::tr!("landmark-star-add-favorites")) {
        out = Some(StarAction::AddFavorite);
    }
    if menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("landmark-star-add-landmarks")) {
        out = Some(StarAction::AddLandmark);
    }
    if menu::item(ui, p, "dots-filled", aurora_i18n::tr!("landmark-star-more")) {
        out = Some(StarAction::MoreOptions);
    }
    out
}

/// Height of the chips of the top bar (voice light, flying, sitting).
const CHIP_HEIGHT: f32 = 18.0;

/// A state of our avatar (flying, sitting): the accent tint of an active
/// toolbar button, its label centered on its letters.
fn state_chip(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(11.5), p.ink);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 14.0, CHIP_HEIGHT), egui::Sense::hover());
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.40));
    super::widgets::paint_ink_centered(ui.painter(), galley, rect.center(), p.ink);
}

/// The colour and the name of the voice connection's state.
fn voice_state(p: &Palette, light: crate::voice::VoiceLight) -> (Color32, &'static str) {
    use crate::voice::VoiceLight as L;
    match light {
        L::Connected => (p.success, aurora_i18n::tr!("common-voice-connected")),
        L::Connecting => (p.amber, aurora_i18n::tr!("common-connecting-to-voice")),
        L::Down => (p.danger, aurora_i18n::tr!("ui-bars-voice-not-connected")),
        L::Off => (p.muted_dim, aurora_i18n::tr!("common-voice-disabled")),
    }
}

/// The voice light as a dot on the microphone's upper right, ringed with
/// the bar's colour, pulsing while connecting (the mockup's `.vdot`).
fn voice_dot(ui: &egui::Ui, p: &Palette, icon: egui::Rect, light: crate::voice::VoiceLight) {
    let (col, _) = voice_state(p, light);
    let center = icon.right_top() + Vec2::new(0.5, 1.5);
    let col = if light == crate::voice::VoiceLight::Connecting {
        let t = ui.input(|i| i.time) as f32;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        col.gamma_multiply(0.55 + 0.45 * (t * 5.0).sin().abs())
    } else {
        col
    };
    ui.painter().circle_filled(center, 3.5, p.bar);
    ui.painter().circle_filled(center, 2.25, col);
}

/// Voice connection light: green connected, orange connecting, red not
/// connected, grey turned off. Returns true when clicked (voice settings).
fn voice_light(ui: &mut egui::Ui, p: &Palette, icons: &Icons, light: crate::voice::VoiceLight, why: &str) -> bool {
    use crate::voice::VoiceLight as L;
    let (col, state) = voice_state(p, light);
    // as wide as its content, with the same margin on both sides (the label
    // changes with the language)
    const MARGIN: f32 = 6.0;
    const LABEL_AT: f32 = MARGIN + 25.0;
    let font = egui::FontId::proportional(10.5);
    let label_width = ui
        .painter()
        .layout_no_wrap(aurora_i18n::tr!("common-voice").to_owned(), font.clone(), p.muted)
        .size()
        .x;
    let width = (LABEL_AT + label_width + MARGIN).ceil();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, CHIP_HEIGHT), egui::Sense::click());
    let painter = ui.painter();
    let radius = ui.visuals().window_corner_radius;
    let face = if resp.hovered() {
        p.raised.lerp_to_gamma(p.ink, 0.16)
    } else {
        p.raised
    };
    painter.rect_filled(rect, radius, face);
    let dot = egui::pos2(rect.left() + MARGIN + 4.0, rect.center().y);
    if light == L::Connecting {
        // pulse while connecting
        let t = ui.input(|i| i.time) as f32;
        let a = 0.55 + 0.45 * (t * 5.0).sin().abs();
        painter.circle_filled(dot, 4.0, col.gamma_multiply(a));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    } else {
        painter.circle_filled(dot, 4.0, col);
    }
    if light == L::Connected {
        painter.circle_stroke(dot, 6.0, egui::Stroke::new(1.0, col.gamma_multiply(0.35)));
    }
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + MARGIN + 17.0, rect.center().y), Vec2::splat(12.0));
    paint_icon(
        ui,
        icons,
        "microphone-filled",
        icon_rect,
        12.0,
        if resp.hovered() { p.ink } else { p.muted },
    );
    let color = if resp.hovered() { p.ink } else { p.muted };
    let label = ui
        .painter()
        .layout_no_wrap(aurora_i18n::tr!("common-voice").to_owned(), font, color);
    super::widgets::paint_ink_left(ui.painter(), label, egui::pos2(rect.left() + LABEL_AT, rect.center().y), color);
    let tip = if why.is_empty() || why == state {
        state.to_owned()
    } else {
        format!("{state}\n{why}")
    };
    resp.on_hover_text(aurora_i18n::tr!("ui-bars-click-sound-and-voice-settings", tip = tip.to_string()))
        .clicked()
}

/// Location of the navigation bar (LLLocationInputCtrl): shows "Parcel,
/// Region (x, y, z)"; a click turns it into the SLURL of the position,
/// selected and ready to copy; typing or pasting a place then Enter
/// teleports there; Escape or a click elsewhere restores the location.
fn location_field(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, st: &StatusInfo, loc: &str, w: f32) -> Option<BarAction> {
    location_field_scoped(ui, p, panels, st, loc, w, egui::Id::unique("nav_location_edit"))
}

#[allow(clippy::too_many_arguments)]
fn location_field_scoped(
    ui: &mut egui::Ui,
    p: &Palette,
    panels: &mut Panels,
    st: &StatusInfo,
    loc: &str,
    w: f32,
    id: egui::Id,
) -> Option<BarAction> {
    let slurl = st.slurl.as_str();
    let Some(text) = panels.nav_edit.as_mut() else {
        // exactly the text width (truncated when too long): the maturity badge
        // stays right after the location
        let text_w = ui
            .painter()
            .layout_no_wrap(loc.to_owned(), egui::FontId::proportional(12.0), p.ink)
            .size()
            .x;
        let lw = text_w.min(w).ceil();
        // a web address in the parcel's name opens in the browser, as the
        // Legacy Viewer's LLURLLineEditor links it (LLUrlRegistry)
        let link_color = crate::ui::colors::text(crate::ui::colors::get().chat_urls);
        let (resp, link_hovered, link_clicked) = ui
            .allocate_ui_with_layout(Vec2::new(lw, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(lw);
                let mut job = egui::text::LayoutJob::default();
                let mut links = Vec::new();
                let mut chars = 0;
                for (run, url) in place::link_runs(loc) {
                    let start = chars;
                    chars += run.chars().count();
                    let (color, underline) = match url {
                        Some(_) => (link_color, egui::Stroke::new(1.0, link_color)),
                        None => (p.ink, egui::Stroke::NONE),
                    };
                    job.append(
                        run,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(12.0),
                            color,
                            underline,
                            ..Default::default()
                        },
                    );
                    if let Some(url) = url {
                        links.push((start..chars, url.to_owned()));
                    }
                }
                let (origin, galley, resp) = egui::Label::new(job).truncate().sense(egui::Sense::click()).layout_in_ui(ui);
                if ui.is_rect_visible(resp.rect) {
                    ui.painter().add(egui::epaint::TextShape::new(origin, galley.clone(), p.ink));
                }
                let mut link_hovered = false;
                let mut link_clicked = false;
                for (i, (range, url)) in links.iter().enumerate() {
                    for (j, rect) in crate::ui::chat::range_rects(&galley, origin, range.clone()).into_iter().enumerate() {
                        if rect.width() <= 0.5 {
                            continue;
                        }
                        let link = ui.interact(rect, egui::Id::unique(("nav_location_link", i, j)), egui::Sense::click());
                        if link.hovered() {
                            link_hovered = true;
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if link.on_hover_text(url).clicked() {
                            crate::ui::chat::open_web_link(ui.ctx(), url);
                            link_clicked = true;
                        }
                    }
                }
                (resp, link_hovered, link_clicked)
            })
            .inner;
        let resp = resp.on_hover_text(aurora_i18n::tr!(
            "ui-bars-click-to-copy-the-slurl-or-enter-a-destination",
            loc = loc.to_string()
        ));
        if resp.hovered() && !link_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if resp.clicked() && !link_clicked {
            panels.nav_edit = Some(slurl.to_owned());
            panels.nav_edit_new = true;
        }
        // AURORA_DEMO_BARS=legacy,locations: a place being typed
        if demo::get().locations && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == location_suggest::DEMO_FRAME {
            panels.nav_edit = Some(location_suggest::DEMO_TYPED.to_owned());
            panels.nav_edit_new = true;
        }
        return None;
    };
    // the landmarks and places the typed text names: none for the SLURL
    // the field opens with; @showloc keeps them, as
    // LLLocationInputCtrl::rebuildLocationHistory has no RLVa test
    let (list_id, picker_key) = (id.with("suggestions"), id.with("picker"));
    let mut picker = location_suggest::Picker::load(ui.ctx(), picker_key);
    picker.refresh(&st.landmarks, st.tp_session.items, text, *text != slurl);
    // the arrows and Enter go to the list before the field takes them
    let (mut take, moved) = if !panels.nav_edit_new && ui.memory(|m| m.has_focus(id)) {
        picker.keys(ui, id)
    } else {
        (None, false)
    };
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .frame(egui::Frame::NONE.inner_margin(crate::ui::widgets::field_text_margin(ui.ctx(), &egui::FontId::proportional(12.0))))
            .font(egui::FontId::proportional(12.0))
            .text_color(p.ink)
            .hint_text(aurora_i18n::tr!("ui-bars-slurl-region-x-y-z-or-region-name"))
            .desired_width(w),
    );
    if panels.nav_edit_new {
        // focus first; once focused, select everything (ready to copy, or to
        // be replaced by typing / pasting)
        resp.request_focus();
        if resp.has_focus() {
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let n = text.chars().count();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(n),
            )));
            state.store(ui.ctx(), id);
            panels.nav_edit_new = false;
        }
        ui.ctx().request_repaint();
        return None;
    }
    picker.refresh(&st.landmarks, st.tp_session.items, text, *text != slurl);
    if !picker.list().is_empty()
        && let Some(i) = location_suggest::list_area(ui, p, list_id, resp.rect, picker.list(), picker.chosen(), moved)
    {
        take = picker.list().get(i).cloned();
    }
    let has_list = !picker.list().is_empty();
    picker.store(ui.ctx(), picker_key);
    if let Some(s) = take {
        panels.nav_edit = None;
        ui.memory_mut(|m| m.surrender_focus(id));
        return Some(s.action());
    }
    // a press on the list takes the field's focus: the list stays until
    // the click lands on a row
    let on_list = has_list
        && ui.ctx().pointer_interact_pos().and_then(|pos| ui.ctx().layer_id_at(pos))
            == Some(egui::LayerId::new(egui::Order::Foreground, list_id));
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if enter {
        let typed = std::mem::take(text);
        panels.nav_edit = None;
        if !typed.trim().is_empty() {
            return Some(BarAction::TeleportTo(typed));
        }
    } else if escape || (!resp.has_focus() && !on_list) {
        // Escape or a click elsewhere: back to the location as it was
        panels.nav_edit = None;
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    None
}

fn small(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

/// A readout of the navigation bar as wide as it was lately
/// (`islands::held_width`), its text centred: the frame rate, the latency
/// or the clock changing does not move what is left of it (#1246).
fn steady_label(ui: &mut egui::Ui, id: &str, text: String, color: Color32, sense: egui::Sense) -> egui::Response {
    let w = islands::held_width(ui, egui::Id::unique(("bars_legacy_readout", id)), &text, 12.0);
    let h = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(12.0)));
    ui.add_sized(Vec2::new(w, h), egui::Label::new(small(text, color)).sense(sense))
}

/// The bell of the navigation bar: its count, its style (Preferences ›
/// Aurora › Notifications) and do not disturb (the paused bell, which a
/// right click turns on and off, #491).
#[derive(Debug, Clone, Copy, Default)]
pub struct BellState {
    pub unread: usize,
    pub aurora: bool,
    pub dnd: bool,
}

/// Top chrome: a single navigation bar (Aurora menu, notifications,
/// teleport history, location) with the status on its right (balance,
/// time, ping, media and volumes, frame rate). Aurora's notification center
/// puts its bell at the right end (`bell.aurora`), Firestorm's next to the
/// wolf.
#[allow(clippy::too_many_arguments)]
pub fn top_bars(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    layout: &Layout,
    panels: &mut Panels,
    st: &StatusInfo,
    audio: &mut crate::settings::AudioSettings,
    audio_ui: &mut super::audio::AudioUi,
    media: super::audio::MediaState,
    notif: &mut super::notifications::NotifUi,
    bell: BellState,
    toolbar: &mut super::toolbar::ToolbarUi,
    settings: &super::toolbar::ToolbarSettings,
) -> (BarAction, super::audio::AudioAction) {
    if !st.classic_bars {
        return islands::top(ui, p, icons, panels, st, audio, audio_ui, media, notif, bell, toolbar, settings);
    }
    // green in god mode, the favourites' row under it left as it is
    let usual = p;
    let p = &usual.top_bar();
    let mut action = BarAction::None;
    let mut audio_action = super::audio::AudioAction::None;
    let mut glass = None;
    let bar = egui::Panel::top("nav_bar")
        .frame(bar_frame(p))
        .exact_size(layout.nav_bar_height)
        .show(ui, |ui| {
            glass = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
            // the bar's background spans the whole window width
            ui.set_min_width(ui.available_width());
            ui.horizontal_centered(|ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.style_mut().visuals.button_frame = false;
                // Aurora menu (white wolf): Me, Communicate, World, Build, Contents, Advanced, Help
                let main_button = top::button("aurora_menu", "wolf");
                let width = top::width(ui, settings, &main_button);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, islands::SLOT), egui::Sense::hover());
                let response = top::native(ui, p, icons, settings, &main_button, rect, egui::Id::unique("classic_main_menu"));
                toolbar.source(&response, p, &main_button, settings.locked);
                toolbar.appearance_context(&response, p, &main_button, settings.locked);
                menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                    menu::searchable(ui, usual, |ui| super::toolbar::commands::show(ui, usual, toolbar, settings, ""));
                });
                // Firestorm's notification well: the bell next to the wolf
                if !bell.aurora {
                    let resp = super::notifications::bell(ui, p, icons, bell.unread, notif.open, bell.dnd, false);
                    notif.anchor = Some(crate::ui::bar_scale::to_screen_pos(ui.ctx(), resp.rect.left_bottom()));
                    notif.bell = Some(crate::ui::bar_scale::to_screen(ui.ctx(), resp.rect));
                    if resp.clicked() {
                        notif.open = !notif.open;
                    }
                    if bell_menu(&resp, p, bell.dnd) {
                        action = BarAction::SetStatus(super::notifications::bell_dnd_toggled(st.status));
                    }
                }
                // online status (away, do not disturb, automatic responses)
                if st.show_bug_report {
                    let resp = icon_button_response(ui, p, icons, "bug-filled", aurora_i18n::tr!("bug-title"), TOP_ICON);
                    if resp.clicked() {
                        action = BarAction::ReportBug;
                    }
                    bug_menu(&resp, p, toolbar, settings.locked, &mut action, false);
                }
                status_dot(ui, p, st.status, &mut action);
                // back / forward through the teleport history, home (Firestorm navigation bar)
                for left in [true, false] {
                    let (clicked, chosen) = nav_arrow(ui, p, icons, left, st);
                    if clicked {
                        action = if left {
                            BarAction::TeleportBack
                        } else {
                            BarAction::TeleportForward
                        };
                    }
                    if let Some(a) = chosen {
                        action = a;
                    }
                }
                let (home, go) = icon_button_greyable(
                    ui,
                    p,
                    icons,
                    "Home_Off",
                    aurora_i18n::tr!("common-go-home"),
                    TOP_ICON,
                    st.can_go_home,
                );
                if go {
                    action = BarAction::TeleportHome;
                }
                if home_menu(&home, p, st.can_set_home) {
                    action = BarAction::SetHome;
                }
                ui.add_space(6.0);

                // status on the right (laid out from the right edge), the location
                // field takes what is left
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.add_space(2.0);
                    // Aurora's center: the bell at the right end, after the
                    // frame rate, its cards unroll under it
                    if bell.aurora {
                        // room for the count at the window's edge
                        ui.add_space(4.0);
                        let resp = super::notification_center::bell(ui, p, icons, &notif.center, bell.unread, notif.open, bell.dnd, false);
                        notif.anchor = Some(crate::ui::bar_scale::to_screen_pos(ui.ctx(), resp.rect.left_bottom()));
                        notif.bell = Some(crate::ui::bar_scale::to_screen(ui.ctx(), resp.rect));
                        if resp.clicked() {
                            notif.open = !notif.open;
                        }
                        if bell_menu(&resp, p, bell.dnd) {
                            action = BarAction::SetStatus(super::notifications::bell_dnd_toggled(st.status));
                        }
                    }
                    let shown_fps = islands::shown_fps(st);
                    let fps_col = if shown_fps >= 50.0 {
                        p.teal
                    } else if shown_fps >= 25.0 {
                        p.amber
                    } else {
                        p.danger
                    };
                    // frame generation's tag follows the frames shown
                    if st.fg_rates.is_some() {
                        super::perf::fg_tag(ui, p, 12.0, fps_col);
                    }
                    // a click opens (or closes) the performance window
                    let fps = steady_label(ui, "fps", islands::fps_readout(st), fps_col, egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    graphics::hover(&fps, p, st, &mut action);
                    if fps.clicked() {
                        super::widgets::toggle_floater(ui.ctx(), "perf", &mut panels.perf);
                    }
                    audio_action = super::audio::top_controls(ui, p, icons, audio, audio_ui, media, super::audio::BAR_SLOT);
                    if voice_light(ui, p, icons, st.voice.0, &st.voice.1) {
                        action = BarAction::VoicePrefs;
                    }
                    steady_label(ui, "ping", islands::ping_text(st.ping_ms), p.muted, egui::Sense::hover())
                        .on_hover_text(aurora_i18n::tr!("ui-bars-region-latency"));
                    // a left click switches SLT and local time
                    let island = st.system_island;
                    let clock = steady_label(ui, "clock", clock::text(island), p.muted, egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(clock::hover_text(island));
                    if clock.clicked() {
                        action = BarAction::SystemIsland(crate::settings::SystemIsland {
                            clock_zone: clock::next(island.clock_zone),
                            ..island
                        });
                    }
                    if let Some(b) = st.balance.filter(|_| st.show_balance) {
                        // a click opens the L$ purchase, a right click hides it
                        let text = format!("{b} {}", aurora_i18n::currency());
                        let font = egui::FontId::proportional(12.0);
                        let width = super::balance_gains::number_width(ui.painter(), &text, &font);
                        let height = ui.fonts_mut(|f| f.row_height(&font));
                        let (rect, balance) = ui.allocate_exact_size(Vec2::new(width.ceil(), height), egui::Sense::click());
                        let left = egui::pos2(rect.left(), rect.center().y);
                        super::balance_gains::paint_number(ui.painter(), &text, &font, left, p.written_on_bar(st.balance_ink));
                        let balance = balance
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(aurora_i18n::tr!("ui-bars-balance-click-to-buy-l"));
                        if balance.clicked() {
                            action = BarAction::BuyCurrency;
                        }
                        let anchor = super::balance_gains::Anchor {
                            right: balance.rect.right(),
                            text_top: balance.rect.top(),
                            top: balance.rect.bottom() + 4.0,
                        };
                        super::balance_gains::paint(ui.ctx(), usual, &st.balance_gains, &anchor, font);
                        menu::context_menu(&balance, p, |ui| balance_menu(ui, p, st, &mut action));
                    }
                    // the conversations' thumbnails, left of the balance as
                    // the Legacy Viewer's chiclets (#1134)
                    let size = super::chat::thumbnails::BAR_SIZE;
                    let w = super::chat::thumbnails::top_room(
                        st.conversation_thumbnails_scroll,
                        st.conversation_thumbnails,
                        size,
                        0.0,
                        ui.available_width() / 3.0,
                    );
                    if w > 0.0 {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, size), egui::Sense::hover());
                        super::chat::thumbnails::reserve_top(ui.ctx(), rect, size, false, Some(ui.layer_id()));
                    }
                    for (on, text) in [
                        (st.flying, aurora_i18n::tr!("ui-bars-flying")),
                        (st.seated, aurora_i18n::tr!("ui-bars-sitting")),
                    ] {
                        if on {
                            state_chip(ui, p, text);
                        }
                    }
                    // Pause clouds lasts the session: say so, and a click ends it
                    if st.clouds_paused
                        && super::widgets::action_button(
                            ui,
                            p,
                            "cloud-filled",
                            aurora_i18n::tr!("ui-bars-clouds-paused"),
                            super::widgets::ActionKind::Flat,
                            Vec2::new(0.0, CHIP_HEIGHT + 4.0),
                        )
                        .on_hover_text(aurora_i18n::tr!("ui-bars-clouds-paused-tip"))
                        .clicked()
                    {
                        action = BarAction::ResumeClouds;
                    }
                    ui.add_space(4.0);
                    if settings.address_visible.unwrap_or(true) {
                        // (the field keeps its own background, and what is
                        // written on it its usual colours)
                        let p = usual;
                        egui::Frame::new()
                            .fill(p.field)
                            .corner_radius(ui.visuals().window_corner_radius)
                            .inner_margin(egui::Margin::symmetric(8, 1))
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 4.0).max(160.0));
                                // the whole field is clickable (widgets added later, like the
                                // ⓘ button, stay on top of this area)
                                let field = ui.max_rect().expand2(Vec2::new(8.0, 1.0));
                                let field = egui::Rect::from_x_y_ranges(
                                    field.x_range(),
                                    ui.max_rect().center().y - 10.0..=ui.max_rect().center().y + 10.0,
                                );
                                let bg = ui.interact(field, ui.scope_id().with("nav_location_area"), egui::Sense::click());
                                if panels.nav_edit.is_none() {
                                    if bg.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                                    }
                                    if bg.clicked() {
                                        panels.nav_edit = Some(st.slurl.clone());
                                        panels.nav_edit_new = true;
                                    }
                                }
                                let mut loc = String::new();
                                if !st.parcel.is_empty() {
                                    loc.push_str(st.parcel);
                                    loc.push_str(", ");
                                }
                                loc.push_str(&format!(
                                    "{} ({:.0}, {:.0}, {:.0})",
                                    st.region, st.position.x, st.position.y, st.position.z
                                ));
                                // LLAgentUI::buildLocationString (llagentui.cpp): "(Hidden
                                // parcel), (Hidden region)" under @showloc; the field still
                                // opens on the SLURL, hidden in its turn
                                // (LLLocationInputCtrl::changeLocationPresentation)
                                if st.location_hidden {
                                    loc = format!("{}, {}", st.parcel, st.region);
                                }
                                if !st.maturity.is_empty() {
                                    loc.push_str(&format!(" - {}", st.maturity));
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    if info_button(ui, p, icons) {
                                        let id = super::land::window_id(panels.about_land_classic);
                                        super::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
                                    }
                                    // keep the maturity badge and the parcel icons visible when
                                    // the field is narrow; the icons go first in a very narrow
                                    // window (they would spill over the clock)
                                    // (the room before them is where the shader notice's
                                    // spinner turns, `shader_notice.rs`: kept at all times,
                                    // so that nothing moves when it comes and goes)
                                    const BEFORE_ICONS: f32 = 20.0;
                                    let icons_w = if st.parcel_icons.is_empty() {
                                        0.0
                                    } else {
                                        super::parcel_icons::width(ui, &st.parcel_icons) + BEFORE_ICONS
                                    };
                                    let icons_w = if ui.available_width() - 24.0 - STAR_W - icons_w >= 80.0 {
                                        icons_w
                                    } else {
                                        0.0
                                    };
                                    let w = (ui.available_width() - 24.0 - STAR_W - icons_w).max(40.0);
                                    ui.allocate_ui(Vec2::new(w, 18.0), |ui| {
                                        if let Some(a) = location_field(ui, p, panels, st, &loc, w) {
                                            action = a;
                                        }
                                    });
                                    super::widgets::maturity_badge(ui, p, st.maturity, 14.0);
                                    // parcel abilities then the landmark star, anchored to
                                    // the right edge of the field
                                    let notice = super::shader_notice::in_bar(ui.ctx());
                                    if icons_w > 0.0 {
                                        let lead = (ui.available_width() - icons_w + BEFORE_ICONS - STAR_W).max(0.0);
                                        let slot = super::shader_notice::BAR_WIDTH + super::parcel_icons::GAP;
                                        let notice = notice.filter(|_| lead >= slot);
                                        ui.add_space(if notice.is_some() { lead - slot } else { lead });
                                        ui.scope(|ui| {
                                            if let Some(work) = notice {
                                                ui.spacing_mut().item_spacing.x = super::parcel_icons::GAP;
                                                super::shader_notice::bar_slot_in_row(ui, p, work);
                                            }
                                            if super::parcel_icons::show(ui, p, icons, &st.parcel_icons, p.field) {
                                                let id = super::land::window_id(panels.about_land_classic);
                                                super::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
                                            }
                                        });
                                    } else {
                                        // no icons (the parcel not known yet, a very narrow
                                        // window): the spinner alone, before the star
                                        let lead = (ui.available_width() - STAR_W).max(0.0);
                                        let slot = super::shader_notice::BAR_WIDTH + ui.spacing().item_spacing.x;
                                        match notice.filter(|_| lead >= slot) {
                                            Some(work) => {
                                                ui.add_space(lead - slot);
                                                super::shader_notice::bar_slot_in_row(ui, p, work);
                                            }
                                            None => ui.add_space(lead),
                                        }
                                    }
                                    // LLLocationInputCtrl::updateAddLandmarkButton: no star under @showloc
                                    if !st.location_hidden
                                        && let Some(star) = landmark_star(ui, p, icons, st.parcel_landmark.as_ref())
                                    {
                                        action = BarAction::LandmarkStar(star);
                                    }
                                });
                            });
                    }
                });
            });
        });
    if let Some((painter, slot)) = glass {
        super::widgets::finish_bar_glass(&painter, slot, bar.response.rect, p);
    }
    if st.favorites.access == crate::settings::FavoritesAccess::Row {
        let (row, a) = favorites::row(ui.ctx(), usual, icons, st.favorites, bar.response.rect);
        if let Some(a) = a {
            action = a;
        }
        islands::set_favorites_row_bottom(ui.ctx(), Some(row.bottom()));
    } else {
        islands::set_favorites_row_bottom(ui.ctx(), None);
    }
    (action, audio_action)
}

/// Destinations for a toolbar command that the app handles after bar drawing.
#[derive(Clone, Copy)]
pub(crate) enum WindowCommandTarget {
    Fixed(&'static [&'static str]),
    OwnProfile,
}

use WindowCommandTarget::{Fixed, OwnProfile};

/// Dispatch and tray ownership share this entry for each deferred window.
pub(crate) const WINDOW_COMMANDS: &[(&str, fn() -> BarAction, WindowCommandTarget)] = &[
    ("snapshot", || BarAction::PhotoToggle, Fixed(&["photo", "photo_classic"])),
    ("360capture", || BarAction::Photo360, Fixed(&["photo", "photo_classic"])),
    (
        "marketplacelistings",
        || BarAction::ToggleMarketplaceListings,
        Fixed(&["marketplace_listings"]),
    ),
    ("graphics_preferences", || BarAction::GraphicsPreferences, Fixed(&["preferences"])),
    ("build", || BarAction::Build(0), Fixed(&["build_tools_inspector_c3"])),
    ("build_edit", || BarAction::BuildButton(1), Fixed(&["build_tools_inspector_c3"])),
    ("build_create", || BarAction::BuildButton(2), Fixed(&["build_tool_create"])),
    ("build_land", || BarAction::BuildButton(3), Fixed(&["build_tool_land"])),
    ("build_focus", || BarAction::BuildButton(4), Fixed(&["build_tool_camera"])),
    ("build_grab", || BarAction::BuildButton(5), Fixed(&["build_tool_move"])),
    ("edit_particles", || BarAction::EditParticles, Fixed(&["particle_editor"])),
    ("ao_mini", || BarAction::ToggleAoMini, Fixed(&["ao_mini"])),
    (
        "move",
        || BarAction::Controls {
            movement: true,
            toggle: true,
        },
        Fixed(&["controls", "movement_controls"]),
    ),
    (
        "view",
        || BarAction::Controls {
            movement: false,
            toggle: true,
        },
        Fixed(&["controls", "camera_controls", "camera_controls_small"]),
    ),
    ("teleport_history", || BarAction::TeleportHistory, Fixed(&["places"])),
    ("movelock_options", || BarAction::MoveLockOptions, Fixed(&["movelock"])),
    ("reporter", || BarAction::ToggleReportAbuse, Fixed(&["report_abuse"])),
    ("poser", || BarAction::TogglePoser, Fixed(&["poser", "poser-compact"])),
    ("buy_currency", || BarAction::BuyCurrency, Fixed(&["buy_currency"])),
    ("blender_live", || BarAction::BlenderLive, Fixed(&["blender_live"])),
    ("import_advanced", || BarAction::ImportAdvanced, Fixed(&["asset_imports_v8"])),
    ("import_settings", || BarAction::ImportSettings, Fixed(&["asset_imports_v8"])),
    ("movement_enhancer", || BarAction::MovementEnhancer, Fixed(&["ao"])),
    ("ik_edit", || BarAction::IkEdit, Fixed(&["ik-edit", "animation-editor"])),
    ("profile", || BarAction::ToggleMyProfile, OwnProfile),
    ("picks", || BarAction::MyPicks, OwnProfile),
];

/// Execute a toolbar command; returns an action for the app.
pub fn run_command(ctx: &egui::Context, cmd: &str, panels: &mut Panels) -> BarAction {
    if let Some(choice) = super::toolbar::presets::import_choice(cmd) {
        return BarAction::ImportType(choice);
    }
    if cmd.starts_with(super::toolbar::commands::PREFIX) {
        super::toolbar::commands::request(ctx, cmd);
        return BarAction::None;
    }
    if let Some((_, action, _)) = WINDOW_COMMANDS.iter().find(|(command, _, _)| *command == cmd) {
        return action();
    }
    // a window shown closes, a minimized one expands (LLFloaterReg::toggleInstance)
    let toggle = |id: &str, open: &mut bool| super::widgets::toggle_floater(ctx, id, open);
    match cmd {
        "report_bug" => return BarAction::ReportBug,
        "location_bar" => return BarAction::ToggleAddressBar,
        "conversations" => toggle("conversations", &mut panels.chat),
        "people" => {
            toggle("people", &mut panels.people);
            panels.people_tab = 0;
        }
        "friends" => {
            toggle("people", &mut panels.people);
            panels.people_tab = 1;
        }
        "inventory" => toggle("inventory", &mut panels.inventory),
        "inventory_dual" => {
            super::widgets::open_floater(ctx, "inventory", &mut panels.inventory);
            panels.inventory_dual = !panels.inventory_dual;
            super::inventory::resize_for_dual(ctx, panels.inventory_dual);
        }
        "texture_library" => toggle(panels.texture_library_presentation.window(), &mut panels.texture_library),
        "gestures" => toggle("gestures", &mut panels.gestures),
        "appearance" => toggle("appearance", &mut panels.appearance),
        "avatar_studio" => panels.avatar_studio = !panels.avatar_studio,
        "ao" => toggle("ao", &mut panels.ao),
        "minimap" => panels.minimap = !panels.minimap,
        "worldmap" => toggle("worldmap", &mut panels.world_map),
        "regiontracker" => toggle(super::region_tracker::WINDOW, &mut panels.region_tracker),
        "places" => toggle("places", &mut panels.places),
        "search" => toggle(super::search::WINDOW, &mut panels.search),
        "areasearch" => toggle(super::area_search::WINDOW, &mut panels.area_search),
        "soundexplorer" => toggle(super::sound_explorer::WINDOW, &mut panels.sound_explorer),
        "assetblacklist" => toggle(super::blacklist::WINDOW, &mut panels.asset_blacklist),
        "group_titles" => toggle(super::group_titles::WINDOW, &mut panels.group_titles),
        // Floater.Toggle fs_wearable_favorites
        "wearable_favorites" => toggle(super::appearance::wearable_favorites::WINDOW, &mut panels.wearable_favorites),
        "gridstatus" => toggle(super::grid_status::WINDOW, &mut panels.grid_status),
        // ToggleWebBrowser: the browser window on the home page, or closed
        "webbrowser" => toggle(super::web_browser::WINDOW, &mut panels.web_browser),
        // Floater.Toggle avatar_welcome_pack: the grid's ready-made avatars
        "avatar" => toggle(super::avatar_welcome::WINDOW, &mut panels.avatar_welcome),
        // Floater.Toggle destinations: the grid's Destination Guide
        "destinations" => toggle(super::destinations::WINDOW, &mut panels.destinations),
        // Floater.Toggle fs_voice_controls
        "voice" => toggle(super::voice_controls::WINDOW, &mut panels.voice_controls),
        // Floater.Toggle fs_posestand
        "pose_stand" => toggle(super::pose_stand::WINDOW, &mut panels.pose_stand),
        // Floater.ToggleOrBringToFront omnifilter
        "omnifilter" => toggle(super::omnifilter::WINDOW, &mut panels.omnifilter),
        // Floater.Toggle conversation
        "conversation_log" => toggle(super::conversation_log::WINDOW, &mut panels.conversation_log),
        // the Legacy Viewer's Statistics (Floater.Toggle stats) opens
        // Aurora's Performance window
        "performance" | "statistics" => toggle("perf", &mut panels.perf),
        // Floater.Toggle snapshot: the app knows the window's style
        // Floater.ToggleOrBringToFront 360capture
        // File.TakeSnapshotToDisk: a photo saved with the last settings,
        // without the window (the keyboard's Save to disk)
        "snapshot_to_disk" => return BarAction::PhotoToDisk,
        "photo_roll" => return BarAction::PhotoRoll,
        "beacons" => toggle(super::beacons::WINDOW, &mut panels.beacons),
        // Floater.Toggle phototools
        "phototools" => toggle(super::phototools::WINDOW, &mut panels.phototools),
        // Floater.Toggle quickprefs
        "quickprefs" => toggle(super::quick_prefs::WINDOW, &mut panels.quick_prefs),
        // Aurora's own: the Director's window and its timeline
        "director" => toggle(super::director::WINDOW, &mut panels.director),
        // Aurora's own: the second camera's window
        "second_camera" => toggle(super::second_camera::WINDOW, &mut panels.second_camera),
        // Floater.ToggleOrBringToFront settings_debug
        "settings_debug" => toggle(super::debug_settings::WINDOW, &mut panels.debug_settings),
        // MainChatbarVisible: the nearby chat bar shown or put away
        "defaultchatbar" => return BarAction::ToggleChatBar,
        // TogglePerAccountControl FSRenderFriendsOnly
        "RFO" => return BarAction::ToggleFriendsOnly,
        "name_tags" => return BarAction::ToggleNameTags,
        // View › Show User Interface and World › HUDs › Show HUDs as buttons
        "hide_interface" => return BarAction::ToggleInterface,
        "huds" => return BarAction::ToggleHuds,
        "preferences" => toggle(super::options::WINDOW, &mut panels.settings),
        "fly" => return BarAction::ToggleFly,
        "movelock" | "move_lock" => return BarAction::ToggleMoveLock,
        "water_walk" => return BarAction::ToggleWaterWalk,
        "movement" => return BarAction::ToggleSwimming,
        "mouselook" => return BarAction::ToggleMouselook,
        "sit" => return BarAction::SitGround,
        "home" => return BarAction::TeleportHome,
        // Firestorm's commands on what Aurora already does (commands.xml)
        "aboutland" => toggle(super::land::window_id(panels.about_land_classic), &mut panels.about_land),
        "regioninfo" => toggle(super::region::window_id(panels.region_estate_classic), &mut panels.region_estate),
        "myenvironments" => toggle("environment_selector", &mut panels.environment),
        "radar" | "block_list" | "contact_sets" => {
            let tab = match cmd {
                "radar" => super::people::TAB_NEARBY,
                "block_list" => super::people::TAB_BLOCKED,
                _ => super::people::TAB_SETS,
            };
            // the same button again closes People on its tab
            if panels.people && panels.people_tab == tab {
                toggle("people", &mut panels.people);
            } else {
                super::widgets::open_floater(ctx, "people", &mut panels.people);
            }
            panels.people_tab = tab;
        }
        "import" => return BarAction::Import,
        "money_tracker" => super::money_tracker::toggle(ctx, &mut panels.money_tracker),
        "experiences" => toggle(super::experiences::WINDOW, &mut panels.experiences),
        "stand_up" => return BarAction::StandUp,
        "fly_override" => return BarAction::ToggleFlyOverride,
        "quickjump" => return BarAction::ToggleQuickjump,
        "landmark_here" => return BarAction::CreateLandmark,
        "stop_animations" => return BarAction::StopAnimations,
        "resync_animations" => return BarAction::ResyncAnimations,
        "immersive" => return BarAction::ToggleImmersive,
        // Avatar.AlignToggle: the Compass in its saved layout
        "avatar_align" => toggle(super::avatar_align::window(panels.avatar_align_mini), &mut panels.avatar_align),
        "face_nearest_avatar" => return BarAction::FaceNearestAvatar,
        "gaming_mode" => return BarAction::ToggleGamingMode,
        _ => {}
    }
    BarAction::None
}

fn command_active(cmd: &str, panels: &Panels, flying: bool, seated: bool, mouselook: bool) -> bool {
    match cmd {
        "conversations" => panels.chat,
        "people" | "friends" => panels.people,
        "radar" => panels.people && panels.people_tab == super::people::TAB_NEARBY,
        "block_list" => panels.people && panels.people_tab == super::people::TAB_BLOCKED,
        "contact_sets" => panels.people && panels.people_tab == super::people::TAB_SETS,
        "aboutland" => panels.about_land,
        "regioninfo" => panels.region_estate,
        "myenvironments" => panels.environment,
        "inventory" => panels.inventory,
        "inventory_dual" => panels.inventory_dual,
        "texture_library" => panels.texture_library,
        "gestures" => panels.gestures,
        "appearance" => panels.appearance,
        "money_tracker" => panels.money_tracker,
        "experiences" => panels.experiences,
        "avatar_studio" => panels.avatar_studio,
        "ao_mini" => panels.ao_mini,
        "minimap" => panels.minimap,
        "worldmap" => panels.world_map,
        "places" => panels.places,
        "search" => panels.search,
        "areasearch" => panels.area_search,
        "360capture" => panels.snapshot && panels.snapshot_pano,
        "soundexplorer" => panels.sound_explorer,
        "assetblacklist" => panels.asset_blacklist,
        "group_titles" => panels.group_titles,
        "wearable_favorites" => panels.wearable_favorites,
        "regiontracker" => panels.region_tracker,
        "gridstatus" => panels.grid_status,
        "avatar_align" => panels.avatar_align,
        "webbrowser" => panels.web_browser,
        "avatar" => panels.avatar_welcome,
        "destinations" => panels.destinations,
        "voice" => panels.voice_controls,
        "pose_stand" => panels.pose_stand,
        "omnifilter" => panels.omnifilter,
        "conversation_log" => panels.conversation_log,
        "performance" | "statistics" => panels.perf,
        "snapshot" => panels.snapshot,
        "beacons" => panels.beacons,
        "phototools" => panels.phototools,
        "quickprefs" => panels.quick_prefs,
        "director" => panels.director,
        "second_camera" => panels.second_camera,
        "settings_debug" => panels.debug_settings,
        "preferences" => panels.settings,
        "move" => panels.movement_controls,
        "view" => panels.camera_controls,
        "fly" => flying,
        "sit" => seated,
        "mouselook" => mouselook,
        _ => false,
    }
}

/// Face of a toolbar button: a rounded pill, the accent while its window is
/// open or its mode is on, a neutral one under the pointer, nothing at rest.
/// The pills and the gap between them replace dividers.
fn tool_fill(p: &Palette, active: bool, hovered: bool) -> Option<Color32> {
    match (active, hovered) {
        (true, true) => Some(p.violet.gamma_multiply(0.55)),
        (true, false) => Some(p.violet.gamma_multiply(0.40)),
        (false, true) => Some(p.raised),
        (false, false) => None,
    }
}

/// The id of the toolbar button of `command`, for the demo scenarios that
/// click it.
pub(crate) fn tool_button_id(command: &str) -> egui::Id {
    egui::Id::unique(("toolbar_button", command))
}

/// Set by the app every frame: RLVa would refuse the Sit / Stand button's
/// action (@sit standing, @unsit seated), so it is greyed.
pub(crate) fn rlva_sit_locked_id() -> egui::Id {
    egui::Id::unique("rlva-sit-locked")
}

/// Set by the app every frame: on the ground with no takeoff allowed (RLVa's
/// @fly, a land without flight, seated: LLAgent::enableFlying), so the Fly
/// button and the menu's Fly are greyed. Never set in flight: landing stays.
pub(crate) fn fly_locked_id() -> egui::Id {
    egui::Id::unique("fly-locked")
}

/// Set by the app every frame: RLVa holds the environment (@setenv), so the
/// entries of World › Environment are greyed (menu_viewer.xml,
/// RLV.EnableIfNot setenv).
pub(crate) fn rlva_env_locked_id() -> egui::Id {
    egui::Id::unique("rlva-env-locked")
}

/// Set by the app every frame: the build window is closed and RLVa keeps it
/// so (@edit and @rez together, LLToolMgr::buildEnabledOrActive), so the
/// Build button and the Build menu's tools are greyed.
pub(crate) fn rlva_build_locked_id() -> egui::Id {
    egui::Id::unique("rlva-build-locked")
}

/// The size of a toolbar button and of its icon: Firestorm's full-width bar
/// (22 high, the icon follows the width) or the dock of the islands (fixed
/// buttons, 18 px icons, `bars/dock.rs`); its icon, label or both
/// (`toolbar::ButtonMode`), the label after the icon at the left in a side
/// bar, else the pair centred; where its pop-ups open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ButtonLook {
    pub size: Vec2,
    pub icon: f32,
    pub dock: bool,
    pub mode: super::toolbar::ButtonMode,
    pub left: bool,
    pub opens: egui::RectAlign,
    /// The "Toolbar buttons" window is open: every button shows a faint
    /// face, the mockup's buttons that can be dragged.
    pub editing: bool,
}

impl ButtonLook {
    pub(crate) fn bar(width: f32) -> Self {
        ButtonLook {
            size: Vec2::new(width, 22.0),
            icon: (width - 6.0).clamp(10.0, 16.0),
            dock: false,
            mode: super::toolbar::ButtonMode::IconsOnly,
            left: false,
            opens: egui::RectAlign::TOP,
            editing: false,
        }
    }
}

/// The width of a button's label in a toolbar.
pub(crate) fn label_width(ctx: &egui::Context, text: &str) -> f32 {
    ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(sizing::LABEL_FONT),
            Color32::PLACEHOLDER,
        )
        .size()
        .x
    })
}

/// A button's own width in a toolbar (`sizing::natural`): `square` for an
/// icon (`mic` for Speak), its label's room otherwise; Speak keeps room for
/// its arrow.
pub(crate) fn natural_width(
    ctx: &egui::Context,
    b: &super::skin::ToolButton,
    mode: super::toolbar::ButtonMode,
    square: f32,
    icon: f32,
    mic: f32,
) -> f32 {
    if super::toolbar::structure::is_tray(&b.command) {
        return if super::toolbar::ToolbarUi::editing(ctx) { 34.0 } else { 0.0 };
    }
    if super::toolbar::structure::is_divider(&b.command) {
        return super::toolbar::structure::DIVIDER_SIZE;
    }
    if super::toolbar::structure::is_separator(&b.command) {
        return super::toolbar::structure::style(ctx, &b.command).size;
    }
    if let Some(width) = chrome::width(ctx, &b.command) {
        return width;
    }
    let mode = super::toolbar::appearance::get(ctx, &b.command)
        .mode
        .or(super::toolbar::blocks::saved_style(ctx, &b.command).mode)
        .unwrap_or(mode);
    let speak = b.command == "speak";
    if mode == super::toolbar::ButtonMode::IconsOnly {
        return if speak { mic } else { square };
    }
    let extra = if speak { DOCK_MIC_ARROW } else { 0.0 };
    sizing::natural(mode, square, icon, label_width(ctx, super::toolbar::label(b)), extra)
}

/// Where a button's icon and label go in `rect`: the icon's rectangle (None
/// with the label alone) and the label's left end and width (none with the
/// icon alone).
fn content(ui: &egui::Ui, rect: egui::Rect, look: ButtonLook, text: &str) -> (Option<egui::Rect>, Option<(f32, f32)>) {
    use super::toolbar::ButtonMode;
    let icon = look.icon;
    if look.mode == ButtonMode::IconsOnly {
        return (Some(egui::Rect::from_center_size(rect.center(), Vec2::splat(icon))), None);
    }
    let with_icon = look.mode == ButtonMode::IconsWithText;
    let lead = if with_icon { icon + sizing::ICON_GAP } else { 0.0 };
    let room = (rect.width() - sizing::LABEL_PAD * 2.0 - lead).max(0.0);
    let text_w = label_width(ui.ctx(), text).min(room);
    let start = if look.left {
        rect.left() + sizing::LABEL_PAD
    } else {
        (rect.center().x - (lead + text_w) / 2.0).max(rect.left() + sizing::LABEL_PAD)
    };
    let icon_rect = with_icon.then(|| egui::Rect::from_center_size(egui::pos2(start + icon / 2.0, rect.center().y), Vec2::splat(icon)));
    (icon_rect, Some((start + lead, room)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tool_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    command: &str,
    icon: &str,
    label: &str,
    tip: &str,
    active: bool,
    usable: bool,
    look: ButtonLook,
    unread: usize,
    flash: f32,
    locked: bool,
) -> egui::Response {
    let custom = super::toolbar::appearance::get(ui.ctx(), command);
    let icon = custom.icon.as_deref().unwrap_or(icon);
    let (rect, _) = ui.allocate_exact_size(look.size, egui::Sense::hover());
    let resp = ui.interact(rect, tool_button_id(command), egui::Sense::click_and_drag());
    let icon_size = look.icon;
    let radius = ui.visuals().window_corner_radius;
    let painter = ui.painter();
    // a saved Legacy Viewer command Aurora does not run yet, or one with
    // nothing to do now: very dimmed, with neither face nor pill under the
    // pointer, as in the window
    let ready = super::toolbar::ready(command) && usable;
    // `locked`: RLVa would refuse its action, greyed without a hover face
    let hovered = ready && !locked && resp.hovered();
    if let Some(fill) = tool_fill(p, ready && active, hovered).or_else(|| look.editing.then(|| p.raised.gamma_multiply(0.55))) {
        painter.rect_filled(rect, radius, fill);
    }
    // the Conversations button's flash (`ButtonFlash`), the minimized bar's
    // own mark
    if flash > 0.0 {
        super::widgets::attention_mark(painter, p, rect, radius, flash);
    }
    let tint = if !ready {
        p.muted_dim.gamma_multiply(0.55)
    } else if locked {
        p.muted_dim
    } else if active || hovered {
        p.ink
    } else {
        p.muted
    };
    let (icon_rect, text) = content(ui, rect, look, label);
    if let Some(ir) = icon_rect
        && let Some(t) = icons.get(icon)
    {
        painter.image(
            t.id(),
            ir,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    if icon == "AO"
        && let Some(ir) = icon_rect
    {
        // centered on the letters' ink like the icons beside it: the line box
        // of a font sits lower than its capitals
        // an icon, not a label: icon-sized whatever the text size
        let size = if look.dock { 13.0 } else { 12.0 } / super::fonts::scale(ui.ctx());
        // bold like the worn names: the letters weigh as much as the filled
        // icons of the other buttons
        let format = super::widgets::bold_format(ui, egui::FontId::proportional(size), tint);
        let galley = painter.layout_job(egui::text::LayoutJob::single_section("AO".to_owned(), format));
        if let Some(offset) = super::widgets::faux_bold_offset(ui) {
            super::widgets::paint_ink_centered(painter, galley.clone(), ir.center() + offset, tint);
        }
        super::widgets::paint_ink_centered(painter, galley, ir.center(), tint);
    }
    if let Some((left, width)) = text {
        super::widgets::paint_elided(
            ui,
            label,
            egui::pos2(left, rect.center().y),
            width,
            egui::FontId::proportional(sizing::LABEL_FONT),
            tint,
        );
    }
    if unread > 0 && look.dock {
        // the one counter of the islands, as on the bell: 3 px in from the
        // button's right edge, 1 px above its top (the mockup's `.upill`)
        let slot = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() - 1.0),
            egui::pos2(rect.right() - 5.0, rect.bottom()),
        );
        islands::count(ui, p, slot, unread, 1.0, false);
    } else if unread > 0 {
        paint_unread_pill(ui, p, rect, icon_size, unread);
    }
    if super::toolbar::ToolbarUi::dragging(ui.ctx()) {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// The unread count of the Conversations button: the one counter of the
/// interface (`widgets::UnreadCount`), on the top right corner of the icon
/// like the bell's count, inside the button so that nothing moves. A button
/// too narrow for it keeps a dot of the counter's red.
fn paint_unread_pill(ui: &egui::Ui, p: &Palette, rect: egui::Rect, icon: f32, unread: usize) {
    let painter = ui.painter();
    let count = super::widgets::UnreadCount::new(unread, super::widgets::CountSize::Bar);
    let top = rect.top() - 1.0;
    let placed = count.place(ui.ctx(), p, egui::pos2(rect.center().x + icon * 0.2, top), egui::Align2::LEFT_TOP);
    if rect.width() < placed.rect.width() + 4.0 {
        painter.circle_filled(
            egui::pos2(rect.right() - (rect.width() * 0.18).clamp(4.0, 8.0), rect.center().y),
            (rect.width() * 0.07).clamp(2.0, 3.0),
            p.danger_dim,
        );
    } else if placed.rect.right() > rect.right() - 1.0 {
        count.paint(painter, p, egui::pos2(rect.right() - 1.0, top), egui::Align2::RIGHT_TOP);
    } else {
        placed.paint(painter);
    }
}

/// Microphone button state (Firestorm "Speak" button with its arrow).
#[derive(Default)]
pub struct MicButton<'a> {
    pub ear: crate::settings::VoiceEar,
    pub noise_suppression: u8,
    pub processing_changed: bool,
    pub open_processing: bool,
    /// Toggle mode: microphone switched on.
    pub on: bool,
    /// Why speaking is forbidden here (region or parcel without voice): the
    /// microphone is greyed and inert, its options stay open (the Speak
    /// command's is_enabled_function, Agent.IsActionAllowed).
    pub denied: Option<String>,
    /// Hold-to-talk mode (else click toggles).
    pub hold: bool,
    /// Hold mode: button pressed this frame (output).
    pub held: bool,
    /// Transmitting (button / push-to-talk key).
    pub talking: bool,
    /// Own voice level 0..1.
    pub level: f32,
    /// Voice connected in this region.
    pub connected: bool,
    /// Output: open the "Sound and voice" preferences.
    pub open_prefs: bool,
    /// Output: the mode switch changed.
    pub mode_changed: bool,
    /// Voice output: the device, or empty for the main audio output.
    pub voice_output_device: String,
    /// Output: the voice output device was changed.
    pub voice_output_changed: bool,
    /// Key (or mouse button) of push-to-talk, shown with the hold mode.
    pub key: Option<crate::keybinds::Binding>,
    /// Microphone and audio output in use ("" = the system's default) and
    /// the devices to choose from.
    pub input_device: String,
    pub output_device: String,
    pub input_devices: &'a [String],
    pub output_devices: &'a [String],
    /// The device lists are being read again.
    pub devices_listing: bool,
    /// Output: a device was chosen.
    pub devices_changed: bool,
    /// Output: the panel opens, its lists of devices are to be read again.
    pub list_devices: bool,
    /// With the islands, the voice connection light moves from the top bar
    /// to a dot on the button (green, orange while connecting, red, grey).
    pub voice_dot: Option<(crate::voice::VoiceLight, String)>,
}

/// Width of the arrow's zone, right of the microphone.
const MIC_ARROW: f32 = 14.0;

/// Width of the dock's Speak button: the microphone and its arrow side by
/// side, centred as a pair (the mockup's `.mic`, 44 px).
pub(crate) const DOCK_MIC_W: f32 = 44.0;
/// The arrow's zone in the dock: a 10 px caret 1 px after the microphone.
const DOCK_MIC_ARROW: f32 = 12.0;

#[allow(clippy::too_many_arguments)]
fn mic_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    look: ButtonLook,
    label: &str,
    mic: &mut MicButton,
    toolbar_menu: bool,
    open_requested: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(look.size, egui::Sense::hover());
    let width = look.size.x;
    let icon_size = look.icon;
    let labelled = look.mode != super::toolbar::ButtonMode::IconsOnly;
    // the microphone stands in the middle of the button, in line with the
    // icons of its neighbors, and the arrow right after it; a button too
    // narrow for the arrow keeps the microphone, and a right click on it
    // opens the panel. In the dock the pair is centred instead; with a
    // label, the arrow takes the button's right end.
    let arrow_w = if look.dock { DOCK_MIC_ARROW } else { MIC_ARROW };
    let with_arrow = look.dock || labelled || width >= icon_size + 2.0 * (MIC_ARROW + 1.0);
    let (icon_rect, text, arrow_left) = if labelled {
        let body = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - arrow_w, rect.bottom()));
        let (icon_rect, text) = content(ui, body, look, label);
        (icon_rect, text, rect.right() - arrow_w)
    } else {
        let icon_x = if look.dock {
            rect.center().x - arrow_w / 2.0
        } else {
            rect.center().x
        };
        let icon_rect = egui::Rect::from_center_size(egui::pos2(icon_x, rect.center().y), Vec2::splat(icon_size));
        (Some(icon_rect), None, icon_rect.right())
    };
    let resp = ui.interact(rect, ui.scope_id().with("mic_main"), egui::Sense::click_and_drag());
    let arrow = with_arrow.then(|| {
        let zone = egui::Rect::from_min_max(egui::pos2(arrow_left, rect.top()), egui::pos2(arrow_left + arrow_w, rect.bottom()));
        ui.interact(zone, ui.scope_id().with("mic_arrow"), egui::Sense::click())
    });
    let denied = mic.denied.is_some();
    if mic.hold {
        mic.held = !denied && resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    } else if resp.clicked() && !denied {
        mic.on = !mic.on;
    }
    let hovered = resp.hovered() && !denied;
    // The panel keeps its open state itself. egui's memory holds a single
    // open pop-up, and the list of a device combo is one: kept there, the
    // panel would close as soon as such a list unfolds.
    let open_id = ui.scope_id().with("mic_panel_open");
    let open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let on_arrow = arrow.as_ref().is_some_and(|r| r.hovered());
    let radius = ui.visuals().window_corner_radius;
    let live = mic.talking;
    if let Some(fill) = tool_fill(p, live, hovered || on_arrow || open) {
        ui.painter().rect_filled(rect, radius, fill);
    }
    // own level, along the bottom of the button: it follows the voice
    // closely, only smoothing the jitter between two samples
    let level = if live { mic.level.clamp(0.0, 1.0) } else { 0.0 };
    let level = ui.ctx().animate_value_with_time(ui.scope_id().with("mic_level"), level, 0.08);
    // the dock's bar is a share of the whole button (the mockup's `.level`)
    let level_width = if look.dock { rect.width() } else { rect.width() - 6.0 } * level;
    // 2 px above the dock button's bottom, 1 px above the bar's
    let level_bottom = if look.dock { 2.0 } else { 1.0 };
    if level_width > 0.5 {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 3.0, rect.bottom() - level_bottom - 2.0),
                Vec2::new(level_width, 2.0),
            ),
            super::widgets::TRACK_RADIUS,
            p.teal,
        );
    }
    let icon = if live || (!mic.hold && mic.on) {
        "microphone-filled"
    } else {
        "microphone-off"
    };
    let tint = if denied {
        p.muted_dim
    } else if live || hovered {
        p.ink
    } else if mic.connected {
        p.muted
    } else {
        p.muted_dim
    };
    if let Some(icon_rect) = icon_rect {
        paint_icon(ui, icons, icon, icon_rect, icon_size, tint);
    }
    if let Some((left, room)) = text {
        super::widgets::paint_elided(
            ui,
            label,
            egui::pos2(left, rect.center().y),
            room,
            egui::FontId::proportional(sizing::LABEL_FONT),
            tint,
        );
    }
    if let Some((light, _)) = &mic.voice_dot {
        // on the microphone, or past the label's end without it
        let anchor = icon_rect.unwrap_or_else(|| {
            let (left, room) = text.unwrap_or((rect.left(), 0.0));
            let end = left + label_width(ui.ctx(), label).min(room);
            egui::Rect::from_center_size(egui::pos2(end, rect.center().y), Vec2::splat(icon_size))
        });
        voice_dot(ui, p, anchor, *light);
    }
    if let Some(arrow) = &arrow {
        // the arrow points to where its panel opens
        let zone = arrow.rect.shrink2(Vec2::new(1.0, 3.0));
        if on_arrow || open {
            ui.painter().rect_filled(zone, radius, p.raised.lerp_to_gamma(p.ink, 0.16));
        }
        let tint = if on_arrow || open { p.ink } else { p.muted };
        paint_icon(ui, icons, "caret-up-filled", zone, 10.0, tint);
    }

    let state = if !mic.connected {
        aurora_i18n::tr!("ui-bars-voice-not-connected-2")
    } else if live {
        aurora_i18n::tr!("ui-bars-you-are-speaking")
    } else {
        aurora_i18n::tr!("ui-bars-microphone-muted")
    };
    let mut tip = if let Some(why) = &mic.denied {
        why.clone()
    } else if mic.hold {
        aurora_i18n::tr!("ui-bars-hold-to-talk", state = state.to_string())
    } else {
        aurora_i18n::tr!("extra-click-to-enable-mute-microphone", state = state.to_string())
    };
    if let Some((light, why)) = mic.voice_dot.as_ref().filter(|_| !denied) {
        // what the top bar's voice light said
        let (_, name) = voice_state(p, *light);
        tip.push_str(&format!("\n{name}"));
        if !why.is_empty() && why != name {
            tip.push_str(&format!("\n{why}"));
        }
    }
    let resp = resp.on_hover_text(tip);
    let arrow = arrow.map(|r| {
        if open {
            r
        } else {
            r.on_hover_text(aurora_i18n::tr!("ui-bars-microphone-options"))
        }
    });

    // demo captures: AURORA_DEMO_MICMENU=1 opens the panel
    static DEMO_OPEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let demo = *DEMO_OPEN.get_or_init(|| std::env::var_os("AURORA_DEMO_MICMENU").is_some())
        && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == 300;
    let toggle = match &arrow {
        Some(arrow) => arrow.clicked(),
        None => !toolbar_menu && resp.secondary_clicked(),
    };
    let toggled = toggle || demo || (open_requested && !open);
    mic.list_devices = toggled && !open;
    let anchor = arrow.as_ref().unwrap_or(&resp);
    // a click in the list of a device combo is a click outside the panel:
    // the panel closes itself, and not while such a list is (or just was) open
    let list_id = ui.scope_id().with("mic_device_list");
    let list_was_open = ui.ctx().data(|d| d.get_temp::<bool>(list_id)).unwrap_or(false);
    let mut list_open = false;
    let mut open_now = open != toggled;
    // Escape and the panel's own `ui.close()` clear the flag
    let shown = egui::Popup::from_response(anchor)
        .open_bool(&mut open_now)
        .align(if look.opens == egui::RectAlign::TOP {
            egui::RectAlign::TOP_END
        } else {
            look.opens
        })
        .gap(7.0)
        .frame(egui::Frame::NONE)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .show(|ui| mic_panel(ui, p, icons, mic, &mut list_open));
    let in_list = list_open || list_was_open;
    if let Some(shown) = shown {
        let away = open && shown.response.clicked_elsewhere() && anchor.clicked_elsewhere();
        if away && !in_list {
            open_now = false;
        } else if !open_now && in_list && !mic.open_prefs {
            // Escape with a list unfolded closes that list, not the panel
            open_now = true;
        }
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(list_id, list_open);
        d.insert_temp(open_id, open_now);
    });
    arrow.map_or_else(|| resp.clone(), |arrow| resp.union(arrow))
}

/// Panel of the microphone's arrow: the state of the voice, the two ways to
/// talk, the microphone and the audio output in use (one under the other:
/// both ends of the same conversation) and the way to the sound
/// preferences. `list_open`: the list of a device combo is unfolded.
fn mic_panel(ui: &mut egui::Ui, p: &Palette, icons: &Icons, mic: &mut MicButton, list_open: &mut bool) {
    let p = &p.window();
    super::widgets::overlay(ui, p, egui::Margin::same(10), |ui| {
        ui.set_width(340.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            super::widgets::glyph(ui, "microphone-filled", p.violet_light, 17.0);
            ui.label(RichText::new(aurora_i18n::tr!("common-voice")).size(13.0).strong().color(p.ink));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let (state, color) = if mic.connected {
                    (aurora_i18n::tr!("common-voice-connected"), p.success)
                } else {
                    (aurora_i18n::tr!("ui-bars-voice-not-connected"), p.muted_dim)
                };
                ui.label(RichText::new(state).size(11.0).color(p.muted));
                super::widgets::status_dot(ui, color);
            });
        });
        ui.add_space(4.0);
        let modes = [
            (
                false,
                "hand-click",
                aurora_i18n::tr!("ui-bars-click-to-talk"),
                aurora_i18n::tr!("ui-bars-one-click-enables-the-microphone-another-disables-it"),
            ),
            (
                true,
                "hand-finger",
                aurora_i18n::tr!("common-hold-to-talk"),
                aurora_i18n::tr!("ui-bars-talk-while-the-button-or-key-is-held-down"),
            ),
        ];
        for (hold, icon, title, hint) in modes {
            let key = if hold { mic.key.as_ref() } else { None };
            if mic_mode(ui, p, icons, mic.hold == hold, icon, title, hint, key) && mic.hold != hold {
                mic.hold = hold;
                mic.mode_changed = true;
                mic.on = false;
            }
        }
        ui.add_space(4.0);
        let devices = [
            (
                "microphone-filled",
                aurora_i18n::tr!("ui-options-microphone"),
                "mic_panel_input",
                &mut mic.input_device,
                mic.input_devices,
                None,
                false,
            ),
            (
                "headphones-filled",
                aurora_i18n::tr!("ui-options-audio-output"),
                "mic_panel_output",
                &mut mic.output_device,
                mic.output_devices,
                None,
                false,
            ),
            (
                // voice chat: a headset, apart from the main output's headphones
                "headset-filled",
                aurora_i18n::tr!("ui-options-voice-output"),
                "mic_panel_voice_output",
                &mut mic.voice_output_device,
                mic.output_devices,
                Some(aurora_i18n::tr!("ui-options-same-as-audio-output")),
                true,
            ),
        ];
        for (icon, name, id, device, list, default_label, voice_output) in devices {
            ui.horizontal(|ui| {
                // the icons stand in the column of the modes' icons
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(8.0);
                let (slot, hover) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                paint_icon(ui, icons, icon, slot, 16.0, p.muted);
                hover.on_hover_text(name);
                ui.add_space(9.0);
                let width = ui.available_width();
                let (changed, open) = if let Some(default_label) = default_label {
                    super::options::named_combo(ui, id, device, list, width, default_label, mic.devices_listing)
                } else {
                    super::options::device_combo(ui, id, device, list, width, mic.devices_listing)
                };
                mic.devices_changed |= changed;
                if voice_output {
                    mic.voice_output_changed |= changed;
                }
                *list_open |= open;
            });
        }
        ui.add_space(4.0);
        let size = Vec2::new(ui.available_width(), 28.0);
        let label = aurora_i18n::tr!("ui-bars-sound-and-voice-settings");
        ui.horizontal(|ui| {
            ui.label(RichText::new(aurora_i18n::tr!("voice-listen-from")).size(12.0).color(p.muted));
            mic.processing_changed |= super::options::ear_choice(ui, &mut mic.ear);
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(aurora_i18n::tr!("voice-noise-suppression")).size(12.0).color(p.muted));
            mic.processing_changed |= super::options::noise_choice(ui, "mic_noise", &mut mic.noise_suppression, 145.0);
        });
        if super::widgets::action_button(
            ui,
            p,
            "adjustments-filled",
            aurora_i18n::tr!("voice-processing-open"),
            super::widgets::ActionKind::Flat,
            size,
        )
        .clicked()
        {
            mic.open_prefs = true;
            mic.open_processing = true;
            ui.close();
        }
        if super::widgets::action_button(ui, p, "settings-filled", label, super::widgets::ActionKind::Flat, size).clicked() {
            mic.open_prefs = true;
            ui.close();
        }
    });
}

/// One of the two ways to talk: its icon, its name (followed by the key to
/// hold, for the mode that has one) and what it does. The current one is
/// lit like an active button of the bar, and ticked.
#[allow(clippy::too_many_arguments)]
fn mic_mode(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    selected: bool,
    icon: &str,
    title: &str,
    hint: &str,
    key: Option<&crate::keybinds::Binding>,
) -> bool {
    const PAD: f32 = 8.0;
    const ICON: f32 = 18.0;
    const TICK: f32 = 16.0;
    let width = ui.available_width();
    let text_left = PAD + ICON + 9.0;
    let text_width = width - text_left - PAD - TICK - 6.0;
    let title = ui
        .painter()
        .layout_no_wrap(title.to_owned(), egui::FontId::proportional(12.5), p.ink);
    let hint = ui
        .painter()
        .layout(hint.to_owned(), egui::FontId::proportional(11.0), p.muted, text_width);
    let height = PAD + title.size().y + 2.0 + hint.size().y + PAD;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());
    if let Some(fill) = tool_fill(p, selected, resp.hovered()) {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    }
    let lit = selected || resp.hovered();
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + PAD + ICON / 2.0, rect.center().y), Vec2::splat(ICON));
    paint_icon(ui, icons, icon, icon_rect, ICON, if lit { p.ink } else { p.muted });
    let title_center = rect.top() + PAD + title.size().y / 2.0;
    let title_right = rect.left() + text_left + title.size().x;
    let hint_top = rect.top() + PAD + title.size().y + 2.0;
    super::widgets::paint_ink_left(ui.painter(), title, egui::pos2(rect.left() + text_left, title_center), p.ink);
    ui.painter().galley(egui::pos2(rect.left() + text_left, hint_top), hint, p.muted);
    if let Some(key) = key {
        // the caps stand on the panel, lit or not: their names take its color
        let caps = super::widgets::keycap::caps(ui, key, p.panel);
        super::widgets::keycap::paint_row(ui, p, &caps, egui::pos2(title_right + 8.0, title_center), p.panel);
    }
    if selected {
        let tick = egui::Rect::from_center_size(egui::pos2(rect.right() - PAD - TICK / 2.0, rect.center().y), Vec2::splat(TICK));
        paint_icon(ui, icons, "circle-check-filled", tick, TICK, p.violet_light);
    }
    resp.clicked()
}

/// What lights the toolbar's buttons, besides the open windows.
#[derive(Clone, Copy)]
pub(crate) struct Row<'a> {
    pub unread: usize,
    /// The conversation the chat island's button opens while there are
    /// unread lines (`Social::latest_unread`).
    pub latest_unread: Option<uuid::Uuid>,
    /// The violet of the Conversations button's flash (0: none), from
    /// `ButtonFlash::button`.
    pub flash: f32,
    pub flying: bool,
    pub seated: bool,
    pub mouselook: bool,
    pub ao_active: bool,
    pub locked: bool,
    /// The favourites, for the Favorites button (F3, or added by hand).
    pub favorites: &'a favorites::View,
    /// The toolbar drawn, and its settings for the look in use.
    pub bar: super::toolbar::Bar,
    pub style: super::toolbar::Style,
    /// The "Toolbar buttons" window is open (and the toolbars unlocked).
    pub editing: bool,
    /// A floating block's row: drawn as a bar's block, and a drag on its
    /// buttons moves the block (`toolbar/floating.rs`).
    pub floating: bool,
}

/// The toolbar's buttons one after the other in `ui` (Firestorm's bar or
/// the dock, sized by `look`), with their drags and right-click menus, the
/// Speak button with its panel and the Conversations unread count. Returns
/// their rectangles, in order, for the drop marker.
#[allow(clippy::too_many_arguments)]
pub(crate) fn toolbar_row(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    buttons: &[crate::ui::skin::ToolButton],
    look: impl Fn(&crate::ui::skin::ToolButton) -> ButtonLook,
    toolbar: &mut super::toolbar::ToolbarUi,
    panels: &mut Panels,
    mic: &mut MicButton,
    row: &Row,
    action: &mut BarAction,
) -> Vec<egui::Rect> {
    toolbar_row_dyn(ui, p, icons, buttons, &look, toolbar, panels, mic, row, action)
}

/// `toolbar_row` for every bar: one copy, not one per `look`
/// (`widgets::dyn_body`).
#[allow(clippy::too_many_arguments)]
fn toolbar_row_dyn(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    buttons: &[crate::ui::skin::ToolButton],
    look: &dyn Fn(&crate::ui::skin::ToolButton) -> ButtonLook,
    toolbar: &mut super::toolbar::ToolbarUi,
    panels: &mut Panels,
    mic: &mut MicButton,
    row: &Row,
    action: &mut BarAction,
) -> Vec<egui::Rect> {
    let ctx = ui.ctx().clone();
    let look = |button: &super::skin::ToolButton| {
        let mut resolved = look(button);
        resolved.mode = super::toolbar::appearance::get(&ctx, &button.command)
            .mode
            .or(super::toolbar::blocks::saved_style(&ctx, &button.command).mode)
            .unwrap_or(resolved.mode);
        if row.bar.vertical() {
            resolved.left = resolved.mode != super::toolbar::ButtonMode::IconsOnly;
        }
        resolved
    };
    let mut rects = Vec::with_capacity(buttons.len());
    let split = row.editing
        || row.floating
        || (toolbar.islands
            && (buttons
                .iter()
                .any(|button| super::toolbar::structure::is_separator(&button.command))
                || sizing::has_alignment(ui.ctx(), buttons)));
    let underlay = split.then(|| {
        let mut painter = ui.painter().clone();
        // ScrollArea clips controls at the inner viewport. The glass still
        // needs its end padding, as LLToolBar::updateLayoutAsNeeded keeps
        // mPadLeft/mPadRight around its buttons. Extend only the background
        // along the bar, leaving the content clip and hit targets unchanged.
        let padding = if row.bar.vertical() {
            Vec2::new(0.0, islands::PAD)
        } else {
            Vec2::new(islands::PAD, 0.0)
        };
        painter.set_clip_rect(ui.clip_rect().expand2(padding).intersect(crate::ui::bar_scale::screen(ui.ctx())));
        let slot = painter.add(egui::Shape::Noop);
        // (the chat island hung under the top bar's row has a clip of its own)
        let hung = painter.add(egui::Shape::Noop);
        (painter, slot, hung)
    });
    let reveal = |ui: &mut egui::Ui, command: &str, rect: egui::Rect| {
        if super::toolbar::ToolbarUi::is_preview_item(ui.ctx(), command) && !ui.clip_rect().contains_rect(rect) {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    };
    let window_targets = (!row.editing).then(|| super::widgets::tray::toolbar_buttons(ui.ctx())).flatten();
    // the app's RLVa and flight locks, read once for the row
    let (sit_locked, build_locked, fly_locked) = ui.ctx().data(|d| {
        (
            d.get_temp::<bool>(rlva_sit_locked_id()).unwrap_or(false),
            d.get_temp::<bool>(rlva_build_locked_id()).unwrap_or(false),
            d.get_temp::<bool>(fly_locked_id()).unwrap_or(false),
        )
    });
    for b in buttons {
        if super::toolbar::structure::is_tray(&b.command) {
            let size = look(b).size;
            let width = size.x;
            let height = size.y;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
            let response = ui.interact(
                rect,
                tool_button_id(&b.command),
                if row.editing {
                    egui::Sense::click_and_drag()
                } else {
                    egui::Sense::hover()
                },
            );
            if row.editing {
                let painter = ui.painter();
                painter.rect_stroke(
                    rect,
                    ui.visuals().widgets.inactive.corner_radius,
                    egui::Stroke::new(1.0, p.violet_light),
                    egui::StrokeKind::Inside,
                );
                super::widgets::paint_glyph(painter, "layout-bottombar-filled", rect.center(), 14.0, p.muted);
                toolbar.button_in(&response, row.bar, row.style, b, p, row.locked, row.floating);
                if !super::toolbar::ToolbarUi::dragging(ui.ctx()) {
                    response.on_hover_text(super::toolbar::label(b));
                }
            }
            rects.push(rect);
            continue;
        }
        if super::toolbar::structure::is_divider(&b.command) {
            let (rect, _) = ui.allocate_exact_size(look(b).size, egui::Sense::hover());
            let response = ui.interact(rect, tool_button_id(&b.command), egui::Sense::click_and_drag());
            let color = if response.hovered() { p.violet_light } else { p.muted_dim };
            // A user-placed divider inside a toolbar block.
            let ends = if row.bar.vertical() {
                [rect.left_center() + Vec2::new(5.0, 0.0), rect.right_center() - Vec2::new(5.0, 0.0)]
            } else {
                [rect.center_top() + Vec2::new(0.0, 5.0), rect.center_bottom() - Vec2::new(0.0, 5.0)]
            };
            ui.painter().line_segment(ends, egui::Stroke::new(1.0, color));
            toolbar.button_in(&response, row.bar, row.style, b, p, row.locked, row.floating);
            if response.clicked() || response.secondary_clicked() {
                toolbar.selected = Some(b.command.clone());
            }
            rects.push(rect);
            continue;
        }
        if super::toolbar::structure::is_separator(&b.command) {
            let size = look(b).size;
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let response = ui.interact(rect, tool_button_id(&b.command), egui::Sense::click_and_drag());
            reveal(ui, &b.command, rect);
            if row.editing || response.hovered() {
                super::widgets::paint_glyph(
                    ui.painter(),
                    if row.bar.vertical() {
                        "separator-horizontal"
                    } else {
                        "separator-vertical"
                    },
                    rect.center(),
                    10.0,
                    p.muted,
                );
            }
            toolbar.button_in(&response, row.bar, row.style, b, p, row.locked, row.floating);
            if !super::toolbar::ToolbarUi::dragging(ui.ctx()) {
                response.on_hover_text(super::toolbar::label(b));
            }
            rects.push(rect);
            continue;
        }
        if let Some(rect) = chrome::register(ui, b, row, look(b).size) {
            reveal(ui, &b.command, rect);
            rects.push(rect);
            continue;
        }
        if super::toolbar::ToolbarUi::intercepting(ui.ctx()) {
            let response = super::toolbar::edit_mode::cell(ui, p, icons, toolbar, b, row.bar, row.style, row.locked, look(b));
            reveal(ui, &b.command, response.rect);
            rects.push(response.rect);
            let settings = super::toolbar::appearance::settings(ui.ctx());
            if super::toolbar::drawers::is_drawer(&b.command) {
                super::toolbar::drawers::show(&response, p, icons, toolbar, panels, mic, row, b);
            } else {
                super::toolbar::edit_mode::source_menu(&response, p, toolbar, &settings, &b.command);
            }
            continue;
        }
        if b.command == "speak" {
            let open_voice = std::mem::take(&mut toolbar.voice_options);
            let response = mic_button(ui, p, icons, look(b), super::toolbar::label(b), mic, true, open_voice);
            rects.push(response.rect);
            toolbar.button_in(&response, row.bar, row.style, b, p, row.locked, row.floating);
            if !row.locked && response.dragged() {
                mic.held = false;
            }
            continue;
        }
        let active = if b.command.starts_with(super::toolbar::commands::PREFIX) {
            super::toolbar::commands::checked(ui.ctx(), &b.command)
        } else if b.command == "location_bar" {
            location_popup::is_open(ui.ctx())
        } else if b.command == "fly_override" {
            toolbar.fly_override_active
        } else if b.command == "quickjump" {
            toolbar.quickjump_active
        } else if b.command == "ao" {
            row.ao_active || toolbar.ao_quick.open
        } else if matches!(b.command.as_str(), "movelock" | "move_lock") {
            toolbar.movelock_active
        } else if b.command == "movement" {
            toolbar.movement_active
        } else if b.command == "water_walk" {
            toolbar.water_walk_active
        } else if b.command == "picks" {
            toolbar.picks_active
        } else if b.command == "photo_roll" {
            toolbar.photo_roll_active
        } else if b.command == "gaming_mode" {
            toolbar.gaming_mode_active
        } else if b.command == "defaultchatbar" {
            toolbar.chat_bar_active
        } else if b.command == "name_tags" {
            !toolbar.show_name_tags
        } else if b.command == "huds" {
            !toolbar.show_huds
        } else if b.command == "hide_interface" {
            toolbar.interface_hidden
        } else if b.command == "RFO" {
            toolbar.friends_only_active
        } else if b.command == "vr_view" {
            ui.ctx()
                .data(|data| data.get_temp::<bool>(egui::Id::unique("vr-active")))
                .unwrap_or(false)
        } else if let Some(lit) = toolbar.shown.lit(&b.command) {
            lit
        } else {
            command_active(&b.command, panels, row.flying, row.seated, row.mouselook)
        };
        // Firestorm flashes the button while the conversations are closed or
        // minimized (LLIMMgr, flashCommand)
        let badge = b.command == "conversations"
            && row.unread > 0
            && (!panels.chat || super::widgets::floater_minimized(ui.ctx(), "conversations"));
        let count = if badge { row.unread } else { 0 };
        // the Photo roll's button, dimmed while the session has no photo
        // and the Avatar Welcome Pack's and the Destination Guide's on a grid without one (GridFeatureCheck),
        // and the pose stand's, dimmed while we sit (Agent.IsActionAllowed
        // fs_when_not_sitting), its own ground lock included; Edit
        // particles' without an object of ours selected
        // (LLEnableEditParticleSource), and Stand up's while standing
        // (enable_standup_self)
        let no_pack = b.command == "avatar" && !toolbar.avatar_welcome;
        let no_guide = b.command == "destinations" && !toolbar.destinations;
        let usable = !(b.command == "photo_roll" && toolbar.photo_roll_empty)
            && !no_pack
            && !no_guide
            && !(b.command == "pose_stand" && row.seated)
            && !(b.command == "edit_particles" && !toolbar.edit_particles)
            && !(b.command == "stand_up" && !row.seated)
            && (!b.command.starts_with(super::toolbar::commands::PREFIX) || super::toolbar::commands::available(ui.ctx(), &b.command));
        // an inventory item's button whose item this account does not have
        // at its place (`toolbar::items::place`)
        let item_gone = super::toolbar::items::unavailable(ui.ctx(), &b.command);
        let usable = usable && item_gone.is_none();
        let tip = if badge {
            aurora_i18n::tr!(
                "ui-bars-unread",
                value0 = super::toolbar::label(b).to_string(),
                unread = format!("{}", row.unread)
            )
        } else if b.command == "name_tags" {
            if active {
                aurora_i18n::tr!("toolbar-use-name-tag-preferences")
            } else {
                aurora_i18n::tr!("ui-bars-immersive-hide-tags")
            }
            .to_owned()
        } else if b.command == "huds" {
            if active {
                aurora_i18n::tr!("ui-bars-immersive-show-huds")
            } else {
                aurora_i18n::tr!("ui-bars-immersive-hide-huds")
            }
            .to_owned()
        } else if b.command == "hide_interface" {
            if active {
                aurora_i18n::tr!("ui-bars-show-interface")
            } else {
                aurora_i18n::tr!("ui-bars-hide-interface")
            }
            .to_owned()
        } else if !super::toolbar::ready(&b.command) {
            format!("{}\n{}", super::toolbar::label(b), menu::not_yet())
        } else if no_pack {
            format!("{}\n{}", super::toolbar::label(b), aurora_i18n::tr!("avatar-welcome-unavailable"))
        } else if no_guide {
            format!("{}\n{}", super::toolbar::label(b), aurora_i18n::tr!("destinations-unavailable"))
        } else if let Some(found) = item_gone {
            let settings = super::toolbar::appearance::settings(ui.ctx());
            format!(
                "{}\n{}",
                super::toolbar::label(b),
                super::toolbar::items::reason(&settings, &b.command, found)
            )
        } else if !usable {
            match b.command.as_str() {
                "edit_particles" => format!("{}\n{}", super::toolbar::label(b), aurora_i18n::tr!("particle-editor-menu-tip")),
                "photo_roll" => format!("{}\n{}", super::toolbar::label(b), aurora_i18n::tr!("photo-reel-none")),
                _ => super::toolbar::label(b).to_owned(),
            }
        } else {
            super::toolbar::label(b).to_owned()
        };
        let tip = if matches!(b.command.as_str(), "movelock" | "move_lock") {
            toolbar.movelock_status.clone()
        } else {
            tip
        };
        // the Favorites button: its grid of favourites opens upwards
        let grid_id = egui::Id::unique("bars_favorites_grid_open");
        let active = active
            || (b.command == "favorites" && ui.ctx().data(|d| d.get_temp::<bool>(grid_id)).unwrap_or(false))
            || (super::toolbar::drawers::is_drawer(&b.command) && super::toolbar::drawers::is_open(ui.ctx(), &b.command));
        let rlva_locked = (b.command == "sit" || b.command == "stand_up" && row.seated) && sit_locked
            || matches!(
                b.command.as_str(),
                "build" | "build_focus" | "build_grab" | "build_edit" | "build_create" | "build_land"
            ) && build_locked
            || b.command == "fly" && fly_locked
            || super::toolbar::items::locked(ui.ctx(), &b.command);
        let mut response = tool_button(
            ui,
            p,
            icons,
            &b.command,
            match (b.command.as_str(), active) {
                ("name_tags", true) => "label-off",
                ("huds", true) => "device-desktop-off",
                ("hide_interface", true) => "eye-filled",
                _ => &b.icon,
            },
            super::toolbar::label(b),
            &tip,
            active,
            usable,
            look(b),
            count,
            // the Grid status button flashes on a new entry of the feed
            // (LLFloaterGridStatus::getGridStatusRSSCoro, flashCommand)
            match b.command.as_str() {
                "conversations" => row.flash,
                "gridstatus" => toolbar.grid_status_flash,
                _ => 0.0,
            },
            rlva_locked,
        );
        // its keyboard shortcut clicks it, with a click's rules
        // (toolbar/shortcuts.rs)
        if !row.editing && super::toolbar::shortcuts::claim(ui.ctx(), &b.command) {
            response.flags.insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
        }
        rects.push(response.rect);
        // an Interfaces block's interface: applied by a click, never dragged
        // nor edited alone (`drawers::INTERFACES`)
        if let Some(key) = b.command.strip_prefix(super::toolbar::drawers::INTERFACE_PREFIX) {
            toolbar.interface_context(&response, p, b);
            if response.clicked() && !row.editing {
                if key == super::toolbar::drawers::INTERFACE_CUSTOMIZE {
                    *action = BarAction::CustomizeBars;
                } else {
                    toolbar.interface_clicked(key);
                }
            }
            continue;
        }
        toolbar.button_in(&response, row.bar, row.style, b, p, row.locked, row.floating);
        if b.command == "location_bar" {
            let settings = super::toolbar::appearance::settings(ui.ctx());
            let bar = settings.location(&b.command, &super::skin::Layout::default()).unwrap_or(row.bar);
            location_popup::register(&response, bar);
        }
        if super::toolbar::drawers::is_drawer(&b.command) {
            super::toolbar::drawers::show(&response, p, icons, toolbar, panels, mic, row, b);
            // the import block's button shows and hides it like Ctrl+U
            if b.command == super::toolbar::drawers::IMPORT_BAR
                && response.clicked()
                && !super::toolbar::ToolbarUi::editing(ui.ctx())
                && super::toolbar::drawers::is_floating(&super::toolbar::appearance::settings(ui.ctx()), &b.command)
            {
                *action = BarAction::ImportBar;
            }
            continue;
        }
        if !super::toolbar::ready(&b.command) || !usable {
            // a saved Legacy Viewer command Aurora does not have yet, or one
            // with nothing to do now
            continue;
        }
        // (the menus and lists below keep the windows' colours)
        let p = &p.window();
        let catalogue = super::toolbar::commands::catalogue(ui.ctx());
        if b.command == "aurora_menu" || catalogue.find(&b.command).is_some_and(|entry| entry.group) {
            let settings = super::toolbar::appearance::settings(ui.ctx());
            menu::dropdown_placed(
                &response,
                p,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                Some((look(b).opens, 7.0)),
                |ui| {
                    let parent = if b.command == "aurora_menu" { "" } else { &b.command };
                    menu::searchable(ui, p, |ui| super::toolbar::commands::show(ui, p, toolbar, &settings, parent));
                },
            );
            continue;
        }
        if b.command == "favorites" {
            islands::demo_open(ui.ctx(), &response, demo::Open::Favorites);
            let mut fav = None;
            let open = menu::dropdown_placed(
                &response,
                p,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                Some((look(b).opens, 12.0)),
                |ui| favorites::grid_body(ui, p, icons, row.favorites, &mut fav),
            );
            ui.ctx().data_mut(|d| d.insert_temp(grid_id, open));
            if let Some(a) = fav {
                *action = BarAction::Favorite(a);
            }
            continue;
        }
        if b.command == "vr_view" {
            use crate::camera::VrView;
            menu::dropdown_placed(
                &response,
                p,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                Some((egui::RectAlign::TOP, 7.0)),
                |ui| {
                    for (mode, label) in [
                        (VrView::FirstPerson, aurora_i18n::tr!("ui-options-camera-vr-view-first-person")),
                        (VrView::Avatar, aurora_i18n::tr!("vr-mode-avatar")),
                        (VrView::Flycam, aurora_i18n::tr!("vr-mode-flycam")),
                    ] {
                        if menu::item(ui, p, "", label) {
                            *action = BarAction::VrView(mode);
                        }
                    }
                },
            );
            continue;
        }
        if let Some(targets) = &window_targets
            && !rlva_locked
            && ui.is_visible()
            && response.enabled()
            && response.interact_rect.contains_rect(response.rect)
        {
            let ctx = ui.ctx().clone();
            let matching = targets.entries_for(&b.command);
            if !matching.is_empty() {
                let hovered = response.hovered().then(|| {
                    let front = super::widgets::tray::front_floater(&ctx);
                    matching
                        .iter()
                        .copied()
                        .find(|entry| front.as_deref() == Some(entry.id.as_str()))
                        .unwrap_or(matching[0])
                });
                super::widgets::tray::register_toolbar(
                    &ctx,
                    response.id,
                    super::bar_scale::to_screen(&ctx, response.rect),
                    &matching,
                    hovered,
                    row.bar.vertical(),
                );
                if targets.minimize && matching.len() > 1 {
                    menu::dropdown_placed(
                        &response,
                        p,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        Some((look(b).opens, 7.0)),
                        |ui| {
                            let room = menu::list_room(ui);
                            super::scroll_area::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                                for entry in &matching {
                                    if menu::item(ui, p, entry.icon(), &entry.title) {
                                        super::widgets::bring_floater_front_of(&ctx, &entry.id, entry.instance);
                                        ui.close();
                                    }
                                }
                            });
                        },
                    );
                    continue;
                }
                let entry = matching[0];
                if targets.minimize && response.clicked() && super::widgets::floater_minimized(&ctx, &entry.id) {
                    super::widgets::bring_floater_front_of(&ctx, &entry.id, entry.instance);
                    continue;
                }
            }
        }
        if b.command == "ao" {
            toolbar.ao_quick.anchor(&response, look(b).opens);
            continue;
        }
        if response.clicked() && !rlva_locked {
            if b.command == "location_bar" {
                location_popup::toggle(ui.ctx());
                continue;
            }
            if super::toolbar::items::is_item(&b.command) {
                *action = BarAction::InventoryItem(b.command.clone());
                continue;
            }
            let a = run_command(ui.ctx(), &b.command, panels);
            if !matches!(a, BarAction::None) {
                *action = a;
            }
        }
    }
    if !row.bar.vertical()
        && let Some(order) = buttons
            .iter()
            .position(|button| super::toolbar::structure::is_tray(&button.command))
    {
        dock::record_tray_anchor(&ctx, row.bar, order, &rects);
    }
    if let Some((mut painter, underlay, hung)) = underlay {
        let bounds = rects.iter().copied().filter(|rect| rect.is_positive()).reduce(egui::Rect::union);
        if let Some(bounds) = bounds {
            let outer = bounds.expand(islands::PAD).intersect(painter.clip_rect());
            // the chat block's island, raised over the dock's row or hung
            // under the top bar's (`chrome::lift_chat`)
            let hangs = row.bar == super::toolbar::Bar::Top;
            let lifted = ((hangs || row.bar == super::toolbar::Bar::Bottom) && !row.floating && !row.editing)
                .then(|| chrome::chat_lift(ui.ctx()))
                .flatten()
                .filter(|lift| *lift > 0.0)
                .and_then(|lift| {
                    let chat = buttons.iter().position(|button| button.command == "bar_chat")?;
                    Some((rects.get(chat)?.center(), lift))
                });
            let mut under = None;
            let shapes = super::toolbar::structure::groups(buttons, &rects, outer, row.bar.vertical())
                .into_iter()
                .filter_map(|mut rect| {
                    if let Some((chat, lift)) = lifted
                        && rect.contains(chat)
                    {
                        if hangs {
                            rect.max.y += lift;
                            under = Some((super::widgets::island_shape(ui.ctx(), p, rect), lift));
                            return None;
                        }
                        // (the side bars keep their place beside it:
                        // `chrome::side_room`)
                        chrome::raise_chat(ui.ctx(), rect.x_range(), lift);
                        rect.min.y -= lift;
                    }
                    Some(super::widgets::island_shape(ui.ctx(), p, rect))
                })
                .collect();
            painter.set(underlay, egui::Shape::Vec(shapes));
            if let Some((shape, lift)) = under {
                // The top bar clips its islands to its row, their shadow
                // with them: the island that hangs under it is drawn down
                // to its own foot, and it alone, or the other islands'
                // shadows showed under the bar each time it hung (the
                // human's report, 2026-11-27).
                let mut clip = painter.clip_rect();
                clip.max.y += lift;
                painter.set_clip_rect(clip);
                painter.set(hung, shape);
            }
        }
    }
    super::toolbar::blocks::collect(ui, row.bar, buttons, &rects);
    rects
}

/// Bottom bar: "Nearby chat" input on the left, feature buttons spread over
/// the rest of the width; with the islands, the chat island and the dock
/// (`dock.rs`, `chat_width` is then the island's). Returns (chat, action,
/// top y of what the bar keeps, chat width to save).
#[allow(clippy::too_many_arguments)]
pub fn bottom_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    layout: &Layout,
    toolbar: &mut super::toolbar::ToolbarUi,
    toolbar_settings: &mut super::toolbar::ToolbarSettings,
    panels: &mut Panels,
    chat: &mut super::chat::ChatUi,
    gestures: &crate::gestures::Manager,
    unread: usize,
    latest_unread: Option<uuid::Uuid>,
    flying: bool,
    seated: bool,
    mouselook: bool,
    chat_width: &mut f32,
    mic: &mut MicButton,
    ao_active: bool,
    islands: bool,
    emoji: Option<&mut super::emoji::Emoji>,
    favorites: &favorites::View,
    window_tray: bool,
    window_previews: bool,
    agent: uuid::Uuid,
) -> (Option<super::chat::OutgoingChat>, BarAction, f32, bool) {
    let bar = super::toolbar::Bar::Bottom;
    let style = toolbar_settings.style(bar).resolve(bar, islands);
    let editing = toolbar.open;
    let (flash, flashing) = chat.button_flash.button(ui.input(|i| i.time));
    if flashing {
        ui.ctx().request_repaint();
    }
    if islands {
        let row = Row {
            unread,
            latest_unread,
            flash,
            flying,
            seated,
            mouselook,
            ao_active,
            locked: toolbar_settings.locked,
            favorites,
            bar,
            style,
            editing,
            floating: false,
        };
        return dock::bottom(
            ui,
            p,
            icons,
            layout,
            toolbar,
            toolbar_settings,
            panels,
            chat,
            gestures,
            emoji,
            &row,
            chat_width,
            mic,
            window_tray,
            window_previews,
            agent,
        );
    }
    let mut out = None;
    let mut action = BarAction::None;
    let mut width_committed = false;
    let mut glass = None;
    // autohidden (#1009), the toolbar takes the whole bar
    let display = super::toolbar::structure::Display::for_bar(ui.ctx(), bar, toolbar_settings.buttons(layout), editing);
    let chat_shown = (chat.bar_shown() || editing) && !toolbar_settings.chat_composed;
    chat.bar_hovered = false;
    let editor_height = if chat_shown {
        super::chat::input::height(ui.ctx(), super::chat::bar_input_id(), ui.spacing().interact_size.y)
    } else {
        0.0
    };
    let buttons = display.buttons();
    let row_height: f32 = if buttons.iter().any(|button| super::toolbar::structure::is_block(&button.command)) {
        islands::HEIGHT
    } else {
        22.0
    };
    let row_height = buttons
        .iter()
        .filter(|button| super::toolbar::structure::is_block(&button.command))
        .map(|button| chrome::height(ui.ctx(), &button.command))
        .fold(row_height, f32::max);
    let bar_height = layout.bottom_bar_height.max(editor_height + 6.0).max(row_height + 6.0);
    const BUTTON_GAP: f32 = 4.0;
    let snapshot = window_tray.then(|| super::widgets::tray::entries(ui.ctx()));
    let candidates = dock::TrayWindows::from_snapshot(ui.ctx(), snapshot.as_deref().map(Vec::as_slice), toolbar_settings, layout, agent);
    let tray_count = candidates.count();
    let tray_order = buttons
        .iter()
        .position(|button| super::toolbar::structure::is_tray(&button.command));
    let mut inline = None;
    let resp = egui::Panel::bottom("bottom_bar")
        .frame(
            (if editing {
                bar_frame(p).fill(p.bar.gamma_multiply(0.0))
            } else {
                bar_frame(p)
            })
            .inner_margin(egui::Margin::symmetric(8, 3)),
        )
        .exact_size(bar_height)
        .show(ui, |ui| {
            let bar_rect = ui.max_rect();
            super::toolbar::edit_mode::region(ui, p, super::toolbar::Bar::Bottom, bar_rect, buttons.is_empty());
            glass = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
            ui.set_min_width(ui.available_width());
            ui.horizontal_centered(|ui| {
                let total = ui.available_width();
                let n = buttons.len().max(1) as f32;
                // the toolbar keeps at least a narrow button per command
                const MIN_BTN: f32 = 22.0;
                if chat_shown {
                    let start = ui.cursor().min;
                    let label_w = 70.0;
                    let max_chat = (total - label_w - 16.0 - n * (MIN_BTN + 2.0)).max(120.0);
                    let wanted = if *chat_width > 0.0 {
                        *chat_width
                    } else {
                        total * layout.chat_bar_fraction
                    };
                    let chat_w = wanted.clamp(120.0, max_chat);
                    out = super::chat::bar(ui, p, chat, gestures, chat_w);

                    // draggable separator (dotted, like Firestorm's) between chat and toolbar
                    let (handle, hresp) = ui.allocate_exact_size(Vec2::new(10.0, 22.0), egui::Sense::drag());
                    let hot = hresp.hovered() || hresp.dragged();
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    }
                    let col = if hot { p.violet_light } else { p.muted_dim };
                    let x = handle.center().x;
                    let mut y = handle.top() + 3.0;
                    while y < handle.bottom() - 2.0 {
                        ui.painter().circle_filled(egui::pos2(x, y), 0.9, col);
                        y += 3.0;
                    }
                    if hresp.dragged() {
                        *chat_width = (chat_w + hresp.drag_delta().x).clamp(120.0, max_chat);
                    }
                    if hresp.drag_stopped() {
                        width_committed = true;
                    }
                    if hresp.double_clicked() {
                        // back to the skin's default proportion
                        *chat_width = 0.0;
                        width_committed = true;
                    }
                    chat.bar_hovered = ui.rect_contains_pointer(egui::Rect::from_min_max(start, handle.max));
                }
                // the conversations' thumbnails beside the chat bar (#1134);
                // the toolbar keeps a narrow button per command
                let size = super::chat::thumbnails::BAR_SIZE;
                let room = ui.available_width() - n * (MIN_BTN + 4.0) - 8.0;
                let thumbs = chat.thumbnails.bar_width(size, 0.0, room);
                if thumbs > 0.0 {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(thumbs, size), egui::Sense::hover());
                    chat.thumbnails.reserve(rect, size, false, Some(ui.layer_id()));
                }

                // by default the buttons stretch over the whole remaining
                // width (hover and click area included); the gap and the
                // pill drawn under the pointer show where each one starts
                // and ends. Else Firestorm's layout styles and alignments.
                let remaining = ui.available_width();
                let gap = BUTTON_GAP;
                let labelled = style.mode != super::toolbar::ButtonMode::IconsOnly;
                // Firestorm's icon buttons when they do not fill the bar
                let square = if style.sizing == super::toolbar::Sizing::Fill {
                    MIN_BTN
                } else {
                    32.0
                };
                let mut natural: Vec<f32> = buttons
                    .iter()
                    .map(|b| natural_width(ui.ctx(), b, style.mode, square, 16.0, square))
                    .collect();
                if !editing && let Some(index) = tray_order {
                    dock::reserve_inline_tray(&mut natural, index, tray_count, square, remaining - 1.0, gap);
                }
                // the place's name whole before stretch spaces share the rest
                // (#5338), on this bar too
                sizing::grow_navigation(ui.ctx(), buttons, &mut natural, remaining - 1.0, gap);
                let widths = sizing::toolbar(ui.ctx(), buttons, &natural, style.sizing, labelled, remaining - 1.0, gap, MIN_BTN);
                let mut widths: Vec<f32> = widths
                    .into_iter()
                    .zip(buttons)
                    .map(|(w, button)| {
                        if super::toolbar::structure::is_separator(&button.command)
                            || super::toolbar::structure::is_divider(&button.command)
                            || super::toolbar::structure::is_tray(&button.command)
                        {
                            w
                        } else {
                            w.max(MIN_BTN)
                        }
                    })
                    .collect();
                let aligned = sizing::alignment(ui.ctx(), buttons, &mut widths, remaining - 1.0, gap, style);
                let used = widths.iter().sum::<f32>() + gap * (n - 1.0);
                let lead = aligned
                    .unwrap_or_else(|| sizing::place(style.align, 0.0, remaining - 1.0, used))
                    .max(0.0);
                let zone = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(remaining.max(4.0), row_height));
                let target = ui.interact(zone, egui::Id::unique("toolbar_background"), egui::Sense::click());
                toolbar.context(&target, p, bar, style, None, toolbar_settings.locked);
                let mut rects = Vec::new();
                let scroll = crate::ui::scroll_area::ScrollArea::horizontal()
                    .id_salt("toolbar_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .max_height(row_height)
                    .show(ui, |ui| {
                        // Reserve the full row before centering its contents: a live
                        // block is taller than the default horizontal layout height.
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            if lead > 0.0 {
                                ui.add_space(lead - gap);
                            }
                            let row = Row {
                                unread,
                                latest_unread: None,
                                flash,
                                flying,
                                seated,
                                mouselook,
                                ao_active,
                                locked: toolbar_settings.locked,
                                favorites,
                                bar,
                                style,
                                editing,
                                floating: false,
                            };
                            let look = |b: &crate::ui::skin::ToolButton| {
                                let at = buttons.iter().position(|x| x.command == b.command).unwrap_or(0);
                                let w = widths.get(at).copied().unwrap_or(MIN_BTN);
                                ButtonLook {
                                    icon: if labelled { 16.0 } else { (w - 6.0).clamp(10.0, 16.0) },
                                    mode: style.mode,
                                    editing,
                                    size: Vec2::new(w, row_height),
                                    ..ButtonLook::bar(w)
                                }
                            };
                            rects = toolbar_row(ui, p, icons, buttons, look, toolbar, panels, mic, &row, &mut action);
                        });
                    });
                let drop = editing.then(|| ui.interact(bar_rect, egui::Id::unique("bottom_bar_drop"), egui::Sense::hover()));
                toolbar.drop_bar(
                    drop.as_ref().unwrap_or(&target),
                    bar,
                    display.original(),
                    &display.full_rects(&rects),
                    toolbar_settings.locked,
                );
                if !editing
                    && tray_count > 0
                    && let Some(marker) = tray_order.and_then(|index| rects.get(index)).copied()
                    && marker.is_positive()
                    && scroll.inner_rect.contains_rect(marker)
                {
                    inline = Some(dock::TraySurface {
                        rect: marker,
                        button: square,
                        vertical: false,
                        inline_gap: Some(gap),
                    });
                }
            });
        });
    if let Some((painter, slot)) = glass.filter(|_| !editing) {
        super::widgets::finish_bar_glass(&painter, slot, resp.response.rect, p);
    }
    let dock_rect = resp.response.rect;
    let mut top = dock_rect.top();
    let previews = window_tray && (window_previews || demo::get().tray_preview);
    let windows = dock::TrayWindows::from_snapshot(ui.ctx(), snapshot.as_deref().map(Vec::as_slice), toolbar_settings, layout, agent);
    let screen = crate::ui::bar_scale::screen(ui.ctx());
    let button = 32.0;
    let anchored = dock::tray_anchor(ui.ctx())
        .filter(|anchor| anchor.bar() != bar && toolbar_settings.location("window_tray", layout) == Some(anchor.bar()))
        .and_then(|anchor| {
            if windows.count() > 0
                && let Some(surface) = anchor.inline_surface(screen)
            {
                return Some((surface, anchor.bar()));
            }
            let rect = dock::anchored_tray(
                anchor.bar(),
                anchor.item_rect(),
                windows.count(),
                button,
                bar_height,
                screen,
                &[dock_rect],
                anchor.flush(),
            )?;
            let surface = dock::TraySurface {
                rect,
                button,
                vertical: anchor.bar().vertical(),
                inline_gap: None,
            };
            Some((surface, anchor.bar()))
        });
    let (surface, destination) = inline.map(|surface| (surface, bar)).or(anchored).unwrap_or_else(|| {
        let rect = dock::tray_above(
            screen,
            dock_rect,
            button,
            bar_height,
            windows.count(),
            super::toolbar::Align::Center,
        );
        (
            dock::TraySurface {
                rect,
                button,
                vertical: false,
                inline_gap: None,
            },
            bar,
        )
    });
    if windows.show(ui, p, icons, surface, editing, previews) && destination == bar {
        top = top.min(surface.rect.top());
    }
    (out, action, top, width_committed)
}

/// Advanced › Admin: the Object, Parcel and Region entries of the Legacy
/// Viewer's Admin menu (menu_viewer.xml; handle_force_ownership,
/// handle_force_delete, handle_object_lock, handle_claim_public_land…),
/// shown while the god level is above GOD_NOT (show_debug_menus,
/// indra/newview/llviewermenu.cpp). Every row has a key of its own
/// (`menu::command`): the main menu is drawn from the command catalogue,
/// which drops a row without one, and the whole Admin menu was gone in god
/// mode (#5359).
fn admin_menu(ui: &mut egui::Ui, p: &Palette, objects: bool, requests: bool, action: &mut BarAction) {
    // (the key is the label's i18n key, as the other rows of the menu)
    let mut row = |ui: &mut egui::Ui, icon: &str, key: &str, label: &str, enabled: bool, a: AdminAction| {
        if menu::command(ui, p, key).item_if(icon, label, enabled) {
            *action = BarAction::Admin(a);
        }
    };
    menu::command(ui, p, "admin-menu").submenu("crown-filled", aurora_i18n::tr!("admin-menu"), true, |ui| {
        menu::command(ui, p, "admin-object").submenu("cube", aurora_i18n::tr!("admin-object"), true, |ui| {
            row(
                ui,
                "copy-filled",
                "admin-take-copy",
                aurora_i18n::tr!("admin-take-copy"),
                objects,
                AdminAction::TakeCopy,
            );
            row(
                ui,
                "user-filled",
                "admin-force-owner",
                aurora_i18n::tr!("admin-force-owner"),
                objects,
                AdminAction::ForceOwnerToMe,
            );
            row(
                ui,
                "key-filled",
                "admin-force-permissive",
                aurora_i18n::tr!("admin-force-permissive"),
                objects,
                AdminAction::ForceOwnerPermissive,
            );
            row(
                ui,
                "trash-filled",
                "admin-delete",
                aurora_i18n::tr!("admin-delete"),
                objects,
                AdminAction::Delete,
            );
            row(
                ui,
                "lock-filled",
                "admin-lock",
                aurora_i18n::tr!("admin-lock"),
                objects,
                AdminAction::Lock,
            );
            if requests {
                row(
                    ui,
                    "id-filled",
                    "admin-asset-ids",
                    aurora_i18n::tr!("admin-asset-ids"),
                    objects,
                    AdminAction::AssetIds,
                );
            }
        });
        menu::command(ui, p, "admin-parcel").submenu("map-pin-filled", aurora_i18n::tr!("admin-parcel"), true, |ui| {
            row(
                ui,
                "user-filled",
                "admin-force-owner",
                aurora_i18n::tr!("admin-force-owner"),
                true,
                AdminAction::ParcelForceOwnerToMe,
            );
            if requests {
                row(
                    ui,
                    "flag-filled",
                    "admin-claim-public-land",
                    aurora_i18n::tr!("admin-claim-public-land"),
                    true,
                    AdminAction::ClaimPublicLand,
                );
            }
        });
        if requests {
            menu::command(ui, p, "admin-region").submenu("world-filled", aurora_i18n::tr!("admin-region"), true, |ui| {
                row(
                    ui,
                    "device-floppy-filled",
                    "admin-save-region-state",
                    aurora_i18n::tr!("admin-save-region-state"),
                    true,
                    AdminAction::SaveRegionState,
                );
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LLEditEnableCustomizeAvatar (indra/newview/llviewermenu.cpp) through
    /// RlvActions::canStand: Me › Appearance is greyed only for an avatar
    /// that is seated and may not stand; the lock of a standing avatar is
    /// @sit's, which does not count.
    #[test]
    fn me_appearance_is_greyed_only_while_seated_and_held_there() {
        for (seated, sit_locked, enabled) in [(false, false, true), (false, true, true), (true, false, true), (true, true, false)] {
            assert_eq!(
                customize_avatar_enabled(seated, sit_locked),
                enabled,
                "seated {seated}, locked {sit_locked}"
            );
        }
    }

    /// enable_standup_self (indra/newview/llviewermenu.cpp): Me › Stand up
    /// is greyed while standing, and while seated with RLVa's @unsit.
    #[test]
    fn me_stand_up_is_enabled_only_while_seated_and_free_to_stand() {
        for (seated, sit_locked, enabled) in [
            (false, false, false),
            (false, true, false),
            (true, false, true),
            (true, true, false),
        ] {
            assert_eq!(
                stand_up_enabled(seated, sit_locked),
                enabled,
                "seated {seated}, locked {sit_locked}"
            );
        }
    }

    #[test]
    fn toolbar_button_previews_restores_and_releases_a_minimized_window_to_the_tray() {
        use crate::ui::toolbar::{BarStyle, Sizing, ToolbarSettings, ToolbarUi};
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let icons = Icons::default();
        let mut settings = ToolbarSettings {
            buttons: Some(vec![crate::ui::skin::ToolButton {
                icon: "users-group".into(),
                command: "people".into(),
                tooltip: "People".into(),
            }]),
            bottom_style: BarStyle {
                sizing: Some(Sizing::Fixed),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let mut chat = super::super::chat::ChatUi::default();
        let mut toolbar = ToolbarUi::default();
        let mut width = 0.0;
        let mut open = true;
        let mut time = 0.0;
        let mut frame = |settings: &mut ToolbarSettings, events: Vec<egui::Event>, minimize, previews| {
            time += 0.1;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tray::begin_toolbar(ui.ctx(), uuid::Uuid::nil(), minimize, previews);
                    bottom_bar(
                        ui,
                        &p,
                        &icons,
                        &Layout::default(),
                        &mut toolbar,
                        settings,
                        &mut panels,
                        &mut chat,
                        &crate::gestures::Manager::default(),
                        0,
                        None,
                        false,
                        false,
                        false,
                        &mut width,
                        &mut MicButton::default(),
                        false,
                        false,
                        None,
                        &favorites::View::default(),
                        true,
                        previews,
                        uuid::Uuid::nil(),
                    );
                    dock::show_toolbar_preview(ui, &p, &icons);
                    Floater::new("people", "People", egui::pos2(220.0, 120.0), egui::vec2(260.0, 170.0)).show(
                        ui.ctx(),
                        &p,
                        &mut open,
                        |ui| {
                            ui.label("People preview content");
                        },
                    );
                },
            );
            output.textures_delta.clear();
        };
        for _ in 0..10 {
            frame(&mut settings, vec![], true, true);
        }
        let people = ctx.read_response(tool_button_id("people")).unwrap();
        let instance = tray::instance_of(&ctx, "people").unwrap();
        assert!(
            tray::preview(&ctx, "people", instance).is_some(),
            "the expanded window feeds the shared preview cache"
        );
        super::super::widgets::minimize_floater(&ctx, "people");
        frame(&mut settings, vec![egui::Event::PointerMoved(people.rect.center())], true, true);
        for _ in 0..7 {
            frame(&mut settings, vec![], true, true);
        }
        let preview_layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("toolbar_window_preview"));
        let window_layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("people"));
        assert!(ctx.memory(|m| m.areas().is_visible(&preview_layer)));
        assert!(!ctx.memory(|m| m.areas().is_visible(&window_layer)));
        assert!(ctx.read_response(egui::Id::unique(("window_tray", "people"))).is_none());

        let click = |pressed| egui::Event::PointerButton {
            pos: people.rect.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut settings, vec![click(true)], true, false);
        frame(&mut settings, vec![click(false)], true, false);
        frame(&mut settings, vec![], true, false);
        assert!(!super::super::widgets::floater_minimized(&ctx, "people"));

        super::super::widgets::minimize_floater(&ctx, "people");
        settings.buttons = Some(Vec::new());
        frame(&mut settings, vec![], true, false);
        assert!(
            ctx.memory(|m| m.areas().is_visible(&window_layer)),
            "the title bar returns as soon as the button is gone"
        );
        for _ in 0..3 {
            frame(&mut settings, vec![], true, false);
        }
        assert!(ctx.read_response(egui::Id::unique(("window_tray", "people"))).is_some());
        assert!(tray::suppressed(&ctx, "people"), "the tray is the new restore handle");
    }

    #[test]
    fn tray_docks_between_controls_in_legacy_and_island_bars() {
        use crate::ui::toolbar::{BarStyle, Sizing, ToolbarSettings, ToolbarUi};
        use crate::ui::widgets::tray;
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut settings = ToolbarSettings {
            buttons: Some(vec![crate::ui::skin::ToolButton {
                icon: "users-group".into(),
                command: "people".into(),
                tooltip: "People".into(),
            }]),
            bottom_style: BarStyle {
                sizing: Some(Sizing::Fixed),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let mut chat = super::super::chat::ChatUi::default();
        let mut toolbar = ToolbarUi::default();
        let mut width = 0.0;
        let mut frame = |settings: &mut ToolbarSettings, enabled, islands| {
            let mut top = 0.0;
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                        ..Default::default()
                    },
                    |ui| {
                        top = bottom_bar(
                            ui,
                            &p,
                            &Icons::default(),
                            &Layout::default(),
                            &mut toolbar,
                            settings,
                            &mut panels,
                            &mut chat,
                            &crate::gestures::Manager::default(),
                            0,
                            None,
                            false,
                            false,
                            false,
                            &mut width,
                            &mut MicButton::default(),
                            false,
                            islands,
                            None,
                            &favorites::View::default(),
                            enabled,
                            false,
                            uuid::Uuid::nil(),
                        )
                        .2;
                        tray::record(
                            ui.ctx(),
                            tray::Entry {
                                id: "script_editor_demo".into(),
                                title: "Script".into(),
                                minimized: true,
                                compact: false,
                                headless: false,
                                closable: true,
                                attention: false,
                                badge: false,
                                instance: 0,
                            },
                        );
                    },
                );
                output.textures_delta.clear();
            }
            top
        };
        let bar_top = frame(&mut settings, false, false);
        // no tray item on any bar: the tray defaults above the bar
        let above_top = frame(&mut settings, true, false);
        let chicklet = ctx.read_response(egui::Id::unique(("window_tray", "script_editor_demo"))).unwrap();
        assert!(above_top < bar_top && chicklet.rect.bottom() < bar_top, "default: above the bar");
        assert!(tray::suppressed(&ctx, "script_editor_demo"));
        // the user puts the tray item on the bottom bar: inline there
        settings.buttons.as_mut().expect("buttons").push(crate::ui::skin::ToolButton {
            icon: "layout-bottombar-filled".into(),
            command: "window_tray".into(),
            tooltip: "Window tray".into(),
        });
        settings.buttons.as_mut().unwrap().push(crate::ui::skin::ToolButton {
            icon: "map".into(),
            command: "worldmap".into(),
            tooltip: "World map".into(),
        });
        for islands in [false, true] {
            for sizing in [Sizing::Fixed, Sizing::Fill] {
                settings.bottom_style.sizing = Some(sizing);
                let top = frame(&mut settings, true, islands);
                let chicklet = ctx.read_response(egui::Id::unique(("window_tray", "script_editor_demo"))).unwrap();
                let people = ctx.read_response(tool_button_id("people")).unwrap();
                let map = ctx.read_response(tool_button_id("worldmap")).unwrap();
                let gap = if islands { super::islands::GAP } else { 4.0 };
                assert_eq!(chicklet.rect.left() - people.rect.right(), gap, "{islands} {sizing:?}");
                assert_eq!(map.rect.left() - chicklet.rect.right(), gap, "{islands} {sizing:?}");
                assert_eq!(chicklet.rect.y_range(), people.rect.y_range());
                if !islands {
                    assert_eq!(top, bar_top);
                }
                assert!(tray::suppressed(&ctx, "script_editor_demo"));
            }
        }

        frame(&mut settings, false, false);
        assert!(!tray::suppressed(&ctx, "script_editor_demo"));
    }

    #[test]
    fn legacy_chat_bar_bounds_paragraphs_and_releases_space_when_cleared() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let settings = crate::settings::Settings::default();
        let mut panels = Panels::from_settings(&settings);
        let mut chat = super::super::chat::ChatUi::default();
        let mut toolbar = super::super::toolbar::ToolbarUi::default();
        let mut toolbar_settings = super::super::toolbar::ToolbarSettings::default();
        let mut width = 0.0;
        let field = super::super::chat::bar_input_id();
        let mut frame = |text: &str| {
            chat.input = text.into();
            let mut reserved = 0.0;
            for _ in 0..4 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                        ..Default::default()
                    },
                    |ui| {
                        let (_, _, height, _) = bottom_bar(
                            ui,
                            &crate::theme::Theme::default().palette(),
                            &Icons::default(),
                            &Layout::default(),
                            &mut toolbar,
                            &mut toolbar_settings,
                            &mut panels,
                            &mut chat,
                            &crate::gestures::Manager::default(),
                            0,
                            None,
                            false,
                            false,
                            false,
                            &mut width,
                            &mut MicButton::default(),
                            false,
                            false,
                            None,
                            &favorites::View::default(),
                            true,
                            true,
                            uuid::Uuid::nil(),
                        );
                        reserved = height;
                    },
                );
                output.textures_delta.clear();
            }
            (ctx.read_response(field).unwrap().interact_rect, reserved)
        };
        let (empty, before) = frame("");
        let (expanded, after) = frame("one\ntwo\nthree\nfour\nfive\nsix");
        assert!(expanded.height() > empty.height() + 10.0);
        assert!(expanded.height() <= 100.0);
        assert!(after < before, "the world reserves the taller bar");
        let (cleared, last) = frame("");
        assert!((cleared.height() - empty.height()).abs() < 0.5);
        assert_eq!(last, before);
    }

    #[test]
    fn toolbar_microphone_options_still_open_when_the_arrow_does_not_fit() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut mic = MicButton::default();
        let mut open_id = None;
        for requested in [false, true, true] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let response = mic_button(ui, &p, &Icons::default(), ButtonLook::bar(22.0), "", &mut mic, true, requested);
                open_id = Some(response.parent_id().with("mic_panel_open"));
            });
            output.textures_delta.clear();
            assert_eq!(
                ctx.data(|d| d.get_temp::<bool>(open_id.expect("mic parent"))).unwrap_or(false),
                requested
            );
        }
    }

    /// Where the microphone button stands in the test window, and its width.
    const BUTTON: egui::Pos2 = egui::pos2(400.0, 560.0);
    const WIDTH: f32 = 60.0;

    /// The microphone button alone in a window, with two devices to choose.
    #[derive(Default)]
    struct Bench {
        ctx: egui::Context,
        input: String,
        output: String,
        voice_output: String,
        /// Outputs of the last frame.
        changed: bool,
        voice_output_changed: bool,
        listed: bool,
        open_prefs: bool,
        /// The microphone's state, kept from frame to frame.
        on: bool,
        hold: bool,
        held: bool,
        denied: Option<String>,
    }

    impl Bench {
        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let p = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            let devices = ["Device A".to_owned(), "Device B".to_owned()];
            let mut mic = MicButton {
                connected: true,
                on: self.on,
                hold: self.hold,
                denied: self.denied.clone(),
                input_device: self.input.clone(),
                output_device: self.output.clone(),
                voice_output_device: self.voice_output.clone(),
                input_devices: &devices,
                output_devices: &devices,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let slot = egui::Rect::from_min_size(BUTTON, Vec2::new(WIDTH, 22.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(slot), |ui| {
                        mic_button(ui, &p, &icons, ButtonLook::bar(WIDTH), "", &mut mic, false, false);
                    });
                },
            );
            output.textures_delta.clear();
            self.input = mic.input_device.clone();
            self.output = mic.output_device.clone();
            self.voice_output = mic.voice_output_device.clone();
            self.changed = mic.devices_changed;
            self.voice_output_changed = mic.voice_output_changed;
            self.listed = mic.list_devices;
            self.open_prefs = mic.open_prefs;
            self.on = mic.on;
            self.held = mic.held;
            output
        }

        fn click(&mut self, pos: egui::Pos2) {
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
        }

        /// Where `label` is written this frame, from top to bottom.
        fn texts(&mut self, label: &str) -> Vec<egui::Pos2> {
            fn find(shape: &egui::Shape, label: &str, found: &mut Vec<egui::Pos2>) {
                match shape {
                    egui::Shape::Text(text) if text.galley.text() == label => found.push(text.pos + egui::vec2(3.0, 5.0)),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| find(shape, label, found)),
                    _ => {}
                }
            }
            let mut found = Vec::new();
            for shape in &self.frame(vec![]).shapes {
                find(&shape.shape, label, &mut found);
            }
            found.sort_by(|a, b| a.y.total_cmp(&b.y));
            found
        }

        fn panel_shown(&mut self) -> bool {
            !self.texts(aurora_i18n::tr!("ui-bars-sound-and-voice-settings")).is_empty()
        }

        /// The arrow right of the microphone, which opens the panel.
        fn arrow() -> egui::Pos2 {
            BUTTON + egui::vec2(WIDTH / 2.0 + 8.0 + MIC_ARROW / 2.0, 11.0)
        }
    }

    #[test]
    fn a_microphone_the_land_forbids_stays_off_and_keeps_its_options() {
        let centre = BUTTON + egui::vec2(WIDTH / 2.0, 11.0);
        let mut bench = Bench {
            denied: Some(aurora_i18n::tr!("voice-voice-disabled-on-this-parcel").into()),
            ..Default::default()
        };
        // a first frame lays the button out
        bench.frame(vec![]);
        bench.click(centre);
        assert!(!bench.on, "a click does not switch it on");
        bench.hold = true;
        bench.frame(vec![
            egui::Event::PointerMoved(centre),
            egui::Event::PointerButton {
                pos: centre,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ]);
        assert!(!bench.held, "holding it does not talk");
        bench.frame(vec![egui::Event::PointerButton {
            pos: centre,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        bench.click(Bench::arrow());
        assert!(bench.panel_shown(), "its options stay open");

        // allowed again, the same click switches it on
        let mut bench = Bench::default();
        bench.frame(vec![]);
        bench.click(centre);
        assert!(bench.on);
    }

    /// The landmark star alone at `STAR`: a frame with `events`, its
    /// action and its painted texts.
    fn star_frame(
        ctx: &egui::Context,
        found: Option<&crate::ui::landmark_create::ParcelLandmark>,
        events: Vec<egui::Event>,
    ) -> (Option<StarAction>, Vec<(String, egui::Pos2)>) {
        const STAR: egui::Pos2 = egui::pos2(300.0, 20.0);
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut action = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let slot = egui::Rect::from_min_size(STAR, Vec2::new(40.0, 22.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(slot), |ui| {
                    action = landmark_star(ui, &p, &icons, found);
                });
            },
        );
        output.textures_delta.clear();
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos + egui::vec2(3.0, 5.0))),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut found_texts = Vec::new();
        for s in &output.shapes {
            texts(&s.shape, &mut found_texts);
        }
        (action, found_texts)
    }

    fn click_events(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    }

    #[test]
    fn the_outline_star_opens_its_menu_and_the_lit_one_edits_its_landmark() {
        // the glyph's centre: the slot's left plus half a slot, its middle
        use crate::ui::parcel_icons::{SLOT_HEIGHT, SLOT_WIDTH};
        let star = egui::pos2(300.0 + SLOT_WIDTH / 2.0, 20.0 + SLOT_HEIGHT / 2.0);
        let ctx = egui::Context::default();
        let favorites = aurora_i18n::tr!("landmark-star-add-favorites");
        let (_, painted) = star_frame(&ctx, None, vec![]);
        assert!(painted.iter().all(|(t, _)| t != favorites), "menu closed at first");
        let mut acted = Vec::new();
        for pressed in [true, false] {
            acted.push(star_frame(&ctx, None, click_events(star, pressed)).0);
        }
        // a new popup is laid out over two frames
        star_frame(&ctx, None, vec![]);
        let (_, painted) = star_frame(&ctx, None, vec![]);
        let item = painted.iter().find(|(t, _)| t == favorites).map(|(_, pos)| *pos);
        let item = item.expect("the click opens the menu");
        assert!(acted.iter().all(Option::is_none), "opening the menu is no action");
        let mut chosen = None;
        for pressed in [true, false] {
            chosen = chosen.or(star_frame(&ctx, None, click_events(item, pressed)).0);
        }
        assert_eq!(chosen, Some(StarAction::AddFavorite));

        let lit = crate::ui::landmark_create::ParcelLandmark {
            item: uuid::Uuid::from_u128(7),
            name: "Plage".into(),
            favorite: true,
        };
        let ctx = egui::Context::default();
        star_frame(&ctx, Some(&lit), vec![]);
        let mut edit = None;
        for pressed in [true, false] {
            edit = edit.or(star_frame(&ctx, Some(&lit), click_events(star, pressed)).0);
        }
        assert_eq!(edit, Some(StarAction::Edit(lit.item)));
    }

    #[test]
    fn microphone_panel_stays_open_while_its_device_lists_are_used() {
        let default = aurora_i18n::tr!("ui-options-system-default");
        let same_as_audio = aurora_i18n::tr!("ui-options-same-as-audio-output");
        let mut bench = Bench::default();
        bench.frame(vec![]);
        assert!(!bench.panel_shown());
        bench.click(Bench::arrow());
        assert!(bench.listed, "opening the panel reads the devices again");
        assert!(bench.panel_shown());

        // the microphone: its list unfolds over the panel, which stays
        let combos = bench.texts(default);
        assert_eq!(combos.len(), 2, "one combo per device, both on the system's default");
        assert_eq!(bench.texts(same_as_audio).len(), 1, "voice initially follows the audio output");
        bench.click(combos[0]);
        for _ in 0..3 {
            assert!(bench.panel_shown(), "unfolding a device list must not close the panel");
        }
        let entry = *bench.texts("Device B").first().expect("the list of microphones is unfolded");
        bench.click(entry);
        assert!(bench.changed, "choosing a device is reported");
        assert_eq!(bench.input, "Device B");
        for _ in 0..3 {
            assert!(bench.panel_shown(), "the panel stays open once a device is chosen");
        }

        // then the audio output, in the same visit of the panel
        let combos = bench.texts(default);
        assert_eq!(combos.len(), 1, "only the output is still on the system's default");
        assert_eq!(bench.texts(same_as_audio).len(), 1);
        bench.click(combos[0]);
        assert!(bench.panel_shown());
        let entry = *bench.texts("Device A").first().expect("the list of outputs is unfolded");
        bench.click(entry);
        assert!(bench.changed);
        assert_eq!((bench.input.as_str(), bench.output.as_str()), ("Device B", "Device A"));
        for _ in 0..3 {
            assert!(bench.panel_shown());
        }

        // Voice output has its own choice and an explicit follow-main option.
        let combo = bench.texts(same_as_audio)[0];
        bench.click(combo);
        assert!(bench.panel_shown());
        let entry = *bench.texts("Device B").last().expect("the voice output list is unfolded");
        bench.click(entry);
        assert!(bench.changed, "voice output changes are included in the device action");
        assert!(bench.voice_output_changed, "the voice output change is exposed separately");
        assert_eq!(bench.voice_output, "Device B");
        assert!(bench.panel_shown());

        let combo = *bench.texts("Device B").last().expect("the voice output is selected");
        bench.click(combo);
        let follow = *bench.texts(same_as_audio).first().expect("the follow-main option is in the list");
        bench.click(follow);
        assert!(bench.voice_output_changed);
        assert!(bench.voice_output.is_empty(), "empty voice output follows the audio output");

        // a click away from the panel and its button closes it
        bench.click(egui::pos2(50.0, 50.0));
        assert!(!bench.panel_shown());
    }

    #[test]
    fn microphone_panel_closes_on_its_arrow_escape_and_the_settings_button() {
        let mut bench = Bench::default();
        bench.frame(vec![]);
        bench.click(Bench::arrow());
        assert!(bench.panel_shown());
        bench.click(Bench::arrow());
        assert!(!bench.panel_shown(), "the arrow closes the panel it opened");

        // Escape closes an unfolded device list first, then the panel
        bench.click(Bench::arrow());
        assert!(bench.panel_shown());
        let combo = bench.texts(aurora_i18n::tr!("ui-options-system-default"))[0];
        bench.click(combo);
        assert!(!bench.texts("Device B").is_empty(), "the list is unfolded");
        let escape = || {
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        };
        bench.frame(escape());
        assert!(bench.texts("Device B").is_empty(), "Escape folds the list");
        assert!(bench.panel_shown(), "and leaves the panel open");
        bench.frame(escape());
        assert!(!bench.panel_shown(), "Escape closes the panel");

        bench.click(Bench::arrow());
        let settings = bench.texts(aurora_i18n::tr!("ui-bars-sound-and-voice-settings"))[0];
        bench.click(settings);
        assert!(bench.open_prefs, "the button opens the sound preferences");
        assert!(!bench.panel_shown(), "and closes the panel");
    }

    /// Issue #269: the button of a minimized window brings it back instead
    /// of closing it; a window shown closes, a closed one opens.
    #[test]
    fn a_toolbar_button_expands_its_minimized_window() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        for (cmd, id, open) in [
            ("conversations", "conversations", (|p| p.chat) as fn(&Panels) -> bool),
            ("inventory", "inventory", |p| p.inventory),
            ("gestures", "gestures", |p| p.gestures),
            ("people", "people", |p| p.people),
            ("preferences", super::super::options::WINDOW, |p| p.settings),
            ("areasearch", super::super::area_search::WINDOW, |p| p.area_search),
            ("soundexplorer", super::super::sound_explorer::WINDOW, |p| p.sound_explorer),
            ("assetblacklist", super::super::blacklist::WINDOW, |p| p.asset_blacklist),
            ("group_titles", super::super::group_titles::WINDOW, |p| p.group_titles),
            ("wearable_favorites", super::super::appearance::wearable_favorites::WINDOW, |p| {
                p.wearable_favorites
            }),
            ("gridstatus", super::super::grid_status::WINDOW, |p| p.grid_status),
            ("webbrowser", super::super::web_browser::WINDOW, |p| p.web_browser),
            ("avatar", super::super::avatar_welcome::WINDOW, |p| p.avatar_welcome),
            ("destinations", super::super::destinations::WINDOW, |p| p.destinations),
            ("beacons", super::super::beacons::WINDOW, |p| p.beacons),
            ("phototools", super::super::phototools::WINDOW, |p| p.phototools),
            ("quickprefs", super::super::quick_prefs::WINDOW, |p| p.quick_prefs),
            ("director", super::super::director::WINDOW, |p| p.director),
            ("second_camera", super::super::second_camera::WINDOW, |p| p.second_camera),
            ("settings_debug", super::super::debug_settings::WINDOW, |p| p.debug_settings),
            ("statistics", "perf", |p| p.perf),
            ("voice", super::super::voice_controls::WINDOW, |p| p.voice_controls),
            ("omnifilter", super::super::omnifilter::WINDOW, |p| p.omnifilter),
            ("aboutland", super::super::land::window_id(false), |p| p.about_land),
            ("regioninfo", super::super::region::WINDOW, |p| p.region_estate),
            ("myenvironments", "environment_selector", |p| p.environment),
        ] {
            run_command(&ctx, cmd, &mut panels);
            if !open(&panels) {
                run_command(&ctx, cmd, &mut panels);
            }
            assert!(open(&panels), "{cmd} opens");
            super::super::widgets::minimize_floater(&ctx, id);
            run_command(&ctx, cmd, &mut panels);
            assert!(open(&panels), "{cmd}: a minimized window stays open, to expand");
        }
        // shown again (its floater took the request): the button closes it
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(("conversations", "minimized")), false));
        run_command(&ctx, "conversations", &mut panels);
        assert!(!panels.chat);
    }

    #[test]
    fn a_toolbar_button_expands_the_legacy_layout_window() {
        // About Land and Region / Estate draw a floater of their own in
        // the Legacy layout: the button expands that one
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.about_land_classic = true;
        panels.region_estate_classic = true;
        for (cmd, id, open) in [
            (
                "aboutland",
                super::super::land::window_id(true),
                (|p| p.about_land) as fn(&Panels) -> bool,
            ),
            ("regioninfo", super::super::region::CLASSIC_WINDOW, |p| p.region_estate),
        ] {
            run_command(&ctx, cmd, &mut panels);
            assert!(open(&panels), "{cmd} opens");
            super::super::widgets::minimize_floater(&ctx, id);
            run_command(&ctx, cmd, &mut panels);
            assert!(open(&panels), "{cmd}: a minimized window stays open, to expand");
            assert!(super::super::widgets::floater_expand_pending(&ctx, id), "{cmd} expands {id}");
        }
    }

    /// The tray's command tables match the dispatch, behaviorally: every
    /// direct command expands its minimized window again (the expand ask
    /// a toggle leaves), and every dispatched command returns the action
    /// that opens its window. A renamed command, a window moved between
    /// the tables, or a new toggle arm with no table entry fails here
    /// through the real dispatch, not through a scan of this source.
    #[test]
    fn tray_tables_match_the_dispatch() {
        let ctx = egui::Context::default();
        for (command, ids) in super::super::widgets::tray::COMMANDS {
            for id in *ids {
                let mut panels = Panels::from_settings(&crate::settings::Settings::default());
                // the layout variant this id belongs to
                match *id {
                    "texture_library_horizontal" => {
                        panels.texture_library_presentation = super::super::texture_library::Presentation::Horizontal;
                    }
                    "about_land" => panels.about_land_classic = true,
                    "region_estate_classic" => panels.region_estate_classic = true,
                    "avatar_align_mini" => panels.avatar_align_mini = true,
                    _ => {}
                }
                // open and minimized, whatever the flag started as: the
                // first run opens (or expands), the second leaves it open
                // and minimized again for the run under test
                let clear_expand = |ctx: &egui::Context| {
                    ctx.data_mut(|d| {
                        d.remove_temp::<bool>(egui::Id::unique(id).with(super::super::widgets::EXPAND));
                    });
                };
                super::super::widgets::unminimize_quietly(&ctx, id);
                clear_expand(&ctx);
                super::super::widgets::minimize_floater(&ctx, id);
                run_command(&ctx, command, &mut panels);
                clear_expand(&ctx);
                super::super::widgets::minimize_floater(&ctx, id);
                run_command(&ctx, command, &mut panels);
                assert!(
                    super::super::widgets::floater_expand_pending(&ctx, id),
                    "{command} should expand {id} again"
                );
                clear_expand(&ctx);
                super::super::widgets::unminimize_quietly(&ctx, id);
            }
        }
        for (command, _, _) in WINDOW_COMMANDS {
            let mut panels = Panels::from_settings(&crate::settings::Settings::default());
            let action = run_command(&ctx, command, &mut panels);
            let expected: fn(&BarAction) -> bool = match *command {
                "snapshot" => |a| matches!(a, BarAction::PhotoToggle),
                "360capture" => |a| matches!(a, BarAction::Photo360),
                "marketplacelistings" => |a| matches!(a, BarAction::ToggleMarketplaceListings),
                "graphics_preferences" => |a| matches!(a, BarAction::GraphicsPreferences),
                "build" => |a| matches!(a, BarAction::Build(0)),
                "build_edit" => |a| matches!(a, BarAction::BuildButton(1)),
                "build_create" => |a| matches!(a, BarAction::BuildButton(2)),
                "build_land" => |a| matches!(a, BarAction::BuildButton(3)),
                "build_focus" => |a| matches!(a, BarAction::BuildButton(4)),
                "build_grab" => |a| matches!(a, BarAction::BuildButton(5)),
                "edit_particles" => |a| matches!(a, BarAction::EditParticles),
                "ao_mini" => |a| matches!(a, BarAction::ToggleAoMini),
                "move" => |a| {
                    matches!(
                        a,
                        BarAction::Controls {
                            movement: true,
                            toggle: true
                        }
                    )
                },
                "view" => |a| {
                    matches!(
                        a,
                        BarAction::Controls {
                            movement: false,
                            toggle: true
                        }
                    )
                },
                "teleport_history" => |a| matches!(a, BarAction::TeleportHistory),
                "movelock_options" => |a| matches!(a, BarAction::MoveLockOptions),
                "reporter" => |a| matches!(a, BarAction::ToggleReportAbuse),
                "ik_edit" => |a| matches!(a, BarAction::IkEdit),
                "profile" => |a| matches!(a, BarAction::ToggleMyProfile),
                "picks" => |a| matches!(a, BarAction::MyPicks),
                "poser" => |a| matches!(a, BarAction::TogglePoser),
                "buy_currency" => |a| matches!(a, BarAction::BuyCurrency),
                "blender_live" => |a| matches!(a, BarAction::BlenderLive),
                "import_advanced" => |a| matches!(a, BarAction::ImportAdvanced),
                "import_settings" => |a| matches!(a, BarAction::ImportSettings),
                "movement_enhancer" => |a| matches!(a, BarAction::MovementEnhancer),
                other => panic!("{other}: in bars::WINDOW_COMMANDS but untested here"),
            };
            assert!(expected(&action), "{command} dispatched the wrong action");
        }
    }

    /// The other half of the match, inverted: every command in the
    /// catalogue and in the tray tables, run against every candidate
    /// window (the `Panels` toggles, by their field names, plus every id
    /// the tables already list), must expand only windows the tables list
    /// for that command. A new `run_command` arm that toggles a floater
    /// nobody added to `tray::COMMANDS` or `bars::WINDOW_COMMANDS` fails here
    /// instead of silently becoming a tray duplicate beside its button.
    /// A window whose floater id differs from its `Panels` field name
    /// escapes this sweep unless a table already lists it, as the
    /// layout variants do.
    #[test]
    fn every_expanding_command_is_listed_in_the_tray_tables() {
        let ctx = egui::Context::default();
        let settings = crate::settings::Settings::default();
        // the candidate windows: the Panels toggles, by field name
        let mut candidates: Vec<String> = {
            let debug = format!("{:?}", Panels::from_settings(&settings));
            let mut names: Vec<String> = Vec::new();
            for marker in [": true", ": false"] {
                let mut rest = debug.as_str();
                while let Some(at) = rest.find(marker) {
                    let name: String = rest[..at]
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    if !name.is_empty() && !names.contains(&name) {
                        names.push(name);
                    }
                    rest = &rest[at + marker.len()..];
                }
            }
            names
        };
        for (_, ids) in super::super::widgets::tray::COMMANDS {
            for id in *ids {
                if !candidates.iter().any(|c| c == id) {
                    candidates.push((*id).to_string());
                }
            }
        }
        for ids in WINDOW_COMMANDS.iter().filter_map(|(_, _, target)| match target {
            Fixed(ids) => Some(*ids),
            OwnProfile => None,
        }) {
            for id in ids {
                if !candidates.iter().any(|c| c == id) {
                    candidates.push((*id).to_string());
                }
            }
        }
        // every command that could gain an arm: the catalogue's and the
        // tables' own (aliases live only in the tables)
        let mut commands: Vec<&str> = Vec::new();
        for command in super::super::toolbar::COMMANDS {
            if !commands.contains(&command.id) {
                commands.push(command.id);
            }
        }
        for (command, _) in super::super::widgets::tray::COMMANDS {
            if !commands.contains(command) {
                commands.push(command);
            }
        }
        for (command, _, _) in WINDOW_COMMANDS {
            if !commands.contains(command) {
                commands.push(command);
            }
        }
        for command in commands {
            for candidate in &candidates {
                let mut panels = Panels::from_settings(&settings);
                let clear_expand = |ctx: &egui::Context| {
                    ctx.data_mut(|d| {
                        d.remove_temp::<bool>(egui::Id::unique(candidate.as_str()).with(super::super::widgets::EXPAND));
                    });
                };
                super::super::widgets::unminimize_quietly(&ctx, candidate);
                clear_expand(&ctx);
                super::super::widgets::minimize_floater(&ctx, candidate);
                run_command(&ctx, command, &mut panels);
                clear_expand(&ctx);
                super::super::widgets::minimize_floater(&ctx, candidate);
                run_command(&ctx, command, &mut panels);
                if super::super::widgets::floater_expand_pending(&ctx, candidate) {
                    assert!(
                        super::super::widgets::tray::commands_for(candidate).contains(&command),
                        "{command} expands {candidate}, but no tray table lists it: \
                         add it to tray::COMMANDS or bars::WINDOW_COMMANDS"
                    );
                }
                clear_expand(&ctx);
                super::super::widgets::unminimize_quietly(&ctx, candidate);
            }
        }
    }

    #[test]
    fn water_toolbar_buttons_dispatch_mode_toggles_without_opening_the_ao() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.ao = false;
        assert!(matches!(run_command(&ctx, "movement", &mut panels), BarAction::ToggleSwimming));
        assert!(matches!(run_command(&ctx, "water_walk", &mut panels), BarAction::ToggleWaterWalk));
        assert!(!panels.ao);
    }

    #[test]
    fn dual_inventory_toolbar_button_opens_inventory_and_toggles_its_layout() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.inventory = false;
        assert!(!command_active("inventory_dual", &panels, false, false, false));
        assert!(matches!(run_command(&ctx, "inventory_dual", &mut panels), BarAction::None));
        assert!(panels.inventory);
        assert!(panels.inventory_dual);
        assert!(command_active("inventory_dual", &panels, false, false, false));
        run_command(&ctx, "inventory_dual", &mut panels);
        assert!(panels.inventory, "switching back to the single layout keeps the inventory open");
        assert!(!panels.inventory_dual);
    }

    #[test]
    fn avatar_studio_toolbar_toggles_and_lights_without_changing_windows() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let before = (panels.appearance, panels.inventory, panels.snapshot);
        let command = super::super::toolbar::COMMANDS
            .iter()
            .find(|c| c.id == "avatar_studio")
            .expect("configurable command");
        assert!(command.ready);
        assert_eq!(command.key, "avatar-studio-title");
        for active in [true, false] {
            run_command(&ctx, command.id, &mut panels);
            assert_eq!(command_active(command.id, &panels, false, false, false), active);
            assert_eq!((panels.appearance, panels.inventory, panels.snapshot), before);
        }
    }

    #[test]
    fn mini_ao_toolbar_command_is_account_action_and_lights_when_open() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(matches!(run_command(&ctx, "ao_mini", &mut panels), BarAction::ToggleAoMini));
        assert!(!command_active("ao_mini", &panels, false, false, false));
        panels.ao_mini = true;
        assert!(command_active("ao_mini", &panels, false, false, false));
    }

    /// The toolbar's Photo button is left to the app, which toggles the
    /// window of the chosen style (#4625).
    #[test]
    fn snapshot_button_asks_the_app_to_toggle_the_photo_window() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(matches!(run_command(&ctx, "snapshot", &mut panels), BarAction::PhotoToggle));
    }

    #[test]
    fn snapshot_to_disk_saves_without_opening_the_snapshot_window() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.snapshot = false;
        assert!(super::super::toolbar::ready("snapshot_to_disk"));
        assert!(matches!(run_command(&ctx, "snapshot_to_disk", &mut panels), BarAction::PhotoToDisk));
        assert!(!panels.snapshot);
    }

    /// The 360° button opens the photo window in its 360° format and is lit
    /// while it is open in it; it does not toggle a window of its own.
    #[test]
    fn the_360_button_is_the_photo_window_in_360() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(super::super::toolbar::ready("360capture"));
        assert!(matches!(run_command(&ctx, "360capture", &mut panels), BarAction::Photo360));
        assert!(!command_active("360capture", &panels, false, false, false));
        panels.snapshot = true;
        assert!(
            !command_active("360capture", &panels, false, false, false),
            "open in the ordinary format"
        );
        panels.snapshot_pano = true;
        assert!(command_active("360capture", &panels, false, false, false));
        panels.snapshot = false;
        assert!(!command_active("360capture", &panels, false, false, false));
    }

    #[test]
    fn photo_roll_opens_the_quick_view_without_photo_mode() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.snapshot = false;
        assert!(super::super::toolbar::ready("photo_roll"));
        assert!(matches!(run_command(&ctx, "photo_roll", &mut panels), BarAction::PhotoRoll));
        assert!(!panels.snapshot);
    }

    #[test]
    fn statistics_picks_and_chat_bar_toolbar_commands_are_wired() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        for cmd in ["statistics", "picks", "defaultchatbar", "webbrowser"] {
            assert!(super::super::toolbar::ready(cmd), "{cmd}");
        }
        // Statistics is Aurora's Performance window: both buttons light
        panels.perf = false;
        run_command(&ctx, "statistics", &mut panels);
        assert!(panels.perf);
        assert!(command_active("statistics", &panels, false, false, false));
        assert!(command_active("performance", &panels, false, false, false));
        assert!(matches!(run_command(&ctx, "picks", &mut panels), BarAction::MyPicks));
        assert!(matches!(run_command(&ctx, "defaultchatbar", &mut panels), BarAction::ToggleChatBar));
        // ToggleWebBrowser: the window opens, lights the button, closes
        assert!(!command_active("webbrowser", &panels, false, false, false));
        run_command(&ctx, "webbrowser", &mut panels);
        assert!(panels.web_browser);
        assert!(command_active("webbrowser", &panels, false, false, false));
        run_command(&ctx, "webbrowser", &mut panels);
        assert!(!panels.web_browser);
        assert!(super::super::toolbar::ready("RFO"));
        assert!(matches!(run_command(&ctx, "RFO", &mut panels), BarAction::ToggleFriendsOnly));
        // World › Hide name tags' button
        assert!(super::super::toolbar::ready("name_tags"));
        assert!(matches!(run_command(&ctx, "name_tags", &mut panels), BarAction::ToggleNameTags));
        // Show User Interface and Show HUDs' buttons
        assert!(super::super::toolbar::ready("hide_interface") && super::super::toolbar::ready("huds"));
        assert!(matches!(
            run_command(&ctx, "hide_interface", &mut panels),
            BarAction::ToggleInterface
        ));
        assert!(matches!(run_command(&ctx, "huds", &mut panels), BarAction::ToggleHuds));
    }

    #[test]
    fn voice_toolbar_command_toggles_the_voice_controls() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(super::super::toolbar::ready("voice"));
        assert!(!panels.voice_controls);
        assert!(!command_active("voice", &panels, false, false, false));
        assert!(matches!(run_command(&ctx, "voice", &mut panels), BarAction::None));
        assert!(panels.voice_controls);
        assert!(command_active("voice", &panels, false, false, false));
        run_command(&ctx, "voice", &mut panels);
        assert!(!panels.voice_controls);
    }

    /// Issue #2143: these buttons toggle their window (commands.xml), while
    /// the menus' entries still only open it, and they light while it is
    /// open.
    #[test]
    fn window_toolbar_commands_toggle_and_light_while_open() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(matches!(run_command(&ctx, "profile", &mut panels), BarAction::ToggleMyProfile));
        assert!(matches!(run_command(&ctx, "poser", &mut panels), BarAction::TogglePoser));
        assert!(matches!(run_command(&ctx, "reporter", &mut panels), BarAction::ToggleReportAbuse));
        assert!(matches!(
            run_command(&ctx, "marketplacelistings", &mut panels),
            BarAction::ToggleMarketplaceListings
        ));
        assert!(matches!(
            run_command(&ctx, "teleport_history", &mut panels),
            BarAction::TeleportHistory
        ));
        assert!(matches!(run_command(&ctx, "build", &mut panels), BarAction::Build(0)));
        // World › Landmark this place is no toggle there either
        assert!(matches!(run_command(&ctx, "landmark_here", &mut panels), BarAction::CreateLandmark));
        let commands = ["profile", "build", "poser", "reporter", "marketplacelistings", "teleport_history"];
        let none = super::super::toolbar::Shown::default();
        for cmd in commands {
            assert!(super::super::toolbar::ready(cmd), "{cmd}");
            assert_eq!(none.lit(cmd), Some(false), "{cmd}");
        }
        let all = super::super::toolbar::Shown {
            profile: true,
            build: true,
            poser: true,
            report_abuse: true,
            marketplace_listings: true,
            teleport_history: true,
            build_tools: [false, false, true, false, false],
        };
        for cmd in commands {
            assert_eq!(all.lit(cmd), Some(true), "{cmd}");
        }
        // the build window's modes: only the one it shows lights
        for (cmd, lit) in [
            ("build_edit", true),
            ("build_create", false),
            ("build_land", false),
            ("build_focus", false),
            ("build_grab", false),
        ] {
            assert_eq!(none.lit(cmd), Some(false), "{cmd}");
            assert_eq!(all.lit(cmd), Some(lit), "{cmd}");
        }
        assert_eq!(all.lit("landmark_here"), None);
        assert_eq!(all.lit("inventory"), None);
    }

    /// The toolbar's Quick preferences button toggles its window and lights
    /// while it is open.
    #[test]
    fn the_quick_preferences_toolbar_command_toggles_its_window() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(super::super::toolbar::ready("quickprefs"));
        assert!(!command_active("quickprefs", &panels, false, false, false));
        run_command(&ctx, "quickprefs", &mut panels);
        assert!(panels.quick_prefs);
        assert!(command_active("quickprefs", &panels, false, false, false));
        run_command(&ctx, "quickprefs", &mut panels);
        assert!(!panels.quick_prefs);
    }

    /// The toolbar's Phototools button toggles its window and lights while
    /// it is open.
    #[test]
    fn the_phototools_toolbar_command_toggles_its_window() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(super::super::toolbar::ready("phototools"));
        assert!(!command_active("phototools", &panels, false, false, false));
        run_command(&ctx, "phototools", &mut panels);
        assert!(panels.phototools);
        assert!(command_active("phototools", &panels, false, false, false));
        run_command(&ctx, "phototools", &mut panels);
        assert!(!panels.phototools);
    }

    #[test]
    fn resync_toolbar_command_is_available_and_dispatches_the_restart() {
        let ctx = egui::Context::default();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        assert!(super::super::toolbar::ready("resync_animations"));
        assert!(matches!(
            run_command(&ctx, "resync_animations", &mut panels),
            BarAction::ResyncAnimations
        ));
    }

    /// The texts and filled circles a button paints with its unread count.
    fn painted_count(width: f32, unread: usize) -> (Vec<String>, usize) {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), Vec2::new(width, 22.0));
            paint_unread_pill(ui, &p, rect, 16.0, unread);
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        let mut dots = 0;
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                egui::Shape::Circle(_) => dots += 1,
                _ => {}
            }
        }
        (texts, dots)
    }

    /// The Conversations button shows how many messages wait, "99+" beyond
    /// 99; a button too narrow for the number keeps the dot.
    #[test]
    fn the_conversations_button_counts_the_unread_messages() {
        assert_eq!(painted_count(60.0, 3), (vec!["3".to_owned()], 0));
        assert_eq!(painted_count(60.0, 250), (vec!["99+".to_owned()], 0));
        assert_eq!(painted_count(30.0, 250), (vec!["99+".to_owned()], 0));
        assert_eq!(painted_count(14.0, 3), (Vec::new(), 1));
    }
}

#[cfg(test)]
mod import_menu_tests;

#[cfg(test)]
mod customization_tests;

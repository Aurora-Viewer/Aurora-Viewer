// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloatergrouptitles.cpp, newview/fsfloatergrouptitles.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/llfloaterenvironmentadjust.cpp,
//   newview/llfloaterenvironmentadjust.h,
//   newview/llfloaterpreferenceviewadvanced.cpp,
//   newview/llfloaterpreferenceviewadvanced.h
//     Copyright (C) 2011-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! egui user interface.

pub mod about;
pub mod animation_explorer;
pub mod ao;
pub mod appearance;
pub mod area_search;
pub mod audio;
pub mod aurora_bg;
pub mod avatar_align;
pub mod avatar_marks;
pub mod avatar_picker;
pub mod avatar_render_settings;
pub mod avatar_welcome;
pub mod backdrop;
pub mod balance_gains;
pub mod bar_scale;
pub mod bars;
pub mod bidi;
pub mod blacklist;
pub mod board;
pub mod bumps;
pub(crate) mod command_search;
pub mod sound_explorer;
pub mod voice_controls;
// Bug report form (disabled, see main.rs):
// pub mod bug_report;
pub mod beacons;
pub mod beams;
pub mod buy_currency;
pub mod buy_land;
pub mod call_invite;
pub mod camera_position;
pub mod chat;
pub mod chat_bubbles;
pub mod click_away_focus;
pub mod close_key;
pub mod color_picker;
pub mod colors;
pub mod contact_markers;
pub mod contacts;
pub mod context;
pub mod controls;
pub mod conversation_log;
pub mod crosshair;
pub mod debug_overlay;
pub mod debug_settings;
pub mod destinations;
pub mod dev_toolbox;
pub mod director;
pub mod director_capture;
pub mod director_drag;
pub mod director_key_rows;
pub mod director_library;
pub mod director_lights;
pub mod director_look;
pub mod director_output;
pub mod director_ruler;
pub mod display_name;
pub mod emoji;
pub mod env_day_editor;
pub mod env_editor;
pub mod environment;
pub mod exit;
pub mod experience_profile;
pub mod experiences;
pub mod far_regions;
pub mod find_shortcut;
mod floating_text;
pub mod fly_override;
pub mod follow;
pub mod fonts;
#[cfg(test)]
mod frame_output_guard;
pub mod friend_moment;
pub mod gestures;
pub mod gift_moment;
pub(crate) mod give_drop;
pub mod grid_status;
pub mod grids;
pub mod group_profile;
pub mod group_titles;
pub mod hover_height;
pub mod hover_tips;
pub mod hud;
pub mod icons;
pub mod inspect;
pub mod interface;
pub mod inventory;
pub mod keyboard_focus;
pub mod land;
pub mod landmark_create;
pub mod layout;
pub mod link_health;
pub mod loading;
pub mod login;
pub mod lookat_targets;
pub mod looks_editor;
pub mod map_surveys;
pub mod map_tiles;
pub mod marketplace;
pub mod marketplace_listings;
pub mod media;
pub mod media_filter;
pub mod media_pack;
pub mod menu;
pub mod minimap;
pub mod moment;
pub mod money_tracker;
pub mod monitor;
pub mod mouselook_combat;
pub mod movelock;
pub mod movement;
pub mod nameplate;
pub mod nearby_media;
pub mod news;
pub mod notification_center;
pub mod notifications;
pub(crate) mod numeric_drag;
pub mod object_actions;
pub mod object_stage;
pub mod omnifilter;
pub mod options;
pub mod owned_land;
pub mod panorama;
pub mod parcel_icons;
pub mod password_ime;
pub mod pay;
pub mod people;
pub mod perf;
pub mod photo_reel;
pub mod phototools;
pub mod physics;
pub mod place_card;
pub mod place_details;
pub mod places;
pub mod portals;
pub mod pose_stand;
pub mod presence;
pub mod profile;
pub mod quick_prefs;
pub mod region;
pub mod region_message_prompt;
pub mod region_restart;
pub mod region_tracker;
pub mod remote_object;
pub mod report_abuse;
pub(crate) mod resource_drop;
pub mod rlva;
pub mod rlva_selftest;
pub mod script_queue;
pub mod scripts;
pub mod scroll_area;
pub mod search;
pub mod search_words;
pub mod second_camera;
pub mod shader_notice;
pub mod shape;
pub mod sheet;
pub mod signup;
pub mod sim_console;
pub mod skin;
pub mod sky_beacons;
pub mod snap;
pub mod snapshot;
pub mod sound_cues;
pub(crate) mod spelling;
pub mod spinning_cat;
pub mod staff;
pub mod stand_fly;
pub mod stream_title;
pub mod surface_opacity;
pub mod teleport_moment;
pub(crate) mod text_menu;
pub mod texture_library;
pub mod texture_picker;
#[cfg(test)]
mod theme_guard;
pub mod toolbar;
pub mod uninstall;
pub mod update;
pub mod vehicle_hud;
pub mod viewfinder;
pub mod voice_tag;
pub mod wearable;
pub mod weather_window;
pub mod web_browser;
pub mod web_view;
pub mod widgets;

#[cfg(test)]
mod uri_restore_tests;
pub mod world_look;
pub mod worldmap;

/// Which floating panels are open.
#[derive(Debug, Clone)]
pub struct Panels {
    pub chat: bool,
    pub perf: bool,
    /// The Dev Toolbox (Advanced › Dev Toolbox, Ctrl+Alt+D).
    pub debug_settings: bool,
    pub dev_toolbox: bool,
    /// Advanced › Region console (SimConsoleAsync, estate managers).
    pub sim_console: bool,
    /// Group titles (FSFloaterGroupTitles): the toolbar's command and
    /// Contacts › Groups › Titles.
    pub group_titles: bool,
    /// The Favorite Wearables window (`ui/appearance/wearable_favorites.rs`).
    pub wearable_favorites: bool,
    /// The photo window (Firestorm's snapshot floater).
    pub snapshot: bool,
    /// The photo window is in its 360° format (`SnapshotUi::pano`, which the
    /// app copies here for the toolbar's button).
    pub snapshot_pano: bool,
    /// The World filters window (`ui/world_look.rs`).
    pub world_look: bool,
    /// The far terrain's Saved regions window (`ui/far_regions.rs`).
    pub far_regions: bool,
    pub people: bool,
    pub minimap: bool,
    /// World map (Ctrl+M).
    pub world_map: bool,
    pub region_tracker: bool,
    pub beacons: bool,
    pub owned_land: bool,
    pub settings: bool,
    /// Local time of day: 0 shared (region EEP), 1 sunrise, 2 noon, 3 sunset, 4 midnight.
    pub time_of_day: u8,
    /// The environment selector (Firestorm's quick preferences lists).
    pub environment: bool,
    /// "Personal lighting" (LLFloaterEnvironmentAdjust).
    pub personal_lighting: bool,
    pub inventory: bool,
    /// Inventory's dual-panel layout (`InventoryPreferences::dual_panel`,
    /// saved by the app when it changes).
    pub inventory_dual: bool,
    pub texture_library: bool,
    pub texture_library_presentation: texture_library::Presentation,
    pub gestures: bool,
    pub appearance: bool,
    pub avatar_studio: bool,
    pub ao: bool,
    pub ao_mini: bool,
    pub people_tab: u8,
    /// The torn-off Contacts window (ContactsTornOff).
    pub contacts: bool,
    /// "About Land" (navigation bar info icon).
    pub about_land: bool,
    /// "Region / Estate" (World menu, Alt+R).
    pub region_estate: bool,
    /// The layouts of About Land and Region / Estate (kept in the
    /// settings), for their floater ids: a toggle expands the window
    /// drawn, which has an id per layout.
    pub about_land_classic: bool,
    pub region_estate_classic: bool,
    /// "Places" (favorites, landmarks, teleport history, place profiles).
    pub places: bool,
    /// "Search" (Firestorm's legacy search floater, Ctrl+F).
    pub search: bool,
    pub area_search: bool,
    pub sound_explorer: bool,
    /// "Animation explorer" (World menu).
    pub animation_explorer: bool,
    pub avatar_render_settings: bool,
    /// "Asset blacklist" (World menu): the derendered objects and residents.
    pub asset_blacklist: bool,
    /// "Money tracker" (Me menu): the L$ received and paid.
    pub money_tracker: bool,
    /// "Experiences" (Me menu): the agent's experiences by tab.
    pub experiences: bool,
    /// "Bumps, pushes & hits" (Help menu): who bumped, pushed or hit us.
    pub bumps: bool,
    /// "Grid status" (Help menu, toolbar): the grid's incidents.
    pub grid_status: bool,
    /// The Compass (toolbar `avatar_align`, Me › Avatar alignment), in its
    /// compact layout while `avatar_align_mini` (kept in the settings).
    pub avatar_align: bool,
    pub avatar_align_mini: bool,
    /// The built-in web browser (toolbar `webbrowser`).
    pub web_browser: bool,
    /// The Avatar Welcome Pack (toolbar `avatar`, Me › Avatar Welcome Pack…).
    pub avatar_welcome: bool,
    /// The Destination Guide (toolbar `destinations`, World › Destinations).
    pub destinations: bool,
    /// "Phototools" (toolbar `phototools`).
    pub phototools: bool,
    /// "Quick preferences" (toolbar `quickprefs`).
    pub quick_prefs: bool,
    /// The Director (toolbar `director`): its window and its timeline.
    pub director: bool,
    /// The second camera (View › Second camera, toolbar `second_camera`):
    /// our avatar seen by a camera of its own (ui/second_camera.rs).
    pub second_camera: bool,
    /// The window of the studio lights (toolbar `studio_lights`), in the world
    /// or in the Avatar Studio, whichever is on screen; the photo mode has a
    /// page for them.
    pub studio_lights: bool,
    /// "Voice controls" (toolbar): who is in the voice channel and who speaks.
    pub voice_controls: bool,
    /// The pose stand (toolbar `pose_stand`).
    pub pose_stand: bool,
    /// The Omnifilter Rules Editor (Communicate menu, toolbar `omnifilter`).
    pub omnifilter: bool,
    /// The conversation log (toolbar `conversation_log`, Communicate ›
    /// Conversation log…).
    pub conversation_log: bool,
    /// "About Aurora Viewer" (Help menu): the version, the system
    /// information and the licences.
    pub about: bool,
    /// World › Stream title (kept in `audio.stream_title_window`), and its
    /// history.
    pub stream_title: bool,
    pub stream_title_history: bool,
    /// The Controls window on its Camera tab (Firestorm's camera window
    /// with Preferences › Aurora), and on its Movement tab (the movement
    /// window).
    pub camera_controls: bool,
    pub movement_controls: bool,
    /// The camera position window, from the Controls window's Position
    /// button (LLFloaterPreferenceViewAdvanced); not kept across sessions,
    /// like the Legacy Viewer's.
    pub camera_position: bool,
    /// Navigation bar location being edited (text) and "just opened" (select all).
    pub nav_edit: Option<String>,
    pub nav_edit_new: bool,
}

impl Panels {
    /// Leave the scene clear on demo startup, even with a saved layout.
    /// Window gestures need their targets before the first frame. Other
    /// scenarios (People, Conversations, UI…) open their own windows later.
    pub fn prepare_demo(&mut self, snap: bool, minimized: bool, resize: Option<&str>) {
        let target = resize.map(|value| value.split_once(',').map_or("conversations", |(_, window)| window.trim()));
        self.people = snap || target == Some("people");
        self.chat = snap || minimized || target == Some("conversations");
    }

    /// The panels of a new session: those the settings recorded at the last
    /// exit, or, without a settings file, the first-launch layout of
    /// `Settings::default` (the radar, the mini-map and Conversations).
    /// Performance opens only if Preferences ask for it (`show_perf`).
    pub fn from_settings(settings: &crate::settings::Settings) -> Panels {
        Panels {
            chat: settings.show_chat,
            perf: settings.show_perf,
            debug_settings: false,
            camera_position: false,
            dev_toolbox: false,
            sim_console: false,
            group_titles: false,
            wearable_favorites: false,
            snapshot: false,
            snapshot_pano: false,
            world_look: false,
            far_regions: false,
            people: settings.show_people,
            minimap: settings.show_minimap,
            world_map: false,
            region_tracker: false,
            beacons: false,
            owned_land: false,
            settings: false,
            time_of_day: settings.time_of_day,
            environment: false,
            personal_lighting: false,
            inventory: settings.show_inventory,
            inventory_dual: settings.inventory.dual_panel,
            texture_library: false,
            texture_library_presentation: settings.texture_library.presentation,
            gestures: false,
            appearance: settings.show_appearance,
            avatar_studio: false,
            ao: settings.show_ao,
            ao_mini: false,
            people_tab: settings.people_tab.min(1),
            // FSFloaterContacts::onOpen: torn off, Contacts is its own window
            // (ContactsTornOff). Closing that window puts the flag back to
            // false (contacts.rs), so the flag alone says the window was
            // open: keeping it while always starting closed left a torn-off
            // Contacts with no way back to its tab.
            contacts: settings.contacts.window_at_start(),
            about_land: false,
            region_estate: false,
            about_land_classic: settings.classic_about_land,
            region_estate_classic: settings.classic_region_estate,
            places: false,
            search: false,
            area_search: false,
            sound_explorer: false,
            animation_explorer: false,
            avatar_render_settings: false,
            asset_blacklist: false,
            money_tracker: false,
            experiences: false,
            bumps: false,
            grid_status: false,
            avatar_align: false,
            avatar_align_mini: settings.avatar_align_mini,
            web_browser: false,
            avatar_welcome: false,
            destinations: false,
            phototools: false,
            quick_prefs: false,
            director: false,
            second_camera: false,
            studio_lights: false,
            voice_controls: false,
            pose_stand: false,
            omnifilter: false,
            conversation_log: false,
            about: false,
            stream_title: settings.audio.stream_title_window,
            stream_title_history: false,
            camera_controls: settings.show_camera_controls,
            movement_controls: settings.show_movement_controls,
            nav_edit: None,
            nav_edit_new: false,
        }
    }
}

/// Conversations and the mini-map as last seen by `remember`: their
/// "at startup" settings follow a window only when it opens or closes.
#[derive(Clone, Copy, Debug)]
pub struct StartupWindows {
    chat: bool,
    minimap: bool,
}

impl StartupWindows {
    pub fn new(panels: &Panels) -> StartupWindows {
        StartupWindows {
            chat: panels.chat,
            minimap: panels.minimap,
        }
    }

    /// Keeps the window's state at exit, like the save_visibility of
    /// floater_im_container.xml and floater_map.xml, but only when the
    /// window opens or closes: in between, the switches of Preferences ›
    /// Layout › Startup hold (#1320), until the next open or close.
    pub fn remember(&mut self, panels: &Panels, settings: &mut crate::settings::Settings) {
        if panels.chat != self.chat {
            self.chat = panels.chat;
            settings.show_chat = panels.chat;
        }
        if panels.minimap != self.minimap {
            self.minimap = panels.minimap;
            settings.show_minimap = panels.minimap;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Panels;
    use crate::settings::Settings;

    /// Every window a session can start with, by name.
    fn open(panels: &Panels) -> Vec<&'static str> {
        [
            ("chat", panels.chat),
            ("perf", panels.perf),
            ("people", panels.people),
            ("minimap", panels.minimap),
            ("world_map", panels.world_map),
            ("settings", panels.settings),
            ("environment", panels.environment),
            ("personal_lighting", panels.personal_lighting),
            ("inventory", panels.inventory),
            ("appearance", panels.appearance),
            ("ao", panels.ao),
            ("contacts", panels.contacts),
            ("about_land", panels.about_land),
            ("places", panels.places),
            ("search", panels.search),
        ]
        .into_iter()
        .filter_map(|(name, open)| open.then_some(name))
        .collect()
    }

    #[test]
    fn demo_starts_with_people_and_conversations_closed_unless_needed_for_a_gesture() {
        let settings = Settings::default();
        let mut panels = Panels::from_settings(&settings);
        panels.prepare_demo(false, false, None);
        assert_eq!(open(&panels), ["minimap"]);
        panels.prepare_demo(false, true, None);
        assert_eq!(open(&panels), ["chat", "minimap"]);
        panels.prepare_demo(false, false, Some("drag, people"));
        assert_eq!(open(&panels), ["people", "minimap"]);
        panels.prepare_demo(false, false, Some("edge"));
        assert_eq!(open(&panels), ["chat", "minimap"]);
        panels.prepare_demo(true, false, None);
        assert_eq!(open(&panels), ["chat", "people", "minimap"]);
    }

    #[test]
    fn first_launch_opens_the_radar_the_mini_map_and_conversations() {
        let missing_file = Settings::default();
        let empty_file: Settings = serde_json::from_str("{}").expect("blank settings");
        for blank in [missing_file, empty_file] {
            let panels = Panels::from_settings(&blank);
            assert_eq!(open(&panels), ["chat", "people", "minimap"]);
            assert_eq!(panels.people_tab, 0, "the radar is the first tab of People");
            assert!(
                !blank.radar.show_minimap,
                "the mini-map window is open: the radar does not repeat it"
            );
        }
    }

    /// A Contacts torn off at the last exit comes back as its own window: it
    /// is where its tab went, and the settings record it.
    #[test]
    fn a_torn_off_contacts_comes_back_as_its_own_window() {
        let mut settings = Settings::default();
        settings.contacts.torn_off = true;
        let panels = Panels::from_settings(&settings);
        assert!(panels.contacts, "the torn-off Contacts window is open");
        // closed at the last exit, it stays closed, still torn off (#6938)
        let restart = |settings: &Settings| -> Settings {
            let saved = serde_json::to_string(settings).expect("settings");
            serde_json::from_str(&saved).expect("the settings read back")
        };
        settings.contacts.remember_window(false);
        settings = restart(&settings);
        assert!(settings.contacts.torn_off && !Panels::from_settings(&settings).contacts);
        // opened again
        settings.contacts.remember_window(true);
        settings = restart(&settings);
        assert!(settings.contacts.torn_off && Panels::from_settings(&settings).contacts);
        // docked, then detached: nothing is left of an earlier close
        settings.contacts.remember_window(false);
        settings.contacts.torn_off = false;
        settings.contacts.remember_window(false);
        assert!(!settings.contacts.window_closed);
        // a file from before that state: its window opens, as it did
        let old: Settings = serde_json::from_str(r#"{"contacts": {"torn_off": true}}"#).expect("an older file");
        assert!(old.contacts.torn_off && Panels::from_settings(&old).contacts);
        settings.contacts.torn_off = false;
        assert!(!Panels::from_settings(&settings).contacts);
    }

    /// The radar in the top left corner, the mini-map in the top right one
    /// with Performance under it, Conversations in the bottom right one:
    /// inside the work area and apart, each at the same gap from the bars,
    /// the edges and its neighbor, down to a 1280 x 720 window.
    #[test]
    fn the_first_launch_windows_take_their_corners() {
        use super::layout::GAP;
        for (width, height) in [(1280.0, 720.0), (1600.0, 900.0), (1920.0, 1017.0)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let work = super::layout::default_work_area(screen);
            assert!(work.top() > screen.top() && work.bottom() < screen.bottom());
            let radar = egui::Rect::from_min_size(super::people::default_pos(work), super::people::DEFAULT_SIZE);
            let map = super::minimap::default_rect(work);
            let perf = egui::Rect::from_min_size(
                super::perf::default_pos(work, super::perf::COMPACT_W),
                egui::vec2(super::perf::COMPACT_W + super::perf::SIDES, super::perf::COMPACT_H),
            );
            let chat = super::chat::default_rect(work);
            let windows = [("radar", radar), ("map", map), ("perf", perf), ("chat", chat)];
            for (i, (name, rect)) in windows.iter().enumerate() {
                assert!(
                    work.shrink(GAP - 0.01).contains_rect(*rect),
                    "{name} at {width} x {height}: {rect:?}"
                );
                for (other, other_rect) in &windows[i + 1..] {
                    // apart by the gap at least: expanded by half of it, they still miss each other
                    assert!(
                        !rect.expand(GAP / 2.0 - 0.01).intersects(other_rect.expand(GAP / 2.0 - 0.01)),
                        "{name} and {other} at {width} x {height}: {rect:?} {other_rect:?}"
                    );
                }
            }
            // the corners
            assert_eq!(radar.left_top(), work.left_top() + egui::Vec2::splat(GAP));
            assert_eq!(map.right_top(), work.right_top() + egui::vec2(-GAP, GAP));
            assert_eq!(chat.right_bottom(), work.right_bottom() - egui::Vec2::splat(GAP));
            // Performance stands under the mini-map, on its right edge
            assert_eq!(perf.top(), map.bottom() + GAP);
            assert_eq!(perf.right(), map.right());
            assert_eq!(chat.right(), map.right());
        }
        // "Search", closed at first: opened, it stands in the middle,
        // inside the work area, and hides none of these windows entirely
        for (width, height) in [(1280.0, 720.0), (1600.0, 900.0), (1920.0, 1017.0)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let work = super::layout::default_work_area(screen);
            let search = super::search::default_rect(work);
            assert_eq!(search.size(), egui::vec2(900.0, 600.0), "{width} x {height}");
            assert!(work.shrink(GAP - 0.01).contains_rect(search), "{width} x {height}: {search:?}");
            assert!((search.center() - work.center()).length() <= 1.0, "{width} x {height}: {search:?}");
            let perf_pos = super::perf::default_pos(work, super::perf::COMPACT_W);
            let perf = egui::Rect::from_min_size(
                perf_pos,
                egui::vec2(super::perf::COMPACT_W + super::perf::SIDES, super::perf::COMPACT_H),
            );
            let radar = egui::Rect::from_min_size(super::people::default_pos(work), super::people::DEFAULT_SIZE);
            for (name, rect) in [
                ("radar", radar),
                ("map", super::minimap::default_rect(work)),
                ("perf", perf),
                ("chat", super::chat::default_rect(work)),
            ] {
                // a strip wide enough to read and to click stays beside it
                let left = (search.left() - rect.left()).max(0.0);
                let right = (rect.right() - search.right()).max(0.0);
                assert!(left.max(right) >= 160.0, "{name} at {width} x {height}: {rect:?} under {search:?}");
            }
        }
        // Conversations has its whole height where there is room for it
        let large = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1017.0));
        assert_eq!(
            super::chat::default_rect(super::layout::default_work_area(large)).size(),
            egui::vec2(700.0, 440.0)
        );
    }

    #[test]
    fn a_saved_session_reopens_its_own_windows() {
        let saved: Settings = serde_json::from_str(
            r#"{"show_chat":true,"show_perf":true,"show_people":false,"show_minimap":false,
                "show_inventory":true,"people_tab":1,"radar":{"show_minimap":true}}"#,
        )
        .expect("saved settings");
        let panels = Panels::from_settings(&saved);
        assert_eq!(open(&panels), ["chat", "perf", "inventory"]);
        assert_eq!(panels.people_tab, 1);
        assert!(saved.radar.show_minimap);
    }

    /// The Startup switches of Preferences hold while the windows stay as
    /// they are, and a window opened or closed afterwards wins again (#1320).
    #[test]
    fn startup_switches_hold_until_the_window_opens_or_closes() {
        let mut settings = Settings::default();
        let mut panels = Panels::from_settings(&settings);
        let mut seen = super::StartupWindows::new(&panels);
        // both windows open, both switches turned off in Preferences
        settings.show_chat = false;
        settings.show_minimap = false;
        for _ in 0..3 {
            seen.remember(&panels, &mut settings);
        }
        assert!(!settings.show_chat && !settings.show_minimap);
        // turned back on
        settings.show_chat = true;
        seen.remember(&panels, &mut settings);
        assert!(settings.show_chat);
        // the mini-map closed, then reopened: its state is remembered again
        panels.minimap = false;
        seen.remember(&panels, &mut settings);
        assert!(!settings.show_minimap);
        settings.show_minimap = true;
        seen.remember(&panels, &mut settings);
        assert!(settings.show_minimap, "the switch holds while the window stays closed");
        panels.minimap = true;
        panels.chat = false;
        seen.remember(&panels, &mut settings);
        assert!(settings.show_minimap && !settings.show_chat);
    }
}

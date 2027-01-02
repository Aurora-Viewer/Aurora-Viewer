// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/llfloaterpreference.cpp, newview/llfloaterpreference.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/llfloaterpreference.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/skins/default/xui/en/notifications.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences floater: the pages in sections down a sidebar (with the
//! search of every setting and the modified ones at its top), the page's
//! tabs, its settings in two columns, the reset of the page at the bottom.
//! Every setting is a row of `cx::Cx`: one declaration draws it, finds it,
//! marks it when it differs from its default and resets it.

pub mod backup;
pub(crate) mod cx;
pub mod legacy_lists;
mod pages;
/// The rows of the Phototools window, borrowed from the pages.
mod phototools;
/// Aurora's own marked in its gradient, outside Preferences too.
pub(crate) use pages::aurora::{aurora_color, aurora_word};
pub use phototools::{PhotoLayer, PhotoState, Section as PhotoSection};
mod saved_graphics;
mod scale;

pub(crate) use pages::aurora::{Look, set_all as set_look};
pub(crate) use pages::graphics::dlss_update_line;
pub use pages::privacy;
pub(crate) use pages::sound::{ear_choice, noise_choice};
pub(crate) use scale::keyboard as scale_keyboard;

use super::fonts::SystemFont;
use super::icons::Icons;
use super::widgets::{Floater, keycap};
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::widgets::{self, ChoiceList as _};
use aurora_i18n::UiUpper;
use cx::{Counts, Cx, Mode};
use egui::{Rect, RichText, Sense, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};

/// The preferences' window (its layout is saved under this id).
pub const WINDOW: &str = "preferences";
/// Chat's "Away and replies" tab (`pages::tabs`).
pub const AWAY_AND_REPLIES_TAB: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    Binding(crate::keybinds::Action, usize),
}

/// A part of the Sound and voice page another window opens it on (the
/// microphone menu of the bars).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioSection {
    Voice,
    Processing,
    Indicators,
}

#[derive(Clone, Copy)]
enum RowFlash {
    GoTo(egui::Id),
    Link(egui::Id),
}

impl RowFlash {
    fn id(self) -> egui::Id {
        match self {
            Self::GoTo(id) | Self::Link(id) => id,
        }
    }

    fn strength(self, age: f32) -> Option<f32> {
        const PULSE: f32 = 0.65;
        const GAP: f32 = 0.15;
        let fade = match self {
            Self::GoTo(_) if age < 1.8 => 1.0 - age / 1.8,
            Self::Link(_) if age < 3.0 * PULSE + 2.0 * GAP => 1.0 - (age % (PULSE + GAP)) / PULSE,
            _ => return None,
        };
        Some(fade.clamp(0.0, 1.0) * 0.42)
    }
}

/// The pages of the window, in the order of the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Page {
    Aurora,
    #[default]
    Graphics,
    Camera,
    Vr,
    Avatars,
    Build,
    Chat,
    Sound,
    Media,
    Privacy,
    Protections,
    Rlva,
    Layout,
    Appearance,
    Accessibility,
    Confirmations,
    Inventory,
    Controls,
    Gamepad,
    GameControls,
    Shortcuts,
    Commands,
    System,
    Network,
    Fun,
}

impl Page {
    pub const ALL: [Page; 25] = [
        Page::Aurora,
        Page::Graphics,
        Page::Camera,
        Page::Vr,
        Page::Avatars,
        Page::Build,
        Page::Chat,
        Page::Sound,
        Page::Media,
        Page::Privacy,
        Page::Protections,
        Page::Rlva,
        Page::Layout,
        Page::Appearance,
        Page::Accessibility,
        Page::Confirmations,
        Page::Inventory,
        Page::Controls,
        Page::Gamepad,
        Page::GameControls,
        Page::Shortcuts,
        Page::Commands,
        Page::System,
        Page::Network,
        Page::Fun,
    ];

    /// Its name in `AURORA_DEMO_OPTIONS`.
    pub fn key(self) -> &'static str {
        match self {
            Page::Aurora => "aurora",
            Page::Graphics => "graphics",
            Page::Camera => "camera",
            Page::Vr => "vr",
            Page::Avatars => "avatars",
            Page::Build => "build",
            Page::Chat => "chat",
            Page::Sound => "sound",
            Page::Media => "media",
            Page::Privacy => "privacy",
            Page::Protections => "protections",
            Page::Rlva => "rlva",
            Page::Layout => "layout",
            Page::Appearance => "appearance",
            Page::Accessibility => "accessibility",
            Page::Confirmations => "confirmations",
            Page::Inventory => "inventory",
            Page::Controls => "controls",
            Page::Gamepad => "gamepad",
            Page::GameControls => "game-controls",
            Page::Shortcuts => "shortcuts",
            Page::Commands => "commands",
            Page::System => "system",
            Page::Network => "network",
            Page::Fun => "fun",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Page::Aurora => aurora_i18n::tr!("ui-options-aurora"),
            Page::Graphics => aurora_i18n::tr!("ui-options-graphics"),
            Page::Camera => aurora_i18n::tr!("common-camera"),
            Page::Vr => aurora_i18n::tr!("vr-preferences-title"),
            Page::Avatars => aurora_i18n::tr!("ui-options-avatars"),
            Page::Build => aurora_i18n::tr!("common-build"),
            Page::Chat => aurora_i18n::tr!("common-chat"),
            Page::Sound => aurora_i18n::tr!("ui-options-sound-and-voice"),
            Page::Media => aurora_i18n::tr!("ui-options-page-media"),
            Page::Privacy => aurora_i18n::tr!("ui-options-privacy"),
            Page::Protections => aurora_i18n::tr!("ui-options-protections"),
            Page::Rlva => aurora_i18n::tr!("ui-options-rlva"),
            Page::Layout => aurora_i18n::tr!("ui-options-layout"),
            Page::Appearance => aurora_i18n::tr!("ui-options-page-appearance"),
            Page::Accessibility => aurora_i18n::tr!("ui-options-accessibility"),
            Page::Confirmations => aurora_i18n::tr!("ui-options-page-confirmations"),
            Page::Inventory => aurora_i18n::tr!("common-inventory"),
            Page::Controls => aurora_i18n::tr!("ui-options-page-controls"),
            Page::Gamepad => aurora_i18n::tr!("joystick-gamepad"),
            Page::GameControls => aurora_i18n::tr!("game-control-title"),
            Page::Shortcuts => aurora_i18n::tr!("ui-options-shortcuts"),
            Page::Commands => aurora_i18n::tr!("ui-options-commands"),
            Page::System => aurora_i18n::tr!("ui-options-page-system"),
            Page::Network => aurora_i18n::tr!("ui-options-network-and-cache"),
            Page::Fun => aurora_i18n::tr!("ui-options-fun"),
        }
    }

    /// The line under the page's title.
    pub fn about(self) -> &'static str {
        match self {
            Page::Aurora => aurora_i18n::tr!("ui-options-aurora-intro"),
            Page::Graphics => aurora_i18n::tr!("ui-options-about-graphics"),
            Page::Camera => aurora_i18n::tr!("ui-options-about-camera"),
            Page::Vr => aurora_i18n::tr!("vr-preferences-about"),
            Page::Avatars => aurora_i18n::tr!("ui-options-about-avatars"),
            Page::Build => aurora_i18n::tr!("ui-options-about-build-page"),
            Page::Chat => aurora_i18n::tr!("ui-options-about-chat"),
            Page::Sound => aurora_i18n::tr!("ui-options-about-sound"),
            Page::Media => aurora_i18n::tr!("ui-options-about-media"),
            Page::Privacy => aurora_i18n::tr!("ui-options-about-privacy"),
            Page::Protections => aurora_i18n::tr!("ui-options-about-protections"),
            Page::Rlva => aurora_i18n::tr!("ui-options-about-rlva"),
            Page::Layout => aurora_i18n::tr!("ui-options-about-layout"),
            Page::Appearance => aurora_i18n::tr!("ui-options-about-appearance"),
            Page::Accessibility => aurora_i18n::tr!("ui-options-about-accessibility"),
            Page::Confirmations => aurora_i18n::tr!("ui-options-about-confirmations"),
            Page::Inventory => aurora_i18n::tr!("ui-options-about-inventory"),
            Page::Controls => aurora_i18n::tr!("ui-options-about-controls"),
            Page::Gamepad => aurora_i18n::tr!("ui-options-about-gamepad"),
            Page::GameControls => aurora_i18n::tr!("game-control-about"),
            Page::Shortcuts => aurora_i18n::tr!("ui-options-click-a-shortcut-then-press-the-desired-key-or"),
            Page::Commands => aurora_i18n::tr!("ui-options-about-commands"),
            Page::System => aurora_i18n::tr!("ui-options-about-system"),
            Page::Network => aurora_i18n::tr!("ui-options-about-network"),
            Page::Fun => aurora_i18n::tr!("ui-options-about-fun"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Aurora => "sparkles-filled",
            Page::Graphics => "device-desktop-filled",
            Page::Camera => "camera-filled",
            Page::Vr => "device-vision-pro-filled",
            Page::Avatars => "user-filled",
            // the build tools' icon (Command_Build_Icon)
            Page::Build => "box",
            Page::Chat => "messages-filled",
            Page::Sound => "headset-filled",
            Page::Media => "player-play-filled",
            Page::Privacy => "lock-filled",
            Page::Protections => "shield-filled",
            Page::Rlva => "lock-square-rounded-filled",
            Page::Layout => "layout-filled",
            Page::Appearance => "palette-filled",
            Page::Accessibility => "accessible-filled",
            Page::Confirmations => "circle-check-filled",
            Page::Inventory => "box",
            Page::Controls => "mouse-filled",
            Page::Gamepad => "device-gamepad-filled",
            // (the gamepad's icon is the Gamepad page's; this one sends to
            // scripts and maps actions)
            Page::GameControls => "device-gamepad-2-filled",
            Page::Shortcuts => "keyboard-filled",
            Page::Commands => "square-rounded-chevron-right-filled",
            Page::System => "world-filled",
            Page::Network => "cloud-data-connection-filled",
            Page::Fun => "confetti-filled",
        }
    }

    /// A page whose whole feature is still experimental: its sidebar entry
    /// carries the experimental mark, and the page opens on a notice.
    pub fn experimental(self) -> bool {
        matches!(self, Page::Rlva)
    }

    /// The title of the sidebar section the page opens (the first page of
    /// each section; Aurora sits above them).
    fn section(self) -> Option<&'static str> {
        match self {
            Page::Graphics => Some(aurora_i18n::tr!("ui-options-section-world")),
            Page::Chat => Some(aurora_i18n::tr!("ui-options-section-communication")),
            Page::Layout => Some(aurora_i18n::tr!("common-interface")),
            Page::Controls => Some(aurora_i18n::tr!("ui-options-controls")),
            Page::System => Some(aurora_i18n::tr!("ui-options-section-system")),
            Page::Fun => Some(aurora_i18n::tr!("ui-options-section-extras")),
            _ => None,
        }
    }

    /// The page's tabs (one: no tab strip).
    pub fn tabs(self) -> Vec<&'static str> {
        pages::tabs(self)
    }

    /// A page by its demo name, or by its number in the window before the
    /// pages were reorganized (the docs' `AURORA_DEMO_OPTIONS=0:tonemap`).
    pub fn parse(text: &str) -> Option<(Page, usize)> {
        if let Some(page) = Page::ALL.iter().find(|p| p.key() == text) {
            return Some((*page, 0));
        }
        Some(match text.parse::<usize>().ok()? {
            0 => (Page::Graphics, 0),
            1 => (Page::Layout, 0),
            2 => (Page::Appearance, 0),
            3 => (Page::Chat, 0),
            4 => (Page::Controls, 0),
            5 => (Page::Appearance, 1),
            6 => (Page::Network, 0),
            7 => (Page::Sound, 0),
            8 => (Page::Shortcuts, 0),
            10 => (Page::Camera, 0),
            11 => (Page::Commands, 0),
            12 => (Page::Privacy, 0),
            13 => (Page::Aurora, 0),
            14 => (Page::Accessibility, 0),
            15 => (Page::Protections, 0),
            _ => return None,
        })
    }
}

/// `AURORA_DEMO_OPTIONS=<page>[/<tab>][:<what>]`: the page by its name
/// (`graphics`, `chat`…) or its number before the reorganisation, then a
/// search (`search=<text>`), the modified settings (`modified`), the reset
/// of the page and its undo (`reset`), or one of the rows the docs' former
/// filters scrolled to (`tonemap`, `keywords`, `voice`…).
pub fn demo(st: &mut OptionsUi, value: &str) {
    use aurora_i18n::tr;
    let (place, what) = value.split_once(':').unwrap_or((value, ""));
    let (name, tab) = place.split_once('/').unwrap_or((place, ""));
    let Some((page, first)) = Page::parse(name) else {
        return;
    };
    st.open(page, tab.parse().unwrap_or(first));
    let row = |page, tab, label| Some((page, tab, label));
    st.reveal = match what {
        "tonemap" => row(Page::Graphics, 4, tr!("ui-options-tone-mapping")),
        "occlusion" => row(Page::Graphics, 1, tr!("ui-options-screen-indirect-light")),
        "ray-tracing" => row(Page::Graphics, 7, tr!("ui-options-ray-traced-shadows")),
        "bloom" => row(Page::Graphics, 1, tr!("ui-options-bloom")),
        "reflex" => row(Page::Graphics, 4, tr!("ui-options-dlss-reflex")),
        "dlss-fg-frames" => row(Page::Graphics, 4, tr!("ui-options-dlss-fg-frames")),
        "metalfx-reactive" => row(Page::Graphics, 4, tr!("ui-options-metalfx-reactive")),
        "metalfx-fg" => row(Page::Graphics, 4, tr!("ui-options-metalfx-fg")),
        // the software renderer's note above the choice (#3740)
        "graphics-card" => row(Page::Graphics, 5, tr!("ui-options-graphics-card-choice")),
        // power saving's two limits and the rate held (power_saving.rs)
        "power-saving" => row(Page::Graphics, 5, tr!("ui-options-heat-limit")),
        "name-tags" => row(Page::Avatars, 0, tr!("ui-options-show-own-tag")),
        "group-titles" => row(Page::Avatars, 1, tr!("ui-options-group-titles")),
        "plates" => row(Page::Avatars, 0, tr!("ui-options-plate-click")),
        "title-bars" => row(Page::Layout, 0, tr!("ui-options-title-bars-sample")),
        "attention" => row(Page::Chat, 1, tr!("ui-options-flash-on-message")),
        "tip-toast" | "tip-toast-legacy" => row(Page::Chat, 1, tr!("ui-options-toast-friends-seconds")),
        "keywords" => row(Page::Chat, 2, tr!("ui-options-keywords-on")),
        "spelling" => row(Page::Chat, 6, tr!("ui-options-spelling-on")),
        "auto-replace" => row(Page::Chat, 6, tr!("ui-options-auto-replace-on")),
        "gifs" => row(Page::Chat, 0, tr!("ui-options-gifs-show")),
        // the conversation options (AURORA_DEMO_CONV_OPTIONS)
        "conversation-options" => row(Page::Chat, 0, tr!("ui-options-im-tab-order")),
        "history-fade" => row(Page::Chat, 3, tr!("ui-options-history-fade")),
        // how the Conversations list marks an unread one (AURORA_DEMO_UNREAD_MARK)
        "unread-mark" => row(Page::Chat, 0, tr!("ui-options-unread-mark")),
        "script-errors" => row(Page::Chat, 0, tr!("ui-options-script-errors-in-chat")),
        "crosshair" => row(Page::Camera, 2, tr!("ui-options-crosshair-image")),
        "joystick-zoom" => row(Page::Controls, 1, tr!("joystick-zoom-mode")),
        "recent" | "recent-period" => row(Page::Inventory, 0, tr!("ui-inventory-recent-period")),
        "auto-accept" => row(Page::Inventory, 0, tr!("received-auto-accept")),
        "animations" | "animations-sync" => row(Page::Aurora, 2, tr!("ui-options-aurora-animation-clock")),
        "remove-aurora" => row(Page::System, 0, tr!("ui-options-remove-aurora")),
        "alerts" => row(Page::Confirmations, 0, tr!("ui-options-driver-warning")),
        "proxy" => row(Page::Network, 0, tr!("ui-options-proxy-direct-voice")),
        _ => None,
    };
    let audio = match what {
        "voice" => Some(AudioSection::Voice),
        "processing" => Some(AudioSection::Processing),
        "indicators" => Some(AudioSection::Indicators),
        _ => None,
    };
    if what == "auto-accept" || what == "proxy" {
        st.demo_open_cogs = true;
    }
    if let Some(section) = audio {
        st.open_audio(section);
    } else if what == "reset" {
        st.demo_reset = true;
    } else if what == "reset-ask" {
        st.confirm_reset = Some(ResetAsk::Page(page));
    } else if what == "reset-all-ask" {
        st.confirm_reset = Some(ResetAsk::All);
    } else if what == "reset-windows-ask" {
        st.confirm_reset = Some(ResetAsk::Windows);
    } else if what == "modified" || what == "modified-ask" {
        st.modified_view = true;
        if what == "modified-ask" {
            st.confirm_reset = Some(ResetAsk::Modified);
        }
    } else if what == "cogs" {
        st.demo_open_cogs = true;
    } else if what == "system-fonts" || what == "system-fonts-scroll" {
        st.demo_font_list = Some(what == "system-fonts-scroll");
    } else if let Some(query) = what.strip_prefix("search=") {
        st.query = query.to_owned();
    } else if page == Page::Shortcuts && !what.is_empty() && what != "altgr" && st.reveal.is_none() {
        // the shortcut page's former filter: the window's search now
        st.query = what.to_owned();
    }
}

/// A reset waiting for its undo to go away before it is announced.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Done {
    /// The settings of a page (the app says so in the chat).
    Page(Page),
    /// The settings that differed from their defaults.
    Modified,
    /// Every setting (the app also forgets the windows' layout).
    All,
    /// The windows' places and sizes (done at once, by the app).
    Windows,
}

/// A reset asked by a button, waiting for its "Reset" in a dialog. `Undo`
/// still follows it: the dialog is for a slip of the mouse, the undo for a
/// change of mind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ResetAsk {
    Page(Page),
    Modified,
    All,
    Windows,
}

/// What "Undo" puts back.
enum Before {
    Settings(Box<Settings>),
    /// The windows' layout, as `ui_layout.ron` holds it.
    Windows(String),
}

/// What came before a reset, while "Undo" shows.
struct Undo {
    before: Before,
    text: String,
    shown: f64,
    done: Done,
}

/// How long "Undo" stays after a reset.
const UNDO_SECONDS: f64 = 8.0;

/// A Legacy Viewer's folder picked for the transcripts, waiting for the
/// user's yes to share it (Preferences › Chat › History).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareOffer {
    /// The folder of the Legacy Viewer's accounts (what is saved as the
    /// transcripts' folder).
    pub root: std::path::PathBuf,
    /// The account's folder in it.
    pub folder: String,
    /// The transcripts already in it.
    pub count: usize,
}

#[derive(Default)]
pub struct OptionsUi {
    saved_graphics: saved_graphics::Editor,
    pub current_parcel: Option<crate::world::parcel_visibility::Entry>,
    pub selected_parcel: Option<crate::world::parcel_visibility::Entry>,
    pub rlva_tools: super::rlva::Tools,
    pub rlva_restrictions: Vec<(uuid::Uuid, String)>,
    /// RLVa's switch differs from what runs and waits for the next start
    /// (world/rlva/switch.rs): its row says so.
    pub rlva_waits: bool,
    pub rlva_camera_preset_locked: bool,
    pub rlva_camera_fov_locked: bool,
    /// RLVa `@sendim`: the Do Not Disturb response is an IM, its field greyed.
    pub rlva_sendim_locked: bool,
    pub joystick: crate::joystick::Snapshot,
    /// Game Controls: the controllers and the data sent (set by the app).
    pub game_control: crate::game_control::View,
    /// The mode whose mappings are edited (None: the live one).
    game_control_mode: Option<crate::game_control::Mode>,
    /// A binding waiting for the controller's next input (the app stops
    /// sending and driving meanwhile).
    pub game_control_capture: Option<pages::game_controls::Capture>,
    /// The device of the two device tabs.
    game_control_device: String,
    game_control_show_all: bool,
    /// Auto calibrate under way (sampled by the app).
    pub game_control_calibration: Option<pages::game_controls::Calibration>,
    pub vr_default_resolution: Option<[u32; 2]>,
    pub flycam_active: bool,
    pub anti_spam_blocks: Vec<(crate::world::anti_spam::Queue, uuid::Uuid, String)>,
    pub anti_spam_version: u64,
    /// The environments saved for parcels on this grid (set by the app from
    /// the account's file): names only, never an asset id.
    pub parcel_environments: Vec<crate::world::parcel_env::Row>,
    /// "Remove every environment saved for a parcel?" confirmation open.
    confirm_remove_parcel_environments: bool,
    /// The page shown and its tab.
    pub page: Page,
    pub tab: usize,
    /// The search of the sidebar, and the view of the modified settings.
    pub query: String,
    was_open: bool,
    focus_search: bool,
    /// The focus `focus_search` asks for also selects the whole search: a
    /// search link put a new one there.
    select_search: bool,
    pub modified_view: bool,
    /// Measured each frame (`Cx`): each row's control size and available
    /// width, the number of rows behind each cog and whether its row is off,
    /// the cogs open, and the sidebar counts.
    control_sizes: HashMap<egui::Id, (f32, Vec2)>,
    subs: HashMap<egui::Id, (usize, bool)>,
    open_subs: HashSet<egui::Id>,
    counts: Counts,
    /// When `counts` and `subs` were last taken and the search they were
    /// for, and whether an input or a change since asks for them again
    /// (`count_due`).
    counted: Option<(f64, String)>,
    /// What the search under way says of each row (`Cx::hit`).
    answers: cx::Answers,
    /// The next page of the round that counts one page at a time
    /// (`Counting::Next`), an index of `Page::ALL`.
    count_next: usize,
    /// The frame that opened the window (`cumulative_frame_nr`): all its
    /// passes are the opening's.
    opened_frame: Option<u64>,
    count_stale: bool,
    /// "Go to" (search, crumbs, links): the page, its tab, the row to light.
    go_to: Option<(Page, usize, Option<RowFlash>)>,
    /// A received preferences link, resolved against the real rows in the count pass.
    pending_setting: Option<String>,
    /// The game-control mode a link replaced, put back if the link finds no
    /// row.
    link_restore: Option<Option<crate::game_control::Mode>>,
    /// The label of the row a link found (the tests check the very row).
    #[cfg(test)]
    link_row: Option<String>,
    /// The label of the row last lit by a link or "Go to" (the tests check
    /// the very row receives it).
    #[cfg(test)]
    flashed_row: Option<String>,
    /// The cogs to open with a row taken from the search or a link: its own
    /// and every cog around it.
    open_parent: Vec<egui::Id>,
    /// The row lit after "Go to" (since when), and the scroll to it pending.
    flash: Option<(RowFlash, f64)>,
    flash_scroll: bool,
    /// A row to light by its label once its page is shown (demo, the other
    /// windows' "Preferences…").
    pub reveal: Option<(Page, usize, &'static str)>,
    /// The defaults the rows compare with.
    defaults: Option<Box<Settings>>,
    /// What the rows the command palette drew ask of the app: the next
    /// result of `show` starts from it.
    from_palette: Option<Box<OptionsResult>>,
    /// What a click on a row that is only a button does (`cx::Cx::press`).
    press: cx::Press,
    /// The row of the palette's last question, and what it was about
    /// (`cx::Cx::about`).
    asked_about: Option<(egui::Id, cx::About)>,
    /// Set in a test, no such button acts: the names of those pressed.
    #[cfg(test)]
    pub(crate) stand_in: Option<Vec<String>>,
    undo: Option<Undo>,
    /// Reset the page shown at the next frame (`AURORA_DEMO_OPTIONS=…:reset`).
    pub demo_reset: bool,
    /// Open every cog once counted (`AURORA_DEMO_OPTIONS=…:cogs`, captures).
    pub demo_open_cogs: bool,
    /// Keep the system font list open, scrolling it when true
    /// (`AURORA_DEMO_OPTIONS=appearance:system-fonts`, `…:system-fonts-scroll`).
    pub demo_font_list: Option<bool>,
    interface_scale: scale::ScaleSlider,
    bar_scale: scale::ScaleSlider,
    text_scale: scale::ScaleSlider,
    /// The account's content ceiling and the rating it wants, while logged
    /// in (set by the app).
    pub maturity: Option<aurora_net::search::AgentAccess>,
    /// Nobody is logged in (set by the app).
    pub logged_out: bool,
    /// The account settings the grid keeps (Privacy), while logged in (set
    /// by the app).
    pub account: Option<privacy::Account>,
    /// The session's "Show my favorite landmarks at login", while logged in
    /// with an account the login screen remembers (set by the app).
    pub login_favorites: Option<bool>,
    /// The account's "Show Friends Only", while logged in (set by the app).
    pub friends_only: Option<bool>,
    /// The account's "Keep Show Friends Only after teleporting", while
    /// logged in (set by the app).
    pub friends_only_keep: Option<bool>,
    /// The width reserved for a number box, measured once per frame
    /// (`Cx::new`): the frame, the font, the button padding, the width.
    number_width: Option<(u64, egui::FontId, f32, f32)>,
    system_fonts: Option<Vec<SystemFont>>,
    font_filter: String,
    /// Disk cache usage (bytes) and whether a clear is running; set by the app.
    pub cache_usage: u64,
    pub cache_clearing: bool,
    /// Detected dedicated/shared heaps (MB) and integrated GPU; set by the app.
    pub vram: (Option<u64>, Option<u64>, bool),
    /// The GPUs that can draw the viewer, the one in use, and why the
    /// dedicated one may not be drawing; set by the app as soon as the
    /// renderer is created, so the login screen has them too (#894). The
    /// choice applies at the next start.
    pub gpus: Vec<String>,
    pub gpu_in_use: String,
    pub gpu_notice: Option<aurora_render::adapter_choice::Notice>,
    /// A software renderer draws (#3740): said in place of `gpu_notice`.
    pub gpu_software: Option<aurora_render::adapter_choice::Software>,
    /// Whether the GPU device ray-traces; set by the app with the GPUs.
    pub ray_tracing: aurora_render::RayTracingSupport,
    /// It is put aside while the video memory is full
    /// (`RenderStats::ray_tracing_aside`), set by the app at each frame.
    pub ray_tracing_aside: bool,
    /// Until when one more GPU loss closes the viewer, after a recovery on
    /// the safe graphics (app/gpu_recovery.rs `close_risk_until`): raising
    /// the graphics level asks first (#6169).
    pub gpu_close_risk_until: Option<std::time::Instant>,
    /// Whether DLSS can draw, and the folder it looks in for the user's
    /// files; set by the app with the GPUs.
    pub dlss: aurora_render::DlssSupport,
    pub dlss_folder: Option<String>,
    /// Whether Apple MetalFX can draw (a Mac); set by the app with the GPUs.
    pub metalfx: aurora_render::MetalFxSupport,
    /// Whether Apple MetalFX can interpolate frames (a Mac with macOS 26 or
    /// later); set by the app with the GPUs.
    pub metalfx_fg: aurora_render::MetalFxSupport,
    /// Whether direct presentation is offered on this card; set by the app
    /// with the GPUs.
    pub direct_present: bool,
    /// The rate the system reports for the window's screen (Hz), None while
    /// it gives none; set by the app each frame.
    pub screen_hz: Option<f32>,
    /// The frame rate power saving holds now (Low Power Mode, a hot
    /// computer), while it lowers it; set by the app each frame.
    pub power_limit: Option<crate::power_saving::Limit>,
    /// NVIDIA DLSS installed from Preferences (dlss_install).
    #[cfg(any(windows, target_os = "linux"))]
    pub dlss_install: crate::dlss_install::Installer,
    /// The sky in use is tone mapped (not classic); set by the app each
    /// frame: the tone mapper choice is greyed otherwise.
    pub sky_tone_mapped: bool,
    /// Audio devices (set by the app) and microphone level (0..1).
    pub output_devices: Vec<String>,
    pub input_devices: Vec<String>,
    /// The device lists are being read again (set by the app).
    pub devices_listing: bool,
    pub mic_level: f32,
    /// Media plugins folder found (empty: none) and plugins running.
    pub media_plugins: String,
    pub media_running: usize,
    /// Aurora's media plugins pack (set by the app), and its "Download" or
    /// "Retry" button (cleared by the app).
    pub media_pack: crate::media::pack::PackState,
    pub media_pack_download: bool,
    /// The account's media filter list while logged in (set by the app when
    /// it changes); the changes made here, applied by the app; the site
    /// being typed.
    pub media_filter: Option<Vec<crate::media::filter::Rule>>,
    pub media_filter_edits: Vec<crate::media::filter::Edit>,
    media_filter_typed: String,
    /// The site being typed in Preferences › Protections › Trusted sites.
    trusted_site_typed: String,
    /// The site being typed in Preferences › Chat › Picture sites.
    picture_site_typed: String,
    /// Preferences › Chat › Spelling: the auto-replace list shown, the
    /// keyword being typed, the file dialogs.
    spelling_page: pages::spelling::SpellingPage,
    /// Preferences › Camera › Mouselook: the crosshair's picture being
    /// chosen in the file dialog.
    crosshair_dialog: Option<std::sync::mpsc::Receiver<std::path::PathBuf>>,
    /// Shortcut or gesture waiting for its next input, captured by the app.
    pub capture: Option<Capture>,
    joystick_capture: Option<pages::joystick::JoystickCapture>,
    capture_modifier: Option<winit::keyboard::KeyCode>,
    clear: Option<(crate::keybinds::Action, usize)>,
    /// Sound assets being typed (Legacy name -> text).
    ui_sound_text: HashMap<&'static str, String>,
    /// The keyword alerts' sound asset being typed, and the asset it was
    /// started from.
    keyword_sound_text: Option<(uuid::Uuid, String)>,
    /// Folder of the conversation transcripts of the account logged in
    /// (set by the app; none on the login screen).
    pub chat_log_dir: Option<std::path::PathBuf>,
    /// What the last folder pick, move or erasing of the transcripts did
    /// (set by the app).
    pub chat_log_status: String,
    /// True when `chat_log_status` is a refusal, busy notice or error that
    /// should stand out as a warning callout.
    pub chat_log_status_warn: bool,
    /// The transcripts are in a folder the user chose (set by the app).
    pub chat_log_custom: bool,
    /// The transcripts are in the Legacy layout, shared with the Legacy
    /// Viewer: no import nor erasing (set by the app).
    pub chat_log_shared: bool,
    /// When a chosen folder belonged to another account and its parent root
    /// holds a matching subfolder `(viewer_root, folder_name)` for this
    /// account, offer switching to it.
    pub chat_log_switch_offer: Option<(std::path::PathBuf, String)>,
    /// A Legacy Viewer's folder was picked: whether to share it, asked with
    /// Share and Cancel until answered (set by the app).
    pub chat_log_share_offer: Option<ShareOffer>,
    /// "Erase this account’s history?" confirmation open.
    confirm_erase_logs: bool,
    /// A new cache folder was chosen: the notice that the cache moves at
    /// the next start, with that folder, until its OK (set by the app and
    /// by the Default folder button).
    pub cache_move_notice: Option<std::path::PathBuf>,
    /// Preferences › Network › Proxy: the credentials being typed and the
    /// direct voice confirmation.
    proxy: pages::proxy::ProxyPage,
    /// Entries of the conversation log of the account logged in.
    pub conversation_log_entries: usize,
    confirm_clear_conversation_log: bool,
    /// "Reset …?" confirmation open, then the reset it said yes to, done by
    /// the next pass of the window's body.
    confirm_reset: Option<ResetAsk>,
    reset_confirmed: Option<ResetAsk>,
    /// The import of a Legacy Viewer's chat history (set by the app).
    pub chat_import: ChatImportUi,
    /// The import of a Legacy Viewer's lists (set by the app).
    pub legacy_lists: legacy_lists::State,
    /// What the last one did.
    pub legacy_lists_status: String,
    /// An account is logged in: its lists can be imported (set by the app).
    pub legacy_lists_ready: bool,
    /// Files done and files to do of the import under way (set by the app).
    pub chat_log_importing: Option<(usize, usize)>,
    pub restart_voice: bool,
    /// A settings backup read, waiting for the confirmation of its restore
    /// (set by the app), and what the last backup and restore did.
    pub restore: Option<backup::Pending>,
    pub backup_status: String,
    pub restore_status: String,
}

impl OptionsUi {
    /// What the app tells Preferences about the world, for a second window
    /// of borrowed rows (Phototools has its own `OptionsUi`, so that the
    /// two windows never share the sizes the rows measured): the fields the
    /// rows of the pages it borrows from read.
    pub fn share_from(&mut self, from: &OptionsUi) {
        self.rlva_camera_preset_locked = from.rlva_camera_preset_locked;
        self.rlva_camera_fov_locked = from.rlva_camera_fov_locked;
        self.sky_tone_mapped = from.sky_tone_mapped;
        self.vram = from.vram;
        if self.gpu_in_use != from.gpu_in_use || self.gpus != from.gpus {
            self.gpu_in_use.clone_from(&from.gpu_in_use);
            self.gpus.clone_from(&from.gpus);
        }
        self.gpu_notice = from.gpu_notice;
        if self.gpu_software != from.gpu_software {
            self.gpu_software.clone_from(&from.gpu_software);
        }
        // Phototools borrows the anti-aliasing rows: DLSS as Preferences has it
        self.dlss = from.dlss;
        self.dlss_folder.clone_from(&from.dlss_folder);
        self.metalfx = from.metalfx;
        self.metalfx_fg = from.metalfx_fg;
    }

    pub fn set_chat_log_status(&mut self, text: impl Into<String>, warn: bool) {
        self.chat_log_status = text.into();
        self.chat_log_status_warn = warn;
    }

    pub fn clear_chat_log_status(&mut self) {
        self.chat_log_status.clear();
        self.chat_log_status_warn = false;
    }

    pub fn joystick_capturing(&self) -> bool {
        self.joystick_capture.is_some()
    }

    pub fn cancel_capture(&mut self) {
        self.capture = None;
        self.capture_modifier = None;
        self.joystick_capture = None;
    }

    pub fn cancel_joystick_capture(&mut self) {
        self.joystick_capture = None;
    }

    pub fn prepare_scale_input(&mut self, input: &egui::RawInput, pixels_per_point: f32, numeric_captured: bool) {
        self.interface_scale.prepare_input(input, pixels_per_point, numeric_captured);
        self.bar_scale.prepare_input(input, pixels_per_point, numeric_captured);
        self.text_scale.prepare_input(input, pixels_per_point, numeric_captured);
    }

    /// A HUD modifier on its own is captured on release, leaving time to
    /// press a second key for combinations such as Ctrl+B.
    pub fn capture_key(&mut self, code: winit::keyboard::KeyCode, pressed: bool, repeat: bool) -> Option<Option<crate::keybinds::Input>> {
        use crate::keybinds::{Action, Input};
        use winit::keyboard::KeyCode;
        let capture = self.capture?;
        if repeat {
            return None;
        }
        if pressed && code == KeyCode::Escape {
            return Some(None);
        }
        if Input::is_modifier(code) {
            if matches!(capture, Capture::Binding(Action::HudDrag, _)) {
                if pressed {
                    self.capture_modifier = Some(code);
                } else if self.capture_modifier == Some(code) {
                    return Some(Some(Input::key(code)));
                }
            }
            return None;
        }
        pressed.then(|| Some(Input::key(code)))
    }

    pub fn take_capture(&mut self) -> Option<Capture> {
        self.capture_modifier = None;
        self.capture.take()
    }

    /// Opens a page on one of its tabs. A link not opened yet is dropped
    /// (with the game-control mode it showed): the page asked for wins over
    /// it.
    pub fn open(&mut self, page: Page, tab: usize) {
        self.drop_link();
        self.show(page, tab);
    }

    /// Opens a page on one of its tabs, a pending link kept: the link's own
    /// destination and the page of a revealed row.
    fn show(&mut self, page: Page, tab: usize) {
        self.page = page;
        self.tab = tab;
        self.query.clear();
        self.modified_view = false;
        self.cancel_capture();
    }

    /// Opens the page of a row the command palette found, the row lit and
    /// the cogs it is behind open.
    pub(crate) fn open_row(&mut self, row: &cx::SettingRow) {
        self.open(row.page, row.tab);
        // the page of a game-control mode shows that mode's rows alone
        // (`open_setting`); chosen here by the resident, as with its list
        if let Some((_, link)) = row.key.split_once(':')
            && let Some(mode) = pages::game_controls::mode_of_link(link)
            && self.game_control_mode != Some(mode)
        {
            self.game_control_mode = Some(mode);
            self.game_control_capture = None;
        }
        self.go_to = Some((row.page, row.tab, Some(RowFlash::GoTo(row.id))));
        self.open_parent.clone_from(&row.cogs);
    }

    /// The name of what the palette's question on `row` is about.
    pub(crate) fn question_about(&self, row: egui::Id) -> Option<&str> {
        let (asked, about) = self.asked_about.as_ref()?;
        (*asked == row && !about.name.is_empty()).then_some(about.name.as_str())
    }

    /// Follow a shareable link without changing any of the resident's settings.
    /// The count pass locates the row, tab and folded parent by a stable path.
    pub fn open_setting(&mut self, path: String) {
        // a game-control mode's rows are drawn only while that mode is the
        // one edited: show the mode the link names, put back if the link
        // finds no row. A link not opened yet is replaced: its mode is undone
        // first. While a binding waits for input or a device calibrates, the
        // count pass refuses every link (see `game_control_busy`).
        self.undo_link_mode();
        if let Some(mode) = pages::game_controls::mode_of_link(&path)
            && !self.game_control_busy()
        {
            self.link_restore = Some(self.game_control_mode);
            self.game_control_mode = Some(mode);
        }
        self.pending_setting = Some(path);
        self.open_parent.clear();
        self.count_stale = true;
        self.reveal = None;
        self.go_to = None;
    }

    /// A binding waits for the controller's next input, or a device
    /// calibrates: both end when Game Controls leaves their tab or mode, and
    /// the first one keeps the controller's input away from the world. A
    /// link (which may come from outside the viewer) never ends them: the
    /// resident finishes or cancels them first.
    fn game_control_busy(&self) -> bool {
        self.game_control_capture.is_some() || self.game_control_calibration.is_some()
    }

    /// A link whose row was never opened (refused, or dropped for another
    /// page) puts back the game-control mode it showed.
    fn undo_link_mode(&mut self) {
        if let Some(before) = self.link_restore.take() {
            self.game_control_mode = before;
        }
    }

    /// A page or tab opened by the resident or another window (`open`, the
    /// tab strip) drops a link not opened yet: its destination, the folded
    /// section it would unfold, and the mode it showed.
    fn drop_link(&mut self) {
        self.pending_setting = None;
        if matches!(self.go_to, Some((_, _, Some(RowFlash::Link(_))))) {
            self.go_to = None;
            self.open_parent.clear();
        }
        self.undo_link_mode();
    }

    /// Follow a Preferences search link (`AppLink::PreferencesSearch`): the
    /// query goes into the search field and runs as if typed there, as
    /// LLFloaterPreference::onOpen sets its filter and runs
    /// onUpdateFilterTerm (indra/newview/llfloaterpreference.cpp). Nothing
    /// is changed: a search only shows rows. A search hides the rows a
    /// waiting key or joystick assignment, a game control binding or a
    /// calibration is drawn in, which ends an assignment (`cancel_capture`)
    /// while the app keeps the game control ones going. A search link may
    /// come from outside the viewer and ends none of them: it is refused
    /// (false) and the resident finishes or cancels them first.
    pub fn open_search(&mut self, query: String) -> bool {
        if self.game_control_busy() || self.capture.is_some() || self.joystick_capture.is_some() {
            return false;
        }
        self.query = query;
        // what a change typed in the field does (`sidebar`), the assignments
        // it would cancel there being refused above
        self.modified_view = false;
        // a setting link or a row asked before must not take the search back
        self.drop_link();
        self.reveal = None;
        self.go_to = None;
        self.open_parent.clear();
        self.count_stale = true;
        self.focus_search = true;
        self.select_search = true;
        true
    }

    /// Opens the Chat page on the YouTube player's settings (a player's
    /// cog, #848).
    pub fn open_videos(&mut self) {
        self.open(Page::Chat, 0);
        self.reveal = Some((Page::Chat, 0, aurora_i18n::tr!("ui-options-video-volume")));
    }

    /// Opens Preferences › Camera › Behavior on the camera's limits (the
    /// login card of `camera_limits_notice.rs`).
    pub fn open_camera_limits(&mut self) {
        self.open(Page::Camera, 1);
        self.reveal = Some((Page::Camera, 1, aurora_i18n::tr!("ui-options-camera-unrestricted-camera")));
    }

    /// Opens Preferences › Layout on the windows' title bars (a title bar's
    /// right-click menu, `title_buttons`).
    pub fn open_title_bars(&mut self) {
        self.open(Page::Layout, 0);
        self.reveal = Some((Page::Layout, 0, aurora_i18n::tr!("ui-options-title-bars-sample")));
    }

    /// Opens Preferences › Graphics › Light on the nearby lights, their
    /// shadows under them (the studio lights' page).
    pub fn open_lights(&mut self) {
        self.open(Page::Graphics, 1);
        self.reveal = Some((Page::Graphics, 1, aurora_i18n::tr!("ui-options-max-nearby-lights")));
    }

    /// Opens Preferences › Graphics on a setting that makes room in the video
    /// memory (the notice that ray tracing is paused), under the name its row
    /// has now.
    pub fn open_room_setting(&mut self, setting: crate::room_setting::RoomSetting, s: &Settings) {
        use crate::room_setting::RoomSetting as Room;
        let setting = setting.shown(self.dlss_mode_shown(s));
        let tab = match setting {
            Room::TextureMemory => pages::graphics::QUALITY_TAB,
            Room::DlssMode | Room::FsrMode => pages::graphics::IMAGE_TAB,
            Room::RenderScale => pages::graphics::SMOOTHNESS_TAB,
        };
        self.open(Page::Graphics, tab);
        self.reveal = Some((Page::Graphics, tab, setting.name()));
    }

    /// Whether the mode that sizes the world is named DLSS's in Preferences.
    pub fn dlss_mode_shown(&self, s: &Settings) -> bool {
        pages::graphics::dlss_mode_shown(self.dlss, s)
    }

    /// Opens Preferences › Chat on the GIF picker's settings (#932).
    pub fn open_gifs(&mut self) {
        self.open(Page::Chat, 0);
        self.reveal = Some((Page::Chat, 0, aurora_i18n::tr!("ui-options-gifs-show")));
    }

    /// Opens Preferences › Chat › Away and replies on the auto-reply texts
    /// (the Online status menu's "Auto-reply messages…"; it opened the
    /// Nearby chat tab).
    pub fn open_auto_replies(&mut self) {
        self.open(Page::Chat, AWAY_AND_REPLIES_TAB);
        self.reveal = Some((
            Page::Chat,
            AWAY_AND_REPLIES_TAB,
            aurora_i18n::tr!("ui-options-in-do-not-disturb-mode"),
        ));
    }

    /// Opens the Sound and voice page on one of its parts.
    pub fn open_audio(&mut self, section: AudioSection) {
        self.open(Page::Sound, 2);
        self.reveal = Some((
            Page::Sound,
            2,
            match section {
                AudioSection::Voice => aurora_i18n::tr!("ui-options-enable-voice"),
                AudioSection::Processing => aurora_i18n::tr!("voice-automatic-gain"),
                AudioSection::Indicators => aurora_i18n::tr!("voice-show-visualizers"),
            },
        ));
    }

    /// What a reset changes besides the settings: the app applies them
    /// again (the fonts, the sound, the camera's view, the interface's
    /// scale), and the shadows follow their quality.
    fn after_reset(&mut self, page: Page, s: &mut Settings, r: &mut OptionsResult) {
        s.shadows = s.shadow_quality > 0;
        r.changed = true;
        r.font_changed |= matches!(page, Page::Appearance);
        r.audio_changed |= matches!(page, Page::Sound | Page::Media);
        r.reset_camera |= matches!(page, Page::Camera);
        r.ui_scale_changed |= matches!(page, Page::Layout);
        self.cancel_capture();
        self.keyword_sound_text = None;
        self.ui_sound_text.clear();
        self.trusted_site_typed.clear();
        self.picture_site_typed.clear();
    }

    /// Announces a reset whose undo went away.
    fn finish_undo(&mut self, r: &mut OptionsResult) {
        if let Some(undo) = self.undo.take() {
            match undo.done {
                Done::Page(page) => r.reset_section = Some(page),
                Done::Modified | Done::Windows => {}
                Done::All => r.reset = true,
            }
        }
    }
}

#[derive(Default)]
pub struct OptionsResult {
    /// "Restart now" after DLSS was installed.
    pub restart_for_dlss: bool,
    pub setting_unavailable: bool,
    pub toggle_flycam: bool,
    /// What Command Search counted as used often is forgotten.
    pub clear_command_search: bool,
    pub reset_anti_spam: bool,
    pub unblock_anti_spam: Option<(crate::world::anti_spam::Queue, uuid::Uuid)>,
    /// The environment saved for this parcel (region UUID, local id) is
    /// removed.
    pub forget_parcel_environment: Option<(uuid::Uuid, i32)>,
    /// Every environment saved for a parcel on this grid is removed.
    pub forget_all_parcel_environments: bool,
    /// Settings that need the general application path (rendering, network,
    /// crash recovery, theme). UI zoom has its own per-frame path below.
    pub changed: bool,
    pub ui_scale_changed: bool,
    pub font_changed: bool,
    pub clear_cache: bool,
    /// Devices, volumes or voice settings changed: apply to the audio engine.
    pub audio_changed: bool,
    /// List the audio devices again.
    pub refresh_devices: bool,
    /// Every setting went back to its default.
    pub reset: bool,
    /// The settings of one page went back to their defaults.
    pub reset_section: Option<Page>,
    /// "Reset window positions and sizes": the app does it after the window
    /// (`widgets::reset_windows`).
    pub reset_windows: bool,
    /// Its undo: the layout to put back (`layout::apply`).
    pub restore_layout: Option<String>,
    /// The camera settings went back to their defaults: the view follows.
    pub reset_camera: bool,
    /// "Show the Contacts tab" turned on: a torn-off Contacts goes back
    /// into Conversations.
    pub show_contacts_tab_on: bool,
    /// Show the folder of the conversation transcripts.
    pub open_chat_logs: bool,
    /// Open the World filters window (Graphics › Image).
    pub open_world_look: bool,
    /// Open the far terrain's Saved regions window (Graphics).
    pub open_far_regions: bool,
    /// Choose another folder for the cache or the transcripts, or go back
    /// to the default one (the app asks for the folder and moves the files).
    pub folder: Option<(Folder, FolderChoice)>,
    /// Switch to the offered matching subfolder found in the rejected
    /// folder's parent root (`chat_log_switch_offer`).
    pub accept_chat_log_offer: bool,
    /// Share the Legacy Viewer's folder of `chat_log_share_offer` (its
    /// Share button; Cancel only drops the offer).
    pub share_chat_log: Option<ShareOffer>,
    /// Erase the conversation transcripts of the account (confirmed).
    pub erase_chat_logs: bool,
    /// Clear the conversation log of the account (confirmed,
    /// PreferenceChatClearLog).
    pub clear_conversation_log: bool,
    /// The import window opened: look for the Legacy Viewers' folders.
    pub find_legacy_logs: bool,
    /// Import from these folders.
    pub import_legacy_logs: Option<Vec<std::path::PathBuf>>,
    /// The lists' import window opened: read the Legacy Viewers' folders.
    pub find_legacy_lists: bool,
    /// Import these lists from the folder found at this index.
    pub import_legacy_lists: Option<(usize, crate::world::legacy_lists::Parts)>,
    /// The content rating chosen (SIM_ACCESS_*), to send to the server.
    pub maturity: Option<u8>,
    /// An account setting of Privacy changed, to send to the server.
    pub account: Option<crate::world::user_info::Change>,
    /// "Show my favorite landmarks at login" switched (Privacy).
    pub login_favorites: Option<bool>,
    /// "Show Friends Only" switched (Controls).
    pub friends_only: Option<bool>,
    /// "Keep Show Friends Only after teleporting" switched (Controls).
    pub friends_only_keep: Option<bool>,
    /// Open the Dev Toolbox (Network and cache › Logs and tools).
    pub open_dev_toolbox: bool,
    /// "Remove Aurora from this computer" (Language and updates): the app
    /// asks for the confirmation.
    pub uninstall: bool,
    /// Back up the settings to a file the user chooses.
    pub back_up: bool,
    /// Choose a backup to restore (then `restore_modal` confirms it).
    pub pick_backup: bool,
    /// A restore confirmed: the app puts back what is not the settings.
    pub restored: Option<backup::Restored>,
}

/// A folder the user can choose (Preferences › Network and cache, Chat).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folder {
    Cache,
    ChatLogs,
    /// A Legacy Viewer's transcripts, to import.
    LegacyLogs,
    /// A viewer data or account folder selected for this logged-in resident.
    LegacyTeleports(uuid::Uuid),
    /// The interface language file (Language and updates): a file, asked
    /// for the same way.
    LanguageFile,
}

/// The window that shows what will be imported.
#[derive(Default)]
pub struct ChatImportUi {
    pub open: bool,
    /// The folders found, ticked or not; None until the search answers.
    pub found: Option<Vec<(crate::world::chat_log::import::Found, bool)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderChoice {
    /// Ask for a folder.
    Pick,
    /// Back to the default folder.
    Default,
}

/// Width of the sidebar, height of the footer.
const SIDEBAR_W: f32 = 236.0;
const FOOTER_H: f32 = 52.0;
/// The controls' widths (a slider's rail, a drop-down list).
const SLIDER_W: f32 = 150.0;
const COMBO_W: f32 = 190.0;

/// A path as shown in the preferences: elided to the width, whole on hover.
fn path_label(ui: &mut egui::Ui, p: &Palette, dir: &std::path::Path, width: f32) {
    // without the verbatim prefix Windows gives a canonical path
    let path = crate::cache_location::display(dir);
    ui.add(super::widgets::elided_label(
        ui,
        RichText::new(&path).size(11.5).color(p.muted),
        width,
    ))
    .on_hover_text(&path);
}

/// Why Aurora's media plugins pack is not there yet.
fn media_pack_error(failure: aurora_updater::Failure) -> &'static str {
    use aurora_updater::Failure;
    match failure {
        Failure::Network | Failure::Busy | Failure::Startup => aurora_i18n::tr!("media-plugins-error-network"),
        Failure::Integrity | Failure::Package => aurora_i18n::tr!("media-plugins-error-integrity"),
        // the media pack goes to the user's own data folder: `Protected`
        // (a sandbox or another account's folder) never comes from it
        Failure::Filesystem | Failure::Protected => aurora_i18n::tr!("media-plugins-error-filesystem"),
        // the media pack goes to the data folder: never a drive root's
        Failure::Unsupported | Failure::DriveRoot => aurora_i18n::tr!("media-plugins-error-unsupported"),
    }
}

fn slider<T: egui::emath::Numeric>(ui: &mut egui::Ui, v: &mut T, range: std::ops::RangeInclusive<T>, suffix: &str) -> bool {
    ui.spacing_mut().slider_width = SLIDER_W;
    ui.add(widgets::restricted_number(
        egui::Slider::new(v, range)
            .suffix(suffix)
            .custom_parser(aurora_i18n::parse_number)
            .trailing_fill(true),
        widgets::TextPolicy::Decimal,
    ))
    .changed()
}

/// Slider of whole values (the Legacy Viewer's decimal_digits="0").
fn slider_whole(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str) -> bool {
    ui.spacing_mut().slider_width = SLIDER_W;
    ui.add(widgets::restricted_number(
        egui::Slider::new(v, range)
            .suffix(suffix)
            .custom_parser(aurora_i18n::parse_number)
            .fixed_decimals(0)
            .step_by(1.0)
            .trailing_fill(true),
        widgets::TextPolicy::Decimal,
    ))
    .changed()
}

/// Slider moving by `step` (0.25: 0.25, 0.5, 0.75, 1 …), shown with at most
/// the step's decimals.
fn slider_step(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, step: f64, suffix: &str) -> bool {
    ui.spacing_mut().slider_width = SLIDER_W;
    let decimals = (0..4).find(|d| (step * 10f64.powi(*d)).fract().abs() < 1e-9).unwrap_or(4) as usize;
    ui.add(widgets::restricted_number(
        egui::Slider::new(v, range)
            .suffix(suffix)
            .custom_parser(aurora_i18n::parse_number)
            .max_decimals(decimals)
            .step_by(step)
            .trailing_fill(true),
        widgets::TextPolicy::Decimal,
    ))
    .changed()
}

/// Stepped slider with a named level shown next to it; narrower than
/// Preferences' width where the row is (the photo's Light panel).
pub(super) fn stepped(ui: &mut egui::Ui, p: &Palette, v: &mut u8, labels: &[&str]) -> bool {
    let max = labels.len().saturating_sub(1) as u8;
    let font = egui::FontId::proportional(12.0);
    let width = labels
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), p.violet_pale)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let available = ui.available_width() - width - ui.spacing().item_spacing.x;
    ui.spacing_mut().slider_width = available.clamp(40.0, SLIDER_W - 30.0);
    let r = ui.add(
        egui::Slider::new(v, 0..=max)
            .custom_parser(aurora_i18n::parse_number)
            .step_by(1.0)
            .trailing_fill(true)
            .show_value(false),
    );
    let label = labels.get((*v).min(max) as usize).copied().unwrap_or("");
    ui.add_sized(
        vec2(width, ui.spacing().interact_size.y),
        egui::Label::new(RichText::new(label).size(12.0).color(p.violet_pale)).wrap_mode(egui::TextWrapMode::Extend),
    );
    r.changed()
}

/// Color swatch opening the compact picker (opaque); `id` tells the
/// swatches of a page apart.
fn swatch(ui: &mut egui::Ui, p: &Palette, id: impl egui::AsIdSalt, v: &mut crate::settings::Rgba) -> bool {
    ui.spacing_mut().interact_size = Vec2::new(38.0, 18.0);
    super::widgets::color_button(ui, p, id, v, false).changed()
}

fn toggle(ui: &mut egui::Ui, p: &Palette, v: &mut bool) -> bool {
    super::widgets::switch(ui, p, v).changed()
}

/// A drop-down list of `(value, label)`, its id the row's.
fn combo<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, choices: &[(T, &str)]) -> bool {
    let shown = choices.iter().find(|(v, _)| v == value).map_or("", |(_, l)| *l);
    let mut changed = false;
    egui::ComboBox::from_id_salt(ui.scope_id().with("combo"))
        .width(COMBO_W)
        .selected_text(shown)
        .truncate()
        .show_choices(ui, |ui| {
            for (v, label) in choices {
                changed |= super::widgets::choice_value(ui, value, *v, *label).changed();
            }
        });
    changed
}

/// `combo` whose choices with a reason cannot be picked: greyed, the
/// reason shown on hover.
fn combo_blocked<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, choices: &[(T, &str, Option<&str>)]) -> bool {
    let shown = choices.iter().find(|(v, _, _)| v == value).map_or("", |(_, l, _)| *l);
    let mut changed = false;
    egui::ComboBox::from_id_salt(ui.scope_id().with("combo"))
        .width(COMBO_W)
        .selected_text(shown)
        .truncate()
        .show_choices(ui, |ui| {
            for (v, label, blocked) in choices {
                let r = ui
                    .add_enabled_ui(blocked.is_none(), |ui| super::widgets::choice_value(ui, value, *v, *label))
                    .inner;
                match blocked {
                    Some(why) => {
                        r.on_disabled_hover_text(*why);
                    }
                    None => changed |= r.changed(),
                }
            }
        });
    changed
}

/// `combo_blocked` that says which choice was clicked, even the one
/// already shown (a list that shows another value than the setting's,
/// graphics.rs `reflex_shown`, saves a click on what it shows).
pub(crate) fn combo_blocked_pick<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, choices: &[(T, &str, Option<&str>)]) -> Option<T> {
    let shown = choices.iter().find(|(v, _, _)| v == value).map_or("", |(_, l, _)| *l);
    let mut picked = None;
    egui::ComboBox::from_id_salt(ui.scope_id().with("combo"))
        .width(COMBO_W)
        .selected_text(shown)
        .truncate()
        .show_choices(ui, |ui| {
            for (v, label, blocked) in choices {
                let r = ui
                    .add_enabled_ui(blocked.is_none(), |ui| super::widgets::choice_value(ui, value, *v, *label))
                    .inner;
                match blocked {
                    Some(why) => {
                        r.on_disabled_hover_text(*why);
                    }
                    None if r.clicked() => picked = Some(*v),
                    None => {}
                }
            }
        });
    picked
}

/// A choice among a few options side by side: `widgets::segmented` over a
/// setting of any type; the options marked are lit in Aurora's accent.
fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, p: &Palette, value: &mut T, choices: &[(T, &str, bool)]) -> bool {
    let options: Vec<(&str, bool)> = choices.iter().map(|(_, l, accent)| (*l, *accent)).collect();
    let mut i = choices.iter().position(|(v, _, _)| v == value).unwrap_or(usize::MAX);
    let changed = super::widgets::segmented(ui, p, &mut i, &options);
    if changed && let Some((v, _, _)) = choices.get(i) {
        *value = *v;
    }
    changed
}

/// The width a `segmented` choice takes.
fn segmented_width<T>(ui: &egui::Ui, choices: &[(T, &str, bool)]) -> f32 {
    let options: Vec<(&str, bool)> = choices.iter().map(|(_, l, a)| (*l, *a)).collect();
    super::widgets::segmented_size(ui, &options).x
}

fn format_bytes(b: u64) -> String {
    let mb = b as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        aurora_i18n::tr!("memory-gb", value = aurora_i18n::number(mb / 1024.0, 1))
    } else {
        aurora_i18n::tr!("memory-mb", value = aurora_i18n::number(mb, 0))
    }
}

/// The content ratings an account may choose (LLFloaterPreference: the
/// list without "Adult" for an account that is not adult; no choice at all
/// below Moderate), most open first.
pub fn maturity_choices(access: aurora_net::search::AgentAccess) -> Vec<(u8, &'static str)> {
    use aurora_net::search::{SIM_ACCESS_ADULT, SIM_ACCESS_MATURE, SIM_ACCESS_PG};
    let all = [
        (SIM_ACCESS_ADULT, aurora_i18n::tr!("search-maturity-gma")),
        (SIM_ACCESS_MATURE, aurora_i18n::tr!("search-maturity-gm")),
        (SIM_ACCESS_PG, aurora_i18n::tr!("ui-options-content-general")),
    ];
    if access.max < SIM_ACCESS_MATURE {
        return Vec::new();
    }
    all.into_iter().filter(|(m, _)| *m <= access.max).collect()
}

/// "I want to access content rated" (maturity_desired_combobox): a list,
/// or the rating as text when the account has no choice.
fn maturity_choice(ui: &mut egui::Ui, p: &Palette, access: aurora_net::search::AgentAccess) -> Option<u8> {
    let choices = maturity_choices(access);
    let label = |m: u8| match m {
        aurora_net::search::SIM_ACCESS_ADULT => aurora_i18n::tr!("search-maturity-gma"),
        aurora_net::search::SIM_ACCESS_MATURE => aurora_i18n::tr!("search-maturity-gm"),
        _ => aurora_i18n::tr!("ui-options-content-general"),
    };
    if choices.is_empty() {
        ui.horizontal(|ui| {
            super::widgets::maturity_badges_up_to(ui, p, access.preferred, 16.0);
            ui.label(label(access.preferred));
        });
        return None;
    }
    let mut picked = access.preferred;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("ui-maturity")
            .selected_text(label(access.preferred))
            .show_choices(ui, |ui| {
                for (m, name) in &choices {
                    // the badges of the navigation bar, as the Legacy
                    // Viewer's rating icons, before each choice
                    ui.horizontal(|ui| {
                        ui.add_sized(Vec2::new(54.0, 16.0), |ui: &mut egui::Ui| {
                            ui.horizontal(|ui| super::widgets::maturity_badges_up_to(ui, p, *m, 14.0)).response
                        });
                        if super::widgets::choice_label(ui, picked == *m, *name).clicked() {
                            picked = *m;
                        }
                    });
                }
            });
        super::widgets::maturity_badges_up_to(ui, p, access.preferred, 16.0);
    });
    (picked != access.preferred).then_some(picked)
}

/// The order of the transparent surfaces (`Settings::blend_order`): its
/// three methods in a list and, beside it while the exact order is chosen,
/// that order's precision side by side, as the graphics levels. The
/// precision comes back as it was left when the exact order is chosen again.
fn blend_order_choice(ui: &mut egui::Ui, p: &Palette, order: &mut u8) -> bool {
    use crate::graphics_presets::BlendMethod;
    let before = *order;
    let kept = egui::Id::unique("preferences blend order precision");
    let mut method = BlendMethod::of(*order);
    if method == BlendMethod::Exact {
        ui.data_mut(|d| d.insert_temp(kept, *order));
    }
    if combo(ui, &mut method, &blend_methods()) {
        let precision = ui.data(|d| d.get_temp::<u8>(kept)).unwrap_or(0);
        *order = method.order(precision);
    }
    if method == BlendMethod::Exact {
        segmented(ui, p, order, &blend_precisions().map(|(v, label)| (v, label, true)));
    }
    *order != before
}

/// The methods of the order of the transparent surfaces, here and in the
/// photo window.
pub(super) fn blend_methods() -> [(crate::graphics_presets::BlendMethod, &'static str); 3] {
    use crate::graphics_presets::BlendMethod;
    use aurora_i18n::tr;
    [
        (BlendMethod::Standard, tr!("ui-options-blend-order-standard")),
        (BlendMethod::Exact, tr!("ui-options-blend-order-exact")),
        (BlendMethod::Stochastic, tr!("ui-options-blend-order-stochastic")),
    ]
}

/// The precisions of the exact order, lightest first.
fn blend_precisions() -> [(u8, &'static str); 4] {
    use aurora_i18n::tr;
    [
        (1, tr!("ui-options-blend-order-fast")),
        (2, tr!("ui-options-blend-order-balanced")),
        (3, tr!("ui-options-blend-order-high")),
        (4, tr!("ui-options-blend-order-full")),
    ]
}

/// The five graphics levels, side by side; none is lit once a setting of
/// the page no longer matches any of them ("Custom", like the Legacy
/// Viewer's slider after a manual change).
fn preset_choice(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    rt: aurora_render::RayTracingSupport,
    close_risk: Option<std::time::Instant>,
    room: f32,
) -> bool {
    use crate::graphics_presets::Preset;
    let current = Preset::matching(s);
    let options: Vec<(&str, bool)> = Preset::ALL.iter().map(|l| (l.label(), true)).collect();
    // Deluxe (RT) traces: out of reach where the Ray tracing tab is greyed
    // (a card without ray queries, a run set up for VR), with its reason
    let traced = deluxe_rt_blocked(rt);
    let disabled: Vec<Option<&str>> = Preset::ALL.iter().map(|l| traced.filter(|_| *l == Preset::Deluxe)).collect();
    let mut selected = current.and_then(|c| Preset::ALL.iter().position(|l| *l == c)).unwrap_or(usize::MAX);
    let custom = current.is_none().then(|| {
        ui.painter()
            .layout_no_wrap(preset_label(s).to_owned(), egui::FontId::proportional(12.0), p.violet_pale)
    });
    let beside = custom.as_ref().map_or(0.0, |label| label.size().x + ui.spacing().item_spacing.x);
    let changed = super::widgets::segmented_in_room(ui, p, &mut selected, &options, &disabled, room - beside);
    if let Some(label) = custom.filter(|_| !changed) {
        ui.label(label);
    }
    let warning = egui::Id::unique("options_deluxe_rt_warning");
    let resets = egui::Id::unique("options_gpu_resets_warning");
    // (`loss_step` still counts a loss exactly five minutes old)
    let at_risk = close_risk.is_some_and(|until| std::time::Instant::now() <= until);
    match Preset::ALL.get(selected) {
        // after two GPU losses within minutes, a level above the safe one
        // asks first: a third loss closes the viewer (#6169)
        Some(level) if changed && at_risk && *level != Preset::Potato => {
            ui.data_mut(|d| d.insert_temp(resets, *level));
            false
        }
        // the first time, a warning before anything changes
        Some(Preset::Deluxe) if changed && !s.deluxe_rt_warned => {
            ui.data_mut(|d| d.insert_temp(warning, true));
            false
        }
        Some(level) if changed => {
            level.apply(s);
            true
        }
        _ => {
            gpu_resets_warning(ui, p, s, resets, warning, close_risk)
                | deluxe_rt_warning(ui, p, s, warning, resets, at_risk.then_some(close_risk).flatten())
        }
    }
}

/// The warning before a level above the safe one while one more GPU loss
/// would close the viewer (`OptionsUi::gpu_close_risk_until`): the second
/// loss within minutes put the safe graphics on, and the third closes
/// (app/gpu_recovery.rs `loss_step`). "Raise anyway" applies the level
/// chosen (Deluxe (RT)'s own warning follows the first time, without this
/// one again); "Keep the safe graphics" leaves it as it was. Aurora's own:
/// the reference viewers do not recover from a lost device.
fn gpu_resets_warning(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    id: egui::Id,
    deluxe: egui::Id,
    close_risk: Option<std::time::Instant>,
) -> bool {
    use crate::graphics_presets::Preset;
    let Some(level) = ui.data(|d| d.get_temp::<Preset>(id)) else {
        return false;
    };
    let answer = gpu_resets_ask(ui.ctx(), p, "options_gpu_resets_warning_modal");
    if answer.is_some() {
        ui.data_mut(|d| d.remove::<Preset>(id));
    }
    if answer != Some(true) {
        return false;
    }
    if level == Preset::Deluxe && !s.deluxe_rt_warned {
        // answered for this recovery: Deluxe (RT)'s warning does not ask
        // this one again, unless another recovery comes meanwhile
        ui.data_mut(|d| {
            d.insert_temp(deluxe, true);
            match close_risk {
                Some(until) => {
                    d.insert_temp(resets_answered(id), until);
                }
                None => d.remove::<std::time::Instant>(resets_answered(id)),
            }
        });
        return false;
    }
    level.apply(s);
    true
}

/// That warning's window, also Photo quality's (app/snapshot.rs
/// `QualityAsk::Resets`): Some(true) for "Raise anyway", Some(false) for
/// "Keep the safe graphics" or closed.
pub(crate) fn gpu_resets_ask(ctx: &egui::Context, p: &Palette, id: &str) -> Option<bool> {
    use super::widgets::{ActionKind, action_button};
    use aurora_i18n::tr;
    let mut raise = false;
    let mut keep = false;
    let modal = super::widgets::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(
            RichText::new(tr!("ui-options-gpu-resets-warning-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(
            ui,
            RichText::new(tr!("ui-options-gpu-resets-warning-text")).size(12.5).color(p.muted),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 26.0);
            if action_button(
                ui,
                p,
                "shield-filled",
                tr!("ui-options-gpu-resets-warning-keep"),
                ActionKind::Caution,
                size,
            )
            .clicked()
            {
                keep = true;
            }
            if action_button(
                ui,
                p,
                "arrow-up",
                tr!("ui-options-gpu-resets-warning-raise"),
                ActionKind::Flat,
                size,
            )
            .clicked()
            {
                raise = true;
            }
        });
    });
    (raise || keep || modal.should_close()).then_some(raise)
}

/// Set while Deluxe (RT)'s warning follows an answered `gpu_resets_warning`:
/// the end of the close risk that answer was given for
/// (`OptionsUi::gpu_close_risk_until`).
fn resets_answered(resets: egui::Id) -> egui::Id {
    resets.with("answered")
}

/// Whether confirming Deluxe (RT)'s warning asks the resets' warning first:
/// while one more GPU loss closes the viewer (`at_risk`, until that
/// moment), unless "Raise anyway" answered it for that same risk. A recovery
/// while Deluxe (RT)'s warning was open sets a later end, which that answer
/// did not cover.
fn resets_ask_before_deluxe(at_risk: Option<std::time::Instant>, answered: Option<std::time::Instant>) -> bool {
    at_risk.is_some_and(|until| answered != Some(until))
}

/// Why Deluxe (RT) cannot be chosen, if it cannot: the reasons of the Ray
/// tracing tab (pages/graphics.rs `ray_tracing`).
fn deluxe_rt_blocked(rt: aurora_render::RayTracingSupport) -> Option<&'static str> {
    use aurora_render::RayTracingSupport as Support;
    match rt {
        Support::Unsupported => Some(aurora_i18n::tr!("ui-options-ray-tracing-unsupported")),
        Support::Vr => Some(aurora_i18n::tr!("ui-options-ray-tracing-vr")),
        Support::Ready | Support::NotOpened => None,
    }
}

/// The warning shown the first time Deluxe (RT) is chosen: it needs a card
/// that ray-traces and costs far more than High. "Turn on" applies the level
/// and the warning is not shown again (`Settings::deluxe_rt_warned`);
/// "Cancel" leaves the level as it was. Aurora's own: the Legacy Viewer has
/// no traced level.
fn deluxe_rt_warning(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    id: egui::Id,
    resets: egui::Id,
    at_risk: Option<std::time::Instant>,
) -> bool {
    use super::widgets::{ActionKind, action_button, primary_button_sized};
    use aurora_i18n::tr;
    if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        return false;
    }
    let mut chosen = false;
    let mut closed = false;
    let modal = super::widgets::Modal::new(egui::Id::unique("options_deluxe_rt_warning_modal")).show(ui.ctx(), |ui| {
        ui.set_width(380.0);
        ui.label(
            RichText::new(tr!("ui-options-deluxe-rt-warning-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(
            ui,
            RichText::new(tr!("ui-options-deluxe-rt-warning-text")).size(12.5).color(p.muted),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 26.0);
            if primary_button_sized(ui, p, tr!("ui-options-deluxe-rt-warning-turn-on"), Vec2::new(120.0, 26.0)).clicked() {
                chosen = true;
            }
            if action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                closed = true;
            }
        });
    });
    let answered = ui.data(|d| d.get_temp::<std::time::Instant>(resets_answered(resets)));
    if chosen || closed || modal.should_close() {
        ui.data_mut(|d| {
            d.remove::<bool>(id);
            d.remove::<std::time::Instant>(resets_answered(resets));
        });
    }
    if !chosen {
        return false;
    }
    s.deluxe_rt_warned = true;
    // the second GPU loss came while this warning was open, or another
    // recovery since the resets' warning was answered: it asks before the
    // level goes up (#6169)
    if resets_ask_before_deluxe(at_risk, answered) {
        ui.data_mut(|d| d.insert_temp(resets, crate::graphics_presets::Preset::Deluxe));
        return false;
    }
    crate::graphics_presets::Preset::Deluxe.apply(s);
    true
}

/// The line under the level row when no level matches: the Mac's own
/// default on macOS, "Custom" otherwise.
fn preset_label(s: &Settings) -> &'static str {
    if cfg!(target_os = "macos") && crate::graphics_presets::mac_mid_high::matches(s) {
        aurora_i18n::tr!("ui-options-preset-mac-mid-high")
    } else {
        aurora_i18n::tr!("ui-options-preset-custom")
    }
}

/// Device combo: "" = system default. Returns (a device was chosen, the
/// list is unfolded).
/// `listing`: the devices are being listed again (off the UI thread); the
/// list shows the last ones and says so, and the current choice is not
/// called missing meanwhile.
pub(super) fn device_combo(ui: &mut egui::Ui, id: &str, value: &mut String, devices: &[String], width: f32, listing: bool) -> (bool, bool) {
    choice_combo(
        ui,
        id,
        value,
        devices,
        width,
        aurora_i18n::tr!("ui-options-system-default"),
        listing,
    )
}

/// `device_combo` whose empty choice reads `default_label`.
pub(super) fn named_combo(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut String,
    devices: &[String],
    width: f32,
    default_label: &str,
    listing: bool,
) -> (bool, bool) {
    choice_combo(ui, id, value, devices, width, default_label, listing)
}

fn choice_combo(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut String,
    devices: &[String],
    width: f32,
    default_label: &str,
    listing: bool,
) -> (bool, bool) {
    let mut changed = false;
    let shown = if value.is_empty() {
        default_label.to_owned()
    } else {
        value.clone()
    };
    let list = egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(shown)
        .truncate()
        .show_choices(ui, |ui| {
            changed |= super::widgets::choice_value(ui, value, String::new(), default_label).changed();
            for d in devices {
                changed |= super::widgets::choice_value(ui, value, d.clone(), d).changed();
            }
            if listing {
                ui.label(RichText::new(aurora_i18n::tr!("ui-options-listing-devices")).size(12.0).weak());
            } else if !value.is_empty() && !devices.contains(value) {
                ui.label(
                    RichText::new(aurora_i18n::tr!("status-value-missing", value = value.to_string()))
                        .size(12.0)
                        .weak(),
                );
            }
        });
    (changed, list.inner.is_some())
}

/// One binding of a shortcut: its keys as keycaps, a click to capture new
/// ones, a right click to clear it; a dot when another action uses it.
fn binding_cell(
    ui: &mut egui::Ui,
    p: &Palette,
    kb: &crate::keybinds::KeyBindings,
    st: &mut OptionsUi,
    a: crate::keybinds::Action,
    slot: usize,
) {
    let capturing = st.capture == Some(Capture::Binding(a, slot));
    let b = kb.get(a)[slot].clone();
    let fill = if capturing { p.violet } else { p.raised };
    // a bound key is drawn as keycaps over an empty button of their width
    let caps = match &b {
        Some(b) if !capturing => keycap::caps(ui, b, fill),
        _ => Vec::new(),
    };
    let (text, col) = if capturing {
        (aurora_i18n::tr!("common-press-a-key"), p.on_accent)
    } else if b.is_some() {
        ("", p.ink)
    } else {
        ("—", p.muted_dim)
    };
    let caps_width = keycap::row_width(&caps);
    let resp = ui.add(
        egui::Button::new(RichText::new(text).size(12.0).color(col))
            .fill(fill)
            .corner_radius(ui.visuals().widgets.inactive.corner_radius)
            .min_size(Vec2::new((caps_width + 12.0).max(132.0), 22.0)),
    );
    let caps_left = egui::pos2(resp.rect.center().x - caps_width / 2.0, resp.rect.center().y);
    keycap::paint_row(ui, p, &caps, caps_left, fill);
    if resp.clicked() {
        st.cancel_capture();
        if !capturing {
            st.capture = Some(Capture::Binding(a, slot));
        }
    }
    if resp.secondary_clicked() && b.is_some() {
        st.clear = Some((a, slot));
    }
    let others: Vec<&str> = b
        .as_ref()
        .map(|b| kb.rivals(a, b).into_iter().map(crate::keybinds::label).collect())
        .unwrap_or_default();
    let tip = if capturing && a == crate::keybinds::Action::CommandSearch {
        aurora_i18n::tr!("common-press-a-key").to_owned()
    } else if capturing {
        aurora_i18n::tr!("ui-options-key-combination-ctrl-shift-alt-or-mouse-button-wheel").to_owned()
    } else if others.is_empty() {
        aurora_i18n::tr!("ui-options-click-change-right-click-clear").to_owned()
    } else {
        aurora_i18n::tr!(
            "ui-options-click-change-right-click-clear-also-used-by",
            value0 = others.join(", ").to_string()
        )
    };
    // conflict marker
    if !capturing && !others.is_empty() {
        ui.painter()
            .circle_filled(resp.rect.right_top() + Vec2::new(-4.0, 4.0), 3.0, p.amber);
    }
    resp.on_hover_text(tip);
}

fn uuid_text(id: uuid::Uuid) -> String {
    if id.is_nil() { String::new() } else { id.to_string() }
}

/// A typed sound asset: a UUID, or empty for no sound.
fn parse_uuid_text(text: &str) -> Option<uuid::Uuid> {
    let t = text.trim();
    if t.is_empty() {
        Some(uuid::Uuid::nil())
    } else {
        uuid::Uuid::parse_str(t).ok()
    }
}

/// Runs the rows of `page` (all its tabs, or the one given) in `mode`.
fn run_page(cx: &mut Cx, page: Page, tab: Option<usize>) {
    let tabs = page.tabs().len().max(1);
    for t in 0..tabs {
        if tab.is_some_and(|only| only != t) {
            continue;
        }
        cx.enter(page, t);
        pages::draw(cx, page, t);
    }
}

/// What Preferences says of each setting, in the interface's language: its
/// path (`camera.fov`, with no space), the row's label, its hint and the
/// label's other names (lower case). For the Debug Settings window, whose
/// list is the settings themselves.
pub fn describe_settings() -> Vec<(String, String, String, Vec<String>)> {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut s = Settings::default();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    let mut out = Vec::new();
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Collect, "");
        for page in Page::ALL {
            run_page(&mut cx, page, None);
        }
        out = std::mem::take(&mut cx.described)
            .into_iter()
            .map(|(path, label, hint, keywords)| (path.replace(' ', ""), label, hint, keywords))
            .collect();
    });
    out
}

/// The row a "Copy link to setting" id leads to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LinkDest {
    /// The row's label, in the interface's language.
    pub label: String,
    /// The row links to this one destination only.
    pub sole: bool,
    /// Several rows have this id: only the one with this label and `sole`
    /// owns it.
    pub shared: bool,
}

impl LinkDest {
    /// The row an id leads to, from every row that has it (`label`,
    /// `sole`). One row: that one. Several (one setting shown on two rows):
    /// the only row that edits that setting alone (Camera position, not
    /// the preset that moves it with the focus), else the first when they
    /// all bear the same label (the same row on two pages); else none, the
    /// link being ambiguous.
    fn choose(rows: &[(String, bool)]) -> Option<Self> {
        let pick = |(label, sole): &(String, bool), shared| Self {
            label: label.clone(),
            sole: *sole,
            shared,
        };
        match rows {
            [] => None,
            [one] => Some(pick(one, false)),
            [first, rest @ ..] => {
                let mut sole = rows.iter().filter(|(_, sole)| *sole);
                match (sole.next(), sole.next()) {
                    (Some(only), None) => Some(pick(only, true)),
                    _ if rest.iter().all(|(label, _)| *label == first.0) => Some(pick(first, true)),
                    _ => None,
                }
            }
        }
    }
}

/// Every link destination (`None`: ambiguous), in the current UI language.
type SettingLabels = HashMap<String, Option<LinkDest>>;

/// Each row's link ids, with its label and whether it links to that one
/// destination only (`Cx::link_as`, or the paths of its settings). Logged
/// out and in: the account rows of Privacy show only while logged in, and
/// their links must lead there then. A row seen in both counts once.
#[cfg(test)]
fn collect_links() -> Vec<(String, String, bool)> {
    collect_rows().0
}

/// A row and the links it can take (see [`Cx::link_rows`]).
type LinkRow = (Page, String, Vec<(String, bool)>);

/// The catalogue's passes: every link with its row, and every row that
/// shows its label with the links it can take.
#[cfg(test)]
fn collect_link_rows() -> (Vec<(String, String, bool)>, Vec<LinkRow>) {
    let (links, rows, _) = collect_rows();
    (links, rows)
}

/// `collect_link_rows`, with every row as the command palette lists them.
fn collect_rows() -> (Vec<(String, String, bool)>, Vec<LinkRow>, Vec<cx::SettingRow>) {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let mut out: Vec<(String, String, bool)> = Vec::new();
    let mut seen = HashSet::new();
    let mut rows: Vec<LinkRow> = Vec::new();
    let mut seen_rows = HashSet::new();
    let mut settings: Vec<cx::SettingRow> = Vec::new();
    let mut seen_settings = HashSet::new();
    // logged out, then logged in with every state that adds rows (a
    // maturity, a controller, SOCKS with a user name): a row a resident can
    // reach has a link even when the default state hides it. A Collect pass
    // runs the branches `Cx::conditional` hides, so the logged-in pass holds
    // every game-control mode's rows. The account is Second Life's: its
    // offline-IM row has the plain label (the OpenSim one names an address,
    // empty here, and two labels for one id would make it ambiguous).
    for logged_in in [false, true] {
        let mut s = Settings::default();
        let mut st = OptionsUi::default();
        if logged_in {
            st.account = Some(privacy::Account {
                second_life: true,
                ..Default::default()
            });
            st.maturity = Some(aurora_net::search::AgentAccess::default());
            st.game_control.devices.push(crate::game_control::DeviceView {
                id: "collect".to_owned(),
                ..Default::default()
            });
            s.proxy.socks_auth = aurora_proxy::SocksAuth::UserPass;
        }
        let mut r = OptionsResult::default();
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Collect, "");
            for page in Page::ALL {
                run_page(&mut cx, page, None);
            }
            for link in std::mem::take(&mut cx.linked) {
                if seen.insert(link.clone()) {
                    out.push(link);
                }
            }
            for row in std::mem::take(&mut cx.link_rows) {
                if seen_rows.insert(row.clone()) {
                    rows.push(row);
                }
            }
            for row in std::mem::take(&mut cx.rows) {
                if seen_settings.insert((row.page, row.tab, row.id)) {
                    settings.push(row);
                }
            }
        });
    }
    // the same rows under other names, and the ones that come, in the other
    // states of the Graphics page: for the palette only, since a link leads
    // to one name
    for (state, mut s, mut st) in graphics_states() {
        let mut r = OptionsResult::default();
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Collect, "");
            run_page(&mut cx, Page::Graphics, None);
            for mut row in std::mem::take(&mut cx.rows) {
                if seen_settings.insert((row.page, row.tab, row.id)) {
                    // (its own: what is used often in this state is this row)
                    row.key = format!("{}#{state}", row.key);
                    settings.push(row);
                }
            }
        });
    }
    (out, rows, settings)
}

/// The states of the graphics card and of the anti-aliasing under which the
/// Graphics page has rows, or names for them, that a new OptionsUi has not:
/// DLSS drawing in place of FSR, its files missing, its library refusing it,
/// and a Mac with MetalFX. Which of them are there is asked of the page as it
/// is (`list::List::is_there`).
fn graphics_states() -> [(&'static str, Settings, OptionsUi); 4] {
    use aurora_render::{DlssSupport, MetalFxSupport};
    let upscaled = |dlss| Settings {
        antialiasing: 7,
        dlss,
        dlss_rr: dlss,
        ..Settings::default()
    };
    let dlss = |dlss| OptionsUi {
        dlss,
        ..OptionsUi::default()
    };
    let metalfx = OptionsUi {
        metalfx: MetalFxSupport::Ready,
        metalfx_fg: MetalFxSupport::Ready,
        ..OptionsUi::default()
    };
    [
        ("dlss", upscaled(true), dlss(DlssSupport::Ready)),
        ("dlss-missing", upscaled(true), dlss(DlssSupport::NoFiles)),
        ("dlss-refused", upscaled(true), dlss(DlssSupport::Failed)),
        ("metalfx", upscaled(false), metalfx),
    ]
}

/// The link tables built, by what their labels are written with
/// ([`LabelsKey`]): the last [`KEPT_TABLES`] of the session.
struct LinkTables {
    built: Vec<(LabelsKey, std::sync::Arc<SettingLabels>)>,
    /// The last table kept: what a frame reads while the table of a new
    /// language or money is being built.
    latest: Option<std::sync::Arc<SettingLabels>>,
    /// The rows met by the same passes, for the command palette, kept with
    /// the table of the same key.
    rows: Vec<(LabelsKey, std::sync::Arc<[PaletteRow]>)>,
    /// The background thread runs ([`spawn_setting_links`]).
    worker: bool,
}

/// The link tables kept at most: a language and a money or two, and the
/// ones just left. The money's symbol follows the region, so a grid could
/// name as many as it has regions; past this, the oldest table goes.
const KEPT_TABLES: usize = 4;

fn link_tables() -> std::sync::MutexGuard<'static, LinkTables> {
    static TABLES: std::sync::Mutex<LinkTables> = std::sync::Mutex::new(LinkTables {
        built: Vec::new(),
        latest: None,
        rows: Vec::new(),
        worker: false,
    });
    TABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn kept_setting_labels(key: LabelsKey) -> Option<std::sync::Arc<SettingLabels>> {
    link_tables()
        .built
        .iter()
        .find(|(built, _)| *built == key)
        .map(|(_, table)| table.clone())
}

/// The link table of `key`, built on this thread unless it is kept; true
/// when it is kept. Its two Collect passes of every page take 30 to 60 ms:
/// a frame never runs them (`with_setting_labels`), a background thread
/// does ([`prepare_setting_links`]), so that the first opening of
/// Preferences only reads the table (it was built on that frame: 48 ms at
/// KB on 2026-12-14). One build at a time (the tests build on their own
/// thread too): a second one for the same table waits for the first and
/// reads it. Kept only when built for the catalogue
/// and money in use and neither changed during the build
/// (`aurora_i18n::changes`), else its labels could mix two of them.
fn build_setting_labels(key: LabelsKey) -> (std::sync::Arc<SettingLabels>, bool) {
    static BUILDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if let Some(table) = kept_setting_labels(key) {
        return (table, true);
    }
    let _one = BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(table) = kept_setting_labels(key) {
        return (table, true);
    }
    let changes = aurora_i18n::changes();
    let current = LabelsKey::now() == key;
    let mut rows: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    let (links, _, settings) = collect_rows();
    for (id, label, sole) in links {
        rows.entry(id).or_default().push((label, sole));
    }
    let settings: std::sync::Arc<[PaletteRow]> = settings.into_iter().map(PaletteRow::new).collect();
    let table: std::sync::Arc<SettingLabels> =
        std::sync::Arc::new(rows.into_iter().map(|(id, rows)| (id, LinkDest::choose(&rows))).collect());
    // the key, then the count: a change is counted before it shows, so a
    // key that changed and came back during the build is seen by the count
    let keep = current && LabelsKey::now() == key && aurora_i18n::changes() == changes;
    if keep {
        let mut tables = link_tables();
        if tables.built.len() >= KEPT_TABLES {
            tables.built.remove(0);
            tables.rows.remove(0);
        }
        tables.built.push((key, table.clone()));
        tables.rows.push((key, settings));
        tables.latest = Some(table.clone());
    }
    (table, keep)
}

/// The link table a frame reads: the one of `key` once it is kept; until
/// then the last one kept, while a background thread builds it (labels of
/// the language or money just left, for the 30 to 60 ms of the build), and
/// false. `None` before any table is kept. The last one only shows: a link
/// to open waits for the table of its language ([`setting_links_exact`]).
fn frame_setting_labels(key: LabelsKey) -> Option<(std::sync::Arc<SettingLabels>, bool)> {
    let latest = {
        let tables = link_tables();
        if let Some((_, table)) = tables.built.iter().find(|(built, _)| *built == key) {
            return Some((table.clone(), true));
        }
        tables.latest.clone()?
    };
    prepare_setting_links();
    Some((latest, false))
}

/// A row of Preferences the command palette can find.
#[derive(Debug)]
pub(crate) struct PaletteRow {
    pub row: cx::SettingRow,
    pub text: super::command_search::rank::Text,
}

impl PaletteRow {
    fn new(row: cx::SettingRow) -> Self {
        // ("Preferences" is where every one of them lives: it is read with
        // the help, or it would find them all as places)
        let more = format!("{}\n{}\n{}", aurora_i18n::tr!("common-preferences"), row.hint, row.keywords);
        let text = super::command_search::rank::Text::new(&row.label, &row.place.join("\n"), &more).also(row.other_names.clone());
        Self { row, text }
    }
}

/// Every row of Preferences, in the interface's language and money: built
/// with the link table, by the same thread. `None` until it is there (the
/// first moments after the start or a change of language).
pub(crate) fn palette_index() -> Option<std::sync::Arc<[PaletteRow]>> {
    let key = LabelsKey::now();
    if cfg!(test) {
        build_setting_labels(key);
    }
    let kept = link_tables()
        .rows
        .iter()
        .find(|(built, _)| *built == key)
        .map(|(_, rows)| rows.clone());
    if kept.is_none() {
        prepare_setting_links();
    }
    kept
}

/// What the link table's labels are written with: the interface's
/// catalogue (its language, and whether it is the user's own file of that
/// language or the bundled one, which share the code) and the money's
/// symbol, which some labels carry ("Show the L$ balance" on a grid with
/// a money of its own, `aurora_i18n::currency`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct LabelsKey {
    language: &'static str,
    user_catalog: bool,
    currency: &'static str,
}

impl LabelsKey {
    fn now() -> Self {
        Self {
            language: aurora_i18n::language(),
            user_catalog: aurora_i18n::user_catalog_selected(),
            currency: aurora_i18n::currency(),
        }
    }
}

/// Whether the link table of the catalogue and money in use is kept: until
/// then the rows are matched with the last table kept, whose labels may be
/// another language's, so a link to open waits for it (`count`).
fn setting_links_exact() -> bool {
    cfg!(test) || kept_setting_labels(LabelsKey::now()).is_some()
}

/// Builds the link table of the interface's catalogue and money on a
/// background thread, ahead of the first Preferences opening or chat link
/// that reads it ([`build_setting_labels`]). Called once the settings chose
/// the language, and when a grid's money changes the symbol.
pub fn prepare_setting_links() {
    {
        let mut tables = link_tables();
        let key = LabelsKey::now();
        if tables.worker || tables.built.iter().any(|(built, _)| *built == key) {
            return;
        }
        tables.worker = true;
    }
    spawn_setting_links();
}

/// The background thread of the link tables: it builds the table of the
/// catalogue and money in use until one is kept, then ends. One thread at
/// a time (`LinkTables::worker`): a language or money that changes during
/// its build is built next by the same thread. It reads what is in use
/// under the tables' lock, so a change made before [`prepare_setting_links`]
/// found it running is one it still sees.
fn spawn_setting_links() {
    let spawned = std::thread::Builder::new().name("aurora-setting-links".into()).spawn(|| {
        loop {
            let key = {
                let mut tables = link_tables();
                let key = LabelsKey::now();
                if tables.built.iter().any(|(built, _)| *built == key) {
                    tables.worker = false;
                    return;
                }
                key
            };
            let started = std::time::Instant::now();
            let (table, kept) = build_setting_labels(key);
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            // (the symbol is the grid's text: written escaped)
            if kept {
                log::info!(
                    "setting links ready: {} for {} ({:?}) in {ms:.1} ms",
                    table.len(),
                    key.language,
                    key.currency
                );
            } else {
                log::info!(
                    "setting links for {} ({:?}) not kept: the language or money changed during the build",
                    key.language,
                    key.currency
                );
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("setting links: no thread ({e}), asked again by the next read");
        link_tables().worker = false;
    }
}

fn with_setting_labels<R>(read: impl FnOnce(&SettingLabels) -> R) -> R {
    thread_local! {
        static LABELS: std::cell::RefCell<Option<(LabelsKey, std::sync::Arc<SettingLabels>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let key = LabelsKey::now();
    let labels = LABELS.with_borrow_mut(|cached| {
        if let Some((built, labels)) = cached.as_ref()
            && *built == key
        {
            return labels.clone();
        }
        // built here only in the tests, which read the table of their own
        // language. A frame never builds it: before the first table is kept
        // (the first 60 to 80 ms after the start, before any window or chat
        // can ask) it reads none, so a link shows "Preferences" alone and
        // one to open waits for the table (`count`).
        let (labels, kept) = if cfg!(test) {
            build_setting_labels(key)
        } else {
            frame_setting_labels(key).unwrap_or_else(|| {
                prepare_setting_links();
                (std::sync::Arc::default(), false)
            })
        };
        if kept {
            *cached = Some((key, labels.clone()));
        }
        labels
    });
    read(&labels)
}

pub(super) fn setting_link_label(path: &str) -> String {
    let preferences = aurora_i18n::tr!("common-preferences");
    with_setting_labels(|labels| match labels.get(path).and_then(Option::as_ref) {
        Some(dest) => format!("{preferences} › {}", dest.label),
        None => preferences.to_owned(),
    })
}

/// The pages counted (modified rows, search hits), nothing drawn.
fn count(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, d: &Settings, st: &mut OptionsUi, r: &mut OptionsResult) {
    let query = st.query.clone();
    let busy = st.game_control_busy() && st.pending_setting.take().is_some();
    // (read before the rows: a table kept during the count was not the one
    // they were matched with)
    let exact = setting_links_exact();
    // the rows match a link only with the table of the language and money
    // in use: no row sees it until then
    let held = if exact { None } else { st.pending_setting.take() };
    let mut cx = Cx::new(ui, *p, s, d, st, r, Mode::Count, &query);
    for page in Page::ALL {
        run_page(&mut cx, page, None);
    }
    let mut counts = std::mem::take(&mut cx.counts);
    counts.forgive_typos();
    st.counts = counts;
    if held.is_some() {
        st.pending_setting = held;
    }
    // no row took the link while the table of a new language or money is
    // built: it stays, the table is asked for (whether or not a row read
    // it), and the pages are counted again for it next frame (`counting`)
    // until it is kept
    let waiting = st.pending_setting.is_some() && !exact;
    if waiting {
        prepare_setting_links();
    }
    let refused = busy || (!waiting && st.pending_setting.take().is_some());
    if refused {
        r.setting_unavailable = true;
        // (a refused link leaves the game-control editor on its mode; an
        // accepted one keeps the mode to put back until it opens)
        st.undo_link_mode();
    }
}

/// One page counted again, for the round of `Counting::Next`: its counts
/// replace its last ones.
fn count_page(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, d: &Settings, st: &mut OptionsUi, r: &mut OptionsResult, page: Page) {
    let query = st.query.clone();
    let mut cx = Cx::new(ui, *p, s, d, st, r, Mode::Count, &query);
    run_page(&mut cx, page, None);
    let counted = std::mem::take(&mut cx.counts);
    st.counts.replace(page, counted);
}

/// The pages of the round due this frame, for at most `COUNT_BUDGET`
/// (one at least).
fn count_round(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, d: &Settings, st: &mut OptionsUi, r: &mut OptionsResult, now: f64) {
    let started = std::time::Instant::now();
    loop {
        count_page(ui, p, s, d, st, r, Page::ALL[st.count_next]);
        st.count_next += 1;
        if st.count_next == Page::ALL.len() {
            st.counted = Some((now, st.query.clone()));
            st.count_next = 0;
        }
        if started.elapsed() >= COUNT_BUDGET || !next_due(st, now) {
            break;
        }
    }
}

/// How long the counts may wait for a change nothing announced (the app's
/// state behind a row: devices, account, grid).
const COUNT_REFRESH: f64 = 0.5;

/// The user did something this frame: a click, a key, typed text. What it
/// changes (here or in another window) is counted at the next frame.
fn interaction(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::PointerButton { .. }
                    | egui::Event::Key {
                        pressed: true,
                        repeat: false,
                        ..
                    }
                    | egui::Event::Text(_)
                    | egui::Event::Paste(_)
            )
        })
    })
}

/// Pages of the round counted in one frame, for at most this long (one at
/// least).
const COUNT_BUDGET: std::time::Duration = std::time::Duration::from_millis(1);

/// What the counts do this frame (`counting`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Counting {
    /// Every page again: something may have changed them all.
    All,
    /// The next pages of the round (`count_round`).
    Next,
    /// Nothing.
    Wait,
}

/// What to count this frame. Running every page's rows costs as much as
/// drawing a page (4.8 ms on the frame that first opened the window, at
/// KB), so all of them wait for something that can change the counts: a
/// row asked for, another search, an input (this frame or the last) or a
/// change of the window. The rest (the app's state behind the rows) is a
/// round of one page at a time, each counted again every
/// `COUNT_REFRESH`, instead of every page at once twice a second. The
/// frame that opens the window counts nothing, not even for the click or
/// the key that opened it: the last counts stay shown, and the round takes
/// the pages in the frames after it.
fn counting(st: &OptionsUi, now: f64, input: bool, opening: bool) -> Counting {
    let searched = st.counted.as_ref().map_or("", |(_, query)| query.as_str());
    if st.reveal.is_some() || st.pending_setting.is_some() || st.demo_open_cogs || searched != st.query {
        Counting::All
    } else if opening {
        Counting::Wait
    } else if input || st.count_stale {
        Counting::All
    } else if next_due(st, now) {
        Counting::Next
    } else {
        Counting::Wait
    }
}

/// Whether the round has a page due: each page is counted again every
/// `COUNT_REFRESH`, one after the other; never counted, as fast as it
/// goes.
fn next_due(st: &OptionsUi, now: f64) -> bool {
    match &st.counted {
        None => true,
        Some((at, _)) if now < *at => true,
        Some((at, _)) => st.count_next < ((now - at) / COUNT_REFRESH * Page::ALL.len() as f64) as usize,
    }
}

/// One frame of `body` outside the window (tests, `describe_settings`), its
/// textures dropped as a renderer would take them.
pub(crate) fn run_ui(ctx: &egui::Context, raw: egui::RawInput, body: impl FnMut(&mut egui::Ui)) {
    let mut output = ctx.run_ui(raw, body);
    output.textures_delta.clear();
}

/// The reset of a page, outside the window (tests of the settings).
#[cfg(test)]
pub(crate) fn reset_page_settings(page: Page, s: &mut Settings) {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        reset_rows(ui, &p, s, &d, &mut st, &mut r, Some(page));
        st.after_reset(page, s, &mut r);
    });
}

/// One section of the Phototools window: the rows it borrows from the
/// pages, drawn in `ui` (`options/phototools.rs`). `st` is Phototools' own
/// `OptionsUi` (`share_from` gives it the app's fields). The result is
/// Preferences' own (`changed`, and what a row asks of the app), for the app
/// to handle like Preferences' result. `photo` is the photo window's layer
/// while it is open: the rows it overrides are its own.
pub fn phototools_section(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    st: &mut OptionsUi,
    section: PhotoSection,
    photo: Option<&mut PhotoLayer>,
) -> OptionsResult {
    let d = st.defaults.take().unwrap_or_else(|| Box::new(Settings::default()));
    let mut r = OptionsResult::default();
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut cx = Cx::new(ui, *p, s, &d, st, &mut r, Mode::Show, "");
    phototools::draw(&mut cx, section, photo);
    let changed = cx.changed;
    drop(cx);
    r.changed |= changed;
    st.defaults = Some(d);
    r
}

/// The rows the command palette shows: each control of `slots` drawn in its
/// place in `ui` by its own page, and what each row says of itself. Runs
/// through `tabs`; the rows met there replace those `met` held for them.
/// What a row asks of the app is handled like Preferences' own result
/// (`OptionsUi::from_palette`). True when a setting changed.
pub(crate) fn palette_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    st: &mut OptionsUi,
    tabs: &[(Page, usize)],
    slots: &mut [cx::Slot],
    met: &mut HashMap<(Page, usize), HashSet<egui::Id>>,
) -> bool {
    let d = st.defaults.take().unwrap_or_else(|| Box::new(Settings::default()));
    let mut r = st.from_palette.take().unwrap_or_default();
    let mut changed = false;
    for &(page, tab) in tabs {
        let mut rows = HashSet::new();
        let mut cx = Cx::new(ui, *p, s, &d, st, &mut r, Mode::Search, "");
        cx.slots = Some(cx::Slots {
            wanted: &mut *slots,
            met: &mut rows,
        });
        run_page(&mut cx, page, Some(tab));
        changed |= cx.changed;
        drop(cx);
        met.insert((page, tab), rows);
    }
    r.changed |= changed;
    // the counts of an open Preferences window
    st.count_stale |= changed;
    st.from_palette = Some(r);
    st.defaults = Some(d);
    changed
}

/// Puts the rows of `page` (every page: `None`) back to their defaults.
fn reset_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    d: &Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    page: Option<Page>,
) {
    s.choose(|s| {
        let mut cx = Cx::new(ui, *p, s, d, st, r, Mode::Reset, "");
        for each in Page::ALL {
            if page.is_none_or(|only| only == each) {
                run_page(&mut cx, each, None);
            }
        }
        if page.is_none_or(|only| only == Page::Graphics) {
            crate::settings::autotune::Hold::chosen(s);
        }
    });
}

pub fn show(ctx: &egui::Context, p: &Palette, icons: &Icons, s: &mut Settings, st: &mut OptionsUi, open: &mut bool) -> OptionsResult {
    let _ = icons;
    if *open && !st.was_open {
        st.opened_frame = Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
        // (AURORA_PROFILE: the page a `slow frame` of the opening drew)
        if crate::frame_profile::collecting() {
            log::info!("preferences shown: page {}", st.page.key());
        }
    }
    if let Some(capture) = &mut st.joystick_capture {
        capture.hide();
    }
    st.focus_search = *open && (st.focus_search || !st.was_open);
    let mut r = st.from_palette.take().map_or_else(OptionsResult::default, |r| *r);
    let d = st.defaults.take().unwrap_or_else(|| Box::new(Settings::default()));
    let now = ctx.input(|i| i.time);
    if st.undo.as_ref().is_some_and(|u| now - u.shown > UNDO_SECONDS) {
        st.finish_undo(&mut r);
    }
    let screen = ctx.content_rect();
    let size = vec2(1120.0, 720.0).min(screen.size() - vec2(40.0, 80.0)).max(vec2(640.0, 420.0));
    let mut floater = Floater::new(
        WINDOW,
        aurora_i18n::tr!("common-preferences"),
        pos2((screen.center().x - size.x / 2.0).max(screen.left() + 10.0), 60.0),
        size,
    )
    .help(aurora_i18n::tr!("ui-options-changes-apply-immediately-and-are-saved-on-closing"))
    .flush_body()
    .steady_size();
    floater.min_size = vec2(640.0, 420.0);
    let mut close = false;
    floater.show(ctx, p, open, |ui| {
        body(ui, p, s, &d, st, &mut r, &mut close);
    });
    let _modals = crate::frame_profile::Scope::new("options_modals");
    if close {
        *open = false;
        super::widgets::closed_by_user(ctx, WINDOW);
    }
    st.was_open = *open && !super::widgets::floater_minimized(ctx, WINDOW);
    if !st.was_open || st.joystick_capture.as_ref().is_some_and(|capture| !capture.visible()) {
        st.cancel_joystick_capture();
    }
    if !*open {
        // the window closed: a reset waiting for its undo is done, and a
        // link not opened yet is dropped (a later opening shows the page
        // left, not the link's)
        st.finish_undo(&mut r);
        st.drop_link();
    }
    erase_logs_modal(ctx, p, st, &mut r, *open);
    cache_move_modal(ctx, p, st, *open);
    remove_parcel_environments_modal(ctx, p, st, &mut r, *open);
    pages::proxy::frame(ctx, p, s, st, *open);
    pages::spelling::frame(ctx, p, st, *open);
    clear_conversation_log_modal(ctx, p, st, &mut r, *open);
    reset_modal(ctx, p, st, *open);
    chat_import_modal(ctx, p, st, &mut r, *open);
    legacy_lists::modal(ctx, p, st, &mut r, *open);
    backup::restore_modal(ctx, p, s, st, &mut r, *open);
    saved_graphics::confirm(ctx, p, s, st, &mut r, *open);
    #[cfg(any(windows, target_os = "linux"))]
    pages::graphics::dlss_install_modal(ctx, p, s, st, &mut r);
    st.defaults = Some(d);
    r
}

/// Preferences are saved once each time they close, whatever closed them:
/// their cross or Close (inside `show`), or the toolbar button, the menu
/// entry and Ctrl+P, which close them between two frames
/// (`widgets::toggle_floater`) (#3239, #5166). Each close is recorded where
/// it happens, so a close followed by an opening before the next frame is
/// saved too: the toggle's in egui's memory (`widgets::take_toggled_closed`),
/// the window's own by the app (`note_close`). Any other close (RLVa, a
/// logout) is found by the app's per-frame look at the window's state.
///
/// The cross of their window outside the viewer's while their code does not
/// run (the interface hidden by Ctrl+Alt+F1, the Director, the photo:
/// `outside::keep`) closes that window at once, and their code hears of it
/// only once it is drawn again: saved when their window closes, and not a
/// second time when their code then runs the close.
#[derive(Default)]
pub struct SaveOnClose {
    shown: bool,
    closed: bool,
    /// Their window outside was found closed while their code did not run.
    closed_outside: bool,
    /// That close was saved: the close their code runs later is not.
    saved_ahead: bool,
}

impl SaveOnClose {
    /// The window closed itself (its cross or Close), at the moment it did.
    pub fn note_close(&mut self) {
        self.closed = true;
    }

    /// Once per frame, with the window's state (`open`) and whether its
    /// window outside was closed while its code does not run
    /// (`closed_outside`, `Outside::closed_while_kept`): true when it closed
    /// since the last call (a close recorded, the window found closed after
    /// being open, or its window outside closed), once for any number of
    /// closes.
    pub fn closed(&mut self, ctx: &egui::Context, open: bool, closed_outside: bool) -> bool {
        let toggled = super::widgets::take_toggled_closed(ctx, WINDOW);
        let closed = std::mem::take(&mut self.closed) | toggled | (self.shown && !open);
        self.shown = open;
        // (the state remembered on every call, so that each new close outside is seen)
        let was_outside = std::mem::replace(&mut self.closed_outside, closed_outside);
        let outside_now = closed_outside && !was_outside;
        if closed {
            // the close their code runs at last: saved already if its
            // window outside closed first
            return !std::mem::take(&mut self.saved_ahead);
        }
        if !closed_outside {
            // (their code ran and kept them open: the next close saves)
            self.saved_ahead = false;
            return false;
        }
        if outside_now && open {
            self.saved_ahead = true;
            return true;
        }
        false
    }
}

/// A new cache folder chosen: the cache moves at the next start, said at
/// once as Firestorm and Alchemy say it (the CacheWillBeMoved alert of
/// LLFloaterPreference::changeCachePath and onClickResetCache,
/// llfloaterpreference.cpp, notifications.xml).
fn cache_move_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, open: bool) {
    let Some(folder) = st.cache_move_notice.clone().filter(|_| open) else {
        st.cache_move_notice = None;
        return;
    };
    let path = crate::cache_location::display(&folder);
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_cache_move")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-options-cache-move-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(
            ui,
            RichText::new(aurora_i18n::tr!("ui-options-cache-move-text", path = path))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(10.0);
        if super::widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-ok"), Vec2::new(96.0, 26.0)).clicked() {
            st.cache_move_notice = None;
        }
    });
    if modal.should_close() {
        st.cache_move_notice = None;
    }
}

fn erase_logs_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, r: &mut OptionsResult, open: bool) {
    if !(st.confirm_erase_logs && open) {
        return;
    }
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_erase_chat_logs")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-options-chat-logs-erase-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-options-chat-logs-erase-text"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            use super::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(
                ui,
                p,
                "trash-filled",
                aurora_i18n::tr!("ui-options-chat-logs-erase-confirm"),
                ActionKind::Danger,
                size,
            )
            .clicked()
            {
                r.erase_chat_logs = true;
                st.confirm_erase_logs = false;
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.confirm_erase_logs = false;
            }
        });
    });
    if modal.should_close() {
        st.confirm_erase_logs = false;
    }
}

/// Graphics › Parcels › Remove all: asked before every environment saved for
/// a parcel on this grid is removed.
fn remove_parcel_environments_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, r: &mut OptionsResult, open: bool) {
    if !(st.confirm_remove_parcel_environments && open) {
        return;
    }
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_remove_parcel_environments")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("parcel-environment-remove-all-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("parcel-environment-remove-all-text"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            use super::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(
                ui,
                p,
                "trash-filled",
                aurora_i18n::tr!("parcel-environment-remove-all"),
                ActionKind::Danger,
                size,
            )
            .clicked()
            {
                r.forget_all_parcel_environments = true;
                st.confirm_remove_parcel_environments = false;
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.confirm_remove_parcel_environments = false;
            }
        });
    });
    if modal.should_close() {
        st.confirm_remove_parcel_environments = false;
    }
}

/// PreferenceChatClearLog: asked before the conversation log is emptied.
fn clear_conversation_log_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, r: &mut OptionsResult, open: bool) {
    if !(st.confirm_clear_conversation_log && open) {
        return;
    }
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_clear_conversation_log")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-options-chat-logs-clear-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-options-chat-logs-clear-text"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            use super::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(
                ui,
                p,
                "trash-filled",
                aurora_i18n::tr!("ui-options-chat-logs-clear-confirm"),
                ActionKind::Danger,
                size,
            )
            .clicked()
            {
                r.clear_conversation_log = true;
                st.confirm_clear_conversation_log = false;
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.confirm_clear_conversation_log = false;
            }
        });
    });
    if modal.should_close() {
        st.confirm_clear_conversation_log = false;
    }
}

/// What an import will read, before it starts: the folders found for the
/// account, or the one chosen. The Legacy Viewer's files are only read.
fn chat_import_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, r: &mut OptionsResult, open: bool) {
    use super::widgets::{ActionKind, action_button, action_button_if, checkbox};
    use aurora_i18n::tr;
    if !(st.chat_import.open && open) {
        return;
    }
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_import_chat_logs")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.label(
            RichText::new(tr!("ui-options-chat-logs-import-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(tr!("ui-options-chat-logs-import-text")).size(12.5).color(p.muted));
        ui.add_space(8.0);
        match &mut st.chat_import.found {
            None => {
                ui.label(
                    RichText::new(tr!("ui-options-chat-logs-import-searching"))
                        .size(12.5)
                        .color(p.muted),
                );
            }
            Some(found) if found.is_empty() => {
                ui.label(RichText::new(tr!("ui-options-chat-logs-import-none")).size(12.5).color(p.muted));
            }
            Some(found) => {
                for (folder, ticked) in found.iter_mut() {
                    let usable = folder.files > 0 && !folder.same;
                    *ticked &= usable;
                    ui.add_enabled_ui(usable, |ui| {
                        checkbox(
                            ui,
                            p,
                            ticked,
                            RichText::new(folder.dir.display().to_string()).size(12.5).color(p.ink),
                        );
                    });
                    let note = if folder.same {
                        tr!("ui-options-chat-logs-import-same").to_owned()
                    } else if folder.files == 0 {
                        tr!("ui-options-chat-logs-import-empty").to_owned()
                    } else if folder.bytes < 1024 * 1024 {
                        // format_bytes would say 0 MB
                        tr!("ui-options-chat-logs-import-files", count = folder.files).to_owned()
                    } else {
                        format!(
                            "{} · {}",
                            tr!("ui-options-chat-logs-import-files", count = folder.files),
                            format_bytes(folder.bytes)
                        )
                    };
                    ui.indent("note", |ui| {
                        ui.label(RichText::new(note).size(11.5).color(p.muted));
                    });
                }
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 26.0);
            let folders: Vec<std::path::PathBuf> = st
                .chat_import
                .found
                .iter()
                .flatten()
                .filter(|(_, ticked)| *ticked)
                .map(|(folder, _)| folder.dir.clone())
                .collect();
            let ready = !folders.is_empty() && st.chat_log_importing.is_none();
            if action_button_if(
                ui,
                p,
                "file-import",
                tr!("ui-options-chat-logs-import-confirm"),
                ActionKind::Primary,
                size,
                ready,
            )
            .clicked()
            {
                r.import_legacy_logs = Some(folders);
            }
            if action_button(
                ui,
                p,
                "folder-open-filled",
                tr!("ui-options-chat-logs-import-choose"),
                ActionKind::Flat,
                size,
            )
            .clicked()
            {
                r.folder = Some((Folder::LegacyLogs, FolderChoice::Pick));
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.chat_import.open = false;
            }
        });
    });
    if modal.should_close() {
        st.chat_import.open = false;
    }
}

/// The window's body: the sidebar, the page (or the search, or the
/// modified settings), the footer, the undo of a reset.
fn body(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, d: &Settings, st: &mut OptionsUi, r: &mut OptionsResult, close: &mut bool) {
    // under the title bar (the body is flush with the window's edges)
    let full = ui.available_rect_before_wrap();
    let now = ui.input(|i| i.time);
    // the rows behind a cog shown by "Go to"
    let cogs = std::mem::take(&mut st.open_parent);
    st.open_subs.extend(cogs);
    if let Some((page, tab, row)) = st.go_to.take() {
        // a link's row opens: the game-control mode it showed stays
        st.link_restore = None;
        st.show(page, tab);
        st.flash = row.map(|id| (id, now));
        st.flash_scroll = row.is_some();
    }
    if std::mem::take(&mut st.demo_reset) {
        reset_page(ui, p, s, d, st, r, st.page, now);
    }
    match st.reset_confirmed.take() {
        Some(ResetAsk::Page(page)) => reset_page(ui, p, s, d, st, r, page, now),
        Some(ResetAsk::Modified) => reset_modified(ui, p, s, d, st, r, now),
        Some(ResetAsk::All) => reset_all(s, st, r, now),
        Some(ResetAsk::Windows) => reset_windows(ui.ctx(), st, r, now),
        None => {}
    }
    // a row asked by its label (demo, another window): its page first,
    // then `Cx` opens its cog and lights it
    if let Some((page, tab, _)) = st.reveal
        && (st.page != page || st.tab != tab || st.modified_view || !st.query.is_empty())
    {
        let reveal = st.reveal.take();
        st.show(page, tab);
        st.reveal = reveal;
    }
    let input = interaction(ui);
    // (by the frame: a second pass of that frame opens it too)
    let opening = st.opened_frame == Some(ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT));
    match counting(st, now, input, opening) {
        Counting::All => {
            let _count = crate::frame_profile::Scope::new("options_count");
            count(ui, p, s, d, st, r);
            st.counted = Some((now, st.query.clone()));
            st.count_next = 0;
        }
        Counting::Next => {
            let _count = crate::frame_profile::Scope::new("options_count");
            count_round(ui, p, s, d, st, r, now);
        }
        Counting::Wait => {}
    }
    st.demo_open_cogs = false;

    let footer = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER_H), full.right_bottom());
    let side = Rect::from_min_max(full.left_top(), pos2(full.left() + SIDEBAR_W, footer.top()));
    let main = Rect::from_min_max(pos2(side.right(), full.top()), pos2(full.right(), footer.top()));

    let t = std::time::Instant::now();
    sidebar(ui, p, s, d, st, r, side, now);
    let t = crate::frame_profile::step("options_sidebar", t);
    let searching = !st.query.trim().is_empty();
    let content_rect = page_area(ui, p, s, d, st, r, main, searching);
    // a cache folder waiting for the restart: the footer says so in place
    // of "Changes apply immediately", which it would contradict
    let restart_pending = crate::cache_location::pending(&s.cache_location).is_some();
    let t = crate::frame_profile::step("options_page", t);
    footer_bar(ui, p, st, footer, searching, restart_pending, close);
    undo_bar(ui, p, s, st, r, content_rect);
    crate::frame_profile::step("options_footer", t);
    st.count_stale = (input && !opening) || r.changed;
}

#[allow(clippy::too_many_arguments)]
fn sidebar(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    d: &Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    side: Rect,
    now: f64,
) {
    let _ = (s, d, r, now);
    // the column of the Conversations workspace: the bar's colour at 75 %,
    // a hairline at its right
    let corner = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(
        side,
        egui::CornerRadius {
            sw: corner.sw,
            ..egui::CornerRadius::ZERO
        },
        p.bar.gamma_multiply(0.75),
    );
    ui.painter().vline(
        side.right() - 0.5,
        side.y_range(),
        egui::Stroke::new(1.0, p.ink.gamma_multiply(0.04)),
    );
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(side.shrink2(vec2(10.0, 0.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    ui.add_space(12.0);
    let width = ui.available_width();
    ui.horizontal(|ui| {
        // "Copy search as link" twice: a link icon in the field, before its
        // clear "x" and shown like it while there is a search, and an entry
        // of its right-click menu (below)
        let copy = aurora_i18n::tr!("ui-options-copy-search-link");
        // (no icon for a search of spaces only: it has no link to copy)
        let has_link = crate::slapp::preferences_search_link(&st.query).is_some();
        let (field, copy_clicked) = super::widgets::clearable_search_box_with(
            ui,
            p,
            &mut st.query,
            aurora_i18n::tr!("ui-options-search-settings"),
            width,
            has_link.then_some(("link", copy)),
        );
        if copy_clicked && let Some(link) = crate::slapp::preferences_search_link(&st.query) {
            ui.ctx().copy_text(link);
            // the field keeps the keyboard, as after its "x"
            field.request_focus();
        }
        if st.focus_search && !ui.is_sizing_pass() && ui.is_enabled() {
            st.focus_search = false;
            field.request_focus();
            // a field that already has the keyboard takes no focus change,
            // so `select_on_focus` would leave the old caret in a link's text
            if std::mem::take(&mut st.select_search) {
                let mut edit = egui::TextEdit::load_state(ui.ctx(), field.id).unwrap_or_default();
                edit.cursor
                    .set_char_range(Some(egui::text::CCursorRange::select_all_str(&st.query)));
                edit.store(ui.ctx(), field.id);
            }
        }
        if field.changed() {
            st.modified_view = false;
            st.cancel_capture();
        }
        if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            st.query.clear();
        }
        // "Copy search as link" in the field's right-click menu: the
        // Legacy Viewer's copy_search_slurl_btn (LLFloaterPreference::
        // onCopySearch), the search in its link form, which opens it again
        // in both viewers; greyed while there is no search
        super::text_menu::copy_entry(
            ui.ctx(),
            field.id,
            "link-filled",
            copy,
            crate::slapp::preferences_search_link(&st.query),
        );
    });
    ui.add_space(6.0);
    let searching = !st.query.trim().is_empty();
    let list_h = (side.bottom() - ui.cursor().top() - 4.0).max(0.0);
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("preferences-pages")
        .auto_shrink([false, false])
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // Aurora, then the modified settings, above the sections
            let on = !searching && !st.modified_view && st.page == Page::Aurora;
            let dim = searching && st.counts.hits(Page::Aurora) == 0;
            let entry = ui
                .scope(|ui| {
                    if dim {
                        ui.multiply_opacity(0.4);
                    }
                    let entry = pages::aurora::nav_entry(ui, p, Page::Aurora.name(), Page::Aurora.icon(), on);
                    paint_chip(ui, p, entry.rect, nav_chip(st, Page::Aurora, searching), searching);
                    entry
                })
                .inner;
            if entry.clicked() {
                st.open(Page::Aurora, 0);
            }
            let total = st.counts.total_modified();
            let on = !searching && st.modified_view;
            let chip = (total > 0).then_some(total);
            let entry = super::widgets::navigation_beside(
                ui,
                p,
                "pencil-filled",
                aurora_i18n::tr!("ui-options-modified-settings"),
                on,
                chip_room(ui, chip),
            );
            paint_chip(ui, p, entry.rect, chip, false);
            if entry.clicked() {
                st.query.clear();
                st.modified_view = true;
                st.cancel_capture();
            }
            for page in Page::ALL.into_iter().skip(1) {
                if let Some(title) = page.section() {
                    ui.add_space(10.0);
                    let font = egui::FontId::new(11.0, super::fonts::semibold(ui.ctx()));
                    let galley = ui.painter().layout_no_wrap(title.ui_upper(), font, p.violet_light);
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                    super::widgets::paint_row_text(ui.painter(), galley, rect.left() + 8.0, rect.center().y, p.violet_light);
                }
                let on = !searching && !st.modified_view && st.page == page;
                let dim = searching && st.counts.hits(page) == 0;
                let entry = ui
                    .scope(|ui| {
                        if dim {
                            ui.multiply_opacity(0.4);
                        }
                        let chip = nav_chip(st, page, searching);
                        let marked = page.experimental();
                        let room = chip_room(ui, chip) + if marked { NAV_MARK + 8.0 } else { 0.0 };
                        let entry = super::widgets::navigation_beside(ui, p, page.icon(), page.name(), on, room);
                        paint_chip(ui, p, entry.rect, chip, searching);
                        if marked {
                            paint_nav_mark(ui, p, entry.rect, chip, page);
                        }
                        entry
                    })
                    .inner;
                if entry.clicked() {
                    st.open(page, 0);
                }
            }
            ui.add_space(8.0);
        });
}

/// The number at the right of a page's entry: its search hits while
/// searching, its modified settings otherwise.
fn nav_chip(st: &OptionsUi, page: Page, searching: bool) -> Option<usize> {
    let n = if searching {
        st.counts.hits(page)
    } else {
        st.counts.modified(page)
    };
    (n > 0).then_some(n)
}

/// The size of the experimental mark of a sidebar entry.
const NAV_MARK: f32 = 14.0;

/// The experimental mark at the right end of a page's sidebar entry, left
/// of its count.
fn paint_nav_mark(ui: &egui::Ui, p: &Palette, entry: Rect, chip: Option<usize>, page: Page) {
    let chip_w = chip.map_or(0.0, |n| chip_width(&chip_galley(ui, n, egui::Color32::PLACEHOLDER)) + 6.0);
    let center = pos2(entry.right() - 8.0 - chip_w - NAV_MARK / 2.0, entry.center().y);
    super::widgets::experimental_mark(
        ui,
        p,
        Rect::from_center_size(center, vec2(NAV_MARK, NAV_MARK)),
        egui::Id::unique(("preferences-experimental-page", page)),
    );
}

fn chip_galley(ui: &egui::Ui, n: usize, ink: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let font = egui::FontId::new(10.5, super::fonts::semibold(ui.ctx()));
    ui.painter().layout_no_wrap(n.to_string(), font, ink)
}

fn chip_width(galley: &egui::Galley) -> f32 {
    (galley.size().x + 10.0).max(18.0)
}

/// What a sidebar entry's label leaves at its right for `paint_chip`: the
/// pill, its margin and a gap.
fn chip_room(ui: &egui::Ui, n: Option<usize>) -> f32 {
    n.map_or(0.0, |n| chip_width(&chip_galley(ui, n, egui::Color32::PLACEHOLDER)) + 12.0)
}

/// A count in a pill at the right end of a sidebar entry: violet for the
/// modified settings, teal for the search's hits.
fn paint_chip(ui: &egui::Ui, p: &Palette, entry: Rect, n: Option<usize>, hit: bool) {
    let Some(n) = n else { return };
    let (ink, face) = if hit {
        (p.bar, p.teal)
    } else {
        (p.violet_pale, p.violet.gamma_multiply(0.24))
    };
    let galley = chip_galley(ui, n, ink);
    let w = chip_width(&galley);
    let pill = Rect::from_center_size(pos2(entry.right() - 8.0 - w / 2.0, entry.center().y), vec2(w, 17.0));
    ui.painter().rect_filled(pill, ui.visuals().window_corner_radius, face);
    super::widgets::paint_ink_centered(ui.painter(), galley, pill.center(), ink);
}

/// The head of the page, its tabs and its rows (or the search's, or the
/// modified ones). Returns the rect of the rows.
#[allow(clippy::too_many_arguments)]
fn page_area(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    d: &Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    main: Rect,
    searching: bool,
) -> Rect {
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(main.shrink2(vec2(28.0, 0.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let page = st.page;
    let tabs = page.tabs();
    st.tab = st.tab.min(tabs.len().saturating_sub(1));
    let modified_view = !searching && st.modified_view;
    let (title, about) = if searching {
        let hits = st.counts.hits.iter().map(|(_, n)| n).sum::<usize>();
        let pages = st.counts.hits.len();
        (
            aurora_i18n::tr!("ui-options-search-title").to_owned(),
            if hits == 0 {
                String::new()
            } else {
                aurora_i18n::tr!(
                    "ui-options-search-found",
                    count = hits,
                    pages = pages,
                    query = st.query.trim().to_owned()
                )
            },
        )
    } else if modified_view {
        let n = st.counts.total_modified();
        (
            aurora_i18n::tr!("ui-options-modified-settings").to_owned(),
            if n == 0 {
                aurora_i18n::tr!("ui-options-modified-none").to_owned()
            } else {
                aurora_i18n::tr!("ui-options-modified-count", count = n)
            },
        )
    } else {
        (page.name().to_owned(), page.about().to_owned())
    };

    // the head: title, its line, and the page's own buttons at the right
    ui.add_space(18.0);
    let head_w = ui.available_width();
    ui.horizontal_top(|ui| {
        ui.set_width(head_w);
        let buttons_w = if !searching && !modified_view && page == Page::Aurora {
            380.0
        } else if modified_view && st.counts.total_modified() > 0 {
            200.0
        } else {
            0.0
        };
        ui.vertical(|ui| {
            ui.set_width((head_w - buttons_w - 12.0).max(120.0));
            let font = egui::FontId::new(20.0, super::fonts::semibold(ui.ctx()));
            if !searching && !modified_view && page == Page::Graphics {
                // (its shaders compiling or loading: `shader_notice.rs`)
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&title).font(font.clone()).color(p.ink));
                    super::shader_notice::beside_title(ui, p, font);
                });
            } else {
                ui.label(RichText::new(&title).font(font).color(p.ink));
            }
            if !about.is_empty() {
                ui.add(egui::Label::new(RichText::new(&about).size(12.5).color(p.muted)).wrap());
            }
        });
        if buttons_w > 0.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                use super::widgets::{ActionKind, action_button};
                let size = Vec2::new(0.0, 28.0);
                if modified_view {
                    if action_button(
                        ui,
                        p,
                        "restore",
                        aurora_i18n::tr!("ui-options-modified-reset-all"),
                        ActionKind::Flat,
                        size,
                    )
                    .clicked()
                    {
                        st.confirm_reset = Some(ResetAsk::Modified);
                    }
                } else {
                    let legacy = action_button(
                        ui,
                        p,
                        "history",
                        aurora_i18n::tr!("ui-options-aurora-all-firestorm"),
                        ActionKind::Flat,
                        size,
                    );
                    let aurora = action_button(
                        ui,
                        p,
                        "sparkles-filled",
                        aurora_i18n::tr!("ui-options-aurora-all-aurora"),
                        ActionKind::Primary,
                        size,
                    );
                    if aurora.clicked() {
                        pages::aurora::set_all(s, pages::aurora::Look::Aurora);
                        r.changed = true;
                    }
                    if legacy.clicked() {
                        pages::aurora::set_all(s, pages::aurora::Look::Legacy);
                        r.changed = true;
                    }
                }
            });
        }
    });
    ui.add_space(10.0);
    if !searching && !modified_view && tabs.len() > 1 {
        let labels: Vec<(&str, bool)> = tabs.iter().map(|t| (*t, true)).collect();
        // whole names on a second row in a narrow window, where the strip
        // cut them down to "…" (#4935)
        if super::widgets::wrapping_tabs(&mut ui, p, &mut st.tab, &labels) {
            st.drop_link();
            st.cancel_capture();
            st.flash = None;
        }
    } else {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .hline(line.x_range(), line.center().y, super::widgets::divider_stroke(p));
    }

    // the rows
    let top = ui.cursor().top();
    let rows_h = (main.bottom() - top).max(0.0);
    let rows = Rect::from_min_max(pos2(main.left(), top), main.right_bottom());
    let mode = if searching {
        Mode::Search
    } else if modified_view {
        Mode::Modified
    } else {
        Mode::Show
    };
    let scroll_id = match mode {
        Mode::Search => egui::Id::unique("preferences-search"),
        Mode::Modified => egui::Id::unique("preferences-modified"),
        _ => egui::Id::unique(("preferences-page", page, st.tab)),
    };
    let query = st.query.clone();
    let tab = st.tab;
    // Reserve the full scrollbar strip before entering the scroll area.
    // Its animated appearance otherwise changes the cells' width, invalidates
    // their control measurements and can alternate short/tall rows forever.
    let rows_width = (super::widgets::scrolled_width(&ui) - 6.0).max(0.0);
    // The rows are laid out at the window's width; a control wider than
    // that (a row of fixed buttons, a long translation) scrolls into view
    // sideways instead of being cut off under the scrollbar in a narrow
    // window (#4935).
    crate::ui::scroll_area::ScrollArea::both()
        .id_salt(scroll_id)
        .auto_shrink([false, false])
        .max_height(rows_h)
        .min_scrolled_height(rows_h)
        .show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(rows_width);
            ui.add_space(4.0);
            let mut cx = Cx::new(ui, *p, s, d, st, r, mode, &query);
            match mode {
                Mode::Show => run_page(&mut cx, page, Some(tab)),
                _ => {
                    for each in Page::ALL {
                        run_page(&mut cx, each, None);
                    }
                }
            }
            let changed = cx.changed;
            drop(cx);
            r.changed |= changed;
            let empty = match mode {
                Mode::Search => st
                    .counts
                    .hits
                    .is_empty()
                    .then(|| aurora_i18n::tr!("ui-options-search-none", query = query.trim().to_owned())),
                Mode::Modified => (st.counts.total_modified() == 0).then(|| aurora_i18n::tr!("ui-options-modified-empty").to_owned()),
                _ => None,
            };
            if let Some(text) = empty {
                ui.add_space(60.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(p.muted)).wrap());
                });
            }
            ui.add_space(20.0);
        });
    rows
}

fn footer_bar(ui: &mut egui::Ui, p: &Palette, st: &mut OptionsUi, footer: Rect, searching: bool, restart_pending: bool, close: &mut bool) {
    ui.painter().hline(
        footer.x_range(),
        footer.top() + 0.5,
        egui::Stroke::new(1.0, p.ink.gamma_multiply(0.06)),
    );
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(footer.shrink2(vec2(14.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    use super::widgets::{ActionKind, action_button};
    let size = Vec2::new(0.0, 28.0);
    let reset_all = action_button(
        &mut ui,
        p,
        "restore",
        aurora_i18n::tr!("ui-options-reset-everything-2"),
        ActionKind::FlatDanger,
        size,
    )
    .on_hover_text(aurora_i18n::tr!("ui-options-reset-all-settings"));
    if reset_all.clicked() {
        st.confirm_reset = Some(ResetAsk::All);
    }
    if !searching && !st.modified_view {
        let label = aurora_i18n::tr!("ui-options-reset-page", page = st.page.name());
        let b = action_button(&mut ui, p, "restore", &label, ActionKind::Flat, size)
            .on_hover_text(aurora_i18n::tr!("ui-options-reset-section-help", section = st.page.name()));
        if b.clicked() {
            st.confirm_reset = Some(ResetAsk::Page(st.page));
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let close_label = aurora_i18n::tr!("common-close");
        // as wide as its label at a large text size, rather than cut
        let close_w = ui
            .painter()
            .layout_no_wrap(close_label.to_owned(), egui::FontId::proportional(12.0), p.on_accent)
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0
            + 8.0;
        if super::widgets::primary_button_sized(ui, p, close_label, vec2(close_w.max(96.0), 28.0)).clicked() {
            *close = true;
        }
        ui.add_space(6.0);
        // the hint gives way to the buttons when they leave it no room
        let hint = ui.painter().layout_no_wrap(
            if restart_pending {
                aurora_i18n::tr!("ui-options-cache-folder-at-restart")
            } else {
                aurora_i18n::tr!("ui-options-changes-apply-immediately")
            }
            .to_owned(),
            egui::FontId::proportional(11.5),
            p.muted,
        );
        if hint.size().x <= ui.available_width() {
            ui.label(hint);
        }
    });
}

/// "Reset …?": the reset waits for its "Reset" here, and is done by the
/// next pass of the window's body, which has the rows to run.
fn reset_modal(ctx: &egui::Context, p: &Palette, st: &mut OptionsUi, open: bool) {
    let Some(ask) = st.confirm_reset.filter(|_| open) else {
        st.confirm_reset = None;
        return;
    };
    let (title, text): (String, String) = match ask {
        ResetAsk::Page(page) => (
            aurora_i18n::tr!("ui-options-reset-section-title", section = page.name()),
            aurora_i18n::tr!("ui-options-reset-section-text").to_string(),
        ),
        ResetAsk::Modified => (
            aurora_i18n::tr!("ui-options-modified-reset-title").to_string(),
            aurora_i18n::tr!("ui-options-modified-reset-text").to_string(),
        ),
        ResetAsk::All => (
            aurora_i18n::tr!("ui-options-reset-everything").to_string(),
            aurora_i18n::tr!("ui-options-reset-everything-text").to_string(),
        ),
        ResetAsk::Windows => (
            aurora_i18n::tr!("ui-options-reset-windows-title").to_string(),
            aurora_i18n::tr!("ui-options-reset-windows-text").to_string(),
        ),
    };
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("options_reset_confirm")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(title).size(15.0).strong().color(p.ink));
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(12.5).color(p.muted));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            use super::widgets::{ActionKind, action_button};
            let size = Vec2::new(0.0, 26.0);
            if action_button(
                ui,
                p,
                "restore",
                aurora_i18n::tr!("ui-options-reset-confirm"),
                ActionKind::Danger,
                size,
            )
            .clicked()
            {
                st.reset_confirmed = Some(ask);
                st.confirm_reset = None;
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.confirm_reset = None;
            }
        });
    });
    if modal.should_close() {
        st.confirm_reset = None;
    }
    if st.reset_confirmed.is_some() {
        ctx.request_repaint();
    }
}

/// Every setting back to its default but the account's, with an undo.
fn reset_all(s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult, now: f64) {
    let before = Box::new(s.clone());
    s.reset_keeping_account();
    for page in Page::ALL {
        st.after_reset(page, s, r);
    }
    st.finish_undo(r);
    st.undo = Some(Undo {
        before: Before::Settings(before),
        text: aurora_i18n::tr!("ui-options-all-were-reset").to_owned(),
        shown: now,
        done: Done::All,
    });
}

/// The settings that differ from their defaults back to them, with an undo.
fn reset_modified(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, d: &Settings, st: &mut OptionsUi, r: &mut OptionsResult, now: f64) {
    let before = Box::new(s.clone());
    reset_rows(ui, p, s, d, st, r, None);
    for page in Page::ALL {
        st.after_reset(page, s, r);
    }
    st.finish_undo(r);
    st.undo = Some(Undo {
        before: Before::Settings(before),
        text: aurora_i18n::tr!("ui-options-modified-were-reset").to_owned(),
        shown: now,
        done: Done::Modified,
    });
}

/// A page back to its defaults, with an undo.
#[allow(clippy::too_many_arguments)]
fn reset_page(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut Settings,
    d: &Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    page: Page,
    now: f64,
) {
    let before = Box::new(s.clone());
    reset_rows(ui, p, s, d, st, r, Some(page));
    st.after_reset(page, s, r);
    st.finish_undo(r);
    st.undo = Some(Undo {
        before: Before::Settings(before),
        text: aurora_i18n::tr!("ui-options-page-was-reset", page = page.name()),
        shown: now,
        done: Done::Page(page),
    });
}

/// Every window back to its default place and size, expanded, the settings
/// untouched: the app resets them after this window (`r.reset_windows`),
/// and "Undo" puts the layout of now back.
fn reset_windows(ctx: &egui::Context, st: &mut OptionsUi, r: &mut OptionsResult, now: f64) {
    st.finish_undo(r);
    r.reset_windows = true;
    // no undo when the layout cannot be written out (logged)
    if let Some(layout) = crate::ui::layout::text(ctx) {
        st.undo = Some(Undo {
            before: Before::Windows(layout),
            text: aurora_i18n::tr!("ui-options-windows-were-reset").to_owned(),
            shown: now,
            done: Done::Windows,
        });
    }
}

/// "Graphics: default settings · Undo", over the bottom of the rows.
fn undo_bar(ui: &mut egui::Ui, p: &Palette, s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult, area: Rect) {
    let Some(undo) = &st.undo else { return };
    let text = undo.text.clone();
    let galley = ui.painter().layout_no_wrap(text.clone(), egui::FontId::proportional(12.5), p.ink);
    let w = (galley.size().x + 130.0).min(area.width() - 40.0);
    let bar = Rect::from_center_size(pos2(area.center().x, area.bottom() - 30.0), vec2(w, 36.0));
    ui.painter().rect_filled(bar, ui.visuals().window_corner_radius, p.raised);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar.shrink2(Vec2::new(14.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.label(RichText::new(text).size(12.5).color(p.ink));
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let label = RichText::new(aurora_i18n::tr!("money-tracker-undo"))
            .size(12.5)
            .strong()
            .color(p.violet_pale);
        if ui
            .add(egui::Label::new(label).sense(Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && let Some(undo) = st.undo.take()
        {
            match undo.before {
                Before::Settings(before) => {
                    *s = *before;
                    for page in Page::ALL {
                        st.after_reset(page, s, r);
                    }
                }
                Before::Windows(layout) => r.restore_layout = Some(layout),
            }
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
}

#[cfg(test)]
mod tests;

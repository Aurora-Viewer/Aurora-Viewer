// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcrashlogger/llcrashlogger.cpp, llwebrtc/llwebrtc.cpp,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/fspanellogin.cpp, newview/fspanellogin.h, newview/llagent.cpp,
//   newview/llagent.h, newview/lldrawpoolalpha.cpp, newview/lldrawpoolalpha.h,
//   newview/llfloatercamera.cpp, newview/llfloatercamera.h,
//   newview/llfloaterworldmap.cpp, newview/llfloaterworldmap.h,
//   newview/llmoveview.h, newview/llmutelist.h, newview/llnetmap.cpp,
//   newview/llnetmap.h, newview/llpaneleditwearable.cpp,
//   newview/llpanelvoicedevicesettings.cpp,
//   newview/llpanelvoicedevicesettings.h, newview/llscreenchannel.cpp,
//   newview/llscreenchannel.h, newview/llvieweraudio.cpp,
//   newview/llviewerinput.cpp, newview/llviewerjoystick.cpp,
//   newview/llviewerjoystick.h, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llweb.cpp, newview/llweb.h
//     Copyright (C) 2001-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychatcontrol.cpp,
//   newview/fsnearbychatcontrol.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml, newview/skins/default/colors.xml,
//   newview/skins/default/toolbars.xml,
//   newview/skins/default/xui/en/floater_camera.xml,
//   newview/skins/default/xui/en/floater_fs_money_tracker.xml,
//   newview/skins/default/xui/en/floater_moveview.xml,
//   newview/skins/default/xui/en/floater_pay.xml,
//   newview/skins/default/xui/en/floater_preferences_proxy.xml,
//   newview/skins/default/xui/en/floater_region_restarting.xml,
//   newview/skins/default/xui/en/floater_snapshot.xml,
//   newview/skins/default/xui/en/menu_conversation_log_view.xml,
//   newview/skins/default/xui/en/menu_hide_navbar.xml,
//   newview/skins/default/xui/en/panel_preferences_UI.xml,
//   newview/skins/default/xui/en/panel_preferences_graphics1.xml,
//   newview/skins/default/xui/en/panel_preferences_sound.xml,
//   newview/skins/default/xui/en/panel_volume_pulldown.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (FS:Ansariel, about 40 options),
//     PanteraPolnocy (FS:PP, menu, IM and notice options), Cinder Roxley
//     (FS:CR, flashing, mini-map, names, pose stand, stream list and
//     timestamp options), Beq Janus (FS:Beq, turn speed, rigged alpha
//     debug, environment and teleport options; sounds auto-unmute after a
//     patch by Rebecca Ashbourne), Liny Odell (FS:LO, home page, chat
//     window, Growl and teleport cancel options), Hecklezz (FS:TJ, help
//     buttons and IM opacity), minerjr (FS:minerjr, floating text
//     background), Kadah Coba (FS:KC, object IM flash, group notices in the
//     IM log), Zi Ree (FS:Zi, default Bento pose), Tonya Souther (FS:TS,
//     legacy names in tags), Selo Jacobus (FIRE-2434, unnamed objects
//     marked), Tinker (FS:TP, outfit list sort order), Holy Gavenkrantz
//     (patch provided, optional gesture completion), Satomi Ahn (patch
//     provided, name prediction), Zwagoth Klaar (patch provided, large
//     surface protection) and Arrehn Oberlander (FIRE-713, that protection
//     off by default)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Persistent user settings (JSON in the platform config directory).
//! Passwords are never stored.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub mod area_search;
pub mod autoresponse_account;
pub mod autotune;
pub mod backup;
mod chat_log;
pub mod draw_stepping;
mod hover_height;
pub mod interface_account;
pub mod registry;
pub mod stream_list;
mod test_hold;

/// Where a contact-set marker stands on an avatar (`ui/contact_markers.rs`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum MarkerAnchor {
    /// Above the name plate, or the head without one.
    #[default]
    AboveName,
    /// On the avatar's chest.
    Body,
}

/// Which floating texts get a background (FSHudTextShowBackground: off,
/// the hovered object's only, all).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum FloatingTextBackground {
    #[default]
    Off,
    Hovered,
    All,
}

/// A blocked resident's nearby chat (FSShowMutedChatHistory, fsfloaternearbychat.cpp):
/// hidden as in the Legacy Viewer by default; or kept in the nearby chat's
/// history only, either folded into one "n messages hidden" row that opens
/// on a click, or greyed, as the Legacy Viewer's option shows them. Never
/// above the chat bar, in a bubble, a sound, an alert or an unread count.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum BlockedChat {
    #[default]
    Hidden,
    Collapsed,
    Greyed,
}

/// Whose offers open in the middle of the view (`ui::gift_moment`,
/// `ui::teleport_moment`; the human's request, 2026-12-23), the others'
/// staying toasts. An Aurora addition: by default a stranger puts no picture
/// in the middle of the screen.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum MomentsFrom {
    Everyone,
    #[default]
    Friends,
    /// The partner of our profile only.
    Partner,
}

impl MomentsFrom {
    /// Whether the offers of a resident do. One whose name RLVa hides
    /// (`named` false) is not told to be a friend or the partner.
    pub fn includes(self, friend: bool, partner: bool, named: bool) -> bool {
        match self {
            MomentsFrom::Everyone => true,
            MomentsFrom::Friends => named && (friend || partner),
            MomentsFrom::Partner => named && partner,
        }
    }
}

/// What shows and hides the recent emojis' row from the chat fields
/// (Preferences › Chat; the human's request, 2026-12-01): a right click on
/// the emoji button, with no arrow (the default, the human's choice of
/// 2026-12-03); the small arrow before the emoji button, as the Legacy
/// Viewer always draws its `emoji_recent_panel_toggle_btn`; or neither, the
/// row left to the Preferences switches. The right click and neither are
/// Aurora's, not in the Legacy Viewer.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum RecentEmojisToggle {
    #[default]
    RightClick,
    Arrow,
    Off,
}

/// How the Conversations window looks (Preferences › Aurora): Aurora's
/// workspace (the default: a column of conversations, messages grouped by
/// author with their picture, `ui/chat/aurora.rs`), its compact variant (one
/// row per message, no pictures), a messenger's bubbles (`ui/chat/bubbles.rs`)
/// or the lines of Firestorm's conversations (the legacy style).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ChatStyle {
    #[default]
    Aurora,
    Compact,
    Bubbles,
    Legacy,
}

impl ChatStyle {
    /// Aurora's workspace (column, head, members, call stage): the two
    /// first styles. The others keep the window of tabs.
    pub fn workspace(self) -> bool {
        matches!(self, ChatStyle::Aurora | ChatStyle::Compact)
    }
}

/// Nearby chat belongs to the layout, unlike account-specific IM sessions.
/// Hidden: detached, its window closed or put away; each way to the nearby
/// chat shows that window again.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum NearbyChatWindow {
    #[default]
    Docked,
    Detached,
    Hidden,
}

/// Where the thumbnails of the open conversations stand (Preferences ›
/// Chat, `ui/chat/thumbnails.rs`): the Legacy Viewer's IM chiclets, shown
/// unless `FSDisableIMChiclets`. Beside the chat bar by default (the human's
/// choice of 2026-10-26; the Legacy Viewer keeps them at the top right).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ChatThumbnails {
    Off,
    #[default]
    ChatBar,
    TopRight,
}

/// How the Conversations list of the workspace styles marks a conversation with
/// unread messages, wide or narrowed to its rail of pictures (Preferences ›
/// Chat, `ui/chat/sidebar.rs`). Aurora's own list: Firestorm's tabs keep
/// their flash colour until read (FSFloaterIMContainer::startFlashingTab).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum UnreadMark {
    /// A short tick against the list's left edge.
    #[default]
    Tick,
    /// A grey wash behind the whole entry, rising and falling as a message
    /// arrives, then faint with no edge until read.
    Pulse,
    /// A grey glow round the entry's picture, the same way.
    Glow,
}

/// Which way the nearby chat lines over the world stand from the chat bar
/// they follow (Preferences › Chat, `ui::chat::LinesPlace`). Aurora's own:
/// the Legacy Viewer's console stays at the bottom left, its chat bar too.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ChatLinesDirection {
    /// Above the bar, or under it when there is more room there (a bar
    /// moved to the top of the screen).
    #[default]
    Auto,
    Up,
    Down,
}

/// The nearby chat bar (Preferences › Chat, #2696): at the bottom always,
/// only while it is used (the Legacy Viewer's `AutohideChatBar`, #1009), or
/// never, the Nearby tab of the Conversations window taking its place
/// (Aurora's: there Enter always shows the bar, `start_chat` in
/// indra/newview/llviewerinput.cpp).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ChatBar {
    #[default]
    Always,
    WhenTyping,
    ConversationsOnly,
}

impl ChatBar {
    /// The bar is not always on screen: the default dock keeps the
    /// Conversations button.
    pub fn hides(self) -> bool {
        self != ChatBar::Always
    }
}

/// Where web pages open, like `PreferredBrowserBehavior` and
/// `LLWeb::useExternalBrowser` in the Legacy Viewer.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum BrowserBehavior {
    SystemForAll,
    #[default]
    BuiltInForSecondLife,
    BuiltInForAll,
}

/// Where the islands show the favourites (Preferences › Interface,
/// "Favourites access"): a button of the place island and its menu (the
/// default), a row of pills under the islands, or a button of the dock and
/// its grid (`ui/bars/favorites.rs`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum FavoritesAccess {
    #[default]
    Menu,
    Row,
    Dock,
}

/// What the system island shows (its right click, "Show in island"),
/// as Firestorm's status bar menu shows or hides its parts
/// (menu_hide_navbar.xml); all shown by default.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SystemIsland {
    pub clock: bool,
    pub ping: bool,
    pub fps: bool,
    /// Media, music and volume.
    pub media: bool,
    /// The time the bars' clock shows; a left click on it switches to the
    /// other (#453, `ui/bars/clock.rs`).
    #[serde(deserialize_with = "clock_zone_or_slt")]
    pub clock_zone: ClockZone,
    /// The clock's seconds (the Legacy Viewer's FSStatusBarTimeFormat
    /// "Seconds" formats); on, as Aurora's clock always showed them.
    pub clock_seconds: bool,
    /// 12 or 24 hours, by default as the system's regional format.
    pub clock_format: ClockFormat,
}

/// A saved clock time: UTC, a choice of the clock's first version, and
/// anything unknown fall back to SLT rather than failing the whole file.
fn clock_zone_or_slt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ClockZone, D::Error> {
    Ok(match String::deserialize(d)?.as_str() {
        "Local" => ClockZone::Local,
        _ => ClockZone::Slt,
    })
}

impl Default for SystemIsland {
    fn default() -> Self {
        SystemIsland {
            clock: true,
            ping: true,
            fps: true,
            media: true,
            clock_zone: ClockZone::Slt,
            clock_seconds: true,
            clock_format: ClockFormat::Auto,
        }
    }
}

/// The time of the bars' clock: Second Life time (US Pacific) or the
/// computer's own.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClockZone {
    #[default]
    Slt,
    Local,
}

/// The time zone of the teleport history's days and hours (the Legacy
/// Viewer's FSTPHistoryTZ, SLT by default): UTC, Second Life time (US
/// Pacific) or the computer's own.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum HistoryZone {
    Utc,
    #[default]
    Slt,
    Local,
}

/// A saved history zone: anything unknown falls back to SLT rather than
/// failing the whole file.
fn history_zone_or_slt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<HistoryZone, D::Error> {
    Ok(match String::deserialize(d)?.as_str() {
        "Utc" => HistoryZone::Utc,
        "Local" => HistoryZone::Local,
        _ => HistoryZone::Slt,
    })
}

/// The hours of the bars' clock: as the system's regional format (Windows'
/// short time, LC_TIME elsewhere), 12 hours with AM / PM, or 24 hours.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClockFormat {
    #[default]
    Auto,
    H12,
    H24,
}

/// How notifications arrive (Preferences › Aurora): unrolled from the bell
/// at the right end of the navigation bar and folded back into it (the
/// default, `ui/notification_center.rs`), or as Firestorm's toasts stacked
/// apart from the bell (`ui/notifications.rs`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum NotificationsStyle {
    #[default]
    Aurora,
    Legacy,
}

/// Where the friends' online / offline toasts of Aurora's notification
/// center stand (Preferences › Chat › Toasts), in the room the bars leave
/// (`ui/notification_center/presence.rs`). Top right by default, under the
/// bell, waiting while its cards or its list are out; Firestorm's toasts
/// keep them in their own stack.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PresencePosition {
    TopLeft,
    TopCenter,
    #[default]
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl PresencePosition {
    pub const ALL: [PresencePosition; 6] = [
        PresencePosition::TopLeft,
        PresencePosition::TopCenter,
        PresencePosition::TopRight,
        PresencePosition::BottomLeft,
        PresencePosition::BottomCenter,
        PresencePosition::BottomRight,
    ];

    /// The toasts start from the top of the room and stack downwards, or
    /// from its bottom and stack upwards.
    pub fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    /// The name of the place in the preferences.
    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => aurora_i18n::tr!("ui-options-position-top-left"),
            Self::TopCenter => aurora_i18n::tr!("ui-options-position-top-center"),
            Self::TopRight => aurora_i18n::tr!("ui-options-position-top-right"),
            Self::BottomLeft => aurora_i18n::tr!("ui-options-position-bottom-left"),
            Self::BottomCenter => aurora_i18n::tr!("ui-options-position-bottom-center"),
            Self::BottomRight => aurora_i18n::tr!("ui-options-position-bottom-right"),
        }
    }

    /// The word of `AURORA_DEMO_PRESENCE` (`top-left` … `bottom-right`).
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "top-left" => Self::TopLeft,
            "top-center" => Self::TopCenter,
            "top-right" => Self::TopRight,
            "bottom-left" => Self::BottomLeft,
            "bottom-center" => Self::BottomCenter,
            "bottom-right" => Self::BottomRight,
            _ => return None,
        })
    }
}

/// How the world map lays out its controls: over a map filling the window
/// (the default), or in Firestorm's side panel next to the map (the legacy
/// style, Preferences › Aurora).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorldMapStyle {
    #[default]
    Aurora,
    Legacy,
}

/// The Destinations window: Aurora's own list of the guide's places
/// (`ui/destinations/aurora.rs`, the default), or the guide's web page as
/// the Legacy Viewer shows it (Preferences › Aurora). A grid whose guide is
/// a web page only shows that page in both.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum DestinationsStyle {
    #[default]
    Aurora,
    Legacy,
}

/// The photo mode: Aurora's viewfinder (the world full screen under a
/// camera's overlay, `ui::viewfinder`), Aurora's panel anchored on the
/// right, or the Legacy Viewer's floater (floater_snapshot.xml: a floating
/// window, the controls on the left, the preview on the right).
/// Preferences › Aurora.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PhotoWindowStyle {
    #[default]
    Aurora,
    Panel,
    Legacy,
}

/// The order of the landmarks in Aurora's "Places" (`ui/places/aurora.rs`):
/// last visit first (the default), by name, or newest landmark first.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlacesSort {
    #[default]
    Visit,
    Name,
    Created,
}

/// A column of the Region Tracker (`ui/region_tracker.rs`), in the order
/// shown.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum RegionTrackerColumn {
    #[default]
    Label,
    Maturity,
    Region,
    Avatars,
}

/// The Region Tracker's sort, kept between sessions as the Legacy Viewer's
/// `region_list` keeps it (`persist_sort_order`, saved in
/// `region_tracker_region_list_sortorder` by `LLScrollListCtrl`). Label
/// from A to Z by default (its `sort_column="0"`); `column` None is the
/// order the regions were saved in, which a third click on a header gives.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RegionTrackerSort {
    pub column: Option<RegionTrackerColumn>,
    pub descending: bool,
}

impl Default for RegionTrackerSort {
    fn default() -> Self {
        Self {
            column: Some(RegionTrackerColumn::Label),
            descending: false,
        }
    }
}

/// What a plain, Shift or Ctrl left click on another avatar's name plate
/// does (Preferences › Avatars). Each gesture chooses an avatar-menu action
/// independently; Nothing, the default, leaves the click to the world.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlateClick {
    #[default]
    Nothing,
    Profile,
    InstantMessage,
    OfferTeleport,
    Menu,
}

impl PlateClick {
    pub const ALL: [PlateClick; 5] = [
        PlateClick::Nothing,
        PlateClick::Profile,
        PlateClick::InstantMessage,
        PlateClick::OfferTeleport,
        PlateClick::Menu,
    ];
}

/// What the crash window does with a crash report (Preferences › Privacy).
/// It becomes a public GitHub issue in the tester's name, hence Ask by
/// default where the Legacy Viewer always sends to its own server
/// (llcrashlogger.cpp, CrashSubmitBehavior).
/// How many asset downloads may be under way at once (`aurora_net::AssetConnections`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum DownloadConnections {
    /// Adaptive, or limited when a network adapter known to lose its link
    /// under many connections is present (`net_adapters::needs_limited`).
    #[default]
    Automatic,
    /// Always follow the link (`fetch_pace.rs`), Aurora's fast default.
    Adaptive,
    /// Always the Legacy Viewer's bounded connections.
    Limited,
    /// The user's own number, `Settings::downloads_at_once`, on every grid.
    Custom,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum CrashReports {
    #[default]
    Ask,
    /// The crash window opens straight on the report to publish; it is still
    /// sent only once the tester has typed a description and clicked to
    /// publish it (`crash/window.rs`, `opens_on_preview`).
    Always,
    /// No sending from the window; the report stays on the PC.
    Never,
}

/// The look of the world's hover tips (Preferences › Interface): a bubble
/// next to the pointer, a card with the details and the actions (the
/// default), or a fixed readout in a corner.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum HoverTipForm {
    Bubble,
    #[default]
    Card,
    Readout,
}

impl HoverTipForm {
    pub const ALL: [HoverTipForm; 3] = [HoverTipForm::Bubble, HoverTipForm::Card, HoverTipForm::Readout];
}

/// The world's hover tips: what is under the pointer, object, avatar or
/// land (the Legacy Viewer's "Hover Tips" of panel_preferences_UI.xml).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HoverTips {
    /// ShowHoverTips (View › Show Tips, Ctrl+Shift+T). Off by default, the
    /// human's choice (2026-10-21); the Legacy Viewer's is on.
    pub enabled: bool,
    pub form: HoverTipForm,
    /// Avatar tips even with `enabled` off, objects and land then showing
    /// none (#2475; the Legacy Viewer has no such switch, its avatar tips
    /// follow ShowHoverTips alone). Off, so nothing changes for anyone.
    pub avatars: bool,
    /// ShowAllObjectHoverTip: every object, not only those that can be
    /// touched, paid, bought or have media (off, as in the Legacy Viewer).
    pub all_objects: bool,
    /// ShowLandHoverTip: the parcel under the pointer (off, as in the
    /// Legacy Viewer).
    pub land: bool,
    /// FSShowGroupTitleInTooltip: the avatars' group title above their name.
    pub group_titles: bool,
    /// Seconds the pointer rests before a tip shows (ObjectInspectorTooltipDelay
    /// and AvatarInspectorTooltipDelay, one setting here).
    pub delay: f32,
}

/// The longest hover tip delay of the preferences' slider (the Legacy
/// Viewer's delay sliders go to 6 s).
pub const MAX_HOVER_TIP_DELAY: f32 = 6.0;

impl Default for HoverTips {
    fn default() -> Self {
        HoverTips {
            enabled: false,
            form: HoverTipForm::Card,
            avatars: false,
            all_objects: false,
            land: false,
            group_titles: true,
            delay: 0.35,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum GridChoice {
    SecondLife,
    SecondLifeBeta,
    Custom,
}

/// Debug overlays (the Dev Toolbox's toggles), not saved: they reset at each launch.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DebugView {
    /// Complexity under the name tags, green to red (Firestorm FSTagShowARW).
    pub complexity_tags: bool,
    /// "Show transparency" (Ctrl+Alt+T,LLDrawPoolAlpha::sShowDebugAlpha).
    pub show_alpha: bool,
    /// ... rigged faces too (Firestorm sShowDebugAlphaRigged).
    pub show_alpha_rigged: bool,
    pub wireframe: bool,
    /// Object bounding boxes.
    pub bounds: bool,
    /// Bounding boxes colored by what the culling decided.
    pub culling: bool,
    /// Keep the culling view where it is (move around to see what it drops).
    pub freeze_culling: bool,
    pub lights: bool,
    /// Objects with glowing faces.
    pub glow_objects: bool,
    /// Glow amount view (red = glow x10).
    pub glow_view: bool,
    /// The shadow cascade each pixel reads, instead of the image.
    pub shadow_view: bool,
    /// The ambient occlusion alone, instead of the image.
    pub ao_view: bool,
    /// Magenta where the sort of the local lights by screen tile misses one.
    pub check_light_sets: bool,
    /// Magenta where the sort of the reflection probes misses one.
    pub check_probe_sets: bool,
    pub probes: bool,
    pub skeletons: bool,
    /// The avatars' hitboxes with the Legacy Viewer's Avatar Hitboxes parity
    /// (Developer › Render Metadata › Avatar Hitboxes): the avatar's own
    /// oriented box, half its scale in either direction. Visual parity only:
    /// picking still tests the fixed click box (see `scene::picking`).
    pub avatar_hitboxes: bool,
    /// Detail level of the objects around the pointer, with the distance
    /// and the radius it comes from (Firestorm: Develop › Render Metadata ›
    /// LOD Info).
    pub lod_info: bool,
    /// Dev Toolbox R3: every face tinted by the pass it is drawn in.
    pub pass_view: bool,
    /// Advanced › Rendering types: what is not drawn (the Legacy Viewer's
    /// render types, not saved there either).
    pub hidden_types: crate::scene::render_types::Hidden,
}

impl DebugView {
    /// One view at a time replaces the image: the one just turned on
    /// (`before`: the state the interface started from) turns the others
    /// off.
    pub fn keep_one_view(&mut self, before: &DebugView) {
        let turned_on = [
            self.glow_view && !before.glow_view,
            self.shadow_view && !before.shadow_view,
            self.ao_view && !before.ao_view,
        ];
        if let Some(kept) = turned_on.iter().position(|&on| on) {
            self.glow_view = kept == 0;
            self.shadow_view = kept == 1;
            self.ao_view = kept == 2;
        }
    }

    /// What the renderer is asked for.
    pub fn render(&self) -> aurora_render::DebugRender {
        aurora_render::DebugRender {
            shadows: self.shadow_view,
            ambient_occlusion: self.ao_view,
            check_light_sets: self.check_light_sets,
            check_probe_sets: self.check_probe_sets,
        }
    }

    /// An overlay drawn over the 3D view is on.
    pub fn any_overlay(&self) -> bool {
        self.bounds
            || self.culling
            || self.lights
            || self.glow_objects
            || self.probes
            || self.skeletons
            || self.avatar_hitboxes
            || self.lod_info
    }
}

/// The former look-at range slider's maximum, which meant no limit.
const FORMER_LOOK_AT_UNLIMITED: f32 = 64.0;

/// The conversation log window's view menu (menu_conversation_log_view.xml).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationLogView {
    /// CallLogSortOrder: by date (1, the default) or by name (0).
    pub by_date: bool,
    /// SortFriendsFirst (on).
    pub friends_first: bool,
    /// ShowBlockedConvHistory (off).
    pub show_blocked: bool,
}

impl Default for ConversationLogView {
    fn default() -> Self {
        ConversationLogView {
            by_date: true,
            friends_first: true,
            show_blocked: false,
        }
    }
}

/// The draw distance's range (m): the Legacy Viewer's Graphics slider
/// (RenderFarClip, panel_preferences_graphics1.xml, 32 to 1024). A region
/// sends what it allows of it (OpenSim's MaxDrawDistance, 512 by default).
pub const DRAW_DISTANCE_MIN: f32 = 32.0;
pub const DRAW_DISTANCE_MAX: f32 = 1024.0;
/// The frame rate limit's range (images per second): the slider of
/// Preferences › Graphics, and what the `fps` chat command keeps to. The
/// settings file and `--fps-limit` go up to 500 (`Settings::sanitize`).
pub const FPS_LIMIT_MIN: u32 = 10;
pub const FPS_LIMIT_MAX: u32 = 360;
/// The nearest reach of the automatic reflection probes (`probe_range`).
pub const PROBE_RANGE_MIN: f32 = 32.0;
/// The reflection probes' refresh rate range (captures a second): the slider
/// of Preferences › Graphics (`probe_refresh`). The default is the pace the
/// Second Life viewer draws at 60 fps: one probe face a frame, with no
/// setting.
pub const PROBE_REFRESH_MIN: u32 = 5;
pub const PROBE_REFRESH_MAX: u32 = 60;
pub const PROBE_REFRESH_DEFAULT: u32 = 60;

/// ToastGap's default (settings.xml) and its slider's top
/// (panel_preferences_UI.xml).
pub const TOAST_GAP: f32 = 7.0;
pub const TOAST_GAP_MAX: f32 = 30.0;

/// A gap between toasts as the toasts use it: whole points, 0 to 30, the
/// default for a value that is not a number.
pub fn toast_gap(gap: f32) -> f32 {
    if gap.is_finite() {
        gap.round().clamp(0.0, TOAST_GAP_MAX)
    } else {
        TOAST_GAP
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub update_mode: crate::updater::Mode,
    /// Stable releases only, or also the betas built every night
    /// (Preferences › Language and updates).
    pub update_channel: aurora_updater::feed::Channel,
    /// How often a running viewer looks for a new version again, after the
    /// check at launch (Preferences › Language and updates); a new one shows
    /// a notice. Aurora only: the Legacy Viewer checks at launch.
    pub update_check_interval: crate::updater::Interval,
    pub ignored_update: String,
    /// When this installation first saw the minimum supported version that
    /// is above it: its grace period to sign in counts from there (#3014).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_grace: Option<crate::updater::GraceStart>,
    pub area_search: area_search::AreaSearch,
    pub crash_reports: CrashReports,
    /// Firestorm Language: default follows the OS.
    pub language: String,
    /// Firestorm LanguageIsPublic, exposed through llGetAgentLanguage.
    pub language_is_public: bool,
    /// The interface uses `custom_language_file` instead of `language`
    /// (an Aurora addition, language_file.rs).
    pub custom_language: bool,
    /// The Fluent catalog file chosen for the interface, "" for none: read
    /// at startup (language_file.rs). A path of this PC.
    pub custom_language_file: String,
    /// The Legacy Viewer's FSBrowserHomePage: the page the built-in web browser (toolbar
    /// button) opens on (Preferences › Network and cache).
    pub browser_home_page: String,
    /// PreferredBrowserBehavior (Preferences › Network and cache).
    pub browser_behavior: BrowserBehavior,
    /// Alpha feedback shortcut; Help and login remain available.
    pub show_bug_report: bool,
    /// The floating Stand / Stop flying / Flycam buttons over the world
    /// (Preferences › Layout; on by default, like the Legacy Viewer's
    /// panel). Off: the panel never shows, the menus still stand or land.
    pub show_stand_fly_panel: bool,
    /// ShowHUDAttachments, enabled by default in Firestorm.
    pub show_huds: bool,
    /// sunbeacon / moonbeacon: a line from the avatar towards the sun or
    /// the moon ("Show Beacon" of the Sun & Moon tab).
    pub sun_beacon: bool,
    pub moon_beacon: bool,
    pub beacons: crate::world::beacons::Beacons,
    /// The Director's recording: the film's format, quality and rate, and
    /// the ffmpeg chosen by hand (`recorder.rs`).
    pub director_record: crate::recorder::Options,
    pub world_overlays: crate::world::beacons::Overlays,
    /// Debug overlays (not saved).
    #[serde(skip)]
    pub debug: DebugView,
    /// DebugSettingsHideDefault: the Debug Settings window lists the changed
    /// settings only.
    pub debug_settings_changed_only: bool,
    /// The "ignore" of the DebugSettingsWarning notification.
    pub debug_settings_warning_ignored: bool,
    /// The Dev Toolbox's arrangement (Customize); None: the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_toolbox: Option<crate::dev_toolbox::tools::Layout>,
    /// Local construction preferences and layout, shared by every account.
    pub build: crate::build::BuildSettings,
    /// Camera (Firestorm "Move & View › View").
    pub camera: crate::camera::CameraSettings,
    /// The crosshair in mouselook (ShowCrosshairs; #1166).
    pub crosshair: crate::ui::crosshair::Settings,
    /// Size and appearance of the ordinary mouse pointer.
    pub pointer: crate::cursors::Preferences,
    /// LLViewerJoystick: device, axis mapping and separate avatar/flycam tuning.
    pub joystick: crate::joystick::Settings,
    pub gamepad: crate::joystick::Settings,
    /// Game Controls: GameControlData and the controller's action mappings
    /// (the LL viewer's "GameControl" setting).
    pub game_control: crate::game_control::Settings,
    /// Pre-split profile awaiting device classification after an upgrade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_legacy_gamepad: Option<crate::joystick::Settings>,
    /// Ground foot geometry after wearing/detaching a body attachment.
    pub auto_hover_height: bool,
    /// What the second camera frames (View › Second camera, Aurora's own).
    pub second_camera_framing: crate::camera::second::Framing,
    /// Fixed adjustment added to each automatic grounding estimate (metres).
    pub auto_hover_offset: f32,
    /// Seconds our avatar takes to glide between its standing and crouching
    /// heights (Hover Height › Crouching; 0 jumps). Aurora's own.
    pub crouch_hover_glide: f32,
    /// None keeps the former shared hover options until the first login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hover_height_accounts: Option<std::collections::HashMap<uuid::Uuid, hover_height::Preferences>>,
    /// Runtime hover options belong to this account after login.
    #[serde(skip)]
    pub(crate) hover_height_account: Option<uuid::Uuid>,
    /// Contacts window (Friends / Groups / Contact sets).
    pub contacts: crate::ui::contacts::ContactsSettings,
    /// Radar of the People window.
    pub radar: crate::ui::people::RadarSettings,
    /// Friends tab of the People window.
    pub friends_list: crate::ui::people::FriendsSettings,
    pub inventory: crate::ui::inventory::InventoryPreferences,
    pub texture_library: crate::ui::texture_library::Preferences,
    pub gestures: crate::ui::gestures::Settings,
    pub imports: crate::imports::Preferences,
    pub ao: crate::ao::Settings,
    /// Requested position lock and options, independent for each avatar.
    pub bridge: std::collections::HashMap<uuid::Uuid, crate::world::bridge::Preferences>,
    pub movements: std::collections::HashMap<uuid::Uuid, crate::movement::Preferences>,
    /// Show Friends Only and keeping it after a teleport, for each account
    /// (FSRenderFriendsOnly, FSRenderFriendsOnlyPersistsTP: per-account settings).
    pub friends_only: std::collections::HashMap<uuid::Uuid, crate::world::friends_only::Preferences>,
    /// Accounts whose radio was explicitly switched on. Only the intent is
    /// remembered across logins (#2514), never a parcel or manual stream URL.
    pub parcel_music_accounts: std::collections::HashSet<uuid::Uuid>,
    /// Photo window (Firestorm's snapshot floater settings).
    pub snapshot: crate::snapshot::Settings,
    /// The world look (Preferences › Graphics › Image): a stack of looks of
    /// its own on the 3D view, apart from the photos' (`snapshot::looks`).
    pub world_look: crate::snapshot::looks::WorldLook,
    /// Depth of field (Preferences › Graphics).
    pub dof: crate::dof::Settings,
    /// Motion blur (Preferences › Graphics), Aurora's own.
    pub motion_blur: crate::motion_blur::Settings,
    pub shape_show_hints: bool,
    pub shape_height_feet: bool,
    /// AppearanceCameraMovement (llpaneleditwearable.cpp): frame the edited
    /// body part automatically. Independent of the customise animation.
    pub appearance_camera_movement: bool,
    /// The appearance editors stand our avatar up and play the customise
    /// animation, which turns it to face the camera (on, as the Legacy
    /// Viewer always does; Preferences › Avatars › Animations). Off, our
    /// avatar keeps its pose. Camera framing is controlled independently.
    pub customize_animation: bool,
    /// FSPlayDefaultBentoAnimation: a priority 0 Bento pose plays under
    /// every other animation, so hands, mouth, wings and tail fall back to
    /// a natural pose instead of staying stuck where the last animation
    /// left them (off, as in the Legacy Viewer; Preferences › Avatars ›
    /// Animations).
    pub bento_idle: bool,
    pub script_editor: crate::ui::scripts::settings::ScriptSettings,
    pub username: String,
    pub remember_username: bool,
    /// The saved account of the last login, as (login URI, lowercase user
    /// name): the login screen selects it first (UserLoginInfo, written by
    /// FSPanelLogin::onClickConnect and selected by
    /// FSPanelLogin::addUsersToCombo, indra/newview/fspanellogin.cpp).
    /// Browsing the cards changes `username`, never this; it is not saved
    /// when the user name is not remembered.
    pub last_login: Option<(String, String)>,
    /// Remember the password (its login hash, in the system credential
    /// store; Firestorm "Remember password"). Off by default.
    pub remember_password: bool,
    pub grid: GridChoice,
    pub custom_login_uri: String,
    /// Saved grid metadata, independent of the account catalogue.
    pub grids: Vec<crate::grids::Grid>,
    /// The login servers (`aurora_net::login::unencrypted_server`) the user
    /// agreed to log in to over plain http, asked once each. "Reset
    /// everything" forgets them: the question comes back.
    pub unencrypted_logins: Vec<String>,
    pub start_location: String,
    pub start_region: String,
    pub draw_distance: f32,
    /// FSRenderFarClipStepping: after the login and a teleport to another
    /// region, the draw distance starts at 32 m and doubles every
    /// `draw_distance_stepping_interval` seconds (settings/draw_stepping.rs;
    /// off).
    pub draw_distance_stepping: bool,
    /// FSRenderFarClipSteppingInterval: 20 s, 5 to 30 (Debug Settings only).
    pub draw_distance_stepping_interval: u32,
    /// The steps under way; the file keeps the user's draw distance.
    #[serde(skip)]
    pub draw_stepping: Option<draw_stepping::Stepping>,
    /// Autotune, the Performance window's target frame rate
    /// (settings/autotune.rs; off).
    pub autotune: autotune::Config,
    /// The user's draw distance and avatars in full while Autotune holds the
    /// live ones: never saved, they are what is written in their place.
    #[serde(skip)]
    pub autotune_hold: Option<autotune::Hold>,
    /// The user's values where the test variables of this launch
    /// (`AURORA_*`) hold others (settings/test_hold.rs): never saved, they
    /// are what is written in their place.
    #[serde(skip)]
    pub test_hold: Option<test_hold::TestHold>,
    /// The GPU to draw with (Preferences › Graphics; #894): empty for the
    /// automatic choice (discrete first), or the adapter's name; read at
    /// startup (`aurora_render::adapter_choice`), `AURORA_GPU` overrides it.
    pub gpu_adapter: String,
    /// The graphics driver whose "out of date" warning the user dismissed
    /// on the login screen (`gpu_driver::Notice::key`): a newer driver that
    /// is still too old warns again.
    pub gpu_driver_dismissed: String,
    /// Let other programs' overlay layers (Steam overlay, RivaTuner, Epic…)
    /// into the viewer (Preferences › Graphics); off: kept out at startup
    /// (`aurora_render::vulkan_layers`), read by `allow_overlays_at_start`.
    pub allow_overlays: bool,
    pub vsync: bool,
    /// Direct presentation (Preferences › Graphics › Smoothness; off): with
    /// vsync off, on Windows with an NVIDIA card, the window leaves the
    /// driver's slow path and may tear (aurora-render's present.rs
    /// `VsyncFirst`). `AURORA_DIRECT_PRESENT` forces it for a launch.
    pub direct_present: bool,
    pub shadows: bool,
    pub force_midday: bool,
    /// Local time of day: 0 shared (region EEP), 1 sunrise, 2 noon, 3 sunset, 4 midnight.
    pub time_of_day: u8,
    /// Crossfade (s) of manual environment changes: selector, presets
    /// (Firestorm FSEnvironmentManualTransitionTime, 0 = instant).
    pub env_manual_transition: f32,
    /// Keep the local environment from one session to the next (Firestorm
    /// EnvironmentPersistAcrossLogin, on).
    pub env_persist: bool,
    /// The weather of this viewer (the Environment window's "Weather").
    pub weather: crate::weather::WeatherSettings,
    /// Sky, water and day cycle lists A–Z instead of the inventory's order
    /// (an Aurora switch on the lists, off: the order since #812; the
    /// Legacy Viewer's lists are always by name).
    pub env_lists_by_name: bool,
    /// The waves of enhanced water (the Aurora Weather window's "Sea").
    pub sea: crate::weather::sea::SeaSettings,
    /// Which stars the night sky shows: the real sky over Paris (Aurora's
    /// default) or the Legacy Viewer's random stars (world/night_sky.rs).
    pub night_sky: crate::world::night_sky::NightSky,
    /// Where on Earth the real sky is seen from (Paris by default).
    pub night_sky_place: crate::world::night_sky::SkyPlace,
    /// Its latitude (degrees north): the preset's, or the one typed for
    /// Custom.
    pub night_sky_latitude: f32,
    /// Its longitude (degrees east), the same way; it counts with the real
    /// time only.
    pub night_sky_longitude: f32,
    /// What sets the real sky's hour: the region's sun (default) or the
    /// clock.
    pub night_sky_hour: crate::world::night_sky::StarHour,
    /// Brightness of the real stars, 0.5 to 4 times the catalogue's.
    pub night_sky_gain: f32,
    /// Brightness of the real sky's Milky Way, 0 (hidden) to 2 times its
    /// map's light.
    pub night_sky_milky_way: f32,
    pub exposure: f32,
    /// Contrast adaptive sharpening (Firestorm RenderCASSharpness, 0.4).
    pub sharpen: f32,
    /// Glow of faces with a glow value (Firestorm RenderGlow, on).
    pub glow: bool,
    /// Aurora's bloom around the bright parts of the image (the Legacy
    /// Viewer has none): off by default.
    pub bloom: bool,
    /// The share of the light over the threshold it spreads (0.05 to 1).
    pub bloom_strength: f32,
    /// Planet curvature (aurora_render::curvature, Aurora's own; the
    /// Legacy Viewer draws the regions flat): off by default.
    pub planet_curvature: bool,
    /// The planet's radius (km), the Earth's by default.
    pub planet_radius_km: f32,
    /// Far terrain (far_terrain/, Aurora's own): the land past the draw
    /// distance, where Firestorm shows fog. Off by default, experimental.
    pub far_terrain: bool,
    /// How far it goes (km).
    pub far_terrain_km: f32,
    /// Light copies of the objects of the regions seen, on the far terrain
    /// (far_terrain/objects.rs). Off by default, experimental.
    pub far_objects: bool,
    /// GPU occlusion culling: objects hidden behind others are not drawn
    /// (Firestorm UseOcclusion, on by default). Renamed from `gpu_occlusion`
    /// (off while it cost more than it saved) so that saved settings take
    /// the new default.
    pub occlusion_culling: bool,
    pub lod_factor: f32,
    /// A level of detail of a mesh that its creator left nearly empty, or as
    /// heavy as the high level, is replaced by one Aurora generates from the
    /// mesh (scene/meshes.rs, `aurora_assets::mesh_lod`). The Legacy Viewer
    /// draws every level as uploaded. Off by default while it is marked
    /// experimental (the human's request, 2026-12-09; it was on by default
    /// from 2026-11-17 until then).
    pub lod_repair: bool,
    /// A mesh with a dense high level is drawn from a lighter version that
    /// Aurora generates from it while the object does not fill the screen
    /// (`scene::high_band`), and as uploaded up close. The Legacy Viewer has
    /// one high level. On by default (the human's request, 2026-12-22; off
    /// from 2026-12-09 until then), and still marked experimental.
    pub lod_lighten: bool,
    /// With `lod_lighten`, what an avatar wears is drawn as uploaded while
    /// the avatar stands closer than `lod_worn_distance`; off, from its
    /// lighter version at any distance (`Scene::worn_near`). Aurora's own;
    /// on by default (the human's request, 2026-11-17).
    pub lod_worn_original: bool,
    /// That distance, in metres (`scene::WORN_NEAR` by default, within
    /// `scene::WORN_NEAR_BOUNDS`).
    pub lod_worn_distance: f32,
    /// The test bar of these optimizations at the bottom of the screen
    /// (app/lod_repair_bar.rs): their switches, a flash of the objects each
    /// one changes and what each combination costs. Off by default (the
    /// human's request, 2026-12-09); `AURORA_LOD_REPAIR_BAR=1` shows it for
    /// a launch.
    pub lod_test_bar: bool,
    /// Smooth level-of-detail changes (scene/lod_fade.rs, Aurora's own): a
    /// short dithered cross-fade from an object's old level to its new one,
    /// and a margin before it takes a coarser one. The Second Life viewer,
    /// Firestorm and Alchemy swap at once, with no margin. On by default;
    /// `AURORA_LOD_FADE=0|1` overrides it for a launch.
    pub smooth_lod: bool,
    /// RenderTreeLODFactor: the detail of Linden trees at a distance; 0 draws
    /// no tree nor grass (scene/tree_detail.rs). Preferences › Graphics
    /// "Trees", 0 to 1 (the Legacy slider starts at 0.125); the levels set
    /// 0 (Potato), 0.5 or 1 (Deluxe), as its featuretable.
    pub tree_lod_factor: f32,
    /// Objects fade at the edge of the draw distance instead of popping
    /// (scene/edge_fade.rs, Aurora's own: the Second Life viewer, Firestorm
    /// and Alchemy have no such fade). On by default since version 50 (a
    /// founder's decision, 2026-12-08); no graphics level sets it, as
    /// `smooth_lod`.
    pub object_fade: bool,
    /// Texture memory sized from the detected video memory (else `texture_budget_mb`).
    pub texture_budget_auto: bool,
    pub texture_budget_mb: u32,
    /// The largest side, in pixels, ordinary world textures are loaded at
    /// (the Legacy Viewer's RenderMaxTextureResolution: 512, 1024 or 2048,
    /// 2048 by default): `TextureStreamer::max_resolution`.
    pub max_texture_resolution: u32,
    /// Start new world textures at lower detail during busy arrivals or
    /// fast movement. Aurora's own, independent of the graphics level:
    /// 0 automatic, 1 always, 2 off.
    pub adaptive_texture_loading: u8,
    /// Give scenery textures priority over other avatars and their outfits.
    /// Independent of adaptive texture loading, off by default.
    pub prioritize_world_textures: bool,
    /// Full PBR materials on objects and terrain. Potato keeps base color and alpha
    /// and skips the secondary texture maps to save video memory.
    pub pbr_enabled: bool,
    /// The windows' scale (Preferences › Interface › Windows): egui's zoom,
    /// so everything that is not a bar follows it (windows, dialogs,
    /// notifications, the overlays over the world). Firestorm has a single
    /// UIScaleFactor for the whole interface.
    pub ui_scale: f32,
    /// The bars' scale: the top bar, the toolbars, the dock, the chat bar and
    /// the menus they open, drawn at `bar_scale / ui_scale` of the windows'
    /// zoom (`ui::bar_scale`). Aurora's own: Firestorm scales its toolbars
    /// with the rest. Version 49 gives it the scale a file had.
    pub bar_scale: f32,
    /// Firestorm UsePieMenu. Keep Aurora's existing list menu by default.
    pub use_pie_menu: bool,
    /// Independent arrangements for land, objects, avatars, attachments and HUDs.
    pub world_context_menus: crate::ui::context::Preferences,
    pub particle_filters: crate::world::particle_filters::ParticleFilters,
    /// Windows snap to each other and to the edges while they are moved or
    /// resized (Firestorm SnapEnabled, on).
    pub snap_windows: bool,
    /// Stops at the left, right and bottom edges of the viewer are off by
    /// default, as in Firestorm (LLFloaterView::adjustToFitScreen lets a
    /// floater dragged by the user go partly off screen). Windows may cross
    /// those edges with their title bars within reach (`ui::layout::Edges`).
    /// The top edge always stops them. A file keeps the stops it holds.
    pub windows_stop_left: bool,
    pub windows_stop_right: bool,
    pub windows_stop_bottom: bool,
    /// Which buttons the windows' title bars show, for every window and for
    /// one kind of window (Preferences › Layout › Window title bars, and the
    /// title bar's right-click menu; `ui::widgets::title_buttons`). Empty:
    /// every button shown, as in Firestorm, whose FSHideHelpButtons (off)
    /// hides the help button alone. The close cross is never hidden.
    pub title_buttons: crate::ui::widgets::title_buttons::TitleButtons,
    /// A window whose title bar is dragged past the viewer's edge becomes a
    /// window of its own, outside the viewer's (`outside.rs`); off, it
    /// slides off the screen as in Firestorm, where a floater never leaves
    /// the viewer. Aurora's own; off by default since 2026-12-15 (human
    /// request: Firestorm's way unless the user turns it on; it was on from
    /// the switch of 2026-12-03 until then). Every earlier file turns it off
    /// once (settings version 54), a choice made since stays. The title
    /// bar's button sends a window outside either way.
    pub windows_tear_off: bool,
    /// Performance opens with the session (Preferences › General, off):
    /// the user's choice only, not the window's state at exit. Off, the
    /// frame rate of the bars opens it.
    pub show_perf: bool,
    /// Conversations and the mini-map open with the session: the window's
    /// last open or close, or the switch of Preferences › Layout › Startup
    /// turned since (`ui::StartupWindows`).
    pub show_chat: bool,
    pub show_minimap: bool,
    /// Nearby-chat docking and visibility; geometry stays in ui_layout.ron.
    pub nearby_chat_window: NearbyChatWindow,
    /// LLFloaterCamera / LLFloaterMove save_visibility (their floater XML).
    pub show_camera_controls: bool,
    pub show_movement_controls: bool,
    /// FSUseStandalonePlaceDetailsFloater: landmarks, place links and history
    /// entries open in their own window instead of the Places window.
    pub standalone_place_details: bool,
    /// FSInspectColumnConfig: columns of the Inspect window's Details table (ui/inspect).
    pub inspect_columns: u32,
    /// The same for what an avatar wears.
    pub inspect_avatar_columns: u32,
    /// The 3D views have a light ground.
    pub stage_light: bool,
    /// LandmarksSortedByDate: the Landmarks tab of Places sorted by date.
    pub landmarks_by_date: bool,
    /// FSTPHistoryTZ: the time zone of the teleport history's days, chosen
    /// in its menu (`ui/places.rs`).
    #[serde(deserialize_with = "history_zone_or_slt")]
    pub tp_history_zone: HistoryZone,
    /// Ask before a teleport to a landmark, a history entry or a place link
    /// (TeleportFromLandmark, TeleportToHistoryEntry, TeleportViaSLAPP; the
    /// box "Do not show again" of the confirmation turns it off). Firestorm
    /// keeps one "ignore" per notification: one setting here for the three.
    pub confirm_teleports: bool,
    /// Ask before a Hypergrid teleport that leaves worn items behind: with
    /// OpenSim's suitcase, another grid loads only what is in My Suitcase
    /// (`world::suitcase`). Not a Legacy Viewer setting; its box "Do not
    /// show again" turns it off.
    pub warn_hypergrid_suitcase: bool,
    /// SettingsMakeNoTrans is asked (its "ignore" box turns it off; shown
    /// by default like the notification).
    pub confirm_no_transfer_settings: bool,
    /// ChangeObjectBonusFactor is asked before Region / Estate sends a new
    /// object bonus (its "ignore" box turns it off; shown by default).
    pub confirm_object_bonus: bool,
    /// The object menu asks before "Return" (ReturnToOwner), "Drop"
    /// (AttachmentDrop) and the script actions on a selection
    /// (ConfirmScriptModify); their "ignore" boxes turn these off.
    pub confirm_return_to_owner: bool,
    pub confirm_attachment_drop: bool,
    pub confirm_script_modify: bool,
    /// ConfirmCloseAll when an open IM has an active voice call.
    pub confirm_close_all_ims: bool,
    /// The Marketplace listings ask before a move from the inventory
    /// (ConfirmMerchantMoveInventory), a change to an active listing
    /// (ConfirmMerchantActiveChange), a version folder leaving its place
    /// (ConfirmMerchantClearVersion), a listing folder moved or deleted
    /// (ConfirmListingCutOrDelete) and an unlist (ConfirmMerchantUnlist);
    /// their "ignore" boxes turn these off. All on by default.
    pub confirm_merchant_move: bool,
    pub confirm_merchant_active_change: bool,
    pub confirm_merchant_clear_version: bool,
    pub confirm_merchant_listing_delete: bool,
    pub confirm_merchant_unlist: bool,
    /// RegionCheckTextureHeights: Region / Estate asks before sending
    /// elevation ranges whose low end is above the high one ("Don't ask"
    /// turns it off; on by default).
    pub region_check_texture_heights: bool,
    /// Ask before a payment above `payment_confirm_threshold` L$
    /// (FSConfirmPayments, on by default).
    pub confirm_payments: bool,
    /// FSPaymentConfirmationThreshold: 200 L$ by default.
    pub payment_confirm_threshold: i32,
    /// The money tracker records the payments even while it is closed
    /// (FSAlwaysTrackPayments, off by default).
    pub always_track_payments: bool,
    /// Preferences › Chat › Conversations: whose direct payment to us opens
    /// their conversation on its card (#1198, #2638); otherwise it shows
    /// there only when it is open. Friends by default.
    pub payment_received_opens: crate::world::payments::Opens,
    /// The former switch, read once: on was a friend's payment received.
    #[serde(rename = "payment_opens_conversation", skip_serializing)]
    pub(crate) former_payment_opens_conversation: Option<bool>,
    /// Preferences › Chat › Conversations: whose conversation our own direct
    /// payment opens on its card (#1198, #2638); otherwise it shows there
    /// only when it is open. Never by default.
    pub payment_sent_opens: crate::world::payments::Opens,
    /// The former switch, read once: on was any resident we paid.
    #[serde(rename = "payment_sent_opens_conversation", skip_serializing)]
    pub(crate) former_payment_sent_opens_conversation: Option<bool>,
    /// Preferences › Chat › Notifications: sales, objects paid, a group's
    /// money and other L$ that are not a resident's direct payment show a
    /// toast (#2675). Off by default, where the Legacy Viewer's
    /// NotifyMoneyChange and NotifyMoneyReceived are on: the row under the
    /// balance says it without covering the world, and a busy seller would
    /// get one toast per sale.
    pub notify_money_received: bool,
    /// Preferences › Chat › Notifications: a resident's direct payment with
    /// no card shows a toast (NotifyMoneyChange and NotifyMoneyReceived, on
    /// by default, #2675).
    pub notify_direct_payment: bool,
    /// A direct payment's toast only above `notify_direct_threshold` L$.
    pub notify_direct_above: bool,
    pub notify_direct_threshold: i32,
    /// A sale's toast only above `notify_money_threshold` L$.
    pub notify_money_above: bool,
    pub notify_money_threshold: i32,
    /// Preferences › Layout › Bars and the balance's right click: L$
    /// received (or bought) show under the balance, in green, before they
    /// join it (`ui/balance_gains.rs`, Aurora's own, on by default).
    pub balance_shows_received: bool,
    /// The same for L$ spent, in red.
    pub balance_shows_spent: bool,
    /// Mini-map and world map options (Firestorm MiniMap* / Map* settings).
    pub maps: MapSettings,
    /// "Search": last tab, rating boxes and land limits.
    pub search: crate::world::search::SearchSettings,
    /// Other panels open at exit (restored at startup) and the People tab.
    pub show_people: bool,
    pub people_tab: u8,
    pub show_inventory: bool,
    pub show_appearance: bool,
    /// Crop outfit gallery previews to fill their frames (off: fit the whole image).
    pub appearance_fill_previews: bool,
    /// The order of the Favorite Wearables list (FSWearableFavoritesSortOrder).
    pub wearable_favorites_sort: crate::world::wearable_favorites::SortOrder,
    /// The Favorite Wearables' custom orders (`SortOrder::Custom`), per
    /// account: for each view, its originals in the order dragged.
    pub wearable_favorites_order: std::collections::HashMap<uuid::Uuid, crate::world::wearable_favorites::Orders>,
    /// The Appearance tab shown at exit (gallery, outfit list, worn), shown
    /// again at the next start, as the Legacy Viewer's `LastAppearanceTab`.
    pub appearance_tab: u8,
    /// The order of the Appearance outfits (FSOutfitListSortOrder and
    /// OutfitGallerySortOrder, saved like them).
    pub appearance_outfit_sort: crate::world::outfit_folders::Sort,
    pub show_ao: bool,
    /// Loading / teleport screens show the last view, blurred.
    pub loading_backdrop: bool,
    pub mouse_sensitivity: f32,
    pub window_width: u32,
    pub window_height: u32,
    /// Last window position (outer, physical pixels) and maximized state
    /// (Firestorm WindowX / WindowY / WindowMaximized). A first launch opens
    /// maximized (`window_starts_maximized`).
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_maximized: bool,
    /// Last monitor identity/geometry for restoring this PC's main window.
    pub window_display: Option<crate::window_display::SavedDisplay>,
    /// Last monitor/position for each detached interface window on this PC.
    #[serde(deserialize_with = "crate::window_display::read_outside_placements")]
    pub outside_window_placements: crate::window_display::OutsidePlacements,
    /// Recover the viewer and detached-window placements when displays change.
    pub window_display_recovery: bool,
    /// Start in a borderless window covering the current monitor.
    pub window_fullscreen: bool,
    /// Legacy single-account authorization, read once for migration only,
    /// and written back to the file alone until the credential store has
    /// taken it (`file_value`).
    #[serde(skip_serializing)]
    pub mfa_hash: String,
    /// The account (login URI, user name in lower case) `mfa_hash` belongs
    /// to: the one the file named when it was read without this field
    /// (`finished`), kept through account switches so that it goes to that
    /// account's store entry only (`legacy_mfa_for`).
    #[serde(default, skip_serializing)]
    pub mfa_hash_for: Option<(String, String)>,
    pub font: String,
    pub font_scale: f32,
    /// Text size of the conversations, independent of `font_scale`
    /// (ChatFontSize, Preferences › Chat; 1.0 is the Legacy Viewer's Medium):
    /// their messages, names and times, the chat lines over the world and
    /// the chat fields. A multiplier in the limits of the interface's text
    /// size rather than the Legacy Viewer's four steps.
    pub chat_font_scale: f32,
    /// The times of the nearby chat's lines and of its cards over the world
    /// (FSShowTimestampsNearbyChat, on; Preferences › Chat › Nearby chat).
    pub chat_timestamps_nearby: bool,
    /// The times of the conversations' lines, private and group
    /// (FSShowTimestampsIM, on; Preferences › Chat › Conversations).
    pub chat_timestamps_im: bool,
    /// The former single switch, read once: its choice goes to both.
    #[serde(rename = "chat_timestamps", skip_serializing)]
    pub(crate) former_chat_timestamps: Option<bool>,
    /// The channel selector of the nearby chat's field (FSShowChatChannel,
    /// off by default; Preferences > Chat). "/n" before the text works
    /// without it.
    pub show_chat_channel: bool,
    /// The emojis used last as a row above the chat fields (Preferences >
    /// Chat; off, the human's choice of 2026-11-10; no room before a first
    /// emoji is sent).
    pub show_recent_emojis: bool,
    /// The same row with the Legacy chat style: off, as the Legacy Viewer's
    /// row starts closed behind its arrow (the human's choice, 2026-11-09).
    pub show_recent_emojis_legacy: bool,
    /// What shows and hides that row from the chat bar and both
    /// Conversations composers: a right click on their emoji button (the
    /// default), their arrow, or neither (Preferences > Chat, both chat
    /// styles; `RecentEmojisToggle`).
    pub recent_emojis_toggle: RecentEmojisToggle,
    /// Our own objects' script errors in the nearby chat, with a red
    /// warning sign, instead of opening the Script debug window, which
    /// still keeps them (ShowScriptErrorsLocation 0; on, the human's choice
    /// for #1263, the window in the Legacy Viewer; Preferences > Chat).
    pub script_errors_in_chat: bool,
    /// They are also said on `script_errors_channel` (off; #1263, not in
    /// the Legacy Viewer).
    pub script_errors_to_channel: bool,
    pub script_errors_channel: i32,
    /// What objects say in the nearby chat on one small row like the
    /// viewer's notices (#475, off by default; Preferences > Chat). Not in
    /// the Legacy Viewer.
    pub compact_automated_chat: bool,
    /// An emote ("/me waves") joins its sender's group under one header in
    /// the Aurora style, instead of standing alone (off by default;
    /// Preferences > Chat). An Aurora option; the Legacy Viewer always groups
    /// emotes.
    pub group_emotes: bool,
    /// The username beside the sender's display name on the message lines
    /// of the nearby chat and every conversation, in every chat style
    /// (Preferences › Chat), and in the other names chat paints
    /// (`World::chat_name`). Off, they show the display name alone;
    /// the name tags and a conversation's top bar keep it, as Avatars ›
    /// Names says. An Aurora option, off by default (the human's decision of
    /// 2026-12-03: shorter headers): Firestorm has no such switch, its chat
    /// header follows the name tags' NameTagShowUsernames alone, on by
    /// default (FSChatHistoryHeader, fschathistory.cpp). A settings file
    /// without the key takes the default, so an update hides them too.
    pub chat_show_usernames: bool,
    /// With it, the system lines of the conversations (calls, automatic
    /// replies) too (off, the human's choice of 2026-10-24).
    pub compact_im_system_lines: bool,
    /// With it, a compact line holding a keyword still alerts: sound and
    /// "Keyword alert" (#6291; off, so #741's quiet stays the default). Not in
    /// the reference viewers: Firestorm, which has no compact option, alerts
    /// on every line.
    pub compact_keyword_alerts: bool,
    /// What the nearby chat shows of a blocked resident's lines
    /// (FSShowMutedChatHistory, off: hidden; Preferences › Chat).
    pub blocked_chat: BlockedChat,
    /// An object with an empty name speaks in the nearby chat as "(no
    /// name)", so that its line cannot pass for a resident's (FSMarkObjects,
    /// off; Preferences > Chat).
    pub mark_unnamed_objects: bool,
    /// The local chat bar keeps the keyboard after a message is sent, and
    /// an empty Enter leaves it there (the Legacy Viewer's CloseChatOnReturn
    /// off, FSNearbyChatControl::autohide). On by default (human choice of
    /// 2026-10-16, empty Enter kept since #3349). Off, sending lets the
    /// keyboard go and the next Enter takes the bar back.
    pub chat_keep_focus: bool,
    /// Aurora extension, Enter toggles typing: Enter on an empty field gives
    /// the keyboard back to the world in every conversation too (IMs and
    /// group chats), not only in the nearby chat. Off by default.
    pub chat_enter_toggles: bool,
    /// Aurora extension, Enter returns to the last chat field used: from the
    /// world, Enter focuses the conversation last talked in when its window
    /// is open, instead of always the chat bar. Off by default.
    pub chat_enter_last_field: bool,
    /// The nearby chat fields complete a gesture's trigger after `/`, with
    /// the list of the matching ones (FSChatbarGestureAutoCompleteEnable, on).
    pub chat_gesture_autocomplete: bool,
    /// The nearby chat fields complete the name of a resident around after
    /// three letters (FSChatbarNamePrediction; on, the human's choice of
    /// 2026-10-26, where the Legacy Viewer leaves it off).
    pub chat_name_prediction: bool,
    /// ":" at the start of a line is "/me", in the nearby chat and the
    /// conversations (AllowMUpose, off; #1202): ":waves" is "Name waves".
    pub colon_emote: bool,
    /// A line that opens "((" (or "[[") without closing it gets its "))" on
    /// sending, in the nearby chat and the conversations (AutoCloseOOC, off).
    pub auto_close_ooc: bool,
    /// `@` in a chat field lists the residents of the conversation to mention
    /// (FSUseChatMentionAutoComplete, on).
    pub chat_mention_autocomplete: bool,
    /// When the local chat bar (the chat island) shows: always, only while
    /// it is used (#1009), or never, the Conversations window's Nearby tab
    /// taking Enter (#2696). With the islands, the default dock keeps the
    /// Conversations button while the bar hides.
    pub chat_bar: ChatBar,
    /// The former switch "Hide the chat bar when not in use", read once:
    /// on is `ChatBar::WhenTyping`.
    #[serde(rename = "autohide_chat_bar", skip_serializing)]
    pub(crate) former_autohide_chat_bar: Option<bool>,
    /// Show Contacts in Conversations (Preferences > Chat, on by default as
    /// the Legacy Viewer's always-present entry; it can be hidden there).
    pub show_contacts_tab: bool,
    /// The conversations asked for (a name's menu, a toast, the bell, a
    /// call) open in their own window instead of the Conversations window,
    /// the nearby chat excepted (#717; the Legacy Viewer's separate IM
    /// windows, FSChatWindow 0; off, its tabbed window by default).
    pub conversations_own_windows: bool,
    /// Tell the resident of a conversation that we are typing
    /// (FSSendTypingState, on by default; Preferences > Chat).
    pub send_typing_state: bool,
    /// Our avatar plays the typing animation while we type in the nearby
    /// chat (PlayTypingAnim, on; Preferences > Chat); the typing notices go
    /// out either way.
    pub play_typing_anim: bool,
    /// Our avatar plays the talk, shout or whisper animation when we say a
    /// line aloud in the nearby chat (PlayChatAnim, on; Preferences >
    /// Avatars, beside the typing animation).
    pub play_chat_anim: bool,
    /// An emote ("/me") shows us typing too (FSTypeDuringEmote, off).
    pub type_during_emote: bool,
    /// The name tags show who types: the plates' dots, "(Typing)" on the
    /// classic tags (FSShowTypingStateInNameTag). On, unlike the Legacy
    /// Viewer's off: the plates have shown it since their redesign.
    pub typing_in_name_tags: bool,
    /// A "> " before "… is typing" in the tab of a conversation with one
    /// resident (FSTypingChevronPrefix, off).
    pub typing_chevron: bool,
    /// Nearby chat in bubbles above the residents' heads, under their name
    /// (UseChatBubbles, off; Preferences > Chat; #673).
    pub chat_bubbles: bool,
    /// With the bubbles, the residents' lines leave the chat above the chat
    /// bar; the nearby chat keeps them (FSBubblesHideConsoleAndToasts, on).
    pub chat_bubbles_hide_console: bool,
    /// Three dots in the bubble of a resident who types
    /// (UseTypingBubbles, off).
    pub typing_bubbles: bool,
    /// Nearby chat in bubbles above the objects that speak, in the Objects
    /// colour (Appearance › Messages). Off; an Aurora option: neither
    /// Firestorm nor the Second Life viewer draws a bubble over an object.
    pub object_chat_bubbles: bool,
    /// Opacity of the bubbles' background (ChatBubbleOpacity, 0.5).
    pub chat_bubble_opacity: f32,
    /// The objects' floating texts (llSetText) fade from this far from the
    /// camera (FSHudTextFadeDistance, 8 m) over this range
    /// (FSHudTextFadeRange, 4 m).
    pub floating_text_fade_distance: f32,
    pub floating_text_fade_range: f32,
    /// A black or white background behind them (FSHudTextShowBackground,
    /// off), this opaque (FSHudTextBackgroundOpacity, 0.75).
    pub floating_text_background: FloatingTextBackground,
    pub floating_text_background_opacity: f32,
    /// The hovered object's text in front of everything, opaque and unfaded
    /// (FSHudTextUseHoverHighlight, off).
    pub floating_text_hover_highlight: bool,
    /// Opacity of the background of the window with the focus
    /// (ActiveFloaterTransparency, 1), `ui::surface_opacity`.
    pub window_opacity_active: f32,
    /// Opacity of the background of the other windows
    /// (InactiveFloaterTransparency; 1 here where the Legacy Viewer has 0.95:
    /// Aurora's windows are glass already).
    pub window_opacity_inactive: f32,
    /// Opacity of the Conversations window and the detached conversations
    /// while not focused (FSIMOpacity, 1; there the lower of it and the
    /// inactive windows').
    pub conversations_opacity: f32,
    /// Conversations takes the active window's opacity while it has the
    /// focus (FSImActiveOpacityOverride, off).
    pub conversations_active_opacity_override: bool,
    /// Opacity of the background of the bars (Aurora's own, 1).
    pub bar_opacity: f32,
    /// Opacity of the menus' background (FSMenuBackgroundAlpha, 1).
    pub menu_opacity: f32,
    /// Opacity of the chat cards over the world (ConsoleBackgroundOpacity;
    /// 0.75 here where the Legacy Viewer has 0.5: Aurora's cards always had it).
    pub console_opacity: f32,
    /// Opacity of the mini-map's background (FSMiniMapOpacity, 0.66).
    pub minimap_opacity: f32,
    /// The pie menu takes `pie_opacity` (OverridePieColors, off).
    pub pie_opacity_override: bool,
    /// Opacity of the pie menu when overridden (PieMenuOpacity, 0.85).
    pub pie_opacity: f32,
    /// Command Search takes `command_search_opacity` instead of the
    /// menus' opacity (off). Aurora's own.
    pub command_search_opacity_override: bool,
    /// Opacity of Command Search when overridden (0.85).
    pub command_search_opacity: f32,
    /// The entry of a conversation that receives a message while another
    /// is shown flashes in violet, then stays tinted until read
    /// (FSFloaterIMContainer::startFlashingTab, FlashCount / FlashPeriod;
    /// Preferences > Chat, on).
    pub flash_unread_conversations: bool,
    /// How the Conversations list marks an unread conversation: a tick at
    /// its left edge, a grey pulse behind it or a grey glow round its
    /// picture (Tick).
    pub conversation_unread_mark: UnreadMark,
    /// The button back to the latest messages over a conversation scrolled
    /// away from its end (`ui/chat/latest.rs`, #558; on). The Legacy Viewer
    /// has no such button.
    pub chat_latest_button: bool,
    /// The Conversations button flashes when an IM, a group chat or a
    /// conference message arrives while the window is closed, then stays
    /// lit until it is opened; minimized, its bar flashes instead
    /// (FSNotifyIMFlash, on).
    pub flash_conversations_button: bool,
    /// A resident's line of nearby chat flashes it too, while the window is
    /// closed (FSNotifyNearbyChatFlash, on); the button's right-click menu
    /// turns it off, IMs and group chats keep flashing.
    pub flash_conversations_nearby: bool,
    /// A resident starting to type an IM to us, with no conversation open
    /// yet, opens it with "Incoming message from <name>"
    /// (FSAnnounceIncomingIM, off).
    pub announce_incoming_im: bool,
    /// "(<unread>) " before the window title while IMs, group chats or
    /// conferences wait unread (FSShowMessageCountInWindowTitle, off).
    pub unread_ims_in_window_title: bool,
    /// The thumbnails of the open conversations, with their unread count
    /// (the Legacy Viewer's IM chiclets, #1134): where, or none.
    pub chat_thumbnails: ChatThumbnails,
    /// A thumbnail flashes when its conversation receives a message, then
    /// keeps a mark until it is read (on).
    pub chat_thumbnails_flash: bool,
    /// Arrows scroll the thumbnails that do not fit, beside the chat bar
    /// and at the top right, and beside the chat bar they keep to the gap
    /// before a screen-centred dock, so that it stays put (#3552); off, a
    /// "+N" slot lists them, they take the room they need and the dock
    /// moves right.
    pub chat_thumbnails_scroll: bool,
    /// Flash the taskbar button when a message, an offer or a mention
    /// arrives while the window is not in front (FSFlashOnMessage; on here,
    /// off in the Legacy Viewer: the point of #680 is not to miss them).
    pub flash_on_message: bool,
    /// Also for an object's message (FSFlashOnObjectIM, on).
    pub flash_on_object_im: bool,
    /// Flash for a script dialog (FSFlashOnScriptDialog, off).
    pub flash_on_script_dialog: bool,
    /// How many script dialogs an object keeps open (ScriptDialogLimitations,
    /// one per channel; `world/script_dialog_limit.rs`).
    pub script_dialog_limit: crate::world::script_dialog_limit::Limit,
    /// Windows notifications for messages, mentions, offers and alerts
    /// while the window is not in front (FSEnableGrowl, off).
    pub system_notifications: bool,
    /// The same notifications while the window is in front (FSGrowlWhenActive, off).
    pub system_notifications_when_active: bool,
    pub chat_toast_seconds: f32,
    /// Wrapped text rows above the chat bar (ConsoleMaxLines, 40; 0 hides them).
    pub chat_console_max_lines: u32,
    /// Which way those rows stand from the chat bar they follow.
    pub chat_lines_direction: ChatLinesDirection,
    /// Toast when a friend comes online or goes offline (ChatOnlineNotification, on).
    pub toast_friends_online: bool,
    /// The same notices as a line of nearby chat (OnlineOfflinetoNearbyChat;
    /// off here, on in the Legacy Viewer's own settings).
    pub friends_online_in_chat: bool,
    /// Where those toasts stand with Aurora's notification center.
    pub presence_position: PresencePosition,
    /// A friendship offer shows in the middle of the view
    /// instead of a toast (`ui::friend_moment`, #465; on, an Aurora
    /// addition the Legacy Viewer does not have: its toast stays one switch
    /// away).
    pub friend_request_prompt: bool,
    /// A message to the whole region shows as a card in the middle of the
    /// screen instead of a toast (`ui::region_message_prompt`, #1404; on,
    /// an Aurora addition: off gives back the Legacy Viewer's GodMessage
    /// toast). Its line of nearby chat stays either way.
    pub region_message_prompt: bool,
    /// A resident's inventory offer opens in the middle of the view instead
    /// of a toast (`ui::gift_moment`; on, an Aurora addition: off gives back
    /// the toast of UserGiveItem).
    pub gift_moment: bool,
    /// Its light takes the colours of the gift's picture (on).
    pub gift_moment_colours: bool,
    /// A resident's teleport offer opens in the middle of the view, with a
    /// picture of the place, instead of a toast (`ui::teleport_moment`; on,
    /// an Aurora addition: off gives back the toast of TeleportOffered).
    pub teleport_moment: bool,
    /// A resident's request to join us does too, with their picture (on, an
    /// Aurora addition: off gives back the toast of TeleportRequest).
    pub request_moment: bool,
    /// Whose gifts, teleport offers and requests do (friends).
    pub moments_from: MomentsFrom,
    /// Their light falls on the world around us (on).
    pub moment_light: bool,
    /// A light goes from us to who we give something to or invite, and comes
    /// back when they accept, on this screen only (on).
    pub moment_sent: bool,
    /// Toast of an IM or conference message out of sight (EnableIMChatPopups, on).
    pub toast_im: bool,
    /// Toast of a group chat message (EnableGroupChatPopups, off).
    pub toast_group_im: bool,
    /// The message toasts also stay under the bell until their conversation
    /// is read. Off: the toast only, as the Legacy Viewer's notification
    /// well never lists IMs (#752).
    pub ims_in_notification_center: bool,
    /// Seconds a message toast stays (NotificationToastLifeTime, 30).
    pub im_toast_seconds: f32,
    /// Seconds a friend's online / offline toast stays with the Legacy
    /// Viewer's toasts (NotificationTipToastLifeTime, 10, its slider 1–30);
    /// Aurora's center keeps its own timing.
    pub tip_toast_seconds: f32,
    /// Points between two stacked toasts, in both notification styles
    /// (ToastGap, 7, its slider 0–30; LLScreenChannel::redrawToasts).
    pub toast_gap: f32,
    /// Width of Aurora's notification center (px, 0 = its default: the
    /// width of the system and bell islands, or 360 under the Legacy
    /// bars), dragged on its left edge (`ui::notification_center`).
    pub notification_width: f32,
    /// Write instant messages, group chats and conferences to text files in
    /// the account's folder (Firestorm KeepConversationLogTranscripts = 2).
    pub log_im: bool,
    /// Write the nearby chat too (Firestorm LogNearbyChat, off).
    pub log_nearby: bool,
    /// Keep the conversation log: who we had an instant message, group chat
    /// or conference with, and when (the Legacy Viewer's
    /// KeepConversationLogTranscripts > 0, on). Independent of `log_im`
    /// here; see `ui/conversation_log.rs`.
    pub log_conversations: bool,
    /// The conversation log window's order and filters.
    pub conversation_log: ConversationLogView,
    /// Reopen the private conversations of the last session at login (the
    /// Legacy Viewer's FSRestoreOpenIMs, off).
    pub reopen_ims: bool,
    /// Show the end of a conversation's file when it opens (LogShowHistory).
    pub log_show_history: bool,
    /// The Chat Service's history of the private conversations, fetched
    /// from the region and shown with the transcripts (the LL viewer's
    /// ChatServiceEnabled, on). Read at login only.
    pub chat_service_history: bool,
    /// Date in the names of these files (LogFileNamewithDate, off).
    pub log_dated_names: bool,
    /// Import the Legacy Viewer's transcripts at each login. On by default
    /// (an Aurora addition): moving between the two viewers keeps the
    /// history, and a notice says what came in.
    pub log_import_at_login: bool,
    /// The user said yes to sharing the Legacy Viewer's folder chosen as the
    /// transcripts' folder: the account's files are then in its own layout
    /// (`<folder>/<first_last>`), so that both viewers read and add to the
    /// same history (an Aurora addition, off until asked and answered when
    /// such a folder is picked). Per account, like the folder
    /// (`settings/chat_log.rs`).
    pub log_legacy_layout: bool,
    /// Ask before opening a web link outside the trusted domains (the box
    /// "Do not warn me again" of the warning turns it off).
    pub warn_external_links: bool,
    /// Sites added to, or removed from, the built-in trusted domains
    /// (Preferences › Protections; link_trust.rs).
    pub trusted_sites: crate::link_trust::TrustedSites,
    /// FSMuteAllGroups: refuse every group chat.
    pub mute_all_groups: bool,
    /// FSMuteGroupWhenNoticesDisabled: refuse group chat of groups whose
    /// notices are turned off.
    pub mute_groups_without_notices: bool,
    /// FSGroupNoticesToIMLog: a group notice also writes a line in its
    /// group's chat, or only its transcript when no chat is open (on).
    pub group_notices_in_chat: bool,
    /// FSBetterGroupNoticesToIMLog: that line starts with "Group Notice Sent
    /// by" and the subject, else it is only the notice's text (on).
    pub group_notice_subjects_in_chat: bool,
    /// GroupSnoozeTime: how long the snooze of a group chat lasts, in
    /// minutes (15; 0 only closes it until its next message). The Legacy
    /// Viewer counts seconds: a snooze is minutes to hours long (#945).
    pub group_snooze_minutes: u32,
    /// The former duration in seconds: read once, carried into
    /// `group_snooze_minutes`.
    #[serde(rename = "group_snooze_seconds", skip_serializing)]
    pub(crate) former_group_snooze_seconds: Option<u32>,
    /// FSEnablePerGroupSnoozeDuration: ask the duration at each snooze
    /// (off).
    pub group_snooze_ask: bool,
    /// FSReportBlockToNearbyChat: say in nearby chat when the block list changes.
    pub report_blocks: bool,
    /// MuteListLimit: how many entries the block list takes before it
    /// refuses a new one (1000, as in the Second Life viewer, Firestorm and
    /// Alchemy). Debug Settings only, like theirs; kept within 1000..=5000
    /// (`world::mutes::clamp_limit`, #6780).
    pub mute_list_limit: usize,
    /// Show the invitations to a group we are already in (the Legacy
    /// Viewer's FSShowJoinedGroupInvitations, off: they are dropped).
    pub show_joined_group_invitations: bool,
    /// Tell in nearby chat when the region's script count changes by at
    /// least the threshold (FSReportTotalScriptCountChanges, off; 100).
    pub script_count_alert: bool,
    pub script_count_threshold: u32,
    /// A notice when the region runs another simulator version than the
    /// last one (FSShowServerVersionChangeNotice). Off, unlike the Legacy
    /// Viewer's on: it came at nearly every teleport and region crossing
    /// and told the user nothing they could act on (human choice,
    /// 2026-10-30).
    pub sim_version_alert: bool,
    /// FSDisableReturnObjectNotification: the grid's message that an object
    /// of ours was returned to our inventory is not shown (off, as in the
    /// Legacy Viewer).
    pub hide_object_returns: bool,
    /// Object messages from elsewhere dropped (Preferences › Privacy, #623).
    pub object_im_filter: crate::world::object_im_filter::Settings,
    /// The Omnifilter on or off and its rule set in use (OmnifilterEnabled,
    /// OmnifilterRuleSetID); the rules are in `omnifilter.xml`.
    pub omnifilter: crate::omnifilter::Settings,
    pub anti_spam: crate::world::anti_spam::Settings,
    /// Global RLVa opt-in. Session restrictions are never persisted.
    pub rlva_enabled: bool,
    pub rlva: crate::world::rlva::preferences::Preferences,
    pub poser: crate::ik_edit::poser::Config,
    /// The pose stand's lock and last pose (FSPoseStandLock,
    /// FSPoseStandLastSelectedPose).
    pub pose_stand: crate::pose_stand::Settings,
    /// Automatic responses and the kept online status modes. While an
    /// account is logged in, its own values (autoresponse_account.rs).
    pub autoresponse: crate::world::status::AutoResponse,
    /// The values of `autoresponse` before per-account responses were given
    /// to an account's first login (#5024): the next ones take the texts only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) autoresponse_imported: bool,
    /// The account whose responses `autoresponse` holds, and its file.
    #[serde(skip)]
    pub(crate) autoresponse_account: Option<autoresponse_account::Binding>,
    /// The account whose bars and selected interface `toolbar`,
    /// `classic_bars` and `toolbar_selection` hold, and its file
    /// (interface_account.rs).
    #[serde(skip)]
    pub(crate) interface_account: Option<interface_account::Binding>,
    /// The chat bar as a command line (FSCmdLine*, Preferences › Chat ›
    /// Commands).
    pub chat_commands: crate::cmdline::ChatCommandSettings,
    /// Keyword alerts in chat and IMs (FSKeyword*, Preferences › Chat).
    pub keywords: crate::keywords::KeywordSettings,
    /// Spell checking of the text fields (SpellCheck, SpellCheckDictionary;
    /// Preferences › Chat › Spelling).
    pub spelling: crate::spelling::SpellSettings,
    /// AutoReplace: the keywords of the replacement lists replaced as they
    /// are typed (off, as in the Legacy Viewer).
    pub auto_replace: bool,
    pub name_tag_distance: f32,
    pub show_own_name_tag: bool,
    pub show_friend_name_tags: bool,
    pub show_other_name_tags: bool,
    /// LLVOAvatar::idleUpdateNameTag: fade after a continuous visible interval.
    pub temporary_name_tags: bool,
    /// The contact sets' markers in the world (each set says where it wants one).
    pub contact_markers: bool,
    pub contact_marker_anchor: MarkerAnchor,
    pub name_tag_show_seconds: f32,
    /// Name tags that cover each other slide apart, on both styles
    /// (LLHUDNameTag::updateAll; on, as Firestorm always does it).
    /// Behind its cog: the tags kept inside the screen (on). How far a tag
    /// slides and how fast are fixed (`nameplate::declutter::REACH`, `EASE`).
    pub name_tag_declutter: bool,
    pub name_tag_keep_on_screen: bool,
    /// Avatar name tags drawn as before the name plates (`ui::nameplate`):
    /// lines of text on a flat tag, in the tag colors of the preferences.
    pub classic_name_tags: bool,
    /// Complete name plates for friends only: the others stop at the
    /// compact pill (off by default).
    pub plates_friends_only_full: bool,
    /// A friend's name plate takes a light tint of the friends' color of
    /// Preferences › Colors (on by default): friends stand out in a crowd.
    pub plates_friend_tint: bool,
    /// A name plate under the pointer shows full while it stays there (on
    /// by default).
    pub plates_hover_expand: bool,
    /// Preferences › Just for fun (off by default, #1112): a plate wobbles
    /// like a jelly each time the pointer reaches it, and overshoots when it
    /// grows (`ui/nameplate/fidget.rs`).
    pub plates_jiggle: bool,
    /// Preferences › Just for fun (off by default, #1114): the clicks on
    /// each plate are counted, and a combo shows a counter
    /// (`ui/nameplate/combo.rs`).
    pub plates_click_combo: bool,
    pub plate_click: PlateClick,
    pub plate_shift_click: PlateClick,
    pub plate_ctrl_click: PlateClick,
    /// Profiles in Firestorm's tabbed window (Second Life, Feed, Picks…)
    /// instead of the header and cards of `ui/profile/aurora.rs`; group
    /// profiles in the classic window too (`ui/group_profile.rs`).
    pub classic_profiles: bool,
    /// A friend's rights on the Info card of the Aurora profile (on by
    /// default); off, they stay in the Contacts window.
    pub profile_rights: bool,
    /// Firestorm's Pay window (floater_pay.xml) instead of `ui/pay.rs`.
    pub classic_pay_window: bool,
    /// The Aurora Pay window pays with its contactless terminal: the click
    /// held on a card until its four lights are on, or its Pay button that
    /// holds it in our place (`ui/pay/terminal.rs`); off, the Pay button
    /// pays at the click. Aurora's own, under Preferences › Just for fun and
    /// off by default (the human's choice, 2026-12-09; it was on under
    /// Preferences › Aurora from 2026-11-28); the Legacy look never shows it.
    pub pay_contactless: bool,
    /// The Legacy Viewer's money tracker (floater_fs_money_tracker.xml)
    /// instead of the Aurora look of `ui/money_tracker/aurora.rs`.
    pub legacy_money_tracker: bool,
    /// The full-width top and bottom bars of Firestorm instead of the glass
    /// islands of `ui/bars/islands.rs`.
    pub classic_bars: bool,
    /// Keyboard search for viewer actions, enabled by default.
    pub command_search: bool,
    /// Its menus stand under the empty field, to browse them; off by
    /// default, it opens as the field alone. The toggle in the field.
    pub command_search_menus: bool,
    /// What is used often in Command Search comes first there
    /// (`ui/command_search/usage.rs`, kept in a file of its own).
    pub command_search_usage: bool,
    /// The place island stretches to the islands on its right (on by
    /// default); off, it is as wide as its content.
    pub place_bar_stretch: bool,
    /// The parcel rights of the place island are named next to their icons
    /// when there is room (off by default: icons alone, named in their
    /// tooltips).
    pub place_bar_rights_text: bool,
    /// Where the islands show the favourites.
    pub favorites_access: FavoritesAccess,
    /// The row of favourites (`FavoritesAccess::Row`) folded to its tab.
    pub favorites_row_folded: bool,
    /// What the system island shows.
    pub system_island: SystemIsland,
    /// Firestorm's ConfirmHideUI ("Confirm before hiding UI"): with
    /// Firestorm's bars, hiding the interface asks first.
    pub confirm_hide_interface: bool,
    /// Normal-mode visibility, applied before the individual avatar tag preferences.
    pub show_name_tags: bool,
    /// The avatars' name tags in immersive mode (#859): off by default, its
    /// button beside the one that leaves it.
    pub immersive_name_tags: bool,
    /// The HUDs in immersive mode (#1190): shown by default, as Show HUDs
    /// leaves them, its button beside the name tags'.
    pub immersive_huds: bool,
    /// Firestorm's traffic indicator (ShowNetStats, off by default): a
    /// small curve of the network in the system island.
    pub show_net_stats: bool,
    /// The L$ balance in the top bar (the Legacy Viewer's
    /// FSShowCurrencyBalanceInStatusbar, on by default; #1340): hidden, it
    /// stays out of sight on a stream.
    pub show_balance: bool,
    /// People › Near you as Firestorm's radar table (`ui/people/radar.rs`)
    /// instead of the rows grouped by range and the sheet of
    /// `ui/people/nearby.rs`.
    pub classic_people: bool,
    /// Firestorm's yellow region restart box (floater_region_restarting.xml)
    /// instead of the alert card of `ui/region_restart.rs`.
    pub classic_restart_alert: bool,
    /// The Legacy Viewer's one-line nearby chat lines above the chat bar
    /// instead of the cards grouped by sender, with their picture
    /// (`ui/chat/console.rs`).
    pub classic_chat_lines: bool,
    /// The Legacy Viewer's grey objects while they load instead of the rez
    /// effect (`scene/rez.rs`): a glowing grid, then a line revealing them.
    /// The effect by default since it covers every loading path (no face
    /// stays grey: `rez_still_grey` in object.wgsl).
    pub classic_rez_effect: bool,
    /// The world's hover tips (Preferences › Interface).
    pub hover_tips: HoverTips,
    /// The Legacy Viewer's plain text hover tips with their "i" button
    /// instead of Aurora's bubble, card or readout (`ui/hover_tips.rs`).
    pub classic_hover_tips: bool,
    /// Aurora's movement of our avatar (Preferences › Aurora › Movement,
    /// `own_motion.rs`): it moves as soon as a key is pressed and corrections
    /// fade slowly. Off, the default until it has been tried on the grid:
    /// Firestorm's, the avatar moves when the simulator's update comes back.
    pub predict_own_motion: bool,
    /// Preferences › Aurora › Animations: follow the first known signal's
    /// elapsed time, including late loading and edit release. Off by default:
    /// the Legacy Viewer starts at asset activation and suspends during edits.
    pub synchronize_animations: bool,
    /// Preferences › Aurora › Behavior: make, wear and use the Aurora bridge
    /// (`world/bridge.rs`). On by default, as the Legacy Viewer's UseLSLBridge.
    pub use_bridge: bool,
    /// Experimental filing of new deliveries by the sender's legacy name.
    pub sort_received_items: bool,
    pub received_items_since: i64,
    /// Preferences › Inventory › Received items: a notification for each
    /// Marketplace delivery (Aurora only, the Legacy Viewer just marks the
    /// inbox new; #752). On by default: nothing else tells about a gift.
    pub notify_deliveries: bool,
    /// AutoAcceptNewInventory: accept new resident/object inventory offers
    /// without a prompt. Off by default; give-to-RLVa offers still ask.
    pub auto_accept_inventory: bool,
    /// FSLogAutoAcceptInventoryToChat / FSShowAutoAcceptInventoryInNotifications:
    /// independent receipt feedback, both on by default as in the Legacy Viewer.
    pub auto_accept_inventory_chat: bool,
    pub auto_accept_inventory_notify: bool,
    /// Preferences › Inventory › Received items: keeping an offer opens the
    /// inventory on what it gave (ShowInInventory, off by default as in the
    /// Legacy Viewer).
    pub show_accepted_in_inventory: bool,
    /// Replace native motion foot placement/recovery with Aurora's terrain
    /// solver. Off by default: the Legacy Viewer behaviour remains automatic.
    pub ground_avatar_feet: bool,
    /// Also adapt walking, running and crouch-walking feet. Off by default.
    pub ground_feet_while_moving: bool,
    /// Maximum vertical terrain correction in metres, relative to animation.
    pub ground_feet_max_height: f32,
    /// Aurora only, "Dynamic ground sit": rest ground sits on the ground,
    /// ours and other avatars' (custom sits bake one pelvis height for every
    /// shape), and fit the legs to a slope. Its own group (Preferences ›
    /// Avatars › Ground sit), with or without Aurora foot placement; off by
    /// default.
    pub ground_sit_height: bool,
    /// Maximum ground-sit correction in metres, up or down.
    pub ground_sit_max_height: f32,
    /// Under Dynamic ground sit, experimental: resting hands reach their
    /// ground, a raised knee straightens to bring its foot down, a lying back
    /// bends to the slope. Off by default.
    pub ground_sit_experimental_limbs: bool,
    /// Other avatars receiving Aurora leg correction, nearest in the camera
    /// frustum. Our avatar is outside this budget; zero means self only.
    pub ground_feet_max_avatars: u32,
    /// The region restart alert (Preferences › Interface › Region restart).
    pub region_restart: crate::world::region_restart::Settings,
    /// Bumps, pushes and hits told in nearby chat or to scripts
    /// (Preferences › Interface › Bumps, pushes & hits).
    pub collisions: crate::world::collisions::Settings,
    /// "Reduce animations": the interface's pulses, shakes and spinners
    /// stand still (the region restart alert, the rez effect, the bounce of
    /// a hovered name plate), and egui's transitions end at once
    /// (`theme::apply_motion`).
    pub reduce_motion: bool,
    /// Preferences › Accessibility › Previews: the camera's buttons (turn,
    /// higher, lower, nearer, further) under the 3D previews (Inspect,
    /// Area Search, the AO window, the import window), for those who cannot
    /// drag; off, the pointer and the keys turn them (human request,
    /// 2026-12-21). `ui::object_stage::set_camera_buttons`.
    pub preview_camera_buttons: bool,
    /// Preferences › Accessibility › Colour blindness: the interface's
    /// colours adapted to a colour vision deficiency (`crate::colorblind`),
    /// off by default.
    pub color_blindness: crate::colorblind::Deficiency,
    /// How strongly (0–1, 1 by default: the full correction).
    pub color_blindness_strength: f32,
    /// Preferences › Accessibility › Vision: the high contrast palette
    /// (`crate::high_contrast`, #906) instead of the skin's colours, off by
    /// default.
    pub high_contrast: bool,
    /// Preferences › Accessibility › Vision: skip the glass of windows,
    /// bars, menus and dialogs (`crate::disable_glass`), off by default.
    /// Surfaces stay opaque, without frosting the world. High contrast
    /// already does this.
    pub disable_glass: bool,
    /// Preferences › Accessibility › Scrolling: the width, look and
    /// behaviour of every scroll bar (`crate::scroll_bars`).
    pub scroll_bars: crate::scroll_bars::ScrollBars,
    /// Preferences › Appearance › Skin: the accent, background, text and
    /// teal of the interface (`crate::interface_colors`), each the skin's
    /// by default.
    pub interface_colors: crate::interface_colors::InterfaceColors,
    /// Firestorm's camera and movement windows (floater_camera.xml,
    /// floater_moveview.xml) instead of `ui/controls.rs`.
    pub classic_controls: bool,
    /// The Controls window opens compact on the camera: its joysticks, zoom
    /// and roll (the title button's compact / full, kept: #3904). With
    /// `classic_controls`, the camera opens in the Legacy Viewer's small
    /// camera window instead (`FSUseSmallCameraFloater`).
    pub compact_controls: bool,
    /// The Controls window's Movement tab opens compact: the movement
    /// buttons and walk / run / fly (its title button, kept: #3904).
    pub compact_movement_controls: bool,
    /// Camera presets, saved from the Controls window (Firestorm's camera
    /// presets) or the viewfinder (`camera::presets`); kept apart from
    /// `camera`, which "Reset" sets back.
    pub camera_shots: Vec<crate::camera::CameraShot>,
    /// The user's own Rear, Front, Side and Shoulder views (`camera::SavedViews`,
    /// issue #2755), kept by "Reset" like `camera_shots`.
    pub camera_views: crate::camera::SavedViews,
    /// The lines of the Conversations window (`ui/chat/bubbles.rs` or the
    /// legacy lines).
    pub chat_style: ChatStyle,
    /// The column of the conversations' workspace stays a rail at any
    /// window width (its button; off, the column follows the window).
    pub chat_column_collapsed: bool,
    /// Pictures and videos under the links of the Conversations window
    /// (Preferences › Chat; `link_preview.rs`).
    pub link_previews: crate::link_preview::Settings,
    /// The GIF button of the Conversations field and its picker
    /// (Preferences › Chat; `gif_search.rs`).
    pub gifs: crate::gif_search::Settings,
    /// The Legacy Viewer's conversation options of Preferences › Chat: tab
    /// order and names, moderators, "(You)", brackets, history fade, opening
    /// on offline messages (`ui/chat/conversation_options.rs`).
    pub conversation_options: crate::ui::chat::conversation_options::Settings,
    /// The notification center's style (Preferences › Aurora).
    pub notifications_style: NotificationsStyle,
    /// The world map's layout (`ui/worldmap/overlay.rs` or the side panel).
    pub world_map_style: WorldMapStyle,
    /// The photo window's layout (Preferences › Aurora).
    pub photo_window: PhotoWindowStyle,
    /// The user's graphics values while the photo window's "Photo quality"
    /// raises them (`snapshot::quality`): never saved, they are what is
    /// written in their place.
    #[serde(skip)]
    pub photo_held: Option<crate::snapshot::quality::Held>,
    /// The ordinary camera preference while the viewfinder uses a temporary
    /// lens. All settings saves must write this preference, not the photo lens.
    #[serde(skip)]
    pub photo_fov_before: Option<f32>,
    /// The same while the Director is open, whose track and lens turn
    /// `camera.fov` too.
    #[serde(skip)]
    pub director_fov_before: Option<f32>,
    /// About Land as Firestorm's nine tabs (`ui/land`) instead of the
    /// overview and the settings grouped by intent (`ui/land/aurora`).
    pub classic_about_land: bool,
    /// Search as the Legacy Viewer's seven tabs (`ui/search.rs`) instead of
    /// one field, type chips and the details beside the results
    /// (`ui/search/aurora.rs`).
    pub classic_search: bool,
    /// Region / Estate as Firestorm's eight tabs (not ported yet: the
    /// Aurora window opens meanwhile) instead of Aurora's (`ui/region`).
    pub classic_region_estate: bool,
    /// The inventory as the Legacy Viewer's single tree with its tabs and
    /// footer instead of Aurora's window that widens from a compact tree to
    /// an explorer (`ui/inventory/aurora`).
    pub classic_inventory: bool,
    /// Appearance's outfit gallery as the Legacy Viewer's grid of small
    /// tiles instead of Aurora's showcase: collections, large pictures and
    /// a preview of the chosen outfit (`ui/appearance/showcase.rs`).
    pub classic_outfit_gallery: bool,
    /// The outfit portrait's choices, kept for the next one when asked
    /// (`snapshot::portrait`).
    pub outfit_portrait: crate::snapshot::portrait::PortraitSettings,
    /// "Places" as the Legacy Viewer's three tabs (`ui/places.rs`) instead
    /// of Aurora's list and preview (`ui/places/aurora.rs`).
    pub classic_places: bool,
    /// The order of Aurora's "Places" lists.
    pub places_sort: PlacesSort,
    /// The Region Tracker's sort (`ui/region_tracker.rs`).
    pub region_tracker_sort: RegionTrackerSort,
    /// The Destinations window's look.
    pub destinations_style: DestinationsStyle,
    /// Aurora's Destinations window in its wide view (rail, cards and
    /// preview): the first time, then the last view chosen.
    pub destinations_wide: bool,
    pub invert_mouse: bool,
    /// Aurora extension: allow the left/right mouse chord on land and objects
    /// without a click action, in addition to our avatar. Off by default.
    pub world_mouse_walk: bool,
    /// Aurora extension, MMO-style mouse buttons: the right button's drag
    /// steers our avatar (the turn keys slide, the left button walks
    /// forward) and the left button held on our avatar orbits the camera,
    /// the other way round from the default. Off by default.
    pub mmo_mouse_buttons: bool,
    pub arrows_strafe: bool,
    /// The arrow keys (and Page Up / Down, Home) move the avatar while the
    /// chat bar has the keyboard, even with text in it; an empty bar always
    /// lets them through. The Legacy Viewer's `ArrowKeysAlwaysMove`, off by
    /// default (app_settings/settings.xml): with text in the bar the arrows
    /// move its cursor.
    pub arrow_keys_always_move: bool,
    /// Letter keys move the avatar (WASD) instead of starting the nearby
    /// chat. Firestorm's `LetterKeysAffectsMovementNotFocusChatBar`, on by
    /// default.
    pub letter_keys_move: bool,
    /// Avatars that walk backwards are drawn stepping back instead of
    /// turning around to face where they go (only on this screen). The
    /// Legacy Viewer's `FSDisableTurningAroundWhenWalkingBackwards`, off by
    /// default.
    pub walk_backwards_without_turning: bool,
    /// Selecting an object, or right-clicking it, while the camera is off the
    /// avatar turns the avatar to face it (the Legacy Viewer's
    /// FSTurnAvatarToSelectedObject, on; app/selection_turn.rs).
    pub turn_to_selected: bool,
    /// FSAvatarTurnSpeed: how much faster avatars turn while walking or
    /// standing, 0 (the default lag) to 100 % (world/body.rs; Debug Settings
    /// only).
    pub avatar_turn_speed: f32,
    /// AvatarRotateThresholdSlow: minimum body-facing difference at low
    /// movement speeds, in degrees (Legacy Viewer; Debug Settings only).
    pub avatar_rotate_threshold_slow: f32,
    /// AvatarRotateThresholdFast: minimum body-facing difference at high
    /// movement speeds, in degrees (Legacy Viewer; Debug Settings only).
    pub avatar_rotate_threshold_fast: f32,
    /// Hold Up to start flying (agent_jump, indra/newview/llviewerinput.cpp).
    /// Aurora splits AutomaticFly into independent takeoff/landing choices;
    /// both default to on.
    pub automatic_fly: bool,
    /// Hold Down on physical support to end flight (LLAgent::propagate,
    /// indra/newview/llagent.cpp), independently of automatic takeoff.
    pub automatic_land: bool,
    /// Always fly after a teleport (the Legacy Viewer's FSFlyAfterTeleport,
    /// off); a region that blocks flying still lands the avatar.
    pub fly_after_teleport: bool,
    /// The teleport screen offers Cancel even when the simulator says the
    /// teleport cannot be cancelled (the Legacy Viewer's FSAlwaysShowTPCancel,
    /// off). RLVa can still take it away; the simulator ignores the cancel of
    /// a teleport it will not cancel.
    pub always_show_tp_cancel: bool,
    /// After a teleport to another region, "Teleport completed from <SLURL>"
    /// in nearby chat (the Legacy Viewer's FSShowBackSLURL, on).
    pub show_back_slurl: bool,
    /// The crouch key stays down until pressed again (FSCrouchToggle, off).
    pub crouch_toggle: bool,
    /// Quickjump: jump and land without waiting for the pre-jump and landing
    /// animations (FSIgnoreFinishAnimation, off; Me › Quickjump too).
    pub quickjump: bool,
    /// The fly override's caution was shown (the Legacy Viewer's
    /// FirstUseFlyOverride notification, once ever). The override itself is
    /// never saved (`World::fly_override`).
    pub fly_override_warned: bool,
    /// The Compass opens in its compact layout (AvatarAlignMini, off).
    pub avatar_align_mini: bool,
    /// The vehicle instruments (wolf menu › Vehicles): the mode shown, none
    /// by default, and what each shows.
    pub vehicle_hud: crate::vehicle_hud::Prefs,
    /// A left click on an object whose click action is Sit does not sit
    /// (FSBlockClickSit, off); the menu's Sit still does.
    pub block_click_sit: bool,
    /// The rigged meshes with a touch script or a click action that a left
    /// click acts on: animated objects (animesh; on), rigged attachments we
    /// wear (off) and those of other avatars (off). Off, the click passes
    /// through them as in the Legacy Viewer, which has none of the three
    /// (scene/drawn.rs; Preferences › Mouse and keyboard, "Left click on
    /// rigged objects").
    pub rigged_click_animesh: bool,
    pub rigged_click_own: bool,
    pub rigged_click_others: bool,
    /// RenderVolumeSAProtection: prims and sculpts with a very large surface
    /// stop being drawn past a total each frame (scene/surface_area.rs; off).
    pub large_surface_protection: bool,
    /// RenderVolumeSAThreshold (75) and RenderSculptSAThreshold (150): the
    /// area at unit scale from which a prim or a sculpt counts (Debug
    /// Settings only, as in the Legacy Viewer).
    pub large_surface_prim_threshold: f32,
    pub large_surface_sculpt_threshold: f32,
    /// RenderVolumeSAFrameMax (5000): the total drawn each frame.
    pub large_surface_frame_max: f32,
    /// FSRevokePerms: revoke the permissions of an object we do not own
    /// when we sit on it (1), stand up from it (2), both (3) or never (0,
    /// the default) (app/revoke_on_sit.rs; Debug Settings only).
    pub revoke_permissions: u8,
    /// What a double click on the ground does (Preferences › Controls, the
    /// wolf menu › Me): nothing by default, as in the Legacy Viewer.
    pub double_click: crate::autopilot::DoubleClick,
    /// Allow the configured double-click action on scripted objects, except Sit (Legacy Viewer default: on).
    pub double_click_scripted: bool,
    pub follow: crate::autopilot::FollowSettings,
    /// Look-at: what we send of where we look, the crosshairs of where the
    /// avatars look, how our head follows the cursor (Preferences ›
    /// Privacy and Controls).
    pub lookat: crate::world::lookat::Settings,
    /// Selection and give beams: shown or not, their look, our colour
    /// (Preferences › Build, Aurora and Colors).
    pub beams: crate::world::beams::Settings,
    /// The former "Look-at tracking" switch and its range, read once to
    /// carry the user's choice into `lookat`.
    #[serde(rename = "look_at", skip_serializing)]
    pub(crate) former_look_at: Option<bool>,
    #[serde(rename = "look_at_range", skip_serializing)]
    pub(crate) former_look_at_range: Option<f32>,
    /// 0 off, 1 low, 2 medium, 3 high, 4 ultra
    pub shadow_quality: u8,
    /// Projectors cast shadows within the configured budget
    /// (Legacy Viewer RenderShadowDetail 2, "Sun/Moon + Projectors").
    pub projector_shadows: bool,
    /// Include lights worn by other residents (Preferences › Graphics).
    pub others_attached_lights: bool,
    /// Local lights drawn at most, the nearest in view first (Preferences ›
    /// Graphics, "Maximum nearby lights"; the Legacy Viewer's
    /// RenderLocalLightCount). 0 to the 4096 the renderer holds, where the
    /// Legacy Viewer's slider goes to 8192 with 256 by default. 8 in Potato,
    /// as the Legacy Viewer's Low, and 64 in every other level.
    pub local_light_count: u32,
    /// Maximum simultaneous projector shadows, independent of local-light count.
    pub projector_shadow_limit: u8,
    /// Screen-space contact shadows of the sun or the moon, beyond the
    /// Legacy Viewer (contact_shadows.rs): what the shadow map is too coarse
    /// to show, where things touch. Off by default; only with the shadows.
    pub contact_shadows: bool,
    /// Soft sun shadows, experimental (aurora-render `soft_shadows.rs`): the
    /// penumbra widens with the distance of the caster, like the sun's in
    /// real life. Beyond the Legacy Viewer, off by default and in every
    /// graphics level; only with the shadows.
    pub soft_shadows: bool,
    /// With soft shadows, the size of the light: 1 = 2.3 degrees across (the
    /// real sun, 0.53 degrees, is a softness of 0.23), 0 = no size, up to 2. Without soft
    /// shadows it has no effect.
    pub shadow_softness: f32,
    /// How dark the sun's shadows are, 0 to 1: 1 = as the Legacy Viewer's,
    /// less lets the light through. Works with or without soft shadows.
    pub shadow_intensity: f32,
    /// 0 none, 1 FXAA, 2 MSAA 2x, 3 MSAA 4x, 4 MSAA 8x, 5 TAA, 6 SMAA (the
    /// default, RenderFSAAType 2 of Firestorm's High to Ultra levels in
    /// featuretable.txt), 7 AMD FSR 3.1 (beyond the Legacy Viewer)
    pub antialiasing: u8,
    /// Order of the blended faces (scene/blend_order.rs): 0 sorted object
    /// by object as the Legacy Viewer (the Potato and Low levels), 1 to 4
    /// the true order of their fragments at each pixel, beyond the Legacy
    /// Viewer, from its lightest precision to its finest
    /// (`aurora_render::BlendPrecision`: 1 fast, 2 balanced, 3 high, 4 full,
    /// the default), sorted under MSAA; 5 the stochastic transparency
    /// (aurora-render oit_stochastic.rs), an estimate of that order from 8
    /// random samples per pixel, under MSAA too.
    pub blend_order: u8,
    /// With FSR, its quality mode: 0 native AA, 1 quality (the default),
    /// 2 balanced, 3 performance, 4 ultra performance.
    pub fsr_quality: u8,
    /// With FSR, its sharpening (RCAS) in percent; 0 turns it off.
    pub fsr_sharpness: u32,
    /// With FSR, NVIDIA DLSS draws in its place, from files the user adds
    /// (a build with the `dlss` feature; docs/DLSS.md).
    /// Preferences shows it as its own anti-aliasing choice; the file keeps
    /// FSR so a build without DLSS reads FSR. A choice of this computer's,
    /// not a graphics preset's.
    pub dlss: bool,
    /// With FSR, on a Mac: Apple MetalFX's temporal upscaler draws in its
    /// place (aurora-render metalfx.rs). Preferences shows it as its own
    /// anti-aliasing choice; the file keeps FSR, as for `dlss`. Like `dlss`,
    /// this computer's.
    pub metalfx: bool,
    /// With MetalFX: it reads FSR's generated reactive mask (experimental,
    /// off by default; macOS 14.4 and later; aurora-render metalfx.rs). Like
    /// `metalfx`, this computer's.
    pub metalfx_reactive: bool,
    /// The model DLSS draws with: 0 NVIDIA's choice per mode, 1 K, 2 L,
    /// 3 M (`aurora_render::DlssModel`). Like `dlss`, this computer's.
    pub dlss_model: u8,
    /// With DLSS, its Ray Reconstruction denoises the ray-traced light on
    /// top of Aurora's own filters (experimental, off by default; `AURORA_DLSS_RR`
    /// overrides it for a run). Like `dlss`, this computer's.
    pub dlss_rr: bool,
    /// With DLSS, its frame generation shows a frame made between each two
    /// drawn (experimental, off by default; Linux, and Windows from the
    /// next start; `AURORA_DLSS_FG` overrides it for a run). Like `dlss`,
    /// this computer's.
    pub dlss_fg: bool,
    /// How many frames it makes for each one drawn, 1 to 5 (2x to 6x): the
    /// most, fewer where the card, its library or the rate shown does not
    /// carry it (aurora-render fg_count.rs; `AURORA_DLSS_FG_FRAMES`
    /// overrides it for a run). Like `dlss`, this computer's.
    pub dlss_fg_frames: u8,
    /// With DLSS, NVIDIA Reflex: 0 Off, 1 On, 2 On + Boost
    /// (`aurora_render::DlssReflex`; off by default; frame generation runs
    /// it at least On; `AURORA_DLSS_REFLEX` overrides it for a run). Like
    /// `dlss`, this computer's.
    pub dlss_reflex: u8,
    /// The model Ray Reconstruction draws with: 0 NVIDIA's choice, 1 D,
    /// 2 E, 3 F (`aurora_render::DlssRrModel`). Like `dlss`, this
    /// computer's.
    pub dlss_rr_model: u8,
    /// Frame generation (aurora-render frame_gen.rs, AMD FidelityFX Frame
    /// Interpolation): a frame made from each pair of drawn frames, shown
    /// between them. An Aurora addition (the Legacy Viewer has none),
    /// experimental and off by default; it follows the motion vectors TAA
    /// and FSR write, and needs Vulkan.
    pub fsr_fg: bool,
    /// On a Mac: Apple MetalFX's frame interpolator makes a frame between
    /// each two drawn (aurora-render metalfx_fg.rs, macOS 26 and later), with
    /// any anti-aliasing. An Aurora addition, experimental and off by
    /// default; `AURORA_METALFX_FG` overrides it for a run. Like `metalfx`,
    /// this computer's.
    pub metalfx_fg: bool,
    /// World resolution as a percentage of the window; HUDs and UI stay native.
    pub render_scale_percent: u32,
    /// "Match the display": the world follows the display's logical
    /// resolution (`auto_render_scale` of the window's scale factor), with
    /// `render_scale_percent` holding the resolved value. On by default on
    /// macOS, as the Legacy Viewer's RenderHiDPI 0 draws a Retina Mac's world
    /// (indra/newview/app_settings/settings.xml); off elsewhere, where the
    /// Legacy Viewer draws at the full resolution. With FSR, its mode sets
    /// the world's size instead.
    pub render_scale_auto: bool,
    /// Geometric specular anti-aliasing (common.wgsl `specular_aa_roughness`):
    /// highlights widened where the shading normal turns faster than a
    /// pixel, so they stop shimmering as the camera moves. An Aurora
    /// improvement, on by default.
    pub specular_aa: bool,
    /// The sky ambient keeps its colour at full strength (x 0.7), as the
    /// first PBR release lit it (tag Second_Life_Release#843866d-DRTVWR-559),
    /// instead of a softened ambient (pow 0.9, x 0.57) turned grey under
    /// linear and HDR skies (Environment::with_colored_ambient): warm or
    /// tinted skies colour the interiors again. Classic skies keep their
    /// colour either way and only take the 0.7 curve, a little brighter. An
    /// experimental setting, off by default.
    pub colored_sky_ambient: bool,
    /// Volumetric clouds (aurora-render `clouds.rs`) in the place of the
    /// Legacy Viewer's flat cloud layer: Aurora (true) or Legacy. Off by
    /// default until tried on modest GPUs, and left alone by the two buttons
    /// of Preferences › Aurora, as the water effects once were.
    pub volumetric_clouds: bool,
    /// The sun's and the moon's shafts (aurora-render sun_shafts.rs): the
    /// sky's light around them streaked across the image, cut by what stands
    /// in front, with no visible mist. An Aurora feature (the Legacy Viewer
    /// has none), off by default.
    pub sun_rays: bool,
    /// Their strength, 0.05..1.
    pub sun_rays_strength: f32,
    /// 0 Khronos PBR Neutral, 1 ACES (RenderTonemapType: ACES by default,
    /// like the Legacy Viewer)
    pub tonemapper: u8,
    /// Share of the tone mapped color over the exposed linear one, on skies
    /// that are not classic (RenderTonemapMix, 0.7 like the Legacy Viewer).
    pub tonemap_mix: f32,
    /// "HDR and Emissive" (RenderDisableVintageMode, on by default, off in
    /// the Legacy Viewer's Low and LowMid levels): off, no exposure, tone
    /// mapping nor sharpening, no emissive on opaque PBR faces and 8-bit
    /// reflection probes (`RenderSettings::hdr`).
    pub hdr_emissive: bool,
    /// Optional frame rate cap (on by default at 60 images per second).
    pub fps_cap: bool,
    pub fps_limit: u32,
    /// Named graphics quality snapshots (#1218), independent of frame pacing.
    pub graphics_saved: std::collections::BTreeMap<String, crate::graphics_presets::saved::Saved>,
    /// The explicitly selected profile, retained while its quality is edited.
    pub graphics_saved_active: Option<String>,
    /// Lower cap while the window is not focused (on by default, as
    /// Firestorm yields BackgroundYieldTime every frame in the background).
    pub background_fps_cap: bool,
    pub background_fps_limit: u32,
    /// A window behind whose GPU frames crawl (another program in front
    /// keeps the card busy) stops drawing its 3D until it has the focus
    /// again, before Windows resets the card (app/busy_pause.rs). On by
    /// default; not in the Legacy Viewer.
    pub background_gpu_pause: bool,
    /// After a GPU device loss (a driver reset of the card, often caused
    /// by another program), a new window and device instead of closing
    /// (app/gpu_recovery.rs). On by default; the Legacy Viewer closes.
    pub gpu_recovery: bool,
    /// Gaming mode (app/gaming_mode.rs) ends by itself when the window
    /// comes back in front. On by default; not in the Legacy Viewer.
    pub gaming_mode_leave_on_focus: bool,
    /// Lower cap while the system is in Low Power Mode (on by default),
    /// and while the computer runs hot (experimental, off by default), each
    /// at 30 frames per second (power_saving.rs). Read where the system
    /// reports them (macOS); not in the Second Life viewer, Firestorm or
    /// Alchemy.
    pub low_power_fps_cap: bool,
    pub low_power_fps_limit: u32,
    pub heat_fps_cap: bool,
    pub heat_fps_limit: u32,
    /// Maximum live particles (0 = particles off).
    pub max_particles: u32,
    /// RenderAttachedParticles: the particles of what avatars wear (on;
    /// Preferences › Graphics, as the Legacy Viewer's).
    pub attached_particles: bool,
    /// RenderTrackerBeacon: the beacon and marker of a place or a friend
    /// tracked from the map (on; Debug Settings only, as there).
    pub tracker_beacon: bool,
    /// Avatars drawn (the nearest ones).
    pub max_avatars: u32,
    /// Ambient occlusion: 0 off, 1 low, 2 high (the levels of the Legacy
    /// method).
    pub ssao: u8,
    /// How the ambient occlusion is computed: 0 Legacy (the Legacy Viewer's
    /// screen-space occlusion), 1 GTAO.
    pub ao_method: u8,
    /// GTAO quality: 0 low, 1 medium, 2 high, 3 ultra.
    pub gtao_quality: u8,
    /// Local visual water, independent of simulator physics.
    pub water_effects: WaterEffectsSettings,
    /// With GTAO: screen-space indirect light (a visibility bitmask and one
    /// bounce of light from the surfaces around). Aurora's own, off by
    /// default.
    pub screen_indirect_light: bool,
    /// Its strength, 0 to 4 (1 = one physical bounce).
    pub screen_indirect_intensity: f32,
    /// Water reflections: 0 off, 1 low, 2 medium, 3 high, 4 ultra.
    pub water_reflections: u8,
    /// Mirrors: 0 off, 1 low, 2 medium, 3 high, 4 ultra.
    pub mirrors: u8,
    /// Reflection probes (RenderReflectionProbeLevel): 0 none (sky only),
    /// 1 manual, 2 manual + terrain, 3 full scene.
    pub reflection_probes: u8,
    /// Dim rooms keep their brightness as lamps leave the view
    /// (aurora-render `RenderSettings::exposure_steady_dark`).
    pub exposure_steady_dark: bool,
    /// Local exposure (aurora-render `LocalExposureSettings`): on, and how
    /// much of it, 0 to 1.
    pub local_exposure: bool,
    pub local_exposure_strength: f32,
    /// Reflection probe cube slots (RenderReflectionProbeCount; 8..=256).
    pub probe_count: u32,
    /// How far automatic reflection probes are placed around the camera
    /// (m, 32 up to [`DRAW_DISTANCE_MAX`]), within the draw distance. The
    /// Legacy Viewer has no such limit (the draw distance); the largest
    /// value keeps its reach. 512 by default.
    pub probe_range: f32,
    /// How fast the kept reflection probes are recaptured once they all
    /// have a capture (captures a second, 5 to 60; 60 by default). A
    /// probe's first capture is not paced. Lower saves graphics time;
    /// reflections and the light the probes give update less often.
    pub probe_refresh: u32,
    /// RenderAvatarMaxComplexity: avatars above it show as grey silhouettes
    /// (0 = no limit; Firestorm's Ultra preset is 350 000).
    pub max_complexity: u32,
    /// RenderAutoMuteSurfaceAreaLimit: attachments' surface area (m²) above
    /// which an avatar also shows as a silhouette (0 = no limit; ignored
    /// without a complexity limit, as in LL).
    pub max_attachment_area: f32,
    /// ShowMyComplexityChanges: seconds the notices about our avatar
    /// complexity, and about the people around who may not see us fully,
    /// stay (0 = no notices). Off by default (the Legacy Viewer's
    /// settings.xml says 10): our complexity moving with the texture memory
    /// made them a notice every few seconds in 0.9.7 (#3381), and most
    /// people never asked for them.
    pub complexity_notice_seconds: u32,
    /// Avatars still loading: 0 particle cloud + progress bar under the name
    /// (Firestorm), 1 progress bar only (drawn as they load), 2 nothing.
    pub loading_avatars: u8,
    /// How other avatars appear while loading: 0 usual progressive display
    /// with `loading_avatars`, 1 camera-facing Aurora logo, 2 hidden until ready.
    pub avatar_loading_mode: u8,
    /// Aurora's own: while an avatar's worn objects are on their way, draw
    /// copies of the ones kept from the last time (world/avatar_cache), then
    /// the region's own.
    pub avatar_cache: bool,
    /// RenderAvatarComplexityMode: 0 limit everyone, 1 always show friends
    /// fully, 2 show only friends.
    pub complexity_mode: u8,
    /// AvatarPhysics: the bounce of the avatars that wear a physics layer
    /// (scene/body_physics.rs).
    pub avatar_physics: bool,
    /// Avatar physics solver (#1786): 0 Legacy, 1 Enhanced.
    pub avatar_physics_mode: u8,
    /// Who gets Enhanced mode when `avatar_physics_mode == 1`: 0 Me,
    /// 1 Friends, 2 Everyone.
    pub avatar_physics_apply_to: u8,
    /// Overall motion scale (`0.0..=1.0`) for avatar physics (#1786).
    pub avatar_physics_strength: f32,
    pub avatar_physics_ears: f32,
    pub avatar_physics_tail: f32,
    /// Keep Enhanced tail contact with solid objects during furniture and ground sits.
    pub avatar_physics_tail_objects_while_sitting: bool,
    pub avatar_physics_belly: f32,
    pub avatar_physics_butt: f32,
    pub avatar_physics_breasts: f32,
    pub avatar_physics_hair: f32,
    pub avatar_physics_hair_wind: f32,
    /// RenderAvatarPhysicsLODFactor, 0 to 1: at 1 every avatar moves; below,
    /// avatars small on screen keep their shape; 0 stops the physics.
    pub avatar_physics_detail: f32,
    /// Per-avatar physics overrides (#1786): avatar id -> 1 always Enhanced,
    /// 2 always Legacy, 3 off.
    pub physics_exceptions: Vec<(String, u8)>,
    /// Per-avatar exceptions (LLRenderMuteList): avatar id -> 1 never render
    /// fully (silhouette), 2 always render fully.
    pub render_exceptions: Vec<(String, u8)>,
    /// Complexity in the name tags (FSTagShowARW, on), only for avatars over
    /// the limit (FSTagShowTooComplexOnlyARW, on), ours too (FSTagShowOwnARW, off).
    pub tag_complexity: bool,
    pub tag_complexity_too_complex_only: bool,
    pub tag_complexity_own: bool,
    /// The distance to the other avatars in their name tags (FSTagShowDistance,
    /// off), and their names coloured by it (FSTagShowDistanceColors, off),
    /// within the chat, within a shout or farther, as the radar colours them.
    pub tag_distance: bool,
    pub tag_distance_colors: bool,
    /// Display names (UseDisplayNames, on), the username with them
    /// (NameTagShowUsernames, on) as "Firstname Lastname"
    /// (FSNameTagShowLegacyUsernames, on), "Resident" hidden
    /// (FSTrimLegacyNames, on), name changes told in the chat
    /// (FSShowDisplayNameUpdateNotification, on).
    pub use_display_names: bool,
    pub show_usernames: bool,
    /// Which group titles the name tags show (GroupTitlesTagMode, all).
    pub group_titles: crate::world::names::GroupTitles,
    /// Read the former separate switch once; the dropdown now owns this choice (#803).
    #[serde(rename = "hide_own_group_title", skip_serializing)]
    pub(crate) former_hide_own_group_title: bool,
    pub legacy_username_format: bool,
    pub trim_resident: bool,
    pub display_name_notices: bool,
    /// Screen-space reflections.
    pub ssr: bool,
    /// The precision of the normals the reflections read: 0 Automatic (High
    /// with the ray-traced reflections, Standard otherwise), 1 Standard,
    /// 2 High (aurora-render `NormalPrecision`). Apart from the graphics
    /// levels, like the ray tracing quality.
    pub normal_precision: u8,
    /// Preferences › Graphics › Ray tracing.
    pub ray_tracing: RayTracingSettings,
    /// The warning of Deluxe (RT) was shown and accepted once
    /// (ui/options.rs `deluxe_rt_warning`): choosing the level again
    /// applies it at once.
    pub deluxe_rt_warned: bool,
    /// The traced sun's shadows' softness: 1 the real sun's, 0 sharp
    /// (aurora-render `RtTuning`). Apart from `ray_tracing`, which the
    /// graphics levels set.
    pub rt_sun_softness: f32,
    /// The traced lamps' shadows' softness: 1 as measured, 0 sharp.
    pub rt_lamp_softness: f32,
    /// How many of the nearest lamps cast traced shadows.
    pub rt_shadow_lamps: u8,
    /// The traced indirect light's global illumination probes (aurora-render
    /// `RtTuning::probes`): more bounces, and less of the sky's light in a
    /// closed room as `rt_gi_sky_kept` goes down. On by default; read only with the traced
    /// indirect light.
    pub rt_gi_probes: bool,
    /// How much of the sky's ambient light the places the probes find closed
    /// keep, 0 to 1 (aurora-render `RtTuning::sky_kept`). All of it by
    /// default: a place keeps the ambient it has without ray tracing, as the
    /// Second Life viewer lights it; read only with the probes.
    pub rt_gi_sky_kept: f32,
    /// The ray tracing quality, 0 Low, 1 Medium, 2 High (`RT_QUALITY_HIGH`,
    /// the default and Deluxe (RT)'s image): every traced effect stays on,
    /// traced with fewer samples, at a coarser grid for the indirect light
    /// (aurora-render `LampQuality` and `RtTuning::with_gi_quality`). Apart
    /// from the graphics levels, like the softness.
    pub rt_quality: u8,
    /// Anisotropic filtering: 1 (off), 2, 4, 8, 16.
    pub anisotropy: u16,
    /// Disk cache size (MB) for textures, meshes, animations, objects and inventory.
    pub cache_size_mb: u32,
    /// The folder the cache goes in, "" for the default one (the Legacy
    /// Viewer's CacheLocation): read at startup (cache_location.rs).
    pub cache_location: String,
    /// The folder holding the conversation transcripts, one folder per
    /// account inside, "" for the default one (InstantMessageLogPath).
    pub chat_log_location: String,
    /// Each account's transcripts folder and yes to sharing, per grid
    /// (`chat_log::account_key`, `<grid>/<agent id>`); None keeps the former
    /// shared transcript folder & layout until the first login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) chat_log_accounts: Option<std::collections::BTreeMap<String, chat_log::Preferences>>,
    /// Former pre-split global folder & layout preserved so every account that
    /// upgrades without an entry inherits them instead of losing the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) chat_log_legacy_default: Option<chat_log::Preferences>,
    /// Runtime transcript folder & layout belong to this account after login
    /// (its key in `chat_log_accounts`).
    #[serde(skip)]
    pub(crate) chat_log_account: Option<String>,
    /// The most the simulators may send, all channels together, in kb/s
    /// (ThrottleBandwidthKBPS: the Second Life viewer's default,
    /// `aurora_net::throttle::DEFAULT_KBPS`; the top of the range is
    /// Aurora's, `MAX_SETTING_KBPS`).
    pub bandwidth_kbps: u32,
    /// How many asset downloads may be under way at once (Preferences ›
    /// Network and cache): automatic follows the link, or stays limited
    /// when a network adapter known to drop under it is present
    /// (`net_adapters.rs`). A change applies at once.
    pub download_connections: DownloadConnections,
    /// The number of `DownloadConnections::Custom`
    /// (`aurora_net::CUSTOM_FETCH_SLOTS`). Kept as chosen with an adapter
    /// that allows fewer: `net_adapters::resolve` applies its ceiling.
    pub downloads_at_once: u32,
    /// Connect only to the region we are in (the Legacy Viewer's
    /// FSDisableNeighbourRegionConnections, off): the neighbours are not
    /// shown nor their nearby voice heard (`voice.rs`), and crossings on
    /// foot or in vehicles are less reliable.
    pub no_neighbour_regions: bool,
    /// Preferences › Network and cache › Proxy (the Legacy Viewer's
    /// floater_preferences_proxy.xml): read at startup (`proxy.rs`), applied
    /// at the next start. The SOCKS 5 user name and password are in the
    /// credential store (`credentials::store_proxy`), never here.
    pub proxy: aurora_proxy::ProxySettings,
    pub parcel_visibility: crate::world::parcel_visibility::Settings,
    /// Width of the local chat input in the bottom bar (px, 0 = skin default).
    pub chat_bar_width: f32,
    /// Width of the chat island of the bottom islands (px, 0 = the default
    /// of the screen's width, `ui::bars::dock::default_chat_width`).
    pub chat_island_width: f32,
    /// The bars. While an account is logged in, its own
    /// (interface_account.rs); the file keeps the ones last used, which an
    /// account with none of its own starts from.
    /// None delays migration until the first account enters the world.
    #[serde(rename = "toolbar_common", default)]
    pub toolbar: Option<crate::ui::toolbar::ToolbarSettings>,
    /// Preset identity and its last confirmed snapshot; never exported in a notecard.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::ui::toolbar::selection::or_none"
    )]
    pub(crate) toolbar_selection: Option<crate::ui::toolbar::selection::Selection>,
    /// The one-time notice of the modular interface (`ui::toolbar::notice`)
    /// was answered, or has nothing to announce to this profile.
    pub(crate) interface_notice_seen: bool,
    /// The bars the notice's "Try the Aurora interface" replaced, for the
    /// editor's "Previous interface"; never exported in a notecard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) toolbar_previous: Option<crate::ui::toolbar::profile::Profile>,
    /// Keep the earlier per-account layouts through saves made before login.
    #[serde(rename = "toolbar", default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub(crate) legacy_toolbars: std::collections::HashMap<uuid::Uuid, crate::ui::toolbar::ToolbarSettings>,
    /// Volumes and toggles (Firestorm volume panel).
    pub audio: AudioSettings,
    /// Parcel media and media on a prim.
    pub media: crate::media::MediaSettings,
    /// Name tag, minimap and chat colors (Firestorm color preferences).
    pub colors: ColorSettings,
    /// Rebindable keyboard / mouse controls.
    #[serde(default = "legacy_keybindings")]
    pub keybinds: crate::keybinds::KeyBindings,
    /// A copy of Command Search's two keys, written with every save. An
    /// Aurora from before the palette writes its own whole shortcut table,
    /// without it, when a shortcut is changed there, but keeps this value,
    /// from which the keys come back (`sanitized`).
    pub(crate) command_search_keys: Option<[Option<crate::keybinds::Binding>; 2]>,
    /// Read the former single-key setting once; new files use HudDrag's two slots.
    #[serde(rename = "hud_drag_key", skip_serializing)]
    pub(crate) legacy_hud_drag_key: Option<crate::keybinds::HoldKey>,
    /// Bumped when defaults change in a way that must reach existing settings
    /// (missing in older files: 0).
    #[serde(default)]
    pub settings_version: u32,
    /// The file as a newer Aurora wrote it, to write it back without losing
    /// what this build does not know (`tolerant::merge_over_newer`).
    #[serde(skip)]
    pub(crate) newer_file: Option<std::sync::Arc<NewerFile>>,
    /// No settings file existed: the graphics level is chosen for the
    /// graphics card once it is known (`graphics_presets::for_machine`).
    #[serde(skip)]
    pub new_profile: bool,
    /// settings.json was there but could not be read at the start (another
    /// program held it): this session runs on the defaults and never writes
    /// over the player's file, rather than taking it for a first launch.
    #[serde(skip)]
    pub(crate) save_blocked: bool,
    /// The keyboard's defaults were placed for a layout that may only stand
    /// in for the active one (a new profile, or a file older than version
    /// 53). Keep this pending across a save and restart until the window hears its layout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub defaults_follow_reported_layout: bool,
    /// Version 33 turned the camera's limits back on in this file: the login
    /// screen says so once (`ui/login/camera_limits_notice.rs`).
    #[serde(skip)]
    pub camera_limits_restored: bool,
}

/// The default strength of GTAO's indirect light: at 1 (one physical
/// bounce) it hardly shows in the demo's coloured corner, at 2 a glow starts
/// around the foot of objects, at 4 it is grainy (captures of 2026-10-17).
pub(crate) const SCREEN_INDIRECT_INTENSITY: f32 = 1.5;

/// The default shadow softness, 0.25 (a light about 0.6 degrees across, close
/// to the real sun (0.53 degrees, a softness of 0.23); 1 is 2.3 degrees), and the range of the slider.
pub(crate) const SHADOW_SOFTNESS: f32 = 0.25;
pub(crate) const SHADOW_SOFTNESS_MAX: f32 = 2.0;
/// The shadows as the Legacy Viewer draws them.
pub(crate) const SHADOW_INTENSITY: f32 = 1.0;

pub(crate) const DEFAULT_GROUND_FEET_HEIGHT: f32 = 0.4;
pub(crate) const DEFAULT_GROUND_FEET_AVATARS: u32 = 5;
pub(crate) const MAX_GROUND_FEET_AVATARS: u32 = 100;
pub(crate) const MAX_GROUND_FEET_HEIGHT: f32 = 1.0;

pub(crate) fn foot_height_limit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_GROUND_FEET_HEIGHT)
    } else {
        DEFAULT_GROUND_FEET_HEIGHT
    }
}

/// `AURORA_GROUND_FEET=0|1`: Aurora's foot placement for this launch,
/// without changing the shared setting (a profile of the placement
/// must not change it for the next viewers). Read once: the frame
/// loop asks for it every frame.
pub fn ground_feet_override() -> Option<bool> {
    static OVERRIDE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| ground_feet_env(std::env::var("AURORA_GROUND_FEET").ok().as_deref()))
}

fn ground_feet_env(value: Option<&str>) -> Option<bool> {
    match value?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

pub(crate) const DEFAULT_GROUND_SIT_HEIGHT: f32 = 0.25;
pub(crate) const MAX_GROUND_SIT_HEIGHT: f32 = 0.5;

pub(crate) fn ground_sit_limit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_GROUND_SIT_HEIGHT)
    } else {
        DEFAULT_GROUND_SIT_HEIGHT
    }
}

/// Limits of Preferences › Appearance › Text size, a multiplier of every
/// interface font. The Legacy Viewer stops at +2 points (FSFontSizeAdjustment,
/// panel_preferences_UI.xml, about 1.2×); Aurora goes up to twice the size for
/// visually impaired users (#1227), on top of the interface scale.
pub(crate) const FONT_SCALE_MIN: f32 = 0.8;
pub(crate) const FONT_SCALE_MAX: f32 = 2.0;

/// The default strength of the bloom (half of the light over its threshold).
pub(crate) const BLOOM_STRENGTH: f32 = 0.5;
/// Planet curvature's radius (km): the Earth's, and the slider's range.
pub(crate) const PLANET_RADIUS_KM: f32 = aurora_render::curvature::EARTH_RADIUS / 1000.0;
pub(crate) const PLANET_RADIUS_KM_RANGE: std::ops::RangeInclusive<f32> =
    aurora_render::curvature::RADIUS_MIN / 1000.0..=aurora_render::curvature::RADIUS_MAX / 1000.0;

/// Far terrain's distance (km) and its slider's range: down to a region's
/// width, for the land of one region (an island) past a short draw distance.
pub(crate) const FAR_TERRAIN_KM_DEFAULT: f32 = 8.0;
pub(crate) const FAR_TERRAIN_KM: std::ops::RangeInclusive<f32> = 0.25..=16.0;
/// Its slider's step (km).
pub(crate) const FAR_TERRAIN_KM_STEP: f64 = 0.25;

/// The sun's and the moon's rays' strength (`Settings::sun_rays_strength`).
pub(crate) const SUN_RAYS_STRENGTH_DEFAULT: f32 = 0.5;
pub(crate) const SUN_RAYS_STRENGTH: std::ops::RangeInclusive<f32> = 0.05..=1.0;

/// RenderTonemapMix's default (settings.xml).
pub(crate) const TONEMAP_MIX: f32 = 0.7;

/// The longest group chat snooze, as the Legacy Viewer's (GroupSnoozeTime,
/// an S32 of seconds).
pub(crate) const GROUP_SNOOZE_MAX_MINUTES: u32 = i32::MAX as u32 / 60;

/// RenderMaxTextureResolution's default and top (settings.xml,
/// MAX_IMAGE_SIZE_DEFAULT), and the choices of its dropdown
/// (panel_preferences_graphics1.xml).
pub(crate) const MAX_TEXTURE_RESOLUTION: u32 = 2048;
pub(crate) const MAX_TEXTURE_RESOLUTIONS: [u32; 3] = [512, 1024, MAX_TEXTURE_RESOLUTION];

/// A maximum texture resolution as one of the dropdown's choices, never
/// above what was asked (the Legacy Viewer clamps it to 512..2048).
pub(crate) fn max_texture_resolution_choice(v: u32) -> u32 {
    MAX_TEXTURE_RESOLUTIONS
        .into_iter()
        .rev()
        .find(|&c| c <= v)
        .unwrap_or(MAX_TEXTURE_RESOLUTIONS[0])
}

const SETTINGS_VERSION: u32 = 63;

/// The world render percentage that draws at the display's logical
/// resolution, as the Legacy Viewer does on a Mac with RenderHiDPI 0: 50 on
/// a 2× display, 67 on 1.5× and 100 on 1×. Rounded, then kept in the
/// setting's range (a 3× display stays at 50); an unreadable scale leaves
/// the world native.
pub fn auto_render_scale(scale_factor: f64) -> u32 {
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return 100;
    }
    (100.0 / scale_factor).round().clamp(50.0, 100.0) as u32
}

/// `settings.json` from a newer build: the document, what this build loaded
/// from it, and the top-level keys to leave as they were unless changed here
/// (those this build could not read, and the version).
#[derive(Debug)]
pub(crate) struct NewerFile {
    theirs: serde_json::Value,
    loaded: serde_json::Value,
    kept: Vec<String>,
}

/// RGBA color (sRGB, straight alpha).
pub type Rgba = [u8; 4];

const fn hex(v: u32) -> Rgba {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
}

/// Firestorm color preferences (colors.xml names in comments); defaults
/// follow the Aurora skin palette.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ColorSettings {
    // name tags
    /// Display names colored by who the avatar is to us (me, friend, Linden,
    /// blocked), on the plates and the classic tags; off, every name is in
    /// the theme's ink. On by default since 2026-10-28 (the human's choice:
    /// friends stand out in a crowd), as the Legacy Viewer always colors them
    /// (LLVOAvatar::getNameTagColor).
    pub relation_names: bool,
    pub tag_me: Rgba,
    pub tag_friend: Rgba,
    pub tag_muted: Rgba,
    pub tag_linden: Rgba,
    /// Display name equals the username (NameTagMatch).
    pub tag_match: Rgba,
    /// Custom display name (NameTagMismatch).
    pub tag_mismatch: Rgba,
    // minimap
    pub map_me: Rgba,
    pub map_other: Rgba,
    pub map_friend: Rgba,
    pub map_linden: Rgba,
    pub map_muted: Rgba,
    pub map_ranges: bool,
    pub map_whisper_on: bool,
    pub map_say_on: bool,
    pub map_shout_on: bool,
    pub map_whisper: Rgba,
    pub map_say: Rgba,
    pub map_shout: Rgba,
    // chat messages
    pub chat_mine: Rgba,
    pub chat_others: Rgba,
    pub chat_objects: Rgba,
    pub chat_friends: Rgba,
    pub chat_linden: Rgba,
    pub chat_muted: Rgba,
    pub chat_system: Rgba,
    /// Script errors (DEBUG_CHANNEL).
    pub chat_errors: Rgba,
    pub chat_object_im: Rgba,
    /// llOwnerSay.
    pub chat_owner: Rgba,
    pub chat_urls: Rgba,
    /// secondlife:/// links.
    pub chat_slurl: Rgba,
    /// llRegionSayTo.
    pub chat_direct: Rgba,
    /// FSBeyondNearbyChatColorDiminishFactor (0.8): the opacity of a nearby
    /// line said beyond the say range, 1 as bright as the others.
    pub chat_beyond_range: f32,
    // sender names
    pub sender_avatar: Rgba,
    pub sender_object: Rgba,
    // chat mentions
    pub mention_text: Rgba,
    pub mention_residents: Rgba,
    pub mention_me: Rgba,
}

impl Default for ColorSettings {
    fn default() -> Self {
        ColorSettings {
            relation_names: true,
            tag_me: hex(0xFFFFFF),
            tag_friend: hex(0x818CF8),
            tag_muted: hex(0x6F7BA0),
            tag_linden: hex(0xF472B6),
            tag_match: hex(0xE8EDFB),
            tag_mismatch: hex(0xE8EDFB),
            map_me: hex(0x8B5CF6),
            map_other: hex(0x4ADE80),
            // gold since version 52: the indigo of the friends' tags and chat
            // lines sank into the map tiles, next to our own violet
            map_friend: hex(0xFBBF24),
            map_linden: hex(0xF472B6),
            map_muted: hex(0x6F7BA0),
            map_ranges: true,
            map_whisper_on: true,
            map_say_on: true,
            map_shout_on: true,
            map_whisper: hex(0x6CC24A),
            map_say: hex(0x6CC24A),
            map_shout: hex(0xE0661A),
            chat_mine: hex(0x9AA6C6),
            chat_others: hex(0xE8EDFB),
            chat_objects: hex(0x4ADE80),
            chat_friends: hex(0x818CF8),
            chat_linden: hex(0xF472B6),
            chat_muted: hex(0x6F7BA0),
            chat_system: hex(0x9AA6C6),
            chat_errors: hex(0xF87171),
            chat_object_im: hex(0xA78BFA),
            chat_owner: hex(0xFCD34D),
            chat_urls: hex(0x5EEAD4),
            // every clickable link of a text (web, place, avatar, group)
            // shares the brand teal
            chat_slurl: hex(0x5EEAD4),
            chat_direct: hex(0xFB923C),
            chat_beyond_range: 0.8,
            sender_avatar: hex(0xC4B5FD),
            sender_object: hex(0x4ADE80),
            mention_text: hex(0xFCD34D),
            mention_residents: hex(0x8B5CF6),
            mention_me: hex(0x4F46E5),
        }
    }
}

/// Index of the voice channel in the audio settings (`audio_channels`).
pub const VOICE_CHANNEL: usize = 6;

/// Audio channels in Firestorm's order: Main, Interface, Ambient, Sounds,
/// Music, Multimedia, Voice.
pub fn audio_channels() -> [&'static str; 7] {
    [
        aurora_i18n::tr!("settings-main"),
        aurora_i18n::tr!("common-interface"),
        aurora_i18n::tr!("common-ambient"),
        aurora_i18n::tr!("common-sounds"),
        aurora_i18n::tr!("common-music"),
        aurora_i18n::tr!("settings-multimedia"),
        aurora_i18n::tr!("common-voice"),
    ]
}

/// ShowStreamMetadata: 0 off, 1 toast, 2 nearby chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StreamTitleShow {
    Off,
    Toast,
    #[default]
    Chat,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioSettings {
    pub explorer: crate::ui::sound_explorer::Filters,
    /// VoiceEarLocation, VoiceAutomaticGainControl, VoiceEchoCancellation and
    /// VoiceNoiseSuppressionLevel (panel_preferences_sound.xml).
    pub voice_ear: VoiceEar,
    pub voice_automatic_gain: bool,
    pub voice_echo_cancellation: bool,
    pub voice_noise_suppression: u8,
    pub lip_sync: bool,
    pub voice_visualizer: bool,
    pub voice_visualizer_self: bool,
    pub voice_visualizer_dot: bool,
    pub voice_visualizers_in_calls: bool,
    pub conversation_voice_indicator: bool,
    /// Volume 0..1 per channel (`AUDIO_CHANNELS`).
    pub volume: [f32; 7],
    /// The volume sliders follow a loudness curve instead of the gain
    /// (issue #463, off; `widgets::volume_slider`). The stored volumes stay
    /// linear gains either way.
    pub perceptual_volume: bool,
    pub muted: [bool; 7],
    /// Channel enabled (checkbox; the master has none).
    pub enabled: [bool; 7],
    /// FSAutoUnmuteAmbient / FSAutoUnmuteSounds: a teleport unmutes the
    /// ambient sounds / the sound effects (off, as there; a line in the
    /// nearby chat says so).
    pub auto_unmute_ambient: bool,
    pub auto_unmute_sounds: bool,
    /// Play the parcel music automatically when entering a parcel
    /// (FSParcelMusicAutoPlay, off by default: the radio toggle starts it).
    pub music_autoplay: bool,
    /// Fade the parcel music when its station changes (the Legacy Viewer's
    /// FSFadeAudioStream, on), over these seconds in and out
    /// (FSAudioMusicFadeIn 3, FSAudioMusicFadeOut 2; 0 to 10).
    pub music_fade: bool,
    pub music_fade_in: f32,
    pub music_fade_out: f32,
    /// Play parcel media automatically.
    pub media_autoplay: bool,
    /// Where the parcel music's title is told when it changes (the Legacy
    /// Viewer's ShowStreamMetadata: nearby chat).
    pub stream_title: StreamTitleShow,
    /// Also say it on a script channel (StreamMetadataAnnounceToChat, off;
    /// StreamMetadataAnnounceChannel, 362394).
    pub stream_title_announce: bool,
    pub stream_title_channel: i32,
    /// World › Stream title shown, kept between sessions (the Legacy
    /// Viewer's fs_streamtitle saves its visibility; off).
    pub stream_title_window: bool,
    /// Aurora: the stream title as its text alone, laid over the world and
    /// moved anywhere, instead of the window (off).
    pub stream_title_text_only: bool,
    /// Titles kept in its history (FSStreamtitleHistoryLength, 10).
    pub stream_title_history: u32,
    /// Cut every sound while the window is minimised (MuteWhenMinimized, off).
    pub mute_when_minimized: bool,
    /// Output device name (empty = system default).
    pub output_device: String,
    /// Voice-only output device, the counterpart of the Legacy Viewer's
    /// `VoiceOutputAudioDevice` (`LLPanelVoiceDeviceSettings`,
    /// indra/newview/llpanelvoicedevicesettings.cpp). Two deliberate
    /// differences: empty follows Aurora's `output_device`, where the Legacy
    /// Viewer's "Default" is the system's default playout device
    /// (indra/llwebrtc/llwebrtc.cpp); and a chosen device that is missing is
    /// kept, voice playing on `output_device` until it comes back, where the
    /// Legacy Viewer's panel rewrites the setting to "Default".
    pub voice_output_device: String,
    /// Microphone name (empty = system default).
    pub input_device: String,
    /// Connect to voice chat.
    pub voice_enabled: bool,
    /// Microphone button of the bottom bar: false = toggle (click on / click
    /// off), true = hold to talk (Firestorm PushToTalkToggle inverted).
    pub mic_hold: bool,
    /// Close the microphone while muted, so that a Bluetooth headset leaves
    /// its hands-free mode (StopMicCaptureWhenMuted, the LL viewer 26.5's
    /// "Bluetooth only: Better in-world audio", on; off is "Better voice":
    /// open the whole time voice is on).
    pub stop_mic_when_muted: bool,
    /// Microphone gain (0..2).
    pub mic_gain: f32,
    /// Collision sounds (EnableCollisionSounds, on).
    pub collision_sounds: bool,
    /// Sounds of other avatars' gestures (EnableGestureSounds, on).
    pub gesture_sounds: bool,
    /// Where world sounds and media are heard from: the camera or the
    /// avatar (MediaSoundsEarLocation, panel_preferences_sound.xml; camera).
    pub media_sounds_ear: VoiceEar,
    /// Doppler shift of moving world sounds, 0 (off) to 2: the Legacy
    /// Viewer's is a fixed 1 (AUDIO_LEVEL_DOPPLER, llvieweraudio.cpp).
    pub doppler: f32,
    /// World sounds muffled behind walls and objects (Aurora's own, on;
    /// off: heard unobstructed, as in the Legacy Viewer).
    pub sound_occlusion: bool,
    /// World sounds rendered binaurally, for headphones (Aurora's own,
    /// off: on speakers it sounds wrong; off pans them, as in the Legacy
    /// Viewer).
    pub sound_hrtf: bool,
    /// World sounds reverberated by the surroundings: a room, a hall, the
    /// open air (Aurora's own, off; off: dry, as in the Legacy Viewer).
    pub sound_reverb: bool,
    /// Interface sounds (IM, money, teleport, windows, menus, typing...;
    /// Firestorm's PlayModeUISnd* defaults).
    pub ui_sounds: bool,
    /// Each interface sound: played or not, asset (UISnd* / PlayModeUISnd*).
    pub ui: crate::ui_sound::UiSoundSettings,
    /// Saved music stream URLs (FSStreamList "audio", FIRE-593), offered by
    /// the "Sound" tab of About Land.
    pub saved_streams: Vec<String>,
    /// Decline every incoming group / conference / resident voice call
    /// (VoiceCallsRejectGroup / AdHoc / P2P, off).
    pub reject_group_calls: bool,
    pub reject_adhoc_calls: bool,
    pub reject_p2p_calls: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            explorer: Default::default(),
            voice_ear: VoiceEar::Camera,
            voice_automatic_gain: true,
            voice_echo_cancellation: true,
            voice_noise_suppression: 4,
            lip_sync: true,
            voice_visualizer: true,
            voice_visualizer_self: true,
            voice_visualizer_dot: true,
            voice_visualizers_in_calls: true,
            conversation_voice_indicator: true,
            volume: [0.8, 0.5, 0.5, 0.5, 0.4, 0.5, 0.7],
            perceptual_volume: false,
            muted: [false; 7],
            enabled: [true; 7],
            auto_unmute_ambient: false,
            auto_unmute_sounds: false,
            music_autoplay: false,
            music_fade: true,
            music_fade_in: 3.0,
            music_fade_out: 2.0,
            media_autoplay: false,
            stream_title: StreamTitleShow::Chat,
            stream_title_announce: false,
            stream_title_channel: 362394,
            stream_title_window: false,
            stream_title_text_only: false,
            stream_title_history: 10,
            mute_when_minimized: false,
            output_device: String::new(),
            voice_output_device: String::new(),
            input_device: String::new(),
            voice_enabled: true,
            mic_hold: false,
            stop_mic_when_muted: true,
            mic_gain: 1.0,
            collision_sounds: true,
            gesture_sounds: true,
            media_sounds_ear: VoiceEar::Camera,
            doppler: 1.0,
            sound_occlusion: true,
            sound_hrtf: false,
            sound_reverb: false,
            ui_sounds: true,
            ui: Default::default(),
            saved_streams: Vec::new(),
            reject_group_calls: false,
            reject_adhoc_calls: false,
            reject_p2p_calls: false,
        }
    }
}

/// VoiceEarLocation and MediaSoundsEarLocation (panel_preferences_sound.xml):
/// the same two choices for voice and for sounds and media.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum VoiceEar {
    #[default]
    Camera,
    Avatar,
}

impl AudioSettings {
    /// What the enable box of a channel switches. The voice one is the voice
    /// connection itself, microphone included (EnableVoiceChat of
    /// panel_preferences_sound.xml and panel_volume_pulldown.xml).
    pub fn channel_box(&mut self, i: usize) -> &mut bool {
        if i == VOICE_CHANNEL {
            &mut self.voice_enabled
        } else {
            &mut self.enabled[i]
        }
    }

    /// The state of [`AudioSettings::channel_box`].
    pub fn channel_on(&self, i: usize) -> bool {
        if i == VOICE_CHANNEL { self.voice_enabled } else { self.enabled[i] }
    }

    pub fn world_voice_visualizer(&self, own: bool, in_call: bool, mouselook: bool) -> bool {
        self.voice_visualizer && (!in_call || self.voice_visualizers_in_calls) && (!own || (self.voice_visualizer_self && !mouselook))
    }
    pub fn mic_processing(&self) -> aurora_audio::MicProcessing {
        aurora_audio::MicProcessing {
            automatic_gain: self.voice_automatic_gain,
            echo_cancellation: self.voice_echo_cancellation,
            noise_suppression: self.voice_noise_suppression.min(4),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let saved = crate::graphics_presets::saved::Saved::default();
        Settings {
            update_mode: crate::updater::Mode::Ask,
            update_check_interval: crate::updater::Interval::default(),
            update_channel: aurora_updater::feed::Channel::Stable,
            ignored_update: String::new(),
            update_grace: None,
            area_search: Default::default(),
            crash_reports: CrashReports::Ask,
            language: "default".into(),
            language_is_public: true,
            custom_language: false,
            custom_language_file: String::new(),
            browser_home_page: crate::ui::web_browser::DEFAULT_HOME.into(),
            browser_behavior: BrowserBehavior::default(),
            show_bug_report: true,
            show_stand_fly_panel: true,
            show_huds: true,
            sun_beacon: false,
            moon_beacon: false,
            beacons: Default::default(),
            director_record: Default::default(),
            world_overlays: Default::default(),
            debug: DebugView::default(),
            dev_toolbox: None,
            build: Default::default(),
            camera: Default::default(),
            crosshair: Default::default(),
            pointer: Default::default(),
            joystick: Default::default(),
            gamepad: crate::joystick::Settings::gamepad_defaults(),
            game_control: Default::default(),
            pending_legacy_gamepad: None,
            auto_hover_height: false,
            second_camera_framing: Default::default(),
            auto_hover_offset: 0.0,
            crouch_hover_glide: crate::world::hover_height::DEFAULT_CROUCH_GLIDE,
            hover_height_accounts: None,
            hover_height_account: None,
            contacts: Default::default(),
            radar: Default::default(),
            friends_list: Default::default(),
            inventory: Default::default(),
            texture_library: Default::default(),
            gestures: Default::default(),
            shape_show_hints: true,
            shape_height_feet: false,
            customize_animation: true,
            appearance_camera_movement: true,
            bento_idle: false,
            imports: Default::default(),
            script_editor: Default::default(),
            username: String::new(),
            remember_username: true,
            last_login: None,
            remember_password: false,
            debug_settings_changed_only: false,
            debug_settings_warning_ignored: false,
            grid: GridChoice::SecondLife,
            custom_login_uri: "http://127.0.0.1:9000/".into(),
            grids: Vec::new(),
            unencrypted_logins: Vec::new(),
            start_location: "last".into(),
            start_region: String::new(),
            draw_distance: saved.quality.draw_distance,
            draw_distance_stepping: false,
            draw_distance_stepping_interval: 20,
            draw_stepping: None,
            autotune: Default::default(),
            autotune_hold: None,
            test_hold: None,
            gpu_adapter: String::new(),
            gpu_driver_dismissed: String::new(),
            allow_overlays: false,
            vsync: false,
            direct_present: false,
            shadows: saved.shadows,
            force_midday: false,
            time_of_day: 0,
            env_manual_transition: 0.0,
            env_persist: true,
            weather: Default::default(),
            env_lists_by_name: false,
            sea: Default::default(),
            night_sky: Default::default(),
            night_sky_place: Default::default(),
            night_sky_latitude: crate::world::night_sky::LATITUDE as f32,
            night_sky_longitude: crate::world::night_sky::LONGITUDE as f32,
            night_sky_hour: Default::default(),
            night_sky_gain: crate::world::night_sky::DEFAULT_GAIN,
            night_sky_milky_way: crate::world::night_sky::DEFAULT_MILKY_WAY,
            exposure: saved.exposure,
            sharpen: saved.quality.sharpen,
            glow: saved.quality.glow,
            bloom: saved.quality.effects.bloom,
            bloom_strength: saved.quality.effects.bloom_strength,
            planet_curvature: false,
            planet_radius_km: PLANET_RADIUS_KM,
            far_terrain: false,
            far_terrain_km: FAR_TERRAIN_KM_DEFAULT,
            far_objects: false,
            occlusion_culling: saved.occlusion_culling,
            lod_factor: saved.quality.lod_factor,
            lod_repair: false,
            lod_lighten: true,
            lod_worn_original: true,
            lod_worn_distance: crate::scene::WORN_NEAR,
            lod_test_bar: false,
            smooth_lod: true,
            tree_lod_factor: saved.quality.tree_lod_factor,
            object_fade: true,
            texture_budget_auto: true,
            texture_budget_mb: 1536,
            max_texture_resolution: saved.quality.max_texture_resolution,
            adaptive_texture_loading: 0,
            prioritize_world_textures: false,
            pbr_enabled: saved.quality.pbr_enabled,
            ui_scale: 1.0,
            bar_scale: 1.0,
            use_pie_menu: false,
            world_context_menus: Default::default(),
            particle_filters: Default::default(),
            snap_windows: true,
            windows_stop_left: false,
            windows_stop_right: false,
            windows_stop_bottom: false,
            title_buttons: Default::default(),
            windows_tear_off: false,
            // First launch (no settings file): the radar (People on its
            // first tab, top left), the mini-map (top right) and
            // Conversations (bottom right) are open, as asked by the human;
            // the other windows wait for their button. A saved file keeps
            // what was open at exit, Performance aside (`show_perf`).
            show_perf: false,
            show_chat: true,
            show_minimap: true,
            nearby_chat_window: NearbyChatWindow::Docked,
            show_camera_controls: false,
            show_movement_controls: false,
            standalone_place_details: false,
            inspect_columns: crate::ui::inspect::ALL_COLUMNS,
            inspect_avatar_columns: crate::ui::inspect::AVATAR_COLUMNS,
            stage_light: false,
            landmarks_by_date: true,
            tp_history_zone: HistoryZone::Slt,
            confirm_teleports: true,
            warn_hypergrid_suitcase: true,
            confirm_no_transfer_settings: true,
            confirm_object_bonus: true,
            confirm_return_to_owner: true,
            confirm_attachment_drop: true,
            confirm_script_modify: true,
            confirm_close_all_ims: true,
            confirm_merchant_move: true,
            confirm_merchant_active_change: true,
            confirm_merchant_clear_version: true,
            confirm_merchant_listing_delete: true,
            confirm_merchant_unlist: true,
            region_check_texture_heights: true,
            confirm_payments: true,
            payment_confirm_threshold: 200,
            always_track_payments: false,
            payment_received_opens: crate::world::payments::Opens::Friends,
            former_payment_opens_conversation: None,
            payment_sent_opens: crate::world::payments::Opens::Never,
            former_payment_sent_opens_conversation: None,
            notify_money_received: false,
            notify_direct_payment: true,
            notify_direct_above: false,
            notify_direct_threshold: 200,
            notify_money_above: false,
            notify_money_threshold: 200,
            balance_shows_received: true,
            balance_shows_spent: true,
            maps: MapSettings::default(),
            search: Default::default(),
            show_people: true,
            people_tab: 0,
            show_inventory: false,
            show_appearance: false,
            appearance_fill_previews: false,
            wearable_favorites_sort: Default::default(),
            wearable_favorites_order: Default::default(),
            appearance_tab: 0,
            appearance_outfit_sort: Default::default(),
            show_ao: false,
            ao: Default::default(),
            bridge: Default::default(),
            movements: Default::default(),
            friends_only: Default::default(),
            parcel_music_accounts: Default::default(),
            snapshot: Default::default(),
            world_look: Default::default(),
            dof: saved.dof,
            motion_blur: saved.motion_blur,
            loading_backdrop: true,
            mouse_sensitivity: 1.0,
            window_width: 1600,
            window_height: 900,
            window_x: None,
            window_y: None,
            window_maximized: false,
            window_display: None,
            outside_window_placements: Default::default(),
            window_display_recovery: true,
            window_fullscreen: false,
            mfa_hash: String::new(),
            mfa_hash_for: None,
            font: crate::ui::fonts::DEFAULT.into(),
            font_scale: 1.0,
            chat_font_scale: 1.0,
            chat_timestamps_nearby: true,
            chat_timestamps_im: true,
            former_chat_timestamps: None,
            show_chat_channel: false,
            show_recent_emojis: false,
            show_recent_emojis_legacy: false,
            recent_emojis_toggle: RecentEmojisToggle::RightClick,
            script_errors_in_chat: true,
            script_errors_to_channel: false,
            script_errors_channel: 1,
            compact_automated_chat: false,
            group_emotes: false,
            chat_show_usernames: false,
            compact_im_system_lines: false,
            compact_keyword_alerts: false,
            blocked_chat: BlockedChat::Hidden,
            mark_unnamed_objects: false,
            chat_keep_focus: true,
            chat_enter_toggles: false,
            chat_enter_last_field: false,
            chat_gesture_autocomplete: true,
            chat_name_prediction: true,
            colon_emote: false,
            auto_close_ooc: false,
            chat_mention_autocomplete: true,
            chat_bar: ChatBar::Always,
            former_autohide_chat_bar: None,
            show_contacts_tab: true,
            conversations_own_windows: false,
            send_typing_state: true,
            play_typing_anim: true,
            play_chat_anim: true,
            type_during_emote: false,
            typing_in_name_tags: true,
            typing_chevron: false,
            chat_bubbles: false,
            chat_bubbles_hide_console: true,
            typing_bubbles: false,
            object_chat_bubbles: false,
            chat_bubble_opacity: 0.5,
            floating_text_fade_distance: 8.0,
            floating_text_fade_range: 4.0,
            floating_text_background: FloatingTextBackground::Off,
            floating_text_background_opacity: 0.75,
            floating_text_hover_highlight: false,
            window_opacity_active: 1.0,
            window_opacity_inactive: 1.0,
            conversations_opacity: 1.0,
            conversations_active_opacity_override: false,
            bar_opacity: 1.0,
            menu_opacity: 1.0,
            console_opacity: crate::ui::surface_opacity::CONSOLE,
            minimap_opacity: crate::ui::surface_opacity::MINIMAP,
            pie_opacity_override: false,
            pie_opacity: crate::ui::surface_opacity::PIE,
            command_search_opacity_override: false,
            command_search_opacity: crate::ui::surface_opacity::COMMAND_SEARCH,
            flash_unread_conversations: true,
            conversation_unread_mark: UnreadMark::Tick,
            chat_latest_button: true,
            flash_conversations_button: true,
            flash_conversations_nearby: true,
            announce_incoming_im: false,
            unread_ims_in_window_title: false,
            chat_thumbnails: ChatThumbnails::ChatBar,
            chat_thumbnails_flash: true,
            chat_thumbnails_scroll: false,
            flash_on_message: true,
            flash_on_object_im: true,
            flash_on_script_dialog: false,
            script_dialog_limit: crate::world::script_dialog_limit::Limit::PerChannel,
            system_notifications: false,
            system_notifications_when_active: false,
            chat_toast_seconds: 20.0,
            chat_console_max_lines: 40,
            chat_lines_direction: ChatLinesDirection::Auto,
            toast_friends_online: true,
            friends_online_in_chat: false,
            presence_position: PresencePosition::TopRight,
            friend_request_prompt: true,
            region_message_prompt: true,
            gift_moment: true,
            gift_moment_colours: true,
            teleport_moment: true,
            request_moment: true,
            moments_from: MomentsFrom::Friends,
            moment_light: true,
            moment_sent: true,
            toast_im: true,
            toast_group_im: false,
            ims_in_notification_center: false,
            im_toast_seconds: 30.0,
            tip_toast_seconds: 10.0,
            toast_gap: TOAST_GAP,
            notification_width: 0.0,
            log_im: true,
            log_nearby: false,
            log_conversations: true,
            conversation_log: Default::default(),
            reopen_ims: false,
            log_show_history: true,
            chat_service_history: true,
            log_dated_names: false,
            log_import_at_login: true,
            log_legacy_layout: false,
            warn_external_links: true,
            trusted_sites: Default::default(),
            mute_all_groups: false,
            mute_groups_without_notices: false,
            group_notices_in_chat: true,
            group_notice_subjects_in_chat: true,
            group_snooze_minutes: 15,
            former_group_snooze_seconds: None,
            group_snooze_ask: false,
            report_blocks: false,
            mute_list_limit: crate::world::mutes::MUTE_LIMIT_DEFAULT,
            show_joined_group_invitations: false,
            script_count_alert: false,
            script_count_threshold: 100,
            sim_version_alert: false,
            hide_object_returns: false,
            object_im_filter: Default::default(),
            omnifilter: Default::default(),
            anti_spam: Default::default(),
            rlva_enabled: false,
            rlva: Default::default(),
            poser: Default::default(),
            pose_stand: Default::default(),
            autoresponse: Default::default(),
            autoresponse_imported: false,
            autoresponse_account: None,
            interface_account: None,
            chat_commands: Default::default(),
            keywords: Default::default(),
            spelling: Default::default(),
            auto_replace: false,
            name_tag_distance: 64.0,
            show_own_name_tag: true,
            show_friend_name_tags: true,
            show_other_name_tags: true,
            temporary_name_tags: false,
            contact_markers: true,
            contact_marker_anchor: MarkerAnchor::AboveName,
            name_tag_show_seconds: 10.0,
            name_tag_declutter: true,
            name_tag_keep_on_screen: true,
            classic_name_tags: false,
            classic_profiles: false,
            profile_rights: true,
            classic_pay_window: false,
            pay_contactless: false,
            legacy_money_tracker: false,
            classic_bars: false,
            command_search: true,
            command_search_menus: false,
            command_search_usage: true,
            place_bar_stretch: true,
            place_bar_rights_text: false,
            favorites_access: FavoritesAccess::Menu,
            favorites_row_folded: false,
            system_island: SystemIsland::default(),
            confirm_hide_interface: true,
            show_name_tags: true,
            immersive_name_tags: false,
            immersive_huds: true,
            show_net_stats: false,
            show_balance: true,
            classic_people: false,
            classic_restart_alert: false,
            classic_chat_lines: false,
            classic_rez_effect: false,
            hover_tips: HoverTips::default(),
            classic_hover_tips: false,
            predict_own_motion: false,
            synchronize_animations: false,
            use_bridge: true,
            sort_received_items: false,
            received_items_since: 0,
            notify_deliveries: true,
            auto_accept_inventory: false,
            auto_accept_inventory_chat: true,
            auto_accept_inventory_notify: true,
            show_accepted_in_inventory: false,
            ground_avatar_feet: false,
            ground_feet_while_moving: false,
            ground_feet_max_height: DEFAULT_GROUND_FEET_HEIGHT,
            ground_sit_height: false,
            ground_sit_max_height: DEFAULT_GROUND_SIT_HEIGHT,
            ground_sit_experimental_limbs: false,
            ground_feet_max_avatars: DEFAULT_GROUND_FEET_AVATARS,
            region_restart: Default::default(),
            collisions: Default::default(),
            reduce_motion: false,
            preview_camera_buttons: false,
            color_blindness: crate::colorblind::Deficiency::Off,
            color_blindness_strength: 1.0,
            high_contrast: false,
            disable_glass: false,
            scroll_bars: crate::scroll_bars::ScrollBars::DEFAULT,
            interface_colors: Default::default(),
            classic_controls: false,
            compact_controls: false,
            compact_movement_controls: false,
            camera_shots: Vec::new(),
            camera_views: Default::default(),
            plates_friends_only_full: false,
            plates_friend_tint: true,
            plates_hover_expand: true,
            plates_jiggle: false,
            plates_click_combo: false,
            plate_click: PlateClick::Nothing,
            plate_shift_click: PlateClick::Nothing,
            plate_ctrl_click: PlateClick::Nothing,
            chat_style: ChatStyle::Aurora,
            chat_column_collapsed: false,
            link_previews: Default::default(),
            gifs: Default::default(),
            conversation_options: Default::default(),
            notifications_style: NotificationsStyle::Aurora,
            world_map_style: WorldMapStyle::Aurora,
            photo_window: PhotoWindowStyle::Aurora,
            photo_held: None,
            photo_fov_before: None,
            director_fov_before: None,
            classic_about_land: false,
            classic_search: false,
            classic_region_estate: false,
            classic_inventory: false,
            classic_outfit_gallery: false,
            outfit_portrait: Default::default(),
            classic_places: false,
            places_sort: PlacesSort::Visit,
            region_tracker_sort: RegionTrackerSort::default(),
            destinations_style: DestinationsStyle::Aurora,
            destinations_wide: true,
            invert_mouse: false,
            arrows_strafe: false,
            world_mouse_walk: false,
            mmo_mouse_buttons: false,
            arrow_keys_always_move: false,
            letter_keys_move: true,
            walk_backwards_without_turning: false,
            turn_to_selected: true,
            avatar_turn_speed: 0.0,
            avatar_rotate_threshold_slow: 60.0,
            avatar_rotate_threshold_fast: 2.0,
            automatic_fly: true,
            automatic_land: true,
            fly_after_teleport: false,
            always_show_tp_cancel: false,
            show_back_slurl: true,
            crouch_toggle: false,
            quickjump: false,
            fly_override_warned: false,
            avatar_align_mini: false,
            vehicle_hud: Default::default(),
            block_click_sit: false,
            rigged_click_animesh: true,
            rigged_click_own: false,
            rigged_click_others: false,
            large_surface_protection: false,
            large_surface_prim_threshold: 75.0,
            large_surface_sculpt_threshold: 150.0,
            large_surface_frame_max: 5000.0,
            revoke_permissions: 0,
            double_click: crate::autopilot::DoubleClick::Nothing,
            double_click_scripted: true,
            follow: Default::default(),
            lookat: Default::default(),
            beams: Default::default(),
            former_look_at: None,
            former_look_at_range: None,
            shadow_quality: saved.quality.shadow_quality,
            projector_shadows: saved.quality.projector_shadows,
            others_attached_lights: true,
            local_light_count: saved.quality.local_light_count,
            projector_shadow_limit: saved.quality.projector_shadow_limit,
            contact_shadows: saved.quality.effects.contact_shadows,
            soft_shadows: saved.quality.effects.soft_shadows,
            shadow_softness: saved.quality.effects.shadow_softness,
            shadow_intensity: SHADOW_INTENSITY,
            antialiasing: saved.quality.antialiasing,
            blend_order: saved.quality.blend_order,
            fsr_quality: saved.fsr_quality,
            fsr_sharpness: saved.fsr_sharpness,
            dlss: false,
            metalfx: false,
            metalfx_reactive: false,
            dlss_model: 0,
            dlss_rr: false,
            dlss_fg: false,
            dlss_fg_frames: 1,
            dlss_reflex: 0,
            dlss_rr_model: 0,
            fsr_fg: false,
            metalfx_fg: false,
            render_scale_percent: 100,
            render_scale_auto: cfg!(target_os = "macos"),
            specular_aa: saved.specular_aa,
            colored_sky_ambient: saved.colored_sky_ambient,
            volumetric_clouds: false,
            sun_rays: false,
            sun_rays_strength: SUN_RAYS_STRENGTH_DEFAULT,
            tonemapper: saved.tonemapper,
            tonemap_mix: saved.tonemap_mix,
            hdr_emissive: saved.quality.hdr_emissive,
            fps_cap: true,
            fps_limit: 60,
            graphics_saved: Default::default(),
            graphics_saved_active: None,
            background_fps_cap: true,
            background_fps_limit: 15,
            background_gpu_pause: true,
            gpu_recovery: true,
            gaming_mode_leave_on_focus: true,
            low_power_fps_cap: true,
            low_power_fps_limit: 30,
            heat_fps_cap: false,
            heat_fps_limit: 30,
            max_particles: saved.quality.max_particles,
            attached_particles: true,
            tracker_beacon: true,
            max_avatars: saved.quality.max_avatars,
            ssao: saved.quality.ssao,
            ao_method: saved.quality.ao_method,
            gtao_quality: saved.quality.gtao_quality,
            water_effects: saved.water_effects,
            screen_indirect_light: saved.quality.effects.screen_indirect_light,
            screen_indirect_intensity: saved.quality.effects.screen_indirect_intensity,
            water_reflections: saved.quality.water_reflections,
            reflection_probes: saved.quality.reflection_probes,
            exposure_steady_dark: true,
            local_exposure: true,
            local_exposure_strength: 1.0,
            probe_count: saved.quality.probe_count,
            probe_range: 512.0,
            probe_refresh: PROBE_REFRESH_DEFAULT,
            max_complexity: saved.quality.max_complexity,
            max_attachment_area: saved.max_attachment_area,
            complexity_notice_seconds: 0,
            loading_avatars: 0,
            avatar_loading_mode: 0,
            avatar_cache: true,
            complexity_mode: 0,
            avatar_physics: saved.avatar_physics,
            avatar_physics_mode: 1,
            avatar_physics_apply_to: 2,
            avatar_physics_strength: 1.0,
            avatar_physics_ears: 1.0,
            avatar_physics_tail: 1.0,
            avatar_physics_tail_objects_while_sitting: true,
            avatar_physics_belly: 1.0,
            avatar_physics_butt: 1.0,
            avatar_physics_breasts: 1.0,
            avatar_physics_hair: 1.0,
            avatar_physics_hair_wind: 1.0,
            avatar_physics_detail: saved.quality.avatar_physics_detail,
            physics_exceptions: Vec::new(),
            render_exceptions: Vec::new(),
            tag_complexity: true,
            tag_complexity_too_complex_only: true,
            tag_complexity_own: false,
            tag_distance: false,
            tag_distance_colors: false,
            use_display_names: true,
            show_usernames: true,
            group_titles: Default::default(),
            former_hide_own_group_title: false,
            legacy_username_format: true,
            trim_resident: true,
            display_name_notices: true,
            mirrors: saved.quality.mirrors,
            ssr: saved.quality.ssr,
            normal_precision: NORMAL_PRECISION_AUTO,
            ray_tracing: saved.quality.effects.ray_tracing,
            deluxe_rt_warned: false,
            rt_sun_softness: RT_SOFTNESS,
            rt_gi_probes: true,
            rt_gi_sky_kept: 1.0,
            rt_lamp_softness: RT_SOFTNESS,
            rt_shadow_lamps: RT_SHADOW_LAMPS_MAX,
            rt_quality: RT_QUALITY_HIGH,
            // an opt-in: the Legacy Viewer sorts its blended faces, and the
            // method's targets take video memory while it is on
            anisotropy: saved.quality.anisotropy,
            cache_size_mb: 20480,
            cache_location: String::new(),
            chat_log_location: String::new(),
            chat_log_accounts: None,
            chat_log_legacy_default: None,
            chat_log_account: None,
            bandwidth_kbps: aurora_net::throttle::DEFAULT_KBPS as u32,
            download_connections: DownloadConnections::Automatic,
            downloads_at_once: aurora_net::LIMITED_FETCH_SLOTS as u32,
            no_neighbour_regions: false,
            proxy: Default::default(),
            parcel_visibility: Default::default(),
            chat_bar_width: 0.0,
            chat_island_width: 0.0,
            toolbar: Default::default(),
            toolbar_selection: None,
            interface_notice_seen: false,
            toolbar_previous: None,
            legacy_toolbars: Default::default(),
            audio: AudioSettings::default(),
            media: Default::default(),
            colors: ColorSettings::default(),
            keybinds: Default::default(),
            command_search_keys: None,
            legacy_hud_drag_key: None,
            settings_version: SETTINGS_VERSION,
            newer_file: None,
            new_profile: false,
            save_blocked: false,
            defaults_follow_reported_layout: false,
            camera_limits_restored: false,
        }
    }
}

/// A file without a shortcut table predates HudDrag. Leave it missing until
/// migration can copy the saved legacy choice instead of an invented default.
fn legacy_keybindings() -> crate::keybinds::KeyBindings {
    let mut kb = crate::keybinds::KeyBindings::default();
    kb.map.retain(|(a, _)| *a != crate::keybinds::Action::HudDrag);
    kb
}

/// Automatic texture memory (MB) from the detected video memory: 70 % of
/// it, at least 1.5 GB left to the rest, never under 768 MB. Integrated
/// GPUs may use a bounded share of a separate shared heap; unknown: 1.5 GB.
pub fn auto_texture_budget(dedicated_mb: Option<u64>, shared_mb: Option<u64>, integrated: bool) -> u64 {
    if integrated && let Some(shared) = shared_mb.filter(|&mb| mb > 0) {
        let total = dedicated_mb.unwrap_or(0).saturating_add(shared);
        let legacy_target = (total.saturating_mul(7) / 10).min(total.saturating_sub(1536)).max(768);
        // Keep the auto setting conservative before the live per-heap
        // budget arrives. The runtime target applies the same cap to its
        // changing VK_EXT_memory_budget value.
        return legacy_target.min(shared / 2);
    }
    match dedicated_mb {
        Some(v) if !integrated && v >= 1024 => (v * 7 / 10).min(v.saturating_sub(1536)).max(768),
        _ if integrated => 2048,
        _ => 1536,
    }
}

/// The offline demo keeps its own settings and cache (a `demo` folder inside
/// each), so test runs never change the user's real ones.
/// `allow_overlays` of a settings file's bytes; false for anything else.
fn allow_overlays_in(file: Option<&[u8]>) -> bool {
    file.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .and_then(|value| value.get("allow_overlays").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// `language` of a settings file's bytes ("default" for anything else),
/// and its language file when its use is chosen.
fn language_in(file: Option<&[u8]>) -> (String, Option<String>) {
    let value = file.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok());
    let language = value
        .as_ref()
        .and_then(|value| value.get("language").and_then(serde_json::Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| "default".into());
    (language, value.as_ref().and_then(language_file_in))
}

/// The language file of a parsed settings file, when its use is chosen.
fn language_file_in(value: &serde_json::Value) -> Option<String> {
    let enabled = value.get("custom_language").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let file = value
        .get("custom_language_file")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    crate::language_file::chosen(enabled, file).map(str::to_owned)
}

fn for_mode(dir: PathBuf) -> PathBuf {
    if std::env::var_os("AURORA_DEMO").is_some() {
        dir.join("demo")
    } else {
        dir
    }
}

/// Unit tests never read or write the user's folders: theirs are in the
/// build folder of the worktree.
fn unit_test_root() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/unit-test-user-data"))
    }
    #[cfg(not(test))]
    {
        None
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(root) = unit_test_root() {
        return root.join("config");
    }
    if let Some(test) = aurora_updater::test_environment() {
        return test.root.join("profile");
    }
    for_mode(default_config_root())
}

/// settings.json's writes refused, the latest one kept: tried again a
/// little later, then less and less often, and once more at exit
/// ([`save_before_exit`]). Nothing reads settings.json back during a
/// session (it is read at the start only), so what a reader sees is the
/// file as before; once a write goes through, the file holds it.
static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-settings-retry", "settings");

/// How long the viewer closing waits for the last try of a refused
/// settings write ([`save_before_exit`]): a flush and the 2 s a file held
/// by another program may take on Windows (atomic_file.rs), as a read waits
/// for a save (`saves::BEFORE_READ`).
const EXIT_RETRY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The viewer closing, after the save threads (`saves::wait`), whose last
/// save of the settings may have been refused and kept owed: tried once
/// more, waited for [`EXIT_RETRY_WAIT`] at most. Past it, a disk that does
/// not answer is not waited for: the viewer closes, and the try ends with
/// the process, settings.json left as it was (atomic_file.rs).
pub fn save_before_exit() {
    finish_owed(&OWED, EXIT_RETRY_WAIT);
}

/// [`save_before_exit`] for the writes kept in `owed`, waiting `timeout` at
/// most: true when its last try ended within it, or none was needed.
fn finish_owed(owed: &crate::save_retry::OwedFiles, timeout: std::time::Duration) -> bool {
    let ended = owed.finish_within(timeout);
    if !ended {
        log::warn!("settings: the last try of a refused write still runs after {timeout:?}; the viewer closes without it");
    }
    ended
}

/// The settings folder before the demo's subfolder.
pub(crate) fn default_config_root() -> PathBuf {
    directories::ProjectDirs::from("org", "Aurora", "AuroraViewer")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Files of one account (LL_PATH_PER_SL_ACCOUNT): contact sets, pinned
/// groups.
pub fn account_dir(agent: &uuid::Uuid) -> PathBuf {
    accounts_dir().join(agent.to_string())
}

/// The folder that holds one folder per account id. An account id says
/// nothing of the grid: what must not cross from one grid to another (the
/// conversation transcripts) adds the grid under it.
pub fn accounts_dir() -> PathBuf {
    config_dir().join("accounts")
}

pub fn cache_dir() -> PathBuf {
    if let Some(root) = unit_test_root() {
        return root.join("cache");
    }
    if let Some(test) = aurora_updater::test_environment() {
        return test.root.join("cache");
    }
    // the folder chosen in the preferences, read at startup (cache_location.rs)
    if let Some(chosen) = crate::cache_location::chosen() {
        return for_mode(chosen.to_path_buf());
    }
    for_mode(default_cache_root())
}

/// The folder of the sealed asset cache (cache.rs), inside [`cache_dir`].
/// A folder of its own: the earlier versions keep files of another format
/// right in [`cache_dir`], so that one never reads the other's files.
pub const ASSET_STORE: &str = "store";

pub fn asset_cache_dir() -> PathBuf {
    // a demo run may have a store of its own, empty or left by an earlier
    // run (docs/TESTING.md)
    if std::env::var_os("AURORA_DEMO").is_some()
        && let Some(store) = std::env::var_os("AURORA_DEMO_STORE").filter(|dir| !dir.is_empty())
    {
        return PathBuf::from(store);
    }
    cache_dir().join(ASSET_STORE)
}

pub(crate) fn default_cache_root() -> PathBuf {
    directories::ProjectDirs::from("org", "Aurora", "AuroraViewer")
        .map(|d| d.cache_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("cache"))
}

/// The cache folders the viewer uses when none is chosen (before the demo's
/// subfolder): the ones a change of folder may remove.
pub fn default_cache_dirs() -> Vec<PathBuf> {
    vec![default_cache_root()]
}

/// Where Aurora's media plugins pack is installed: next to the logs, outside
/// the cache (it survives a cache clear and the viewer's updates) and shared
/// by the offline demo and the real sessions, several hundred MB being
/// downloaded once.
pub fn media_plugins_dir() -> PathBuf {
    if let Some(root) = unit_test_root() {
        return root.join("media-plugins");
    }
    if let Some(test) = aurora_updater::test_environment() {
        return test.root.join("media-plugins");
    }
    directories::ProjectDirs::from("org", "Aurora", "AuroraViewer")
        .map(|d| d.data_local_dir().join("media-plugins"))
        .unwrap_or_else(|| PathBuf::from("media-plugins"))
}

/// What a settings file says of the viewer window: (its maximized state,
/// whether it gives a size).
fn saved_window_state(file: &serde_json::Value) -> (Option<bool>, bool) {
    let maximized = file.get("window_maximized").and_then(serde_json::Value::as_bool);
    let size = file.get("window_width").is_some() || file.get("window_height").is_some();
    (maximized, size)
}

/// Whether the viewer window opens maximized. The state saved at the last
/// exit when there is one: the user who restored the window keeps its size,
/// the one who left it maximized finds it maximized. Without it: maximized
/// on a first launch (no settings file, or one that says nothing of the
/// window), but not when the file gives a size and no state, a size chosen
/// by a script or a test. Never when the size is forced for the run
/// (`forced`: a capture, which needs its exact window).
pub(crate) fn window_starts_maximized(saved_maximized: Option<bool>, saved_size: bool, forced: bool) -> bool {
    !forced && saved_maximized.unwrap_or(!saved_size)
}

/// The lens held over the user's own view angle, set aside while that angle
/// is edited ([`Settings::lend_own_fov`]).
pub struct HeldLens {
    lens: f32,
    director: Option<f32>,
    photo: Option<f32>,
}

impl Settings {
    /// Rendering exception of an avatar: 0 none, 1 never render fully,
    /// 2 always render fully.
    pub fn render_exception(&self, id: &uuid::Uuid) -> u8 {
        let s = id.to_string();
        self.render_exceptions.iter().find(|(x, _)| *x == s).map_or(0, |(_, m)| *m)
    }

    pub fn set_render_exception(&mut self, id: uuid::Uuid, mode: u8) {
        let s = id.to_string();
        self.render_exceptions.retain(|(x, _)| *x != s);
        if (1..=2).contains(&mode) {
            self.render_exceptions.push((s, mode));
        }
    }

    pub fn render_exceptions_map(&self) -> std::collections::HashMap<uuid::Uuid, u8> {
        self.render_exceptions
            .iter()
            .filter_map(|(id, m)| Some((uuid::Uuid::parse_str(id).ok()?, *m)))
            .collect()
    }

    /// Avatar physics override (#1786): 0 preferences, 1 always Enhanced,
    /// 2 always Legacy, 3 off.
    pub fn physics_exception(&self, id: &uuid::Uuid) -> u8 {
        let s = id.to_string();
        self.physics_exceptions.iter().find(|(x, _)| *x == s).map_or(0, |(_, m)| *m)
    }

    pub fn set_physics_exception(&mut self, id: uuid::Uuid, mode: u8) {
        let s = id.to_string();
        self.physics_exceptions.retain(|(x, _)| *x != s);
        if (1..=3).contains(&mode) {
            self.physics_exceptions.push((s, mode));
        }
    }

    pub fn physics_exceptions_map(&self) -> std::collections::HashMap<uuid::Uuid, u8> {
        self.physics_exceptions
            .iter()
            .filter_map(|(id, m)| Some((uuid::Uuid::parse_str(id).ok()?, *m)))
            .collect()
    }

    pub(crate) fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Settings {
        Self::load_from(&Self::path())
    }

    /// Whether the overlays are allowed, before anything else of the viewer
    /// starts (the Vulkan layers are chosen on `main`'s first lines, before
    /// any thread): this one field of the file, no log, no thread; false
    /// when the file or the field is missing or unreadable.
    pub fn allow_overlays_at_start() -> bool {
        allow_overlays_in(std::fs::read(Self::path()).ok().as_deref())
    }

    /// One text field of the settings file as saved, read alone (no repair
    /// of the file, no log): empty when the file or the field is missing.
    pub fn saved_text(field: &str) -> String {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get(field).and_then(|c| c.as_str()).map(str::to_owned))
            .unwrap_or_default()
    }

    /// The saved language, read the same way for the startup splash
    /// (`splash/`), which loads nothing else; "default" (the system's) when
    /// the file or the field is missing. Also the language file, when its
    /// use is chosen.
    pub fn language_at_start() -> (String, Option<String>) {
        language_in(std::fs::read(Self::path()).ok().as_deref())
    }

    fn load_from(path: &Path) -> Settings {
        Self::load_read(path, crate::atomic_file::read_published(path))
    }

    /// [`Self::load_from`] with the file as it was read. Only an absent file
    /// is a first launch: a file another program held too long (a viewer
    /// replacing it, an antivirus) gives the defaults for this session, and
    /// they are never saved over it.
    fn load_read(path: &Path, read: crate::atomic_file::Published) -> Settings {
        use crate::atomic_file::Published;
        // what the file says of the window: nothing on a first launch
        let mut saved_window = (None, false);
        let mut newer = None;
        let (file, refused) = match read {
            Published::Bytes(bytes) => (Some(bytes), None),
            Published::Absent => (None, None),
            Published::Refused(e) => (None, Some(e)),
        };
        let new_profile = file.is_none() && refused.is_none();
        let mut s = file
            .and_then(|b| {
                let Ok(value) = serde_json::from_slice::<serde_json::Value>(&b) else {
                    // rewritten with the defaults at the next save: keep it
                    log::warn!("settings.json is not readable JSON, defaults used");
                    crate::tolerant::backup_bytes(path, b);
                    return None;
                };
                saved_window = saved_window_state(&value);
                // Select before serde fills missing fields: default auto-replies
                // must use the saved locale too, without replacing custom text.
                let file = language_file_in(&value);
                crate::language_file::start(file.as_deref());
                crate::language_file::select(value["language"].as_str().unwrap_or("default"), file.is_some());
                let (s, from_newer) = Self::read_document(value, path, &b)?;
                newer = from_newer;
                Some(s)
            })
            .unwrap_or_default();
        let forced = std::env::var_os("AURORA_CAPTURE").is_some();
        s.window_maximized = window_starts_maximized(saved_window.0, saved_window.1, false);
        if forced {
            s.for_this_launch(|s| s.window_maximized = window_starts_maximized(saved_window.0, saved_window.1, true));
        }
        s.new_profile = new_profile;
        s.defaults_follow_reported_layout |= new_profile;
        if let Some(e) = refused {
            log::error!("settings.json could not be read ({e}): this session uses the defaults and never writes settings.json");
            s.save_blocked = true;
        }
        s.finished(newer)
    }

    /// Reads the parsed file (its `bytes`, for the copy kept of them), leaving out only what this build does not
    /// understand; for a newer build's file, also what to keep of it on save.
    fn read_document(value: serde_json::Value, path: &Path, bytes: &[u8]) -> Option<(Settings, Option<(serde_json::Value, Vec<String>)>)> {
        let version = value["settings_version"].as_u64().unwrap_or(0);
        let Some(mut read) = crate::tolerant::from_value::<Settings>(value.clone(), "settings.json") else {
            crate::tolerant::backup_bytes(path, bytes.to_vec());
            return None;
        };
        if version <= SETTINGS_VERSION as u64 && value.get("gamepad").is_none() && read.value.joystick.enabled {
            read.value.pending_legacy_gamepad = Some(read.value.joystick.clone());
            let mut preset = crate::joystick::Settings::default();
            preset.raw_gamepad_preset();
            if read.value.joystick.mapping == preset.mapping {
                read.value.finish_legacy_gamepad_migration(None);
            }
        }
        if version < 45 && value.get("ray_tracing").is_none() {
            // a file written before ray tracing traced nothing: the earlier
            // levels' migrations compare it so, before the version 45 one
            // turns the shadows on (`sanitized`)
            read.value.ray_tracing = RayTracingSettings::OFF;
        }
        let mut newer = None;
        if version > SETTINGS_VERSION as u64 {
            // No migration runs backwards: `sanitized` only migrates older
            // versions, and the newer number is written back.
            log::info!(
                "settings.json comes from a newer Aurora (version {version}, this build {SETTINGS_VERSION}): \
                 read without migration, its unknown values kept on save"
            );
            let mut kept: Vec<String> = read.dropped.iter().map(|p| crate::tolerant::top_key(p).to_owned()).collect();
            kept.push("settings_version".into());
            kept.sort();
            kept.dedup();
            newer = Some((value, kept));
        }
        if read.repaired() || newer.is_some() {
            crate::tolerant::backup_bytes(path, bytes.to_vec());
        }
        Some((read.value, newer))
    }

    /// Migrated and bounded, remembering a newer build's file to save over.
    fn finished(self, newer: Option<(serde_json::Value, Vec<String>)>) -> Settings {
        let mut s = self.sanitized();
        // the old 2FA value belongs to the account the file names, until a
        // file written since says which one
        s.mfa_hash_for = match s.mfa_hash.is_empty() {
            true => None,
            false => s
                .mfa_hash_for
                .take()
                .or_else(|| Some((s.login_uri(), s.username.trim().to_lowercase()))),
        };
        if let Some((theirs, kept)) = newer
            && let Ok(loaded) = serde_json::to_value(&s)
        {
            s.newer_file = Some(std::sync::Arc::new(NewerFile { theirs, loaded, kept }));
        }
        s
    }

    /// The night sky's place, latitude and longitude agree (a preset gives
    /// its own, Custom keeps the ones typed), within range; the stars'
    /// brightness within 0.5 to 4, the Milky Way's within 0 to 2.
    pub(crate) fn sync_night_sky(&mut self) {
        use crate::world::night_sky::{DEFAULT_GAIN, DEFAULT_MILKY_WAY, GAIN_RANGE, LATITUDE, LONGITUDE, MILKY_WAY_RANGE, within};
        self.night_sky_latitude = match self.night_sky_place.latitude() {
            Some(latitude) => latitude,
            None if self.night_sky_latitude.is_finite() => self.night_sky_latitude.clamp(-90.0, 90.0),
            None => LATITUDE as f32,
        };
        self.night_sky_longitude = match self.night_sky_place.longitude() {
            Some(longitude) => longitude,
            None if self.night_sky_longitude.is_finite() => self.night_sky_longitude.clamp(-180.0, 180.0),
            None => LONGITUDE as f32,
        };
        self.night_sky_gain = within(self.night_sky_gain, GAIN_RANGE, DEFAULT_GAIN);
        self.night_sky_milky_way = within(self.night_sky_milky_way, MILKY_WAY_RANGE, DEFAULT_MILKY_WAY);
    }

    /// Complete only after the old selector identifies a real device. Persist
    /// the source while disconnected so saving defaults cannot lose the upgrade.
    pub(crate) fn migrate_legacy_gamepad(&mut self, snapshot: &crate::joystick::Snapshot) -> bool {
        let Some(source) = &self.pending_legacy_gamepad else { return false };
        if self.gamepad != crate::joystick::Settings::gamepad_defaults() || self.joystick != *source {
            self.pending_legacy_gamepad = None;
            return true;
        }
        let Some(device) = snapshot.devices.iter().find(|d| source.device.is_empty() || d.id == source.device) else {
            return false;
        };
        if device.is_gamepad {
            let id = device.id.clone();
            self.finish_legacy_gamepad_migration(Some(id));
        } else {
            self.pending_legacy_gamepad = None;
        }
        true
    }

    fn finish_legacy_gamepad_migration(&mut self, device: Option<String>) {
        let Some(mut profile) = self.pending_legacy_gamepad.take() else {
            return;
        };
        if let Some(device) = device {
            profile.device = device;
        }
        // Preserve native axes, gains and button indices. New actions start
        // unbound so they cannot shadow a button assigned by the old profile.
        profile.gamepad_layout_version = 1;
        profile.crouch_button = -1;
        profile.reset_view_button = -1;
        profile.first_person.tuning = profile.avatar.clone();
        profile.first_person.jump_button = profile.jump_button;
        profile.first_person.rise_button = profile.rise_button;
        profile.first_person.fall_button = profile.fall_button;
        profile.first_person.crouch_button = -1;
        profile.first_person.zoom_in_button = -1;
        profile.first_person.zoom_out_button = -1;
        self.gamepad = profile;
        self.joystick.enabled = false;
    }

    /// The radius of the planet the world is drawn on (m), None while the
    /// curvature is off (FrameParams::curvature).
    pub(crate) fn planet_radius(&self) -> Option<f32> {
        self.planet_curvature.then_some(self.planet_radius_km * 1000.0)
    }

    pub(crate) fn sanitized(mut self) -> Settings {
        if self.settings_version <= SETTINGS_VERSION {
            self.gamepad.migrate_gamepad_layout();
        }
        if self
            .graphics_saved_active
            .as_ref()
            .is_some_and(|name| !self.graphics_saved.contains_key(name))
        {
            self.graphics_saved_active = None;
        }
        for profile in self.world_context_menus.profiles.values_mut() {
            profile.locked = true;
        }
        self.grids.retain_mut(|grid| grid.validate().is_ok());
        if let Some(on) = self.former_chat_timestamps.take() {
            self.chat_timestamps_nearby = on;
            self.chat_timestamps_im = on;
        }
        if std::mem::take(&mut self.former_hide_own_group_title) {
            self.group_titles = crate::world::names::GroupTitles::AllExceptMine;
        }
        // the payments' two switches became a choice each (#2638), with
        // what they did: friends' payments received, and ours to anyone
        {
            use crate::world::payments::Opens;
            if let Some(on) = self.former_payment_opens_conversation.take() {
                self.payment_received_opens = if on { Opens::Friends } else { Opens::Never };
            }
            if let Some(on) = self.former_payment_sent_opens_conversation.take() {
                self.payment_sent_opens = if on { Opens::Anyone } else { Opens::Never };
            }
        }
        // the shutter's switch of the interface sounds became the photos'
        // own ("Quiet photos"): a shutter turned off there stays off
        if self.audio.ui.play.remove("Snapshot") == Some(false) {
            self.snapshot.sound = false;
        }
        self.sync_night_sky();
        if self.settings_version < 2 {
            // new defaults: 96 m draw distance, LOD factor 2
            self.draw_distance = 96.0;
            self.lod_factor = 2.0;
        }
        if self.settings_version < 3 && self.font == "Inter" {
            // Noto Sans became the default (consistent with the Noto emoji)
            self.font = "Noto Sans".into();
        }
        if self.force_midday {
            // former "always noon" switch
            self.time_of_day = 2;
            self.force_midday = false;
        }
        if let Some(key) = self.legacy_hud_drag_key.take()
            && !self.keybinds.map.iter().any(|(a, _)| *a == crate::keybinds::Action::HudDrag)
        {
            self.keybinds.set(crate::keybinds::Action::HudDrag, 0, Some(key.into_binding()));
        }
        if let Some(keys) = self.command_search_keys.take()
            && !self.keybinds.map.iter().any(|(a, _)| *a == crate::keybinds::Action::CommandSearch)
        {
            for (slot, key) in keys.into_iter().enumerate() {
                self.keybinds.set(crate::keybinds::Action::CommandSearch, slot, key);
            }
        }
        self.keybinds = std::mem::take(&mut self.keybinds).sanitized();
        if self.settings_version < 10
            && self.keybinds.get(crate::keybinds::Action::HudDrag) == [Some(crate::keybinds::HoldKey::Alt.into_binding()), None]
        {
            // Replace the former HUD default without changing custom or cleared slots (#266).
            self.keybinds.set(
                crate::keybinds::Action::HudDrag,
                0,
                Some(crate::keybinds::HoldKey::Ctrl.into_binding()),
            );
        }
        if self.former_look_at.is_some() || self.former_look_at_range.is_some() {
            self.lookat = crate::world::lookat::Settings::from_former(
                self.former_look_at.take(),
                self.former_look_at_range.take(),
                FORMER_LOOK_AT_UNLIMITED,
            );
        }
        self.lookat = self.lookat.sanitized();
        if let Some(seconds) = self.former_group_snooze_seconds.take() {
            // rounded up: a short snooze stays a snooze, not "until the next message"
            self.group_snooze_minutes = seconds.div_ceil(60);
        }
        self.group_snooze_minutes = self.group_snooze_minutes.min(GROUP_SNOOZE_MAX_MINUTES);
        self.ground_feet_max_height = foot_height_limit(self.ground_feet_max_height);
        self.ground_sit_max_height = ground_sit_limit(self.ground_sit_max_height);
        self.ground_feet_max_avatars = self.ground_feet_max_avatars.min(MAX_GROUND_FEET_AVATARS);
        self.camera = std::mem::take(&mut self.camera).sanitized();
        crate::camera::presets::sanitize(&mut self.camera_shots);
        self.camera_views.sanitize();
        if self.settings_version < 5 {
            // new defaults: no vsync, no frame cap (the old "0 = screen rate,
            // 1 = unlimited" setting becomes a switch + value)
            self.vsync = false;
            self.fps_cap = self.fps_limit >= 2;
            if !self.fps_cap {
                self.fps_limit = 120;
            }
        }
        self.fps_limit = self.fps_limit.clamp(10, 500);
        self.mute_list_limit = crate::world::mutes::clamp_limit(self.mute_list_limit);
        self.background_fps_limit = self.background_fps_limit.clamp(1, 120);
        for limit in [&mut self.low_power_fps_limit, &mut self.heat_fps_limit] {
            *limit = (*limit).clamp(crate::power_saving::LIMIT_MIN, crate::power_saving::LIMIT_MAX);
        }
        // the Legacy Viewer's sliders: 0 to 10 s
        for (secs, default) in [(&mut self.audio.music_fade_in, 3.0), (&mut self.audio.music_fade_out, 2.0)] {
            *secs = if secs.is_finite() { secs.clamp(0.0, 10.0) } else { default };
        }
        if self.settings_version < 6 {
            // new defaults: texture memory from the detected VRAM, 20 GB disk cache
            self.texture_budget_auto = true;
            if self.cache_size_mb == 4096 {
                self.cache_size_mb = 20480;
            }
        }
        if self.settings_version < 7 {
            // new default: parcel music waits for the radio toggle (Firestorm)
            self.audio.music_autoplay = false;
        }
        if self.settings_version < 8 && self.colors.chat_slurl == hex(0x6F7BA0) {
            // new default: SL links (places, avatars, groups) in the link teal
            self.colors.chat_slurl = ColorSettings::default().chat_slurl;
        }
        if self.settings_version < 9 {
            // new default: the background cap is on (a window left behind no
            // longer keeps the GPU and the desktop busy)
            self.background_fps_cap = true;
        }
        if self.settings_version < 11 {
            // the names were colored by relation on the classic tags only:
            // whoever used them keeps their colors, the plates turn white
            self.colors.relation_names = self.classic_name_tags;
        }
        if self.settings_version < 4 {
            // walking: arrow keys only (no more WASD / ZQSD by default)
            self.keybinds.drop_letter_walk();
        }
        if self.settings_version < 12 {
            // letter shortcuts follow the layout (M is the M key on AZERTY)
            self.keybinds.follow_layout_letters();
        }
        if self.settings_version < 13 && self.chat_style == ChatStyle::Bubbles {
            // the bubbles were the default every file wrote: Aurora's
            // workspace takes their place; the Firestorm lines, a choice, stay
            self.chat_style = ChatStyle::Aurora;
        }
        if self.settings_version < 14 {
            // new defaults: unrestricted camera, no camera collisions (every
            // file wrote the old "off" defaults; version 33 turns them off
            // again)
            self.camera.disable_constraints = true;
            self.camera.ignore_sim_constraints = true;
        }
        if self.settings_version < 15 {
            // new default: Contacts shown in Conversations (every file wrote
            // the old "hidden" default)
            self.show_contacts_tab = true;
        }
        if self.settings_version < 16 && self.font == crate::ui::fonts::NOTO {
            // Inter is the default interface font again: every file wrote
            // the former default, Noto Sans (version 3 had moved Inter to it)
            self.font = crate::ui::fonts::DEFAULT.into();
        }
        if self.settings_version < 17 {
            // new default: the chat bar keeps the keyboard after sending
            // (every file wrote the old "off")
            self.chat_keep_focus = true;
        }
        if self.settings_version < 18 {
            // Deluxe now takes GTAO: a profile still exactly on the former
            // Deluxe follows it, any other keeps its occlusion
            crate::graphics_presets::upgrade_deluxe(&mut self);
        }
        if self.settings_version < 19 {
            // Deluxe now also takes the bloom, the contact shadows and the
            // indirect light: the same rule, a profile still exactly on the
            // Deluxe of version 18 follows it
            crate::graphics_presets::upgrade_deluxe_effects(&mut self);
        }
        if self.settings_version < 20 {
            // the bloom and the indirect light are experimental and left
            // Deluxe, and High takes GTAO at Medium quality: a profile still
            // exactly on the Deluxe or the High of version 19 follows it,
            // any other keeps its values
            crate::graphics_presets::upgrade_deluxe_experimental(&mut self);
            crate::graphics_presets::upgrade_high_gtao(&mut self);
        }
        if self.settings_version < 21 {
            // the levels of 2026-10-17 (GTAO from Medium up, contact shadows
            // in High and Deluxe, indirect light and 192 m in Deluxe): a
            // profile still exactly on the Medium, High or Deluxe of version
            // 20 follows it, any other keeps its values
            crate::graphics_presets::upgrade_levels_v21(&mut self);
        }
        if self.settings_version < 22 {
            // "Arrow keys always move me" was on by default, unlike the
            // Legacy Viewer: with text in the chat bar the arrows turned the
            // avatar instead of moving the cursor. Every earlier file holds
            // that default, so it goes off once
            self.arrow_keys_always_move = false;
        }
        if self.settings_version < 23 {
            // new default: the rez effect instead of grey objects (every
            // earlier file wrote the old grey default)
            self.classic_rez_effect = false;
        }
        if self.settings_version < 24 {
            // the levels now set the avatar physics detail: a profile still
            // exactly on Potato or Low takes theirs, any other keeps 1
            crate::graphics_presets::upgrade_physics_detail(&mut self);
        }
        if self.settings_version < 25 {
            // ACES is the default tone mapper, as RenderTonemapType in the
            // Legacy Viewer: every earlier file wrote the former default,
            // Khronos PBR Neutral, which looked the same while skies were
            // not tone mapped (no automatic exposure nor mix either)
            self.tonemapper = 1;
        }
        if self.settings_version < 26 {
            // `show_perf` held Performance's state at exit (open on a first
            // launch): now a choice, off, the window waits for the frame
            // rate's click
            self.show_perf = false;
        }
        if self.settings_version < 27 {
            // names colored by relation are the default again: every earlier
            // file wrote the former default, off
            self.colors.relation_names = true;
        }
        if self.settings_version < 28 {
            // the levels now set HDR and Emissive: a profile still exactly
            // on Potato or Low turns it off, any other keeps it on
            crate::graphics_presets::upgrade_hdr_emissive(&mut self);
        }
        if self.settings_version < 29 {
            // new default: no simulator version notice (every earlier file
            // wrote the former default, on)
            self.sim_version_alert = false;
        }
        if self.settings_version < 30 {
            // LimitSelectDistance is on again, like the Legacy Viewer: off,
            // a rectangle drawn from a skybox took the ground's objects far
            // below. Every earlier file wrote the former default, off
            self.build.limit_select_distance = true;
        }
        if self.settings_version < 31 {
            // the levels now set the maximum texture resolution: a profile
            // still exactly on Potato or Low takes theirs (512 and 1024),
            // any other keeps 2048
            crate::graphics_presets::upgrade_max_texture_resolution(&mut self);
        }
        if self.settings_version < 32 {
            // the head turns toward the cursor's side by default, like the
            // Legacy Viewer, instead of looking at the point under it, which
            // everyone nearby saw. Every earlier file wrote the former
            // default, Point: once to Direction, Preferences › Aurora keeps
            // Point as a choice
            self.lookat.aim = crate::world::lookat::Aim::Direction;
        }
        if self.settings_version < 33 {
            // the camera's limits are on again, as DisableCameraConstraints
            // and FSIgnoreSimulatorCameraConstraints in the Legacy Viewer:
            // version 14 had turned both off in every file, so they go back
            // on once, and the login screen says where to turn them off
            let camera = &mut self.camera;
            self.camera_limits_restored = camera.disable_constraints || camera.ignore_sim_constraints;
            camera.disable_constraints = false;
            camera.ignore_sim_constraints = false;
        }
        if self.settings_version < 34 {
            // the levels now set the trees' detail: a profile still exactly
            // on Potato or Deluxe takes theirs (0 and 1, the Legacy Viewer's
            // Low and Ultra), any other keeps 0.5
            crate::graphics_presets::upgrade_tree_detail(&mut self);
        }
        if self.settings_version < 35 {
            // pictures on hover used to show only inside the text tooltips
            // (#3008): an earlier file keeps what it really showed, so the
            // pictures stay on only where the tooltips were on too
            let inventory = &mut self.inventory;
            inventory.thumbnail_tooltips &= inventory.show_hover_tooltips;
        }
        if self.settings_version < 36 {
            self.upgrade_display_scale(cfg!(target_os = "macos"));
        }
        if self.settings_version < 37 && self.complexity_notice_seconds == 10 {
            // new default: no complexity notices (#3381). A file still on
            // the former default, 10 s, takes it; another length was chosen
            self.complexity_notice_seconds = 0;
        }
        if self.settings_version < 38 {
            // the levels now set the nearby lights: a profile still exactly
            // on Potato takes its 8 (the Legacy Viewer's Low), any other
            // keeps all of them
            crate::graphics_presets::upgrade_local_light_count(&mut self);
        }
        if self.settings_version < 39 {
            // the order of the blended faces is now a setting, exact by
            // default: a profile still exactly on Potato or Low keeps the
            // sorted order of these levels
            crate::graphics_presets::upgrade_blend_order(&mut self);
        }
        if self.settings_version < 40 {
            // Only the exact former Recent default migrates; preserve other combinations.
            // Keep historical values explicit so future defaults cannot change this migration.
            let former = crate::ui::inventory::view::Sort {
                by_date: true,
                folders_by_name: false,
                system_first: true,
                ..Default::default()
            };
            if self.inventory.recent_sort == former {
                self.inventory.recent_sort.system_first = false;
            }
        }
        // Main's version 40 still saved the old switch. Builds that already
        // offered the three modes saved only chat_bar at the same version.
        // A missing choice takes ChatBar's default during deserialization.
        if let Some(autohide) = self.former_autohide_chat_bar.take()
            && self.settings_version < 41
        {
            self.chat_bar = if autohide { ChatBar::WhenTyping } else { ChatBar::Always };
        }
        if self.settings_version < 42 {
            // the Instant movement is still experimental, and "All in Aurora
            // version" turned it on with the rest: every earlier file goes
            // back once to the simulator's movement (Legacy), its row in
            // Preferences › Aurora keeps Instant as a choice
            self.predict_own_motion = false;
        }
        if self.settings_version < 43 {
            // Aurora Weather's main and card switches, off by default: an
            // earlier file keeps on what it drew (none of its own where
            // regions set the weather)
            self.weather.upgrade_to_switches();
        }
        // (a migration of the weather that changes what a saved one means
        // must also run on `weather.saved`)
        self.weather.tidy_saved();
        // only the migration above reads the former region switch
        self.weather.former_region_weather = None;
        if self.settings_version < 44 {
            // the wind's defaults, a breeze: a wind off and left still
            // takes them, so that switching it on blows
            self.weather.upgrade_wind_defaults();
        }
        if self.settings_version < 46 {
            // ray tracing is Deluxe (RT)'s alone (graphics_presets.rs):
            // an earlier file, which traced the shadows by default since
            // version 45, goes back to the shadow maps once, and a profile
            // still exactly on the former Deluxe moves to High
            self.ray_tracing = RayTracingSettings::OFF;
            crate::graphics_presets::upgrade_deluxe_to_high(&mut self);
        }
        if self.settings_version < 47 {
            // the traced shadows' softness moved from 1 to `RT_SOFTNESS`:
            // a file still on the former default takes the new one once, a
            // softness chosen by hand stays
            if self.rt_sun_softness == 1.0 {
                self.rt_sun_softness = RT_SOFTNESS;
            }
            if self.rt_lamp_softness == 1.0 {
                self.rt_lamp_softness = RT_SOFTNESS;
            }
        }
        if self.settings_version < 48 {
            // Aurora's water and the colored sky ambient are experimental,
            // and the Aurora look turned them on with the rest: every earlier
            // file turns both off once, their own rows keep them as choices
            // (the water's own sub-choices stay)
            self.water_effects.enabled = false;
            self.colored_sky_ambient = false;
        }
        if self.settings_version < 49 {
            // the one interface scale became two: the bars start where the
            // windows are, so nothing moves until one of them is changed
            self.bar_scale = self.ui_scale;
        }
        if self.settings_version < 50 {
            // the objects' fade came off by default and experimental, then
            // was turned on by default the same week (edge_fade.rs): an
            // earlier file takes the new default once, a choice made since
            // stays
            self.object_fade = true;
        }
        if self.settings_version < 51 {
            // the Pay window's contactless terminal went to Just for fun,
            // off by default: every earlier file wrote the former "on", so
            // it goes off once, and a choice made since stays
            self.pay_contactless = false;
        }
        if self.settings_version < 52 && self.colors.map_friend == hex(0x818CF8) {
            // new default: friends in gold on the maps; a colour chosen in
            // the preferences stays, and so does the former indigo once it
            // is picked again
            self.colors.map_friend = ColorSettings::default().map_friend;
        }
        if self.settings_version < 53 && self.bandwidth_kbps == 4000 {
            // the default bandwidth went back to the Second Life viewer's
            // 3,000 (#3249, throttle.rs): a file still on the former 4,000
            // takes it once; another value chosen in the preferences
            // stays, and so does 4,000 picked again since
            self.bandwidth_kbps = aurora_net::throttle::DEFAULT_KBPS as u32;
        }
        if self.settings_version < 54 {
            // dragging a window past the viewer's edge no longer sends it
            // outside by default (#6606): every earlier file wrote the
            // former "on", which cannot be told from a choice, so it goes
            // off once, and a choice made since stays
            self.windows_tear_off = false;
        }
        if !self.audio.enabled[VOICE_CHANNEL] {
            // this box used to switch a mixer channel of its own, leaving
            // voice connected and the microphone open: whoever unticked it
            // wanted voice off. Repaired at every load, not once by version:
            // no control ticks this channel back on, and an earlier build
            // sharing the file can still write it
            self.audio.enabled[VOICE_CHANNEL] = true;
            self.audio.voice_enabled = false;
        }
        if self.settings_version < 53 {
            // the letter shortcuts of version 12 (or older defaults moved
            // then) were placed for the first layout of a Wayland keymap,
            // which only stood in for the active one: they follow the layout
            // the compositor reports first (`keybinds::LayoutWatch`)
            self.defaults_follow_reported_layout = true;
        }
        if self.settings_version < 55 {
            // the world map's globe is on by default since the sectors came
            // (a human choice, 2026-12-18): every earlier file wrote the
            // former "off", which almost nobody chose, so it turns on once,
            // and turning it off since stays
            self.maps.world_globe = true;
        }
        if self.settings_version < 56 {
            crate::graphics_presets::upgrade_pbr(&mut self);
        }
        if self.settings_version < 57 {
            // dense meshes are lightened from a distance by default (the
            // human's request, 2026-12-22): every earlier file wrote the
            // former "off", which cannot be told from a choice, so it turns
            // on once, and turning it off since stays
            self.lod_lighten = true;
        }
        if self.settings_version < 58 {
            // Alt+Shift+C, the second default key of Show / hide HUDs
            // (human request, 2026-12-24): every earlier file wrote the
            // former empty slot; the user's own shortcuts stay
            self.keybinds.add_second_huds_key();
        }
        // version 59 (Command Search: `command_search`, its opacity and its
        // shortcut) migrates nothing: its number tells an earlier Aurora,
        // version 58 included, which reads it as newer, to keep these values
        // when it saves. An earlier Aurora that changes a shortcut writes its
        // own whole table, without Command Search; its key comes back from
        // `command_search_keys`, which it keeps. Version 60
        // (`command_search_menus`) migrates nothing either, for the same
        // reason: version 59 is in a beta without it
        if self.settings_version < 61 && self.chat_style == ChatStyle::Legacy {
            // the Lines style's plain text messages (#6086) are on for a
            // new install, as in Firestorm; an earlier file that has the
            // Lines style keeps the header strips it shows, and the
            // Preferences switch turns them on. A file with another style
            // never had them, so it takes the new default
            self.conversation_options.plain_text = false;
        }
        // version 62 (`command_search_usage`) migrates nothing, as version 60
        if self.settings_version < 63 {
            // Quick Find's key: Ctrl+Shift+Space instead of Ctrl+Shift+P,
            // which every beta file wrote; the user's own key stays
            self.keybinds.move_command_search_key();
        }
        if !self.audio.mic_gain.is_finite() {
            self.audio.mic_gain = 1.0;
        }
        self.audio.mic_gain = self.audio.mic_gain.clamp(0.0, 2.0);
        self.audio.doppler = if self.audio.doppler.is_finite() {
            self.audio.doppler.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.time_of_day = self.time_of_day.min(crate::world::env::TIME_OF_DAY_PRESETS);
        self.env_manual_transition = if self.env_manual_transition.is_finite() {
            self.env_manual_transition.clamp(0.0, 60.0)
        } else {
            0.0
        };
        self.settings_version = SETTINGS_VERSION;
        self.max_particles = self.max_particles.min(8192);
        self.max_avatars = self.max_avatars.clamp(1, 100);
        self.autotune.sanitize();
        self.local_light_count = self.local_light_count.min(crate::scene::lights::LIST as u32);
        self.complexity_mode = self.complexity_mode.min(2);
        self.avatar_physics_mode = self.avatar_physics_mode.min(1);
        self.avatar_physics_apply_to = self.avatar_physics_apply_to.min(2);
        for value in [
            &mut self.avatar_physics_strength,
            &mut self.avatar_physics_hair,
            &mut self.avatar_physics_hair_wind,
            &mut self.avatar_physics_breasts,
            &mut self.avatar_physics_butt,
            &mut self.avatar_physics_belly,
            &mut self.avatar_physics_tail,
            &mut self.avatar_physics_ears,
        ] {
            *value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 1.0 };
        }
        self.avatar_physics_detail = if self.avatar_physics_detail.is_finite() {
            self.avatar_physics_detail.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.loading_avatars = self.loading_avatars.min(2);
        if self.avatar_loading_mode > 2 {
            self.avatar_loading_mode = 0;
        }
        self.complexity_notice_seconds = self.complexity_notice_seconds.min(60);
        self.max_attachment_area = if self.max_attachment_area.is_finite() {
            self.max_attachment_area.clamp(0.0, 100_000.0)
        } else {
            1000.0
        };
        self.physics_exceptions
            .retain(|(id, m)| uuid::Uuid::parse_str(id).is_ok() && (1..=3).contains(m));
        self.render_exceptions
            .retain(|(id, m)| uuid::Uuid::parse_str(id).is_ok() && (1..=2).contains(m));
        self.ssao = self.ssao.min(2);
        self.ao_method = self.ao_method.min(1);
        self.gtao_quality = self.gtao_quality.min(3);
        if self.normal_precision > NORMAL_PRECISION_HIGH {
            self.normal_precision = NORMAL_PRECISION_AUTO;
        }
        self.water_reflections = self.water_reflections.min(4);
        self.mirrors = self.mirrors.min(4);
        self.anisotropy = match self.anisotropy {
            0 | 1 => 1,
            2 | 3 => 2,
            4..=7 => 4,
            8..=15 => 8,
            _ => 16,
        };
        self.max_texture_resolution = max_texture_resolution_choice(self.max_texture_resolution);
        if self.adaptive_texture_loading > 2 {
            self.adaptive_texture_loading = 0;
        }
        self.cache_size_mb = self.cache_size_mb.clamp(512, 65536);
        self.bandwidth_kbps = self.bandwidth_kbps.clamp(50, aurora_net::throttle::MAX_SETTING_KBPS as u32);
        let at_once = aurora_net::CUSTOM_FETCH_SLOTS;
        self.downloads_at_once = self.downloads_at_once.clamp(*at_once.start() as u32, *at_once.end() as u32);
        if !self.chat_bar_width.is_finite() || self.chat_bar_width < 0.0 {
            self.chat_bar_width = 0.0;
        }
        if !self.chat_island_width.is_finite() || self.chat_island_width < 0.0 {
            self.chat_island_width = 0.0;
        }
        self.draw_distance = self.draw_distance.clamp(DRAW_DISTANCE_MIN, DRAW_DISTANCE_MAX);
        self.draw_distance_stepping_interval = self.draw_distance_stepping_interval.clamp(5, 30);
        self.chat_commands.sanitize();
        if let Some(toolbar) = &mut self.toolbar {
            toolbar.sanitize();
        }
        for toolbar in self.legacy_toolbars.values_mut() {
            toolbar.sanitize();
        }
        self.snapshot.sanitize();
        // the world filters keep the photo stack's rules (8 looks at most,
        // strengths up to 100): a longer or edited file would otherwise
        // show "10 of 8", and a card opened would clamp its strength and
        // switch the world filters on with no edit
        crate::snapshot::looks::sanitize(&mut self.world_look.looks);
        self.dof.sanitize();
        self.motion_blur.sanitize();
        self.game_control.sanitize();
        self.exposure = self.exposure.clamp(0.25, 4.0);
        self.screen_indirect_intensity = if self.screen_indirect_intensity.is_finite() {
            self.screen_indirect_intensity.clamp(0.0, 4.0)
        } else {
            SCREEN_INDIRECT_INTENSITY
        };
        self.shadow_softness = if self.shadow_softness.is_finite() {
            self.shadow_softness.clamp(0.0, SHADOW_SOFTNESS_MAX)
        } else {
            SHADOW_SOFTNESS
        };
        self.shadow_intensity = if self.shadow_intensity.is_finite() {
            self.shadow_intensity.clamp(0.0, 1.0)
        } else {
            SHADOW_INTENSITY
        };
        self.sharpen = if self.sharpen.is_finite() {
            self.sharpen.clamp(0.0, 1.0)
        } else {
            0.4
        };
        self.bloom_strength = if self.bloom_strength.is_finite() {
            self.bloom_strength.clamp(0.05, 1.0)
        } else {
            BLOOM_STRENGTH
        };
        self.planet_radius_km = if self.planet_radius_km.is_finite() {
            self.planet_radius_km
                .clamp(*PLANET_RADIUS_KM_RANGE.start(), *PLANET_RADIUS_KM_RANGE.end())
        } else {
            PLANET_RADIUS_KM
        };
        self.far_terrain_km = if self.far_terrain_km.is_finite() {
            self.far_terrain_km.clamp(*FAR_TERRAIN_KM.start(), *FAR_TERRAIN_KM.end())
        } else {
            FAR_TERRAIN_KM_DEFAULT
        };
        self.lod_factor = self.lod_factor.clamp(0.5, 4.0);
        self.lod_worn_distance = if self.lod_worn_distance.is_finite() {
            let bounds = crate::scene::WORN_NEAR_BOUNDS;
            self.lod_worn_distance.clamp(*bounds.start(), *bounds.end())
        } else {
            crate::scene::WORN_NEAR
        };
        let area = |v: f32, default: f32| if v.is_finite() { v.clamp(0.0, 1.0e6) } else { default };
        self.large_surface_prim_threshold = area(self.large_surface_prim_threshold, 75.0);
        self.large_surface_sculpt_threshold = area(self.large_surface_sculpt_threshold, 150.0);
        self.large_surface_frame_max = area(self.large_surface_frame_max, 5000.0);
        self.revoke_permissions = self.revoke_permissions.min(3);
        self.avatar_turn_speed = if self.avatar_turn_speed.is_finite() {
            self.avatar_turn_speed.clamp(0.0, 100.0)
        } else {
            0.0
        };
        self.avatar_rotate_threshold_slow = if self.avatar_rotate_threshold_slow.is_finite() {
            self.avatar_rotate_threshold_slow.clamp(0.0, 180.0)
        } else {
            60.0
        };
        self.avatar_rotate_threshold_fast = if self.avatar_rotate_threshold_fast.is_finite() {
            self.avatar_rotate_threshold_fast.clamp(0.0, 180.0)
        } else {
            2.0
        };
        // the ranges of the Legacy Viewer's Build preferences
        let b = &mut self.build;
        b.new_prim_transparency = if b.new_prim_transparency.is_finite() {
            b.new_prim_transparency.clamp(0.0, 100.0)
        } else {
            0.0
        };
        b.new_prim_glow = if b.new_prim_glow.is_finite() {
            b.new_prim_glow.clamp(0.0, 1.0)
        } else {
            0.0
        };
        b.new_prim_shiny = b.new_prim_shiny.min(3);
        // unclamped in the Legacy Viewer, whose Phototools go to 8
        self.tree_lod_factor = if self.tree_lod_factor.is_finite() {
            self.tree_lod_factor.clamp(0.0, 8.0)
        } else {
            0.5
        };
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.75, 2.0)
        } else {
            1.0
        };
        self.bar_scale = if self.bar_scale.is_finite() {
            self.bar_scale.clamp(0.75, 2.0)
        } else {
            self.ui_scale
        };
        self.pointer.size = self.pointer.size.clamp(16, 64);
        self.pointer.touch_size = self.pointer.touch_size.clamp(16, 64);
        self.mouse_sensitivity = self.mouse_sensitivity.clamp(0.1, 5.0);
        self.texture_budget_mb = self.texture_budget_mb.clamp(256, 32768);
        self.font_scale = self.font_scale.clamp(FONT_SCALE_MIN, FONT_SCALE_MAX);
        self.chat_font_scale = if self.chat_font_scale.is_finite() {
            self.chat_font_scale.clamp(FONT_SCALE_MIN, FONT_SCALE_MAX)
        } else {
            1.0
        };
        self.hover_tips.delay = if self.hover_tips.delay.is_finite() {
            self.hover_tips.delay.clamp(0.0, MAX_HOVER_TIP_DELAY)
        } else {
            HoverTips::default().delay
        };
        self.shadow_quality = self.shadow_quality.min(4);
        self.projector_shadow_limit = self
            .projector_shadow_limit
            .clamp(1, aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS as u8);
        self.antialiasing = self.antialiasing.min(7);
        if self.blend_order > crate::graphics_presets::BLEND_ORDER_STOCHASTIC {
            self.blend_order = crate::graphics_presets::BLEND_ORDER_FULL;
        }
        self.fsr_quality = self.fsr_quality.min(4);
        self.fsr_sharpness = self.fsr_sharpness.min(100);
        if self.dlss_model > 3 {
            self.dlss_model = 0;
        }
        if self.dlss_rr_model > 3 {
            self.dlss_rr_model = 0;
        }
        if self.dlss_reflex > 2 {
            self.dlss_reflex = 0;
        }
        self.render_scale_percent = self.render_scale_percent.clamp(50, 100);
        self.reflection_probes = self.reflection_probes.min(3);
        self.probe_count = self.probe_count.clamp(8, 256);
        self.probe_range = if self.probe_range.is_finite() {
            self.probe_range.clamp(PROBE_RANGE_MIN, DRAW_DISTANCE_MAX)
        } else {
            512.0
        };
        self.probe_refresh = self.probe_refresh.clamp(PROBE_REFRESH_MIN, PROBE_REFRESH_MAX);
        self.tonemapper = self.tonemapper.min(1);
        self.tonemap_mix = if self.tonemap_mix.is_finite() {
            self.tonemap_mix.clamp(0.0, 1.0)
        } else {
            TONEMAP_MIX
        };
        self.chat_toast_seconds = self.chat_toast_seconds.clamp(0.0, 60.0);
        self.chat_console_max_lines = self.chat_console_max_lines.min(50);
        self.chat_bubble_opacity = if self.chat_bubble_opacity.is_finite() {
            self.chat_bubble_opacity.clamp(0.0, 1.0)
        } else {
            0.5
        };
        // the ranges of the Legacy Viewer's spinners (panel_preferences_UI.xml)
        let finite = |v: f32, lo: f32, hi: f32, default: f32| if v.is_finite() { v.clamp(lo, hi) } else { default };
        self.floating_text_fade_distance = finite(self.floating_text_fade_distance, 0.0, 64.0, 8.0);
        self.floating_text_fade_range = finite(self.floating_text_fade_range, 0.25, 32.0, 4.0);
        self.floating_text_background_opacity = finite(self.floating_text_background_opacity, 0.0, 1.0, 0.75);
        for opacity in [
            &mut self.window_opacity_active,
            &mut self.window_opacity_inactive,
            &mut self.conversations_opacity,
            &mut self.bar_opacity,
            &mut self.menu_opacity,
        ] {
            *opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
        }
        for (opacity, default) in [
            (&mut self.console_opacity, crate::ui::surface_opacity::CONSOLE),
            (&mut self.minimap_opacity, crate::ui::surface_opacity::MINIMAP),
            (&mut self.pie_opacity, crate::ui::surface_opacity::PIE),
            (&mut self.command_search_opacity, crate::ui::surface_opacity::COMMAND_SEARCH),
        ] {
            *opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { default };
        }
        self.im_toast_seconds = self.im_toast_seconds.clamp(3.0, 60.0);
        self.conversation_options.sanitize();
        self.tip_toast_seconds = if self.tip_toast_seconds.is_finite() {
            self.tip_toast_seconds.clamp(1.0, 30.0)
        } else {
            10.0
        };
        self.toast_gap = toast_gap(self.toast_gap);
        if !self.notification_width.is_finite() || self.notification_width < 0.0 {
            self.notification_width = 0.0;
        }
        self.name_tag_distance = self.name_tag_distance.clamp(0.0, 128.0);
        self.name_tag_show_seconds = if self.name_tag_show_seconds.is_finite() {
            self.name_tag_show_seconds.clamp(1.0, 60.0)
        } else {
            10.0
        };
        self
    }

    /// Resolves the bars of a profile that has none yet, once, after login:
    /// the layout the account had in the earlier per-account form, or the
    /// default one. Each account then keeps its own (interface_account.rs,
    /// human request, 2026-12-03), starting from the ones in place.
    pub fn migrate_toolbar(&mut self, account: uuid::Uuid) -> bool {
        let mut changed = false;
        if self.toolbar.is_none() {
            let earlier = self.legacy_toolbars.remove(&account);
            // a profile with no bars of its own starts on the modular
            // interface: its notice has nothing to announce
            self.interface_notice_seen |= earlier.is_none();
            self.toolbar = Some(earlier.unwrap_or_default());
            changed = true;
        }
        // what the bars are compared with: before them, to know whether the
        // button comes from here
        if let (Some(selection), Some(bars)) = (&mut self.toolbar_selection, &self.toolbar) {
            changed |= selection.migrate_command_search_button(bars);
            // (a renewed icon is no edit of the interface)
            changed |= selection.baseline.toolbar.migrate_build_icons();
        }
        if let Some(toolbar) = &mut self.toolbar {
            changed |= toolbar.migrate_vr_button();
            changed |= toolbar.migrate_director_button();
            changed |= toolbar.migrate_command_search_button();
            changed |= toolbar.migrate_build_icons();
        }
        // the bars kept for "Previous interface"
        if let Some(previous) = &mut self.toolbar_previous {
            changed |= previous.toolbar.migrate_command_search_button();
            changed |= previous.toolbar.migrate_build_icons();
        }
        if !self.legacy_toolbars.is_empty() {
            self.legacy_toolbars.clear();
            changed = true;
        }
        changed
    }

    /// Back to the defaults ("Reset everything"), keeping the account and
    /// grid used to log in, the start location and the window size.
    pub fn reset_keeping_account(&mut self) {
        self.reset_keeping_account_holding(crate::cache_location::scripted_hold());
    }

    /// `reset_keeping_account`, with the demo's scripted cache folder `hold`
    /// (`None`: none): the scenario's own choice stays, so that a save still
    /// writes the folder the file held at the launch (`ScriptedHold`) and not
    /// the default one; a folder picked by hand goes back to the default.
    pub(crate) fn reset_keeping_account_holding(&mut self, hold: Option<&crate::cache_location::ScriptedHold>) {
        // (what the reset keeps stays held for the test variables)
        self.choose(|s| s.reset_keeping_account_now(hold));
    }

    fn reset_keeping_account_now(&mut self, hold: Option<&crate::cache_location::ScriptedHold>) {
        let responses = self.autoresponse_binding();
        let mut old = std::mem::take(self);
        let cache_location = if hold.is_some_and(|hold| hold.holds(&old.cache_location)) {
            std::mem::take(&mut old.cache_location)
        } else {
            String::new()
        };
        // the account logged in keeps its file, which takes the default bars
        let interface = old.interface_account.take();
        *self = Settings {
            username: old.username,
            remember_username: old.remember_username,
            last_login: old.last_login,
            grid: old.grid,
            custom_login_uri: old.custom_login_uri,
            grids: old.grids,
            start_location: old.start_location,
            start_region: old.start_region,
            window_width: old.window_width,
            window_height: old.window_height,
            window_x: old.window_x,
            window_y: old.window_y,
            window_maximized: old.window_maximized,
            window_fullscreen: old.window_fullscreen,
            // a newer build's own values are not this build's to reset
            newer_file: old.newer_file,
            // a file this session could not read is not this session's to
            // reset either: what it held was never loaded
            save_blocked: old.save_blocked,
            // Named profiles are user content, like separate preset files.
            graphics_saved: old.graphics_saved,
            // Reset this avatar's hover and transcript folder options while keeping other accounts.
            hover_height_accounts: old.hover_height_accounts,
            hover_height_account: old.hover_height_account,
            autoresponse_imported: old.autoresponse_imported,
            chat_log_accounts: old.chat_log_accounts,
            chat_log_account: old.chat_log_account,
            chat_log_legacy_default: old.chat_log_legacy_default,
            cache_location,
            ..Settings::default()
        };
        // the account logged in keeps its file, its responses and the shared
        // ones back to the defaults; the other accounts keep theirs
        if let Some((file, _)) = responses {
            self.bind_autoresponse(file, Default::default(), Default::default());
        }
        self.interface_account = interface;
    }

    /// "Show recent emojis" of the chat style in use (Preferences > Chat
    /// shows that one alone): the Legacy style keeps its own.
    pub fn recent_emojis_switch(&mut self) -> &mut bool {
        if self.chat_style == ChatStyle::Legacy {
            &mut self.show_recent_emojis_legacy
        } else {
            &mut self.show_recent_emojis
        }
    }

    /// The settings as they are now, written by a save thread (saves.rs):
    /// the frame thread does not wait for the disk, and a save not started
    /// yet is replaced by the newer one.
    pub fn save(&self) {
        self.save_autoresponse_account();
        let copy = self.to_saved();
        copy.save_interface_account();
        let path = Self::path();
        crate::saves::replace(path.clone(), move || {
            copy.write_owed(&OWED, &path);
        });
    }

    /// [`save`](Self::save), in turn on the file's save queue and never
    /// dropped by a newer save, then `then` once the settings are on the
    /// disk; never when their write was refused (kept owed, tried again
    /// later), so that what `then` would let go of stays (safe_graphics.rs:
    /// the settings kept aside go once the ones they gave back are saved).
    pub fn save_then(&self, then: impl FnOnce() + Send + 'static) {
        self.save_autoresponse_account();
        let copy = self.to_saved();
        copy.save_interface_account();
        copy.write_in_turn(&OWED, Self::path(), then);
    }

    /// `self`, a copy from `to_saved`, written to `path` by
    /// [`save_then`](Self::save_then)'s rule, a refused write kept in `owed`.
    pub(crate) fn write_in_turn(self, owed: &'static crate::save_retry::OwedFiles, path: PathBuf, then: impl FnOnce() + Send + 'static) {
        crate::saves::in_turn(path.clone(), move || {
            if self.write_owed(owed, &path) {
                then();
            }
        });
    }

    /// What is written to the file: the user's own graphics values while
    /// the photo quality raises them, their own settings where a test
    /// variable of this launch holds others, no user name unless remembered.
    pub(crate) fn to_saved(&self) -> Settings {
        self.to_saved_holding(crate::cache_location::scripted_hold())
    }

    /// `to_saved`, with the demo's scripted cache folder `hold` (`None`: none).
    pub(crate) fn to_saved_holding(&self, hold: Option<&crate::cache_location::ScriptedHold>) -> Settings {
        let mut copy = self.clone();
        copy.remember_hover_account();
        copy.shared_autoresponse();
        copy.remember_chat_log_account();
        copy.end_passing_holds();
        // the demo's scripted cache folder is never written (cache_location.rs)
        if let Some(hold) = hold {
            copy.cache_location = hold.saved(&copy.cache_location).to_owned();
        }
        // the values the test variables hold: the user's (last, the others
        // above giving back what they found, a variable's too)
        copy.test_hold = None;
        if let Some(hold) = &self.test_hold {
            hold.restore(&mut copy);
        }
        // of the keys that are saved, so after the holds gave theirs back
        copy.command_search_keys = Some(copy.keybinds.get(crate::keybinds::Action::CommandSearch));
        if !copy.remember_username {
            copy.username.clear();
            copy.last_login = None;
        }
        copy
    }

    /// The user's own view angle, under the lens the Director or the photo
    /// mode holds.
    pub fn own_fov(&mut self) -> &mut f32 {
        // (the Director's first: the photo mode opened over it noted its lens)
        self.director_fov_before
            .as_mut()
            .or(self.photo_fov_before.as_mut())
            .unwrap_or(&mut self.camera.fov)
    }

    /// Puts the user's own view angle in `camera.fov` while the settings are
    /// edited (Preferences, the Debug Settings): what is shown and changed
    /// there is theirs, not the lens the Director or the photo mode holds.
    /// The lens goes back with [`Settings::take_back_lens`].
    pub fn lend_own_fov(&mut self) -> Option<HeldLens> {
        if self.director_fov_before.is_none() && self.photo_fov_before.is_none() {
            return None;
        }
        let own = *self.own_fov();
        Some(HeldLens {
            lens: std::mem::replace(&mut self.camera.fov, own),
            director: self.director_fov_before.take(),
            photo: self.photo_fov_before.take(),
        })
    }

    /// The edit is over: the held lens is in place again, over the user's own
    /// angle as it is now.
    pub fn take_back_lens(&mut self, held: Option<HeldLens>) {
        let Some(held) = held else { return };
        let own = std::mem::replace(&mut self.camera.fov, held.lens);
        self.director_fov_before = held.director;
        self.photo_fov_before = held.photo;
        *self.own_fov() = own;
    }

    /// The Director closes: the view angle to go back to, with `opened` the
    /// one it opened over. The user's own one, which RLVa may have changed
    /// meanwhile; the photo mode's lens while that one is still open.
    pub fn end_director_fov(&mut self, opened: f32) -> f32 {
        let own = self.director_fov_before.take().unwrap_or(opened);
        match self.photo_fov_before.as_mut() {
            Some(before) => {
                *before = own;
                opened
            }
            None => own,
        }
    }

    /// The values the viewer holds for a while (a photo's quality, the draw
    /// distance steps, Autotune) given back, and the holds let go of: for a
    /// copy.
    fn end_passing_holds(&mut self) {
        if let Some(mut held) = self.photo_held.take() {
            // a setting changed since the last frame is the user's too
            held.sync(self);
            held.restore(self);
        }
        // (a distance the user set during the steps is told by them alone)
        if let Some(mut hold) = self.autotune_hold {
            hold.sync(self);
            self.autotune_hold = Some(hold);
        }
        if let Some(fov) = self.photo_fov_before.take() {
            self.camera.fov = fov;
        }
        // (last: the photo mode opened over the Director noted its lens)
        if let Some(fov) = self.director_fov_before.take() {
            self.camera.fov = fov;
        }
        // the draw distance being stepped: the user's, unless the user set
        // another since the last step (a graphics level, the slider): that
        // one is theirs, saved now (the next tick ends the steps on it)
        if let Some(steps) = self.draw_stepping.take()
            && self.draw_distance == steps.step
        {
            self.draw_distance = steps.user;
        }
        // the values Autotune holds: the user's (after the two above, whose
        // own values the hold leaves alone)
        if let Some(hold) = self.autotune_hold.take() {
            hold.restore(self);
        }
    }

    #[cfg(test)]
    fn save_to(&self, path: &Path) {
        self.to_saved().write_saved(path);
    }

    /// `self` as the file holds it: with the old single-account 2FA value
    /// (`mfa_hash`) while it waits for the credential store to take it
    /// (`LoginForm::migrate_legacy_mfa`), so that an exit meanwhile does not
    /// lose it. Only the file: a backup, the settings list and every other
    /// copy of the settings leave it out (`skip_serializing`).
    fn file_value(&self) -> serde_json::Result<serde_json::Value> {
        let mut value = serde_json::to_value(self)?;
        if !self.mfa_hash.is_empty()
            && let serde_json::Value::Object(map) = &mut value
        {
            map.insert("mfa_hash".to_owned(), serde_json::Value::String(self.mfa_hash.clone()));
            if let Some(account) = &self.mfa_hash_for {
                map.insert("mfa_hash_for".to_owned(), serde_json::to_value(account)?);
            }
        }
        Ok(value)
    }

    /// The old 2FA value is `key`'s: only that account's store entry takes
    /// it, and only that account's login or forgetting drops it.
    pub fn legacy_mfa_for(&self, key: &(String, String)) -> bool {
        !self.mfa_hash.is_empty() && self.mfa_hash_for.as_ref() == Some(key)
    }

    /// The old 2FA value goes: the store has it, or its account forgot it.
    pub fn clear_legacy_mfa(&mut self) {
        self.mfa_hash.clear();
        self.mfa_hash_for = None;
    }

    /// Write `self`, a copy from `to_saved`, as the file at `path`, once.
    #[cfg(test)]
    fn write_saved(&self, path: &Path) {
        if let Some(bytes) = self.saved_bytes()
            && let Err(e) = crate::atomic_file::write(path, &bytes)
        {
            log::warn!("cannot save settings: {e}");
        }
    }

    /// Write `self`, a copy from `to_saved`, as the file at `path` (its
    /// folder made if needed); a write refused (a full disk, a folder that
    /// refuses writes, a file held by another program) keeps these bytes
    /// owed in `owed`, tried again later and once more at exit
    /// (`save_retry::OwedFiles`, [`save_before_exit`]). A newer save that
    /// goes through drops them, so an older state never lands after it.
    /// The Second Life viewer logs a settings file it cannot open and keeps
    /// nothing to write again (LLControlGroup::saveToFile,
    /// indra/llxml/llcontrol.cpp): Aurora's own, as for the other files of
    /// `save_retry`.
    /// Whether the file was written now.
    fn write_owed(&self, owed: &'static crate::save_retry::OwedFiles, path: &Path) -> bool {
        let Some(bytes) = self.saved_bytes() else {
            return false;
        };
        match owed.write(path, bytes) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("cannot save settings ({e}): kept, tried again later");
                false
            }
        }
    }

    /// The bytes of the file `self` (a copy from `to_saved`) is written as;
    /// `None` when nothing is to be written (logged).
    fn saved_bytes(&self) -> Option<Vec<u8>> {
        if self.save_blocked {
            static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!("settings not saved: settings.json was unreadable at start");
            }
            return None;
        }
        // Over a newer build's file, write ours over theirs: what this build
        // does not know, and what it could not read and left unchanged, stay.
        let bytes = match &self.newer_file {
            Some(newer) => self
                .file_value()
                .map(|ours| crate::tolerant::merge_over_newer(&newer.theirs, ours, &newer.loaded, &newer.kept))
                .and_then(|merged| serde_json::to_vec_pretty(&merged)),
            None if self.mfa_hash.is_empty() => serde_json::to_vec_pretty(self),
            None => self.file_value().and_then(|value| serde_json::to_vec_pretty(&value)),
        };
        bytes.map_err(|e| log::warn!("cannot serialize settings: {e}")).ok()
    }

    pub fn login_uri(&self) -> String {
        match self.grid {
            GridChoice::SecondLife => aurora_net::login::SL_MAIN_GRID.into(),
            GridChoice::SecondLifeBeta => aurora_net::login::SL_BETA_GRID.into(),
            GridChoice::Custom => self.custom_login_uri.trim().to_owned(),
        }
    }

    /// The account the login fields name, as `login_accounts::Account::key`
    /// writes it: (login URI, lowercase user name).
    pub fn login_key(&self) -> (String, String) {
        (self.login_uri(), self.username.trim().to_lowercase())
    }

    /// Texture memory budget (MB): the manual value, or in automatic mode a
    /// share of the detected video memory (as Firestorm's unlimited VRAM
    /// mode: leave room for render targets, geometry and other programs).
    pub fn texture_budget(&self, dedicated_mb: Option<u64>, shared_mb: Option<u64>, integrated: bool) -> u64 {
        if !self.texture_budget_auto {
            return self.texture_budget_mb as u64;
        }
        auto_texture_budget(dedicated_mb, shared_mb, integrated)
    }

    /// (resolution, distance) for the shadow quality step.
    pub fn shadow_params(&self) -> (u32, f32) {
        Self::shadow_params_of(self.shadow_quality)
    }

    /// (resolution, distance) of a shadow quality step.
    pub fn shadow_params_of(quality: u8) -> (u32, f32) {
        match quality {
            0 => (0, 0.0),
            1 => (1024, 48.0),
            2 => (2048, 96.0),
            3 => (2048, 192.0),
            _ => (4096, 256.0),
        }
    }

    /// The distance under which what an avatar wears is drawn as uploaded
    /// (`Scene::worn_near`): none when the close-up is not kept.
    pub fn lod_worn_near(&self) -> Option<f32> {
        self.lod_worn_original.then_some(self.lod_worn_distance)
    }

    /// The large surface protection the scene applies.
    pub fn surface_protection(&self) -> crate::scene::surface_area::Protection {
        crate::scene::surface_area::Protection {
            on: self.large_surface_protection,
            volume_threshold: self.large_surface_prim_threshold,
            sculpt_threshold: self.large_surface_sculpt_threshold,
            frame_max: self.large_surface_frame_max,
        }
    }

    /// The rigged meshes a left click acts on (scene/drawn.rs).
    pub fn rigged_clicks(&self) -> crate::scene::drawn::RiggedClicks {
        crate::scene::drawn::RiggedClicks {
            animesh: self.rigged_click_animesh,
            own: self.rigged_click_own,
            others: self.rigged_click_others,
        }
    }

    /// Settings version 36: "Match the display" is new, and a file written
    /// before it reads the new default (serde), on on a Mac. Only a Mac
    /// profile still exactly on the former default (Medium, 100 %, no named
    /// saved profile) takes the new Mac default: the Legacy Viewer's Mac
    /// MidHigh values and the display's resolution. Every other profile
    /// keeps its world resolution and its quality: a High or custom profile
    /// at 100 % may be a choice of sharpness.
    fn upgrade_display_scale(&mut self, mac: bool) {
        use crate::graphics_presets::{Preset, mac_mid_high};
        let former_default =
            self.render_scale_percent == 100 && self.graphics_saved_active.is_none() && Preset::matching(self) == Some(Preset::Medium);
        self.render_scale_auto = mac && former_default;
        if self.render_scale_auto {
            mac_mid_high::apply(self);
            log::info!("settings v36: a Mac profile on the former default takes the Mac MidHigh values and matches the display");
        }
    }

    /// The ray tracing quality's lamps (aurora-render `LampQuality`), Low,
    /// Medium then High.
    pub fn rt_lamp_quality(level: u8) -> aurora_render::LampQuality {
        use aurora_render::LampQuality;
        [LampQuality::LOW, LampQuality::MEDIUM, LampQuality::HIGH][usize::from(level.min(RT_QUALITY_HIGH))]
    }

    /// What the traced effects are asked for: the softness and the lamps of
    /// Preferences, and the ray tracing quality's samples (its lamps' count
    /// is the slider's, which choosing a quality moves:
    /// ui/options/pages/graphics.rs `ray_tracing`). AURORA_RT_GI_QUALITY
    /// sets the indirect light's alone for a launch, AURORA_RT_SUN_SOFTNESS
    /// the sun's softness (docs/TESTING.md).
    fn rt_tuning(&self) -> aurora_render::RtTuning {
        let level = self.rt_quality.min(RT_QUALITY_HIGH);
        let base = aurora_render::RtTuning {
            sun_softness: aurora_render::RtTuning::sun_softness_from_env()
                .unwrap_or(self.rt_sun_softness)
                .clamp(0.0, RT_SOFTNESS_MAX),
            lamp_softness: self.rt_lamp_softness.clamp(0.0, RT_SOFTNESS_MAX),
            projectors: self.projector_shadows,
            probes: self.rt_gi_probes,
            // (the probes' alone: without them, off in Preferences or left
            // out of the launch by AURORA_GI=0, the hits know nothing of
            // what stands over a face, and a choice saved with them on would
            // light a closed room with the sky's ambient bounce after bounce)
            sky_kept: if self.rt_gi_probes && !aurora_render::RtTuning::probes_off_from_env() {
                aurora_render::RtTuning::sky_kept_from_env()
                    .unwrap_or(self.rt_gi_sky_kept)
                    .clamp(0.0, 1.0)
            } else {
                1.0
            },
            // (no setting: lamp light is counted once)
            larger_bounce: aurora_render::RtTuning::larger_bounce_from_env().unwrap_or(true),
            ..aurora_render::RtTuning::default()
        };
        let gi = aurora_render::RtTuning::gi_quality_from_env().unwrap_or(usize::from(level));
        aurora_render::RtTuning {
            lamps: u32::from(self.rt_shadow_lamps.clamp(1, RT_SHADOW_LAMPS_MAX)),
            ..Self::rt_lamp_quality(level).apply(base).with_gi_quality(gi)
        }
    }

    /// "Reflection precision" as the renderer takes it.
    fn normal_precision(&self) -> aurora_render::NormalPrecision {
        match self.normal_precision {
            NORMAL_PRECISION_STANDARD => aurora_render::NormalPrecision::Standard,
            NORMAL_PRECISION_HIGH => aurora_render::NormalPrecision::High,
            _ => aurora_render::NormalPrecision::Auto,
        }
    }

    /// Whether the reflections, once on, keep their normals in 16 bits
    /// (aurora-render `NormalPrecision::high`), for the photo quality's
    /// memory estimate: Automatic counts the ray-traced reflections where
    /// they are asked, whatever the graphics card traces.
    pub fn normals_high(&self) -> bool {
        let traced = self.shadow_quality > 0 && self.ray_tracing.enabled && self.ray_tracing.reflections;
        self.normal_precision().high(true, traced)
    }

    /// What the window's presentation follows: vsync and direct presentation.
    pub fn presentation(&self) -> aurora_render::present::Presentation {
        aurora_render::present::Presentation {
            vsync: self.vsync,
            direct: self.direct_present,
        }
    }

    /// The local exposure this launch draws with.
    pub fn local_exposure_now(&self) -> aurora_render::LocalExposureSettings {
        let share = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 };
        aurora_render::LocalExposureSettings {
            on: self.local_exposure,
            strength: share(self.local_exposure_strength),
            // (no setting: the dark parts are given back all they may be)
            shadows: 1.0,
        }
        .for_launch()
    }

    pub fn render_settings(&self) -> aurora_render::RenderSettings {
        use aurora_render::{AntiAliasing, AoMethod, FsrQuality, Tonemapper};
        let mut water_effects = self.water_effects.render();
        water_effects.particle_budget = self.max_particles;
        aurora_render::RenderSettings {
            vr_gamma: self.camera.vr.gamma,
            vr_vibrancy: self.camera.vr.vibrancy,
            vr_resolution: self.camera.vr.resolution,
            render_scale_percent: self.render_scale_percent.clamp(50, 100),
            water_effects,
            aa: match self.antialiasing {
                0 => AntiAliasing::None,
                1 => AntiAliasing::Fxaa,
                2 => AntiAliasing::Msaa(2),
                3 => AntiAliasing::Msaa(4),
                4 => AntiAliasing::Msaa(8),
                5 => AntiAliasing::Taa,
                7 => AntiAliasing::Fsr(match self.fsr_quality {
                    0 => FsrQuality::NativeAa,
                    1 => FsrQuality::Quality,
                    2 => FsrQuality::Balanced,
                    3 => FsrQuality::Performance,
                    _ => FsrQuality::UltraPerformance,
                }),
                _ => AntiAliasing::Smaa,
            },
            fsr_sharpness: (self.fsr_sharpness > 0).then(|| self.fsr_sharpness.min(100) as f32 / 100.0),
            dlss: self.dlss,
            metalfx: self.metalfx,
            metalfx_reactive: self.metalfx_reactive,
            dlss_rr: self.dlss_rr,
            dlss_fg: self.dlss_fg,
            dlss_fg_frames: u32::from(self.dlss_fg_frames).clamp(1, aurora_render::DLSS_FG_FRAMES_MOST),
            dlss_reflex: aurora_render::DlssReflex::from_index(self.dlss_reflex),
            dlss_model: match self.dlss_model {
                1 => aurora_render::DlssModel::K,
                2 => aurora_render::DlssModel::L,
                3 => aurora_render::DlssModel::M,
                _ => aurora_render::DlssModel::Default,
            },
            dlss_rr_model: match self.dlss_rr_model {
                1 => aurora_render::DlssRrModel::D,
                2 => aurora_render::DlssRrModel::E,
                3 => aurora_render::DlssRrModel::F,
                _ => aurora_render::DlssRrModel::Default,
            },
            fsr_fg: self.fsr_fg,
            metalfx_fg: self.metalfx_fg,
            tonemapper: if self.tonemapper == 1 {
                Tonemapper::Aces
            } else {
                Tonemapper::KhronosNeutral
            },
            hdr: self.hdr_emissive,
            shadow_resolution: self.shadow_params().0,
            // (with the weather on: off, nothing of the snow is drawn, and
            // the shadows' atlas, kept for the shelter map alone, was 16
            // times its size for nothing)
            shelter_resolution: if self.weather.deep_snow_wanted() && self.weather.in_effect().enabled {
                2048
            } else {
                0
            },
            projector_shadow_limit: if self.projector_shadows { self.projector_shadow_limit } else { 0 },
            ssao: self.ssao,
            ao_method: if self.ao_method == 1 {
                AoMethod::Gtao {
                    quality: self.gtao_quality,
                }
            } else {
                AoMethod::Legacy
            },
            screen_indirect: self.ao_method == 1 && self.screen_indirect_light,
            screen_indirect_intensity: self.screen_indirect_intensity,
            contact_shadows: self.contact_shadows,
            soft_shadows: self.soft_shadows,
            specular_aa: self.specular_aa,
            water_reflection_scale: Self::reflection_scale(self.water_reflections),
            mirror_scale: Self::reflection_scale(self.mirrors),
            probe_slots: crate::scene::probes::request(self.reflection_probes, self.probe_count).1,
            ssr: self.ssr,
            normal_precision: self.normal_precision(),
            ray_tracing: self.ray_tracing.render(),
            ray_tracing_aside: false,
            rt_tuning: self.rt_tuning(),
            // (no setting: as the Second Life viewer's captures)
            probe_cloud_ambient: aurora_render::probe_cloud_ambient_from_env().unwrap_or(true),
            exposure_steady_dark: self.exposure_steady_dark,
            local_exposure: self.local_exposure_now(),
            // set each frame by the app while it rains
            rain_surfaces: false,
            anisotropy: self.anisotropy,
            occlusion: self.occlusion_culling,
            // the stochastic choice of the order of the blended faces
            oit: self.blend_order == crate::graphics_presets::BLEND_ORDER_STOCHASTIC,
            // the photo window's (`snapshot::light::render_settings`)
            photo_paths: false,
        }
    }

    /// Fraction of the screen resolution for a reflection quality step.
    pub fn reflection_scale(step: u8) -> f32 {
        match step {
            0 => 0.0,
            1 => 0.25,
            2 => 0.5,
            3 => 0.75,
            _ => 1.0,
        }
    }
}

/// How the minimap displays avatar names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MiniAvatarNameFormat {
    Display,
    Legacy,
    #[default]
    DisplayAndLegacy,
    LegacyAndDisplay,
}

/// Mini-map (LLNetMap) and world map (LLFloaterWorldMap) options, with the
/// Firestorm defaults.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MapSettings {
    /// MiniMapScale: pixels per region, 32..4096.
    pub mini_scale: f32,
    /// Avatar name format in minimap tooltips and avatar menus.
    pub mini_avatar_name_format: MiniAvatarNameFormat,
    /// MiniMapRotate: camera direction at the top (else north).
    pub mini_rotate: bool,
    /// MiniMapObjects.
    pub mini_objects: bool,
    /// The viewer's own pictures of the regions seen from above, objects
    /// and their textures included, over the map server's tiles on the
    /// mini-map and the world map (ui/map_surveys.rs; Aurora's own, off by
    /// default: the reference viewers show the server's tiles alone).
    pub mini_surveyed: bool,
    /// How see-through the object marks are, 0 to 1: over the map server's
    /// tiles, solid by default like the reference viewers', and over the
    /// viewer's own pictures, which show the objects already, so faint there
    /// (the choice is Aurora's own).
    pub mini_marks_see_through: f32,
    pub mini_marks_see_through_pictures: f32,
    /// FSNetMapPhysical / FSNetMapScripted / FSNetMapTempOnRez.
    pub mini_physical: bool,
    pub mini_scripted: bool,
    pub mini_temp_on_rez: bool,
    /// MiniMapShowPropertyLines / MiniMapForSaleParcels.
    pub mini_property_lines: bool,
    pub mini_for_sale: bool,
    /// MiniMapCollisionParcels: parcels we may not enter, filled in red.
    pub mini_collision: bool,
    /// MiniMapAutoCenter.
    pub mini_auto_center: bool,
    /// The mini-map window can neither be moved nor resized, and a plain
    /// drag pans the map (not in the Legacy Viewer, where only Shift + drag
    /// pans).
    pub mini_locked: bool,
    /// FSNetMapDoubleClickAction: 0 nothing, 1 world map, 2 teleport.
    pub mini_double_click: u8,
    /// MapScale: world map pixels per region.
    pub world_scale: f32,
    /// MapShowPeople / MapShowInfohubs / MapShowTelehubs / MapShowLandForSale.
    pub world_people: bool,
    pub world_infohubs: bool,
    pub world_telehubs: bool,
    pub world_land_for_sale: bool,
    /// MapShowEvents / ShowMatureEvents / ShowAdultEvents.
    pub world_events: bool,
    pub world_mature_events: bool,
    pub world_adult_events: bool,
    /// The inventory's landmarks as pins (the full-frame map's layer; not
    /// in Firestorm).
    pub world_landmarks: bool,
    /// MapShowGridCoords.
    pub world_grid_coords: bool,
    /// FSWorldMapDoubleclickTeleport.
    pub world_double_click_tp: bool,
    /// After a teleport the world map keeps showing the place it showed,
    /// instead of centring on the agent as LLFloaterWorldMap::
    /// onTeleportFinished does (the default). Not in Firestorm.
    pub world_keep_place_on_teleport: bool,
    /// The world map as a globe at every zoom (its Globe switch; not in
    /// Firestorm), on by default since the sectors came (a human choice,
    /// 2026-12-18; earlier files turn it on once, settings version 55). Off,
    /// the flat map, whose widest view goes on to the globe.
    pub world_globe: bool,
    /// The sectors of Second Life's main grid on the world map: named areas
    /// from Veyrn Ashrynthal's community atlas (its Sectors layer,
    /// `ui/worldmap/sectors.rs`; not in Firestorm).
    pub world_sectors: bool,
    /// The regions' faint borders on the world map (its layer options and
    /// the side panel's legend; not in Firestorm).
    pub world_region_borders: bool,
    /// ShowBanLines: 0 hidden, 1 on collision, 2 on proximity.
    pub ban_lines: u8,
}

impl Default for MapSettings {
    fn default() -> Self {
        MapSettings {
            mini_scale: 128.0,
            mini_avatar_name_format: MiniAvatarNameFormat::DisplayAndLegacy,
            // forced to north-up at the first login (llnetmap.cpp)
            mini_rotate: false,
            mini_objects: true,
            mini_surveyed: false,
            mini_marks_see_through: 0.0,
            mini_marks_see_through_pictures: 0.75,
            mini_physical: false,
            mini_scripted: false,
            mini_temp_on_rez: false,
            mini_property_lines: true,
            mini_for_sale: false,
            mini_collision: true,
            mini_auto_center: true,
            mini_locked: false,
            mini_double_click: 2,
            world_scale: 128.0,
            world_people: true,
            world_infohubs: true,
            world_telehubs: true,
            world_land_for_sale: true,
            world_events: true,
            world_mature_events: true,
            world_adult_events: false,
            world_landmarks: true,
            world_grid_coords: false,
            world_double_click_tp: true,
            world_keep_place_on_teleport: false,
            world_globe: true,
            world_sectors: true,
            world_region_borders: true,
            ban_lines: 1,
        }
    }
}

/// The most the traced shadows' softness goes to (Preferences' sliders).
pub const RT_SOFTNESS_MAX: f32 = 4.0;
/// The traced shadows' default softness, the sun's and the lamps' (decided
/// by the human on 2026-11-22 after the grid tests: crisper and prettier
/// than 1, the size measured, which version 47 moves to it once).
pub const RT_SOFTNESS: f32 = 0.2;
/// The ray tracing quality's levels (`Settings::rt_quality`): Low, Medium,
/// High, the default.
pub const RT_QUALITY_HIGH: u8 = 2;
/// The reflections' normal precision (`Settings::normal_precision`):
/// Automatic, the default, Standard and High.
pub const NORMAL_PRECISION_AUTO: u8 = 0;
pub const NORMAL_PRECISION_STANDARD: u8 = 1;
pub const NORMAL_PRECISION_HIGH: u8 = 2;
/// The most lamps that cast traced shadows (aurora-render's
/// `MAX_TRACED_LIGHTS`).
pub const RT_SHADOW_LAMPS_MAX: u8 = 64;

/// Preferences › Graphics › Ray tracing (aurora-render's rt_shadows.rs):
/// only on a graphics card with ray queries
/// (`aurora_render::RayTracingSupport`); elsewhere the shadow maps stay. Off
/// by default: the Deluxe (RT) level turns on the sun's and the local
/// lights' shadows and the indirect light (`RayTracingSettings::DELUXE`),
/// in the shadow maps' and the screen-space light's place; the reflections,
/// experimental, stay off. The renderer adds what each needs:
/// the sun's shadows only with the shadows, the reflections only with the
/// screen-space ones. (`Default` is all off: what a saved graphics profile
/// written before ray tracing reads.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RayTracingSettings {
    /// The sun's and the moon's shadows traced, in the shadow maps' place.
    /// The others trace the scene it builds: none without it.
    pub enabled: bool,
    /// The local lights' shadows.
    pub lights: bool,
    /// The indirect light, in the screen-space one's place.
    pub indirect: bool,
    /// The reflections, in the screen-space ones' place.
    pub reflections: bool,
}

impl RayTracingSettings {
    pub const OFF: RayTracingSettings = RayTracingSettings {
        enabled: false,
        lights: false,
        indirect: false,
        reflections: false,
    };

    /// The shadows traced, the sun's and the local lights', in the shadow
    /// maps' place.
    pub const SHADOWS: RayTracingSettings = RayTracingSettings {
        enabled: true,
        lights: true,
        indirect: false,
        reflections: false,
    };

    /// Deluxe (RT)'s: the shadows and the indirect light traced.
    pub const DELUXE: RayTracingSettings = RayTracingSettings {
        indirect: true,
        ..RayTracingSettings::SHADOWS
    };

    pub fn render(self) -> aurora_render::RayTracing {
        aurora_render::RayTracing {
            shadows: self.enabled,
            lights: self.lights,
            indirect: self.indirect,
            reflections: self.reflections,
        }
    }
}

/// Per-effect choices survive quality changes and the master switch.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct WaterEffectsSettings {
    pub enabled: bool,
    pub quality: u8,
    pub waves: bool,
    pub absorption: bool,
    pub fresnel: bool,
    pub wet_ground: bool,
    pub shore_foam: bool,
    pub contact_foam: bool,
    pub crest_foam: bool,
    pub interactions: bool,
    pub caustics: bool,
    pub splashes: bool,
    pub bubbles: bool,
    /// Avatars wet where they were in the water (scene/avatar_wet.rs).
    pub wet_avatars: bool,
    /// The wet look, on the Sea page's "Wet avatars" card
    /// (aurora_render::WaterEffects `wet_darken` and after): how much
    /// darker (1 as drawn, up to 1.5) and shinier (up to 2) wet things get, the
    /// beads, the water line, the drips, whether others get wet, how fast
    /// it dries (0 quick, 1 normal, 2 slow).
    pub wet_darken: f32,
    pub wet_shine: f32,
    pub wet_beads: bool,
    pub wet_line: bool,
    pub wet_drips: bool,
    pub wet_others: bool,
    pub wet_drying: u8,
    /// Debug Settings only, for testing the wet look without water: the own
    /// avatar in water up to this share of its height (0 none).
    pub wet_test_level: f32,
}
impl Default for WaterEffectsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            quality: 1,
            waves: true,
            absorption: true,
            fresnel: true,
            wet_ground: true,
            shore_foam: true,
            contact_foam: true,
            crest_foam: true,
            interactions: true,
            caustics: true,
            splashes: true,
            bubbles: true,
            wet_avatars: true,
            wet_darken: 1.0,
            wet_shine: 1.0,
            wet_beads: true,
            wet_line: true,
            wet_drips: true,
            wet_others: true,
            wet_drying: 1,
            wet_test_level: 0.0,
        }
    }
}
impl WaterEffectsSettings {
    pub fn render(&self) -> aurora_render::WaterEffects {
        aurora_render::WaterEffects {
            enabled: self.enabled,
            quality: self.quality.min(3),
            particle_budget: 4096,
            waves: self.waves,
            absorption: self.absorption,
            fresnel: self.fresnel,
            wet_ground: self.wet_ground,
            shore_foam: self.shore_foam,
            contact_foam: self.contact_foam,
            crest_foam: self.crest_foam,
            interactions: self.interactions,
            caustics: self.caustics,
            splashes: self.splashes,
            bubbles: self.bubbles,
            wet_avatars: self.wet_avatars,
            wet_darken: if self.wet_darken.is_finite() {
                self.wet_darken.clamp(0.0, 1.5)
            } else {
                1.0
            },
            wet_shine: if self.wet_shine.is_finite() {
                self.wet_shine.clamp(0.0, 2.0)
            } else {
                1.0
            },
            wet_beads: self.wet_beads,
            wet_line: self.wet_line,
            wet_drips: self.wet_drips,
            wet_others: self.wet_others,
            wet_drying: self.wet_drying.min(2),
            wet_test_level: if self.wet_test_level.is_finite() {
                self.wet_test_level.clamp(0.0, 1.0)
            } else {
                0.0
            },
            // (the renderer takes the texture's slot from the frame:
            // RainLook::water_foam)
            foam_texture: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    /// A settings file whose world filters break the stack's rules (more
    /// than 8 looks, a strength past 100) is brought back to them on load,
    /// as the photo stack is, and stays off.
    #[test]
    fn loaded_world_filters_keep_to_the_stacks_rules() {
        use crate::snapshot::looks::{Layer, MAX_LAYERS, WorldLook};
        let settings = super::Settings {
            world_look: WorldLook {
                on: false,
                looks: (0..12)
                    .map(|_| Layer {
                        id: "Sepia".into(),
                        strength: 250,
                        on: true,
                    })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        }
        .sanitized();
        assert_eq!(settings.world_look.looks.len(), MAX_LAYERS);
        assert!(settings.world_look.looks.iter().all(|l| l.strength == 100));
        assert!(!settings.world_look.on);
    }

    #[test]
    fn voice_output_device_defaults_to_audio_output_and_survives_settings_round_trip() {
        use super::Settings;

        assert!(Settings::default().audio.voice_output_device.is_empty());
        // An older settings file has no voice-specific output choice. Empty
        // means the selected normal output remains in use.
        let old: Settings = serde_json::from_str(r#"{"audio":{"output_device":"Speakers"}}"#).expect("older preferences");
        assert_eq!(old.audio.output_device, "Speakers");
        assert!(old.audio.voice_output_device.is_empty());

        let mut settings = old;
        settings.audio.voice_output_device = "Headset".into();
        let saved = serde_json::to_vec(&settings).expect("save preferences");
        let restored: Settings = serde_json::from_slice(&saved).expect("restore preferences");
        assert_eq!(restored.audio.output_device, "Speakers");
        assert_eq!(restored.audio.voice_output_device, "Headset");
    }

    #[test]
    fn command_search_defaults_on_and_keeps_an_explicit_disabled_choice() {
        let old: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(old.command_search);
        let disabled: super::Settings = serde_json::from_str(r#"{"command_search":false}"#).unwrap();
        assert!(!disabled.command_search);
        let saved = serde_json::to_string(&disabled).unwrap();
        let restored: super::Settings = serde_json::from_str(&saved).unwrap();
        assert!(!restored.command_search);
        // its own opacity is off for older preferences, and a value out of
        // range is held to it
        assert!(!old.command_search_opacity_override);
        assert_eq!(old.command_search_opacity, crate::ui::surface_opacity::COMMAND_SEARCH);
        let broken: super::Settings = serde_json::from_str(r#"{"command_search_opacity":7.0}"#).unwrap();
        assert_eq!(broken.sanitized().command_search_opacity, 1.0);
    }

    #[test]
    fn command_search_opens_without_its_menus_and_keeps_the_choice() {
        let old: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.command_search_menus);
        let shown = super::Settings {
            command_search_menus: true,
            ..old
        };
        let saved = serde_json::to_string(&shown).unwrap();
        let restored: super::Settings = serde_json::from_str(&saved).unwrap();
        assert!(restored.sanitized().command_search_menus);
    }

    #[test]
    fn the_world_map_recentres_after_a_teleport_by_default_and_for_older_preferences() {
        use super::MapSettings;
        assert!(!MapSettings::default().world_keep_place_on_teleport);
        let old: MapSettings = serde_json::from_str(r#"{"world_grid_coords":true}"#).expect("older map preferences");
        assert!(!old.world_keep_place_on_teleport);
        let kept: MapSettings = serde_json::from_str(r#"{"world_keep_place_on_teleport":true}"#).expect("map preferences");
        assert!(kept.world_keep_place_on_teleport);
    }

    #[test]
    fn the_world_map_shows_its_sectors_and_borders_by_default_and_for_older_preferences() {
        use super::MapSettings;
        let new = MapSettings::default();
        assert!(new.world_sectors && new.world_region_borders && new.world_globe);
        // saved before the sectors: both on, the globe as it was saved
        let old: MapSettings = serde_json::from_str(r#"{"world_globe":false}"#).expect("older map preferences");
        assert!(old.world_sectors && old.world_region_borders);
        assert!(!old.world_globe);
        let off: MapSettings = serde_json::from_str(r#"{"world_sectors":false,"world_region_borders":false}"#).expect("map preferences");
        assert!(!off.world_sectors && !off.world_region_borders);
    }

    #[test]
    fn avatar_only_hover_tips_are_off_by_default_and_for_older_preferences() {
        use super::HoverTips;
        assert!(!HoverTips::default().avatars);
        assert!(!HoverTips::default().enabled);
        let old: HoverTips = serde_json::from_str(r#"{"enabled":true,"all_objects":false}"#).expect("older hover preferences");
        assert!(!old.avatars);
        assert!(old.enabled);
        assert!(!old.all_objects);
    }

    #[test]
    fn avatar_rotation_thresholds_default_persist_and_sanitize() {
        let defaults = Settings::default();
        assert_eq!(defaults.avatar_rotate_threshold_slow, 60.0);
        assert_eq!(defaults.avatar_rotate_threshold_fast, 2.0);

        let mut old = serde_json::to_value(&defaults).expect("serialize defaults");
        old.as_object_mut().expect("settings object").remove("avatar_rotate_threshold_slow");
        old.as_object_mut().expect("settings object").remove("avatar_rotate_threshold_fast");

        let migrated: Settings = serde_json::from_value(old).expect("load older settings");
        assert_eq!(migrated.avatar_rotate_threshold_slow, 60.0);
        assert_eq!(migrated.avatar_rotate_threshold_fast, 2.0);

        let mut changed = Settings {
            avatar_rotate_threshold_slow: 13.5,
            avatar_rotate_threshold_fast: 37.25,
            ..Settings::default()
        };

        let saved = serde_json::to_value(&changed).expect("save custom thresholds");
        let loaded: Settings = serde_json::from_value(saved).expect("reload custom thresholds");
        assert_eq!(loaded.avatar_rotate_threshold_slow, 13.5);
        assert_eq!(loaded.avatar_rotate_threshold_fast, 37.25);

        changed.avatar_rotate_threshold_slow = -10.0;
        changed.avatar_rotate_threshold_fast = 200.0;
        let clamped = changed.sanitized();
        assert_eq!(clamped.avatar_rotate_threshold_slow, 0.0);
        assert_eq!(clamped.avatar_rotate_threshold_fast, 180.0);

        let invalid = Settings {
            avatar_rotate_threshold_slow: f32::NAN,
            avatar_rotate_threshold_fast: f32::INFINITY,
            ..Settings::default()
        };
        let repaired = invalid.sanitized();
        assert_eq!(repaired.avatar_rotate_threshold_slow, 60.0);
        assert_eq!(repaired.avatar_rotate_threshold_fast, 2.0);
    }

    #[test]
    fn selection_detail_and_occlusion_persist_independently() {
        let load = |build| {
            let document = serde_json::json!({ "build": build });
            Settings::read_document(document, Path::new("settings.json"), b"{}")
                .unwrap()
                .0
                .sanitized()
        };
        for build in [
            serde_json::json!({}),
            serde_json::json!({"selection_mesh_linkset_limit": 0}),
            serde_json::json!({"selection_mesh_linkset_limit": 20}),
        ] {
            let settings = load(build);
            assert!(settings.build.show_detailed_selection && settings.build.occlude_selection);
        }
        let mut settings = Settings::default();
        assert!(settings.build.show_detailed_selection && settings.build.occlude_selection);
        for detailed in [false, true] {
            for occluded in [false, true] {
                settings.build.show_detailed_selection = detailed;
                settings.build.occlude_selection = occluded;
                let saved = serde_json::to_value(settings.to_saved()).unwrap();
                assert!(saved["build"].get("selection_mesh_linkset_limit").is_none());
                let restored = load(saved["build"].clone());
                assert_eq!(restored.build.show_detailed_selection, detailed);
                assert_eq!(restored.build.occlude_selection, occluded);
            }
        }
    }

    #[test]
    fn console_max_lines_defaults_persist_and_sanitize() {
        let old: super::Settings = serde_json::from_str("{}").expect("old synthetic settings");
        assert_eq!(old.chat_console_max_lines, 40);
        for (saved, expected) in [(0, 0), (3, 3), (50, 50), (u32::MAX, 50)] {
            let settings = super::Settings {
                chat_console_max_lines: saved,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(settings.chat_console_max_lines, expected);
            let json = serde_json::to_string(&settings).expect("synthetic settings JSON");
            let loaded: super::Settings = serde_json::from_str(&json).expect("saved synthetic settings");
            assert_eq!(loaded.chat_console_max_lines, expected);
        }
    }

    #[test]
    fn automatic_texture_budget_uses_shared_heap_only_for_integrated_gpus() {
        use super::auto_texture_budget;
        assert_eq!(auto_texture_budget(Some(512), Some(7800), true), 3900);
        // Discrete automatic sizing keeps the old 70% / 1.5 GB reserve rule.
        assert_eq!(auto_texture_budget(Some(8192), Some(7800), false), 5734);
        // When the system heap cannot be identified, the existing safe
        // integrated default remains in force.
        assert_eq!(auto_texture_budget(Some(512), None, true), 2048);
    }

    #[test]
    fn the_last_login_survives_a_restart_only_with_the_user_name() {
        use super::Settings;
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert_eq!(old.last_login, None);
        for remember in [true, false] {
            let settings = Settings {
                username: "synthetic-browsed".into(),
                remember_username: remember,
                last_login: Some(("synthetic-grid".into(), "synthetic-last".into())),
                ..Settings::default()
            };
            let bytes = serde_json::to_vec(&settings.to_saved()).expect("save preferences");
            let restored: Settings = serde_json::from_slice(&bytes).expect("restart");
            assert_eq!(
                restored.last_login,
                remember.then(|| ("synthetic-grid".to_owned(), "synthetic-last".to_owned()))
            );
        }
    }

    #[test]
    fn appearance_camera_and_pose_preferences_default_on_and_persist_independently() {
        use super::Settings;
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert!(old.appearance_camera_movement && old.customize_animation);
        for camera in [false, true] {
            for pose in [false, true] {
                let settings = Settings {
                    appearance_camera_movement: camera,
                    customize_animation: pose,
                    ..Settings::default()
                };
                let bytes = serde_json::to_vec(&settings).expect("save preferences");
                let restored: Settings = serde_json::from_slice(&bytes).expect("restart");
                assert_eq!((restored.appearance_camera_movement, restored.customize_animation), (camera, pose));
            }
        }
    }

    /// The Region Tracker opens sorted by Label from A to Z, as the Legacy
    /// Viewer's region_list (`sort_column="0"`), also for older
    /// preferences; a chosen sort, the saved order included, comes back.
    #[test]
    fn the_region_tracker_sorts_by_label_by_default_and_keeps_its_sort() {
        use super::{RegionTrackerColumn, RegionTrackerSort, Settings};
        let label = RegionTrackerSort {
            column: Some(RegionTrackerColumn::Label),
            descending: false,
        };
        assert_eq!(Settings::default().region_tracker_sort, label);
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert_eq!(old.region_tracker_sort, label);
        let partial: Settings = serde_json::from_str(r#"{"region_tracker_sort":{"descending":true}}"#).expect("partial sort");
        assert_eq!(partial.region_tracker_sort.column, Some(RegionTrackerColumn::Label));
        for sort in [
            RegionTrackerSort {
                column: Some(RegionTrackerColumn::Avatars),
                descending: true,
            },
            RegionTrackerSort {
                column: None,
                descending: false,
            },
        ] {
            let settings = Settings {
                region_tracker_sort: sort,
                ..Settings::default()
            };
            let bytes = serde_json::to_vec(&settings.to_saved()).expect("save preferences");
            let restored: Settings = serde_json::from_slice(&bytes).expect("restart");
            assert_eq!(restored.region_tracker_sort, sort);
        }
    }

    #[test]
    fn cursor_preferences_keep_defaults_and_clamp_both_saved_sizes() {
        use super::Settings;
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert_eq!(old.pointer.size, 32);
        assert_eq!(old.pointer.touch_size, 32);
        assert_eq!(old.pointer.look, crate::cursors::PointerLook::System);
        assert_eq!(old.pointer.touch_look, crate::cursors::TouchLook::Finger);

        for (size, touch_size, expected_size, expected_touch_size) in [(0, 90, 16, 64), (48, 24, 48, 24), (90, 0, 64, 16)] {
            let settings = Settings {
                pointer: crate::cursors::Preferences {
                    size,
                    touch_size,
                    ..Default::default()
                },
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(settings.pointer.size, expected_size);
            assert_eq!(settings.pointer.touch_size, expected_touch_size);
        }
    }

    #[test]
    fn saved_gamepad_defaults_upgrade_to_pan_shoulders_and_face_button_height() {
        use crate::joystick::{AUTO_DPAD_DOWN, AUTO_DPAD_LEFT, AUTO_DPAD_RIGHT, AUTO_DPAD_UP, AUTO_LEFT_BUMPER, AUTO_RIGHT_BUMPER};
        let mut document = serde_json::to_value(Settings::default()).expect("settings");
        let pad = document["gamepad"].as_object_mut().unwrap();
        pad.remove("gamepad_layout_version");
        pad.remove("gamepad_avatar_pan_left_button");
        pad.remove("gamepad_avatar_pan_right_button");
        for (name, binding) in [
            ("gamepad_avatar_next_button", AUTO_DPAD_RIGHT),
            ("gamepad_avatar_previous_button", AUTO_DPAD_LEFT),
            ("rise_button", AUTO_RIGHT_BUMPER),
            ("fall_button", AUTO_LEFT_BUMPER),
            ("flycam_rise_button", AUTO_DPAD_UP),
            ("flycam_fall_button", AUTO_DPAD_DOWN),
        ] {
            pad.insert(name.into(), serde_json::json!(binding));
        }
        let loaded = serde_json::from_value::<Settings>(document).expect("old settings").sanitized();
        assert_eq!(loaded.gamepad, crate::joystick::Settings::gamepad_defaults());
    }

    #[test]
    fn projector_shadow_budget_survives_restart_and_clamps_untrusted_values() {
        use super::Settings;
        let old: Settings = serde_json::from_str("{}").expect("old preferences");
        assert_eq!(old.projector_shadow_limit, 2);
        for (requested, expected) in [(0, 1), (2, 2), (10, 10), (255, 16)] {
            let settings = Settings {
                projector_shadow_limit: requested,
                ..Settings::default()
            }
            .sanitized();
            let bytes = serde_json::to_vec(&settings).expect("save preferences");
            let restored: Settings = serde_json::from_slice(&bytes).expect("restore preferences");
            assert_eq!(restored.projector_shadow_limit, expected);
            assert_eq!(restored.render_settings().projector_shadow_limit, expected);
        }
        let disabled = Settings {
            projector_shadows: false,
            projector_shadow_limit: 10,
            ..Settings::default()
        };
        assert_eq!(disabled.render_settings().projector_shadow_limit, 0);
    }

    #[test]
    fn draw_distance_goes_to_1024_like_the_legacy_slider() {
        for (asked, kept) in [(16.0, 32.0), (512.0, 512.0), (1024.0, 1024.0), (2000.0, 1024.0)] {
            let s = super::Settings {
                draw_distance: asked,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(s.draw_distance, kept, "{asked} m");
        }
    }

    #[test]
    fn probe_range_reaches_as_far_as_the_draw_distance() {
        // the largest probe range keeps the whole draw distance's reach; the
        // default stays 512 m
        assert_eq!(super::Settings::default().probe_range, 512.0);
        for (asked, kept) in [(8.0, 32.0), (512.0, 512.0), (1024.0, 1024.0), (5000.0, 1024.0), (f32::NAN, 512.0)] {
            let s = super::Settings {
                probe_range: asked,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(s.probe_range, kept, "{asked} m");
        }
    }

    #[test]
    fn probe_refresh_is_kept_on_its_slider() {
        assert_eq!(super::Settings::default().probe_refresh, 60);
        for (asked, kept) in [(0, 5), (5, 5), (20, 20), (60, 60), (240, 60)] {
            let s = super::Settings {
                probe_refresh: asked,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(s.probe_refresh, kept, "{asked} captures a second");
        }
    }

    #[test]
    fn far_terrain_is_off_by_default_and_kept_on_its_slider() {
        let s = super::Settings::default();
        assert!(!s.far_terrain && !s.far_objects);
        for (asked, kept) in [(0.1, 0.25), (0.5, 0.5), (8.0, 8.0), (1.0e6, 16.0), (f32::NAN, 8.0)] {
            let s = super::Settings {
                far_terrain_km: asked,
                ..Default::default()
            };
            assert_eq!(s.sanitized().far_terrain_km, kept, "{asked} km");
        }
    }

    #[test]
    fn planet_curvature_is_off_by_default_on_the_earth_and_kept_on_its_slider() {
        let s = super::Settings::default();
        assert!(!s.planet_curvature);
        assert_eq!(s.planet_radius(), None);
        assert_eq!(s.planet_radius_km, 6371.0);
        for (asked, kept) in [(1.0, 1000.0), (6371.0, 6371.0), (1.0e9, 100_000.0), (f32::NAN, 6371.0)] {
            let s = super::Settings {
                planet_curvature: true,
                planet_radius_km: asked,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(s.planet_radius_km, kept, "{asked} km");
            assert_eq!(s.planet_radius(), Some(kept * 1000.0));
        }
    }

    #[test]
    fn the_toast_gap_starts_at_the_legacy_seven_and_stays_on_its_slider() {
        // ToastGap: 7 px by default, whole pixels from 0 to 30
        assert_eq!(super::Settings::default().toast_gap, 7.0);
        for (asked, kept) in [(-4.0, 0.0), (0.0, 0.0), (12.4, 12.0), (30.0, 30.0), (99.0, 30.0), (f32::NAN, 7.0)] {
            let s = super::Settings {
                toast_gap: asked,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(s.toast_gap, kept, "{asked} px");
        }
        // preferences saved before the setting existed take the default
        let old: super::Settings = serde_json::from_str("{}").expect("empty settings");
        assert_eq!(old.toast_gap, 7.0);
    }

    #[test]
    fn legacy_chat_import_at_login_defaults_on_and_keeps_a_saved_off() {
        use super::Settings;
        assert!(Settings::default().log_import_at_login);
        // preferences saved before the setting existed
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert!(old.log_import_at_login);
        let off: Settings = serde_json::from_str(r#"{"log_import_at_login":false}"#).expect("preferences");
        assert!(!off.log_import_at_login);
    }

    #[test]
    fn gi_probes_default_on_keep_a_saved_off_and_reach_the_renderer() {
        use super::Settings;
        assert!(Settings::default().rt_gi_probes);
        assert!(Settings::default().render_settings().rt_tuning.probes);
        // preferences saved before the setting existed
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert!(old.rt_gi_probes);
        let off: Settings = serde_json::from_str(r#"{"rt_gi_probes":false}"#).expect("preferences");
        assert!(!off.render_settings().rt_tuning.probes);
    }

    #[test]
    fn the_skys_ambient_stays_indoors_by_default_and_a_saved_choice_reaches_the_renderer() {
        use super::Settings;
        // (AURORA_RT_SKY_KEPT sets it for a launch, a test's included, and
        // AURORA_GI=0 leaves the probes out of one)
        let asked = |saved: f32| {
            if aurora_render::RtTuning::probes_off_from_env() {
                1.0
            } else {
                aurora_render::RtTuning::sky_kept_from_env().unwrap_or(saved)
            }
        };
        let kept = |json: &str| {
            let saved: Settings = serde_json::from_str(json).expect("preferences");
            saved.render_settings().rt_tuning.sky_kept
        };
        assert_eq!(Settings::default().rt_gi_sky_kept, 1.0);
        // preferences saved before the setting existed
        assert_eq!(kept("{}"), asked(1.0));
        assert_eq!(kept(r#"{"rt_gi_sky_kept":0.25}"#), asked(0.25));
        assert_eq!(kept(r#"{"rt_gi_sky_kept":-3.0}"#), asked(0.0));
        // read only with the probes, as the greyed slider says
        assert_eq!(kept(r#"{"rt_gi_sky_kept":0.25,"rt_gi_probes":false}"#), 1.0);
    }

    #[test]
    fn the_normal_precision_defaults_to_automatic_and_reaches_the_renderer() {
        use super::{NORMAL_PRECISION_AUTO, NORMAL_PRECISION_HIGH, NORMAL_PRECISION_STANDARD, Settings};
        use aurora_render::NormalPrecision;
        assert_eq!(Settings::default().normal_precision, NORMAL_PRECISION_AUTO);
        // preferences saved before the setting existed
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert_eq!(old.normal_precision, NORMAL_PRECISION_AUTO);
        assert_eq!(old.render_settings().normal_precision, NormalPrecision::Auto);
        // (a value no level has is read as Automatic)
        for (saved, drawn) in [
            (NORMAL_PRECISION_AUTO, NormalPrecision::Auto),
            (NORMAL_PRECISION_STANDARD, NormalPrecision::Standard),
            (NORMAL_PRECISION_HIGH, NormalPrecision::High),
            (9, NormalPrecision::Auto),
        ] {
            let s = Settings {
                normal_precision: saved,
                ..Settings::default()
            };
            assert_eq!(s.render_settings().normal_precision, drawn, "{saved}");
        }
        let unknown = Settings {
            normal_precision: 9,
            ..Settings::default()
        };
        assert_eq!(unknown.sanitized().normal_precision, NORMAL_PRECISION_AUTO);
        // what the photo quality's memory estimate counts
        let traced = Settings {
            shadow_quality: 2,
            ray_tracing: super::RayTracingSettings {
                enabled: true,
                reflections: true,
                ..Settings::default().ray_tracing
            },
            ..Settings::default()
        };
        assert!(traced.normals_high());
        assert!(
            !Settings {
                shadow_quality: 0,
                ..traced.clone()
            }
            .normals_high()
        );
        assert!(!Settings::default().normals_high());
        assert!(
            Settings {
                normal_precision: NORMAL_PRECISION_HIGH,
                ..Settings::default()
            }
            .normals_high()
        );
        assert!(
            !Settings {
                normal_precision: NORMAL_PRECISION_STANDARD,
                ..traced
            }
            .normals_high()
        );
        // the graphics levels leave it alone
        for level in crate::graphics_presets::Preset::ALL {
            let mut s = Settings {
                normal_precision: NORMAL_PRECISION_HIGH,
                ..Settings::default()
            };
            level.apply(&mut s);
            assert_eq!(s.normal_precision, NORMAL_PRECISION_HIGH, "{level:?}");
        }
    }

    #[test]
    fn the_ray_tracing_quality_defaults_to_high_and_lowers_the_samples_only() {
        use super::{RT_QUALITY_HIGH, Settings};
        use aurora_render::LampQuality;
        let high = Settings::default();
        assert_eq!(high.rt_quality, RT_QUALITY_HIGH);
        // preferences saved before the setting existed keep today's image
        let old: Settings = serde_json::from_str("{}").expect("older preferences");
        assert_eq!(old.rt_quality, RT_QUALITY_HIGH);
        let t = high.render_settings().rt_tuning;
        assert_eq!(LampQuality::of(t), LampQuality::HIGH);
        if aurora_render::RtTuning::gi_quality_from_env().is_none() {
            let full = aurora_render::RtTuning::default().with_gi_quality(2);
            assert_eq!(
                (t.gi_step, t.gi_probe_updates, t.gi_neighbours),
                (full.gi_step, full.gi_probe_updates, full.gi_neighbours)
            );
        }
        for level in 0..=RT_QUALITY_HIGH + 3 {
            let s = Settings {
                rt_quality: level,
                rt_shadow_lamps: 5,
                ..Settings::default()
            };
            let t = s.render_settings().rt_tuning;
            let q = Settings::rt_lamp_quality(level);
            assert_eq!(
                (t.lamp_reuse, t.lamp_denoise, t.sun_more),
                (q.reuse, q.denoise, q.sun_more),
                "{level}"
            );
            // the lamps' count stays the slider's; the other effects stay on
            assert_eq!(t.lamps, 5, "{level}");
            assert_eq!((t.probes, t.projectors), (s.rt_gi_probes, s.projector_shadows), "{level}");
            assert_eq!(
                (t.sun_softness, t.lamp_softness),
                (s.rt_sun_softness, s.rt_lamp_softness),
                "{level}"
            );
        }
        assert_eq!(Settings::rt_lamp_quality(0), LampQuality::LOW);
        assert_eq!(Settings::rt_lamp_quality(1), LampQuality::MEDIUM);
        assert_eq!(Settings::rt_lamp_quality(9), LampQuality::HIGH);
    }

    #[test]
    fn legacy_gamepad_preset_migrates_without_hardware_and_respects_existing_profile() {
        let path = scratch_settings_file();
        let mut old = crate::joystick::Settings {
            enabled: true,
            ..Default::default()
        };
        old.raw_gamepad_preset();
        let document = serde_json::json!({"settings_version":30,"joystick":old});
        let (loaded, newer) = super::Settings::read_document(document.clone(), &path, b"{}").expect("legacy preset");
        let loaded = loaded.finished(newer);
        assert!(loaded.gamepad.enabled);
        assert!(!loaded.joystick.enabled);
        assert!(loaded.pending_legacy_gamepad.is_none());
        assert_eq!(loaded.gamepad.mapping, old.mapping);
        assert_eq!(loaded.gamepad.flycam, old.flycam);
        let mut explicit = document;
        explicit["gamepad"] = serde_json::to_value(crate::joystick::Settings::gamepad_defaults()).unwrap();
        let (loaded, _) = super::Settings::read_document(explicit, &path, b"{}").expect("existing profile");
        assert!(!loaded.gamepad.enabled);
        assert!(loaded.pending_legacy_gamepad.is_none());
    }

    #[test]
    fn legacy_raw_joystick_classification_preserves_the_original_input() {
        let path = scratch_settings_file();
        let document = serde_json::json!({"settings_version":30,"joystick":{"enabled":true,"device":"flight"}});
        let (loaded, newer) = super::Settings::read_document(document, &path, b"{}").expect("legacy flight stick");
        let mut loaded = loaded.finished(newer);
        let snapshot = crate::joystick::Snapshot {
            devices: vec![crate::joystick::Device::new("flight".into(), "Flight stick".into(), 6)],
            ..Default::default()
        };
        assert!(loaded.migrate_legacy_gamepad(&snapshot));
        assert!(loaded.joystick.enabled);
        assert!(!loaded.gamepad.enabled);
        assert!(loaded.pending_legacy_gamepad.is_none());
    }

    #[test]
    fn joystick_legacy_file_preserves_custom_axes_and_buttons() {
        let path = scratch_settings_file();
        std::fs::write(
            &path,
            r#"{"settings_version":30,"joystick":{"enabled":true,"mapping":[2,1,0,3,5,4,6],"jump_button":1,"flycam_button":0}}"#,
        )
        .expect("write legacy settings");
        let (loaded, newer) = super::Settings::read_document(read_back(&path), &path, b"{}").expect("read legacy settings");
        let mut loaded = loaded.finished(newer);
        assert_eq!(loaded.gamepad, crate::joystick::Settings::gamepad_defaults());
        assert!(loaded.pending_legacy_gamepad.is_some(), "classification waits for the saved device");
        loaded.save_to(&path);
        let s = loaded.joystick.clone();
        let saved = read_back(&path);
        assert_eq!(saved["joystick"]["mapping"], serde_json::json!([2, 1, 0, 3, 5, 4, 6]));
        let device = crate::joystick::Device::gamepad(
            "pad".into(),
            "Pad".into(),
            8,
            [[Some(0), Some(1)], [Some(3), Some(4)]],
            [Some(6), Some(7)],
            crate::joystick::GamepadStyle::Generic,
            vec![],
        );
        let source = saved["pending_legacy_gamepad"].clone();
        assert!(source.is_object(), "saving while disconnected keeps the migration");
        let snapshot = crate::joystick::Snapshot {
            devices: vec![device.clone()],
            ..Default::default()
        };
        assert!(loaded.migrate_legacy_gamepad(&snapshot));
        assert!(loaded.gamepad.enabled);
        assert!(!loaded.joystick.enabled);
        assert!(loaded.pending_legacy_gamepad.is_none());
        assert_eq!(loaded.gamepad.mapping, s.mapping);
        assert_eq!(loaded.gamepad.avatar, s.avatar);
        assert_eq!(loaded.gamepad.flycam, s.flycam);
        assert_eq!(loaded.gamepad.first_person.tuning, s.avatar);
        assert!(!loaded.migrate_legacy_gamepad(&snapshot), "conversion happens only once");
        assert!(s.enabled);
        assert_eq!((s.jump_button, s.flycam_button), (1, 0));
        assert_eq!(s.avatar.gain, [1.0, 1.0, 1.0, 0.0, 0.1, 0.1, 0.0]);
        assert_eq!(s.flycam.gain, [2.1, 2.0, 2.0, 0.0, 0.1, 0.15, 0.0]);
        assert_eq!(s.first_person.move_stick, crate::joystick::GamepadStick::Custom);
        assert_eq!(s.first_person.camera_stick, crate::joystick::GamepadStick::Custom);
        for (channel, axis) in [2, 1, 0, 3, 5, 4, 6].into_iter().enumerate() {
            assert_eq!(s.resolved_axis(&device, false, channel), Some(axis));
            assert_eq!(s.resolved_axis(&device, true, channel), Some(axis));
        }
    }

    #[test]
    fn auto_accept_inventory_defaults_off_and_preserves_saved_choices() {
        assert!(!super::Settings::default().auto_accept_inventory);
        let old: super::Settings = serde_json::from_str("{}").expect("older preferences");
        assert!(!old.auto_accept_inventory);
        assert!(old.auto_accept_inventory_chat && old.auto_accept_inventory_notify);
        for enabled in [false, true] {
            for chat in [false, true] {
                for notify in [false, true] {
                    let settings = super::Settings {
                        auto_accept_inventory: enabled,
                        auto_accept_inventory_chat: chat,
                        auto_accept_inventory_notify: notify,
                        ..Default::default()
                    };
                    let bytes = serde_json::to_vec(&settings).expect("saved preferences");
                    let loaded: super::Settings = serde_json::from_slice(&bytes).expect("restored preferences");
                    assert_eq!(
                        (
                            loaded.auto_accept_inventory,
                            loaded.auto_accept_inventory_chat,
                            loaded.auto_accept_inventory_notify
                        ),
                        (enabled, chat, notify)
                    );
                }
            }
        }
    }

    #[test]
    fn render_scale_defaults_native_and_survives_profile_round_trip() {
        let mut settings = Settings::default();
        assert_eq!(settings.render_settings().render_scale_percent, 100);
        settings.render_scale_percent = 67;
        let saved = serde_json::to_vec(&settings).expect("settings JSON");
        let loaded: Settings = serde_json::from_slice(&saved).expect("settings JSON");
        assert_eq!(loaded.render_settings().render_scale_percent, 67);
        settings.render_scale_percent = 0;
        assert_eq!(settings.sanitized().render_settings().render_scale_percent, 50);
    }

    #[test]
    fn automatic_flight_preferences_default_on_and_keep_independent_saved_choices() {
        use super::Settings;
        for json in ["{}", r#"{"automatic_fly":false}"#, r#"{"automatic_land":false}"#] {
            let loaded: Settings = serde_json::from_str(json).expect("synthetic older preferences");
            assert_eq!(loaded.automatic_fly, !json.contains("automatic_fly"));
            assert_eq!(loaded.automatic_land, !json.contains("automatic_land"));
        }
        for automatic_fly in [false, true] {
            for automatic_land in [false, true] {
                let original = Settings {
                    automatic_fly,
                    automatic_land,
                    ..Settings::default()
                };
                let bytes = serde_json::to_vec(&original).expect("serialize automatic flight choices");
                let loaded: Settings = serde_json::from_slice(&bytes).expect("restore automatic flight choices");
                assert_eq!((loaded.automatic_fly, loaded.automatic_land), (automatic_fly, automatic_land));
            }
        }
    }

    /// The early read of `allow_overlays` agrees with the full settings and
    /// keeps the overlays out on any doubt.
    #[test]
    fn overlays_are_allowed_only_when_the_file_says_so() {
        assert!(super::allow_overlays_in(Some(br#"{"draw_distance":96,"allow_overlays":true}"#)));
        for file in [
            Some(&br#"{"allow_overlays":false}"#[..]),
            Some(br#"{"allow_overlays":"yes"}"#),
            Some(br#"{"draw_distance":96}"#),
            Some(b"not json"),
            None,
        ] {
            assert!(!super::allow_overlays_in(file), "{file:?}");
        }
        assert!(!super::Settings::default().allow_overlays);
        let saved = serde_json::to_vec(&super::Settings {
            allow_overlays: true,
            ..Default::default()
        })
        .expect("settings json");
        assert!(super::allow_overlays_in(Some(&saved)));
    }

    /// The splash's early read of the language agrees with the settings.
    #[test]
    fn the_splash_reads_the_saved_language() {
        let language = |file: Option<&[u8]>| super::language_in(file).0;
        assert_eq!(language(Some(br#"{"draw_distance":96,"language":"fr"}"#)), "fr");
        for file in [Some(&br#"{"language":7}"#[..]), Some(b"not json"), None] {
            assert_eq!(language(file), "default", "{file:?}");
        }
        let saved = serde_json::to_vec(&super::Settings {
            language: "ja".into(),
            ..Default::default()
        })
        .expect("settings json");
        assert_eq!(super::language_in(Some(&saved)), ("ja".into(), None));
    }

    /// The language file is read at startup only when its use is chosen.
    #[test]
    fn the_splash_reads_the_language_file_when_it_is_chosen() {
        let saved = |on: bool, file: &str| {
            serde_json::to_vec(&super::Settings {
                language: "fr".into(),
                custom_language: on,
                custom_language_file: file.into(),
                ..Default::default()
            })
            .expect("settings json")
        };
        let file = r"C:\translations\de.ftl";
        assert_eq!(super::language_in(Some(&saved(true, file))), ("fr".into(), Some(file.into())));
        assert_eq!(super::language_in(Some(&saved(false, file))).1, None, "not chosen");
        assert_eq!(super::language_in(Some(&saved(true, ""))).1, None, "no file");
        assert_eq!(super::language_in(Some(br#"{"custom_language":"yes"}"#)).1, None);
    }

    /// The teleport history's zone: SLT by default (FSTPHistoryTZ), each
    /// choice kept, anything unknown back to SLT with the rest of the file.
    #[test]
    fn the_history_zone_is_slt_unless_chosen() {
        let read = |json: &str| serde_json::from_str::<super::Settings>(json).expect("settings");
        assert_eq!(read("{}").tp_history_zone, super::HistoryZone::Slt);
        for zone in [super::HistoryZone::Utc, super::HistoryZone::Slt, super::HistoryZone::Local] {
            let saved = serde_json::to_string(&super::Settings {
                tp_history_zone: zone,
                ..Default::default()
            })
            .expect("settings json");
            assert_eq!(read(&saved).tp_history_zone, zone);
        }
        let odd = read(r#"{"tp_history_zone":"Mars","landmarks_by_date":false}"#);
        assert_eq!(odd.tp_history_zone, super::HistoryZone::Slt);
        assert!(!odd.landmarks_by_date);
    }

    /// UTC, a clock time of the first version (#453), and an unknown name
    /// come back as SLT, the rest of the island kept.
    #[test]
    fn a_saved_utc_clock_falls_back_to_slt() {
        let read = |json: &str| serde_json::from_str::<super::SystemIsland>(json).expect("system island");
        let utc = read(r#"{"clock_zone":"Utc","clock_seconds":false,"ping":false}"#);
        assert_eq!(utc.clock_zone, super::ClockZone::Slt);
        assert!(!utc.clock_seconds && !utc.ping);
        assert_eq!(read(r#"{"clock_zone":"Mars"}"#).clock_zone, super::ClockZone::Slt);
        assert_eq!(read(r#"{"clock_zone":"Local"}"#).clock_zone, super::ClockZone::Local);
        assert_eq!(read("{}").clock_format, super::ClockFormat::Auto);
        let local = super::SystemIsland {
            clock_zone: super::ClockZone::Local,
            ..Default::default()
        };
        assert_eq!(read(&serde_json::to_string(&local).expect("json")), local);
    }

    #[test]
    fn group_title_choices_migrate_the_former_switch_and_survive_reload() {
        use crate::world::names::GroupTitles;

        let old: super::Settings = serde_json::from_str("{}").expect("old settings");
        assert_eq!(old.sanitized().group_titles, GroupTitles::All);
        for mode in GroupTitles::ALL {
            for hide in [false, true] {
                let old: super::Settings = serde_json::from_value(serde_json::json!({
                    "group_titles": mode,
                    "hide_own_group_title": hide,
                }))
                .expect("former title preferences");
                let migrated = old.sanitized();
                let expected = if hide { GroupTitles::AllExceptMine } else { mode };
                assert_eq!(migrated.group_titles, expected);
                let saved = serde_json::to_value(&migrated).expect("save title choice");
                assert!(saved.get("hide_own_group_title").is_none(), "only the combined choice is saved");
                let reloaded: super::Settings = serde_json::from_value(saved).expect("reload title choice");
                assert_eq!(reloaded.sanitized().group_titles, expected);
            }
        }
    }

    #[test]
    fn the_former_payment_switches_keep_what_they_did() {
        use crate::world::payments::Opens;

        let fresh: super::Settings = serde_json::from_str("{}").expect("fresh settings");
        let fresh = fresh.sanitized();
        assert_eq!(
            (fresh.payment_received_opens, fresh.payment_sent_opens),
            (Opens::Friends, Opens::Never)
        );
        for (received, sent) in [(false, false), (true, false), (false, true), (true, true)] {
            let old: super::Settings = serde_json::from_value(serde_json::json!({
                "payment_opens_conversation": received,
                "payment_sent_opens_conversation": sent,
            }))
            .expect("former payment switches");
            let migrated = old.sanitized();
            let expected = (
                if received { Opens::Friends } else { Opens::Never },
                if sent { Opens::Anyone } else { Opens::Never },
            );
            assert_eq!((migrated.payment_received_opens, migrated.payment_sent_opens), expected);
            let saved = serde_json::to_value(&migrated).expect("save payment choices");
            assert!(saved.get("payment_opens_conversation").is_none(), "only the choices are saved");
            assert!(saved.get("payment_sent_opens_conversation").is_none(), "only the choices are saved");
            let reloaded: super::Settings = serde_json::from_value(saved).expect("reload payment choices");
            let reloaded = reloaded.sanitized();
            assert_eq!((reloaded.payment_received_opens, reloaded.payment_sent_opens), expected);
        }
    }

    #[test]
    fn the_former_show_time_switch_goes_to_both_and_is_not_saved_again() {
        let fresh: super::Settings = serde_json::from_str("{}").expect("fresh settings");
        let fresh = fresh.sanitized();
        assert!(
            fresh.chat_timestamps_nearby && fresh.chat_timestamps_im,
            "on by default, as in the Legacy Viewer"
        );
        for on in [false, true] {
            let old: super::Settings = serde_json::from_value(serde_json::json!({ "chat_timestamps": on })).expect("former show time");
            let migrated = old.sanitized();
            assert_eq!((migrated.chat_timestamps_nearby, migrated.chat_timestamps_im), (on, on));
            let saved = serde_json::to_value(&migrated).expect("save show time");
            assert!(saved.get("chat_timestamps").is_none(), "only the two switches are saved");
            let reloaded: super::Settings = serde_json::from_value(saved).expect("reload show time");
            assert_eq!((reloaded.chat_timestamps_nearby, reloaded.chat_timestamps_im), (on, on));
        }
        // the two switches apart survive a reload
        let apart: super::Settings = serde_json::from_value(serde_json::json!({
            "chat_timestamps_nearby": false,
            "chat_timestamps_im": true,
        }))
        .expect("separate switches");
        let apart = apart.sanitized();
        assert_eq!((apart.chat_timestamps_nearby, apart.chat_timestamps_im), (false, true));
    }

    #[test]
    fn scripted_object_double_click_defaults_on_and_round_trips() {
        let missing: Settings = serde_json::from_str("{}").expect("old settings without preference");
        assert!(missing.double_click_scripted);

        let mut changed = missing;
        changed.double_click_scripted = false;
        let saved = serde_json::to_value(&changed).expect("save preference");
        let loaded: Settings = serde_json::from_value(saved).expect("reload preference");
        assert!(!loaded.double_click_scripted);
    }

    #[test]
    fn only_animesh_take_a_left_click_by_default_and_each_choice_round_trips() {
        use crate::scene::drawn::RiggedClicks;
        let missing: Settings = serde_json::from_str("{}").expect("old settings without the preferences");
        assert_eq!(missing.rigged_clicks(), RiggedClicks::default());
        assert!(missing.rigged_click_animesh && !missing.rigged_click_own && !missing.rigged_click_others);

        for (animesh, own, others) in [(false, false, false), (true, true, false), (true, false, true)] {
            let mut changed = missing.clone();
            changed.rigged_click_animesh = animesh;
            changed.rigged_click_own = own;
            changed.rigged_click_others = others;
            let saved = serde_json::to_value(&changed).expect("save the preferences");
            let loaded: Settings = serde_json::from_value(saved).expect("reload the preferences");
            assert_eq!(loaded.rigged_clicks(), RiggedClicks { animesh, own, others }, "each switch alone");
        }
    }

    #[test]
    fn a_shutter_turned_off_in_the_interface_sounds_stays_quiet() {
        let fresh: super::Settings = serde_json::from_str("{}").expect("fresh settings");
        assert!(
            fresh.sanitized().snapshot.sound,
            "the shutter sounds by default, like the Legacy Viewer"
        );
        for (play, sound) in [(false, false), (true, true)] {
            let old: super::Settings = serde_json::from_value(serde_json::json!({
                "audio": { "ui": { "play": { "Snapshot": play, "Click": false } } },
            }))
            .expect("former shutter switch");
            let migrated = old.sanitized();
            assert_eq!(migrated.snapshot.sound, sound);
            assert!(!migrated.audio.ui.play.contains_key("Snapshot"), "one switch is left");
            assert_eq!(migrated.audio.ui.play.get("Click"), Some(&false), "the other sounds are kept");
        }
        let quiet: super::Settings =
            serde_json::from_value(serde_json::json!({ "snapshot": { "sound": false } })).expect("quiet snapshots");
        assert!(!quiet.sanitized().snapshot.sound);
    }

    #[test]
    fn plate_click_preferences_preserve_old_settings_and_independent_choices() {
        let old: super::Settings = serde_json::from_str(r#"{"plate_click":"Profile"}"#).expect("old plate setting");
        assert_eq!(old.plate_click, super::PlateClick::Profile);
        assert_eq!(old.plate_shift_click, super::PlateClick::Nothing);
        assert_eq!(old.plate_ctrl_click, super::PlateClick::Nothing);
        for action in super::PlateClick::ALL {
            let original = super::Settings {
                plate_click: super::PlateClick::Profile,
                plate_shift_click: action,
                plate_ctrl_click: super::PlateClick::Menu,
                ..Default::default()
            };
            let bytes = serde_json::to_vec(&original).expect("synthetic plate choices");
            let saved: super::Settings = serde_json::from_slice(&bytes).expect("read plate choices");
            let saved = saved.sanitized();
            assert_eq!(saved.plate_click, original.plate_click);
            assert_eq!(saved.plate_shift_click, original.plate_shift_click);
            assert_eq!(saved.plate_ctrl_click, original.plate_ctrl_click);
        }
    }

    #[test]
    fn browser_behavior_round_trips_and_old_settings_keep_aurora_routing() {
        let old: Settings = serde_json::from_str(r#"{"browser_home_page":"https://example.net/"}"#).expect("old settings");
        assert_eq!(old.browser_behavior, BrowserBehavior::BuiltInForSecondLife);
        // an ordinary link still opens in the system browser, as before the choice existed
        assert!(crate::link_trust::should_use_system_browser(
            "https://example.org/chat",
            old.browser_behavior,
            crate::link_trust::BrowserEntryPoint::Link
        ));
        let old_saved = serde_json::to_string(&old).expect("save old settings");
        let old_reloaded: Settings = serde_json::from_str(&old_saved).expect("reload old settings");
        assert_eq!(old_reloaded.browser_behavior, BrowserBehavior::BuiltInForSecondLife);

        for behavior in [
            BrowserBehavior::SystemForAll,
            BrowserBehavior::BuiltInForSecondLife,
            BrowserBehavior::BuiltInForAll,
        ] {
            let original = Settings {
                browser_behavior: behavior,
                ..Settings::default()
            };
            let json = serde_json::to_string(&original).expect("save browser choice");
            let reloaded: Settings = serde_json::from_str(&json).expect("reload browser choice");
            assert_eq!(reloaded.browser_behavior, behavior);
        }
    }

    /// A settings file another program held too long is not a first launch:
    /// the session runs on the defaults and leaves the player's file as it
    /// is; only an absent file is a new profile, saved as usual.
    #[test]
    fn a_refused_settings_file_is_never_overwritten_with_the_defaults() {
        use crate::atomic_file::Published;
        let path = scratch_settings_file();
        let player = Settings {
            draw_distance: 333.0,
            ..Settings::default()
        };
        player.save_to(&path);
        let before = std::fs::read(&path).expect("saved settings");
        let held = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let session = Settings::load_read(&path, Published::Refused(held));
        assert!(!session.new_profile, "a refused file is no first launch");
        assert!(session.save_blocked);
        session.save_to(&path);
        session.clone().save_to(&path);
        // Reset everything starts from what this session holds, not from the
        // file it could not read: still not saved over it
        let mut reset = session.clone();
        reset.reset_keeping_account();
        reset.save_to(&path);
        assert_eq!(
            std::fs::read(&path).expect("file kept"),
            before,
            "the player's file is left as it is"
        );
        let fresh = Settings::load_read(&path, Published::Absent);
        assert!(fresh.new_profile && !fresh.save_blocked);
        fresh.save_to(&path);
        assert_ne!(std::fs::read(&path).expect("new profile saved"), before);
        assert_eq!(Settings::load_from(&path).draw_distance, fresh.draw_distance);
    }

    #[test]
    fn the_old_2fa_value_stays_in_the_file_alone_until_the_store_has_it() {
        let path = scratch_settings_file();
        let mut settings = Settings {
            mfa_hash: "synthetic-legacy-authorization".into(),
            ..Settings::default()
        };
        settings.save_to(&path);
        assert!(
            std::fs::read_to_string(&path)
                .expect("saved")
                .contains("synthetic-legacy-authorization")
        );
        assert_eq!(Settings::load_from(&path).mfa_hash, "synthetic-legacy-authorization");
        // never in another copy of the settings
        assert!(serde_json::to_value(&settings).expect("json").get("mfa_hash").is_none());
        let backup = serde_json::to_string(&backup::Backup::new(&settings, None)).expect("json");
        assert!(!backup.contains("synthetic-legacy-authorization"));
        // a file of the version before names no account: the one the file
        // names, which then stays through an account switch
        let loaded = Settings::load_from(&path);
        let first = (loaded.login_uri(), loaded.username.trim().to_lowercase());
        assert!(loaded.legacy_mfa_for(&first));
        let mut switched = loaded.clone();
        switched.username = "synthetic.other-account".into();
        assert!(!switched.legacy_mfa_for(&(switched.login_uri(), "synthetic.other-account".into())));
        switched.save_to(&path);
        let reloaded = Settings::load_from(&path);
        assert_eq!(reloaded.username, "synthetic.other-account");
        assert!(reloaded.legacy_mfa_for(&first), "still the first account's");
        // the store took it: the file no longer holds it
        settings.clear_legacy_mfa();
        settings.save_to(&path);
        assert!(Settings::load_from(&path).mfa_hash.is_empty());
        assert!(!std::fs::read_to_string(&path).expect("saved").contains("mfa_hash"));
    }

    #[test]
    fn construction_layout_is_saved_locally_and_shared_between_accounts() {
        use crate::build::layout::{Item, Panel};
        let path = scratch_settings_file();
        let first = uuid::Uuid::from_u128(101);
        let second = uuid::Uuid::from_u128(102);
        let mut settings = Settings::default();
        settings.select_hover_account(first);
        settings.build.layout.place(Item::Actions, Panel::Settings, Some(Item::Snap), false);
        settings.build.layout.place(Item::Shape, Panel::Hidden, None, false);
        settings.build.transform_expanded = false;
        settings.build.grid_resolution = 1.25;
        let expected = settings.build.clone();
        settings.save_to(&path);
        let mut other = Settings::load_from(&path);
        other.select_hover_account(second);
        assert_eq!(other.build, expected);
        other.build.layout.place(Item::Shape, Panel::Navigation, Some(Item::General), true);
        other.build.snap = false;
        let expected = other.build.clone();
        other.save_to(&path);
        let mut reopened = Settings::load_from(&path);
        reopened.select_hover_account(first);
        assert_eq!(reopened.build, expected);
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(
            written["build"]["layout"].is_object(),
            "Construction uses the global preference object"
        );
    }
    #[test]
    fn water_choices_round_trip_and_quality_does_not_reset_effects() {
        let mut settings = super::WaterEffectsSettings {
            enabled: true,
            quality: 255,
            bubbles: false,
            caustics: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: super::WaterEffectsSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings, loaded);
        assert_eq!(loaded.render().quality, 3);
        let flags = settings.render().flags();
        settings.quality = 0;
        assert_eq!(settings.render().flags(), flags);
        settings.enabled = false;
        assert_eq!(settings.render().flags(), 0);
        settings.enabled = true;
        assert_eq!(settings.render().flags(), flags);
        let old: super::WaterEffectsSettings = serde_json::from_str("{\"enabled\":false}").unwrap();
        assert!(!old.enabled);
        assert!(old.bubbles);
    }
    use super::*;

    #[test]
    fn foot_avatar_budget_migrates_defaults_round_trips_and_sanitizes() {
        let previous: Settings = serde_json::from_str(r#"{"ground_avatar_feet":true,"ground_feet_max_height":0.4}"#).unwrap();
        assert_eq!(previous.ground_feet_max_avatars, 5, "existing preferences get the new default");
        assert!(previous.ground_avatar_feet);
        for (maximum, expected) in [(0, 0), (5, 5), (27, 27), (100, 100), (u32::MAX, 100)] {
            let settings = Settings {
                ground_feet_max_avatars: maximum,
                ..Settings::default()
            };
            let saved = serde_json::to_string(&settings).unwrap();
            let restored: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored.sanitized().ground_feet_max_avatars, expected);
        }
    }

    #[test]
    fn foot_height_settings_sanitize_limits_and_nonfinite_values() {
        for (value, expected) in [
            (-1.0, 0.0),
            (0.4, 0.4),
            (1.0, 1.0),
            (4.0, 1.0),
            (f32::NAN, 0.4),
            (f32::INFINITY, 0.4),
        ] {
            let settings = Settings {
                ground_feet_max_height: value,
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(settings.ground_feet_max_height, expected);
        }
    }

    #[test]
    fn ground_feet_env_forces_the_placement_for_one_launch() {
        assert_eq!(ground_feet_env(Some("1")), Some(true));
        assert_eq!(ground_feet_env(Some("0")), Some(false));
        assert_eq!(ground_feet_env(Some("yes")), None);
        assert_eq!(ground_feet_env(None), None);
    }

    #[test]
    fn ground_sit_settings_default_off_and_sanitize_their_limit() {
        let previous: Settings = serde_json::from_str(r#"{"ground_avatar_feet":true}"#).unwrap();
        assert!(!previous.ground_sit_height, "existing preferences stay off");
        assert!(!previous.ground_sit_experimental_limbs, "the experimental fits stay off");
        assert_eq!(previous.ground_sit_max_height, 0.25);
        for (value, expected) in [(-1.0, 0.0), (0.25, 0.25), (0.5, 0.5), (2.0, 0.5), (f32::NAN, 0.25)] {
            let settings = Settings {
                ground_sit_max_height: value,
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(settings.ground_sit_max_height, expected);
        }
    }

    #[test]
    fn name_tag_preferences_preserve_old_defaults_and_saved_choices() {
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(old.show_own_name_tag && old.show_friend_name_tags && old.show_other_name_tags);
        assert!(!old.temporary_name_tags);
        assert_eq!(old.name_tag_show_seconds, 10.0);
        let original = Settings {
            show_own_name_tag: false,
            show_friend_name_tags: false,
            show_other_name_tags: false,
            temporary_name_tags: true,
            name_tag_show_seconds: 27.0,
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&original).expect("serialize synthetic settings");
        let saved: Settings = serde_json::from_slice(&bytes).expect("read synthetic settings");
        let saved = saved.sanitized();
        assert!(!saved.show_own_name_tag && !saved.show_friend_name_tags && !saved.show_other_name_tags);
        assert!(saved.temporary_name_tags);
        assert_eq!(saved.name_tag_show_seconds, 27.0);
        for (value, expected) in [(-1.0, 1.0), (100.0, 60.0), (f32::NAN, 10.0), (f32::INFINITY, 10.0)] {
            let bounded = Settings {
                name_tag_show_seconds: value,
                ..Default::default()
            }
            .sanitized();
            assert_eq!(bounded.name_tag_show_seconds, expected);
        }
    }

    #[test]
    fn name_tag_declutter_is_on_by_default() {
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(old.name_tag_declutter && old.name_tag_keep_on_screen);
    }

    /// The views that replace the image: the last one turned on stays.
    #[test]
    fn one_debug_view_replaces_the_image_at_a_time() {
        let mut d = DebugView {
            glow_view: true,
            lod_info: true,
            ..Default::default()
        };
        let before = d;
        // nothing turned on: nothing changes
        d.keep_one_view(&before);
        assert_eq!(d, before);
        d.ao_view = true;
        d.keep_one_view(&before);
        assert!(d.ao_view && !d.glow_view && !d.shadow_view);
        let before = d;
        d.shadow_view = true;
        d.keep_one_view(&before);
        assert!(d.shadow_view && !d.ao_view && !d.glow_view);
        // turned off: none is left, and the rest is untouched
        let before = d;
        d.shadow_view = false;
        d.check_probe_sets = true;
        d.keep_one_view(&before);
        assert!(!d.shadow_view && !d.ao_view && !d.glow_view && d.lod_info && d.check_probe_sets);
        let asked = d.render();
        assert!(asked.check_probe_sets && !asked.check_light_sets && !asked.shadows && !asked.ambient_occlusion);
    }
    use crate::keybinds::{Action, Input};
    use winit::keyboard::KeyCode;

    #[test]
    fn notecard_view_defaults_to_classic_and_last_choice_survives_restart() {
        use crate::ui::inventory::NotecardView;

        let path = scratch_settings_file();
        for old in ["{}", r#"{"inventory":{"search_library":false}}"#] {
            std::fs::write(&path, old).expect("synthetic old settings");
            assert_eq!(Settings::load_from(&path).inventory.notecard_view, NotecardView::Classic);
        }
        let mut settings = Settings::load_from(&path);
        for view in [NotecardView::Markdown, NotecardView::Classic, NotecardView::Edit] {
            settings.inventory.notecard_view = view;
            settings.save_to(&path);
            settings = Settings::load_from(&path);
            assert_eq!(settings.inventory.notecard_view, view);
            assert!(!settings.inventory.search_library, "other saved preferences survive");
        }
    }

    #[test]
    fn teleport_confirmation_is_on_for_old_settings_and_survives_reload() {
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(old.confirm_teleports);
        let original = Settings {
            confirm_teleports: false,
            ..Settings::default()
        };
        let saved = serde_json::to_vec(&original).expect("serialize synthetic settings");
        let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic settings");
        assert!(!loaded.sanitized().confirm_teleports);
    }

    #[test]
    fn recent_emojis_are_hidden_by_default_and_survive_reload() {
        assert!(!Settings::default().show_recent_emojis, "off by default");
        assert!(!Settings::default().show_recent_emojis_legacy, "off with the Legacy chat style");
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(!old.show_recent_emojis);
        assert!(!old.show_recent_emojis_legacy);
        let original = Settings {
            show_recent_emojis: true,
            ..Settings::default()
        };
        let saved = serde_json::to_vec(&original).expect("serialize synthetic preference");
        let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic preference");
        assert!(loaded.sanitized().show_recent_emojis);
        // a profile that kept the favourites' switch of 0.9.x, removed since
        // (favourites are always there): it loads, the switch is dropped
        let kept: Settings = serde_json::from_str(r#"{"favorite_emojis":true}"#).expect("a profile with the removed switch");
        assert!(!serde_json::to_string(&kept).expect("serialize").contains("favorite_emojis"));
    }

    /// The recent emojis' row is turned by a right click on the emoji
    /// button by default, for a profile saved before the choice too, and
    /// each choice survives a reload.
    #[test]
    fn the_right_click_is_the_default_toggle_of_recent_emojis_and_each_choice_survives_reload() {
        assert_eq!(
            Settings::default().recent_emojis_toggle,
            RecentEmojisToggle::RightClick,
            "the right click by default"
        );
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert_eq!(
            old.recent_emojis_toggle,
            RecentEmojisToggle::RightClick,
            "a profile from before the choice too"
        );
        for toggle in [RecentEmojisToggle::Arrow, RecentEmojisToggle::Off, RecentEmojisToggle::RightClick] {
            let original = Settings {
                recent_emojis_toggle: toggle,
                ..Settings::default()
            };
            let saved = serde_json::to_vec(&original).expect("serialize synthetic preference");
            let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic preference");
            assert_eq!(loaded.sanitized().recent_emojis_toggle, toggle);
        }
    }

    /// The arrow beside the emoji buttons turns the switch of the chat style
    /// in use, as Preferences › Chat shows that one alone.
    #[test]
    fn the_recent_emojis_switch_is_the_one_of_the_chat_style_in_use() {
        let mut settings = Settings::default();
        assert_ne!(settings.chat_style, ChatStyle::Legacy);
        *settings.recent_emojis_switch() = true;
        assert!(settings.show_recent_emojis && !settings.show_recent_emojis_legacy);
        settings.chat_style = ChatStyle::Legacy;
        assert!(!*settings.recent_emojis_switch());
        *settings.recent_emojis_switch() = true;
        settings.show_recent_emojis = false;
        assert!(*settings.recent_emojis_switch(), "the Legacy style keeps its own");
    }

    #[test]
    fn chat_channel_selector_is_hidden_by_default_and_survives_reload() {
        assert!(!Settings::default().show_chat_channel);
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(!old.show_chat_channel);
        for show_chat_channel in [false, true] {
            let original = Settings {
                show_chat_channel,
                ..Settings::default()
            };
            let saved = serde_json::to_vec(&original).expect("serialize synthetic channel preference");
            let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic channel preference");
            assert_eq!(loaded.sanitized().show_chat_channel, show_chat_channel);
        }
    }

    /// The chat bar keeps the keyboard by default, earlier files get it once
    /// (they all wrote the old "off"), a later choice stays.
    #[test]
    fn a_file_on_the_former_deluxe_moves_to_gtao_once() {
        use crate::graphics_presets::{Preset, deluxe_v18};
        let mut old = Settings {
            settings_version: 17,
            ..Settings::default()
        };
        // the Deluxe of then: Legacy occlusion, none of the later effects
        deluxe_v18().write(&mut old);
        old.ao_method = 0;
        let now = old.sanitized();
        // to the Deluxe of then (GTAO at Ultra), then to High once Deluxe
        // became Deluxe (RT) (version 46)
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        assert_eq!((now.ao_method, now.gtao_quality), (1, 2));
        // chosen after the change: kept
        let mut chosen = Settings::default();
        Preset::Deluxe.apply(&mut chosen);
        chosen.ao_method = 0;
        assert_eq!(chosen.sanitized().ao_method, 0);
    }

    #[test]
    fn a_file_on_the_deluxe_of_version_18_takes_the_new_effects_once() {
        use crate::graphics_presets::{Preset, deluxe_v18};
        let mut old = Settings {
            settings_version: 18,
            ..Settings::default()
        };
        deluxe_v18().write(&mut old);
        let now = old.sanitized();
        // through version 19 to the Deluxe of then, then to High (version
        // 46): the contact shadows, the experimental bloom off
        assert!(now.contact_shadows && !now.bloom && !now.screen_indirect_light);
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        // turned off after the change: kept off
        let mut chosen = Settings::default();
        Preset::Deluxe.apply(&mut chosen);
        chosen.contact_shadows = false;
        assert!(!chosen.sanitized().contact_shadows);
    }

    #[test]
    fn a_file_on_the_deluxe_of_version_19_turns_the_experimental_effects_off_once() {
        use crate::graphics_presets::{Preset, deluxe_v19};
        let mut old = Settings {
            settings_version: 19,
            ..Settings::default()
        };
        deluxe_v19().write(&mut old);
        let now = old.sanitized();
        // to the Deluxe of then (the bloom off), then to High (version 46)
        assert!(now.contact_shadows && !now.bloom && !now.screen_indirect_light);
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        // turned on again after the change: kept on
        let mut chosen = Settings::default();
        Preset::Deluxe.apply(&mut chosen);
        chosen.bloom = true;
        chosen.screen_indirect_light = true;
        let kept = chosen.sanitized();
        assert!(kept.bloom && kept.screen_indirect_light);
    }

    #[test]
    fn a_file_on_the_high_of_version_19_moves_to_gtao_medium_once() {
        use crate::graphics_presets::{Preset, high_v19};
        let mut old = Settings {
            settings_version: 19,
            ..Settings::default()
        };
        high_v19().write(&mut old);
        let now = old.sanitized();
        // through version 20 to the High of now
        assert_eq!((now.ao_method, now.gtao_quality), (1, 2));
        assert!(now.contact_shadows);
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        // the Legacy method chosen after the change: kept
        let mut chosen = Settings::default();
        Preset::High.apply(&mut chosen);
        chosen.ao_method = 0;
        assert_eq!(chosen.sanitized().ao_method, 0);
    }

    #[test]
    fn files_on_the_levels_of_version_20_follow_the_levels_of_now_once() {
        use crate::graphics_presets::{Preset, deluxe_v20, high_v20, medium_v20};
        for (former, preset) in [
            (medium_v20(), Preset::Medium),
            (high_v20(), Preset::High),
            // (the Deluxe of then, then High since Deluxe became Deluxe (RT))
            (deluxe_v20(), Preset::High),
        ] {
            let mut old = Settings {
                settings_version: 20,
                ..Settings::default()
            };
            former.write(&mut old);
            assert_eq!(Preset::matching(&old), None, "{preset:?}");
            let now = old.sanitized();
            if cfg!(target_os = "macos") && preset == Preset::Medium {
                // version 36 then takes a Mac on the former default to the
                // Mac MidHigh values
                assert!(crate::graphics_presets::mac_mid_high::matches(&now));
            } else {
                assert_eq!(Preset::matching(&now), Some(preset));
            }
            // customized on that level: kept
            let mut custom = Settings {
                settings_version: 20,
                ..Settings::default()
            };
            former.write(&mut custom);
            custom.max_particles = 1024;
            let before = (custom.ssao, custom.gtao_quality, custom.draw_distance);
            let kept = custom.sanitized();
            assert_eq!((kept.ssao, kept.gtao_quality, kept.draw_distance), before);
        }
    }

    #[test]
    fn earlier_files_go_back_to_the_shadow_maps_once_and_the_former_deluxe_to_high() {
        use crate::graphics_presets::{Preset, deluxe_v45, high_v20};
        let path = scratch_settings_file();
        // a file written before ray tracing holds none: it reads as off, so
        // the earlier levels' migrations still find their level
        let without = |version: u32, level: &dyn Fn(&mut Settings)| {
            let mut s = Settings {
                settings_version: version,
                ..Settings::default()
            };
            level(&mut s);
            let mut file = serde_json::to_value(s).expect("synthetic saved settings");
            file.as_object_mut().expect("settings object").remove("ray_tracing");
            let (s, newer) = Settings::read_document(file, &path, b"{}").expect("readable settings");
            s.finished(newer)
        };
        let now = without(44, &|s| Preset::High.apply(s));
        assert_eq!(now.ray_tracing, RayTracingSettings::OFF);
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        // the former Deluxe moves to High, nothing traced
        let now = without(44, &|s| deluxe_v45().write(s));
        assert_eq!(now.ray_tracing, RayTracingSettings::OFF);
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        let now = without(20, &|s| high_v20().write(s));
        assert_eq!(Preset::matching(&now), Some(Preset::High));
        let now = without(44, &|s| Preset::Low.apply(s));
        assert_eq!(Preset::matching(&now), Some(Preset::Low));
        // a file of version 45, which traced the shadows by default: back to
        // the shadow maps once, its High and its Deluxe both to High
        for level in [Preset::High.values(), deluxe_v45()] {
            let mut old = Settings {
                settings_version: 45,
                ..Settings::default()
            };
            level.write(&mut old);
            old.ray_tracing = RayTracingSettings::SHADOWS;
            let now = old.sanitized();
            assert_eq!(now.ray_tracing, RayTracingSettings::OFF);
            assert_eq!(Preset::matching(&now), Some(Preset::High));
        }
        // chosen after the migration, Deluxe (RT) and ray tracing by hand: kept
        let mut deluxe = Settings::default();
        Preset::Deluxe.apply(&mut deluxe);
        let kept = deluxe.sanitized();
        assert_eq!(kept.ray_tracing, RayTracingSettings::DELUXE);
        assert_eq!(Preset::matching(&kept), Some(Preset::Deluxe));
        let by_hand = Settings {
            ray_tracing: RayTracingSettings::SHADOWS,
            ..Settings::default()
        };
        assert_eq!(by_hand.sanitized().ray_tracing, RayTracingSettings::SHADOWS);
        // nothing traced by default, and the warning of Deluxe (RT) not seen
        let d = Settings::default();
        assert_eq!(d.ray_tracing, RayTracingSettings::OFF);
        assert!(!d.deluxe_rt_warned);
    }

    #[test]
    fn the_traced_shadows_softness_moves_from_the_former_default_once() {
        assert_eq!(
            (Settings::default().rt_sun_softness, Settings::default().rt_lamp_softness),
            (RT_SOFTNESS, RT_SOFTNESS)
        );
        // a file of version 46 still on the former default, 1: the new one
        let old = Settings {
            settings_version: 46,
            rt_sun_softness: 1.0,
            rt_lamp_softness: 1.0,
            ..Settings::default()
        };
        let now = old.sanitized();
        assert_eq!((now.rt_sun_softness, now.rt_lamp_softness), (RT_SOFTNESS, RT_SOFTNESS));
        // a softness chosen by hand stays, the other follows
        let mine = Settings {
            settings_version: 46,
            rt_sun_softness: 0.5,
            rt_lamp_softness: 1.0,
            ..Settings::default()
        };
        let now = mine.sanitized();
        assert_eq!((now.rt_sun_softness, now.rt_lamp_softness), (0.5, RT_SOFTNESS));
        // once migrated, 1 chosen again stays
        let again = Settings {
            rt_sun_softness: 1.0,
            rt_lamp_softness: 1.0,
            ..Settings::default()
        };
        let now = again.sanitized();
        assert_eq!((now.rt_sun_softness, now.rt_lamp_softness), (1.0, 1.0));
    }

    #[test]
    fn chat_bar_keeps_focus_by_default_and_once_for_earlier_files() {
        assert!(Settings::default().sanitized().chat_keep_focus);
        let old = Settings {
            settings_version: 16,
            chat_keep_focus: false,
            ..Settings::default()
        };
        assert!(old.sanitized().chat_keep_focus);
        let chosen = Settings {
            chat_keep_focus: false,
            ..Settings::default()
        };
        assert!(!chosen.sanitized().chat_keep_focus);
    }

    /// The Instant movement goes back to the simulator's once, on every
    /// earlier file; chosen again afterwards, it stays.
    #[test]
    fn instant_movement_goes_back_to_legacy_once() {
        for version in [9, 41] {
            let file = serde_json::json!({ "settings_version": version, "predict_own_motion": true });
            let migrated = serde_json::from_value::<Settings>(file).expect("load settings").sanitized();
            assert!(!migrated.predict_own_motion, "version {version}");
            assert_eq!(migrated.settings_version, SETTINGS_VERSION);
        }
        let chosen = Settings {
            predict_own_motion: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&chosen).expect("save settings");
        let reloaded = serde_json::from_str::<Settings>(&json).expect("reload settings").sanitized();
        assert!(reloaded.predict_own_motion, "a choice made after the update stays");
    }

    /// Aurora's water and the colored sky ambient are turned off once on
    /// every earlier file; chosen again afterwards, they stay.
    #[test]
    fn experimental_rendering_is_turned_off_once() {
        for version in [9, 47] {
            let file = serde_json::json!({
                "settings_version": version,
                "water_effects": { "enabled": true, "bubbles": false },
                "colored_sky_ambient": true,
            });
            let migrated = serde_json::from_value::<Settings>(file).expect("load settings").sanitized();
            assert!(!migrated.water_effects.enabled, "version {version}");
            assert!(!migrated.water_effects.bubbles, "the water's own choices stay");
            assert!(!migrated.colored_sky_ambient, "version {version}");
            assert_eq!(migrated.settings_version, SETTINGS_VERSION);
        }
        let mut chosen = Settings {
            colored_sky_ambient: true,
            ..Settings::default()
        };
        chosen.water_effects.enabled = true;
        let json = serde_json::to_string(&chosen).expect("save settings");
        let reloaded = serde_json::from_str::<Settings>(&json).expect("reload settings").sanitized();
        assert!(reloaded.water_effects.enabled, "a choice made after the update stays");
        assert!(reloaded.colored_sky_ambient, "a choice made after the update stays");
    }

    #[test]
    fn recent_sort_migration_changes_only_the_former_default_and_only_once() {
        use crate::ui::inventory::view::Sort;
        let former = Sort {
            by_date: true,
            folders_by_name: false,
            system_first: true,
            ..Default::default()
        };
        for version in [39, 40] {
            for by_date in [false, true] {
                for folders_by_name in [false, true] {
                    for system_first in [false, true] {
                        let chosen = Sort {
                            by_date,
                            folders_by_name,
                            system_first,
                            ..Default::default()
                        };
                        let mut saved = Settings {
                            settings_version: version,
                            ..Default::default()
                        };
                        saved.inventory.recent_sort = chosen;
                        saved.inventory.sort = chosen;
                        saved.inventory.received_sort = chosen;
                        let json = serde_json::to_string(&saved).expect("save settings");
                        let loaded = serde_json::from_str::<Settings>(&json).expect("load settings").sanitized();
                        let expected = if version < 40 && chosen == former {
                            Sort {
                                system_first: false,
                                ..chosen
                            }
                        } else {
                            chosen
                        };
                        assert_eq!(loaded.inventory.recent_sort, expected, "version {version}, {chosen:?}");
                        assert_eq!(loaded.inventory.sort, chosen, "main sort stays untouched");
                        assert_eq!(loaded.inventory.received_sort, chosen, "Received sort stays untouched");
                        assert_eq!(loaded.settings_version, SETTINGS_VERSION);
                        let json = serde_json::to_string(&loaded).expect("save migrated settings");
                        let reloaded = serde_json::from_str::<Settings>(&json).expect("reload settings").sanitized();
                        assert_eq!(reloaded.inventory.recent_sort, expected, "migration is not repeated");
                    }
                }
            }
        }
    }

    #[test]
    fn recent_sort_missing_from_old_settings_gets_the_new_default() {
        let loaded = serde_json::from_str::<Settings>(r#"{"settings_version":39,"inventory":{}}"#)
            .expect("old settings without Recent sort")
            .sanitized();
        assert_eq!(loaded.inventory.recent_sort, Settings::default().inventory.recent_sort);
        assert!(loaded.inventory.recent_sort.by_date);
        assert!(!loaded.inventory.recent_sort.folders_by_name);
        assert!(!loaded.inventory.recent_sort.system_first);
        assert_eq!(loaded.inventory.sort, Settings::default().inventory.sort);
        assert_eq!(loaded.inventory.received_sort, Settings::default().inventory.received_sort);
    }

    /// A file from before Aurora Weather's switches turns on only the
    /// weather it drew: with "Let regions set the weather" on, none of its
    /// own, so the main switch stays off. A file from since keeps its
    /// switch, whatever an older build wrote back.
    #[test]
    fn weather_from_before_the_switches_stays_off_where_regions_set_it() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        let own_weather = |regions: Option<bool>| {
            let mut weather = serde_json::json!({ "amount": 0.6, "wind_max": 0.3, "aurora": true });
            if let Some(on) = regions {
                weather["region_weather"] = serde_json::json!(on);
            }
            weather
        };
        for version in [0, 41, 42] {
            let regions = read(serde_json::json!({ "settings_version": version, "weather": own_weather(Some(true)) }));
            assert!(!regions.weather.enabled, "version {version}");
            assert!(regions.weather.precipitation_on && regions.weather.wind_on, "version {version}");
            for regions in [None, Some(false)] {
                let mine = read(serde_json::json!({ "settings_version": version, "weather": own_weather(regions) }));
                assert!(mine.weather.enabled, "version {version}, {regions:?}");
            }
        }
        let saved = serde_json::to_value(read(
            serde_json::json!({ "settings_version": 42, "weather": own_weather(Some(true)) }),
        ))
        .expect("serialize");
        assert!(saved["weather"].get("region_weather").is_none());
        // switched on since: an older build's region switch changes nothing
        let mut since = own_weather(Some(true));
        since["enabled"] = serde_json::json!(true);
        let kept = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "weather": since }));
        assert!(kept.weather.enabled && kept.weather.former_region_weather.is_none());
    }

    /// The objects' fade is on by default since version 50: an earlier file
    /// takes it once, one saved since keeps its choice.
    #[test]
    fn the_object_fade_comes_on_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        assert!(Settings::default().sanitized().object_fade);
        for version in [0, 48, 49] {
            let former = read(serde_json::json!({ "settings_version": version, "object_fade": false }));
            assert!(former.object_fade, "version {version}");
        }
        let chosen = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "object_fade": false }));
        assert!(!chosen.object_fade);
    }

    /// The contactless terminal is off by default since version 51: an
    /// earlier file turns it off once, one saved since keeps its choice.
    #[test]
    fn the_contactless_terminal_goes_off_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        assert!(!Settings::default().sanitized().pay_contactless);
        for version in [0, 49, 50] {
            let former = read(serde_json::json!({ "settings_version": version, "pay_contactless": true }));
            assert!(!former.pay_contactless, "version {version}");
        }
        let chosen = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "pay_contactless": true }));
        assert!(chosen.pay_contactless);
    }

    /// The world map's globe is on by default since version 55: an earlier
    /// file, which wrote the former "off", turns it on once; one saved since
    /// keeps its choice.
    #[test]
    fn the_world_map_globe_turns_on_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        assert!(Settings::default().sanitized().maps.world_globe);
        for version in [0, 53, 54] {
            let former = read(serde_json::json!({ "settings_version": version, "maps": { "world_globe": false } }));
            assert!(former.maps.world_globe, "version {version}");
        }
        let chosen = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "maps": { "world_globe": false } }));
        assert!(!chosen.maps.world_globe);
    }

    /// Dense meshes are lightened from a distance by default since version
    /// 57: an earlier file, which wrote the former "off", turns it on once;
    /// one saved since keeps its choice. The repair of poor levels, in the
    /// same group of Preferences, stays off and as it was chosen.
    #[test]
    fn dense_meshes_are_lightened_by_default_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        let default = Settings::default().sanitized();
        assert!(default.lod_lighten && !default.lod_repair);
        for (version, repair) in [(0, false), (55, true), (56, false)] {
            let former = read(serde_json::json!({ "settings_version": version, "lod_lighten": false, "lod_repair": repair }));
            assert!(former.lod_lighten, "version {version}");
            assert_eq!(former.lod_repair, repair, "version {version}");
        }
        let chosen = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "lod_lighten": false }));
        assert!(!chosen.lod_lighten);
    }

    /// Show / hide HUDs has a second default key since version 58: an
    /// earlier file gets it once, and clearing it since stays.
    #[test]
    fn the_second_huds_key_comes_once() {
        use crate::keybinds::Action::ShowHuds;
        let default = Settings::default();
        let keys = default.keybinds.get(ShowHuds);
        assert!(keys.iter().all(Option::is_some));
        for (version, expected) in [(56, keys.clone()), (57, keys.clone()), (SETTINGS_VERSION, [keys[0].clone(), None])] {
            let mut file = Settings {
                settings_version: version,
                ..Settings::default()
            };
            file.keybinds.set(ShowHuds, 1, None);
            assert_eq!(file.sanitized().keybinds.get(ShowHuds), expected, "version {version}");
        }
    }

    /// Quick Find's first default key, Ctrl+Shift+P, is in every beta file
    /// before version 63: it moves once to Ctrl+Shift+Space, and only when the
    /// user never chose otherwise. Set back to it since, it stays.
    #[test]
    fn the_quick_find_key_moves_once_and_only_from_its_former_default() {
        use crate::keybinds::{Action, Input, letter};
        use winit::keyboard::KeyCode;
        let key = |code: KeyCode, shift: bool| {
            Some(crate::keybinds::Binding {
                input: Input::key(code),
                ctrl: true,
                shift,
                alt: false,
            })
        };
        let (former, new) = (key(letter(KeyCode::KeyP), true), key(KeyCode::Space, true));
        let own = key(KeyCode::F8, false);
        assert_eq!(Settings::default().keybinds.get(Action::CommandSearch), [new.clone(), None]);
        let read = |version: u32, keys: [&Option<crate::keybinds::Binding>; 2], taken: bool| {
            let mut file = Settings {
                settings_version: version,
                ..Settings::default()
            };
            for (slot, key) in keys.into_iter().enumerate() {
                file.keybinds.set(Action::CommandSearch, slot, key.clone());
            }
            if taken {
                file.keybinds.set(Action::Performance, 0, new.clone());
            }
            let file = serde_json::to_value(file.to_saved_holding(None)).expect("settings");
            let read: Settings = serde_json::from_value(file).expect("readable settings");
            read.sanitized().keybinds.get(Action::CommandSearch)
        };
        for version in [59, 60, 62] {
            assert_eq!(read(version, [&former, &None], false), [new.clone(), None], "version {version}");
            assert_eq!(
                read(version, [&former, &own], false),
                [new.clone(), own.clone()],
                "the second key stays"
            );
            assert_eq!(read(version, [&own, &None], false), [own.clone(), None], "the user's own key");
            assert_eq!(read(version, [&None, &None], false), [None, None], "cleared");
            assert_eq!(
                read(version, [&former, &None], true),
                [former.clone(), None],
                "the new key is another action's"
            );
        }
        assert_eq!(
            read(SETTINGS_VERSION, [&former, &None], false),
            [former.clone(), None],
            "set back since"
        );
    }

    /// Command Search came with version 59, after the second key of Show /
    /// hide HUDs (58): a file a version 58 build saved is an older one here,
    /// not a newer one to keep as it is, so it takes Command Search's
    /// defaults, and version 58's own migration does not run again.
    #[test]
    fn a_shortcut_change_in_an_earlier_aurora_keeps_the_command_search_key() {
        use crate::keybinds::{Action, Input};
        let mut settings = Settings::default();
        let chosen = crate::keybinds::Binding {
            input: Input::key(winit::keyboard::KeyCode::F8),
            ctrl: false,
            shift: false,
            alt: false,
        };
        settings.keybinds.set(Action::CommandSearch, 0, Some(chosen.clone()));
        let mut file = serde_json::to_value(settings.to_saved_holding(None)).unwrap();
        // that build rewrites the shortcut table without the action it does
        // not know, and keeps the values it does not know
        let table = file["keybinds"]["map"].as_array_mut().unwrap();
        let before = table.len();
        table.retain(|entry| entry[0] != "CommandSearch");
        assert_eq!(table.len(), before - 1);
        let read: Settings = serde_json::from_value(file).unwrap();
        assert_eq!(read.sanitized().keybinds.get(Action::CommandSearch)[0], Some(chosen));
    }

    #[test]
    fn a_file_saved_at_version_58_takes_command_search_as_older() {
        // main's second Show / hide HUDs key is version 58: back at 58, a
        // version 58 build would read this file as its own and drop the
        // palette's values on save
        const _: () = assert!(SETTINGS_VERSION > 58);
        // 61 is the last without `command_search_usage`
        const _: () = assert!(SETTINGS_VERSION > 61);
        use crate::keybinds::Action::ShowHuds;
        let mut saved = Settings {
            settings_version: 58,
            ..Settings::default()
        };
        saved.keybinds.set(ShowHuds, 1, None);
        let mut file = serde_json::to_value(&saved).expect("synthetic settings");
        let fields = file.as_object_mut().expect("settings object");
        for key in ["command_search", "command_search_opacity", "command_search_opacity_override"] {
            assert!(fields.remove(key).is_some(), "{key}");
        }
        let (s, newer) = Settings::read_document(file, Path::new("settings.json"), b"{}").expect("readable settings");
        assert!(newer.is_none(), "a version 58 file is older here");
        let s = s.sanitized();
        assert!(s.command_search);
        assert!(!s.command_search_opacity_override);
        assert_eq!(s.command_search_opacity, crate::ui::surface_opacity::COMMAND_SEARCH);
        assert!(s.keybinds.get(ShowHuds)[1].is_none(), "the cleared second key stays");
        assert_eq!(s.settings_version, SETTINGS_VERSION);
    }

    /// The bandwidth is the Second Life viewer's 3,000 by default since
    /// version 53 (#3249): an earlier file still on the former 4,000 takes
    /// it once; another value stays, as does 4,000 picked again since.
    #[test]
    fn the_former_default_bandwidth_goes_back_to_3000_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        assert_eq!(Settings::default().sanitized().bandwidth_kbps, 3000);
        for version in [0, 51, 52] {
            let former = read(serde_json::json!({ "settings_version": version, "bandwidth_kbps": 4000 }));
            assert_eq!(former.bandwidth_kbps, 3000, "version {version}");
            let own = read(serde_json::json!({ "settings_version": version, "bandwidth_kbps": 1500 }));
            assert_eq!(own.bandwidth_kbps, 1500, "version {version}");
        }
        let again = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "bandwidth_kbps": 4000 }));
        assert_eq!(again.bandwidth_kbps, 4000);
    }

    /// Friends are gold on the maps since version 52: an earlier file that
    /// kept the former indigo takes the new default once; a colour chosen in
    /// the preferences stays, as does the indigo picked again since.
    #[test]
    fn the_friends_map_colour_turns_gold_once() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        let (indigo, gold, chosen) = (hex(0x818CF8), hex(0xFBBF24), hex(0x00C7C7));
        assert_eq!(Settings::default().sanitized().colors.map_friend, gold);
        for version in [0, 50, 51] {
            let former = read(serde_json::json!({ "settings_version": version, "colors": { "map_friend": indigo } }));
            assert_eq!(former.colors.map_friend, gold, "version {version}");
            let own = read(serde_json::json!({ "settings_version": version, "colors": { "map_friend": chosen } }));
            assert_eq!(own.colors.map_friend, chosen, "version {version}");
        }
        let again = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "colors": { "map_friend": indigo } }));
        assert_eq!(again.colors.map_friend, indigo);
    }

    /// The Lines style's plain text messages are on for a new install since
    /// version 61 (#6086): an earlier file with the Lines style keeps its
    /// header strips, one with another style takes the new default, and a
    /// choice saved since stays.
    #[test]
    fn plain_text_messages_are_on_for_new_installs_only() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        assert!(Settings::default().sanitized().conversation_options.plain_text);
        for version in [0, 50, 53, 55, 56, 57, 58, 59, 60] {
            let lines = read(serde_json::json!({ "settings_version": version, "chat_style": "Legacy" }));
            assert!(!lines.conversation_options.plain_text, "Lines, version {version}");
            let saved = read(serde_json::json!({
                "settings_version": version,
                "chat_style": "Legacy",
                "conversation_options": { "plain_text": true },
            }));
            assert!(!saved.conversation_options.plain_text, "Lines with the key, version {version}");
            let other = read(serde_json::json!({ "settings_version": version, "chat_style": "Aurora" }));
            assert!(other.conversation_options.plain_text, "Aurora, version {version}");
        }
        for chosen in [false, true] {
            let current = read(serde_json::json!({
                "settings_version": SETTINGS_VERSION,
                "chat_style": "Legacy",
                "conversation_options": { "plain_text": chosen },
            }));
            assert_eq!(current.conversation_options.plain_text, chosen);
        }
        assert_eq!(
            read(serde_json::json!({ "settings_version": 60 })).settings_version,
            SETTINGS_VERSION
        );
    }

    /// The one interface scale became two (version 49): the bars start at
    /// the scale the file had, so nothing moves; a bar scale saved since is
    /// kept, and neither leaves the Preferences' range.
    #[test]
    fn bar_scale_starts_at_the_former_interface_scale() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        let fresh = Settings::default().sanitized();
        assert_eq!((fresh.ui_scale, fresh.bar_scale), (1.0, 1.0));
        for version in [0, 40, 48] {
            let former = read(serde_json::json!({ "settings_version": version, "ui_scale": 1.4 }));
            assert_eq!((former.ui_scale, former.bar_scale), (1.4, 1.4), "version {version}");
            assert_eq!(former.settings_version, SETTINGS_VERSION);
        }
        let chosen = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "ui_scale": 1.4, "bar_scale": 0.9 }));
        assert_eq!((chosen.ui_scale, chosen.bar_scale), (1.4, 0.9));
        let wild = read(serde_json::json!({ "settings_version": SETTINGS_VERSION, "ui_scale": 9.0, "bar_scale": 0.1 }));
        assert_eq!((wild.ui_scale, wild.bar_scale), (2.0, 0.75));
        let mut lost = Settings {
            ui_scale: f32::NAN,
            bar_scale: f32::NAN,
            ..Settings::default()
        };
        lost = lost.sanitized();
        assert_eq!((lost.ui_scale, lost.bar_scale), (1.0, 1.0));
    }

    /// The window drag options: a file keeps its edge stops, and a drag past
    /// the edge sends a window outside only once the user turns it on (off
    /// by default, as Firestorm keeps a floater inside). Every file written
    /// before version 54 held the former default "on", so it goes off once;
    /// turned on since, it stays.
    #[test]
    fn window_drag_options_defaults_and_saved_choices() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        let stops = |s: &Settings| (s.windows_stop_left, s.windows_stop_right, s.windows_stop_bottom);
        assert!(!Settings::default().windows_tear_off);
        let all = serde_json::json!({
            "settings_version": 49,
            "windows_stop_left": true,
            "windows_stop_right": true,
            "windows_stop_bottom": true,
        });
        let kept = read(all);
        assert_eq!(stops(&kept), (true, true, true));
        assert!(!kept.windows_tear_off);
        let one = serde_json::json!({ "settings_version": 49, "windows_stop_right": true });
        let one = read(one);
        assert_eq!(stops(&one), (false, true, false));
        // a file without the field (never rewritten since the switch came)
        // takes the new default
        assert!(!one.windows_tear_off);
        let off = serde_json::json!({ "settings_version": 49, "windows_tear_off": false });
        assert!(!read(off).windows_tear_off);
        for version in [49, 53] {
            let former = serde_json::json!({ "settings_version": version, "windows_tear_off": true });
            let former = read(former);
            assert!(!former.windows_tear_off, "version {version}: the former default goes off once");
            assert_eq!(former.settings_version, SETTINGS_VERSION);
        }
        let chosen = serde_json::json!({ "settings_version": SETTINGS_VERSION, "windows_tear_off": true });
        assert!(read(chosen).windows_tear_off, "a choice made since stays");
        let chosen = Settings {
            windows_tear_off: true,
            ..Settings::default()
        };
        let json = serde_json::to_string(&chosen).expect("save settings");
        let reloaded = serde_json::from_str::<Settings>(&json).expect("reload settings").sanitized();
        assert!(reloaded.windows_tear_off, "a choice made since stays after a save and reload");
    }

    /// "Hide the chat bar when not in use" became the "Chat bar" choice
    /// (#2696): on is "Shown when typing", anything else "Always shown",
    /// once for earlier files; a choice made since stays.
    #[test]
    fn chat_bar_is_always_shown_by_default_and_once_for_earlier_files() {
        assert_eq!(Settings::default().sanitized().chat_bar, ChatBar::Always);
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        for version in [0, 16, 33, 34, 35, 36, 37, 38, 39, 40] {
            let on = read(serde_json::json!({ "settings_version": version, "autohide_chat_bar": true }));
            assert_eq!(on.chat_bar, ChatBar::WhenTyping, "version {version}");
            assert_eq!(on.settings_version, SETTINGS_VERSION);
            let off = read(serde_json::json!({ "settings_version": version, "autohide_chat_bar": false }));
            assert_eq!(off.chat_bar, ChatBar::Always, "version {version}");
            let absent = read(serde_json::json!({ "settings_version": version }));
            assert_eq!(absent.chat_bar, ChatBar::Always, "version {version}");
        }
        // Version 40 from the three-mode viewer already stored each choice.
        for mode in [ChatBar::Always, ChatBar::WhenTyping, ChatBar::ConversationsOnly] {
            let file = serde_json::json!({ "settings_version": 40, "chat_bar": mode });
            let migrated = read(file);
            assert_eq!(migrated.chat_bar, mode);
            assert_eq!(migrated.settings_version, SETTINGS_VERSION);
            assert_eq!(read(serde_json::to_value(migrated).expect("save settings")).chat_bar, mode);
        }
        // saved: the choice, without the former switch
        let saved =
            serde_json::to_value(read(serde_json::json!({ "settings_version": 33, "autohide_chat_bar": true }))).expect("serialize");
        assert_eq!(saved["chat_bar"], serde_json::json!("WhenTyping"));
        assert!(saved.get("autohide_chat_bar").is_none());
        // chosen since: kept, even with the switch an older build wrote back
        for autohide in [None, Some(false), Some(true)] {
            let mut file = serde_json::json!({ "settings_version": SETTINGS_VERSION, "chat_bar": "ConversationsOnly" });
            if let Some(on) = autohide {
                file["autohide_chat_bar"] = serde_json::json!(on);
            }
            assert_eq!(read(file).chat_bar, ChatBar::ConversationsOnly, "{autohide:?}");
        }
        let again = Settings {
            chat_bar: ChatBar::Always,
            ..Settings::default()
        };
        assert_eq!(again.sanitized().chat_bar, ChatBar::Always);
    }

    /// ArrowKeysAlwaysMove is off in the Legacy Viewer: the arrows move the
    /// chat bar's cursor. Earlier files all held Aurora's former "on".
    #[test]
    fn arrow_keys_edit_the_chat_bar_by_default_and_once_for_earlier_files() {
        assert!(!Settings::default().sanitized().arrow_keys_always_move);
        let old = Settings {
            settings_version: 21,
            arrow_keys_always_move: true,
            ..Settings::default()
        };
        assert!(!old.sanitized().arrow_keys_always_move);
        let chosen = Settings {
            arrow_keys_always_move: true,
            ..Settings::default()
        };
        assert!(chosen.sanitized().arrow_keys_always_move);
    }

    /// ACES and a mix of 0.7 are the defaults, like RenderTonemapType and
    /// RenderTonemapMix; earlier files all held Khronos PBR Neutral, a later
    /// choice of it stays.
    #[test]
    fn aces_is_the_default_tone_mapper_and_once_for_earlier_files() {
        let s = Settings::default().sanitized();
        assert_eq!((s.tonemapper, s.tonemap_mix), (1, 0.7));
        let old = Settings {
            settings_version: 24,
            tonemapper: 0,
            ..Settings::default()
        };
        assert_eq!(old.sanitized().tonemapper, 1);
        let chosen = Settings {
            tonemapper: 0,
            tonemap_mix: f32::NAN,
            ..Settings::default()
        };
        let chosen = chosen.sanitized();
        assert_eq!((chosen.tonemapper, chosen.tonemap_mix), (0, 0.7));
    }

    /// Performance does not open with the session: off by default, off
    /// once for earlier files (they held the window's state at exit), on
    /// when Preferences ask for it.
    #[test]
    fn performance_waits_for_the_frame_rate_click() {
        assert!(!Settings::default().sanitized().show_perf);
        let old = Settings {
            settings_version: 25,
            show_perf: true,
            ..Settings::default()
        };
        assert!(!old.sanitized().show_perf);
        let chosen = Settings {
            show_perf: true,
            ..Settings::default()
        };
        assert!(chosen.sanitized().show_perf);
    }

    /// Pictures on hover used to show only inside the text tooltips (#3008).
    #[test]
    fn inventory_hover_pictures_keep_what_earlier_files_showed() {
        let fresh = Settings::default().sanitized().inventory;
        assert!(!fresh.show_hover_tooltips && !fresh.thumbnail_tooltips, "both off by default");
        // (tooltips, pictures) in an earlier file → pictures afterwards: the
        // pictures only showed inside the tooltips
        for (tips, pictures, kept) in [(false, true, false), (true, true, true), (true, false, false)] {
            let mut old = Settings {
                settings_version: 34,
                ..Settings::default()
            };
            old.inventory.show_hover_tooltips = tips;
            old.inventory.thumbnail_tooltips = pictures;
            let migrated = old.sanitized();
            assert_eq!(migrated.inventory.show_hover_tooltips, tips);
            assert_eq!(migrated.inventory.thumbnail_tooltips, kept, "tips {tips}, pictures {pictures}");
        }
        // a later choice of pictures alone stays
        let mut chosen = Settings::default();
        chosen.inventory.thumbnail_tooltips = true;
        let chosen = chosen.sanitized();
        assert!(chosen.inventory.thumbnail_tooltips);
        assert!(chosen.sanitized().inventory.thumbnail_tooltips, "migrated only once");
    }

    /// The head turns toward the cursor's side by default; earlier files all
    /// held the former default, the point under the cursor, and move once;
    /// a later choice of the point stays.
    #[test]
    fn gaze_follows_the_cursor_side_by_default_and_once_for_earlier_files() {
        use crate::world::lookat::Aim;
        assert_eq!(Settings::default().sanitized().lookat.aim, Aim::Direction);
        let mut old = Settings {
            settings_version: 31,
            ..Settings::default()
        };
        old.lookat.aim = Aim::Point;
        assert_eq!(old.sanitized().lookat.aim, Aim::Direction);
        let mut chosen = Settings::default();
        chosen.lookat.aim = Aim::Point;
        let chosen = chosen.sanitized();
        assert_eq!(chosen.lookat.aim, Aim::Point);
        assert_eq!(chosen.sanitized().lookat.aim, Aim::Point, "migrated only once");
    }

    /// The rez effect is the default; earlier files all held the former
    /// grey default, a later choice of grey stays.
    #[test]
    fn rez_effect_is_the_default_and_once_for_earlier_files() {
        assert!(!Settings::default().sanitized().classic_rez_effect);
        let old = Settings {
            settings_version: 22,
            classic_rez_effect: true,
            ..Settings::default()
        };
        assert!(!old.sanitized().classic_rez_effect);
        let chosen = Settings {
            classic_rez_effect: true,
            ..Settings::default()
        };
        assert!(chosen.sanitized().classic_rez_effect);
    }

    #[test]
    fn contacts_tab_is_shown_by_default_and_survives_reload() {
        assert!(Settings::default().show_contacts_tab);
        // the earlier files all wrote "hidden": shown once, then kept
        let old: Settings =
            serde_json::from_str(r#"{"settings_version": 14, "show_contacts_tab": false}"#).expect("synthetic old settings");
        assert!(old.sanitized().show_contacts_tab);
        for show_contacts_tab in [false, true] {
            let original = Settings {
                show_contacts_tab,
                ..Settings::default()
            };
            let saved = serde_json::to_vec(&original).expect("serialize synthetic contacts preference");
            let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic contacts preference");
            assert_eq!(loaded.sanitized().show_contacts_tab, show_contacts_tab);
        }
    }

    #[test]
    fn context_menu_style_defaults_to_list_and_survives_reload() {
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert!(!old.use_pie_menu);
        for use_pie_menu in [false, true] {
            let original = Settings {
                use_pie_menu,
                ..Settings::default()
            };
            let saved = serde_json::to_vec(&original).expect("serialize synthetic menu settings");
            let loaded: Settings = serde_json::from_slice(&saved).expect("reload synthetic menu settings");
            assert_eq!(loaded.sanitized().use_pie_menu, use_pie_menu);
        }
    }

    #[test]
    fn old_settings_follow_the_os_and_saved_language_and_privacy_survive() {
        let old: Settings = serde_json::from_str("{}").expect("synthetic old settings");
        assert_eq!(old.language, "default");
        assert!(old.language_is_public);
        for language in ["default", "en", "fr", "pt-BR"] {
            for public in [false, true] {
                let original = Settings {
                    language: language.into(),
                    language_is_public: public,
                    ..Settings::default()
                };
                let bytes = serde_json::to_vec(&original).expect("serialize synthetic language settings");
                let saved: Settings = serde_json::from_slice(&bytes).expect("read synthetic language settings");
                let saved = saved.sanitized();
                assert_eq!(saved.language, language);
                assert_eq!(saved.language_is_public, public);
            }
        }
    }

    #[test]
    fn fps_defaults_and_saved_preferences() {
        let defaults = Settings::default().sanitized();
        assert!(defaults.fps_cap);
        assert_eq!(defaults.fps_limit, 60);
        let missing: Settings = serde_json::from_str("{}").expect("synthetic settings without FPS preferences");
        let missing = missing.sanitized();
        assert!(missing.fps_cap);
        assert_eq!(missing.fps_limit, 60);
        for enabled in [false, true] {
            for limit in [30, 60, 120, 144, 500] {
                let original = Settings {
                    fps_cap: enabled,
                    fps_limit: limit,
                    background_fps_limit: 120,
                    ..Settings::default()
                };
                let bytes = serde_json::to_vec(&original).expect("serialize synthetic settings");
                let saved: Settings = serde_json::from_slice(&bytes).expect("read synthetic settings");
                let saved = saved.sanitized();
                assert_eq!(saved.fps_cap, enabled);
                assert_eq!(saved.fps_limit, limit);
                assert_eq!(saved.background_fps_limit, 120);
            }
        }
    }

    #[test]
    fn legacy_hud_key_migrates_to_ctrl_or_keeps_the_custom_choice() {
        let old: Settings = serde_json::from_str("{}").expect("old synthetic settings");
        assert_eq!(
            old.sanitized().keybinds.get(Action::HudDrag),
            Settings::default().keybinds.get(Action::HudDrag)
        );
        for key in [
            crate::keybinds::HoldKey::Alt,
            crate::keybinds::HoldKey::Ctrl,
            crate::keybinds::HoldKey::Shift,
            crate::keybinds::HoldKey::Key("KeyB".into()),
        ] {
            for table_present in [false, true] {
                let mut json = serde_json::json!({ "hud_drag_key": key });
                if table_present {
                    json["keybinds"] = serde_json::to_value(legacy_keybindings()).expect("old shortcut table");
                }
                let loaded: Settings = serde_json::from_value(json).expect("synthetic old settings");
                let loaded = loaded.sanitized();
                let migrated = if key == crate::keybinds::HoldKey::Alt {
                    crate::keybinds::HoldKey::Ctrl
                } else {
                    key.clone()
                };
                assert_eq!(loaded.keybinds.get(Action::HudDrag), [Some(migrated.into_binding()), None]);
                let json = serde_json::to_value(&loaded).expect("migrated settings");
                assert!(json.get("hud_drag_key").is_none());
                let reloaded: Settings = serde_json::from_value(json).expect("reload migrated settings");
                assert_eq!(reloaded.sanitized().keybinds, loaded.keybinds);
            }
        }
    }

    #[test]
    fn old_default_hud_binding_changes_once_and_custom_slots_are_preserved() {
        use crate::keybinds::HoldKey;
        let alt = Some(HoldKey::Alt.into_binding());
        let ctrl = Some(HoldKey::Ctrl.into_binding());
        let key = Some(HoldKey::Key("KeyB".into()).into_binding());
        for slots in [
            [alt.clone(), None],
            [None, None],
            [key.clone(), ctrl.clone()],
            [alt.clone(), key.clone()],
            [ctrl.clone(), alt.clone()],
        ] {
            let expected = if slots == [alt.clone(), None] {
                [ctrl.clone(), None]
            } else {
                slots.clone()
            };
            for version in [9, SETTINGS_VERSION] {
                let mut settings = Settings {
                    settings_version: version,
                    ..Settings::default()
                };
                for (slot, binding) in slots.iter().enumerate() {
                    settings.keybinds.set(Action::HudDrag, slot, binding.clone());
                }
                let json = serde_json::to_vec(&settings).expect("synthetic saved settings");
                let loaded: Settings = serde_json::from_slice(&json).expect("read synthetic settings");
                let loaded = loaded.sanitized();
                assert_eq!(
                    loaded.keybinds.get(Action::HudDrag),
                    if version < 10 { expected.clone() } else { slots.clone() }
                );
                assert_eq!(loaded.settings_version, SETTINGS_VERSION);
                assert_eq!(loaded.clone().sanitized().keybinds, loaded.keybinds);
            }
        }
    }

    #[test]
    fn hud_primary_secondary_and_cleared_slots_survive_stale_legacy_settings() {
        use crate::keybinds::{Binding, Mods};
        for slots in [
            [
                Some(Binding::captured(Input::key(KeyCode::KeyB), Mods::default())),
                Some(Binding::captured(Input::key(KeyCode::ControlRight), Mods::default())),
            ],
            [None, None],
        ] {
            let mut settings = Settings::default();
            for (slot, binding) in slots.iter().enumerate() {
                settings.keybinds.set(Action::HudDrag, slot, binding.clone());
            }
            let mut json = serde_json::to_value(&settings).expect("new settings");
            json["hud_drag_key"] = serde_json::json!("Alt");
            let loaded: Settings = serde_json::from_value(json).expect("settings with a stale key");
            assert_eq!(loaded.sanitized().keybinds.get(Action::HudDrag), slots);
        }
    }

    /// A first launch opens the viewer window maximized; afterwards the
    /// window is what the user left.
    #[test]
    fn the_first_launch_window_is_maximized() {
        let state = |json: &str| {
            let file: serde_json::Value = serde_json::from_str(json).expect("synthetic settings");
            let (maximized, size) = saved_window_state(&file);
            (
                window_starts_maximized(maximized, size, false),
                window_starts_maximized(maximized, size, true),
            )
        };
        // no settings file (nothing read), a blank one, one without a word of the window
        assert!(window_starts_maximized(None, false, false));
        assert_eq!(state("{}"), (true, false));
        assert_eq!(state(r#"{"language":"fr","show_chat":true}"#), (true, false));
        // the state saved at exit
        assert_eq!(
            state(r#"{"window_width":1600,"window_height":900,"window_maximized":false}"#),
            (false, false)
        );
        assert_eq!(
            state(r#"{"window_width":1600,"window_height":900,"window_maximized":true}"#),
            (true, false)
        );
        // a size alone: forced by a script or a test
        assert_eq!(state(r#"{"window_width":1280,"window_height":720}"#), (false, false));
        // what a session writes always says both: a restored window stays restored
        let mut left = Settings::default();
        assert!(!left.window_maximized, "the default is the saved state of a restored window");
        left.window_width = 1280;
        let json = serde_json::to_string(&left).expect("serialize synthetic settings");
        assert_eq!(state(&json), (false, false));
        left.window_maximized = true;
        let json = serde_json::to_string(&left).expect("serialize synthetic settings");
        assert_eq!(state(&json), (true, false));
    }

    #[test]
    fn borderless_fullscreen_defaults_off_and_round_trips() {
        let defaults = Settings::default();
        assert!(!defaults.window_fullscreen);

        let path = scratch_settings_file();
        let settings = Settings {
            window_fullscreen: true,
            ..defaults
        };
        settings.save_to(&path);
        let loaded = Settings::load_from(&path);

        assert!(loaded.window_fullscreen);
        let _ = std::fs::remove_dir_all(path.parent().expect("settings directory"));
    }

    #[test]
    fn a_new_profile_starts_with_smaa_and_a_saved_choice_is_kept() {
        use aurora_render::AntiAliasing;
        let fresh: Settings = serde_json::from_str("{}").expect("synthetic empty settings");
        assert_eq!(fresh.sanitized().render_settings().aa, AntiAliasing::Smaa);
        let saved: Settings = serde_json::from_str(r#"{"antialiasing":3}"#).expect("synthetic saved settings");
        assert_eq!(saved.sanitized().render_settings().aa, AntiAliasing::Msaa(4));
    }

    #[test]
    fn first_launch_movement_defaults_survive_saving_and_loading() {
        let fresh = Settings::default().sanitized();
        let bytes = serde_json::to_vec(&fresh).expect("serialize synthetic settings");
        let saved: Settings = serde_json::from_slice(&bytes).expect("read synthetic settings");
        assert_eq!(saved.sanitized().keybinds, fresh.keybinds);
        for action in [Action::Forward, Action::Back, Action::Left, Action::Right] {
            assert!(fresh.keybinds.get(action)[1].is_some());
        }
    }

    #[test]
    fn existing_settings_do_not_gain_or_replace_movement_bindings() {
        let mut existing = Settings::default();
        for action in [Action::Forward, Action::Back, Action::Left, Action::Right] {
            existing.keybinds.set(action, 1, None);
        }
        existing.keybinds.set(
            Action::Forward,
            1,
            Some(crate::keybinds::Binding {
                input: Input::key(KeyCode::KeyT),
                ctrl: false,
                shift: false,
                alt: false,
            }),
        );
        let bytes = serde_json::to_vec(&existing).expect("serialize synthetic settings");
        let saved: Settings = serde_json::from_slice(&bytes).expect("read synthetic settings");
        assert_eq!(saved.sanitized().keybinds, existing.keybinds);
    }

    /// A file older than version 53 had its letters placed for the first
    /// layout of a Wayland keymap: they follow the first reported layout,
    /// once (`KeyBindings::follow_layout_change`); a newer file waits for none.
    #[test]
    fn older_files_follow_the_reported_keyboard_layout_once() {
        for (version, follows) in [
            (12, true),
            (31, true),
            (33, true),
            (37, true),
            (38, true),
            (39, true),
            (40, true),
            (41, true),
            (42, true),
            (43, true),
            (44, true),
            (45, true),
            (46, true),
            (47, true),
            (48, true),
            (49, true),
            (50, true),
            (51, true),
            (52, true),
            (SETTINGS_VERSION, false),
        ] {
            let file = Settings {
                settings_version: version,
                ..Settings::default()
            };
            let loaded = file.sanitized();
            assert_eq!(loaded.defaults_follow_reported_layout, follows, "version {version}");
            assert_eq!(loaded.settings_version, SETTINGS_VERSION);
        }
        let path = scratch_settings_file();
        let fresh = Settings::load_from(&path);
        assert!(fresh.defaults_follow_reported_layout);
        fresh.save_to(&path);
        let mut reopened = Settings::load_from(&path);
        assert!(
            reopened.defaults_follow_reported_layout,
            "a save before focus preserves pending defaults"
        );
        reopened.defaults_follow_reported_layout = false;
        reopened.save_to(&path);
        assert!(!Settings::load_from(&path).defaults_follow_reported_layout);
        assert!(
            read_back(&path).get("defaults_follow_reported_layout").is_none(),
            "only pending work is stored"
        );
    }

    /// The move of the letter shortcuts to the layout's letters runs once
    /// (`KeyBindings::follow_layout_letters`, tested per layout there): a
    /// key chosen afterwards, even the former QWERTY place, is kept.
    #[test]
    fn letter_shortcuts_follow_the_layout_once_and_keep_choices() {
        let plain = |code| {
            Some(crate::keybinds::Binding {
                input: Input::key(code),
                ctrl: false,
                shift: false,
                alt: false,
            })
        };
        for version in [11, SETTINGS_VERSION] {
            let mut file = Settings {
                settings_version: version,
                ..Settings::default()
            };
            file.keybinds.set(Action::Mouselook, 0, plain(KeyCode::KeyK));
            file.keybinds.set(Action::Mouselook, 1, None);
            let loaded = file.sanitized();
            assert_eq!(loaded.keybinds.get(Action::Mouselook), [plain(KeyCode::KeyK), None]);
            assert_eq!(loaded.settings_version, SETTINGS_VERSION);
        }
        let mut chosen = Settings::default();
        chosen.keybinds.set(Action::Mouselook, 0, plain(KeyCode::KeyM));
        assert_eq!(chosen.sanitized().keybinds.get(Action::Mouselook)[0], plain(KeyCode::KeyM));
    }

    /// The bubbles every earlier file wrote (they were the default) become
    /// Aurora's workspace once; Firestorm's lines, a choice, stay; from now
    /// on the bubbles chosen again are kept.
    #[test]
    fn saved_bubbles_move_to_the_aurora_workspace_once() {
        assert_eq!(Settings::default().chat_style, ChatStyle::Aurora);
        for (before, after) in [(ChatStyle::Bubbles, ChatStyle::Aurora), (ChatStyle::Legacy, ChatStyle::Legacy)] {
            let old = Settings {
                settings_version: 12,
                chat_style: before,
                ..Settings::default()
            };
            assert_eq!(old.sanitized().chat_style, after, "{before:?}");
        }
        for style in [ChatStyle::Bubbles, ChatStyle::Compact, ChatStyle::Legacy] {
            let chosen = Settings {
                chat_style: style,
                ..Settings::default()
            };
            assert_eq!(chosen.sanitized().chat_style, style);
        }
    }

    /// The camera's limits are on by default, as in the Legacy Viewer, and
    /// go back on once in every earlier file (version 14 had turned them
    /// off everywhere), with the login notice when something changed;
    /// turned off again afterwards, they stay off and nothing is said.
    #[test]
    fn camera_limits_are_on_by_default_and_once_for_earlier_files() {
        let fresh = Settings::default().sanitized();
        assert!(!fresh.camera.disable_constraints && !fresh.camera.ignore_sim_constraints);
        assert!(!fresh.camera_limits_restored, "a new profile has nothing to be told");
        for version in [13, 14, 31, 32] {
            let mut old = Settings {
                settings_version: version,
                ..Settings::default()
            };
            old.camera.disable_constraints = true;
            old.camera.ignore_sim_constraints = true;
            let s = old.sanitized();
            assert!(
                !s.camera.disable_constraints && !s.camera.ignore_sim_constraints,
                "version {version}"
            );
            assert!(s.camera_limits_restored, "version {version}");
            assert_eq!(s.settings_version, SETTINGS_VERSION);
        }
        // only one of the two was still off: both on, and the notice
        let mut one = Settings {
            settings_version: 32,
            ..Settings::default()
        };
        one.camera.ignore_sim_constraints = true;
        let s = one.sanitized();
        assert!(!s.camera.ignore_sim_constraints && s.camera_limits_restored);
        // a file of version 32 already on the limits: no notice
        let kept = Settings {
            settings_version: 32,
            ..Settings::default()
        };
        assert!(!kept.sanitized().camera_limits_restored);
        // turned off again after the migration: kept, no notice
        let mut chosen = Settings::default();
        chosen.camera.disable_constraints = true;
        chosen.camera.ignore_sim_constraints = true;
        let s = chosen.sanitized();
        assert!(s.camera.disable_constraints && s.camera.ignore_sim_constraints);
        assert!(!s.camera_limits_restored);
    }

    /// Inter reaches the earlier files once (they all wrote Noto Sans, and
    /// those before version 3 Inter); chosen again afterwards, Noto Sans
    /// stays, and so does any other font.
    #[test]
    fn inter_is_the_default_font_and_once_for_earlier_files() {
        assert_eq!(Settings::default().sanitized().font, "Inter");
        for (version, font, now) in [
            (15, "Noto Sans", "Inter"),
            (2, "Inter", "Inter"),
            (15, "Roboto", "Roboto"),
            (
                15,
                "system:C:\\Windows\\Fonts\\segoeui.ttf",
                "system:C:\\Windows\\Fonts\\segoeui.ttf",
            ),
            (16, "Noto Sans", "Noto Sans"),
        ] {
            let old = Settings {
                settings_version: version,
                font: font.into(),
                ..Settings::default()
            };
            assert_eq!(old.sanitized().font, now, "version {version}, {font}");
        }
    }

    /// A file written before both defaults changed (version 14) gets both:
    /// the Contacts tab of version 15 and the Inter font of version 16.
    #[test]
    fn a_version_14_file_gets_the_contacts_tab_and_inter() {
        let old = Settings {
            settings_version: 14,
            font: "Noto Sans".into(),
            show_contacts_tab: false,
            ..Settings::default()
        };
        let now = old.sanitized();
        assert!(now.show_contacts_tab);
        assert_eq!(now.font, "Inter");
        assert_eq!(now.settings_version, SETTINGS_VERSION);
    }

    #[test]
    fn parcel_music_waits_for_the_radio_toggle() {
        assert!(!Settings::default().sanitized().audio.music_autoplay);
        let mut old = Settings {
            settings_version: 6,
            ..Settings::default()
        };
        old.audio.music_autoplay = true;
        assert!(!old.sanitized().audio.music_autoplay);
        // switched back on after the migration: kept
        let mut on = Settings::default();
        on.audio.music_autoplay = true;
        assert!(on.sanitized().audio.music_autoplay);
    }

    #[test]
    fn names_by_relation_are_colored_by_default_and_for_earlier_files() {
        assert!(Settings::default().sanitized().colors.relation_names);
        // a file from before the switch has no such field
        for classic in [false, true] {
            let mut file = serde_json::to_value(Settings {
                settings_version: 10,
                classic_name_tags: classic,
                ..Settings::default()
            })
            .expect("synthetic saved settings");
            file["colors"].as_object_mut().expect("colors").remove("relation_names");
            let old: Settings = serde_json::from_value(file).expect("read synthetic settings");
            assert!(old.sanitized().colors.relation_names);
        }
        // a file that wrote the former default, off
        let mut off = Settings {
            settings_version: 26,
            ..Settings::default()
        };
        off.colors.relation_names = false;
        assert!(off.sanitized().colors.relation_names);
        // switched off after the migration: kept
        let mut off = Settings::default();
        off.colors.relation_names = false;
        assert!(!off.sanitized().colors.relation_names);
    }

    #[test]
    fn a_voice_box_unticked_before_it_meant_voice_turns_voice_off() {
        // any version: an earlier build sharing the file can write it again
        for version in [30, SETTINGS_VERSION] {
            let mut old = Settings {
                settings_version: version,
                ..Settings::default()
            };
            old.audio.enabled[VOICE_CHANNEL] = false;
            let audio = old.sanitized().audio;
            assert!(!audio.voice_enabled);
            assert!(audio.enabled[VOICE_CHANNEL], "nothing else can tick this channel back on");
        }
        // ticked: voice stays as it was
        assert!(Settings::default().sanitized().audio.voice_enabled);
        // only the voice box repairs
        let mut music = Settings::default();
        music.audio.enabled[4] = false;
        let audio = music.sanitized().audio;
        assert!(audio.voice_enabled && !audio.enabled[4]);
    }

    #[test]
    fn the_voice_box_of_every_panel_is_the_voice_connection() {
        let mut audio = AudioSettings::default();
        *audio.channel_box(VOICE_CHANNEL) = false;
        assert!(!audio.voice_enabled && !audio.channel_on(VOICE_CHANNEL));
        assert!(audio.enabled[VOICE_CHANNEL], "the mixer channel keeps playing");
        *audio.channel_box(1) = false;
        assert!(!audio.enabled[1] && !audio.channel_on(1));
    }

    #[test]
    fn the_simulator_version_notice_is_off_by_default_and_for_earlier_files() {
        assert!(!Settings::default().sanitized().sim_version_alert);
        // a file that wrote the former default, on
        let old = Settings {
            settings_version: 28,
            sim_version_alert: true,
            ..Settings::default()
        };
        assert!(!old.sanitized().sim_version_alert);
        // switched on after the migration: kept
        let on = Settings {
            sim_version_alert: true,
            ..Settings::default()
        };
        assert!(on.sanitized().sim_version_alert);
    }

    #[test]
    fn the_complexity_notices_are_off_by_default_and_for_earlier_files() {
        assert_eq!(Settings::default().sanitized().complexity_notice_seconds, 0);
        // a 0.9.7 file on the former default, 10 s
        let old = Settings {
            settings_version: 36,
            complexity_notice_seconds: 10,
            ..Settings::default()
        };
        assert_eq!(old.sanitized().complexity_notice_seconds, 0);
        // another length chosen: kept
        let chosen = Settings {
            settings_version: 36,
            complexity_notice_seconds: 20,
            ..Settings::default()
        };
        assert_eq!(chosen.sanitized().complexity_notice_seconds, 20);
        // 10 s chosen after the migration: kept
        let on = Settings {
            complexity_notice_seconds: 10,
            ..Settings::default()
        };
        assert_eq!(on.sanitized().complexity_notice_seconds, 10);
    }

    #[test]
    fn an_earlier_file_on_potato_takes_its_eight_nearby_lights() {
        use crate::graphics_presets::Preset;
        let all = crate::scene::lights::MAX_LIGHTS as u32;
        // a 0.9.8 file exactly on Potato, which then drew every light
        let mut old = Settings {
            settings_version: 37,
            ..Settings::default()
        };
        Preset::Potato.apply(&mut old);
        old.local_light_count = all;
        old.pbr_enabled = true; // before version 56
        let read = old.sanitized();
        assert_eq!(read.local_light_count, 8);
        assert_eq!(Preset::matching(&read), Some(Preset::Potato));
        // the same on High keeps them all, and a count chosen after the
        // migration stays
        let mut high = Settings {
            settings_version: 37,
            ..Settings::default()
        };
        Preset::High.apply(&mut high);
        assert_eq!(high.sanitized().local_light_count, all);
        let mut chosen = Settings::default();
        Preset::Potato.apply(&mut chosen);
        chosen.local_light_count = all;
        assert_eq!(chosen.sanitized().local_light_count, all);
        // more than the renderer holds: its 4096
        let odd = Settings {
            local_light_count: 5000,
            ..Settings::default()
        };
        assert_eq!(odd.sanitized().local_light_count, 4096);
    }

    #[test]
    fn an_earlier_file_takes_the_exact_order_unless_on_potato_or_low() {
        use crate::graphics_presets::Preset;
        assert_eq!(Settings::default().blend_order, 4);
        for (level, order) in [
            (Preset::Potato, 0),
            (Preset::Low, 0),
            (Preset::Medium, 4),
            (Preset::High, 4),
            (Preset::Deluxe, 4),
        ] {
            // a file of before the setting, exactly on the level: it
            // holds no order, and reads the default
            let mut old = Settings {
                settings_version: 38,
                ..Settings::default()
            };
            level.apply(&mut old);
            old.blend_order = Settings::default().blend_order;
            let read = old.sanitized();
            assert_eq!(read.blend_order, order, "{level:?}");
            // (Deluxe (RT)'s values in a file of then: its ray tracing goes
            // off once with version 46, which leaves High's with the
            // projectors' shadows, a custom profile)
            let shown = if level == Preset::Deluxe { None } else { Some(level) };
            assert_eq!(Preset::matching(&read), shown, "{level:?}");
            // and the level itself, chosen now
            let mut new = Settings::default();
            level.apply(&mut new);
            assert_eq!(new.blend_order, order, "{level:?}");
        }
        // a profile of its own takes the default; an order chosen after
        // the migration stays, and an unknown one is the finest
        let mut own = Settings {
            settings_version: 38,
            ..Settings::default()
        };
        Preset::Potato.apply(&mut own);
        own.draw_distance += 32.0;
        assert_eq!(own.sanitized().blend_order, 4);
        let mut chosen = Settings::default();
        Preset::Potato.apply(&mut chosen);
        chosen.blend_order = 2;
        assert_eq!(chosen.sanitized().blend_order, 2);
        let odd = Settings {
            blend_order: 9,
            ..Settings::default()
        };
        assert_eq!(odd.sanitized().blend_order, 4);
        // the stochastic transparency is a choice of the same setting
        let stochastic = Settings {
            blend_order: 5,
            ..Settings::default()
        };
        assert_eq!(stochastic.clone().sanitized().blend_order, 5);
        assert!(stochastic.render_settings().oit);
        assert!((0..=4).all(|order| {
            !Settings {
                blend_order: order,
                ..Settings::default()
            }
            .render_settings()
            .oit
        }));
    }

    #[test]
    fn the_select_distance_limit_is_on_by_default_and_for_earlier_files() {
        assert!(Settings::default().sanitized().build.limit_select_distance);
        // a file that wrote the former default, off
        let mut old = Settings {
            settings_version: 29,
            ..Settings::default()
        };
        old.build.limit_select_distance = false;
        assert!(old.sanitized().build.limit_select_distance);
        // switched off after the migration: kept
        let mut off = Settings::default();
        off.build.limit_select_distance = false;
        assert!(!off.sanitized().build.limit_select_distance);
    }

    #[test]
    fn only_a_profile_still_on_potato_moves_to_simplified_pbr_once() {
        use crate::graphics_presets::Preset;
        let mut s = Settings::default();
        assert!(s.pbr_enabled);
        for level in Preset::ALL {
            level.apply(&mut s);
            assert_eq!(s.pbr_enabled, level != Preset::Potato, "{level:?}");
            s.pbr_enabled = !s.pbr_enabled;
            assert_eq!(Preset::matching(&s), None);
        }
        Preset::Potato.apply(&mut s);
        let mut former = serde_json::to_value(&s).expect("settings");
        former["settings_version"] = serde_json::json!(55);
        former.as_object_mut().expect("settings fields").remove("pbr_enabled");
        let read = |file| serde_json::from_value::<Settings>(file).expect("profile").sanitized();
        for version in [53, 54, 55] {
            let mut older = former.clone();
            older["settings_version"] = serde_json::json!(version);
            older["maps"]["world_globe"] = serde_json::json!(false);
            let upgraded = read(older);
            assert!(!upgraded.pbr_enabled);
            assert_eq!(upgraded.maps.world_globe, version < 55);
        }
        let mut migrated = read(former.clone());
        assert!(!migrated.pbr_enabled);
        assert_eq!(Preset::matching(&migrated), Some(Preset::Potato));
        former["draw_distance"] = serde_json::json!(96);
        assert!(read(former).pbr_enabled, "a custom profile keeps full PBR");
        migrated.pbr_enabled = true;
        assert!(read(serde_json::to_value(migrated).expect("saved choice")).pbr_enabled);
    }

    #[test]
    fn adaptive_texture_loading_defaults_to_automatic_and_keeps_explicit_choices() {
        let mut value = serde_json::to_value(Settings::default()).expect("settings JSON");
        value.as_object_mut().expect("object").remove("adaptive_texture_loading");
        let old: Settings = serde_json::from_value(value).expect("settings JSON");
        assert_eq!(old.sanitized().adaptive_texture_loading, 0);
        for (choice, expected) in [(0, 0), (1, 1), (2, 2), (3, 0)] {
            let settings = Settings {
                adaptive_texture_loading: choice,
                ..Settings::default()
            };
            let saved = serde_json::to_string(&settings).expect("settings JSON");
            let loaded: Settings = serde_json::from_str(&saved).expect("settings JSON");
            assert_eq!(loaded.sanitized().adaptive_texture_loading, expected);
        }
    }

    #[test]
    fn scenery_priority_and_avatar_loading_keep_old_defaults_and_save_independently() {
        let mut value = serde_json::to_value(Settings::default()).expect("settings JSON");
        let fields = value.as_object_mut().expect("object");
        fields.remove("prioritize_world_textures");
        fields.remove("avatar_loading_mode");
        let old: Settings = serde_json::from_value(value).expect("settings JSON");
        let old = old.sanitized();
        assert!(!old.prioritize_world_textures);
        assert_eq!(old.avatar_loading_mode, 0);

        for (mode, expected) in [(0, 0), (1, 1), (2, 2), (3, 0)] {
            let settings = Settings {
                prioritize_world_textures: true,
                adaptive_texture_loading: 2,
                avatar_loading_mode: mode,
                loading_avatars: 1,
                ..Settings::default()
            };
            let saved = serde_json::to_string(&settings).expect("settings JSON");
            let loaded: Settings = serde_json::from_str(&saved).expect("settings JSON");
            let loaded = loaded.sanitized();
            assert!(loaded.prioritize_world_textures);
            assert_eq!(loaded.adaptive_texture_loading, 2);
            assert_eq!(loaded.avatar_loading_mode, expected);
            assert_eq!(loaded.loading_avatars, 1);
        }
    }

    #[test]
    fn download_connections_stay_automatic_for_earlier_files() {
        assert_eq!(Settings::default().download_connections, DownloadConnections::Automatic);
        // a file written before the setting existed: automatic, the fast
        // adaptive pace unless an adapter known to drop is present
        let mut value = serde_json::to_value(Settings::default()).expect("settings JSON");
        value.as_object_mut().expect("object").remove("download_connections");
        let loaded: Settings = serde_json::from_value(value).expect("settings JSON");
        assert_eq!(loaded.download_connections, DownloadConnections::Automatic);
        // a choice made by hand is kept
        let limited = Settings {
            download_connections: DownloadConnections::Limited,
            ..Settings::default()
        };
        let saved = serde_json::to_string(&limited).expect("settings JSON");
        let loaded: Settings = serde_json::from_str(&saved).expect("settings JSON");
        assert_eq!(loaded.download_connections, DownloadConnections::Limited);
    }

    #[test]
    fn a_custom_number_of_downloads_is_kept_within_its_range() {
        // a file written before the choice existed
        let mut value = serde_json::to_value(Settings {
            download_connections: DownloadConnections::Limited,
            ..Settings::default()
        })
        .expect("settings JSON");
        value.as_object_mut().expect("object").remove("downloads_at_once");
        let loaded: Settings = serde_json::from_value(value).expect("settings JSON");
        let loaded = loaded.sanitized();
        assert_eq!(loaded.download_connections, DownloadConnections::Limited);
        assert_eq!(loaded.downloads_at_once, 24);

        for (saved, kept) in [(0, 2), (2, 2), (60, 60), (192, 192), (5000, 192)] {
            let json = serde_json::to_string(&Settings {
                download_connections: DownloadConnections::Custom,
                downloads_at_once: saved,
                ..Settings::default()
            })
            .expect("settings JSON");
            let loaded: Settings = serde_json::from_str(&json).expect("settings JSON");
            let loaded = loaded.sanitized();
            assert_eq!(loaded.download_connections, DownloadConnections::Custom);
            assert_eq!(loaded.downloads_at_once, kept, "{saved}");
        }
    }

    /// What an Aurora without the Custom choice does with it: a choice this
    /// build does not know stands for it. Only that choice is lost.
    #[test]
    fn an_unknown_download_choice_costs_only_itself() {
        let path = scratch_settings_file();
        let mut file = serde_json::to_value(Settings {
            draw_distance: 180.0,
            bandwidth_kbps: 1500,
            ..Settings::default()
        })
        .expect("synthetic settings");
        file["download_connections"] = serde_json::json!("SomethingLater");
        let bytes = serde_json::to_vec(&file).expect("serialize");
        std::fs::write(&path, &bytes).expect("write");
        let (s, newer) = Settings::read_document(file, &path, &bytes).expect("readable settings");
        let s = s.finished(newer);
        assert_eq!(s.download_connections, DownloadConnections::Automatic);
        assert_eq!((s.draw_distance, s.bandwidth_kbps), (180.0, 1500));
        assert_eq!(
            std::fs::read(crate::tolerant::backup_path(&path)).expect("a copy"),
            bytes,
            "the file is kept aside"
        );
        let _ = std::fs::remove_dir_all(path.parent().expect("settings directory"));
    }

    #[test]
    fn background_cap_is_on_by_default() {
        assert!(Settings::default().sanitized().background_fps_cap);
        let old = Settings {
            settings_version: 8,
            background_fps_cap: false,
            ..Settings::default()
        };
        assert!(old.sanitized().background_fps_cap);
        // switched off after the migration: kept
        let off = Settings {
            background_fps_cap: false,
            ..Settings::default()
        };
        assert!(!off.sanitized().background_fps_cap);
    }

    #[test]
    fn the_former_look_at_switch_carries_into_the_privacy_settings() {
        // an older file: the switch off (its default) and a 10 m range
        let file = serde_json::json!({ "look_at": false, "look_at_range": 10.0, "settings_version": 9 });
        let s = serde_json::from_value::<Settings>(file).expect("read old settings").sanitized();
        assert!(s.lookat.private && s.lookat.private_local);
        assert!(s.lookat.limit_distance && s.lookat.max_distance == 10.0);
        // saved again: the former keys are gone, the choice stays
        let again = serde_json::to_value(&s).expect("serialize");
        assert!(again.get("look_at").is_none() && again.get("look_at_range").is_none());
        let s = serde_json::from_value::<Settings>(again).expect("read new settings").sanitized();
        assert!(s.lookat.private && s.lookat.private_local);
        // on, without a limit
        let file = serde_json::json!({ "look_at": true, "look_at_range": 64.0 });
        let s = serde_json::from_value::<Settings>(file).expect("read old settings").sanitized();
        assert_eq!(s.lookat, crate::world::lookat::Settings::default());
    }

    /// The snooze was saved in seconds (#945): it comes back in whole
    /// minutes, rounded up so that a short one does not become 0.
    #[test]
    fn the_former_snooze_seconds_carry_into_minutes() {
        let read = |file: serde_json::Value| serde_json::from_value::<Settings>(file).expect("read settings").sanitized();
        for (seconds, minutes) in [(900, 15), (0, 0), (20, 1), (61, 2), (3600, 60)] {
            let s = read(serde_json::json!({ "group_snooze_seconds": seconds }));
            assert_eq!(s.group_snooze_minutes, minutes, "{seconds} s");
        }
        // saved again: only the minutes
        let again = serde_json::to_value(read(serde_json::json!({ "group_snooze_seconds": 120 }))).expect("serialize");
        assert!(again.get("group_snooze_seconds").is_none());
        assert_eq!(read(again).group_snooze_minutes, 2);
        assert_eq!(Settings::default().group_snooze_minutes, 15);
        let huge = read(serde_json::json!({ "group_snooze_minutes": u32::MAX }));
        assert_eq!(huge.group_snooze_minutes, GROUP_SNOOZE_MAX_MINUTES);
    }

    fn scratch_settings_file() -> PathBuf {
        let dir = unit_test_root()
            .expect("unit test root")
            .join("forward-compat")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir.join("settings.json")
    }

    /// A settings write refused (a file stands where the folder should be)
    /// keeps the latest state owed, the file left as it was; once the
    /// folder is free, the retry writes that latest state, and so does the
    /// last try when the viewer closes. A save blocked
    /// (settings.json unreadable at start) owes nothing.
    #[test]
    fn a_refused_settings_write_is_kept_and_written_later() {
        static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-test-settings-retry", "settings");
        let dir = scratch_settings_file().parent().expect("scratch folder").to_owned();
        let folder = dir.join("profile");
        std::fs::write(&folder, b"in the way").expect("blocker");
        let path = folder.join("settings.json");
        let older = Settings {
            glow: false,
            ..Settings::default()
        };
        let newer = Settings {
            glow: true,
            draw_distance: 96.0,
            ..Settings::default()
        };
        older.to_saved().write_owed(&OWED, &path);
        newer.to_saved().write_owed(&OWED, &path);
        assert!(!path.exists(), "nothing written while refused");
        let owed = OWED.owed(&path).expect("kept owed");
        assert_eq!(Some(owed), newer.to_saved().saved_bytes(), "the latest state only");
        std::fs::remove_file(&folder).expect("blocker removed");
        OWED.retry_now();
        assert_eq!(OWED.owed(&path), None, "nothing owed once written");
        let read = Settings::load_from(&path);
        assert!(read.glow);
        assert_eq!(read.draw_distance, 96.0);
        // refused again: the viewer closing tries it once more
        std::fs::remove_file(&path).expect("file removed");
        std::fs::remove_dir(&folder).expect("folder removed");
        std::fs::write(&folder, b"in the way").expect("blocker");
        older.to_saved().write_owed(&OWED, &path);
        assert!(OWED.owed(&path).is_some());
        std::fs::remove_file(&folder).expect("blocker removed");
        assert!(finish_owed(&OWED, std::time::Duration::from_secs(10)), "ended within the bound");
        assert_eq!(OWED.owed(&path), None, "written at exit");
        assert!(!Settings::load_from(&path).glow);
        // blocked: nothing to write, nothing owed
        let blocked_path = dir.join("blocked").join("settings.json");
        Settings {
            save_blocked: true,
            ..Settings::default()
        }
        .write_owed(&OWED, &blocked_path);
        assert_eq!(OWED.owed(&blocked_path), None);
        assert!(!blocked_path.exists());
        OWED.finish();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The old 2FA value waiting for the credential store reaches the file
    /// through the viewer's own write (`save`'s `write_owed`), and a refused
    /// write keeps it in the bytes owed, so the retry and the last try at
    /// exit write it too.
    #[test]
    fn the_old_2fa_value_reaches_the_file_through_an_owed_write() {
        static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-test-settings-mfa-retry", "settings");
        let dir = scratch_settings_file().parent().expect("scratch folder").to_owned();
        let settings = Settings {
            mfa_hash: "synthetic-legacy-authorization".into(),
            ..Settings::default()
        };
        // written at once
        let path = dir.join("settings.json");
        settings.to_saved().write_owed(&OWED, &path);
        assert_eq!(OWED.owed(&path), None);
        assert_eq!(Settings::load_from(&path).mfa_hash, "synthetic-legacy-authorization");
        // refused, then written by the last try at exit
        let folder = dir.join("profile");
        std::fs::write(&folder, b"in the way").expect("blocker");
        let refused = folder.join("settings.json");
        settings.to_saved().write_owed(&OWED, &refused);
        let owed = OWED.owed(&refused).expect("kept owed");
        assert!(String::from_utf8_lossy(&owed).contains("synthetic-legacy-authorization"));
        std::fs::remove_file(&folder).expect("blocker removed");
        assert!(finish_owed(&OWED, std::time::Duration::from_secs(10)), "ended within the bound");
        assert_eq!(Settings::load_from(&refused).mfa_hash, "synthetic-legacy-authorization");
        OWED.finish();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn seated_tail_object_contact_defaults_on_and_remembers_off() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.avatar_physics_tail_objects_while_sitting);
        settings.avatar_physics_tail_objects_while_sitting = false;
        let saved = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&saved).unwrap();
        assert!(!loaded.avatar_physics_tail_objects_while_sitting);
    }

    #[test]
    fn glow_off_survives_saving_and_loading_settings() {
        let path = scratch_settings_file();
        let settings = Settings {
            glow: false,
            ..Settings::default()
        };

        settings.save_to(&path);
        let loaded = Settings::load_from(&path);

        assert!(!loaded.glow);
        let _ = std::fs::remove_dir_all(path.parent().expect("settings directory"));
    }

    #[test]
    fn camera_follow_body_part_off_survives_saving_and_loading_settings() {
        // #5166: Head chosen, saved, then Disabled again: the next start
        // must read Disabled.
        let path = scratch_settings_file();
        let mut settings = Settings::default();
        settings.camera.third_person_follow_joint = Some(crate::camera::CameraFollowJoint::Head);
        settings.save_to(&path);
        let mut loaded = Settings::load_from(&path);
        assert_eq!(
            loaded.camera.third_person_follow_joint,
            Some(crate::camera::CameraFollowJoint::Head)
        );
        loaded.camera.third_person_follow_joint = None;
        loaded.save_to(&path);
        let reopened = Settings::load_from(&path);
        assert_eq!(reopened.camera.third_person_follow_joint, None, "{}", read_back(&path)["camera"]);
        let _ = std::fs::remove_dir_all(path.parent().expect("settings directory"));
    }

    fn read_back(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).expect("saved settings")).expect("saved JSON")
    }

    /// The file an older build sees after a newer one: a shortcut, a choice
    /// and an option it does not know, under a higher version.
    fn file_from_a_newer_build() -> serde_json::Value {
        let mut file = serde_json::to_value(Settings {
            draw_distance: 200.0,
            username: "Someone Resident".into(),
            remember_username: true,
            ..Settings::default()
        })
        .expect("synthetic settings");
        file["settings_version"] = serde_json::json!(SETTINGS_VERSION + 5);
        file["future_option"] = serde_json::json!({ "x": 1 });
        file["chat_style"] = serde_json::json!("Cards");
        file["keybinds"]["map"]
            .as_array_mut()
            .expect("shortcut table")
            .push(serde_json::json!(["FutureAction", [null, null]]));
        file
    }

    #[test]
    fn a_newer_builds_file_keeps_everything_else_and_loses_nothing_on_save() {
        let path = scratch_settings_file();
        let file = file_from_a_newer_build();
        let bytes = serde_json::to_vec(&file).expect("serialize");
        std::fs::write(&path, &bytes).expect("write");
        let (s, newer) = Settings::read_document(file, &path, &bytes).expect("readable settings");
        let s = s.finished(newer);
        // only what is not understood falls back to its default
        assert_eq!(s.draw_distance, 200.0);
        assert_eq!(s.username, "Someone Resident");
        assert_eq!(s.chat_style, ChatStyle::Aurora);
        assert_eq!(s.keybinds, Settings::default().keybinds);
        assert_eq!(
            std::fs::read(crate::tolerant::backup_path(&path)).expect("a copy"),
            bytes,
            "the newer file is kept aside"
        );
        // saved unchanged: the newer build finds its own values again
        s.save_to(&path);
        let written = read_back(&path);
        assert_eq!(written["future_option"], serde_json::json!({ "x": 1 }));
        assert_eq!(written["chat_style"], "Cards");
        assert_eq!(written["settings_version"], SETTINGS_VERSION + 5);
        assert!(
            written["keybinds"]["map"]
                .as_array()
                .expect("map")
                .iter()
                .any(|e| e[0] == "FutureAction"),
            "the newer shortcut is still saved"
        );
        assert_eq!(written["draw_distance"], 200.0);
        // what is changed here is written, and the unknown option still stays
        let mut changed = s.clone();
        changed.draw_distance = 128.0;
        changed.chat_style = ChatStyle::Legacy;
        changed.save_to(&path);
        let written = read_back(&path);
        assert_eq!(written["draw_distance"], 128.0);
        assert_eq!(written["chat_style"], "Legacy");
        assert_eq!(written["future_option"], serde_json::json!({ "x": 1 }));
        // read again here: the change stays, the newer values are still kept
        let (again, newer) =
            Settings::read_document(written.clone(), &path, &serde_json::to_vec(&written).expect("serialize")).expect("readable settings");
        assert_eq!(again.chat_style, ChatStyle::Legacy);
        assert_eq!(again.draw_distance, 128.0);
        assert!(newer.is_some());
    }

    #[test]
    fn an_unreadable_value_in_a_current_file_costs_only_that_value() {
        let path = scratch_settings_file();
        let mut file = serde_json::to_value(Settings {
            draw_distance: 180.0,
            ..Settings::default()
        })
        .expect("synthetic settings");
        file["chat_style"] = serde_json::json!(42);
        file["former_key"] = serde_json::json!(true);
        let bytes = serde_json::to_vec(&file).expect("serialize");
        std::fs::write(&path, &bytes).expect("write");
        let (s, newer) = Settings::read_document(file, &path, &bytes).expect("readable settings");
        assert!(newer.is_none(), "same version: nothing to keep on save");
        let s = s.finished(newer);
        assert_eq!(s.draw_distance, 180.0);
        assert_eq!(s.chat_style, ChatStyle::Aurora);
        assert_eq!(
            std::fs::read(crate::tolerant::backup_path(&path)).expect("a copy"),
            bytes,
            "the damaged file is kept aside"
        );
        s.save_to(&path);
        let written = read_back(&path);
        // a key no build writes any more is not carried forward
        assert!(written.get("former_key").is_none());
        assert_eq!(written["settings_version"], SETTINGS_VERSION);
    }

    #[test]
    fn the_logical_resolution_follows_the_scale_factor() {
        assert_eq!(super::auto_render_scale(1.0), 100);
        assert_eq!(super::auto_render_scale(1.25), 80);
        assert_eq!(super::auto_render_scale(1.5), 67);
        assert_eq!(super::auto_render_scale(2.0), 50);
        // beyond 2×, the setting's floor
        assert_eq!(super::auto_render_scale(3.0), 50);
        // no display reading: native, like the former default
        assert_eq!(super::auto_render_scale(0.0), 100);
        assert_eq!(super::auto_render_scale(-1.0), 100);
        assert_eq!(super::auto_render_scale(f64::NAN), 100);
        assert_eq!(super::auto_render_scale(f64::INFINITY), 100);
    }

    #[test]
    fn whose_offers_open_in_the_middle_of_the_view() {
        use MomentsFrom::{Everyone, Friends, Partner};
        assert_eq!(Settings::default().moments_from, Friends);
        // (friend, partner, named): for everyone, friends, the partner
        for (who, shown) in [
            ((false, false, true), [true, false, false]),
            ((true, false, true), [true, true, false]),
            ((true, true, true), [true, true, true]),
            // a partner is not always on the friends list
            ((false, true, true), [true, true, true]),
            // hidden by RLVa: nothing tells that it is a friend
            ((true, true, false), [true, false, false]),
        ] {
            assert_eq!(
                [Everyone, Friends, Partner].map(|from| from.includes(who.0, who.1, who.2)),
                shown,
                "{who:?}"
            );
        }
    }

    #[test]
    fn a_new_profile_matches_the_display_on_macos_only() {
        let new = Settings::default();
        assert_eq!(new.render_scale_auto, cfg!(target_os = "macos"));
        assert_eq!(new.sanitized().render_scale_auto, cfg!(target_os = "macos"));
    }

    /// A profile of version 35 on the former default (Medium, 100 %, no
    /// named saved profile), as such a file loads.
    fn former_default_v35() -> Settings {
        let mut s = Settings::default();
        crate::graphics_presets::Preset::Medium.apply(&mut s);
        s.settings_version = 35;
        s.render_scale_percent = 100;
        s
    }

    #[test]
    fn a_mac_on_the_former_default_takes_the_mac_default_once() {
        use crate::graphics_presets::mac_mid_high;
        let mut mac = former_default_v35();
        mac.upgrade_display_scale(true);
        assert!(mac.render_scale_auto);
        assert!(mac_mid_high::matches(&mac));
        assert_eq!(mac.render_scale_percent, 100, "the window resolves it");
        // the version is written: a later load changes nothing
        let mut later = mac.clone().sanitized();
        later.render_scale_auto = false;
        later.render_scale_percent = 100;
        assert!(!later.sanitized().render_scale_auto);
        // another system keeps Medium at full resolution
        let mut other = former_default_v35();
        other.render_scale_auto = true;
        other.upgrade_display_scale(false);
        assert!(!other.render_scale_auto);
        assert_eq!(
            crate::graphics_presets::Preset::matching(&other),
            Some(crate::graphics_presets::Preset::Medium)
        );
    }

    #[test]
    fn a_mac_profile_off_the_former_default_keeps_its_resolution_and_quality() {
        use crate::graphics_presets::{Preset, mac_mid_high};
        // serde gives an earlier file the new default, on on a Mac: every
        // case starts from it
        let earlier = || Settings {
            render_scale_auto: true,
            ..former_default_v35()
        };
        // an explicit percentage
        let mut explicit = earlier();
        explicit.render_scale_percent = 67;
        explicit.upgrade_display_scale(true);
        assert!(!explicit.render_scale_auto);
        assert_eq!(explicit.render_scale_percent, 67);
        assert_eq!(Preset::matching(&explicit), Some(Preset::Medium));
        // High or Deluxe at 100 %: maybe a choice of sharpness
        for level in [Preset::High, Preset::Deluxe] {
            let mut chosen = earlier();
            level.apply(&mut chosen);
            chosen.upgrade_display_scale(true);
            assert!(!chosen.render_scale_auto, "{level:?}");
            assert_eq!(Preset::matching(&chosen), Some(level));
        }
        // a named saved profile
        let mut saved = earlier();
        saved.graphics_saved.insert("my profile".into(), Default::default());
        saved.graphics_saved_active = Some("my profile".into());
        saved.upgrade_display_scale(true);
        assert!(!saved.render_scale_auto);
        assert_eq!(Preset::matching(&saved), Some(Preset::Medium));
        assert_eq!(saved.graphics_saved_active.as_deref(), Some("my profile"));
        // customized on Medium
        let mut custom = earlier();
        custom.draw_distance = 200.0;
        custom.upgrade_display_scale(true);
        assert!(!custom.render_scale_auto);
        assert!(!mac_mid_high::matches(&custom));
        assert_eq!(custom.draw_distance, 200.0);
    }

    #[test]
    fn an_earlier_file_keeps_its_render_scale_on_every_system() {
        // no render_scale_auto in the file: the field's default, then the
        // upgrade of version 36
        let file: Settings = serde_json::from_str(r#"{"settings_version":35,"render_scale_percent":67}"#).expect("synthetic settings");
        let loaded = file.sanitized();
        assert!(!loaded.render_scale_auto);
        assert_eq!(loaded.render_scale_percent, 67);
    }
}

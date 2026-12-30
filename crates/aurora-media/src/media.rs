// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llkeyboardmacosx.cpp, llwindow/llkeyboardmacosx.h,
//   newview/llmimetypes.cpp, newview/llmimetypes.h,
//   llplugin/llpluginclassmedia.cpp, llplugin/llpluginclassmedia.h,
//   llplugin/llpluginclassmediaowner.h, llcommon/llsdutil.cpp,
//   llcommon/llsdutil.h, newview/llviewermedia.cpp,
//   llwindow/llwindowmacosx.cpp, llwindow/llwindowmacosx.h,
//   llwindow/llwindowsdl.cpp, llwindow/llwindowsdl.h,
//   media_plugins/cef/media_plugin_cef.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   media_plugins/gstreamer10/media_plugin_gstreamer10.cpp
//     Copyright (C) 2016, Linden Research, Inc. / Nicky Dasmijn
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/mime_types.xml,
//   newview/skins/default/xui/en/mime_types_linux.xml,
//   newview/skins/default/xui/en/mime_types_mac.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! One media instance (LLPluginClassMedia): size negotiation with the
//! plugin, shared-memory pixels, dirty rectangles, status / navigation /
//! time events, input forwarding and transport controls.
//!
//! Port of indra/llplugin/llpluginclassmedia.cpp (Copyright (C) Linden
//! Research, Inc., originally LGPL 2.1).

use crate::file_picker::FilePicker;
use crate::message::PluginMessage;
use crate::player::Player;
use crate::process::{PageStop, PluginPaths, PluginProcess};
use aurora_llsd::Llsd;
use std::collections::VecDeque;

pub const CLASS_MEDIA: &str = "media";
pub const CLASS_MEDIA_BROWSER: &str = "media_browser";
pub const CLASS_MEDIA_TIME: &str = "media_time";

/// LOW_PRIORITY_TEXTURE_SIZE_DEFAULT
const LOW_PRIORITY_TEXTURE_SIZE_DEFAULT: i32 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Unloaded,
    Stopped,
    Hidden,
    Slideshow,
    Low,
    Normal,
    High,
}

impl Priority {
    fn as_str(self) -> &'static str {
        match self {
            Priority::Unloaded => "unloaded",
            Priority::Stopped => "stopped",
            Priority::Hidden => "hidden",
            Priority::Slideshow => "slideshow",
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
        }
    }

    /// Plugin sleep time for this priority (setPriority).
    fn sleep_time(self) -> f64 {
        match self {
            Priority::Low => 1.0 / 25.0,
            Priority::Normal => 1.0 / 50.0,
            Priority::High => 1.0 / 100.0,
            _ => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaStatus {
    #[default]
    None,
    Loading,
    Loaded,
    Error,
    Playing,
    Paused,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    Down,
    Up,
    Move,
    DoubleClick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Down,
    Up,
    Repeat,
}

/// Modifier keys (translateModifiers).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Command key, on macOS only (always false elsewhere): the Legacy
    /// Viewer counts it as Control (LLKeyboardMacOSX::translateModifiers,
    /// indra/llwindow/llkeyboardmacosx.cpp), and its native key data
    /// carries it apart.
    pub command: bool,
}

/// The Edit menu commands a page takes (the `edit_*` messages of
/// LLPluginClassMedia, indra/llplugin/llpluginclassmedia.cpp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl EditCommand {
    fn message(self) -> &'static str {
        match self {
            EditCommand::Undo => "edit_undo",
            EditCommand::Redo => "edit_redo",
            EditCommand::Cut => "edit_cut",
            EditCommand::Copy => "edit_copy",
            EditCommand::Paste => "edit_paste",
            EditCommand::SelectAll => "edit_select_all",
        }
    }
}

impl Modifiers {
    fn translate(self) -> String {
        let mut s = String::new();
        if self.control || self.command {
            s.push_str("control|");
        }
        if self.alt {
            s.push_str("alt|");
        }
        if self.shift {
            s.push_str("shift|");
        }
        s
    }
}

/// Events for the owner (LLPluginClassMediaOwner::EMediaEvent).
#[derive(Debug, Clone, PartialEq)]
pub enum MediaEvent {
    ContentUpdated,
    SizeChanged,
    StatusChanged(MediaStatus),
    NavigateBegin(String),
    NavigateComplete {
        uri: String,
        code: i32,
    },
    LocationChanged(String),
    NameChanged(String),
    ClickLinkHref {
        url: String,
        target: String,
    },
    ClickLinkNoFollow {
        url: String,
        nav_type: String,
    },
    CloseRequest,
    CursorChanged(String),
    StatusText(String),
    Progress(i32),
    TimeDurationUpdated,
    NavigateErrorPage(i32),
    PluginFailed(String),
    /// The viewer ended the web page ([`PageStop`] says why).
    PageStopped(PageStop),
    DebugMessage(String),
}

impl MediaEvent {
    /// CEF marks a no-follow navigation as clicked when it has a user gesture.
    /// The viewer's web windows and world media apply the same rule to links.
    pub fn clicked_url(&self) -> Option<&str> {
        match self {
            Self::ClickLinkNoFollow { url, nav_type } if nav_type == "clicked" && !url.is_empty() => Some(url),
            _ => None,
        }
    }
}

/// Dirty rectangle, in plugin coordinates (OpenGL style when
/// `coords_opengl`: bottom > top is swapped so that top >= bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn union(self, o: Rect) -> Rect {
        Rect {
            left: self.left.min(o.left),
            top: self.top.max(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }
}

/// Pixels of the current frame (4 bytes per pixel).
pub struct Frame<'a> {
    /// The picture the plugin drew.
    pub media_width: u32,
    pub media_height: u32,
    /// The size it is to be shown at: another one with the GStreamer plugin
    /// only (`gstreamer_side`).
    pub shown_width: u32,
    pub shown_height: u32,
    /// Row length in pixels of the shared buffer.
    pub texture_width: u32,
    pub texture_height: u32,
    /// Rows run bottom-up (OpenGL coordinates).
    pub bottom_up: bool,
    /// Red comes first (GL_RGBA, the GStreamer plugin), not blue (GL_BGRA,
    /// the others).
    pub rgba: bool,
    pub data: &'a [u8],
}

/// The pixel order the GStreamer plugin announces (the "format" of its
/// texture parameters).
const GL_RGBA: u32 = 0x1908;

/// The video plugin of Linux.
const GSTREAMER_PLUGIN: &str = "media_plugin_gstreamer";

/// The sides of the picture the GStreamer plugin decodes, whatever the video
/// (INTERNAL_TEXTURE_SIZE, media_plugin_gstreamer10.cpp).
const GSTREAMER_PICTURE: i32 = 1024;

/// For a media `asked` pixels wide or high, how many the GStreamer plugin is
/// asked to draw, and how many the face is given.
///
/// That plugin fills its texture by reading one pixel out of 1024 / side of
/// its picture (MediaPluginGStreamer10::update), a whole number: it draws a
/// side of 1024, 512, 256… right, cuts the picture at any other below 1024,
/// and repeats its first column or row above. It is asked for the power of
/// two above, and the viewer scales the picture to the size of the media
/// (the shown size of `Frame`), as Alchemy's rewritten plugin has GStreamer
/// do. That size is kept because it decides which part of the
/// power-of-two texture the media fills, which creators line their faces up
/// with ("Align" of the Media tab); a media that fills its texture needs no
/// scaling.
fn gstreamer_side(asked: i32) -> (i32, i32) {
    if asked <= 0 {
        return (asked, asked);
    }
    let full = next_power_of_2(asked);
    let drawn = full.min(GSTREAMER_PICTURE);
    (drawn, if asked == full { drawn } else { asked })
}

pub fn next_power_of_2(v: i32) -> i32 {
    if v <= 1 {
        return 1;
    }
    (v as u32).next_power_of_two() as i32
}

/// A cookie given to the browser (`set_cookie`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cookie {
    /// Page the cookie is set for ("https://id.secondlife.com").
    pub uri: String,
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub httponly: bool,
    pub secure: bool,
}

/// Browser settings sent before `init` (newSourceFromMediaType).
#[derive(Debug, Clone)]
pub struct BrowserSettings {
    pub cache_path: String,
    pub username: String,
    pub cef_log_file: String,
    pub language: String,
    pub user_agent: String,
    pub cookies_enabled: bool,
    pub javascript_enabled: bool,
    pub zoom_factor: f64,
    /// The web proxy of Preferences › Network › Proxy (host, port), or
    /// `None` for a direct browser (BrowserProxyEnabled).
    pub proxy: Option<(String, u16)>,
    /// Why the web browser plugin may not start (Preferences › Network ›
    /// Proxy: it would connect around the proxy), shown to the user.
    pub browser_refused: Option<String>,
    /// The same for the video plugins (LibVLC, GStreamer).
    pub video_refused: Option<String>,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        BrowserSettings {
            cache_path: String::new(),
            username: "default".into(),
            cef_log_file: String::new(),
            language: "fr".into(),
            user_agent: String::new(),
            cookies_enabled: true,
            javascript_enabled: true,
            zoom_factor: 1.0,
            proxy: None,
            browser_refused: None,
            video_refused: None,
        }
    }
}

pub struct MediaPlugin {
    process: PluginProcess,
    file_picker: Option<FilePicker>,
    queue: VecDeque<PluginMessage>,
    texture_params_received: bool,
    depth: i32,
    format: u32,
    coords_opengl: bool,
    default_width: i32,
    default_height: i32,
    allow_downsample: bool,
    padding: i32,
    natural_width: i32,
    natural_height: i32,
    set_width: i32,
    set_height: i32,
    requested_media_width: i32,
    requested_media_height: i32,
    requested_texture_width: i32,
    requested_texture_height: i32,
    full_width: i32,
    full_height: i32,
    /// The size the media is shown at, when the plugin draws another one
    /// (`gstreamer_side`).
    shown: Option<(i32, i32)>,
    texture_width: i32,
    texture_height: i32,
    media_width: i32,
    media_height: i32,
    shm_name: Option<String>,
    shm_size: usize,
    dirty: Option<Rect>,
    auto_scale: bool,
    priority: Priority,
    low_priority_size_limit: i32,
    requested_volume: f32,
    /// Linux: a web page's sound, which the plugin does not set
    /// (stream_volume.rs).
    #[cfg(target_os = "linux")]
    stream_volume: Option<crate::stream_volume::StreamVolume>,
    status: MediaStatus,
    events: Vec<MediaEvent>,
    failed: bool,
    pub plugin_name: String,
    /// The browser plays a video or a sound in a page of ours (player.rs).
    player: Option<Player>,
    // media_browser
    pub location: String,
    pub media_name: String,
    pub history_back: bool,
    pub history_forward: bool,
    pub progress: i32,
    pub status_text: String,
    /// The link under the pointer, taken from `status_text` (hovered_link).
    hovered_link: Option<String>,
    pub cursor: String,
    pub hover_text: String,
    // media_time
    pub current_time: f64,
    pub duration: f64,
    pub current_rate: f64,
    pub loaded_duration: f64,
}

impl MediaPlugin {
    /// Launch the plugin of `host` sized `width` × `height` (0 = plugin
    /// default). The caller then gives it a
    /// volume, whatever it is ([`MediaPlugin::set_volume`]): until then a web
    /// page is muted on Windows, and on Linux it plays at the volume the sound
    /// server saved for the last one (stream_volume.rs).
    pub fn launch(
        paths: &PluginPaths,
        host: MediaHost,
        width: i32,
        height: i32,
        browser: &BrowserSettings,
        target: &str,
    ) -> std::io::Result<MediaPlugin> {
        let plugin = host.plugin;
        // any plugin but the browser is a video one: refused with them
        let refused = if plugin == WEB_PLUGIN {
            &browser.browser_refused
        } else {
            &browser.video_refused
        };
        if let Some(why) = refused {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, why.clone()));
        }
        let file = paths.plugin_file(plugin);
        if !file.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{} not found", file.display()),
            ));
        }
        #[cfg(target_os = "linux")]
        let stream_volume = (plugin == WEB_PLUGIN).then(crate::stream_volume::StreamVolume::new);
        #[cfg(target_os = "linux")]
        let env: Vec<(String, String)> = stream_volume.iter().map(crate::stream_volume::StreamVolume::env).collect();
        #[cfg(not(target_os = "linux"))]
        let env: Vec<(String, String)> = Vec::new();
        let mut process = PluginProcess::launch(&paths.launcher, &paths.plugin_dir, &file, &env)?;
        // a profile folder of its own, gone with this process, not at the
        // next start as in the Second Life viewer (cef_profile.rs)
        let profile = (plugin == WEB_PLUGIN)
            .then(|| process.pid())
            .flatten()
            .and_then(|pid| crate::cef_profile::Profile::create(&browser.cache_path, pid));
        let cache_path = profile
            .as_ref()
            .map_or_else(|| browser.cache_path.clone(), crate::cef_profile::Profile::cache_path);
        if let Some(profile) = profile {
            process.remove_profile_after_exit(profile);
        }
        let mut m = MediaPlugin {
            process,
            file_picker: None,
            queue: VecDeque::new(),
            texture_params_received: false,
            depth: 0,
            format: 0,
            coords_opengl: false,
            default_width: 0,
            default_height: 0,
            allow_downsample: false,
            padding: 0,
            natural_width: 0,
            natural_height: 0,
            set_width: -1,
            set_height: -1,
            requested_media_width: 0,
            requested_media_height: 0,
            requested_texture_width: 0,
            requested_texture_height: 0,
            full_width: 0,
            full_height: 0,
            shown: None,
            texture_width: 0,
            texture_height: 0,
            media_width: 0,
            media_height: 0,
            shm_name: None,
            shm_size: 0,
            dirty: None,
            auto_scale: false,
            priority: Priority::Normal,
            low_priority_size_limit: LOW_PRIORITY_TEXTURE_SIZE_DEFAULT,
            requested_volume: 0.0,
            #[cfg(target_os = "linux")]
            stream_volume,
            status: MediaStatus::None,
            events: Vec::new(),
            failed: false,
            plugin_name: plugin.to_string(),
            player: host.player.then(Player::default),
            location: String::new(),
            media_name: String::new(),
            history_back: false,
            history_forward: false,
            progress: 0,
            status_text: String::new(),
            hovered_link: None,
            cursor: String::new(),
            hover_text: String::new(),
            current_time: 0.0,
            duration: 0.0,
            current_rate: 0.0,
            loaded_duration: 0.0,
        };
        m.set_size(width, height);
        // the player's page is ours, and the only one it shows: the user's
        // choice about scripts is for the pages of others
        let javascript = browser.javascript_enabled || host.player;
        // newSourceFromMediaType: settings first, the media init last
        m.send(
            PluginMessage::new(CLASS_MEDIA, "set_user_data_path")
                .with("cache_path", cache_path.as_str())
                .with("username", browser.username.as_str())
                .with("cef_log_file", browser.cef_log_file.as_str())
                .with("cef_verbose_log", false),
        );
        m.send(PluginMessage::new(CLASS_MEDIA, "set_language_code").with("language", browser.language.as_str()));
        m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "cookies_enabled").with("enable", browser.cookies_enabled));
        m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "javascript_enabled").with("enable", javascript));
        m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "web_security_disabled").with("disabled", false));
        m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "file_access_from_file_urls").with("enabled", false));
        m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "plugins_enabled").with("enable", true));
        m.send(PluginMessage::new(CLASS_MEDIA, "enable_media_plugin_debugging").with("enable", false));
        if !browser.user_agent.is_empty() {
            m.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "set_user_agent").with("user_agent", browser.user_agent.as_str()));
        }
        // LLViewerMediaImpl::initializePlugin (indra/newview/llviewermedia.cpp):
        // the plugin writes `host:port` itself, so an IPv6 host goes in
        // brackets
        let (host, port) = match &browser.proxy {
            Some((host, port)) if host.contains(':') => (format!("[{host}]"), *port),
            Some((host, port)) => (host.clone(), *port),
            None => (String::new(), 0),
        };
        m.send(
            PluginMessage::new(CLASS_MEDIA_BROWSER, "proxy_setup")
                .with("enable", browser.proxy.is_some())
                .with("host", host.as_str())
                .with("port", i32::from(port)),
        );
        m.send(
            PluginMessage::new(CLASS_MEDIA, "init")
                .with("target", target)
                .with("factor", browser.zoom_factor),
        );
        Ok(m)
    }

    fn send(&mut self, m: PluginMessage) {
        self.queue.push_back(m);
    }

    pub fn status(&self) -> MediaStatus {
        self.status
    }

    /// Whether a page ended with [`PageStop::NoSandbox`] did so because of
    /// the plugins, not of the system: they are older than Aurora's pack 4.
    pub fn plugins_too_old(&self) -> bool {
        self.process.plugins_too_old()
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn is_running(&self) -> bool {
        self.process.is_running()
    }

    /// The system id of the plugin process (SLPlugin) while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.process.pid()
    }

    pub fn cpu_usage(&self) -> f64 {
        self.process.cpu_usage
    }

    pub fn take_events(&mut self) -> Vec<MediaEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn priority(&self) -> Priority {
        self.priority
    }

    pub fn full_size(&self) -> (i32, i32) {
        (self.full_width, self.full_height)
    }

    pub fn media_size(&self) -> (i32, i32) {
        match self.shown {
            Some(shown) if self.media_width > 0 && self.media_height > 0 => shown,
            _ => (self.media_width, self.media_height),
        }
    }

    /// The absolute address of the link under the pointer, for a context
    /// menu's "copy link": the plugin forwards no right click to CEF
    /// (media_plugin_cef.cpp: the viewer shows its own menu), so the page
    /// cannot say which link was clicked. It comes from CEF's status text
    /// (link_from_status), so it follows the last mouse move the plugin has
    /// answered, and a new page drops it until the pointer moves again.
    pub fn hovered_link(&self) -> Option<&str> {
        self.hovered_link.as_deref()
    }

    /// Texture size as LL allocates it (power of two).
    pub fn texture_size(&self) -> (i32, i32) {
        let (width, height) = match self.shown {
            Some(shown) if self.texture_width > 0 && self.texture_height > 0 => shown,
            _ => (self.texture_width, self.texture_height),
        };
        (next_power_of_2(width), next_power_of_2(height))
    }

    pub fn idle(&mut self) {
        self.process.idle();
        if let Some(err) = self.process.error() {
            if !self.failed {
                self.failed = true;
                self.events.push(match self.process.stopped() {
                    Some(stop) => MediaEvent::PageStopped(stop),
                    // the browser says its texture's format once it runs
                    None if self.plugin_name == WEB_PLUGIN && !self.texture_params_received => {
                        MediaEvent::PageStopped(PageStop::NotStarted)
                    }
                    None => MediaEvent::PluginFailed(err.to_string()),
                });
            }
            return;
        }
        for m in self.process.take_messages() {
            self.receive(m);
        }
        if let Some(response) = self.file_picker.as_ref().and_then(FilePicker::poll) {
            self.file_picker = None;
            self.process.send(&response);
        }
        if self.media_width == -1 || !self.texture_params_received || !self.process.is_running() {
            // can't process a size change at this time
        } else if self.requested_media_width != self.media_width || self.requested_media_height != self.media_height {
            self.start_size_change();
        }
        if self.process.is_running() {
            while let Some(m) = self.queue.pop_front() {
                if m.name == "load_uri" && !self.process.page_allowed() {
                    // not yet: the browser's sandbox was not seen (Linux)
                    self.queue.push_front(m);
                    break;
                }
                self.process.send(&m);
            }
        }
    }

    fn start_size_change(&mut self) {
        self.requested_texture_height = self.requested_media_height;
        if self.padding < 0 {
            // negative values: the plugin wants a power of 2
            self.requested_texture_width = next_power_of_2(self.requested_media_width);
        } else {
            self.requested_texture_width = self.requested_media_width;
            if self.padding > 1 {
                let mut rowbytes = self.requested_texture_width * self.depth;
                let pad = rowbytes % self.padding;
                if pad != 0 {
                    rowbytes += self.padding - pad;
                }
                if self.depth > 0 && rowbytes % self.depth == 0 {
                    self.requested_texture_width = rowbytes / self.depth;
                }
            }
        }
        let depth = self.depth.max(1) as usize;
        // plus an extra line of padding, just in case
        let newsize = (self.requested_texture_width.max(1) as usize) * (self.requested_texture_height.max(1) as usize + 1) * depth;
        if newsize != self.shm_size {
            if let Some(old) = self.shm_name.take() {
                self.process.remove_shared_memory(&old);
            }
            self.shm_size = newsize;
            self.shm_name = self.process.add_shared_memory(newsize);
        }
        self.texture_width = -1;
        self.texture_height = -1;
        self.media_width = -1;
        self.media_height = -1;
        self.dirty = None;
        // sent directly: jumps ahead of the queue
        let m = PluginMessage::new(CLASS_MEDIA, "size_change")
            .with("name", self.shm_name.clone().unwrap_or_default())
            .with("width", self.requested_media_width)
            .with("height", self.requested_media_height)
            .with("texture_width", self.requested_texture_width)
            .with("texture_height", self.requested_texture_height)
            .with("background_r", 1.0)
            .with("background_g", 1.0)
            .with("background_b", 1.0)
            .with("background_a", 1.0);
        self.process.send(&m);
    }

    /// setSize: 0 = natural / default size.
    pub fn set_size(&mut self, width: i32, height: i32) {
        if width > 0 && height > 0 {
            self.set_width = width;
            self.set_height = height;
        } else {
            self.set_width = -1;
            self.set_height = -1;
        }
        self.set_size_internal();
    }

    fn set_size_internal(&mut self) {
        if self.set_width > 0 && self.set_height > 0 {
            self.requested_media_width = self.set_width;
            self.requested_media_height = self.set_height;
        } else if self.natural_width > 0 && self.natural_height > 0 {
            self.requested_media_width = self.natural_width;
            self.requested_media_height = self.natural_height;
        } else {
            self.requested_media_width = self.default_width;
            self.requested_media_height = self.default_height;
        }
        self.full_width = self.requested_media_width;
        self.full_height = self.requested_media_height;
        if self.allow_downsample && matches!(self.priority, Priority::Slideshow | Priority::Low) {
            while self.requested_media_width > self.low_priority_size_limit || self.requested_media_height > self.low_priority_size_limit {
                self.requested_media_width /= 2;
                self.requested_media_height /= 2;
            }
        }
        if self.auto_scale {
            self.requested_media_width = next_power_of_2(self.requested_media_width);
            self.requested_media_height = next_power_of_2(self.requested_media_height);
        }
        self.requested_media_width = self.requested_media_width.min(2048);
        self.requested_media_height = self.requested_media_height.min(2048);
        if self.plugin_name == GSTREAMER_PLUGIN {
            let (drawn_width, shown_width) = gstreamer_side(self.requested_media_width);
            let (drawn_height, shown_height) = gstreamer_side(self.requested_media_height);
            self.requested_media_width = drawn_width;
            self.requested_media_height = drawn_height;
            let shown = Some((shown_width, shown_height)).filter(|&s| s != (drawn_width, drawn_height));
            if shown != self.shown {
                self.shown = shown;
                // the plugin may have nothing new to draw: show its picture
                // again at the new size
                self.dirty = Some(Rect {
                    left: 0,
                    top: drawn_height,
                    right: drawn_width,
                    bottom: 0,
                });
            }
        }
    }

    pub fn set_auto_scale(&mut self, auto_scale: bool) {
        if auto_scale != self.auto_scale {
            self.auto_scale = auto_scale;
            self.set_size_internal();
        }
    }

    pub fn set_low_priority_size_limit(&mut self, size: i32) {
        let size = next_power_of_2(size.max(1));
        if size != self.low_priority_size_limit {
            self.low_priority_size_limit = size;
            self.set_size_internal();
        }
    }

    pub fn set_priority(&mut self, p: Priority) {
        if p == self.priority {
            return;
        }
        self.priority = p;
        self.send(PluginMessage::new(CLASS_MEDIA, "set_priority").with("priority", p.as_str()));
        self.process.set_sleep_time(p.sleep_time(), false);
        self.set_size_internal();
    }

    /// textureValid
    pub fn texture_valid(&self) -> bool {
        self.texture_params_received
            && self.texture_width > 0
            && self.texture_height > 0
            && self.media_width > 0
            && self.media_height > 0
            && self.requested_media_width == self.media_width
            && self.requested_media_height == self.media_height
            && self.shm_name.as_deref().and_then(|n| self.process.shared_memory(n)).is_some()
    }

    /// Dirty rectangle since the last `reset_dirty`.
    pub fn dirty(&self) -> Option<Rect> {
        self.dirty
    }

    pub fn reset_dirty(&mut self) {
        self.dirty = None;
    }

    pub fn frame(&self) -> Option<Frame<'_>> {
        if !self.texture_valid() {
            return None;
        }
        let shm = self.process.shared_memory(self.shm_name.as_deref()?)?;
        if self.depth != 4 {
            return None;
        }
        let (shown_width, shown_height) = self.shown.unwrap_or((self.media_width, self.media_height));
        Some(Frame {
            media_width: self.media_width as u32,
            media_height: self.media_height as u32,
            shown_width: shown_width as u32,
            shown_height: shown_height as u32,
            texture_width: self.texture_width as u32,
            texture_height: self.texture_height as u32,
            bottom_up: self.coords_opengl,
            rgba: self.format == GL_RGBA,
            data: shm.bytes(),
        })
    }

    // ---------------------------------------------------------------- input

    /// Mouse event; `x`, `y` in media pixels, y from the top.
    pub fn mouse_event(&mut self, ev: MouseEvent, button: i32, x: i32, y: i32, mods: Modifiers) {
        let name = match ev {
            MouseEvent::Down => "down",
            MouseEvent::Up => "up",
            MouseEvent::Move => "move",
            MouseEvent::DoubleClick => "double_click",
        };
        // the incoming coordinates are top-down already; LL flips OpenGL
        // style ones for plugins not asking for OpenGL coordinates
        let m = PluginMessage::new(CLASS_MEDIA, "mouse_event")
            .with("event", name)
            .with("button", button)
            .with("x", x)
            .with("y", y)
            .with("modifiers", mods.translate());
        self.send(m);
    }

    pub fn scroll_event(&mut self, x: i32, y: i32, clicks_x: i32, clicks_y: i32, mods: Modifiers) {
        self.send(
            PluginMessage::new(CLASS_MEDIA, "scroll_event")
                .with("x", x)
                .with("y", y)
                .with("clicks_x", clicks_x)
                .with("clicks_y", clicks_y)
                .with("modifiers", mods.translate()),
        );
    }

    /// Windows native key data: the message (WM_KEYDOWN / WM_KEYUP / WM_CHAR),
    /// wParam and lParam, each as a 4-byte big-endian binary (ll_sd_from_U32).
    pub fn native_key_data(msg: u32, wparam: u32, lparam: u32) -> Llsd {
        let mut m = Llsd::new_map();
        m.insert("msg", Llsd::Binary(msg.to_be_bytes().to_vec()));
        m.insert("w_param", Llsd::Binary(wparam.to_be_bytes().to_vec()));
        m.insert("l_param", Llsd::Binary(lparam.to_be_bytes().to_vec()));
        m
    }

    /// macOS native key data, as LLWindowMacOSX::getNativeKeyData
    /// (indra/llwindow/llwindowmacosx.cpp): the NSEvent's type (10 key down,
    /// 11 key up), its Cocoa modifier flags, its key code (kVK_*), its first
    /// character and first character without modifiers (absent when there
    /// is none), and whether it repeats.
    pub fn native_key_data_mac(event_type: u32, modifiers: u32, keycode: u32, chars: u32, unmodified: u32, repeat: bool) -> Llsd {
        let unit = |c: u32| if c == 0 { Llsd::Undef } else { Llsd::Integer(c as i32) };
        let mut m = Llsd::new_map();
        m.insert("event_type", Llsd::Integer(event_type as i32));
        m.insert("event_modifiers", Llsd::Integer(modifiers as i32));
        m.insert("event_keycode", Llsd::Integer(keycode as i32));
        m.insert("event_chars", unit(chars));
        m.insert("event_umodchars", unit(unmodified));
        m.insert("event_isrepeat", Llsd::Boolean(repeat));
        m
    }

    /// Linux native key data, as LLWindowSDL::getNativeKeyData of the SDL2
    /// build (indra/llwindow/llwindowsdl.cpp, llwindowsdl2.cpp before
    /// Firestorm's SDL rename): the SDL keycode (or the typed
    /// UTF-16 unit), its Windows virtual key, the GDK-like modifier mask
    /// (shift 1, control 4, alt 8) and the kind of input.
    pub fn native_key_data_sdl(virtual_key: u32, virtual_key_win: u32, modifiers: u32, input_type: &str) -> Llsd {
        let mut m = Llsd::new_map();
        m.insert("virtual_key", Llsd::Integer(virtual_key as i32));
        m.insert("virtual_key_win", Llsd::Integer(virtual_key_win as i32));
        m.insert("modifiers", Llsd::Integer(modifiers as i32));
        m.insert("input_type", Llsd::String(input_type.into()));
        m
    }

    pub fn key_event(&mut self, ev: KeyEvent, key: i32, mods: Modifiers, native: Llsd) {
        let name = match ev {
            KeyEvent::Down => "down",
            KeyEvent::Up => "up",
            KeyEvent::Repeat => "repeat",
        };
        self.send(
            PluginMessage::new(CLASS_MEDIA, "key_event")
                .with("event", name)
                .with("key", key)
                .with("modifiers", mods.translate())
                .with("native_key_data", native),
        );
    }

    pub fn text_input(&mut self, text: &str, mods: Modifiers, native: Llsd) {
        self.send(
            PluginMessage::new(CLASS_MEDIA, "text_event")
                .with("text", text)
                .with("modifiers", mods.translate())
                .with("native_key_data", native),
        );
    }

    pub fn focus(&mut self, focused: bool) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "focus").with("focused", focused));
    }

    /// An Edit menu command on the focused page (LLPluginClassMedia::undo,
    /// redo, cut, copy, paste, selectAll in
    /// indra/llplugin/llpluginclassmedia.cpp): the CEF plugin runs it in the
    /// page, with the system clipboard.
    pub fn edit(&mut self, cmd: EditCommand) {
        self.send(PluginMessage::new(CLASS_MEDIA, cmd.message()));
    }

    // ------------------------------------------------------------ navigation

    /// LLPluginClassMedia::setCookie: a cookie in the browser's store (the
    /// OpenID cookie of the web profiles).
    pub fn set_cookie(&mut self, c: &Cookie) {
        self.send(
            PluginMessage::new(CLASS_MEDIA, "set_cookie")
                .with("uri", c.uri.as_str())
                .with("name", c.name.as_str())
                .with("value", c.value.as_str())
                .with("domain", c.domain.as_str())
                .with("path", c.path.as_str())
                .with("httponly", c.httponly)
                .with("secure", c.secure),
        );
    }

    /// The page at `uri`, or the video or sound for a player.
    pub fn load_uri(&mut self, uri: &str) {
        let page = self.player.as_mut().map(|player| player.load(uri));
        if page.is_some() {
            // the new page's first report is news, whatever it says
            self.status = MediaStatus::None;
        }
        self.send(PluginMessage::new(CLASS_MEDIA, "load_uri").with("uri", page.as_deref().unwrap_or(uri)));
    }

    /// Time-based media (video and sound), which pauses and has a length,
    /// not a web page.
    pub fn is_time_media(&self) -> bool {
        self.player.is_some() || self.plugin_name != WEB_PLUGIN
    }

    /// Whether this plugin is the one `host` asks for.
    pub fn is_for(&self, host: MediaHost) -> bool {
        self.plugin_name == host.plugin && self.player.is_some() == host.player
    }

    pub fn browse_stop(&mut self) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "browse_stop"));
    }

    pub fn browse_reload(&mut self, ignore_cache: bool) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "browse_reload").with("ignore_cache", ignore_cache));
    }

    pub fn browse_forward(&mut self) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "browse_forward"));
    }

    pub fn browse_back(&mut self) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "browse_back"));
    }

    pub fn set_page_zoom(&mut self, factor: f64) {
        self.send(PluginMessage::new(CLASS_MEDIA_BROWSER, "set_page_zoom_factor").with("factor", factor));
    }

    // ------------------------------------------------------------ media_time

    pub fn stop(&mut self) {
        self.transport(Player::stop, || PluginMessage::new(CLASS_MEDIA_TIME, "stop"));
    }

    pub fn start(&mut self, rate: f64) {
        self.transport(
            |p| p.start(rate),
            || PluginMessage::new(CLASS_MEDIA_TIME, "start").with("rate", rate),
        );
    }

    pub fn pause(&mut self) {
        self.transport(Player::pause, || PluginMessage::new(CLASS_MEDIA_TIME, "pause"));
    }

    pub fn seek(&mut self, time: f64) {
        self.transport(|p| p.seek(time), || PluginMessage::new(CLASS_MEDIA_TIME, "seek").with("time", time));
    }

    pub fn set_loop(&mut self, looping: bool) {
        self.transport(
            |p| p.set_loop(looping),
            || PluginMessage::new(CLASS_MEDIA_TIME, "set_loop").with("loop", looping),
        );
    }

    /// An order for the player's page, or for a video plugin.
    fn transport(&mut self, page: impl FnOnce(&mut Player) -> Option<String>, plugin: impl FnOnce() -> PluginMessage) {
        match self.player.as_mut() {
            Some(player) => {
                let script = page(player);
                self.run_script(script);
            }
            None => self.send(plugin()),
        }
    }

    /// Runs a script in the player's page, never in another one.
    fn run_script(&mut self, script: Option<String>) {
        if let Some(code) = script.filter(|_| self.player.is_some()) {
            self.send(PluginMessage::new(CLASS_MEDIA, "execute_javascript").with("code", code));
        }
    }

    /// Volume 0..1 (sent only when it changes: true then).
    pub fn set_volume(&mut self, volume: f32) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(stream) = self.stream_volume.as_mut() {
            stream.set(volume);
        }
        let changed = volume_changed(self.requested_volume, volume);
        if changed {
            self.requested_volume = volume;
            self.send(PluginMessage::new(CLASS_MEDIA_TIME, "set_volume").with("volume", volume as f64));
        }
        changed
    }

    /// Apply a volume even without another media frame: a native-window
    /// audio override, or a page that is not drawn.
    pub fn set_volume_immediate(&mut self, volume: f32) {
        if !self.set_volume(volume) {
            return;
        }
        self.idle();
        // idle drains our command queue into the process's socket buffer
        // after its transport tick. Flush that buffer without a frame delay.
        self.process.idle();
    }

    pub fn shutdown(&mut self) {
        self.process.shutdown();
    }

    // -------------------------------------------------------------- receive

    fn receive(&mut self, m: PluginMessage) {
        match m.class.as_str() {
            CLASS_MEDIA => self.receive_media(m),
            CLASS_MEDIA_BROWSER => self.receive_browser(m),
            _ => {}
        }
    }

    fn receive_media(&mut self, m: PluginMessage) {
        match m.name.as_str() {
            "texture_params" => {
                self.depth = m.s32("depth");
                self.format = m.u32_hex("format");
                self.coords_opengl = m.boolean("coords_opengl");
                self.default_width = m.s32("default_width");
                self.default_height = m.s32("default_height");
                self.allow_downsample = m.boolean("allow_downsample");
                self.padding = m.s32("padding");
                self.set_size_internal();
                self.texture_params_received = true;
            }
            "updated" => {
                if m.has("left") {
                    let mut r = Rect {
                        left: m.s32("left"),
                        top: m.s32("top"),
                        right: m.s32("right"),
                        bottom: m.s32("bottom"),
                    };
                    // top and bottom may be switched (vertical flip)
                    if r.top < r.bottom {
                        std::mem::swap(&mut r.top, &mut r.bottom);
                    }
                    self.dirty = Some(match self.dirty {
                        Some(d) => d.union(r),
                        None => r,
                    });
                    self.events.push(MediaEvent::ContentUpdated);
                }
                let mut time_updated = false;
                if m.has("current_time") {
                    self.current_time = m.real("current_time");
                    time_updated = true;
                }
                if m.has("duration") {
                    self.duration = m.real("duration");
                    time_updated = true;
                }
                if m.has("current_rate") {
                    self.current_rate = m.real("current_rate");
                }
                if m.has("loaded_duration") {
                    self.loaded_duration = m.real("loaded_duration");
                    time_updated = true;
                } else {
                    self.loaded_duration = self.duration;
                }
                if time_updated {
                    self.events.push(MediaEvent::TimeDurationUpdated);
                }
            }
            "media_status" => {
                self.status = match m.string("status").as_str() {
                    "loading" => MediaStatus::Loading,
                    "loaded" => MediaStatus::Loaded,
                    "error" => MediaStatus::Error,
                    "playing" => MediaStatus::Playing,
                    "paused" => MediaStatus::Paused,
                    "done" => MediaStatus::Done,
                    _ => MediaStatus::None,
                };
                self.events.push(MediaEvent::StatusChanged(self.status));
            }
            "size_change_request" => {
                self.natural_width = m.s32("width");
                self.natural_height = m.s32("height");
                self.set_size_internal();
            }
            "size_change_response" => {
                self.texture_width = m.s32("texture_width");
                self.texture_height = m.s32("texture_height");
                self.media_width = m.s32("width");
                self.media_height = m.s32("height");
                self.dirty = None;
                self.events.push(MediaEvent::SizeChanged);
            }
            "cursor_changed" => {
                self.cursor = m.string("name");
                self.events.push(MediaEvent::CursorChanged(self.cursor.clone()));
            }
            "name_text" if self.player.is_some() => {
                let title = m.string("name");
                let Some((report, order)) = self.player.as_mut().and_then(|p| p.report(&title)) else {
                    return;
                };
                self.run_script(order);
                if self.status != report.status {
                    self.status = report.status;
                    self.events.push(MediaEvent::StatusChanged(self.status));
                }
                self.current_time = report.time;
                self.duration = report.duration;
                self.loaded_duration = report.duration;
                self.events.push(MediaEvent::TimeDurationUpdated);
            }
            "name_text" => {
                self.history_back = m.boolean("history_back_available");
                self.history_forward = m.boolean("history_forward_available");
                self.media_name = m.string("name");
                self.events.push(MediaEvent::NameChanged(self.media_name.clone()));
            }
            "tooltip_text" => self.hover_text = m.string("tooltip"),
            "pick_file" => {
                if self.file_picker.is_none() {
                    match FilePicker::open(m.boolean("multiple_files")) {
                        Ok(picker) => self.file_picker = Some(picker),
                        Err(e) => {
                            log::warn!("media: cannot open file picker: {e}");
                            self.process.send(&crate::file_picker::response(Vec::new()));
                        }
                    }
                }
            }
            "auth_request" => {
                let r = PluginMessage::new(CLASS_MEDIA, "auth_response")
                    .with("ok", false)
                    .with("username", "")
                    .with("password", "")
                    .with("blocking_response", true);
                self.process.send(&r);
            }
            "debug_message" => self.events.push(MediaEvent::DebugMessage(m.string("message_text"))),
            "file_download" => {
                // Downloads are not implemented. Release CEF's blocking
                // callback without choosing a save destination.
                self.process.send(&crate::file_picker::response(Vec::new()));
            }
            _ => {}
        }
    }

    fn receive_browser(&mut self, mut m: PluginMessage) {
        // the player's own page is no address: the viewer knows the media's
        if let Some(player) = &self.player
            && matches!(m.name.as_str(), "navigate_begin" | "navigate_complete" | "location_changed")
        {
            m = m.with("uri", player.url());
        }
        match m.name.as_str() {
            "navigate_begin" => {
                // the old page's link is gone; the new page's comes with the
                // next mouse move. Only the main frame starts this
                // (dullahan's OnLoadStart), where location_changed also
                // follows the address of every child frame.
                self.hovered_link = None;
                self.events.push(MediaEvent::NavigateBegin(m.string("uri")));
            }
            "navigate_complete" => {
                let uri = m.string("uri");
                self.history_back = m.boolean("history_back_available");
                self.history_forward = m.boolean("history_forward_available");
                if !uri.is_empty() {
                    self.location = uri.clone();
                }
                self.events.push(MediaEvent::NavigateComplete {
                    uri,
                    code: m.s32("result_code"),
                });
            }
            "progress" => {
                self.progress = m.s32("percent");
                self.events.push(MediaEvent::Progress(self.progress));
            }
            "status_text" => {
                self.status_text = m.string("status");
                self.hovered_link = link_from_status(&self.status_text).map(str::to_owned);
                self.events.push(MediaEvent::StatusText(self.status_text.clone()));
            }
            "location_changed" => {
                self.location = m.string("uri");
                self.events.push(MediaEvent::LocationChanged(self.location.clone()));
            }
            "click_href" => self.events.push(MediaEvent::ClickLinkHref {
                url: m.string("uri"),
                target: m.string("target"),
            }),
            "click_nofollow" => self.events.push(MediaEvent::ClickLinkNoFollow {
                url: m.string("uri"),
                nav_type: m.string("nav_type"),
            }),
            "navigate_error_page" => self.events.push(MediaEvent::NavigateErrorPage(m.s32("status_code"))),
            // Windows, from Aurora's own pack: without a page process there
            // is no page; one that ended by itself leaves its last picture
            "render_process_gone" if m.boolean("could_not_start") => self.process.no_page_process(),
            "render_process_gone" => log::warn!("media: a page process ended ({:#x})", m.s32("error_code")),
            "close_request" => self.events.push(MediaEvent::CloseRequest),
            "link_hovered" => self.hover_text = m.string("title"),
            _ => {}
        }
    }
}

impl Drop for MediaPlugin {
    fn drop(&mut self) {
        self.process.shutdown();
    }
}

/// The plugin of web pages: the browser.
const WEB_PLUGIN: &str = "media_plugin_cef";

/// What shows a media: a plugin, and whether the browser plays the media in
/// a page of ours (player.rs) instead of opening its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaHost {
    pub plugin: &'static str,
    pub player: bool,
}

impl MediaHost {
    /// The browser, for a web page.
    pub const BROWSER: MediaHost = MediaHost {
        plugin: WEB_PLUGIN,
        player: false,
    };
    /// The browser, for a video or a sound.
    pub const PLAYER: MediaHost = MediaHost {
        plugin: WEB_PLUGIN,
        player: true,
    };

    const fn video_plugin(plugin: &'static str) -> MediaHost {
        MediaHost { plugin, player: false }
    }
}

/// Whether the browser plays video and sound, not a video plugin: always on
/// Windows, whose media plugins pack has no LibVLC from version 5 on. The
/// Second Life viewer and Firestorm play them with LibVLC, and with the
/// system's GStreamer on Linux: Aurora still does on macOS and on Linux,
/// where `AURORA_BROWSER_PLAYER=1` tries the browser.
pub fn browser_plays_video() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(windows) || *ASKED.get_or_init(|| std::env::var_os("AURORA_BROWSER_PLAYER").is_some_and(|v| v == "1"))
}

/// The Legacy Viewer's MIME table of a system: mime_types.xml (Windows),
/// mime_types_linux.xml, mime_types_mac.xml.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MimeTable {
    Windows,
    Linux,
    Mac,
}

const MIME_TABLE: MimeTable = if cfg!(target_os = "linux") {
    MimeTable::Linux
} else if cfg!(target_os = "macos") {
    MimeTable::Mac
} else {
    MimeTable::Windows
};

/// What shows a MIME type (LLMIMETypes::implType over the system's
/// mime_types table): unknown types go to the browser.
pub fn host_for_mime(mime: &str) -> MediaHost {
    host_for_mime_on(mime, MIME_TABLE, browser_plays_video())
}

fn host_for_mime_on(mime: &str, table: MimeTable, browser_plays: bool) -> MediaHost {
    let mime = mime.trim().to_ascii_lowercase();
    if browser_plays {
        // every video and sound of the three tables, and the playlists of
        // live streams, which Chromium plays too
        const PLAYED: [&str; 4] = [
            "application/octet-stream",
            "application/ogg",
            "application/vnd.apple.mpegurl",
            "application/x-mpegurl",
        ];
        let played = mime.starts_with("video/") || mime.starts_with("audio/") || PLAYED.contains(&mime.as_str());
        return if played { MediaHost::PLAYER } else { MediaHost::BROWSER };
    }
    let linux = table == MimeTable::Linux;
    let video = MediaHost::video_plugin(if linux { GSTREAMER_PLUGIN } else { "media_plugin_libvlc" });
    // the Windows table sends these to the browser, the Linux and macOS
    // ones to their video plugin
    const CEF_ON_WINDOWS: [&str; 3] = ["application/ogg", "audio/mid", "video/x-ms-wmv"];
    if mime == "application/smil" || (table == MimeTable::Windows && CEF_ON_WINDOWS.contains(&mime.as_str())) {
        return MediaHost::BROWSER;
    }
    if mime.starts_with("video/")
        || mime.starts_with("audio/")
        || mime == "application/octet-stream"
        || mime == "rtsp"
        || (table != MimeTable::Windows && mime == "application/ogg")
        || (!linux && mime == "libvlc")
    {
        return video;
    }
    MediaHost::BROWSER
}

/// Media type from the URL alone (navigateInternal): data / file / about
/// pages are HTML, other non-HTTP schemes are their own key (rtsp → VLC).
/// None: an HTTP(S) URL whose type must be discovered (HEAD request).
pub fn mime_from_scheme(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let scheme = match lower.find(':') {
        Some(i) if i > 1 && lower[..i].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-') => &lower[..i],
        _ => return None,
    };
    match scheme {
        "http" | "https" | "" => None,
        "data" | "file" | "about" => Some("text/html".into()),
        other => Some(other.to_string()),
    }
}

/// The link address in a `status_text` message, or None. CEF's
/// OnStatusMessage (dullahan_browser_client.cpp) is Chromium's target URL:
/// the full address of the link under the pointer, and an empty text once the
/// pointer leaves it. Only an absolute URL counts, so that no other status
/// ("Loading…") is ever offered as a link; a `javascript:` address only means
/// something inside its page and is left out. The scheme takes two letters at
/// least, like mime_from_scheme, so that a Windows path is not one.
fn link_from_status(status: &str) -> Option<&str> {
    let link = status.trim();
    // a URL Chromium formats has its spaces escaped
    if link.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = link.split_once(':')?;
    let scheme_ok = scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok || rest.is_empty() || scheme.eq_ignore_ascii_case("javascript") {
        return None;
    }
    // the schemes that always name a host have one
    let needs_host = ["http", "https", "ftp", "ws", "wss"].iter().any(|s| scheme.eq_ignore_ascii_case(s));
    let has_host = rest
        .strip_prefix("//")
        .is_some_and(|host| !host.is_empty() && !host.starts_with('/'));
    (has_host || !needs_host).then_some(link)
}

/// Suppress insignificant slider/roll-off changes, but always deliver exact
/// silence and restoration, even at a gain below the normal IPC threshold.
fn volume_changed(previous: f32, next: f32) -> bool {
    (next == 0.0) != (previous == 0.0) || (next - previous).abs() > 0.001
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gstreamer_plugin_is_asked_for_sizes_it_can_draw() {
        // the sizes it draws right are asked for as they are
        for side in [1, 2, 256, 512, 1024] {
            assert_eq!(gstreamer_side(side), (side, side));
        }
        // the others are drawn at the power of two above, 1024 at most, and
        // keep their size on the face
        assert_eq!(gstreamer_side(300), (512, 300));
        assert_eq!(gstreamer_side(576), (1024, 576));
        assert_eq!(gstreamer_side(720), (1024, 720));
        assert_eq!(gstreamer_side(1080), (1024, 1080));
        assert_eq!(gstreamer_side(1280), (1024, 1280));
        assert_eq!(gstreamer_side(1920), (1024, 1920));
        // a side that fills its texture (Auto Scale) needs no scaling
        assert_eq!(gstreamer_side(2048), (1024, 1024));
        // no size yet
        assert_eq!(gstreamer_side(0), (0, 0));
        assert_eq!(gstreamer_side(-1), (-1, -1));
        for asked in 1..=2048 {
            let (drawn, shown) = gstreamer_side(asked);
            // the plugin's step is a whole number, and covers its picture
            assert_eq!(GSTREAMER_PICTURE / drawn * drawn, GSTREAMER_PICTURE);
            // the same part of the texture is filled as the media asks for
            assert_eq!(shown * next_power_of_2(asked), asked * next_power_of_2(shown));
            // near enough for two neighbours to give each pixel (picture.rs)
            assert!(drawn <= 2 * shown && shown <= 2 * drawn);
        }
    }

    #[test]
    fn minimized_mute_reaches_plugins_even_at_a_tiny_volume() {
        assert!(volume_changed(0.0005, 0.0));
        assert!(volume_changed(0.0, 0.0005));
        assert!(!volume_changed(0.0, 0.0));
        assert!(!volume_changed(0.5, 0.5005));
        assert!(volume_changed(0.5, 0.6));
    }

    #[test]
    fn edit_commands_are_the_messages_the_cef_plugin_reads() {
        // MediaPluginCEF::receiveMessage, indra/media_plugins/cef/media_plugin_cef.cpp
        assert_eq!(EditCommand::Undo.message(), "edit_undo");
        assert_eq!(EditCommand::Redo.message(), "edit_redo");
        assert_eq!(EditCommand::Cut.message(), "edit_cut");
        assert_eq!(EditCommand::Copy.message(), "edit_copy");
        assert_eq!(EditCommand::Paste.message(), "edit_paste");
        assert_eq!(EditCommand::SelectAll.message(), "edit_select_all");
    }

    #[test]
    fn hovered_link_is_an_absolute_url_from_the_status_text() {
        assert_eq!(link_from_status("https://example.com/a?b=c#d"), Some("https://example.com/a?b=c#d"));
        assert_eq!(link_from_status("  http://example.com/  "), Some("http://example.com/"));
        assert_eq!(link_from_status("HTTPS://Example.com"), Some("HTTPS://Example.com"));
        assert_eq!(
            link_from_status("secondlife:///app/agent/00000000-0000-0000-0000-000000000000/about"),
            Some("secondlife:///app/agent/00000000-0000-0000-0000-000000000000/about")
        );
        assert_eq!(link_from_status("mailto:someone@example.com"), Some("mailto:someone@example.com"));
        assert_eq!(link_from_status("data:text/plain,hi"), Some("data:text/plain,hi"));
        assert_eq!(link_from_status("file:///C:/page.html"), Some("file:///C:/page.html"));
        assert_eq!(link_from_status("about:blank"), Some("about:blank"));
        // the pointer left the link
        assert_eq!(link_from_status(""), None);
        assert_eq!(link_from_status("   "), None);
        // other status texts
        assert_eq!(link_from_status("Loading…"), None);
        assert_eq!(link_from_status("Waiting for example.com…"), None);
        assert_eq!(link_from_status("Downloading: 50%"), None);
        assert_eq!(link_from_status("example.com/page"), None);
        assert_eq!(link_from_status("C:\\page.html"), None);
        assert_eq!(link_from_status("1a:b"), None);
        assert_eq!(link_from_status("https:"), None);
        assert_eq!(link_from_status("https:example.com"), None);
        assert_eq!(link_from_status("https:///path"), None);
        assert_eq!(link_from_status("javascript:void(0)"), None);
        assert_eq!(link_from_status("JavaScript:alert(1)"), None);
    }

    #[test]
    fn video_and_sound_play_in_the_browser_on_windows() {
        let host = |m| host_for_mime_on(m, MimeTable::Windows, true);
        for mime in [
            "video/mp4",
            "Video/WebM ",
            "video/x-ms-wmv",
            "audio/mpeg",
            "audio/mid",
            "application/ogg",
            "application/octet-stream",
            "application/vnd.apple.mpegurl",
        ] {
            assert_eq!(host(mime), MediaHost::PLAYER, "{mime}");
        }
        for mime in [
            "text/html",
            "image/png",
            "application/pdf",
            "application/smil",
            "none/none",
            "rtsp",
            "",
        ] {
            assert_eq!(host(mime), MediaHost::BROWSER, "{mime}");
        }
        // LibVLC is never asked for there
        assert!(!cfg!(windows) || host_for_mime("video/mp4") == MediaHost::PLAYER);
    }

    #[test]
    fn mime_routing() {
        let windows = |m| host_for_mime_on(m, MimeTable::Windows, false).plugin;
        assert_eq!(windows("text/html"), "media_plugin_cef");
        assert_eq!(windows("video/mp4"), "media_plugin_libvlc");
        assert_eq!(windows("audio/mpeg"), "media_plugin_libvlc");
        assert_eq!(windows("video/x-ms-wmv"), "media_plugin_cef");
        assert_eq!(windows("rtsp"), "media_plugin_libvlc");
        assert_eq!(mime_from_scheme("rtsp://x/y").as_deref(), Some("rtsp"));
        assert_eq!(mime_from_scheme("https://x/y"), None);
        assert_eq!(mime_from_scheme("www.example.com"), None);
        assert_eq!(mime_from_scheme("data:text/html,hi").as_deref(), Some("text/html"));
    }

    #[test]
    fn mime_routing_on_linux_follows_mime_types_linux_xml() {
        let linux = |m| host_for_mime_on(m, MimeTable::Linux, false).plugin;
        assert_eq!(linux("text/html"), "media_plugin_cef");
        assert_eq!(linux("video/mp4"), "media_plugin_gstreamer");
        assert_eq!(linux("audio/mpeg"), "media_plugin_gstreamer");
        assert_eq!(linux("video/x-ms-wmv"), "media_plugin_gstreamer");
        assert_eq!(linux("application/ogg"), "media_plugin_gstreamer");
        assert_eq!(linux("audio/mid"), "media_plugin_gstreamer");
        assert_eq!(linux("application/smil"), "media_plugin_cef");
        assert_eq!(linux("rtsp"), "media_plugin_gstreamer");
        assert_eq!(linux("libvlc"), "media_plugin_cef");
    }

    #[test]
    fn mime_routing_on_macos_follows_mime_types_mac_xml() {
        let mac = |m| host_for_mime_on(m, MimeTable::Mac, false).plugin;
        assert_eq!(mac("text/html"), "media_plugin_cef");
        assert_eq!(mac("video/mp4"), "media_plugin_libvlc");
        // the three types the Windows table gives the browser
        assert_eq!(mac("video/x-ms-wmv"), "media_plugin_libvlc");
        assert_eq!(mac("application/ogg"), "media_plugin_libvlc");
        assert_eq!(mac("audio/mid"), "media_plugin_libvlc");
        assert_eq!(mac("application/smil"), "media_plugin_cef");
        assert_eq!(mac("libvlc"), "media_plugin_libvlc");
    }

    #[test]
    fn command_counts_as_control_in_the_modifiers() {
        let command = Modifiers {
            command: true,
            ..Default::default()
        };
        assert_eq!(command.translate(), "control|");
        let mac = MediaPlugin::native_key_data_mac(10, 1 << 20, 0x00, 'a' as u32, 'a' as u32, false);
        assert_eq!(mac.get("event_keycode").as_i32(), 0);
        assert_eq!(mac.get("event_modifiers").as_i32(), 1 << 20);
        assert!(
            MediaPlugin::native_key_data_mac(11, 0, 0x7B, 0, 0, false)
                .get("event_chars")
                .is_undef()
        );
    }
}

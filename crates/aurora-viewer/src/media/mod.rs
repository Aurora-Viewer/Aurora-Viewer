// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/indra_constants.h, llprimitive/llmediaentry.cpp,
//   llprimitive/llmediaentry.h, newview/llmimetypes.cpp,
//   newview/llmimetypes.h, newview/llpanelprimmediacontrols.cpp,
//   newview/llpanelprimmediacontrols.h, llplugin/llpluginclassmedia.cpp,
//   llplugin/llpluginclassmedia.h, newview/lltoolpie.cpp, newview/lltoolpie.h,
//   newview/llviewermedia.cpp, newview/llviewermedia.h,
//   newview/llviewermediafocus.cpp, newview/llviewermediafocus.h,
//   newview/llviewerparcelmedia.cpp, newview/llviewerparcelmedia.h,
//   newview/llviewerparcelmediaautoplay.cpp,
//   newview/llviewerparcelmediaautoplay.h, newview/llvovolume.cpp,
//   newview/llvovolume.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Parcel media and media on a prim (shared media), as in Firestorm:
//!
//! * LLViewerParcelMedia / LLViewerParcelMediaAutoPlay: the parcel's media
//!   replaces its placeholder texture (`MediaID`) on every face using it;
//!   played from the top bar button, automatically after 5 s in the parcel
//!   when standing still and the texture is visible (ParcelMediaAutoPlayEnable),
//!   driven by ParcelMediaCommandMessage / ParcelMediaUpdate.
//! * LLVOVolume media data: faces flagged with media get their LLMediaEntry
//!   from the ObjectMedia capability when the object's "x-mv:" version
//!   changes; the media texture replaces the face's diffuse texture
//!   ("let the prim media win" over parcel media).
//! * LLViewerMedia::updateMedia: interest (pixels on screen), priorities and
//!   instance limits (PluginInstancesTotal / Normal / Low / CPULimit), one
//!   new plugin per second, volume with the distance roll-off.
//! * LLViewerMediaFocus: click a media face to focus it; mouse, wheel and
//!   keyboard then go to the page; Escape or a click elsewhere releases it.
//!
//! * The media filter (`filter.rs`): nothing loads from a site the
//!   account's list does not allow before the resident answered.
//!
//! Plugins run out of process through `aurora-media` (SLPlugin + the
//! CEF / LibVLC plugins of Aurora's pack, `pack.rs`, or of a folder chosen
//! in the preferences).
//!
//! Derived from indra/newview (llviewermedia.cpp, llviewerparcelmedia.cpp,
//! llviewerparcelmediaautoplay.cpp, llviewermediafocus.cpp, llvovolume.cpp),
//! Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project,
//! originally LGPL 2.1.

pub mod cef_cache;
pub mod entry;
pub mod filter;
pub mod first_click;
mod interact;
pub mod keys;
pub mod nearby;
pub mod openid;
pub mod pack;
pub mod pick;
pub mod private_profile;
mod update;
pub use update::{debug_on, set_debug};

use crate::scene::sync_sets::IndexSet;
use crate::scene::textures::TextureStreamer;
use crate::scene::{CullView, Scene};
use crate::world::World;
use aurora_llsd::{Llsd, Map};
use aurora_media::{BrowserSettings, MediaEvent, MediaPlugin, MediaStatus, Modifiers, MouseEvent, PluginPaths, Priority};
use aurora_render::{MipLevel, Renderer};
use entry::{MINI_CONTROLS, MediaDataClient, MediaEntry, ObjectMediaData};
use glam::{Mat4, Vec2, Vec3};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// PARCEL_MEDIA_COMMAND_* (indra_constants.h).
pub mod command {
    pub const STOP: u32 = 0;
    pub const PAUSE: u32 = 1;
    pub const PLAY: u32 = 2;
    pub const LOOP: u32 = 3;
    pub const TIME: u32 = 6;
    pub const UNLOAD: u32 = 8;
}

/// "none/none": LLMIMETypes::getDefaultMimeType, never played.
const NONE_MIME: &str = "none/none";
/// LLViewerParcelMediaAutoPlay: seconds in the parcel, agent speed, pixels.
const AUTOPLAY_TIME: Duration = Duration::from_secs(5);
const AUTOPLAY_SPEED: f32 = 0.1;
const AUTOPLAY_SIZE: f32 = 24.0 * 24.0;
/// LLVIEWERMEDIA_CREATE_DELAY
const CREATE_DELAY: Duration = Duration::from_secs(1);
/// Settings without UI (settings.xml defaults).
const ROLLOFF_MIN: f32 = 40.0;
const ROLLOFF_MAX: f32 = 80.0;
const ROLLOFF_RATE: f32 = 0.02;
const INSTANCES_NORMAL: usize = 2;
const INSTANCES_LOW: usize = 4;
const INSTANCES_CPU_LIMIT: f64 = 0.9;
/// A freed media texture slot is released after the faces stopped using it.
const FREE_DELAY: Duration = Duration::from_secs(2);

/// Texture overrides read by the scene when it builds faces, and the parcel
/// media messages waiting for the media manager (kept in the world).
#[derive(Default)]
pub struct WorldMedia {
    /// Parcel media: placeholder texture → media texture.
    by_texture: HashMap<Uuid, Uuid>,
    /// Media on a prim: (object, face) → media texture.
    by_face: HashMap<(Uuid, u8), Uuid>,
    pub commands: Vec<ParcelMediaMsg>,
}

impl WorldMedia {
    /// The media texture shown on a face instead of `texture`, if any
    /// (prim media first, then parcel media).
    #[inline]
    pub fn face_texture(&self, object: &Uuid, face: u8, texture: &Uuid) -> Option<Uuid> {
        if self.by_face.is_empty() && self.by_texture.is_empty() {
            return None;
        }
        self.by_face.get(&(*object, face)).or_else(|| self.by_texture.get(texture)).copied()
    }
}

#[derive(Debug, Clone)]
pub enum ParcelMediaMsg {
    Command {
        flags: u32,
        command: u32,
        time: f32,
    },
    Update {
        url: String,
        media_id: Uuid,
        auto_scale: bool,
        mime: String,
        width: i32,
        height: i32,
        looping: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKey {
    Parcel,
    Prim { object: Uuid, face: u8 },
}

/// Fully transparent pixels of the frame a media texture displays,
/// one bit per media pixel (1 = alpha 0). Uploads keep it in step
/// with the texels they stage (`upload_textures`); picking reads it,
/// never the plugin's possibly newer frame, so a deferred upload
/// leaves the displayed frame's transparency in force. Empty (no
/// frame displayed) reads as opaque everywhere.
#[derive(Default, Clone)]
struct AlphaMask {
    width: u32,
    height: u32,
    bits: Vec<u8>,
}

impl AlphaMask {
    /// A new displayed frame of this size: everything opaque until
    /// its pixels are staged.
    fn reset(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.bits.clear();
        self.bits.resize((width as usize * height as usize).div_ceil(8), 0);
    }

    /// No frame displayed (texture or plugin replaced or lost).
    fn clear(&mut self) {
        self.width = 0;
        self.height = 0;
        self.bits.clear();
    }

    fn set(&mut self, x: u32, y: u32, transparent: bool) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = (y * self.width + x) as usize;
        let byte = &mut self.bits[idx / 8];
        let bit = 1u8 << (idx % 8);
        if transparent {
            *byte |= bit;
        } else {
            *byte &= !bit;
        }
    }

    fn transparent(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return false;
        }
        let idx = (y as u32 * self.width + x as u32) as usize;
        self.bits.get(idx / 8).is_some_and(|b| b & (1u8 << (idx % 8)) != 0)
    }

    fn dims(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// A queued texture write whose alpha mask awaits confirmation.
struct PendingMask {
    mask: AlphaMask,
    slot: u32,
    /// Identifies this exact write: a delayed loss report is matched by it,
    /// never by the slot's current owner alone.
    token: u64,
}

/// The GPU texture of a media.
struct MediaTexture {
    /// Media texture id (a local texture of the streamer).
    id: Uuid,
    slot: u32,
    size: (u32, u32),
    /// Holds a frame: faces may show it.
    ready: bool,
    /// Alpha classification the slot carries (blended for a page's
    /// alpha, opaque otherwise); a plugin switch at the same size
    /// re-registers (`upload_textures`).
    blend: bool,
    /// Fully transparent pixels of the displayed frame, confirmed by the
    /// renderer (`texture_writes_confirmed`); picking reads this.
    mask: AlphaMask,
    /// The mask of a texture write queued and not yet confirmed: it becomes
    /// `mask` when the renderer reports the write made, and is dropped on a
    /// loss or a refused write, the displayed mask staying in force.
    pending: Option<PendingMask>,
    /// Its texture refused a layer (video memory or the page table full):
    /// not made again before then (`upload_textures`), rather than a
    /// full-size black frame built and dropped every frame.
    retry_at: Option<Instant>,
}

impl MediaTexture {
    /// No frame displayed (texture or plugin replaced or lost): picking
    /// reads opaque, and a pending write's alpha is dropped.
    fn clear_mask(&mut self) {
        self.mask.clear();
        self.pending = None;
    }
}

pub struct MediaImpl {
    pub key: MediaKey,
    /// URL asked for (mMediaURL).
    pub url: String,
    /// Type; empty until discovered.
    pub mime: String,
    probe: Option<crossbeam_channel::Receiver<String>>,
    plugin: Option<MediaPlugin>,
    pub width: i32,
    pub height: i32,
    pub auto_scale: bool,
    pub looping: bool,
    /// Started by the user, autoplay or a script; otherwise unloaded.
    pub wanted: bool,
    /// Wanted, but the media filter waits for the resident's answer: it
    /// stays unloaded meanwhile.
    pub filter_hold: bool,
    pub paused: bool,
    pub failed: Option<String>,
    texture: MediaTexture,
    pub interest: f32,
    pub distance: f32,
    /// Distance to the ear, camera or avatar (mProximityCamera,
    /// MediaSoundsEarLocation): the volume's rolloff.
    pub ear_distance: f32,
    pub priority: Priority,
    /// Own volume (media controls), 0..1.
    pub volume: f32,
    pub muted: bool,
    /// Prim media: entry this impl was made from.
    pub entry: Option<MediaEntry>,
    /// Parcel media: placeholder texture.
    pub media_id: Uuid,
    pub status: MediaStatus,
    /// Page location reported by the plugin.
    pub location: String,
    pub title: String,
    pub can_back: bool,
    pub can_forward: bool,
    pub current_time: f64,
    pub duration: f64,
    pub cursor: String,
    nav_pending: bool,
    mouse_down: bool,
    /// The user navigated (clicks, URL bar): report it to the server.
    user_nav: bool,
    /// Prim media: perms_interact lets us navigate the face to another page
    /// (LLVOVolume::hasMediaPermission); otherwise the page bounces back.
    may_navigate: bool,
    /// Prim media: perms_control shows the media chrome
    /// (LLPanelPrimMediaControls); the Legacy Viewer hides it without this.
    pub may_control: bool,
}

impl MediaImpl {
    fn new(key: MediaKey, url: String, mime: String) -> MediaImpl {
        MediaImpl {
            key,
            url,
            mime,
            probe: None,
            plugin: None,
            width: 0,
            height: 0,
            auto_scale: false,
            looping: false,
            wanted: false,
            filter_hold: false,
            paused: false,
            failed: None,
            texture: MediaTexture {
                id: Uuid::new_v4(),
                slot: 0,
                size: (0, 0),
                ready: false,
                blend: false,
                mask: AlphaMask::default(),
                pending: None,
                retry_at: None,
            },
            interest: 0.0,
            distance: 0.0,
            ear_distance: 0.0,
            priority: Priority::Unloaded,
            volume: 1.0,
            muted: false,
            entry: None,
            media_id: Uuid::nil(),
            status: MediaStatus::None,
            location: String::new(),
            title: String::new(),
            can_back: false,
            can_forward: false,
            current_time: 0.0,
            duration: 0.0,
            cursor: String::new(),
            nav_pending: true,
            mouse_down: false,
            user_nav: false,
            may_navigate: true,
            may_control: true,
        }
    }

    /// (media size, texture size) of a loaded media ("Align" of the
    /// build floater's Media tab).
    pub fn sizes(&self) -> Option<((i32, i32), (i32, i32))> {
        let p = self.plugin.as_ref()?;
        Some((p.media_size(), p.texture_size()))
    }

    pub fn is_loaded(&self) -> bool {
        self.plugin.is_some()
    }

    /// Time-based media (video / audio through LibVLC, GStreamer on Linux):
    /// pause / play.
    /// The system id of the plugin process playing this media, while one
    /// runs (the resource monitor reads its load).
    pub fn process_id(&self) -> Option<u32> {
        self.plugin.as_ref().and_then(MediaPlugin::pid)
    }

    pub fn is_time_media(&self) -> bool {
        self.plugin
            .as_ref()
            .is_some_and(|p| p.plugin_name == aurora_media::TIME_MEDIA_PLUGIN)
    }

    /// navigateTo: a new URL; the plugin is kept when its type still fits.
    pub fn navigate(&mut self, url: &str) {
        let url = url.trim();
        if url != self.url {
            self.location.clear();
        }
        self.url = url.to_string();
        self.failed = None;
        self.nav_pending = true;
        self.mime.clear();
        self.probe = None;
    }

    pub fn back(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_back();
            self.user_nav = true;
        }
    }

    pub fn forward(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_forward();
            self.user_nav = true;
        }
    }

    pub fn reload(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_reload(true);
        }
    }

    pub fn stop_loading(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_stop();
        }
    }

    pub fn play(&mut self) {
        self.wanted = true;
        if self.paused {
            self.paused = false;
            if let Some(p) = self.plugin.as_mut() {
                p.start(1.0);
            }
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
        if let Some(p) = self.plugin.as_mut() {
            p.pause();
        }
    }

    pub fn seek(&mut self, t: f64) {
        if let Some(p) = self.plugin.as_mut() {
            p.seek(t);
        }
    }

    /// Home page of prim media.
    pub fn home(&mut self) {
        if let Some(home) = self.entry.as_ref().map(|e| e.home_url.trim().to_string()).filter(|h| !h.is_empty()) {
            self.navigate(&home);
            self.user_nav = true;
        }
    }

    /// The user typed a URL in the media controls.
    pub fn navigate_user(&mut self, url: &str) {
        let mut url = url.trim().to_string();
        if !url.contains("://") && !url.starts_with("data:") && !url.starts_with("about:") {
            url = format!("http://{url}");
        }
        self.navigate(&url);
        self.user_nav = true;
    }
}

/// Media settings (Firestorm defaults).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct MediaSettings {
    /// AudioStreamingMedia: media allowed at all.
    pub enabled: bool,
    /// PrimMediaMasterEnabled: media on a prim.
    pub prim_media: bool,
    /// MediaShowOnOthers: media on other avatars' attachments.
    pub show_on_others: bool,
    /// Aurora's own: honor a web page's alpha on prims and HUDs, so
    /// the world shows through where the page paints nothing and fully
    /// transparent pixels let clicks through (off by default; needs the
    /// patched CEF plugin).
    ///
    /// Off by default: the Second Life viewer's Default release (the
    /// rendering reference, AGENTS.md section 2) draws every media page
    /// opaque and has no default to copy here; the transparent behaviour
    /// comes from Second Life viewer PR #6015 by shadoskill, still open
    /// against its `develop`. With the setting off, Aurora keeps the
    /// Default release's result (a white canvas that takes every click),
    /// so existing screens and HUDs whose pages paint no background do
    /// not change. The user turns the setting on to get the feature.
    pub transparent_background: bool,
    /// PluginInstancesTotal.
    pub max_instances: usize,
    /// PermAllowScriptedMedia: let scripts start the parcel media.
    pub allow_scripted: bool,
    /// MediaFirstClickInteract: the first click already goes to the page
    /// when the face allows it (first_click_interact), for the kinds of
    /// object of `first_click` (off: MEDIA_FIRST_CLICK_NONE).
    pub first_click_interact: bool,
    pub first_click: first_click::FirstClick,
    /// MediaAutoPlayHuds: media on HUDs plays by itself.
    pub autoplay_huds: bool,
    /// BrowserJavascriptEnabled: JavaScript in every built-in browser
    /// (media, web browser, profiles, search), sent to each new page's
    /// plugin as LLViewerMediaImpl::newSourceFromMediaType does.
    pub javascript: bool,
    /// MediaEnableFilter: media and music ask before a site not in the
    /// account's list (on by default, as there).
    pub filter: bool,
    /// Aurora's own: media on our own worn items (attachments and HUDs),
    /// whoever made them, loads without the filter's question; a site the
    /// list refuses stays refused. On by default: wearing a media earring
    /// or a HUD should not raise a question (the Legacy Viewer never
    /// filters prim media).
    pub filter_trust_own_worn: bool,
    /// FirstMediaFilter, inverted: the filter's first question was
    /// answered, its explanation is no longer shown.
    pub filter_explained: bool,
    /// Folder with SLPlugin and llplugin\ (empty: automatic).
    pub plugin_dir: String,
    /// Aurora's own: the answer to the download of the media plugins pack
    /// (`pack.rs`); asked once, the first time it is needed.
    pub pack_consent: pack::Consent,
}

impl Default for MediaSettings {
    fn default() -> Self {
        MediaSettings {
            enabled: true,
            prim_media: true,
            show_on_others: false,
            transparent_background: false,
            max_instances: 8,
            allow_scripted: false,
            first_click_interact: true,
            first_click: first_click::FirstClick::default(),
            autoplay_huds: true,
            javascript: true,
            filter: true,
            filter_trust_own_worn: true,
            filter_explained: false,
            plugin_dir: String::new(),
            pack_consent: pack::Consent::Unasked,
        }
    }
}

/// Per-object media data and the versions seen / fetched.
#[derive(Default)]
struct ObjMedia {
    idx: usize,
    fetched_version: Option<u32>,
    /// Object media version of the last GET asked (0 without one): asked
    /// once per version, like LLVOVolume::processUpdateMessage asks once per
    /// media change, so a failed GET is not asked again until the next one.
    asked_version: Option<u32>,
    /// A texture entry temporarily lost media flags while cached media remains.
    flags_lost_since: Option<Instant>,
    data: Option<ObjectMediaData>,
    hud: bool,
    on_other_avatar: bool,
    /// Worn by us (an attachment or a HUD), its avatar already known: false
    /// while a parent has not arrived.
    on_own_avatar: bool,
    /// Agent of the last media change ("x-mv:<version>/<agent>").
    changed_by: Uuid,
}

/// A link clicked in a page shown in the world.
pub struct PageLink {
    /// The object whose face shows the page; None for the parcel's media.
    pub object: Option<uuid::Uuid>,
    /// The page's address.
    pub page: String,
    pub url: String,
}

/// Inputs of one update.
pub struct MediaFrame<'a> {
    pub view: &'a CullView,
    pub camera: Vec3,
    /// Where media are heard from: the camera or the avatar
    /// (`scene::sounds::ear_position`).
    pub ear: Vec3,
    pub settings: &'a MediaSettings,
    /// ParcelMediaAutoPlayEnable (and isAutoPlayable for prim media).
    pub autoplay: bool,
    /// Master × media channel volume (0 when muted / disabled).
    pub channel_volume: f32,
    pub agent_speed: f32,
    pub window_focused: bool,
    /// Gaming mode (app/gaming_mode.rs): no media draws.
    pub gaming_mode: bool,
    pub net: Option<(&'a tokio::runtime::Handle, reqwest::Client)>,
    pub cache_dir: &'a std::path::Path,
    pub language: &'a str,
}

pub struct MediaManager {
    /// Picking keeps CLICK_ACTION_IGNORE selectable while tools are open.
    pub build_mode: bool,
    paths: Option<PluginPaths>,
    paths_for: Option<String>,
    pack_dir: Option<std::path::PathBuf>,
    pub impls: Vec<MediaImpl>,
    objects: HashMap<Uuid, ObjMedia>,
    /// Objects recently visible on screen, retained for their next request.
    recently_shown: HashMap<Uuid, Instant>,
    client: MediaDataClient,
    last_create: Instant,
    pub focus: Option<MediaKey>,
    autoplay_since: Instant,
    autoplay_done: bool,
    /// MediaTentativeAutoPlay: cleared by "stop all", set again on teleport.
    pub tentative_autoplay: bool,
    /// Last refresh of the media objects' derived state (see `track_objects`).
    last_refresh: Instant,
    /// Slot → object of the entries in `objects`, to forget an object when
    /// its slot is emptied or reused.
    slot_ids: HashMap<usize, Uuid>,
    /// Every object is visited at the next update (start, `clear`).
    rescan: bool,
    /// Objects whose local entry changed since the last update.
    local_dirty: Vec<Uuid>,
    /// Slots taken from the store's media change feed (reused buffer).
    changes: Vec<usize>,
    /// Parcel placeholder texture the parcel list was built for.
    parcel_tex: Option<Uuid>,
    /// Objects showing the parcel placeholder texture (index), and their
    /// bounds this frame (interest of the parcel media).
    parcel_objects: IndexSet,
    parcel_bounds: Vec<(Vec3, f32)>,
    pending_free: Vec<(u32, Uuid, Instant)>,
    /// Next token handed to a queued texture write (`PendingMask::token`).
    next_mask_write: u64,
    /// Writes reported lost by the renderer, before their delayed recovery:
    /// paired with the token of the write that owned the slot at report time,
    /// so recovery cannot hit a later owner of the same slot.
    lost_mask_writes: Vec<(u32, u64)>,
    scratch: Vec<u8>,
    last_parcel_key: Option<(Option<u64>, i32)>,
    /// Offline demo: media entries without the capability.
    local_entries: HashMap<Uuid, ObjectMediaData>,
    nav_tx: crossbeam_channel::Sender<(Uuid, u8, Result<(), String>)>,
    nav_rx: crossbeam_channel::Receiver<(Uuid, u8, Result<(), String>)>,
    /// Messages for the chat / notifications (drained by the app).
    pub messages: Vec<String>,
    /// `secondlife://` links clicked in a page shown on a prim or a HUD,
    /// drained by the app (LLViewerMediaImpl::handleMediaEvent,
    /// MEDIA_EVENT_CLICK_LINK_NOFOLLOW).
    pub links: Vec<PageLink>,
    /// Offline demo: autoplay regardless of the settings.
    force_autoplay: bool,
    /// Periodic state summary in the log.
    last_diag: Instant,
    /// Picking geometry of media objects (shape key, faces).
    pick_cache: HashMap<Uuid, (u64, std::sync::Arc<Vec<Option<interact::CpuFace>>>)>,
    /// This launch's `MediaSettings::transparent_background`: whether a
    /// page's alpha is honored on prim faces and in picking (set by
    /// `update` from the settings).
    transparent_background: bool,
    /// Tests only: whether a face's page pixel at texture coordinates
    /// reads as fully transparent (`is_transparent_at`), standing in
    /// for a running page.
    #[cfg(test)]
    test_transparent: Option<fn(&MediaKey, Vec2) -> bool>,
    /// Last media pixel under the cursor (focused media).
    last_pixel: Option<(i32, i32)>,
    last_surface: Option<Vec3>,
    /// OpenID cookie of the web profiles (login token).
    pub openid: openid::OpenId,
}

impl Default for MediaManager {
    fn default() -> Self {
        let (nav_tx, nav_rx) = crossbeam_channel::unbounded();
        MediaManager {
            build_mode: false,
            paths: None,
            paths_for: None,
            pack_dir: None,
            impls: Vec::new(),
            objects: HashMap::new(),
            recently_shown: HashMap::new(),
            client: MediaDataClient::default(),
            last_create: Instant::now() - CREATE_DELAY,
            focus: None,
            autoplay_since: Instant::now(),
            autoplay_done: false,
            tentative_autoplay: true,
            last_refresh: Instant::now(),
            slot_ids: HashMap::new(),
            rescan: true,
            local_dirty: Vec::new(),
            changes: Vec::new(),
            parcel_tex: None,
            parcel_objects: IndexSet::default(),
            parcel_bounds: Vec::new(),
            pending_free: Vec::new(),
            next_mask_write: 0,
            lost_mask_writes: Vec::new(),
            scratch: Vec::new(),
            last_parcel_key: None,
            local_entries: HashMap::new(),
            nav_tx,
            nav_rx,
            messages: Vec::new(),
            links: Vec::new(),
            force_autoplay: false,
            last_diag: Instant::now() - Duration::from_secs(15),
            pick_cache: HashMap::new(),
            transparent_background: false,
            #[cfg(test)]
            test_transparent: None,
            last_pixel: None,
            last_surface: None,
            openid: openid::OpenId::default(),
        }
    }
}

/// The user agent of the viewer's web requests (getCurrentUserAgent): the
/// browsers' and the web profile's.
pub fn user_agent() -> String {
    format!("SecondLife (Aurora Viewer {})", aurora_version::version())
}

/// The shared cache of our CEF browsers, in which the plugin creates
/// `cef_cache` (emptied at every start, `cef_cache.rs`).
pub fn browser_cache(cache_dir: &std::path::Path) -> std::path::PathBuf {
    cache_dir.join("cef")
}

/// Settings of our CEF browsers (newSourceFromMediaType): cache, log,
/// language, the viewer's user agent, JavaScript and the web proxy.
pub fn browser_settings(cache_dir: &std::path::Path, language: &str, media: &MediaSettings) -> BrowserSettings {
    BrowserSettings {
        // the system's own separator, as the plugin appends `cef_cache`
        // (LLPluginClassMedia::init gets getCacheDir + getDirDelimiter): a
        // `\` made a folder named `cef\cef_cache` on macOS and Linux
        cache_path: format!("{}{}", browser_cache(cache_dir).display(), std::path::MAIN_SEPARATOR),
        username: "aurora".into(),
        cef_log_file: cache_dir.join("cef.log").display().to_string(),
        language: language.to_string(),
        user_agent: user_agent(),
        cookies_enabled: true,
        javascript_enabled: media.javascript,
        zoom_factor: 1.0,
        // the Legacy Viewer gives CEF its HTTP web proxy only
        // (BrowserProxyEnabled); a SOCKS 5 proxy does not reach it
        proxy: aurora_proxy::rule()
            .browser
            .as_ref()
            .map(|endpoint| (endpoint.host().to_string(), endpoint.port())),
        browser_refused: proxy_refusal(aurora_proxy::rule().browser_allowed()),
        video_refused: proxy_refusal(aurora_proxy::rule().video_allowed()),
    }
}

/// Why a media plugin may not start behind the proxy. Stricter than the
/// Legacy Viewer, whose browser (without its HTTP proxy) and video plugin
/// connect directly and show the real address: off while a proxy is on,
/// unless the user turns direct media on (Preferences › Network › Proxy), and
/// always while the proxy settings cannot be used.
fn proxy_refusal(allowed: bool) -> Option<String> {
    use aurora_i18n::tr;
    (!allowed).then(|| {
        if aurora_proxy::rule().problem.is_some() {
            tr!("media-off-proxy-invalid").to_string()
        } else {
            tr!("media-off-proxy").to_string()
        }
    })
}

/// The profiles of the earlier builds on Linux and macOS: their cache path
/// ended with a backslash, so the plugin kept every profile in one folder
/// named `cef\cef_cache` next to `cef`. Nothing reads it any more; each
/// profile (`<plugin pid>`) is removed unless its plugin still runs (an
/// older viewer open at the same time), then the folder once empty.
#[cfg(unix)]
pub fn remove_misplaced_cache(cache_dir: &std::path::Path) {
    let dir = cache_dir.join("cef\\cef_cache");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let running = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<libc::pid_t>().ok())
            .is_some_and(process_runs);
        if running {
            continue;
        }
        // a stray file or link is removed itself, never followed
        let removed = match entry.file_type() {
            Ok(t) if t.is_dir() => std::fs::remove_dir_all(entry.path()),
            _ => std::fs::remove_file(entry.path()),
        };
        if let Err(e) = removed {
            log::warn!("media: misplaced browser cache not removed ({e})");
        }
    }
    if std::fs::remove_dir(&dir).is_ok() {
        log::info!("media: misplaced browser cache removed");
    }
}

/// Whether a process of this id exists (signal 0 only checks).
#[cfg(unix)]
fn process_runs(pid: libc::pid_t) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: kill with signal 0 sends nothing; it only reports whether the
    // process exists and may be signalled.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_plugin_cache_lands_inside_cef() {
        let dir = std::env::temp_dir().join("aurora-cef-path");
        let s = browser_settings(&dir, "en", &MediaSettings::default());
        assert!(s.javascript_enabled, "BrowserJavascriptEnabled is on by default");
        let off = MediaSettings {
            javascript: false,
            ..MediaSettings::default()
        };
        assert!(!browser_settings(&dir, "en", &off).javascript_enabled);
        // what MediaPluginCEF builds from it
        assert_eq!(Path::new(&format!("{}cef_cache", s.cache_path)), dir.join("cef").join("cef_cache"));
    }

    #[cfg(unix)]
    #[test]
    fn the_misplaced_cache_is_removed_but_a_running_profile_stays() {
        let root = std::env::temp_dir().join(format!("aurora-misplaced-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let misplaced = root.join("cef\\cef_cache");
        // a plugin id far above any pid_max, and ours, which runs
        let gone = misplaced.join("2147483000");
        let running = misplaced.join(std::process::id().to_string());
        std::fs::create_dir_all(gone.join("Cache")).unwrap();
        std::fs::create_dir_all(&running).unwrap();
        std::fs::write(misplaced.join("stray"), b"").unwrap();
        remove_misplaced_cache(&root);
        assert!(!gone.exists() && !misplaced.join("stray").exists() && running.is_dir());
        std::fs::remove_dir_all(&running).unwrap();
        remove_misplaced_cache(&root);
        assert!(!misplaced.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn without_a_misplaced_cache_nothing_happens() {
        remove_misplaced_cache(Path::new("/nonexistent/aurora"));
    }
}

fn effective_parcel_url(pm: &aurora_net::ParcelMedia, url: &str) -> String {
    // LLViewerParcelMedia::update: shared HTML media uses its current URL
    if !pm.current_url.trim().is_empty() && pm.mime == "text/html" {
        pm.current_url.trim().to_string()
    } else {
        url.trim().to_string()
    }
}

fn sanitize(url: &str) -> String {
    // LLViewerMediaImpl logs without the query
    let u = url.split('?').next().unwrap_or(url);
    if u.len() > 120 {
        format!("{}…", &u[..u.char_indices().nth(120).map(|(i, _)| i).unwrap_or(u.len())])
    } else {
        u.to_string()
    }
}

impl MediaManager {
    /// After a GPU recovery (app/gpu_recovery.rs): the media slots were the
    /// lost renderer's. Each one is made again, black, and its next frame
    /// fills it (`update`: a slot 0 is fresh).
    pub fn gpu_reset(&mut self) {
        for m in &mut self.impls {
            m.texture.slot = 0;
            m.texture.ready = false;
            m.texture.clear_mask();
            m.texture.retry_at = None;
        }
        self.pending_free.clear();
        self.lost_mask_writes.clear();
    }

    /// Remember which queued write lost each slot just reported by the
    /// renderer (before the recovery wait). The write's token is resolved
    /// now, while it still owns the slot; a later media face given the same
    /// slot has another token and is left untouched.
    pub fn note_lost_textures(&mut self, lost: &[u32]) {
        let mut found = Vec::new();
        for m in &self.impls {
            if let Some(p) = &m.texture.pending
                && lost.contains(&p.slot)
            {
                found.push((p.slot, p.token));
            }
        }
        for entry in found {
            if !self.lost_mask_writes.contains(&entry) {
                self.lost_mask_writes.push(entry);
            }
        }
    }

    /// The renderer could not stage this slot's texels: its queued write
    /// (matched by the token recorded in `note_lost_textures`) fills the slot
    /// again from its next frame, whole (`upload_textures`: a texture of
    /// another size is fresh). An in-place write that was lost leaves the
    /// older texels displayed, so their mask stays in force and the
    /// unconfirmed one is dropped. A slot reported lost for no recorded
    /// write, or now owned by another media face, is left alone.
    pub fn texture_lost(&mut self, slot: u32) -> bool {
        let Some(pos) = self.lost_mask_writes.iter().position(|&(s, _)| s == slot) else {
            return false;
        };
        let (_, token) = self.lost_mask_writes.remove(pos);
        if let Some(m) = self
            .impls
            .iter_mut()
            .find(|m| m.texture.pending.as_ref().is_some_and(|p| p.slot == slot && p.token == token))
        {
            m.texture.size = (0, 0);
            m.texture.pending = None;
        }
        true
    }

    /// The renderer answered: the queued texture writes of these slots were
    /// made. Each media texture's pending pick mask is committed to the
    /// displayed one; a write that was lost is never confirmed and is
    /// dropped by `texture_lost`.
    pub fn texture_writes_confirmed(&mut self, written: &[u32]) {
        let mut confirmed = Vec::new();
        for m in &mut self.impls {
            let slot = m.texture.slot;
            if slot == 0 || !written.contains(&slot) {
                continue;
            }
            let Some(p) = &m.texture.pending else {
                continue;
            };
            if p.slot != slot {
                continue;
            }
            let token = p.token;
            if let Some(pending) = m.texture.pending.take() {
                m.texture.mask = pending.mask;
                confirmed.push(token);
            }
        }
        self.lost_mask_writes.retain(|&(_, t)| !confirmed.contains(&t));
    }

    /// SLPlugin / llplugin (searched once per configured folder and per state
    /// of Aurora's pack).
    pub fn plugins(&mut self, settings: &MediaSettings) -> Option<&PluginPaths> {
        if self.paths_for.as_deref() != Some(settings.plugin_dir.as_str()) {
            let dir = settings.plugin_dir.trim();
            self.paths = PluginPaths::discover((!dir.is_empty()).then(|| std::path::Path::new(dir)), self.pack_dir.as_deref());
            self.paths_for = Some(settings.plugin_dir.clone());
            match &self.paths {
                Some(p) => log::info!("media: plugins in {} (launcher {})", p.plugin_dir.display(), p.launcher.display()),
                None => log::warn!("media: no media plugins yet: web and video media wait for Aurora's pack"),
            }
        }
        self.paths.as_ref()
    }

    /// Where Aurora's media plugins pack is installed (`None` until it is).
    /// Media that were waiting for plugins start at the next update.
    pub fn set_pack_dir(&mut self, dir: Option<&std::path::Path>) {
        if self.pack_dir.as_deref() != dir {
            self.pack_dir = dir.map(Into::into);
            self.paths_for = None;
        }
    }

    pub fn plugins_found(&self) -> Option<&PluginPaths> {
        self.paths.as_ref()
    }

    pub fn find(&self, key: &MediaKey) -> Option<&MediaImpl> {
        self.impls.iter().find(|m| m.key == *key)
    }

    pub fn find_mut(&mut self, key: &MediaKey) -> Option<&mut MediaImpl> {
        self.impls.iter_mut().find(|m| m.key == *key)
    }

    pub fn focused(&self) -> Option<&MediaImpl> {
        self.focus.and_then(|k| self.find(&k))
    }

    pub fn focused_mut(&mut self) -> Option<&mut MediaImpl> {
        let k = self.focus?;
        self.find_mut(&k)
    }

    /// Parcel media started (button state).
    pub fn parcel_playing(&self) -> bool {
        self.find(&MediaKey::Parcel).is_some_and(|m| m.wanted && !m.paused)
    }

    pub fn parcel_status_playing(&self) -> bool {
        self.find(&MediaKey::Parcel).is_some_and(|m| m.status == MediaStatus::Playing)
    }

    /// LLToolPie::handle_click_action_play: pause, resume, or start parcel media.
    pub fn toggle_parcel(&mut self, world: &World, settings: &MediaSettings) {
        match self.find(&MediaKey::Parcel).map(|m| m.status) {
            Some(MediaStatus::Playing) => {
                if let Some(m) = self.find_mut(&MediaKey::Parcel) {
                    m.pause();
                }
            }
            Some(MediaStatus::Paused) => {
                if let Some(m) = self.find_mut(&MediaKey::Parcel) {
                    m.play();
                }
            }
            _ => self.play_parcel(world, settings),
        }
    }

    /// LLToolPie::handle_click_action_open_media: a face already displaying
    /// a media texture toggles parcel playback; otherwise open its web URL.
    pub fn click_open_media(&mut self, world: &World, idx: usize, face: i32, settings: &MediaSettings) -> Option<String> {
        let parcel = world.parcel.as_ref()?;
        let object = world.objects.get(idx)?;
        if face < 0 {
            return None;
        }
        let texture = object.te.as_ref()?.face(face as usize).texture;
        if self.impls.iter().any(|m| {
            (!m.media_id.is_nil() && m.media_id == texture)
                || m.texture.id == texture
                || m.key
                    == MediaKey::Prim {
                        object: object.full_id,
                        face: face as u8,
                    }
        }) {
            self.toggle_parcel(world, settings);
            None
        } else {
            let url = parcel.media_url.trim();
            // The platform opener handles web URLs, as with llLoadURL.
            (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_owned())
        }
    }

    /// Loaded plugins.
    pub fn loaded_count(&self) -> usize {
        self.impls.iter().filter(|m| m.is_loaded()).count()
    }

    /// Everything off (logout).
    pub fn clear(&mut self) {
        let keys: Vec<MediaKey> = self.impls.iter().map(|m| m.key).collect();
        for k in keys {
            self.remove(&k);
        }
        self.objects.clear();
        self.slot_ids.clear();
        self.parcel_objects = IndexSet::default();
        self.parcel_tex = None;
        self.rescan = true;
        self.client.clear();
        self.focus = None;
        self.last_parcel_key = None;
    }

    /// Media data known for an object (fetched with ObjectMedia, or local
    /// in the demo): the build floater's Media tab reads it.
    pub fn object_media(&self, object: &Uuid) -> Option<&ObjectMediaData> {
        self.objects
            .get(object)
            .and_then(|o| o.data.as_ref())
            .or_else(|| self.local_entries.get(object))
    }

    /// Our own ObjectMedia UPDATE: show it at once (the simulator's new
    /// media version brings the definitive data); in the demo it is the data.
    pub fn set_object_media(&mut self, object: Uuid, data: ObjectMediaData, demo: bool) {
        if let Some(o) = self.objects.get_mut(&object) {
            o.data = Some(data.clone());
        }
        if demo {
            self.local_entries.insert(object, data);
            self.local_dirty.push(object);
        }
    }

    /// Offline demo: media on a face without the capability, autoplaying.
    pub fn demo_entry(&mut self, object: Uuid, face: u8, url: &str) {
        self.demo_face(object, face, url, false);
    }

    /// `mini` is `PRIM_MEDIA_CONTROLS_MINI` (`AURORA_DEMO_MEDIA=mini`).
    pub fn demo_face(&mut self, object: Uuid, face: u8, url: &str, mini: bool) {
        let entry = MediaEntry {
            current_url: url.to_string(),
            home_url: url.to_string(),
            auto_play: true,
            first_click_interact: true,
            width_pixels: 1024,
            height_pixels: 576,
            controls: if mini { MINI_CONTROLS } else { 0 },
            ..Default::default()
        };
        let mut faces = vec![None; face as usize + 1];
        faces[face as usize] = Some(entry);
        log::info!("media: demo media on {object} face {face}");
        self.local_entries.insert(object, ObjectMediaData { version: 1, faces });
        self.local_dirty.push(object);
        self.force_autoplay = true;
    }

    /// A teleport: MediaTentativeAutoPlay is set again.
    pub fn on_teleport(&mut self) {
        self.tentative_autoplay = true;
    }

    // -------------------------------------------------------------- parcel

    /// LLViewerParcelMedia::play.
    pub fn play_parcel(&mut self, world: &World, settings: &MediaSettings) {
        if !settings.enabled {
            return;
        }
        let Some(parcel) = world.parcel.as_ref() else {
            return;
        };
        let pm = &parcel.media;
        let url = effective_parcel_url(pm, &parcel.media_url);
        if url.is_empty() || pm.mime.eq_ignore_ascii_case(NONE_MIME) {
            return;
        }
        if let Some(m) = self.find_mut(&MediaKey::Parcel)
            && m.url == url
            && m.media_id == pm.media_id
        {
            m.play();
            return;
        }
        // another texture or URL: a new impl (the old one must not fight
        // over the texture)
        self.remove(&MediaKey::Parcel);
        // a type with a plugin is used as is (navigateInternal)
        let mime = if pm.mime.trim().is_empty() {
            String::new()
        } else {
            pm.mime.trim().to_ascii_lowercase()
        };
        let mut m = MediaImpl::new(MediaKey::Parcel, url, mime);
        m.width = pm.width;
        m.height = pm.height;
        m.auto_scale = pm.auto_scale;
        m.looping = pm.looping;
        m.media_id = pm.media_id;
        m.wanted = true;
        log::info!("media: parcel media {} ({})", sanitize(&m.url), m.mime);
        self.impls.push(m);
        self.autoplay_done = true;
    }

    pub fn stop_parcel(&mut self) {
        self.remove(&MediaKey::Parcel);
    }

    fn remove(&mut self, key: &MediaKey) {
        if let Some(i) = self.impls.iter().position(|m| m.key == *key) {
            let m = self.impls.remove(i);
            if m.texture.slot != 0 {
                self.pending_free.push((m.texture.slot, m.texture.id, Instant::now()));
            }
            if self.focus == Some(*key) {
                self.focus = None;
            }
            // dropping the plugin shuts it down
        }
    }

    /// ParcelMediaCommandMessage / ParcelMediaUpdate
    /// (processParcelMediaCommandMessage / processParcelMediaUpdate).
    fn on_parcel_messages(&mut self, world: &mut World, settings: &MediaSettings) {
        let msgs: Vec<ParcelMediaMsg> = std::mem::take(&mut world.media.commands);
        for msg in msgs {
            match msg {
                ParcelMediaMsg::Command { flags, command, time } => {
                    let transport =
                        (1 << command::STOP) | (1 << command::PAUSE) | (1 << command::PLAY) | (1 << command::LOOP) | (1 << command::UNLOAD);
                    if flags & transport != 0 {
                        match command {
                            command::STOP | command::UNLOAD => self.stop_parcel(),
                            command::PAUSE => {
                                if let Some(m) = self.find_mut(&MediaKey::Parcel) {
                                    m.pause();
                                }
                            }
                            command::PLAY | command::LOOP => {
                                let paused = self.find(&MediaKey::Parcel).is_some_and(|m| m.paused);
                                if paused {
                                    if let Some(m) = self.find_mut(&MediaKey::Parcel) {
                                        m.play();
                                    }
                                } else if settings.allow_scripted {
                                    self.play_parcel(world, settings);
                                } else {
                                    log::info!("media: scripted parcel media not allowed (Préférences › Son et voix)");
                                }
                            }
                            _ => {}
                        }
                    }
                    if flags & (1 << command::TIME) != 0 {
                        if self.find(&MediaKey::Parcel).is_none() && settings.allow_scripted {
                            self.play_parcel(world, settings);
                        }
                        if let Some(m) = self.find_mut(&MediaKey::Parcel) {
                            m.seek(time as f64);
                        }
                    }
                }
                ParcelMediaMsg::Update {
                    url,
                    media_id,
                    auto_scale,
                    mime,
                    width,
                    height,
                    looping,
                } => {
                    let Some(parcel) = world.parcel.as_mut() else {
                        continue;
                    };
                    let pm = &parcel.media;
                    let changed = parcel.media_url != url
                        || pm.media_id != media_id
                        || pm.auto_scale != auto_scale
                        || (!mime.is_empty() && pm.mime != mime)
                        || pm.width != width
                        || pm.height != height
                        || pm.looping != looping;
                    if !changed {
                        continue;
                    }
                    let p = std::sync::Arc::make_mut(parcel);
                    p.media_url = url;
                    p.media.media_id = media_id;
                    p.media.auto_scale = auto_scale;
                    if !mime.is_empty() {
                        p.media.mime = mime;
                    }
                    p.media.width = width;
                    p.media.height = height;
                    p.media.looping = looping;
                    // re-played only if a parcel media exists
                    if self.find(&MediaKey::Parcel).is_some() {
                        self.remove(&MediaKey::Parcel);
                        self.play_parcel(world, settings);
                    }
                }
            }
        }
    }

    /// LLViewerParcelMedia::update + LLViewerParcelMediaAutoPlay::tick.
    fn update_parcel(&mut self, world: &World, f: &MediaFrame) {
        let key = world.parcel.as_ref().map(|p| (world.main_region, p.local_id));
        let location_changed = key != self.last_parcel_key;
        if location_changed {
            self.last_parcel_key = key;
            self.autoplay_since = Instant::now();
            self.autoplay_done = false;
        }
        let Some(parcel) = world.parcel.as_ref() else {
            if self.find(&MediaKey::Parcel).is_some() {
                self.stop_parcel();
            }
            return;
        };
        let pm = &parcel.media;
        let url = effective_parcel_url(pm, &parcel.media_url);
        if let Some(m) = self.find(&MediaKey::Parcel) {
            let pm_mime = pm.mime.trim().to_ascii_lowercase();
            let changed = m.url != url || m.media_id != pm.media_id;
            if changed {
                // only replayed if the type is the same and the parcel too
                if !location_changed && !url.is_empty() && (m.mime.is_empty() || m.mime == pm_mime) {
                    self.play_parcel(world, f.settings);
                } else {
                    self.stop_parcel();
                }
            }
        }
        if !self.autoplay_done
            && self.autoplay_since.elapsed() > AUTOPLAY_TIME
            && !url.is_empty()
            && !pm.mime.eq_ignore_ascii_case(NONE_MIME)
            && self.find(&MediaKey::Parcel).is_none()
            && !pm.media_id.is_nil()
            && f.agent_speed < AUTOPLAY_SPEED
            && self.parcel_interest(f.view, world) > AUTOPLAY_SIZE
        {
            if f.autoplay && f.settings.enabled {
                self.play_parcel(world, f.settings);
            }
            self.autoplay_done = true;
        }
    }

    /// Pixels covered by objects showing the parcel placeholder texture.
    fn parcel_interest(&self, view: &CullView, world: &World) -> f32 {
        let _ = world;
        let mut best = 0.0f32;
        for &(c, r) in &self.parcel_bounds {
            if view.sphere_visible(c, r) {
                let px = view.pixel_size(c, r);
                best = best.max(px * px);
            }
        }
        best
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;
    #[test]
    fn play_pause_resume_and_open_media_use_parcel_state_and_clicked_texture() {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            w.apply(ev);
        }
        let p = std::sync::Arc::make_mut(w.parcel.as_mut().unwrap());
        p.media_url = "https://example.invalid/media".into();
        p.media.mime = "text/html".into();
        p.media.media_id = crate::demo::ACTION_MEDIA_TEX;
        let settings = MediaSettings::default();
        let mut m = MediaManager::default();
        m.toggle_parcel(&w, &settings);
        assert!(m.parcel_playing());
        m.find_mut(&MediaKey::Parcel).unwrap().status = MediaStatus::Playing;
        assert!(m.parcel_status_playing());
        m.toggle_parcel(&w, &settings);
        assert!(!m.parcel_playing());
        m.find_mut(&MediaKey::Parcel).unwrap().status = MediaStatus::Paused;
        m.toggle_parcel(&w, &settings);
        assert!(m.parcel_playing());
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        assert!(m.click_open_media(&w, idx, -1, &settings).is_none());
        assert_eq!(
            m.click_open_media(&w, idx, 0, &settings).as_deref(),
            Some("https://example.invalid/media")
        );
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(978)).unwrap();
        m.find_mut(&MediaKey::Parcel).unwrap().status = MediaStatus::Playing;
        assert!(m.click_open_media(&w, idx, 0, &settings).is_none());
        assert!(!m.parcel_playing());
        w.parcel = None;
        assert!(m.click_open_media(&w, idx, 0, &settings).is_none());
    }
}

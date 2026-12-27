//! Link previews of the conversations (issues #538, #739): which links of a
//! message get a picture under them, the download of that picture and its
//! decoding, off the frame. The cards are drawn by `ui/chat/previews.rs`.
//!
//! An Aurora feature: the Legacy Viewer shows links as text only, and the
//! Legacy style of the Conversations window keeps it that way.
//!
//! What keeps it safe, in order:
//! * nothing is fetched before the rules allow it (`decide`): by default
//!   only links to the trusted sites of `link_trust.rs` load by themselves;
//!   the others wait for a click, as loading a picture tells its site our
//!   address; so do, whatever the settings, the links an object sends and
//!   the links to a region or a script's HTTP-in address (`waits_for_click`);
//! * a link that hides or fakes its destination never gets a preview;
//! * no cookie and no referrer are sent; when the trust of the site is what
//!   allowed the load, redirects must stay on trusted sites;
//! * at most `MAX_BYTES`, refused before the body when the server announces
//!   more; the decoding runs on a blocking thread, within pixel limits;
//! * pictures are kept at the size they are drawn at, the frames of an
//!   animated GIF or WebP within a memory budget;
//! * a video preview can check the file size after the preview is allowed;
//!   that metadata request does not read the video body.
//!
//! The page of an image service (Gyazo, Flickr, Imgur, Lightshot, Reddit) or
//! a Bluesky or X post leads to its picture first (`services.rs`, #923,
//! #1051), within the same rules; so does a page of the user's own picture
//! sites (#1063). A Gyazo video capture leads to its file.

use crate::link_trust::Trust;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

mod hosted;
mod services;
pub mod video_save;
pub use services::{Service, blurred_until_clicked};

/// Largest download.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_VIDEO_PREVIEW_BYTES: u64 = 512 * 1024 * 1024;
/// Longest side kept of a picture: twice the largest card, for dense screens.
const MAX_SIDE: u32 = 800;
/// Longest side kept of the frames of an animated GIF.
const GIF_MAX_SIDE: u32 = 480;
const GIF_MAX_FRAMES: usize = 150;
/// Memory the frames of one GIF may take.
const GIF_BUDGET: usize = 48 * 1024 * 1024;
/// Largest picture decoded, in pixels per side.
const DECODE_LIMIT: u32 = 8192;
/// Most redirects followed.
const MAX_REDIRECTS: usize = 5;

/// Which links load by themselves (Preferences › Chat).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Load {
    /// None: every preview waits for a click.
    Never,
    /// Links to the trusted sites (`link_trust.rs`).
    #[default]
    Trusted,
    /// Any link that does not hide its destination.
    All,
}

/// Where a YouTube video plays.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Player {
    /// In its card, which can send it to a window.
    #[default]
    InCard,
    /// In a window of its own.
    Window,
}

/// Width of the cards.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

impl Size {
    /// Width of a picture's card, in points.
    pub fn width(self) -> f32 {
        match self {
            Size::Small => 240.0,
            Size::Medium => 320.0,
            Size::Large => 400.0,
        }
    }
}

/// The link previews of Preferences › Chat.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// In the conversations with a resident or an object.
    pub ims: bool,
    /// In group chats and conferences.
    pub groups: bool,
    /// In the nearby chat of the Conversations window (never in the chat
    /// lines at the bottom of the screen).
    pub nearby: bool,
    /// The pictures of group chats and conferences are blurred until
    /// clicked.
    pub blur_groups: bool,
    /// Show opt-in, click-to-play cards for recognized adult media sites.
    pub adult_previews: bool,
    pub load: Load,
    pub player: Player,
    /// Play eligible video cards as they come into view.
    pub autoplay_video: bool,
    pub size: Size,
    /// Sites whose links get no preview (a link's menu adds them).
    pub hidden_sites: Vec<String>,
    /// Sites whose pages show the picture they name (`og:image`): the
    /// user's self-hosted cloud or gallery (#1063). Not trusted for that.
    pub picture_sites: Vec<String>,
    /// The level of the player's own volume, 0 to 1, kept from one video
    /// to the next (#848): set by the player's slider or Preferences, and
    /// still scaled by the master and media volumes.
    pub video_volume: f32,
    /// A video starts with its subtitles shown.
    pub subtitles: bool,
    /// The subtitles' language, a code such as "fr" ("" = the viewer's).
    pub subtitle_language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ims: true,
            groups: true,
            nearby: false,
            blur_groups: true,
            adult_previews: false,
            load: Load::default(),
            player: Player::default(),
            autoplay_video: true,
            size: Size::default(),
            hidden_sites: Vec::new(),
            picture_sites: Vec::new(),
            video_volume: 1.0,
            subtitles: false,
            subtitle_language: String::new(),
        }
    }
}

impl Settings {
    /// What the player starts with, in the viewer's `language`.
    pub fn player_options(&self, language: &str) -> PlayerOptions {
        let language = language_code(language).unwrap_or_else(|| "en".to_owned());
        PlayerOptions {
            volume: (self.video_volume.clamp(0.0, 1.0) * 100.0).round() as u8,
            subtitles: self
                .subtitles
                .then(|| language_code(&self.subtitle_language).unwrap_or_else(|| language.clone())),
            language,
            clock: false,
        }
    }
}

/// How a video starts playing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerOptions {
    /// The player's own volume, 0 to 100.
    pub volume: u8,
    /// The subtitles' language when they are shown.
    pub subtitles: Option<String>,
    /// The language of the player's interface.
    pub language: String,
    /// The page tells the viewer where the video is while it plays
    /// (`video_time`): for what follows the music (`crate::oiia`).
    pub clock: bool,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        PlayerOptions {
            volume: 100,
            subtitles: None,
            language: "en".to_owned(),
            clock: false,
        }
    }
}

/// A language code fit for the player's address: letters and `-`, 2 to 8
/// long ("fr", "pt-BR"); anything else is refused.
fn language_code(s: &str) -> Option<String> {
    let s = s.trim();
    ((2..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') && !s.starts_with('-')).then(|| s.to_owned())
}

/// The conversation a link is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Im,
    Group,
    Nearby,
}

/// What a link shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Picture,
    Video(Video),
    /// A video file on a trusted site.
    Clip(Clip),
    /// The page of an image service, which leads to its picture.
    Page(Service),
}

/// A direct file or an official hosted player the media plugins' browser
/// plays in a video card. The chat's load policy decides when to contact it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Clip(ClipSource);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ClipSource {
    File(String),
    Reddit(String),
    Hosted(hosted::Hosted),
}

impl Clip {
    /// Recognize an official HTTPS player or a permitted video file, without
    /// credentials or a non-default port. Imgur GIFV links use their MP4 rendition.
    pub fn of(url: &str) -> Option<Clip> {
        let mut parsed = reqwest::Url::parse(url).ok()?;
        if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
            return None;
        }
        if let Some(video) = hosted::Hosted::of(&parsed) {
            // Recognize providers by their official URLs even when they need
            // consent. `decide` still gates loading, and unknown sites cannot
            // autoplay in chat.
            let blocked = [url, &video.page()]
                .into_iter()
                .any(|url| matches!(crate::link_trust::classify(url), Trust::Dangerous(_)));
            return (!blocked).then_some(Self(ClipSource::Hosted(video)));
        }
        if parsed.host_str() == Some("v.redd.it") {
            let mut segments = parsed.path().trim_matches('/').split('/');
            let id = segments.next()?;
            let rendition = segments.next();
            let valid_rendition = rendition.is_none_or(|name| {
                matches!(name, "HLSPlaylist.m3u8" | "DASHPlaylist.mpd")
                    || name
                        .strip_prefix("DASH_")
                        .and_then(|name| name.strip_suffix(".mp4"))
                        .is_some_and(|height| (2..=4).contains(&height.len()) && height.bytes().all(|b| b.is_ascii_digit()))
            });
            return ((6..=20).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && valid_rendition
                && segments.next().is_none()
                && crate::link_trust::classify(url) == Trust::Trusted)
                .then(|| Self(ClipSource::Reddit(id.to_owned())));
        }
        let path = parsed.path().to_lowercase();
        let published = services::snapchat_video_source(&parsed) || services::public_post_video_source(&parsed);
        if path.ends_with(".gifv") && matches!(parsed.host_str(), Some("imgur.com" | "www.imgur.com" | "i.imgur.com")) {
            let mp4 = format!("{}.mp4", &parsed.path()[..parsed.path().len() - ".gifv".len()]);
            let id = &mp4[1..mp4.len() - ".mp4".len()];
            if !(5..=8).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return None;
            }
            parsed.set_host(Some("i.imgur.com")).ok()?;
            parsed.set_path(&mp4);
            parsed.set_query(None);
        } else if !(path.ends_with(".mp4") || path.ends_with(".webm") || published || services::reddit_gif_video_source(&parsed)) {
            return None;
        }
        parsed.set_fragment(None);
        let file = String::from(parsed);
        match crate::link_trust::classify(&file) {
            Trust::Trusted => Some(Self(ClipSource::File(file))),
            Trust::Unknown if published => Some(Self(ClipSource::File(file))),
            _ => None,
        }
    }

    /// The media response of a configured site can supply the file type.
    fn configured_file(url: &str) -> Option<Self> {
        let parsed = reqwest::Url::parse(url).ok()?;
        let (_, services::Step::Head(source)) = services::site_page(&parsed)? else {
            return None;
        };
        (parsed.password().is_none() && !waits_for_click(&source) && crate::link_trust::classify(&source) == Trust::Trusted)
            .then_some(Self(ClipSource::File(source)))
    }

    fn source(&self) -> std::borrow::Cow<'_, str> {
        match &self.0 {
            ClipSource::File(file) => std::borrow::Cow::Borrowed(file),
            ClipSource::Reddit(id) => std::borrow::Cow::Owned(format!("https://v.redd.it/{id}")),
            ClipSource::Hosted(video) if video.regional() => std::borrow::Cow::Owned(video.player()),
            ClipSource::Hosted(video) => std::borrow::Cow::Owned(video.page()),
        }
    }

    pub fn fallback_title(&self) -> String {
        if let ClipSource::Hosted(hosted::Hosted::TwitchVideo(id)) = &self.0 {
            return aurora_i18n::tr!("ui-chat-preview-twitch-vod", id = id.clone());
        }
        let source = match &self.0 {
            ClipSource::Hosted(video) => std::borrow::Cow::Owned(video.page()),
            _ => self.source(),
        };
        reqwest::Url::parse(&source)
            .ok()
            .and_then(|url| {
                let segment = url.path_segments()?.rfind(|segment| !segment.is_empty())?;
                let segment = match &self.0 {
                    ClipSource::Hosted(_) => segment.strip_suffix(".html").unwrap_or(segment),
                    _ => segment,
                };
                Some(segment.chars().take(100).collect())
            })
            .filter(|title: &String| !title.is_empty())
            .unwrap_or_else(|| aurora_i18n::tr!("ui-chat-preview-video").to_owned())
    }

    /// The directly playable file, available for a resident-requested save.
    pub fn download_url(&self) -> Option<&str> {
        match &self.0 {
            ClipSource::File(url) => Some(url),
            _ => None,
        }
    }

    pub fn native_video(&self) -> bool {
        matches!(self.0, ClipSource::Reddit(_))
    }

    pub fn requires_player_click(&self) -> bool {
        matches!(&self.0, ClipSource::Hosted(video) if video.requires_player_click())
    }

    pub fn is_tiktok(&self) -> bool {
        matches!(&self.0, ClipSource::Hosted(hosted::Hosted::TikTok { .. }))
    }

    pub fn tiktok_post(&self) -> Option<String> {
        match &self.0 {
            ClipSource::Hosted(video @ hosted::Hosted::TikTok { .. }) => Some(video.page()),
            _ => None,
        }
    }

    pub fn minimum_width(&self) -> f32 {
        match &self.0 {
            ClipSource::Hosted(video) => video.minimum_width(),
            ClipSource::File(_) | ClipSource::Reddit(_) => 0.0,
        }
    }

    pub fn hosted(&self) -> bool {
        matches!(self.0, ClipSource::Hosted(_))
    }

    /// The page the browser opens to play it, a page of our own served on
    /// this machine (`clip_page`), which reports the clip's shape under
    /// `key`; the file alone when that page cannot be served.
    pub fn player_page(&self, options: &PlayerOptions, key: u64) -> String {
        if self.native_video() {
            return self.player();
        }
        match player_server() {
            Some(port) => {
                let base = format!("http://127.0.0.1:{port}/clip");
                let volume = options.volume.min(100).to_string();
                let key = key.to_string();
                reqwest::Url::parse_with_params(
                    &base,
                    [("k", key.as_str()), ("vol", volume.as_str()), ("src", self.source().as_ref())],
                )
                .map(String::from)
                .unwrap_or_else(|_| self.player())
            }
            None => self.player(),
        }
    }

    fn player(&self) -> String {
        match &self.0 {
            ClipSource::File(file) => file.clone(),
            ClipSource::Reddit(id) => format!("https://v.redd.it/{id}/HLSPlaylist.m3u8"),
            ClipSource::Hosted(video) => video.player(),
        }
    }
}

#[test]
fn publisher_embed_fallback_title_identifies_the_video() {
    for url in [
        "https://v.qq.com/x/page/f3323m4pu8q.html",
        "https://v.qq.com/iframe/player.html?vid=f3323m4pu8q&auto=0",
    ] {
        assert_eq!(Clip::of(url).unwrap().fallback_title(), "f3323m4pu8q");
    }
}

/// Text fit for a double-quoted HTML attribute.
fn attribute_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

const TIKTOK_PLAYBACK_ERROR: &str = "tiktok-playback-error";
const TIKTOK_RATE_LIMIT: &str = "tiktok-rate-limit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TikTokFailure {
    Playback,
    RateLimited,
}

/// Only the local player wrapper can report a TikTok failure.
pub fn tiktok_failure(location: &str) -> Option<TikTokFailure> {
    let failure = if location.ends_with(TIKTOK_PLAYBACK_ERROR) {
        TikTokFailure::Playback
    } else if location.ends_with(TIKTOK_RATE_LIMIT) {
        TikTokFailure::RateLimited
    } else {
        return None;
    };
    let port = player_server()?;
    let url = reqwest::Url::parse(location).ok()?;
    (url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port() == Some(port)
        && url.path() == "/clip"
        && matches!(url.fragment(), Some(TIKTOK_PLAYBACK_ERROR | TIKTOK_RATE_LIMIT)))
    .then_some(failure)
}

/// The page holding a clip (checked), looping as a GIF does, with the
/// compact playback controls. It sends no referrer, starts at the volume kept
/// and reports the changes made with its slider (`/volume`, as YouTube's
/// player does, #848), and reports the clip's shape once known
/// (`/aspect`): a link names no size.
fn clip_page(clip: &Clip, volume: u8, key: u64) -> String {
    let src = attribute_text(&clip.player());
    if clip.hosted() {
        // The viewer controls the final audio level through its media plugin.
        // Some embeds mute themselves independently when playback starts.
        let audio = match &clip.0 {
            ClipSource::Hosted(hosted::Hosted::Streamable(_)) => {
                r#"<script>(function(){
                var origin='https://streamable.com', ready=false, played=false;
                window.addEventListener('message',function(e){
                    var frame=document.querySelector('iframe'), data;
                    if(!frame||e.origin!==origin||e.source!==frame.contentWindow)return;
                    try{data=JSON.parse(e.data);}catch(_){return;}
                    if(!data||data.context!=='player.js')return;
                    function send(method,value){
                        frame.contentWindow.postMessage(JSON.stringify({
                            context:'player.js',version:'0.1.0',method:method,value:value,listener:'aurora-first-play'
                        }),origin);
                    }
                    if(data.event==='ready'&&!ready&&data.value&&Array.isArray(data.value.methods)&&data.value.methods.includes('unmute')){
                        ready=true;
                        send('addEventListener','play');
                        send('unmute');
                    }else if(ready&&!played&&data.event==='play'&&data.listener==='aurora-first-play'){
                        played=true;
                        send('removeEventListener','play');
                        send('unmute');
                    }
                });
            })();</script>"#
            }
            ClipSource::Hosted(hosted::Hosted::TikTok { .. }) => {
                r#"<script>(function(){
                const playbackError = '#tiktok-playback-error';
                const rateLimit = '#tiktok-rate-limit';
                window.addEventListener('message', function(event) {
                    const frame = document.querySelector('iframe');
                    const data = event.data;
                    if (event.origin !== 'https://www.tiktok.com' || !frame ||
                        event.source !== frame.contentWindow || data?.['x-tiktok-player'] !== true) return;
                    if (data.type === 'onPlayerError') {
                        const code = data.value?.errorCode;
                        if (code === 2005 || data.value?.errorType === 'TOO_MANY_REQUESTS') {
                            if (location.hash !== rateLimit) location.replace(rateLimit);
                        } else if ([1001, 2001, 3001].includes(code) && !location.hash) {
                            location.replace(playbackError);
                        }
                    } else if (data.type === 'onCurrentTime' && data.value?.currentTime > 0 &&
                               (location.hash === playbackError || location.hash === rateLimit)) {
                        location.replace(location.pathname + location.search + '#');
                    }
                });
            })();</script>"#
            }
            _ => "",
        };
        return format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <meta name=\"referrer\" content=\"strict-origin-when-cross-origin\">\
             <style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}\
             iframe{{display:block;border:0;width:100%;height:100%}}</style></head><body>\
             {audio}<iframe src=\"{src}\" allow=\"autoplay; fullscreen; encrypted-media\" allowfullscreen></iframe></body></html>"
        );
    }
    use aurora_i18n::tr;
    include_str!("link_preview/direct_player.html")
        .replace("@KEY@", &key.to_string())
        .replace("@VOLUME@", &volume.min(100).to_string())
        .replace("@PLAY@", &attribute_text(tr!("ui-chat-preview-play")))
        .replace("@PAUSE@", &attribute_text(tr!("ui-chat-preview-pause")))
        .replace("@MUTE@", &attribute_text(tr!("ui-chat-preview-mute")))
        .replace("@UNMUTE@", &attribute_text(tr!("ui-chat-preview-unmute")))
        .replace("@SPEED@", &attribute_text(tr!("ui-chat-preview-playback-speed")))
        .replace("@SEEK@", &attribute_text(tr!("ui-chat-preview-seek")))
        .replace("@SOURCE@", &src)
}

/// The page of a clip for a request line of the player server
/// (`GET /clip?k=<key>&vol=<0-100>&src=<file>`): the file must be a clip
/// as a link would name it.
fn clip_answer(request: &str) -> Option<String> {
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    if !path.starts_with("/clip?") {
        return None;
    }
    let parsed = reqwest::Url::parse(&format!("http://127.0.0.1{path}")).ok()?;
    let param = |name: &str| parsed.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let src = param("src")?;
    let clip = Clip::of(&src)
        .or_else(|| Clip::configured_file(&src))
        .filter(|c| !c.native_video() && c.source() == src.as_str())?;
    let key = param("k").and_then(|v| v.parse::<u64>().ok())?;
    let volume = param("vol").and_then(|v| v.parse::<u8>().ok()).unwrap_or(100);
    Some(clip_page(&clip, volume, key))
}

/// A clip's shape its page reports (`GET /aspect?k=<key>&w=<px>&h=<px>`).
fn aspect_answer(request: &str) -> Option<(u64, f32)> {
    let query = request.strip_prefix("GET /aspect?")?.split(' ').next()?;
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
    };
    let key = param("k")?.parse::<u64>().ok()?;
    let (w, h) = (param("w")?.parse::<u32>().ok()?, param("h")?.parse::<u32>().ok()?);
    Some((key, aspect(f64::from(w), f64::from(h))?))
}

/// The last shape a clip's page reported, with its key, not yet taken.
static REPORTED_ASPECT: std::sync::Mutex<Option<(u64, f32)>> = std::sync::Mutex::new(None);

/// The shape of the clip playing under `key`, width over height, once its
/// page knows it: the card and the player window take it.
pub fn take_clip_aspect() -> Option<(u64, f32)> {
    REPORTED_ASPECT.lock().ok()?.take()
}

/// A YouTube video.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Video {
    pub id: String,
    /// Where it starts, in seconds (`t=` of the link).
    pub start: u32,
}

impl Video {
    /// Its picture on YouTube's image server.
    pub fn thumbnail(&self) -> String {
        format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", self.id)
    }

    /// Its title and channel (oEmbed: no key, no account).
    pub fn oembed(&self) -> String {
        format!(
            "https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{}",
            self.id
        )
    }

    /// The player alone, on YouTube's domain that sets no cookie: its
    /// interface in the viewer's language, the subtitles shown in theirs
    /// when asked (`cc_load_policy`, `cc_lang_pref`), and the page around it
    /// allowed to set and read its volume (`enablejsapi`).
    pub fn player(&self, options: &PlayerOptions) -> String {
        let start = if self.start > 0 {
            format!("&start={}", self.start)
        } else {
            String::new()
        };
        let subtitles = match &options.subtitles {
            Some(lang) => format!("&cc_load_policy=1&cc_lang_pref={lang}"),
            None => String::new(),
        };
        format!(
            "https://www.youtube-nocookie.com/embed/{}?autoplay=1&rel=0&enablejsapi=1&hl={}{subtitles}{start}",
            self.id, options.language
        )
    }

    /// The page the browser opens to play it: YouTube's player refuses a
    /// page that names no referrer (its error 153), which an address
    /// opened directly never does; so the player sits in a page of our
    /// own, served on this machine (`player_page`). The player's address
    /// alone when that page cannot be served.
    pub fn player_page(&self, options: &PlayerOptions) -> String {
        match player_server() {
            Some(port) => {
                let cc = options.subtitles.as_ref().map(|l| format!("&cc={l}")).unwrap_or_default();
                let clock = if options.clock { "&clock=1" } else { "" };
                format!(
                    "http://127.0.0.1:{port}/youtube/{}?start={}&vol={}&hl={}{cc}{clock}",
                    self.id, self.start, options.volume, options.language
                )
            }
            None => self.player(options),
        }
    }
}

/// The page holding a video's player, for `id` (checked) from `start`.
/// Its script speaks YouTube's embed protocol by `postMessage` (what
/// YouTube's iframe API does, without loading that script): once the
/// player is ready it gets the volume kept, and each change made with the
/// player's own slider goes back to the viewer (`/volume`), so the next
/// video starts at the same level (#848).
fn player_page(id: &str, start: u32, options: &PlayerOptions, port: u16) -> String {
    let player = Video { id: id.to_owned(), start }.player(options);
    let volume = options.volume.min(100);
    // The page also tells where the video is (`/time`), a few times a
    // second: only for the player that asked for it.
    let clock = u8::from(options.clock);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"referrer\" content=\"strict-origin-when-cross-origin\">\
         <style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}\
         iframe{{border:0;width:100%;height:100%}}</style></head><body>\
         <iframe src=\"{player}&amp;origin=http%3A%2F%2F127.0.0.1%3A{port}\" \
         allow=\"autoplay; encrypted-media; picture-in-picture; fullscreen\" allowfullscreen \
         referrerpolicy=\"strict-origin-when-cross-origin\"></iframe>\
         <script>(function(){{var f=document.querySelector('iframe'),o='https://www.youtube-nocookie.com',\
         v={volume},since=0,clock={clock},state=-1;\
         function post(m){{f.contentWindow.postMessage(JSON.stringify(m),o);}}\
         f.addEventListener('load',function(){{post({{event:'listening',id:1,channel:'widget'}});}});\
         window.addEventListener('message',function(e){{if(e.origin!==o)return;var d;\
         try{{d=JSON.parse(e.data);}}catch(x){{return;}}\
         if(clock&&d.info&&typeof d.info==='object'){{\
         if(typeof d.info.playerState==='number')state=d.info.playerState;\
         if(typeof d.info.currentTime==='number')new Image().src='/time?t='+d.info.currentTime.toFixed(3)+'&s='+state;}}\
         if(d.event==='onReady'){{post({{event:'command',func:'setVolume',args:[v]}});since=Date.now()+1500;return;}}\
         if(!since||Date.now()<since||d.event!=='infoDelivery'||!d.info||typeof d.info.volume!=='number')return;\
         var n=Math.round(d.info.volume);if(n!==v){{v=n;new Image().src='/volume?v='+n;}}}});}})();</script>\
         </body></html>"
    )
}

/// The answer to a request line of the player server: the page of a
/// video, or nothing for anything else.
fn player_answer(request: &str, port: u16) -> Option<String> {
    let path = request.strip_prefix("GET /youtube/")?.split(' ').next()?;
    let (id, query) = path.split_once('?').unwrap_or((path, ""));
    let id = video_id(id)?;
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
    };
    let start = param("start").and_then(|v| v.parse().ok()).unwrap_or(0);
    let options = PlayerOptions {
        volume: param("vol").and_then(|v| v.parse::<u8>().ok()).unwrap_or(100).min(100),
        subtitles: param("cc").and_then(language_code),
        language: param("hl").and_then(language_code).unwrap_or_else(|| "en".to_owned()),
        clock: param("clock") == Some("1"),
    };
    Some(player_page(&id, start, &options, port))
}

/// Where a player's page says its video is (`GET /time?t=<seconds>&s=<state>`,
/// the state YouTube's: 1 playing, 2 paused, 3 buffering, 0 ended).
fn time_answer(request: &str) -> Option<(f64, i32)> {
    let query = request.strip_prefix("GET /time?")?.split(' ').next()?;
    let (seconds, state) = query.strip_prefix("t=")?.split_once("&s=")?;
    let seconds = seconds.parse::<f64>().ok().filter(|t| (0.0..86_400.0).contains(t))?;
    Some((seconds, state.parse::<i32>().ok().filter(|s| (-1..=5).contains(s))?))
}

/// Where the video of the player with a clock is: seconds into it, its
/// state, and when that was said.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoTime {
    pub seconds: f64,
    /// YouTube's player state: 1 while it plays.
    pub state: i32,
    pub at: Instant,
}

static REPORTED_TIME: std::sync::Mutex<Option<VideoTime>> = std::sync::Mutex::new(None);

/// The last thing a player with a clock (`PlayerOptions::clock`) said.
pub fn video_time() -> Option<VideoTime> {
    *REPORTED_TIME.lock().ok()?
}

/// Forgets it: another video is about to start.
pub fn forget_video_time() {
    if let Ok(mut slot) = REPORTED_TIME.lock() {
        *slot = None;
    }
}

/// A level the player's page reports (`GET /volume?v=<0-100>`).
fn volume_answer(request: &str) -> Option<u8> {
    let path = request.strip_prefix("GET /volume?v=")?.split(' ').next()?;
    path.parse::<u8>().ok().filter(|v| *v <= 100)
}

/// The last level the player reported, not yet taken by the app (-1: none).
static REPORTED_VOLUME: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// The player's volume changed with its own slider, 0 to 1: the app keeps
/// it in the settings. Once per change.
pub fn take_video_volume() -> Option<f32> {
    let v = REPORTED_VOLUME.swap(-1, std::sync::atomic::Ordering::Relaxed);
    (v >= 0).then(|| v as f32 / 100.0)
}

/// The loopback server of the player pages, started once; its port.
fn player_server() -> Option<u16> {
    static PORT: std::sync::OnceLock<Option<u16>> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| log::warn!("link previews: no player server: {e}"))
            .ok()?;
        let port = listener.local_addr().ok()?.port();
        let spawned = std::thread::Builder::new().name("youtube-page".into()).spawn(move || {
            use std::io::{Read, Write};
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let line = request.lines().next().unwrap_or("");
                if let Some(volume) = volume_answer(line) {
                    REPORTED_VOLUME.store(i32::from(volume), std::sync::atomic::Ordering::Relaxed);
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                    continue;
                }
                if let Some((seconds, state)) = time_answer(line) {
                    if let Ok(mut slot) = REPORTED_TIME.lock() {
                        *slot = Some(VideoTime {
                            seconds,
                            state,
                            at: Instant::now(),
                        });
                    }
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                    continue;
                }
                if let Some(reported) = aspect_answer(line) {
                    if let Ok(mut slot) = REPORTED_ASPECT.lock() {
                        *slot = Some(reported);
                    }
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let answer = match player_answer(line, port).or_else(|| clip_answer(line)) {
                    Some(page) => format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
                        page.len()
                    ),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                };
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        spawned.map_err(|e| log::warn!("link previews: no player server: {e}")).ok()?;
        Some(port)
    })
}

/// Whether a preview loads at once or waits for a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Load,
    Ask,
}

/// The host of an http(s) link, lowercased, without "www." nor a final dot.
pub fn host(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.trim_end_matches('.').to_lowercase();
    Some(host.strip_prefix("www.").map(str::to_owned).unwrap_or(host))
}

/// `host` is `domain` or one of its subdomains.
fn in_domain(host: &str, domain: &str) -> bool {
    let domain = domain.trim().trim_start_matches("www.").to_lowercase();
    !domain.is_empty() && (host == domain || host.strip_suffix(&domain).is_some_and(|sub| sub.ends_with('.')))
}

/// A YouTube video id: 11 letters, digits, `-` or `_`.
fn video_id(s: &str) -> Option<String> {
    (s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| s.to_owned())
}

/// `t=` / `start=` of a link: "90", "90s", "1m30s", "1h2m3s".
fn start_seconds(v: &str) -> u32 {
    if let Ok(s) = v.parse::<u32>() {
        return s;
    }
    let (mut total, mut n) = (0u32, 0u32);
    for c in v.chars() {
        match c {
            '0'..='9' => n = n.saturating_mul(10).saturating_add(c as u32 - '0' as u32),
            'h' => total = total.saturating_add(n.saturating_mul(3600)),
            'm' => total = total.saturating_add(n.saturating_mul(60)),
            's' => total = total.saturating_add(n),
            _ => return 0,
        }
        if !c.is_ascii_digit() {
            n = 0;
        }
    }
    total
}

/// What a link shows, if anything: a YouTube video, a video file on a
/// trusted site, a picture (a file whose name says so; the answer's type
/// decides in the end), or the page of an image service.
pub fn target(url: &str) -> Option<Target> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = host(url)?;
    let host = host.strip_prefix("m.").or_else(|| host.strip_prefix("music.")).unwrap_or(&host);
    let query = |key: &str| parsed.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    let start = query("t").or_else(|| query("start")).map(|v| start_seconds(&v)).unwrap_or(0);
    let mut segments = parsed.path_segments().into_iter().flatten().filter(|s| !s.is_empty());
    let video = match host {
        "youtu.be" => segments.next().and_then(video_id),
        "youtube.com" | "youtube-nocookie.com" => match segments.next() {
            Some("watch") => query("v").as_deref().and_then(video_id),
            Some("shorts" | "embed" | "live" | "v") => segments.next().and_then(video_id),
            _ => None,
        },
        _ => None,
    };
    if let Some(id) = video {
        return Some(Target::Video(Video { id, start }));
    }
    if let Some(clip) = Clip::of(url) {
        return Some(Target::Clip(clip));
    }
    let path = parsed.path().to_lowercase();
    let picture = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"]
        .iter()
        .any(|ext| path.ends_with(ext));
    if picture {
        return Some(Target::Picture);
    }
    services::recognize(url).map(|(service, _)| Target::Page(service))
}

/// The picture sites `target` recognizes: the user's (`picture_sites`),
/// then `extra` (the demo's). Each is normalized as a trusted site is; one
/// that is not a plain domain name is left out. At start and after each
/// change of Preferences.
pub fn configure_sites(user: &[String], extra: &[&str]) {
    let mut sites: Vec<String> = Vec::new();
    for site in user.iter().map(String::as_str).chain(extra.iter().copied()) {
        if let Some(domain) = crate::link_trust::normalize(site)
            && !sites.contains(&domain)
        {
            sites.push(domain);
        }
    }
    services::set_sites(sites);
}

/// Who wrote the message a link is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    /// A resident (an IM, a group's or the nearby chat's line).
    Resident,
    /// An object or a script (its chat, its owner-say, its IMs) or the
    /// viewer's notices: its previews always wait for a click.
    Object,
}

/// Hosts of regions and of their scripts' HTTP-in addresses: a simulator
/// (`simhost-….agni.secondlife.io`, `sim….aditi.lindenlab.com`) and the
/// relay CasperTech keeps to such addresses (`casperdns.com`). A request to
/// one reaches the region's script, which sees where it came from.
const REGION_DOMAINS: &[&str] = &[
    "agni.secondlife.io",
    "aditi.secondlife.io",
    "agni.lindenlab.com",
    "aditi.lindenlab.com",
    "casperdns.com",
];

/// The address of a script (`llRequestURL`): a region's host, the scripts'
/// ports, or a capability path on a Second Life host. The relay's own pages
/// (`www.casperdns.com`) are CasperTech's; the names under it are scripts'.
/// An ordinary link for `link_trust::classify`.
pub fn leads_to_script(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase()) else {
        return false;
    };
    if matches!(host.as_str(), "casperdns.com" | "www.casperdns.com") {
        return false;
    }
    // `/cap/<id>`, not a page that has "cap" in its address
    let path = crate::slapp::unescape(parsed.path());
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let capability = parts.any(|part| part.eq_ignore_ascii_case("cap")) && parts.next().is_some_and(|id| id.parse::<uuid::Uuid>().is_ok());
    let simulator = host.split('.').any(|label| label.starts_with("simhost"));
    REGION_DOMAINS.iter().any(|domain| in_domain(&host, domain))
        || (crate::link_trust::second_life_host(&format!("https://{host}/"))
            && (simulator || matches!(parsed.port(), Some(12043 | 12046)) || capability))
}

/// The link leads to a region rather than to a site: a host of
/// `REGION_DOMAINS` or a `simhost` one, a port other than the scheme's
/// (scripts' HTTP-in listen on 12043 and 12046), or a capability path
/// (`/cap/<id>`). Its preview never loads by itself, whatever the trust of
/// its domain. Read on the URL alone, when a line's previews are decided.
pub fn waits_for_click(url: &str) -> bool {
    leads_to_region(url, None)
}

/// [`waits_for_click`] for an address the preview of `from` leads to: the
/// very server the user clicked, port included, is not another one (a
/// picture site of the user's own answering on another port,
/// `services::picture_host_ok`).
fn leads_to_region(url: &str, from: Option<&reqwest::Url>) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    let same_server = from.is_some_and(|from| from.origin() == parsed.origin());
    let Some(host) = parsed.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase()) else {
        return false;
    };
    (parsed.port().is_some() && !same_server)
        || parsed.path().to_ascii_lowercase().contains("/cap/")
        || host.split('.').any(|label| label.starts_with("simhost"))
        || REGION_DOMAINS.iter().any(|domain| in_domain(&host, domain))
}

/// The preview a link of a message gets in a conversation: none, or what it
/// shows and whether it loads by itself. Links of objects and links to
/// regions (`waits_for_click`) wait for a click whatever the settings.
pub fn decide(s: &Settings, place: Place, from: Sender, url: &str) -> Option<(Target, Start)> {
    let on = match place {
        Place::Im => s.ims,
        Place::Group => s.groups,
        Place::Nearby => s.nearby,
    };
    if !on {
        return None;
    }
    let target = target(url)?;
    let host = host(url)?;
    let adult = services::adult_media_site(&host);
    if (adult && !s.adult_previews) || s.hidden_sites.iter().any(|d| in_domain(&host, d)) {
        return None;
    }
    let start = match crate::link_trust::classify(url) {
        Trust::Dangerous(_) => return None,
        Trust::Trusted if s.load != Load::Never => Start::Load,
        Trust::Unknown if s.load == Load::All => Start::Load,
        _ => Start::Ask,
    };
    // only a preview about to load by itself is looked at further
    let by_itself = start == Start::Load && from == Sender::Resident && !waits_for_click(url) && !adult;
    Some((target, if by_itself { Start::Load } else { Start::Ask }))
}

#[test]
fn adult_site_media_waits_for_an_explicit_preview_click() {
    let settings = Settings {
        load: Load::All,
        adult_previews: true,
        ..Settings::default()
    };
    for url in [
        "https://www.redgifs.com/watch/example",
        "https://media.redgifs.com/example.gif",
        "https://cdn.phncdn.com/example.jpg",
        "https://www.redgifs.com/ifr/example",
        "https://www.pornhub.com/embed/phabcdef",
        "https://www.xvideos.com/embedframe/123456",
        "https://www.pornhub.com/view_video.php?viewkey=phabcdef",
        "https://www.xvideos.com/video.example/title",
        "https://onlyfans.com/123456789/example",
    ] {
        assert!(decide(&Settings::default(), Place::Im, Sender::Resident, url).is_none(), "{url}");
        assert!(blurred_until_clicked(url));
        assert!(
            matches!(decide(&settings, Place::Im, Sender::Resident, url), Some((_, Start::Ask))),
            "{url}"
        );
    }
}

#[test]
fn new_video_providers_wait_for_consent_under_known_sites() {
    let known = Settings::default();
    let all = Settings {
        load: Load::All,
        ..known.clone()
    };
    for url in [
        "https://streamable.com/hn8hq",
        "https://www.tiktok.com/@scout2015/video/6718335390845095173",
        "https://kick.com/chessbrah",
        "https://geo.dailymotion.com/player/x8lr5.html?video=x84sh87",
    ] {
        assert!(
            matches!(decide(&known, Place::Im, Sender::Resident, url), Some((_, Start::Ask))),
            "{url}"
        );
        assert!(
            matches!(decide(&all, Place::Im, Sender::Resident, url), Some((_, Start::Load))),
            "{url}"
        );
        assert!(
            matches!(decide(&all, Place::Im, Sender::Object, url), Some((_, Start::Ask))),
            "{url}"
        );
        let mut hidden = known.clone();
        hidden.hidden_sites.push(host(url).unwrap());
        assert!(decide(&hidden, Place::Im, Sender::Resident, url).is_none(), "{url}");
    }
}

#[test]
fn tiktok_opens_the_provider_controls_without_asking_it_to_autoplay() {
    let url = "https://www.tiktok.com/@scout2015/video/6718335390845095173";
    let clip = Clip::of(&format!("{url}?tracking=keep-out")).unwrap();
    assert_eq!(clip.tiktok_post().as_deref(), Some(url));
    assert!(clip.requires_player_click());
    assert!(clip.player().contains("autoplay=0"));
    let page = clip_page(&clip, 100, 1);
    assert!(!page.contains("postMessage"));
    assert!(page.contains(TIKTOK_PLAYBACK_ERROR));
    assert!(page.contains("code === 2005"));
    assert!(page.contains("[1001, 2001, 3001].includes(code)"));
    assert!(page.contains("event.source !== frame.contentWindow"));
    assert!(page.contains("event.origin !== 'https://www.tiktok.com'"));
}

#[test]
fn tiktok_failure_is_read_only_from_the_local_clip_page() {
    let clip = Clip::of("https://www.tiktok.com/@scout2015/video/6718335390845095173").unwrap();
    let page = clip.player_page(&PlayerOptions::default(), 1);
    assert_eq!(tiktok_failure(&page), None);
    for (marker, reason) in [
        (TIKTOK_PLAYBACK_ERROR, TikTokFailure::Playback),
        (TIKTOK_RATE_LIMIT, TikTokFailure::RateLimited),
    ] {
        assert_eq!(tiktok_failure(&format!("{page}#{marker}")), Some(reason));
        assert_eq!(tiktok_failure(&format!("https://www.tiktok.com/clip#{marker}")), None);
        assert_eq!(tiktok_failure(&format!("{page}#{marker}-other")), None);
    }
}

pub fn adult_link(url: &str) -> bool {
    host(url).is_some_and(|host| services::adult_media_site(&host))
}

/// A picture decoded for its card.
pub struct Picture {
    /// One frame, or those of an animated GIF with how long each shows.
    pub frames: Vec<(egui::ColorImage, Duration)>,
    /// Its size as sent, in pixels.
    pub size: [u32; 2],
    /// A small blurred copy (group chats, until clicked).
    pub blurred: egui::ColorImage,
}

/// What YouTube says of a video.
pub struct VideoInfo {
    pub title: String,
    pub channel: String,
    pub thumbnail: Option<Picture>,
    /// Width over height of the video itself (oEmbed's player size), when
    /// YouTube says it: a portrait short, an old 4:3 clip.
    pub aspect: Option<f32>,
}

/// What a clip's card shows before it plays.
pub struct ClipInfo {
    pub clip: Clip,
    pub title: String,
    pub channel: String,
    /// The picture its service gives (Gyazo); a file alone has none.
    pub thumbnail: Option<Picture>,
    /// Width over height, when known before it plays.
    pub aspect: Option<f32>,
}

pub struct PostInfo {
    pub title: String,
    pub channel: String,
    pub summary: String,
}

pub enum Content {
    Post(PostInfo, Option<(Picture, String)>),
    Picture(Picture),
    Video(VideoInfo),
    Clip(ClipInfo),
    OversizedVideo {
        clip: Clip,
        size: u64,
    },
    /// The picture of a service's page, with the address it came from (the
    /// enlargement asks it again in more detail).
    Page {
        picture: Picture,
        source: String,
        /// The post's network marks it sensitive: blurred until clicked.
        sensitive: bool,
    },
}

/// Why a link has no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Larger than `MAX_BYTES` (its size when the server said it).
    TooLarge(Option<u64>),
    /// The answer is not a picture (a web page, an unknown format).
    NotPicture,
    /// No answer, an error, a redirect off the trusted sites.
    Unavailable,
}

/// The clients previews download with: `trusted_only`, redirects must stay
/// on the trusted sites. Neither ever reaches this computer or the local
/// network: a redirect there stops, and names resolve to public addresses
/// only (`PublicOnly`). A link written with such an address gets no preview
/// in the first place (`link_trust`).
///
/// Behind a proxy of the viewer the proxy resolves the names, so the public
/// address check cannot run on the resolved addresses: the link's own check
/// (`link_trust::leads_to_local_network`) and the redirects' still run, and
/// a public name the proxy's network resolves to one of its own machines is
/// the remaining risk (stricter than the Legacy Viewer, which has no check).
pub fn client(trusted_only: bool) -> Option<reqwest::Client> {
    aurora_proxy::http_client(|b| configure(trusted_only, b))
        .map_err(|e| log::warn!("link previews: no HTTP client: {e}"))
        .ok()
}

fn configure(trusted_only: bool, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    configure_requests(trusted_only, false, builder).timeout(Duration::from_secs(20))
}

fn configure_requests(trusted_only: bool, https_only: bool, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        let to = attempt.url().as_str();
        let off_trusted = trusted_only && crate::link_trust::classify(to) != Trust::Trusted;
        // a redirect never leads a preview to a region (`waits_for_click`):
        // only a link the user clicked may name one
        let region = leads_to_region(to, attempt.previous().first());
        if attempt.previous().len() >= MAX_REDIRECTS
            || off_trusted
            || (https_only && attempt.url().scheme() != "https")
            || region
            || crate::link_trust::leads_to_local_network(to)
        {
            attempt.stop()
        } else {
            attempt.follow()
        }
    });
    public_only(
        builder
            .user_agent(format!("{} (link preview)", aurora_version::user_agent()))
            .connect_timeout(Duration::from_secs(10))
            .retry(reqwest::retry::never())
            .redirect(policy),
    )
}

/// Check known lengths without downloading media or changing link consent.
/// Hosts without a useful HEAD response keep the normal streaming preview.
pub async fn check_video_preview_size(client: &reqwest::Client, content: Content) -> Content {
    if let Content::Clip(info) = &content
        && let Some(source) = info.clip.download_url()
        && let Ok(response) = client.head(source).timeout(Duration::from_secs(5)).send().await
        && response.status() == reqwest::StatusCode::OK
        && video_save::is_video(&response)
        && let Some(size) = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
        && size > MAX_VIDEO_PREVIEW_BYTES
    {
        return Content::OversizedVideo {
            clip: info.clip.clone(),
            size,
        };
    }
    content
}

/// The `PublicOnly` resolver, when the names are resolved here: behind a
/// proxy of the viewer it would only resolve the proxy's own name (and refuse
/// a proxy on this computer or the local network).
pub(crate) fn public_only(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    if aurora_proxy::rule().proxies_http() {
        builder
    } else {
        builder.dns_resolver(PublicOnly)
    }
}

/// The name resolver of the previews: the system's, keeping only the
/// public addresses (`link_trust::is_public_ip`). The connection uses the
/// very addresses kept here, so a name that resolves to the local network,
/// now or on a second lookup, is never reached. The Destination Guide's
/// pictures use it too (`destination_guide.rs`).
pub(crate) struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(public_addresses(name.as_str().to_owned()))
    }
}

async fn public_addresses(host: String) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    let lookup = host.clone();
    let found = tokio::task::spawn_blocking(move || {
        // proxy-guard: only without a proxy of the viewer (`public_only`)
        std::net::ToSocketAddrs::to_socket_addrs(&(lookup.as_str(), 0)).map(|addrs| addrs.collect::<Vec<_>>())
    })
    .await??;
    let public: Vec<std::net::SocketAddr> = found.into_iter().filter(|a| crate::link_trust::is_public_ip(a.ip())).collect();
    if public.is_empty() {
        log::debug!("link preview: {host} has no public address");
        return Err(format!("{host}: no public address").into());
    }
    Ok(Box::new(public.into_iter()))
}

/// The body of `url`, at most `max` bytes, and its content type.
async fn download(client: &reqwest::Client, url: &str, accept: &str, max: u64) -> Result<(Vec<u8>, String), Failure> {
    let mut resp = client.get(url).header(reqwest::header::ACCEPT, accept).send().await.map_err(|e| {
        log::debug!("link preview {url}: {e}");
        Failure::Unavailable
    })?;
    if !resp.status().is_success() {
        log::debug!("link preview {url}: {}", resp.status());
        return Err(Failure::Unavailable);
    }
    let kind = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(len) = resp.content_length()
        && len > max
    {
        return Err(Failure::TooLarge(Some(len)));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| Failure::Unavailable)? {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > max {
            return Err(Failure::TooLarge(None));
        }
    }
    Ok((body, kind))
}

/// Download and decode the picture of `url`.
pub async fn fetch_picture(client: &reqwest::Client, url: &str) -> Result<Picture, Failure> {
    fetch_picture_sized(client, url, MAX_SIDE).await
}

/// Only the single open enlargement needs this resolution (at most 16 MiB
/// of pixels). Cards and animated GIFs retain their existing memory budgets.
pub async fn fetch_enlarged_picture(client: &reqwest::Client, url: &str) -> Result<Picture, Failure> {
    fetch_picture_sized(client, url, 2048).await
}

async fn fetch_picture_sized(client: &reqwest::Client, url: &str, side: u32) -> Result<Picture, Failure> {
    let (body, kind) = download(client, url, "image/webp,image/png,image/*;q=0.8", MAX_BYTES).await?;
    // a picture says so, or says nothing precise about itself
    if !(kind.starts_with("image/") || kind.is_empty() || kind.starts_with("application/octet-stream")) {
        return Err(Failure::NotPicture);
    }
    if url.starts_with("https://share.redd.it/preview/post/") && reddit_default_share_image(&body) {
        return Err(Failure::Unavailable);
    }
    tokio::task::spawn_blocking(move || {
        if side == MAX_SIDE {
            decode(&body)
        } else {
            decode_sized(&body, side)
        }
    })
    .await
    .unwrap_or(Err(Failure::NotPicture))
}

/// Reddit currently returns this exact branding image when no post-specific
/// poster is available. Other sharing images still go through the decoder.
fn reddit_default_share_image(bytes: &[u8]) -> bool {
    use sha2::{Digest, Sha256};
    bytes.len() == 54_014
        && Sha256::digest(bytes)[..]
            == [
                0x70, 0xcf, 0xf6, 0x67, 0x8c, 0xc4, 0x6e, 0x8c, 0xe8, 0x95, 0x2f, 0x45, 0x87, 0x12, 0x85, 0xdf, 0xf8, 0xad, 0xbd, 0x10,
                0x7c, 0x0f, 0xc1, 0xca, 0x77, 0x2e, 0x83, 0xec, 0xbc, 0x0a, 0x85, 0x17,
            ]
}

/// The most of a page or a feed read for the picture it names: the tags
/// that name it are in the head.
const HEAD_BYTES: usize = 256 * 1024;
/// The longest pause a server's rate limit gets.
const MAX_PAUSE: Duration = Duration::from_secs(300);

/// Reddit answers one request a minute or so to a client without an
/// account: after it says to wait, no request reaches it until then.
static REDDIT_PAUSE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// The beginning of a text answer, up to `HEAD_BYTES` or the end of the
/// head (or of the feed's first entry), and the pause the server asked for
/// (`x-ratelimit-reset` once nothing is left, or a 429).
async fn text_head(client: &reqwest::Client, url: &str, accept: &str, end: &str) -> (Result<String, Failure>, Option<Duration>) {
    let mut resp = match client.get(url).header(reqwest::header::ACCEPT, accept).send().await {
        Ok(resp) => resp,
        Err(e) => {
            log::debug!("link preview {url}: {e}");
            return (Err(Failure::Unavailable), None);
        }
    };
    let header = |name: &str| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let exhausted = header("x-ratelimit-remaining").is_some_and(|left| left < 1.0);
    let pause = (exhausted || resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS).then(|| {
        let secs = header("x-ratelimit-reset").or_else(|| header("retry-after")).unwrap_or(60.0);
        Duration::from_secs_f64(secs.clamp(1.0, MAX_PAUSE.as_secs_f64()))
    });
    if !resp.status().is_success() {
        log::debug!("link preview {url}: {}", resp.status());
        return (Err(Failure::Unavailable), pause);
    }
    let mut body = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            Ok(None) => break,
            Err(_) => return (Err(Failure::Unavailable), pause),
        }
        if body.len() >= HEAD_BYTES || body.windows(end.len()).any(|w| w.eq_ignore_ascii_case(end.as_bytes())) {
            break;
        }
    }
    body.truncate(HEAD_BYTES);
    (Ok(String::from_utf8_lossy(&body).into_owned()), pause)
}

/// The picture an image service's page leads to: the address of the
/// picture, judged as a link would be, then the picture (`Content::Page`);
/// a Gyazo video capture leads to its file instead (`Content::Clip`).
/// `trusted_only`: a load allowed by the trust of the site stays on trusted
/// sites.
pub async fn fetch_page(client: &reqwest::Client, url: &str, trusted_only: bool) -> Result<Content, Failure> {
    use services::Step;
    let (mut service, mut step) = services::recognize(url).ok_or(Failure::NotPicture)?;
    if let Step::PublisherLink(url) = &step {
        match resolve_publisher_link(url, trusted_only).await {
            Some(resolved) => (service, step) = resolved,
            None if matches!(host(url).as_deref(), Some("xhslink.com" | "xhslink.cn")) => {
                return Ok(publisher_link_card(aurora_i18n::tr!("ui-chat-preview-rednote-post")));
            }
            None => return Err(Failure::Unavailable),
        }
    }
    let mut sensitive = false;
    let source = match step {
        Step::Direct(source) => Some(source),
        Step::OEmbed(endpoint) => {
            let body = download(client, &endpoint, "application/json", 64 * 1024)
                .await
                .ok()
                .map(|(body, _)| body);
            // a Gyazo video capture plays in a video card (#983)
            if let Some(found) = body.as_deref().and_then(|body| services::clip_from_oembed(service, url, body)) {
                return Ok(Content::Clip(fetch_found_clip(client, found).await));
            }
            body.and_then(|body| services::from_oembed(service, &body))
        }
        Step::Head(page) => {
            if service == Service::Site
                && let Some(media) = configured_direct_media(client, &page).await
            {
                return Ok(media);
            }
            let html = text_head(client, &page, "text/html", "</head>").await.0?;
            if let Some(found) = services::clip_from_head(service, &page, &html) {
                return Ok(Content::Clip(fetch_found_clip(client, found).await));
            }
            if service == Service::Site
                && let Some((post, poster)) = services::configured_page_card(&page, &html)
            {
                let picture = match poster.filter(|source| {
                    !waits_for_click(source)
                        && match crate::link_trust::classify(source) {
                            Trust::Dangerous(_) => false,
                            Trust::Unknown => !trusted_only,
                            Trust::Trusted => true,
                        }
                }) {
                    Some(source) => post_picture(client, source).await,
                    None => None,
                };
                return Ok(Content::Post(post, picture));
            }
            services::from_head(service, &html)
        }
        Step::PublisherLink(_) => return Err(Failure::Unavailable),
        Step::Publisher(page) => {
            let owner = host(&page);
            if owner.as_deref() == Some("mgtv.com") {
                let html = text_head(client, &page, "text/html", "</html>").await.0?;
                let post = services::mango_episode(&page, &html).ok_or(Failure::Unavailable)?;
                let picture = match services::publisher_poster(&page, &html) {
                    Some(source) => post_picture(client, source).await,
                    None => None,
                };
                return Ok(Content::Post(post, picture));
            }
            if matches!(owner.as_deref(), Some("t.me" | "xiaohongshu.com")) {
                let rednote = owner.as_deref() == Some("xiaohongshu.com");
                let html = text_head(client, &page, "text/html", "</html>").await.0.ok();
                let found = html.as_deref().and_then(|html| {
                    if rednote {
                        services::rednote_post(&page, html)
                    } else {
                        services::telegram_post(&page, html)
                    }
                });
                let Some(found) = found else {
                    return if rednote {
                        Ok(publisher_link_card(aurora_i18n::tr!("ui-chat-preview-rednote-post")))
                    } else {
                        Err(Failure::Unavailable)
                    };
                };
                if let Some(clip) = found.clip {
                    let video = services::FoundClip {
                        clip,
                        title: found.post.title,
                        channel: found.post.channel,
                        posters: found.poster.into_iter().collect(),
                        size: None,
                    };
                    return Ok(Content::Clip(fetch_found_clip(client, video).await));
                }
                let picture = match found.poster {
                    Some(source) => post_picture(client, source).await,
                    None => None,
                };
                return Ok(Content::Post(found.post, picture));
            }
            if let Some(endpoint) = services::douyin_embed_endpoint(&page)
                && let Ok((body, _)) = download(client, endpoint.as_str(), "application/json", 64 * 1024).await
                && let Some(found) = services::douyin_embed(&page, &body)
            {
                return Ok(Content::Clip(fetch_found_clip(client, found).await));
            }
            if let Some(endpoint) = services::dailymotion_oembed(&page)
                && let Ok((body, _)) = download(client, endpoint.as_str(), "application/json", 64 * 1024).await
                && let Some((post, poster)) = services::from_dailymotion_oembed(&page, &body)
            {
                let picture = match poster {
                    Some(source) => post_picture(client, source).await,
                    None => None,
                };
                return Ok(Content::Post(post, picture));
            }
            let answer = text_head(client, &page, "text/html", "</head>").await.0;
            if owner.as_deref() == Some("onlyfans.com")
                && !answer
                    .as_ref()
                    .is_ok_and(|html| reqwest::Url::parse(&page).is_ok_and(|url| services::published_post_matches(&url, html)))
            {
                return Ok(publisher_link_card(aurora_i18n::tr!("ui-chat-preview-onlyfans-post")));
            }
            let html = answer?;
            if let Some(found) = services::arte_clip(&page, &html)
                .or_else(|| services::naver_tv_clip(&page, &html))
                .or_else(|| services::soop_clip(&page, &html))
                .or_else(|| services::snapchat_clip(&page, &html))
                .or_else(|| services::adult_clip(&page, &html))
                .or_else(|| services::chinese_post_clip(&page, &html))
            {
                return Ok(Content::Clip(fetch_found_clip(client, found).await));
            }
            let title = services::metadata(&html, &["og:title", "twitter:title"]).ok_or(Failure::Unavailable)?;
            let channel = services::metadata(&html, &["author", "og:site_name"])
                .or_else(|| host(&page))
                .unwrap_or_default();
            let summary = services::metadata(&html, &["og:description", "twitter:description"])
                .or_else(|| {
                    (owner.as_deref() == Some("xiaohongshu.com"))
                        .then(|| services::metadata(&html, &["description"]))
                        .flatten()
                })
                .unwrap_or_default();
            let picture = match services::publisher_poster(&page, &html) {
                Some(source) => post_picture(client, source).await,
                None => None,
            };
            return Ok(Content::Post(PostInfo { title, channel, summary }, picture));
        }
        Step::Post(endpoint) => {
            let body = download(client, &endpoint, "application/json", HEAD_BYTES as u64)
                .await
                .ok()
                .map(|(body, _)| body);
            if let Some(found) = body.as_deref().and_then(|body| services::clip_from_post(service, body)) {
                return Ok(Content::Clip(fetch_found_clip(client, found).await));
            }
            body.and_then(|body| services::from_post(service, &body)).map(|(source, marked)| {
                sensitive = marked;
                source
            })
        }
        Step::Feed { feed, page, share_image } => {
            let embed_card = match reddit_embed_preview(client, &page).await {
                Some(Content::Post(post, None)) => Some(post),
                Some(preview) => return Ok(preview),
                None => None,
            };
            let now = std::time::Instant::now();
            let paused = REDDIT_PAUSE.lock().ok().and_then(|p| *p).is_some_and(|until| now < until);
            if !paused {
                let (answer, pause) = text_head(client, &feed, "application/atom+xml", "</entry>").await;
                if let (Some(pause), Ok(mut until)) = (pause, REDDIT_PAUSE.lock()) {
                    *until = Some(now + pause);
                }
                if let Ok(xml) = answer {
                    if let Some(found) = services::clip_from_feed(&xml)
                        && let Ok(aspect) = stream_info(client, &found.clip).await
                    {
                        let mut info = fetch_found_clip(client, found).await;
                        info.aspect = aspect.or(info.aspect);
                        return Ok(Content::Clip(info));
                    }
                    if let Some(post) = services::reddit_feed(&xml) {
                        let picture = reddit_post_picture(client, &page, &share_image, Some(&xml)).await;
                        return Ok(Content::Post(post, picture));
                    }
                }
            }
            {
                let endpoint = reqwest::Url::parse_with_params("https://www.reddit.com/oembed", [("url", page.as_str())])
                    .map_err(|_| Failure::Unavailable)?;
                if let Some(data) = download(client, endpoint.as_str(), "application/json", 64 * 1024)
                    .await
                    .ok()
                    .and_then(|(body, _)| serde_json::from_slice::<serde_json::Value>(&body).ok())
                    && let Some(title) = data["title"].as_str().filter(|title| !title.trim().is_empty())
                {
                    return Ok(Content::Post(
                        PostInfo {
                            title: title.chars().take(200).collect(),
                            channel: reddit_permalink_channel(&page, data["author_name"].as_str()),
                            summary: String::new(),
                        },
                        reddit_post_picture(client, &page, &share_image, None).await,
                    ));
                }
            }
            if let Some(post) = embed_card {
                return Ok(Content::Post(post, reddit_post_picture(client, &page, &share_image, None).await));
            }
            None
        }
    };
    let Some(source) = source else {
        log::debug!("link preview {url}: no picture on the page");
        return Err(Failure::Unavailable);
    };
    match crate::link_trust::classify(&source) {
        Trust::Dangerous(_) => return Err(Failure::Unavailable),
        Trust::Unknown if trusted_only => return Err(Failure::Unavailable),
        _ if leads_to_region(&source, reqwest::Url::parse(url.trim()).ok().as_ref()) => return Err(Failure::Unavailable),
        _ => {}
    }
    let picture = fetch_picture(client, &source).await?;
    Ok(Content::Page {
        picture,
        source,
        sensitive,
    })
}

fn publisher_link_card(title: &str) -> Content {
    Content::Post(
        PostInfo {
            title: title.to_owned(),
            channel: String::new(),
            summary: String::new(),
        },
        None,
    )
}

async fn resolve_publisher_link(url: &str, trusted_only: bool) -> Option<(Service, services::Step)> {
    let original = reqwest::Url::parse(url).ok()?;
    let client = aurora_proxy::http_client(|builder| {
        configure_requests(trusted_only, true, builder)
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
    })
    .ok()?;
    let answer = client.get(url).send().await.ok()?;
    if !answer.status().is_redirection() {
        return None;
    }
    let location = answer.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
    services::publisher_short_destination(&original, original.join(location).ok()?)
}

async fn configured_direct_media(client: &reqwest::Client, page: &str) -> Option<Content> {
    let original = reqwest::Url::parse(page).ok()?;
    let answer = client.head(page).send().await.ok()?.error_for_status().ok()?;
    if answer.url().origin() != original.origin() {
        return None;
    }
    let kind = answer.headers().get(reqwest::header::CONTENT_TYPE)?.to_str().ok()?;
    match kind.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" => {
            let picture = fetch_picture(client, page).await.ok()?;
            Some(Content::Page {
                picture,
                source: page.to_owned(),
                sensitive: false,
            })
        }
        "video/mp4" | "video/webm" => {
            let clip = Clip::configured_file(page)?;
            fetch_clip(client, &clip).await.ok().map(Content::Clip)
        }
        _ => None,
    }
}

async fn reddit_embed_entry(client: &reqwest::Client, page: &str) -> Option<services::RedditEmbed> {
    let embed = page.replacen("https://www.reddit.com/", "https://embed.reddit.com/", 1);
    let (body, _) = download(client, &embed, "text/html", 768 * 1024).await.ok()?;
    services::reddit_embed(page, std::str::from_utf8(&body).ok()?)
}

async fn reddit_progressive_clip(client: &reqwest::Client, entry: &services::RedditEmbed) -> Option<ClipInfo> {
    let (clip, (width, height)) = entry.video.as_ref()?;
    let response = client.head(clip.player()).send().await.ok()?;
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE)?.to_str().ok()?;
    if !response.status().is_success() || content_type.split(';').next() != Some("video/mp4") {
        return None;
    }
    let thumbnail = match &entry.poster {
        Some(source) => post_picture(client, source.clone()).await.map(|(picture, _)| picture),
        None => None,
    };
    Some(ClipInfo {
        clip: clip.clone(),
        title: entry.post.title.clone(),
        channel: entry.post.channel.clone(),
        thumbnail,
        aspect: aspect(*width, *height),
    })
}

async fn reddit_direct_progressive(client: &reqwest::Client, id: &str) -> Option<ClipInfo> {
    let route = format!("https://www.reddit.com/video/{id}");
    let response = client.get(route).send().await.ok()?;
    let (_, services::Step::Feed { page, .. }) = services::recognize(response.url().as_str())? else {
        return None;
    };
    let entry = reddit_embed_entry(client, &page).await?;
    if !matches!(&entry.clip, Some(Clip(ClipSource::Reddit(source))) if source == id) {
        return None;
    }
    reddit_progressive_clip(client, &entry).await
}

async fn reddit_embed_preview(client: &reqwest::Client, page: &str) -> Option<Content> {
    let entry = reddit_embed_entry(client, page).await?;
    if let Some(source) = &entry.media
        && let Some(picture) = post_picture(client, source.clone()).await
    {
        return Some(Content::Post(entry.post, Some(picture)));
    }
    if let Some(info) = reddit_progressive_clip(client, &entry).await {
        return Some(Content::Clip(info));
    }
    let picture = match entry.poster {
        Some(source) => post_picture(client, source).await,
        None => None,
    };
    if let Some(clip) = entry.clip {
        let stream = if clip.native_video() {
            stream_info(client, &clip).await
        } else {
            Ok(None)
        };
        if let Ok(aspect_from_stream) = stream {
            let aspect = aspect_from_stream.or_else(|| {
                picture
                    .as_ref()
                    .and_then(|(p, _)| aspect(f64::from(p.size[0]), f64::from(p.size[1])))
            });
            return Some(Content::Clip(ClipInfo {
                clip,
                title: entry.post.title,
                channel: entry.post.channel,
                thumbnail: picture.map(|(picture, _)| picture),
                aspect,
            }));
        }
    }
    Some(Content::Post(entry.post, picture))
}

async fn reddit_post_picture(client: &reqwest::Client, page: &str, share_image: &str, feed: Option<&str>) -> Option<(Picture, String)> {
    // Prefer the original Reddit animation, then the official share card.
    let sources = feed
        .and_then(services::reddit_animation)
        .into_iter()
        .chain([share_image.to_owned()])
        .chain(feed.and_then(services::from_feed));
    for source in sources {
        if let Some(picture) = post_picture(client, source).await {
            return Some(picture);
        }
    }

    // Some posts only publish a real poster on their public permalink.
    let head = text_head(client, page, "text/html", "</head>").await.0.ok()?;
    post_picture(client, services::from_head(Service::Reddit, &head)?).await
}

async fn post_picture(client: &reqwest::Client, source: String) -> Option<(Picture, String)> {
    Some((fetch_picture(client, &source).await.ok()?, source))
}

fn reddit_permalink_channel(page: &str, author: Option<&str>) -> String {
    if let Ok(page) = reqwest::Url::parse(page)
        && let Some(mut parts) = page.path_segments()
        && parts.next() == Some("r")
        && let Some(community) = parts.next()
        && !community.is_empty()
        && community.len() <= 80
        && community.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return format!("r/{community}");
    }
    author.unwrap_or_default().chars().take(80).collect()
}

#[test]
fn youku_requires_the_application_id_supplied_by_the_publisher() {
    let url = "https://player.youku.com/embed/XNjMzNzY4MjYxNg%3D%3D?client_id=example123&extra=1";
    let clip = Clip::of(url).unwrap();
    assert!(clip.requires_player_click());
    assert_eq!(
        clip.player(),
        "https://player.youku.com/embed/XNjMzNzY4MjYxNg==?client_id=example123"
    );
    assert!(Clip::of(url.split('?').next().unwrap()).is_none());
    assert!(Clip::of(&url.replace("player.youku.com", "player.youku.com.example.org")).is_none());
}

#[test]
fn dailymotion_needs_explicit_player_and_video_ids_for_inline_playback() {
    let embed = "https://geo.dailymotion.com/player/x8lr5.html?video=x84sh87";
    assert!(matches!(target(embed), Some(Target::Clip(clip)) if clip.player() == embed && clip.requires_player_click()));
    assert!(matches!(target("https://www.dailymotion.com/video/x84sh87"), Some(Target::Page(_))));
    assert!(target("https://geo.dailymotion.com/player.html?video=x84sh87").is_none());
    assert!(target("https://geo.dailymotion.com.invalid.example/player/x8lr5.html?video=x84sh87").is_none());
}

#[test]
fn reddit_preview_byline_uses_the_community_of_the_permalink() {
    assert_eq!(
        reddit_permalink_channel("https://www.reddit.com/r/funnyvideos/comments/15byye8/example/", Some("example")),
        "r/funnyvideos"
    );
    assert_eq!(
        reddit_permalink_channel("https://www.reddit.com/comments/15byye8/", Some("example")),
        "example"
    );
}

/// A clip a service's page leads to, with its thumbnail: the first of its
/// addresses that gives a picture. Its shape comes from the service, else
/// from the thumbnail.
async fn fetch_found_clip(client: &reqwest::Client, found: services::FoundClip) -> ClipInfo {
    let mut thumbnail = None;
    for poster in &found.posters {
        if let Ok(picture) = fetch_picture(client, poster).await {
            thumbnail = Some(picture);
            break;
        }
    }
    let aspect = found
        .size
        .and_then(|(w, h)| aspect(w, h))
        .or_else(|| thumbnail.as_ref().and_then(|t| aspect(f64::from(t.size[0]), f64::from(t.size[1]))));
    ClipInfo {
        clip: found.clip,
        title: found.title,
        channel: found.channel,
        thumbnail,
        aspect,
    }
}

async fn stream_info(client: &reqwest::Client, clip: &Clip) -> Result<Option<f32>, Failure> {
    let (body, _) = download(client, &clip.player(), "application/vnd.apple.mpegurl", 64 * 1024)
        .await
        .map_err(|_| Failure::Unavailable)?;
    parse_stream_manifest(std::str::from_utf8(&body).map_err(|_| Failure::Unavailable)?)
}

/// A media playlist need not declare dimensions. Require a rendition or segment
/// before showing Play, even when a server answers with HTTP 200.
fn parse_stream_manifest(text: &str) -> Result<Option<f32>, Failure> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next() != Some("#EXTM3U") {
        return Err(Failure::Unavailable);
    }
    let mut playable = false;
    let mut tag = None;
    for line in lines {
        if line.starts_with('#') {
            if line.starts_with("#EXT-X-STREAM-INF:") || line.starts_with("#EXTINF:") {
                tag = Some(line);
            }
        } else if let Some(tag) = tag.take() {
            playable = true;
            let dimensions = tag
                .strip_prefix("#EXT-X-STREAM-INF:")
                .and_then(|attrs| attrs.split(',').find_map(|part| part.strip_prefix("RESOLUTION=")));
            if let Some((width, height)) = dimensions.and_then(|dimensions| dimensions.split_once('x'))
                && let (Ok(width), Ok(height)) = (width.parse(), height.parse())
                && let Some(aspect) = aspect(width, height)
            {
                return Ok(Some(aspect));
            }
        }
    }
    if playable { Ok(None) } else { Err(Failure::Unavailable) }
}

#[test]
fn reddit_stream_requires_media_without_requiring_dimensions() {
    assert_eq!(
        parse_stream_manifest("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=360x640\nvideo.m3u8").unwrap(),
        Some(360.0 / 640.0)
    );
    assert_eq!(parse_stream_manifest("#EXTM3U\n#EXTINF:2.0,\nsegment.ts").unwrap(), None);
    assert!(parse_stream_manifest("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=360x640").is_err());
    assert!(parse_stream_manifest("<html>Video unavailable</html>").is_err());
}

pub async fn fetch_clip(client: &reqwest::Client, clip: &Clip) -> Result<ClipInfo, Failure> {
    let mut info = ClipInfo {
        clip: clip.clone(),
        title: String::new(),
        channel: String::new(),
        thumbnail: None,
        aspect: None,
    };
    if let ClipSource::Reddit(id) = &clip.0 {
        let stream = stream_info(client, clip).await;
        // Reddit shares can publish a combined MP4 for the same clip. Using it
        // keeps picture and sound together on native players with HLS issues.
        if let Ok(Some(progressive)) = tokio::time::timeout(Duration::from_secs(8), reddit_direct_progressive(client, id)).await {
            return Ok(progressive);
        }
        info.aspect = stream?;
        return Ok(info);
    }
    let ClipSource::Hosted(video) = &clip.0 else {
        return Ok(info);
    };
    info.aspect = video.aspect();
    let Some(endpoint) = video.oembed() else {
        let page = video.page();
        if let Ok(html) = text_head(client, &page, "text/html", "</head>").await.0 {
            info.title = services::metadata(&html, &["og:title", "twitter:title"])
                .filter(|title| !matches!(video, hosted::Hosted::TwitchVideo(_)) || !title.eq_ignore_ascii_case("Twitch"))
                .unwrap_or_default();
            info.channel = services::metadata(&html, &["author", "video:actor"]).unwrap_or_default();
            if let Some(poster) = services::metadata(&html, &["og:image", "twitter:image"]).and_then(|url| video.poster(&url)) {
                info.thumbnail = fetch_picture(client, &poster).await.ok();
            }
        }
        return Ok(info);
    };
    if let Some(data) = download(client, &endpoint, "application/json", 64 * 1024)
        .await
        .ok()
        .and_then(|(bytes, _)| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter(|data| data["type"].as_str() == Some("video"))
    {
        info.title = data["title"].as_str().unwrap_or_default().chars().take(200).collect();
        info.channel = data["author_name"].as_str().unwrap_or_default().chars().take(80).collect();
        info.aspect = info
            .aspect
            .or_else(|| data["width"].as_f64().zip(data["height"].as_f64()).and_then(|(w, h)| aspect(w, h)));
        if let Some(poster) = data["thumbnail_url"].as_str().and_then(|url| video.poster(url)) {
            info.thumbnail = fetch_picture(client, &poster).await.ok();
        }
    }
    Ok(info)
}

/// Title, channel and picture of a video.
pub async fn fetch_video(client: &reqwest::Client, video: &Video) -> Result<VideoInfo, Failure> {
    // a private or removed video has no oEmbed: its card still opens it
    let about = match download(client, &video.oembed(), "application/json", 64 * 1024).await {
        Ok((body, _)) => serde_json::from_slice::<serde_json::Value>(&body).ok(),
        Err(_) => None,
    };
    let text = |key: &str| {
        about
            .as_ref()
            .and_then(|v| v[key].as_str())
            .map(|s| s.chars().take(200).collect::<String>())
            .unwrap_or_default()
    };
    let thumbnail = fetch_picture(client, &video.thumbnail()).await.ok();
    if about.is_none() && thumbnail.is_none() {
        return Err(Failure::Unavailable);
    }
    let aspect = about.as_ref().and_then(|v| aspect(v["width"].as_f64()?, v["height"].as_f64()?));
    Ok(VideoInfo {
        title: text("title"),
        channel: text("author_name"),
        thumbnail,
        aspect,
    })
}

/// A video's width over height, from sizes that make sense only.
fn aspect(w: f64, h: f64) -> Option<f32> {
    let a = (w / h) as f32;
    (w > 0.0 && h > 0.0 && a.is_finite() && (0.2..=5.0).contains(&a)).then_some(a)
}

fn color_image(img: &image::RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

/// The blurred copy: small, blurred again, drawn stretched.
fn blurred(img: &image::DynamicImage) -> egui::ColorImage {
    let small = img.resize(48, 48, image::imageops::FilterType::Triangle).to_rgba8();
    color_image(&image::imageops::blur(&small, 3.0))
}

/// Fit `(w, h)` within `side` on its longest side.
fn fit(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w.max(h) <= side {
        return (w, h);
    }
    let scale = side as f32 / w.max(h) as f32;
    (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    )
}

/// Decode a picture (PNG, JPEG, GIF, WebP, BMP), its frames when animated.
pub fn decode(bytes: &[u8]) -> Result<Picture, Failure> {
    decode_sized(bytes, MAX_SIDE)
}

fn decode_sized(bytes: &[u8], side: u32) -> Result<Picture, Failure> {
    let format = image::guess_format(bytes).map_err(|_| Failure::NotPicture)?;
    if format == image::ImageFormat::Gif {
        return decode_gif(bytes);
    }
    // an animated WebP (#983) animates as a GIF does
    if format == image::ImageFormat::WebP
        && let Ok(decoder) = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes))
        && decoder.has_animation()
    {
        return animation_frames(decoder, GIF_MAX_SIDE, GIF_MAX_FRAMES, GIF_BUDGET);
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(DECODE_LIMIT);
    limits.max_image_height = Some(DECODE_LIMIT);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| {
        log::debug!("link preview: cannot decode: {e}");
        Failure::NotPicture
    })?;
    let size = [img.width(), img.height()];
    let (w, h) = fit(img.width(), img.height(), side);
    let kept = if (w, h) == (img.width(), img.height()) {
        img
    } else {
        img.resize(w, h, image::imageops::FilterType::Triangle)
    };
    Ok(Picture {
        frames: vec![(color_image(&kept.to_rgba8()), Duration::ZERO)],
        size,
        blurred: blurred(&kept),
    })
}

/// How long a GIF frame shows: browsers draw a delay under 20 ms as 100.
fn frame_delay(delay: image::Delay) -> Duration {
    let (n, d) = delay.numer_denom_ms();
    let ms = n.checked_div(d).unwrap_or(0);
    Duration::from_millis(if ms < 20 { 100 } else { ms as u64 })
}

fn decode_gif(bytes: &[u8]) -> Result<Picture, Failure> {
    decode_animation(bytes, GIF_MAX_SIDE, GIF_MAX_FRAMES, GIF_BUDGET)
}

/// The frames of an animated GIF, fit within `side`, at most `max_frames`
/// and `budget` bytes of pixels: a card keeps a large animation, a tile of
/// the GIF picker (`ui/chat/gif_picker.rs`) a small one.
pub fn decode_animation(bytes: &[u8], side: u32, max_frames: usize, budget: usize) -> Result<Picture, Failure> {
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| Failure::NotPicture)?;
    animation_frames(decoder, side, max_frames, budget)
}

/// The frames of an animation (GIF or WebP), within the limits of
/// `decode_animation`.
fn animation_frames<'a, D>(decoder: D, side: u32, max_frames: usize, budget: usize) -> Result<Picture, Failure>
where
    D: image::AnimationDecoder<'a> + image::ImageDecoder,
{
    let (gw, gh) = decoder.dimensions();
    if gw == 0 || gh == 0 || gw > DECODE_LIMIT || gh > DECODE_LIMIT {
        return Err(Failure::NotPicture);
    }
    let (w, h) = fit(gw, gh, side);
    let mut frames = Vec::new();
    let mut used = 0usize;
    for frame in decoder.into_frames() {
        let Ok(frame) = frame else { break };
        let delay = frame_delay(frame.delay());
        let buffer = frame.into_buffer();
        let buffer = if (w, h) == buffer.dimensions() {
            buffer
        } else {
            image::imageops::resize(&buffer, w, h, image::imageops::FilterType::Triangle)
        };
        used += (w * h * 4) as usize;
        if used > budget || frames.len() >= max_frames {
            break;
        }
        frames.push((color_image(&buffer), delay));
    }
    let first = frames.first().ok_or(Failure::NotPicture)?;
    let first = image::RgbaImage::from_raw(w, h, first.0.pixels.iter().flat_map(|c| c.to_array()).collect())
        .map(image::DynamicImage::ImageRgba8)
        .ok_or(Failure::NotPicture)?;
    Ok(Picture {
        blurred: blurred(&first),
        frames,
        size: [gw, gh],
    })
}

/// Demo mode: the content of a link made here, without network. A link
/// whose file is named `large…` is too large, `missing…` unavailable; a
/// `.gif` is animated; a video is the one of the demo's line.
pub fn demo(target: &Target, url: &str) -> Result<Content, Failure> {
    let file = url.rsplit('/').next().unwrap_or("").to_lowercase();
    if file.starts_with("large") {
        return Err(Failure::TooLarge(Some(24 * 1024 * 1024)));
    }
    if file.starts_with("missing") {
        return Err(Failure::Unavailable);
    }
    match target {
        // a short is upright; the zoo clip is 4:3, as on YouTube
        Target::Video(_) if url.contains("/shorts/") => Ok(Content::Video(VideoInfo {
            title: "Aurora short".into(),
            channel: "Aurora".into(),
            thumbnail: Some(demo_still(480, 360, 1)),
            aspect: Some(9.0 / 16.0),
        })),
        Target::Video(_) => Ok(Content::Video(VideoInfo {
            title: "Me at the zoo".into(),
            channel: "jawed".into(),
            thumbnail: Some(demo_still(480, 360, 1)),
            aspect: Some(4.0 / 3.0),
        })),
        // a file names no shape; its page reports it once it plays
        Target::Clip(clip) => Ok(Content::Clip(ClipInfo {
            clip: clip.clone(),
            title: String::new(),
            channel: String::new(),
            thumbnail: None,
            aspect: None,
        })),
        Target::Picture if file.ends_with(".gif") || file.ends_with(".webp") => Ok(Content::Picture(demo_gif())),
        Target::Picture => Ok(Content::Picture(demo_still(640, 480, 0))),
        // the saved answers of each service lead to the picture's address,
        // Gyazo's video capture to its clip
        Target::Page(_) if let Some(found) = services::demo_clip(url) => Ok(Content::Clip(ClipInfo {
            clip: found.clip,
            title: found.title,
            channel: found.channel,
            thumbnail: Some(demo_still(640, 360, 1)),
            aspect: Some(16.0 / 9.0),
        })),
        Target::Page(Service::Reddit) if let Some((post, source)) = services::demo_reddit_post(url) => {
            Ok(Content::Post(post, source.map(|url| (demo_still(640, 480, 0), url))))
        }
        Target::Page(service) => {
            let (source, sensitive) = services::demo_source(url).ok_or(Failure::Unavailable)?;
            let picture = match service {
                Service::Gyazo | Service::Bluesky => demo_still(640, 360, 0),
                Service::Imgur => demo_still(480, 600, 1),
                Service::Lightshot | Service::X => demo_still(640, 400, 1),
                Service::Flickr | Service::Reddit | Service::Site => demo_still(640, 480, 0),
                Service::Giphy | Service::Tenor => demo_gif(),
            };
            Ok(Content::Page {
                picture,
                source,
                sensitive,
            })
        }
    }
}

/// A landscape drawn here: a sky, a sun, two ridges.
fn demo_still(w: u32, h: u32, variant: u32) -> Picture {
    let sky = if variant == 0 { [42, 47, 74] } else { [29, 33, 53] };
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let sun = ((fx - 0.75).powi(2) + (fy - 0.28).powi(2)).sqrt() < 0.09;
        let ridge = fy > 0.75 - 0.25 * (fx * 7.0).sin().abs() * (1.0 - fx * 0.5);
        let front = fy > 0.86 - 0.08 * (fx * 4.0 + 1.0).sin();
        let rgb = if front {
            [79, 70, 229]
        } else if ridge {
            [61, 58, 110]
        } else if sun {
            [252, 211, 77]
        } else {
            let t = 1.0 - fy * 0.4;
            [(sky[0] as f32 * t) as u8, (sky[1] as f32 * t) as u8, (sky[2] as f32 * t) as u8]
        };
        image::Rgba([rgb[0], rgb[1], rgb[2], 255])
    });
    let img = image::DynamicImage::ImageRgba8(img);
    Picture {
        frames: vec![(color_image(&img.to_rgba8()), Duration::ZERO)],
        size: [w, h],
        blurred: blurred(&img),
    }
}

/// Three dots going round: an animated GIF of the demo.
fn demo_gif() -> Picture {
    let (w, h) = (240, 180);
    let frames: Vec<(egui::ColorImage, Duration)> = (0..12)
        .map(|i| {
            let a = i as f32 / 12.0 * std::f32::consts::TAU;
            let img = image::RgbaImage::from_fn(w, h, |x, y| {
                let dots = [([244, 114, 182], 0.0), ([94, 234, 212], 2.1), ([252, 211, 77], 4.2)];
                for (rgb, phase) in dots {
                    let (cx, cy) = (120.0 + 50.0 * (a + phase).cos(), 90.0 + 40.0 * (a + phase).sin());
                    if (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) < 22.0f32.powi(2) {
                        return image::Rgba([rgb[0], rgb[1], rgb[2], 255]);
                    }
                }
                image::Rgba([38, 42, 64, 255])
            });
            (color_image(&img), Duration::from_millis(80))
        })
        .collect();
    let first = image::DynamicImage::ImageRgba8(
        image::RgbaImage::from_raw(w, h, frames[0].0.pixels.iter().flat_map(|c| c.to_array()).collect()).unwrap_or_default(),
    );
    Picture {
        blurred: blurred(&first),
        frames,
        size: [w, h],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, start: u32) -> Option<Target> {
        Some(Target::Video(Video { id: id.into(), start }))
    }

    #[test]
    fn youtube_links_are_videos_with_their_start() {
        assert_eq!(target("https://www.youtube.com/watch?v=jNQXAC9IVRw"), video("jNQXAC9IVRw", 0));
        assert_eq!(target("https://youtu.be/jNQXAC9IVRw?t=90"), video("jNQXAC9IVRw", 90));
        assert_eq!(
            target("https://m.youtube.com/watch?v=jNQXAC9IVRw&t=1m30s"),
            video("jNQXAC9IVRw", 90)
        );
        assert_eq!(target("https://youtube.com/shorts/jNQXAC9IVRw"), video("jNQXAC9IVRw", 0));
        assert_eq!(
            target("https://www.youtube.com/live/jNQXAC9IVRw?t=1h2m3s"),
            video("jNQXAC9IVRw", 3723)
        );
        assert_eq!(target("https://music.youtube.com/watch?v=jNQXAC9IVRw"), video("jNQXAC9IVRw", 0));
        // not a video: a channel, a short id, another site's "watch"
        assert_eq!(target("https://www.youtube.com/@channel"), None);
        assert_eq!(target("https://www.youtube.com/watch?v=short"), None);
        assert_eq!(target("https://example.com/watch?v=jNQXAC9IVRw"), None);
    }

    #[test]
    fn pictures_are_named_by_their_file() {
        assert_eq!(target("https://i.imgur.com/k3Xr9Qa.JPG"), Some(Target::Picture));
        assert_eq!(target("https://i.gyazo.com/5f2c0e.gif?x=1"), Some(Target::Picture));
        assert_eq!(target("http://pics.example.net/scene.webp"), Some(Target::Picture));
        // a page of Imgur leads to its picture (#923), another site's does not
        assert_eq!(target("https://imgur.com/gallery/abc"), Some(Target::Page(Service::Imgur)));
        assert_eq!(target("https://example.net/gallery/abc"), None);
        assert_eq!(target("ftp://example.net/scene.png"), None);
        assert_eq!(target("https://example.net/scene.png.html"), None);
    }

    fn clip(file: &str) -> Option<Target> {
        Some(Target::Clip(Clip(ClipSource::File(file.into()))))
    }

    #[test]
    fn reddit_video_uses_the_combined_stream_instead_of_a_silent_rendition() {
        let url = "https://v.redd.it/5o5cu4n0upeb1";
        let clip = Clip::of(url).expect("Reddit video");
        assert_eq!(Clip::of(&format!("{url}/DASH_1080.mp4?source=fallback")), Some(clip.clone()));
        assert_eq!(clip.player_page(&PlayerOptions::default(), 0), format!("{url}/HLSPlaylist.m3u8"));
        assert!(blurred_until_clicked(url));
        assert!(Clip::of(&format!("{url}/DASH_AUDIO_128.mp4")).is_none());
        assert!(Clip::of("https://v.redd.it.evil.example/5o5cu4n0upeb1").is_none());
    }

    #[test]
    fn regional_video_players_use_provider_owned_urls() {
        let cases = [
            (
                "https://www.tiktok.com/@scout2015/video/6718335390845095173?tracking=keep-out",
                "https://www.tiktok.com/player/v1/6718335390845095173?autoplay=0&force_muted=0&rel=0",
            ),
            (
                "https://www.bilibili.com/video/BV1B7411m7LV/?p=2&tracking=keep-out",
                "https://player.bilibili.com/player.html?bvid=BV1B7411m7LV&p=2&autoplay=1&muted=0",
            ),
            (
                "https://www.twitch.tv/example/clip/IncredulousAbstemiousFennelImGlitch",
                "https://clips.twitch.tv/embed?clip=IncredulousAbstemiousFennelImGlitch&parent=127.0.0.1&autoplay=true&muted=false",
            ),
            (
                "https://framatube.org/w/9c9de5e8-0a1e-484a-b099-e80766180a6d",
                "https://framatube.org/videos/embed/9c9de5e8-0a1e-484a-b099-e80766180a6d?autoplay=1&muted=0&p2p=0",
            ),
            (
                "https://instagram.com/reel/DfF3eqGSKKc/?igsh=tracking",
                "https://www.instagram.com/reel/DfF3eqGSKKc/embed/",
            ),
            (
                "https://m.facebook.com/reel/1557618349384047/",
                "https://www.facebook.com/plugins/video.php?href=https%3A%2F%2Fwww.facebook.com%2Freel%2F1557618349384047%2F&autoplay=false",
            ),
            (
                "https://www.twitch.tv/videos/123456",
                "https://player.twitch.tv/?video=v123456&parent=127.0.0.1&autoplay=true&muted=false",
            ),
        ];
        for (url, player) in cases {
            let Some(Target::Clip(clip)) = target(url) else {
                panic!("expected a playable video for {url}");
            };
            assert_eq!(clip.player(), player);
            assert_eq!(Clip::of(clip.source().as_ref()), Some(clip));
        }
        for url in [
            "http://www.tiktok.com/@scout2015/video/6718335390845095173",
            "https://www.tiktok.com/@name/photo/6718335390845095173",
            "https://www.tiktok.com.evil.example/@name/video/6718335390845095173",
            "https://www.bilibili.com/video/not-a-video",
            "https://www.twitch.tv/directory",
            "https://clips.twitch.tv/IncredulousAbstemiousFennelImGlitch%26parent=example.com",
        ] {
            assert!(Clip::of(url).is_none(), "{url}");
        }
    }

    #[test]
    fn hosted_clip_uses_provider_player_and_keeps_vimeo_privacy_hash() {
        let streamable = Clip::of("https://streamable.com/e/Demo42?loop=0").unwrap();
        assert_eq!(streamable.source(), "https://streamable.com/Demo42");
        assert_eq!(streamable.player(), "https://streamable.com/e/Demo42?autoplay=1");
        let streamable_page = clip_page(&streamable, 100, 42);
        assert!(streamable_page.contains("send('unmute')"));
        assert!(streamable_page.contains("e.origin!==origin||e.source!==frame.contentWindow"));

        let vimeo = Clip::of("https://vimeo.com/123456789/deadbeef42").unwrap();
        assert_eq!(
            Clip::of("https://player.vimeo.com/video/123456789?h=deadbeef42"),
            Some(vimeo.clone())
        );
        let page = clip_answer("GET /clip?k=42&src=https%3A%2F%2Fvimeo.com%2F123456789%2Fdeadbeef42 HTTP/1.1").unwrap();
        assert!(page.contains("https://player.vimeo.com/video/123456789?h=deadbeef42&amp;autoplay=1&amp;muted=0"));
        assert!(page.contains("allow=\"autoplay; fullscreen; encrypted-media\""));
        for url in [
            "https://streamable.com/pricing",
            "https://streamable.com:444/Demo42",
            "https://streamable.com@elsewhere.example/Demo42",
            "https://notvimeo.com/123456789",
            "https://vimeo.com/123456789/%22%3E",
        ] {
            assert_eq!(target(url), None, "{url}");
        }
    }

    /// A video file is a clip on a trusted site only, over https, without
    /// credentials or port (#983); an Imgur `.gifv` is its `.mp4`.
    #[test]
    fn video_files_are_clips_on_trusted_sites_only() {
        let gyazo = "https://i.gyazo.com/0a1b2c3d4e5f60718293a4b5c6d7e8f9.mp4";
        assert_eq!(target(gyazo), clip(gyazo));
        assert_eq!(
            target("https://i.imgur.com/DemoClp.gifv?x=1#top"),
            clip("https://i.imgur.com/DemoClp.mp4")
        );
        assert_eq!(
            target("https://media1.giphy.com/media/demo/giphy.WEBM"),
            clip("https://media1.giphy.com/media/demo/giphy.WEBM")
        );
        assert_eq!(target("https://videos.example.net/clip.mp4"), None);
        assert_eq!(target("http://i.imgur.com/DemoClp.mp4"), None);
        assert_eq!(target("https://someone@i.imgur.com/DemoClp.mp4"), None);
        assert_eq!(target("https://i.imgur.com:8443/DemoClp.mp4"), None);
        // another site's .gifv is nothing
        assert_eq!(target("https://videos.example.net/clip.gifv"), None);
        // a trusted clip loads by itself, or waits for a click as set
        let s = Settings::default();
        assert_eq!(
            decide(&s, Place::Im, Sender::Resident, gyazo),
            Some((clip(gyazo).unwrap(), Start::Load))
        );
        let never = Settings {
            load: Load::Never,
            ..Settings::default()
        };
        assert_eq!(
            decide(&never, Place::Im, Sender::Resident, gyazo),
            Some((clip(gyazo).unwrap(), Start::Ask))
        );
    }

    /// A Gyazo video capture leads to its file and its thumbnail, a 640
    /// wide copy first; a photo's answer is no clip.
    #[test]
    fn a_gyazo_video_capture_leads_to_its_clip() {
        let page = "https://gyazo.com/9F8E7D6C5B4A39281706F5E4D3C2B1A0";
        let found = services::clip_from_oembed(Service::Gyazo, page, include_bytes!("link_preview/fixtures/gyazo_video.json")).unwrap();
        assert_eq!(found.clip.source(), "https://i.gyazo.com/9f8e7d6c5b4a39281706f5e4d3c2b1a0.mp4");
        assert_eq!(found.posters.len(), 2);
        assert!(found.posters[0].starts_with("https://thumb.gyazo.com/thumb/640_w/"));
        assert!(found.posters[1].starts_with("https://thumb.gyazo.com/thumb/116_w/"));
        // the sizes Gyazo leaves empty give no shape
        assert_eq!(found.size, None);
        let photo = include_bytes!("link_preview/fixtures/gyazo_oembed.json");
        assert!(services::clip_from_oembed(Service::Gyazo, page, photo).is_none());
        let video = include_bytes!("link_preview/fixtures/gyazo_video.json");
        assert!(services::clip_from_oembed(Service::Flickr, page, video).is_none());
        // a thumbnail on another site is dropped, the clip kept
        let elsewhere = br#"{"type":"video","thumbnail_url":"https://example.net/t.jpg","width":640,"height":360}"#;
        let found = services::clip_from_oembed(Service::Gyazo, page, elsewhere).unwrap();
        assert!(found.posters.is_empty());
        assert_eq!(found.size, Some((640.0, 360.0)));
        assert!(matches!(
            demo(&Target::Page(Service::Gyazo), page),
            Ok(Content::Clip(c)) if c.clip.source().ends_with("9f8e7d6c5b4a39281706f5e4d3c2b1a0.mp4") && c.thumbnail.is_some()
        ));
    }

    /// The page of an image service gets a picture card, which loads by
    /// itself: the services are trusted sites (#923). Their pictures' own
    /// files stay pictures.
    #[test]
    fn image_service_pages_get_a_picture_that_loads_by_itself() {
        let s = Settings::default();
        for (url, service) in [
            ("https://gyazo.com/0a1b2c3d4e5f60718293a4b5c6d7e8f9", Service::Gyazo),
            ("https://flic.kr/p/2nDemoAb", Service::Flickr),
            ("https://imgur.com/a/DemoAlb", Service::Imgur),
            ("https://prnt.sc/demo42", Service::Lightshot),
            ("https://redd.it/demo01", Service::Reddit),
            ("https://www.reddit.com/media?url=https%3A%2F%2Fi.redd.it%2Fa.jpeg", Service::Reddit),
            (
                "https://bsky.app/profile/aurora-demo.bsky.social/post/3demopost2abc",
                Service::Bluesky,
            ),
            ("https://x.com/AuroraDemo/status/1850000000000000001", Service::X),
            ("https://twitter.com/AuroraDemo/status/1850000000000000001", Service::X),
        ] {
            assert_eq!(target(url), Some(Target::Page(service)), "{url}");
            assert_eq!(
                decide(&s, Place::Im, Sender::Resident, url),
                Some((Target::Page(service), Start::Load)),
                "{url}"
            );
        }
        for url in [
            "https://i.redd.it/demo01picture.jpeg",
            "https://preview.redd.it/demo01picture.jpg?width=640&s=1",
            "https://live.staticflickr.com/65535/1_2_c.jpg",
            "https://image.prntscr.com/image/Dm0Aur0raExample.png",
        ] {
            assert_eq!(
                decide(&s, Place::Im, Sender::Resident, url),
                Some((Target::Picture, Start::Load)),
                "{url}"
            );
        }
        // a hidden site hides its pages too
        let hidden = Settings {
            hidden_sites: vec!["prnt.sc".into()],
            ..s
        };
        assert_eq!(decide(&hidden, Place::Im, Sender::Resident, "https://prnt.sc/demo42"), None);
    }

    /// A page or a feed is read up to its head only, and the pause a rate
    /// limit asks for is kept.
    #[test]
    fn a_page_is_read_to_its_head_and_its_rate_limit_kept() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = test_client();
        let head = "<html><head><meta property=og:image content=x></head>";
        let tail = "<body>".to_owned() + &"x".repeat(HEAD_BYTES * 2) + "</body></html>";
        let (base, thread) = server(vec![
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nx-ratelimit-remaining: 0.0\r\nx-ratelimit-reset: 42\r\n\r\n{head}{tail}"
            )
            .into_bytes(),
            b"HTTP/1.1 429 Too Many Requests\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_vec(),
            format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\n\r\n{tail}").into_bytes(),
        ]);
        let get = |path: &str| rt.block_on(text_head(&client, &format!("{base}/{path}"), "text/html", "</head>"));
        let (page, pause) = get("a");
        let page = page.ok().unwrap();
        assert!(page.starts_with(head) && page.len() <= HEAD_BYTES, "{}", page.len());
        assert_eq!(pause, Some(Duration::from_secs(42)));
        let (page, pause) = get("b");
        assert_eq!(page.err(), Some(Failure::Unavailable));
        assert_eq!(pause, Some(Duration::from_secs(60)));
        // no head: never more than the limit
        let (page, pause) = get("c");
        assert_eq!(page.ok().map(|p| p.len()), Some(HEAD_BYTES));
        assert_eq!(pause, None);
        thread.join().unwrap();
    }

    #[test]
    fn invalid_rate_limit_delays_fall_back_and_later_requests_complete() {
        let cases = [
            ("Retry-After: NaN", Duration::from_secs(60)),
            ("Retry-After: inf", Duration::from_secs(60)),
            ("Retry-After: -inf", Duration::from_secs(60)),
            ("x-ratelimit-reset: NaN\r\nRetry-After: 7", Duration::from_secs(7)),
            ("x-ratelimit-reset: inf\r\nRetry-After: 8", Duration::from_secs(8)),
            ("Retry-After: invalid", Duration::from_secs(60)),
            ("Retry-After: -2", Duration::from_secs(1)),
            ("Retry-After: 999999999999999999999999", MAX_PAUSE),
            ("Retry-After: 0.5", Duration::from_secs(1)),
            ("Retry-After: 1.5", Duration::from_millis(1500)),
        ];
        let mut answers: Vec<_> = cases
            .iter()
            .map(|(header, _)| {
                format!("HTTP/1.1 429 Too Many Requests\r\nConnection: close\r\nContent-Length: 0\r\n{header}\r\n\r\n").into_bytes()
            })
            .collect();
        let head = "<html><head></head>";
        answers.push(
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{head}",
                head.len()
            )
            .into_bytes(),
        );
        let (base, thread) = server(answers);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = test_client();
        for (index, (header, expected)) in cases.iter().enumerate() {
            let (page, pause) = rt.block_on(text_head(&client, &format!("{base}/{index}"), "text/html", "</head>"));
            assert_eq!(page.err(), Some(Failure::Unavailable), "{header}");
            assert_eq!(pause, Some(*expected), "{header}");
        }
        let (page, pause) = rt.block_on(text_head(&client, &format!("{base}/valid"), "text/html", "</head>"));
        assert_eq!(page.unwrap(), head);
        assert_eq!(pause, None);
        thread.join().unwrap();
    }

    /// One live answer of each service that has public examples, from this
    /// machine: `cargo test --workspace live_image_services -- --ignored
    /// --nocapture`. Reddit answers once a minute or so.
    #[test]
    #[ignore = "network"]
    fn live_image_services() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = client(true).unwrap();
        for url in [
            // the example of Flickr's API documentation, and its short link
            "https://www.flickr.com/photos/bees/2341623661/",
            "https://flic.kr/p/4yVr8K",
            // a well-known public post
            "https://www.reddit.com/r/pics/comments/haucpf/",
            // public posts of Bluesky's own account (a picture) and of X (a
            // video's thumbnail)
            "https://bsky.app/profile/bsky.app/post/3mxu3hsnebc2v",
            "https://x.com/elonmusk/status/1585341984679469056",
            // no such picture: no card
            "https://gyazo.com/0123456789abcdef0123456789abcdef",
            "https://x.com/i/status/1",
        ] {
            match rt.block_on(fetch_page(&client, url, true)) {
                Ok(Content::Page {
                    picture: p,
                    source,
                    sensitive,
                }) => println!("{url}: {}x{} from {source}, sensitive {sensitive}", p.size[0], p.size[1]),
                Ok(_) => println!("{url}: not a page's picture"),
                Err(f) => println!("{url}: {f:?}"),
            }
        }
    }

    #[test]
    fn the_rules_decide_what_loads_by_itself() {
        let s = Settings::default();
        let trusted = "https://i.imgur.com/a.png";
        let unknown = "https://pics.example.net/a.png";
        assert_eq!(
            decide(&s, Place::Im, Sender::Resident, trusted),
            Some((Target::Picture, Start::Load))
        );
        assert_eq!(
            decide(&s, Place::Im, Sender::Resident, unknown),
            Some((Target::Picture, Start::Ask))
        );
        // the nearby chat is off by default, groups on
        assert_eq!(decide(&s, Place::Nearby, Sender::Resident, trusted), None);
        assert_eq!(
            decide(&s, Place::Group, Sender::Resident, trusted),
            Some((Target::Picture, Start::Load))
        );
        // a link that hides its destination never gets one
        assert_eq!(decide(&s, Place::Im, Sender::Resident, "https://bit.ly/a.png"), None);
        assert_eq!(decide(&s, Place::Im, Sender::Resident, "http://192.168.1.2/a.png"), None);
        let never = Settings {
            load: Load::Never,
            ..s.clone()
        };
        assert_eq!(
            decide(&never, Place::Im, Sender::Resident, trusted),
            Some((Target::Picture, Start::Ask))
        );
        let all = Settings {
            load: Load::All,
            ..s.clone()
        };
        assert_eq!(
            decide(&all, Place::Im, Sender::Resident, unknown),
            Some((Target::Picture, Start::Load))
        );
        // a hidden site, its subdomains included, not a look-alike
        let hidden = Settings {
            hidden_sites: vec!["imgur.com".into()],
            ..s
        };
        assert_eq!(decide(&hidden, Place::Im, Sender::Resident, trusted), None);
        assert!(decide(&hidden, Place::Im, Sender::Resident, "https://notimgur.com/a.png").is_some());
    }

    /// The links of objects and the links to regions (a simulator, a
    /// script's HTTP-in address, another port, a capability path) wait for
    /// a click, whatever the trust of their domain and the settings.
    #[test]
    fn link_previews_wait_for_a_click_on_region_hosts_and_object_links() {
        let all = Settings {
            load: Load::All,
            ..Settings::default()
        };
        let trusted = "https://i.imgur.com/a.png";
        for place in [Place::Im, Place::Group] {
            assert_eq!(decide(&all, place, Sender::Object, trusted), Some((Target::Picture, Start::Ask)));
            assert_eq!(decide(&all, place, Sender::Resident, trusted), Some((Target::Picture, Start::Load)));
        }
        for url in [
            "https://simhost-0a1b2c3d4e5f6a7b8.agni.secondlife.io:12043/cap/00000000-0000-0000-0000-000000000000/a.png",
            "http://simhost-0a1b2c3d4e5f6a7b8.agni.secondlife.io/a.png",
            "https://simhost-0a1b2c3d4e5f6a7b8.aditi.secondlife.io/a.png",
            "https://sim1234.agni.lindenlab.com/a.png",
            "https://sim1234.aditi.lindenlab.com/a.png",
            "https://demo.casperdns.com/a.png",
            "https://i.imgur.com:8443/a.png",
            "https://pics.example.net:12046/a.png",
            "https://secondlife.com/CAP/demo/a.png",
        ] {
            assert!(waits_for_click(url), "{url}");
            for s in [Settings::default(), all.clone()] {
                assert_eq!(
                    decide(&s, Place::Im, Sender::Resident, url),
                    Some((Target::Picture, Start::Ask)),
                    "{url}"
                );
            }
        }
        for url in [
            trusted,
            "https://secondlife.com/a.png",
            "https://i.imgur.com:443/a.png",
            "https://pics.example.net/capture/a.png",
        ] {
            assert!(!waits_for_click(url), "{url}");
        }
    }

    /// A page the user clicked on another port leads to its picture there,
    /// and to no other port, server or capability.
    #[test]
    fn a_clicked_page_leads_to_its_own_port_only() {
        let page = reqwest::Url::parse("https://cloud.example.org:8443/s/DemoShare7xKq2").unwrap();
        assert!(waits_for_click(page.as_str()), "the page itself waits for a click");
        assert!(!leads_to_region(
            "https://cloud.example.org:8443/s/DemoShare7xKq2/preview",
            Some(&page)
        ));
        assert!(!leads_to_region("https://cloud.example.org/s/DemoShare7xKq2/preview", Some(&page)));
        for url in [
            "https://cloud.example.org:12043/s/a.png",
            "http://cloud.example.org:8443/s/a.png",
            "https://pics.example.net:8443/s/a.png",
            "https://cloud.example.org:8443/cap/demo/a.png",
        ] {
            assert!(leads_to_region(url, Some(&page)), "{url}");
        }
        // a page without a port, whose preview may load by itself
        let plain = reqwest::Url::parse("https://cloud.example.org/s/DemoShare7xKq2").unwrap();
        assert!(leads_to_region("https://cloud.example.org:8443/s/a.png", Some(&plain)));
    }

    /// A picture site's page gets a card (#1063), which waits for a click
    /// like any site not trusted; the list is normalized.
    #[test]
    fn a_picture_site_s_page_is_not_trusted_for_being_listed() {
        // the same list as the tests of `services.rs`, which share it
        configure_sites(
            &["https://www.Cloud.Example.org/s/x".into(), "not a site".into()],
            &["cloud.example.org"],
        );
        let page = "https://cloud.example.org/s/DemoShare7xKq2";
        let s = Settings::default();
        assert_eq!(
            decide(&s, Place::Im, Sender::Resident, page),
            Some((Target::Page(Service::Site), Start::Ask))
        );
        let all = Settings { load: Load::All, ..s };
        assert_eq!(
            decide(&all, Place::Im, Sender::Resident, page),
            Some((Target::Page(Service::Site), Start::Load))
        );
        assert_eq!(target("https://other.example.net/s/DemoShare7xKq2"), None);
    }

    #[test]
    fn the_player_starts_where_the_link_said() {
        let v = Video {
            id: "jNQXAC9IVRw".into(),
            start: 90,
        };
        assert_eq!(
            v.player(&PlayerOptions::default()),
            "https://www.youtube-nocookie.com/embed/jNQXAC9IVRw?autoplay=1&rel=0&enablejsapi=1&hl=en&start=90"
        );
        assert!(v.oembed().ends_with("v%3DjNQXAC9IVRw"));
    }

    /// The settings become the player's options: its volume in YouTube's
    /// 0-100, the interface in the viewer's language, the subtitles in the
    /// one chosen or the viewer's.
    #[test]
    fn the_settings_set_the_players_volume_language_and_subtitles() {
        let mut s = Settings::default();
        assert_eq!(
            s.player_options("fr"),
            PlayerOptions {
                volume: 100,
                subtitles: None,
                language: "fr".into(),
                clock: false,
            }
        );
        s.video_volume = 0.304;
        s.subtitles = true;
        assert_eq!(s.player_options("fr").volume, 30);
        assert_eq!(s.player_options("fr").subtitles.as_deref(), Some("fr"));
        s.subtitle_language = "pt-BR".into();
        assert_eq!(s.player_options("fr").subtitles.as_deref(), Some("pt-BR"));
        // a code that could break the address is ignored
        s.subtitle_language = "fr&x=1".into();
        assert_eq!(s.player_options("de").subtitles.as_deref(), Some("de"));
        assert_eq!(s.player_options("<b>").language, "en");
        s.video_volume = 7.0;
        assert_eq!(s.player_options("en").volume, 100);
        let v = Video {
            id: "jNQXAC9IVRw".into(),
            start: 0,
        };
        assert!(
            v.player(&s.player_options("de"))
                .ends_with("enablejsapi=1&hl=de&cc_load_policy=1&cc_lang_pref=de")
        );
    }

    #[test]
    fn a_video_s_aspect_comes_from_sizes_that_make_sense() {
        assert_eq!(aspect(200.0, 150.0), Some(4.0 / 3.0));
        assert_eq!(aspect(113.0, 200.0), Some(113.0 / 200.0));
        assert_eq!(aspect(0.0, 150.0), None);
        assert_eq!(aspect(200.0, 0.0), None);
        assert_eq!(aspect(5000.0, 10.0), None);
    }

    /// The local page serves a checked video only: nothing of the request
    /// reaches the page but an id and a number.
    #[test]
    fn the_player_page_holds_a_checked_video_only() {
        let page = player_answer("GET /youtube/jNQXAC9IVRw?start=5&vol=30&hl=fr&cc=de HTTP/1.1", 4321).unwrap();
        assert!(page.contains(concat!(
            "src=\"https://www.youtube-nocookie.com/embed/jNQXAC9IVRw?autoplay=1&rel=0&enablejsapi=1&hl=fr",
            "&cc_load_policy=1&cc_lang_pref=de&start=5&amp;origin="
        )));
        // the volume kept reaches the page's script
        assert!(page.contains("v=30,"));
        // options that could break the page fall back to safe values
        let page = player_answer("GET /youtube/jNQXAC9IVRw?vol=900&hl=%3Cb%3E&cc=x\" HTTP/1.1", 4321).unwrap();
        assert!(page.contains("v=100,"));
        assert!(page.contains("enablejsapi=1&hl=en&amp;origin"));
        assert!(page.contains("referrerpolicy=\"strict-origin-when-cross-origin\""));
        assert!(player_answer("GET /youtube/<script>x</s HTTP/1.1", 4321).is_none());
        assert!(player_answer("GET /youtube/jNQXAC9IVRw\"onload HTTP/1.1", 4321).is_none());
        assert!(player_answer("GET /etc/passwd HTTP/1.1", 4321).is_none());
        assert!(player_answer("POST /youtube/jNQXAC9IVRw HTTP/1.1", 4321).is_none());
        // a start that is not a number is ignored
        assert!(
            player_answer("GET /youtube/jNQXAC9IVRw?start=x\" HTTP/1.1", 4321)
                .unwrap()
                .contains("hl=en&amp;origin")
        );
    }

    /// The page reports the player's volume to `/volume`, a number from 0
    /// to 100 and nothing else.
    #[test]
    fn the_player_reports_its_volume_as_a_number_only() {
        assert_eq!(volume_answer("GET /volume?v=30 HTTP/1.1"), Some(30));
        assert_eq!(volume_answer("GET /volume?v=0 HTTP/1.1"), Some(0));
        assert_eq!(volume_answer("GET /volume?v=101 HTTP/1.1"), None);
        assert_eq!(volume_answer("GET /volume?v=-1 HTTP/1.1"), None);
        assert_eq!(volume_answer("POST /volume?v=30 HTTP/1.1"), None);
        assert_eq!(volume_answer("GET /youtube/jNQXAC9IVRw HTTP/1.1"), None);
    }

    /// The page of a clip holds a file that is a clip as a link would name
    /// it, escaped, sends no referrer and starts at the volume kept;
    /// anything else gets no page.
    #[test]
    fn the_clip_page_holds_a_checked_file_only() {
        let file = "https://i.imgur.com/DemoClp.mp4?a=1&b=2";
        let page = clip_answer("GET /clip?k=42&vol=30&src=https%3A%2F%2Fi.imgur.com%2FDemoClp.mp4%3Fa%3D1%26b%3D2 HTTP/1.1").unwrap();
        assert!(page.contains("src=\"https://i.imgur.com/DemoClp.mp4?a=1&amp;b=2\""));
        assert!(page.contains("<meta name=\"referrer\" content=\"no-referrer\">"));
        assert!(page.contains("let volume = 30;") && page.contains("/aspect?k=42&w="));
        assert!(page.contains("autoplay loop playsinline disablepictureinpicture"));
        assert!(!page.contains("autoplay loop controls"));
        assert!(page.contains("id=\"speed\"") && page.contains("id=\"seek\""));
        let untrusted = "GET /clip?k=1&src=https%3A%2F%2Fvideos.example.net%2Fclip.mp4 HTTP/1.1";
        assert!(clip_answer(untrusted).is_none());
        // a .gifv names its .mp4 in a link, never in the page
        assert!(clip_answer("GET /clip?k=1&src=https%3A%2F%2Fi.imgur.com%2FDemoClp.gifv HTTP/1.1").is_none());
        assert!(clip_answer("GET /clip?src=https%3A%2F%2Fi.imgur.com%2FDemoClp.mp4 HTTP/1.1").is_none());
        assert!(clip_answer("POST /clip?k=1&src=https%3A%2F%2Fi.imgur.com%2FDemoClp.mp4 HTTP/1.1").is_none());
        assert!(clip_answer("GET /youtube/jNQXAC9IVRw HTTP/1.1").is_none());
        // a volume out of bounds is held within them
        assert!(
            clip_answer("GET /clip?k=1&vol=900&src=https%3A%2F%2Fi.imgur.com%2FDemoClp.mp4 HTTP/1.1")
                .unwrap()
                .contains("let volume = 100;")
        );
        // the address the card opens leads to the same page
        let clip = Clip(ClipSource::File(file.into()));
        let opened = clip.player_page(&PlayerOptions::default(), 7);
        let path = opened
            .split_once("127.0.0.1:")
            .and_then(|(_, rest)| rest.split_once('/'))
            .map(|(_, p)| p)
            .unwrap();
        let page = clip_answer(&format!("GET /{path} HTTP/1.1")).unwrap();
        assert!(page.contains("src=\"https://i.imgur.com/DemoClp.mp4?a=1&amp;b=2\"") && page.contains("k=7&w="));
        assert_eq!(attribute_text("\"'<>&"), "&quot;&#39;&lt;&gt;&amp;");
    }

    /// A clip's page reports its shape as two sizes that make sense.
    #[test]
    fn the_clip_page_reports_its_shape_as_numbers_only() {
        let (key, aspect) = aspect_answer("GET /aspect?k=42&w=1280&h=720 HTTP/1.1").unwrap();
        assert_eq!(key, 42);
        assert!((aspect - 16.0 / 9.0).abs() < 1e-4);
        assert_eq!(aspect_answer("GET /aspect?k=42&w=1280&h=0 HTTP/1.1"), None);
        assert_eq!(aspect_answer("GET /aspect?k=42&w=10000&h=1 HTTP/1.1"), None);
        assert_eq!(aspect_answer("GET /aspect?k=x&w=1&h=1 HTTP/1.1"), None);
        assert_eq!(aspect_answer("GET /aspect?w=1&h=1 HTTP/1.1"), None);
        assert_eq!(aspect_answer("POST /aspect?k=1&w=1&h=1 HTTP/1.1"), None);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn pictures_are_kept_at_the_size_they_are_drawn() {
        let p = decode(&png(1600, 1200)).unwrap();
        assert_eq!(p.size, [1600, 1200]);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.frames[0].0.size, [800, 600]);
        assert!(p.blurred.size[0] <= 48);
        let detail = decode_sized(&png(2400, 1200), 2048).unwrap();
        assert_eq!(detail.size, [2400, 1200]);
        assert_eq!(detail.frames[0].0.size, [2048, 1024]);
        assert_eq!(decode(b"<html>not a picture</html>").err(), Some(Failure::NotPicture));
    }

    #[test]
    fn an_animated_gif_keeps_its_frames_and_delays() {
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).unwrap();
            for (i, ms) in [(0u8, 50u32), (120, 0)] {
                let img = image::RgbaImage::from_pixel(600, 300, image::Rgba([i, 0, 0, 255]));
                let delay = image::Delay::from_numer_denom_ms(ms, 1);
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay)).unwrap();
            }
        }
        let p = decode(&out).unwrap();
        assert_eq!(p.size, [600, 300]);
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.frames[0].0.size, [480, 240]);
        assert_eq!(p.frames[0].1, Duration::from_millis(50));
        // no delay: drawn as browsers do
        assert_eq!(p.frames[1].1, Duration::from_millis(100));
    }

    /// An animated WebP keeps its frames and delays as a GIF does (#983).
    #[test]
    fn an_animated_webp_keeps_its_frames_and_delays() {
        let p = decode(include_bytes!("link_preview/fixtures/anim.webp")).unwrap();
        assert_eq!(p.size, [8, 6]);
        let delays: Vec<_> = p.frames.iter().map(|f| f.1).collect();
        assert_eq!(
            delays,
            [80, 120, 200].map(Duration::from_millis),
            "three frames with their own delays"
        );
        assert_ne!(p.frames[0].0.pixels[0], p.frames[1].0.pixels[0]);
    }

    /// A server answering each connection with one of `answers`.
    fn server(answers: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(&answer);
            }
        });
        (base, thread)
    }

    /// A client for the test server: one connection per request.
    fn test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    #[test]
    fn downloads_stop_at_the_limit_and_refuse_what_is_not_a_picture() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = test_client();
        let (base, thread) = server(vec![
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
                MAX_BYTES + 1
            )
            .into_bytes(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: 4\r\n\r\nhtml".to_vec(),
            b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ]);
        let get = |path: &str| rt.block_on(fetch_picture(&client, &format!("{base}/{path}"))).err();
        assert_eq!(get("big.png"), Some(Failure::TooLarge(Some(MAX_BYTES + 1))));
        assert_eq!(get("page.png"), Some(Failure::NotPicture));
        assert_eq!(get("gone.png"), Some(Failure::Unavailable));
        thread.join().unwrap();
    }

    #[test]
    fn previews_never_reach_this_computer_or_the_local_network() {
        use std::io::{Read, Write};
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let body = png(8, 8);
        let mut picture = format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        picture.extend_from_slice(&body);
        let redirect =
            format!("HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: http://0x7f.1:{port}/b.png\r\nContent-Length: 0\r\n\r\n")
                .into_bytes();
        let answers = vec![redirect.clone(), picture.clone(), redirect, picture];
        let thread = std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(&answer);
            }
        });
        // without the guard, the redirect to 127.0.0.1 (written 0x7f.1) is followed
        let plain = test_client();
        assert!(rt.block_on(fetch_picture(&plain, &format!("{base}/a.png"))).is_ok());
        // the previews' clients stop at it
        let guarded = configure(false, reqwest::Client::builder())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap();
        assert_eq!(
            rt.block_on(fetch_picture(&guarded, &format!("{base}/a.png"))).err(),
            Some(Failure::Unavailable)
        );
        // and a name of this computer resolves to nothing: the waiting
        // picture is not served to them
        assert_eq!(
            rt.block_on(fetch_picture(&guarded, &format!("http://localhost:{port}/c.png")))
                .err(),
            Some(Failure::Unavailable)
        );
        assert!(rt.block_on(fetch_picture(&plain, &format!("{base}/d.png"))).is_ok());
        thread.join().unwrap();
        // the resolver alone
        assert!(rt.block_on(public_addresses("localhost".into())).is_err());
        let name: reqwest::dns::Name = "localhost".parse().unwrap();
        assert!(rt.block_on(reqwest::dns::Resolve::resolve(&PublicOnly, name)).is_err());
    }

    #[test]
    fn a_picture_downloads_and_decodes() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = test_client();
        let body = png(64, 32);
        let mut answer = format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        answer.extend_from_slice(&body);
        let (base, thread) = server(vec![answer]);
        let p = rt.block_on(fetch_picture(&client, &format!("{base}/a.png"))).ok().unwrap();
        assert_eq!(p.size, [64, 32]);
        assert_eq!(p.frames[0].0.size, [64, 32]);
        thread.join().unwrap();
    }

    #[test]
    fn demo_links_show_each_state() {
        let pic = Target::Picture;
        assert!(matches!(demo(&pic, "https://i.imgur.com/demo.jpg"), Ok(Content::Picture(p)) if p.frames.len() == 1));
        assert!(matches!(demo(&pic, "https://i.gyazo.com/demo.gif"), Ok(Content::Picture(p)) if p.frames.len() == 12));
        assert_eq!(
            demo(&pic, "https://i.imgur.com/large.png").err(),
            Some(Failure::TooLarge(Some(24 * 1024 * 1024)))
        );
    }
}

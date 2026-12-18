// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The cards under the links of a conversation (`link_preview.rs` decides,
//! downloads and decodes): a picture, an animated GIF or WebP, a YouTube
//! video or a video file of a trusted site (#983) that plays in its card or
//! in a window of its own, or a card that asks before anything reaches the
//! site. Drawn by all four styles of the Conversations
//! window and its detached conversations. The History window, transcript
//! history and chat lines at the bottom of the screen show links as text.
//!
//! A picture's card: hovered, buttons to open it in the browser, copy it or
//! hide the preview; a click enlarges it over the conversation (`lightbox`);
//! a right click also hides every preview of its site. A group's
//! pictures are blurred until clicked (Preferences › Chat), as are Reddit's
//! and those of a post its network marks sensitive. A preview hidden,
//! asked for or unblurred stays so until the viewer closes; a site hidden
//! from the menu is saved in the settings.

use super::{LineEnv, Seg, segments, web_target};
use crate::link_preview::video_save::{Command as SaveCommand, Outcome as SaveOutcome, Phase as SavePhase, Progress as SaveProgress};
use crate::link_preview::{self as lp, Content, Failure, Place, Start, Target};
use crate::theme::Palette;
use crate::ui::web_view::WebView;
use crate::ui::widgets;
use crate::world::{ChatLine, Origin};
use egui::{Color32, RichText, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

mod clipboard;
mod lightbox;
use lightbox::Lightbox;

/// Flush copied pictures after egui's final UI pass.
pub fn clipboard_update(ctx: &egui::Context, output: &mut egui::PlatformOutput) {
    clipboard::update(ctx, output);
}

/// Cards under one message at most.
const MAX_CARDS: usize = 3;
/// Links kept with their pictures; the least recently drawn go first.
const MAX_ENTRIES: usize = 48;
/// Downloads at once.
const MAX_IN_FLIGHT: usize = 4;
/// Start a video once most of its picture is visible. Keep it playing
/// through small shifts at the edge of the scroll area.
const AUTOPLAY_START_VISIBLE: f32 = 0.5;
const AUTOPLAY_KEEP_VISIBLE: f32 = 0.15;
const BUTTON: f32 = 26.0;
const PLAY: f32 = 56.0;
/// The player window's default width, and the height of its title bar
/// until the window has been measured.
const WINDOW_WIDTH: f32 = 480.0;
const TITLE_BAR: f32 = 30.0;
/// A video's shape when YouTube does not say it.
const DEFAULT_ASPECT: f32 = 16.0 / 9.0;
/// A card never narrower than this under an upright video: its title and
/// buttons keep room.
const MIN_VIDEO_CARD: f32 = 200.0;
/// The player window's id (its place and size are remembered).
const PLAYER_WINDOW: &str = "link_preview_player";
/// The key of a video the viewer plays itself (`Previews::play_video`): no
/// link of the chat has it.
const OWN_VIDEO: u64 = u64::MAX;

/// A picture made into textures.
#[derive(Clone)]
struct Shown {
    frames: Vec<(egui::TextureHandle, Duration)>,
    /// One loop of the frames.
    period: Duration,
    blurred: egui::TextureHandle,
    /// As sent, in pixels.
    size: [u32; 2],
    /// The first frame, for the clipboard.
    copy: Arc<egui::ColorImage>,
    /// Where the picture came from when it is not the link itself (the
    /// page of an image service): the enlargement asks it again.
    source: Option<String>,
    /// A post its network marks sensitive: blurred until clicked.
    sensitive: bool,
}

impl Shown {
    fn new(ctx: &egui::Context, name: &str, p: lp::Picture) -> Shown {
        let copy = Arc::new(p.frames[0].0.clone());
        let period = p.frames.iter().map(|f| f.1).sum();
        let frames = p
            .frames
            .into_iter()
            .enumerate()
            .map(|(i, (img, d))| (ctx.load_texture(format!("{name}#{i}"), img, egui::TextureOptions::LINEAR), d))
            .collect();
        Shown {
            frames,
            period,
            blurred: ctx.load_texture(format!("{name}#blur"), p.blurred, egui::TextureOptions::LINEAR),
            size: p.size,
            copy,
            source: None,
            sensitive: false,
        }
    }

    fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// The frame shown at `time`, and how long until the next one.
    fn frame(&self, time: f64) -> (&egui::TextureHandle, Option<Duration>) {
        if !self.animated() || self.period.is_zero() {
            return (&self.frames[0].0, None);
        }
        let mut at = Duration::from_secs_f64(time.max(0.0)).as_millis() % self.period.as_millis().max(1);
        for (t, d) in &self.frames {
            let ms = d.as_millis();
            if at < ms {
                return (t, Some(Duration::from_millis((ms - at) as u64)));
            }
            at -= ms;
        }
        (&self.frames[0].0, Some(self.frames[0].1))
    }

    /// Its size in a card `width` wide: within a square of that side, never
    /// larger than sent.
    fn fit(&self, width: f32) -> Vec2 {
        let (w, h) = (self.size[0].max(1) as f32, self.size[1].max(1) as f32);
        let scale = (width / w).min(width / h).min(1.0);
        Vec2::new((w * scale).round(), (h * scale).round())
    }
}

enum Entry {
    Post(lp::PostInfo, Option<Shown>),
    /// Asked for, waiting for a download slot.
    Queued,
    Loading,
    Picture(Shown),
    Video {
        title: String,
        channel: String,
        thumbnail: Option<Shown>,
        /// Width over height of the video.
        aspect: f32,
        /// A direct clip or hosted video. YouTube has its own player.
        clip: Option<lp::Clip>,
    },
    OversizedVideo {
        clip: lp::Clip,
        size: u64,
    },
    Failed(Failure),
}

struct Cached {
    entry: Entry,
    /// The pass it was last drawn in.
    used: u64,
}

#[test]
fn refreshing_a_failed_preview_uses_the_normal_queue_once() {
    let mut previews = Previews::default();
    let url = "https://www.reddit.com/comments/demo123/";
    let target = Target::Page(lp::Service::Reddit);
    previews.cache.insert(
        url.to_owned(),
        Cached {
            entry: Entry::Failed(Failure::Unavailable),
            used: 1,
        },
    );
    let ctx = egui::Context::default();
    previews.refresh(url, &ctx);
    assert!(!previews.cache.contains_key(url));
    previews.request(url, &target, true, 2);
    previews.refresh(url, &ctx);
    previews.request(url, &target, true, 2);
    assert!(matches!(previews.cache[url].entry, Entry::Queued));
    assert!(matches!(previews.queue.front(), Some((link, Target::Page(lp::Service::Reddit), true)) if link == url));
    assert_eq!(previews.queue.len(), 1);
}

/// A video playing, in its card or in the player window.
struct Playing {
    key: u64,
    link: String,
    title: String,
    web: WebView,
    window: bool,
    /// Last pass and whether the originating card fits the embedded player.
    inline_target: Option<(u64, bool)>,
    muted: bool,
    automatic: bool,
    native_video: bool,
    tiktok: bool,
    tiktok_original: bool,
    /// The pass its card last drew it in.
    drawn: u64,
    /// Width over height of the video: the card and the window keep it.
    aspect: f32,
    /// Minimum width of the provider's player, when it imposes one.
    minimum_width: f32,
    /// The window was given the video's shape since this video started
    /// playing in it.
    fitted: bool,
    /// What the player window adds around the picture (its title bar), as
    /// last measured: its edges keep the picture's shape while dragged.
    chrome: Vec2,
}

impl Playing {
    fn tiktok_actions(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if !self.tiktok || self.tiktok_original {
            return;
        }
        let Some(post) = lp::Clip::of(&self.link).and_then(|clip| clip.tiktok_post()) else {
            return;
        };
        if let Some(failure) = lp::tiktok_failure(&self.web.location) {
            ui.label(match failure {
                lp::TikTokFailure::Playback => aurora_i18n::tr!("ui-chat-preview-tiktok-unavailable"),
                lp::TikTokFailure::RateLimited => aurora_i18n::tr!("ui-chat-preview-tiktok-rate-limited"),
            });
        }
        ui.horizontal_wrapped(|ui| {
            let size = Vec2::splat(28.0);
            let in_aurora = aurora_i18n::tr!("ui-chat-preview-tiktok-open-here");
            if widgets::glass_action_icon(ui, p, "app-window-filled", in_aurora, size, p.ink)
                .on_hover_text(in_aurora)
                .clicked()
            {
                // Start a fresh top-level document so the old iframe cannot
                // remain in the player while the publisher page loads.
                self.web = WebView::default();
                self.web.navigate(&post);
                self.tiktok_original = true;
                self.window = true;
                self.inline_target = None;
                let work = crate::ui::layout::work_area(ui.ctx());
                crate::ui::widgets::size_floater(ui.ctx(), PLAYER_WINDOW, tiktok_post_window_size(work.size()));
            }
            if widgets::glass_action_icon(ui, p, "external-link-filled", aurora_i18n::tr!("ui-chat-preview-open"), size, p.ink)
                .on_hover_text(link_tip(&post, false))
                .clicked()
            {
                open_preview_in_system_browser(ui.ctx(), &post);
            }
        });
    }
}

/// What the player needs of the app: the media plugins, the browser's
/// settings and the media volume.
pub struct WebEnv {
    pub paths: Option<aurora_media::PluginPaths>,
    pub browser: aurora_media::BrowserSettings,
    /// Master × media channel volume (0 when muted), as for the media on
    /// faces.
    pub volume: f32,
}

impl WebEnv {
    /// Draw the player. The plugin's browser starts muted
    /// (MediaPluginCEF::mCurVolume), so it gets the volume every frame: the
    /// plugin sends it only when it changes.
    fn show(&self, player: &mut Playing, ui: &mut egui::Ui, p: &Palette, size: Vec2) {
        player.web.show(ui, p, self.paths.as_ref(), &self.browser, None, size);
        if let Some(plugin) = player.web.plugin_mut() {
            plugin.set_volume(if player.muted { 0.0 } else { self.volume });
        }
    }
}

type Answer = (String, Option<u64>, Result<Content, Failure>);

/// The previews of the Conversations window (part of `ChatUi`).
pub struct Previews {
    /// Preferences › Chat, copied by the app every frame.
    pub settings: lp::Settings,
    /// The conversation drawn (set before its lines are).
    pub place: Place,
    /// Demo mode: the pictures are made here (`link_preview::demo`).
    pub demo: bool,
    /// Set by the app every frame; no player without it.
    pub web: Option<WebEnv>,
    /// A site whose previews the resident hid from a card's menu, for the
    /// app to add to the settings.
    pub hide_site: Option<String>,
    /// The persisted autoplay preference changed from a card's menu.
    pub autoplay_change: Option<bool>,
    /// `AURORA_DEMO_PREVIEW_PLAY=card|window`: the first video card drawn
    /// plays there by itself.
    pub demo_play: Option<lp::Player>,
    /// A player's cog was clicked: the app opens the video settings.
    pub open_settings: bool,
    cache: HashMap<String, Cached>,
    queue: VecDeque<(String, Target, bool)>,
    in_flight: usize,
    tx: mpsc::Sender<Answer>,
    rx: mpsc::Receiver<Answer>,
    runtime: Option<tokio::runtime::Runtime>,
    /// Clients whose redirects stay on the trusted sites, and the others.
    clients: Option<(reqwest::Client, reqwest::Client)>,
    /// Messages whose preview was asked for (their "Show" clicked).
    asked: HashSet<u64>,
    adult_asked: HashSet<u64>,
    /// Changing this generation cancels adult fetches and invalidates late answers.
    adult_generation: tokio::sync::watch::Sender<u64>,
    hidden: HashSet<u64>,
    /// Blurred pictures clicked.
    revealed: HashSet<u64>,
    /// A card explicitly stopped while it remains visible.
    stopped: Option<(u64, u64)>,
    playing: Option<Playing>,
    lightbox: Option<Lightbox>,
    /// Ctrl+W of Conversations' window outside, taken for the picture at
    /// this frame of the interface ([`Self::lightbox_close_key_outside`]).
    close_asked: Option<u64>,
    image_window: Option<Lightbox>,
    /// Offline capture: enlarge the first still/GIF, optionally zoomed/panned.
    demo_zoom: Option<String>,
}

impl Default for Previews {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Previews {
            settings: lp::Settings::default(),
            place: Place::Im,
            demo: false,
            web: None,
            hide_site: None,
            autoplay_change: None,
            demo_play: None,
            open_settings: false,
            cache: HashMap::new(),
            queue: VecDeque::new(),
            in_flight: 0,
            tx,
            rx,
            runtime: None,
            clients: None,
            asked: HashSet::new(),
            adult_asked: HashSet::new(),
            adult_generation: tokio::sync::watch::channel(0).0,
            hidden: HashSet::new(),
            revealed: HashSet::new(),
            stopped: None,
            playing: None,
            lightbox: None,
            close_asked: None,
            image_window: None,
            demo_zoom: std::env::var("AURORA_DEMO_PREVIEW_ZOOM").ok(),
        }
    }
}

/// The web links of a message, each once, at most `MAX_CARDS`.
fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in segments(text) {
        let url = match seg {
            Seg::Url(u) => u,
            Seg::Labelled(_, inner) => match *inner {
                Seg::Url(u) => u,
                _ => continue,
            },
            _ => continue,
        };
        let url = web_target(url).into_owned();
        if !out.contains(&url) {
            out.push(url);
        }
        if out.len() == MAX_CARDS {
            break;
        }
    }
    out
}

/// Who wrote a line, for its previews: what an object or a script says,
/// its IMs and the viewer's notices wait for a click (`lp::Sender`).
fn sender(line: &ChatLine) -> lp::Sender {
    if line.kind.is_automated() {
        lp::Sender::Object
    } else {
        lp::Sender::Resident
    }
}

/// One preview of one message.
fn key(line: &ChatLine, url: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (line.time, line.source, &line.text, url).hash(&mut h);
    h.finish()
}

/// Size of a file, for a card.
fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    // "24 MB", "8 MB", "1.5 MB"
    let whole = mb >= 10.0 || (mb - mb.round()).abs() < 0.05;
    let n = aurora_i18n::number(mb, if whole { 0 } else { 1 });
    aurora_i18n::tr!("ui-chat-preview-megabytes", n = n.as_str())
}

impl Previews {
    pub fn configure(&mut self, settings: &lp::Settings, adult_allowed: bool) {
        let adult_enabled = settings.adult_previews && adult_allowed;
        if self.settings.adult_previews && !adult_enabled {
            self.adult_generation
                .send_modify(|generation| *generation = generation.wrapping_add(1));
            self.queue.retain(|(url, _, _)| !lp::adult_link(url));
            self.cache.retain(|url, _| !lp::adult_link(url));
            for key in self.adult_asked.drain() {
                self.revealed.remove(&key);
            }
        }
        self.settings.clone_from(settings);
        self.settings.adult_previews = adult_enabled;
    }

    /// A native minimize event can arrive while no player UI is being drawn.
    pub fn set_volume(&mut self, volume: f32) {
        if let Some(web) = &mut self.web {
            web.volume = volume;
        }
        if let Some(player) = &mut self.playing
            && let Some(plugin) = player.web.plugin_mut()
        {
            plugin.set_volume_immediate(if player.muted { 0.0 } else { volume });
        }
    }

    pub fn enlarged(&self) -> bool {
        self.lightbox.is_some()
    }

    /// Escape pressed in the window `pressed_in` (`None`: the viewer's own)
    /// is the enlarged picture's, which closes on it: the key does nothing
    /// else. The picture is in the window Conversations is drawn in; Escape
    /// pressed in another window keeps its own use (with Conversations
    /// outside, it did nothing at all in the viewer's window while a
    /// picture was enlarged).
    pub fn takes_escape(&self, ctx: &egui::Context, pressed_in: Option<egui::ViewportId>) -> bool {
        let owner = egui::Id::unique("conversations");
        let shown_in = crate::ui::widgets::floater_outside(ctx, owner).then(|| crate::outside::viewport(owner));
        self.enlarged() && pressed_in == shown_in
    }

    pub fn image_window_open(&self) -> bool {
        self.image_window.is_some()
    }

    /// Before the conversation's editor and shortcuts receive keys.
    pub(super) fn lightbox_keys(&mut self, ctx: &egui::Context) {
        let owner = egui::Id::unique("conversations");
        let lightbox = owner.with("image_enlargement");
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        let asked = self.close_asked.take() == Some(frame);
        if self.enlarged()
            && (asked
                || (ctx.memory(|m| m.top_modal_layer()).is_none()
                    && (crate::ui::close_key::take(ctx, owner)
                        || ((ctx.top_layer_id().is_none_or(|layer| layer.id == owner || layer.id == lightbox)
                            || ctx.memory(|m| m.has_focus(lightbox.with("canvas"))))
                            && ctx.input_mut(|i| {
                                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                                    || i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)
                            })))))
        {
            self.close_lightbox(ctx);
        }
    }

    /// In the viewer's pass, with Conversations in its window outside,
    /// before that window is drawn. Ctrl+W pressed there is taken by the
    /// window before its body runs and comes back at the interface's next
    /// frame as the window's close key (`close_key::pressed_outside`): the
    /// picture takes it first, as it does inside, or the whole window
    /// closed with it. The picture itself is closed in the window's own
    /// pass ([`Self::lightbox_keys`]), where the field that gets the
    /// keyboard back is.
    pub(super) fn lightbox_close_key_outside(&mut self, ctx: &egui::Context) {
        if self.enlarged()
            && ctx.memory(|m| m.top_modal_layer()).is_none()
            && crate::ui::close_key::take(ctx, egui::Id::unique("conversations"))
        {
            self.close_asked = Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
        }
    }

    fn close_lightbox(&mut self, ctx: &egui::Context) {
        if let Some(view) = self.lightbox.take()
            && let Some(field) = view.previous_focus
        {
            ctx.memory_mut(|m| m.request_focus(field));
        }
    }

    /// Keep the image within its owning conversation, including when resized.
    pub(super) fn lightbox(&mut self, ctx: &egui::Context, p: &Palette, bounds: Option<egui::Rect>) {
        if !self.settings.adult_previews && self.lightbox.as_ref().is_some_and(|view| lp::adult_link(&view.url)) {
            self.close_lightbox(ctx);
            return;
        }
        let Some(bounds) = bounds else {
            self.close_lightbox(ctx);
            return;
        };
        if self.lightbox.as_mut().is_some_and(|view| view.show(ctx, p, bounds)) {
            self.close_lightbox(ctx);
        }
    }

    fn enlarge(&mut self, ctx: &egui::Context, url: &str, trusted_only: bool, window: bool) {
        let Some(Cached {
            entry: Entry::Picture(shown) | Entry::Post(_, Some(shown)),
            ..
        }) = self.cache.get(url)
        else {
            return;
        };
        let mut view = Lightbox::new(ctx, url.to_owned(), shown.clone());
        if self.demo {
            if let Some(mode) = self.demo_zoom.take() {
                view.demo(&mode);
            }
        } else if !shown.animated()
            && shown.size.iter().copied().max().unwrap_or(0) > shown.frames[0].0.size().into_iter().max().unwrap_or(0) as u32
            && let (Some(rt), Some((trusted, any))) = (&self.runtime, &self.clients)
        {
            let client = if trusted_only { trusted.clone() } else { any.clone() };
            let url = shown.source.clone().unwrap_or_else(|| url.to_owned());
            let (tx, rx) = mpsc::channel();
            view.pending = Some(rx);
            let wake = ctx.clone();
            view.task = Some(rt.spawn(async move {
                let _ = tx.send(lp::fetch_enlarged_picture(&client, &url).await);
                wake.request_repaint();
            }));
        }
        if window {
            self.image_window = Some(view);
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("link_preview_image")));
        } else {
            self.lightbox = Some(view);
        }
    }

    /// Answers in, downloads out; the player of a card no longer drawn
    /// stops. Once per frame, before the lines are drawn.
    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok((url, generation, result)) = self.rx.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            if generation.is_some_and(|g| g != *self.adult_generation.borrow()) {
                continue;
            }
            let entry = match result {
                Ok(Content::Picture(p)) => Entry::Picture(Shown::new(ctx, &url, p)),
                Ok(Content::Post(post, picture)) => Entry::Post(
                    post,
                    picture.map(|(picture, source)| Shown {
                        source: Some(source),
                        ..Shown::new(ctx, &url, picture)
                    }),
                ),
                Ok(Content::Page {
                    picture,
                    source,
                    sensitive,
                }) => Entry::Picture(Shown {
                    source: Some(source),
                    sensitive,
                    ..Shown::new(ctx, &url, picture)
                }),
                Ok(Content::Video(v)) => Entry::Video {
                    title: v.title,
                    channel: v.channel,
                    thumbnail: v.thumbnail.map(|p| Shown::new(ctx, &url, p)),
                    aspect: v.aspect.unwrap_or(DEFAULT_ASPECT),
                    clip: None,
                },
                Ok(Content::Clip(c)) => Entry::Video {
                    title: c.title,
                    channel: c.channel,
                    thumbnail: c.thumbnail.map(|p| Shown::new(ctx, &url, p)),
                    aspect: c.aspect.unwrap_or(DEFAULT_ASPECT),
                    clip: Some(c.clip),
                },
                Ok(Content::OversizedVideo { clip, size }) => Entry::OversizedVideo { clip, size },
                Err(f) => Entry::Failed(f),
            };
            if let Some(c) = self.cache.get_mut(&url) {
                c.entry = entry;
                ctx.request_repaint();
            }
        }
        // a clip's page tells its shape once it plays: its card and the
        // player window take it
        if let Some((key, aspect)) = lp::take_clip_aspect()
            && let Some(v) = self.playing.as_mut().filter(|v| v.key == key)
        {
            if (v.aspect - aspect).abs() > 0.01 {
                v.aspect = aspect;
                v.fitted = false;
            }
            if let Some(Cached {
                entry: Entry::Video { aspect: kept, .. },
                ..
            }) = self.cache.get_mut(&v.link)
            {
                *kept = aspect;
            }
            ctx.request_repaint();
        }
        while self.in_flight < MAX_IN_FLIGHT
            && let Some((url, target, trusted_only)) = self.queue.pop_front()
        {
            self.start(url, target, trusted_only);
        }
        if self.cache.len() > MAX_ENTRIES {
            let mut idle: Vec<(u64, String)> = self
                .cache
                .iter()
                .filter(|(url, c)| {
                    !matches!(c.entry, Entry::Queued | Entry::Loading)
                        && self.lightbox.as_ref().is_none_or(|view| &view.url != *url)
                        && self.image_window.as_ref().is_none_or(|view| &view.url != *url)
                })
                .map(|(u, c)| (c.used, u.clone()))
                .collect();
            idle.sort();
            let extra = self.cache.len() - MAX_ENTRIES;
            for (_, url) in idle.into_iter().take(extra) {
                self.cache.remove(&url);
            }
        }
    }

    /// Ask for `url`'s content (once).
    fn request(&mut self, url: &str, target: &Target, trusted_only: bool, pass: u64) {
        if let Some(c) = self.cache.get_mut(url) {
            c.used = pass;
            return;
        }
        self.cache.insert(
            url.to_owned(),
            Cached {
                entry: Entry::Queued,
                used: pass,
            },
        );
        self.queue.push_back((url.to_owned(), target.clone(), trusted_only));
    }

    fn can_refresh(&self, url: &str) -> bool {
        self.playing.as_ref().is_none_or(|playing| playing.link != url)
            && self.cache.get(url).is_some_and(|cached| {
                matches!(
                    cached.entry,
                    Entry::Post(..) | Entry::Video { .. } | Entry::Failed(Failure::Unavailable)
                )
            })
    }

    fn refresh(&mut self, url: &str, ctx: &egui::Context) {
        if self.can_refresh(url) {
            self.cache.remove(url);
            ctx.request_repaint();
        }
    }

    fn start(&mut self, url: String, target: Target, trusted_only: bool) {
        let adult_request = lp::adult_link(&url).then(|| {
            let mut cancel = self.adult_generation.subscribe();
            let generation = *cancel.borrow_and_update();
            (generation, cancel)
        });
        let generation = adult_request.as_ref().map(|(generation, _)| *generation);
        if let Some(c) = self.cache.get_mut(&url) {
            c.entry = Entry::Loading;
        }
        if self.demo {
            // made here, no network; a "loading…" file never arrives
            if !url.rsplit('/').next().unwrap_or("").starts_with("loading") {
                self.in_flight += 1;
                let result = lp::demo(&target, &url);
                let _ = self.tx.send((url, generation, result));
            }
            return;
        }
        if self.runtime.is_none() {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("link-preview")
                .enable_all()
                .build()
            {
                Ok(rt) => self.runtime = Some(rt),
                Err(e) => log::warn!("link previews: no runtime: {e}"),
            }
        }
        if self.clients.is_none() {
            self.clients = lp::client(true).zip(lp::client(false));
        }
        let (Some(rt), Some((trusted, any))) = (&self.runtime, &self.clients) else {
            if let Some(c) = self.cache.get_mut(&url) {
                c.entry = Entry::Failed(Failure::Unavailable);
            }
            return;
        };
        let client = if trusted_only { trusted.clone() } else { any.clone() };
        let tx = self.tx.clone();
        self.in_flight += 1;
        rt.spawn(async move {
            let fetch = async {
                let content = match &target {
                    Target::Picture => lp::fetch_picture(&client, &url).await.map(Content::Picture),
                    Target::Video(v) => lp::fetch_video(&client, v).await.map(Content::Video),
                    Target::Clip(clip) => lp::fetch_clip(&client, clip).await.map(Content::Clip),
                    Target::Page(_) => lp::fetch_page(&client, &url, trusted_only).await,
                }?;
                Ok(lp::check_video_preview_size(&client, content).await)
            };
            let result = if let Some((_, mut cancel)) = adult_request {
                tokio::select! {
                    biased;
                    _ = cancel.changed() => Err(Failure::Unavailable),
                    result = fetch => result,
                }
            } else {
                fetch.await
            };
            let _ = tx.send((url, generation, result));
        });
    }

    /// A video plays: the app gives the player its browser (`web`).
    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }

    /// The widest card a message gets, for a bubble to make room (0: none).
    pub(super) fn width(&self, line: &ChatLine, text: &str) -> f32 {
        if line.origin != Origin::Live {
            return 0.0;
        }
        let has_preview = links(text)
            .iter()
            .any(|url| lp::decide(&self.settings, self.place, sender(line), url).is_some());
        if has_preview { self.settings.size.width() } else { 0.0 }
    }

    /// A video of the viewer's own choosing may play in the player window:
    /// the resident did not hide YouTube's previews. (The media plugins
    /// are the app's to check.)
    pub fn can_play_video(&self) -> bool {
        !self.settings.hidden_sites.iter().any(|site| site.contains("youtube"))
    }

    /// Plays a video of YouTube in the player window from `start` seconds
    /// in, its page telling where the video is (`lp::video_time`): the
    /// music of the viewer's own show (`crate::oiia`), not a link of the
    /// chat. False when it may not (`can_play_video`).
    pub fn play_video(&mut self, id: &str, start: u32, title: &str) -> bool {
        if !self.can_play_video() {
            return false;
        }
        let mut options = self.settings.player_options(aurora_i18n::language());
        options.clock = true;
        lp::forget_video_time();
        let mut web = WebView::default();
        web.navigate(&lp::Video { id: id.to_owned(), start }.player_page(&options));
        self.playing = Some(Playing {
            key: OWN_VIDEO,
            link: format!("https://www.youtube.com/watch?v={id}&t={start}"),
            title: title.to_owned(),
            web,
            window: true,
            inline_target: None,
            muted: false,
            automatic: false,
            native_video: false,
            tiktok: false,
            tiktok_original: false,
            drawn: 0,
            aspect: DEFAULT_ASPECT,
            minimum_width: 0.0,
            fitted: false,
            chrome: Vec2::new(0.0, TITLE_BAR),
        });
        true
    }

    /// The video `play_video` started is still in its window.
    pub fn own_video_playing(&self) -> bool {
        self.playing.as_ref().is_some_and(|v| v.key == OWN_VIDEO)
    }

    /// Closes the video `play_video` started.
    pub fn stop_own_video(&mut self) {
        if self.own_video_playing() {
            self.playing = None;
        }
    }

    /// The video playing in a window: its window; the one of a card no
    /// longer drawn (conversation closed or changed, scrolled away) stops.
    /// Every frame, from the app.
    pub fn player_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if self
            .image_window
            .as_mut()
            .is_some_and(|view| (!self.settings.adult_previews && lp::adult_link(&view.url)) || view.window(ctx, p))
        {
            self.image_window = None;
        }
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        if self.playing.as_ref().is_some_and(|v| {
            (!self.settings.adult_previews && lp::adult_link(&v.link))
                || (!v.window && (pass > v.drawn + 2 || (v.automatic && !self.settings.autoplay_video)))
        }) {
            self.playing = None;
        }
        if self.stopped.is_some_and(|(_, seen)| pass.saturating_sub(seen) > 2) {
            self.stopped = None;
        }
        let Some(v) = self.playing.as_mut().filter(|v| v.window) else {
            return;
        };
        let Some(web) = &self.web else {
            return;
        };
        let title = if v.title.is_empty() {
            aurora_i18n::tr!("ui-chat-preview-player").to_owned()
        } else {
            v.title.clone()
        };
        let mut open = true;
        let (mut browser, mut copy_link, mut settings, mut toggle_sound, mut dock) = (false, false, false, false, false);
        let work = crate::ui::layout::work_area(ctx);
        let can_dock = !v.tiktok_original && v.inline_target.is_some_and(|(seen, fits)| fits && pass.saturating_sub(seen) <= 2);
        let dock_height = if can_dock { 27.0 } else { 0.0 };
        let minimum = Vec2::new(v.minimum_width, v.minimum_width / v.aspect) + v.chrome.max(Vec2::new(0.0, TITLE_BAR + dock_height));
        let default = if v.tiktok_original {
            tiktok_post_window_size(work.size())
        } else {
            window_size(WINDOW_WIDTH, v.chrome, v.aspect, work.height() * 0.8)
        }
        .max(minimum);
        let pos = work.center() - default * 0.5;
        let browser_tip = link_tip(&v.link, false);
        let copy_tip = link_tip(&v.link, true);
        let mut floater = crate::ui::widgets::Floater::new(PLAYER_WINDOW, title, pos, default);
        if v.native_video {
            floater = floater.action(
                if v.muted { "volume-off" } else { "volume" },
                sound_action(v.muted),
                &mut toggle_sound,
            );
        }
        floater = floater
            .action("settings-filled", aurora_i18n::tr!("ui-chat-preview-settings"), &mut settings)
            .action("external-link-filled", &browser_tip, &mut browser)
            .action("link-filled", &copy_tip, &mut copy_link)
            .flush_body();
        if v.tiktok_original {
            // The browser surface follows the floater's size, including when
            // a drag makes it smaller than the previous frame's surface.
            floater = floater.steady_size();
        } else {
            floater = floater.keep_aspect(v.aspect, v.chrome);
        }
        floater.min_size = floater.min_size.max(minimum);
        let body = floater.show(ctx, p, &mut open, |ui| {
            if can_dock {
                let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), dock_height), egui::Sense::hover());
                let button = row.shrink2(Vec2::new(8.0, 2.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(button), |ui| {
                    dock = ui.small_button(aurora_i18n::tr!("ui-chat-preview-dock")).clicked();
                });
            }
            v.tiktok_actions(ui, p);
            let mut size = ui.available_size();
            if v.native_video {
                size.y -= ui.spacing().interact_size.y;
            }
            let size = size.max(Vec2::splat(64.0));
            web.show(v, ui, p, size);
            if v.native_video {
                native_video_control(ui, &mut v.web);
            }
            size
        });
        // the window keeps the video's shape (#848): its edges hold it at
        // every frame of a drag (#941); outside a drag its height follows
        // its width when another video starts in it, or when the title
        // bar measured differently
        // (in a window outside the picture keeps its shape in whatever room
        // the user gives the window, which takes its shape once per video:
        // `Floater::show_outside`)
        let outer = ctx
            .memory(|m| m.area_rect(egui::Id::unique(PLAYER_WINDOW)))
            .filter(|_| !crate::outside::wanted(ctx, egui::Id::unique(PLAYER_WINDOW)));
        if let (Some(body), Some(outer)) = (body, outer)
            && !crate::ui::widgets::floater_minimized(ctx, PLAYER_WINDOW)
        {
            v.chrome = (outer.size() - body).max(Vec2::ZERO);
        }
        if let (Some(_), Some(outer)) = (body, outer)
            && !v.tiktok_original
            && !ctx.input(|i| i.pointer.any_down())
            && !crate::ui::widgets::floater_minimized(ctx, PLAYER_WINDOW)
        {
            // a window the user sized may be as tall as the room; a video
            // starting in it opens at most at 80 % of it
            let (width, max_height) = if v.fitted {
                (outer.width(), work.height())
            } else {
                (outer.width().max(160.0), work.height() * 0.8)
            };
            let want = window_size(width, v.chrome, v.aspect, max_height).max(minimum);
            if (want - outer.size()).abs().max_elem() > 1.5 {
                crate::ui::widgets::size_floater(ctx, PLAYER_WINDOW, want);
            }
            v.fitted = true;
        }
        if dock {
            continue_in_chat(v, ctx, pass);
        }
        if toggle_sound {
            v.muted = !v.muted;
            v.automatic = false;
        }
        if browser {
            if v.tiktok {
                open_preview_in_system_browser(ctx, &v.link);
            } else {
                super::open_web_link(ctx, &v.link);
            }
        }
        if copy_link {
            ctx.copy_text(v.link.clone());
        }
        if settings {
            self.open_settings = true;
        }
        if !open {
            self.stopped = Some((v.key, pass));
            self.playing = None;
        }
    }
}

/// The player window's size for a video of `aspect` (width over height):
/// `width` wide, `chrome` around the picture (its title bar above it), and
/// no taller than `max_height` (an upright video narrows instead). The same
/// shape its edges keep while dragged (`Floater::keep_aspect`).
fn window_size(width: f32, chrome: Vec2, aspect: f32, max_height: f32) -> Vec2 {
    let aspect = aspect.clamp(0.2, 5.0);
    let mut picture = width.max(160.0) - chrome.x;
    if chrome.y + picture / aspect > max_height {
        picture = ((max_height - chrome.y).max(90.0) * aspect).max(160.0 - chrome.x);
    }
    Vec2::new((picture + chrome.x).round(), (chrome.y + picture / aspect).round())
}

fn tiktok_post_window_size(work: Vec2) -> Vec2 {
    // The original is TikTok's desktop page, including its navigation and
    // post details. Leave the portrait ratio to the embedded player.
    (work * 0.9).min(Vec2::new(920.0, 720.0)).round()
}

#[test]
fn tiktok_post_has_room_for_the_desktop_page_and_fits_the_screen() {
    assert_eq!(tiktok_post_window_size(Vec2::new(1440.0, 900.0)), Vec2::new(920.0, 720.0));
    for screen in [Vec2::new(1440.0, 900.0), Vec2::new(800.0, 640.0), Vec2::new(360.0, 400.0)] {
        let size = tiktok_post_window_size(screen);
        assert!(size.x <= screen.x && size.y <= screen.y);
    }
}

/// A video's size in a card `width` wide: within a square of that side, as
/// a picture's, so an upright short stays as tall as a landscape card is
/// wide (#848).
fn video_size(width: f32, aspect: f32) -> Vec2 {
    let aspect = aspect.clamp(0.2, 5.0);
    if aspect >= 1.0 {
        Vec2::new(width.round(), (width / aspect).round())
    } else {
        Vec2::new((width * aspect).round(), width.round())
    }
}

/// The part of a thumbnail that holds the picture: YouTube's thumbnails
/// are 4:3 with black bands around a picture of another shape.
fn thumbnail_uv(size: [u32; 2], aspect: f32) -> egui::Rect {
    let thumb = size[0].max(1) as f32 / size[1].max(1) as f32;
    let aspect = aspect.clamp(0.2, 5.0);
    if aspect > thumb {
        let h = thumb / aspect;
        egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - h) * 0.5), egui::pos2(1.0, (1.0 + h) * 0.5))
    } else {
        let w = aspect / thumb;
        egui::Rect::from_min_max(egui::pos2((1.0 - w) * 0.5, 0.0), egui::pos2((1.0 + w) * 0.5, 1.0))
    }
}

/// Only a ready card replaces its raw URL. Keep labelled links as authored,
/// and retain the original message for history, search and message copying.
pub(super) fn text<'a>(pv: Option<&Previews>, line: &ChatLine, text: &'a str, width: f32) -> std::borrow::Cow<'a, str> {
    let Some(pv) = pv.filter(|_| line.origin == Origin::Live) else {
        return text.into();
    };
    let ready: Vec<String> = links(text)
        .into_iter()
        .filter(|url| {
            let Some((_, start)) = lp::decide(&pv.settings, pv.place, sender(line), url) else {
                return false;
            };
            if lp::blurred_until_clicked(url) {
                return false;
            }
            let k = key(line, url);
            if pv.hidden.contains(&k) || (start == Start::Ask && !pv.asked.contains(&k)) {
                return false;
            }
            match pv.cache.get(url).map(|c| &c.entry) {
                Some(Entry::Picture(shown)) => {
                    let blurred =
                        (pv.place == Place::Group && pv.settings.blur_groups) || lp::blurred_until_clicked(url) || shown.sensitive;
                    let size = shown.fit(pv.settings.size.width().min(width.max(80.0)));
                    // Leave tiny images' links in the text: their hover toolbar
                    // cannot fit all actions without covering the image.
                    size.x >= 122.0 && size.y >= BUTTON + 16.0 && (!blurred || pv.revealed.contains(&k))
                }
                Some(Entry::Video { .. }) => true,
                _ => false,
            }
        })
        .collect();
    if ready.is_empty() {
        return text.into();
    }
    let mut at = 0;
    let mut out = String::with_capacity(text.len());
    for (i, len, seg) in super::link_spans(text) {
        out.push_str(&text[at..i]);
        if !matches!(seg, Seg::Url(url) if ready.iter().any(|u| u == web_target(url).as_ref())) {
            out.push_str(&text[i..i + len]);
        }
        at = i + len;
    }
    out.push_str(&text[at..]);
    out.trim().to_owned().into()
}

/// The cards of a message, under its text: one per link that gets one.
pub(super) fn cards(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, text: &str) {
    let Some(pv) = env.previews.as_deref_mut() else {
        return;
    };
    // the history of a transcript stays text: opening a conversation does
    // not fetch the links of its past
    if line.origin != Origin::Live {
        return;
    }
    let p = env.p;
    for url in links(text) {
        let Some((target, start)) = lp::decide(&pv.settings, pv.place, sender(line), &url) else {
            continue;
        };
        let k = key(line, &url);
        ui.add_space(4.0);
        card(ui, p, pv, k, &url, &target, start);
    }
}

fn card(ui: &mut egui::Ui, p: &Palette, pv: &mut Previews, k: u64, url: &str, target: &Target, start: Start) {
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let width = pv.settings.size.width().min(ui.available_width().max(80.0));
    if pv.hidden.contains(&k) {
        hidden_line(ui, p, pv, k);
        return;
    }
    let asked = if lp::adult_link(url) { &mut pv.adult_asked } else { &mut pv.asked };
    if start == Start::Ask && !asked.contains(&k) {
        if ask_card(ui, p, url, target, width) {
            asked.insert(k);
        }
        return;
    }
    // a load allowed by the trust of the site stays on trusted sites
    let trusted_only = start == Start::Load && pv.settings.load == lp::Load::Trusted;
    pv.request(url, target, trusted_only, pass);
    let Some(cached) = pv.cache.get(url) else {
        return;
    };
    // a group's pictures as set in Preferences, Reddit's always, a post its
    // network marks sensitive
    let marked = matches!(&cached.entry, Entry::Picture(shown) if shown.sensitive);
    let blur =
        ((pv.place == Place::Group && pv.settings.blur_groups) || lp::blurred_until_clicked(url) || marked) && !pv.revealed.contains(&k);
    let mut enlarge = false;
    let mut window = false;
    let resp = match (&cached.entry, target) {
        (Entry::Queued | Entry::Loading, Target::Picture | Target::Page(_)) => placeholder(ui, p, Vec2::new(width, (width * 0.75).round())),
        (Entry::Queued | Entry::Loading, Target::Video(_) | Target::Clip(_)) => {
            placeholder(ui, p, Vec2::new(width, (width * 9.0 / 16.0).round()))
        }
        (Entry::Picture(shown), _) => {
            let out = picture(ui, p, shown, url, width, blur, false);
            if !blur && pv.demo && pv.demo_zoom.as_deref() == Some("links") {
                let button = BUTTON.min((out.resp.rect.width() - 32.0) / 5.0);
                note_link_hover(
                    ui,
                    out.resp.rect,
                    egui::pos2(
                        out.resp.rect.right() - 8.0 - button * 0.5 - 4.0 * (button + 4.0),
                        out.resp.rect.top() + 8.0 + button * 0.5,
                    ),
                );
            }
            if !blur && pv.demo && pv.demo_zoom.as_deref() == Some("copy") {
                let visible = out.resp.rect.intersect(ui.clip_rect());
                if visible.is_positive() {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("preview_copy_demo"), (out.resp.rect, visible)));
                }
            }
            match out.action {
                Some(Action::Reveal) => {
                    pv.revealed.insert(k);
                }
                Some(Action::Hide) => {
                    pv.hidden.insert(k);
                }
                Some(Action::Copy) => clipboard::request(ui.ctx(), &shown.copy),
                Some(Action::CopyLink) => ui.ctx().copy_text(url.to_owned()),
                Some(Action::Open) => super::open_web_link(ui.ctx(), url),
                Some(Action::Enlarge) => enlarge = true,
                Some(Action::Window) => window = true,
                None => {}
            }
            if !blur
                && pv.demo
                && pv
                    .demo_zoom
                    .as_ref()
                    .is_some_and(|mode| !matches!(mode.as_str(), "copy" | "links") && (mode == "gif") == shown.animated())
            {
                window |= pv.demo_zoom.as_deref() == Some("window");
                enlarge |= !window;
            }
            out.resp
        }
        (Entry::Post(post, image), _) => {
            let mut reveal = false;
            let reddit = matches!(target, Target::Page(lp::Service::Reddit));
            let mut reddit_picture = None;
            let frame = egui::Frame::new()
                .fill(p.raised)
                .corner_radius(ui.visuals().window_corner_radius)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    if reddit {
                        if !post.channel.is_empty() {
                            ui.label(RichText::new(&post.channel).size(11.5).color(p.muted));
                        }
                        if ui.link(RichText::new(&post.title).strong()).clicked() {
                            open_preview_in_system_browser(ui.ctx(), url);
                        }
                        if ui.link(aurora_i18n::tr!("ui-chat-preview-open-reddit")).clicked() {
                            open_preview_in_system_browser(ui.ctx(), url);
                        }
                    } else {
                        ui.label(RichText::new(&post.title).strong().color(p.ink));
                        if !post.channel.is_empty() {
                            ui.label(RichText::new(&post.channel).size(11.5).color(p.muted));
                        }
                    }
                    if !post.summary.is_empty() {
                        if pv.place == Place::Group && pv.settings.blur_groups && !pv.revealed.contains(&k) {
                            reveal |= ui.small_button(aurora_i18n::tr!("ui-chat-preview-show")).clicked();
                        } else {
                            ui.label(RichText::new(&post.summary).color(p.ink));
                        }
                    }
                    if !reddit && crate::ui::widgets::icon_button(ui, p, "external-link-filled", &link_tip(url, false), true) {
                        super::open_web_link(ui.ctx(), url);
                    }
                    if reddit && let Some(image) = image {
                        reddit_picture = Some(picture(ui, p, image, url, width, blur, !image.animated()));
                    }
                });
            if let Some(image) = image {
                let out = reddit_picture.unwrap_or_else(|| picture(ui, p, image, url, width, blur, false));
                match out.action {
                    Some(Action::Reveal) => reveal = true,
                    Some(Action::Copy) => clipboard::request(ui.ctx(), &image.copy),
                    Some(Action::CopyLink) => ui.ctx().copy_text(url.to_owned()),
                    Some(Action::Open) if reddit => open_preview_in_system_browser(ui.ctx(), url),
                    Some(Action::Open) => super::open_web_link(ui.ctx(), url),
                    Some(Action::Enlarge) => enlarge = true,
                    Some(Action::Window) => window = true,
                    Some(Action::Hide) => {
                        pv.hidden.insert(k);
                    }
                    None => {}
                }
                if reveal {
                    pv.revealed.insert(k);
                }
                out.resp
            } else {
                if reveal {
                    pv.revealed.insert(k);
                }
                frame.response
            }
        }
        // A hosted video, a direct clip, or a clip found on a service page.
        (Entry::Video { .. }, _) => {
            video_card(ui, p, pv, k, url, target, width, start == Start::Load && !blur);
            return;
        }
        (Entry::OversizedVideo { clip, size }, _) => {
            let id = egui::Id::unique(("save_chat_video", k));
            let limit = megabytes(lp::MAX_VIDEO_PREVIEW_BYTES);
            let bytes = megabytes(*size);
            let title = aurora_i18n::tr!("ui-chat-preview-large-video", size = bytes.as_str());
            let note = aurora_i18n::tr!("ui-chat-preview-large-video-open", limit = limit.as_str());
            compact_card(ui, p, width, "player-play-filled", &title, &note, |ui| {
                if crate::ui::widgets::icon_button(ui, p, "external-link-filled", &link_tip(url, false), true) {
                    open_preview_in_system_browser(ui.ctx(), url);
                }
                if let Some(source) = clip.download_url() {
                    video_save_button(ui, p, id, source);
                }
            });
            show_video_save(ui, p, id);
            return;
        }
        (Entry::Failed(Failure::TooLarge(size)), _) => {
            let size = *size;
            too_large(ui, p, url, size, width);
            return;
        }
        (Entry::Failed(Failure::Unavailable), Target::Page(_) | Target::Clip(_)) => {
            let row = ui.horizontal(|ui| {
                ui.label(RichText::new(aurora_i18n::tr!("ui-chat-preview-unavailable")).color(p.muted));
                ui.small_button(aurora_i18n::tr!("ui-chat-preview-retry")).clicked()
            });
            if row.inner {
                pv.refresh(url, ui.ctx());
            }
            row.response
        }
        // not a picture, unavailable: the link stays a link
        _ => return,
    };
    if enlarge || window {
        pv.enlarge(ui.ctx(), url, trusted_only, window);
    }
    card_menu(&resp, p, pv, k, url, false, false);
}

/// Exercise the actual hovered Copy button, including platform clipboard delivery.
pub(super) fn demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    static LINKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LINKS.get_or_init(|| std::env::var("AURORA_DEMO_PREVIEW_ZOOM").is_ok_and(|mode| mode == "links")) && frame >= 620 {
        return ctx
            .data(|d| d.get_temp::<egui::Pos2>(egui::Id::unique("preview_links_demo")))
            .filter(|at| ctx.input(|i| i.pointer.hover_pos()) != Some(*at))
            .map(|at| vec![egui::Event::PointerMoved(at)])
            .unwrap_or_default();
    }
    static COPY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*COPY.get_or_init(|| std::env::var("AURORA_DEMO_PREVIEW_ZOOM").is_ok_and(|mode| mode == "copy")) || !(620..=760).contains(&frame) {
        return Vec::new();
    }
    let id = egui::Id::unique("preview_copy_demo");
    let Some((rect, visible)) = ctx.data(|d| d.get_temp::<(egui::Rect, egui::Rect)>(id)) else {
        return Vec::new();
    };
    let at = egui::pos2(rect.right() - 8.0 - BUTTON * 1.5 - 4.0, rect.top() + 8.0 + BUTTON * 0.5);
    if !visible.contains(at) {
        return if frame.is_multiple_of(30) {
            ctx.data_mut(|d| d.insert_temp(id.with("scrolled"), frame));
            vec![
                egui::Event::PointerMoved(visible.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 260.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        } else {
            Vec::new()
        };
    }
    if ctx
        .data(|d| d.get_temp::<u64>(id.with("scrolled")))
        .is_some_and(|at| frame < at + 30)
    {
        return Vec::new();
    }
    let step = ctx.data(|d| d.get_temp::<usize>(id.with("step"))).unwrap_or(0);
    if step >= 3 {
        return Vec::new();
    }
    ctx.data_mut(|d| d.insert_temp(id.with("step"), step + 1));
    let mut events = vec![egui::Event::PointerMoved(at)];
    if step > 0 {
        events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: step == 1,
            modifiers: egui::Modifiers::NONE,
        });
    }
    events
}

fn note_link_hover(ui: &egui::Ui, rect: egui::Rect, at: egui::Pos2) {
    if rect.intersect(ui.clip_rect()).contains(at) {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("preview_links_demo"), at));
    }
}

/// What the resident did on a picture.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Enlarge,
    Window,
    Open,
    Copy,
    CopyLink,
    Hide,
    Reveal,
}

struct PictureOut {
    resp: egui::Response,
    action: Option<Action>,
}

/// The empty card a preview takes while it loads.
fn placeholder(ui: &mut egui::Ui, p: &Palette, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    paint_icon(
        ui.painter(),
        "photo-filled",
        egui::Rect::from_center_size(rect.center(), Vec2::splat(28.0)),
        p.muted_dim,
    );
    resp
}

fn paint_icon(painter: &egui::Painter, icon: &str, rect: egui::Rect, color: Color32) {
    super::thread::paint_icon(painter, icon, rect, color);
}

/// A square button over media; true when clicked.
fn overlay_button(ui: &mut egui::Ui, p: &Palette, rect: egui::Rect, icon: &str, tip: &str) -> bool {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("preview_button", icon, rect.min.x as i32, rect.min.y as i32)),
        egui::Sense::click(),
    );
    let fill = if resp.hovered() { p.raised } else { p.field };
    ui.painter()
        .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, fill.gamma_multiply(0.9));
    paint_icon(
        ui.painter(),
        icon,
        egui::Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
        p.ink,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    resp.on_hover_text(tip).clicked()
}

/// A picture's card: the picture (or its blur), the GIF mark, and the
/// buttons while hovered.
fn picture(ui: &mut egui::Ui, p: &Palette, shown: &Shown, url: &str, width: f32, blur: bool, opens_post: bool) -> PictureOut {
    let size = shown.fit(width);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let radius = ui.visuals().window_corner_radius;
    let painter = ui.painter().with_clip_rect(rect);
    let mut action = None;
    if blur {
        egui::Image::new(&shown.blurred).corner_radius(radius).paint_at(ui, rect);
        let label = aurora_i18n::tr!("ui-chat-preview-see");
        let galley = painter.layout_no_wrap(label.to_owned(), egui::FontId::proportional(12.5), p.ink);
        let pill = egui::Rect::from_center_size(rect.center(), galley.size() + Vec2::new(36.0, 14.0));
        let hover = resp.hovered();
        ui.painter().rect_filled(
            pill,
            ui.visuals().widgets.inactive.corner_radius,
            if hover { p.raised } else { p.field }.gamma_multiply(0.92),
        );
        paint_icon(
            ui.painter(),
            "eye-filled",
            egui::Rect::from_center_size(egui::pos2(pill.left() + 15.0, pill.center().y), Vec2::splat(14.0)),
            p.ink,
        );
        ui.painter().galley(
            egui::pos2(pill.left() + 26.0, pill.center().y - galley.size().y * 0.5),
            galley,
            p.ink,
        );
        if resp.clicked() {
            action = Some(Action::Reveal);
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        return PictureOut { resp, action };
    }
    let (frame, next) = shown.frame(ui.input(|i| i.time));
    egui::Image::new(frame).corner_radius(radius).paint_at(ui, rect);
    if let Some(next) = next {
        ui.ctx().request_repaint_after(next);
    }
    if shown.animated() {
        let galley = painter.layout_no_wrap("GIF".to_owned(), egui::FontId::proportional(10.5), p.ink);
        let mark = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 8.0, rect.bottom() - 8.0 - galley.size().y - 4.0),
            galley.size() + Vec2::new(12.0, 4.0),
        );
        painter.rect_filled(mark, radius, p.field.gamma_multiply(0.85));
        painter.galley(mark.min + Vec2::new(6.0, 2.0), galley, p.ink);
    }
    // the buttons over the picture while the pointer is on it
    let hovered = ui.rect_contains_pointer(rect);
    let button = BUTTON.min((rect.width() - 32.0) / 5.0);
    if hovered && button >= 18.0 {
        let mut x = rect.right() - 8.0 - button;
        let y = rect.top() + 8.0;
        for (icon, tip, act) in [
            ("eye-off", aurora_i18n::tr!("ui-chat-preview-hide").to_owned(), Action::Hide),
            ("copy-filled", clipboard::tip(ui.ctx(), &shown.copy).to_owned(), Action::Copy),
            (
                "photo-filled",
                aurora_i18n::tr!("ui-chat-preview-detach-image").to_owned(),
                Action::Window,
            ),
            ("external-link-filled", link_tip(url, false), Action::Open),
            ("link-filled", link_tip(url, true), Action::CopyLink),
        ] {
            if opens_post && matches!(act, Action::Window) {
                continue;
            }
            let b = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(button));
            if overlay_button(ui, p, b, icon, &tip) {
                action = Some(act);
            }
            x -= button + 4.0;
        }
    }
    if action.is_none() && resp.clicked() {
        action = Some(if opens_post { Action::Open } else { Action::Enlarge });
    }
    let resp = if opens_post {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(link_tip(url, false))
    } else {
        resp.on_hover_cursor(egui::CursorIcon::ZoomIn)
            .on_hover_text(aurora_i18n::tr!("ui-chat-preview-enlarge"))
    };
    PictureOut { resp, action }
}

fn open_preview_in_system_browser(ctx: &egui::Context, url: &str) {
    crate::ui::context::request(ctx, crate::ui::context::CtxAction::OpenUrlExternal(url.to_owned()));
}

fn link_tip(url: &str, copy: bool) -> String {
    let action = if copy {
        aurora_i18n::tr!("ui-chat-preview-copy-link")
    } else {
        aurora_i18n::tr!("ui-chat-preview-open")
    };
    format!("{action}\n{url}")
}

/// "Preview hidden · Show".
fn hidden_line(ui: &mut egui::Ui, p: &Palette, pv: &mut Previews, k: u64) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
        paint_icon(ui.painter(), "eye-off", r, p.muted_dim);
        ui.label(
            RichText::new(format!("{} ·", aurora_i18n::tr!("ui-chat-preview-hidden")))
                .size(12.0)
                .color(p.muted),
        );
        let show = ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("ui-chat-preview-show"))
                    .size(12.0)
                    .color(p.violet_light),
            )
            .sense(egui::Sense::click()),
        );
        if show.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            pv.hidden.remove(&k);
        }
    });
}

/// A compact card: an icon, a title and a line under it, and what goes at
/// its end.
fn compact_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    icon: &str,
    title: &str,
    note: &str,
    end: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
                ui.painter().rect_filled(r, ui.visuals().window_corner_radius, p.panel);
                paint_icon(
                    ui.painter(),
                    icon,
                    egui::Rect::from_center_size(r.center(), Vec2::splat(20.0)),
                    p.muted,
                );
                let end_w = 96.0;
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - end_w).max(60.0));
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(egui::Label::new(RichText::new(title).size(13.0).strong().color(p.ink)).truncate());
                    ui.add(egui::Label::new(RichText::new(note).size(11.5).color(p.muted)).wrap());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), end).inner
            })
            .inner
        })
        .inner
}

/// The card of a preview that waits for a click; true when "Show" is
/// clicked.
fn ask_card(ui: &mut egui::Ui, p: &Palette, url: &str, target: &Target, width: f32) -> bool {
    let site = lp::host(url).unwrap_or_default();
    let (icon, title) = match target {
        Target::Picture | Target::Page(_) => (
            "photo-filled",
            aurora_i18n::tr!("ui-chat-preview-picture-from", site = site.as_str()),
        ),
        Target::Video(_) => (
            "brand-youtube-filled",
            aurora_i18n::tr!("ui-chat-preview-video-from", site = site.as_str()),
        ),
        // no filled icon of a film strip
        Target::Clip(_) => ("movie", aurora_i18n::tr!("ui-chat-preview-video-from", site = site.as_str())),
    };
    compact_card(ui, p, width, icon, &title, aurora_i18n::tr!("ui-chat-preview-not-loaded"), |ui| {
        crate::ui::widgets::primary_button_sized(ui, p, aurora_i18n::tr!("ui-chat-preview-show"), Vec2::new(84.0, 28.0)).clicked()
    })
}

/// A picture too large to download: its size, and the link to open it.
fn too_large(ui: &mut egui::Ui, p: &Palette, url: &str, size: Option<u64>, width: f32) {
    let limit = megabytes(lp::MAX_BYTES);
    let title = match size {
        Some(n) => aurora_i18n::tr!("ui-chat-preview-too-large", size = megabytes(n)),
        None => aurora_i18n::tr!("ui-chat-preview-too-large-unknown", limit = limit.as_str()),
    };
    let note = aurora_i18n::tr!("ui-chat-preview-over-limit", limit = limit.as_str());
    let open = compact_card(ui, p, width, "photo-filled", &title, &note, |ui| {
        crate::ui::widgets::icon_button(ui, p, "external-link-filled", aurora_i18n::tr!("ui-chat-preview-open"), true)
    });
    if open {
        super::open_web_link(ui.ctx(), url);
    }
}

/// A YouTube video (`video`) or a clip: its picture with the play button,
/// its title and channel (a clip: its site); playing, the player in place of
/// the picture with its buttons under it.
fn video_card(ui: &mut egui::Ui, p: &Palette, pv: &mut Previews, k: u64, url: &str, target: &Target, width: f32, allow_autoplay: bool) {
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let video = match target {
        Target::Video(video) => Some(video),
        _ => None,
    };
    let Some(Cached {
        entry: Entry::Video {
            title,
            channel,
            thumbnail,
            aspect,
            clip,
        },
        ..
    }) = pv.cache.get(url)
    else {
        return;
    };
    let aspect = *aspect;
    let clip = clip.clone();
    let minimum_width = clip.as_ref().map_or(0.0, lp::Clip::minimum_width);
    let provider_click = clip.as_ref().is_some_and(lp::Clip::requires_player_click);
    let native_video = clip.as_ref().is_some_and(lp::Clip::native_video);
    let tiktok = clip.as_ref().is_some_and(lp::Clip::is_tiktok);
    let download = clip.as_ref().and_then(lp::Clip::download_url);
    let save_id = egui::Id::unique(("save_chat_video", k));
    if clip.is_none() && video.is_none() {
        return;
    }
    let title = if title.is_empty() {
        if let Some(clip) = &clip {
            clip.fallback_title()
        } else {
            aurora_i18n::tr!("ui-chat-preview-video").to_owned()
        }
    } else {
        title.clone()
    };
    let channel = match (&clip, channel.is_empty()) {
        (Some(_), true) => lp::host(url).unwrap_or_default(),
        (Some(_), false) => format!("{channel} · {}", lp::host(url).unwrap_or_default()),
        (None, true) => "YouTube".to_owned(),
        (None, false) => format!("{channel} · YouTube"),
    };
    let active = pv.playing.as_ref().filter(|v| v.key == k);
    let here = active.map(|v| v.window);
    // Provider minimums apply only while using that provider in the chat.
    // A clip coming into view must not resize its own card by starting.
    let playing_width = width.max(minimum_width).min(ui.available_width().max(width));
    let fits_inline = active.is_none_or(|v| !v.tiktok_original)
        && video_size(playing_width, aspect).x >= active.map_or(minimum_width, |v| v.minimum_width);
    let width = if here == Some(false) { playing_width } else { width };
    // the video in its own shape; the card no narrower than its text needs
    let size = video_size(width, aspect);
    let reddit_post = matches!(target, Target::Page(lp::Service::Reddit));
    let card_width = if reddit_post {
        width
    } else {
        size.x.max(MIN_VIDEO_CARD.min(width))
    };
    // the player's buttons show while the pointer is over the card (#848)
    let hover_id = ui.scope_id().with(("video_card_hover", k));
    let last = ui.ctx().data(|d| d.get_temp::<egui::Rect>(hover_id));
    let over = last.is_some_and(|r| ui.rect_contains_pointer(r));
    let shown = ui.ctx().animate_bool(hover_id, over);
    let blur_poster = lp::blurred_until_clicked(url)
        || (pv.place == Place::Group
            && pv.settings.blur_groups
            && (clip.as_ref().is_some_and(lp::Clip::hosted) || matches!(target, Target::Page(lp::Service::Imgur))));
    let mut play = false;
    let mut visible = false;
    let (mut detach, mut stop, mut settings, mut dock) = (false, false, false, false);
    let resp = egui::Frame::new()
        .fill(p.raised)
        .corner_radius(ui.visuals().window_corner_radius)
        .show(ui, |ui| {
            ui.set_width(card_width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (row, _) = ui.allocate_exact_size(Vec2::new(card_width, size.y), egui::Sense::hover());
            let area = egui::Rect::from_center_size(row.center(), size);
            let visible_area = area.intersect(ui.clip_rect());
            let visible_fraction = if visible_area.is_positive() {
                visible_area.area() / area.area()
            } else {
                0.0
            };
            visible = visible_fraction > AUTOPLAY_START_VISIBLE;
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(area)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            match (here, pv.playing.as_mut(), pv.web.as_ref()) {
                (Some(false), Some(v), Some(web)) => {
                    if visible_fraction > AUTOPLAY_KEEP_VISIBLE || !v.automatic {
                        v.drawn = pass;
                    }
                    web.show(v, &mut child, p, size);
                }
                _ => {
                    let ui = &mut child;
                    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                    let radius = ui.visuals().window_corner_radius;
                    match thumbnail {
                        Some(t) => {
                            let corners = egui::CornerRadius {
                                nw: if area.left() <= row.left() { radius.nw } else { 0 },
                                ne: if area.right() >= row.right() { radius.ne } else { 0 },
                                sw: 0,
                                se: 0,
                            };
                            let texture = if blur_poster { &t.blurred } else { &t.frames[0].0 };
                            egui::Image::new(texture)
                                .uv(thumbnail_uv(t.size, aspect))
                                .corner_radius(corners)
                                .paint_at(ui, rect);
                        }
                        None => {
                            ui.painter().rect_filled(rect, radius, p.field);
                            paint_icon(
                                ui.painter(),
                                if clip.is_some() { "movie" } else { "brand-youtube-filled" },
                                egui::Rect::from_center_size(rect.center(), Vec2::splat(40.0)),
                                p.muted_dim,
                            );
                        }
                    }
                    if here == Some(true) {
                        // playing in the window
                        ui.painter().rect_filled(rect, 0.0, p.navy.gamma_multiply(0.6));
                        let text = aurora_i18n::tr!("ui-chat-preview-playing-window");
                        let galley = ui
                            .painter()
                            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), p.violet_pale);
                        let x = rect.center().x - (galley.size().x + 22.0) * 0.5;
                        paint_icon(
                            ui.painter(),
                            "picture-in-picture-filled",
                            egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 8.0), Vec2::splat(16.0)),
                            p.violet_pale,
                        );
                        ui.painter()
                            .galley(egui::pos2(x + 22.0, rect.center().y - galley.size().y * 0.5), galley, p.violet_pale);
                    } else {
                        let disc = egui::Rect::from_center_size(rect.center(), Vec2::splat(PLAY));
                        let hover = resp.hovered();
                        ui.painter().circle_filled(
                            disc.center(),
                            PLAY * 0.5,
                            if hover { p.violet } else { p.navy.gamma_multiply(0.75) },
                        );
                        paint_icon(
                            ui.painter(),
                            "player-play-filled",
                            egui::Rect::from_center_size(disc.center() + Vec2::new(2.0, 0.0), Vec2::splat(24.0)),
                            if hover { p.on_accent } else { p.ink },
                        );
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if provider_click {
                                aurora_i18n::tr!("ui-chat-preview-load-player")
                            } else {
                                aurora_i18n::tr!("ui-chat-preview-play")
                            })
                            .clicked()
                        {
                            play = true;
                        }
                    }
                }
            }
            if here == Some(false)
                && let Some(v) = &mut pv.playing
                && v.native_video
            {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    native_video_control(ui, &mut v.web);
                    if crate::ui::widgets::icon_button(ui, p, if v.muted { "volume-off" } else { "volume" }, sound_action(v.muted), true) {
                        v.muted = !v.muted;
                    }
                });
            }
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 8,
                    top: 8,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    if here == Some(false)
                        && let Some(player) = pv.playing.as_mut().filter(|v| v.key == k)
                    {
                        player.tiktok_actions(ui, p);
                    }
                    ui.horizontal(|ui| {
                        // room kept for the buttons while it plays here, so
                        // the title does not move when they appear
                        let buttons = (match here {
                            Some(false) => 5.0,
                            Some(true) if fits_inline && visible => 3.0,
                            _ => 2.0,
                        } + if download.is_some() { 1.0 } else { 0.0 })
                            * (20.0 + 6.0);
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - buttons).max(60.0));
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let title = RichText::new(&title).size(13.5).strong();
                            if reddit_post {
                                let text = title.color(ui.visuals().hyperlink_color);
                                if ui
                                    .add(egui::Label::new(text).wrap().sense(egui::Sense::click()))
                                    .on_hover_text(link_tip(url, false))
                                    .clicked()
                                {
                                    open_preview_in_system_browser(ui.ctx(), url);
                                }
                            } else {
                                ui.add(egui::Label::new(title.color(p.ink)).truncate());
                            }
                            ui.add(egui::Label::new(RichText::new(&channel).size(11.5).color(p.muted)).truncate());
                        });
                        if shown > 0.01 {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.multiply_opacity(shown);
                                if crate::ui::widgets::icon_button(ui, p, "external-link-filled", &link_tip(url, false), true) {
                                    if reddit_post || tiktok {
                                        open_preview_in_system_browser(ui.ctx(), url);
                                    } else {
                                        super::open_web_link(ui.ctx(), url);
                                    }
                                }
                                if crate::ui::widgets::icon_button(ui, p, "link-filled", &link_tip(url, true), true) {
                                    ui.ctx().copy_text(url.to_owned());
                                }
                                if let Some(source) = download {
                                    video_save_button(ui, p, save_id, source);
                                }
                                if here == Some(true) && fits_inline && visible {
                                    dock = crate::ui::widgets::icon_button(
                                        ui,
                                        p,
                                        "messages-filled",
                                        aurora_i18n::tr!("ui-chat-preview-dock"),
                                        true,
                                    );
                                }
                                if here != Some(false) {
                                    return;
                                }
                                stop = crate::ui::widgets::icon_button(
                                    ui,
                                    p,
                                    "player-stop-filled",
                                    aurora_i18n::tr!("ui-chat-preview-stop"),
                                    true,
                                );
                                detach = crate::ui::widgets::icon_button(
                                    ui,
                                    p,
                                    "picture-in-picture-filled",
                                    aurora_i18n::tr!("ui-chat-preview-detach"),
                                    true,
                                );
                                settings = crate::ui::widgets::icon_button(
                                    ui,
                                    p,
                                    "settings-filled",
                                    aurora_i18n::tr!("ui-chat-preview-settings"),
                                    true,
                                );
                            });
                        }
                    });
                });
            if download.is_some() {
                show_video_save(ui, p, save_id);
            }
        })
        .response;
    ui.ctx().data_mut(|d| d.insert_temp(hover_id, resp.rect));
    if pv.demo && pv.demo_zoom.as_deref() == Some("links") {
        note_link_hover(ui, resp.rect, egui::pos2(resp.rect.right() - 18.0, resp.rect.bottom() - 26.0));
    }
    if visible && let Some(v) = pv.playing.as_mut().filter(|v| v.key == k) {
        v.inline_target = Some((pass, fits_inline));
        if !fits_inline && !v.window {
            v.window = true;
            v.fitted = false;
        }
    }
    let stopped = pv
        .stopped
        .filter(|(key, seen)| *key == k && pass.saturating_sub(*seen) <= 2)
        .is_some();
    if stopped && visible {
        pv.stopped = Some((k, pass));
    }
    let demo = (pv.playing.is_none() && !lp::adult_link(url))
        .then(|| pv.demo_play.take())
        .flatten();
    let automatic = !play
        && demo.is_none()
        && allow_autoplay
        && visible
        && pv.settings.autoplay_video
        && pv.settings.player == lp::Player::InCard
        && minimum_width == 0.0
        && !provider_click
        && !native_video
        && pv.playing.is_none()
        && !stopped
        && video.is_none()
        && crate::link_trust::classify(url) == crate::link_trust::Trust::Trusted
        // Trusting the post does not allow an automatic media request to a
        // different host that the resident has not trusted.
        && download.is_none_or(|media| crate::link_trust::classify(media) == crate::link_trust::Trust::Trusted);
    let needs_browser = play && minimum_width > 0.0 && {
        let work = crate::ui::layout::work_area(ui.ctx());
        minimum_width > work.width() || minimum_width / aspect + TITLE_BAR > work.height()
    };
    if needs_browser {
        super::open_web_link(ui.ctx(), url);
    } else if play || demo.is_some() || automatic {
        if stopped {
            pv.stopped = None;
        }
        let mut options = pv.settings.player_options(aurora_i18n::language());
        // AURORA_DEMO_VIDEO_VOLUME=<0-100>: the level a video starts at,
        // as if kept from an earlier one
        if let Some(v) = demo_video_volume() {
            options.volume = v;
        }
        pv.playing = Some(Playing {
            key: k,
            link: url.to_owned(),
            title: title.clone(),
            web: {
                let mut web = WebView::default();
                match (&clip, video) {
                    (Some(clip), _) => {
                        let page = clip.player_page(&options, k);
                        if native_video {
                            web.navigate_video(&page);
                        } else {
                            web.navigate(&page);
                        }
                    }
                    (None, Some(video)) => web.navigate(&video.player_page(&options)),
                    (None, None) => {}
                }
                web
            },
            window: minimum_width > 0.0 || demo.unwrap_or(pv.settings.player) == lp::Player::Window,
            inline_target: Some((pass, fits_inline)),
            muted: false,
            automatic,
            native_video,
            tiktok,
            tiktok_original: false,
            drawn: pass,
            aspect,
            minimum_width,
            fitted: false,
            chrome: Vec2::new(0.0, TITLE_BAR),
        });
        ui.ctx().request_repaint();
    }
    if dock && let Some(v) = pv.playing.as_mut().filter(|v| v.key == k) {
        continue_in_chat(v, ui.ctx(), pass);
    }
    if detach && let Some(v) = pv.playing.as_mut() {
        v.window = true;
        v.automatic = false;
        v.fitted = false;
    }
    if stop {
        pv.stopped = Some((k, pass));
        pv.playing = None;
    }
    if settings {
        pv.open_settings = true;
    }
    let right_click = ui.rect_contains_pointer(resp.rect) && ui.input(|input| input.pointer.secondary_clicked());
    card_menu(&resp, p, pv, k, url, true, right_click);
}

fn continue_in_chat(player: &mut Playing, ctx: &egui::Context, pass: u64) {
    let window = egui::Id::unique(PLAYER_WINDOW);
    if crate::outside::wanted(ctx, window) {
        crate::outside::want(ctx, window, false);
    }
    player.window = false;
    player.drawn = pass;
    ctx.request_repaint();
}

fn native_video_control(ui: &mut egui::Ui, web: &mut WebView) {
    if let Some(plugin) = web.plugin_mut() {
        let playing = plugin.status() == aurora_media::MediaStatus::Playing;
        let label = if playing {
            aurora_i18n::tr!("ui-chat-preview-pause")
        } else {
            aurora_i18n::tr!("ui-chat-preview-play")
        };
        if ui.small_button(label).clicked() {
            if playing {
                plugin.pause();
            } else {
                plugin.start(1.0);
            }
        }
    }
}

#[derive(Clone)]
enum VideoSaveStatus {
    ChoosingFile,
    Active(tokio::sync::watch::Sender<SaveCommand>, SaveProgress),
    Finished(SaveOutcome),
}

fn video_save_label(outcome: SaveOutcome) -> &'static str {
    use aurora_i18n::tr;
    match outcome {
        SaveOutcome::Saved => tr!("ui-chat-preview-video-saved"),
        SaveOutcome::Cancelled => tr!("ui-chat-preview-save-cancelled"),
        SaveOutcome::Exists => tr!("ui-chat-preview-video-exists"),
        SaveOutcome::DiskFull => tr!("ui-chat-preview-save-disk-full"),
        SaveOutcome::FileTooLarge => tr!("ui-chat-preview-save-file-too-large"),
        SaveOutcome::FileError => tr!("ui-chat-preview-save-file-error"),
        SaveOutcome::Unavailable => tr!("ui-chat-preview-save-unavailable"),
        SaveOutcome::Changed => tr!("ui-chat-preview-save-changed"),
        SaveOutcome::Offline => tr!("ui-chat-preview-save-connection"),
        SaveOutcome::Idle => tr!("ui-chat-preview-save-idle"),
    }
}

fn video_save_button(ui: &mut egui::Ui, p: &Palette, id: egui::Id, url: &str) {
    let status = ui.ctx().data(|data| data.get_temp::<VideoSaveStatus>(id));
    let (tip, enabled) = match status {
        Some(VideoSaveStatus::Finished(outcome)) => (video_save_label(outcome), true),
        Some(_) => (aurora_i18n::tr!("ui-chat-preview-saving-video"), false),
        None => (aurora_i18n::tr!("ui-chat-preview-save-video"), true),
    };
    if crate::ui::widgets::icon_button(ui, p, "download-filled", tip, enabled) {
        save_video(ui.ctx().clone(), id, url.to_owned());
    }
}

fn show_video_save(ui: &mut egui::Ui, p: &Palette, id: egui::Id) {
    let Some(status) = ui.ctx().data(|data| data.get_temp::<VideoSaveStatus>(id)) else {
        return;
    };
    let VideoSaveStatus::Active(command, progress) = status else {
        if let VideoSaveStatus::Finished(outcome) = status {
            ui.label(video_save_label(outcome));
        }
        return;
    };
    let requested = *command.borrow();
    let label = match (requested, progress.phase) {
        (SaveCommand::Cancel, _) => aurora_i18n::tr!("ui-chat-preview-save-cancelling"),
        (SaveCommand::Pause, _) => aurora_i18n::tr!("ui-chat-preview-save-paused"),
        (_, SavePhase::Reconnecting) => aurora_i18n::tr!("ui-chat-preview-save-reconnecting"),
        _ => aurora_i18n::tr!("ui-chat-preview-saving-video"),
    };
    ui.label(label);
    let written = megabytes(progress.written);
    if let Some(total) = progress.total.filter(|total| *total > 0) {
        let length = megabytes(total);
        let text = aurora_i18n::tr!("ui-chat-preview-save-progress", written = written.as_str(), total = length.as_str());
        let width = ui.available_width();
        ui.push_id(id, |ui| {
            crate::ui::widgets::progress(ui, p, "video_save", progress.written as f32 / total as f32, width, &text, None);
        });
    } else if progress.written > 0 {
        ui.label(written);
    }
    let enabled = requested != SaveCommand::Cancel;
    ui.horizontal_wrapped(|ui| {
        if progress.can_pause {
            let (label, next) = if requested == SaveCommand::Pause {
                (aurora_i18n::tr!("ui-chat-preview-save-resume"), SaveCommand::Run)
            } else {
                (aurora_i18n::tr!("ui-chat-preview-pause"), SaveCommand::Pause)
            };
            if ui.add_enabled(enabled, egui::Button::new(label).small()).clicked() {
                let _ = command.send(next);
            }
        }
        if ui
            .add_enabled(enabled, egui::Button::new(aurora_i18n::tr!("common-cancel")).small())
            .clicked()
        {
            let _ = command.send(SaveCommand::Cancel);
        }
    });
}

fn save_video(ctx: egui::Context, id: egui::Id, url: String) {
    let start = ctx.data_mut(|data| {
        if matches!(
            data.get_temp::<VideoSaveStatus>(id),
            Some(VideoSaveStatus::ChoosingFile | VideoSaveStatus::Active(..))
        ) {
            return false;
        }
        data.insert_temp(id, VideoSaveStatus::ChoosingFile);
        true
    });
    if !start {
        return;
    }
    std::thread::spawn(move || {
        let name = reqwest::Url::parse(&url)
            .ok()
            .and_then(|url| {
                let name = url.path_segments()?.next_back()?;
                (!name.is_empty()
                    && name.len() <= 100
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')))
                .then(|| name.to_owned())
            })
            .unwrap_or_else(|| "video.mp4".to_owned());
        let result = rfd::FileDialog::new()
            .set_title(aurora_i18n::tr!("ui-chat-preview-save-video"))
            .set_file_name(name)
            .save_file()
            .map(|path| {
                let (command, receiver) = tokio::sync::watch::channel(SaveCommand::Run);
                let report = |progress| {
                    ctx.data_mut(|data| data.insert_temp(id, VideoSaveStatus::Active(command.clone(), progress)));
                    ctx.request_repaint();
                };
                report(SaveProgress {
                    written: 0,
                    total: None,
                    can_pause: false,
                    phase: SavePhase::Downloading,
                });
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_or(SaveOutcome::FileError, |runtime| {
                        runtime.block_on(lp::video_save::save(&url, &path, receiver, report))
                    })
            });
        ctx.data_mut(|data| {
            if let Some(outcome) = result {
                data.insert_temp(id, VideoSaveStatus::Finished(outcome));
            } else {
                data.remove::<VideoSaveStatus>(id);
            }
        });
        ctx.request_repaint();
    });
}

fn sound_action(muted: bool) -> &'static str {
    if muted {
        aurora_i18n::tr!("ui-chat-preview-unmute")
    } else {
        aurora_i18n::tr!("ui-chat-preview-mute")
    }
}

/// `AURORA_DEMO_VIDEO_VOLUME=<0-100>` (demo only): the player's starting level.
fn demo_video_volume() -> Option<u8> {
    static LEVEL: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")
            .is_some()
            .then(|| std::env::var("AURORA_DEMO_VIDEO_VOLUME").ok()?.trim().parse::<u8>().ok())
            .flatten()
            .map(|v| v.min(100))
    })
}

/// Right click on a card: open, copy the link, hide this preview, hide the
/// previews of its site.
fn card_menu(resp: &egui::Response, p: &Palette, pv: &mut Previews, k: u64, url: &str, video: bool, right_click: bool) {
    let site = lp::host(url).unwrap_or_default();
    let direct = pv
        .cache
        .get(url)
        .and_then(|cached| match &cached.entry {
            Entry::Video { clip: Some(clip), .. } => clip.download_url(),
            _ => None,
        })
        .map(str::to_owned);
    let status_id = egui::Id::unique(("save_chat_video", k));
    crate::ui::menu::context_menu_also(resp, p, right_click, |ui| {
        if crate::ui::menu::item(ui, p, "external-link-filled", aurora_i18n::tr!("ui-chat-preview-open")) {
            super::open_web_link(ui.ctx(), url);
        }
        if crate::ui::menu::item(ui, p, "copy-filled", aurora_i18n::tr!("ui-chat-preview-copy-link")) {
            ui.ctx().copy_text(url.to_owned());
        }
        if pv.can_refresh(url) && crate::ui::menu::item(ui, p, "refresh", aurora_i18n::tr!("ui-chat-preview-retry")) {
            pv.refresh(url, ui.ctx());
        }
        if let Some(url) = &direct {
            let status = ui.ctx().data(|data| data.get_temp::<VideoSaveStatus>(status_id));
            if !matches!(status, Some(VideoSaveStatus::ChoosingFile | VideoSaveStatus::Active(..)))
                && crate::ui::menu::item(ui, p, "download-filled", aurora_i18n::tr!("ui-chat-preview-save-video"))
            {
                save_video(ui.ctx().clone(), status_id, url.clone());
            }
        }
        if video {
            if crate::ui::menu::check(
                ui,
                p,
                "player-play-filled",
                aurora_i18n::tr!("ui-chat-preview-autoplay"),
                pv.settings.autoplay_video,
                true,
            ) {
                pv.settings.autoplay_video = !pv.settings.autoplay_video;
                pv.stopped = None;
                pv.autoplay_change = Some(pv.settings.autoplay_video);
            }
            if crate::ui::menu::item(ui, p, "settings-filled", aurora_i18n::tr!("ui-chat-preview-settings")) {
                pv.open_settings = true;
            }
        }
        crate::ui::menu::separator(ui, p);
        if crate::ui::menu::item(ui, p, "eye-off", aurora_i18n::tr!("ui-chat-preview-hide")) {
            pv.hidden.insert(k);
        }
        if !site.is_empty()
            && crate::ui::menu::item(
                ui,
                p,
                "eye-off",
                &aurora_i18n::tr!("ui-chat-preview-hide-site", site = site.as_str()),
            )
        {
            pv.hide_site = Some(site.clone());
        }
    });
    super::line_menu::inline_popup(&resp.ctx, resp.id.with("context_menu"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_media_replace_only_their_raw_links_and_restore_them_when_unavailable() {
        let ctx = egui::Context::default();
        let url = "https://i.imgur.com/demo.gif";
        let mut line = ChatLine {
            time: std::time::SystemTime::UNIX_EPOCH,
            from: "Demo".into(),
            text: url.into(),
            kind: crate::world::ChatKind::Im,
            source: uuid::Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let mut pv = Previews::default();
        let visible = |pv: &Previews, line: &ChatLine| text(Some(pv), line, &line.text, 320.0).into_owned();
        assert_eq!(visible(&pv, &line), url, "not requested");
        pv.cache.insert(
            url.into(),
            Cached {
                entry: Entry::Loading,
                used: 0,
            },
        );
        assert_eq!(visible(&pv, &line), url, "loading");
        let shown = Shown::new(
            &ctx,
            url,
            lp::Picture {
                frames: vec![(egui::ColorImage::filled([1, 1], Color32::GRAY), Duration::ZERO)],
                size: [640, 480],
                blurred: egui::ColorImage::filled([1, 1], Color32::GRAY),
            },
        );
        pv.cache.get_mut(url).unwrap().entry = Entry::Picture(shown);
        assert_eq!(visible(&pv, &line), "", "ready URL-only messages have no text row");
        assert_eq!(
            text(Some(&pv), &line, url, 100.0),
            url,
            "a narrow card keeps its accessible text link"
        );
        let authored = format!("Look: {url}! [https://example.org More] [https://i.imgur.com/demo.gif My caption]");
        assert_eq!(
            text(Some(&pv), &line, &authored, 320.0),
            "Look: ! [https://example.org More] [https://i.imgur.com/demo.gif My caption]"
        );
        assert_eq!(line.text, url, "the stored message is unchanged");
        pv.hidden.insert(key(&line, url));
        assert_eq!(visible(&pv, &line), url, "hidden preview");
        pv.hidden.clear();
        pv.settings.ims = false;
        assert_eq!(visible(&pv, &line), url, "disabled previews");
        pv.settings.ims = true;
        pv.settings.load = lp::Load::Never;
        assert_eq!(visible(&pv, &line), url, "cached media still requires consent");
        pv.asked.insert(key(&line, url));
        assert_eq!(visible(&pv, &line), "");
        pv.settings.load = lp::Load::Trusted;
        pv.place = Place::Group;
        assert_eq!(visible(&pv, &line), url, "blurred picture");
        pv.revealed.insert(key(&line, url));
        assert_eq!(visible(&pv, &line), "");
        pv.place = Place::Im;
        for origin in [Origin::Log, Origin::ServerLog] {
            line.origin = origin;
            assert_eq!(visible(&pv, &line), url, "history stays text");
        }
        line.origin = Origin::Live;
        for failure in [Failure::Unavailable, Failure::TooLarge(Some(99_000_000))] {
            pv.cache.get_mut(url).unwrap().entry = Entry::Failed(failure);
            assert_eq!(visible(&pv, &line), url);
        }
    }

    #[test]
    fn media_beyond_the_card_limit_keep_their_links() {
        let mut pv = Previews::default();
        let urls: Vec<_> = (0..4).map(|i| format!("https://youtu.be/DemoVideo{i:02}")).collect();
        for url in &urls {
            pv.cache.insert(
                url.clone(),
                Cached {
                    entry: Entry::Video {
                        title: String::new(),
                        channel: String::new(),
                        thumbnail: None,
                        aspect: DEFAULT_ASPECT,
                        clip: None,
                    },
                    used: 0,
                },
            );
        }
        let line = ChatLine {
            time: std::time::SystemTime::UNIX_EPOCH,
            from: "Demo".into(),
            text: urls.join("\n"),
            kind: crate::world::ChatKind::Im,
            source: uuid::Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        assert_eq!(text(Some(&pv), &line, &line.text, 340.0), urls[3]);
        assert_eq!(
            link_tip(&urls[0], true),
            format!("{}\n{}", aurora_i18n::tr!("ui-chat-preview-copy-link"), urls[0])
        );
        assert_eq!(
            link_tip(&urls[0], false),
            format!("{}\n{}", aurora_i18n::tr!("ui-chat-preview-open"), urls[0])
        );
    }

    #[test]
    fn a_message_gets_a_card_per_link_once_and_three_at_most() {
        let text = "look https://i.imgur.com/a.png and https://i.imgur.com/a.png, \
                    [https://youtu.be/jNQXAC9IVRw the zoo] www.example.com/b.gif https://e.net/c.png https://e.net/d.png";
        assert_eq!(
            links(text),
            vec![
                "https://i.imgur.com/a.png".to_owned(),
                "https://youtu.be/jNQXAC9IVRw".to_owned(),
                "http://www.example.com/b.gif".to_owned(),
            ]
        );
    }

    #[test]
    fn a_gif_shows_each_frame_for_its_delay() {
        let ctx = egui::Context::default();
        let img = |v: u8| egui::ColorImage::new([2, 2], vec![Color32::from_gray(v); 4]);
        let shown = Shown::new(
            &ctx,
            "test",
            lp::Picture {
                frames: vec![(img(1), Duration::from_millis(100)), (img(2), Duration::from_millis(300))],
                size: [2, 2],
                blurred: img(0),
            },
        );
        assert_eq!(shown.period, Duration::from_millis(400));
        let (t, next) = shown.frame(0.05);
        assert_eq!(t.id(), shown.frames[0].0.id());
        assert_eq!(next, Some(Duration::from_millis(50)));
        let (t, next) = shown.frame(0.25);
        assert_eq!(t.id(), shown.frames[1].0.id());
        assert_eq!(next, Some(Duration::from_millis(150)));
        // the loop starts again
        assert_eq!(shown.frame(0.45).0.id(), shown.frames[0].0.id());
    }

    #[test]
    fn pictures_fit_their_card_without_growing() {
        let ctx = egui::Context::default();
        let make = |w: u32, h: u32| {
            Shown::new(
                &ctx,
                "fit",
                lp::Picture {
                    frames: vec![(egui::ColorImage::new([1, 1], vec![Color32::BLACK]), Duration::ZERO)],
                    size: [w, h],
                    blurred: egui::ColorImage::new([1, 1], vec![Color32::BLACK]),
                },
            )
        };
        assert_eq!(make(640, 480).fit(320.0), Vec2::new(320.0, 240.0));
        assert_eq!(make(300, 900).fit(320.0), Vec2::new(107.0, 320.0));
        assert_eq!(make(64, 32).fit(320.0), Vec2::new(64.0, 32.0));
    }

    /// A video keeps its shape in its card (#848): a landscape one as wide
    /// as the card, an upright one as tall as the card is wide.
    #[test]
    fn videos_keep_their_shape_in_their_card() {
        assert_eq!(video_size(320.0, 16.0 / 9.0), Vec2::new(320.0, 180.0));
        assert_eq!(video_size(320.0, 4.0 / 3.0), Vec2::new(320.0, 240.0));
        assert_eq!(video_size(320.0, 9.0 / 16.0), Vec2::new(180.0, 320.0));
        // nonsense from a site is held within bounds
        assert_eq!(video_size(320.0, 0.0), Vec2::new(64.0, 320.0));
    }

    /// A 4:3 thumbnail shows only the part that holds the picture.
    #[test]
    fn thumbnails_lose_their_black_bands() {
        let r = thumbnail_uv([480, 360], 16.0 / 9.0);
        assert!((r.top() - 0.125).abs() < 1e-4 && (r.bottom() - 0.875).abs() < 1e-4);
        assert_eq!((r.left(), r.right()), (0.0, 1.0));
        let r = thumbnail_uv([480, 360], 9.0 / 16.0);
        assert!((r.width() - 0.421_875).abs() < 1e-4 && (r.center().x - 0.5).abs() < 1e-4);
        assert_eq!(
            thumbnail_uv([480, 360], 4.0 / 3.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
        );
    }

    /// The player window is the video's shape under its title bar, and an
    /// upright video narrows the window rather than outgrowing the screen.
    #[test]
    fn the_player_window_takes_the_video_s_shape() {
        let bar = |y: f32| Vec2::new(0.0, y);
        assert_eq!(window_size(480.0, bar(30.0), 16.0 / 9.0, 900.0), Vec2::new(480.0, 300.0));
        assert_eq!(window_size(400.0, bar(30.0), 4.0 / 3.0, 900.0), Vec2::new(400.0, 330.0));
        let tall = window_size(480.0, bar(30.0), 9.0 / 16.0, 700.0);
        assert!(tall.y <= 700.0 && (tall.x - 377.0).abs() <= 1.0);
        // a width the user gave keeps, the height follows it
        assert_eq!(window_size(640.0, bar(32.0), 16.0 / 9.0, 2000.0), Vec2::new(640.0, 392.0));
        // a frame on the sides: the picture, not the window, has the shape
        assert_eq!(window_size(482.0, Vec2::new(2.0, 30.0), 16.0 / 9.0, 900.0), Vec2::new(482.0, 300.0));
    }
}

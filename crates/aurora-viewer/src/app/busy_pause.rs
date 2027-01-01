//! A window behind on a card another program keeps busy stops drawing its
//! 3D until it has the focus again (#2355). Two viewers on one card, the
//! other in front: Windows gives the card to the window in front first, and
//! this one's frames, about 10 ms alone, took 364 to 611 ms on an RTX 4060
//! before one ran past the driver's time limit (TDR, 2 s) and Windows reset
//! the card ("GPU device lost", with a hang). The pause is the one of a
//! window behind past the driver's memory budget (texture_budget::Background,
//! #1808): empty draw lists and the 3D targets at `PAUSED_RESOLUTION_DIVISOR`,
//! the chat, the network, the sounds and the interface going on. Unlike that
//! one, the textures stay: the card is short of time, not of memory, and the
//! world comes back sharp at once. What is left of the world is blurred
//! and darkened; a notice over it and the window title say so. Not in the Legacy Viewer.

use super::*;
use crate::room_setting::RoomSetting;

/// A GPU frame at least this long is slow: ten times the background cap's
/// 66 ms would allow the card to keep, and well under the 2 s of the
/// driver's limit (the frames before the loss of #2355: 364 and 611 ms).
const SLOW_MS: f32 = 150.0;
/// Slow frames in a row before the pause: one long frame (a burst of
/// uploads, a pipeline build) is not a busy card.
const SLOW_FRAMES: u8 = 2;

/// Whether the 3D drawing is paused, see the module.
#[derive(Debug, Default)]
pub(super) struct BusyPause {
    /// Slow GPU frames in a row while behind.
    slow: u8,
    paused: bool,
    /// The last GPU time counted: the renderer gives its last measure
    /// again each frame until a new one comes, and one slow frame seen
    /// twice is not two.
    last_ms: Option<f32>,
    /// AURORA_DEMO_BUSY_PAUSE: a click in the window while paused, the
    /// demo's busy card is over (its window often has the focus already).
    pub(super) demo_released: bool,
    /// Dev Toolbox R13: the same pause on demand, in front or behind, with
    /// or without the setting, until R13 is pressed again (a click in the
    /// window does not end it: the button itself is one).
    pub(super) forced: bool,
    /// The setting follows the newest change made in any Aurora window
    /// (instances.rs): the one that pauses is the window behind.
    pub(super) follow: crate::instances::SwitchFollow,
}

impl BusyPause {
    /// One frame: `behind` the window has not the focus, `allowed` the
    /// setting is on and nothing needs the 3D drawn (a photo, a film of
    /// the Director, a headset, a timed run), `gpu_ms` the GPU time the renderer measured last (the
    /// same again, or `None`, while no new measure came). Once paused it stays so until the window
    /// is in front again: its own frames are then short and say nothing of
    /// the card. Returns whether the state changed.
    pub(super) fn update(&mut self, behind: bool, allowed: bool, gpu_ms: Option<f32>) -> bool {
        let was = self.paused;
        let new = gpu_ms.filter(|&ms| self.last_ms != Some(ms));
        if gpu_ms.is_some() {
            self.last_ms = gpu_ms;
        }
        if !behind || !allowed {
            self.slow = 0;
            self.paused = false;
        } else if !self.paused
            && let Some(ms) = new
        {
            self.slow = if ms >= SLOW_MS { self.slow.saturating_add(1) } else { 0 };
            self.paused = self.slow >= SLOW_FRAMES;
        }
        self.paused != was
    }

    pub(super) fn paused(&self) -> bool {
        self.paused || self.forced
    }
}

/// When the notification that ray tracing is aside is shown
/// (`RenderStats::ray_tracing_aside`): the first time, and again when the
/// user chose other effects since, or after a while. The renderer tries again
/// by itself: a place that stays short of memory would say it at each try.
/// When ray tracing then comes back by itself and stays, that is said too
/// ([`Self::back`]). The last of the two shown is always true: aside again
/// after "back", it is said again.
#[derive(Default)]
pub(super) struct AsideNotice {
    aside: bool,
    said: Option<(crate::settings::RayTracingSettings, Instant)>,
    /// "Back" is the last notice shown, and since when.
    told_back: Option<Instant>,
    /// Traced again since, after a pause that was said.
    traced: Option<Instant>,
    /// The notification of the two shown last.
    shown: Option<u64>,
    /// How many "back" in a row did not last ([`Self::hold`]).
    short: u32,
    /// What the settings ask for, and since when.
    asked: Option<(crate::settings::RayTracingSettings, Instant)>,
    /// What the textures may take, in MB, at the last frame.
    textures: u64,
    /// Said for the outfit batch, and for the film, under way.
    batch_said: bool,
    film_said: bool,
}

impl AsideNotice {
    const AGAIN: Duration = Duration::from_secs(30 * 60);
    /// Other effects chosen while it is aside are tried at once: said once
    /// they are refused too, and the last choice alone of several.
    const SETTLED: Duration = Duration::from_secs(1);
    /// Traced for that long, it is said to be back; twice as long after each
    /// "back" that did not last [`Self::AGAIN`], up to the longest: a place
    /// that goes on filling the card has fewer and fewer of these pairs.
    const HOLD: Duration = Duration::from_secs(10);
    const LONGEST_HOLD: Duration = Duration::from_secs(15 * 60);

    /// Once per frame; true when it is to be shown.
    fn update(&mut self, aside: bool, asked: crate::settings::RayTracingSettings, now: Instant) -> bool {
        let was = std::mem::replace(&mut self.aside, aside);
        let since = self.asked.filter(|(before, _)| *before == asked).map_or(now, |(_, since)| since);
        self.asked = Some((asked, since));
        if !aside {
            // (turned off or changed by hand: turned on again, it is said)
            if self.said.is_some_and(|(said, _)| said != asked) {
                (self.said, self.told_back, self.short) = (None, None, 0);
            }
            return false;
        }
        let show = match self.said {
            Some((said, _)) if said != asked => !was || now.duration_since(since) >= Self::SETTLED,
            said => !was && (self.told_back.is_some() || said.is_none_or(|(_, at)| now.duration_since(at) >= Self::AGAIN)),
        };
        if show {
            self.said = Some((asked, now));
            if let Some(back) = self.told_back.take() {
                let lasted = now.duration_since(back) >= Self::AGAIN;
                self.short = if lasted { 0 } else { self.short.saturating_add(1) };
            }
        }
        show
    }

    /// How long ray tracing is to have held before it is said to be back.
    fn hold(&self) -> Duration {
        Self::HOLD.saturating_mul(2u32.saturating_pow(self.short)).min(Self::LONGEST_HOLD)
    }

    /// Once per frame, after [`Self::update`]: true when it is to be said that
    /// ray tracing is back, once it has held. `traced`: the frames trace again.
    /// Only after a pause that was said, and not once the user turned it off or
    /// chose other effects. `hidden`: no notice would be seen, or it would be
    /// in the way of a picture; it is said afterwards.
    fn back(&mut self, traced: bool, hidden: bool, now: Instant) -> bool {
        if !traced || self.aside || self.said.is_none() || self.told_back.is_some() {
            self.traced = None;
            return false;
        }
        let since = *self.traced.get_or_insert(now);
        let say = !hidden && now.duration_since(since) >= self.hold();
        if say {
            self.told_back = Some(now);
        }
        say
    }

    /// Once per frame, after [`Self::update`]: true when the textures may take
    /// less than the frame before while ray tracing is aside.
    fn textures_lowered(&mut self, mb: u64) -> bool {
        std::mem::replace(&mut self.textures, mb) > mb && self.aside
    }

    /// A photo or a 360° picture is drawn: true when it is to be said that it
    /// was without the ray tracing the settings ask for. Each one while ray
    /// tracing is aside, the first alone of an outfit batch (`batch`).
    pub(super) fn picture(&mut self, batch: bool) -> bool {
        let say = self.aside && !(batch && self.batch_said);
        self.batch_said |= say && batch;
        say
    }

    /// An outfit batch starts: said for it too, though the window of the one
    /// before was never closed ([`PictureOrder::batch_begun`]).
    ///
    /// [`PictureOrder::batch_begun`]: super::picture_order::PictureOrder::batch_begun
    pub(super) fn batch_begun(&mut self) {
        self.batch_said = false;
    }

    /// Said for the film under way.
    pub(super) fn film_said(&self) -> bool {
        self.film_said
    }

    /// Once per frame, after [`Self::update`]; true when the film under way
    /// (`filming`) is to be said: once, at its start or when ray tracing
    /// leaves a live recording (it does not come back before the film's end).
    fn film(&mut self, filming: bool) -> bool {
        let say = filming && self.aside && !self.film_said;
        self.film_said = filming && (self.film_said || say);
        say
    }
}

/// Whether the world goes without the ray tracing asked for. `shadows`: the
/// quality it is drawn with (`App::photo_shadow_quality`), Preferences' or the
/// photo's. With the shadows off nothing is traced, and nothing was lost.
fn ray_tracing_missed(aside: bool, shadows: u8) -> bool {
    aside && shadows > 0
}

/// `AURORA_DEMO_BUSY_PAUSE=<frame>`: from that frame on, the window counts
/// as behind with slow GPU frames, until it gets the focus (a click), to
/// see the pause, its notice and its title without a second program.
fn demo_from() -> Option<u64> {
    static FROM: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *FROM.get_or_init(|| std::env::var("AURORA_DEMO_BUSY_PAUSE").ok()?.trim().parse().ok())
}

impl App {
    /// The 3D drawing pauses: behind past the driver's memory budget
    /// (texture_budget::Background), or behind on a busy card (this module).
    pub(super) fn drawing_paused(&self) -> bool {
        self.scene.textures.drawing_paused() || self.busy_pause.paused() || self.gaming_mode_pauses()
    }

    /// Every frame, after the render: the pause follows the GPU time.
    pub(super) fn busy_pause_frame(&mut self, vr: bool) {
        let mut timed = self.capture.is_some() || self.frame_profile.enabled();
        let (mut behind, mut gpu_ms) = (!self.seen_in_front(), self.last_render.gpu_ms);
        if self.demo && !self.busy_pause.demo_released && demo_from().is_some_and(|from| self.frame_count >= from) {
            // (a new measure each frame)
            let ms = SLOW_MS * 2.0 + (self.frame_count % 2) as f32;
            (behind, gpu_ms, timed) = (true, Some(ms), false);
        }
        let needed = vr || self.snapshots.drawing() || self.director_filming() || self.vtuber_camera_on();
        let allowed = self.settings.background_gpu_pause && !timed && !needed;
        if self.busy_pause.update(behind, allowed, gpu_ms) {
            if self.busy_pause.paused() {
                log::warn!(
                    "render paused behind: the GPU frames take {:.0} ms, the card is busy with another program",
                    gpu_ms.unwrap_or_default()
                );
            } else {
                log::info!("render resumed");
            }
        }
    }

    /// Every frame, after the render: ray tracing put aside is said, with
    /// what makes room for it (room_setting.rs), and that it is back. `held`:
    /// what the textures take, in bytes. True when the user has just lowered
    /// what they may take: ray tracing is tried as soon as there is room (a
    /// smaller world the renderer sees by itself).
    pub(super) fn ray_tracing_aside_frame(&mut self, held: u64) -> bool {
        let aside = ray_tracing_missed(self.last_render.ray_tracing_aside, self.photo_shadow_quality());
        self.options_ui.ray_tracing_aside = aside;
        // (a world not drawn, or drawn small behind another window, says
        // nothing of the room at its own size)
        let traced = self.last_render.traced && !aside && !self.last_render.video_memory_full && !self.drawing_paused();
        let now = Instant::now();
        // (not while the world has no room even without it: that has a notice
        // of its own, and this one says the world is drawn)
        let aside = aside && !self.last_render.video_memory_full;
        if self.ray_tracing_aside.update(aside, self.settings.ray_tracing, now) {
            use crate::world::notifications::{Data, Kind};
            let dlss = self.options_ui.dlss_mode_shown(&self.settings);
            let (hint, first) = RoomSetting::hint(&self.settings, dlss, held);
            let body = aurora_i18n::tr!("ray-tracing-aside-hint", hint = hint);
            let title = aurora_i18n::tr!("ray-tracing-aside-title");
            self.say_ray_tracing(Kind::Alert, title, body, Data::GraphicsRoom(first));
        }
        let filming = self.director_filming();
        let hidden =
            filming || self.snapshots.drawing() || self.capture_360.capturing() || self.photo_full_frame() || self.camera.mouselook();
        if self.ray_tracing_aside.back(traced, hidden, now) {
            use crate::world::notifications::{Data, Kind};
            let title = aurora_i18n::tr!("ray-tracing-back-title");
            self.say_ray_tracing(Kind::Info, title, aurora_i18n::tr!("ray-tracing-back").to_owned(), Data::None);
        }
        if self.ray_tracing_aside.film(filming) {
            self.say_film_lacks(picture_order::Lacks {
                ray_tracing: true,
                ..Default::default()
            });
        }
        self.ray_tracing_aside.batch_said &= self.outfit_batch.is_some();
        let (dedicated, shared, integrated) = self.options_ui.vram;
        let budget = self.settings.texture_budget(dedicated, shared, integrated);
        self.ray_tracing_aside.textures_lowered(budget)
    }

    /// That ray tracing is paused, or back: in the place of the one before,
    /// which is not true any more.
    fn say_ray_tracing(
        &mut self,
        kind: crate::world::notifications::Kind,
        title: &str,
        body: String,
        data: crate::world::notifications::Data,
    ) {
        let notices = &mut self.world.notifications;
        let id = notices.push(kind, title, body, data);
        if let Some(before) = self.ray_tracing_aside.shown.replace(id) {
            notices.list.retain(|n| n.id != before);
        }
    }

    /// The button of ray tracing's notice `id`: Preferences, on the first
    /// setting it names. False for another notice.
    pub(super) fn open_room_setting(&mut self, id: u64) -> bool {
        let setting = self.world.notifications.list.iter().find_map(|n| match n.data {
            crate::world::notifications::Data::GraphicsRoom(setting) if n.id == id => setting,
            _ => None,
        });
        if let Some(setting) = setting {
            crate::ui::widgets::open_floater(&self.egui_ctx, crate::ui::options::WINDOW, &mut self.panels.settings);
            self.options_ui.open_room_setting(setting, &self.settings);
        }
        setting.is_some()
    }

    /// The notice over the paused world.
    pub(super) fn busy_pause_notice(&self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let gaming = self.gaming_mode_pauses();
        // (video memory full: no world behind to pause, and its own notice
        // takes the same place; the title still says both)
        if (!self.busy_pause.paused() && !gaming) || self.last_render.video_memory_full {
            return;
        }
        // The paused world, blurred and darkened (the modals' blur, ui_blur.rs:
        // the scene under the boundary, what is painted after it sharp), then
        // the notice in amber; both under the windows, so the chat watched
        // on a second screen stays whole. Asked by the human (2026-11-05).
        // (one layer: the boundary and the shade first, the notice's area
        // painted after them in it, sharp)
        let id = egui::Id::unique("busy-pause-notice");
        let layer = egui::LayerId::new(egui::Order::Background, id);
        aurora_render::blurred_backdrop(ctx, layer);
        ctx.layer_painter(layer)
            .rect_filled(ctx.content_rect(), 0.0, p.navy.gamma_multiply(0.55));
        let room = crate::ui::layout::work_area(ctx);
        egui::Area::new(id)
            .order(egui::Order::Background)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(room.center())
            .interactable(false)
            .show(ctx, |ui| {
                crate::ui::widgets::overlay(ui, p, egui::Margin::symmetric(16, 10), |ui| {
                    let text = if gaming {
                        self.gaming_mode_notice()
                    } else if self.busy_pause.forced {
                        aurora_i18n::tr!("busy-pause-forced-notice")
                    } else {
                        aurora_i18n::tr!("busy-pause-notice")
                    };
                    ui.label(egui::RichText::new(text).color(p.amber));
                });
            });
    }

    /// Video memory is full and the render targets could not be made
    /// (`RenderStats::video_memory_full`): what the black world behind the
    /// interface means, until they can be. Not in the Legacy Viewer.
    pub(super) fn video_memory_notice(&self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if !self.last_render.video_memory_full {
            return;
        }
        let room = crate::ui::layout::work_area(ctx);
        egui::Area::new(egui::Id::unique("video-memory-notice"))
            .order(egui::Order::Background)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(room.center())
            .interactable(false)
            .show(ctx, |ui| {
                crate::ui::widgets::overlay(ui, p, egui::Margin::symmetric(16, 10), |ui| {
                    let text = aurora_i18n::tr!("video-memory-full-notice");
                    ui.label(egui::RichText::new(text).color(p.amber));
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_tracing_aside_is_said_once_and_after_a_change_by_hand() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut n = AsideNotice::default();
        assert!(!n.update(false, Rt::DELUXE, t));
        assert!(n.update(true, Rt::DELUXE, t));
        assert!(!n.update(true, Rt::DELUXE, t + s(1)), "once, not at each frame");
        // back, then aside again: the same squeeze
        assert!(!n.update(false, Rt::DELUXE, t + s(20)));
        assert!(!n.update(true, Rt::DELUXE, t + s(22)));
        // off and on again by hand
        assert!(!n.update(false, Rt::OFF, t + s(30)));
        assert!(!n.update(false, Rt::DELUXE, t + s(31)));
        assert!(n.update(true, Rt::DELUXE, t + s(32)));
        // long after
        assert!(!n.update(false, Rt::DELUXE, t + s(60)));
        assert!(n.update(true, Rt::DELUXE, t + s(32) + AsideNotice::AGAIN));
    }

    /// Preferences' shadows off, the photo's on: what it loses is said.
    #[test]
    fn ray_tracing_is_missed_by_the_shadows_the_world_is_drawn_with() {
        use crate::snapshot::light::{PhotoLight, drawn_levels};
        let missed = |quality: u8, photo: Option<u8>, open: bool| {
            let settings = crate::settings::Settings {
                shadow_quality: quality,
                ..Default::default()
            };
            let light = PhotoLight {
                shadow_quality: photo,
                ..Default::default()
            };
            let drawn = drawn_levels(&settings, &light, open).0;
            assert!(!ray_tracing_missed(false, drawn), "not aside");
            ray_tracing_missed(true, drawn)
        };
        assert!(missed(4, None, false));
        assert!(!missed(0, None, false), "nothing is traced");
        assert!(missed(0, Some(4), true), "the photo's");
        assert!(!missed(0, Some(4), false), "its window closed");
        assert!(!missed(4, Some(0), true), "the photo's shadows off");
    }

    /// A batch started from the window of the one before said nothing.
    #[test]
    fn the_next_outfit_batch_says_its_untraced_pictures_too() {
        let mut n = AsideNotice {
            aside: true,
            ..Default::default()
        };
        for _ in 0..2 {
            n.batch_begun();
            assert!(n.picture(true));
            assert!(!n.picture(true), "once a batch");
            assert!(n.picture(false), "a photo taken meanwhile");
            assert!(!n.picture(true));
        }
    }

    #[test]
    fn another_choice_refused_at_once_is_said_too() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let ms = Duration::from_millis;
        let (mut less, mut least) = (Rt::DELUXE, Rt::DELUXE);
        less.indirect = false;
        (least.indirect, least.lights) = (false, false);
        let mut n = AsideNotice::default();
        assert!(n.update(true, Rt::DELUXE, t));
        // refused in the frame that tried it: aside all along
        assert!(!n.update(true, less, t + ms(5000)));
        assert!(!n.update(true, less, t + ms(5500)));
        assert!(!n.update(true, least, t + ms(5800)), "still choosing");
        assert!(!n.update(true, least, t + ms(6700)));
        assert!(n.update(true, least, t + ms(6800)));
        assert!(!n.update(true, least, t + ms(9000)), "once");
        // chosen, and there is room: nothing to say
        assert!(!n.update(true, less, t + ms(9500)));
        assert!(!n.update(false, less, t + ms(9600)));
        assert!(!n.update(false, less, t + ms(20_000)));
    }

    /// One frame of the two: the pause said, "back" said.
    fn aside_frame(n: &mut AsideNotice, aside: bool, now: Instant) -> (bool, bool) {
        use crate::settings::RayTracingSettings as Rt;
        (n.update(aside, Rt::DELUXE, now), n.back(!aside, false, now))
    }

    #[test]
    fn ray_tracing_is_said_to_be_back_once_it_has_held() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut n = AsideNotice::default();
        assert_eq!(aside_frame(&mut n, false, t), (false, false));
        assert_eq!(aside_frame(&mut n, false, t + s(60)), (false, false), "never aside");
        assert_eq!(aside_frame(&mut n, true, t + s(100)), (true, false));
        assert_eq!(aside_frame(&mut n, false, t + s(110)), (false, false));
        // refused again before it held: "paused" is still what was said last
        assert_eq!(aside_frame(&mut n, false, t + s(119)), (false, false));
        assert_eq!(aside_frame(&mut n, true, t + s(120)), (false, false));
        // (counted from its last return)
        assert_eq!(aside_frame(&mut n, false, t + s(140)), (false, false));
        assert_eq!(aside_frame(&mut n, false, t + s(149)), (false, false));
        assert_eq!(aside_frame(&mut n, false, t + s(150)), (false, true));
        assert_eq!(aside_frame(&mut n, false, t + s(151)), (false, false), "once");
        assert_eq!(aside_frame(&mut n, false, t + s(9000)), (false, false));
    }

    #[test]
    fn a_pause_after_back_was_said_is_said_again() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut n = AsideNotice::default();
        assert_eq!(aside_frame(&mut n, true, t), (true, false));
        aside_frame(&mut n, false, t + s(10));
        assert_eq!(aside_frame(&mut n, false, t + s(20)), (false, true));
        // well before AGAIN
        assert_eq!(aside_frame(&mut n, true, t + s(21)), (true, false));
        // that "back" did not last: the next one has to hold for longer
        aside_frame(&mut n, false, t + s(41));
        assert_eq!(aside_frame(&mut n, false, t + s(60)), (false, false));
        assert_eq!(aside_frame(&mut n, false, t + s(61)), (false, true));
        // this one did
        let later = t + s(61) + AsideNotice::AGAIN;
        assert_eq!(aside_frame(&mut n, true, later), (true, false));
        aside_frame(&mut n, false, later + s(10));
        assert_eq!(aside_frame(&mut n, false, later + s(20)), (false, true));
    }

    #[test]
    fn a_choice_by_hand_is_not_said_to_be_back() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut less = Rt::DELUXE;
        less.indirect = false;
        // turned off while it was aside, then on again; or other effects, for
        // which there is room; or either while it was coming back
        for chosen in [Rt::OFF, less] {
            for returned in [false, true] {
                let mut n = AsideNotice::default();
                assert!(n.update(true, Rt::DELUXE, t));
                if returned {
                    assert_eq!(aside_frame(&mut n, false, t + s(1)), (false, false));
                }
                let traced = chosen.enabled;
                for (at, rt, traced) in [
                    (2, chosen, traced),
                    (90, chosen, traced),
                    (91, Rt::DELUXE, true),
                    (900, Rt::DELUXE, true),
                ] {
                    assert!(!n.update(false, rt, t + s(at)));
                    assert!(!n.back(traced, false, t + s(at)), "{chosen:?} at {at} s");
                }
                // and what is refused after that is said as the first time
                assert_eq!(aside_frame(&mut n, true, t + s(901)), (true, false));
                aside_frame(&mut n, false, t + s(911));
                assert_eq!(aside_frame(&mut n, false, t + s(921)), (false, true));
            }
        }
    }

    #[test]
    fn back_waits_for_the_rays_and_for_a_view_that_shows_notices() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut n = AsideNotice::default();
        assert!(n.update(true, Rt::DELUXE, t));
        // not aside, but nothing is traced: the ray tracer is being made, or
        // the world has no room even without it
        for at in [10, 30] {
            assert!(!n.update(false, Rt::DELUXE, t + s(at)));
            assert!(!n.back(false, false, t + s(at)));
        }
        // held long enough, in the viewfinder or in a film: said after it
        for at in [31, 41, 100] {
            assert!(!n.update(false, Rt::DELUXE, t + s(at)));
            assert!(!n.back(true, true, t + s(at)), "at {at} s");
        }
        assert!(n.back(true, false, t + s(101)));
        assert!(!n.back(true, false, t + s(102)), "once");
    }

    /// The worst a place can do, second by second: ray tracing comes back at
    /// once, and is refused again as soon as "back" was said.
    #[test]
    fn a_card_that_fills_up_again_and_again_says_so_less_and_less() {
        let t = Instant::now();
        let mut n = AsideNotice::default();
        let (mut aside, mut backs) = (true, Vec::new());
        for at in 0..4 * 3600 {
            let (paused, back) = aside_frame(&mut n, aside, t + Duration::from_secs(at));
            assert_eq!(paused, aside, "each pause after a \"back\" is said: {at} s");
            if back {
                backs.push(at);
            }
            aside = back;
        }
        let in_hour = |hour: u64| backs.iter().filter(|&&at| at / 3600 == hour).count();
        assert_eq!(backs.iter().filter(|&&at| at < 600).count(), 5, "{backs:?}");
        assert_eq!([0, 1, 2, 3].map(in_hour), [9, 4, 4, 4], "{backs:?}");
    }

    /// Whatever comes, in any order: nobody is left with "back" on the screen
    /// while the world is drawn without ray tracing.
    #[test]
    fn the_last_of_the_two_notices_is_true() {
        use crate::settings::RayTracingSettings as Rt;
        let mut less = Rt::DELUXE;
        less.indirect = false;
        for seed in 1..200u32 {
            let mut n = AsideNotice::default();
            let (mut x, mut now, mut last_is_back, mut backs) = (seed.wrapping_mul(2_654_435_769), Instant::now(), false, 0);
            let (mut aside, mut full, mut hidden, mut rt) = (false, false, false, Rt::DELUXE);
            for _ in 0..2000 {
                // (xorshift)
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                match x % 64 {
                    0..12 => aside = !aside && rt.enabled,
                    12..15 => full = !full,
                    15..20 => hidden = !hidden,
                    20 => rt = [Rt::OFF, less, Rt::DELUXE][(x >> 8) as usize % 3],
                    _ => {}
                }
                aside &= rt.enabled;
                now += Duration::from_secs(u64::from(x >> 16) % 30);
                let paused = n.update(aside && !full, rt, now);
                let back = n.back(rt.enabled && !aside && !full, hidden, now);
                assert!(!(paused && back));
                last_is_back = back || (last_is_back && !paused);
                backs += u32::from(back);
                assert!(!(last_is_back && aside && !full), "seed {seed}");
                assert!(!back || !hidden);
            }
            assert!(backs > 0, "seed {seed}: nothing was tried");
        }
    }

    #[test]
    fn less_memory_for_the_textures_brings_ray_tracing_back_sooner() {
        use crate::settings::RayTracingSettings as Rt;
        let mut n = AsideNotice::default();
        n.update(false, Rt::DELUXE, Instant::now());
        assert!(!n.textures_lowered(4096) && !n.textures_lowered(2048), "nothing is aside");
        n.update(true, Rt::DELUXE, Instant::now());
        assert!(!n.textures_lowered(2048));
        assert!(n.textures_lowered(1024));
        assert!(!n.textures_lowered(1024), "once");
        assert!(!n.textures_lowered(4096), "raised");
    }

    #[test]
    fn each_picture_without_ray_tracing_is_said() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let mut n = AsideNotice::default();
        n.update(false, Rt::DELUXE, t);
        assert!(!n.picture(false) && !n.picture(true), "nothing is aside");
        n.update(true, Rt::DELUXE, t);
        assert!(n.picture(false) && n.picture(false), "each time");
        // an outfit batch: its first picture alone, a photo meanwhile all the same
        assert!(n.picture(true) && !n.picture(true));
        assert!(n.picture(false) && !n.picture(true));
        // the next batch
        n.batch_said = false;
        assert!(n.picture(true));
        n.update(false, Rt::DELUXE, t);
        assert!(!n.picture(false), "back");
    }

    #[test]
    fn a_film_without_ray_tracing_is_said_once() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let mut n = AsideNotice::default();
        n.update(true, Rt::DELUXE, t);
        assert!(!n.film(false), "no film");
        assert!(n.film(true) && !n.film(true), "at its start, once");
        // the next film
        assert!(!n.film(false) && n.film(true));
        // a live recording ray tracing leaves in the middle
        n.update(false, Rt::DELUXE, t);
        assert!(!n.film(false) && !n.film(true));
        n.update(true, Rt::DELUXE, t);
        assert!(n.film(true) && !n.film(true));
    }

    #[test]
    fn two_slow_frames_behind_pause_until_the_focus_comes_back() {
        let mut b = BusyPause::default();
        assert!(!b.update(true, true, Some(400.0)));
        assert!(!b.paused(), "one slow frame is not a busy card");
        assert!(!b.update(true, true, Some(400.0)), "nor the same measure given again");
        assert!(b.update(true, true, Some(410.0)));
        assert!(b.paused());
        // its own frames are short while paused: it stays paused
        assert!(!b.update(true, true, Some(0.3)));
        assert!(!b.update(true, true, None));
        assert!(b.paused());
        assert!(b.update(false, true, Some(0.3)), "in front: drawn again");
        assert!(!b.paused());
    }

    #[test]
    fn a_fast_frame_between_two_slow_ones_starts_the_count_again() {
        let mut b = BusyPause::default();
        b.update(true, true, Some(SLOW_MS));
        b.update(true, true, Some(20.0));
        b.update(true, true, Some(SLOW_MS + 1.0));
        assert!(!b.paused());
        // no new measure leaves the count as it was
        b.update(true, true, None);
        b.update(true, true, Some(SLOW_MS + 1.0));
        assert!(!b.paused());
        b.update(true, true, Some(SLOW_MS + 2.0));
        assert!(b.paused());
    }

    #[test]
    fn in_front_or_not_allowed_never_pauses() {
        let mut b = BusyPause::default();
        for _ in 0..5 {
            b.update(false, true, Some(900.0));
        }
        assert!(!b.paused(), "slow frames in front are the user's own scene");
        for _ in 0..5 {
            b.update(true, false, Some(900.0));
        }
        assert!(!b.paused(), "setting off, a photo, a headset or a timed run");
        b.update(true, true, Some(901.0));
        b.update(true, true, Some(902.0));
        assert!(b.paused());
        assert!(b.update(true, false, None), "a photo started behind: drawn again");
    }
}

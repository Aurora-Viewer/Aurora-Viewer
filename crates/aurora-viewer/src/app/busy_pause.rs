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
#[derive(Default)]
pub(super) struct AsideNotice {
    aside: bool,
    said: Option<(crate::settings::RayTracingSettings, Instant)>,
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

    /// Once per frame; true when it is to be shown.
    fn update(&mut self, aside: bool, asked: crate::settings::RayTracingSettings, now: Instant) -> bool {
        let was = std::mem::replace(&mut self.aside, aside);
        let since = self.asked.filter(|(before, _)| *before == asked).map_or(now, |(_, since)| since);
        self.asked = Some((asked, since));
        if !aside {
            // (turned off or changed by hand: turned on again, it is said)
            if self.said.is_some_and(|(said, _)| said != asked) {
                self.said = None;
            }
            return false;
        }
        let show = match self.said {
            Some((said, _)) if said != asked => !was || now.duration_since(since) >= Self::SETTLED,
            said => !was && said.is_none_or(|(_, at)| now.duration_since(at) >= Self::AGAIN),
        };
        if show {
            self.said = Some((asked, now));
        }
        show
    }

    /// Once per frame, after [`Self::update`]: true when the textures may take
    /// less than the frame before while ray tracing is aside.
    fn textures_lowered(&mut self, mb: u64) -> bool {
        std::mem::replace(&mut self.textures, mb) > mb && self.aside
    }

    /// True when a picture just taken is to be said: each one while ray
    /// tracing is aside, the first alone of an outfit batch (`batch`).
    fn picture(&mut self, batch: bool) -> bool {
        let say = self.aside && !(batch && self.batch_said);
        self.batch_said |= say && batch;
        say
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
        let needed = vr || self.snapshots.drawing() || self.director_filming();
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
    /// what makes room for it (room_setting.rs). Not in the Legacy Viewer,
    /// which traces nothing. `held`: what the textures take, in bytes. True
    /// when the user has just lowered what they may take: ray tracing is
    /// tried as soon as there is room (a smaller world the renderer sees by
    /// itself).
    pub(super) fn ray_tracing_aside_frame(&mut self, held: u64) -> bool {
        let aside = self.last_render.ray_tracing_aside;
        self.options_ui.ray_tracing_aside = aside;
        // (not while the world has no room even without it: that has a notice
        // of its own, and this one says the world is drawn)
        let aside = aside && !self.last_render.video_memory_full;
        if self.ray_tracing_aside.update(aside, self.settings.ray_tracing, Instant::now()) {
            use crate::world::notifications::{Data, Kind};
            let dlss = self.options_ui.dlss_mode_shown(&self.settings);
            let (body, data) = match RoomSetting::hint(&self.settings, dlss, held) {
                Some((hint, first)) => (aurora_i18n::tr!("ray-tracing-aside-hint", hint = hint), Data::GraphicsRoom(first)),
                None => (aurora_i18n::tr!("ray-tracing-aside").to_owned(), Data::None),
            };
            let title = aurora_i18n::tr!("ray-tracing-aside-title");
            self.world.notifications.push(Kind::Alert, title, body, data);
        }
        let filming = self.director_filming();
        if self.ray_tracing_aside.film(filming) {
            self.say_without_ray_tracing(aurora_i18n::tr!("ray-tracing-aside-film"));
        }
        self.ray_tracing_aside.batch_said &= self.outfit_batch.is_some();
        let (dedicated, shared, integrated) = self.options_ui.vram;
        let budget = self.settings.texture_budget(dedicated, shared, integrated);
        self.ray_tracing_aside.textures_lowered(budget)
    }

    /// A photo or a 360° picture is drawn (`batch`: an outfit batch's
    /// picture): said when that is without the ray tracing the settings ask
    /// for.
    pub(super) fn ray_tracing_aside_picture(&mut self, batch: bool) {
        if self.ray_tracing_aside.picture(batch) {
            self.say_without_ray_tracing(aurora_i18n::tr!("ray-tracing-aside-photo"));
        }
    }

    /// In the viewfinder on its own line, where a photo that failed is said:
    /// the notices' cards stay out of its view.
    fn say_without_ray_tracing(&mut self, body: &str) {
        use crate::world::notifications::{Data, Kind};
        if self.viewfinder_on() {
            let now = self.egui_ctx.input(|i| i.time);
            self.snapshots.vf.say_lacking(body, now, 5.0);
            return;
        }
        let title = aurora_i18n::tr!("ray-tracing-aside-title");
        self.world.notifications.push(Kind::Alert, title, body, Data::None);
    }

    /// The button of ray tracing's notice `id`: Preferences, on the first
    /// setting it names. False for another notice.
    pub(super) fn open_room_setting(&mut self, id: u64) -> bool {
        let setting = self.world.notifications.list.iter().find_map(|n| match n.data {
            crate::world::notifications::Data::GraphicsRoom(setting) if n.id == id => Some(setting),
            _ => None,
        });
        if let Some(setting) = setting {
            crate::ui::widgets::open_floater(&self.egui_ctx, crate::ui::options::WINDOW, &mut self.panels.settings);
            self.options_ui.open_room_setting(setting);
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

    #[test]
    fn another_choice_refused_at_once_is_said_too() {
        use crate::settings::RayTracingSettings as Rt;
        let t = Instant::now();
        let ms = Duration::from_millis;
        let (mut less, mut least) = (Rt::DELUXE, Rt::DELUXE);
        less.reflections = false;
        (least.reflections, least.indirect) = (false, false);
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

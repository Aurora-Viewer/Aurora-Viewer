//! The notice that the graphics card's shaders are being compiled, or loaded
//! from the viewer's pipeline cache, after a change of the graphics settings
//! (`RenderStats::shader_work`): the frames keep the shaders of before until
//! the new ones arrive, and without a word the setting looked as if it did
//! nothing for as long as the driver took. Beside the title of Preferences ›
//! Graphics while that page is on screen ([`beside_title`]), else in a ring
//! at the top of the screen, under the bars ([`ring`]): the window closed
//! meanwhile, or a level chosen from the bars' quick selector. Aurora's own:
//! Firestorm compiles its shaders with the picture stopped.

use crate::theme::Palette;
use aurora_render::ShaderWork;
use egui::RichText;

/// A notice stays at least that long (seconds): a set the cache holds loads
/// in a few tens of milliseconds, which would only flash.
const MIN_SHOWN: f64 = 0.8;
/// The ring's diameter, and the room its round ground leaves around it.
const RING: f32 = 92.0;
const RING_MARGIN: f32 = 7.0;

/// The notice from one frame to the next: what it says, and since when.
#[derive(Default)]
pub(crate) struct Notice {
    shown: Option<(ShaderWork, f64)>,
}

impl Notice {
    /// Follows the renderer's last frame at `now` (seconds): what to show.
    /// A notice says what the renderer does now, and outlives it until it
    /// has been on screen for [`MIN_SHOWN`].
    pub(crate) fn follow(&mut self, work: Option<ShaderWork>, now: f64) -> Option<ShaderWork> {
        self.shown = match (work, self.shown) {
            (Some(work), Some((_, since))) => Some((work, since)),
            (Some(work), None) => Some((work, now)),
            // (a clock that is not a number ends the notice)
            (None, Some(kept)) if now - kept.1 < MIN_SHOWN => Some(kept),
            (None, _) => None,
        };
        self.shown.map(|(work, _)| work)
    }
}

/// What this frame's interface reads: the notice, and the last frame the
/// Graphics page's title was on screen to carry it.
#[derive(Clone, Copy, Default)]
struct Shared {
    work: Option<ShaderWork>,
    title_frame: Option<u64>,
}

fn shared_id() -> egui::Id {
    egui::Id::unique("shader-notice")
}

fn shared(ctx: &egui::Context) -> Shared {
    ctx.data(|d| d.get_temp(shared_id())).unwrap_or_default()
}

/// Gives the frame's notice to the interface drawn after it.
pub(crate) fn set(ctx: &egui::Context, work: Option<ShaderWork>) {
    let kept = Shared { work, ..shared(ctx) };
    ctx.data_mut(|d| d.insert_temp(shared_id(), kept));
}

fn text(work: ShaderWork) -> &'static str {
    match work {
        ShaderWork::Compiling => aurora_i18n::tr!("shader-notice-compiling"),
        ShaderWork::Loading => aurora_i18n::tr!("shader-notice-loading"),
    }
}

fn lines(work: ShaderWork) -> &'static str {
    match work {
        ShaderWork::Compiling => aurora_i18n::tr!("shader-notice-compiling-lines"),
        ShaderWork::Loading => aurora_i18n::tr!("shader-notice-loading-lines"),
    }
}

/// The ring is drawn on the frame `frame`: not while the Graphics page's
/// title carries the notice, which it did when it was on screen on this
/// frame or the one before (the ring is drawn before the windows).
fn ring_due(work: Option<ShaderWork>, title_frame: Option<u64>, frame: u64) -> Option<ShaderWork> {
    work.filter(|_| title_frame.is_none_or(|title| frame.saturating_sub(title) > 1))
}

/// After the title of Preferences › Graphics, on its row: " - Compiling
/// shader" and a spinner while the notice is up. Called at each frame the
/// title is drawn, notice or not: the ring leaves the notice to it.
pub(crate) fn beside_title(ui: &mut egui::Ui, p: &Palette, font: egui::FontId) {
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let state = Shared {
        title_frame: Some(frame),
        ..shared(ui.ctx())
    };
    ui.ctx().data_mut(|d| d.insert_temp(shared_id(), state));
    let Some(work) = state.work else { return };
    let size = font.size * 0.8;
    ui.label(RichText::new(format!("- {}", text(work))).font(font).color(p.muted));
    ui.add(egui::Spinner::new().size(size).color(p.violet_light));
}

/// The ring at the top of the screen, its top centre at `top`: a spinner
/// around the notice's two lines, on a disc of the overlays' glass. Clicks
/// go through it.
pub(crate) fn ring(ctx: &egui::Context, p: &Palette, top: egui::Pos2) {
    let state = shared(ctx);
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let Some(work) = ring_due(state.work, state.title_frame, frame) else {
        return;
    };
    egui::Area::new(egui::Id::unique("shader-notice-ring"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(top)
        .interactable(false)
        .show(ctx, |ui| {
            let (disc, response) = super::widgets::overlay_disc(ui, p, RING + 2.0 * RING_MARGIN);
            let rect = disc.shrink(RING_MARGIN);
            egui::Spinner::new().color(p.violet_light).paint_at(ui, rect);
            let font = egui::FontId::new(11.5, super::fonts::semibold(ui.ctx()));
            let rows: Vec<&str> = lines(work).lines().collect();
            let step = font.size + 3.0;
            let first = rect.center().y - step * (rows.len() as f32 - 1.0) / 2.0;
            for (i, row) in rows.iter().enumerate() {
                let at = egui::pos2(rect.center().x, first + step * i as f32);
                ui.painter().text(at, egui::Align2::CENTER_CENTER, row, font.clone(), p.ink);
            }
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, text(work)));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_says_what_the_renderer_does_and_stays_long_enough_to_be_read() {
        let mut notice = Notice::default();
        assert_eq!(notice.follow(None, 10.0), None);
        // a set the cache holds: loaded within two frames, shown for 0.8 s
        assert_eq!(notice.follow(Some(ShaderWork::Loading), 10.0), Some(ShaderWork::Loading));
        assert_eq!(notice.follow(None, 10.03), Some(ShaderWork::Loading));
        assert_eq!(notice.follow(None, 10.79), Some(ShaderWork::Loading));
        assert_eq!(notice.follow(None, 10.81), None);
        assert_eq!(notice.follow(None, 10.82), None);
        // a long compile ends with its last frame
        assert_eq!(notice.follow(Some(ShaderWork::Compiling), 20.0), Some(ShaderWork::Compiling));
        assert_eq!(notice.follow(Some(ShaderWork::Compiling), 29.0), Some(ShaderWork::Compiling));
        assert_eq!(notice.follow(None, 29.02), None);
    }

    #[test]
    fn a_notice_follows_another_choice_made_meanwhile() {
        let mut notice = Notice::default();
        // a set compiling, then another choice whose set the cache holds
        assert_eq!(notice.follow(Some(ShaderWork::Compiling), 5.0), Some(ShaderWork::Compiling));
        assert_eq!(notice.follow(Some(ShaderWork::Loading), 5.5), Some(ShaderWork::Loading));
        // (on screen since 5.0: nothing more to wait for)
        assert_eq!(notice.follow(None, 5.9), None);
    }

    #[test]
    fn a_clock_that_is_not_a_number_ends_the_notice() {
        let mut notice = Notice::default();
        assert_eq!(notice.follow(Some(ShaderWork::Loading), f64::NAN), Some(ShaderWork::Loading));
        assert_eq!(notice.follow(None, 3.0), None);
        assert_eq!(notice.follow(Some(ShaderWork::Loading), 3.0), Some(ShaderWork::Loading));
        assert_eq!(notice.follow(None, f64::NAN), None);
    }

    #[test]
    fn the_ring_leaves_the_notice_to_the_graphics_page_while_it_is_on_screen() {
        let work = Some(ShaderWork::Compiling);
        // Preferences never opened, or closed for a while
        assert_eq!(ring_due(work, None, 100), work);
        assert_eq!(ring_due(work, Some(40), 100), work);
        // the page drawn on the frame before (the ring comes first in a
        // frame) or on this one
        assert_eq!(ring_due(work, Some(99), 100), None);
        assert_eq!(ring_due(work, Some(100), 100), None);
        // the window closed two frames ago
        assert_eq!(ring_due(work, Some(98), 100), work);
        // and nothing without a notice
        assert_eq!(ring_due(None, None, 100), None);
    }

    #[test]
    fn the_ring_has_two_lines_in_every_language_of_the_team() {
        for language in ["en", "fr", "ja"] {
            let texts = [
                aurora_i18n::tr_in!(language, "shader-notice-compiling"),
                aurora_i18n::tr_in!(language, "shader-notice-loading"),
            ];
            let rings = [
                aurora_i18n::tr_in!(language, "shader-notice-compiling-lines"),
                aurora_i18n::tr_in!(language, "shader-notice-loading-lines"),
            ];
            for (text, ring) in texts.into_iter().zip(rings) {
                assert_eq!(text.lines().count(), 1, "{language}: {text}");
                assert_eq!(ring.lines().count(), 2, "{language}: {ring}");
            }
        }
    }
}

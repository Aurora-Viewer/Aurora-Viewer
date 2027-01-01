//! The "Strobe" page of the viewfinder's Open shutter panel (`snapshot::strobe`,
//! `app::strobe`): Record and Stop, then the poses the photo takes of the
//! recording, and how they are shown. Aurora's own.

use super::controls::segmented;
use super::placed_lights::{group, hint, slider};
use super::widgets;
use crate::app::strobe::Ask;
use crate::snapshot::strobe::{FADE, LONGEST, Look, MOST_FIGURES, POSES, SHORTEST, STRENGTH, Strobe, Style};
use crate::theme::Palette;
use aurora_i18n::tr;
use egui::{Rect, Sense, Vec2};

/// What the page is told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Here {
    /// The photo can have several poses (`App::open_shutter_able`).
    pub able: bool,
    /// The seconds recorded so far, while a recording runs.
    pub recording: Option<f32>,
    /// How many avatars are in focus: they are recorded in place of ours.
    pub focused: usize,
    /// A photo is being taken: the world waits for it.
    pub busy: bool,
    /// The focus is on what is clicked: a click chooses who is recorded.
    pub click: bool,
}

/// The page. `frozen`: the world holds still.
pub(super) fn page(ui: &mut egui::Ui, p: &Palette, look: &mut Look, strobe: &mut Strobe, ask: &mut Option<Ask>, frozen: bool, here: Here) {
    ui.spacing_mut().item_spacing.y = 6.0;
    if !here.able {
        hint(ui, p, tr!("photo-open-shutter-no-photo"));
        return;
    }
    let wide = Vec2::new(ui.available_width(), BUTTON);
    if let Some(gone) = here.recording {
        let stop = widgets::action_button(ui, p, "player-stop-filled", tr!("common-stop"), widgets::ActionKind::Danger, wide);
        if stop.clicked() {
            *ask = Some(Ask::Stop);
        }
        let most = LONGEST.as_secs_f32();
        let seconds = aurora_i18n::number(f64::from(gone.min(most)), 1);
        let text = tr!("photo-strobe-recording", seconds = seconds, most = LONGEST.as_secs());
        widgets::progress(ui, p, "strobe_recording", gone / most, ui.available_width(), &text, None);
        return;
    }
    let recorded = strobe.recording().is_some();
    let (label, kind) = if recorded {
        (tr!("photo-strobe-record-again"), widgets::ActionKind::Flat)
    } else {
        (tr!("photo-strobe-record"), widgets::ActionKind::Primary)
    };
    let record = widgets::action_button_if(ui, p, "player-record-filled", label, kind, wide, !here.busy);
    if record.on_disabled_hover_text(tr!("photo-strobe-busy")).clicked() && !here.busy {
        *ask = Some(Ask::Record);
    }
    let most = LONGEST.as_secs();
    match here.focused {
        0 => hint(ui, p, &tr!("photo-strobe-own", most = most)),
        count => hint(ui, p, &tr!("photo-strobe-focused", count = count, most = most)),
    }
    if !recorded {
        if here.click {
            hint(ui, p, &tr!("photo-strobe-focus-hint", most = MOST_FIGURES));
        }
        return;
    }
    if !frozen {
        hint(ui, p, tr!("photo-strobe-thawed"));
    }
    poses(ui, p, look, strobe);
    style(ui, p, look);
    if widgets::flat_button(ui, p, tr!("photo-strobe-clear")).clicked() {
        strobe.clear();
    }
}

/// Which moments of the recording the photo has.
fn poses(ui: &mut egui::Ui, p: &Palette, look: &mut Look, strobe: &mut Strobe) {
    group(ui, p, tr!("photo-strobe-poses"), |ui| {
        timeline(ui, p, look, strobe);
        let mut count = f32::from(look.poses);
        let range = f32::from(*POSES.start())..=f32::from(*POSES.end());
        if slider(ui, p, tr!("photo-strobe-count"), &mut count, range, "", 0) {
            look.poses = count.round() as u8;
        }
        let whole = strobe.recording().map_or(0.0, |r| r.seconds());
        let (mut from, mut to) = (strobe.from(), strobe.to());
        let last = (whole - SHORTEST).max(0.0);
        let unit = tr!("ao-seconds-suffix");
        if slider(ui, p, tr!("photo-strobe-from"), &mut from, 0.0..=last, unit, 1) {
            strobe.set_from(from);
        }
        if slider(ui, p, tr!("photo-strobe-to"), &mut to, SHORTEST.min(whole)..=whole, unit, 1) {
            strobe.set_to(to);
        }
    });
}

/// The recording from its start to its end, the part used, and its poses.
fn timeline(ui: &mut egui::Ui, p: &Palette, look: &Look, strobe: &Strobe) {
    let Some(recording) = strobe.recording() else {
        return;
    };
    let whole = recording.seconds().max(1e-3);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TIMELINE), Sense::hover());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    // (a mark at either end stays whole)
    let inner = rect.shrink2(Vec2::new(MARK, 0.0));
    let x = |seconds: f32| inner.left() + inner.width() * (seconds / whole).clamp(0.0, 1.0);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, p.raised);
    let used = Rect::from_x_y_ranges(x(strobe.from()) - MARK..=x(strobe.to()) + MARK, rect.y_range());
    painter.rect_filled(used, radius, p.violet.gamma_multiply(0.3));
    let start = recording.moments().first().map(|m| m.at).unwrap_or_default();
    for pose in strobe.poses(look) {
        let Some(moment) = recording.moments().get(pose.moment) else {
            continue;
        };
        let at = x((moment.at - start).as_secs_f32());
        let mark = Rect::from_x_y_ranges(at - MARK * 0.5..=at + MARK * 0.5, rect.shrink(MARK).y_range());
        painter.rect_filled(mark, radius, p.violet.gamma_multiply(0.35 + 0.65 * pose.strength));
    }
}

/// How the poses make one picture.
fn style(ui: &mut egui::Ui, p: &Palette, look: &mut Look) {
    let kinds = [
        (tr!("photo-strobe-solid"), look.style == Style::Solid, tr!("photo-strobe-solid-tip")),
        (
            tr!("photo-strobe-ghosts"),
            look.style == Style::Ghosts,
            tr!("photo-strobe-ghosts-tip"),
        ),
    ];
    if let Some(k) = segmented(ui, p, &kinds, Some(ui.available_width())) {
        look.style = if k == 0 { Style::Solid } else { Style::Ghosts };
    }
    if look.style == Style::Solid {
        return;
    }
    group(ui, p, tr!("photo-strobe-ghosts"), |ui| {
        super::open_shutter::percent(ui, p, tr!("photo-strobe-strength"), &mut look.strength, STRENGTH);
        super::open_shutter::percent(ui, p, tr!("photo-strobe-fade"), &mut look.fade, FADE);
        hint(ui, p, tr!("photo-strobe-fade-tip"));
    });
}

/// The heights of the button and of the timeline, and the width of a pose on it.
const BUTTON: f32 = 32.0;
const TIMELINE: f32 = 26.0;
const MARK: f32 = 4.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::strobe::{Moment, Recording};
    use std::time::Duration;
    use uuid::Uuid;

    const HERE: Here = Here {
        able: true,
        recording: None,
        focused: 0,
        busy: false,
        click: true,
    };

    /// The page in a panel 360 points wide, kept from a frame to the next.
    struct Page {
        ctx: egui::Context,
        p: Palette,
        look: Look,
        strobe: Strobe,
        ask: Option<Ask>,
        frozen: bool,
        here: Here,
        width: f32,
        text: f32,
        texts: Vec<(String, Rect)>,
    }

    impl Page {
        fn new(seconds: u64, text: f32) -> Page {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, text);
            let mut strobe = Strobe::default();
            if seconds > 0 {
                let mut recording = Recording::new(&[Uuid::from_u128(1)]);
                for k in 0..=seconds * 30 {
                    recording.add(Moment {
                        at: Duration::from_millis(k * 1000 / 30),
                        figures: Vec::new(),
                    });
                }
                strobe.set(recording);
            }
            Page {
                ctx,
                p: theme.palette(),
                look: Look::default(),
                strobe,
                ask: None,
                frozen: true,
                here: HERE,
                width: 0.0,
                text,
                texts: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 2400.0))),
                events,
                ..Default::default()
            };
            let Page {
                ctx,
                p,
                look,
                strobe,
                ask,
                frozen,
                here,
                width,
                text: scale,
                texts,
            } = self;
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                ui.set_width(360.0);
                page(ui, p, look, strobe, ask, *frozen, *here);
                *width = ui.min_rect().width();
            }));
            texts.clear();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    assert!(!text.galley.elided || *scale > 1.0, "cut: {}", text.galley.text());
                    let place = Rect::from_min_size(text.pos, text.galley.size());
                    texts.push((text.galley.text().to_owned(), place));
                }
            }
        }

        fn settle(&mut self) {
            (0..3).for_each(|_| self.frame(Vec::new()));
        }

        fn has(&self, text: &str) -> bool {
            self.texts.iter().any(|(shown, _)| shown == text)
        }

        fn click(&mut self, text: &str) {
            let found = self.texts.iter().find(|(shown, _)| shown == text);
            let at = found.unwrap_or_else(|| panic!("no {text}: {:?}", self.texts)).1.center();
            self.frame(vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            self.settle();
        }
    }

    #[test]
    fn record_then_stop() {
        let mut page = Page::new(0, 1.0);
        page.settle();
        assert!(
            !page.has(tr!("photo-strobe-clear")) && !page.has(tr!("photo-strobe-count")),
            "nothing to choose yet"
        );
        page.click(tr!("photo-strobe-record"));
        assert_eq!(page.ask.take(), Some(Ask::Record));
        page.here.recording = Some(3.24);
        page.settle();
        let line = tr!("photo-strobe-recording", seconds = aurora_i18n::number(3.24, 1), most = 10);
        assert!(page.has(&line), "{:?}", page.texts);
        assert!(!page.has(tr!("photo-strobe-record")));
        page.click(tr!("common-stop"));
        assert_eq!(page.ask, Some(Ask::Stop));
    }

    /// The world waits for the photo: it is not let go in the middle of it.
    #[test]
    fn nothing_is_recorded_while_a_photo_is_taken() {
        for (seconds, record) in [(0, tr!("photo-strobe-record")), (4, tr!("photo-strobe-record-again"))] {
            let mut page = Page::new(seconds, 1.0);
            page.here.busy = true;
            page.settle();
            page.click(record);
            assert_eq!(page.ask, None);
            page.here.busy = false;
            page.settle();
            page.click(record);
            assert_eq!(page.ask, Some(Ask::Record));
        }
    }

    /// With the focus under the pointer or set by hand, a click chooses nobody.
    #[test]
    fn it_says_how_to_choose_someone_where_a_click_does() {
        let mut page = Page::new(0, 1.0);
        let how = tr!("photo-strobe-focus-hint", most = MOST_FIGURES).to_string();
        for click in [true, false] {
            page.here.click = click;
            page.settle();
            assert_eq!(page.has(&how), click, "{:?}", page.texts);
        }
    }

    /// Whose dance it will be is said before the press.
    #[test]
    fn it_says_who_is_recorded() {
        let mut page = Page::new(0, 1.0);
        page.settle();
        assert!(page.has(&tr!("photo-strobe-own", most = 10)));
        for count in [1, 3] {
            page.here.focused = count;
            page.settle();
            assert!(page.has(&tr!("photo-strobe-focused", count = count, most = 10)), "{:?}", page.texts);
        }
    }

    #[test]
    fn a_recording_shows_its_poses_and_can_be_cleared() {
        let mut page = Page::new(4, 1.0);
        page.settle();
        for text in [tr!("photo-strobe-count"), tr!("photo-strobe-from"), tr!("photo-strobe-to")] {
            assert!(page.has(text), "{text}");
        }
        assert!(page.has(tr!("photo-strobe-record-again")) && !page.has(tr!("photo-strobe-thawed")));
        page.frozen = false;
        page.settle();
        assert!(page.has(tr!("photo-strobe-thawed")));
        page.click(tr!("photo-strobe-clear"));
        assert!(page.strobe.recording().is_none() && page.has(tr!("photo-strobe-record")));
    }

    #[test]
    fn strength_and_fade_are_the_ghosts() {
        let mut page = Page::new(4, 1.0);
        page.settle();
        assert!(!page.has(tr!("photo-strobe-strength")) && !page.has(tr!("photo-strobe-fade")));
        page.click(tr!("photo-strobe-ghosts"));
        assert_eq!(page.look.style, Style::Ghosts);
        assert!(page.has(tr!("photo-strobe-strength")) && page.has(tr!("photo-strobe-fade")));
        page.click(tr!("photo-strobe-solid"));
        assert_eq!(page.look, Look::default());
    }

    #[test]
    fn a_photo_that_takes_none_says_so() {
        let mut page = Page::new(4, 1.0);
        page.here.able = false;
        page.settle();
        assert_eq!(page.texts.len(), 1);
        assert!(page.has(tr!("photo-open-shutter-no-photo")));
    }

    #[test]
    fn every_row_fits_in_the_panel() {
        for text in [1.0, 2.0] {
            for (seconds, recording) in [(0, None), (0, Some(9.9)), (10, None)] {
                let mut page = Page::new(seconds, text);
                page.here.recording = recording;
                page.look.style = Style::Ghosts;
                page.frozen = false;
                for focused in [0, 4] {
                    page.here.focused = focused;
                    page.settle();
                    assert!(page.width <= 360.5, "text {text}, {seconds} s, {recording:?}: {}", page.width);
                }
            }
        }
    }

    /// Each language in turn, in a process of its own: the language is shared
    /// by every test of a run.
    #[test]
    fn every_row_fits_in_every_language() {
        const ALONE: &str = "AURORA_TEST_STROBE_LANGUAGES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::every_row_fits_in_every_language");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        for language in ["en", "fr", "ja"] {
            aurora_i18n::select(language, None);
            assert_eq!(aurora_i18n::language(), language);
            every_row_fits_in_the_panel();
        }
    }
}

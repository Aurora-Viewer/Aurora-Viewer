//! The viewfinder's "Open shutter" panel, a page for each of its effects: light
//! painting (`snapshot::painting`, `app::painting`), here, and the strobe
//! (`strobe_page`). Paint and the light in the hand, or the stroke chosen in the
//! list, whose light its settings then change. Aurora's own.

use super::controls::segmented;
use super::placed_lights::{color_rows, group, hint, slider};
use super::{Frame, Out, Viewfinder, dock_left, side_panel, strobe_page, widgets};
use crate::snapshot::Effect;
use crate::snapshot::painting::{BRIGHTNESS, Brush, BrushKind, DEPTH, MAX_STROKES, Painting, TRAIL_BRIGHTNESS, WIDTH};
use crate::snapshot::placed_lights::{REACH, tint_srgb};
use crate::theme::Palette;
use crate::ui::snapshot::{Action, SnapshotUi, level_switch};
use aurora_i18n::tr;
use egui::{Align, Color32, Layout, Rect, Sense, Vec2};

/// What the panel is told of the photo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Here {
    /// RLVa holds the scene's light.
    pub locked: bool,
    /// The photo can be painted in: not a 360° one, nor one without its
    /// background (`App::open_shutter_able`).
    pub able: bool,
    /// The photo has shadows: a torch casts its own.
    pub shadows: bool,
    pub strobe: strobe_page::Here,
}

impl Viewfinder {
    /// The panel, left of the dock.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_shutter_panel(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        screen: Rect,
        (brush, look): (&mut Brush, &mut crate::snapshot::strobe::Look),
        panel: &mut SnapshotUi,
        f: &Frame,
        out: &mut Vec<Out>,
    ) {
        let here = f.painting.filter(|_| self.open_shutter);
        let opens = here.is_some() && !self.open_shutter_seen;
        self.open_shutter_seen = here.is_some();
        let Some(here) = here else {
            // (a drag in the picture is the focus's again)
            panel.paint = false;
            return;
        };
        let was = (panel.effect, opens);
        let before = (*brush, *look);
        side_panel::shell(ctx, p, "vf_open_shutter", screen, dock_left(screen, self.columns), &mut |ui| {
            if side_panel::title(ui, p, tr!("photo-open-shutter")) {
                self.open_shutter = false;
            }
            let strobe = panel.effect == Effect::Strobe;
            let pages = [
                (tr!("photo-painting-title"), !strobe, tr!("photo-painting-page-tip")),
                (tr!("photo-strobe-title"), strobe, tr!("photo-strobe-page-tip")),
            ];
            if let Some(page) = segmented(ui, p, &pages, Some(ui.available_width())) {
                panel.effect = if page == 1 { Effect::Strobe } else { Effect::Painting };
            }
            ui.add_space(4.0);
            let world = panel.freeze_world;
            let salt = if strobe { "vf_strobe" } else { "vf_open_shutter" };
            side_panel::page(ui, screen, salt, 0.0, &mut |ui| {
                if strobe {
                    strobe_page::page(ui, p, look, &mut panel.strobe, &mut panel.strobe_ask, world, here.strobe);
                } else {
                    page(ui, p, brush, &mut panel.painting, &mut panel.paint, world, here);
                }
            });
        });
        let painting = panel.effect == Effect::Painting;
        panel.paint &= painting;
        if holds_the_world(painting, &here) && was != (panel.effect, false) {
            // painted light is added up over several frames of one instant
            panel.freeze_world = true;
        }
        self.brush_moved |= (*brush, *look) != before;
        if !ctx.input(|i| i.pointer.any_down()) {
            // (a drag of a slider is one step back, and one save)
            panel.painting.edit_done();
            if std::mem::take(&mut self.brush_moved) {
                out.push(Out::Panel(Action::Saved));
            }
        }
    }
}

/// The page of the painting being opened freezes the world.
fn holds_the_world(painting: bool, here: &Here) -> bool {
    painting && here.able && !here.locked
}

/// The page. `frozen`: the world holds still.
fn page(ui: &mut egui::Ui, p: &Palette, brush: &mut Brush, painting: &mut Painting, paint: &mut bool, frozen: bool, here: Here) {
    ui.spacing_mut().item_spacing.y = 6.0;
    if here.locked {
        hint(ui, p, tr!("photo-painting-locked"));
        return;
    }
    if !here.able {
        hint(ui, p, tr!("photo-open-shutter-no-photo"));
        return;
    }
    level_switch(ui, p, tr!("photo-painting-paint"), tr!("photo-painting-hint"), paint);
    let any = !painting.strokes().is_empty();
    if *paint && frozen {
        hint(ui, p, tr!("photo-painting-frozen"));
    } else if any && !frozen {
        hint(ui, p, tr!("photo-painting-thawed"));
    }
    if painting.strokes().len() >= MAX_STROKES {
        hint(ui, p, &tr!("photo-painting-full", most = MAX_STROKES));
    }
    let chosen = painting
        .selected()
        .and_then(|id| painting.strokes().iter().position(|s| s.id == id))
        .map(|k| (k, painting.strokes()[k].id, painting.strokes()[k].brush));
    let kind = chosen.map_or(brush.kind, |(.., own)| own.kind);
    if kind == BrushKind::Torch && !here.shadows {
        hint(ui, p, tr!("photo-placed-no-shadows"));
    }
    match chosen {
        Some((k, id, mut own)) => {
            let title = tr!("photo-painting-stroke", number = k + 1);
            light_rows(ui, p, &title, &mut own, false);
            painting.edit(id, own);
        }
        None => light_rows(ui, p, tr!("photo-painting-title"), brush, true),
    }
    if any || painting.can_undo() || painting.can_redo() {
        strokes(ui, p, painting);
    }
}

/// The settings of a light: the one in the hand (`hand`), or a stroke's.
fn light_rows(ui: &mut egui::Ui, p: &Palette, title: &str, brush: &mut Brush, hand: bool) {
    let kinds = [
        (
            tr!("photo-painting-orb"),
            brush.kind == BrushKind::Orb,
            tr!("photo-painting-orb-tip"),
        ),
        (
            tr!("photo-painting-torch"),
            brush.kind == BrushKind::Torch,
            tr!("photo-painting-torch-tip"),
        ),
    ];
    if let Some(k) = segmented(ui, p, &kinds, Some(ui.available_width())) {
        brush.set_kind(if k == 0 { BrushKind::Orb } else { BrushKind::Torch });
    }
    group(ui, p, title, |ui| {
        color_rows(ui, p, "painting_color", &mut brush.tint);
        percent(ui, p, tr!("photo-placed-brightness"), &mut brush.brightness, BRIGHTNESS);
        slider(ui, p, tr!("photo-placed-reach"), &mut brush.reach, REACH, " m", 1);
        if hand {
            // (a stroke has its place: only the next one's can be chosen)
            slider(ui, p, tr!("photo-painting-depth"), &mut brush.depth, DEPTH, " m", 1);
            hint(ui, p, tr!("photo-painting-depth-tip"));
        }
        let told = tr!("photo-painting-trail-hint");
        level_switch(ui, p, tr!("photo-painting-trail"), told, &mut brush.trail);
        ui.add_enabled_ui(brush.trail, |ui| {
            let light = tr!("photo-painting-trail-brightness");
            percent(ui, p, light, &mut brush.trail_brightness, TRAIL_BRIGHTNESS);
            let mut cm = brush.width * 100.0;
            let range = WIDTH.start() * 100.0..=WIDTH.end() * 100.0;
            if slider(ui, p, tr!("photo-painting-trail-width"), &mut cm, range, " cm", 1) {
                brush.width = cm / 100.0;
            }
        });
    });
}

/// A slider of a share, in percent.
pub(super) fn percent(ui: &mut egui::Ui, p: &Palette, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) {
    let mut percent = *value * 100.0;
    if slider(ui, p, label, &mut percent, range.start() * 100.0..=range.end() * 100.0, "%", 0) {
        *value = percent / 100.0;
    }
}

/// The strokes, a row each, and the way back.
fn strokes(ui: &mut egui::Ui, p: &Palette, painting: &mut Painting) {
    enum Press {
        Choose(Option<u32>),
        Hide(u32, bool),
        Remove(u32),
    }
    let mut press = None;
    group(ui, p, tr!("photo-painting-strokes"), |ui| {
        let list = crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("painting_strokes")
            .max_height(ROW * 7.5)
            .auto_shrink([false, true]);
        list.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (k, s) in painting.strokes().iter().enumerate() {
                let chosen = painting.selected() == Some(s.id);
                ui.horizontal(|ui| {
                    ui.set_min_height(ROW);
                    let buttons = 2.0 * (BUTTON + ui.spacing().item_spacing.x);
                    let size = Vec2::new((ui.available_width() - buttons).max(40.0), ROW);
                    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
                    let row = row.on_hover_text(tr!("photo-painting-stroke-tip"));
                    super::keep_keys(&row);
                    let name = tr!("photo-painting-stroke", number = k + 1);
                    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &*name));
                    let visuals = ui.style().interact_selectable(&row, chosen);
                    if chosen || row.hovered() {
                        ui.painter().rect_filled(rect, visuals.corner_radius, p.raised);
                    }
                    let [r, g, b] = tint_srgb(s.brush.tint);
                    let color = Color32::from_rgb(r, g, b);
                    let shown = if s.hidden { 0.35 } else { 1.0 };
                    let dot = Rect::from_center_size(egui::pos2(rect.left() + 14.0, rect.center().y), Vec2::splat(12.0));
                    ui.painter().rect_filled(dot, visuals.corner_radius, color.gamma_multiply(shown));
                    let ink = if s.hidden { p.muted_dim } else { p.ink };
                    let at = egui::pos2(dot.right() + 8.0, rect.center().y);
                    let font = egui::FontId::proportional(12.5);
                    ui.painter().text(at, egui::Align2::LEFT_CENTER, &*name, font, ink);
                    if row.clicked() {
                        press = Some(Press::Choose((!chosen).then_some(s.id)));
                    }
                    let (eye, tip) = if s.hidden {
                        ("eye-off", tr!("photo-painting-stroke-show"))
                    } else {
                        ("eye-filled", tr!("photo-painting-stroke-hide"))
                    };
                    if widgets::icon_button_sized(ui, p, eye, tip, true, BUTTON) {
                        press = Some(Press::Hide(s.id, !s.hidden));
                    }
                    if widgets::icon_button_sized(ui, p, "trash-filled", tr!("photo-painting-stroke-remove"), true, BUTTON) {
                        press = Some(Press::Remove(s.id));
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            if widgets::icon_button_sized(ui, p, "arrow-back-up", tr!("inventory-undo"), painting.can_undo(), BUTTON) {
                painting.undo();
            }
            if widgets::icon_button_sized(ui, p, "arrow-forward-up", tr!("inventory-redo"), painting.can_redo(), BUTTON) {
                painting.redo();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let any = !painting.strokes().is_empty();
                let clear = ui.add_enabled_ui(any, |ui| widgets::flat_button(ui, p, tr!("photo-painting-clear")));
                if clear.inner.clicked() {
                    painting.clear();
                }
            });
        });
    });
    match press {
        Some(Press::Choose(id)) => painting.select(id),
        Some(Press::Hide(id, hidden)) => painting.set_hidden(id, hidden),
        Some(Press::Remove(id)) => painting.remove(id),
        None => {}
    }
}

/// The height of a stroke's row, and the side of its buttons.
const ROW: f32 = 26.0;
const BUTTON: f32 = 24.0;

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    const HERE: Here = Here {
        locked: false,
        able: true,
        shadows: true,
        strobe: strobe_page::Here {
            able: true,
            recording: None,
            focused: 0,
            busy: false,
            click: true,
        },
    };

    /// Under RLVa's lock the page has nothing to paint with.
    #[test]
    fn the_world_is_held_for_light_that_can_be_painted() {
        assert!(holds_the_world(true, &HERE));
        assert!(!holds_the_world(false, &HERE));
        for here in [Here { locked: true, ..HERE }, Here { able: false, ..HERE }] {
            assert!(!holds_the_world(true, &here));
        }
    }

    /// The page in a panel 360 points wide, kept from a frame to the next.
    struct Page {
        ctx: egui::Context,
        p: Palette,
        brush: Brush,
        painting: Painting,
        paint: bool,
        here: Here,
        width: f32,
        text: f32,
        /// The texts it shows, in the order they are drawn.
        texts: Vec<(String, Rect)>,
    }

    impl Page {
        fn new(strokes: usize, text: f32) -> Page {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, text);
            let mut painting = Painting::default();
            for k in 0..strokes {
                let at = DVec3::new(k as f64, 0.0, 0.0);
                painting.begin(Brush::default(), at, at);
                painting.extend(at + DVec3::Y);
                painting.end();
            }
            Page {
                ctx,
                p: theme.palette(),
                brush: Brush::default(),
                painting,
                paint: true,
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
                brush,
                painting,
                paint,
                here,
                width,
                text: scale,
                texts,
            } = self;
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                ui.set_width(360.0);
                page(ui, p, brush, painting, paint, true, *here);
                *width = ui.min_rect().width();
            }));
            texts.clear();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    // (with larger text a label may be cut, and says itself whole
                    // under the pointer)
                    assert!(!text.galley.elided || *scale > 1.0, "cut: {}", text.galley.text());
                    let place = Rect::from_min_size(text.pos, text.galley.size());
                    texts.push((text.galley.text().to_owned(), place));
                }
            }
        }

        fn settle(&mut self) {
            (0..3).for_each(|_| self.frame(Vec::new()));
        }

        fn at(&self, text: &str) -> egui::Pos2 {
            let found = self.texts.iter().find(|(shown, _)| shown == text);
            found.unwrap_or_else(|| panic!("no {text}: {:?}", self.texts)).1.center()
        }

        fn has(&self, text: &str) -> bool {
            self.texts.iter().any(|(shown, _)| shown == text)
        }

        fn click(&mut self, at: egui::Pos2) {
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

    fn stroke(number: usize) -> String {
        tr!("photo-painting-stroke", number = number)
    }

    #[test]
    fn every_row_fits_in_the_panel() {
        for text in [1.0, 2.0] {
            for kind in [BrushKind::Orb, BrushKind::Torch] {
                let mut page = Page::new(MAX_STROKES, text);
                page.brush.set_kind(kind);
                page.settle();
                assert!(page.width <= 360.5, "{kind:?}, text {text}: {}", page.width);
                page.painting.select(Some(page.painting.strokes()[3].id));
                page.settle();
                assert!(page.width <= 360.5, "{kind:?}, text {text}, a stroke: {}", page.width);
            }
        }
    }

    /// Each language in turn, in a process of its own: the language is shared
    /// by every test of a run.
    #[test]
    fn every_row_fits_in_every_language() {
        const ALONE: &str = "AURORA_TEST_OPEN_SHUTTER_LANGUAGES_ALONE";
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

    #[test]
    fn a_click_on_a_stroke_edits_it() {
        let mut page = Page::new(3, 1.0);
        page.settle();
        assert!(page.has(tr!("photo-painting-title")) && page.has(tr!("photo-painting-depth")));
        page.click(page.at(&stroke(2)));
        let second = page.painting.strokes()[1].id;
        assert_eq!(page.painting.selected(), Some(second));
        // its settings, under its name: not the depth, which only the hand has
        assert!(!page.has(tr!("photo-painting-title")) && !page.has(tr!("photo-painting-depth")));
        page.click(page.at(tr!("photo-painting-torch")));
        let kinds: Vec<BrushKind> = page.painting.strokes().iter().map(|s| s.brush.kind).collect();
        assert_eq!(kinds, [BrushKind::Orb, BrushKind::Torch, BrushKind::Orb]);
        // and again leaves it (its name is in the title too, above the list)
        let row = page.texts.iter().rfind(|(t, _)| *t == stroke(2));
        let row = row.expect("in the list").1.center();
        page.click(row);
        assert_eq!(page.painting.selected(), None);
    }

    #[test]
    fn the_sliders_leave_the_brush_alone_with_a_stroke_selected() {
        let mut page = Page::new(2, 1.0);
        page.painting.select(Some(page.painting.strokes()[0].id));
        page.settle();
        let before = page.brush;
        page.click(page.at(tr!("photo-painting-torch")));
        assert_eq!(page.brush, before);
        assert_eq!(page.painting.strokes()[1].brush, before, "nor the other stroke");
        page.painting.select(None);
        page.settle();
        page.click(page.at(tr!("photo-painting-torch")));
        assert_eq!(page.brush.kind, BrushKind::Torch);
        assert_eq!(page.painting.strokes()[1].brush.kind, BrushKind::Orb);
        assert!(!page.brush.trail, "a torch is not seen, until the switch says so");
    }

    /// As a studio spot does: a torch casts no shadow with the photo's off.
    #[test]
    fn a_torch_without_shadows_says_so() {
        let mut page = Page::new(0, 1.0);
        let off = tr!("photo-placed-no-shadows");
        for (kind, shadows) in [(BrushKind::Torch, false), (BrushKind::Torch, true), (BrushKind::Orb, false)] {
            page.brush.set_kind(kind);
            page.here.shadows = shadows;
            page.settle();
            assert_eq!(page.has(off), kind == BrushKind::Torch && !shadows, "{kind:?}, {shadows}");
        }
    }

    #[test]
    fn rlva_leaves_one_line() {
        let mut page = Page::new(2, 1.0);
        page.here.locked = true;
        page.settle();
        assert_eq!(page.texts.len(), 1);
        assert!(page.has(tr!("photo-painting-locked")));
        // and a photo that takes no painting says so
        page.here = Here { able: false, ..HERE };
        page.settle();
        assert_eq!(page.texts.len(), 1);
    }

    #[test]
    fn the_list_hides_removes_and_takes_back() {
        let mut page = Page::new(2, 1.0);
        page.settle();
        let row = page.at(&stroke(1)).y;
        let right = 360.0 - 8.0 - BUTTON * 0.5;
        // (the bin at the right, the eye before it)
        page.click(egui::pos2(right - BUTTON - page.ctx.global_style().spacing.item_spacing.x, row));
        assert!(page.painting.strokes()[0].hidden, "{:?}", page.painting.strokes().len());
        page.click(egui::pos2(right, row));
        assert_eq!(page.painting.strokes().len(), 1);
        page.click(page.at(tr!("photo-painting-clear")));
        assert!(page.painting.strokes().is_empty());
        assert!(page.painting.undo() && page.painting.undo());
        assert_eq!(page.painting.strokes().len(), 2);
    }
}

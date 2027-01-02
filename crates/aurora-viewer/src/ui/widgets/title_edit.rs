//! A name shown as a title that turns into a one-line field when clicked:
//! the appearance editors' item name. The title shows a pencil (the Rename
//! icon of the inventory's menu) and a hover pill; a click opens the field
//! with the whole name selected. Enter or a click elsewhere closes it and
//! keeps what was typed, Escape closes it and puts back the text it opened
//! on. What the text means (a draft, a rename sent on Save) is the caller's.

use super::{TextPolicy, restricted_text_field};
use crate::theme::Palette;
use egui::{RichText, Sense, Vec2};

/// The pencil beside an editable title.
const PENCIL: f32 = 14.0;
/// The hover pill's room around the title and the pencil.
const PILL: Vec2 = Vec2::new(6.0, 2.0);

/// The open field of an [`editable_title`], kept by its caller with the
/// text it edits.
#[derive(Clone, Debug, Default)]
pub struct TitleEdit {
    /// The text when the field opened, which Escape puts back; `None` while
    /// the title shows.
    before: Option<String>,
    /// Take the keyboard and select the whole text at the next pass.
    focus: bool,
}

impl TitleEdit {
    pub fn editing(&self) -> bool {
        self.before.is_some()
    }

    /// The text the open field started from.
    pub fn opened_on(&self) -> Option<&str> {
        self.before.as_deref()
    }

    /// Opens the field on `text`, all of it selected (a click on the title).
    pub fn begin(&mut self, text: &str) {
        self.before = Some(text.to_owned());
        self.focus = true;
    }

    /// Closes the field, keeping what it holds.
    pub fn end(&mut self) {
        *self = Self::default();
    }
}

fn title_text(p: &Palette, text: &str, size: f32) -> RichText {
    RichText::new(text).strong().size(size).color(p.ink)
}

/// The room [`editable_title`] takes on one row for `text`: the title, and
/// its pencil when it can be edited. The field takes the same room, so a row
/// laid out with it does not move when the field opens.
pub fn editable_title_width(ui: &egui::Ui, p: &Palette, text: &str, size: f32, editable: bool) -> f32 {
    let name = egui::WidgetText::from(title_text(p, text, size))
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
        .size()
        .x;
    if editable {
        name + ui.spacing().item_spacing.x + PENCIL
    } else {
        name
    }
}

/// `text` as a title of `size` points, which a click turns into a field when
/// `editable` (with `edit` keeping the field open between passes). The field
/// takes `policy`'s characters and at most `max_bytes` bytes. A title that
/// cannot be edited is a plain label: no pencil, no pill, no click. `id` is
/// the field's, which the caller keeps the same however it lays the title out.
pub fn editable_title(
    ui: &mut egui::Ui,
    p: &Palette,
    edit: &mut TitleEdit,
    text: &mut String,
    size: f32,
    editable: bool,
    policy: TextPolicy,
    max_bytes: usize,
    id: egui::Id,
) -> egui::Response {
    if !editable {
        // a field left open when the right went away keeps what it holds
        edit.end();
        return ui.add(egui::Label::new(title_text(p, text, size)).truncate());
    }
    if let Some(before) = edit.before.clone() {
        // Read the keys before the field: egui's TextEdit gives the focus up
        // on Escape, which must not count as a kept edit.
        let focused = ui.memory(|m| m.has_focus(id));
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        // one byte a character for the policies' ASCII: the bytes left are
        // the characters the field may still take
        let limit = text.chars().count() + max_bytes.saturating_sub(text.len());
        let response = restricted_text_field(ui, true, text, policy, |buffer, ui| {
            egui::TextEdit::singleline(buffer)
                .id(id)
                .char_limit(limit)
                .font(egui::FontId::proportional(size))
                .desired_width(ui.available_width())
        });
        if std::mem::take(&mut edit.focus) {
            response.request_focus();
            select_all(ui, id, text);
        } else if response.gained_focus() {
            select_all(ui, id, text);
        }
        let click_outside = ui.input(|i| {
            i.pointer.button_pressed(egui::PointerButton::Primary)
                && i.pointer.interact_pos().is_some_and(|pos| !response.rect.contains(pos))
        });
        if let Some(keep) = super::floater_title_finish(focused, escape, enter, response.lost_focus() || focused && click_outside) {
            if !keep {
                *text = before;
            }
            edit.end();
        }
        return response;
    }
    // The title, where a label of the same text would be; the pill is laid
    // under it once the hover is known.
    let pill = ui.painter().add(egui::Shape::Noop);
    let spacing = ui.spacing().item_spacing.x;
    let room = (ui.available_width() - spacing - PENCIL).max(0.0);
    let galley = super::elided_galley(ui, title_text(p, text, size), room);
    let elided = galley.elided;
    let name = ui.add(egui::Label::new(galley).selectable(false));
    let (icon, _) = ui.allocate_exact_size(Vec2::splat(PENCIL), Sense::hover());
    let mut response = ui.interact(name.rect.union(icon), id.with("title"), Sense::click());
    let hot = response.hovered();
    if hot {
        ui.painter().set(
            pill,
            egui::epaint::RectShape::filled(
                response.rect.expand2(PILL),
                ui.visuals().window_corner_radius,
                ui.visuals().widgets.hovered.weak_bg_fill,
            ),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if let Some(texture) = crate::ui::icons::global("pencil-filled") {
        ui.painter().image(
            texture.id(),
            icon,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            if hot { p.ink } else { p.muted },
        );
    }
    if elided {
        response = response.on_hover_text(text.as_str());
    }
    if response.clicked() {
        edit.begin(text);
        ui.ctx().request_repaint();
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text.as_str()));
    response
}

/// The whole text of the field `id` selected, for what is typed next to
/// replace it.
fn select_all(ui: &egui::Ui, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(text.chars().count()),
    )));
    state.store(ui.ctx(), id);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Harness {
        ctx: egui::Context,
        p: Palette,
        edit: TitleEdit,
        text: String,
        editable: bool,
        title: egui::Rect,
        time: f64,
    }

    impl Harness {
        fn new(text: &str, editable: bool) -> Self {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let mut h = Self {
                ctx,
                p: theme.palette(),
                edit: TitleEdit::default(),
                text: text.to_owned(),
                editable,
                title: egui::Rect::NOTHING,
                time: 0.0,
            };
            for _ in 0..2 {
                h.frame(Vec::new());
            }
            h
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::Response {
            self.time += 0.1;
            let mut shown = None;
            let output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 300.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        shown = Some(editable_title(
                            ui,
                            &self.p,
                            &mut self.edit,
                            &mut self.text,
                            16.0,
                            self.editable,
                            TextPolicy::PrintableNoPipe,
                            63,
                            egui::Id::unique("title"),
                        ));
                    });
                    // somewhere else to click
                    ui.add_space(120.0);
                    ui.label("elsewhere");
                },
            );
            let _ = crate::ui::login::test_output(output);
            let shown = shown.expect("title shown");
            if !self.edit.editing() {
                self.title = shown.rect;
            }
            shown
        }

        fn click(&mut self, pos: egui::Pos2) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            self.frame(Vec::new());
        }

        fn key(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                }]);
            }
            self.frame(Vec::new());
        }

        fn type_text(&mut self, text: &str) {
            self.frame(vec![egui::Event::Text(text.into())]);
        }
    }

    #[test]
    fn a_click_opens_the_field_with_the_whole_name_selected() {
        let mut h = Harness::new("Old name", true);
        assert!(!h.edit.editing());
        let title = h.title;
        h.click(title.center());
        assert!(h.edit.editing(), "the click opened the field");
        h.type_text("New name");
        assert_eq!(h.text, "New name", "typing replaced the whole name");
    }

    #[test]
    fn enter_keeps_the_name_and_shows_the_title_again() {
        let mut h = Harness::new("Old name", true);
        let title = h.title;
        h.click(title.center());
        h.type_text("Kept");
        h.key(egui::Key::Enter);
        assert!(!h.edit.editing());
        assert_eq!(h.text, "Kept");
    }

    #[test]
    fn a_click_elsewhere_keeps_the_name() {
        let mut h = Harness::new("Old name", true);
        let title = h.title;
        h.click(title.center());
        h.type_text("Kept");
        h.click(egui::pos2(300.0, 250.0));
        assert!(!h.edit.editing());
        assert_eq!(h.text, "Kept");
    }

    #[test]
    fn escape_puts_back_the_text_the_field_opened_on() {
        let mut h = Harness::new("Old name", true);
        let title = h.title;
        h.click(title.center());
        h.type_text("First");
        h.key(egui::Key::Enter);
        assert_eq!(h.text, "First");
        // a second edit gives up: back to the first edit's name, not the
        // name the title started with
        let title = h.title;
        h.click(title.center());
        h.type_text("Second");
        assert_eq!(h.text, "Second");
        h.key(egui::Key::Escape);
        assert!(!h.edit.editing());
        assert_eq!(h.text, "First");
    }

    #[test]
    fn the_field_keeps_the_policy_and_the_byte_limit() {
        let mut h = Harness::new("Name", true);
        let title = h.title;
        h.click(title.center());
        h.type_text("A|B");
        assert_eq!(h.text, "Name", "a refused character is not typed");
        h.type_text(&"x".repeat(70));
        assert_eq!(h.text, "x".repeat(63));
    }

    #[test]
    fn a_title_that_cannot_be_edited_takes_no_click_and_has_no_pencil() {
        let mut h = Harness::new("Read only", false);
        let plain = h.title.width();
        let title = h.title;
        h.click(title.center());
        assert!(!h.edit.editing());
        assert_eq!(h.text, "Read only");
        let editable = Harness::new("Read only", true).title.width();
        assert!(editable > plain + PENCIL - 0.5, "{editable} vs {plain}");
        let ui_width = |editable| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let p = crate::theme::Theme::default().palette();
            let mut width = 0.0;
            let _ = crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                width = editable_title_width(ui, &p, "Read only", 16.0, editable);
            }));
            width
        };
        assert!((ui_width(false) - plain).abs() < 0.5, "{} vs {plain}", ui_width(false));
        assert!((ui_width(true) - editable).abs() < 0.5, "{} vs {editable}", ui_width(true));
    }

    #[test]
    fn losing_the_right_closes_the_field_and_keeps_its_text() {
        let mut h = Harness::new("Old name", true);
        let title = h.title;
        h.click(title.center());
        h.type_text("Typed");
        h.editable = false;
        h.frame(Vec::new());
        assert!(!h.edit.editing());
        assert_eq!(h.text, "Typed");
    }
}

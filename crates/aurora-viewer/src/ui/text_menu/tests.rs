// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/lllineeditor.cpp, llui/lllineeditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use egui::RawInput;
use egui::text::CCursor;

#[test]
fn entries_follow_firestorm_rules() {
    let field = |editable, password, selection| Field {
        editable,
        password,
        selection,
    };
    let all = |f: Field, clipboard: bool| ENTRIES.map(|(entry, _)| enabled(entry, f, clipboard));
    // Cut, Copy, Paste, Delete, Select All
    assert_eq!(all(field(true, false, true), true), [true, true, true, true, true]);
    assert_eq!(all(field(true, false, false), true), [false, false, true, true, true]);
    assert_eq!(all(field(true, false, true), false), [true, true, false, true, true]);
    // a password is never copied out (LLLineEditor::mDrawAsterixes)
    assert_eq!(all(field(true, true, true), true), [false, false, true, true, true]);
    // read-only: only copying and selecting
    assert_eq!(all(field(false, false, true), true), [false, true, false, false, true]);
    assert_eq!(all(field(false, false, false), true), [false, false, false, false, true]);
}

#[test]
fn a_right_click_inside_the_selection_keeps_it() {
    let selection = CCursorRange::two(CCursor::new(2), CCursor::new(8));
    let kept = after_right_press(selection, CCursorRange::one(CCursor::new(5)));
    assert_eq!(kept.as_sorted_char_range(), selection.as_sorted_char_range());
    assert_eq!(kept.primary.index, CCursor::new(8).index, "cursor at the selection's end");
    // outside it: the cursor where the click put it, nothing selected
    let moved = CCursorRange::one(CCursor::new(10));
    assert_eq!(after_right_press(selection, moved), moved);
    // nothing was selected
    let none = CCursorRange::one(CCursor::new(3));
    assert_eq!(after_right_press(none, moved), moved);
}

const FIELD: &str = "text_menu_test_field";

enum Kind {
    Editable,
    Password,
    ReadOnly,
    /// The field has a right-click menu of its own.
    OwnMenu,
    /// Spell checked (`ui::spelling::field`).
    Spelled,
}

struct Bench {
    ctx: Context,
    menu: TextMenu,
    text: String,
    kind: Kind,
    clipboard: Option<String>,
    copied: Vec<String>,
}

impl Bench {
    fn new(text: &str, kind: Kind) -> Self {
        let ctx = Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut bench = Bench {
            ctx,
            menu: TextMenu::default(),
            text: text.into(),
            kind,
            clipboard: None,
            copied: Vec::new(),
        };
        // laid out once, then focused like a click would
        bench.frame(Vec::new());
        bench.ctx.memory_mut(|m| m.request_focus(Id::unique(FIELD)));
        bench.frame(Vec::new());
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        let mut raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 400.0))),
            events,
            ..Default::default()
        };
        let clipboard = self.clipboard.clone();
        let Bench { ctx, menu, text, kind, .. } = self;
        menu.prepare_clipboard(|| clipboard.clone());
        menu.before(ctx, &mut raw.events, None);
        let p = crate::theme::Theme::default().palette();
        let mut output = ctx.run_ui(raw, |ui| {
            let id = Id::unique(FIELD);
            match kind {
                Kind::Editable => {
                    ui.add(egui::TextEdit::singleline(text).id(id));
                }
                Kind::Password => {
                    ui.add(egui::TextEdit::singleline(text).id(id).password(true));
                }
                Kind::ReadOnly => {
                    ui.add(egui::TextEdit::singleline(&mut text.as_str()).id(id));
                }
                Kind::Spelled => {
                    let mut out = egui::TextEdit::singleline(text).id(id).show(ui);
                    crate::ui::spelling::field(ui, &p, &mut out, text, false);
                }
                Kind::OwnMenu => {
                    let response = ui.add(egui::TextEdit::singleline(text).id(id));
                    crate::ui::menu::context_menu(&response, &p, |ui| {
                        ui.label("own");
                    });
                }
            }
            menu.after(ui.ctx(), &p);
        });
        for command in output.platform_output.commands.drain(..) {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text);
            }
        }
        output.textures_delta.clear();
    }

    fn center(&self) -> Pos2 {
        self.ctx.read_response(Id::unique(FIELD)).expect("field laid out").rect.center()
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        let event = |pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos), event(true)]);
        self.frame(vec![event(false)]);
    }

    fn select_all(&mut self) {
        self.frame(vec![key(Key::A, Modifiers::COMMAND)]);
    }

    fn selection(&self) -> std::ops::Range<usize> {
        let range = TextEditState::load(&self.ctx, Id::unique(FIELD))
            .and_then(|s| s.cursor.char_range())
            .expect("cursor")
            .as_sorted_char_range();
        range.start.0..range.end.0
    }

    fn opened(&self) -> Option<Field> {
        self.menu.open.as_ref().map(|open| open.can)
    }
}

#[test]
fn a_right_click_on_a_field_opens_the_menu_and_keeps_the_selection() {
    let mut b = Bench::new("hello world", Kind::Editable);
    b.select_all();
    assert_eq!(b.selection(), 0..11);
    b.click(b.center(), PointerButton::Secondary);
    assert_eq!(
        b.opened(),
        Some(Field {
            editable: true,
            password: false,
            selection: true,
        })
    );
    assert_eq!(b.selection(), 0..11, "the right click kept the selection");
    // the popup is an egui area: drawn from its second frame
    b.frame(Vec::new());
    let open = b.menu.open.as_ref().expect("still open");
    let layer = egui::LayerId::new(
        egui::Order::Foreground,
        Id::unique("text_field_menu").with((egui::ViewportId::ROOT, open.serial)),
    );
    assert!(b.ctx.memory(|m| m.areas().is_visible(&layer)));
    // a click outside closes it
    b.click(Pos2::new(480.0, 380.0), PointerButton::Primary);
    assert!(b.menu.open.is_none());
}

#[test]
fn chosen_entries_run_in_the_field() {
    let mut b = Bench::new("hello world", Kind::Editable);
    b.select_all();
    b.click(b.center(), PointerButton::Secondary);
    b.frame(Vec::new());
    // click the first row, Cut: the menu takes the focus, the field gets it back
    let open = b.menu.open.as_ref().expect("open");
    let rect = b
        .ctx
        .memory(|m| m.area_rect(Id::unique("text_field_menu").with((egui::ViewportId::ROOT, open.serial))))
        .expect("menu laid out");
    let first = Pos2::new(rect.center().x, rect.top() + rect.height() / 10.0);
    b.click(first, PointerButton::Primary);
    b.frame(Vec::new());
    assert_eq!(b.text, "");
    assert_eq!(b.copied, ["hello world"]);
    // Paste plays the clipboard's text at the cursor
    b.clipboard = Some("pasted".into());
    b.menu.pending = Some((Id::unique(FIELD), Pending::Entry(Entry::Paste)));
    b.menu.before(&b.ctx, &mut Vec::new(), None); // an extra pass before the clipboard is prepared
    b.frame(Vec::new());
    assert_eq!(b.text, "pasted");
    // Select All then Delete
    b.menu.pending = Some((Id::unique(FIELD), Pending::Entry(Entry::SelectAll)));
    b.frame(Vec::new());
    assert_eq!(b.selection(), 0..6);
    b.menu.pending = Some((Id::unique(FIELD), Pending::Entry(Entry::Delete)));
    b.frame(Vec::new());
    assert_eq!(b.text, "");
}

#[test]
fn a_paste_chosen_from_another_menu_refocuses_the_field_and_reads_the_clipboard_next_frame() {
    // #5040: the script editor's menus and toolbar choose Paste while the
    // field has lost the keyboard to the click
    let mut b = Bench::new("hello ", Kind::Editable);
    b.click(Pos2::new(480.0, 380.0), PointerButton::Primary);
    assert!(!b.ctx.memory(|m| m.has_focus(Id::unique(FIELD))));
    b.clipboard = Some("world".into());
    b.menu.paste_into(&b.ctx, Id::unique(FIELD));
    b.frame(Vec::new());
    assert!(b.text.ends_with("world"), "pasted: {:?}", b.text);
    assert!(b.menu.pending.is_none());
    // nothing pasted again on the next frame
    b.frame(Vec::new());
    assert_eq!(b.text.matches("world").count(), 1);
}

#[test]
fn passwords_and_read_only_fields_are_recognised() {
    let mut b = Bench::new("secret", Kind::Password);
    b.select_all();
    b.click(b.center(), PointerButton::Secondary);
    assert_eq!(
        b.opened(),
        Some(Field {
            editable: true,
            password: true,
            selection: true,
        })
    );
    // even run, Copy leaves a password out of the clipboard
    b.menu.pending = Some((Id::unique(FIELD), Pending::Entry(Entry::Copy)));
    b.frame(Vec::new());
    assert!(b.copied.is_empty());

    let mut b = Bench::new("read only", Kind::ReadOnly);
    b.select_all();
    b.click(b.center(), PointerButton::Secondary);
    assert_eq!(
        b.opened(),
        Some(Field {
            editable: false,
            password: false,
            selection: true,
        })
    );
}

#[test]
fn a_field_with_its_own_menu_keeps_it() {
    let mut b = Bench::new("script", Kind::OwnMenu);
    b.click(b.center(), PointerButton::Secondary);
    assert!(b.menu.open.is_none());
}

#[test]
fn a_right_click_elsewhere_opens_nothing() {
    let mut b = Bench::new("hello", Kind::Editable);
    b.click(Pos2::new(480.0, 380.0), PointerButton::Secondary);
    assert!(b.menu.open.is_none());
}

#[test]
fn a_misspelled_word_gets_its_suggestions() {
    crate::spelling::tests::ready();
    let mut b = Bench::new("Hello wrold", Kind::Spelled);
    let field = Id::unique(FIELD);
    let marked = crate::ui::spelling::marked(&b.ctx, field).expect("checked");
    assert_eq!(marked.as_slice(), [(6..11, "wrold".to_owned())]);
    // the click right of the text puts the cursor after the word: still it
    b.click(b.center(), PointerButton::Secondary);
    let spell = b.menu.open.as_ref().and_then(|open| open.spell.clone()).expect("on the word");
    assert_eq!(spell.word, "wrold");
    let started = std::time::Instant::now();
    let suggestions = loop {
        if let Some(found) = crate::spelling::suggestions("wrold") {
            break found;
        }
        assert!(started.elapsed().as_secs() < 30, "suggestions arrive");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(suggestions.contains(&"world".to_owned()));
    // the menu is drawn with them, then the suggestion replaces the word
    b.frame(Vec::new());
    b.menu.pending = Some((field, Pending::Replace(spell, "world".into())));
    b.frame(Vec::new());
    assert_eq!(b.text, "Hello world");
    b.frame(Vec::new());
    assert!(crate::ui::spelling::marked(&b.ctx, field).expect("checked").is_empty());
}

#[test]
fn a_suggestion_waits_for_its_word() {
    crate::spelling::tests::ready();
    let mut b = Bench::new("Hello wrold", Kind::Spelled);
    let field = Id::unique(FIELD);
    b.click(b.center(), PointerButton::Secondary);
    let spell = b.menu.open.as_ref().and_then(|open| open.spell.clone()).expect("on the word");
    // the text changed meanwhile: nothing is pasted over another word
    b.text = "Bye".into();
    b.frame(Vec::new());
    b.menu.pending = Some((field, Pending::Replace(spell, "world".into())));
    b.frame(Vec::new());
    assert_eq!(b.text, "Bye");
}

#[test]
fn a_field_without_spelling_has_no_suggestions() {
    crate::spelling::tests::ready();
    let mut b = Bench::new("Hello wrold", Kind::Editable);
    b.click(b.center(), PointerButton::Secondary);
    assert!(b.menu.open.as_ref().expect("opened").spell.is_none());
}

#[test]
fn a_detached_field_applies_its_spelling_suggestion() {
    crate::spelling::tests::ready();
    let ctx = Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let palette = theme.palette();
    let mut menu = TextMenu::default();
    let mut text = String::from("Hello wrold");
    let focused = std::cell::Cell::new(true);
    let mut frame = |events: Vec<Event>| {
        let mut input = RawInput {
            viewport_id: egui::ViewportId::from_hash_of("detached chat"),
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 400.0))),
            focused: focused.get(),
            events,
            ..Default::default()
        };
        input.viewports.entry(input.viewport_id).or_default();
        let mut word = Pos2::ZERO;
        let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            menu.outside(ui, &palette, |ui| {
                let mut out = egui::TextEdit::singleline(&mut text).id(Id::unique(FIELD)).show(ui);
                word = out.galley_pos + out.galley.pos_from_cursor(CCursor::new(8)).center().to_vec2();
                crate::ui::spelling::field(ui, &palette, &mut out, &mut text, false);
            });
        }));
        let suggestion = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(label) if label.galley.job.text == "world" => Some(label.visual_bounding_rect().center()),
            _ => None,
        });
        (word, suggestion)
    };
    let press = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let (word, _) = frame(vec![]);
    frame(vec![Event::PointerMoved(word), press(word, PointerButton::Primary, true)]);
    frame(vec![press(word, PointerButton::Primary, false)]);
    frame(vec![Event::PointerMoved(word), press(word, PointerButton::Secondary, true)]);
    frame(vec![press(word, PointerButton::Secondary, false)]);
    let started = std::time::Instant::now();
    let suggestion = loop {
        if let (_, Some(pos)) = frame(vec![]) {
            break pos;
        }
        assert!(started.elapsed().as_secs() < 30, "the detached menu offers world");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    frame(vec![
        Event::PointerMoved(suggestion),
        press(suggestion, PointerButton::Primary, true),
    ]);
    frame(vec![press(suggestion, PointerButton::Primary, false)]);
    focused.set(false);
    frame(vec![]);
    assert_eq!(text, "Hello world");
}

/// The chat bar's field has the menu too when the bars have a scale of their
/// own, where the field is shown.
#[test]
fn a_field_of_the_bars_opens_its_menu_at_every_bar_scale() {
    use crate::ui::bar_scale;
    for ratio in [0.8, 1.0, 1.01, 1.25] {
        for island in [false, true] {
            let ctx = Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            bar_scale::set_ratio(&ctx, ratio);
            let p = crate::theme::Theme::default().palette();
            let mut menu = TextMenu::default();
            let mut text = "hello world".to_owned();
            let id = Id::unique(FIELD);
            let mut frame = |menu: &mut TextMenu, events: Vec<Event>| {
                let mut raw = RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 900.0))),
                    events,
                    ..Default::default()
                };
                menu.prepare_clipboard(|| None);
                menu.before(&ctx, &mut raw.events, None);
                let _ = crate::ui::login::test_output(ctx.run_ui(raw, |ui| {
                    let mut field = |ui: &mut egui::Ui| {
                        ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(80.0));
                    };
                    if island {
                        bar_scale::scope(ui.ctx(), || {
                            egui::Area::new(Id::unique("test_island"))
                                .order(egui::Order::Middle)
                                .fixed_pos(Pos2::new(600.0, 500.0))
                                .show(ui.ctx(), |ui| field(ui));
                        });
                    } else {
                        bar_scale::show(ui, Id::unique("test_bars"), |ui| {
                            egui::Panel::bottom("test_bottom").exact_size(30.0).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(600.0);
                                    field(ui);
                                });
                            });
                        });
                    }
                    bar_scale::end_frame(ui.ctx());
                    menu.after(ui.ctx(), &p);
                }));
            };
            for _ in 0..3 {
                frame(&mut menu, Vec::new());
            }
            ctx.memory_mut(|m| m.request_focus(id));
            frame(&mut menu, Vec::new());
            let shown = ctx.read_response(id).expect("the field");
            let pos = bar_scale::layer_rect_on_screen(&ctx, shown.layer_id, shown.rect).center();
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(&mut menu, vec![Event::PointerMoved(pos), button(true)]);
            frame(&mut menu, vec![button(false)]);
            assert!(menu.open.is_some(), "at {ratio}, in an island: {island}");
        }
    }
}

#[test]
fn keyboard_navigates_text_menu_and_escape_restores_field_focus() {
    let mut bench = Bench::new("hello world", Kind::Editable);
    bench.clipboard = Some("replaced".into());
    bench.select_all();
    let pos = bench.center();
    bench.click(pos, PointerButton::Secondary);
    assert!(bench.menu.is_open());
    // While no navigation key is pressed, the field keeps focus and its visual selection.
    assert_eq!(bench.ctx.memory(|m| m.focused()), Some(Id::unique(FIELD)));
    assert_eq!(bench.selection(), 0..11);

    // First ArrowDown releases field focus and enters the menu without moving the field cursor.
    bench.frame(Vec::new());
    bench.frame(vec![key(Key::ArrowDown, Modifiers::NONE)]);
    bench.frame(Vec::new());
    assert_ne!(bench.ctx.memory(|m| m.focused()), Some(Id::unique(FIELD)));
    assert_eq!(bench.text, "hello world", "arrows navigate menu without editing field");

    // Escape dismisses the menu and restores both focus and selection to the text field.
    bench.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!bench.menu.is_open());
    assert_eq!(bench.ctx.memory(|m| m.focused()), Some(Id::unique(FIELD)));
    bench.frame(Vec::new());
    assert_eq!(bench.selection(), 0..11);

    // Reopen (offset > MAX_CLICK_DIST so t=0 is not treated as a word double-click),
    // step down Cut -> Copy -> Paste, and press Enter to paste over the kept selection.
    bench.click(pos + egui::vec2(12.0, 0.0), PointerButton::Secondary);
    assert!(bench.menu.is_open());
    bench.frame(Vec::new());
    for _ in 0..3 {
        bench.frame(vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    bench.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!bench.menu.is_open());
    bench.frame(Vec::new());
    assert_eq!(bench.text, "replaced");
}

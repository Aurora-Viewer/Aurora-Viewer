//! The block notes' dialog (#6782, an Aurora addition: no reference viewer
//! has block notes): "Why did you block …?" right after a block made while
//! the `block_notes` setting is on, with Save and Skip; and the same
//! editor for "Edit note…" in People › Blocked. A reason is picked from a
//! short list (Other… for one of your own), with an optional text. The
//! note stays with the account's settings (`world::block_notes`).

use crate::theme::Palette;
use crate::ui::widgets;
use crate::world::block_notes::{self, Key, Note, Reason};
use egui::{RichText, Vec2};

pub struct Dialog {
    pub key: Key,
    /// The entry's name as shown (RLVa's anonymous name under `@shownames`).
    name: String,
    /// An object's entry: its own list of reasons.
    object: bool,
    reason: Option<Reason>,
    text: String,
    /// The reason and the text it opened on: only what differs is saved.
    shown: (Option<Reason>, String),
    /// Opened by a block (the question) rather than "Edit note…".
    asked: bool,
    focus: bool,
}

pub enum Outcome {
    /// The reason and the text, each None when left as it was shown (an
    /// entry's reason changes, it is never taken out).
    Save(Key, Option<Reason>, Option<String>),
    Close,
}

impl Dialog {
    /// The question after a block. An entry that has a note already opens
    /// on it, so a new reason keeps the text typed before and the other way
    /// round.
    pub fn ask(prompt: block_notes::Prompt, note: Option<&Note>) -> Self {
        Dialog {
            asked: true,
            ..Self::edit(prompt.key, prompt.name, prompt.object, note)
        }
    }

    /// "Edit note…" on an entry.
    pub fn edit(key: Key, name: String, object: bool, note: Option<&Note>) -> Self {
        let (reason, text) = note.map(|n| (n.reason, n.text.clone())).unwrap_or_default();
        Dialog {
            key,
            name,
            object,
            reason,
            text: text.clone(),
            shown: (reason, text),
            asked: false,
            focus: true,
        }
    }

    /// What Save hands on. The question answered with nothing is a skip:
    /// the note the entry may have already stays as it is.
    fn answer(&self) -> Outcome {
        let text = block_notes::clean(&self.text);
        if self.asked && self.reason.is_none() && text.is_empty() {
            return Outcome::Close;
        }
        let (reason, shown) = &self.shown;
        Outcome::Save(
            self.key.clone(),
            self.reason.filter(|r| Some(*r) != *reason),
            (text != *shown).then_some(text),
        )
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette) -> Option<Outcome> {
        let mut outcome = None;
        let width = (ctx.content_rect().width() - 80.0).clamp(260.0, 380.0);
        let response = widgets::Modal::new(egui::Id::unique("block_note_dialog")).show(ctx, |ui| {
            ui.set_width(width);
            let title = if self.asked {
                aurora_i18n::tr!("ui-block-note-why", name = self.name.clone())
            } else {
                aurora_i18n::tr!("ui-block-note-edit-title", name = self.name.clone())
            };
            ui.label(RichText::new(title).size(17.0).color(p.ink));
            ui.add_space(4.0);
            ui.label(RichText::new(aurora_i18n::tr!("ui-block-note-not-sent")).size(11.5).color(p.muted));
            ui.add_space(8.0);
            let chosen = self.reason.map_or(aurora_i18n::tr!("ui-block-note-reason"), reason_label);
            let mut picked_other = false;
            egui::ComboBox::from_id_salt("block_note_reason")
                .width(ui.available_width())
                .selected_text(chosen)
                .show_ui(ui, |ui| {
                    for r in Reason::choices(self.object) {
                        if ui.selectable_label(self.reason == Some(r), reason_label(r)).clicked() {
                            self.reason = Some(r);
                            picked_other = r == Reason::Other;
                        }
                    }
                });
            ui.add_space(6.0);
            // Other…: the text says why; any other reason: it adds details
            let hint = match self.reason {
                Some(r) if r != Reason::Other => aurora_i18n::tr!("ui-block-note-details-hint"),
                _ => aurora_i18n::tr!("ui-block-note-hint"),
            };
            let r = ui.add(
                egui::TextEdit::multiline(&mut self.text)
                    .char_limit(block_notes::NOTE_MAX)
                    // only Shift+Enter is a new line: a plain Enter saves the
                    // text as it is (egui's default would first put a line
                    // break at the cursor, over the selection)
                    .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
                    .desired_rows(3)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
            self.focus |= picked_other;
            if self.focus {
                r.request_focus();
                self.focus = false;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                use widgets::{ActionKind, action_button};
                let size = Vec2::new(0.0, 26.0);
                // Enter saves (Shift+Enter is a new line in the note)
                let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                if action_button(ui, p, "check", aurora_i18n::tr!("common-save"), ActionKind::Primary, size).clicked() || enter {
                    outcome = Some(self.answer());
                }
                let close = if self.asked {
                    aurora_i18n::tr!("ui-block-note-skip")
                } else {
                    aurora_i18n::tr!("common-cancel")
                };
                if action_button(ui, p, "x", close, ActionKind::Flat, size).clicked() {
                    outcome = Some(Outcome::Close);
                }
            });
        });
        if outcome.is_none() && response.should_close() {
            outcome = Some(Outcome::Close);
        }
        outcome
    }
}

/// An entry's date in People › Blocked ("12 Dec 2026"), in local time.
/// The tab says what it is; an entry Aurora found already blocked says so
/// in its tooltip (`tooltip`).
pub fn date_line(note: &Note) -> String {
    use chrono::{Offset, TimeZone};
    let offset = chrono::Local
        .timestamp_opt(note.date, 0)
        .single()
        .map_or(0, |t| i64::from(t.offset().fix().local_minus_utc()));
    let (y, m, d, ..) = crate::ui::land::parts_at(note.date, offset);
    aurora_i18n::tr!(
        "ui-block-note-date",
        day = d.to_string(),
        month = crate::ui::land::months()[m - 1],
        year = y.to_string()
    )
}

/// A reason as the interface says it.
pub fn reason_label(r: Reason) -> &'static str {
    match r {
        Reason::Spam => aurora_i18n::tr!("ui-block-note-reason-spam"),
        Reason::Harassment => aurora_i18n::tr!("ui-block-note-reason-harassment"),
        Reason::Griefing => aurora_i18n::tr!("ui-block-note-reason-griefing"),
        Reason::Scam => aurora_i18n::tr!("ui-block-note-reason-scam"),
        Reason::Noisy => aurora_i18n::tr!("ui-block-note-reason-noisy"),
        Reason::Personal => aurora_i18n::tr!("ui-block-note-reason-personal"),
        // a row shows "Other" without the menu's ellipsis
        Reason::Other => aurora_i18n::tr!("ui-block-note-reason-other").trim_end_matches('…'),
    }
}

/// The note as a row shows it, on one line: "Spam or advertising: store
/// links", the reason alone, or the text alone (for Other…).
pub fn summary(note: &Note) -> String {
    note_text(note, one_line(&note.text))
}

/// A row's tooltip: "First seen by Aurora …" for an entry blocked before
/// (its date is not the block's), then the whole note; none when there is
/// neither.
pub fn tooltip(note: &Note) -> Option<String> {
    let mut lines = Vec::new();
    if note.first_seen {
        lines.push(aurora_i18n::tr!("ui-block-note-first-seen", date = date_line(note)));
    }
    let text = note_text(note, note.text.clone());
    if !text.is_empty() {
        lines.push(text);
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn note_text(note: &Note, text: String) -> String {
    match note.reason {
        None => text,
        Some(Reason::Other) if !text.is_empty() => text,
        Some(r) if text.is_empty() => reason_label(r).to_owned(),
        Some(r) => format!("{}: {text}", reason_label(r)),
    }
}

/// The note on one line, for a row.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(3.0, 5.0)),
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| position(s, label)),
            _ => None,
        }
    }

    #[test]
    fn choosing_a_reason_keeps_what_is_typed() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut dialog = Dialog::ask(
            block_notes::Prompt {
                key: Key::Id(uuid::Uuid::from_u128(7)),
                name: "Jane Doe".into(),
                object: false,
            },
            None,
        );
        let draw = |events, dialog: &mut Dialog| {
            let mut outcome = None;
            let output = crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| outcome = dialog.show(ui.ctx(), &p),
            ));
            (outcome, output)
        };
        let click = |label: &str, dialog: &mut Dialog| {
            draw(vec![], dialog);
            let (_, output) = draw(vec![], dialog);
            let pos = output
                .shapes
                .iter()
                .rev()
                .find_map(|s| position(&s.shape, label))
                .unwrap_or_else(|| panic!("{label} is drawn"));
            for pressed in [true, false] {
                let (outcome, _) = draw(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    dialog,
                );
                assert!(outcome.is_none(), "a click on {label} keeps the dialog open");
            }
        };
        draw(vec![], &mut dialog);
        draw(vec![egui::Event::Text("store links".into())], &mut dialog);
        assert_eq!(dialog.text, "store links");
        click(aurora_i18n::tr!("ui-block-note-reason"), &mut dialog);
        click(reason_label(Reason::Spam), &mut dialog);
        assert_eq!(dialog.reason, Some(Reason::Spam));
        assert_eq!(dialog.text, "store links");
    }

    #[test]
    fn the_question_opens_on_the_note_already_there() {
        let prompt = || block_notes::Prompt {
            key: Key::Id(uuid::Uuid::from_u128(7)),
            name: "Jane Doe".into(),
            object: false,
        };
        let note = Note {
            date: 0,
            first_seen: false,
            reason: Some(Reason::Spam),
            text: "store links".into(),
        };
        let asked = Dialog::ask(prompt(), Some(&note));
        assert_eq!((asked.reason, asked.text.as_str()), (Some(Reason::Spam), "store links"));
        let fresh = Dialog::ask(prompt(), None);
        assert_eq!((fresh.reason, fresh.text.as_str()), (None, ""));
        assert!(matches!(fresh.answer(), Outcome::Close), "nothing said");
    }

    /// Save hands on only what was changed: the rest may have changed
    /// under the dialog (the account's file, read while it was open).
    #[test]
    fn save_hands_on_only_what_was_changed() {
        let key = Key::Id(uuid::Uuid::from_u128(7));
        let note = Note {
            date: 0,
            first_seen: false,
            reason: Some(Reason::Spam),
            text: "store links".into(),
        };
        let saved = |dialog: &Dialog| match dialog.answer() {
            Outcome::Save(_, reason, text) => (reason, text),
            Outcome::Close => panic!("saved"),
        };
        let mut dialog = Dialog::edit(key.clone(), "Jane Doe".into(), false, Some(&note));
        assert_eq!(saved(&dialog), (None, None));
        dialog.reason = Some(Reason::Scam);
        assert_eq!(saved(&dialog), (Some(Reason::Scam), None));
        dialog.text.clear();
        assert_eq!(saved(&dialog), (Some(Reason::Scam), Some(String::new())));
        let mut early = Dialog::edit(key, "Jane Doe".into(), false, None);
        early.text = " typed ".into();
        assert_eq!(saved(&early), (None, Some("typed".into())));
    }

    #[test]
    fn a_note_shows_on_one_line() {
        assert_eq!(one_line("Spammed\n  links\tin chat "), "Spammed links in chat");
    }

    #[test]
    fn a_row_shows_the_reason_then_the_text() {
        let note = |reason, text: &str| Note {
            date: 0,
            first_seen: false,
            reason,
            text: text.into(),
        };
        let spam = reason_label(Reason::Spam);
        assert_eq!(summary(&note(Some(Reason::Spam), "")), spam);
        assert_eq!(summary(&note(Some(Reason::Spam), "store\nlinks")), format!("{spam}: store links"));
        assert_eq!(
            tooltip(&note(Some(Reason::Spam), "store\nlinks")),
            Some(format!("{spam}: store\nlinks"))
        );
        // Other…: the text is the reason
        assert_eq!(summary(&note(Some(Reason::Other), "my own")), "my own");
        assert!(!summary(&note(Some(Reason::Other), "")).ends_with('…'));
        assert_eq!(summary(&note(None, "old note")), "old note");
        assert_eq!(tooltip(&note(None, "")), None);
    }

    #[test]
    fn the_row_shows_the_date_alone_and_the_tooltip_says_first_seen() {
        let blocked = Note {
            date: 1_765_000_000,
            first_seen: false,
            reason: None,
            text: String::new(),
        };
        let seen = Note {
            first_seen: true,
            ..blocked.clone()
        };
        let (b, s) = (date_line(&blocked), date_line(&seen));
        assert_eq!(b, s, "the same date, no wording around it");
        assert!(b.contains("2025"), "{b}");
        assert_eq!(tooltip(&blocked), None);
        let tip = tooltip(&seen).expect("first seen is said");
        assert!(tip.contains(&b) && tip != b, "{tip}");
    }
}

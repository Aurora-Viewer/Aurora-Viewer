//! The block notes' dialog (#6782, an Aurora addition: no reference viewer
//! has block notes): "Why did you block …?" right after a block made while
//! the `block_notes` setting is on, with Save and Skip; and the same
//! editor for "Edit note…" in People › Blocked. The note stays on this PC
//! (`world::block_notes`).

use crate::theme::Palette;
use crate::ui::widgets;
use crate::world::block_notes::{self, Key, Note};
use egui::{RichText, Vec2};

pub struct Dialog {
    pub key: Key,
    /// The entry's name as shown (RLVa's anonymous name under `@shownames`).
    name: String,
    text: String,
    /// Opened by a block (the question) rather than "Edit note…".
    asked: bool,
    focus: bool,
}

pub enum Outcome {
    Save(Key, String),
    Close,
}

impl Dialog {
    /// The question after a block.
    pub fn ask(prompt: block_notes::Prompt) -> Self {
        Dialog {
            key: prompt.key,
            name: prompt.name,
            text: String::new(),
            asked: true,
            focus: true,
        }
    }

    /// "Edit note…" on an entry.
    pub fn edit(key: Key, name: String, text: String) -> Self {
        Dialog {
            key,
            name,
            text,
            asked: false,
            focus: true,
        }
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
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-block-note-local-only"))
                    .size(11.5)
                    .color(p.muted),
            );
            ui.add_space(8.0);
            let r = ui.add(
                egui::TextEdit::multiline(&mut self.text)
                    .char_limit(block_notes::NOTE_MAX)
                    .desired_rows(3)
                    .hint_text(aurora_i18n::tr!("ui-block-note-hint"))
                    .desired_width(f32::INFINITY),
            );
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
                    outcome = Some(Outcome::Save(self.key.clone(), block_notes::clean(&self.text)));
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

/// An entry's date line in People › Blocked: "Blocked 12 Dec 2026", or
/// "First seen by Aurora 12 Dec 2026" for an entry Aurora found already
/// blocked; in local time.
pub fn date_line(note: &Note) -> String {
    use chrono::{Offset, TimeZone};
    let offset = chrono::Local
        .timestamp_opt(note.date, 0)
        .single()
        .map_or(0, |t| i64::from(t.offset().fix().local_minus_utc()));
    let (y, m, d, ..) = crate::ui::land::parts_at(note.date, offset);
    let date = aurora_i18n::tr!(
        "ui-block-note-date",
        day = d.to_string(),
        month = crate::ui::land::months()[m - 1],
        year = y.to_string()
    );
    if note.first_seen {
        aurora_i18n::tr!("ui-block-note-first-seen", date = date)
    } else {
        aurora_i18n::tr!("ui-block-note-blocked-on", date = date)
    }
}

/// The note on one line, for a row.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_shows_on_one_line() {
        assert_eq!(one_line("Spammed\n  links\tin chat "), "Spammed links in chat");
    }

    #[test]
    fn the_date_line_says_blocked_or_first_seen() {
        let blocked = Note {
            date: 1_765_000_000,
            first_seen: false,
            text: String::new(),
        };
        let seen = Note {
            first_seen: true,
            ..blocked.clone()
        };
        let (b, s) = (date_line(&blocked), date_line(&seen));
        assert_ne!(b, s);
        assert!(b.contains("2025") && s.contains("2025"), "{b} / {s}");
    }
}

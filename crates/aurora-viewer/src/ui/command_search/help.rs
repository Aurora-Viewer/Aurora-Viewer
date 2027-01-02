//! The help of the palette, in place of its list: what it does, words to
//! try, by what they are for, and its keys. The `?` at the end of the field
//! shows it, as does `?` typed alone. A word chosen goes into the field and
//! nothing more: what it brings waits for its own Enter.

use super::kinds::LEAD;
use super::{calc, timer};
use crate::keybinds::{Binding, Input};
use crate::theme::Palette;
use crate::ui::widgets::{self, keycap};
use aurora_i18n::tr;
use egui::{Align2, Color32, FontId, Rect, Sense, pos2, vec2};
use std::sync::Arc;
use std::time::Duration;

const PAD: f32 = 12.0;
const TEXT_SIZE: f32 = 12.0;
/// The least height of a line; 15 of them and what stands above fit the 9
/// rows the list has.
const LINE_H: f32 = 20.0;
/// Room above the first line of a group.
const APART: f32 = 5.0;
/// Between the columns: the group, the word or the keys, what they do.
const GAP: f32 = 14.0;
/// On both sides of a word, on its face.
const AROUND: f32 = 6.0;
const KEYS_H: f32 = 15.0;

/// Whether `typed` asks for the help.
pub(super) fn asked_by(typed: &str) -> bool {
    calc::ascii(typed).trim() == "?"
}

/// What the examples need of the viewer as it is.
#[derive(Clone, Copy, Default)]
pub(super) struct Now<'a> {
    /// A saved place that can be gone to.
    pub place: Option<&'a str>,
    /// A timer runs.
    pub timers: bool,
    /// The inventory has its tab.
    pub tabs: bool,
}

pub(super) enum Typed {
    /// Lit by the arrows, and chosen.
    Try(String),
    /// Only read: it has nothing to bring now.
    Read(String),
}

impl Typed {
    fn text(&self) -> &str {
        match self {
            Typed::Try(text) | Typed::Read(text) => text,
        }
    }
}

/// A word to type and what it is for, in the interface's language.
pub(super) struct Example {
    group: fn() -> &'static str,
    /// `None`: not shown, there is nothing it could find.
    pub typed: fn(&Now<'_>) -> Option<Typed>,
    says: fn() -> String,
}

/// All of them, a group's one after the other. `list_tests/help.rs` types
/// each and says which row it brings.
pub(super) const EXAMPLES: [Example; 11] = [
    Example {
        group: find,
        typed: |_| Some(Typed::Try(tr!("common-draw-distance").to_lowercase())),
        says: || tr!("command-search-help-setting").to_owned(),
    },
    Example {
        group: find,
        typed: |_| Some(Typed::Try(tr!("common-world-map").to_lowercase())),
        says: || tr!("command-search-help-command").to_owned(),
    },
    Example {
        group: find,
        typed: |now| Some(Typed::Try(now.place?.to_owned())),
        says: || tr!("command-search-help-place").to_owned(),
    },
    Example {
        group: find,
        typed: |_| {
            let (letters, name) = (tr!("command-search-help-letters"), tr!("common-draw-distance"));
            Some(Typed::Try(letters_of(name, letters)))
        },
        says: || tr!("command-search-help-letters-hint", name = tr!("common-draw-distance")),
    },
    // (what `:inv hat` brings depends on what one owns: it is only told of)
    Example {
        group: find,
        typed: |now| now.tabs.then(|| Typed::Try(LEAD.to_string())),
        says: || tr!("command-search-help-tabs").to_owned(),
    },
    Example {
        group: calculate,
        typed: |_| Some(Typed::Try("1+1".to_owned())),
        says: || tr!("command-search-help-result").to_owned(),
    },
    Example {
        group: calculate,
        typed: |_| Some(Typed::Try("sqrt(2)*3".to_owned())),
        says: || tr!("command-search-help-functions").to_owned(),
    },
    Example {
        group: timers,
        typed: |_| Some(Typed::Try("t 20s".to_owned())),
        says: || tr!("command-search-help-timer", time = timer::in_words(Duration::from_secs(20))),
    },
    Example {
        group: timers,
        typed: |_| Some(Typed::Try("t 20:20".to_owned())),
        says: || timer::in_words(Duration::from_secs(20 * 60 + 20)),
    },
    Example {
        group: timers,
        typed: |_| Some(Typed::Try(format!("t 5m {}", tr!("command-search-help-timer-name")))),
        says: || {
            tr!(
                "command-search-help-timer-named",
                time = timer::in_words(Duration::from_secs(5 * 60))
            )
        },
    },
    Example {
        group: timers,
        typed: |now| Some(if now.timers { Typed::Try } else { Typed::Read }("t".to_owned())),
        says: || tr!("command-search-help-timers-running").to_owned(),
    },
];

/// `letters`, if `name` has them in this order. A catalog that names the
/// setting but not the letters falls back to the English ones, which would
/// find another row: then the name without its second letter.
fn letters_of(name: &str, letters: &str) -> String {
    let name = name.to_lowercase();
    let mut rest = name.chars();
    if letters.chars().all(|letter| rest.any(|c| c == letter)) {
        return letters.to_owned();
    }
    let second = name.char_indices().nth(1).map(|(n, _)| n);
    name.char_indices().filter(|(n, _)| Some(*n) != second).map(|(_, c)| c).collect()
}

fn find() -> &'static str {
    tr!("command-search-help-find")
}

fn calculate() -> &'static str {
    tr!("command-search-help-calculate")
}

fn timers() -> &'static str {
    tr!("command-search-help-timers")
}

/// The keys and what each does.
fn keys() -> [(&'static [&'static str], bool, &'static str); 4] {
    [
        (&["Enter"], false, tr!("command-search-help-enter")),
        (&["Enter"], true, tr!("command-search-help-shows")),
        (&["ArrowUp", "ArrowDown"], false, tr!("command-search-help-arrows")),
        (&["Escape"], false, tr!("command-search-help-escape")),
    ]
}

/// The second column of a line.
enum Left {
    Word(Arc<egui::Galley>),
    Caps(Vec<keycap::Keycap>),
}

impl Left {
    fn width(&self) -> f32 {
        match self {
            Left::Word(word) => word.size().x + 2.0 * AROUND,
            Left::Caps(caps) => keycap::row_width(caps),
        }
    }

    fn height(&self) -> f32 {
        match self {
            Left::Word(word) => word.size().y,
            Left::Caps(_) => KEYS_H,
        }
    }
}

struct Line {
    group: &'static str,
    left: Left,
    says: String,
    /// The word it puts into the field, and its place in [`EXAMPLES`].
    word: Option<(usize, String)>,
}

/// The help while it is shown.
#[derive(Default)]
pub(super) struct Help {
    /// The lit word, by its place in [`EXAMPLES`]. One that cannot be chosen
    /// any more lights nothing until the arrows or the pointer light another.
    lit: usize,
    /// It is brought into view.
    scroll: bool,
}

impl Help {
    /// The word chosen, by Enter or by a click (true).
    pub(super) fn show(&mut self, ui: &mut egui::Ui, p: &Palette, now: &Now<'_>, (step, enter): (isize, bool)) -> Option<(String, bool)> {
        let width = ui.available_width();
        let examples = EXAMPLES.iter().enumerate();
        let words: Vec<(usize, &Example, Typed)> = examples.filter_map(|(n, e)| Some((n, e, (e.typed)(now)?))).collect();
        let tried: Vec<(usize, &str)> = words
            .iter()
            .filter(|(_, _, typed)| matches!(typed, Typed::Try(_)))
            .map(|(n, _, typed)| (*n, typed.text()))
            .collect();
        let last = tried.len().checked_sub(1)?;
        // (from one that went, to the ones around its place)
        let before = tried.partition_point(|(n, _)| *n < self.lit);
        let upto = tried.partition_point(|(n, _)| *n <= self.lit);
        let to = match step {
            0 => None,
            // (as in the list: one step wraps around, a page stops at the end)
            1 => Some(upto % tried.len()),
            -1 => Some(before.checked_sub(1).unwrap_or(last)),
            _ => Some(before.saturating_add_signed(step).min(last)),
        };
        if let Some(to) = to {
            self.lit = tried[to].0;
            self.scroll = true;
        }
        let lit_word = tried.iter().find(|(n, _)| *n == self.lit);
        let mut chosen = lit_word.filter(|_| enter).map(|(_, word)| ((*word).to_owned(), false));
        let (first, last) = (tried[0].0, tried[last].0);

        let font = FontId::proportional(TEXT_SIZE);
        let about = ui
            .painter()
            .layout(tr!("command-search-help-finds").to_owned(), font.clone(), p.ink, width - 2.0 * PAD);
        let (top, resp) = ui.allocate_exact_size(vec2(width, about.size().y + 4.0), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tr!("command-search-help-finds")));
        ui.painter().galley(pos2(top.left() + PAD, top.top() + 2.0), about, p.ink);

        let mut lines: Vec<Line> = words
            .iter()
            .map(|(n, example, typed)| {
                let tried = matches!(typed, Typed::Try(_));
                let word = egui::RichText::new(typed.text())
                    .font(font.clone())
                    .color(if tried { p.ink } else { p.muted });
                Line {
                    group: (example.group)(),
                    left: Left::Word(widgets::elided_galley(ui, word, width * 0.3)),
                    says: (example.says)(),
                    word: tried.then(|| (*n, typed.text().to_owned())),
                }
            })
            .collect();
        lines.extend(keys().map(|(names, ctrl, says)| {
            let binding = |name: &&str| Binding {
                input: Input::Key((*name).to_owned()),
                ctrl,
                alt: false,
                shift: false,
            };
            Line {
                group: tr!("command-search-help-keys"),
                left: Left::Caps(
                    names
                        .iter()
                        .flat_map(|name| keycap::caps_sized(ui, &binding(name), p.panel, KEYS_H))
                        .collect(),
                ),
                says: says.to_owned(),
                word: None,
            }
        }));
        let groups: Vec<Arc<egui::Galley>> = lines
            .iter()
            .map(|line| ui.painter().layout_no_wrap(line.group.to_owned(), font.clone(), p.muted))
            .collect();
        let widest = |widths: &mut dyn Iterator<Item = f32>| widths.fold(0.0_f32, f32::max);
        let left = PAD + widest(&mut groups.iter().map(|g| g.size().x)) + GAP;
        let says = left + widest(&mut lines.iter().map(|line| line.left.width())) + GAP;

        let mut group = "";
        let mut lit = None;
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        for (line, name) in lines.iter().zip(groups) {
            let begins = line.group != group;
            group = line.group;
            let text = ui.painter().layout(
                line.says.clone(),
                font.clone(),
                Color32::PLACEHOLDER,
                (width - says - PAD).max(40.0),
            );
            let high = LINE_H.max(text.size().y.max(line.left.height()) + 5.0);
            if begins {
                ui.add_space(APART);
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(width, high), Sense::hover());
            let row = Rect::from_min_max(pos2(rect.left() + left - AROUND, rect.top()), rect.max);
            let center = rect.center().y;
            if begins {
                widgets::paint_row_text(ui.painter(), name, rect.left() + PAD, center, p.muted);
            }
            let mut ink = p.muted;
            if let Some((at, word)) = &line.word {
                let id = ui.layer_id().id.with(("command_search_help", at));
                // (not a stop of the Tab key: the arrows light one)
                let resp = ui.interact(row, id, Sense::CLICK);
                if resp.hovered() && moved {
                    self.lit = *at;
                }
                if resp.clicked() {
                    chosen = Some((word.clone(), true));
                }
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{word}: {}", line.says)));
                if self.lit == *at {
                    ink = p.ink;
                    lit = Some(rect);
                    let radius = ui.visuals().window_corner_radius;
                    ui.painter().rect_filled(row, radius, p.violet.gamma_multiply(0.35));
                }
            } else {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &line.says));
            }
            let start = pos2(rect.left() + left, center);
            match &line.left {
                Left::Word(word) => {
                    let size = vec2(word.size().x + 2.0 * AROUND, word.size().y + 2.0);
                    if line.word.is_some() {
                        let face = Align2::LEFT_CENTER.anchor_size(start, size);
                        ui.painter().rect_filled(face, widgets::inner_radius(ui.visuals()), p.field);
                    }
                    let color = if line.word.is_some() { p.ink } else { p.muted };
                    widgets::paint_row_text(ui.painter(), word.clone(), start.x + AROUND, center, color);
                }
                Left::Caps(caps) => keycap::paint_row(ui, p, caps, start, p.panel),
            }
            ui.painter()
                .galley(pos2(rect.left() + says, center - text.size().y / 2.0), text, ink);
        }
        if std::mem::take(&mut self.scroll)
            && let Some(mut rect) = lit
        {
            // what is only read stands before the first word and after the last
            if self.lit == first {
                rect = rect.union(top);
            }
            if self.lit == last {
                rect.max.y = ui.min_rect().bottom();
            }
            ui.scroll_to_rect(rect, None);
        }
        chosen
    }
}

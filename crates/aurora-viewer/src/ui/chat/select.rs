// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fschathistory.h, llui/lltextbase.cpp,
//   llui/lltextbase.h, llui/lltextbox.cpp, llui/lltextbox.h,
//   llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Text selection across the lines of a conversation, like Firestorm's
//! transcript (FSChatHistory, a read-only LLTextEditor: a drag selects across
//! the lines without moving the window, Ctrl+A selects the whole
//! conversation, Ctrl+C copies it).
//!
//! The lines are laid out only where they are in sight (`view.rs`), so the
//! selection belongs to the conversation, not to egui's labels (whose
//! selection ends when one of its ends scrolls away): its two ends are a line
//! (by its number, `LineClock`) and a character of the text the line shows.
//!
//! - While a line is drawn (`row`), the pieces of its text (runs of text,
//!   links, names, emoji pictures) go through `label` / `atom`: they are
//!   recorded with where they stand, and the part of them that is selected
//!   is painted as in a text field.
//! - The pieces recorded this frame find the character under the pointer
//!   (`hit`).
//! - A line's head (its time and its sender's name, `head_begin` /
//!   `head_end`) stands before its text, as in Firestorm's transcript, where
//!   a line is the text "[12:34] Name: text": the selection covers it when
//!   it starts on it (or above the line) or crosses it to reach the line's
//!   text, and it is then painted selected.
//! - The copy takes the selected text; the lines out of sight give the text
//!   they would show. A line whose head is covered starts with its time and
//!   sender ("[12:34] Name: text", Firestorm's transcript lines): every line
//!   after the first one of a drag across several messages, the first one
//!   too when the drag starts on its head, and every line of Ctrl+A. A drag
//!   that starts on a message's first letter, a double or a triple click
//!   copy the text alone (#5416).

use crate::ui::bidi::{self, Visual};
use egui::{Pos2, Rect};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

mod document;
pub(crate) use document::show as document;

/// One end of a selection: a line (its number) and a character of its text,
/// or the line's head (its time and sender), which comes before its first
/// character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Point {
    pub seq: u64,
    /// Characters before it in the line's text (`usize::MAX`: its end); 0 on
    /// its head.
    pub at: usize,
    /// On the line's head, before its text.
    pub on_head: bool,
}

impl Ord for Point {
    fn cmp(&self, other: &Point) -> Ordering {
        (self.seq, !self.on_head, self.at).cmp(&(other.seq, !other.on_head, other.at))
    }
}

impl PartialOrd for Point {
    fn partial_cmp(&self, other: &Point) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Point {
    /// Character `at` of a line's text.
    pub fn text(seq: u64, at: usize) -> Point {
        Point { seq, at, on_head: false }
    }

    /// The very start of a line: its head, before its text.
    pub fn start(seq: u64) -> Point {
        Point { seq, at: 0, on_head: true }
    }

    pub fn end(seq: u64) -> Point {
        Point::text(seq, usize::MAX)
    }
}

/// The selection of a conversation.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Where the drag started (or the first line for Ctrl+A).
    pub anchor: Option<Point>,
    /// Where it is now.
    pub head: Option<Point>,
    /// The text of the lines its ends are in, as laid out when they were
    /// set (a partly selected line is copied from it).
    texts: HashMap<u64, String>,
}

impl Selection {
    /// Both ends, in the order of the conversation; None when nothing is
    /// selected.
    pub fn bounds(&self) -> Option<(Point, Point)> {
        let (a, h) = (self.anchor?, self.head?);
        let (s, e) = if a <= h { (a, h) } else { (h, a) };
        (s != e).then_some((s, e))
    }

    pub fn is_empty(&self) -> bool {
        self.bounds().is_none()
    }

    pub fn clear(&mut self) {
        *self = Selection::default();
    }

    /// Start a selection at a point (a press on the lines).
    pub fn start_at(&mut self, p: Point, row_text: &str) {
        self.texts.clear();
        self.texts.insert(p.seq, row_text.to_owned());
        self.anchor = Some(p);
        self.head = Some(p);
    }

    /// Move its free end (the drag goes on).
    pub fn extend_to(&mut self, p: Point, row_text: &str) {
        let anchor = self.anchor.map(|a| a.seq);
        self.texts.retain(|&seq, _| Some(seq) == anchor);
        self.texts.insert(p.seq, row_text.to_owned());
        self.head = Some(p);
    }

    /// Characters `range` of one line (a double click on a word).
    pub fn select_in_row(&mut self, seq: u64, range: Range<usize>, row_text: &str) {
        self.texts.clear();
        self.texts.insert(seq, row_text.to_owned());
        self.anchor = Some(Point::text(seq, range.start));
        self.head = Some(Point::text(seq, range.end));
    }

    /// Characters `range` of one line (a triple click on a paragraph),
    /// copied as a drag over them is: the text alone.
    pub fn select_paragraph(&mut self, seq: u64, range: Range<usize>, row_text: &str) {
        self.start_at(Point::text(seq, range.start), row_text);
        self.head = Some(Point::text(seq, range.end));
    }

    /// Every line, from the first to the last one shown, their heads
    /// included.
    pub fn select_all(&mut self, first: u64, last: u64) {
        self.texts.clear();
        self.anchor = Some(Point::start(first));
        self.head = Some(Point::end(last));
    }

    /// The characters of a line that are selected.
    pub fn of_row(&self, seq: u64) -> Option<Range<usize>> {
        let (s, e) = self.bounds()?;
        if seq < s.seq || seq > e.seq {
            return None;
        }
        let from = if seq == s.seq { s.at } else { 0 };
        let to = if seq == e.seq { e.at } else { usize::MAX };
        (from < to).then_some(from..to)
    }

    /// Whether the selection covers a line's head (its time and sender):
    /// it starts on it or before the line, and ends past it, in the line's
    /// text or after the line. In Firestorm's transcript the head is the
    /// start of the line's text, selected as the rest of it.
    pub fn covers_head(&self, seq: u64) -> bool {
        let Some((s, e)) = self.bounds() else {
            return false;
        };
        let from_before = seq > s.seq || (seq == s.seq && s.on_head);
        let to_after = seq < e.seq || (seq == e.seq && !e.on_head);
        from_before && to_after
    }

    /// The selection as plain text, one line of the conversation per line:
    /// `rows` are the numbers of the lines shown, in order; `row` gives a
    /// line's prefix ("[12:34] Name: ") and the text it shows. A line whose
    /// head is covered starts with its prefix.
    pub fn copy_text(&self, rows: impl IntoIterator<Item = u64>, row: impl Fn(u64) -> (String, String)) -> String {
        let mut out: Vec<String> = Vec::new();
        for seq in rows {
            let head = self.covers_head(seq);
            let range = match self.of_row(seq) {
                Some(range) => range,
                // its head alone (a drag from it to its first letter)
                None if head => 0..0,
                None => continue,
            };
            let (prefix, shown) = row(seq);
            // a line whose end was set by the pointer: the text laid out then
            let text = self.texts.get(&seq).cloned().unwrap_or(shown);
            let chars = text.chars().count();
            let (from, to) = (range.start.min(chars), range.end.min(chars));
            let part: String = text.chars().skip(from).take(to - from).collect();
            if head {
                let line = format!("{prefix}{part}");
                out.push(if part.is_empty() { line.trim_end().to_owned() } else { line });
            } else if from == 0 || !part.is_empty() {
                // a line crossed from its start is a line of the copy, even
                // an empty one (the blank line between a notice's
                // paragraphs)
                out.push(part);
            }
        }
        out.join("\n")
    }
}

/// Where a piece of a line's text stands this frame.
#[derive(Clone)]
enum Shape {
    Galley {
        pos: Pos2,
        visual: Visual,
    },
    /// A link, a name, an emoji: selected whole.
    Atom(Rect),
    /// One that wraps (a long link): where it stands on each of its rows.
    /// Their union would cover what stands before it on its first row (a
    /// compact row's name) and after it on its last.
    AtomRows(Vec<Rect>),
}

#[derive(Clone)]
struct Piece {
    /// Its first character in the line's text.
    start: usize,
    len: usize,
    /// The characters after it that nothing draws ([`hidden`]): its end
    /// is after them, so a drag over the piece copies them with it.
    hidden: usize,
    shape: Shape,
}

impl Piece {
    fn rect(&self) -> Rect {
        match &self.shape {
            Shape::Galley { pos, visual } => visual.galley.rect.translate(pos.to_vec2()),
            Shape::Atom(r) => *r,
            Shape::AtomRows(rows) => rows.iter().fold(Rect::NOTHING, |all, r| all.union(*r)),
        }
    }

    /// How far `pos` is from the piece, down then across: from the nearest
    /// of its rows for a link that wraps.
    fn distance(&self, pos: Pos2) -> (f32, f32) {
        let to = |r: Rect| {
            let dy = if pos.y < r.top() {
                r.top() - pos.y
            } else {
                (pos.y - r.bottom()).max(0.0)
            };
            let dx = if pos.x < r.left() {
                r.left() - pos.x
            } else {
                (pos.x - r.right()).max(0.0)
            };
            (dy, dx)
        };
        match &self.shape {
            Shape::AtomRows(rows) => rows
                .iter()
                .map(|r| to(*r))
                .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((f32::INFINITY, f32::INFINITY)),
            _ => to(self.rect()),
        }
    }

    /// The character of the piece nearest to `pos`: its end is after the
    /// characters it hides.
    fn at(&self, pos: Pos2) -> usize {
        self.past_hidden(self.drawn_at(pos))
    }

    /// `at`, moved after the characters the piece hides when it is the
    /// piece's drawn end.
    fn past_hidden(&self, at: usize) -> usize {
        if at == self.start + self.len { at + self.hidden } else { at }
    }

    fn drawn_at(&self, pos: Pos2) -> usize {
        match &self.shape {
            Shape::Galley { pos: origin, visual } => self.start + visual.cursor_at(pos - *origin).min(self.len),
            Shape::Atom(r) => self.start + if pos.x < r.center().x { 0 } else { self.len },
            // the half the pointer is in, its rows put end to end
            Shape::AtomRows(rows) => {
                let gap = |r: &Rect| (r.top() - pos.y).max(pos.y - r.bottom()).max(0.0);
                let nearest = (0..rows.len())
                    .min_by(|&a, &b| gap(&rows[a]).partial_cmp(&gap(&rows[b])).unwrap_or(std::cmp::Ordering::Equal))
                    .unwrap_or(0);
                let before: f32 = rows[..nearest].iter().map(Rect::width).sum();
                let total: f32 = rows.iter().map(Rect::width).sum();
                let along = before + rows.get(nearest).map_or(0.0, |r| (pos.x - r.left()).clamp(0.0, r.width()));
                self.start + if along < total * 0.5 { 0 } else { self.len }
            }
        }
    }
}

/// A line drawn this frame: where it stands, its text and its pieces.
#[derive(Clone)]
pub struct Row {
    pub seq: u64,
    pub rect: Rect,
    pub text: String,
    pieces: Vec<Piece>,
    /// Where its head (time, sender's name) stands (`head_end`).
    heads: Vec<Rect>,
}

/// The line being drawn.
struct Current {
    seq: u64,
    text: String,
    chars: usize,
    selected: Option<Range<usize>>,
    /// Its head is selected (`Selection::covers_head`).
    head_selected: bool,
    heads: Vec<Rect>,
    /// Selection colours of the pieces (background, text): the theme's,
    /// else what a bubble asks for (`colors`).
    colors: Option<(egui::Color32, egui::Color32)>,
    pieces: Vec<Piece>,
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
    static DRAWN: RefCell<Vec<Row>> = const { RefCell::new(Vec::new()) };
}

/// Draw a line whose text can be selected: `selected` is its part of the
/// selection; `painted` false when it is only measured.
pub fn row<R>(ui: &mut egui::Ui, seq: u64, selected: Option<Range<usize>>, painted: bool, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    row_with_head(ui, seq, selected, false, painted, draw)
}

/// [`row`] for a line of a conversation, whose head (`head_end`) is
/// painted selected when `head_selected`.
pub fn row_with_head<R>(
    ui: &mut egui::Ui,
    seq: u64,
    selected: Option<Range<usize>>,
    head_selected: bool,
    painted: bool,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    CURRENT.with_borrow_mut(|c| {
        *c = Some(Current {
            seq,
            text: String::new(),
            chars: 0,
            selected,
            head_selected,
            heads: Vec::new(),
            colors: None,
            pieces: Vec::new(),
        });
    });
    let out = draw(ui);
    if let Some(c) = CURRENT.with_borrow_mut(Option::take)
        && painted
    {
        let rect = ui.min_rect();
        DRAWN.with_borrow_mut(|d| {
            d.push(Row {
                seq: c.seq,
                rect,
                text: c.text,
                pieces: c.pieces,
                heads: c.heads,
            });
        });
    }
    out
}

/// The stable number of the message whose sender is being drawn.
pub(crate) fn current_seq() -> Option<u64> {
    CURRENT.with_borrow(|c| c.as_ref().map(|c| c.seq))
}

/// The lines drawn since the last call (this frame's).
pub fn take_drawn() -> Vec<Row> {
    DRAWN.with_borrow_mut(std::mem::take)
}

/// The selection colours of the next pieces of the line being drawn (the
/// text of my bubbles is on the accent, the theme's selection would vanish
/// on it).
pub fn colors(background: egui::Color32, text: egui::Color32) {
    CURRENT.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.colors = Some((background, text));
        }
    });
}

/// A run of text: in a line of a conversation it is recorded and its
/// selected part painted; elsewhere the usual selectable label.
pub fn label(ui: &mut egui::Ui, text: egui::RichText) -> egui::Response {
    label_with_sense(ui, text.into(), egui::Sense::hover())
}

/// A styled name-link paragraph can keep its click target while recording
/// every character for a notice's selection.
pub(crate) fn label_with_sense(ui: &mut egui::Ui, text: egui::WidgetText, sense: egui::Sense) -> egui::Response {
    label_placed(ui, text, sense, false)
}

/// [`label`] for a paragraph read from right to left that comes after other
/// widgets of a wrapping row (a compact chat row's name and tags, #3137): its
/// rows end at the row's right edge, where they are read from; the first one
/// leaves those widgets their room, the next ones take the whole width under
/// them, as a left-to-right text does from the left edge.
pub fn label_from_right(ui: &mut egui::Ui, text: egui::RichText) -> egui::Response {
    label_placed(ui, text.into(), egui::Sense::hover(), true)
}

fn label_placed(ui: &mut egui::Ui, text: egui::WidgetText, sense: egui::Sense, from_right: bool) -> egui::Response {
    let recorded = CURRENT.with_borrow(Option::is_some);
    if !recorded && !from_right {
        let label = egui::Label::new(text).wrap().selectable(true);
        return ui.add(if sense == egui::Sense::hover() { label } else { label.sense(sense) });
    }
    let shown = text.text().to_owned();
    // A caller-supplied galley also defines its link hit boxes. Preserve
    // those positions instead of reordering that paragraph a second time.
    let laid_out = matches!(&text, egui::WidgetText::Galley(_));
    let (pos, visual, resp) = if !laid_out && (from_right || bidi::has_rtl(&shown)) {
        bidi_label(ui, text, sense, from_right)
    } else {
        let (pos, galley, resp) = wrapping_label(ui, text, egui::TextWrapMode::Wrap, sense);
        (pos, Visual::plain(galley), resp)
    };
    let len = shown.chars().count();
    let (start, selected, colors) = CURRENT.with_borrow_mut(|c| {
        // (outside a conversation's line: drawn, nothing to select)
        let Some(c) = c.as_mut() else {
            return (0, None, None);
        };
        let start = c.chars;
        c.chars += len;
        c.text.push_str(&shown);
        let selected = c
            .selected
            .clone()
            .map(|s| s.start.max(start).saturating_sub(start)..s.end.min(start + len).saturating_sub(start))
            .filter(|r| r.start < r.end);
        (start, selected, c.colors)
    });
    let mut galley = visual.galley.clone();
    if ui.is_rect_visible(resp.rect) {
        if let Some(r) = selected.clone().filter(|_| visual.reordered()) {
            // the selection of a reordered text may be in several places of
            // a row: its background, under the text, then its letters in the
            // selected text colour
            let (bg, fg) = colors.unwrap_or((ui.visuals().selection.bg_fill, ui.visuals().selection.stroke.color));
            for rect in visual.range_rects(pos, r.clone()) {
                ui.painter().add(egui::Shape::rect_filled(rect, 0.0, bg));
            }
            visual.tint(&mut galley, r, fg);
        } else if let Some(r) = selected {
            let mut visuals = ui.visuals().clone();
            if let Some((bg, fg)) = colors {
                visuals.selection.bg_fill = bg;
                visuals.selection.stroke.color = fg;
            }
            let range = egui::text::CCursorRange::two(egui::text::CCursor::new(r.start), egui::text::CCursor::new(r.end));
            egui::text_selection::visuals::paint_text_selection(&mut galley, &visuals, &range, None);
        }
        ui.painter()
            .add(egui::epaint::TextShape::new(pos, galley.clone(), ui.visuals().text_color()));
    }
    CURRENT.with_borrow_mut(|c| {
        if let Some(c) = c {
            c.pieces.push(Piece {
                start,
                len,
                hidden: 0,
                shape: Shape::Galley { pos, visual },
            });
        }
    });
    resp
}

/// `egui::Label::new(text).wrap_mode(wrap).selectable(false).sense(sense)
/// .layout_in_ui(ui)`, with the click areas of `allocate_rows` in a
/// wrapping row of widgets: a link or a name that wraps whole onto the next
/// row leaves the ones before it their hover and clicks.
pub(crate) fn wrapping_label(
    ui: &mut egui::Ui,
    text: egui::WidgetText,
    wrap: egui::TextWrapMode,
    sense: egui::Sense,
) -> (Pos2, Arc<egui::Galley>, egui::Response) {
    if wrap != egui::TextWrapMode::Wrap || !in_wrapping_row(ui) || matches!(text, egui::WidgetText::Galley(_)) {
        return egui::Label::new(text)
            .wrap_mode(wrap)
            .selectable(false)
            .sense(sense)
            .layout_in_ui(ui);
    }
    let job = text.into_layout_job(ui.style(), egui::FontSelection::Default, ui.text_valign());
    let mut job = Arc::unwrap_or_clone(job);
    start_after_previous_widget(ui, &mut job);
    let mut galley = ui.fonts_mut(|f| f.layout_job(job));
    // epaint 0.37 can reuse the first-row indentation after a later word
    // break, giving glyphs a negative x position. Start that run on a fresh
    // row instead of allocating or painting the invalid layout. Keep normal
    // word wrapping for runs whose indentation was handled correctly.
    if galley.job.sections.first().is_some_and(|s| s.leading_space > 0.0)
        && galley
            .rows
            .iter()
            .skip(1)
            .any(|r| r.glyphs.iter().any(|g| r.pos.x + g.pos.x < -1.0))
    {
        let mut job = (*galley.job).clone();
        ui.end_row();
        start_after_previous_widget(ui, &mut job);
        galley = ui.fonts_mut(|f| f.layout_job(job));
    }
    let pos = egui::pos2(ui.max_rect().left(), ui.cursor().top());
    let response = allocate_rows(ui, &galley, pos, sense);
    (pos, galley, response)
}

/// Label::layout_in_ui's test for its wrapping branch (egui 0.37,
/// widgets/label.rs): a left-to-right row of widgets that wraps.
fn in_wrapping_row(ui: &egui::Ui) -> bool {
    ui.layout().main_dir() == egui::Direction::LeftToRight && ui.layout().main_wrap() && ui.available_width().is_finite()
}

/// Label::layout_in_ui's settings for that branch: the text starts after
/// the previous widget (its first row's leading space) and goes on on the
/// rows below, from the row's left edge.
fn start_after_previous_widget(ui: &egui::Ui, job: &mut egui::text::LayoutJob) {
    let available = ui.available_width();
    job.wrap.max_width = available;
    job.first_row_min_height = ui.cursor().height();
    job.halign = egui::Align::Min;
    job.justify = false;
    if let Some(first) = job.sections.first_mut() {
        first.leading_space = available - ui.available_size_before_wrap().x;
    }
}

/// One click area per row of a label laid out after the previous widget
/// (`start_after_previous_widget`, drawn at `pos`), as Label::layout_in_ui
/// allocates them, except a first row without a glyph: its first word did
/// not fit after the previous widget and went to the next row. egui gives
/// that row `rect_without_leading_space`, which starts at the row's left
/// edge when there is no glyph (epaint 0.37, PlacedRow): a box over every
/// widget before it on the row, allocated after them, that took their hover
/// and clicks. It takes no area here, so the label's rect (a selected link's
/// background, `atom_end`) does not cover them either.
fn allocate_rows(ui: &mut egui::Ui, galley: &egui::Galley, pos: Pos2, sense: egui::Sense) -> egui::Response {
    let mut response: Option<egui::Response> = None;
    for rect in row_rects(galley, pos) {
        let r = ui.allocate_rect(rect, sense);
        response = Some(match response {
            Some(all) => all | r,
            None => r,
        });
    }
    let mut response = response.expect("a galley has at least one row");
    response.set_intrinsic_size(galley.intrinsic_size());
    response
}

/// Where each row of a label drawn at `pos` stands, as `allocate_rows`
/// takes them: the first one without its leading space, and not at all when
/// the label starts on the next row. What a link that wraps hands
/// [`atom_end_rows`].
pub(crate) fn row_rects(galley: &egui::Galley, pos: Pos2) -> Vec<Rect> {
    let skip = usize::from(galley.rows.len() > 1 && galley.rows[0].glyphs.is_empty());
    galley
        .rows
        .iter()
        .enumerate()
        .skip(skip)
        .map(|(i, row)| {
            let rect = if i == 0 { row.rect_without_leading_space() } else { row.rect() };
            rect.translate(pos.to_vec2())
        })
        .collect()
}

/// `Label::layout_in_ui` for a text with right-to-left characters, in
/// display order (`bidi`): in a wrapping row of widgets it starts after the
/// previous one and goes on on the rows below, as a label does.
/// `from_right` ([`label_from_right`]): those rows are aligned on the row's
/// right edge. egui aligns a row by its glyphs, so the first row's leading
/// space only shortens it (the line break counted it): it ends at the right
/// edge like the others, clear of the widgets on its left.
fn bidi_label(ui: &mut egui::Ui, text: egui::WidgetText, sense: egui::Sense, from_right: bool) -> (Pos2, Visual, egui::Response) {
    let job = text.into_layout_job(ui.style(), egui::FontSelection::Default, ui.text_valign());
    let mut job = Arc::unwrap_or_clone(job);
    if in_wrapping_row(ui) {
        start_after_previous_widget(ui, &mut job);
        let mut x = ui.max_rect().left();
        if from_right {
            job.halign = egui::Align::RIGHT;
            x = ui.max_rect().right();
        }
        let visual = ui.fonts_mut(|f| bidi::layout(f, job, bidi::Base::Auto));
        let pos = egui::pos2(x, ui.cursor().top());
        let response = allocate_rows(ui, &visual.galley, pos, sense);
        return (pos, visual, response);
    }
    job.wrap.max_width = ui.available_width();
    job.halign = ui.layout().horizontal_placement();
    let visual = ui.fonts_mut(|f| bidi::layout(f, job, bidi::Base::Auto));
    let (rect, response) = ui.allocate_exact_size(visual.galley.size(), sense);
    let pos = match visual.galley.job.halign {
        egui::Align::LEFT => rect.left_top(),
        egui::Align::Center => rect.center_top(),
        egui::Align::RIGHT => rect.right_top(),
    };
    (pos, visual, response)
}

/// Before a piece of a line's head (its time, its sender's name): its place
/// under it for the selection's background, when a line is drawn.
pub fn head_begin(ui: &egui::Ui) -> Option<egui::layers::ShapeIdx> {
    atom_begin(ui)
}

/// After it: where it stands. Recorded for the pointer (`hit`), and painted
/// selected when the selection covers the line's head. Its text is not the
/// line's: the copy writes the head as "[12:34] Name: " (`copy_text`).
pub fn head_end(ui: &egui::Ui, behind: Option<egui::layers::ShapeIdx>, rect: Rect) {
    let Some(behind) = behind else {
        return;
    };
    let selected = CURRENT.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        c.heads.push(rect);
        c.head_selected
            .then(|| c.colors.map_or(ui.visuals().selection.bg_fill, |(bg, _)| bg))
    });
    if let Some(bg) = selected {
        ui.painter().set(behind, egui::Shape::rect_filled(rect, 0.0, bg));
    }
}

/// Before a piece selected whole (a link, a name, an emoji): its place
/// under the text for the selection's background, when a line is drawn.
pub fn atom_begin(ui: &egui::Ui) -> Option<egui::layers::ShapeIdx> {
    CURRENT.with_borrow(Option::is_some).then(|| ui.painter().add(egui::Shape::Noop))
}

/// After it: `text` is what it shows, `rect` where.
pub fn atom_end(ui: &egui::Ui, behind: Option<egui::layers::ShapeIdx>, text: &str, rect: Rect) {
    atom_end_shaped(ui, behind, text, Shape::Atom(rect));
}

/// Text of the line that nothing draws (a variation selector after a symbol
/// drawn as text: no text font has a glyph for it): copied with the line, so
/// that its text stays the message's and the copy keeps every character,
/// and with the piece just before it, whose end it moves.
pub fn hidden(text: &str) {
    CURRENT.with_borrow_mut(|c| {
        let Some(c) = c.as_mut() else {
            return;
        };
        let len = text.chars().count();
        let end = c.chars;
        if let Some(p) = c.pieces.last_mut().filter(|p| p.start + p.len + p.hidden == end) {
            p.hidden += len;
        }
        c.chars += len;
        c.text.push_str(text);
    });
}

/// Text of the line that nothing draws and that belongs to no piece: the sign
/// of a quoted line and the line breaks around it (`quote.rs`). A selection
/// that goes over it copies it; one that ends at the piece before it does
/// not, unlike [`hidden`].
pub fn unseen(text: &str) {
    CURRENT.with_borrow_mut(|c| {
        if let Some(c) = c.as_mut() {
            c.chars += text.chars().count();
            c.text.push_str(text);
        }
    });
}

/// [`atom_end`] for a piece that may wrap (a link, [`row_rects`]): selected,
/// its background is under each of its rows, not under their union, which
/// covered the sender's name before a link that started on the name's row
/// and went on under it (#3137).
pub fn atom_end_rows(ui: &egui::Ui, behind: Option<egui::layers::ShapeIdx>, text: &str, rows: Vec<Rect>) {
    let shape = match rows.as_slice() {
        [one] => Shape::Atom(*one),
        _ => Shape::AtomRows(rows),
    };
    atom_end_shaped(ui, behind, text, shape);
}

fn atom_end_shaped(ui: &egui::Ui, behind: Option<egui::layers::ShapeIdx>, text: &str, shape: Shape) {
    let Some(behind) = behind else {
        return;
    };
    let len = text.chars().count();
    let selected = CURRENT.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        let start = c.chars;
        c.chars += len;
        c.text.push_str(text);
        c.pieces.push(Piece {
            start,
            len,
            hidden: 0,
            shape: shape.clone(),
        });
        let s = c.selected.clone()?;
        (s.start < start + len && s.end > start).then(|| c.colors.map_or(ui.visuals().selection.bg_fill, |(bg, _)| bg))
    });
    if let Some(bg) = selected {
        let background = match shape {
            Shape::Atom(rect) => egui::Shape::rect_filled(rect, 0.0, bg),
            Shape::AtomRows(rows) => egui::Shape::Vec(rows.into_iter().map(|rect| egui::Shape::rect_filled(rect, 0.0, bg)).collect()),
            Shape::Galley { .. } => egui::Shape::Noop,
        };
        ui.painter().set(behind, background);
    }
}

/// The character under `pos` among the lines drawn: above them the start of
/// the first, under them the end of the last.
pub fn hit(rows: &[Row], pos: Pos2) -> Option<(Point, &str)> {
    let first = rows.first()?;
    let last = rows.last()?;
    if pos.y < first.rect.top() {
        return Some((Point::start(first.seq), &first.text));
    }
    if pos.y >= last.rect.bottom() {
        return Some((Point::end(last.seq), &last.text));
    }
    let row = rows.iter().find(|r| pos.y < r.rect.bottom()).unwrap_or(last);
    if on_head(row, pos) {
        return Some((Point::start(row.seq), &row.text));
    }
    let at = match nearest_piece(row, pos) {
        Some(p) => p.at(pos),
        // a line without text (a card): its start or its end
        None if pos.y < row.rect.center().y => 0,
        None => usize::MAX,
    };
    Some((Point::text(row.seq, at), &row.text))
}

/// How far around a piece of a line's head a press still counts as on it.
pub const HEAD_MARGIN: f32 = 2.0;

/// Whether `pos` is on a line's head, before its text, as the head starts
/// the line in Firestorm's transcript: on a piece of it, above the text's
/// first row (the head of a group, its picture), or left of the head on
/// its own band (the time column and the name before a compact row's
/// text). A line that draws no head has none to select: a press left of
/// its text starts at its first letter.
fn on_head(row: &Row, pos: Pos2) -> bool {
    if row.heads.is_empty() {
        return false;
    }
    let first_row_top = row.pieces.iter().min_by_key(|p| p.start).map(|p| match &p.shape {
        Shape::Galley { pos: origin, visual } => visual.galley.rect.top() + origin.y,
        Shape::Atom(r) => r.top(),
        Shape::AtomRows(rows) => rows.first().map_or(f32::INFINITY, |r| r.top()),
    });
    if first_row_top.is_some_and(|top| pos.y < top) {
        return true;
    }
    row.heads
        .iter()
        .any(|h| h.expand(HEAD_MARGIN).contains(pos) || (h.y_range().contains(pos.y) && pos.x <= h.right()))
}

/// What a double click at `pos` selects, like LLTextEditor::handleDoubleClick
/// (indra/llui/lltexteditor.cpp): a link, a name or an emoji whole, else the
/// word under the pointer (`word_range`). None off the lines or on a space.
pub fn word_at(rows: &[Row], pos: Pos2) -> Option<(u64, Range<usize>, &str)> {
    let row = rows.iter().find(|r| r.rect.top() <= pos.y && pos.y < r.rect.bottom())?;
    let piece = nearest_piece(row, pos)?;
    let range = match piece.shape {
        Shape::Atom(_) | Shape::AtomRows(_) => piece.start..piece.past_hidden(piece.start + piece.len),
        // the word under the drawn caret, then the characters it hides; at
        // the drawn end of a piece that hides some, the character after the
        // caret is hidden: the last one drawn is the one clicked
        Shape::Galley { .. } => {
            let caret = piece.drawn_at(pos);
            let word = if piece.hidden > 0 && caret == piece.start + piece.len && caret > piece.start {
                clicked_before(&row.text, caret - 1)?
            } else {
                word_range(&row.text, caret)?
            };
            word.start..piece.past_hidden(word.end)
        }
    };
    Some((row.seq, range, &row.text))
}

/// What a triple click at `pos` selects: the paragraph (up to a line break, or
/// the whole message) under the pointer (`paragraph_range`). None off the lines
/// or on an empty paragraph. Like the triple-click block of
/// LLTextBase::handleMouseDown (indra/llui/lltextbase.cpp): a press within
/// TRIPLE_CLICK_INTERVAL (0.3 s) of a double click (the timer starts in
/// LLTextBase::handleDoubleClick) selects the whole logical line (`mLineNum`,
/// its wrapped rows included). The transcript, FSChatHistory
/// (indra/newview/fschathistory.h), is an LLTextEditor and has it; only
/// LLTextBox skips it (`mSkipTripleClick`, indra/llui/lltextbox.cpp).
pub fn paragraph_at(rows: &[Row], pos: Pos2) -> Option<(u64, Range<usize>, &str)> {
    let row = rows.iter().find(|r| r.rect.top() <= pos.y && pos.y < r.rect.bottom())?;
    let piece = nearest_piece(row, pos)?;
    let range = paragraph_range(&row.text, piece.at(pos))?;
    Some((row.seq, range, &row.text))
}

/// The paragraph around caret `at` of `text`, bounded by line breaks (`\n`) or
/// the message's ends.
fn paragraph_range(text: &str, at: usize) -> Option<Range<usize>> {
    let chars: Vec<char> = text.chars().collect();
    let at = at.min(chars.len());
    let start = chars[..at].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1);
    let end = chars[at..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| at + p);
    (start < end).then_some(start..end)
}

/// LLWStringUtil::isPartOfWord: a letter, a digit or '_'.
fn part_of_word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// The characters a double click at caret `at` of `text` selects: the run of
/// word characters it is on, else the one character that is not a space;
/// nothing on a space. The caret falls between two characters: the one after
/// it counts first, then the one before (the pointer on the right half of a
/// word's last letter).
fn word_range(text: &str, at: usize) -> Option<Range<usize>> {
    let chars: Vec<char> = text.chars().collect();
    let word = [Some(at), at.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|&i| chars.get(i).copied().is_some_and(part_of_word));
    let Some(i) = word else {
        return chars.get(at).is_some_and(|c| !c.is_whitespace()).then(|| at..at + 1);
    };
    let start = chars[..i].iter().rposition(|c| !part_of_word(*c)).map_or(0, |p| p + 1);
    let end = chars[i..].iter().position(|c| !part_of_word(*c)).map_or(chars.len(), |p| i + p);
    Some(start..end)
}

/// What a double click on character `at` of `text` selects when the caret
/// after it is hidden (a selector nothing draws): its word, else the
/// character alone; nothing on a space. Unlike [`word_range`], the character
/// before it never counts: it is not the one under the pointer.
fn clicked_before(text: &str, at: usize) -> Option<Range<usize>> {
    let c = text.chars().nth(at)?;
    if part_of_word(c) {
        word_range(text, at)
    } else {
        (!c.is_whitespace()).then_some(at..at + 1)
    }
}

/// The piece on the pointer's row of text, else the nearest one above or
/// below it.
fn nearest_piece(row: &Row, pos: Pos2) -> Option<&Piece> {
    let distance = |p: &Piece| p.distance(pos);
    row.pieces
        .iter()
        .min_by(|a, b| distance(a).partial_cmp(&distance(b)).unwrap_or(std::cmp::Ordering::Equal))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(sel: &Selection, lines: &[(u64, &str, &str)]) -> String {
        sel.copy_text(lines.iter().map(|l| l.0), |seq| {
            let l = lines.iter().find(|l| l.0 == seq).expect("a line shown");
            (l.1.to_owned(), l.2.to_owned())
        })
    }

    const LINES: [(u64, &str, &str); 4] = [
        (10, "[12:00] Jane: ", "hello there"),
        (11, "[12:01] Bob: ", "hi Jane"),
        (12, "[12:02] ", "Jane waves"),
        (13, "[12:03] Bob: ", "bye"),
    ];

    #[test]
    fn chat_inline_wrap_long_runs_stay_inside_the_row() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let token = "x".repeat(100);
        let messages = [
            " on an example object with a long name v1.46(00000000-0000-4000-8000-000000000001) ".to_owned(),
            format!(" short words that wrap normally before {token} and after it"),
        ];
        for width in [180.0, 240.0, 320.0, 400.0] {
            for fraction in [0.25, 0.5, 0.75] {
                for text in &messages {
                    frames.run(Vec::new(), |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(220.0);
                            let layout = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
                            ui.allocate_ui_with_layout(egui::vec2(width, 20.0), layout, |ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let left = ui.max_rect().left();
                                let right = left + width;
                                ui.allocate_exact_size(egui::vec2(width * fraction, 14.0), egui::Sense::hover());
                                let (pos, galley, _) = wrapping_label(
                                    ui,
                                    egui::RichText::new(text).size(14.0).into(),
                                    egui::TextWrapMode::Wrap,
                                    egui::Sense::hover(),
                                );
                                assert!(!galley.elided);
                                let shown: String = galley.rows.iter().flat_map(|r| r.glyphs.iter().map(|g| g.chr)).collect();
                                let non_space = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                                assert_eq!(non_space(&shown), non_space(text));
                                for row in &galley.rows {
                                    for glyph in row.glyphs.iter().filter(|g| !g.chr.is_whitespace()) {
                                        let x = pos.x + row.pos.x + glyph.pos.x;
                                        assert!(
                                            x >= left - 1.0 && x + glyph.advance_width <= right + 1.0,
                                            "width={width}, prefix={fraction}, glyph={:?}, x={x}, bounds={left}..{right}",
                                            glyph.chr,
                                        );
                                    }
                                }
                            });
                        });
                    });
                }
            }
        }
    }

    #[test]
    fn the_ends_come_in_any_order() {
        let mut sel = Selection::default();
        assert!(sel.is_empty());
        sel.start_at(Point::text(12, 4), "Jane waves");
        assert!(sel.is_empty(), "a press alone selects nothing");
        sel.extend_to(Point::text(10, 6), "hello there");
        assert_eq!(sel.bounds(), Some((Point::text(10, 6), Point::text(12, 4))));
        assert_eq!(sel.of_row(10), Some(6..usize::MAX));
        assert_eq!(sel.of_row(11), Some(0..usize::MAX));
        assert_eq!(sel.of_row(12), Some(0..4));
        assert_eq!(sel.of_row(13), None);
        assert_eq!(sel.of_row(9), None);
    }

    /// A line's time and sender are copied when the selection covers its
    /// head, as Firestorm's transcript copies the "[12:34] Name: " the
    /// selection covers: the lines a drag reaches past the first one, the
    /// first one when the drag starts on its head, every line of Ctrl+A. A
    /// selection within one message's text copies the text alone (#5416).
    #[test]
    fn the_times_and_names_the_selection_covers_are_copied() {
        let mut sel = Selection::default();
        sel.start_at(Point::text(10, 6), "hello there");
        sel.extend_to(Point::text(12, 4), "Jane waves");
        assert_eq!(copy(&sel, &LINES), "there\n[12:01] Bob: hi Jane\n[12:02] Jane");
        // the same drag the other way
        sel.start_at(Point::text(12, 4), "Jane waves");
        sel.extend_to(Point::text(10, 6), "hello there");
        assert_eq!(copy(&sel, &LINES), "there\n[12:01] Bob: hi Jane\n[12:02] Jane");
        // from the first line's head
        sel.start_at(Point::start(10), "hello there");
        sel.extend_to(Point::text(11, 2), "hi Jane");
        assert_eq!(copy(&sel, &LINES), "[12:00] Jane: hello there\n[12:01] Bob: hi");
        // from a message's first letter: its text alone (#5416)
        sel.start_at(Point::text(10, 0), "hello there");
        sel.extend_to(Point::text(10, 5), "hello there");
        assert_eq!(copy(&sel, &LINES), "hello");
        // from its head to its end: the whole line
        sel.start_at(Point::start(13), "bye");
        sel.extend_to(Point::end(13), "bye");
        assert_eq!(copy(&sel, &LINES), "[12:03] Bob: bye");
        // its head alone
        sel.extend_to(Point::text(13, 0), "bye");
        assert_eq!(copy(&sel, &LINES), "[12:03] Bob:");
        // a drag that ends on the next line's head does not take it
        sel.start_at(Point::text(10, 6), "hello there");
        sel.extend_to(Point::start(11), "hi Jane");
        assert_eq!(copy(&sel, &LINES), "there");
        assert!(!sel.covers_head(10) && !sel.covers_head(11));
        // within one line
        sel.start_at(Point::text(11, 3), "hi Jane");
        sel.extend_to(Point::text(11, 7), "hi Jane");
        assert_eq!(copy(&sel, &LINES), "Jane");
        // the whole conversation, out of sight or not
        sel.select_all(10, 13);
        assert_eq!(
            copy(&sel, &LINES),
            "[12:00] Jane: hello there\n[12:01] Bob: hi Jane\n[12:02] Jane waves\n[12:03] Bob: bye"
        );
        // lines hidden by the filter are not in `rows`: not copied
        assert_eq!(copy(&sel, &[LINES[0], LINES[3]]), "[12:00] Jane: hello there\n[12:03] Bob: bye");
        sel.clear();
        assert_eq!(copy(&sel, &LINES), "");
    }

    /// A drag over a notice's paragraphs keeps the empty line between them,
    /// as Ctrl+A does: each line it crosses whole is a line of the copy (a
    /// notice's paragraphs have no head: an empty prefix).
    #[test]
    fn a_drag_keeps_the_empty_lines_it_crosses() {
        let lines = [(0, "", "first paragraph"), (1, "", ""), (2, "", "second one")];
        let mut sel = Selection::default();
        sel.start_at(Point::text(0, 6), "first paragraph");
        sel.extend_to(Point::text(2, 6), "second one");
        assert_eq!(copy(&sel, &lines), "paragraph\n\nsecond");
        sel.select_all(0, 2);
        assert_eq!(copy(&sel, &lines), "first paragraph\n\nsecond one");
    }

    #[test]
    fn a_partly_selected_line_is_copied_as_it_was_laid_out() {
        // the end was set on a line whose text shows a name the copy of a
        // line out of sight would not know yet
        let mut sel = Selection::default();
        sel.start_at(Point::text(10, 0), "hello there");
        sel.extend_to(Point::text(11, 7), "hi @Jane Doe");
        assert_eq!(copy(&sel, &LINES), "hello there\n[12:01] Bob: hi @Jan");
    }

    /// LLTextEditor::handleDoubleClick: the word under the caret (letters,
    /// digits, '_'), else the one character that is not a space.
    #[test]
    fn a_double_click_takes_the_word_or_the_character_under_it() {
        let text = "hi, l'été_2 !";
        // on a word, from either side of a letter
        assert_eq!(word_range(text, 0), Some(0..2));
        assert_eq!(word_range(text, 2), Some(0..2), "right half of its last letter");
        // accents and digits are part of a word, the apostrophe is not
        assert_eq!(word_range(text, 7), Some(6..11));
        assert_eq!(word_range(text, 5), Some(4..5));
        // punctuation alone, nothing on a space or past the end
        assert_eq!(word_range(text, 12), Some(12..13));
        assert_eq!(word_range("a , b", 2), Some(2..3));
        assert_eq!(word_range("a  b", 2), None);
        assert_eq!(word_range(text, usize::MAX), None);
        // a message of one word
        assert_eq!(word_range("hello", 3), Some(0..5));
    }

    #[test]
    fn a_triple_click_takes_the_paragraph_under_it() {
        assert_eq!(paragraph_range("hello from Jane", 7), Some(0..15));
        assert_eq!(paragraph_range("hello from Jane", 0), Some(0..15));
        assert_eq!(paragraph_range("hello from Jane", 15), Some(0..15));
        let multi = "first paragraph\nsecond paragraph\nthird";
        assert_eq!(paragraph_range(multi, 0), Some(0..15));
        assert_eq!(paragraph_range(multi, 15), Some(0..15));
        assert_eq!(paragraph_range(multi, 16), Some(16..32));
        assert_eq!(paragraph_range(multi, 32), Some(16..32));
        assert_eq!(paragraph_range(multi, 33), Some(33..38));
        assert_eq!(paragraph_range(multi, usize::MAX), Some(33..38));
        assert_eq!(paragraph_range("", 0), None);
    }

    /// A triple-clicked paragraph is copied as a drag over it: its text
    /// alone, never the line's prefix (#5416); a double click copies the
    /// word alone.
    #[test]
    fn a_triple_clicked_paragraph_is_copied_as_a_drag_over_it() {
        let text = "first paragraph\nsecond one";
        let lines = [(10, "[12:00] Jane: ", text)];
        let mut sel = Selection::default();
        let first = paragraph_range(text, 3).expect("the first paragraph");
        sel.select_paragraph(10, first, text);
        assert_eq!(copy(&sel, &lines), "first paragraph");
        let second = paragraph_range(text, 20).expect("the second paragraph");
        sel.select_paragraph(10, second, text);
        assert_eq!(copy(&sel, &lines), "second one");
        sel.select_in_row(10, 0..5, text);
        assert_eq!(copy(&sel, &lines), "first");
    }

    #[test]
    fn the_pointer_finds_its_line_and_character() {
        let ctx = egui::Context::default();
        let mut drawn = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            },
            |ui| {
                for (seq, text) in [(5, "first line"), (6, "second line")] {
                    row(ui, seq, None, true, |ui| {
                        label(ui, egui::RichText::new(text).size(13.0));
                    });
                }
                drawn = take_drawn();
            },
        );
        // no renderer here (the font atlas would trip a debug assertion)
        out.textures_delta.clear();
        assert_eq!(drawn.len(), 2);
        let (a, b) = (&drawn[0], &drawn[1]);
        assert_eq!((a.text.as_str(), b.text.as_str()), ("first line", "second line"));
        // the start of the second line, its end, between two letters
        let left = Pos2::new(b.rect.left() - 5.0, b.rect.center().y);
        assert_eq!(hit(&drawn, left).map(|(p, _)| p), Some(Point::text(6, 0)));
        let right = Pos2::new(b.rect.right() + 50.0, b.rect.center().y);
        assert_eq!(hit(&drawn, right).map(|(p, _)| p), Some(Point::text(6, 11)));
        let inside = hit(&drawn, Pos2::new(b.rect.left() + b.rect.width() * 0.5, b.rect.center().y)).map(|(p, _)| p.at);
        assert!(inside.is_some_and(|at| (3..9).contains(&at)), "{inside:?}");
        // above and below the lines
        assert_eq!(
            hit(&drawn, Pos2::new(10.0, a.rect.top() - 20.0)).map(|(p, _)| p),
            Some(Point::start(5))
        );
        assert_eq!(
            hit(&drawn, Pos2::new(10.0, b.rect.bottom() + 20.0)).map(|(p, _)| p),
            Some(Point::end(6))
        );
        // outside a line nothing is recorded: the usual label
        assert!(CURRENT.with_borrow(Option::is_none));
    }

    /// A press on a line's head (its name, above its text as a group's head,
    /// or before it on the same band as a compact row's) starts before the
    /// text; one on the text's first letter does not.
    #[test]
    fn the_pointer_on_a_head_starts_before_the_text() {
        let ctx = egui::Context::default();
        let mut drawn = Vec::new();
        let mut heads = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            },
            |ui| {
                // a group's head above its text
                row_with_head(ui, 5, None, false, true, |ui| {
                    let behind = head_begin(ui);
                    let r = ui.label("Jane");
                    head_end(ui, behind, r.rect);
                    heads.push(r.rect);
                    label(ui, egui::RichText::new("first line").size(13.0));
                });
                // a compact row: its name before its text
                row_with_head(ui, 6, None, false, true, |ui| {
                    ui.horizontal(|ui| {
                        let behind = head_begin(ui);
                        let r = ui.label("Bob");
                        head_end(ui, behind, r.rect);
                        heads.push(r.rect);
                        label(ui, egui::RichText::new("second line").size(13.0));
                    });
                });
                drawn = take_drawn();
            },
        );
        out.textures_delta.clear();
        assert_eq!(drawn.len(), 2);
        let (a, b) = (&drawn[0], &drawn[1]);
        assert_eq!((a.text.as_str(), b.text.as_str()), ("first line", "second line"));
        // on a head, above the text, left of it on the head's band
        assert_eq!(hit(&drawn, heads[0].center()).map(|(p, _)| p), Some(Point::start(5)));
        assert_eq!(
            hit(&drawn, Pos2::new(300.0, heads[0].center().y)).map(|(p, _)| p),
            Some(Point::start(5))
        );
        assert_eq!(hit(&drawn, heads[1].center()).map(|(p, _)| p), Some(Point::start(6)));
        assert_eq!(
            hit(&drawn, Pos2::new(heads[1].left() - 3.0, heads[1].center().y)).map(|(p, _)| p),
            Some(Point::start(6))
        );
        // on the texts' first letters
        let text_of = |r: &Row| r.pieces.first().map(Piece::rect).expect("a text piece");
        let first = text_of(a);
        assert_eq!(
            hit(&drawn, Pos2::new(first.left() + 1.0, first.center().y)).map(|(p, _)| p),
            Some(Point::text(5, 0))
        );
        let second = text_of(b);
        assert_eq!(
            hit(&drawn, Pos2::new(second.left() + 1.0, second.center().y)).map(|(p, _)| p),
            Some(Point::text(6, 0))
        );
        // the heads stand before the text in the selection's order
        assert!(Point::start(6) < Point::text(6, 0) && Point::end(5) < Point::start(6));
    }
}

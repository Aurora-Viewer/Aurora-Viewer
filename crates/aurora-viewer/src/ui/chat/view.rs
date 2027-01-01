// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/fschathistory.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llui/lltextbase.cpp
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The lines of a conversation, laid out only where they are in sight.
//!
//! A conversation holds up to a few thousand lines and its window shows
//! twenty: laying all of them out every frame (wrapping, emoji, links) cost
//! in proportion to the whole conversation. Here every shown line is a row
//! with a height, the scroll area gets their sum, and only the rows that
//! cross the viewport are drawn.
//!
//! - A row's height is the one measured the last time it was laid out at
//!   this width; until then it is an estimate. Rows not yet measured are
//!   measured without being painted, a few per frame, the ones nearest the
//!   viewport first, so that scrolling meets measured rows.
//! - When a row above the viewport changes height, what is in sight must
//!   not move: the frame draws with the old scroll origin and the offset is
//!   corrected for the next one (`show` scrolls the area by it, before the
//!   area applies the frame's wheel). At the end of the conversation the
//!   rows stand against the bottom in the same frame: the scroll area
//!   follows the end only a frame later, and a
//!   resize, which wraps every row again, made the messages jump for one
//!   frame at each line a row gained or lost (the human's report of
//!   2026-10-16).
//! - Rows are numbered by `LineClock`, so heights survive lines added at
//!   either end and lines dropped by the bound.

use crate::world::chat_log::format::Slt;
use crate::world::transcripts::LineClock;
use crate::world::{ChatLine, Origin};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Space between two rows (the item spacing of the conversation).
const GAP: f32 = 2.0;
/// Time spent per frame measuring rows out of sight.
const MEASURE_BUDGET: Duration = Duration::from_micros(300);

#[cfg(test)]
thread_local! {
    /// Rows measured out of sight per frame in place of the time budget:
    /// how many rows a frame measures must not depend on the test machine's
    /// speed (a Mac mini measured 3 where a PC measured all of them, and a
    /// test failed on it alone).
    static ROWS_PER_FRAME: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The rows out of sight a frame measures on this thread: `n` each, or
/// the time budget again with `None`.
#[cfg(test)]
pub fn measure_rows_per_frame(n: Option<usize>) {
    ROWS_PER_FRAME.with(|r| r.set(n));
}

#[cfg(test)]
thread_local! {
    /// The moment it is, in place of the clock: a day that begins.
    static NOW: std::cell::Cell<Option<std::time::SystemTime>> = const { std::cell::Cell::new(None) };
}

/// The day it is on the grid: a conversation that begins with it shows no
/// date at its top.
fn today() -> Slt {
    #[cfg(test)]
    if let Some(now) = NOW.get() {
        return Slt::of(now);
    }
    Slt::of(std::time::SystemTime::now())
}

/// The frame measured enough rows out of sight: `rows` since `started`.
fn budget_spent(started: Instant, rows: usize) -> bool {
    #[cfg(test)]
    if let Some(n) = ROWS_PER_FRAME.with(|r| r.get()) {
        return rows >= n;
    }
    let _ = rows;
    started.elapsed() > MEASURE_BUDGET
}

/// What precedes a line's text: the day when it changes, the sender's
/// header when the sender or the moment does. `tail`: the last line of its
/// sender's group, which the bubbles end with the picture and the time.
/// `first`: the first row of the list, against its top edge. `new`: the
/// first line that was unread when the conversation was opened ("New").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    pub marker: Option<(i64, i64, i64)>,
    pub header: bool,
    pub tail: bool,
    pub first: bool,
    pub new: bool,
}

/// How the rows of a conversation are drawn, for their grouping and their
/// heights: the window of tabs (bubbles, Firestorm's lines with their
/// header strips, or its plain text lines, `ui/chat/plain.rs`), or Aurora's
/// workspace with its messages grouped by author (`ui/chat/thread.rs`),
/// roomy or compact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Classic,
    /// With or without the times, which change where the lines wrap (and
    /// so the heights kept).
    Plain {
        times: bool,
    },
    Aurora,
    Compact,
}

impl Layout {
    pub fn workspace(self) -> bool {
        matches!(self, Layout::Aurora | Layout::Compact)
    }
}

/// Mark the last line of each group: the one before a new header, a day
/// marker, a system line, or the end.
fn mark_tails(looks: &mut [Look], system: impl Fn(usize) -> bool) {
    for i in 0..looks.len() {
        looks[i].tail = match looks.get(i + 1) {
            None => true,
            Some(next) => next.header || next.marker.is_some() || system(i + 1),
        };
    }
}

/// One shown line.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    /// Index of its line in the conversation.
    pub line: usize,
    pub look: Look,
    /// It matches the find bar's text.
    pub hit: bool,
    /// The "n messages hidden" row standing for a folded run of a blocked
    /// resident's lines, this one first; 0 for a line drawn as itself.
    pub folded: usize,
    /// Top, from the top of the content.
    y: f32,
    h: f32,
    measured: bool,
}

/// What the rows are built from.
pub struct Source<'a> {
    pub lines: &'a VecDeque<ChatLine>,
    pub clock: LineClock,
    /// Only the lines matching this are shown (lowercase; empty = all).
    pub filter: &'a str,
    /// The find bar's text (lowercase; empty = none).
    pub find: &'a str,
    pub layout: Layout,
    /// The number of the first line unread when the conversation was
    /// opened, which carries the "New" marker.
    pub first_unread: Option<u64>,
    /// How a blocked resident's lines show.
    pub blocked: Blocked<'a>,
}

/// How the nearby chat shows a blocked resident's lines
/// (`settings::BlockedChat`), and the folded runs opened by a click, by
/// the number of their first line.
#[derive(Debug, Clone, Copy)]
pub struct Blocked<'a> {
    pub mode: crate::settings::BlockedChat,
    pub opened: &'a BTreeSet<u64>,
}

static NONE_OPENED: BTreeSet<u64> = BTreeSet::new();

impl Default for Blocked<'_> {
    fn default() -> Self {
        Blocked {
            mode: crate::settings::BlockedChat::Hidden,
            opened: &NONE_OPENED,
        }
    }
}

/// The lines a conversation shows, with the size of the folded run each
/// one stands for (0: drawn as itself). FSFloaterNearbyChat keeps a
/// blocked resident's lines in a history of their own, shown in place of
/// the other with FSShowMutedChatHistory; Aurora keeps them in the one
/// history: left out (hidden), greyed, or folded by runs of consecutive
/// blocked lines into one row until it is opened. A search never finds
/// what a fold hides.
pub fn blocked_rows(lines: &VecDeque<ChatLine>, first: u64, blocked: Blocked, searching: bool) -> Vec<(usize, usize)> {
    use crate::settings::BlockedChat;
    let mut rows = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if !lines[i].blocked {
            rows.push((i, 0));
            i += 1;
            continue;
        }
        let end = (i..lines.len()).find(|&k| !lines[k].blocked).unwrap_or(lines.len());
        match blocked.mode {
            BlockedChat::Hidden => {}
            BlockedChat::Greyed => rows.extend((i..end).map(|k| (k, 0))),
            BlockedChat::Collapsed if blocked.opened.contains(&(first + i as u64)) => rows.extend((i..end).map(|k| (k, 0))),
            BlockedChat::Collapsed if !searching => rows.push((i, end - i)),
            BlockedChat::Collapsed => {}
        }
        i = end;
    }
    rows
}

/// The virtual transcript resolves the requested player after its row grows.
/// `closing` is the room the player it replaces still takes in this pass: when
/// that one is above in the same message, the new one moves up by as much.
pub(super) fn reveal_player(ui: &egui::Ui, rect: egui::Rect, closing: Option<egui::Rect>) {
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("chat_player_reveal"), (pass, rect, closing)));
}

#[derive(Default)]
pub struct View {
    token: u64,
    revision: u64,
    len: usize,
    /// Next sequence number at the last sync (independent of filtering).
    next: u64,
    width: f32,
    filter: String,
    find: String,
    layout: Layout,
    /// Emotes join their sender's group in the Aurora layout (Preferences >
    /// Chat), as asked for the next sync and as the rows were built.
    group_emotes: bool,
    grouped_emotes: bool,
    first_unread: Option<u64>,
    /// The blocked lines' mode and how many folds were opened.
    blocked: (crate::settings::BlockedChat, usize),
    today: (i64, i64, i64),
    rows: Vec<Row>,
    /// Measured height and look of the lines, by number, for this width
    /// and these texts.
    heights: HashMap<u64, (f32, Look)>,
    /// Heights the rows stood with before the last layout change (another
    /// width, filter, find text or look), measured or still estimated, used
    /// until they are measured again (#6074).
    estimates: HashMap<u64, f32>,
    total: f32,
    /// The content's height at the last `show`: the scroll area's, whose
    /// end it sticks to.
    shown_height: f32,
    /// The viewport's height at that `show`.
    shown_view: f32,
    /// Where the viewport's top stood at the last `show` when the rows were
    /// placed against the end: the scroll area is still there when the
    /// window got shorter (its bottom then short of the end) and nobody
    /// scrolled.
    anchored_top: Option<f32>,
    /// Stable line number and the expanded player's bounds within its row.
    player_reveal: Option<(u64, std::ops::Range<f32>)>,
    /// The row whose music player last expanded. Its cached height can
    /// outlive the player when the row scrolls out of sight.
    player_row: Option<u64>,
    /// How far the viewport's bottom stood above the end at the last `show`
    /// (0 against the end).
    below: f32,
    /// The number after the last line when the reader left the end: the
    /// lines from it on came in since (`latest.rs` counts them).
    left_end: Option<u64>,
    /// Bottom alignment last used by a short workspace conversation.
    lift: f32,
    /// A menu holds this alignment while new rows continue below it.
    paused: Option<Pause>,
    /// Closing a menu at the live end places rows there in the same frame;
    /// the scroll area receives the finite content height after layout.
    resume_following: bool,
    /// A live line of ours was appended since the last sync. The end is
    /// followed on the next real frame, once no menu holds the view (#5590).
    own_send: bool,
    /// Visible row positions relative to the viewport's top, for holding
    /// the selected message when an older New marker moves away.
    positions: Vec<(u64, f32)>,
    unmeasured: usize,
    /// Rows matching the find text, as indices of `rows`.
    hits: Vec<usize>,
    /// Row to bring in sight at the next `show`.
    scroll_to: Option<usize>,
}

struct Pause {
    lift: f32,
    following: bool,
    anchor: Option<(u64, f32)>,
}

/// Case-insensitive search of `needle` (already lowercase) in `hay`: the
/// byte ranges of `hay` that match, without overlap.
pub fn find_ci(hay: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut start = 0;
    while let Some(c) = hay[start..].chars().next() {
        match match_at(&hay[start..], needle) {
            Some(len) => {
                out.push(start..start + len);
                start += len;
            }
            None => start += c.len_utf8(),
        }
    }
    out
}

/// Bytes at the start of `hay` whose lowercase is `needle`, if any.
fn match_at(hay: &str, needle: &str) -> Option<usize> {
    let mut want = needle.chars();
    for (i, c) in hay.char_indices() {
        for l in c.to_lowercase() {
            if want.next() != Some(l) {
                return None;
            }
        }
        if want.as_str().is_empty() {
            return Some(i + c.len_utf8());
        }
    }
    None
}

/// A line matches a text when its message or its sender contains it.
pub fn matches(line: &ChatLine, needle: &str) -> bool {
    !find_ci(&line.text, needle).is_empty() || !find_ci(&line.from, needle).is_empty()
}

/// Messages from the same sender within this many seconds share one header.
const GROUP_SECONDS: u64 = 300;
/// The same in Aurora's workspace, where an author's messages group over
/// seven minutes.
const WORKSPACE_GROUP_SECONDS: u64 = 420;

/// Works out the look of each line from the one shown before it.
pub struct Grouping<'a> {
    prev: Option<&'a ChatLine>,
    prev_day: Option<Slt>,
    today: Slt,
    layout: Layout,
    group_emotes: bool,
}

/// An emote ("/me waves") is said by its sender's name: in Aurora's
/// workspace it stands alone, with its own head, unless Preferences > Chat
/// groups emotes with the sender's messages.
fn is_emote(line: &ChatLine) -> bool {
    line.text.starts_with("/me ") || line.text.starts_with("/me'")
}

impl<'a> Grouping<'a> {
    #[cfg(test)]
    pub fn new(today: Slt) -> Grouping<'a> {
        Grouping::with(today, Layout::Classic)
    }

    pub fn with(today: Slt, layout: Layout) -> Grouping<'a> {
        Grouping {
            prev: None,
            prev_day: None,
            today,
            layout,
            group_emotes: false,
        }
    }

    /// Emotes go through the same sender and time checks as the other
    /// lines in the Aurora layout, instead of standing alone.
    pub fn grouping_emotes(mut self, on: bool) -> Grouping<'a> {
        self.group_emotes = on;
        self
    }

    pub fn look(&mut self, line: &'a ChatLine) -> Look {
        let mut look = Look::default();
        if line.time != std::time::UNIX_EPOCH {
            let day = Slt::of(line.time);
            if !day.same_day(self.prev_day.as_ref().unwrap_or(&self.today)) {
                look.marker = Some((day.year, day.month, day.day));
                self.prev = None;
            }
            self.prev_day = Some(day);
        }
        if line.kind.is_notice() {
            self.prev = None;
            return look;
        }
        if matches!(self.layout, Layout::Plain { .. }) {
            // every plain text line names its sender: none opens a group
            // (FSChatHistory::appendMessage writes the name on each line
            // with PlainTextChatHistory)
            self.prev = Some(line);
            return look;
        }
        let (gap, emotes_alone) = match self.layout {
            Layout::Classic | Layout::Plain { .. } => (GROUP_SECONDS, false),
            // Compact names the sender on every row, so an emote there already
            // reads as part of the run: grouping it would only drop a 2 px gap.
            Layout::Aurora => (WORKSPACE_GROUP_SECONDS, !self.group_emotes),
            Layout::Compact => (WORKSPACE_GROUP_SECONDS, true),
        };
        let emote = emotes_alone && is_emote(line);
        look.header = emote
            || match self.prev {
                Some(p) => {
                    p.source != line.source
                        || p.kind.is_own() != line.kind.is_own()
                        // the SHOUTS / WHISPERS tag is the header's: a line
                        // said at another volume opens its own (#1323)
                        || p.kind.volume() != line.kind.volume()
                        // an object's script errors under their own warning
                        // sign, apart from what it says (#1263)
                        || super::object_row::script_error(p) != super::object_row::script_error(line)
                        || p.origin != line.origin
                        || p.from != line.from
                        || line.time.duration_since(p.time).map(|d| d.as_secs() > gap).unwrap_or(true)
                }
                None => true,
            };
        // the line after an emote opens a group of its own too
        self.prev = (!emote).then_some(line);
        look
    }
}

/// The look that decides a row's height: the "New" line is drawn over the
/// space already there, so it changes none (#5335).
fn height_look(look: Look) -> Look {
    Look { new: false, ..look }
}

/// Height of a row before it is measured.
fn estimate(line: &ChatLine, look: Look, width: f32) -> f32 {
    let per_row = (width / 7.0).max(8.0);
    let rows = line
        .text
        .split('\n')
        .map(|l| (l.chars().count() as f32 / per_row).ceil().max(1.0))
        .sum::<f32>();
    rows * 18.0 + if look.header { 36.0 } else { 0.0 } + if look.marker.is_some() { 22.0 } else { 0.0 } + GAP
}

/// The viewport's top on screen. The scroll area rounds its content's
/// origin (`rect`, egui's `content_max_rect`) to the pixel, not its offset:
/// `rect.top() + viewport.top()` is up to half a pixel off the area's top,
/// by an amount that changes with every fractional offset. Rows placed from
/// it bobbed by a pixel on each frame that measured rows out of sight (a
/// conversation just opened: the human's report of 2026-11-17). The area
/// clips its content to its exact top; that one is used when it is the
/// same place (a window pushed past the screen's top clips higher).
fn exact_top(ui: &egui::Ui, rect: egui::Rect, viewport: egui::Rect) -> f32 {
    let rounded = rect.top() + viewport.top();
    let clip = ui.clip_rect().top();
    if (clip - rounded).abs() <= 0.5 / ui.pixels_per_point() + 0.01 {
        clip
    } else {
        rounded
    }
}

/// `y` on the nearest physical pixel: a row stands on whole pixels, like
/// the scroll area's own content, and on the same one as long as its exact
/// place does not move.
fn snap(y: f32, pixels_per_point: f32) -> f32 {
    (y * pixels_per_point).round() / pixels_per_point
}

impl View {
    /// Rows matching the find text (indices for `row` and `scroll_to`).
    pub fn hits(&self) -> &[usize] {
        &self.hits
    }

    pub fn row(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }

    pub fn is_filtered(&self) -> bool {
        !self.filter.is_empty()
    }

    /// Bring a row in sight at the next `show`.
    pub fn scroll_to(&mut self, row: usize) {
        self.scroll_to = Some(row);
    }

    /// How far the end of the conversation was under the viewport at the
    /// last `show`.
    pub fn below(&self) -> f32 {
        self.below
    }

    pub(super) fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub(super) fn next(&self) -> u64 {
        self.next
    }

    /// Hold the viewport, including a short conversation's bottom padding.
    /// Resume following only if the reader was at the end before the menu.
    pub(super) fn pause(&mut self, paused: bool, selected: Option<u64>) -> bool {
        if paused {
            if self.paused.is_none() {
                self.paused = Some(Pause {
                    lift: self.lift,
                    following: self.below <= 1.0,
                    anchor: self
                        .positions
                        .iter()
                        .find(|(seq, _)| Some(*seq) == selected)
                        .or_else(|| self.positions.first())
                        .copied(),
                });
                self.left_end.get_or_insert(self.next);
                self.anchored_top = None;
            }
            false
        } else {
            let resume = self.paused.take().is_some_and(|p| p.following);
            self.resume_following |= resume;
            self.resume_following
        }
    }

    /// Remember a live line of ours appended since the last sync. On a real
    /// frame, with no menu holding the conversation, follow the end again
    /// (#5590), as Firestorm does at the end of
    /// `FSChatHistory::appendMessage` (indra/newview/fschathistory.cpp):
    /// "automatically scroll to end when receiving chat from myself"
    /// (`if (from_me) setCursorAndScrollToEnd()`). Someone else's line, a
    /// notice, and a line read from a log leave the reader where they
    /// scrolled. True when this frame should put the scroll offset back on
    /// the end.
    pub(super) fn note_own_send(&mut self, lines: &VecDeque<ChatLine>, clock: LineClock, apply: bool) -> bool {
        self.observe_own_send(lines, clock);
        if !apply || self.paused.is_some() {
            return false;
        }
        if self.own_send {
            self.own_send = false;
            self.resume_following = true;
            true
        } else {
            false
        }
    }

    fn observe_own_send(&mut self, lines: &VecDeque<ChatLine>, clock: LineClock) {
        // A new list, or a view that has not synced yet: the lines already
        // there are not a send.
        if self.token == 0 || self.token != clock.token {
            self.own_send = false;
            return;
        }
        let end = clock.first.saturating_add(lines.len() as u64);
        if end <= self.next || self.next < clock.first {
            return;
        }
        let start = (self.next - clock.first) as usize;
        if lines
            .iter()
            .skip(start)
            .any(|line| line.kind.is_own() && line.origin == Origin::Live)
        {
            self.own_send = true;
        }
    }

    /// The rows that came in since the reader left the end, among those
    /// `keep` takes (by line index).
    pub fn arrived(&self, first: u64, keep: impl Fn(usize) -> bool) -> usize {
        let Some(from) = self.left_end else {
            return 0;
        };
        let start = self.rows.partition_point(|r| first + (r.line as u64) < from);
        self.rows[start..].iter().filter(|r| keep(r.line)).count()
    }

    /// Whether emotes join their sender's group in the Aurora layout;
    /// the rows follow at the next `sync`.
    pub fn set_group_emotes(&mut self, on: bool) {
        self.group_emotes = on;
    }

    /// Bring the rows up to date with the conversation. True when the set
    /// of rows matching the find text may have changed.
    pub fn sync(&mut self, s: &Source, width: f32) -> bool {
        let today = today();
        let today_key = (today.year, today.month, today.day);
        // heights hold for a width and for the texts that change the looks
        // (the filter) or split the labels (the find highlight)
        let layout_changed = self.token != s.clock.token
            || self.width != width
            || self.filter != s.filter
            || self.find != s.find
            || self.layout != s.layout
            || self.blocked != (s.blocked.mode, s.blocked.opened.len())
            || self.grouped_emotes != self.group_emotes;
        if !layout_changed
            && self.revision == s.clock.revision
            && self.len == s.lines.len()
            && self.today == today_key
            && self.first_unread == s.first_unread
        {
            return false;
        }
        if layout_changed {
            let same_lines = self.token == s.clock.token;
            let old = std::mem::take(&mut self.heights);
            let mut estimates = std::mem::take(&mut self.estimates);
            if same_lines {
                // Every row keeps the height it stood with, measured or
                // still an estimate, so the rows above the reader stay where
                // they were until they are measured again, each correction
                // then moving the offset with it (`shift_above`). Taken from
                // the measured ones alone, the rows not measured since the
                // last width fell back to `estimate`: a window dragged across
                // fractional pixels (its width a pixel off every few frames)
                // or resized replaced the whole history above the viewport by
                // rough guesses at once, and the reader's place jumped
                // (#6074, #5807).
                estimates.extend(old.into_iter().map(|(k, (h, _))| (k, h)));
                let old_first = self.next - self.len as u64;
                estimates.extend(self.rows.iter().map(|r| (old_first + r.line as u64, r.h)));
            } else {
                estimates.clear();
            }
            self.estimates = estimates;
        }
        self.token = s.clock.token;
        self.revision = s.clock.revision;
        self.len = s.lines.len();
        self.next = s.clock.first + self.len as u64;
        self.width = width;
        s.filter.clone_into(&mut self.filter);
        s.find.clone_into(&mut self.find);
        self.layout = s.layout;
        self.blocked = (s.blocked.mode, s.blocked.opened.len());
        self.grouped_emotes = self.group_emotes;
        self.first_unread = s.first_unread;
        self.today = today_key;

        let first = s.clock.first;
        self.rows.clear();
        self.hits.clear();
        self.unmeasured = 0;
        let mut grouping = Grouping::with(today, s.layout).grouping_emotes(self.group_emotes);
        let (shown, folds): (Vec<usize>, Vec<usize>) = blocked_rows(s.lines, first, s.blocked, !s.filter.is_empty())
            .into_iter()
            .filter(|&(i, _)| s.filter.is_empty() || matches(&s.lines[i], s.filter))
            .unzip();
        let mut looks: Vec<Look> = shown
            .iter()
            .zip(&folds)
            .map(|(&i, &folded)| {
                let mut look = grouping.look(&s.lines[i]);
                if folded > 0 {
                    // a fold stands alone, as a notice: no head, and the
                    // line after it opens its own
                    look.header = false;
                    grouping.prev = None;
                }
                look
            })
            .collect();
        mark_tails(&mut looks, |k| folds[k] > 0 || s.lines[shown[k]].kind.is_notice());
        if let Some(look) = looks.first_mut() {
            look.first = true;
        }
        if let Some(seq) = s.first_unread
            && let Some(k) = shown.iter().position(|&i| first + i as u64 == seq)
            && k > 0
        {
            // (above the very first line it would say nothing)
            looks[k].new = true;
        }
        let mut y = 0.0;
        for ((&i, look), folded) in shown.iter().zip(looks).zip(folds) {
            let line = &s.lines[i];
            let seq = first + i as u64;
            let (h, measured) = match self.heights.get(&seq) {
                // A row whose look changed (a date over it as the day ends,
                // no longer the last of its group) keeps the height it stood
                // with until it is measured again, which then moves the
                // offset by the difference (`shift_above`). The guess used
                // when `estimates` had none moved what is read under it for
                // good.
                Some(&(h, l)) => (h, l == height_look(look)),
                None => (
                    self.estimates.get(&seq).copied().unwrap_or_else(|| estimate(line, look, width)),
                    false,
                ),
            };
            self.unmeasured += usize::from(!measured);
            let hit = folded == 0 && !s.find.is_empty() && matches(line, s.find);
            if hit {
                self.hits.push(self.rows.len());
            }
            self.rows.push(Row {
                line: i,
                look,
                hit,
                folded,
                y,
                h,
                measured,
            });
            y += h;
        }
        self.total = y;
        // forget the lines the bound dropped
        if self.heights.len() > self.rows.len() * 2 + 64 {
            self.heights.retain(|&seq, _| seq >= first);
        }
        if self.estimates.len() > self.rows.len() * 2 + 64 {
            self.estimates.retain(|&seq, _| seq >= first);
        }
        true
    }

    fn seq(&self, first: u64, row: usize) -> u64 {
        first + self.rows[row].line as u64
    }

    /// Record the measured height of a row; returns the change.
    fn set_height(&mut self, first: u64, row: usize, h: f32) -> f32 {
        let seq = self.seq(first, row);
        let r = &mut self.rows[row];
        let delta = h - r.h;
        if !r.measured {
            r.measured = true;
            self.unmeasured -= 1;
        }
        r.h = h;
        self.heights.insert(seq, (h, height_look(r.look)));
        delta
    }

    fn reflow(&mut self, from: usize) {
        let mut y = match from.checked_sub(1).and_then(|i| self.rows.get(i)) {
            Some(r) => r.y + r.h,
            None => 0.0,
        };
        for r in &mut self.rows[from..] {
            r.y = y;
            y += r.h;
        }
        self.total = y;
    }

    /// Lay out a row without painting it, when its height is not known.
    /// Returns how much its height changed.
    fn measure(&mut self, ui: &mut egui::Ui, first: u64, i: usize, draw: &mut dyn FnMut(&mut egui::Ui, &Row, bool)) -> f32 {
        let row = self.rows[i];
        if row.measured {
            return 0.0;
        }
        // anywhere: nothing is painted
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(self.width, row.h));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("conv_measure", first + row.line as u64))
                .max_rect(rect)
                .invisible(),
        );
        draw(&mut child, &row, false);
        let h = child.min_rect().height() + GAP;
        self.set_height(first, i, h)
    }

    /// Lay out the rows in sight in a scroll area's content `ui`, whose
    /// visible part is `viewport` (content coordinates). `draw` draws one
    /// row in the Ui it is given (`painted` false: measuring only).
    ///
    /// The scroll area moves itself in the same frame so that the next one
    /// shows the same rows at the same place, or the end at the end of the
    /// conversation: it must not animate its scrolls (`animated(false)`),
    /// which would put that off to the next frame. Returns the response of
    /// the content under the rows: it takes the clicks and the drags (a
    /// text selection, `select.rs`), which then never move the window.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        viewport: egui::Rect,
        first: u64,
        draw: &mut dyn FnMut(&mut egui::Ui, &Row, bool),
    ) -> egui::Response {
        let width = self.width;
        // at the end of the conversation the scroll area follows its growth
        // by itself (stick to bottom), a frame late: the rows are placed
        // against the bottom here instead, no correction to add
        let at_end = self.resume_following
            || (self.paused.is_none()
                && (viewport.bottom() >= self.shown_height - 1.0 || self.anchored_top.is_some_and(|t| viewport.top() > t - 1.0)));
        let player_reveal = if ui.is_sizing_pass() {
            None
        } else {
            self.player_reveal.take().and_then(|(seq, bounds)| {
                let index = self.rows.iter().position(|row| first + row.line as u64 == seq)?;
                Some((index, bounds))
            })
        };
        let scroll_to = self.scroll_to.take().filter(|&t| t < self.rows.len());
        let target = player_reveal.as_ref().map(|(row, _)| *row).or(scroll_to);
        let anchored = at_end && target.is_none();

        // ---- heights that must be exact before anything is placed: the
        // rows in sight (laid out this frame anyway) and, around a row to
        // bring in sight, a viewport's height on each side. Then the others,
        // outward from the viewport, within the frame's budget.
        let mut shift_above = 0.0;
        if let Some((next, _)) = &player_reveal {
            let seq = self.seq(first, *next);
            if let Some(previous) = self.player_row.replace(seq).filter(|&previous| previous != seq)
                && let Some(index) = self.rows.iter().position(|row| first + row.line as u64 == previous)
            {
                // The previous player may be far outside the measured area.
                // Collapse its cached row before positioning the next player.
                let row = &mut self.rows[index];
                let above = row.y + row.h <= viewport.top();
                if row.measured {
                    row.measured = false;
                    self.unmeasured += 1;
                }
                let delta = self.measure(ui, first, index, draw);
                if above {
                    shift_above += delta;
                }
                if delta != 0.0 {
                    self.reflow(index);
                }
            }
        }
        if anchored && self.unmeasured > 0 {
            // the rows a viewport's height up from the end: exact, as the
            // rows above them no longer place them
            let (mut i, mut up, mut dirty_from) = (self.rows.len(), 0.0, usize::MAX);
            while i > 0 && up < viewport.height() {
                i -= 1;
                if self.measure(ui, first, i, draw) != 0.0 {
                    dirty_from = i;
                }
                up += self.rows[i].h;
            }
            if dirty_from != usize::MAX {
                self.reflow(dirty_from);
            }
        }
        if self.unmeasured > 0 {
            let started = Instant::now();
            let top = self.rows.partition_point(|r| r.y + r.h <= viewport.top());
            let bottom = self.rows.partition_point(|r| r.y < viewport.bottom());
            let mut dirty_from = usize::MAX;
            let mut note = |i: usize, delta: f32| {
                if delta != 0.0 {
                    dirty_from = dirty_from.min(i);
                    if i < top {
                        shift_above += delta;
                    }
                }
            };
            let around = match target {
                Some(t) => {
                    let y = self.rows[t].y;
                    let reach = viewport.height();
                    self.rows.partition_point(|r| r.y < y - reach)..self.rows.partition_point(|r| r.y <= y + reach)
                }
                None => 0..0,
            };
            for i in (top..bottom).chain(around) {
                let delta = self.measure(ui, first, i, draw);
                note(i, delta);
            }
            let (mut up, mut down, mut rows) = (top, bottom, 0);
            while self.unmeasured > 0 && (up > 0 || down < self.rows.len()) {
                let mut measured = false;
                if up > 0 {
                    up -= 1;
                    measured |= !self.rows[up].measured;
                    let delta = self.measure(ui, first, up, draw);
                    note(up, delta);
                }
                if down < self.rows.len() {
                    measured |= !self.rows[down].measured;
                    let delta = self.measure(ui, first, down, draw);
                    note(down, delta);
                    down += 1;
                }
                if measured {
                    rows += 1;
                    if budget_spent(started, rows) {
                        break;
                    }
                }
            }
            if dirty_from != usize::MAX {
                self.reflow(dirty_from);
            }
            if self.unmeasured > 0 {
                ui.ctx().request_repaint();
            }
        }

        // ---- the content takes its whole height; rows are placed in it.
        // What changed above the viewport is not applied to this frame's
        // positions: the scroll offset follows at the next one.
        // at least the height in sight: a short conversation's empty dark
        // area under its lines selects too, never moves the window
        let height = (self.total + self.paused.as_ref().map_or(0.0, |p| p.lift)).max(viewport.height());
        // Measuring a variable number of rows advances egui's auto ids.
        // The menu and selection must keep the same owner on every frame.
        let (_, rect) = ui.allocate_space(egui::vec2(width, height));
        let content = ui.interact(rect, ui.scope_id().with("conv_content"), egui::Sense::click_and_drag());
        // Aurora's workspace keeps a short conversation against the field,
        // as a chat does: its lines start from the bottom
        let lift = self.paused.as_ref().map_or_else(
            || {
                if self.layout.workspace() {
                    (height - self.total).max(0.0)
                } else {
                    0.0
                }
            },
            |p| p.lift,
        );
        if !ui.is_sizing_pass() {
            self.lift = lift;
        }
        // How far the end moved, for a view that follows it: by what the
        // content gained and by what the viewport lost. The Legacy lines'
        // head is a few points taller with the region's name under the
        // title, a name unknown from a teleport to the new region's
        // handshake: the lines got shorter as it came back, and a line that
        // arrived in that same frame moved the offset by its own height
        // only, short of the end, where the next frame took the reader for
        // scrolled up for good (#4197). LLTextBase::reshape
        // (indra/llui/lltextbase.cpp) goes back to the bottom for the same
        // reason.
        let end = height - viewport.height();
        let last_end = self.shown_height - self.shown_view;
        // (up to a point short of the end still follows it, and stays that
        // short: a slow wheel leaves the end a fraction of a point at a time)
        let short = (last_end - viewport.top()).max(0.0);
        let short_now = short.min((self.shown_height - viewport.bottom()).max(0.0));
        let end_moved = end - short_now - (last_end - short);
        // (not a window's sizing pass, laid out in another area)
        if !ui.is_sizing_pass() {
            (self.shown_height, self.shown_view) = (height, viewport.height());
        }
        // Moving the New marker or measuring an earlier row must not move
        // the menu's target. Keep a surviving visible row at its old screen
        // position; never retain the transcript itself after eviction.
        let correction = self
            .paused
            .as_ref()
            .and_then(|p| p.anchor)
            .and_then(|(seq, y)| {
                self.rows
                    .iter()
                    .find(|r| first + r.line as u64 == seq)
                    .map(|r| r.y + lift - y - viewport.top())
            })
            .unwrap_or(shift_above);
        // (not a window's sizing pass: it scrolls an area of its own, at its
        // top)
        if !ui.is_sizing_pass() {
            if anchored {
                (self.below, self.left_end) = (0.0, None);
            } else {
                // where the viewport stands once corrected: rows still
                // measured above it would otherwise count as distance
                self.below = (height - viewport.bottom() - correction).max(0.0);
                self.left_end.get_or_insert(first + self.len as u64);
            }
        }
        // the content's top on screen, unrounded: rows are placed from it
        let origin = exact_top(ui, rect, viewport) - viewport.top();
        let (base, view_top) = if anchored {
            // the viewport's top once at the end, where the scroll area
            // will be at the next frame, less the fraction of a point a
            // slow wheel already took: drawn as it goes, not all at once
            // when the view leaves the end
            (
                origin + lift + viewport.top() - (end - short_now),
                self.total - viewport.height() - short_now,
            )
        } else {
            (origin + lift - correction, viewport.top() + correction)
        };
        if !ui.is_sizing_pass() {
            self.anchored_top = anchored.then_some(end);
        }
        let ppp = ui.pixels_per_point();
        let view_bottom = view_top + viewport.height();
        if let Some(r) = target.and_then(|t| self.rows.get(t)) {
            // at once: an animated scroll would run over the corrections of
            // the offset made while rows are measured
            let (bounds, align) = match player_reveal {
                Some((_, bounds)) => {
                    // Keep the full player clear of the edges of the resettled transcript.
                    let align = if bounds.end - bounds.start > ui.clip_rect().height() {
                        egui::Align::Min
                    } else {
                        egui::Align::Center
                    };
                    (bounds, align)
                }
                None => (0.0..r.h, egui::Align::Center),
            };
            let y = base + r.y;
            let to = egui::Rect::from_min_max(egui::pos2(rect.left(), y + bounds.start), egui::pos2(rect.right(), y + bounds.end));
            ui.scroll_to_rect_animation(to, Some(align), egui::style::ScrollAnimation::none());
        }
        let mut i = self.rows.partition_point(|r| r.y + r.h <= view_top);
        let mut changed_from = usize::MAX;
        let real_pass = !ui.is_sizing_pass();
        let mut positions = if real_pass {
            std::mem::take(&mut self.positions)
        } else {
            Vec::new()
        };
        positions.clear();
        while i < self.rows.len() && self.rows[i].y < view_bottom {
            let row = self.rows[i];
            let top = base + row.y;
            let row_rect = egui::Rect::from_min_size(egui::pos2(rect.left(), snap(top, ppp)), egui::vec2(width, row.h));
            if real_pass && row_rect.intersects(ui.clip_rect()) {
                positions.push((first + row.line as u64, top - origin - viewport.top()));
            }
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(ui.scope_id().with(("conv_row", first + row.line as u64)))
                    .max_rect(row_rect),
            );
            draw(&mut child, &row, true);
            if real_pass
                && let Some((pass, mut rect, closing)) = ui.ctx().data_mut(|data| {
                    let id = egui::Id::unique("chat_player_reveal");
                    let request = data.get_temp::<(u64, egui::Rect, Option<egui::Rect>)>(id);
                    if request.is_some() {
                        data.remove::<(u64, egui::Rect, Option<egui::Rect>)>(id);
                    }
                    request
                })
                && pass == ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT)
            {
                if let Some(closing) = closing
                    && closing.top() >= row_rect.top()
                    && closing.bottom() <= rect.top()
                {
                    rect = rect.translate(egui::vec2(0.0, -closing.height()));
                }
                self.player_reveal = Some((
                    first + row.line as u64,
                    (rect.top() - row_rect.top())..(rect.bottom() - row_rect.top()),
                ));
                ui.ctx().request_repaint();
            }
            let h = child.min_rect().height() + GAP;
            if (h - row.h).abs() > 0.25 || !row.measured {
                self.set_height(first, i, h);
                changed_from = changed_from.min(i);
            }
            i += 1;
        }
        if changed_from != usize::MAX {
            // a row in sight changed (a name arrived, an emoji loaded): the
            // rows under it take their place at the next frame
            self.reflow(changed_from);
            ui.ctx().request_repaint();
        }
        if real_pass {
            self.positions = positions;
            self.resume_following = false;
        }
        // The offset moves before the scroll area applies this frame's
        // wheel, which it then measures from the right place. Left to the
        // next frame (or, at the end, to the area following the end), the
        // wheel was clamped to the shrunken content first: rows measured
        // above the end lost their too-tall estimates, 90 points a frame
        // on a slow machine, and a 250-point wheel kept only 5 of them.
        // (at the end: by how far it moved, not to an offset taken from
        // `viewport`, which egui's spring back from past the end may
        // already have moved)
        // (with a row to bring in sight, its scroll is measured from the
        // rows as drawn, the correction included)
        let to = if anchored { end_moved } else { correction };
        if to.abs() > 0.001 {
            ui.scroll_with_delta_animation(egui::vec2(0.0, -to), egui::style::ScrollAnimation::none());
        }
        content
    }

    /// The lines shown, in order: their index in the conversation.
    pub fn lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().map(|r| r.line)
    }

    /// The lines whose text is shown, for a copy: never what a fold hides.
    pub fn shown_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().filter(|r| r.folded == 0).map(|r| r.line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{ChatKind, Origin};
    use aurora_net::ChatType;
    use std::time::UNIX_EPOCH;

    fn line(from: &str, text: &str, secs: u64) -> ChatLine {
        ChatLine {
            time: UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs),
            from: from.into(),
            text: text.into(),
            kind: ChatKind::Im,
            source: uuid::Uuid::from_u128(from.len() as u128),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        }
    }

    /// Nova, Violet three times, Nova, Violet, Nova (Violet blocked).
    fn with_blocked() -> VecDeque<ChatLine> {
        let mut lines = VecDeque::new();
        for (n, from) in ["Nova", "Violet", "Violet", "Violet", "Nova", "Violet", "Nova"]
            .into_iter()
            .enumerate()
        {
            let mut l = line(from, &format!("line {n}"), n as u64);
            l.blocked = from == "Violet";
            lines.push_back(l);
        }
        lines
    }

    #[test]
    fn hidden_blocked_lines_leave_no_row() {
        let rows = blocked_rows(&with_blocked(), 10, Blocked::default(), false);
        assert_eq!(rows, [(0, 0), (4, 0), (6, 0)]);
    }

    #[test]
    fn greyed_blocked_lines_are_rows_of_their_own() {
        let none = BTreeSet::new();
        let greyed = Blocked {
            mode: crate::settings::BlockedChat::Greyed,
            opened: &none,
        };
        let rows = blocked_rows(&with_blocked(), 10, greyed, false);
        assert_eq!(rows, (0..7).map(|i| (i, 0)).collect::<Vec<_>>());
    }

    #[test]
    fn collapsed_blocked_lines_fold_by_run_until_opened() {
        let lines = with_blocked();
        let mut opened = BTreeSet::new();
        let folded = |opened: &BTreeSet<u64>, searching| {
            let blocked = Blocked {
                mode: crate::settings::BlockedChat::Collapsed,
                opened,
            };
            blocked_rows(&lines, 10, blocked, searching)
        };
        // one row for each run of consecutive lines, with its count
        assert_eq!(folded(&opened, false), [(0, 0), (1, 3), (4, 0), (5, 1), (6, 0)]);
        // a search never finds what a fold hides
        assert_eq!(folded(&opened, true), [(0, 0), (4, 0), (6, 0)]);
        // Show opens that run alone, its lines then drawn (greyed)
        opened.insert(11);
        assert_eq!(folded(&opened, false), [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (6, 0)]);
    }

    #[test]
    fn a_fold_stands_alone_and_its_text_is_never_copied() {
        let lines = with_blocked();
        let clock = LineClock::default();
        let none = BTreeSet::new();
        let mut view = View::default();
        view.sync(
            &Source {
                lines: &lines,
                clock,
                filter: "",
                find: "line 2",
                layout: Layout::Aurora,
                first_unread: None,
                blocked: Blocked {
                    mode: crate::settings::BlockedChat::Collapsed,
                    opened: &none,
                },
            },
            300.0,
        );
        let folds: Vec<usize> = view.rows.iter().map(|r| r.folded).collect();
        assert_eq!(folds, [0, 3, 0, 1, 0]);
        // no head on the fold, and Nova's line after it opens hers again
        assert!(!view.rows[1].look.header && view.rows[2].look.header);
        // the find bar's text is in the fold: no hit
        assert!(view.hits.is_empty());
        assert_eq!(view.shown_lines().collect::<Vec<_>>(), [0, 4, 6]);
    }

    #[test]
    fn case_insensitive_search() {
        assert_eq!(find_ci("Hello hello HELLO", "hello"), [0..5, 6..11, 12..17]);
        assert_eq!(find_ci("Ça va, ÇA VA ?", "ça va"), [0..6, 8..14]);
        assert_eq!(find_ci("aaa", "aa"), vec![0..2]);
        assert!(find_ci("abc", "").is_empty());
        assert!(find_ci("abc", "abcd").is_empty());
        assert_eq!(find_ci("猫と犬", "と"), vec![3..6]);
        // a letter whose lowercase is longer than itself
        assert_eq!(find_ci("İstanbul", "i\u{307}st"), vec![0..4]);
        assert!(find_ci("x", "y").is_empty());
    }

    #[test]
    fn headers_and_day_markers() {
        let day = 86_400;
        let lines = [
            line("Jane", "one", 0),
            line("Jane", "two", 60),
            line("Jane", "much later", 60 + GROUP_SECONDS + 1),
            line("Bob", "hi", 60 + GROUP_SECONDS + 2),
            line("Bob", "next day", 3 * day),
        ];
        let today = Slt::of(lines[4].time);
        let mut g = Grouping::new(today);
        let looks: Vec<Look> = lines.iter().map(|l| g.look(l)).collect();
        // the first line is of another day than today: a marker
        assert!(looks[0].marker.is_some() && looks[0].header);
        assert_eq!(looks[1], Look::default());
        assert!(looks[2].header && looks[2].marker.is_none());
        assert!(looks[3].header);
        // today's lines get a marker when they follow another day's
        assert!(looks[4].marker.is_some() && looks[4].header);
        // a conversation of today only has no marker
        let mut g = Grouping::new(today);
        assert_eq!(g.look(&lines[4]).marker, None);
        // history and new lines of the same sender do not share a header
        let mut old = line("Jane", "old", 0);
        old.origin = Origin::Log;
        let new = line("Jane", "new", 10);
        let mut g = Grouping::new(Slt::of(old.time));
        assert!(g.look(&old).header);
        assert!(g.look(&new).header);
        // an object's script errors open a group of their own, under their
        // warning sign, and what it says next opens the next (#1263)
        let object = |text: &str, secs, kind| ChatLine {
            kind: ChatKind::Object(kind),
            ..line("Demo HUD", text, secs)
        };
        let said = [
            object("ready", 0, aurora_net::ChatType::OwnerSay),
            object("error", 1, aurora_net::ChatType::Debug),
            object("error again", 2, aurora_net::ChatType::Debug),
            object("ready", 3, aurora_net::ChatType::OwnerSay),
        ];
        let mut g = Grouping::new(Slt::of(said[0].time));
        let headers: Vec<bool> = said.iter().map(|l| g.look(l).header).collect();
        assert_eq!(headers, [true, true, false, true]);
    }

    /// Aurora's workspace groups an author's messages within seven
    /// minutes, and an emote stands alone.
    #[test]
    fn the_workspace_groups_by_author_within_seven_minutes() {
        let lines = [
            line("Jane", "one", 0),
            line("Jane", "six minutes later", 360),
            line("Jane", "/me waves", 370),
            line("Jane", "after the emote", 380),
            line("Jane", "eight minutes later", 380 + 480),
        ];
        let today = Slt::of(lines[0].time);
        let looks: Vec<bool> = {
            let mut g = Grouping::with(today, Layout::Aurora);
            lines.iter().map(|l| g.look(l).header).collect()
        };
        assert_eq!(looks, [true, false, true, true, true]);
        // the tabs keep five minutes and emotes in their group
        let mut g = Grouping::new(today);
        let classic: Vec<bool> = lines.iter().map(|l| g.look(l).header).collect();
        assert_eq!(classic, [true, true, false, false, true]);
    }

    /// The plain text lines (PlainTextChatHistory) name their sender on
    /// each line: none opens a header, yet the day still changes.
    #[test]
    fn plain_text_lines_open_no_header() {
        let lines = [
            line("Jane", "one", 0),
            line("Bob", "two", 10),
            line("Bob", "/me waves", 20),
            line("Bob", "much later", 20 + 3 * 86_400),
        ];
        let today = Slt::of(lines[3].time);
        let mut g = Grouping::with(today, Layout::Plain { times: true });
        let looks: Vec<Look> = lines.iter().map(|l| g.look(l)).collect();
        assert!(looks.iter().all(|l| !l.header), "{looks:?}");
        assert!(looks[0].marker.is_some() && looks[1].marker.is_none());
        assert!(looks[3].marker.is_some(), "another day: its day line");
        assert!(!Layout::Plain { times: false }.workspace() && !Layout::Classic.workspace());
        assert!(Layout::Aurora.workspace() && Layout::Compact.workspace());
    }

    /// With emotes grouped (Preferences > Chat), an emote joins its
    /// sender's group in the Aurora layout and the next line goes on in it;
    /// another sender's emote and the time gap still open a group. Compact
    /// and the option off leave each emote alone.
    #[test]
    fn grouped_emotes_join_their_senders_group() {
        let lines = [
            line("Jane", "one", 0),
            line("Jane", "/me waves", 10),
            line("Jane", "after the emote", 20),
            line("Bob", "/me nods", 30),
            line("Bob", "/me' s hat falls", 40),
            line("Bob", "/me laughs", 40 + 480),
        ];
        let today = Slt::of(lines[0].time);
        let mut g = Grouping::with(today, Layout::Aurora).grouping_emotes(true);
        let looks: Vec<bool> = lines.iter().map(|l| g.look(l).header).collect();
        assert_eq!(looks, [true, false, false, true, false, true]);
        // Compact keeps its rows as they are: the option is the Aurora style's
        let mut g = Grouping::with(today, Layout::Compact).grouping_emotes(true);
        let compact: Vec<bool> = lines.iter().map(|l| g.look(l).header).collect();
        assert_eq!(compact, [true, true, true, true, true, true]);
        // off, the default: each emote and the line after it stand alone
        let mut g = Grouping::with(today, Layout::Aurora);
        let off: Vec<bool> = lines.iter().map(|l| g.look(l).header).collect();
        assert_eq!(off, [true, true, true, true, true, true]);
    }

    /// A whisper, then a shout, then a normal line of ours: each under its
    /// own header, which carries its tag (#1323).
    #[test]
    fn a_line_at_another_volume_opens_a_group() {
        let mut lines = [
            line("Me", "psst", 0),
            line("Me", "HEY", 10),
            line("Me", "hi", 20),
            line("Me", "again", 30),
        ];
        lines[0].kind = ChatKind::Own(ChatType::Whisper);
        lines[1].kind = ChatKind::Own(ChatType::Shout);
        lines[2].kind = ChatKind::OWN;
        lines[3].kind = ChatKind::OWN;
        let mut g = Grouping::with(Slt::of(lines[0].time), Layout::Aurora);
        let looks: Vec<bool> = lines.iter().map(|l| g.look(l).header).collect();
        assert_eq!(looks, [true, true, true, false]);
    }

    /// The first line unread when the conversation opened carries "New",
    /// unless it is the very first one.
    #[test]
    fn the_first_unread_line_is_marked_new() {
        let lines: VecDeque<ChatLine> = (0..5).map(|i| line("Jane", &format!("line {i}"), i * 10)).collect();
        let clock = LineClock::default();
        let mut view = View::default();
        let mut sync = |first_unread| {
            view.sync(
                &Source {
                    lines: &lines,
                    clock,
                    filter: "",
                    find: "",
                    layout: Layout::Aurora,
                    first_unread,
                    blocked: Blocked::default(),
                },
                300.0,
            );
            view.rows.iter().map(|r| r.look.new).collect::<Vec<_>>()
        };
        assert_eq!(sync(Some(clock.first + 3)), [false, false, false, true, false]);
        assert_eq!(sync(Some(clock.first)), [false; 5]);
        assert_eq!(sync(None), [false; 5]);
    }

    /// The "New" line is drawn over the space already there: marking a row
    /// takes no height, so nothing around it moves when it appears or goes
    /// (#5335).
    #[test]
    fn the_new_line_takes_no_height() {
        let lines: VecDeque<ChatLine> = (0..6).map(|i| line("Jane", &format!("line {i}"), i * 60)).collect();
        let clock = LineClock::default();
        let mut view = View::default();
        let mut sync = |first_unread| {
            view.sync(
                &Source {
                    lines: &lines,
                    clock,
                    filter: "",
                    find: "",
                    layout: Layout::Aurora,
                    first_unread,
                    blocked: Blocked::default(),
                },
                300.0,
            );
            view.rows.iter().map(|r| (r.look.new, r.h)).collect::<Vec<_>>()
        };
        let plain = sync(None);
        let marked = sync(Some(clock.first + 3));
        assert!(marked.iter().any(|&(new, _)| new), "a row is marked");
        let heights = |rows: &[(bool, f32)]| rows.iter().map(|&(_, h)| h).collect::<Vec<_>>();
        assert_eq!(heights(&plain), heights(&marked));
    }

    #[test]
    fn a_group_ends_before_a_header_a_day_or_a_system_line() {
        let day = 86_400;
        let mut sys = line("", "notice", 70);
        sys.kind = ChatKind::System;
        let lines = [
            line("Jane", "one", 0),
            line("Jane", "two", 60),
            sys,
            line("Jane", "three", 80),
            line("Bob", "hi", 90),
            line("Bob", "next day", day),
        ];
        let mut g = Grouping::new(Slt::of(lines[5].time));
        let mut looks: Vec<Look> = lines.iter().map(|l| g.look(l)).collect();
        mark_tails(&mut looks, |k| lines[k].kind == ChatKind::System);
        let tails: Vec<bool> = looks.iter().map(|l| l.tail).collect();
        assert_eq!(tails, [false, true, true, true, true, true]);
        // after the system line the same sender starts a new group
        assert!(looks[3].header);
    }

    #[test]
    fn rows_follow_the_conversation_and_keep_their_heights() {
        let mut lines: VecDeque<ChatLine> = (0..100).map(|i| line("Jane", &format!("line {i}"), i)).collect();
        let mut clock = LineClock::default();
        let mut view = View::default();
        let sync = |view: &mut View, lines: &VecDeque<ChatLine>, clock: LineClock, filter: &str, find: &str| {
            view.sync(
                &Source {
                    lines,
                    clock,
                    filter,
                    find,
                    layout: Layout::Classic,
                    first_unread: None,
                    blocked: Blocked::default(),
                },
                300.0,
            )
        };
        assert!(sync(&mut view, &lines, clock, "", ""));
        assert_eq!(view.rows.len(), 100);
        assert_eq!(view.unmeasured, 100);
        // nothing changed: nothing is rebuilt
        assert!(!sync(&mut view, &lines, clock, "", ""));
        // measure them all
        for i in 0..100 {
            view.set_height(clock.first, i, 20.0);
        }
        view.reflow(0);
        assert_eq!(view.unmeasured, 0);
        assert_eq!(view.total, 2000.0);
        // a line arrives, one is dropped by the bound: the others keep
        // their measured heights
        lines.push_back(line("Jane", "new", 200));
        clock.pushed_back();
        lines.pop_front();
        clock.popped_front();
        assert!(sync(&mut view, &lines, clock, "", ""));
        assert_eq!(view.rows.len(), 100);
        // the new first line gets a marker and a header it did not have, the
        // line before the new one is no longer the end of its group
        assert_eq!(view.unmeasured, 3);
        assert!(view.rows[1..98].iter().all(|r| r.measured && r.h == 20.0));
        // history put before the first line
        for i in 0..3 {
            let mut l = line("Jane", &format!("old {i}"), 0);
            l.origin = Origin::Log;
            lines.push_front(l);
        }
        clock.pushed_front(3);
        assert!(sync(&mut view, &lines, clock, "", ""));
        assert_eq!(view.rows.len(), 103);
        // (the last two still wait for their first measure)
        assert!(view.rows[4..101].iter().all(|r| r.measured));
        // the find text marks its rows, the filter keeps only its lines
        assert!(sync(&mut view, &lines, clock, "", "line 4"));
        assert_eq!(view.hits().len(), 11);
        assert!(view.hits().iter().all(|&i| view.rows[i].hit));
        assert!(sync(&mut view, &lines, clock, "old", ""));
        assert_eq!(view.rows.len(), 3);
        assert_eq!(view.rows[2].line, 2);
        // another width: every row is to measure again, from estimates
        view.width = 0.0;
        assert!(sync(&mut view, &lines, clock, "", ""));
        assert_eq!(view.unmeasured, 103);
    }

    /// At the end of a conversation, a resize that wraps a message in sight
    /// again leaves the last one against the bottom on that very frame: the
    /// scroll area follows the end a frame late, the messages jumped for
    /// one frame at each line a row gained or lost (the human's report of
    /// 2026-10-16).
    #[test]
    fn a_resize_keeps_the_end_in_place() {
        let lines: VecDeque<ChatLine> = (0..40).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let mut view = View::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut bottoms = Vec::new();
        for width in [400.0, 400.0, 400.0, 300.0, 300.0, 400.0, 300.0, 250.0, 400.0, 400.0] {
            let mut last = None;
            frames.run(Vec::new(), |ui| {
                ui.set_max_width(width);
                crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "resize")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        let source = Source {
                            lines: &lines,
                            clock,
                            filter: "",
                            find: "",
                            layout: Layout::Aurora,
                            first_unread: None,
                            blocked: Blocked::default(),
                        };
                        view.sync(&source, width);
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            // a message in sight wraps on two lines when narrow
                            let narrow = ui.max_rect().width() < 350.0;
                            let h = if row.line == 37 && narrow { 40.0 } else { 20.0 };
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), h), egui::Sense::hover());
                            if painted && row.line == 39 {
                                last = Some(rect.bottom());
                            }
                        });
                    });
            });
            bottoms.push(last.expect("the last message is drawn"));
        }
        let first = bottoms[1];
        assert!(bottoms[1..].iter().all(|b| (b - first).abs() < 0.5), "{bottoms:?}");
    }

    #[test]
    fn expanding_a_music_player_reveals_it_while_following_live_chat() {
        let lines: VecDeque<ChatLine> = (0..40).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let mut view = View::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut opened = false;
        let mut player_in_view = false;
        for frame in 0..7 {
            frames.run(Vec::new(), |ui| {
                let mut player = None;
                let out = crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "music")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        let source = Source {
                            lines: &lines,
                            clock,
                            filter: "",
                            find: "",
                            layout: Layout::Aurora,
                            first_unread: None,
                            blocked: Blocked::default(),
                        };
                        view.sync(&source, 400.0);
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            ui.allocate_space(egui::vec2(400.0, 20.0));
                            if row.line == 32 {
                                let clicked = painted && frame == 2;
                                opened |= clicked;
                                if opened {
                                    let rect = ui.allocate_space(egui::vec2(280.0, 220.0)).1;
                                    if clicked {
                                        reveal_player(ui, rect, None);
                                    }
                                    if painted {
                                        player = Some(rect);
                                    }
                                }
                            }
                        });
                    });
                player_in_view =
                    player.is_some_and(|r| r.top() >= out.inner_rect.top() + 12.0 && r.bottom() <= out.inner_rect.bottom() - 12.0);
            });
        }
        assert!(opened, "the music card was visible before it expanded");
        assert!(player_in_view, "the expanded player should stay fully in the viewport");
    }

    #[test]
    fn switching_music_players_collapses_an_offscreen_row_before_revealing_the_next_player() {
        let lines: VecDeque<ChatLine> = (0..48).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let source = Source {
            lines: &lines,
            clock,
            filter: "",
            find: "",
            layout: Layout::Aurora,
            first_unread: None,
            blocked: Blocked::default(),
        };
        let mut view = View::default();
        view.sync(&source, 400.0);
        let old = view.rows.iter().position(|row| row.line == 8).unwrap();
        for i in 0..view.rows.len() {
            let player_height = if i == old { 420.0 } else { 0.0 };
            view.set_height(clock.first, i, 20.0 + GAP + player_height);
        }
        view.reflow(0);
        view.player_row = Some(clock.first + 8);

        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut active = 8;
        let mut player_in_view = false;
        for frame in 0..8 {
            frames.run(Vec::new(), |ui| {
                let mut player = None;
                let out = crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "switch_music")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        if frame == 2 {
                            assert!(view.rows[old].y + view.rows[old].h <= viewport.top());
                        }
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            ui.allocate_space(egui::vec2(400.0, 20.0));
                            let clicked = painted && frame == 2 && row.line == 40;
                            if clicked {
                                active = row.line;
                            }
                            if row.line == active {
                                let height = if active == 8 { 420.0 } else { 240.0 };
                                let rect = ui.allocate_space(egui::vec2(280.0, height)).1;
                                if clicked {
                                    reveal_player(ui, rect, None);
                                }
                                if painted && active == 40 {
                                    player = Some(rect);
                                }
                            }
                        });
                    });
                player_in_view =
                    player.is_some_and(|r| r.top() >= out.inner_rect.top() + 12.0 && r.bottom() <= out.inner_rect.bottom() - 12.0);
            });
        }
        assert_eq!(active, 40, "the second card was visible and clicked");
        assert_eq!(view.rows[old].h, 20.0 + GAP, "the closed player no longer takes space");
        assert!(player_in_view, "the new player should remain in view");
    }

    /// Two music links in one message: the earlier card's player is still
    /// drawn in the pass of the click on the later one, and is gone after it.
    #[test]
    fn switching_players_within_a_message_reveals_the_new_one() {
        let lines: VecDeque<ChatLine> = (0..40).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let source = Source {
            lines: &lines,
            clock,
            filter: "",
            find: "",
            layout: Layout::Aurora,
            first_unread: None,
            blocked: Blocked::default(),
        };
        let mut view = View::default();
        view.sync(&source, 400.0);
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut second = false;
        let mut player_in_view = false;
        for frame in 0..10 {
            frames.run(Vec::new(), |ui| {
                let mut player = None;
                let out = crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "same_row")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            ui.allocate_space(egui::vec2(400.0, 20.0));
                            if row.line != 30 {
                                return;
                            }
                            let clicked = painted && frame == 4 && !second;
                            let mut closing = None;
                            if !second {
                                let old = ui.allocate_space(egui::vec2(280.0, 250.0)).1;
                                let gap = ui.spacing().item_spacing.y;
                                closing = Some(egui::Rect::from_min_size(old.min, egui::vec2(280.0, 250.0 + gap)));
                            }
                            ui.allocate_space(egui::vec2(400.0, 40.0));
                            if second || clicked {
                                let rect = ui.allocate_space(egui::vec2(280.0, 220.0)).1;
                                if clicked {
                                    reveal_player(ui, rect, closing);
                                    second = true;
                                } else if painted {
                                    player = Some(rect);
                                }
                            }
                        });
                    });
                player_in_view =
                    player.is_some_and(|r| r.top() >= out.inner_rect.top() + 12.0 && r.bottom() <= out.inner_rect.bottom() - 12.0);
            });
        }
        assert!(second, "the second card was visible and clicked");
        assert!(player_in_view, "the new player should be in view");
    }

    /// A conversation just opened measures its rows out of sight a few per
    /// frame, each a fraction of a point off its estimate, and the scroll
    /// area follows the end by as much: the messages in sight must stay on
    /// the same pixels, at the end as away from it. They bobbed by one pixel
    /// for about a second, the scroll area rounding its content's origin at
    /// each new fractional offset (the human's report of 2026-11-17).
    #[test]
    fn rows_measured_out_of_sight_leave_those_in_sight_on_their_pixels() {
        measure_rows_per_frame(Some(2));
        let lines: VecDeque<ChatLine> = (0..120).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        // (`scroll_to`: away from the end, row 60 brought in sight)
        for scroll_to in [None, Some(60)] {
            let mut view = View::default();
            if let Some(row) = scroll_to {
                view.scroll_to(row);
            }
            let mut tops = Vec::new();
            for _ in 0..100 {
                let mut watched = None;
                frames.run(Vec::new(), |ui| {
                    ui.set_max_width(400.0);
                    crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), ("measure", scroll_to))
                        .stick_to_bottom(true)
                        .animated(false)
                        .auto_shrink([false, false])
                        .max_height(300.0)
                        .min_scrolled_height(300.0)
                        .show_viewport(ui, |ui, viewport| {
                            let source = Source {
                                lines: &lines,
                                clock,
                                filter: "",
                                find: "",
                                layout: Layout::Classic,
                                first_unread: None,
                                blocked: Blocked::default(),
                            };
                            view.sync(&source, 400.0);
                            view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                                // a text line's height, between two pixels
                                let h = 20.0 + (row.line % 7) as f32 * 0.13;
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), h), egui::Sense::hover());
                                if painted && row.line == scroll_to.unwrap_or(119) {
                                    watched = Some(rect.top());
                                }
                            });
                        });
                });
                tops.push(watched);
            }
            assert!(view.unmeasured == 0, "every row measured within the frames");
            // (from the second frame: the first brings the row in sight)
            let settled = tops[2];
            assert!(settled.is_some());
            assert!(tops[2..].iter().all(|t| *t == settled), "{scroll_to:?}: {tops:?}");
        }
        measure_rows_per_frame(None);
    }

    /// Away from the end, a width that changes every few frames (a window
    /// dragged across fractional pixels, or resized) leaves the reader's
    /// rows on their pixels while the rows are measured again a few per
    /// frame. The rows not measured since the last width fell back to rough
    /// guesses and the history scrolled up and down under the reader
    /// (#6074, #5807).
    #[test]
    fn a_width_that_flickers_away_from_the_end_keeps_the_reader_in_place() {
        measure_rows_per_frame(Some(2));
        let lines: VecDeque<ChatLine> = (0..150).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let clock = LineClock::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut view = View::default();
        view.scroll_to(80);
        let mut tops = Vec::new();
        for frame in 0..120 {
            // settled at 400 first, then a point off every third frame
            let width = if frame >= 60 && frame % 3 == 0 { 399.0 } else { 400.0 };
            let mut watched = None;
            frames.run(Vec::new(), |ui| {
                ui.set_max_width(width);
                crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "flicker")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        let source = Source {
                            lines: &lines,
                            clock,
                            filter: "",
                            find: "",
                            layout: Layout::Classic,
                            first_unread: None,
                            blocked: Blocked::default(),
                        };
                        view.sync(&source, width);
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            // far from the rough estimate, the same at both widths
                            let h = 44.0 + (row.line % 5) as f32 * 3.0;
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), h), egui::Sense::hover());
                            if painted && row.line == 80 {
                                watched = Some(rect.top());
                            }
                        });
                    });
            });
            tops.push(watched);
        }
        measure_rows_per_frame(None);
        let settled = tops[59];
        assert!(settled.is_some(), "{tops:?}");
        assert!(tops[59..].iter().all(|t| *t == settled), "{tops:?}");
    }

    /// The day ends on the grid while an earlier message is read: a date
    /// comes over the first one, far above, and the messages in sight stay
    /// where they are, as far from the end.
    #[test]
    fn a_day_that_ends_leaves_the_reader_in_place() {
        // (a panic too gives this thread its clock and its time budget back)
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                NOW.set(None);
                measure_rows_per_frame(None);
            }
        }
        let _restore = Restore;
        measure_rows_per_frame(Some(8));
        let lines: VecDeque<ChatLine> = (0..80).map(|i| line("Jane", &format!("line {i}"), i)).collect();
        let clock = LineClock::default();
        for layout in [Layout::Classic, Layout::Aurora, Layout::Compact] {
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            let mut view = View::default();
            view.scroll_to(40);
            let mut seen = Vec::new();
            for frame in 0..30 {
                let days = if frame < 20 { 0 } else { 1 };
                assert!(frame < 19 || view.unmeasured == 0, "{layout:?}, frame {frame}: all measured");
                NOW.set(Some(lines[0].time + Duration::from_secs(days * 86400)));
                let mut watched = None;
                frames.run(Vec::new(), |ui| {
                    ui.set_max_width(400.0);
                    crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "midnight")
                        .stick_to_bottom(true)
                        .animated(false)
                        .auto_shrink([false, false])
                        .max_height(300.0)
                        .min_scrolled_height(300.0)
                        .show_viewport(ui, |ui, viewport| {
                            let source = Source {
                                lines: &lines,
                                clock,
                                filter: "",
                                find: "",
                                layout,
                                first_unread: None,
                                blocked: Blocked::default(),
                            };
                            view.sync(&source, 400.0);
                            view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                                // far from the rough estimate
                                let h = if row.look.marker.is_some() { 47.0 } else { 20.0 };
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), h), egui::Sense::hover());
                                if painted && row.line == 40 {
                                    watched = Some(rect.top());
                                }
                            });
                        });
                });
                seen.push((watched, view.below()));
                assert_eq!(view.rows[0].look.marker.is_some(), days == 1, "{layout:?}, frame {frame}");
            }
            let settled = seen[19];
            assert!(settled.0.is_some() && settled.1 > 300.0, "{layout:?}: {seen:?}");
            assert!(seen[19..].iter().all(|s| *s == settled), "{layout:?}: {seen:?}");
        }
    }

    /// Away from the end, the view says how far it is and counts the lines
    /// that came in since; the offset `latest.rs` sets past the end brings
    /// it back, where it follows new lines again (#558).
    #[test]
    fn leaving_the_end_counts_the_new_lines_until_the_jump_back() {
        let mut lines: VecDeque<ChatLine> = (0..40).map(|i| line("Jane", &format!("line {i}"), i * 600)).collect();
        let mut clock = LineClock::default();
        let mut view = View::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let mut frame = |view: &mut View, lines: &VecDeque<ChatLine>, clock: LineClock, jump: bool| {
            frames.run(Vec::new(), |ui| {
                ui.set_max_width(400.0);
                let out = crate::ui::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), "latest")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(300.0)
                    .min_scrolled_height(300.0)
                    .show_viewport(ui, |ui, viewport| {
                        let source = Source {
                            lines,
                            clock,
                            filter: "",
                            find: "",
                            layout: Layout::Aurora,
                            first_unread: None,
                            blocked: Blocked::default(),
                        };
                        view.sync(&source, 400.0);
                        view.show(ui, viewport, clock.first, &mut |ui, _, _| {
                            ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), 20.0), egui::Sense::hover());
                        });
                    });
                if jump {
                    let offset = egui::vec2(out.state.unclamped_offset().x, out.content_size.y);
                    crate::ui::widgets::scroll_offset::set(ui.ctx(), out.id, offset);
                }
            });
        };
        for _ in 0..3 {
            frame(&mut view, &lines, clock, false);
        }
        assert_eq!(view.below(), 0.0);
        // to the top: the end far below, nothing new yet
        view.scroll_to(0);
        for _ in 0..3 {
            frame(&mut view, &lines, clock, false);
        }
        assert!(view.below() > 300.0, "{}", view.below());
        assert_eq!(view.arrived(clock.first, |_| true), 0);
        // two lines come in, one of them kept
        for i in 0..2 {
            lines.push_back(line("Bob", &format!("new {i}"), 40 * 600 + i));
            clock.pushed_back();
        }
        frame(&mut view, &lines, clock, false);
        assert!(view.below() > 300.0);
        assert_eq!(view.arrived(clock.first, |_| true), 2);
        assert_eq!(view.arrived(clock.first, |i| i == 41), 1);
        // the jump: at the end, and following the next line there
        frame(&mut view, &lines, clock, true);
        for _ in 0..2 {
            frame(&mut view, &lines, clock, false);
        }
        assert_eq!(view.below(), 0.0);
        assert_eq!(view.arrived(clock.first, |_| true), 0);
        lines.push_back(line("Bob", "after", 50 * 600));
        clock.pushed_back();
        for _ in 0..3 {
            frame(&mut view, &lines, clock, false);
        }
        assert_eq!(view.below(), 0.0);
        assert_eq!(view.arrived(clock.first, |_| true), 0);
    }

    /// A conversation at its end stays exactly there, frame by frame, while
    /// its room and its content change together (#4197). A reader leaving
    /// the end a fraction of a point at a time (a slow wheel) still leaves
    /// it.
    #[test]
    fn the_end_is_followed_as_the_room_changes_and_left_by_a_slow_wheel() {
        const ROW: f32 = 20.3;
        let mut lines: VecDeque<ChatLine> = (0..60).map(|i| line("Jane", &format!("line {i}"), i)).collect();
        let mut clock = LineClock::default();
        let mut view = View::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        // one frame, with the wheel turned `up` points: how far the last
        // row's bottom is under the area's, and the offset
        let mut frame = |view: &mut View, lines: &VecDeque<ChatLine>, clock: LineClock, room: f32, up: f32| {
            let mut last = None;
            let mut offset = 0.0;
            // (a real wheel: an offset set from outside leaves egui stuck to
            // the end, which it goes back to)
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))];
            if up > 0.0 {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, up),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Default::default(),
                });
            }
            frames.run(events, |ui| {
                ui.set_max_width(400.0);
                let out = crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("room")
                    .stick_to_bottom(true)
                    .animated(false)
                    .auto_shrink([false, false])
                    .max_height(room)
                    .min_scrolled_height(room)
                    .show_viewport(ui, |ui, viewport| {
                        let source = Source {
                            lines,
                            clock,
                            filter: "",
                            find: "",
                            layout: Layout::Classic,
                            first_unread: None,
                            blocked: Blocked::default(),
                        };
                        view.sync(&source, 380.0);
                        view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.max_rect().width(), ROW), egui::Sense::hover());
                            if painted && row.line + 1 == lines.len() {
                                last = Some(rect.bottom() + GAP);
                            }
                        });
                    });
                offset = out.state.unclamped_offset().y;
                last = last.map(|y| y - out.inner_rect.bottom());
            });
            (last, offset)
        };
        for _ in 0..3 {
            frame(&mut view, &lines, clock, 300.0, 0.0);
        }
        let rooms = [300.0, 297.2, 300.0, 240.0, 240.0, 310.5, 180.0, 300.0];
        for (i, room) in rooms.into_iter().chain(rooms).enumerate() {
            // (the second time round, no line comes)
            if i < rooms.len() {
                lines.push_back(line("Bob", "new", 100 + i as u64));
                clock.pushed_back();
            }
            let (last, _) = frame(&mut view, &lines, clock, room, 0.0);
            let last = last.unwrap_or_else(|| panic!("step {i}: the last line is in sight"));
            assert!(last.abs() <= 1.0, "step {i}: the last line ends {last} under the room");
            assert_eq!(view.below(), 0.0, "step {i}");
        }
        let (_, end) = frame(&mut view, &lines, clock, 300.0, 0.0);
        // (where the last row is drawn, before it snaps to the pixels)
        let drawn = |view: &View| view.positions.last().expect("a row in sight").1;
        let mut before = drawn(&view);
        for step in 0..6 {
            let (_, offset) = frame(&mut view, &lines, clock, 300.0, 0.4);
            assert!(offset < end, "step {step}: the wheel is not undone ({offset}, the end is {end})");
            let now = drawn(&view);
            assert!(
                (-0.01..=0.45).contains(&(now - before)),
                "step {step}: the rows jumped by {}",
                now - before
            );
            before = now;
            if step == 1 {
                // (still within a point of the end as the room shrinks)
                frame(&mut view, &lines, clock, 299.0, 0.0);
                frame(&mut view, &lines, clock, 300.0, 0.0);
                before = drawn(&view);
            }
        }
        assert!(view.below() > 1.0, "the slow wheel left the end: {}", view.below());
        let (_, held) = frame(&mut view, &lines, clock, 300.0, 0.0);
        lines.push_back(line("Bob", "after", 200));
        clock.pushed_back();
        for room in [260.0, 300.0] {
            assert_eq!(frame(&mut view, &lines, clock, room, 0.0).1, held, "scrolled up, it stays");
        }
        assert_eq!(view.arrived(clock.first, |_| true), 1);
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llsearchableui.cpp
//     Copyright (C) 2019, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The engine of the preferences' pages. Every setting is one row declared
//! through [`Cx`]: the same declaration lays the row out in the page's two
//! columns, marks it when it differs from its default (a dot that puts it
//! back), finds it for the search of the window, lists it among the
//! modified settings, and resets it with its page. A row cannot be shown
//! without being searchable and resettable, nor the other way round.
//!
//! The rows of a page run in several modes: drawn (`Show`), drawn when they
//! match the search or differ from their default (`Search`, `Modified`, all
//! pages at once), counted for the sidebar's chips (`Count`), put back to
//! their default (`Reset`), or listed for the tests (`Collect`).

use super::{OptionsResult, OptionsUi, Page, RowFlash, with_setting_labels};
use crate::settings::Settings;
use crate::theme::Palette;
use aurora_i18n::UiUpper;
use egui::{Rect, Sense, Shape, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};

/// The control a row of Preferences draws (`Cx::row_with`): true when it
/// changed a setting.
type RowBody<'b> = dyn FnMut(&mut egui::Ui, &mut Settings, &mut OptionsUi, &mut OptionsResult) -> bool + 'b;

/// What the rows do in this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    /// The page shown: every row of its tab.
    Show,
    /// The rows matching the search, from every page.
    Search,
    /// The rows that differ from their default, from every page.
    Modified,
    /// Nothing drawn: the modified rows and the search hits of each page.
    Count,
    /// Nothing drawn: every row back to its default.
    Reset,
    /// Nothing drawn: the settings each row edits, with its words.
    Collect,
}

impl Mode {
    fn draws(self) -> bool {
        matches!(self, Mode::Show | Mode::Search | Mode::Modified)
    }
}

/// The settings a row edits: whether they differ from their defaults, and
/// how to put them back.
pub(super) trait Track {
    fn modified(&self, s: &Settings, d: &Settings) -> bool;
    fn reset(&self, s: &mut Settings, d: &Settings);
    /// The settings' paths (`lookat.private`).
    fn paths(&self, out: &mut Vec<&'static str>);
}

/// One setting, reached by its path (see [`field!`]).
pub(super) struct F<T: 'static> {
    pub path: &'static str,
    pub get: fn(&Settings) -> &T,
    pub get_mut: fn(&mut Settings) -> &mut T,
}

impl<T: PartialEq + Clone> Track for F<T> {
    fn modified(&self, s: &Settings, d: &Settings) -> bool {
        (self.get)(s) != (self.get)(d)
    }
    fn reset(&self, s: &mut Settings, d: &Settings) {
        *(self.get_mut)(s) = (self.get)(d).clone();
    }
    fn paths(&self, out: &mut Vec<&'static str>) {
        out.push(self.path);
    }
}

/// Several settings edited by one row.
pub(super) struct Many<'x>(pub &'x [&'x dyn Track]);

impl Track for Many<'_> {
    fn modified(&self, s: &Settings, d: &Settings) -> bool {
        self.0.iter().any(|t| t.modified(s, d))
    }
    fn reset(&self, s: &mut Settings, d: &Settings) {
        self.0.iter().for_each(|t| t.reset(s, d));
    }
    fn paths(&self, out: &mut Vec<&'static str>) {
        self.0.iter().for_each(|t| t.paths(out));
    }
}

/// A row that edits no saved setting (a state of the grid, a button, a
/// preview): never modified, nothing to reset.
pub(super) struct Nothing;

impl Track for Nothing {
    fn modified(&self, _: &Settings, _: &Settings) -> bool {
        false
    }
    fn reset(&self, _: &mut Settings, _: &Settings) {}
    fn paths(&self, _: &mut Vec<&'static str>) {}
}

/// A row's own way of telling and resetting its settings (a shortcut, one
/// interface sound).
pub(super) struct Custom<M: Fn(&Settings, &Settings) -> bool, R: Fn(&mut Settings, &Settings)> {
    pub path: &'static str,
    pub modified: M,
    pub reset: R,
}

impl<M: Fn(&Settings, &Settings) -> bool, R: Fn(&mut Settings, &Settings)> Track for Custom<M, R> {
    fn modified(&self, s: &Settings, d: &Settings) -> bool {
        (self.modified)(s, d)
    }
    fn reset(&self, s: &mut Settings, d: &Settings) {
        (self.reset)(s, d)
    }
    fn paths(&self, out: &mut Vec<&'static str>) {
        out.push(self.path);
    }
}

/// A setting path as a link id, in `out`: an index becomes one more part
/// (`joystick.mapping[0]` → `joystick.mapping.0`), since a link takes only
/// letters, digits, `_` and `.` (`slapp::preference_link`).
pub(super) fn link_id(path: &str, out: &mut String) {
    out.clear();
    for c in path.chars() {
        match c {
            '[' => out.push('.'),
            ']' => {}
            c => out.push(c),
        }
    }
}

/// A stable key as one part of a link id (`Cx::link_as`): lowercase
/// letters and digits, every other run of characters one `_`, a `+` or a
/// lone `-` spelled out, so that `Zoom +` and `Zoom -` stay apart
/// (`Strafe left/right` → `strafe_left_right`, `Zoom -/+` →
/// `zoom_minus_plus`).
pub(super) struct LinkPart<'s>(pub &'s str);

impl std::fmt::Display for LinkPart<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = self.0.as_bytes();
        let word = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_alphanumeric);
        let mut gap = false;
        let mut started = false;
        for (i, &b) in bytes.iter().enumerate() {
            let part = match b {
                b if b.is_ascii_alphanumeric() => None,
                b'+' => Some("plus"),
                b'-' if !(i > 0 && word(i - 1) && word(i + 1)) => Some("minus"),
                _ => {
                    gap = true;
                    continue;
                }
            };
            // a spelled sign is a word of its own
            if started && (gap || part.is_some() || (i > 0 && !word(i - 1))) {
                f.write_str("_")?;
            }
            gap = false;
            started = true;
            match part {
                Some(text) => f.write_str(text)?,
                None => write!(f, "{}", b.to_ascii_lowercase() as char)?,
            }
        }
        Ok(())
    }
}

/// Whether a link to `id` leads to the row labelled `label` (`sole`: the
/// row links to that one destination only). A destination several rows
/// share leads to the one [`super::LinkDest`] chose. `explicit`: the row's
/// own id (`link_as`), which the catalogue may not list when the row is
/// made from the resident's own data (a window kind of the title bars):
/// still this row's, unless the catalogue found it ambiguous.
fn owns(id: &str, label: &str, sole: bool, explicit: bool) -> bool {
    with_setting_labels(|labels| match labels.get(id) {
        None => explicit,
        Some(dest) => dest
            .as_ref()
            .is_some_and(|dest| !dest.shared || (dest.label == label && dest.sole == sole)),
    })
}

/// `field!(lookat.private)`: the [`F`] of a setting.
macro_rules! field {
    ($first:ident $(.$rest:ident)*) => {
        $crate::ui::options::cx::F {
            path: concat!(stringify!($first) $(, ".", stringify!($rest))*),
            get: |s: &$crate::settings::Settings| &s.$first $(.$rest)*,
            get_mut: |s: &mut $crate::settings::Settings| &mut s.$first $(.$rest)*,
        }
    };
}

/// `fields!(a, b.c)`: the settings of a row that edits several.
macro_rules! fields {
    ($($($f:ident).+),+ $(,)?) => {
        $crate::ui::options::cx::Many(&[ $( &field!($($f).+) as &dyn $crate::ui::options::cx::Track ),+ ])
    };
}

pub(super) use {field, fields};

/// Folds a text for the search: lower case, without accents (é → e, œ → oe),
/// as people type a setting's name. The menus' search folds the same way
/// (`ui::menu`).
pub(crate) fn fold(text: &str) -> String {
    // most names, and thousands of them in Command Search
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    fold_letters(text)
}

fn fold_letters(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        // full-width Latin, as an East Asian input method types it
        let c = match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).map_or(c, |c| c.to_ascii_lowercase()),
            _ => c,
        };
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
            'ď' | 'đ' => out.push('d'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
            'ĥ' | 'ħ' => out.push('h'),
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
            'ĵ' => out.push('j'),
            'ķ' => out.push('k'),
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => out.push('l'),
            'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
            'ŕ' | 'ŗ' | 'ř' => out.push('r'),
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => out.push('s'),
            'ţ' | 'ť' | 'ŧ' | 'ț' => out.push('t'),
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
            'ŵ' => out.push('w'),
            'ý' | 'ÿ' | 'ŷ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '’' => out.push('\''),
            // the final sigma is the same letter
            'ς' => out.push('σ'),
            // direction and zero-width marks, which nobody sees or types
            '\u{200b}'..='\u{200f}' | '\u{2066}'..='\u{2069}' | '\u{feff}' => {}
            // the same letter typed or stored decomposed (é as e and U+0301);
            // after a Latin letter only, so that other scripts keep theirs
            '\u{300}'..='\u{36f}' if out.ends_with(|c: char| c.is_ascii_lowercase()) => {}
            _ => match out.chars().next_back().and_then(|last| composed(last, c)) {
                Some(one) => {
                    out.pop();
                    out.push(one);
                }
                None => out.push(c),
            },
        }
    }
    out
}

/// The one character two stand for, in the scripts whose letters come both
/// ways (names saved on a Mac are often decomposed): Hangul, the voiced
/// kana and the Cyrillic letters with a mark.
fn composed(last: char, next: char) -> Option<char> {
    let (l, n) = (u32::from(last), u32::from(next));
    let one = match (last, next) {
        ('и', '\u{306}') => return Some('й'),
        ('у', '\u{306}') => return Some('ў'),
        ('е', '\u{308}') => return Some('ё'),
        ('і', '\u{308}') => return Some('ї'),
        ('う', '\u{3099}') => return Some('ゔ'),
        ('ウ', '\u{3099}') => return Some('ヴ'),
        (_, '\u{3099}') if "かきくけこさしすせそたちつてとはひふへほカキクケコサシスセソタチツテトハヒフヘホ".contains(last) => {
            l + 1
        }
        (_, '\u{309a}') if "はひふへほハヒフヘホ".contains(last) => l + 2,
        // leading consonant and vowel, then the trailing consonant
        ('\u{1100}'..='\u{1112}', '\u{1161}'..='\u{1175}') => 0xac00 + ((l - 0x1100) * 21 + (n - 0x1161)) * 28,
        ('\u{ac00}'..='\u{d7a3}', '\u{11a8}'..='\u{11c2}') if (l - 0xac00) % 28 == 0 => l + (n - 0x11a7),
        _ => return None,
    };
    char::from_u32(one)
}

/// The words of a text, folded: its runs of letters and digits ("Ctrl+M"
/// is "ctrl" and "m").
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// The words of a search, folded.
pub(super) fn words(query: &str) -> Vec<String> {
    tokens(&fold(query)).map(str::to_owned).collect()
}

/// Whether every word of the search starts a word of `text`, as a name is
/// typed ("ombre" finds "Ombres", not "Nombre"). A query with kana, Han
/// or Hangul is found anywhere in the text, including inside compounds, as
/// the Legacy Viewer finds every search (ll::prefs::SearchableItem::
/// hightlightAndHide, llsearchableui.cpp): 区画 finds 常に表示する区画.
pub(super) fn found(text: &str, words: &[String]) -> bool {
    let folded = fold(text);
    words.iter().all(|w| word_found(&folded, w))
}

/// [`found`] for one word, in a text already folded.
fn word_found(folded: &str, word: &str) -> bool {
    if anywhere(word) {
        folded.contains(word)
    } else {
        tokens(folded).any(|t| t.starts_with(word))
    }
}

/// Scripts for which a search term may start inside a word.
pub(crate) fn anywhere(word: &str) -> bool {
    word.chars().any(|c| {
        matches!(c,
            '\u{3040}'..='\u{30FF}' // hiragana, katakana
            | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' // kanji
            | '\u{FF66}'..='\u{FF9F}' // half-width katakana
            | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' // Hangul jamo
            | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7FF}') // Hangul syllables and extended jamo
    })
}

/// Where the first word of the search starts a word of `label`, and where
/// it ends (bytes), to light it: folding keeps one character for one,
/// except for the ligatures, where the light simply stays off.
fn found_in(label: &str, words: &[String]) -> Option<(usize, usize)> {
    let folded = fold(label);
    if folded.chars().count() != label.chars().count() {
        return None;
    }
    let chars: Vec<char> = folded.chars().collect();
    words.iter().find_map(|w| {
        let w: Vec<char> = w.chars().collect();
        let inside = anywhere(&w.iter().collect::<String>());
        let start = (0..chars.len()).find(|&i| {
            (i == 0 || inside || !chars[i - 1].is_alphanumeric()) && chars.get(i..i + w.len()).is_some_and(|s| s == w.as_slice())
        })?;
        let byte = |n: usize| label.char_indices().nth(n).map_or(label.len(), |(i, _)| i);
        Some((byte(start), byte(start + w.len())))
    })
}

/// The key of a group in `Settings::preferences_folded`: its page, tab
/// and heading.
pub(super) fn fold_key(page: Page, tab: usize, title: &str) -> String {
    format!("{}/{tab}/{title}", page.key())
}

/// Per page: the modified rows and the search hits (`Count`).
#[derive(Default, Clone)]
pub(super) struct Counts {
    pub modified: Vec<(Page, usize)>,
    pub hits: Vec<(Page, usize)>,
    /// The rows found only with a word one letter off: they become the
    /// hits when nothing is found as typed (`typos`).
    pub near: Vec<(Page, usize)>,
    /// The hits are the rows found with a word one letter off.
    pub typos: bool,
}

impl Counts {
    fn add(list: &mut Vec<(Page, usize)>, page: Page) {
        match list.iter_mut().find(|(p, _)| *p == page) {
            Some((_, n)) => *n += 1,
            None => list.push((page, 1)),
        }
    }
    pub fn modified(&self, page: Page) -> usize {
        self.modified.iter().find(|(p, _)| *p == page).map_or(0, |(_, n)| *n)
    }
    pub fn hits(&self, page: Page) -> usize {
        self.hits.iter().find(|(p, _)| *p == page).map_or(0, |(_, n)| *n)
    }
    pub fn total_modified(&self) -> usize {
        self.modified.iter().map(|(_, n)| n).sum()
    }

    /// `page`'s counts taken again (`counted`: that page's alone). The rows
    /// found as typed and those a letter off are told apart again first,
    /// then typos are forgiven for the whole.
    pub fn replace(&mut self, page: Page, counted: Counts) {
        if self.typos {
            self.near = std::mem::take(&mut self.hits);
        }
        self.modified.retain(|(p, _)| *p != page);
        self.hits.retain(|(p, _)| *p != page);
        self.near.retain(|(p, _)| *p != page);
        self.modified.extend(counted.modified);
        self.hits.extend(counted.hits);
        self.near.extend(counted.near);
        self.forgive_typos();
    }

    /// Nothing found as typed: the rows a word one letter off finds are
    /// the hits, and the search shows them.
    pub fn forgive_typos(&mut self) {
        self.typos = self.hits.is_empty() && !self.near.is_empty();
        if self.typos {
            self.hits = std::mem::take(&mut self.near);
        }
    }
}

/// How the search finds a row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    No,
    /// Every word as typed.
    Exact,
    /// A word only one letter off.
    Typo,
}

/// The other names the catalogues give the row labelled `label`
/// (`prefs-keywords-<the label's key>`), lower case: "view distance" finds
/// Draw distance. None for a label not taken from the catalogue as it is.
fn label_keywords(label: &str) -> Vec<String> {
    crate::ui::search_words::label_keywords("prefs-keywords", label)
}

/// What the search says of one row.
struct Answer {
    hit: Hit,
    /// The other name it was found by, when its label does not show why
    /// ("Draw distance" found by "view distance").
    name: Option<String>,
}

impl Answer {
    /// The search finds a row by its name, its help, its choices
    /// (`keywords`) and the other names the catalogues give it
    /// ([`label_keywords`]); not by its page or group, which would list a
    /// whole page for one word. A word one letter off finds it by the name,
    /// the choices and the other names only, as the help's many words would
    /// find a near one for most typos.
    fn new(words: &[String], label: &str, hint: &str, keywords: &str) -> Self {
        use crate::ui::search_words::near;
        let names = label_keywords(label);
        let short = fold(&format!("{label} {keywords} {}", names.join(", ")));
        let help = fold(hint);
        let typed = |w: &String| word_found(&short, w) || word_found(&help, w);
        let hit = if words.iter().all(typed) {
            Hit::Exact
        } else if words.iter().all(|w| typed(w) || near(w, &short)) {
            Hit::Typo
        } else {
            Hit::No
        };
        let name = if hit == Hit::No || found(label, words) {
            None
        } else {
            names.into_iter().find(|name| {
                let folded = fold(name);
                words
                    .iter()
                    .any(|w| word_found(&folded, w) || (hit == Hit::Typo && near(w, &folded)))
            })
        };
        Answer { hit, name }
    }
}

/// The answers of the search under way, worked out once a row and read on
/// every frame after (the count of a new search goes over them all).
#[derive(Default)]
pub(super) struct Answers {
    words: Vec<String>,
    /// The catalogue and the money they were worked out with
    /// (`aurora_i18n::changes`).
    changes: u64,
    /// By what the answer depends on (`Answers::of`).
    rows: HashMap<egui::Id, Answer>,
    /// The answers worked out so far (the tests check none is twice).
    #[cfg(test)]
    pub worked: usize,
}

impl Answers {
    /// More than Preferences has rows: a text that changes all the time
    /// (a count, a name) does not pile up.
    const MOST: usize = 10_000;

    /// Ready for a search: another one, another catalogue (the user's file
    /// may have the bundled one's language) or another money starts over.
    fn search(&mut self, words: &[String]) {
        let changes = aurora_i18n::changes();
        if self.words != words || self.changes != changes {
            self.words = words.to_vec();
            self.changes = changes;
            self.rows.clear();
        }
    }

    /// The answer for a row, kept under its texts: a row whose choices or
    /// help change (a shortcut set, a device plugged in) is another one. The
    /// label's key too: two messages may read the same and have other names
    /// of their own.
    fn of(&mut self, label: &str, hint: &str, keywords: &str) -> &Answer {
        let id = egui::Id::unique((aurora_i18n::key_of(label), label, hint, keywords));
        if self.rows.len() >= Self::MOST && !self.rows.contains_key(&id) {
            self.rows.clear();
        }
        self.rows.entry(id).or_insert_with(|| {
            #[cfg(test)]
            {
                self.worked += 1;
            }
            Answer::new(&self.words, label, hint, keywords)
        })
    }
}

/// The row whose cog holds the rows being declared.
struct Parent {
    label: String,
    off: bool,
    /// Its cog and every cog around it, outermost first: a link or "Go to"
    /// opens them all, or a row behind two cogs stays hidden.
    cogs: Vec<egui::Id>,
}

/// What the next row is (set by the calls just before it).
#[derive(Default)]
struct Next {
    experimental: bool,
    wide: bool,
    below: bool,
    /// The enclosing group already names this full-width control.
    section_body: bool,
    /// One of a long series (`series`).
    series: bool,
    /// Enter on it changes nothing at once (`steady`).
    steady: bool,
    /// Its `subs` always show under it, without a cog.
    unfolded: bool,
    /// Not greyed behind a cog that is off: another setting uses it too.
    live: bool,
    /// Only opens another page or row (`link`, `link_setting`): a pointer,
    /// not a row a link has to reach.
    jump: bool,
    /// Its control works outside the Preferences window too (`anywhere`).
    anywhere: bool,
    /// The palette may use its control as it is (`at_once`).
    at_once: bool,
    /// It is only a button (`press`), and what that asks first (`asks`).
    press: bool,
    asks: String,
    about: Option<About>,
    /// The button only opens something (`opens`).
    opens: bool,
    keywords: String,
}

/// A row of Preferences as the command palette knows it ahead of time
/// (`Mode::Collect`), in the interface's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingRow {
    pub page: Page,
    pub tab: usize,
    /// The row, on its page and tab (`Cx::row_id`).
    pub id: egui::Id,
    /// The cogs it is behind, outermost first.
    pub cogs: Vec<egui::Id>,
    pub label: String,
    pub hint: String,
    /// Where it lives: its page, tab, group and the row whose cog it is
    /// behind.
    pub place: Vec<String>,
    /// The names of its choices and the like (`Cx::keywords`).
    pub keywords: String,
    /// The other names the catalogues give it (`prefs-keywords-<the label's
    /// key>`).
    pub other_names: Vec<String>,
    /// What names it in every language: its link id, else where it stands.
    pub key: String,
    /// Its control can be drawn outside the Preferences window: it only
    /// touches the settings, or needs nothing the window alone has.
    pub inline: bool,
    /// One of a long series of rows (`Cx::series`).
    pub series: bool,
    /// Enter on it in the palette may change something at once: a switch,
    /// a button, or a control of its page's own.
    pub acts: bool,
    /// It is only a button, and one that may take something away: what the
    /// palette asks before it presses it (`Cx::asks`).
    pub asks: Option<String>,
    /// It is only a button that opens something: the palette closes then.
    pub opens: bool,
}

/// What a button takes something away from, when its page chooses it as it
/// is drawn and it can change by itself (`Cx::about`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct About {
    pub id: String,
    pub name: String,
}

/// What a click on a row that is only a button does (`Cx::press`).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Press {
    /// It acts, as on its page.
    #[default]
    Acts,
    Acted,
    /// The palette asks first: nothing happens yet.
    Held,
    Asked,
    /// The question asked was about something else than the button is for
    /// now (`Cx::about`): it ends, and nothing happens.
    Withdrawn,
}

/// Where the command palette draws the control of a row, and what the row
/// says of itself this frame.
#[derive(Clone, Debug)]
pub(crate) struct Slot {
    pub page: Page,
    pub tab: usize,
    pub id: egui::Id,
    /// The room of the control, `None`: only asked about.
    pub room: Option<Rect>,
    /// A click on its button does nothing yet (`Press::Held`).
    pub held: bool,
    /// Where the dot of a modified row goes.
    pub dot: egui::Pos2,
    /// The row is there (answered, as what follows).
    pub shown: bool,
    /// It is greyed: by another setting, or by an RLVa lock.
    pub off: bool,
    pub changed: bool,
    /// What its button did on this frame, for a row that is only one.
    pub press: Press,
    pub size: Vec2,
    /// The parts of the control the keyboard can reach, and whether the
    /// first one is only ever clicked (a switch, a list's button).
    pub parts: Vec<(egui::Id, bool)>,
    /// Enter only goes into the control, which is no switch: the keyboard
    /// moves to a slider, a field or the first of some choices, or a list or
    /// the color picker opens.
    pub goes_in: bool,
    /// The dot that puts a modified row back.
    pub reset: Option<egui::Id>,
}

/// The rows the command palette asks for, and those met on the tabs it had
/// to run through for them.
pub(super) struct Slots<'a> {
    pub wanted: &'a mut [Slot],
    pub met: &'a mut HashSet<egui::Id>,
}

/// Room between the two columns, and the width under which there is one.
const GAP: f32 = 24.0;
const TWO_COLUMNS: f32 = 660.0;
/// The gutter of the modified dot, left of the label.
const GUTTER: f32 = 18.0;
/// Room between a row's control and the row's right edge.
const EDGE: f32 = 10.0;
/// Indent of the rows under a cog.
const SUB_INDENT: f32 = 18.0;
/// Width of a row's cog.
const COG_W: f32 = 40.0;
const ROW_MIN_H: f32 = 34.0;

/// The dot of the modified row `id`.
fn reset_id(id: egui::Id) -> egui::Id {
    id.with("reset")
}

/// The rows laid out so far: the current line of the two columns.
#[derive(Default)]
struct Grid {
    left: f32,
    width: f32,
    /// The column the next row takes, and whether a line is under way.
    col: usize,
    open: bool,
    top: f32,
    height: f32,
    indent: f32,
    /// The right edge of the line's widest control, past `left + width`
    /// when one does not fit the window (#4935): the line takes it, so the
    /// page scrolls sideways to it.
    right: f32,
}

pub(super) struct Cx<'a> {
    pub ui: &'a mut egui::Ui,
    pub p: Palette,
    pub s: &'a mut Settings,
    pub st: &'a mut OptionsUi,
    pub r: &'a mut OptionsResult,
    d: &'a Settings,
    mode: Mode,
    number_width: f32,
    words: Vec<String>,
    /// The search shows the rows found with a word one letter off: none
    /// was found as typed (`Counts::forgive_typos`).
    typos: bool,
    page: Page,
    tab: usize,
    group: String,
    /// The current group's `fold_key` (none for an untitled one).
    group_key: Option<String>,
    /// The search or modified view still has to title the current group.
    group_untitled: bool,
    /// The last row declared: the parent of the `subs` that follow, and
    /// whether they show without a cog (`unfolded`).
    last: Option<(egui::Id, String, bool)>,
    /// Inside a parent's `subs`: its label (shown before the row in the
    /// search) and whether it is off (its rows greyed).
    parent: Option<Parent>,
    next: Next,
    grid: Grid,
    /// The background of an open cog's block: its top and the shape kept for it.
    block: Option<(f32, egui::layers::ShapeIdx)>,
    pub counts: Counts,
    /// Rows declared so far (the number on a cog).
    rows_seen: usize,
    /// Rows drawn (a borrowed pass draws only the rows it picked).
    pub drawn: usize,
    /// The rows of the group are greyed (`greyed`).
    greyed: bool,
    /// The rows of the group are a long series (`series`).
    series: bool,
    /// A conditional branch retained for search and counting, but hidden on its page.
    hidden_on_page: bool,
    /// Rows this computer has no use for (`where_supported`): out of the
    /// search and of its counts.
    unsupported: bool,
    /// Another page's rows drawn here too (`borrow`): the settings they
    /// edit; the page's other rows, groups and notes are skipped.
    pick: Option<Vec<&'static str>>,
    // Reuse the row's path buffer across this page pass.
    row_paths: Vec<&'static str>,
    /// The next row's own link id (`link_as`), then the current row's; and
    /// the link id a row owns (`row_link`). Kept across rows, so a page
    /// pass allocates them once.
    next_link: String,
    current_link: String,
    link_buf: String,
    pub collected: Vec<(Page, &'static str)>,
    /// `Mode::Collect`: each setting a row edits, with its label, its hint
    /// and the label's other names (`prefs-keywords-<key>`).
    pub described: Vec<(&'static str, String, String, Vec<String>)>,
    /// `Mode::Collect`: each row's link ids, with its label and whether the
    /// row links to that one destination only.
    pub linked: Vec<(String, String, bool)>,
    /// `Mode::Collect`: each row that shows its label, with the links it
    /// can take (`linked`'s, empty: none), for the test that every row has
    /// one.
    pub link_rows: Vec<(Page, String, Vec<(String, bool)>)>,
    /// `Mode::Collect`: the catalogue key of each row's label, with its
    /// page (the keys `prefs-keywords-<key>` may name).
    #[cfg(test)]
    pub label_keys: Vec<(Page, &'static str)>,
    /// `Mode::Collect`: every row but the ones that only lead to another.
    pub rows: Vec<SettingRow>,
    /// Only the rows the command palette asks for are drawn, each in its
    /// slot (`Mode::Search`).
    pub slots: Option<Slots<'a>>,
    /// A setting changed (the app saves and applies them).
    pub changed: bool,
}

impl<'a> Cx<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ui: &'a mut egui::Ui,
        p: Palette,
        s: &'a mut Settings,
        d: &'a Settings,
        st: &'a mut OptionsUi,
        r: &'a mut OptionsResult,
        mode: Mode,
        query: &str,
    ) -> Self {
        // DragValue uses interact_size.x for its button AND text editor.
        // Reserve its slot before measuring the right-aligned controls:
        // changing digits, units or a named value must not move the rail.
        // Measured once per frame and font: Phototools makes several `Cx`
        // in a frame (one per collapsing section).
        let number_width = if mode.draws() {
            let font = ui.style().drag_value_text_style.resolve(ui.style());
            let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
            let pad = ui.spacing().button_padding.x;
            match &st.number_width {
                Some((at, f, width, padding)) if *at == pass && *f == font && *padding == pad => *width,
                _ => {
                    let width = [
                        i32::MIN.to_string(),
                        format!("65536{}", aurora_i18n::tr!("bandwidth-kbps-suffix")),
                        aurora_i18n::tr!("ui-options-away-disabled").to_owned(),
                        aurora_i18n::tr!("ui-options-unlimited").to_owned(),
                    ]
                    .into_iter()
                    .map(|text| ui.painter().layout_no_wrap(text, font.clone(), p.ink).size().x)
                    .fold(0.0, f32::max)
                        + 2.0 * pad;
                    st.number_width = Some((pass, font, width, pad));
                    width
                }
            }
        } else {
            0.0
        };
        // the counts' typo verdict holds for the search they were taken for
        // only: on the frame the query changes, the rows match as typed
        let typos = mode == Mode::Search && st.counts.typos && st.counted.as_ref().is_some_and(|(_, counted)| counted == query);
        let words = words(query);
        if !words.is_empty() {
            st.answers.search(&words);
        }
        Cx {
            ui,
            p,
            s,
            st,
            r,
            d,
            mode,
            number_width,
            words,
            typos,
            page: Page::Aurora,
            tab: 0,
            group: String::new(),
            group_key: None,
            group_untitled: false,
            last: None,
            parent: None,
            next: Next::default(),
            grid: Grid::default(),
            block: None,
            counts: Counts::default(),
            rows_seen: 0,
            drawn: 0,
            greyed: false,
            series: false,
            hidden_on_page: false,
            unsupported: false,
            pick: None,
            row_paths: Vec::new(),
            next_link: String::new(),
            current_link: String::new(),
            link_buf: String::new(),
            collected: Vec::new(),
            described: Vec::new(),
            linked: Vec::new(),
            link_rows: Vec::new(),
            #[cfg(test)]
            label_keys: Vec::new(),
            rows: Vec::new(),
            slots: None,
            changed: false,
        }
    }

    /// The rows that follow belong to this page and tab.
    pub fn enter(&mut self, page: Page, tab: usize) {
        self.page = page;
        self.tab = tab;
    }

    /// The next row carries the experimental mark.
    pub fn experimental(&mut self) -> &mut Self {
        self.next.experimental = true;
        self
    }

    /// The next row takes both columns (a wide control).
    pub fn wide(&mut self) -> &mut Self {
        self.next.wide = true;
        self
    }

    /// The next row takes both columns, its control under its label (a
    /// text, a list).
    pub fn below(&mut self) -> &mut Self {
        self.next.wide = true;
        self.next.below = true;
        self
    }

    /// A group's single control: keep its label for search and navigation,
    /// without repeating the section heading on the normal page.
    pub fn section_body(&mut self) -> &mut Self {
        self.next.section_body = true;
        self.below()
    }

    /// The `subs` of the next row always show under it, as behind an open
    /// cog, and it has no cog: for the one value its switch is turned on
    /// to set (a frame rate limit).
    pub fn unfolded(&mut self) -> &mut Self {
        self.next.unfolded = true;
        self
    }

    /// The next row stays live behind a cog that is off, when `on`: another
    /// setting that is on uses its value too (the friends' color, which
    /// also tints the friends' plates).
    pub fn live(&mut self, on: bool) -> &mut Self {
        self.next.live = on;
        self
    }

    /// The control of the next row works outside the Preferences window: it
    /// uses the state and the result every frame has (`row_with`), but no
    /// dialog, typed text or list of the window's own. The command palette
    /// then draws it in place; the controls of `row` always do.
    pub fn anywhere(&mut self) -> &mut Self {
        self.next.anywhere = true;
        self
    }

    /// The rows that follow, to the end of their group, are greyed (what
    /// they set means nothing in the state of another setting).
    pub fn greyed(&mut self, off: bool) {
        self.greyed = off;
    }

    /// Greys the rows that follow when `off` too, on top of what greys them
    /// already (a branch hidden on its page, shown greyed in search).
    pub fn also_greyed(&mut self, off: bool) {
        self.greyed |= off;
    }

    /// Hide an inactive branch on its page, while retaining its settings
    /// in search, modified views, reset and declaration passes.
    pub fn conditional(&mut self, visible: bool, body: impl FnOnce(&mut Self)) {
        if self.mode != Mode::Show || visible {
            let before = self.greyed;
            let hidden = self.hidden_on_page;
            self.greyed |= !visible;
            self.hidden_on_page |= !visible;
            body(self);
            self.hidden_on_page = hidden;
            self.greyed = before;
        }
    }

    /// `conditional` for rows this computer has no use for (its system gives
    /// them nothing to follow), not a branch another setting turns on: left
    /// out of the search and of its counts too, where they would lead to a
    /// page that never shows them. The modified view, the resets and the
    /// declaration passes still go through them.
    pub fn where_supported(&mut self, supported: bool, body: impl FnOnce(&mut Self)) {
        let before = self.unsupported;
        self.unsupported |= !supported;
        self.conditional(supported, body);
        self.unsupported = before;
    }

    /// A search is under way: the rows' `keywords` are read (a page skips
    /// building costly ones otherwise).
    pub fn searching(&self) -> bool {
        !self.words.is_empty()
    }

    /// More words the search finds the next row by (the names of its
    /// choices, the keys of a shortcut).
    pub fn keywords(&mut self, words: &str) -> &mut Self {
        self.next.keywords.push(' ');
        self.next.keywords.push_str(words);
        self
    }

    /// The next row, or every row of the next group, is one of a long series
    /// named like what they are for: the key or the button of each command,
    /// the sound of each event, the color of each kind of name. The palette
    /// lists them after the settings and the commands of those words.
    pub fn series(&mut self) -> &mut Self {
        self.next.series = true;
        self
    }

    /// The next row edits no saved setting, and the palette may use its
    /// control all the same, at once: a switch that switches back, a picture.
    /// Without this, `asks`, `opens` or `steady`, such a row leads to its
    /// page, or asks first when it is only a button (`press`).
    pub fn at_once(&mut self) -> &mut Self {
        self.next.at_once = true;
        self
    }

    /// The next row's button (`press`) only opens something: a window, a
    /// folder, a page. The palette presses it at once.
    pub fn opens(&mut self) -> &mut Self {
        self.next.opens = true;
        self.at_once()
    }

    /// What the palette asks before it presses the next row's button
    /// (`press`), which resets, deletes or signs out: "Press Enter again to
    /// …".
    pub fn asks(&mut self, question: &str) -> &mut Self {
        question.clone_into(&mut self.next.asks);
        self
    }

    /// What the next row's button (`press`) acts on, when it can become
    /// another one between the palette's question and its answer: the
    /// controller unplugged, the page takes the next one. The question names
    /// it, and an answer never acts on another.
    pub fn about(&mut self, id: &str, name: &str) -> &mut Self {
        self.next.about = Some(About {
            id: id.to_owned(),
            name: name.to_owned(),
        });
        self
    }

    /// The next row's control only takes the keyboard or opens its choices:
    /// Enter on it in the palette changes nothing yet.
    pub fn steady(&mut self) -> &mut Self {
        self.next.steady = true;
        self
    }

    /// The next row's "Copy link to setting" id, for a row with no setting
    /// path of its own to link: one that edits no saved setting (a system
    /// state, a button: `system.slurl_links`), or one item of a setting
    /// shared by many rows (`keybinds.Forward`). A stable ASCII identifier
    /// (`slapp::preference_link`), never translated text; its reset and
    /// modified dot still come from the row's `Track`.
    pub fn link_as(&mut self, id: impl std::fmt::Display) -> &mut Self {
        use std::fmt::Write as _;
        self.next_link.clear();
        let _ = write!(self.next_link, "{id}");
        self
    }

    /// The link id this row owns, left in `link_buf`: its own (`link_as`),
    /// or the first of its settings whose link leads to this row. With
    /// `wanted`, whether the row owns that one.
    fn row_link(&mut self, t: &dyn Track, label: &str, wanted: Option<&str>) -> bool {
        if !self.current_link.is_empty() {
            self.link_buf.clone_from(&self.current_link);
            return wanted.is_none_or(|w| w == self.link_buf) && owns(&self.link_buf, label, true, true);
        }
        self.row_paths.clear();
        t.paths(&mut self.row_paths);
        let sole = self.row_paths.len() == 1;
        for path in &self.row_paths {
            link_id(path, &mut self.link_buf);
            if wanted.is_none_or(|w| w == self.link_buf) && owns(&self.link_buf, label, sole, false) {
                return true;
            }
        }
        false
    }

    /// The rows of another page's tab that edit `paths`, drawn here as well
    /// (Accessibility gathers settings that live on other pages). They are
    /// that page's own declarations, so the same setting, help, modified
    /// dot and control; only drawn: the search, the modified view, the
    /// counts and the resets reach them on their page, a setting keeping
    /// one page. They show in the order of that page, without its cogs.
    pub fn borrow(&mut self, page: Page, tab: usize, paths: &[&'static str]) {
        if self.mode != Mode::Show || self.pick.is_some() {
            return;
        }
        self.pick = Some(paths.to_vec());
        super::pages::draw(self, page, tab);
        self.pick = None;
        self.last = None;
        self.parent = None;
    }

    /// A titled group of rows: a small-caps title and its line, then the
    /// rows in two columns. An empty `title` is an untitled group: no title
    /// bar and no space after it, for a window whose collapsing sections
    /// name their rows (Phototools).
    pub fn group(&mut self, title: &str, body: impl FnOnce(&mut Self)) {
        let mut body = Some(body);
        self.group_dyn(title, &mut |cx| {
            if let Some(body) = body.take() {
                body(cx);
            }
        });
    }

    /// `group` for every group: one copy, not one per body
    /// (`widgets::dyn_body`).
    fn group_dyn(&mut self, title: &str, body: &mut dyn FnMut(&mut Self)) {
        self.series = std::mem::take(&mut self.next.series);
        if self.pick.is_some() {
            // a borrowed row joins the group it is shown in
            let before = std::mem::replace(&mut self.group, title.to_owned());
            body(self);
            self.group = before;
            self.greyed = false;
            self.series = false;
            self.last = None;
            return;
        }
        self.end_block();
        self.end_line();
        let before = std::mem::replace(&mut self.group, title.to_owned());
        let key = (!title.is_empty()).then(|| fold_key(self.page, self.tab, title));
        let before_key = std::mem::replace(&mut self.group_key, key);
        // an untitled group (Phototools' collapsing sections name theirs)
        // draws no title bar; a titled one folds under it on its page (the
        // search and the modified view always show their rows)
        let mut folded = false;
        if self.mode == Mode::Show
            && let Some(key) = self.group_key.clone()
        {
            folded = self.s.preferences_folded.contains(&key);
            let hidden = if folded {
                self.st.group_modified.get(&key).copied().unwrap_or(0)
            } else {
                0
            };
            if self.group_title(title, folded, hidden) {
                if folded {
                    self.s.preferences_folded.remove(&key);
                } else {
                    self.s.preferences_folded.insert(key);
                }
                folded = !folded;
                self.r.folds_changed = true;
            }
        }
        self.group_untitled = matches!(self.mode, Mode::Search | Mode::Modified);
        if !folded {
            body(self);
        }
        self.end_block();
        self.end_line();
        if !title.is_empty() && (self.mode == Mode::Show || (self.mode.draws() && !self.group_untitled)) {
            // folded headings read as one list
            self.ui.add_space(if folded { 2.0 } else { 14.0 });
        }
        self.group = before;
        self.group_key = before_key;
        self.group_untitled = false;
        self.greyed = false;
        self.series = false;
        self.last = None;
    }

    /// A line of text under the group's title (shown on the page only).
    pub fn note(&mut self, text: &str) {
        if self.mode != Mode::Show || self.pick.is_some() {
            return;
        }
        self.end_block();
        self.row_note(text);
    }

    /// A line of text under the row just drawn, inside the block of an open
    /// cog where there is one (shown on the page only).
    pub fn row_note(&mut self, text: &str) {
        if self.mode != Mode::Show || self.pick.is_some() {
            return;
        }
        self.end_line();
        let x = self.ui.available_rect_before_wrap().left() + GUTTER + self.grid.indent;
        self.ui.horizontal(|ui| {
            ui.add_space(x - ui.cursor().left());
            ui.add(egui::Label::new(egui::RichText::new(text).size(11.5).color(self.p.muted)).wrap());
        });
        self.ui.add_space(4.0);
    }

    /// A two-line status block under a row (shown on the page only): `line`
    /// in the normal ink, `detail` muted below it.
    pub fn status(&mut self, line: &str, detail: &str) {
        if self.mode != Mode::Show || self.pick.is_some() {
            return;
        }
        self.end_block();
        self.end_line();
        let x = self.ui.available_rect_before_wrap().left() + GUTTER + self.grid.indent;
        self.ui.horizontal(|ui| {
            ui.add_space(x - ui.cursor().left());
            ui.vertical(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(line).size(12.0).color(self.p.ink)).wrap());
                ui.add(egui::Label::new(egui::RichText::new(detail).size(11.5).color(self.p.muted)).wrap());
            });
        });
        self.ui.add_space(4.0);
    }

    /// A framed notice at the top of an experimental page: the experimental
    /// mark, then `text`, on the surface of an open cog's block (shown on
    /// the page only).
    pub fn experimental_notice(&mut self, text: &str) {
        if self.mode != Mode::Show || self.pick.is_some() {
            return;
        }
        self.end_block();
        self.end_line();
        const PAD: f32 = 12.0;
        const MARK: f32 = 16.0;
        let p = self.p;
        let width = self.ui.available_width();
        let galley = self.ui.painter().layout(
            text.to_owned(),
            egui::FontId::proportional(12.5),
            p.ink,
            (width - 3.0 * PAD - MARK).max(1.0),
        );
        let height = galley.size().y.max(MARK) + 2.0 * PAD;
        let (rect, _) = self.ui.allocate_exact_size(vec2(width, height), Sense::hover());
        self.ui.painter().rect_filled(rect, self.ui.visuals().window_corner_radius, p.field);
        let mark = Rect::from_min_size(pos2(rect.left() + PAD, rect.top() + PAD), Vec2::splat(MARK));
        crate::ui::widgets::experimental_mark(self.ui, &p, mark, egui::Id::unique(("preferences-notice", self.page)));
        let text_top = rect.top() + PAD + (MARK - galley.size().y).max(0.0) / 2.0;
        self.ui.painter().galley(pos2(mark.right() + PAD, text_top), galley, p.ink);
        self.ui.add_space(14.0);
    }

    /// Settings the page resets without a row of their own (they follow
    /// another row, or another window edits them).
    pub fn track(&mut self, t: &dyn Track) {
        match self.mode {
            Mode::Reset if !self.rlva_locked(t) => t.reset(self.s, self.d),
            Mode::Collect => {
                let mut paths = Vec::new();
                t.paths(&mut paths);
                self.collected.extend(paths.into_iter().map(|p| (self.page, p)));
            }
            _ => {}
        }
    }

    fn rlva_locked(&self, track: &dyn Track) -> bool {
        if !self.st.rlva_camera_preset_locked && !self.st.rlva_camera_fov_locked {
            return false;
        }
        let locks = crate::settings::registry::Locks {
            camera_preset: self.st.rlva_camera_preset_locked,
            camera_fov: self.st.rlva_camera_fov_locked,
            ..Default::default()
        };
        let mut paths = Vec::new();
        track.paths(&mut paths);
        paths.iter().any(|path| locks.locked(path))
    }

    /// A row: `label` on the left (`hint` under the pointer), the control
    /// `body` draws on the right; `t` the settings it edits. True when the
    /// body reports a change.
    pub fn row(&mut self, label: &str, hint: &str, t: &dyn Track, body: impl FnOnce(&mut egui::Ui, &mut Settings) -> bool) -> bool {
        self.anywhere().row_with(label, hint, t, |ui, s, _, _| body(ui, s))
    }

    /// `row` whose control also needs the window's state or its result.
    pub fn row_with(
        &mut self,
        label: &str,
        hint: &str,
        t: &dyn Track,
        body: impl FnOnce(&mut egui::Ui, &mut Settings, &mut OptionsUi, &mut OptionsResult) -> bool,
    ) -> bool {
        let mut body = Some(body);
        self.row_dyn(label, hint, t, &mut |ui, s, st, r| {
            body.take().is_some_and(|body| body(ui, s, st, r))
        })
    }

    /// A row that is only a button and edits no saved setting of its own:
    /// `face` draws it and says whether it was clicked, `act` does it and
    /// says whether a setting changed. On its page it acts at once. In the
    /// palette, where a word and Enter reach it unseen, it asks first
    /// (`asks`), unless it is known to be harmless (`opens`, `at_once`).
    pub fn press(
        &mut self,
        label: &str,
        hint: &str,
        face: impl FnOnce(&mut egui::Ui, &Settings, &OptionsUi) -> bool,
        act: impl FnOnce(&mut Settings, &mut OptionsUi, &mut OptionsResult) -> bool,
    ) -> bool {
        self.next.press = true;
        self.anywhere().row_with(label, hint, &Nothing, |ui, s, st, r| {
            if !face(ui, s, st) {
                return false;
            }
            if st.press == Press::Held {
                st.press = Press::Asked;
                return false;
            }
            st.press = Press::Acted;
            #[cfg(test)]
            if let Some(pressed) = &mut st.stand_in {
                pressed.push(label.to_owned());
                return false;
            }
            act(s, st, r)
        })
    }

    /// `row_with` for every row of Preferences: one copy, not one per
    /// control (`widgets::dyn_body`).
    fn row_dyn(&mut self, label: &str, hint: &str, t: &dyn Track, body: &mut RowBody<'_>) -> bool {
        let next = std::mem::take(&mut self.next);
        std::mem::swap(&mut self.next_link, &mut self.current_link);
        self.next_link.clear();
        self.rows_seen += 1;
        let id = self.row_id(label);
        self.last = Some((id, label.to_owned(), next.unfolded));
        if let Some(pick) = &self.pick {
            let mut paths = Vec::new();
            t.paths(&mut paths);
            if !paths.iter().any(|p| pick.contains(p)) {
                return false;
            }
        }
        if self.slots.is_some() {
            return self.slot_row(id, t, &next, body);
        }
        let modified = t.modified(self.s, self.d);
        match self.mode {
            Mode::Reset => {
                if !self.rlva_locked(t) {
                    t.reset(self.s, self.d);
                }
                return false;
            }
            Mode::Collect => {
                #[cfg(test)]
                if let Some(key) = aurora_i18n::key_of(label) {
                    self.label_keys.push((self.page, key));
                }
                let mut paths = Vec::new();
                t.paths(&mut paths);
                let keywords = label_keywords(label);
                self.described.extend(
                    paths
                        .iter()
                        .map(|path| (*path, label.to_owned(), hint.to_owned(), keywords.clone())),
                );
                let first = self.linked.len();
                if self.current_link.is_empty() {
                    let sole = paths.len() == 1;
                    for path in &paths {
                        let mut link = String::new();
                        link_id(path, &mut link);
                        self.linked.push((link, label.to_owned(), sole));
                    }
                } else {
                    self.linked.push((self.current_link.clone(), label.to_owned(), true));
                }
                // (a section's body has no label of its own to copy from; a
                // jump only points at another row)
                if !next.section_body && !next.jump {
                    let links = self.linked[first..].iter().map(|(id, _, sole)| (id.clone(), *sole)).collect();
                    self.link_rows.push((self.page, label.to_owned(), links));
                }
                if !next.jump {
                    let link = self.linked.get(first).map(|(link, _, _)| link.clone());
                    self.collect_row(id, label, hint, &next, link, !paths.is_empty());
                }
                self.collected.extend(paths.into_iter().map(|p| (self.page, p)));
                return false;
            }
            Mode::Count => {
                if !self.hidden_on_page
                    && let Some(wanted) = self.st.pending_setting.take()
                {
                    if self.row_link(t, label, Some(&wanted)) {
                        self.st.go_to = Some((self.page, self.tab, Some(RowFlash::Link(id))));
                        self.st.open_parent = self.parent.as_ref().map(|p| p.cogs.clone()).unwrap_or_default();
                        self.st.open_group = self.group_key.clone();
                        #[cfg(test)]
                        {
                            self.st.link_row = Some(label.to_owned());
                        }
                    } else {
                        self.st.pending_setting = Some(wanted);
                    }
                }
                if modified {
                    Counts::add(&mut self.counts.modified, self.page);
                    if let Some(key) = &self.group_key {
                        *self.st.group_modified.entry(key.clone()).or_default() += 1;
                    }
                }
                // a row asked by its label in a folded section: unfold it
                if self
                    .st
                    .reveal
                    .is_some_and(|(page, tab, l)| page == self.page && tab == self.tab && l == label)
                    && let Some(key) = &self.group_key
                    && self.s.preferences_folded.contains(key)
                {
                    self.st.open_group = Some(key.clone());
                }
                match self.hit(label, hint, &next.keywords) {
                    Hit::Exact => Counts::add(&mut self.counts.hits, self.page),
                    Hit::Typo => Counts::add(&mut self.counts.near, self.page),
                    Hit::No => {}
                }
                // a row asked by its label behind a closed cog: open it
                if let Some(parent) = &self.parent
                    && self
                        .st
                        .reveal
                        .is_some_and(|(page, tab, l)| page == self.page && tab == self.tab && l == label)
                {
                    self.st.open_subs.extend(parent.cogs.iter().copied());
                }
                return false;
            }
            Mode::Search => {
                if !self.shown_by_search(label, hint, &next.keywords) {
                    return false;
                }
            }
            Mode::Modified if !modified => return false,
            _ => {}
        }
        if self.mode == Mode::Show
            && self
                .st
                .reveal
                .is_some_and(|(page, tab, l)| page == self.page && tab == self.tab && l == label)
        {
            self.st.reveal = None;
            self.st.flash = Some((RowFlash::GoTo(id), self.ui.input(|i| i.time)));
            self.st.flash_scroll = true;
        }
        if self.group_untitled {
            self.end_line();
            self.crumb();
            self.group_untitled = false;
        }
        self.drawn += 1;
        let changed = self.draw_row(id, label, hint, t, modified, &next, body);
        self.changed |= changed;
        changed
    }

    fn collect_row(&mut self, id: egui::Id, label: &str, hint: &str, next: &Next, link: Option<String>, edits: bool) {
        let tabs = self.page.tabs();
        let tab = tabs.get(self.tab).filter(|_| tabs.len() > 1).copied().unwrap_or_default();
        let parent = self.parent.as_ref().map_or("", |p| p.label.as_str());
        let mut place: Vec<String> = Vec::new();
        for part in [self.page.name(), tab, self.group.as_str(), parent] {
            if !part.is_empty() && place.last().is_none_or(|last| last != part) {
                place.push(part.to_owned());
            }
        }
        // a setting shown on two pages is two rows with one link
        let what = link.unwrap_or_else(|| aurora_i18n::key_of(label).map_or_else(|| label.to_owned(), str::to_owned));
        // (what edits no saved setting is not used from afar by accident)
        let known = edits || next.press || next.at_once || next.steady;
        let inline = known && next.anywhere && !next.below && !next.section_body;
        let asks = (next.press && !next.at_once).then(|| match next.asks.as_str() {
            "" => aurora_i18n::tr!("command-search-asks").to_owned(),
            own => own.to_owned(),
        });
        self.rows.push(SettingRow {
            page: self.page,
            tab: self.tab,
            id,
            cogs: self.parent.as_ref().map(|p| p.cogs.clone()).unwrap_or_default(),
            label: label.to_owned(),
            hint: hint.to_owned(),
            place,
            keywords: next.keywords.trim().to_owned(),
            other_names: label_keywords(label),
            key: format!("{}.{}:{what}", self.page.key(), self.tab),
            inline,
            series: next.series || self.series,
            acts: inline && !next.steady,
            asks,
            opens: next.opens,
        });
    }

    /// A row while the command palette draws: its control in the slot asked
    /// for it, as `draw_row` draws it on the page; nothing for the others.
    fn slot_row(&mut self, id: egui::Id, t: &dyn Track, next: &Next, body: &mut RowBody<'_>) -> bool {
        if self.unsupported {
            return false;
        }
        let Some(slots) = self.slots.take() else { return false };
        // (two branches of a page may declare the same row: the first one
        // the page shows is the row)
        let slot = slots
            .wanted
            .iter_mut()
            .find(|slot| slot.id == id && slot.page == self.page && slot.tab == self.tab && !slot.shown);
        slots.met.insert(id);
        let mut changed = false;
        if let Some(slot) = slot {
            slot.shown = true;
            slot.off = self.row_off(t, next);
            if let Some(room) = slot.room {
                let own = id.with("palette");
                let layer = self.ui.layer_id();
                let drawn = |ui: &egui::Ui| ui.ctx().viewport(|v| v.this_pass.widgets.get_layer(layer).count());
                let before = drawn(self.ui);
                // (compared on the frame that acts, with what it would act on)
                let asked = self.st.asked_about.as_ref().filter(|(row, _)| *row == id).map(|(_, about)| about);
                let withdrawn = asked.is_some() && asked != next.about.as_ref();
                let unasked = asked.is_none() && next.about.is_some();
                self.st.press = if slot.held || withdrawn || unasked {
                    Press::Held
                } else {
                    Press::Acts
                };
                // (its own id, not one counted from the palette's: the list
                // around it changes while it is used)
                crate::ui::widgets::take_drawn(self.ui.ctx());
                (changed, slot.size) = self.draw_control(egui::UiBuilder::new().scope_id(own), room, slot.off, body);
                slot.press = std::mem::take(&mut self.st.press);
                if withdrawn {
                    slot.press = Press::Withdrawn;
                    self.st.asked_about = None;
                } else if slot.press == Press::Asked {
                    self.st.asked_about = next.about.clone().map(|about| (id, about));
                }
                let kinds = crate::ui::widgets::take_drawn(self.ui.ctx());
                let parts: Vec<(egui::Id, bool, bool)> = self.ui.ctx().viewport(|v| {
                    let parts = v.this_pass.widgets.get_layer(layer).skip(before);
                    let reached = parts.filter(|w| w.sense.is_focusable());
                    reached.map(|w| (w.id, !w.sense.senses_drag(), w.enabled)).collect()
                });
                let pair = |&(part, only_clicked, _): &(egui::Id, bool, bool)| (part, only_clicked);
                slot.parts = parts.iter().filter(|(.., enabled)| *enabled).map(pair).collect();
                // (greyed as a whole, it is still the same control)
                let control = if slot.parts.is_empty() {
                    parts.iter().map(pair).collect()
                } else {
                    slot.parts.clone()
                };
                slot.goes_in = match control.as_slice() {
                    [] => false,
                    // (three radio buttons, two of them greyed: Enter would
                    // choose the third)
                    [(only, true)] => kinds.opener == Some(*only),
                    [(first, _), ..] => kinds.switch != Some(*first),
                };
                if t.modified(self.s, self.d) {
                    slot.reset = (!self.rlva_locked(t)).then(|| reset_id(own));
                    changed |= self.modified_dot(own, t, slot.dot);
                }
                slot.changed = changed;
            }
        }
        self.slots = Some(slots);
        self.changed |= changed;
        changed
    }

    /// The rows behind the cog of the row just declared. `off`: that row
    /// is off, they are greyed and its cog dimmed. On the page they show
    /// while its cog is open; the search, the modified view and the resets
    /// always go through them. Under an `unfolded` row they always show.
    pub fn subs(&mut self, off: bool, body: impl FnOnce(&mut Self)) {
        let mut body = Some(body);
        self.subs_dyn(off, &mut |cx| {
            if let Some(body) = body.take() {
                body(cx);
            }
        });
    }

    /// `subs` for every cog: one copy, not one per body
    /// (`widgets::dyn_body`).
    fn subs_dyn(&mut self, off: bool, body: &mut dyn FnMut(&mut Self)) {
        let Some((id, label, unfolded)) = self.last.take() else {
            body(self);
            return;
        };
        let mut cogs = self.parent.as_ref().map_or_else(Vec::new, |p| p.cogs.clone());
        cogs.push(id);
        let before = self.parent.replace(Parent { label, off, cogs });
        match self.mode {
            // borrowed: a row behind a cog shows on its own, greyed while
            // its parent is off
            Mode::Show if self.pick.is_some() => body(self),
            Mode::Count if unfolded => body(self),
            Mode::Count => {
                // the number shown on the cog, and whether to dim it (the
                // hidden rows still count for their page)
                let rows = self.rows_seen;
                body(self);
                self.st.subs.insert(id, (self.rows_seen - rows, off));
                if self.st.demo_open_cogs {
                    self.st.open_subs.insert(id);
                }
            }
            Mode::Show => {
                if unfolded || self.st.open_subs.contains(&id) {
                    // greyed one by one while the parent is off (`draw_row`)
                    let indent = self.grid.indent;
                    self.grid.indent += SUB_INDENT;
                    body(self);
                    self.end_line();
                    self.end_block();
                    self.grid.indent = indent;
                    if unfolded {
                        // two in a row read as two blocks, not one
                        self.ui.add_space(6.0);
                    }
                }
            }
            _ => body(self),
        }
        self.parent = before;
        self.last = None;
    }

    /// A switch.
    pub fn toggle(&mut self, label: &str, hint: &str, f: &F<bool>) -> bool {
        let (p, get) = (self.p, f.get_mut);
        self.row(label, hint, f, |ui, s| super::toggle(ui, &p, get(s)))
    }

    /// A slider of the setting's own values.
    pub fn slider<T: egui::emath::Numeric + PartialEq + Clone>(
        &mut self,
        label: &str,
        hint: &str,
        f: &F<T>,
        range: std::ops::RangeInclusive<T>,
        suffix: &str,
    ) -> bool {
        let get = f.get_mut;
        self.steady().row(label, hint, f, |ui, s| super::slider(ui, get(s), range, suffix))
    }

    /// A slider of whole values.
    pub fn slider_whole(&mut self, label: &str, hint: &str, f: &F<f32>, range: std::ops::RangeInclusive<f32>, suffix: &str) -> bool {
        let get = f.get_mut;
        self.steady()
            .row(label, hint, f, |ui, s| super::slider_whole(ui, get(s), range, suffix))
    }

    /// A slider moving by `step`, its value shown with no more decimals than
    /// the step has.
    pub fn slider_step(
        &mut self,
        label: &str,
        hint: &str,
        f: &F<f32>,
        range: std::ops::RangeInclusive<f32>,
        step: f64,
        suffix: &str,
    ) -> bool {
        let get = f.get_mut;
        self.steady()
            .row(label, hint, f, |ui, s| super::slider_step(ui, get(s), range, step, suffix))
    }

    /// A slider of named levels.
    pub fn stepped(&mut self, label: &str, hint: &str, f: &F<u8>, levels: &[&str]) -> bool {
        let (p, get) = (self.p, f.get_mut);
        self.keywords(&levels.join(" "));
        self.steady().row(label, hint, f, |ui, s| super::stepped(ui, &p, get(s), levels))
    }

    /// A drop-down list; its choices are found by the search too.
    pub fn combo<T: PartialEq + Copy + Clone>(&mut self, label: &str, hint: &str, f: &F<T>, choices: &[(T, &str)]) -> bool {
        let get = f.get_mut;
        let words: Vec<&str> = choices.iter().map(|(_, l)| *l).collect();
        self.keywords(&words.join(" "));
        self.steady().row(label, hint, f, |ui, s| super::combo(ui, get(s), choices))
    }

    /// A drop-down list whose choices with a reason are greyed, the reason
    /// on hover.
    pub fn combo_blocked<T: PartialEq + Copy + Clone>(
        &mut self,
        label: &str,
        hint: &str,
        f: &F<T>,
        choices: &[(T, &str, Option<&str>)],
    ) -> bool {
        let get = f.get_mut;
        let words: Vec<&str> = choices.iter().map(|(_, l, _)| *l).collect();
        self.keywords(&words.join(" "));
        self.steady().row(label, hint, f, |ui, s| super::combo_blocked(ui, get(s), choices))
    }

    /// A few choices side by side (`accent`: in Aurora's accent); a long
    /// one takes both columns.
    pub fn choice<T: PartialEq + Copy + Clone>(&mut self, label: &str, hint: &str, f: &F<T>, choices: &[(T, &str, bool)]) -> bool {
        let (p, get) = (self.p, f.get_mut);
        let words: Vec<&str> = choices.iter().map(|(_, l, _)| *l).collect();
        self.keywords(&words.join(" "));
        if super::segmented_width(self.ui, choices) > 230.0 {
            self.wide();
        }
        self.steady().row(label, hint, f, |ui, s| super::segmented(ui, &p, get(s), choices))
    }

    /// A colour.
    pub fn color(&mut self, label: &str, hint: &str, f: &F<crate::settings::Rgba>) -> bool {
        let (p, get) = (self.p, f.get_mut);
        self.steady()
            .row(label, hint, f, |ui, s| super::swatch(ui, &p, ui.scope_id().with("swatch"), get(s)))
    }

    /// A row that opens another page (`button` on its link).
    pub fn link(&mut self, label: &str, hint: &str, button: &str, page: Page, tab: usize) {
        let p = self.p;
        self.next.jump = true;
        self.row_with(label, hint, &Nothing, |ui, _, st, _| {
            if crate::ui::widgets::action_button(ui, &p, "arrow-right", button, crate::ui::widgets::ActionKind::Flat, vec2(0.0, 26.0))
                .clicked()
            {
                st.go_to = Some((page, tab, None));
            }
            false
        });
    }

    /// A row that opens the row of another page holding the setting `path`
    /// (`OptionsUi::open_setting`: its page and tab, the row lit), for a
    /// setting that lives elsewhere but is looked for here (#4942).
    pub fn link_setting(&mut self, label: &str, hint: &str, button: &str, path: &'static str) {
        let p = self.p;
        self.next.jump = true;
        self.row_with(label, hint, &Nothing, |ui, _, st, _| {
            if crate::ui::widgets::action_button(ui, &p, "arrow-right", button, crate::ui::widgets::ActionKind::Flat, vec2(0.0, 26.0))
                .clicked()
            {
                st.open_setting(path.to_owned());
            }
            false
        });
    }

    fn row_id(&self, label: &str) -> egui::Id {
        let parent = self.parent.as_ref().map_or("", |p| p.label.as_str());
        egui::Id::unique(("preferences-row", self.page, self.group.as_str(), parent, label))
    }

    /// How the search finds a row ([`Answer::new`]). Counting also tells the
    /// rows a word one letter off finds.
    fn hit(&mut self, label: &str, hint: &str, keywords: &str) -> Hit {
        if self.words.is_empty() || self.unsupported {
            return Hit::No;
        }
        match self.st.answers.of(label, hint, keywords).hit {
            Hit::Typo if self.mode != Mode::Count && !self.typos => Hit::No,
            hit => hit,
        }
    }

    /// The search draws the row: found as typed, or one letter off when
    /// nothing was found as typed.
    fn shown_by_search(&mut self, label: &str, hint: &str, keywords: &str) -> bool {
        self.hit(label, hint, keywords) != Hit::No
    }

    fn columns(&self) -> usize {
        if self.grid.width >= TWO_COLUMNS { 2 } else { 1 }
    }

    /// The width a control under its label has in a wide row.
    pub fn control_room(&self) -> f32 {
        self.ui.available_width() - self.grid.indent - GUTTER - EDGE
    }

    /// The rect of the next cell: one column, or the whole width.
    fn cell(&mut self, wide: bool) -> Rect {
        if (wide || self.columns() == 1) && self.grid.open && self.grid.col > 0 {
            self.end_line();
        }
        if !self.grid.open {
            let room = self.ui.available_rect_before_wrap();
            self.grid.left = room.left();
            self.grid.width = room.width();
            self.grid.top = room.top();
            self.grid.height = 0.0;
            self.grid.col = 0;
            self.grid.open = true;
        }
        let left = self.grid.left + self.grid.indent;
        let width = self.grid.width - self.grid.indent;
        let (x, w) = if wide || self.columns() == 1 {
            (left, width)
        } else {
            let w = (width - GAP) / 2.0;
            (left + self.grid.col as f32 * (w + GAP), w)
        };
        Rect::from_min_size(pos2(x, self.grid.top), vec2(w, f32::INFINITY))
    }

    fn placed(&mut self, height: f32, wide: bool) {
        self.grid.height = self.grid.height.max(height);
        if wide || self.columns() == 1 || self.grid.col == 1 {
            self.end_line();
        } else {
            self.grid.col = 1;
        }
    }

    /// Closes the line under way: the page's cursor goes below it.
    fn end_line(&mut self) {
        if !self.grid.open {
            return;
        }
        let width = self.grid.width.max(self.grid.right - self.grid.left);
        let rect = Rect::from_min_size(pos2(self.grid.left, self.grid.top), vec2(width, self.grid.height));
        self.ui.advance_cursor_after_rect(rect);
        self.grid.open = false;
        self.grid.col = 0;
        self.grid.height = 0.0;
        self.grid.right = 0.0;
    }

    /// Paints the background of an open cog's block, now that its end is known.
    fn end_block(&mut self) {
        let Some((top, shape)) = self.block.take() else { return };
        self.end_line();
        let room = self.ui.available_rect_before_wrap();
        let rect = Rect::from_min_max(pos2(room.left(), top), pos2(room.right(), self.ui.cursor().top()));
        let radius = self.ui.visuals().window_corner_radius;
        self.ui.painter().set(shape, Shape::rect_filled(rect, radius, self.p.field));
    }

    /// A group's heading: a click folds the rows under it. `hidden`: the
    /// modified rows a folded group hides. True when clicked.
    fn group_title(&mut self, title: &str, folded: bool, hidden: usize) -> bool {
        let p = self.p;
        let (rect, resp) = self.ui.allocate_exact_size(vec2(self.ui.available_width(), 26.0), Sense::click());
        let upper = title.ui_upper();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, upper.as_str()));
        // lit, and with the caret, of the interface's collapsing sections
        // (`widgets::collapsing`, whose own layout cannot hold the rows'
        // two columns nor fold them from the count pass)
        let hot = resp.hovered() || resp.has_focus();
        if hot {
            self.ui
                .painter()
                .rect_filled(rect, self.ui.visuals().window_corner_radius, p.raised);
        }
        let ink = if hot { p.ink } else { p.muted };
        let font = egui::FontId::new(11.0, crate::ui::fonts::semibold(self.ui.ctx()));
        let galley = self.ui.painter().layout_no_wrap(upper.clone(), font, ink);
        // the caret in the gutter of the modified dots, the title over the
        // rows' labels
        let caret = if folded { "caret-right-filled" } else { "caret-down-filled" };
        crate::ui::widgets::paint_glyph(
            self.ui.painter(),
            caret,
            pos2(rect.left() + GUTTER / 2.0 + 1.0, rect.center().y),
            12.0,
            ink,
        );
        let text_left = rect.left() + GUTTER;
        crate::ui::widgets::paint_row_text(self.ui.painter(), galley.clone(), text_left, rect.center().y, ink);
        let mut line_left = text_left + galley.size().x + 10.0;
        if hidden > 0 {
            // the settings changed in there, as the sidebar counts them
            let note = self.ui.painter().layout_no_wrap(
                aurora_i18n::tr!("ui-options-group-modified", count = hidden).to_owned(),
                egui::FontId::proportional(11.5),
                p.violet_light,
            );
            self.ui
                .painter()
                .circle_filled(pos2(line_left + 1.0, rect.center().y), 3.0, p.violet_light);
            crate::ui::widgets::paint_row_text(self.ui.painter(), note.clone(), line_left + 9.0, rect.center().y, p.violet_light);
            line_left += 9.0 + note.size().x + 10.0;
        }
        if line_left < rect.right() {
            self.ui
                .painter()
                .hline(line_left..=rect.right(), rect.center().y, crate::ui::widgets::divider_stroke(&p));
        }
        let tip = if folded {
            aurora_i18n::tr!("ui-options-group-unfold")
        } else {
            aurora_i18n::tr!("ui-options-group-fold")
        };
        let clicked = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked();
        self.ui.add_space(2.0);
        clicked
    }

    /// The title of a group in the search and the modified view: where its
    /// rows live, and the way there.
    fn crumb(&mut self) {
        let p = self.p;
        let page = self.page;
        let tab = self.tab;
        let tabs = page.tabs();
        let mut place = page.name().to_owned();
        if tabs.len() > 1
            && let Some(name) = tabs.get(tab)
        {
            place.push_str(" › ");
            place.push_str(name);
        }
        let group = self.group.clone();
        self.ui.add_space(6.0);
        let (rect, _) = self.ui.allocate_exact_size(vec2(self.ui.available_width(), 26.0), Sense::hover());
        let ctx = self.ui.ctx().clone();
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &place,
            0.0,
            crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(&ctx), 12.5, p.ink),
        );
        if !group.is_empty() && group != place && !tabs.contains(&group.as_str()) {
            job.append(
                &format!("  ·  {group}"),
                0.0,
                egui::TextFormat::simple(egui::FontId::proportional(12.0), p.muted),
            );
        }
        let galley = self.ui.painter().layout_job(job);
        crate::ui::widgets::paint_row_text(self.ui.painter(), galley.clone(), rect.left() + 4.0, rect.center().y, p.ink);
        // "Open the page", at the right end of the title
        let open = aurora_i18n::tr!("ui-options-open-page");
        let label = self
            .ui
            .painter()
            .layout_no_wrap(open.to_owned(), egui::FontId::proportional(12.0), p.violet_light);
        let w = label.size().x + 26.0;
        let link = Rect::from_min_size(pos2(rect.right() - w, rect.center().y - 11.0), vec2(w, 22.0));
        let line_left = rect.left() + 4.0 + galley.size().x + 10.0;
        if line_left < link.left() - 8.0 {
            self.ui.painter().hline(
                line_left..=link.left() - 8.0,
                rect.center().y,
                crate::ui::widgets::divider_stroke(&p),
            );
        }
        let resp = self.ui.interact(
            link,
            egui::Id::unique(("preferences-crumb", page, tab, group.as_str())),
            Sense::click(),
        );
        if resp.hovered() {
            self.ui.painter().rect_filled(
                link,
                self.ui.visuals().widgets.inactive.corner_radius,
                p.violet.gamma_multiply(0.14),
            );
        }
        let ink = if resp.hovered() { p.violet_pale } else { p.violet_light };
        crate::ui::widgets::paint_row_text(self.ui.painter(), label, link.left() + 6.0, link.center().y, ink);
        crate::ui::widgets::paint_glyph(
            self.ui.painter(),
            "arrow-right",
            pos2(link.right() - 11.0, link.center().y),
            13.0,
            ink,
        );
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.st.go_to = Some((page, tab, None));
        }
        self.ui.add_space(2.0);
    }

    /// Whether the row is greyed: by its group, by the switch whose cog it
    /// is behind, or by an RLVa lock.
    fn row_off(&self, t: &dyn Track, next: &Next) -> bool {
        self.greyed || (!next.live && self.parent.as_ref().is_some_and(|p| p.off)) || self.rlva_locked(t)
    }

    /// The control of a row, in `room`, its id in `place`: whether it changed
    /// a setting, and the size it took.
    fn draw_control(&mut self, place: egui::UiBuilder, room: Rect, off: bool, body: &mut RowBody<'_>) -> (bool, Vec2) {
        let mut child = self
            .ui
            .new_child(place.max_rect(room).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.spacing_mut().item_spacing = vec2(8.0, 6.0);
        child.spacing_mut().slider_width = super::SLIDER_W;
        child.spacing_mut().interact_size.x = self.number_width;
        if off {
            child.disable();
        }
        let changed = body(&mut child, self.s, self.st, self.r);
        let used = child.min_rect().size();
        (changed, vec2(used.x.ceil(), used.y.max(20.0).ceil()))
    }

    /// The dot of a modified row, at `center`: a click puts the row back to
    /// its default. True when it did. None under an RLVa lock.
    fn modified_dot(&mut self, id: egui::Id, t: &dyn Track, center: egui::Pos2) -> bool {
        if self.rlva_locked(t) {
            return false;
        }
        let p = self.p;
        let dot = Rect::from_center_size(center, Vec2::splat(16.0));
        let resp = self
            .ui
            .interact(dot, reset_id(id), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(aurora_i18n::tr!("ui-options-modified-reset"));
        if resp.hovered() {
            crate::ui::widgets::paint_glyph(self.ui.painter(), "restore", dot.center(), 13.0, p.violet_light);
        } else {
            self.ui.painter().circle_filled(dot.center(), 3.0, p.violet_light);
        }
        if !resp.clicked() {
            return false;
        }
        t.reset(self.s, self.d);
        self.st.after_reset(self.page, self.s, self.r);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        id: egui::Id,
        label: &str,
        hint: &str,
        t: &dyn Track,
        modified: bool,
        next: &Next,
        body: &mut RowBody<'_>,
    ) -> bool {
        let p = self.p;
        let search = matches!(self.mode, Mode::Search | Mode::Modified);
        let cog = if search { None } else { self.st.subs.get(&id).copied() };
        let open = !search && (next.unfolded || (cog.is_some() && self.st.open_subs.contains(&id)));
        let wide = next.wide || open;
        if open {
            self.end_line();
            let top = self.ui.cursor().top();
            let shape = self.ui.painter().add(Shape::Noop);
            self.block = Some((top, shape));
        }
        let cell = self.cell(wide);
        let parent_off = self.row_off(t, next);
        let size_key = id.with("control");
        let control = self
            .st
            .control_sizes
            .get(&size_key)
            .filter(|(width, _)| (*width - cell.width()).abs() <= 0.5)
            .map(|(_, size)| *size)
            .unwrap_or(vec2((cell.width() * 0.45).min(240.0), 24.0));
        let left = cell.left() + GUTTER;
        let right = cell.right() - EDGE;
        let cog_w = if cog.is_some() { COG_W + 8.0 } else { 0.0 };
        let go_w = if search { 26.0 } else { 0.0 };
        let mark_w = if next.experimental { 19.0 } else { 0.0 };
        // Keep a readable label when a column cannot fit the stable value
        // slot beside it (including narrow windows and larger fonts).
        let below = next.below || control.x + cog_w + 14.0 + mark_w + go_w + 90.0 > right - left;
        let label_w = if below {
            right - left - mark_w - go_w
        } else {
            (right - left - control.x - cog_w - 14.0 - mark_w - go_w).max(90.0)
        };

        // the label, its search prefix (the parent of a row behind a cog)
        // and the part the search found
        let ctx = self.ui.ctx().clone();
        let mut job = egui::text::LayoutJob::default();
        let text = |color| egui::TextFormat::simple(egui::FontId::proportional(13.0), color);
        if search && let Some(parent) = &self.parent {
            job.append(&format!("{} › ", parent.label), 0.0, text(p.muted));
        }
        match search.then(|| found_in(label, &self.words)).flatten() {
            Some((a, b)) => {
                job.append(&label[..a], 0.0, text(p.ink));
                let mut lit = text(p.ink);
                lit.background = p.teal.gamma_multiply(0.3);
                job.append(&label[a..b], 0.0, lit);
                job.append(&label[b..], 0.0, text(p.ink));
            }
            None => job.append(label, 0.0, text(p.ink)),
        }
        // found by another name: which one, lit as a found word is
        if self.mode == Mode::Search
            && let Some(name) = &self.st.answers.of(label, hint, &next.keywords).name
        {
            job.append("  ", 0.0, text(p.muted));
            let mut lit = egui::TextFormat::simple(egui::FontId::proportional(11.5), p.muted);
            lit.background = p.teal.gamma_multiply(0.18);
            // whole on its line: a break inside reads as two notes
            job.append(&name.replace(' ', "\u{a0}"), 0.0, lit);
        }
        job.wrap.max_width = label_w.max(1.0);
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        let section_body = next.section_body && self.mode == Mode::Show;
        let text_h = if section_body { 0.0 } else { galley.size().y };
        let label_gap = if section_body { 0.0 } else { 6.0 };
        let height = if below {
            text_h + label_gap + control.y + 16.0
        } else {
            text_h.max(control.y).max(20.0) + 12.0
        }
        .max(ROW_MIN_H);
        let row = Rect::from_min_size(cell.min, vec2(cell.width(), height));
        let background = self.ui.painter().add(Shape::Noop);

        // the control, at the right end of the row (or under the label)
        let control_rect = if below {
            Rect::from_min_size(pos2(left, row.top() + 8.0 + text_h + label_gap), vec2(right - left, control.y))
        } else {
            Rect::from_min_size(pos2(right - control.x, row.center().y - control.y / 2.0), control)
        };
        let room = if below {
            control_rect
        } else {
            Rect::from_min_max(control_rect.min, pos2(right, control_rect.max.y))
        };
        let (changed, measured) = self.draw_control(egui::UiBuilder::new().id_salt(id), room, parent_off, body);
        // a control that does not fit its row, by its stable measure: the
        // frame that measures it lays it out wider for a moment, which must
        // not scroll the page (#4935)
        if control.x > right - left + 0.5 {
            self.grid.right = self.grid.right.max(left + control.x);
        }
        if (measured - control).abs().max_elem() > 0.5 {
            self.st.control_sizes.insert(size_key, (cell.width(), measured));
            // egui's sizing pass (the window's first frame in the session,
            // not shown) needs no second pass: the frame after it, the
            // first one shown, has the measures. A second pass there ran
            // the whole interface again on the frame that first opened
            // the Preferences.
            if !self.ui.is_sizing_pass() {
                ctx.request_discard("preferences row measured");
            }
        }

        // the label
        let label_pos = if below {
            pos2(left, row.top() + 8.0)
        } else {
            pos2(left, row.center().y - text_h / 2.0)
        };
        let label_rect = Rect::from_min_size(label_pos, if section_body { vec2(control.x, 20.0) } else { galley.size() });
        let ink = if parent_off { p.muted } else { p.ink };
        if !section_body {
            self.ui.painter().galley(label_pos, galley.clone(), ink);
        }
        // A section body has no separate label: its control owns this space.
        // A row hidden on its page (shown by a search) has a link only when
        // the link can show it: another game-control mode's rows.
        let linked = !section_body
            && self.row_link(t, label, None)
            && (!self.hidden_on_page || super::pages::game_controls::mode_of_link(&self.link_buf).is_some());
        if linked {
            let label_response = self.ui.interact(label_rect, id.with("label"), Sense::click());
            let label_response = if hint.is_empty() {
                label_response
            } else {
                label_response.on_hover_text(hint)
            };
            let path = &self.link_buf;
            crate::ui::menu::context_menu(&label_response, &p, |ui| {
                if crate::ui::menu::item(ui, &p, "link-filled", aurora_i18n::tr!("ui-options-copy-setting-link"))
                    && let Some(url) = crate::slapp::preference_link(path)
                {
                    ui.ctx().copy_text(url);
                }
            });
        } else if !hint.is_empty() {
            self.ui.interact(label_rect, id.with("label"), Sense::hover()).on_hover_text(hint);
        }
        let mut after = label_rect.right() + 6.0;
        if next.experimental {
            let mark = Rect::from_center_size(pos2(after + 6.5, label_rect.center().y), Vec2::splat(13.0));
            crate::ui::widgets::experimental_mark(self.ui, &p, mark, id.with("experimental"));
            after += 19.0;
        }
        if search {
            let go = Rect::from_center_size(pos2(after + 10.0, label_rect.center().y), Vec2::splat(22.0));
            let resp = self
                .ui
                .interact(go, id.with("go"), Sense::click())
                .on_hover_text(aurora_i18n::tr!("ui-options-go-to-setting"));
            if resp.hovered() {
                self.ui
                    .painter()
                    .rect_filled(go, self.ui.visuals().widgets.inactive.corner_radius, p.raised);
            }
            let ink = if resp.hovered() { p.ink } else { p.muted };
            crate::ui::widgets::paint_glyph(self.ui.painter(), "arrow-right", go.center(), 13.0, ink);
            if resp.clicked() {
                self.st.go_to = Some((self.page, self.tab, Some(RowFlash::GoTo(id))));
                self.st.open_parent = self.parent.as_ref().map(|p| p.cogs.clone()).unwrap_or_default();
                self.st.open_group = self.group_key.clone();
            }
        }

        // the cog of the rows behind this one, with their number
        if let Some((count, off)) = cog {
            let rect = Rect::from_min_size(pos2(control_rect.left() - 8.0 - COG_W, row.center().y - 12.0), vec2(COG_W, 24.0));
            let resp = self.ui.interact(rect, id.with("cog"), Sense::click());
            let radius = self.ui.visuals().widgets.inactive.corner_radius;
            if open {
                self.ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.22));
            } else if resp.hovered() {
                self.ui.painter().rect_filled(rect, radius, p.raised);
            }
            let alpha = if off && !open { 0.45 } else { 1.0 };
            let ink = if open {
                p.violet_pale
            } else if resp.hovered() {
                p.ink
            } else {
                p.muted
            };
            crate::ui::widgets::paint_glyph(
                self.ui.painter(),
                "settings-filled",
                pos2(rect.left() + 12.0, rect.center().y),
                13.0,
                ink.gamma_multiply(alpha),
            );
            let n = self.ui.painter().layout_no_wrap(
                count.to_string(),
                egui::FontId::new(11.0, crate::ui::fonts::semibold(&ctx)),
                ink.gamma_multiply(alpha),
            );
            crate::ui::widgets::paint_row_text(self.ui.painter(), n, rect.left() + 22.0, rect.center().y, ink);
            let tip = if open {
                aurora_i18n::tr!("ui-options-hide-related", count = count)
            } else {
                aurora_i18n::tr!("ui-options-show-related", count = count)
            };
            if resp.on_hover_text(tip).clicked() {
                if open {
                    self.st.open_subs.remove(&id);
                } else {
                    self.st.open_subs.insert(id);
                }
            }
        }

        // the modified dot: a click puts the row back to its default
        let reset = modified && self.modified_dot(id, t, pos2(cell.left() + GUTTER / 2.0 + 1.0, label_rect.center().y));

        // the row's face: hovered, or lit a moment after "Go to"
        let hovered = self.ui.rect_contains_pointer(row) && self.ui.is_enabled();
        let flash = self.st.flash.filter(|(target, _)| target.id() == id);
        let now = ctx.input(|i| i.time);
        let radius = self.ui.visuals().widgets.inactive.corner_radius;
        if let Some((target, at)) = flash {
            let age = (now - at) as f32;
            if let Some(strength) = target.strength(age) {
                #[cfg(test)]
                {
                    self.st.flashed_row = Some(label.to_owned());
                }
                // asked again for a quarter of a second: a window opened by
                // "Preferences…" lays out its first frames without keeping
                // a scroll, which left a row far down the page out of sight
                if self.st.flash_scroll {
                    self.ui.scroll_to_rect(row, Some(egui::Align::Center));
                    self.st.flash_scroll = age < 0.25;
                }
                self.ui
                    .painter()
                    .set(background, Shape::rect_filled(row, radius, p.violet.gamma_multiply(strength)));
                ctx.request_repaint();
            } else {
                self.st.flash = None;
            }
        } else if hovered {
            self.ui
                .painter()
                .set(background, Shape::rect_filled(row, radius, p.raised.gamma_multiply(0.35)));
        }
        self.placed(height, wide);
        changed || reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_ignores_case_and_accents() {
        assert_eq!(fold("Qualité des Ombres"), "qualite des ombres");
        assert_eq!(fold("Œuvre"), "oeuvre");
        // other Latin letters, precomposed and decomposed alike
        for (one, other) in [
            ("świata", "swiata"),
            ("Wyłącz", "wylacz"),
            ("IŞIK", "ışık"),
            ("č", "c\u{30c}"),
            ("ş", "s\u{327}"),
            // other scripts, decomposed as a Mac saves names
            ("が", "か\u{3099}"),
            ("パ", "ハ\u{309a}"),
            ("한", "\u{1112}\u{1161}\u{11ab}"),
            ("й", "и\u{306}"),
            ("ＡＢＣ　１", "abc\u{3000}1"),
            ("ΚΟΣΜΟΣ", "κοσμος"),
            ("a\u{200f}b", "ab"),
        ] {
            assert_eq!(fold(one), fold(other), "{one} / {other}");
        }
        assert_ne!(fold("й"), fold("и"));
        assert_ne!(fold("が"), fold("か"));
        assert_eq!(words("  Ombré  ÉCUME "), vec!["ombre".to_owned(), "ecume".to_owned()]);
        assert!(found("Qualité des ombres", &words("OMBRE")));
    }

    #[test]
    fn japanese_is_found_inside_a_phrase_latin_at_a_word_start() {
        // no spaces in Japanese: a word with kana or kanji matches anywhere
        assert!(found("常に表示する区画", &words("区画")));
        assert!(found("フィルタを適用する区画", &words("区画")));
        assert!(found("フィルタを適用する区画", &words("適用 区画")));
        assert!(!found("常に表示する区画", &words("土地")));
        assert_eq!(found_in("常に表示する区画", &words("区画")), Some((18, 24)));
        // Latin words still start a word
        assert!(!found("Nombre", &words("ombre")));
        assert_eq!(found_in("Nombre", &words("ombre")), None);
        assert_eq!(found_in("Les ombres", &words("ombre")), Some((4, 9)));
    }

    #[test]
    fn chinese_and_korean_search_match_and_highlight_inside_compounds() {
        for (label, query) in [("图形设置", "设置"), ("圖形設定", "設定"), ("그래픽설정", "설정")] {
            let terms = words(query);
            assert!(found(label, &terms));
            let (start, end) = found_in(label, &terms).expect("highlight");
            assert_eq!(&label[start..end], query);
        }
    }

    #[test]
    fn the_search_finds_the_start_of_words_only() {
        assert!(!found("Nombre de sondes", &words("ombre")));
        assert!(found("Nombre de sondes", &words("nomb sond")));
        assert!(!found("Nombre de sondes", &words("nomb ombre")));
        // a shortcut by its keys
        assert!(found("Carte du monde Ctrl+M", &words("ctrl+m")));
    }

    #[test]
    fn the_part_found_is_lit_in_the_label_as_written() {
        let w = words("ecume");
        let label = "Écume sur les rivages";
        let (a, b) = found_in(label, &w).expect("found");
        assert_eq!(&label[a..b], "Écume");
        assert_eq!(found_in("Bulles", &w), None);
        assert_eq!(found_in("Nombre", &words("ombre")), None);
    }

    /// A plain name takes the short way to what the long one makes of it.
    #[test]
    fn a_plain_name_folds_as_any_other() {
        let all: String = (0..128u8).map(char::from).collect();
        assert_eq!(fold(&all), fold_letters(&all));
        assert_eq!(fold("Écume 2 RIVAGES"), "ecume 2 rivages");
    }

    /// An untitled group draws no title bar and leaves no space after it; a
    /// titled one does.
    #[test]
    fn an_untitled_group_adds_neither_a_title_nor_space() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let height = |title: &str| {
            let mut s = Settings::default();
            let d = Settings::default();
            let mut st = OptionsUi::default();
            let mut r = OptionsResult::default();
            let mut used = 0.0;
            super::super::run_ui(&ctx, egui::RawInput::default(), |ui| {
                let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Show, "");
                cx.group(title, |_| {});
                used = cx.ui.min_rect().height();
            });
            used
        };
        assert_eq!(height(""), 0.0);
        assert!(height("Title") >= 26.0 + 14.0);
    }
}

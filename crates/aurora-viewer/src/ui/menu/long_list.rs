//! The user's own lists in a menu: thousands of landmarks, hundreds of
//! environment presets (Command Search). A row of the menus checks itself
//! against the search and is laid out on every frame; with 3,000 landmarks
//! the first letter took 65 ms and each frame after it 12. Here the entries
//! that fit a search are found once, when the search or the list changes,
//! and only the rows in sight are drawn. They look and act as the menus' own
//! rows, under the same headings ([`super::above`]).

use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

/// Height of the divider between two folders.
const DIVIDER_H: f32 = 7.0;
/// Entries measured for the width of a list shown whole: its longest ones,
/// by their letters.
const MEASURED: usize = 32;

/// An entry of a [`LongList`].
pub(crate) struct Entry<'a> {
    pub label: &'a str,
    /// The folders it is in, below the list's own menu; at its right end.
    pub folders: &'a str,
    /// What it stands for, so that Enter never runs another entry of the
    /// same name and folder in its stead.
    pub asset: Uuid,
}

/// Which list a [`LongList`] shows: the inventory it was read from, and
/// where the list is (one list may give way to another of the same
/// inventory, or the same place be used again after the inventory changed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Version {
    generation: u64,
    at: usize,
    len: usize,
}

impl Version {
    pub(crate) fn of<T>(generation: u64, list: &[T]) -> Self {
        Self {
            generation,
            at: list.as_ptr() as usize,
            len: list.len(),
        }
    }
}

pub(crate) struct LongList<'a> {
    /// Its name among the menu's lists.
    pub id: &'static str,
    pub icon: &'a str,
    pub enabled: bool,
    pub version: Version,
    /// The entry at a place of the list, `None` where another menu shows it.
    pub entry: &'a dyn Fn(usize) -> Option<Entry<'a>>,
}

/// What the rows found depend on.
#[derive(PartialEq, Debug)]
struct Asked {
    version: Version,
    words: Vec<String>,
    path: Vec<String>,
    /// Of a row and of a heading, in the fonts of the interface.
    heights: (f32, f32),
}

/// A row found: its place in the list, and where it starts below the top of
/// the rows, with what stands over it.
struct Found {
    at: usize,
    top: f32,
    over: Over,
}

#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Heading,
    Divider,
}

/// The rows of a list for a search, kept until one of them changes.
struct Rows {
    asked: Asked,
    found: Vec<Found>,
    height: f32,
    /// The first row whose whole name is the query.
    exact: Option<usize>,
    /// The places of the longest entries, where the menu takes its width
    /// from them (nothing typed).
    longest: Vec<usize>,
}

impl Rows {
    fn over_height(&self, over: Over) -> f32 {
        match over {
            Over::Nothing => 0.0,
            Over::Heading => self.asked.heights.1,
            Over::Divider => DIVIDER_H,
        }
    }

    /// The rows between `top` and `bottom`, from the top of the first.
    fn between(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let end = |row: &Found| row.top + self.over_height(row.over) + self.asked.heights.0;
        let first = self.found.partition_point(|row| end(row) <= top);
        first..self.found.partition_point(|row| row.top < bottom).max(first)
    }
}

impl LongList<'_> {
    /// Its rows in `ui`; the place of the entry chosen.
    pub(crate) fn show(&self, ui: &mut Ui, p: &Palette) -> Option<usize> {
        let p = &p.window();
        let asked = FILTER.with_borrow(|f| f.as_ref().map(|f| (f.words.clone(), f.path.clone())));
        let searched = asked.is_some();
        let (words, path) = asked.unwrap_or_default();
        let rows = self.rows(
            ui,
            Asked {
                version: self.version,
                words,
                path,
                heights: (row_height(ui), heading_height(ui)),
            },
        );
        if rows.found.is_empty() {
            return None;
        }
        let keys = self.select(&rows);
        let width = if searched {
            ui.available_width()
        } else {
            let natural = self.width(ui, &rows);
            if ui.is_sizing_pass() {
                natural
            } else {
                ui.available_width().max(natural)
            }
        };
        let (block, place) = ui.allocate_exact_size(Vec2::new(width, rows.height), Sense::hover());
        let clip = ui.clip_rect();
        let shown = rows.between(clip.top() - block.top(), clip.bottom() - block.top());
        // the selected row is drawn wherever it is when the list is to
        // scroll to it, or Enter to run it
        let away = keys
            .filter(|k| k.scroll || k.activate)
            .and_then(|k| k.lit)
            .filter(|row| !shown.contains(row));
        let mut chosen = None;
        for index in shown.chain(away) {
            #[cfg(test)]
            count(|work| work.placed += 1);
            let row = &rows.found[index];
            let Some(entry) = (self.entry)(row.at) else { continue };
            let over = rows.over_height(row.over);
            // named after its entry: scrolling draws other rows before it
            let mut part = |salt: &str, top: f32, height: f32| {
                let rect = egui::Rect::from_min_size(block.left_top() + Vec2::new(0.0, row.top + top), Vec2::new(width, height));
                ui.new_child(egui::UiBuilder::new().scope_id(place.id.with((salt, row.at))).max_rect(rect))
            };
            match row.over {
                Over::Nothing => {}
                Over::Heading => heading_line(&mut part("over", 0.0, over), p, &heading(&rows.asked.path, entry.folders)),
                Over::Divider => divider_line(&mut part("over", 0.0, over), p),
            }
            let keyed = keys.map(|k| KeyRow {
                index: k.first + index,
                selected: k.lit == Some(index),
                activate: k.activate,
                scroll: k.scroll,
            });
            let end = if entry.folders.is_empty() {
                End::None
            } else {
                End::Keys(entry.folders)
            };
            let sense = if self.enabled { Sense::click() } else { Sense::hover() };
            let mut ui = part("row", over, rows.asked.heights.0);
            if drawn_row(
                &mut ui,
                p,
                Lead::Icon(self.icon),
                entry.label,
                self.enabled,
                end,
                false,
                sense,
                keyed,
            )
            .clicked()
            {
                chosen = Some(row.at);
            }
        }
        if let Some(k) = keys {
            let pointed = FILTER.with_borrow(|f| f.as_ref().and_then(|f| f.pointed));
            if let Some(row) = pointed.and_then(|at| at.checked_sub(k.first)).filter(|row| *row < rows.found.len()) {
                self.note_key(&rows, k.first, row);
            }
        }
        if chosen.is_some() {
            ui.close();
        }
        chosen
    }

    /// The rows for `asked`, those of the last frame while it stays the same.
    fn rows(&self, ui: &Ui, asked: Asked) -> Arc<Rows> {
        let id = Id::unique(("aurora_menu_long_list", self.id));
        if let Some(rows) = ui.data(|d| d.get_temp::<Arc<Rows>>(id)).filter(|rows| rows.asked == asked) {
            return rows;
        }
        let rows = Arc::new(self.find(asked));
        ui.data_mut(|d| d.insert_temp(id, rows.clone()));
        rows
    }

    fn find(&self, asked: Asked) -> Rows {
        let searched = !asked.words.is_empty();
        // the words the menu's own path does not hold already
        let above: Vec<String> = asked.path.iter().map(String::as_str).map(fold).collect();
        let mut words = asked.words.clone();
        words.retain(|word| !above.iter().any(|menu| menu.contains(word.as_str())));
        let mut folded = HashMap::new();
        let mut headed = HashSet::new();
        let mut last = None;
        let mut rows = Rows {
            asked,
            found: Vec::new(),
            height: 0.0,
            exact: None,
            longest: Vec::new(),
        };
        let mut lengths = Vec::new();
        for at in 0..self.version.len {
            let Some(entry) = (self.entry)(at) else { continue };
            #[cfg(test)]
            count(|work| work.matched += 1);
            let label = if searched { fold(entry.label) } else { String::new() };
            if !words.is_empty() {
                let folders = folded.entry(entry.folders).or_insert_with(|| fold(entry.folders));
                if !words
                    .iter()
                    .all(|word| label.contains(word.as_str()) || folders.contains(word.as_str()))
                {
                    continue;
                }
            }
            if !searched {
                lengths.push((entry.label.chars().count() + entry.folders.chars().count(), at));
            } else if rows.exact.is_none()
                && rows.asked.words.first().is_some_and(|word| label.contains(word.as_str()))
                && names(&rows.asked.words, entry.label)
            {
                rows.exact = Some(rows.found.len());
            }
            let over = if !searched || last.replace(entry.folders) == Some(entry.folders) {
                Over::Nothing
            } else if headed.insert(entry.folders) {
                Over::Heading
            } else {
                Over::Divider
            };
            let top = rows.height;
            rows.height += rows.over_height(over) + rows.asked.heights.0;
            rows.found.push(Found { at, top, over });
        }
        if lengths.len() > MEASURED {
            lengths.select_nth_unstable_by(MEASURED - 1, |a, b| b.cmp(a));
            lengths.truncate(MEASURED);
        }
        rows.longest = lengths.into_iter().map(|(_, at)| at).collect();
        rows
    }

    /// The width of its widest row, nothing typed.
    fn width(&self, ui: &Ui, rows: &Rows) -> f32 {
        let text = |text: &str, size: f32| {
            let font = FontId::proportional(size);
            ui.painter().layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER).size().x
        };
        let room = row_room(ui);
        let wide = |entry: Entry| {
            let end = if entry.folders.is_empty() {
                RIGHT
            } else {
                text(entry.folders, 11.5) + PAD * 2.0
            };
            TEXT_INDENT + text(entry.label, 12.5) + PAD + end
        };
        let widest = rows.longest.iter().filter_map(|at| (self.entry)(*at)).map(wide);
        widest.fold(MIN_W.min(room), f32::max).min(room)
    }

    /// Counts the rows in the search, and finds the selected one among them;
    /// `None` when none can be selected.
    fn select(&self, rows: &Rows) -> Option<Keys> {
        let count = rows.found.len();
        let last = (self.entry)(rows.found[count - 1].at)?;
        let keys = FILTER.with_borrow_mut(|f| {
            let f = f.as_mut()?;
            f.matches += count;
            f.as_typed += count;
            f.shown = Some(self.path(rows, last.folders));
            #[cfg(test)]
            LISTED.with_borrow_mut(|listed| {
                let entries = rows.found.iter().filter_map(|row| (self.entry)(row.at));
                listed.extend(entries.map(|entry| (self.path(rows, entry.folders), entry.label.to_owned())));
            });
            if !self.enabled {
                return None;
            }
            let first = f.selectable;
            f.selectable += count;
            if f.prefer_exact {
                f.first.get_or_insert(first);
                f.exact = f.exact.or(rows.exact.map(|row| first + row));
            }
            let lit = match (&f.found, &f.selected) {
                (Some(_), _) => None,
                (None, Selected::At(at)) => at.checked_sub(first).filter(|row| *row < count),
                (None, Selected::Row(key)) => self.row_of(rows, key),
            };
            f.found = f.found.or(lit.map(|row| first + row));
            let keys = Keys {
                first,
                lit,
                activate: f.activate,
                scroll: f.scroll,
            };
            Some((keys, f.place.checked_sub(first).filter(|row| *row < count)))
        });
        let (keys, place) = keys?;
        #[cfg(test)]
        if let Some(entry) = keys.lit.and_then(|row| (self.entry)(rows.found[row].at)) {
            LIT.set(Some(entry.label.to_owned()));
        }
        // the rows a search may select once all are drawn
        for row in [Some(0), rows.exact, keys.lit, place, Some(count - 1)].into_iter().flatten() {
            self.note_key(rows, keys.first, row);
        }
        Some(keys)
    }

    fn path(&self, rows: &Rows, folders: &str) -> Vec<String> {
        let folders = Some(folders).filter(|folders| !folders.is_empty()).map(str::to_owned);
        rows.asked.path.iter().cloned().chain(folders).collect()
    }

    /// Says in the search what the row is ([`RowKey`]).
    fn note_key(&self, rows: &Rows, first: usize, row: usize) {
        let Some(entry) = (self.entry)(rows.found[row].at) else { return };
        let same = |other: &Found| {
            (self.entry)(other.at).is_some_and(|o| o.asset == entry.asset && o.label == entry.label && o.folders == entry.folders)
        };
        let key = RowKey {
            path: self.path(rows, entry.folders),
            label: entry.label.to_owned(),
            asset: Some(entry.asset),
            repeat: rows.found[..row].iter().filter(|other| same(other)).count(),
        };
        FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.keys.insert(first + row, key)));
    }

    /// The row that is `key`.
    fn row_of(&self, rows: &Rows, key: &RowKey) -> Option<usize> {
        let folders = key.path.strip_prefix(rows.asked.path.as_slice())?;
        let is = |entry: &Entry| {
            Some(entry.asset) == key.asset
                && entry.label == key.label
                && match folders {
                    [] => entry.folders.is_empty(),
                    [one] => entry.folders == one,
                    _ => false,
                }
        };
        let mut same = (0..rows.found.len()).filter(|row| (self.entry)(rows.found[*row].at).is_some_and(|entry| is(&entry)));
        same.nth(key.repeat)
    }
}

/// The keyboard's part in the rows of a list: the place of its first one
/// among all that can be selected, the selected one, and whether Enter runs
/// it or the menu scrolls to it.
#[derive(Clone, Copy)]
struct Keys {
    first: usize,
    lit: Option<usize>,
    activate: bool,
    scroll: bool,
}

/// The heading of the entries in `folders` of the menus `path`.
fn heading(path: &[String], folders: &str) -> String {
    let menus = path.iter().map(String::as_str);
    let all: Vec<&str> = menus.chain(Some(folders).filter(|folders| !folders.is_empty())).collect();
    all.join(" › ")
}

/// What the lists did since it was last asked.
#[cfg(test)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Work {
    /// Entries compared with the search.
    pub matched: usize,
    /// Rows of the lists given their place.
    pub placed: usize,
    /// Rows of the menus and of the lists laid out.
    pub drawn: usize,
}

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<Work> = const { std::cell::Cell::new(Work { matched: 0, placed: 0, drawn: 0 }) };
}

#[cfg(test)]
pub(super) fn count(add: impl FnOnce(&mut Work)) {
    let mut work = WORK.get();
    add(&mut work);
    WORK.set(work);
}

#[cfg(test)]
pub(crate) fn take_work() -> Work {
    WORK.take()
}

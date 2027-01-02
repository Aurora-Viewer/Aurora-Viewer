//! How well an entry of the command palette fits what is typed: every
//! entry falls in one [`Tier`]. What that makes of its place in the list is
//! `order.rs`.
//!
//! All matching goes through [`Query::fit`]: another way to find an entry
//! (a word with a wrong letter) is one more tier there.

use crate::ui::options::cx::{anywhere, fold};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation as _;

/// How an entry was found, the best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Tier {
    /// The name is what was typed.
    Equals,
    /// Another name of the entry (`ui::search_words`) is what was typed:
    /// "version" finds About Aurora Viewer before Skipped version.
    OtherEquals,
    /// The name starts with it.
    Starts,
    /// Every word typed starts a word of the name.
    Words,
    /// Every word starts one of another name of the entry: "gamep" finds
    /// Controller.
    OtherName,
    /// Every word is somewhere in the name.
    Inside,
    /// Every word is in the name or in where the entry lives.
    Place,
    /// Every word starts one of the name, the place, the help, the choices,
    /// the keys or the other names of the sub-menus it is in.
    More,
    /// The letters typed come in this order in the name ("drdist": Draw
    /// distance).
    Letters,
}

/// How well an entry fits: its tier, then how scattered the letters are
/// (`Tier::Letters`), or whether its own name lacks the words
/// (`Tier::OtherEquals`: "people" is Nearby people before Contacts). Smaller
/// is better.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) struct Fit {
    pub tier: Tier,
    pub scattered: u16,
}

impl Fit {
    /// Of what is listed while nothing is typed.
    pub const NONE: Self = Self {
        tier: Tier::Letters,
        scattered: 0,
    };
}

/// What the search reads of an entry, folded once (`cx::fold`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Text {
    name: String,
    /// The name without what a menu writes behind it, where that is another
    /// one (`called`): empty otherwise.
    called: String,
    place: String,
    more: String,
    /// Its other names, as written and folded.
    others: Vec<(String, String)>,
    /// The other names of the sub-menus it is in.
    around: String,
}

impl Text {
    pub(crate) fn new(name: &str, place: &str, more: &str) -> Self {
        Self {
            name: fold(name.trim()),
            called: String::new(),
            place: fold(place),
            more: fold(more),
            others: Vec::new(),
            around: String::new(),
        }
    }

    /// The entry `name`, `called` so without what its menu writes behind it,
    /// in the sub-menus `place`, with its other names and theirs: all of it
    /// folded.
    pub(crate) fn folded(name: &str, called: &str, place: &str, others: &[String], around: &[String]) -> Self {
        Self {
            name: name.to_owned(),
            called: if called == name { String::new() } else { called.to_owned() },
            place: place.to_owned(),
            more: String::new(),
            others: others.iter().map(|name| (name.clone(), name.clone())).collect(),
            around: around.join("\n"),
        }
    }

    /// The entry is found by these names too.
    pub(crate) fn also(mut self, names: Vec<String>) -> Self {
        self.others = names
            .into_iter()
            .map(|name| {
                let folded = fold(&name);
                (name, folded)
            })
            .collect();
        self
    }

    /// The entry is in sub-menus found by these names.
    pub(super) fn within(mut self, names: &[String]) -> Self {
        self.around = fold(&names.join("\n"));
        self
    }

    /// The entry is called `name`, whatever its menu writes behind it.
    pub(super) fn called(mut self, name: &str) -> Self {
        let called = fold(name);
        if called != self.name {
            self.called = called;
        }
        self
    }

    /// The length of the name: of two entries that fit alike, the shorter
    /// name is the closer one.
    pub(crate) fn len(&self) -> usize {
        let name = if self.called.is_empty() { &self.name } else { &self.called };
        name.chars().count()
    }
}

/// Letters are tried from this many on: two are in half of all names.
const FEWEST_LETTERS: usize = 3;
/// The share of the letters that follow the one before them, or start a
/// word, for the letters in order to count: "drdist" is no "Dark red disc".
const TOGETHER: f32 = 0.6;

/// What the search did on this thread, for the tests.
#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Work {
    /// Entries looked at for a query.
    pub matched: usize,
    /// Names written, with the part found lit.
    pub written: usize,
}

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<Work> = const { std::cell::Cell::new(Work { matched: 0, written: 0 }) };
}

/// The work since the last call.
#[cfg(test)]
pub(super) fn take_work() -> Work {
    WORK.take()
}

/// What is typed, folded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Query {
    /// Its words joined by one space.
    whole: String,
    words: Vec<String>,
    letters: Vec<char>,
}

impl Query {
    pub(crate) fn new(text: &str) -> Self {
        let words: Vec<String> = fold(text).split_whitespace().map(str::to_owned).collect();
        Self {
            whole: words.join(" "),
            letters: words.iter().flat_map(|w| w.chars()).collect(),
            words,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// What is typed, folded, its words joined by one space.
    pub(super) fn whole(&self) -> &str {
        &self.whole
    }

    pub(super) fn is_one_word(&self) -> bool {
        self.words.len() == 1
    }

    /// Whether a word typed is somewhere in the name of `text`.
    pub(super) fn is_in_name(&self, text: &Text) -> bool {
        self.words.iter().any(|w| text.name.contains(w))
    }

    /// How `text` fits, `None` when it does not. The letters in order are
    /// not tried: they are for a query that finds next to nothing
    /// ([`Self::letters_fit`]).
    pub(crate) fn fit(&self, text: &Text) -> Option<Fit> {
        #[cfg(test)]
        WORK.set(Work {
            matched: WORK.get().matched + 1,
            ..WORK.get()
        });
        let own = || self.words.iter().all(|w| starts_word(&text.name, w));
        self.tier(text).map(|tier| Fit {
            tier,
            scattered: u16::from(tier == Tier::OtherEquals && !own()),
        })
    }

    /// The best way `text` is found: the order of [`Tier`] alone says which
    /// one that is.
    fn tier(&self, text: &Text) -> Option<Tier> {
        if self.is_empty() {
            return None;
        }
        let every = |test: &dyn Fn(&str) -> bool| self.words.iter().all(|w| test(w));
        let other = |w: &str| text.around.contains(w) || text.others.iter().any(|(_, name)| name.contains(w));
        // most entries end here
        if !every(&|w| text.name.contains(w) || text.place.contains(w) || text.more.contains(w) || other(w)) {
            return None;
        }
        let own = if text.name == self.whole || text.called == self.whole {
            Some(Tier::Equals)
        } else if text.name.starts_with(&self.whole) {
            Some(Tier::Starts)
        } else if every(&|w| starts_word(&text.name, w)) {
            Some(Tier::Words)
        } else if every(&|w| text.name.contains(w)) {
            Some(Tier::Inside)
        } else if every(&|w| text.name.contains(w) || text.place.contains(w)) {
            Some(Tier::Place)
        } else if every(&|w| {
            [&text.name, &text.place, &text.more, &text.around]
                .iter()
                .any(|part| starts_word(part, w))
        }) {
            Some(Tier::More)
        } else {
            None
        };
        let other = if text.others.iter().any(|(_, name)| *name == self.whole) {
            Some(Tier::OtherEquals)
        } else {
            self.in_other_name(text).map(|_| Tier::OtherName)
        };
        own.into_iter().chain(other).min()
    }

    /// Its other name that is what was typed, else the first of them every
    /// word typed starts a word of.
    fn in_other_name<'t>(&self, text: &'t Text) -> Option<&'t str> {
        let has = |name: &str| self.words.iter().all(|w| starts_word(name, w));
        let mut found = text.others.iter().filter(|(_, folded)| has(folded));
        let first = found.clone().next();
        found
            .find(|(_, folded)| *folded == self.whole)
            .or(first)
            .map(|(name, _)| name.as_str())
    }

    /// The other name `text` was found by, where its name does not say why
    /// it is listed.
    pub(super) fn found_as<'t>(&self, text: &'t Text) -> Option<&'t str> {
        let in_name = self.words.iter().all(|w| starts_word(&text.name, w));
        let by_other = matches!(self.tier(text), Some(Tier::OtherEquals | Tier::OtherName));
        self.in_other_name(text).filter(|_| by_other && !in_name)
    }

    /// How `text` fits by the letters typed, in order in its name: the first
    /// one starts a word, and most of the others follow the one before or
    /// start a word themselves.
    pub(crate) fn letters_fit(&self, text: &Text) -> Option<Fit> {
        #[cfg(test)]
        WORK.set(Work {
            matched: WORK.get().matched + 1,
            ..WORK.get()
        });
        if self.letters.len() < FEWEST_LETTERS {
            return None;
        }
        // most entries end here
        let mut chars = text.name.chars();
        if !self.letters.iter().all(|letter| chars.any(|c| c == *letter)) {
            return None;
        }
        let together = most_together(&text.name, &self.letters)?;
        (together as f32 >= TOGETHER * self.letters.len() as f32).then(|| Fit {
            tier: Tier::Letters,
            scattered: (self.letters.len() - together).min(usize::from(u16::MAX)) as u16,
        })
    }

    /// The parts of `name` to light: its words found, else its letters.
    pub(crate) fn lit(&self, name: &str) -> Vec<Range<usize>> {
        #[cfg(test)]
        WORK.set(Work {
            written: WORK.get().written + 1,
            ..WORK.get()
        });
        // each folded character with the part of the name it comes from (a
        // ligature is two), a letter and the marks written after it together,
        // as `fold` joins them
        let mut folded = Vec::new();
        for (at, letter) in name.grapheme_indices(true) {
            let source = at..at + letter.len();
            folded.extend(fold(letter).chars().map(|f| (f, source.clone())));
        }
        let chars: Vec<char> = folded.iter().map(|(c, _)| *c).collect();
        let mut lit = vec![false; chars.len()];
        let mut any = false;
        for word in &self.words {
            let w: Vec<char> = word.chars().collect();
            let found = |start_only: bool| {
                (0..chars.len()).find(|&i| {
                    (!start_only || starts(&chars, i) || anywhere(word)) && chars.get(i..i + w.len()).is_some_and(|s| s == w.as_slice())
                })
            };
            if let Some(i) = found(true).or_else(|| found(false)) {
                lit[i..i + w.len()].fill(true);
                any = true;
            }
        }
        if !any && let Some(places) = places_together(&chars, &self.letters) {
            places.into_iter().for_each(|i| lit[i] = true);
        }
        let mut out: Vec<Range<usize>> = Vec::new();
        for (on, (_, source)) in lit.iter().zip(&folded) {
            match out.last_mut() {
                _ if !on => {}
                Some(last) if last.end >= source.start => last.end = last.end.max(source.end),
                _ => out.push(source.clone()),
            }
        }
        out
    }
}

/// Whether `word` starts a word of `text`; in a script written without
/// spaces, whether it is in it (`cx::anywhere`).
fn starts_word(text: &str, word: &str) -> bool {
    let inside = anywhere(word);
    text.match_indices(word)
        .any(|(at, _)| inside || text[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric()))
}

/// Whether the character `i` starts a word: after a space or a sign, and in
/// a script written without spaces, every one does.
fn starts(chars: &[char], i: usize) -> bool {
    i == 0 || !chars[i - 1].is_alphanumeric() || anywhere(chars[i].encode_utf8(&mut [0; 4]))
}

fn most_together(name: &str, letters: &[char]) -> Option<usize> {
    let chars: Vec<char> = name.chars().collect();
    let table = together_table(&chars, letters)?;
    table.last()?.iter().flatten().max().copied()
}

/// For each letter typed, and each character of the name it may stand on:
/// the most letters up to it that follow the one before or start a word.
/// `None` when the letters are not in the name in this order.
fn together_table(chars: &[char], letters: &[char]) -> Option<Vec<Vec<Option<usize>>>> {
    let mut table: Vec<Vec<Option<usize>>> = Vec::with_capacity(letters.len());
    for (n, letter) in letters.iter().enumerate() {
        let mut row = vec![None; chars.len()];
        // the best of the line above, left of the character looked at
        let mut before: Option<usize> = None;
        for i in 0..chars.len() {
            if chars[i] == *letter {
                let start = starts(chars, i);
                row[i] = match table.last() {
                    None => start.then_some(1),
                    Some(above) => {
                        let next_to = i.checked_sub(1).and_then(|p| above[p]).map(|t| t + 1);
                        let further = before.map(|t| t + usize::from(start));
                        next_to.max(further)
                    }
                };
            }
            if let Some(above) = table.last() {
                before = before.max(above[i]);
            }
        }
        if row.iter().all(Option::is_none) {
            return None;
        }
        debug_assert_eq!(table.len(), n);
        table.push(row);
    }
    Some(table)
}

/// The characters the letters stand on in the best way to place them.
fn places_together(chars: &[char], letters: &[char]) -> Option<Vec<usize>> {
    let table = together_table(chars, letters)?;
    let mut places = Vec::with_capacity(letters.len());
    let last = table.last()?;
    let mut at = (0..chars.len())
        .filter(|&i| last[i].is_some())
        .max_by_key(|&i| (last[i], std::cmp::Reverse(i)))?;
    places.push(at);
    for n in (1..table.len()).rev() {
        let here = table[n][at]?;
        let above = &table[n - 1];
        at = match at.checked_sub(1).filter(|&p| above[p].is_some_and(|t| t + 1 == here)) {
            Some(p) => p,
            None => (0..at).rev().filter(|&i| above[i].is_some()).max_by_key(|&i| above[i])?,
        };
        places.push(at);
    }
    places.reverse();
    Some(places)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(query: &str, name: &str, place: &str, more: &str) -> Option<Tier> {
        let (query, text) = (Query::new(query), Text::new(name, place, more));
        query.fit(&text).or_else(|| query.letters_fit(&text)).map(|fit| fit.tier)
    }

    #[test]
    fn each_way_to_find_an_entry_has_its_tier() {
        let world_map = |query| tier(query, "World map", "World", "Ctrl+M\nregions and friends");
        assert_eq!(world_map("  WORLD  map "), Some(Tier::Equals));
        assert_eq!(world_map("wor"), Some(Tier::Starts));
        assert_eq!(world_map("map wor"), Some(Tier::Words));
        assert_eq!(world_map("orld"), Some(Tier::Inside));
        assert_eq!(tier("graphics draw", "Draw distance", "Graphics", ""), Some(Tier::Place));
        assert_eq!(world_map("ctrl+m"), Some(Tier::More));
        assert_eq!(world_map("friend"), Some(Tier::More));
        // the help is found by the start of its words only
        assert_eq!(world_map("riend"), None);
        assert_eq!(world_map("wmap"), Some(Tier::Letters));
        assert_eq!(world_map(""), None);
        let mut tiers = [
            Tier::Letters,
            Tier::More,
            Tier::Place,
            Tier::Inside,
            Tier::Words,
            Tier::Starts,
            Tier::Equals,
        ];
        tiers.sort();
        assert_eq!(tiers[0], Tier::Equals);
        assert_eq!(tiers[6], Tier::Letters);
    }

    #[test]
    fn another_name_finds_an_entry_after_those_that_have_the_word_in_theirs() {
        let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let page = Text::new("Controller", "Preferences", "").also(names(&["gamepad", "contrôleur de jeu"]));
        let fit = |query: &str| Query::new(query).fit(&page).map(|fit| fit.tier);
        assert_eq!(fit("gamep"), Some(Tier::OtherName));
        assert_eq!(fit("jeu controleur"), Some(Tier::OtherName));
        // its own name still says it better, and so does where it lives
        assert_eq!(fit("contr"), Some(Tier::Starts));
        assert_eq!(fit("preferences"), Some(Tier::Place));
        // by the start of its words, all in the same name
        assert_eq!(fit("amepad"), None);
        assert_eq!(fit("gamepad jeu"), None);
        for better in [Tier::Equals, Tier::Starts, Tier::Words] {
            assert!(better < Tier::OtherName);
        }
        // the middle of a word is no name ("ping" in Tone mapping)
        for worse in [Tier::Inside, Tier::Place, Tier::More, Tier::Letters] {
            assert!(Tier::OtherName < worse);
        }
        // the row says which one it was, as written, and only then
        let found_as = |query: &str| Query::new(query).found_as(&page);
        assert_eq!(found_as("controleur"), Some("contrôleur de jeu"));
        assert_eq!(found_as("gam"), Some("gamepad"));
        assert_eq!(found_as("controller"), None);
        assert_eq!(found_as(""), None);
    }

    /// Two entries have the word as another name: the one that has it in its
    /// own name too is the closer one.
    #[test]
    fn a_word_of_the_name_and_another_name_is_the_best_other_name() {
        let named = |name: &str| Text::new(name, "", "").also(vec!["people".to_owned()]);
        let query = Query::new("people");
        let (nearby, contacts) = (query.fit(&named("Nearby people")), query.fit(&named("Contacts")));
        assert_eq!(nearby.map(|fit| fit.tier), Some(Tier::OtherEquals));
        assert_eq!(contacts.map(|fit| fit.tier), Some(Tier::OtherEquals));
        assert!(nearby < contacts);
    }

    #[test]
    fn a_few_letters_in_order_find_a_name() {
        for (query, name) in [
            ("drdist", "Draw distance"),
            ("drwdst", "Draw distance"),
            ("uiscl", "UI scale"),
            ("shdq", "Shadow quality"),
            ("dop", "Depth of precision"),
            ("qual omb", "Qualité des ombres"),
            ("影品質", "影の品質"),
        ] {
            let found = tier(query, name, "", "");
            assert!(found.is_some(), "{query} does not find {name}");
        }
        for (query, name) in [
            // the first letter starts a word
            ("rwl", "Draw later"),
            // too scattered to be meant
            ("lamtng", "Loaded armature editing"),
            // two letters are in every other name
            ("dd", "Draw distance"),
            // out of order
            ("distdr", "Draw distance"),
        ] {
            assert_eq!(tier(query, name, "", ""), None, "{query} finds {name}");
        }
    }

    #[test]
    fn letters_together_come_before_scattered_ones() {
        let fit = |name: &str| Query::new("shaq").letters_fit(&Text::new(name, "", "")).map(|f| f.scattered);
        assert_eq!(fit("Shadow quality"), Some(0));
        assert!(fit("Share a quick note") <= fit("Sort the area query"));
    }

    #[test]
    fn the_part_found_is_lit_in_the_name_as_written() {
        let lit =
            |query: &str, name: &str| -> Vec<String> { Query::new(query).lit(name).into_iter().map(|r| name[r].to_owned()).collect() };
        assert_eq!(lit("ecume", "Écume des vagues"), ["Écume"]);
        assert_eq!(lit("drdist", "Draw distance"), ["Dr", "dist"]);
        assert_eq!(lit("dist draw", "Draw distance"), ["Draw", "dist"]);
        // a ligature is lit whole, and what follows it stays in place
        assert_eq!(lit("oeuv", "Œuvre"), ["Œuv"]);
        assert_eq!(lit("区画", "常に表示する区画"), ["区画"]);
        assert!(lit("zz", "Draw distance").is_empty());
        assert!(lit("", "Draw distance").is_empty());
    }

    /// A name saved on a Mac has its marks apart: what finds it is lit in it,
    /// each letter with its mark.
    #[test]
    fn the_part_found_is_lit_where_its_marks_are_written_apart() {
        for (typed, name, part) in [
            ("ガ", "カ\u{3099}ラス", "カ\u{3099}"),
            ("ぱす", "は\u{309a}す", "は\u{309a}す"),
            ("ete", "Mon e\u{301}te\u{301} bleu", "e\u{301}te\u{301}"),
            ("й", "и\u{306}", "и\u{306}"),
            ("한", "\u{1112}\u{1161}\u{11ab} 글", "\u{1112}\u{1161}\u{11ab}"),
        ] {
            let query = Query::new(typed);
            assert!(query.fit(&Text::new(name, "", "")).is_some(), "{typed} finds {name}");
            let lit: Vec<&str> = query.lit(name).into_iter().map(|r| &name[r]).collect();
            assert_eq!(lit, [part], "{typed} in {name}");
        }
    }

    /// The table takes the name and the query as they come: nothing typed or
    /// named may panic.
    #[test]
    fn any_text_is_taken() {
        for name in ["", " ", "a", "ß", "Œ", "é\u{301}", "👩‍🚀 suit", "L$ 1,000"] {
            for query in ["", " ", "a", "ssss", "oe", "🚀", "l$", "1000", "aaaaaaaaaaaaaaaaaaaaaaaa"] {
                let (q, t) = (Query::new(query), Text::new(name, name, name));
                let _ = (q.fit(&t), q.letters_fit(&t));
                for range in q.lit(name) {
                    let _ = &name[range];
                }
            }
        }
    }
}

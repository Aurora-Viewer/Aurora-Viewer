// Ported from MCD Next (MCDSLCore/include/mcdsl/fuzzy_match.h,
// MCDSLCore/src/fuzzy_match.cpp, tests/test_place_search.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! A forgiving text matcher for the place searches: the location field's
//! suggestions, the quick place search (Ctrl+J) and Discover rank region
//! names, destinations, the teleport history and the landmarks with it.
//! Port of MCD Next's `mcdsl::fuzzy` (fold, words, distance, matchWord,
//! match, better).
//!
//! Firestorm and the Second Life viewer find region names with the grid's
//! prefix match (MapNameRequest) and places on the server; neither forgives
//! a typo. Here, locally:
//! - case and accents are folded ("Café Größe" = "cafe grosse"), apostrophes
//!   dropped ("Pack's" = "packs"), any other punctuation splits words;
//! - each query word is matched against the words of the text: exact > the
//!   start of a word (from one character: "mi" finds "Miami") > inside a word
//!   (3+ characters) > a typo (Damerau-Levenshtein distance 1 from 4
//!   characters, 2 from 7: "londn" finds "London") > the initials ("bod" =
//!   "Bay of Dreams") > the letters in order (weakest);
//! - words in any order; a query word that matches nothing makes the match
//!   partial (ranked after every full one) while at least half of the words
//!   match; a short filler word ("of", "de") that matches nothing is ignored.

/// What a code point folds to.
enum Folded {
    Char(char),
    /// Two letters ("ß" = "ss", "Æ" = "ae").
    Pair(&'static str),
    /// Splits words (punctuation, spaces).
    Sep,
    /// Leaves the word whole (an apostrophe, a combining accent).
    Drop,
}

/// Latin-1 Supplement U+00C0..U+00FF: the base letter ('1' = two letters,
/// ' ' = a separator).
const LATIN1: &[u8; 64] = b"aaaaaa1ceeeeiiiidnooooo ouuuuyt1aaaaaa1ceeeeiiiidnooooo ouuuuyty";
/// Latin Extended-A U+0100..U+017F (Polish, Czech, Turkish, Baltic…):
/// '1' = ij, '2' = oe.
const LATIN_A: &[u8] = concat!(
    "aaaaaa",
    "cccccccc",
    "dddd",
    "eeeeeeeeee",
    "gggggggg",
    "hhhh",
    "iiiiiiiiii",
    "11",
    "jj",
    "kkk",
    "llllllllll",
    "nnnnnnnnn",
    "oooooo",
    "22",
    "rrrrrr",
    "ssssssss",
    "tttttt",
    "uuuuuuuuuuuu",
    "ww",
    "yyy",
    "zzzzzz",
    "s"
)
.as_bytes();
const _: () = assert!(LATIN_A.len() == 128);

fn fold_one(c: char) -> Folded {
    let u = c as u32;
    if u < 0x80 {
        return match c {
            'A'..='Z' => Folded::Char(c.to_ascii_lowercase()),
            'a'..='z' | '0'..='9' => Folded::Char(c),
            '\'' | '`' => Folded::Drop,
            _ => Folded::Sep,
        };
    }
    if (0xC0..=0xFF).contains(&u) {
        return match LATIN1[(u - 0xC0) as usize] {
            b' ' => Folded::Sep,
            b'1' => Folded::Pair(if u == 0xDF { "ss" } else { "ae" }),
            b => Folded::Char(b as char),
        };
    }
    if (0x100..=0x17F).contains(&u) {
        return match LATIN_A[(u - 0x100) as usize] {
            b'1' => Folded::Pair("ij"),
            b'2' => Folded::Pair("oe"),
            b => Folded::Char(b as char),
        };
    }
    let shift = |d: u32| char::from_u32(d).map_or(Folded::Sep, Folded::Char);
    match u {
        0x300..=0x36F => Folded::Drop,
        0xB4 | 0x2018 | 0x2019 => Folded::Drop,
        0x80..=0xBF => Folded::Sep,
        0x391..=0x3A9 if u != 0x3A2 => shift(u + 0x20),
        0x410..=0x42F => shift(u + 0x20),
        0x400..=0x40F => shift(u + 0x50),
        0x2000..=0x206F | 0x3000..=0x303F => Folded::Sep,
        0xFF21..=0xFF3A => shift(u - 0xFF21 + 'a' as u32),
        0xFF41..=0xFF5A => shift(u - 0xFF41 + 'a' as u32),
        0xFF10..=0xFF19 => shift(u - 0xFF10 + '0' as u32),
        0xFF01..=0xFF65 => Folded::Sep,
        _ => Folded::Char(c),
    }
}

/// The text for comparing: lower case, accents removed, apostrophes
/// dropped, other punctuation one space, trimmed.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut sep = false;
    for c in text.chars() {
        let piece = match fold_one(c) {
            Folded::Sep => {
                sep = !out.is_empty();
                continue;
            }
            Folded::Drop => continue,
            Folded::Char(c) => Piece::One(c),
            Folded::Pair(s) => Piece::Two(s),
        };
        if sep {
            out.push(' ');
            sep = false;
        }
        match piece {
            Piece::One(c) => out.push(c),
            Piece::Two(s) => out.push_str(s),
        }
    }
    out
}

enum Piece {
    One(char),
    Two(&'static str),
}

/// The folded words.
pub fn words(text: &str) -> Vec<String> {
    fold(text).split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Code points.
pub fn length(text: &str) -> usize {
    text.chars().count()
}

/// Optimal string alignment distance (Damerau-Levenshtein with adjacent
/// transpositions) over code points; anything above `max` is returned as
/// `max + 1`, and found early.
pub fn distance(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > max {
        return max + 1;
    }
    if la == 0 || lb == 0 {
        return la.max(lb).min(max + 1);
    }
    let mut prev2 = vec![0usize; lb + 1];
    let mut prev: Vec<usize> = (0..=lb).collect();
    let mut cur = vec![0usize; lb + 1];
    for i in 1..=la {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=lb {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return max + 1;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[lb].min(max + 1)
}

/// 0 below 4 characters, 1 from 4, 2 from 7.
pub fn allowed_typos(code_points: usize) -> usize {
    match code_points {
        7.. => 2,
        4..=6 => 1,
        _ => 0,
    }
}

/// How a query word matched, weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Kind {
    #[default]
    None,
    Subsequence,
    Initials,
    Fuzzy,
    Infix,
    Prefix,
    Exact,
}

/// A text prepared for matching (one field of a place: a name, a region,
/// the tags).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Text {
    /// The words joined by one space.
    pub folded: String,
    pub words: Vec<String>,
    /// The first letter of every word ("bay of dreams" → "bod").
    pub initials: String,
}

impl Text {
    pub fn new(text: &str) -> Text {
        let words = words(text);
        let folded = words.join(" ");
        let initials = words.iter().filter_map(|w| w.chars().next()).collect();
        Text { folded, words, initials }
    }
}

/// What is searched of a text typed or pasted: its start, longer than any
/// name (a region's or a parcel's has 63 characters at most). A page pasted
/// into the field would otherwise be compared word by word with every place
/// known, on the frame.
const QUERY_CHARS: usize = 160;
const QUERY_WORDS: usize = 24;

/// What was typed, folded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// All that was typed, the words joined by one space: a name is exactly
    /// the text only with its little words ("The Example" is not "Example").
    pub folded: String,
    /// The words searched.
    pub words: Vec<String>,
    /// Each word's alternatives, the word itself first (`themes`): a text
    /// matches the word when it matches one of them.
    pub alts: Vec<Vec<String>>,
}

impl Query {
    pub fn new(text: &str) -> Query {
        let folded = fold(text);
        let searched = head(&folded, QUERY_CHARS).split(' ').filter(|w| !w.is_empty());
        let words: Vec<String> = searched.take(QUERY_WORDS).map(str::to_owned).collect();
        Query {
            alts: words.iter().map(|w| vec![w.clone()]).collect(),
            words,
            folded,
        }
    }

    /// The query read with the dictionary of themes (`themes.rs`) when it
    /// reads as a sentence or names a theme: the little words dropped, each
    /// theme word standing for the words places use. A theme named in several
    /// words ("sci-fi") is one of them.
    pub fn smart(text: &str) -> Query {
        use super::themes;
        let plain = Query::new(text);
        if !themes::applies(&plain.words) {
            return plain;
        }
        let mut alts: Vec<Vec<String>> = Vec::new();
        let mut rest = plain.words.as_slice();
        while let Some(word) = rest.first() {
            if let Some((n, means)) = themes::phrase(rest) {
                alts.push(means);
                rest = &rest[n..];
                continue;
            }
            if !themes::is_stop(word) {
                alts.push(themes::alternatives(word));
            }
            rest = &rest[1..];
        }
        if alts.is_empty() {
            return plain;
        }
        Query {
            words: alts.iter().filter_map(|a| a.first().cloned()).collect(),
            alts,
            folded: plain.folded,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WordMatch {
    pub kind: Kind,
    /// 0 = no match.
    pub score: i32,
    /// The word of the text it matched (None: the text as a whole).
    pub word: Option<usize>,
}

fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// The query's letters in order, from the start of a word ("bdrms" in
/// "bay dreams").
fn subsequence(q: &str, t: &Text) -> bool {
    let q: Vec<char> = q.chars().collect();
    let Some(&first) = q.first() else {
        return false;
    };
    for start in 0..t.words.len() {
        if !t.words[start].starts_with(first) {
            continue;
        }
        let mut qi = 0;
        for w in &t.words[start..] {
            for c in w.chars() {
                if qi < q.len() && c == q[qi] {
                    qi += 1;
                }
            }
            if qi == q.len() {
                return true;
            }
        }
    }
    false
}

/// One folded query word against a text. `weak`: typos, initials and the
/// letters in order count too (off for long texts like a description).
pub fn match_word(q: &str, t: &Text, weak: bool) -> WordMatch {
    let mut best = WordMatch::default();
    let ql = length(q);
    if ql == 0 {
        return best;
    }
    fn take(best: &mut WordMatch, kind: Kind, score: i32, word: Option<usize>) {
        if score > best.score {
            *best = WordMatch { kind, score, word };
        }
    }
    let digits = q.bytes().all(|b| b.is_ascii_digit());
    let typos = if digits { 0 } else { allowed_typos(ql) };
    for (i, w) in t.words.iter().enumerate() {
        if w == q {
            take(&mut best, Kind::Exact, 100, Some(i));
            continue;
        }
        let wl = length(w);
        if w.starts_with(q) {
            take(&mut best, Kind::Prefix, 70 + (19 * ql / wl.max(1)) as i32, Some(i));
            continue;
        }
        // words written together: "baydreams" = "bay dreams", "newyork" = "New York"
        if ql >= 4 && i + 1 < t.words.len() && q.starts_with(w.as_str()) {
            let mut joined = w.clone();
            for next in &t.words[i + 1..] {
                if joined.len() >= q.len() {
                    break;
                }
                joined.push_str(next);
            }
            if joined == q {
                take(&mut best, Kind::Prefix, 80, Some(i));
                continue;
            }
            if joined.starts_with(q) {
                take(&mut best, Kind::Prefix, 66, Some(i));
                continue;
            }
        }
        if ql >= 3 && w.contains(q) {
            take(&mut best, Kind::Infix, 45, Some(i));
            continue;
        }
        if !weak || typos == 0 || best.score >= 38 {
            continue;
        }
        let d = distance(q, w, typos);
        if d <= typos {
            take(&mut best, Kind::Fuzzy, 50 - 12 * d as i32, Some(i));
            continue;
        }
        // a typo while the word is still being typed: "lnod" ~ "lond(on)"
        if wl > ql {
            let mut dp = typos + 1;
            let mut n = if ql > 1 { ql - 1 } else { ql };
            while n <= ql + 1 && n < wl {
                dp = dp.min(distance(q, head(w, n), typos));
                n += 1;
            }
            if dp <= typos {
                take(&mut best, Kind::Fuzzy, 34 - 12 * (dp as i32 - 1), Some(i));
            }
        }
    }
    if !weak || best.score > 0 {
        return best;
    }
    if ql >= 2 && t.words.len() >= 2 && t.initials.starts_with(q) {
        take(&mut best, Kind::Initials, 24, None);
        return best;
    }
    if ql >= 3 && subsequence(q, t) {
        take(&mut best, Kind::Subsequence, 12, None);
    }
    best
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    /// 0 = no match.
    pub score: i32,
    /// Query words that matched, and that count (filler words that did not
    /// match do not).
    pub matched: usize,
    pub total: usize,
    /// Every word matched.
    pub full: bool,
    /// The whole text is the whole query.
    pub exact: bool,
    /// The weakest kind among the matched words.
    pub weakest: Kind,
}

impl Outcome {
    pub fn found(&self) -> bool {
        self.score > 0
    }
}

/// One field of a place, its weight in percent.
#[derive(Clone, Copy)]
pub struct Field<'a> {
    pub text: &'a Text,
    pub weight: i32,
    pub weak: bool,
}

impl<'a> Field<'a> {
    pub fn new(text: &'a Text, weight: i32, weak: bool) -> Field<'a> {
        Field { text, weight, weak }
    }
}

/// One text (an empty query matches everything with score 1).
#[cfg(test)]
pub fn match_text(q: &Query, t: &Text) -> Outcome {
    match_fields(q, &[Field::new(t, 100, true)])
}

/// Several fields with weights: each query word takes its best field; the
/// first field is the main one (the order of the words, how much of it the
/// query covers).
pub fn match_fields(q: &Query, fields: &[Field]) -> Outcome {
    let mut r = Outcome::default();
    if q.is_empty() {
        r.score = 1;
        r.full = true;
        return r;
    }
    let (mut sum, mut missing_short) = (0i32, 0usize);
    let (mut long_matched, mut in_main) = (false, true);
    let mut weakest = Kind::Exact;
    let mut main_words: Vec<usize> = Vec::new();
    for (wi, w) in q.words.iter().enumerate() {
        let (mut best_score, mut best_field, mut best_word, mut best_kind) = (0, None, None, Kind::None);
        let alternatives = q.alts.get(wi).map_or(std::slice::from_ref(w), |a| a.as_slice());
        for (ai, alt) in alternatives.iter().enumerate() {
            // a word of a theme counts a little less than the word typed
            let weight = if ai == 0 { 100 } else { 85 };
            for (f, field) in fields.iter().enumerate() {
                let m = match_word(alt, field.text, field.weak);
                let s = m.score * field.weight / 100 * weight / 100;
                if s > best_score {
                    (best_score, best_field, best_word, best_kind) = (s, Some(f), m.word, m.kind);
                }
            }
        }
        if best_score <= 0 {
            if length(w) <= 2 {
                missing_short += 1;
            }
            continue;
        }
        sum += best_score;
        r.matched += 1;
        weakest = weakest.min(best_kind);
        if length(w) >= 3 {
            long_matched = true;
        }
        match (best_field, best_word) {
            (Some(0), Some(word)) => main_words.push(word),
            _ => in_main = false,
        }
    }
    if r.matched == 0 {
        return Outcome::default();
    }
    r.total = q.words.len();
    // "bay of dreams" ~ "Bay Dreams"
    if long_matched && missing_short > 0 {
        r.total -= missing_short;
        sum -= 5 * missing_short as i32;
    }
    r.full = r.matched >= r.total;
    r.weakest = weakest;
    if !r.full {
        if r.matched * 2 < r.total {
            return Outcome::default();
        }
        sum = sum * r.matched as i32 / r.total as i32 / 2;
    }
    // the words in the order of the name
    if in_main && main_words.len() >= 2 && main_words.windows(2).all(|p| p[1] > p[0]) {
        sum += 5 * (main_words.len() as i32 - 1);
    }
    // how much of the name the query covers: "london" is "London" more than
    // "London City Mall"
    if let Some(main) = fields.first()
        && !main.text.words.is_empty()
        && !main_words.is_empty()
    {
        let mut distinct = main_words.clone();
        distinct.sort_unstable();
        distinct.dedup();
        sum += 20 * distinct.len() as i32 / main.text.words.len() as i32;
    }
    let mut exact_bonus = 0;
    for f in fields {
        if !f.text.folded.is_empty() && f.text.folded == q.folded {
            r.exact = true;
            exact_bonus = exact_bonus.max(150 * f.weight / 100);
        }
    }
    sum += exact_bonus;
    r.score = sum.max(1);
    r
}

/// Full matches first, then the score.
#[cfg(test)]
pub fn better(a: &Outcome, b: &Outcome) -> bool {
    if a.full != b.full {
        return a.full;
    }
    a.score > b.score
}

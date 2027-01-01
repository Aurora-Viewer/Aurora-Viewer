//! What the interface's searches share beyond the words typed: the other
//! names the catalogues give an entry, and a word one letter off.
//!
//! The menu search (`ui/menu.rs`), the Preferences search
//! (`ui/options/cx.rs`), Customize interface's button search
//! (`ui/toolbar/catalogue_view.rs`, the menu's names) and Debug settings
//! (`ui/debug_settings.rs`, Preferences' names) look an entry's other names
//! up as `<prefix>-<key>` (`menu-keywords-world-property-lines`,
//! `prefs-keywords-ui-options-draw-distance`), and try a typo only once
//! nothing is found as typed. Quick Find (`ui/command_search`) reads both
//! and the names of the pages (`page-keywords-ui-options-shortcuts`), as
//! typed.

/// The other names of the entry `key` under `prefix` (comma separated in
/// the catalogue), lower case, in the interface's language and in English:
/// the Second Life names people search with are often English ones.
pub fn keywords(prefix: &str, key: &str) -> Vec<String> {
    let id = format!("{prefix}-{key}");
    let mut out: Vec<String> = Vec::new();
    for text in [aurora_i18n::lookup(&id), aurora_i18n::lookup_in("en", &id)].into_iter().flatten() {
        for k in text.split(',').map(|k| k.trim().to_lowercase()) {
            if !k.is_empty() && !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// [`keywords`] of what is labelled `label`, by the key of its text: none
/// for a label not taken from the catalogue as it is.
pub fn label_keywords(prefix: &str, label: &str) -> Vec<String> {
    aurora_i18n::key_of(label).map_or_else(Vec::new, |key| keywords(prefix, key))
}

/// The shortest query word a typo is forgiven in: below it, one letter off
/// finds too many words ("land": hand, band, lane).
pub const TYPO_MIN: usize = 5;

/// `word` (lower case) is one letter off one of the words of `text` (lower
/// case), or off its start (a word still being typed: "envrio" is near
/// "environment"). Typed with a hyphen, each of its parts is looked for, as
/// `text` is split there too: "auto-replx" is near "auto-reply messages". A
/// part too short for a typo has to start a word as it is.
pub fn near(word: &str, text: &str) -> bool {
    let parts: Vec<Vec<char>> = tokens(word).map(|part| part.chars().collect()).collect();
    parts.iter().any(|part| part.len() >= TYPO_MIN)
        && parts.iter().all(|w| {
            tokens(text).any(|token| {
                let t: Vec<char> = token.chars().take(w.len() + 1).collect();
                if w.len() < TYPO_MIN {
                    t.starts_with(w)
                } else {
                    (w.len() - 1..=w.len() + 1).any(|n| n <= t.len() && one_edit(w, &t[..n]))
                }
            })
        })
}

/// The runs of letters and digits of a text.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty())
}

/// The second look of a plain substring search: every word of `query`
/// (lower case) is in `text` or `also`, or one letter off a word of `text`.
/// `also` is matched as typed only (a hint, whose many words would be near
/// almost any typo).
pub fn every_word_near(query: &str, text: &str, also: &str) -> bool {
    let mut words = query.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| text.contains(w) || also.contains(w) || near(w, text))
}

/// `a` and `b` are equal but for at most one letter changed, added, removed,
/// or two neighbours swapped.
pub fn one_edit(a: &[char], b: &[char]) -> bool {
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    if a.len() == b.len() {
        a.len() <= 1 || a[1..] == b[1..] || (a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
    } else if a.len() == b.len() + 1 {
        a[1..] == *b
    } else if b.len() == a.len() + 1 {
        *a == b[1..]
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_edit_is_a_letter_changed_added_removed_or_two_swapped() {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        let one = |a: &str, b: &str| one_edit(&c(a), &c(b));
        assert!(one("parcel", "parcel"));
        assert!(one("parcel", "parxel"));
        assert!(one("parcel", "parcels"));
        assert!(one("parcels", "parcel"));
        assert!(one("parcle", "parcel"));
        assert!(one("aprcel", "parcel"));
        assert!(one("parcel", "arcel"));
        assert!(!one("parcel", "prcle"));
        assert!(!one("parcel", "parcells"));
        assert!(!one("parcel", "pracle"));
        // letters, not bytes
        assert!(one("région", "region"));
        assert!(one("区画境界線", "区画境界"));
    }

    #[test]
    fn near_forgives_one_letter_in_a_word_or_its_start() {
        assert!(near("proprty", "property lines"));
        assert!(near("propr", "property lines"));
        assert!(near("shadwos", "sun shadows"));
        assert!(!near("prpeorty", "property lines"));
        // too short to forgive
        assert!(!near("lnes", "property lines"));
        // typed with a hyphen: part by part, the short ones as they are
        assert!(near("replx", "auto-reply messages"));
        assert!(near("auto-replx", "auto-reply messages"));
        assert!(near("auto-replx", "auto reply messages"));
        assert!(!near("autx-replx", "auto-reply messages"));
        assert!(!near("auto-replx", "reply messages"));
        assert!(!near("au-to", "auto-reply messages"));
        assert!(!near("-----", "auto-reply messages"));
    }

    #[test]
    fn other_names_come_from_the_language_and_english() {
        let names = keywords("menu-keywords", "world-property-lines");
        assert!(names.contains(&"parcel borders".to_owned()), "{names:?}");
        assert!(names.iter().all(|n| *n == n.to_lowercase() && n.trim() == n && !n.is_empty()));
        let french = aurora_i18n::lookup_in("fr", "menu-keywords-world-property-lines").expect("French names");
        assert!(french.contains("limites de parcelle"));
        assert!(keywords("menu-keywords", "no-such-command").is_empty());
    }
}

//! The kinds of things the command palette finds, each with a tab of its
//! own while something is typed, and the words that open the tabs.

use crate::ui::options::cx::fold;
use aurora_i18n::tr;

/// Typed first in the field it starts the word of a tab: `:inv hat`.
pub(super) const LEAD: char = ':';

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// The settings and the commands of the menus.
    Settings,
    /// Landmarks and favorites.
    Places,
    Inventory,
}

impl Kind {
    /// In the order of the tabs.
    pub(crate) const ALL: [Self; 3] = [Self::Settings, Self::Places, Self::Inventory];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Settings => tr!("command-search-tab-settings"),
            Self::Places => tr!("common-places"),
            Self::Inventory => tr!("picker-inventory-tab"),
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Self::Settings => "settings-filled",
            Self::Places => "map-pin-filled",
            Self::Inventory => "briefcase-filled",
        }
    }

    /// What opens its tab after [`LEAD`]: the same word in every language,
    /// and one of the interface's language.
    pub(super) fn words(self) -> [&'static str; 2] {
        match self {
            Self::Settings => ["pref", tr!("command-search-word-settings")],
            Self::Places => ["place", tr!("command-search-word-places")],
            Self::Inventory => ["inv", tr!("command-search-word-inventory")],
        }
    }

    /// Its words as they are typed, each once.
    pub(super) fn typed(self) -> String {
        let [own, translated] = self.words();
        if fold(own) == fold(translated) {
            format!("{LEAD}{own}")
        } else {
            format!("{LEAD}{own}  {LEAD}{translated}")
        }
    }

    /// Rows of it under its heading while every kind is shown.
    pub(super) fn few(self) -> usize {
        if self == Self::Settings { 3 } else { 2 }
    }

    pub(super) fn index(self) -> usize {
        self as usize
    }
}

/// How many of each kind.
pub(super) type Counts = [usize; Kind::ALL.len()];

/// What a query that starts with [`LEAD`] asks for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Lead {
    /// The word is over, and only this tab has one that starts so: the tab
    /// opens and searches the rest.
    Opens(Kind, String),
    /// The tabs whose words start with what is typed so far: none where a
    /// restriction hides the one there is.
    Lists(Vec<Kind>),
}

/// Reads the word of a tab at the start of `query`; `None` when it has none,
/// as a landmark called ":: Club ::" or an item called ":Moon: Dress".
/// It is over at the first space: a shorter beginning may still go on.
pub(super) fn lead(query: &str, offered: &[Kind]) -> Option<Lead> {
    let query = query.trim_start();
    // (a full-width one too, as an East Asian input method types it)
    let first = query
        .chars()
        .next()
        .filter(|c| *c == LEAD || fold(c.encode_utf8(&mut [0; 4])) == LEAD.to_string())?;
    let query = &query[first.len_utf8()..];
    let (word, rest) = match query.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, Some(rest)),
        None => (query, None),
    };
    let word = fold(word);
    if word.is_empty() && rest.is_some_and(|rest| !rest.trim().is_empty()) {
        return None;
    }
    let whole = |kind: &Kind| kind.words().iter().any(|w| fold(w) == word);
    let starts = |kind: &Kind| kind.words().iter().any(|w| fold(w).starts_with(&word));
    if !Kind::ALL.iter().any(starts) {
        return None;
    }
    let found: Vec<Kind> = offered.iter().copied().filter(starts).collect();
    let only = match (found.as_slice(), found.iter().find(|kind| whole(kind))) {
        (_, Some(kind)) => Some(*kind),
        ([kind], None) => Some(*kind),
        _ => None,
    };
    Some(match (rest, only) {
        (Some(rest), Some(kind)) if !word.is_empty() => Lead::Opens(kind, rest.trim_start().to_owned()),
        _ => Lead::Lists(found),
    })
}

/// The tab after `at` (before it, `back`) among those shown, `None` being
/// All, which is first.
pub(super) fn next(at: Option<Kind>, shown: &[Kind], back: bool) -> Option<Kind> {
    let places = shown.len() + 1;
    let here = at.and_then(|kind| shown.iter().position(|k| *k == kind)).map_or(0, |i| i + 1);
    let there = (here + if back { places - 1 } else { 1 }) % places;
    there.checked_sub(1).map(|i| shown[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tabs_go_round_through_all() {
        let shown = [Kind::Settings, Kind::Inventory];
        assert_eq!(next(None, &shown, false), Some(Kind::Settings));
        assert_eq!(next(Some(Kind::Settings), &shown, false), Some(Kind::Inventory));
        assert_eq!(next(Some(Kind::Inventory), &shown, false), None);
        assert_eq!(next(None, &shown, true), Some(Kind::Inventory));
        assert_eq!(next(Some(Kind::Settings), &shown, true), None);
        assert_eq!(next(Some(Kind::Places), &shown, false), Some(Kind::Settings), "a tab that went");
        assert_eq!(next(None, &[], false), None);
    }

    #[test]
    fn every_word_opens_its_own_tab() {
        for (n, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(kind.index(), n);
            for word in kind.words() {
                assert!(!word.contains(char::is_whitespace), "{word}");
                let opens = Lead::Opens(kind, "red hat".to_owned());
                assert_eq!(lead(&format!(":{word} red hat"), &Kind::ALL), Some(opens), "{word}");
            }
        }
    }

    #[test]
    fn a_shorter_beginning_opens_only_what_no_other_word_starts_with() {
        let opens = |kind, rest: &str| Some(Lead::Opens(kind, rest.to_owned()));
        assert_eq!(lead(":i hat", &Kind::ALL), opens(Kind::Inventory, "hat"));
        assert_eq!(lead(":PL ", &Kind::ALL), opens(Kind::Places, ""));
        assert_eq!(lead(":pr shadows", &Kind::ALL), opens(Kind::Settings, "shadows"));
        assert_eq!(lead(":p ", &Kind::ALL), Some(Lead::Lists(vec![Kind::Settings, Kind::Places])));
        // while the word is written nothing opens yet
        assert_eq!(lead(":i", &Kind::ALL), Some(Lead::Lists(vec![Kind::Inventory])));
        assert_eq!(lead(":inv", &Kind::ALL), Some(Lead::Lists(vec![Kind::Inventory])));
        assert_eq!(lead(":", &Kind::ALL), Some(Lead::Lists(Kind::ALL.to_vec())));
        assert_eq!(lead(": ", &Kind::ALL), Some(Lead::Lists(Kind::ALL.to_vec())));
        // as an input method of East Asia types it
        assert_eq!(lead("：ｉｎｖ\u{3000}hat", &Kind::ALL), opens(Kind::Inventory, "hat"));
    }

    /// Landmarks and items are often called so.
    #[test]
    fn a_name_that_starts_with_a_colon_is_no_word_of_a_tab() {
        for name in [":: Club ::", ":Moon: Dress", ": Moon :", ":Inv: Dress", ":xyz hat", "：：夜"] {
            assert_eq!(lead(name, &Kind::ALL), None, "{name}");
            assert_eq!(lead(name, &[]), None, "{name}");
        }
    }

    #[test]
    fn only_the_first_letter_leads_and_only_to_the_tabs_there_are() {
        assert_eq!(lead("inv hat", &Kind::ALL), None);
        assert_eq!(lead("a:inv hat", &Kind::ALL), None);
        assert_eq!(lead("", &Kind::ALL), None);
        assert_eq!(lead(":inv hat", &[Kind::Settings, Kind::Places]), Some(Lead::Lists(Vec::new())));
    }
}

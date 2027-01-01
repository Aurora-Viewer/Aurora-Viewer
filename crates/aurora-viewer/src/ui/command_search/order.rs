//! What comes first in the palette among the rows that fit what is typed.
//! The words settled so far, each with the row it starts with, are a test
//! (`list_tests::the_settled_words_start_with_their_row`): a change here that
//! moves one of them shows there.

use super::entries::{Entry, Run};
use super::rank::{Fit, Tier};
use crate::ui::options::cx::SettingRow;
use std::cmp::Ordering;

/// Where a row stands among those that fit as well.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Rank {
    /// A command right in a menu, a page of Preferences.
    Main,
    Other,
    /// A command that changes how others see the avatar, its home or the
    /// whole interface at once (`Entry::acts`).
    Acts,
}

/// The kinds of rows that wait behind the others found by the start of a
/// word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Plain,
    /// Of the inventory: a landmark, an environment. Its owner named it, so
    /// any word may bring dozens.
    Own,
    /// An item of the inventory: there are far more of them, and one may be
    /// called as the word a command is looked for with ("Sit").
    Item,
    /// One of a long series of rows (`SettingRow::series`).
    Series,
}

/// The place of a row in the list, the smallest first.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Order {
    /// It comes after every other row, whatever is typed.
    pub last: bool,
    group: u8,
    fit: Fit,
    /// How much it is used.
    used: f64,
    rank: Rank,
    /// The tab it is under: thousands of items never push a command away.
    tab: super::kinds::Kind,
    /// The length of its name: the shorter one is closer to what is typed.
    len: usize,
}

/// The name is what was typed.
const NAMED: u8 = 0;
/// Another name of it is.
const OTHERWISE: u8 = 1;
/// Every word typed starts one of the name.
const STARTS: u8 = 2;
const OWN: u8 = 3;
const SERIES: u8 = 4;
const REST: u8 = 5;

impl Order {
    /// Of a command, a page or something of the inventory. `one_word`: only
    /// one is typed.
    pub(super) fn entry(entry: &Entry, fit: Fit, used: f64, one_word: bool) -> Self {
        let own = matches!(&entry.run, Run::Act(act) if !matches!(act, super::Action::Preferences(..)));
        let rank = if entry.acts() {
            Rank::Acts
        } else if entry.is_main() {
            Rank::Main
        } else {
            Rank::Other
        };
        let last = entry.leaves() && fit.tier != Tier::Equals || entry.hides();
        let kind = if own { Kind::Own } else { Kind::Plain };
        Self {
            tab: entry.kind(),
            ..Self::new(last, kind, fit, used, rank, entry.text.len(), one_word)
        }
    }

    /// Of an item of the inventory.
    pub(super) fn item(len: usize, fit: Fit, used: f64, one_word: bool) -> Self {
        Self {
            tab: super::kinds::Kind::Inventory,
            ..Self::new(false, Kind::Item, fit, used, Rank::Other, len, one_word)
        }
    }

    /// Something typed is in its name, and not only in where it lives or in
    /// what is said of it.
    pub(super) fn is_named(&self) -> bool {
        self.fit.tier <= Tier::Inside
    }

    /// Only its help, its choices or its keys have what is typed.
    pub(super) fn is_described(&self) -> bool {
        self.fit.tier == Tier::More
    }

    /// Of a row of Preferences.
    pub(super) fn setting(row: &SettingRow, len: usize, fit: Fit, used: f64, one_word: bool) -> Self {
        let kind = if row.series { Kind::Series } else { Kind::Plain };
        Self::new(false, kind, fit, used, Rank::Other, len, one_word)
    }

    fn new(last: bool, kind: Kind, fit: Fit, used: f64, rank: Rank, len: usize, one_word: bool) -> Self {
        let group = match (fit.tier, kind) {
            // ("sit" is a button of the controller, and what "Sit on
            // ground" is looked for with)
            (Tier::Equals, Kind::Series) if one_word => SERIES,
            (Tier::Equals, Kind::Item) if one_word => OWN,
            (Tier::Equals, _) => NAMED,
            (Tier::OtherEquals, _) => OTHERWISE,
            (Tier::Starts | Tier::Words, Kind::Plain) => STARTS,
            (Tier::Starts | Tier::Words, Kind::Own | Kind::Item) => OWN,
            (Tier::Starts | Tier::Words, Kind::Series) => SERIES,
            _ => REST,
        };
        Self {
            last,
            group,
            fit,
            used,
            rank,
            tab: super::kinds::Kind::Settings,
            len,
        }
    }

    /// The menus' own order decides between equal ones: the sort is stable.
    pub(super) fn cmp(&self, other: &Self) -> Ordering {
        let used = other.used.total_cmp(&self.used);
        // what is used often comes first of all rows with the words at the
        // start of one of theirs; of the others, of those that fit as well
        let by_use_first = if self.group < REST { used } else { Ordering::Equal };
        let by_rank = if self.group < REST {
            self.rank.cmp(&other.rank)
        } else {
            Ordering::Equal
        };
        (self.last, self.group)
            .cmp(&(other.last, other.group))
            .then(by_use_first)
            .then(self.fit.cmp(&other.fit))
            .then(used)
            .then(by_rank)
            .then(self.tab.cmp(&other.tab))
            .then(self.len.cmp(&other.len))
    }
}

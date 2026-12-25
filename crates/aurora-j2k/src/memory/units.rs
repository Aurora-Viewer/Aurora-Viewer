//! A set of units of a land, a bit each.

use std::ops::Range;

pub struct Units(Vec<u64>);

impl Units {
    pub fn none(count: usize) -> Units {
        Units(vec![0; count.div_ceil(64)])
    }

    /// The words where these units are, and which bits they are in each.
    fn words(units: Range<usize>) -> impl DoubleEndedIterator<Item = (usize, u64)> {
        let words = if units.is_empty() {
            0..0
        } else {
            units.start / 64..units.end.div_ceil(64)
        };
        words.map(move |word| {
            let from = !0 << units.start.saturating_sub(64 * word);
            let to = !0 >> (64 * word + 64).saturating_sub(units.end);
            (word, from & to)
        })
    }

    pub fn set(&mut self, units: Range<usize>, are_in: bool) {
        for (word, bits) in Units::words(units) {
            if are_in { self.0[word] |= bits } else { self.0[word] &= !bits }
        }
    }

    pub fn count(&self, units: Range<usize>) -> usize {
        Units::words(units)
            .map(|(word, bits)| (self.0[word] & bits).count_ones() as usize)
            .sum()
    }

    /// Those of these units that are in the set, or that are not: by words, as far as there are some.
    fn like(&self, units: Range<usize>, are_in: bool) -> impl DoubleEndedIterator<Item = (usize, u64)> {
        let flip = if are_in { 0 } else { !0 };
        let like = move |(word, bits): (usize, u64)| (word, bits & (self.0[word] ^ flip));
        Units::words(units).map(like).filter(|&(_, bits)| bits != 0)
    }

    /// The first one of these that is in the set, or that is not.
    pub fn first(&self, units: Range<usize>, is_in: bool) -> Option<usize> {
        let (word, bits) = self.like(units, is_in).next()?;
        Some(64 * word + bits.trailing_zeros() as usize)
    }

    pub fn last(&self, units: Range<usize>, is_in: bool) -> Option<usize> {
        let (word, bits) = self.like(units, is_in).next_back()?;
        Some(64 * word + 63 - bits.leading_zeros() as usize)
    }

    /// The first run among these of units that are all in the set, or all out of it.
    pub fn first_run(&self, units: Range<usize>, are_in: bool) -> Option<Range<usize>> {
        let start = self.first(units.clone(), are_in)?;
        Some(start..self.first(start..units.end, !are_in).unwrap_or(units.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::witness::blocks::Dice;

    #[test]
    fn what_a_set_says_by_words_is_what_its_units_say() {
        let mut dice = Dice::new(5);
        let (mut set, mut plain) = (Units::none(300), vec![false; 300]);
        for _ in 0..2000 {
            let start = dice.below(301);
            let units = start..start + dice.below(301 - start);
            // (short ones, or all of them are soon alike)
            let short = start..units.end.min(start + dice.below(70));
            let are_in = dice.one_in(2);
            set.set(short.clone(), are_in);
            plain[short].fill(are_in);
            let like = |unit: &usize| plain[*unit] == are_in;
            assert_eq!(set.count(units.clone()), units.clone().filter(|&unit| plain[unit]).count());
            assert_eq!(set.first(units.clone(), are_in), units.clone().find(like));
            assert_eq!(set.last(units.clone(), are_in), units.clone().rfind(like));
            let run = units.clone().find(like).map(|first| {
                let end = (first..units.end).find(|unit| !like(unit)).unwrap_or(units.end);
                first..end
            });
            assert_eq!(set.first_run(units, are_in), run);
        }
    }
}

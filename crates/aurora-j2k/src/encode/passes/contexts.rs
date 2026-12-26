//! The contexts of the standard (tables D.1 to D.3), for all the samples of a stripe at once: each bit of a context is a set.

use super::sets::{Machine, Set};

/// The neighbours of every sample: a set for each side, in which a sample is if its neighbour there is significant.
pub struct Neighbours<S> {
    north: S,
    south: S,
    west: S,
    east: S,
    north_west: S,
    north_east: S,
    south_west: S,
    south_east: S,
}

impl<S: Set> Neighbours<S> {
    #[inline(always)]
    pub fn none<M: Machine<Set = S>>(machine: M) -> Self {
        let none = machine.none();
        Neighbours {
            north: none,
            south: none,
            west: none,
            east: none,
            north_west: none,
            north_east: none,
            south_west: none,
            south_east: none,
        }
    }

    /// As each sample sees them when the scan comes to it. A neighbour that comes earlier in the scan counts as the pass has left it, and
    /// so does all of the stripe `above`; one that comes later counts as it was, and so does all of the one `below`.
    #[inline(always)]
    pub fn of(before: S, after: S, above: S, below: S) -> Self {
        let (north_after, north_before) = (after.down(above), before.down(above));
        let (south_after, south_before) = (after.up(below), before.up(below));
        Neighbours {
            north: north_after,
            south: south_before,
            west: after.further::<1>(),
            east: before.back::<1>(),
            north_west: north_after.further::<1>(),
            north_east: north_before.back::<1>(),
            south_west: south_after.further::<1>(),
            south_east: south_before.back::<1>(),
        }
    }

    /// The same, but for the samples `of`, whose neighbours are `others`: these have all that there is here.
    #[inline(always)]
    pub fn or_for(self, of: S, others: Self) -> Self {
        Neighbours {
            north: self.north | others.north & of,
            south: self.south | others.south & of,
            west: self.west | others.west & of,
            east: self.east | others.east & of,
            north_west: self.north_west | others.north_west & of,
            north_east: self.north_east | others.north_east & of,
            south_west: self.south_west | others.south_west & of,
            south_east: self.south_east | others.south_east & of,
        }
    }

    /// Which samples have a significant neighbour once the significance propagation pass is over, these being the neighbours that its own
    /// samples have: `after` and `below` are significant then.
    #[inline(always)]
    pub fn some_once_over(&self, after: S, below: S) -> S {
        let ends = self.north | after.up(below);
        let column = after | ends;
        ends | column.further::<1>() | column.back::<1>()
    }

    /// Table D.1: the context of a sample that may become significant, 0 to 8, its lowest bit first. `BAND`: 1 for HL, 3 for HH, 0 for LL
    /// and LH, which have the same ones.
    #[inline(always)]
    pub fn zero_coding<const BAND: u8>(&self) -> [S; 4] {
        // at the corners: an odd number of them, and two or more
        let (above, below) = (self.north_west ^ self.north_east, self.south_west ^ self.south_east);
        let (both_above, both_below) = (self.north_west & self.north_east, self.south_west & self.south_east);
        let odd = above ^ below;
        let two = both_above | both_below | above & below;
        if BAND == 3 {
            // The corners weigh first: 0, 1, 2, and 3 or more of them start at 0, 3, 6 and 8. To these is added how many there are on the
            // sides, up to 2, 2, 1 and 0.
            let (across, down) = (self.west | self.east, self.north | self.south);
            let side = across | down;
            let sides = across & down | self.west & self.east | self.north & self.south;
            let three = two & odd | both_above & both_below;
            let (just_two, just_one, none) = (two & !three, odd & !two, !(two | odd));
            let one_side = side & !sides;
            return [
                just_two & side | just_one & !one_side | one_side & none,
                just_two | just_one & !side | sides & none,
                just_two | just_one & side,
                three,
            ];
        }
        // the sides where the band is smooth weigh first
        let (first, other) = ((self.west, self.east), (self.north, self.south));
        let (first, other) = if BAND == 1 { (other, first) } else { (first, other) };
        let (one_first, two_first) = (first.0 ^ first.1, first.0 & first.1);
        let (one_other, two_other) = (other.0 ^ other.1, other.0 & other.1);
        let some_other = one_other | two_other;
        let corner = odd | two;
        // 8 with two of them; 7, 6 and 5 with one; 4 and 3 with the other sides alone; 2, 1 and 0 with the corners alone
        let some_first = one_first | two_first;
        let some_side = some_first | some_other;
        [
            one_first & some_other | one_first & !corner | one_other & !some_first | odd & !(two | some_side),
            one_first & (some_other | corner) | one_other & !some_first | two & !some_side,
            one_first | two_other & !some_first,
            two_first,
        ]
    }

    /// Tables D.2 and D.3: the context of the sign of a sample, 0 to 4, its lowest bit first; and the decision that tells the sign, which
    /// is the other one where the neighbours say so. The stripe starts with row `y` of `negative`, the samples below zero.
    #[inline(always)]
    pub fn sign_coding<M: Machine<Set = S>>(&self, machine: M, negative: &[u64], y: usize) -> [S; 4] {
        let own = machine.load(negative, y);
        let (above, below) = (machine.load(negative, y - 1), machine.load(negative, y + 1));
        let (west, east) = (own.further::<1>(), own.back::<1>());
        // on each axis: a significant neighbour above zero, and one below; together they say nothing
        let (across_up, across_down) = (self.west & !west | self.east & !east, self.west & west | self.east & east);
        let (down_up, down_down) = (self.north & !above | self.south & !below, self.north & above | self.south & below);
        let (across, down) = (across_up ^ across_down, down_up ^ down_down);
        let (across_minus, down_minus) = (across_down & !across_up, down_down & !down_up);
        let same = across & down & !(across_minus ^ down_minus);
        [across ^ down, across & !same, same, own ^ (across_minus | down_minus & !across)]
    }
}

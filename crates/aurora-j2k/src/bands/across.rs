//! The pass across: from the coefficients of a tile to its rows of samples, sixteen of them for eight low coefficients and eight high ones.
//!
//! The steps are those of `lifting`; what comes before a sample is in the lane to its left. They are made in two stages: sample after
//! sample they are long chains, that fill the window of instructions that a processor looks ahead at. So `L1` goes through memory, and what
//! comes after it is another loop: a quarter less time (December 2026).

use super::lifting::{STATE, Scale, Seen, Steps, Watch, lag};
use super::vectors::{Choice, Vector};
use crate::block::SIDE;

/// Rows of a band in a tile: the loops take the 8 x 8 cells of the blocks whole.
pub const ROWS: usize = 8;
/// Groups of eight columns of a band in a tile: those of a block, and one that the right border may add.
pub const GROUPS: usize = SIDE / 8 + 1;
/// Columns that wait for the next tile: a whole vector, more than the lag of a wavelet.
pub const SHIFT: usize = 16;
/// Samples of a tile in a row of the buffers: those that waited, those of its block, and those that the right border adds.
pub const ROW: usize = SHIFT + 16 * GROUPS;

#[repr(align(64))]
pub struct Aligned<T>(pub T);

/// Eight rows of an empty block; an empty state.
pub static NOTHING: Aligned<[i16; ROWS * SIDE]> = Aligned([0; ROWS * SIDE]);

/// The columns that the bands of a level do not have, past the right border: the mirror gives two for each band.
#[derive(Clone, Copy, Debug, Default)]
pub struct RightBorder {
    /// The first group of the last tile that is not whole in both bands.
    pub from: usize,
    /// Where the low coefficients of this group and of the next one come from, then the high ones.
    pub choices: [[Choice; 2]; 2],
    /// Whether they need the columns before the tile: low ones, high ones.
    pub reaches_back: [bool; 2],
}

impl RightBorder {
    /// `count`: columns of the low band and of the high one from the first one of the last tile on, never fewer low ones. `mirror`: the two
    /// columns that come after the last low one, then after the last high one, counted from there too.
    pub fn new(count: [usize; 2], mirror: [[isize; 2]; 2]) -> RightBorder {
        let from = count[1] / 8;
        let choices = [0, 1].map(|band| [from, from + 1].map(|group| choice(group, count[band], mirror[band])));
        let reaches_back = mirror.map(|columns| columns.iter().any(|&column| column < 0));
        RightBorder {
            from,
            choices,
            reaches_back,
        }
    }
}

/// Where the eight columns of a group come from: this group, or the one before it.
fn choice(group: usize, count: usize, mirror: [isize; 2]) -> Choice {
    let mut choice = [[128; 16]; 2];
    for lane in 0..8 {
        let column = 8 * group + lane;
        let column = match column.checked_sub(count) {
            None => column as isize,
            Some(past @ 0..2) => mirror[past],
            Some(_) => continue,
        };
        // the mirror is at most three columns before the end
        let place = (column + 8 - 8 * group as isize) as usize;
        let (side, place) = (place / 8, place as u8 % 8);
        choice[side][2 * lane] = 2 * place;
        choice[side][2 * lane + 1] = 2 * place + 1;
    }
    choice
}

/// What the borders of the picture do to the tiles at one place of a row: it is the same for all the rows of a level.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sides {
    /// The first tile: the mirror of the left border stands on its first low sample.
    pub is_first: bool,
    /// Groups of sixteen columns that it makes.
    pub groups: usize,
    /// For the last tile.
    pub border: Option<RightBorder>,
}

/// The pass across for some rows of a tile, by pairs: rows of its low bands, or of its high ones.
pub struct Across<Number> {
    /// The low coefficients, then the high ones: the first row of the tile, from its first column on.
    pub at: [*const i16; 2],
    /// In a block, which groups of eight columns hold something: a bit each. The others are zeros, whatever is in the cell.
    pub maps: [u64; 2],
    /// The eight columns before the tile, for the mirror past the right border.
    pub before: [*const i16; 2],
    /// How far a low row is from the next one, when they come from a ring. In a block it is [`SIDE`].
    pub ring_stride: usize,
    pub scales: [Scale; 2],
    pub pairs: usize,
    pub sides: *const Sides,
    /// [`STATE`] vectors for each pair of rows: those that the tile to the left leaves, and those that this one does.
    pub from: *const Number,
    pub to: *mut Number,
    /// Room for two vectors a group and a pair.
    pub between: *mut Number,
    /// The last [`SHIFT`] columns of the tile to the left, row after row. They go in front of the rows that come out.
    pub columns: *const Number,
    /// Where these start, [`ROW`] numbers apart. The first samples of a tile belong to the columns before it, by the lag of the wavelet.
    pub rows: *mut Number,
}

/// See [`Across`]. `HIGH` false: the high coefficients are all zeros, and are not read. `RING`: the low ones are samples of the level
/// above, that take their `part` on top of what they are. `LARGEST`: it gives the largest sample that came out; `CHECK`, never without
/// that: its sums stop at the ends of 16 bits, and it gives the largest of them too.
///
/// # Safety
/// The processor has what `V` is named after. The pointers of `work` are valid for all it says: its `sides`; `2 * pairs` rows of 8
/// coefficients for each group in a map, or for all of them with `RING`, and for the group before with a `border`; as many rows of `ROW`
/// samples in `rows`, and of `SHIFT` in `columns`; and `16 * STATE` numbers a pair in `from` and in `to`.
#[inline(always)]
pub unsafe fn across<V: Vector, const LOSSLESS: bool, const HIGH: bool, const RING: bool, const CHECK: bool, const LARGEST: bool>(
    work: &Across<V::Number>,
) -> Seen {
    // SAFETY: the caller's word.
    unsafe {
        let mut watch = Watch::<V>::new();
        if HIGH {
            first_stage::<V, LOSSLESS, RING, CHECK>(work, &mut watch);
            second_stage::<V, LOSSLESS, CHECK, LARGEST>(work, &mut watch);
        } else {
            only_stage::<V, LOSSLESS, RING, CHECK, LARGEST>(work, &mut watch);
        }
        watch.seen::<CHECK, LARGEST>()
    }
}

/// Where the groups of eight columns of a band are, and how their coefficients become units. `RING`: they are rows of a ring.
struct Band<V, const RING: bool> {
    /// That before the tile, then those of the tile. In one table, so that the loop over them has nothing to ask: with a test for the first
    /// one it had 24 to 28 instructions, and not 21. The ninth of the tile is past its block, and takes all that it has from the eighth.
    places: [*const i16; GROUPS + 1],
    /// The first group of the ring, and how far its rows are.
    at: *const i16,
    stride: usize,
    whole: V,
    part: V,
}

impl<V: Vector, const RING: bool> Band<V, RING> {
    /// # Safety
    /// As for [`across`].
    #[inline(always)]
    unsafe fn new(work: &Across<V::Number>, band: usize) -> Self {
        // SAFETY: the caller's word.
        unsafe {
            let nothing = NOTHING.0.as_ptr();
            let mut places = [nothing; GROUPS + 1];
            let (at, scale) = (work.at[band], work.scales[band]);
            if !RING {
                let [before, eight @ .., _] = &mut places;
                *before = work.before[band];
                V::aim(at, work.maps[band], nothing, eight);
            }
            Band {
                places,
                at,
                stride: if RING { work.ring_stride } else { SIDE },
                whole: V::splat(scale.whole),
                part: V::splat(scale.part),
            }
        }
    }

    /// The two rows of pair `pair` in the group at `place` of the table: 0 is the one before the tile.
    ///
    /// # Safety
    /// `place` is in the table; eight rows are valid there, and `pair` is one of their pairs.
    #[inline(always)]
    unsafe fn rows(&self, place: usize, pair: usize) -> [*const i16; 2] {
        let group = if RING {
            self.at.wrapping_add(8 * place).wrapping_sub(8)
        } else {
            // SAFETY: the caller's word.
            unsafe { *self.places.get_unchecked(place) }
        };
        let row = group.wrapping_add(2 * pair * self.stride);
        [row, row.wrapping_add(self.stride)]
    }

    /// The units of a pair of rows in group `group` of the tile. `choice`: for a group that is not whole.
    ///
    /// # Safety
    /// As for [`Band::rows`].
    #[inline(always)]
    unsafe fn units(&self, group: usize, pair: usize, choice: Option<&Choice>) -> V {
        // SAFETY: the caller's word.
        unsafe {
            let own = self.rows(group + 1, pair);
            let units = match choice {
                None => V::load_rows(own[0], own[1]),
                Some(choice) => V::load_chosen(self.rows(group, pair), own, choice),
            };
            if RING {
                units.add(units.times(self.part))
            } else {
                units.scaled(self.whole, self.part)
            }
        }
    }
}

/// From the coefficients to `L1` and the high sample before it, both in `between`.
///
/// # Safety
/// As for [`across`].
#[inline(always)]
unsafe fn first_stage<V: Vector, const LOSSLESS: bool, const RING: bool, const CHECK: bool>(
    work: &Across<V::Number>,
    watch: &mut Watch<V>,
) {
    // SAFETY: the caller's word.
    unsafe {
        let steps = Steps::<V>::new(LOSSLESS);
        // (copies, that the loops need not read again after each store)
        let (from, to, between) = (work.from, work.to, work.between);
        let (low, high) = (Band::<V, RING>::new(work, 0), Band::<V, false>::new(work, 1));
        let &Sides {
            is_first,
            groups,
            ref border,
        } = &*work.sides;
        let whole_groups = border.as_ref().map_or(groups, |border| border.from);

        for pair in 0..work.pairs {
            let mut high_before = V::load(from.add(16 * STATE * pair));
            let mut put = between.add(32 * GROUPS * pair);
            macro_rules! group {
                ($group:expr, $choices:expr) => {
                    let group: usize = $group;
                    let choices: Option<[&Choice; 2]> = $choices;
                    let low = low.units(group, pair, choices.map(|choices| choices[0]));
                    let high = high.units(group, pair, choices.map(|choices| choices[1]));
                    if group == 0 && is_first {
                        high_before = high.to_last::<2>();
                    }
                    let before = high.one_later(high_before);
                    let highs = before.plus::<CHECK>(high);
                    before.store(put);
                    steps.first::<CHECK>(low, highs).store(put.add(16));
                    if CHECK {
                        watch.sums = watch.sums.peak(highs);
                    }
                    (high_before, put) = (high, put.add(32));
                };
            }
            for group in 0..whole_groups {
                group!(group, None);
            }
            if let Some(border) = border {
                for group in whole_groups..groups {
                    group!(
                        group,
                        Some(border.choices.each_ref().map(|two| two.get_unchecked(group - whole_groups)))
                    );
                }
            }
            high_before.store(to.add(16 * STATE * pair));
        }
    }
}

/// What goes from a group of eight columns to the next one, once `L1` is made.
struct Chain<V> {
    lifted: V,
    u: V,
    partial: V,
}

/// # Safety
/// Of its functions: the processor has what `V` is named after, and the pointers are valid for a pair of rows, as in [`Across`].
impl<V: Vector> Chain<V> {
    /// Starts a pair of rows: with the state that the tile to the left has left, and with its last columns in front.
    #[inline(always)]
    unsafe fn start(work: &Across<V::Number>, pair: usize) -> (Self, *mut V::Number) {
        // SAFETY: the caller's word.
        unsafe {
            let from = work.from.add(16 * STATE * pair);
            let rows = work.rows.add(2 * pair * ROW);
            V::load(work.columns.add(2 * pair * SHIFT)).store(rows);
            V::load(work.columns.add((2 * pair + 1) * SHIFT)).store(rows.add(ROW));
            let chain = Chain {
                lifted: V::load(from.add(16)),
                u: V::load(from.add(32)),
                partial: V::load(from.add(48)),
            };
            (chain, rows)
        }
    }

    /// The samples of a group, sixteen columns of two rows, to `out` and to the row below. `lifted`: its `L1`; `high`: the high samples
    /// before them, zeros without `HIGH`.
    #[inline(always)]
    unsafe fn group<const LOSSLESS: bool, const HIGH: bool, const CHECK: bool, const LARGEST: bool>(
        &mut self,
        steps: &Steps<V>,
        watch: &mut Watch<V>,
        [high, lifted]: [V; 2],
        out: *mut V::Number,
    ) {
        // SAFETY: the caller's word.
        unsafe {
            let before = lifted.one_later(self.lifted);
            let sum = before.plus::<CHECK>(lifted);
            let (first, second);
            if LOSSLESS {
                let half = sum.halved();
                (first, second) = (before, if HIGH { high.plus::<CHECK>(half) } else { half });
            } else {
                let (u, part) = steps.second::<HIGH>(high, sum);
                let t = u.one_later(self.u).add(u);
                let last = t.times(steps.quarter_a);
                let partial = Steps::partial::<HIGH, CHECK>(high, part, last);
                first = partial.one_later(self.partial).plus::<CHECK>(last);
                second = before.add(t.times(steps.quarter));
                (self.u, self.partial) = (u, partial);
            }
            if CHECK {
                watch.sums = watch.sums.peak(sum);
            }
            if LARGEST {
                watch.out = watch.out.peak(first).peak(second);
            }
            let (left, right) = first.by_turns(second);
            left.store_rows(out, out.add(ROW));
            right.store_rows(out.add(8), out.add(8 + ROW));
            self.lifted = lifted;
        }
    }

    #[inline(always)]
    unsafe fn end<const CHECK: bool>(self, work: &Across<V::Number>, pair: usize, watch: &mut Watch<V>) {
        // SAFETY: the caller's word.
        unsafe {
            if CHECK {
                // (the samples of this tile tell of the others: these go into those of the next)
                watch.sums = watch.sums.peak(self.lifted).peak(self.partial);
            }
            let to = work.to.add(16 * STATE * pair);
            self.lifted.store(to.add(16));
            self.u.store(to.add(32));
            self.partial.store(to.add(48));
        }
    }
}

/// From what is in `between` to the samples.
///
/// # Safety
/// As for [`across`].
#[inline(always)]
unsafe fn second_stage<V: Vector, const LOSSLESS: bool, const CHECK: bool, const LARGEST: bool>(
    work: &Across<V::Number>,
    watch: &mut Watch<V>,
) {
    // SAFETY: the caller's word.
    unsafe {
        let steps = Steps::<V>::new(LOSSLESS);
        let Sides { is_first, groups, .. } = *work.sides;
        for pair in 0..work.pairs {
            let (mut chain, rows) = Chain::<V>::start(work, pair);
            let mut get = work.between.add(32 * GROUPS * pair);
            let mut out = rows.add(SHIFT - lag(LOSSLESS));
            if is_first {
                chain.lifted = V::load(get.add(16)).to_last::<4>();
            }
            for _ in 0..groups {
                chain.group::<LOSSLESS, true, CHECK, LARGEST>(&steps, watch, [V::load(get), V::load(get.add(16))], out);
                (get, out) = (get.add(32), out.add(16));
            }
            chain.end::<CHECK>(work, pair, watch);
        }
    }
}

/// Both stages at once, for rows without high coefficients: `L1` is there as soon as the low ones are, and nothing goes through memory.
///
/// # Safety
/// As for [`across`].
#[inline(always)]
unsafe fn only_stage<V: Vector, const LOSSLESS: bool, const RING: bool, const CHECK: bool, const LARGEST: bool>(
    work: &Across<V::Number>,
    watch: &mut Watch<V>,
) {
    // SAFETY: the caller's word.
    unsafe {
        let steps = Steps::<V>::new(LOSSLESS);
        let zero = V::splat(0);
        let low = Band::<V, RING>::new(work, 0);
        let &Sides {
            is_first,
            groups,
            ref border,
        } = &*work.sides;
        let whole_groups = border.as_ref().map_or(groups, |border| border.from);
        for pair in 0..work.pairs {
            let (mut chain, rows) = Chain::<V>::start(work, pair);
            let mut out = rows.add(SHIFT - lag(LOSSLESS));
            // `$high`: what the tile to the left has left may still not be zero
            macro_rules! group {
                ($group:expr, $choice:expr, $high:literal) => {
                    let group: usize = $group;
                    let mut lifted = low.units(group, pair, $choice);
                    let mut high = zero;
                    if $high {
                        if is_first {
                            chain.lifted = lifted.to_last::<4>();
                        } else {
                            high = zero.one_later(V::load(work.from.add(16 * STATE * pair)));
                            lifted = steps.first::<CHECK>(lifted, high);
                        }
                    }
                    chain.group::<LOSSLESS, { $high }, CHECK, LARGEST>(&steps, watch, [high, lifted], out);
                    out = out.add(16);
                };
            }
            let first_choice = if whole_groups == 0 {
                border.as_ref().map(|border| &border.choices[0][0])
            } else {
                None
            };
            group!(0, first_choice, true);
            for group in 1..whole_groups {
                group!(group, None, false);
            }
            if let Some(border) = border {
                for group in whole_groups.max(1)..groups {
                    group!(group, Some(border.choices[0].get_unchecked(group - whole_groups)), false);
                }
            }
            chain.end::<CHECK>(work, pair, watch);
            zero.store(work.to.add(16 * STATE * pair));
        }
    }
}

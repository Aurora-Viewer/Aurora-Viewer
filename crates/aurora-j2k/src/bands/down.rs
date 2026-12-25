//! The pass down: from the rows that the pass across made to those of the picture of the level, sixteen columns at a time.
//!
//! The steps are those of `lifting`, a vector after the other down the columns, in two stages for the same reason as across.

use super::across::{ROW, ROWS};
use super::lifting::{STATE, Seen, Steps, Watch};
use super::vectors::Vector;

/// The most rows that a tile gives: two for each row of its bands, and those that waited for the bottom of the picture.
pub const ROWS_OUT: usize = 2 * ROWS + 4;

/// The pass down for some columns of a tile.
pub struct Down<Number> {
    /// Its low rows and its high ones, [`ROW`] numbers apart.
    pub low: *const Number,
    pub high: *const Number,
    /// How many of each, 1 to [`ROWS`].
    pub rows: usize,
    /// Columns, by sixteen.
    pub groups: usize,
    /// The first rows of the level: the mirror of the top stands on the first low one.
    pub is_first: bool,
    /// `Some` for the last rows of the level, with whether its last row is a high one: the rows that waited come out too.
    pub end: Option<bool>,
    /// [`STATE`] vectors for each sixteen columns: those that the rows above leave, `from_step` numbers apart (0: the same one for all),
    /// and those that these rows do.
    pub from: *const Number,
    pub from_step: usize,
    pub to: *mut Number,
    /// Where the sixteen columns that come after go, low rows then high ones, for the tile to the right; null: nowhere.
    pub kept: [*mut Number; 2],
    /// Room for a vector a row.
    pub between: *mut Number,
    /// Where each row goes, from column `column` on: [`ROWS_OUT`] of them. Past the last row of the picture there may be rows to throw
    /// away.
    pub out: *const *mut i16,
    pub column: usize,
}

/// See [`Down`]. `HIGH` false: the high rows are all zeros, and are not read. `LARGEST`: it gives the largest sample that came out;
/// `CHECK`, never without that: its sums stop at the ends of 16 bits, and it gives the largest of them too.
///
/// # Safety
/// The processor has what `V` is named after. The pointers of `work` are valid for all it says.
#[inline(always)]
pub unsafe fn down<V: Vector, const LOSSLESS: bool, const HIGH: bool, const CHECK: bool, const LARGEST: bool>(
    work: &Down<V::Number>,
) -> Seen {
    // SAFETY: the caller's word.
    unsafe {
        let mut watch = Watch::<V>::new();
        let steps = Steps::<V>::new(LOSSLESS);
        // most tiles are neither at the top nor at the bottom, and need nothing of what is done there
        if !work.is_first && work.end.is_none() {
            for group in 0..work.groups {
                if HIGH {
                    sixteen_columns::<V, LOSSLESS, true, CHECK, LARGEST, false>(work, &steps, group, &mut watch);
                } else {
                    sixteen_quiet_columns::<V, LOSSLESS, CHECK, LARGEST>(work, &steps, group, &mut watch);
                }
            }
        } else {
            for group in 0..work.groups {
                sixteen_columns::<V, LOSSLESS, HIGH, CHECK, LARGEST, true>(work, &steps, group, &mut watch);
            }
        }
        // (not before: the last rows across are then still on their way to the cache, and reading them waits for them)
        if !work.kept[0].is_null() {
            for row in 0..work.rows {
                let after = ROW * row + 16 * work.groups;
                V::load(work.low.add(after)).store(work.kept[0].add(16 * row));
                if HIGH {
                    V::load(work.high.add(after)).store(work.kept[1].add(16 * row));
                }
            }
        }
        watch.seen::<CHECK, LARGEST>()
    }
}

/// `EDGE`: these rows are at the top or at the bottom of the picture.
///
/// # Safety
/// As for [`down`].
#[inline(always)]
unsafe fn sixteen_columns<V: Vector, const LOSSLESS: bool, const HIGH: bool, const CHECK: bool, const LARGEST: bool, const EDGE: bool>(
    work: &Down<V::Number>,
    steps: &Steps<V>,
    group: usize,
    watch: &mut Watch<V>,
) {
    // SAFETY: the caller's word.
    unsafe {
        let zero = V::splat(0);
        let rows = work.rows;
        let (from, to) = (work.from.add(work.from_step * STATE * group), work.to.add(16 * STATE * group));
        let (low, high) = (work.low.add(16 * group), work.high.wrapping_add(16 * group));
        let (is_first, end) = if EDGE { (work.is_first, work.end) } else { (false, None) };

        // first stage: `L1` goes to `between`
        let mut high_before = match (is_first, HIGH) {
            (false, _) => V::load(from),
            (true, true) => V::load(high),
            (true, false) => zero,
        };
        let first_high = high_before;
        for row in 0..rows {
            let low = V::load(low.add(row * ROW));
            // when the last row is a low one, the mirror gives the high one before it once more
            let is_mirrored = EDGE && row + 1 == rows && end == Some(false);
            let now = if is_mirrored {
                high_before
            } else if HIGH {
                V::load(high.add(row * ROW))
            } else {
                zero
            };
            // (without high rows, what the rows above left may still not be zero)
            let lifted = if HIGH || row == 0 || is_mirrored {
                let highs = high_before.plus::<CHECK>(now);
                if CHECK {
                    watch.sums = watch.sums.peak(highs);
                }
                steps.first::<CHECK>(low, highs)
            } else {
                low
            };
            lifted.store(work.between.add(16 * row));
            high_before = now;
        }
        high_before.store(to);

        // second stage
        let mut lifted_before = V::load(from.add(work.from_step));
        let mut u_before = V::load(from.add(2 * work.from_step));
        let mut partial_before = V::load(from.add(3 * work.from_step));
        let mut put = work.out;
        // (kept aside: added up in the loop, it was two instructions more for each pair of rows)
        let column = work.column + 16 * group;
        macro_rules! send {
            ($first:expr, $second:expr) => {
                let (first, second) = ($first, $second);
                first.store_samples((*put).add(column));
                second.store_samples((*put.add(1)).add(column));
                if LARGEST {
                    watch.out = watch.out.peak(first).peak(second);
                }
                put = put.add(2);
            };
        }
        // pair `$row` of a low row and a high one; `$high`: the high row before them may hold something
        macro_rules! pair {
            ($row:expr, $high:literal, $before:expr) => {
                let lifted = V::load(work.between.add(16 * $row));
                let sum = lifted_before.plus::<CHECK>(lifted);
                if CHECK {
                    watch.sums = watch.sums.peak(sum);
                }
                if LOSSLESS {
                    let high = if $high {
                        $before.plus::<CHECK>(sum.halved())
                    } else {
                        sum.halved()
                    };
                    send!(lifted_before, high);
                } else {
                    let (u, part) = steps.second::<$high>($before, sum);
                    if EDGE && is_first && $row == 1 {
                        u_before = u;
                    }
                    let t = u_before.add(u);
                    let last = t.times(steps.quarter_a);
                    send!(partial_before.plus::<CHECK>(last), lifted_before.add(t.times(steps.quarter)));
                    (u_before, partial_before) = (u, Steps::partial::<$high, CHECK>($before, part, last));
                }
                lifted_before = lifted;
            };
        }
        pair!(0, true, first_high);
        for row in 1..rows {
            if HIGH {
                pair!(row, true, V::load(high.add((row - 1) * ROW)));
            } else {
                pair!(row, false, zero);
            }
        }
        if let (true, Some(ends_high)) = (EDGE, end) {
            // past the end, the mirror gives the last `L1` once more if the last row is a high one, else the last `u`
            if LOSSLESS {
                send!(lifted_before, high_before.plus::<CHECK>(lifted_before));
            } else {
                let sum = lifted_before.plus::<CHECK>(lifted_before);
                if CHECK {
                    watch.sums = watch.sums.peak(sum);
                }
                let (mut u, part) = steps.second::<true>(high_before, sum);
                if !ends_high {
                    u = u_before;
                }
                let t = (if is_first && rows == 1 { u } else { u_before }).add(u);
                let last = t.times(steps.quarter_a);
                send!(partial_before.plus::<CHECK>(last), lifted_before.add(t.times(steps.quarter)));
                // the last `t` is on both sides of the last high row
                send!(Steps::partial::<true, CHECK>(high_before, part, last.add(last)), zero);
            }
        }
        let _ = put;
        if CHECK {
            // (the rows of this tile tell of the others: these go into those of the next)
            watch.sums = watch.sums.peak(lifted_before).peak(partial_before);
        }
        lifted_before.store(to.add(16));
        u_before.store(to.add(32));
        partial_before.store(to.add(48));
    }
}

/// The same without high rows, away from the top and from the bottom of the picture: past the first row, `L1` is the low row itself. So one
/// loop does it all, and nothing goes through memory.
///
/// # Safety
/// As for [`down`].
#[inline(always)]
unsafe fn sixteen_quiet_columns<V: Vector, const LOSSLESS: bool, const CHECK: bool, const LARGEST: bool>(
    work: &Down<V::Number>,
    steps: &Steps<V>,
    group: usize,
    watch: &mut Watch<V>,
) {
    // SAFETY: the caller's word.
    unsafe {
        let zero = V::splat(0);
        let (from, to) = (work.from.add(work.from_step * STATE * group), work.to.add(16 * STATE * group));
        let mut low = work.low.add(16 * group);
        let mut put = work.out;
        let column = work.column + 16 * group;
        // the last high row above, that may not be zero
        let high = V::load(from);
        let mut lifted_before = V::load(from.add(work.from_step));
        let mut u_before = V::load(from.add(2 * work.from_step));
        let mut partial_before = V::load(from.add(3 * work.from_step));
        macro_rules! pair {
            ($lifted:expr, $high:literal, $before:expr) => {
                let lifted = $lifted;
                let sum = lifted_before.plus::<CHECK>(lifted);
                if CHECK {
                    watch.sums = watch.sums.peak(sum);
                }
                let (first, second);
                if LOSSLESS {
                    let half = sum.halved();
                    (first, second) = (lifted_before, if $high { $before.plus::<CHECK>(half) } else { half });
                } else {
                    let (u, part) = steps.second::<$high>($before, sum);
                    let t = u_before.add(u);
                    let last = t.times(steps.quarter_a);
                    (first, second) = (partial_before.plus::<CHECK>(last), lifted_before.add(t.times(steps.quarter)));
                    (u_before, partial_before) = (u, Steps::partial::<$high, CHECK>($before, part, last));
                }
                first.store_samples((*put).add(column));
                second.store_samples((*put.add(1)).add(column));
                if LARGEST {
                    watch.out = watch.out.peak(first).peak(second);
                }
                lifted_before = lifted;
                (low, put) = (low.wrapping_add(ROW), put.add(2));
            };
        }
        pair!(steps.first::<CHECK>(V::load(low), high), true, high);
        for _ in 1..work.rows {
            pair!(V::load(low), false, zero);
        }
        if CHECK {
            watch.sums = watch.sums.peak(lifted_before).peak(partial_before);
        }
        zero.store(to);
        lifted_before.store(to.add(16));
        u_before.store(to.add(32));
        partial_before.store(to.add(48));
    }
}

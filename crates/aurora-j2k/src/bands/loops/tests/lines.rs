//! Lines of samples: what the steps make of them in numbers that never end, and every loop of the wavelets on them.

use crate::bands::across::{NOTHING, ROW, ROWS, SHIFT, Sides};
use crate::bands::down::ROWS_OUT;
use crate::bands::lifting::{STATE, lag};
use crate::bands::loops::*;
use crate::block::{Cell, SIDE};
use crate::witness::blocks::Dice;

/// Pairs of samples that come before those of the tile, for its first state.
pub const BEFORE: usize = 8;

/// `value * factor / 32768`, to the nearest.
fn times(value: i64, factor: i64) -> i64 {
    (value * factor + 0x4000) >> 15
}

/// Low and high samples by turns: those before the tile, then its own.
#[derive(Clone, Debug)]
pub struct Line {
    pub low: Vec<i64>,
    pub high: Vec<i64>,
}

/// What the steps make of a line for each pair of its samples, in numbers that never end.
#[derive(Clone, Copy, Debug, Default)]
pub struct Made {
    pub highs: i64,
    pub lifted: i64,
    pub lows: i64,
    pub u: i64,
    pub partial: i64,
    /// Both samples that come out: `H2` and `L2`, or `L1` and `H1` when lossless.
    pub out: [i64; 2],
}

impl Line {
    /// The line whose `L1` and `H` are these.
    pub fn of(lifted: &[i64], high: &[i64], lossless: bool) -> Line {
        let before = |at: usize| if at == 0 { 0 } else { high[at - 1] };
        let low = (0..high.len()).map(|at| lifted[at] + first_part(before(at) + high[at], lossless));
        Line {
            low: low.collect(),
            high: high.to_vec(),
        }
    }

    /// Whether the tile has high samples. (There may be some before it all the same.)
    pub fn has_high(&self) -> bool {
        self.high[BEFORE..].iter().any(|&high| high != 0)
    }

    pub fn undo(&self, lossless: bool) -> Vec<Made> {
        let (mut before, mut high_before) = (Made::default(), 0);
        let mut all = Vec::new();
        for (&low, &high) in self.low.iter().zip(&self.high) {
            let highs = high_before + high;
            let lifted = low - first_part(highs, lossless);
            let lows = before.lifted + lifted;
            let mut made = Made {
                highs,
                lifted,
                lows,
                ..Made::default()
            };
            if lossless {
                made.out = [before.lifted, high_before + (lows >> 1)];
            } else {
                made.u = times(high_before, 6944) + times(lows, -6131);
                let t = before.u + made.u;
                let last = times(t, 12994);
                made.partial = high_before + times(lows, 23043) + last;
                made.out = [before.partial + last, before.lifted + times(t, 8193)];
            }
            all.push(made);
            (before, high_before) = (made, high);
        }
        all
    }
}

/// What the first step takes away from a low sample.
fn first_part(highs: i64, lossless: bool) -> i64 {
    times(highs, if lossless { 8192 } else { 14533 })
}

/// A number that a loop is held to: which ones of a pair, and how far they may go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Highs,
    Lifted,
    Lows,
    Partial,
    Out,
}

pub const KINDS: [Kind; 5] = [Kind::Highs, Kind::Lifted, Kind::Lows, Kind::Partial, Kind::Out];

impl Kind {
    pub fn largest(self, tile: &[Made]) -> i64 {
        let of = |made: &Made| match self {
            Kind::Highs => made.highs.abs(),
            Kind::Lifted => made.lifted.abs(),
            Kind::Lows => made.lows.abs(),
            Kind::Partial => made.partial.abs(),
            Kind::Out => made.out[0].abs().max(made.out[1].abs()),
        };
        tile.iter().map(of).max().expect("a pair")
    }

    pub fn end(self) -> i64 {
        if self == Kind::Out { 32766 - 10370 } else { 32766 }
    }
}

/// Whether 16 bits do for these pairs.
pub fn fits(tile: &[Made]) -> bool {
    KINDS.iter().all(|kind| kind.largest(tile) <= kind.end())
}

/// What a loop gives for each line of a tile: the samples, by pairs, and the state after the last pair.
pub type Given = Vec<(Vec<[i64; 2]>, [i64; STATE])>;

/// Where a tile is, going down: at the top of the picture, at its bottom, with whether the last row is a high one; and its pairs of rows.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub is_first: bool,
    pub end: Option<bool>,
    pub rows: usize,
}

pub const INSIDE: Place = Place {
    is_first: false,
    end: None,
    rows: ROWS,
};

/// A loop of the pass down on sixteen lines, one a column.
pub fn go_down<Number>(down: DownLoop<Number>, lines: &[(Line, Vec<Made>)], place: Place) -> (Seen, Given)
where
    Number: Copy + Default + TryFrom<i64> + Into<i64>,
{
    let number = |value: i64| Number::try_from(value).ok().expect("a number that fits");
    let (zero, mut low, mut high) = (Number::default(), [[number(0); ROW]; ROWS], [[number(0); ROW]; ROWS]);
    let (mut states, mut between) = ([[zero; 16]; STATE], [zero; 16 * ROWS]);
    for (column, (line, made)) in lines.iter().enumerate() {
        for row in 0..place.rows {
            low[row][column] = number(line.low[BEFORE + row]);
            high[row][column] = number(line.high[BEFORE + row]);
        }
        for (state, value) in states.iter_mut().zip(state_after(line, made, BEFORE)) {
            state[column] = number(value);
        }
    }
    let mut out = [[0_i16; 16]; ROWS_OUT];
    let rows = out.each_mut().map(|row| row.as_mut_ptr());
    let work = Down {
        low: low.as_flattened().as_ptr(),
        high: high.as_flattened().as_ptr(),
        rows: place.rows,
        groups: 1,
        is_first: place.is_first,
        end: place.end,
        from: states.as_flattened().as_ptr(),
        from_step: 16,
        to: states.as_flattened_mut().as_mut_ptr(),
        kept: [std::ptr::null_mut(); 2],
        between: between.as_mut_ptr(),
        out: rows.as_ptr(),
        column: 0,
    };
    // SAFETY: the processor runs these loops, and every pointer has room for sixteen columns.
    let seen = unsafe { down(&work) };
    // (at the bottom, the rows that waited come too)
    let pairs = place.rows + if place.end.is_some() { 2 } else { 0 };
    let of_line = |column: usize| {
        let samples = (0..pairs).map(|row| [2 * row, 2 * row + 1].map(|row| out[row][column].into()));
        (samples.collect(), states.map(|state| state[column].into()))
    };
    (seen, (0..lines.len()).map(of_line).collect())
}

/// A loop of the pass across on eight lines, one a row, of two groups each.
pub fn go_across<Number>(across: AcrossLoop<Number>, lines: &[(Line, Vec<Made>)], lossless: bool) -> (Seen, Given)
where
    Number: Copy + Default + TryFrom<i64> + Into<i64>,
{
    let number = |value: i64| Number::try_from(value).ok().expect("a number that fits");
    let zero = Number::default();
    let scale = Scale { whole: 1, part: 32767 };
    // the coefficient that this scale makes `value` of
    let coefficient = |value: i64| {
        let mut near = (value - 1..=value + 1).filter(|&near| times(near, 32767) == value);
        near.next().expect("a coefficient") as i16
    };
    let mut cells = [Cell::default(), Cell::default()];
    let mut states = [[zero; 16 * STATE]; ROWS / 2];
    for (row, (line, made)) in lines.iter().enumerate() {
        for (cell, values) in cells.iter_mut().zip([&line.low, &line.high]) {
            for (column, &value) in values[BEFORE..].iter().enumerate() {
                cell.0[row * SIDE + column] = coefficient(value);
            }
        }
        // the last eight numbers of each kind, of which the last one counts
        for lane in 0..8 {
            for (part, value) in state_after(line, made, BEFORE - 7 + lane).into_iter().enumerate() {
                states[row / 2][16 * part + 8 * (row % 2) + lane] = number(value);
            }
        }
    }
    let (mut between, mut rows, columns) = ([zero; 1200], [[zero; ROW]; ROWS], [zero; ROWS * SHIFT]);
    let sides = Sides {
        is_first: false,
        groups: 2,
        border: None,
    };
    let work = Across {
        at: cells.each_ref().map(|cell| cell.0.as_ptr()),
        maps: [0b11; 2],
        before: [NOTHING.0.as_ptr(); 2],
        ring_stride: 0,
        scales: [scale; 2],
        pairs: ROWS / 2,
        sides: &sides,
        from: states.as_flattened().as_ptr(),
        to: states.as_flattened_mut().as_mut_ptr(),
        between: between.as_mut_ptr(),
        columns: columns.as_ptr(),
        rows: rows.as_flattened_mut().as_mut_ptr(),
    };
    // SAFETY: the processor runs these loops, and every pointer has room for two groups of eight rows.
    let seen = unsafe { across(&work) };
    let first = SHIFT - lag(lossless);
    let of_line = |row: usize| {
        let samples = rows[row][first..first + 32]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| two.map(Into::into));
        let state = std::array::from_fn(|part| states[row / 2][16 * part + 8 * (row % 2) + 7].into());
        (samples.collect(), state)
    };
    (seen, (0..lines.len()).map(of_line).collect())
}

/// What the pairs before pair `pair` leave to it.
fn state_after(line: &Line, made: &[Made], pair: usize) -> [i64; STATE] {
    let Made { lifted, u, partial, .. } = made[pair - 1];
    [line.high[pair - 1], lifted, u, partial]
}

/// Which way a line goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Across,
    Down,
}

impl Pass {
    pub fn pairs(self) -> usize {
        if self == Pass::Across { 16 } else { ROWS }
    }
}

/// As many lines as a loop takes, all of them quiet but this one, that has any place; and what the steps make of each.
pub fn among_quiet_ones(line: &Line, pass: Pass, lossless: bool, dice: &mut Dice) -> Vec<(Line, Vec<Made>)> {
    let count = if pass == Pass::Across { ROWS } else { 16 };
    let place = dice.below(count);
    let lines = (0..count).map(|n| {
        let mut any = |most: usize| -> Vec<i64> {
            let numbers = (0..line.high.len()).map(|_| dice.below(2 * most + 1) as i64);
            numbers.map(|number| number - most as i64).collect()
        };
        let line = if n == place {
            line.clone()
        } else {
            let mut other = Line {
                low: any(100),
                high: any(100),
            };
            if !line.has_high() {
                other.high[BEFORE..].fill(0);
            }
            other
        };
        let made = line.undo(lossless);
        (line, made)
    });
    lines.collect()
}

/// Whether a loop gave these lines. `is_short`: samples of 32 bits stop at the ends of 16 when they go to the picture.
pub fn is_right(given: &Given, lines: &[(Line, Vec<Made>)], is_short: bool) -> bool {
    given.iter().zip(lines).all(|((samples, state), (line, made))| {
        let of = |sample: i64| if is_short { sample.clamp(-32768, 32767) } else { sample };
        let right = made[BEFORE..].iter().map(|made| made.out.map(of));
        right.eq(samples.iter().copied()) && *state == state_after(line, made, made.len())
    })
}

pub fn largest_out(lines: &[(Line, Vec<Made>)]) -> Option<i64> {
    lines.iter().map(|(_, made)| Kind::Out.largest(&made[BEFORE..])).max()
}

/// The loops of every processor that this one is too, those that read the high samples; and, if this line has none, those that know it.
pub fn all_loops(line: &Line) -> impl Iterator<Item = (Processor, &'static Loops, bool)> {
    let ways = if line.has_high() { &[true][..] } else { &[true, false] };
    let mut here = vec![];
    Processor::each(|processor| here.push((processor, Loops::best())));
    here.into_iter()
        .flat_map(move |(processor, loops)| ways.iter().map(move |&reads_high| (processor, loops, reads_high)))
}

/// A line among quiet ones, by every loop of a pass: those that check say whether 16 bits do, and then they give the right numbers; those
/// of 32 bits always do. Gives whether 16 bits did. Down, the tile has as many rows as the line has pairs for it.
pub fn check(line: &Line, pass: Pass, lossless: bool, dice: &mut Dice) -> bool {
    let lines = among_quiet_ones(line, pass, lossless, dice);
    let does = lines.iter().all(|(_, made)| fits(&made[BEFORE..]));
    let largest = largest_out(&lines);
    let place = Place {
        rows: line.high.len() - BEFORE,
        ..INSIDE
    };
    for (processor, loops, reads_high) in all_loops(line) {
        let who = || format!("{processor:?}, {pass:?}, lossless {lossless}, high samples {reads_high}: {line:?}");
        let ((seen, short), (seen_wide, wide)) = match pass {
            Pass::Across => (
                go_across(
                    loops.wavelets.across[Tells::Whether as usize][options([lossless, reads_high, false])],
                    &lines,
                    lossless,
                ),
                go_across(loops.wide.across[options([lossless, false])], &lines, lossless),
            ),
            Pass::Down => (
                go_down(
                    loops.wavelets.down[Tells::Whether as usize][options([lossless, reads_high])],
                    &lines,
                    place,
                ),
                go_down(loops.wide.down[usize::from(lossless)], &lines, place),
            ),
        };
        assert_eq!(seen.is_exact(32767), does, "{seen:?}, {}", who());
        assert!(
            !does || is_right(&short, &lines, false) && Some(seen.out.into()) == largest,
            "16 bits, {}",
            who()
        );
        assert!(is_right(&wide, &lines, pass == Pass::Down), "32 bits, {}", who());
        assert!(pass == Pass::Across || Some(seen_wide.out.into()) == largest, "32 bits, {}", who());
    }
    does
}

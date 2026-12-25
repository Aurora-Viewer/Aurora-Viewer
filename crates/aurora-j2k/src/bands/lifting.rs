//! The steps of the inverse wavelets in whole numbers, and what is known of the largest samples that they make.
//!
//! # The 9/7
//! With `L` the low samples times K and `H` the high ones over K, and `'` for the neighbour of a sample, the four steps of the standard are
//! `L1 = L - d (H' + H)`, `H1 = H - c (L1 + L1')`, `L2 = L1 + b (H1' + H1)`, `H2 = H1 + a (L2 + L2')`. `H1` is by far the largest of them,
//! and it only serves in products: here it is never made. With `s = L1 + L1'`, `u = 4 b H1` and `t = u' + u`:
//! ```text
//! u  = 4 b H - 4 b c s                              t has two more bits than what it is added to
//! L2 = L1 + t / 4
//! H2 = H + (a - c) s + a / 4 t + a / 4 t'
//! ```
//! All the factors are below 1: they are on 15 bits, with a rounding for each product ([`Vector::times`]).
//!
//! The 5/3 is `L1 = L - (H' + H) / 4`, `H1 = H + (L1 + L1') / 2`: the same first step with another factor, whose rounding is the one of the
//! standard, then a sum.
//!
//! # Why 16 bits are enough, or how it is known when they are not
//! A sum may go round as long as what it ends in fits: only what enters a product, a state, or leaves the level counts. All of it is
//! bounded by the largest `L1` and the largest `H` around, which the headers bound: [`Peaks::fits`]. That supposes the worst everywhere at
//! once, and refuses many tiles that would do. So these are made by loops that check: a sum stops at the ends of 16 bits instead of going
//! round, and the largest numbers are kept ([`Watch`]), that tell whether one did ([`Seen::is_exact`]). What the checks refuse is made
//! again in 32 bits. These give the same numbers where 16 bits do, so the choice never shows.

#[cfg(test)]
mod tests;

use super::vectors::Vector;

/// The factors, in 1 / 32768. `d` is 14532.83, `4 b` 6944.21, `a - c` 23043.22, `a / 4` 12993.61, `- 4 b c` -6131.12: among the whole
/// numbers around them, these are the ones whose filters are the closest to those of the standard, and they leave a constant picture
/// constant (what an even sample and an odd one make of `L = 1`, `H = 0` is the same [`GAIN`], but for 4 parts in ten million).
const D: i32 = 14533;
const FOUR_B: i32 = 6944;
const MINUS_FOUR_B_C: i32 = -6131;
const A_LESS_C: i32 = 23043;
const QUARTER_A: i32 = 12994;
/// A hair more than a quarter: what lies halfway goes away from zero, on both sides alike. With a quarter itself it always went up, one
/// time in four, and the picture drifted by an eighth of a unit a level.
const QUARTER: i32 = 8193;
/// The 5/3 wants a quarter, and what lies halfway to go up.
const EXACT_QUARTER: i32 = 8192;

/// What a level makes of a constant, in one direction: 1 / K.
pub const GAIN: f64 = 1.0 + (4 * MINUS_FOUR_B_C * QUARTER) as f64 / (1_u64 << 30) as f64;

/// Rows and columns by which the samples come out late: those that wait for the ones after them.
pub const fn lag(lossless: bool) -> usize {
    if lossless { 2 } else { 3 }
}

/// Vectors that go from a pair of samples to the next: the last `H`, `L1` and `u`, and `H2` without its last term.
pub const STATE: usize = 4;

/// The factors in registers.
#[derive(Clone, Copy)]
pub struct Steps<V> {
    d: V,
    four_b: V,
    minus_four_b_c: V,
    a_less_c: V,
    pub quarter: V,
    pub quarter_a: V,
}

/// # Safety
/// Of its functions: the processor has what `V` is named after.
impl<V: Vector> Steps<V> {
    #[inline(always)]
    pub unsafe fn new(lossless: bool) -> Self {
        // SAFETY: the caller's word.
        unsafe {
            Steps {
                d: V::splat(if lossless { EXACT_QUARTER } else { D }),
                four_b: V::splat(FOUR_B),
                minus_four_b_c: V::splat(MINUS_FOUR_B_C),
                a_less_c: V::splat(A_LESS_C),
                quarter: V::splat(QUARTER),
                quarter_a: V::splat(QUARTER_A),
            }
        }
    }

    /// `L1`, out of a low sample and the sum of the high ones on both sides of it. `CHECK`: it stops at the ends of 16 bits.
    #[inline(always)]
    pub unsafe fn first<const CHECK: bool>(&self, low: V, highs: V) -> V {
        // SAFETY: the caller's word.
        unsafe {
            let part = highs.times(self.d);
            if CHECK { low.saturating_sub(part) } else { low.sub(part) }
        }
    }

    /// `u`, and `(a - c) s`, for a high sample and the sum of the `L1` on both sides of it. `HIGH` false: that sample is zero.
    #[inline(always)]
    pub unsafe fn second<const HIGH: bool>(&self, high: V, sum: V) -> (V, V) {
        // SAFETY: the caller's word.
        unsafe {
            let (u, part) = (sum.times(self.minus_four_b_c), sum.times(self.a_less_c));
            (if HIGH { u.add(high.times(self.four_b)) } else { u }, part)
        }
    }

    /// `H2` without its last term: `H + (a - c) s + a / 4 t`, out of its three terms. `CHECK`: it stops at the ends of 16 bits.
    #[inline(always)]
    pub unsafe fn partial<const HIGH: bool, const CHECK: bool>(high: V, part: V, last: V) -> V {
        // SAFETY: the caller's word.
        unsafe {
            if !HIGH {
                part.add(last)
            } else if CHECK {
                // the first two fit together whatever the samples are ([`Seen::is_exact`]): only the second sum can stop
                part.add(last).saturating_add(high)
            } else {
                // (`last` is the one that comes late)
                part.add(high).add(last)
            }
        }
    }
}

/// The largest `|L|` and `|H|` that go into a pass: those of a tile, or what is left of others.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Peaks {
    pub low: i32,
    pub high: i32,
}

impl Peaks {
    /// A number of the pass is a sum of the samples around it, each with its weight: at most, each is as large as its peak and has the sign
    /// that adds. That is 1.1097 times the low peak and 1.0000 times the high one for the samples that come out, 2 and 1.7741 times for
    /// `L1' + L1`, and twice the high one for `H' + H`. No other number that has to fit goes as far. In thousandths, for a loop that checks
    /// nothing.
    const OUT: [i64; 2] = [1110, 1001];
    const SUM: [i64; 2] = [2000, 1775];
    /// More than all the roundings on the way.
    const ROUNDINGS: i64 = 8;

    /// The largest of both.
    #[inline(always)]
    pub fn with(self, other: Peaks) -> Peaks {
        Peaks {
            low: self.low.max(other.low),
            high: self.high.max(other.high),
        }
    }

    #[inline(always)]
    pub fn is_none(self) -> bool {
        self.low | self.high == 0
    }

    /// At most, in thousandths, what weighs so much.
    #[inline(always)]
    fn weigh(self, [low, high]: [i64; 2]) -> i64 {
        low * i64::from(self.low) + high * i64::from(self.high) + 1000 * Peaks::ROUNDINGS
    }

    /// Whether 16 bits do for a pass that checks nothing, with these samples; none of those that it gives is then above `limit`, 32767 at
    /// most.
    #[inline(always)]
    pub fn fits(self, limit: i32) -> bool {
        2 * self.high <= 32767 && self.weigh(Peaks::SUM) <= 32_767_000 && self.weigh(Peaks::OUT) <= 1000 * i64::from(limit)
    }

    /// The largest sample that the pass may give.
    #[inline(always)]
    pub fn out(self) -> i32 {
        if self.is_none() {
            0
        } else {
            (self.weigh(Peaks::OUT) / 1000) as i32 + 1
        }
    }
}

/// What a loop keeps of its numbers, lane by lane: the largest of each kind so far.
pub struct Watch<V> {
    /// The sums that only have to fit: `H' + H`, `L1' + L1`, and what the last samples leave in the state.
    pub sums: V,
    /// The samples that come out.
    pub out: V,
}

/// # Safety
/// Of its functions: the processor has what `V` is named after.
impl<V: Vector> Watch<V> {
    #[inline(always)]
    pub unsafe fn new() -> Self {
        // SAFETY: the caller's word.
        let zero = unsafe { V::splat(0) };
        Watch { sums: zero, out: zero }
    }

    /// The sums with `CHECK`, the samples with `LARGEST`.
    #[inline(always)]
    pub unsafe fn seen<const CHECK: bool, const LARGEST: bool>(self) -> Seen {
        // SAFETY: the caller's word.
        unsafe {
            Seen {
                sums: if CHECK { self.sums.largest() } else { 0 },
                out: if LARGEST { self.out.largest() } else { 0 },
            }
        }
    }
}

/// The largest numbers that a pass has seen. What stopped at the ends of 16 bits is there as 32767, or as 32768.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// See [`Watch`].
    pub sums: i32,
    pub out: i32,
}

impl Seen {
    /// The largest sum that has not stopped at an end.
    pub const LARGEST: i32 = 32766;
    /// The largest `u` that comes out of numbers of 16 bits.
    pub const LARGEST_U: i32 = 13075;
    /// The largest sample that says the same of the sums before it: the last term of an `H2` is 10370 at most, and that of an `L2` 6539. So
    /// a sample is above that if what it was before this term had stopped at an end; and also if the term itself takes an `L2` past it.
    const LARGEST_OUT: i32 = Seen::LARGEST - 10370;

    /// Whether 16 bits did, for a pass that checked its sums: every number is then what 32 bits give, and no sample is above `limit`.
    ///
    /// What is not checked fits as soon as the others do. With `H`, `s` and `H' + H` at the ends of 16 bits, `u` is 13075 at most, `t`
    /// 26150, `t / 4` 6539, `a / 4 t` 10370; and `(a - c) s + a / 4 t` is `0.629 s - 0.074 s' + 0.084 (H' + H)`, 25802 at most, or 28552
    /// with the last term once more, for the last row of a picture.
    pub fn is_exact(&self, limit: i32) -> bool {
        self.sums <= Seen::LARGEST && self.out <= Seen::LARGEST_OUT.min(limit)
    }
}

/// How the coefficients of a band become units: times a whole number, then a factor on 15 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scale {
    pub whole: i32,
    pub part: i32,
}

/// The largest coefficient that the loops take, in units: 2,780 grey levels, four times the largest one of the files of the grid (691,
/// December 2026) and more than any picture of 8 bits has. Up to there the factors are fine enough, whatever cancels out.
pub const LARGEST_COEFFICIENT: i32 = 1 << 17;

impl Scale {
    /// Lossless: the samples come in halves.
    pub const HALF: Scale = Scale { whole: 1, part: 16384 };

    /// The smallest whole number that leaves the factor below 1: the product then loses no more than it must.
    pub fn new(units: f64) -> Scale {
        let whole = units.min(2e6) as i32 + 1;
        let part = (units / f64::from(whole)).min(1.0) * 32768.0;
        Scale {
            whole,
            part: (part.round() as i32).min(32767),
        }
    }

    /// The units that a coefficient of `planes` bit-planes reaches at most; past 32767 also when 16 bits may not hold it between the two
    /// products.
    pub fn most(self, planes: u32) -> i32 {
        let between = ((2_i64 << planes) - 1) * i64::from(self.whole);
        let most = ((between * i64::from(self.part)) >> 15) + 1;
        let most = most.max(if between > 32767 { 32768 } else { 0 });
        most.min(2 * i64::from(LARGEST_COEFFICIENT)) as i32
    }
}

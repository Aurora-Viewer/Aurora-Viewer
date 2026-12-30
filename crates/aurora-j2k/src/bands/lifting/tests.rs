//! What 16 bits hold of a pass, against its formulas taken apart; and the scales of the samples.

use super::*;

/// Pairs of samples around the one that a number is made at.
const AROUND: usize = 8;

/// A number of a pass as what it takes of each low sample around it, then of each high one.
#[derive(Clone, Copy)]
struct Sum([[f64; AROUND]; 2]);

impl Sum {
    const NONE: Sum = Sum([[0.0; AROUND]; 2]);

    fn low(pair: usize) -> Sum {
        let mut sum = Sum::NONE;
        sum.0[0][pair] = 1.0;
        sum
    }

    fn high(pair: usize) -> Sum {
        let mut sum = Sum::NONE;
        sum.0[1][pair] = 1.0;
        sum
    }

    fn plus(self, factor: f64, other: Sum) -> Sum {
        Sum(std::array::from_fn(|kind| {
            std::array::from_fn(|pair| self.0[kind][pair] + factor * other.0[kind][pair])
        }))
    }

    /// The most that it can be: every sample is as large as the peak, and has the sign that adds.
    fn most(self, peaks: Peaks) -> f64 {
        let most = |kind: usize| self.0[kind].iter().map(|factor| factor.abs()).sum::<f64>();
        most(0) * f64::from(peaks.low) + most(1) * f64::from(peaks.high)
    }
}

/// The numbers of a pass that 16 bits have to hold, then the two samples that come out.
fn sums(lossless: bool) -> ([Sum; 5], [Sum; 2]) {
    let on_15_bits = |factor: i32| f64::from(factor) / 32768.0;
    let [d, four_b, minus_four_b_c, a_less_c] =
        [if lossless { EXACT_QUARTER } else { D }, FOUR_B, MINUS_FOUR_B_C, A_LESS_C].map(on_15_bits);
    let [quarter, quarter_a] = [QUARTER, QUARTER_A].map(on_15_bits);
    let highs = |pair: usize| Sum::high(pair - 1).plus(1.0, Sum::high(pair));
    let lifted = |pair: usize| Sum::low(pair).plus(-d, highs(pair));
    let lows = |pair: usize| lifted(pair).plus(1.0, lifted(pair + 1));
    let u = |pair: usize| Sum::NONE.plus(four_b, Sum::high(pair)).plus(minus_four_b_c, lows(pair));
    let t = |pair: usize| u(pair - 1).plus(1.0, u(pair));
    let partial = |pair: usize| Sum::high(pair).plus(a_less_c, lows(pair)).plus(quarter_a, t(pair));
    if lossless {
        let samples = [lifted(3), Sum::high(3).plus(0.5, lows(3))];
        ([highs(3), lifted(3), lows(3), Sum::NONE, Sum::NONE], samples)
    } else {
        let samples = [lifted(3).plus(quarter, t(3)), partial(3).plus(quarter_a, t(4))];
        ([highs(3), lifted(3), lows(3), t(3), partial(3)], samples)
    }
}

/// `Peaks::fits` against the formulas themselves, taken apart into what each sample gives.
#[test]
fn sixteen_bits_hold_what_fits() {
    for (lossless, limit) in [32767, 32766, 32639, 26732, 16383]
        .iter()
        .flat_map(|&limit| [(false, limit), (true, limit)])
    {
        let (held, samples) = sums(lossless);
        let (mut could, mut did) = (0, 0);
        for (low, high) in (0..200).flat_map(|i| (0..200).map(move |j| (83 * i, 83 * j))) {
            let peaks = Peaks { low, high };
            // five units for the roundings
            let most = |sums: &[Sum]| sums.iter().map(|sum| sum.most(peaks) + 5.0).fold(0.0, f64::max);
            let (number, sample) = (most(&held), most(&samples));
            let holds = number <= 32767.0 && sample <= f64::from(limit);
            assert!(
                holds || !peaks.fits(limit),
                "lossless {lossless}, {peaks:?} for {limit}: numbers of {number}, samples of {sample}"
            );
            assert!(
                low | high == 0 || sample <= f64::from(peaks.out()),
                "lossless {lossless}, {peaks:?}: {sample} is more than {}",
                peaks.out()
            );
            could += usize::from(holds);
            did += usize::from(peaks.fits(limit));
        }
        // nor does it refuse what would do. (The 5/3 would do with less, and it does not matter: no lossless file of the grid has a pass
        // that these bounds make check its sums.)
        let least = if lossless { 74 } else { 99 };
        assert!(did * 100 > could * least, "lossless {lossless}, {limit}: {did} of {could}");
    }
}

/// A row of tiles that is calm for the pass down is so for both passes across, that nobody asks about then.
#[test]
fn what_fits_going_down_fitted_going_across() {
    let peaks = || {
        (0..60).flat_map(|i| {
            (0..60).map(move |j| Peaks {
                low: 280 * i,
                high: 280 * j,
            })
        })
    };
    let mut calm = 0;
    for low_rows in peaks() {
        for high_rows in peaks() {
            let down = Peaks {
                low: low_rows.out(),
                high: high_rows.out(),
            };
            if down.fits(32767) {
                calm += 1;
                assert!(low_rows.fits(32767) && high_rows.fits(32767), "{low_rows:?} and {high_rows:?}");
            }
        }
    }
    assert!(calm > 100_000, "{calm} calm rows");
}

/// A tile without samples after one without samples has nothing to make: only that says so.
#[test]
fn nothing_is_what_reaches_nothing() {
    let peaks = |low, high| Peaks { low, high };
    assert!(peaks(0, 0).is_none() && peaks(0, 0).out() == 0);
    for peaks in [peaks(1, 0), peaks(0, 1)] {
        assert!(!peaks.is_none() && peaks.out() > 0, "{peaks:?}");
    }
    assert_eq!(peaks(3, 4).with(peaks(5, 2)), peaks(5, 4));
}

#[test]
fn a_constant_stays_a_constant() {
    // of `L = 1`: `L1` is 1 as well, `u` is `- 8 b c`, and `t` twice that
    let on_15_bits = |factor: i32| f64::from(factor) / 32768.0;
    let t = 4.0 * on_15_bits(MINUS_FOUR_B_C);
    let even = 1.0 + t * on_15_bits(QUARTER);
    let odd = 2.0 * on_15_bits(A_LESS_C) + 2.0 * t * on_15_bits(QUARTER_A);
    assert!(
        (even - GAIN).abs() < 1e-12 && (odd - even).abs() < 1e-6,
        "{even} and {odd}, not {GAIN}"
    );
}

#[test]
fn a_scale_is_the_nearest_one_and_knows_its_largest_product() {
    // and steps whose largest product is just what 16 bits hold, when what is between the two products is not
    let at_the_end = (1..=14).map(|planes| 32766.9 / f64::from((2 << planes) - 1));
    for units in (0..4000).map(|i| 0.0007 * 1.0061_f64.powi(i)).chain(at_the_end) {
        let scale = Scale::new(units);
        assert!((0..=32767).contains(&scale.part), "{units}: {scale:?} is not on 15 bits");
        let made = f64::from(scale.whole) * f64::from(scale.part) / 32768.0;
        assert!(
            (made - units).abs() <= f64::from(scale.whole) / 32768.0 || units > 2e6,
            "{units}: {scale:?}"
        );
        for planes in 1..=14 {
            let largest = f64::from((2 << planes) - 1);
            let most = scale.most(planes);
            assert!(
                f64::from(most) >= (largest * made).min(f64::from(LARGEST_COEFFICIENT)),
                "{scale:?}, {planes} planes"
            );
            assert!(
                most > 32767 || largest * f64::from(scale.whole) <= 32767.0,
                "{scale:?}, {planes} planes"
            );
        }
    }
}

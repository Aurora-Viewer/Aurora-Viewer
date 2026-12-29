//! The rows that a strip reads, against those that each of its rows needs.

use super::*;

/// The pairs that row `row` of a level of `height` rows reads, mirrors included, one sample after the other.
fn read_by(row: usize, height: usize) -> Vec<usize> {
    if height == 1 {
        return vec![0];
    }
    let period = 2 * (height as isize - 1);
    let mirrored = |row: isize| row.rem_euclid(period).min(period - row.rem_euclid(period));
    (-4..=4).map(|step| mirrored(row as isize + step) as usize / 2).collect()
}

/// Every strip of a picture of `height` rows.
fn check(height: usize, depth: usize) {
    let name = format!("{height} rows, {depth} levels");
    let sizes: Vec<[usize; 2]> = (0..=depth).rev().map(|halvings| [1, height.div_ceil(1 << halvings)]).collect();
    let (mut made, mut eaten) = (0, [0; RESOLUTIONS]);
    for strip in 0..count(height, depth) {
        let mut wanted = rows(strip, height, depth);
        assert!(wanted.start == made && wanted.end > made, "{name}: strip {strip}");
        assert!(wanted.end == height || wanted.end.is_multiple_of(LEAD), "{name}: strip {strip}");
        made = wanted.end;
        let (alone, in_order) = (reads(strip, &sizes, true), reads(strip, &sizes, false));
        for resolution in (1..=depth).rev() {
            let height = sizes[resolution][1];
            let read = || wanted.clone().flat_map(|row| read_by(row, height));
            let (first, last) = (read().min().expect("a row"), read().max().expect("a row"));
            let (alone, in_order) = (&alone[resolution], &in_order[resolution]);
            assert!(
                alone.start <= first && alone.end > last,
                "{name}: strip {strip}, resolution {resolution}"
            );
            // the loops go two by two: from an odd pair on, they would read one that is not there
            assert!(
                alone.start.is_multiple_of(2) && (in_order.start.is_multiple_of(across::ROWS) || in_order.is_empty()),
                "{name}: strip {strip}, resolution {resolution}"
            );
            assert!(
                in_order.start == eaten[resolution] && in_order.end >= alone.end,
                "{name}: strip {strip}, resolution {resolution}"
            );
            eaten[resolution] = in_order.end;
            wanted = alone.clone();
        }
    }
    assert_eq!(made, height);
    assert!(
        (1..=depth).all(|resolution| eaten[resolution] == sizes[resolution][1].div_ceil(2)),
        "{name}: {eaten:?}"
    );
}

#[test]
fn a_strip_reads_all_that_its_rows_need() {
    for depth in 0..=8 {
        for height in (1..600).chain([1023, 1024, 1025, 2048, 4095, 16384]) {
            check(height, depth);
        }
    }
}

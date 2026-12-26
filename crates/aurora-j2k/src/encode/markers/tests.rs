//! Headers byte for byte, as annex A has them.

use super::*;

/// The bytes that some hexadecimal digits say.
fn bytes(digits: &str) -> Vec<u8> {
    let digits: Vec<u32> = digits.chars().filter_map(|digit| digit.to_digit(16)).collect();
    digits.chunks(2).map(|two| (two[0] << 4 | two[1]) as u8).collect()
}

#[test]
fn a_lossless_header_is_as_the_standard_has_it() {
    let mut layout = Layout::of(5, 3, 1, true, false);
    // as many planes in each band as its number and nine
    layout
        .bands
        .iter_mut()
        .for_each(|band| band.step = (9 + u16::from(band.orientation)) << 11);
    let mut file = vec![];
    let tile = open(&mut file, &layout, 2);
    file.extend([1, 2, 3]);
    close_tile(&mut file, tile);
    let wanted = "FF4F
        FF51 0029 0000 00000005 00000003 00000000 00000000 00000005 00000003 00000000 00000000 0001 07 01 01
        FF52 000C 00 00 0002 00 01 04 04 00 01
        FF5C 0007 20 48 50 58 60
        FF90 000A 0000 00000011 00 01
        FF93 010203 FFD9";
    assert_eq!(file, bytes(wanted));
}

#[test]
fn a_lossy_header_is_as_the_standard_has_it() {
    let mut layout = Layout::of(2048, 2, 3, false, true);
    layout.guard = 2;
    // the steps of the first component are told for all
    let steps = [0x1234, 0x5678, 0x9ABC, 0xDEF0];
    for band in &mut layout.bands {
        band.step = if band.component == 0 {
            steps[usize::from(band.orientation)]
        } else {
            7
        };
    }
    let mut file = vec![];
    open(&mut file, &layout, 6);
    let wanted = "FF4F
        FF51 002F 0000 00000800 00000002 00000000 00000000 00000800 00000002 00000000 00000000 0003 07 01 01 07 01 01 07 01 01
        FF52 000C 00 00 0006 01 01 04 04 00 00
        FF5C 000B 42 1234 5678 9ABC DEF0
        FF90 000A 0000 00000000 00 01
        FF93";
    assert_eq!(file, bytes(wanted));
}

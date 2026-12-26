//! The start of a record: read back as it was written, cut, damaged; and files that are their own records.

use super::*;
use crate::witness::blocks::Dice;

/// The start of a record of 4 resolutions, whose file had one more, of a picture of 100 by 80 with 3 components.
fn some() -> (Start, Vec<u8>) {
    let sizes: [&[u8]; 3] = [
        &[0xFF, 0x4F, 0xFF, 0x51, 0, 47, 0, 0, 0, 0, 0, 100, 0, 0, 0, 80],
        &[0; 24],
        &[0, 3, 7, 1, 1, 7, 1, 1, 7, 1, 1],
    ];
    let headers = sizes.concat();
    let mut start = Start {
        held: 4,
        discard: 1,
        complete: 3,
        headers: headers.len(),
        ends: [0; RESOLUTIONS],
    };
    let first = start.head().end as u32;
    start.ends[..4].copy_from_slice(&[first + 40, first + 40, first + 200, first + 900]);
    let mut bytes = vec![0; first as usize];
    start.write(&mut bytes);
    bytes[start.head()].copy_from_slice(&headers);
    (start, bytes)
}

#[test]
fn a_start_says_what_it_was_told() {
    let (start, bytes) = some();
    assert!(Start::marks(&bytes));
    let read = Start::read(&bytes).expect("the start of a record");
    assert_eq!(
        (read.held, read.discard, read.complete, read.headers, read.ends),
        (start.held, start.discard, start.complete, start.headers, start.ends)
    );
    let expected = Head {
        width: 100,
        height: 80,
        components: 3,
        discard: 1,
        complete: false,
    };
    assert_eq!(head(&bytes), Some(expected));
    let first = start.head().end;
    // finer than it has; its own size; each smaller one; the smallest one for all that is below
    let useful = [0, 1, 2, 3, 4, 5, 60].map(|discard| useful(&bytes, discard).map(|length| length - first));
    assert_eq!(useful, [None, Some(900), Some(200), Some(40), Some(40), Some(40), Some(40)]);
    let lengths: Vec<_> = (0..4).map(|resolution| start.resolution(resolution).len()).collect();
    assert_eq!(lengths, [40, 0, 160, 700]);
}

/// Each field that says what cannot be, alone.
#[test]
fn a_start_that_cannot_be_is_none() {
    let (start, bytes) = some();
    let with = |at: usize, byte: u8| {
        let mut other = bytes.clone();
        other[at] = byte;
        Start::read(&other).is_some()
    };
    assert!(with(4, 4) && with(5, 13) && with(6, 4) && with(7, 51));
    // another version; no resolution, or more than there are; more complete ones than it holds; the first one ends in the headers
    assert!(!with(3, VERSION + 1) && !with(4, 0) && !with(4, 18) && !with(5, 14) && !with(6, 5) && !with(7, 95));
    // the third one ends before the second one
    assert!(!with(FIXED + 9, 0) && !with(FIXED + 11, 0xFF));
    // no resolution at all, and it does not say more of them
    let mut none = bytes.clone();
    (none[4], none[6]) = (0, 0);
    assert!(Start::read(&none).is_none());
    // the start of a record, whose headers are none
    let mut other = bytes.clone();
    other[start.head().start + 1] = 0;
    assert!(Start::read(&other).is_some() && head(&other).is_none());
    for (at, _) in bytes.iter().enumerate().take(FIXED + 16) {
        assert!(
            Start::read(&bytes[..at]).is_none() && useful(&bytes[..at], 3).is_none(),
            "{at} bytes"
        );
    }
}

#[test]
fn a_whole_file_is_its_own_record_for_every_size() {
    let (start, record) = some();
    // a comment before the only tile-part, of 14 bytes and its 5 of packets
    let mut file = [&record[start.head()], &[0xFF, 0x64, 0, 6, 0, 1, 65, 66]].concat();
    let part = file.len();
    file.extend([0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 19, 0, 1, 0xFF, 0x93, 1, 2, 3, 4, 5, 0xFF, 0xD9]);
    assert!(whole(&file) && !Start::marks(&file));
    assert_eq!([0, 3, 9].map(|discard| useful(&file, discard)), [Some(file.len()); 3]);
    let expected = Head {
        width: 100,
        height: 80,
        components: 3,
        discard: 0,
        complete: true,
    };
    assert_eq!(head(&file), Some(expected));
    // cut, or without its last marker, or longer than its part says, or of a part that goes on to the end
    assert!((0..file.len()).all(|length| !whole(&file[..length])));
    let mut other = file.clone();
    *other.last_mut().expect("a file") = 0;
    assert!(!whole(&other));
    // another marker than that of the sizes after the first one
    let mut other = file.clone();
    other[3] = 0x52;
    assert!(!whole(&other) && useful(&other, 0).is_none() && head(&other).is_none());
    file[part + 9] = 18;
    assert!(!whole(&file));
    file[part + 9] = 0;
    assert!(!whole(&file) && useful(&file, 0).is_none() && head(&file).is_none());
}

#[test]
fn no_start_is_misread_whatever_its_bytes() {
    let (good, mut dice) = (some().1, Dice::new(5));
    for length in 0..good.len() {
        assert!(head(&good[..length]).is_none() || length >= 24 + 4 + 38);
    }
    for round in 0..20_000 {
        let mut bytes = if round % 4 == 0 {
            (0..dice.below(400)).map(|_| dice.bits() as u8).collect()
        } else {
            good.clone()
        };
        // (noise that starts well)
        let mark = if round % 8 == 0 {
            good[..4].to_vec()
        } else {
            [SOC, SIZ].map(u16::to_be_bytes).concat()
        };
        if round % 4 == 0 && bytes.len() > 4 {
            bytes[..4].copy_from_slice(&mark);
        }
        for _ in 0..dice.below(4) {
            let length = bytes.len().max(1);
            if let Some(byte) = bytes.get_mut(dice.below(length)) {
                *byte = dice.bits() as u8;
            }
        }
        bytes.truncate(8 + dice.below(START + 20));
        head(&bytes);
        let mut last = usize::MAX;
        for length in (0..20).filter_map(|discard| useful(&bytes, discard)) {
            assert!(length <= last, "a smaller picture needs no more");
            last = length;
        }
        if let Some(start) = Start::read(&bytes) {
            assert!(start.held + start.discard <= RESOLUTIONS);
            assert!(
                (0..start.held)
                    .map(|resolution| start.resolution(resolution))
                    .all(|part| part.start <= part.end)
            );
        }
    }
}

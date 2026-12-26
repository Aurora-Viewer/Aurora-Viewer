//! Bytes that are not of the file. A memory that served before may hold the end of another file behind this one, or in the place of its
//! last bytes; and the start of a tile-part may have a wrong bit. The tile-parts of the file are all there, and its picture has to be too.

use super::maker::codestream::EOC;
use super::maker::options::{Boxes, Options};
use super::maker::{Example, random, within};
use super::{PROOF, check_all, parts};
use crate::witness::blocks::Dice;

const NAMES: [&str; 9] = [
    "LRCP",
    "4 tiles",
    "SOP",
    "PPM",
    "PPT",
    "tile-parts in a row",
    "tile-parts in turn",
    "a last tile-part without a length",
    "9 components",
];

/// A file of one tile or of several, in one part or in several, that say their lengths or not. It has no box, which would say where it
/// ends.
fn file(number: usize) -> Vec<u8> {
    let seed = 700 + number as u64;
    let example = match NAMES.get(number) {
        Some(name) => Example::named(name, seed, seed.is_multiple_of(2)),
        None => Example::new(Options {
            boxes: Boxes::None,
            ..random::any(seed)
        }),
    };
    example.file
}

/// What may be there next: its name, and its bytes.
fn others(own: &[u8], other: &[u8], dice: &mut Dice) -> Vec<(&'static str, Vec<u8>)> {
    let mut noise = |most: u64| (0..within(dice, 1..=most)).map(|_| dice.bits() as u8).collect::<Vec<_>>();
    let (own_start, start) = (parts(own)[0].start, parts(other)[0].start);
    // the same tile again, or its next part, with settings that do not go with it
    let settings = [
        0xFF, 0x52, 0, 12, 0, 0, 0, 3, 0, 9, 4, 4, 0, 1, 0xFF, 0x5C, 0, 4, 0x40, 8, 0xFF, 0x93,
    ];
    let tile = &own[own_start..own_start + 10];
    vec![
        ("zeros", vec![0; 300]),
        ("noise", noise(300)),
        ("half a marker", vec![0xFF]),
        ("another end marker", EOC.to_vec()),
        ("the start of a tile-part", [&other[start..start + 14], &noise(30)].concat()),
        ("half of one", other[start..start + 7].to_vec()),
        ("the same tile again", [tile, &[0, 1], &settings, &noise(80), &EOC].concat()),
        ("its next part", [tile, &[1, 2], &settings, &noise(80), &EOC].concat()),
        ("the tile-parts of another file", other[start..].to_vec()),
        ("the end of one", other[other.len() / 2..].to_vec()),
        ("another file", other.to_vec()),
        ("the same file", own.to_vec()),
    ]
}

#[test]
fn what_is_behind_a_file_changes_nothing() {
    check_all(40, |reader, number| {
        let (own, other) = (file(number), file(number + 1));
        let mut picture = |file: &[u8], discard: u32| {
            let (made, pixels) = reader.read(file, discard, PROOF).ok()?;
            made.has_enough.then_some((made.levels, pixels))
        };
        let right = [0, 2].map(|discard| picture(&own, discard));
        if right.contains(&None) {
            return Some(format!("{number}: not enough alone"));
        }
        for (what, more) in others(&own, &other, &mut Dice::new(number as u64)) {
            let behind = [&own[..], &more].concat();
            if [0, 2].map(|discard| picture(&behind, discard)) != right {
                return Some(format!("{number}, then {what}"));
            }
            // The packets say where the file ends when its end marker is gone. Not when a tile-part starts right there: that one is taken
            // for its own, for only a damaged byte of the main header would hide that there is one more
            let instead = [&own[..own.len() - EOC.len()], &more].concat();
            if !more.starts_with(&[0xFF, 0x90]) && [0, 2].map(|discard| picture(&instead, discard)) != right {
                return Some(format!("{number}, without its end marker, then {what}"));
            }
        }
        None
    });
}

/// A tile-part is where the one before it ends, and it ends where the next one is, whatever a wrong bit says of it. Unless its wrong length
/// leads to one that comes later, or is the 0 of a part that goes on to the end of the file: those between them pass for packets.
#[test]
fn a_wrong_bit_in_the_marker_or_the_length_of_a_tile_part_costs_nothing() {
    check_all(40, |reader, number| {
        let own = file(number);
        let right = match reader.read(&own, 0, PROOF) {
            Ok((_, pixels)) => pixels,
            Err(error) => return Some(format!("{number}, as it was made: {error:?}")),
        };
        let parts = parts(&own);
        for (index, part) in parts.iter().enumerate().take(6) {
            // the marker and its length, then the length of the part; those of the first part may be the end of the main header
            let bits = if index == 0 { 48..80 } else { 0..80 };
            for bit in bits.filter(|bit| bit % 7 == index % 7 && !(32..48).contains(bit)) {
                let mut damaged = own.clone();
                damaged[part.start + bit / 8] ^= 1 << (bit % 8);
                let length = damaged[part.start + 6..]
                    .first_chunk()
                    .map_or(0, |&length| u32::from_be_bytes(length));
                let end = part.start + length as usize;
                if index + 1 < parts.len() && (length == 0 || parts[index + 2..].iter().any(|later| later.start == end)) {
                    continue;
                }
                match reader.read(&damaged, 0, PROOF) {
                    Ok((made, pixels)) if pixels == right && !made.is_complete => {}
                    read => return Some(format!("{number}, bit {bit} of part {index}: {:?}", read.map(|(made, _)| made))),
                }
            }
        }
        None
    });
}

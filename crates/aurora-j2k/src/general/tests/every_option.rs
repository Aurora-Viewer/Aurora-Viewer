//! Every option of Part 1, alone and at random with others: the picture is the one that was encoded, on every kind of processor and
//! whichever path the file takes, and the file is proved whole.

use super::maker::expected::{Pixels, complaint, most_halvings};
use super::maker::{Example, choices, random};
use super::{ALL, Reader, check_all};
use crate::general::Made;
use crate::one_picture;
use crate::picture::{Alpha, Limits};
use crate::processor::Processor;
use std::cell::RefCell;

/// The mip under a level, as a viewer makes it: the mean of two by two, and of what there is at an odd edge.
fn half(level: &Pixels) -> Pixels {
    let (width, height) = ((level.width / 2).max(1), (level.height / 2).max(1));
    let mut bytes = vec![];
    for (row, column) in (0..height).flat_map(|row| (0..width).map(move |column| (row, column))) {
        for channel in 0..4 {
            let of = |down: usize, across: usize| {
                let (row, column) = ((2 * row + down).min(level.height - 1), (2 * column + across).min(level.width - 1));
                u32::from(level.bytes[4 * (row * level.width + column) + channel])
            };
            bytes.push(((of(0, 0) + of(0, 1) + of(1, 0) + of(1, 1) + 2) / 4) as u8);
        }
    }
    Pixels { width, height, bytes }
}

/// What is wrong with the levels of a picture: each is the half of the one before, down to a pixel, all in a row.
fn wrong_mips(made: &Made, pixels: &[u8]) -> Option<String> {
    let mut start = 0;
    let mut last: Option<Pixels> = None;
    for (number, level) in made.levels.iter().enumerate() {
        if level.start != start || start + level.bytes() > pixels.len() {
            return Some(format!("level {number} is out of its place"));
        }
        let level = Pixels {
            width: level.width,
            height: level.height,
            bytes: pixels[start..start + level.bytes()].to_vec(),
        };
        if last.is_some_and(|last| half(&last) != level) {
            return Some(format!("level {number} is not the half of the one before"));
        }
        start += level.bytes.len();
        last = Some(level);
    }
    let is_all = start == pixels.len() && last.is_some_and(|last| (last.width, last.height) == (1, 1));
    (!is_all).then(|| "it is not a whole chain of mips".to_owned())
}

/// What the alpha of the pixels is.
fn alpha(pixels: &[u8]) -> Alpha {
    let count = |is: fn(u8) -> bool| pixels.iter().skip(3).step_by(4).filter(|&&alpha| is(alpha)).count();
    let texels = pixels.len() / 4;
    Alpha {
        clear: count(|alpha| alpha < 250),
        partial: count(|alpha| (13..=242).contains(&alpha)),
        full: count(|alpha| alpha == 255) == texels,
        texels,
    }
}

/// What is wrong with what a file gives, by both paths.
pub fn check(reader: &mut Reader, example: &Example, discard: u32) -> Option<String> {
    let Example { options, file, .. } = example;
    let mut found: Option<(Made, Vec<u8>)> = None;
    let mut complaints = vec![];
    // (a decoder chooses its functions once: each kind of processor has a new one, and the last one is that of the files before)
    Processor::each(|kind| match (Reader::default().read(file, discard, ALL), &found) {
        (Err(error), _) => complaints.push(format!("{error:?} on {kind:?}")),
        (Ok(result), None) => found = Some(result),
        (Ok(result), Some(first)) => {
            if result != *first {
                complaints.push(format!("another picture on {kind:?}"));
            }
        }
    });
    if reader.read(file, discard, ALL).ok() != found {
        complaints.push("another picture after other files".to_owned());
    }
    let Some((made, pixels)) = found.filter(|_| complaints.is_empty()) else {
        return complaints.pop();
    };
    if !made.has_enough || !made.is_complete {
        return Some(format!("it is not proved whole: {made:?}"));
    }
    let count = options.components.len();
    if (made.discard, made.components) != (discard.min(most_halvings(options)), count.min(4)) {
        return Some(format!("{made:?}"));
    }
    if let Some(complaint) = wrong_mips(&made, &pixels) {
        return Some(complaint);
    }
    let picture = Pixels {
        width: made.levels[0].width,
        height: made.levels[0].height,
        bytes: pixels[..made.levels[0].bytes()].to_vec(),
    };
    let has_alpha = count == 2 || count > 3;
    if made.alpha != has_alpha.then(|| alpha(&picture.bytes)) {
        return Some(format!("{:?}", made.alpha));
    }
    if let Some(complaint) = example
        .expected(discard)
        .and_then(|expected| complaint(options, &expected, &picture))
    {
        return Some(complaint);
    }
    // the path that the file takes for a caller: the two of them may round a sample that is right between two levels apart
    thread_local!(static DECODER: RefCell<one_picture::Decoder> = RefCell::default());
    let one = DECODER.with_borrow_mut(|decoder| decoder.picture(file, discard, &Limits::default()));
    let Ok((one, bytes)) = one else {
        return Some("the path for one picture refuses it".to_owned());
    };
    let far = bytes.iter().zip(&picture.bytes).map(|(a, b)| a.abs_diff(*b)).max();
    let is_near = bytes.len() == picture.bytes.len() && far <= Some(u8::from(!made.is_lossless));
    let is_same = one.levels == made.levels[..1] && one.alpha.is_some() == has_alpha && one.is_complete;
    (!is_near || !is_same).then(|| format!("the path for one picture is {far:?} away: {one:?} for {made:?}"))
}

#[test]
fn every_option_gives_the_picture_that_was_encoded() {
    let choices = choices::all();
    check_all(2 * choices.len(), |reader, number| {
        let (choice, is_reversible) = (&choices[number / 2], number % 2 == 0);
        let example = Example::new(choice.options(number as u64, is_reversible));
        let complaint = check(reader, &example, number as u32 % 4 / 2)?;
        Some(format!("{}, reversible {is_reversible}: {complaint}", choice.name))
    });
}

#[test]
fn options_at_random_give_the_picture_that_was_encoded() {
    check_all(300, |reader, number| {
        let example = Example::new(random::often_common(number as u64));
        let complaint = check(reader, &example, number as u32 % 4)?;
        Some(format!("seed {number}: {complaint}"))
    });
}

//! What a texture leaves for the next time: its record gives the same picture again, and the smaller ones, and helps a larger one; and a
//! damaged one gives a picture or a refusal, the same from everybody.

use super::*;
use crate::file::tests::{plain_file as plain_headers, writer};
use crate::picture::Limits;
use crate::record::{START, head, useful};
use crate::witness::{self, Samples, Shape, place};
use crate::{early, one_picture};

/// The same picture, whatever it leaves.
fn is_same(one: &Option<Shown>, other: &Option<Shown>) -> bool {
    one.as_ref().map(Shown::picture) == other.as_ref().map(Shown::picture)
}

/// Files of several sizes, whole and cut, with the same number of components in all.
fn files() -> Vec<Vec<u8>> {
    let mut files = vec![];
    for (seed, size) in [[300, 280], [64, 64], [40, 333], [513, 130], [17, 9]].into_iter().enumerate() {
        let file = file(seed as u64, size, 1 + seed, seed % 2 == 1);
        files.push(file[..file.len() * 2 / 3].to_vec());
        files.push(file);
    }
    files
}

#[test]
fn a_record_gives_every_size_that_it_holds() {
    let (mut orders, mut expected) = (vec![], vec![]);
    for (number, file) in files().iter().enumerate() {
        for base in [0, 2] {
            let first = alone(&wanted(file, base)).expect("a good file");
            let record = first.record.clone().expect("a file for the fast path leaves its record");
            // (that of a file with next to nothing in it is the file, whole: it gives every size)
            let is_file = record == *file;
            let told = head(&record).expect("a record tells its sizes");
            assert!(is_file || (told.discard, told.complete) == (first.discard as usize, first.is_complete));
            let mut longest = record.len();
            for discard in base..base + 4 {
                let length = useful(&record[..record.len().min(START)], discard as usize).expect("it holds that size");
                assert!(
                    length <= longest && (discard > first.discard || length == record.len()),
                    "{length} bytes for {discard}"
                );
                longest = length;
                let again = alone(&wanted(&record[..length], discard));
                assert!(
                    is_same(&again, &alone(&wanted(file, discard))),
                    "file {number}, {discard} times halved, from its record of {base}"
                );
                assert_eq!(again.is_some_and(|again| again.record.is_some()), is_file, "a record leaves none");
            }
            if !is_file {
                assert!(
                    first.discard == 0 || alone(&wanted(&record, first.discard - 1)).is_none(),
                    "a picture finer than its record"
                );
                assert!(
                    alone(&wanted(&record[..record.len() - 1], base)).is_none(),
                    "a picture from a record without its last byte"
                );
            }
            expected.extend([Some(first.clone()), Some(if is_file { first.clone() } else { first.picture() })]);
            orders.extend([wanted(file, base), wanted(&record, base)]);
        }
    }
    // records among the files, whoever makes them
    for (workers, shop) in [(1, Workshop::new()), (4, Workshop::new()), (4, Workshop::restless())] {
        Arrival::new(&orders).check(&shop, workers, &expected, "with records among the files");
    }
    Arrival::moody(&orders).check(&Workshop::new(), 4, &expected, "with records, from a moody source");
}

/// A block may be coded and hold nothing but zeros. Its machine has never asked for a cell, and it has its place in the record as the
/// others do.
#[test]
fn a_block_of_zeros_does_not_cost_the_record() {
    let mut dice = Dice::new(6);
    let header = plain_headers(false).0;
    let mut blocks = header.blocks();
    for (number, block) in blocks.iter_mut().enumerate() {
        let shape = Shape {
            w: block.width,
            h: block.height,
            band: block.band.kind as u8,
            planes: 1,
            passes: 1,
        };
        let mut truth = Samples::none();
        if number % 2 == 1 {
            truth.magnitude[place(dice.below(shape.w), dice.below(shape.h))] = 1;
        }
        block.layers[0] = (1, witness::encode(shape, &truth));
    }
    let file = writer::write(&header, &blocks, &mut dice).bytes;
    let made = alone(&wanted(&file, 0));
    let record = made
        .as_ref()
        .and_then(|made| made.record.clone())
        .expect("a file for the fast path leaves its record");
    assert!(record != file && is_same(&alone(&wanted(&record, 0)), &made));
    Arrival::new(&vec![wanted(&file, 0); 40]).check(&Workshop::new(), 3, &vec![made; 40], "by the lanes");
}

/// A picture that goes on from the record of an earlier one is the same, with the same record, whatever the sizes of the two and whatever
/// there was of the file each time. And a record that is cut, or of another file, or of another number of bytes, changes nothing.
#[test]
fn a_picture_goes_on_from_the_record_of_an_earlier_one() {
    let mut dice = Dice::new(31);
    let (mut seen, mut orders, mut expected) = (0, vec![], vec![]);
    for seed in 0..16 {
        let (size, components, is_lossless) = ([40 + dice.below(400), 40 + dice.below(400)], 3 + seed as usize % 2, seed % 4 == 0);
        let whole = file(seed, size, components, is_lossless);
        let other = file(seed + 100, size, components, is_lossless);
        for _ in 0..4 {
            // (what comes first says at least what the headers do)
            let mut lengths = [0; 2].map(|_| {
                if dice.one_in(3) {
                    whole.len()
                } else {
                    whole.len() * (2 + dice.below(6)) / 8
                }
            });
            lengths.sort_unstable();
            let ([before, _], now) = (lengths, &whole[..lengths[1]]);
            let first = dice.below(4) as u32;
            let record = record_of(&whole[..before], first);
            let another = record_of(&other[..before.min(other.len())], first);
            for then in [first, dice.below(4) as u32] {
                let usual = alone(&wanted(now, then));
                let after = |record: &[u8], bytes: usize| wanted(now, then).after_part(Arc::new(record.to_vec()), bytes);
                for (record, bytes, what) in [
                    (&record[..], before, "its record"),
                    (&record[..dice.below(record.len())], before, "a part of it"),
                    (&record, 0, "a record of no bytes"),
                    (&record, whole.len() + 1, "one of more bytes than there are"),
                    (&another, before, "that of another file"),
                ] {
                    assert!(
                        alone(&after(record, bytes)) == usual,
                        "file {seed}: {} bytes, {then} times halved, after {what}, {before} bytes {first} times",
                        now.len()
                    );
                }
                orders.push(after(&record, before));
                expected.push(usual.clone());
                // its blocks do come from there: another last byte is another sign
                let mut damaged = record.clone();
                damaged[record.len() - 1] ^= 255;
                seen += usize::from(!is_same(&alone(&after(&damaged, before)), &usual));
            }
        }
    }
    assert!(seen > 20, "a sign that changes in the record is seen in {seen} pictures");
    for shop in [Workshop::new(), Workshop::restless()] {
        Arrival::new(&orders).check(&shop, 3, &expected, "after the records of earlier ones");
    }
}

/// A record from a damaged disk: a picture or a refusal, the same one from all, and nothing else.
#[test]
fn damaged_records() {
    let mut dice = Dice::new(12);
    let records: Vec<Vec<u8>> = (0..6)
        .map(|seed| {
            record_of(
                &file(
                    seed,
                    [90 + 61 * seed as usize, 320 - 31 * seed as usize],
                    3 + seed as usize % 2,
                    seed % 3 == 0,
                ),
                0,
            )
        })
        .collect();
    let mut orders = vec![];
    for number in 0..160 {
        let mut record = records[number % records.len()].clone();
        if number % 4 == 0 {
            record.truncate(4 + dice.below(record.len() - 4));
        } else {
            // in its headers, or anywhere
            let end = if number % 4 == 1 { 120 } else { record.len() };
            for _ in 0..1 + dice.below(6) {
                record[4 + dice.below(end - 4)] ^= 1 << dice.below(8);
            }
        }
        orders.push(wanted(&record, dice.below(4) as u32));
    }
    let expected: Vec<Option<Shown>> = orders.iter().map(alone).collect();
    let pictures = expected.iter().flatten().count();
    assert!((20..150).contains(&pictures), "{pictures} pictures");
    for (workers, shop) in [(1, Workshop::new()), (4, Workshop::restless())] {
        Arrival::new(&orders).check(&shop, workers, &expected, "from damaged records");
    }
}

/// The headers of a file are in its record, further on: whoever reads files would find them in one of another version, and make another
/// picture. It counts as no record at all, and as no file.
#[test]
fn a_record_of_another_version_is_refused_by_every_door() {
    let (mut orders, mut expected, mut decoder) = (vec![], vec![], one_picture::Decoder::default());
    for (number, file) in files().iter().enumerate() {
        let (record, usual) = (record_of(file, 0), alone(&wanted(file, 0)));
        // (that of a file with next to nothing in it is the file: it has no version)
        if record == *file {
            continue;
        }
        for version in [0, 1, 3, 255] {
            let mut other = record.clone();
            assert!(std::mem::replace(&mut other[3], version) != version);
            let what = format!("file {number}, version {version}");
            assert!(head(&other).is_none() && useful(&other, 0).is_none(), "{what}");
            assert!(early::File::read(&other).is_none(), "{what}: what to show of it");
            for discard in [0, 1, 4] {
                assert!(alone(&wanted(&other, discard)).is_none(), "{what}: {discard} times halved");
                let alone = decoder.picture(&other, discard, &Limits::default()).map(|(made, _)| made.levels);
                assert!(alone.is_err(), "{what}: {alone:?} on one thread");
            }
            // and nothing is known from it
            let after = wanted(file, 0).after_part(Arc::new(other.clone()), file.len());
            orders.extend([wanted(&other, 0), wanted(&record, 0), after]);
            expected.extend([None, usual.as_ref().map(Shown::picture), usual.clone()]);
        }
        // one of this version is no file either
        assert!(decoder.picture(&record, 0, &Limits::default()).is_err() && early::File::read(&record).is_none());
    }
    assert!(orders.len() > 90, "{} textures", orders.len());
    for (workers, shop) in [(1, Workshop::new()), (4, Workshop::restless())] {
        Arrival::new(&orders).check(&shop, workers, &expected, "with records of other versions");
    }
}

/// The blocks that the smaller size does not have are decoded as ever: only those that it has are known.
#[test]
fn a_record_knows_the_blocks_of_its_size() {
    let file = file(4, [640, 640], 3, false);
    let mut textures = [crate::file::Texture::default(), crate::file::Texture::default()];
    for (discard, texture) in textures.iter_mut().enumerate() {
        crate::one_picture::on_fast_path(&file, discard as u32, texture).expect("a file for the fast path");
    }
    let ([texture, then], mut known) = (textures, vec![]);
    assert!(texture.known(&file, &record_of(&file, 1), &then, &mut known));
    for (number, (block, known)) in texture.blocks().iter().zip(&known).enumerate() {
        assert_eq!(known.is_there(), block.resolution < 5, "block {number}");
    }
}

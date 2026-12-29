//! Records of made-up files, whole and cut, against the files themselves.

use super::*;
use crate::block::{Cell, PLANES};
use crate::file::Block;
use crate::file::tests::writer::{Block as Written, File, write};
use crate::file::tests::{any_blocks, any_file, plain_file, read_in, segment_at};
use crate::record::{START, useful};
use crate::single;
use crate::witness::blocks::Dice;

/// The dense form of each block that the texture lists.
fn forms(texture: &Texture, file: &[u8]) -> Vec<Vec<u8>> {
    let (mut machine, mut cell) = (single::Decoder::new(), Cell::default());
    let mut form = |block| {
        let job = texture.job(file, block, &mut cell);
        // SAFETY: the cell is there until the block is over.
        let map = unsafe { machine.block(&job) }.expect("the reader lists what a machine takes");
        let mut form = Vec::new();
        assert!(samples::write(&cell, map, &mut form));
        form
    };
    (0..texture.blocks().len()).map(&mut form).collect()
}

fn record_of(texture: &Texture, file: &[u8]) -> Option<Vec<u8>> {
    let forms = forms(texture, file);
    texture.record(file, |block| &forms[block])
}

/// All that a header says, but where its packets are.
fn said(header: &Header) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        [header.width, header.height, header.components, header.levels, header.layers],
        [header.is_by_resolution, header.lossless, header.has_colour_transform],
        header.quantiser.clone(),
    )
}

/// Its component, its resolution, its band, its row and its column.
fn place(block: &Block) -> [usize; 5] {
    let [component, resolution, band] = [block.component, block.resolution, block.band].map(usize::from);
    [component, resolution, band, block.row.into(), block.column.into()]
}

/// All that the strips are made of, whatever the bytes were: what the picture is, then the blocks with their samples, by their places.
fn picture(texture: &Texture, form: &dyn Fn(usize) -> Vec<u8>) -> impl PartialEq + std::fmt::Debug + use<> {
    let as_strips_see_it = |(number, &block): (usize, &Block)| {
        // (coded, a block has another length and other passes)
        let block = Block {
            at: 0,
            length: 0,
            is_joined: false,
            passes: 0,
            ..block
        };
        (block, form(number))
    };
    let mut blocks: Vec<_> = texture.blocks().iter().enumerate().map(as_strips_see_it).collect();
    blocks.sort_by_key(|(block, _)| place(block));
    let shape = &texture.layout.shape;
    (
        [shape.width, shape.height, shape.components, shape.levels],
        [shape.lossless, shape.has_colour_transform, texture.is_complete()],
        (shape.steps.clone(), texture.discard()),
        texture.strips().to_vec(),
        blocks,
    )
}

/// Any beginning of a file that says where its first packet is, or all of it.
fn any_beginning(file: &File, dice: &mut Dice) -> usize {
    if dice.one_in(2) {
        file.bytes.len()
    } else {
        file.start + dice.below(file.bytes.len() - file.start + 1)
    }
}

#[test]
fn a_record_gives_what_the_file_gave_at_every_size_that_it_holds() {
    let mut dice = Dice::new(21);
    let (mut texture, mut again, mut complete) = (Texture::default(), Texture::default(), 0);
    for n in 0..150 {
        let (header, _, file) = any_file(&mut dice, if n % 10 == 0 { 700 } else { 150 });
        let bytes = &file.bytes[..any_beginning(&file, &mut dice)];
        let finest = dice.below(header.levels + 1).min(dice.below(4));
        read_in(&mut texture, bytes, finest).expect("a good file");
        let record = record_of(&texture, bytes).expect("a record");
        let head = record::head(&record).expect("the start of a record");
        if record == bytes {
            continue;
        }
        assert_eq!(
            (head.width, head.height, head.components, head.discard, head.complete),
            (header.width, header.height, header.components, finest, texture.is_complete())
        );
        complete += usize::from(head.complete);
        let mut last = record.len();
        for discard in finest..=header.levels + 1 {
            // what the start says is enough
            let length = useful(&record[..record.len().min(START)], discard).expect("a size that it holds");
            assert!(length <= last && (discard > finest || length == last));
            last = length;
            let record = &record[..length];
            again.read_record(record, discard).expect("a record of ours");
            read_in(&mut texture, bytes, discard).expect("a good file");
            let forms = forms(&texture, bytes);
            assert_eq!(
                picture(&again, &|block| again.kept(record, block).expect("it is there").to_vec()),
                picture(&texture, &|block| forms[block].clone()),
                "{discard} times halved, {header:?}"
            );
            assert!(again.is_record && !texture.is_record);
            assert_eq!(again.record(record, |_| &[1]), None, "a record of a record");
            // a byte less is not
            let refused = again.read_record(&record[..length - 1], discard);
            assert_eq!(refused, Err(DAMAGED));
            assert!(again.blocks().is_empty() && again.size() == 0);
        }
        if finest > 0 {
            let refused = again.read_record(&record, finest - 1);
            assert_eq!(refused, Err(Refusal("a finer picture than the record has")));
            assert_eq!(useful(&record, finest - 1), None);
        }
        // its headers say what those of the file say, also what a record needs no more
        let start = Start::read(&record).expect("the start of a record");
        let read = |stream: Result<Codestream, _>| said(&Header::of(&stream.expect("good headers")).expect("for the fast path"));
        assert_eq!(
            read(Codestream::read_main_header(&record[start.head()])),
            read(Codestream::read(bytes))
        );
    }
    assert!(complete > 60, "{complete} records of complete pictures");
}

/// A picture takes from the record of an earlier one of its file the blocks that were whole then, whatever the sizes of the two and however
/// much of the file there was each time; and nothing from that of another file.
#[test]
fn a_picture_finds_the_blocks_that_an_earlier_one_has_left() {
    let mut dice = Dice::new(24);
    let ([mut then, mut other, mut texture], mut known) = ([0; 3].map(|_| Texture::default()), Vec::new());
    let (mut found, mut in_cut_resolutions, mut told_apart, mut more_was_whole) = (0, 0, 0, 0);
    for n in 0..600 {
        let (header, mut blocks, file) = any_file(&mut dice, if n % 10 == 0 { 700 } else { 200 });
        let mut lengths = [0; 2].map(|_| any_beginning(&file, &mut dice));
        lengths.sort_unstable();
        let [before, now] = lengths.map(|length| &file.bytes[..length]);
        let [first, second] = [0; 2].map(|_| dice.below(header.levels + 1));
        read_in(&mut then, before, first).expect("a good file");
        read_in(&mut texture, now, second).expect("a good file");
        let record = record_of(&then, before).expect("a record");
        if record == before {
            assert!(!texture.known(now, &record, &then, &mut known) && known.is_empty());
            continue;
        }
        // (one that was read for another size says nothing, nor one of which more was whole)
        if header.levels > 0 {
            read_in(&mut other, before, (first + 1) % (header.levels + 1)).expect("a good file");
            assert!(!texture.known(now, &record, &other, &mut known) && known.is_empty());
        }
        read_in(&mut other, now, first).expect("a good file");
        if other.packets.whole_resolutions > then.packets.whole_resolutions {
            assert!(!texture.known(now, &record, &other, &mut known) && known.is_empty());
            more_was_whole += 1;
        }
        assert!(
            texture.known(now, &record, &then, &mut known),
            "the record of the same file, {header:?}"
        );
        assert_eq!(known.len(), texture.blocks().len());
        for (n, (known, form)) in known.iter().zip(forms(&texture, now)).enumerate() {
            let block = &texture.blocks()[n];
            let earlier = then.blocks().iter().position(|earlier| place(earlier) == place(block));
            let was_whole = earlier
                .is_some_and(|earlier| then.blocks()[earlier].passes == block.passes && then.data(before, earlier) == texture.data(now, n));
            assert_eq!(known.of(&record), was_whole.then_some(&form[..]), "block {n}, {header:?}");
            assert_eq!(known.is_there(), was_whole);
            found += usize::from(was_whole);
            in_cut_resolutions += usize::from(was_whole && usize::from(block.resolution) >= then.packets.whole_resolutions);
        }

        // the same file but for the bit-planes of a block that would have been found
        let is_it = |block: &Block, w: &Written| [w.component, w.band.resolution, w.band.kind, w.row, w.column] == place(block);
        let whole = then.packets.whole_resolutions.min(texture.layout.shape.levels + 1);
        let in_both = then
            .blocks()
            .iter()
            .filter(|block| usize::from(block.resolution) < whole && block.planes > 1);
        let changed = in_both
            .max_by_key(|block| block.planes)
            .and_then(|block| blocks.iter().position(|written| is_it(block, written)));
        if let Some(changed) = changed {
            let block = &mut blocks[changed];
            block.planes -= 1;
            block.layers = vec![(0, Vec::new()); header.layers];
            block.layers[0].0 = 1;
            let changed = write(&header, &blocks, &mut dice).bytes;
            read_in(&mut other, &changed, first).expect("a good file");
            read_in(&mut texture, &changed, second).expect("a good file");
            assert!(
                !texture.known(&changed, &record, &other, &mut known) && known.is_empty(),
                "another picture, {header:?}"
            );
            told_apart += 1;
        }
    }
    assert!(
        found > 1000 && in_cut_resolutions > 300 && told_apart > 60 && more_was_whole > 60,
        "{found} found, {in_cut_resolutions} in resolutions that were not whole; {told_apart} files told apart, {more_was_whole} beginnings"
    );
}

/// Nor from the record of a file that has other headers, though its blocks are the same.
#[test]
fn a_record_is_that_of_a_file_with_the_same_headers() {
    let (mut dice, [mut then, mut texture], mut known) = (Dice::new(26), [0; 2].map(|_| Texture::default()), Vec::new());
    let mut header = plain_file(false).0;
    let blocks = any_blocks(&header, &mut dice);
    let files = [0, 1].map(|mantissa| {
        header.steps[6].1 = mantissa;
        let mut file = write(&header, &blocks, &mut dice).bytes;
        // (whole, it might be its own record)
        file.pop();
        file
    });
    let records = [0, 1].map(|n| {
        read_in(&mut then, &files[n], 1).expect("a good file");
        record_of(&then, &files[n]).expect("a record")
    });
    for (number, record) in records.iter().enumerate() {
        read_in(&mut then, &files[0], 1).expect("a good file");
        read_in(&mut texture, &files[0], 0).expect("a good file");
        assert_eq!(texture.known(&files[0], record, &then, &mut known), number == 0);
    }
}

/// A table says of each block what the strips can take: a length and planes that a block may have, or neither.
#[test]
fn a_table_says_what_a_block_may_be() {
    let (header, file) = plain_file(false);
    let mut texture = Texture::default();
    // (whole, it would be its own record)
    let file = &file.bytes[..file.bytes.len() - 1];
    read_in(&mut texture, file, 0).expect("the start of a good file");
    let record = record_of(&texture, file).expect("a record");
    let start = Start::read(&record).expect("the start of a record");
    let most_planes = texture.grid.of_resolution(0)[0].most_planes;
    // the first place of the first table, one block in each component, with a form of so many bytes and so many planes
    let mut read = |length: usize, planes: u8| {
        let entry = start.head().end;
        let (first, form) = (
            read_entry(record[entry..].first_chunk().unwrap()).0,
            entry + ENTRY * header.components,
        );
        let mut start = start;
        for end in &mut start.ends[..start.held] {
            *end = *end + length as u32 - first as u32;
        }
        let mut record = [&record[..form], &vec![1; length], &record[form + first..]].concat();
        record[entry..][..2].copy_from_slice(&(length as u16).to_le_bytes());
        record[entry + 2] = planes;
        start.write(&mut record);
        texture.read_record(&record, 0)
    };
    for (length, planes) in [(0, 0), (1, 1), (samples::MOST, most_planes)] {
        assert_eq!(read(length, planes), Ok(()), "{length} bytes, {planes} planes");
    }
    for (length, planes) in [(0, 1), (1, 0), (samples::MOST + 1, 1), (1, most_planes + 1)] {
        assert_eq!(read(length, planes), Err(DAMAGED), "{length} bytes, {planes} planes");
    }
    // nor has it more resolutions than its headers say, or fewer
    for discard in 1..3 {
        let mut other = record.clone();
        Start { discard, ..start }.write(&mut other);
        assert_eq!(texture.read_record(&other, header.levels), Err(DAMAGED));
    }
}

/// Whatever the bytes, the strips get what they can take, or nothing.
#[test]
fn a_damaged_record_is_refused_or_makes_sense() {
    let mut dice = Dice::new(23);
    let (mut texture, mut larger, mut known, mut taken) = (Texture::default(), Texture::default(), Vec::new(), [0; 2]);
    for _ in 0..150 {
        let (header, _, file) = any_file(&mut dice, 150);
        let finest = dice.below(header.levels + 1).min(1);
        read_in(&mut texture, &file.bytes, finest).expect("a good file");
        let record = record_of(&texture, &file.bytes).expect("a record");
        read_in(&mut larger, &file.bytes, 0).expect("a good file");
        for _ in 0..30 {
            let mut record = record.clone();
            for _ in 0..1 + dice.below(2) {
                // most of the damage in what comes before the blocks
                let reach = if dice.one_in(4) { record.len() } else { record.len().min(START) };
                let at = dice.below(reach);
                match dice.below(4) {
                    0 => record.truncate(at + 1),
                    1 => record[at] = dice.bits() as u8,
                    2 => record[at] ^= 1 << dice.below(8),
                    _ => record[at] = record[at].wrapping_add(1),
                }
            }
            let read = texture.read_record(&record, finest + dice.below(3));
            taken[usize::from(read.is_ok())] += 1;
            assert!(read.is_ok() || texture.blocks().is_empty());
            for (n, block) in texture.blocks().iter().enumerate() {
                let form = texture.kept(&record, n).expect("within the record");
                assert!((1..=samples::MOST).contains(&form.len()) && (1..=PLANES).contains(&block.planes.into()));
            }
            read_in(&mut texture, &file.bytes, finest).expect("a good file");
            larger.known(&file.bytes, &record, &texture, &mut known);
            assert!(known.iter().all(|known| !known.is_there() || known.of(&record).is_some()));
        }
    }
    assert!(taken.iter().all(|&count| count > 500), "refused and taken: {taken:?}");
}

/// A whole file that is shorter than its record, and quick to decode, is kept as it is: it gives every size.
#[test]
fn a_file_that_holds_next_to_nothing_is_its_own_record() {
    let mut dice = Dice::new(24);
    let mut header = plain_file(false).0;
    (header.width, header.height) = (512, 512);
    let mut blocks = header.blocks();
    blocks[0].layers[0] = (1, vec![1, 2, 3]);
    let file = loop {
        let file = write(&header, &blocks, &mut dice);
        // (in one part, of a length that its header tells)
        if file.is_plain {
            break file.bytes;
        }
    };
    let (mut texture, mut again) = (Texture::default(), Texture::default());
    for discard in 0..=1 {
        read_in(&mut texture, &file, discard).expect("a good file");
        let record = record_of(&texture, &file).expect("a record");
        assert!(record == file, "{} bytes for {}", record.len(), file.len());
        assert_eq!(again.read_record(&record, discard), Err(DAMAGED), "it is a file");

        // cut, it does not say everything
        let cut = &file[..file.len() - 1];
        read_in(&mut texture, cut, discard).expect("the start of a good file");
        assert_ne!(record_of(&texture, cut).expect("a record"), cut);
        // and blocks of many passes take longer to decode than to read, however short they are
        let mut slow = blocks.clone();
        for block in slow.iter_mut().take(20) {
            block.planes = 8;
            block.layers[0] = (22, (0..120).map(|_| dice.bits() as u8).collect());
        }
        let slow = write(&header, &slow, &mut dice).bytes;
        read_in(&mut texture, &slow, discard).expect("a good file");
        let record = record_of(&texture, &slow).expect("a record");
        assert!(
            record.len() > slow.len() && record != slow,
            "{} bytes for {}",
            record.len(),
            slow.len()
        );
    }
}

/// But not if its record is shorter: a comment may take more than the picture.
#[test]
fn a_file_is_not_its_own_record_if_that_one_is_shorter() {
    let mut header = plain_file(false).0;
    (header.width, header.height, header.components, header.levels) = (64, 64, 1, 0);
    (header.has_colour_transform, header.steps) = (false, vec![(9, 0)]);
    let mut dice = Dice::new(27);
    let file = loop {
        let file = write(&header, &header.blocks(), &mut dice);
        if file.is_plain {
            break file.bytes;
        }
    };
    let at = segment_at(&file, SOT as u8) - 4;
    let comment = [&[0xFF, 0x64, 0, 152][..], &[1; 150]].concat();
    let file = [&file[..at], &comment, &file[at..]].concat();
    assert!(record::whole(&file));
    let mut texture = Texture::default();
    read_in(&mut texture, &file, 0).expect("a good file");
    let record = record_of(&texture, &file).expect("a record");
    assert!(record.len() < file.len(), "{} bytes for {}", record.len(), file.len());
    assert_eq!(texture.read_record(&record, 0), Ok(()));
}

#[test]
fn there_is_no_record_of_what_could_not_be_read_again() {
    let (_, File { bytes: file, .. }) = plain_file(false);
    let mut texture = Texture::default();
    read_in(&mut texture, &file, 0).expect("a good file");
    let (right, long) = (forms(&texture, &file), vec![0; samples::MOST + 1]);
    assert!(texture.record(&file, |block| &right[block]).is_some());
    for wrong in [&[][..], &long] {
        assert_eq!(texture.record(&file, |block| if block == 1 { wrong } else { &right[block] }), None);
    }
    assert_eq!(Texture::default().record(&file, |_| &[1]), None, "of nothing");

    // a picture is not to be far larger than what its bytes explain, and a record may have fewer than the file
    let mut dice = Dice::new(25);
    let mut header = plain_file(false).0;
    (header.width, header.height, header.components, header.levels) = (5000, 5000, 5, 1);
    header.steps.truncate(4);
    let mut blocks = header.blocks();
    for block in blocks.iter_mut().take(24) {
        block.layers[0] = (1, vec![0; 4095]);
    }
    let file = write(&header, &blocks, &mut dice).bytes;
    read_in(&mut texture, &file, 0).expect("a file of so many bytes");
    assert_eq!(texture.record(&file, |_| &[1]), None);
    read_in(&mut texture, &file, 1).expect("a file of so many bytes");
    let half = texture.record(&file, |_| &[1]).expect("this size has enough");
    assert_eq!(Texture::default().read_record(&half, 1), Ok(()));
}

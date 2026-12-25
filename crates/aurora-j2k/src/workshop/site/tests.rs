//! A texture that is opened, step by step.

use super::super::asked::To;
use super::super::order::Order;
use super::super::stock::STOCK;
use super::super::tests::{file, order, plain_file, rare, record_of, wanted};
use super::*;
use crate::file::tests::writer::{Header, write};
use crate::picture::{Error, Mip};
use crate::single;
use crate::witness::blocks::Dice;

/// A place where that texture is open.
fn opened(asked: &Asked, bounds: Bounds, tools: &mut Tools) -> Result<Box<Site>, Stop> {
    let mut site = STOCK.site();
    site.open(asked, bounds, tools).map(|()| site)
}

fn asked(order: Order) -> Asked {
    Asked::new(order, To::Source(0), 1)
}

/// Decodes all its blocks.
fn decode_all(site: &Site, tools: &mut Tools) {
    while let Some(block) = site.take() {
        // SAFETY: the texture is held here.
        let job = unsafe { site.job(block) };
        let map = site.at_hand(block, &job, tools).or_else(|| {
            let out = site.cell(block, &mut tools.cells);
            // SAFETY: the cell is this block's.
            unsafe { tools.one.block(&Job { out, ..job }) }
        });
        site.end_block(block, map.expect("a good block"), tools);
    }
}

/// (A place goes back empty.)
fn put_back(mut site: Box<Site>, tools: &mut Tools) {
    site.clear(&mut tools.cells);
    STOCK.put_site(site);
}

#[test]
fn what_takes_too_much_has_to_wait() {
    let (file, mut tools) = (file(1, [200, 100], 3, false), Tools::new(&STOCK));
    let few_texels = Bounds {
        texels: 19_999,
        ..Bounds::USUAL
    };
    let enough = Bounds {
        texels: 20_000,
        ..Bounds::USUAL
    };
    let little_memory = Bounds {
        memory: 0,
        ..Bounds::USUAL
    };
    let (rare, record) = (rare(&file), record_of(&file, 0));
    for (bytes, bounds, has_to_wait) in [
        (&file, few_texels, true),
        (&record, few_texels, true),
        (&rare, few_texels, true),
        (&file, enough, false),
        (&record, enough, false),
        (&rare, enough, false),
        // (the fast path takes no more than its textures need)
        (&file, little_memory, false),
        (&rare, little_memory, true),
        (&rare, Bounds::MOST, false),
    ] {
        match opened(&asked(order(bytes)), bounds, &mut tools) {
            Ok(site) => {
                assert!(!has_to_wait);
                put_back(site, &mut tools);
            }
            Err(Stop::Later) => assert!(has_to_wait),
            Err(Stop::Never(error)) => panic!("{error:?}"),
        }
    }
    // once it is its turn, too little is too little
    let last = Asked {
        is_late: true,
        ..asked(order(&rare))
    };
    assert!(matches!(
        opened(&last, little_memory, &mut tools),
        Err(Stop::Never(Error::TooLarge))
    ));
}

/// A texture on the board that goes before all the others does so until its last block is taken, or until nobody can go on with it.
#[test]
fn a_rush_ends_with_the_last_block() {
    let (asked, mut tools) = (asked(order(&file(1, [200, 200], 3, false))), Tools::new(&STOCK));
    let signals = Arc::new(Signals::default());
    let rush = || signals.rush.load(Relaxed);
    let shared = |tools: &mut Tools| {
        let mut site = opened(&asked, Bounds::USUAL, tools).unwrap_or_else(|_| panic!("a good file"));
        site.share(&signals, true, 7);
        assert!(site.is_rush() && site.is_shared() && rush() == 1);
        site
    };
    let site = shared(&mut tools);
    let blocks = site.load().blocks;
    for left in (0..blocks).rev() {
        assert_eq!(rush(), 1, "{left} blocks are left");
        assert!(site.take().is_some());
    }
    assert!(site.take().is_none() && !site.has_blocks() && rush() == 0);
    put_back(site, &mut tools);
    let site = shared(&mut tools);
    assert!(site.give_up() && !site.give_up() && rush() == 0, "one says so");
    put_back(site, &mut tools);
    let site = shared(&mut tools);
    put_back(site, &mut tools);
    assert_eq!(rush(), 0, "it is gone");
}

/// The samples of a cell. (Squares of 8 x 8 that are all zero need not be written: the map says which are.)
fn samples(cell: &Cell, map: u64) -> Vec<i16> {
    let is_written = |place: usize| map >> (place / 512 * 8 + place % 64 / 8) & 1 == 1;
    let sample = |(place, &sample): (usize, &i16)| if is_written(place) { sample } else { 0 };
    cell.0.iter().enumerate().map(sample).collect()
}

/// The blocks that the record of a smaller size has are those that the decoder makes; the others are not at hand.
#[test]
fn what_is_at_hand_is_what_the_decoder_makes() {
    let (file, mut tools) = (file(4, [300, 420], 3, false), Tools::new(&STOCK));
    let record = Arc::new(record_of(&file, 1));
    let after = |bytes: usize| asked(order(&file).after_part(record.clone(), bytes));
    let mut site = opened(&after(file.len()), Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
    let (mut single, mut cell) = (single::Decoder::new(), Box::new(Cell([0; 4096])));
    let (mut at_hand, mut others) = (0, 0);
    for (number, block) in site.texture.blocks().iter().enumerate() {
        let number = number as u32;
        // SAFETY: the texture is held here.
        let job = unsafe { site.job(number) };
        assert_eq!(site.known_form(number).is_some(), block.resolution < 5);
        let Some(map) = site.at_hand(number, &job, &mut tools) else {
            others += 1;
            continue;
        };
        at_hand += 1;
        // SAFETY: the cell is this block's.
        let decoded = unsafe { single.block(&Job { out: &mut *cell, ..job }) }.expect("a good block");
        // SAFETY: it has just been written.
        let own = unsafe { &*site.places.cell(number) };
        assert!(samples(own, map) == samples(&cell, decoded), "block {number}");
    }
    assert!(at_hand > 10 && others > 10, "{at_hand} at hand, {others} not");
    // the next texture there finds none of them, if its own record tells it nothing
    site.clear(&mut tools.cells);
    let is_open = site.open(&after(file.len() + 1), Bounds::USUAL, &mut tools).is_ok();
    assert!(is_open && (0..at_hand + others).all(|block| site.known_form(block).is_none()));
    put_back(site, &mut tools);
}

/// A block whose form nobody can read is decoded, and has no cell until then.
#[test]
fn a_form_that_nobody_can_read_costs_no_cell() {
    let (file, mut tools) = (file(4, [300, 420], 3, false), Tools::new(&STOCK));
    let mut record = record_of(&file, 1);
    let mut known = 0;
    for is_damaged in [false, true] {
        let after = asked(order(&file).after_part(Arc::new(record.clone()), file.len()));
        let mut site = opened(&after, Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
        let start = after
            .earlier
            .as_ref()
            .map(|(record, _)| record.bytes().as_ptr().addr())
            .expect("a record");
        for block in 0..site.load().blocks as u32 {
            let Some(form) = site.known_form(block) else { continue };
            if is_damaged {
                // SAFETY: the texture is held here.
                let job = unsafe { site.job(block) };
                assert!(site.at_hand(block, &job, &mut tools).is_none() && site.places.are_empty());
                known += 1;
            } else {
                // (there are three forms, from 0 up)
                record[form.as_ptr().addr() - start] |= 3;
            }
        }
        put_back(site, &mut tools);
    }
    assert!(known > 10, "{known} blocks");
}

/// Nobody gets a picture before its last piece is over, and by then no block has a cell.
#[test]
fn a_picture_is_there_once_all_is_over() {
    let (file, mut tools) = (file(2, [300, 200], 3, false), Tools::new(&STOCK));
    let mut site = opened(&asked(wanted(&file, 0)), Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
    decode_all(&site, &mut tools);
    let mut pieces = 1;
    while !site.make(site.claim().expect("a piece is ready until all are over"), &mut tools) {
        assert!(site.picture().is_none(), "after {pieces} pieces");
        pieces += 1;
    }
    assert!(
        pieces > 8 && site.picture().is_some_and(|picture| picture.packed.is_some()),
        "{pieces} pieces"
    );
    assert!(site.places.are_empty());
    put_back(site, &mut tools);
}

/// The coarsest samples of a picture may be more than its colours take, and the picture itself be right. It leaves no record, for its
/// smaller sizes are not for the fast path; and the next one in its place leaves one.
/// Neither the fast path nor the general decoder has a word to say on a record of another version, nor the general one on any.
#[test]
fn a_record_of_another_version_is_never_opened() {
    let mut tools = Tools::new(&STOCK);
    for (seed, size) in [[300, 280], [64, 64], [513, 130]].into_iter().enumerate() {
        let mut record = record_of(&file(seed as u64, size, 1 + seed, seed == 1), 0);
        let mut open = |record: &[u8], by_general: bool| {
            let asked = Asked {
                by_general,
                ..asked(order(record))
            };
            opened(&asked, Bounds::MOST, &mut tools).err()
        };
        assert_eq!(open(&record, false), None);
        let not_whole = Stop::Never(Error::Damaged("a record that is not whole"));
        assert_eq!(open(&record, true), Some(not_whole));
        for version in [0, 1, 3, 255] {
            record[3] = version;
            for by_general in [false, true] {
                let other = Stop::Never(Error::Damaged("a record of another version"));
                assert_eq!(open(&record, by_general), Some(other), "{size:?}, version {version}, {by_general}");
            }
        }
    }
}

#[test]
fn a_record_is_for_all_the_smaller_sizes() {
    let (mut dice, mut tools) = (Dice::new(6), Tools::new(&STOCK));
    let header = Header {
        width: 64,
        height: 64,
        components: 3,
        levels: 1,
        layers: 1,
        is_by_resolution: false,
        lossless: true,
        has_colour_transform: true,
        guard_bits: 2,
        steps: vec![(13, 0); 4],
        is_derived: false,
        is_terse: true,
    };
    let mut blocks = header.blocks();
    let coarsest = blocks
        .iter_mut()
        .find(|block| (block.component, block.band.resolution) == (1, 0))
        .expect("each component has one");
    // up to 2^14 by its planes; and 3/4 of it in the only pass that is there
    coarsest.planes = 14;
    coarsest.layers[0] = (1, (0..40).map(|_| dice.bits() as u8).collect());
    let narrow = write(&header, &blocks, &mut dice).bytes;
    let usual = file(2, [300, 200], 3, false);
    let mut site = STOCK.site();
    for (bytes, has_record) in [(&usual, true), (&narrow, false), (&usual, true)] {
        let is_open = site.open(&asked(wanted(bytes, 0)), Bounds::USUAL, &mut tools).is_ok();
        assert!(is_open && site.way == Way::File);
        decode_all(&site, &mut tools);
        while !site.make(site.claim().expect("a piece is ready until all are over"), &mut tools) {}
        assert!(!site.is_broken(), "the picture is right");
        assert_eq!(site.keeping.take().is_some(), has_record);
        site.clear(&mut tools.cells);
    }
    STOCK.put_site(site);
}

/// Nothing of a texture that was left in the middle is there for the next one.
#[test]
fn a_place_is_left_empty() {
    let mut tools = Tools::new(&STOCK);
    let mut site =
        opened(&asked(order(&file(2, [300, 200], 3, false))), Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
    let block = site.take().expect("its first block");
    site.cell(block, &mut tools.cells);
    assert!(site.has_blocks() && !site.places.are_empty());
    site.clear(&mut tools.cells);
    assert!(!site.has_blocks() && site.load().blocks == 0 && site.places.are_empty());
    STOCK.put_site(site);
}

/// The packs of a large picture that blocks probably harm wait until the small levels are over; those of any other one do not.
#[test]
fn the_packs_of_a_doubtful_picture_wait() {
    let (mut dice, mut tools) = (Dice::new(5), Tools::new(&STOCK));
    for ([width, height], is_noise, has_to_wait) in [([512, 256], true, true), ([512, 256], false, false), ([256, 256], true, false)] {
        let levels = [Mip { width, height, start: 0 }];
        let texel = |place: usize, dice: &mut Dice| {
            let grey = if is_noise {
                dice.bits() as u32
            } else {
                (place % width / 4) as u32 * 0x01_0101
            };
            (grey | 0xFF00_0000).to_le_bytes()
        };
        let texels: Vec<u8> = (0..width * height).flat_map(|place| texel(place, &mut dice)).collect();
        let (mut pixels, mut packs) = (Pixels::default(), Packs::default());
        pixels.set_made(levels.to_vec(), texels);
        packs.set(&levels, 1);
        // SAFETY: the picture is made.
        let may_go = unsafe { packs.may_go(0, 0..height, &pixels, true, &mut tools.keep) };
        assert_eq!(
            (may_go, packs.is_held(0)),
            (!has_to_wait, has_to_wait),
            "{width} x {height}, noise: {is_noise}"
        );
    }
}

/// It never will be whole, nobody makes anything of it any more, and the thread goes on.
#[test]
fn a_piece_that_panics_ends_its_texture() {
    let mut tools = Tools::new(&STOCK);
    let site = opened(&asked(order(&rare(&file(2, [300, 200], 3, false)))), Bounds::USUAL, &mut tools);
    let site = site.unwrap_or_else(|_| panic!("a good file"));
    assert!(site.make(usize::MAX, &mut tools) && site.is_broken(), "there is no such piece");
    while let Some(piece) = site.claim() {
        assert!(!site.make(piece, &mut tools), "somebody has said so already");
    }
    // SAFETY: nobody writes there.
    assert!(site.picture().is_none() && unsafe { site.packs.bytes(1) }.is_none());
    put_back(site, &mut tools);
}

/// A file and its record tell the same single colour, and the general decoder leaves it to the pixels.
#[test]
fn a_file_and_its_record_have_the_same_colour() {
    let mut tools = Tools::new(&STOCK);
    let colour = [31, 200, 7];
    let bytes = plain_file([128, 64], &colour, true);
    for (bytes, is_told) in [(bytes.clone(), true), (record_of(&bytes, 0), true), (rare(&bytes), false)] {
        let site = opened(&asked(order(&bytes)), Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
        assert_eq!(
            (site.one_colour.get().copied(), site.is_made()),
            (is_told.then_some([31, 200, 7, 255]), is_told)
        );
        put_back(site, &mut tools);
    }
}

/// The memory of a large picture is there for the others as soon as it is gone, however long its place waits for the next texture.
#[test]
fn a_place_keeps_no_large_picture() {
    let mut tools = Tools::new(&STOCK);
    for (size, stays) in [([256, 64], false), ([32, 32], true)] {
        let bytes = plain_file(size, &[31, 200, 7], true);
        let mut site = opened(&asked(order(&bytes)), Bounds::USUAL, &mut tools).unwrap_or_else(|_| panic!("a good file"));
        assert!(site.is_made());
        site.clear(&mut tools.cells);
        // SAFETY: nobody writes there.
        assert_eq!(unsafe { site.pixels.bytes(1) }.is_some(), stays, "{size:?}");
        STOCK.put_site(site);
    }
}

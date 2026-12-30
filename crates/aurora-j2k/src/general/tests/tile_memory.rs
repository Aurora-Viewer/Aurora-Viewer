//! The memory that the packets of a tile take while they are read, noted, kept half-way and followed again: never more than they are given,
//! however little that is.

use super::counting::cost;
use super::maker::bits::{BitWriter, TagTree};
use super::maker::by_hand::{Brought, Header, RowOfBlocks, blocks_of, full_blocks, hollow_blocks, part};
use super::maker::codestream::{EOC, segment};
use super::steps::{many_components, with_packets};
use crate::codestream::Codestream;
use crate::general::memory::{empty, grow, held};
use crate::general::packets::{Outcome, Packets, Request};
use crate::general::purse::Purse;
use crate::general::{Progress, repair};
use crate::picture::{Error, was_short};
use crate::witness::blocks::Dice;

/// All that the decoder does with the packets of a tile, whatever its headers are worth.
fn read_in_every_way(packets: &mut Packets, request: &Request) -> Result<(), Error> {
    let purse = &mut Purse::with(u64::MAX);
    let is_all = |outcome: Outcome| if outcome.lacks_memory { Err(Error::TooLarge) } else { Ok(()) };
    packets.read(request, purse)?;
    is_all(packets.trace(request, purse))?;
    let half_way = packets.headers.len() as u32 / 2;
    if !packets.keep(half_way, request, purse) {
        return Err(Error::TooLarge);
    }
    is_all(packets.guess_on(request, purse))
}

/// The packets of some layers over `across` x `down` blocks, of which one in a hundred is in use from the first one on.
pub fn few_blocks(across: usize, down: usize, layers: usize) -> Vec<u8> {
    let mut dice = Dice::new(1);
    let first_layers: Vec<u32> = (0..across * down).map(|_| if dice.one_in(100) { 0 } else { u32::MAX }).collect();
    let (mut inclusion, mut empty_planes) = (TagTree::new(across, &first_layers), TagTree::new(across, &vec![2; across * down]));
    let mut packets = vec![];
    for layer in 0..layers {
        let mut bits = BitWriter::default();
        bits.put(1);
        let mut brought = 0;
        for (index, &first) in first_layers.iter().enumerate() {
            let place = (index % across, index / across);
            if first == 0 && layer > 0 {
                bits.put(1);
            } else {
                inclusion.tell(&mut bits, place, layer as u32 + 1);
            }
            if first == 0 {
                if layer == 0 {
                    empty_planes.tell(&mut bits, place, u32::MAX);
                }
                // one pass, lengths of three bits, one byte
                bits.number(0b00001, 5);
                brought += 1;
            }
        }
        packets.extend(bits.end_header());
        packets.resize(packets.len() + brought, 0x5A);
    }
    packets
}

/// Files whose tile asks for much of one thing each: what it is, the file, and the megabytes that are enough for it.
fn greedy_tiles() -> Vec<(&'static str, Vec<u8>, usize)> {
    let one = |width: u32, height: u32| Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        ..Header::of_one_tile(width, height)
    };
    let mut files = vec![];
    // the parts of a tile are put together
    let header = Header {
        precinct: Some(5),
        ..one(1024, 1024)
    };
    let mut file = header.start();
    let packets = full_blocks(8, 8, 1);
    (0..64).for_each(|number| part(&mut file, 0, number, &[], &packets.repeat(16)));
    files.push(("bytes in many parts", file, 3));
    // beside what is listed for each resolution
    let (_, mut file) = many_components(16_384, 4, 2);
    let packet = blocks_of(&[0x5A; 8 << 20], 1, 1, 1, 1);
    part(&mut file, 0, 0, &[], &packet[..1 << 20]);
    part(&mut file, 0, 1, &[], &packet[1 << 20..]);
    files.push(("80000 resolutions, and one block in two parts", file, 48));
    // and so are their packed headers
    let mut packed = vec![];
    (0..2).for_each(|number: u8| segment(&mut packed, 0xFF61, &[&[number][..], &[0; 40_000]].concat()));
    let header = Header {
        precinct: Some(1),
        ..one(550, 550)
    };
    let mut file = header.start();
    part(&mut file, 0, 0, &packed, &[]);
    files.push(("packed headers", file, 4));
    files.push(("a precinct for each byte", header.file(&[0; 75_625]), 4));
    let packet = full_blocks(1, 1, 1);
    files.push(("precincts that are all open", header.file(&packet.repeat(75_625)), 14));
    let header = Header {
        precinct: Some(1),
        ..one(1 << 16, 1 << 14)
    };
    files.push(("precincts far apart", header.file(&packet.repeat(5000)), 2));
    files.push(("a block for each byte", one(1024, 1024).file(&full_blocks(256, 256, 1)), 2));
    let packet = blocks_of(&[0x5A; 7], 256, 256, 1, 109);
    files.push(("blocks of many passes", one(1024, 1024).file(&packet), 2));
    // the pictures are made of four components: of a fifth one, a proof has the lengths of the pieces
    let header = Header {
        components: 5,
        block_style: 4,
        guard_bits: 7,
        depth: 28,
        ..one(256, 256)
    };
    let packets = [&[0; 4][..], &hollow_blocks(64, 64, 1, 100)].concat();
    files.push(("a piece for each pass, of no use to the picture", header.file(&packets), 2));
    // (lengths of two bytes after one of a single byte: the last one never fits in a list that has room for one byte more)
    let brings: Vec<Brought> = (0..64)
        .map(|block| {
            let length = |pass: usize| if block + pass == 0 { 5 } else { 130 };
            (0..100).map(|pass| (1, &[0x5A; 130][..length(pass)])).collect()
        })
        .collect();
    let (packet, body) = RowOfBlocks::new(&[(0, 0); 64]).packet(&brings);
    let header = Header {
        components: 5,
        block_style: 4,
        guard_bits: 7,
        depth: 28,
        ..one(256, 4)
    };
    let packets = [&[0; 4][..], &packet, &body].concat();
    files.push(("longer pieces, of no use to the picture", header.file(&packets), 1));
    let header = Header {
        layers: 4,
        ..one(1200, 1200)
    };
    files.push(("few blocks among many", header.file(&few_blocks(300, 300, 4)), 1));
    // What is listed for each component, resolution or change of the order. In the order of places (3) all the resolutions wait in a queue,
    // for the first packets of all of them may come before the second one of any; in the others most of them are never listed
    for order in [0, 3, 4] {
        let header = Header {
            components: 16_384,
            levels: 32,
            order,
            ..Header::of_one_tile(64, 64)
        };
        files.push((
            "half a million resolutions",
            header.file(&[0; 300]),
            if order == 3 { 32 } else { 2 },
        ));
        let mut file = header.start();
        segment(&mut file, 0xFF5F, &[0, 0, 0, 0, 1, 33, 0x40, 0, order].repeat(3));
        part(&mut file, 0, 0, &[], &[0; 300]);
        files.push((
            "half a million resolutions, and changes of the order",
            file,
            if order == 3 { 28 } else { 11 },
        ));
    }
    files
}

/// Most tiles are small, and a picture may have thousands of them.
#[test]
fn a_small_tile_takes_little_memory() {
    let header = Header {
        size: (512, 512),
        tile: (64, 64),
        components: 4,
        levels: 0,
        ..Header::default()
    };
    let file = header.file(&full_blocks(1, 1, 1).repeat(4));
    let stream = Codestream::read(&file).expect("a sound file");
    let (packets, taken) = cost(|| {
        let mut packets: Vec<Packets> = stream.tiles.iter().map(|_| Packets::default()).collect();
        for (packets, (&number, tile)) in packets.iter_mut().zip(&stream.tiles) {
            let request = Request {
                file: &file,
                stream: &stream,
                number,
                tile,
                discard: 0,
                proves: true,
                memory: 1 << 20,
            };
            assert!(
                packets
                    .read(&request, &mut Purse::with(1 << 20))
                    .is_ok_and(|outcome| outcome.is_exact)
            );
        }
        packets
    });
    println!("{} tiles: {} bytes", packets.len(), taken.bytes);
    assert!(packets.len() == 64 && taken.bytes < 64 * 16_000, "{} bytes", taken.bytes);
}

/// What the places of the packets of a stretch take is for the next one: there may be thousands of them.
#[test]
fn a_change_of_the_order_leaves_its_memory_to_the_next_one() {
    let layers = 120;
    let header = Header {
        components: 1000,
        levels: 0,
        layers,
        ..Header::of_one_tile(64, 64)
    };
    // the packets of one layer more each time, by their places
    let changes = (1..=layers).flat_map(|layer| {
        let [high, low] = layer.to_be_bytes();
        [0, 0, 0, high, low, 1, 0x40, 0, 2]
    });
    let (mut file, changes) = (header.start(), changes.collect::<Vec<u8>>());
    segment(&mut file, 0xFF5F, &changes);
    part(&mut file, 0, 0, &[], &[0; 120_000]);
    file.extend(EOC);
    let stream = Codestream::read(&file).expect("a sound file");
    let (number, tile) = stream.first_tile().expect("a tile");
    let read = |memory: usize| {
        let request = Request {
            file: &file,
            stream: &stream,
            number,
            tile,
            discard: 0,
            proves: true,
            memory,
        };
        let (read, taken) = cost(|| Packets::default().read(&request, &mut Purse::for_file(file.len())));
        (read.map(|outcome| outcome.is_exact), taken.bytes as usize)
    };
    let (read_all, needed) = read(1 << 30);
    println!("{needed} bytes");
    // (they are forty bytes for each component)
    assert!(read_all == Ok(true) && needed < 20 * 40_000);
    assert_eq!(read(needed + needed / 4).0, Ok(true));
}

/// A list that grows is copied, and is there with its copy for a moment: where there is no room for twice as much, it grows by less.
#[test]
fn a_list_takes_half_of_the_memory_and_never_more_than_there_is() {
    let all = 80_000;
    let (list, taken) = cost(|| {
        let (mut list, mut free) = (vec![], all);
        while grow(&mut list, &mut free).is_ok() {
            list.push(0u64);
            assert_eq!(held(&list) + free, all);
        }
        list
    });
    assert!(was_short());
    assert!(held(&list) > all / 2, "{} bytes of {all}", held(&list));
    assert!(taken.bytes as usize <= all, "{} bytes at a time, of {all}", taken.bytes);
}

/// And one that is emptied for more than it can hold gives back what it has before it takes that.
#[test]
fn an_empty_list_is_never_there_twice() {
    let mut list = Vec::<u32>::with_capacity(1 << 18);
    let ((), taken) = cost(|| empty(&mut list, 3 << 17));
    assert_eq!((held(&list), taken.bytes), (3 << 19, 1 << 19));
}

/// A search that finds nothing leaves the tile as it was: what has room without it has room after it, and no less is left for the blocks.
#[test]
fn a_search_takes_no_room_from_the_tile_that_it_was_for() {
    // few blocks among many, then a packet whose header is a marker
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        layers: 5,
        ..Header::of_one_tile(1200, 1200)
    };
    let file = header.file(&[&few_blocks(300, 300, 4)[..], &[0xFF; 100]].concat());
    let has_room = |memory: usize, searches: bool| {
        with_packets(&file, 0, |packets, request, _| {
            let request = Request { memory, ..*request };
            let steps = if searches { 1 << 20 } else { 0 };
            let mut progress = Progress {
                left: request.stream.tiles.iter().peekable(),
                is_doubtful: false,
                purse: Purse::with(1 << 30),
                repair_purse: Purse::with(steps),
                memory,
                is_careful: true,
                has_enough: true,
                is_exact: true,
                has_tile: false,
                has_plain_tile: false,
                error: None,
            };
            let outcome = progress.read(packets, &request).ok().expect("a main header in no doubt");
            (outcome.is_ok().then(|| packets.held()), progress.repair_purse.left() < steps)
        })
    };
    let (mut with_room, mut searched) = (0, 0);
    for memory in (100_000..1_500_000).step_by(20_000) {
        let (held, _) = has_room(memory, false);
        let (held_after, was_searched) = has_room(memory, true);
        assert_eq!(held_after, held, "{memory} bytes");
        with_room += u32::from(held.is_some());
        searched += u32::from(was_searched);
    }
    println!("{with_room} of 70 have room, {searched} were searched");
    assert!((10..60).contains(&with_room) && searched > 5);
}

/// The search for a damaged byte of a main header has a copy of the file, a list of the bytes that may be damaged, the headers as they are
/// and as each guess makes them, and the packets of a tile.
#[test]
fn a_search_in_the_main_header_takes_no_more_memory_than_it_may() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        ..Header::of_one_tile(1024, 1024)
    };
    let packets = full_blocks(256, 256, 1);
    // changes of the order that change nothing; the packet headers of the tile, which are bytes like the others, and are there again with
    // it
    let (mut changes, mut headers) = (vec![], vec![]);
    segment(&mut changes, 0xFF5F, &[0, 0, 0, 1, 1, 1, 0].repeat(9000));
    segment(&mut headers, 0xFF60, &[&[0][..], &540_000u32.to_be_bytes(), &[0; 60_000]].concat());
    (1..9).for_each(|number| segment(&mut headers, 0xFF60, &[&[number][..], &[0; 60_000]].concat()));
    let of_a_block = [
        ("two million bytes", vec![], 2_000_000),
        ("9000 changes", changes, 0),
        ("packed headers", headers, 0),
    ];
    for (name, segments, more) in of_a_block {
        let mut file = [header.start(), segments].concat();
        part(&mut file, 0, 0, &[], &[&packets[..], &vec![0; more]].concat());
        file.extend(EOC);
        let search = |memory: usize| {
            let mut purse = Purse::with(4_000_000);
            let (found, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, memory, &mut purse));
            assert!(found.is_none());
            (taken.bytes as usize, purse.left())
        };
        let (needed, _) = search(1 << 30);
        println!("{name}: {needed} bytes for {}", file.len());
        for parts in 0..32 {
            let memory = needed * parts / 16;
            let (taken, left) = search(memory);
            println!("{taken} of {memory}, {left} steps left");
            assert!(taken < memory + 2048, "{taken} bytes, and not more than {memory}");
        }
    }
}

#[test]
fn a_tile_takes_no_more_memory_than_it_may() {
    for (name, file, megabytes) in greedy_tiles() {
        let stream = Codestream::read(&file).expect(name);
        let (number, tile) = stream.first_tile().expect(name);
        let read = |memory: usize| {
            let request = Request {
                file: &file,
                stream: &stream,
                number,
                tile,
                discard: 0,
                proves: true,
                memory,
            };
            let mut packets = Packets::default();
            let (read, taken) = cost(|| read_in_every_way(&mut packets, &request));
            // What is left for the blocks, and for the next tile, rests on that. (The precincts that are in a map count for the most that they
            // may take there.)
            let (said, kept) = (packets.held(), taken.kept as usize);
            assert!(
                said == kept || said > kept && name == "precincts far apart",
                "{name}: {kept} bytes held, {said} said"
            );
            (read, taken.bytes as usize)
        };
        let (all, needed) = read(1 << 30);
        println!("{name}: {needed} bytes for {}", file.len());
        assert_eq!(all, Ok(()), "{name}");
        assert!(needed < megabytes << 20, "{name}: {needed} bytes");
        for parts in [0, 1, 4, 32, 128, 192, 240, 256, 768] {
            let memory = needed * parts / 256;
            let (some, taken) = read(memory);
            assert!(taken <= memory, "{name}: {taken} bytes, and not more than {memory}");
            match parts {
                0..=128 => assert_eq!(some, Err(Error::TooLarge), "{name}, {memory} bytes"),
                // (a list grows by an eighth when there is no memory for twice as much)
                129..768 => assert!(matches!(some, Ok(()) | Err(Error::TooLarge)), "{name}: {some:?}"),
                _ => assert_eq!(some, Ok(()), "{name}, {memory} bytes"),
            }
        }
    }
}

/// What the guesses about the exponents hold counts as well: with less than that, none is tried.
#[test]
fn a_search_with_hardly_any_memory_gives_up() {
    let header = Header {
        components: 1,
        levels: 10,
        ..Header::of_one_tile(64, 64)
    };
    let start = header.start();
    // exponents far from each other, each of which has many better ones
    let exponents: Vec<u8> = (0..31).map(|band| if band % 2 == 0 { 0 } else { 31 << 3 }).collect();
    let quantiser = start.windows(2).position(|two| two == [0xFF, 0x5C]).expect("a quantiser");
    let mut file = start[..quantiser].to_vec();
    segment(&mut file, 0xFF5C, &[&[0x40][..], &exponents].concat());
    part(&mut file, 0, 0, &[], &[0x5A; 100]);
    file.extend(EOC);
    for more in (0..40_000).step_by(100) {
        let mut purse = Purse::with(1 << 16);
        let found = repair::main_header(&file, &mut Packets::default(), 0, file.len() + more, &mut purse);
        assert!(
            found.is_none() && (more > 10_000 || purse.left() == 1 << 16),
            "{more} bytes, {} steps left",
            purse.left()
        );
    }
}

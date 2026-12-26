//! What a file pays for what it asks. All that takes time has its price in steps, a few nanoseconds each, and these are what is counted
//! here: the clock would tell what the rest of the machine does as well. (`bounds` holds the whole to its time, but only by far.)

use super::counting::cost;
use super::maker::by_hand::{Header, blocks_of, full_blocks, hollow_blocks, part};
use super::maker::codestream::{EOC, segment};
use super::tile_memory::few_blocks;
use crate::codestream::Codestream;
use crate::general::packets::{Packets, Request};
use crate::general::purse::Purse;
use crate::general::repair::{self, Verdict};
use crate::picture;

/// More than anything here asks for.
const PLENTY: u64 = 1 << 40;

/// Gives to `call` a tile of a file, whose packets are still to be read, and a purse that has more than enough.
pub fn with_packets<T>(file: &[u8], number: u64, call: impl FnOnce(&mut Packets, &Request, &mut Purse) -> T) -> T {
    let stream = Codestream::read(file).expect("a sound main header");
    let request = Request {
        file,
        stream: &stream,
        number,
        tile: &stream.tiles[&number],
        discard: 0,
        proves: true,
        memory: 1 << 30,
    };
    call(&mut Packets::default(), &request, &mut Purse::with(PLENTY))
}

/// Steps that `call` pays for tile `number` of a file.
fn steps(file: &[u8], number: u64, call: impl FnOnce(&mut Packets, &Request, &mut Purse)) -> u64 {
    with_packets(file, number, |packets, request, purse| {
        call(packets, request, purse);
        PLENTY - purse.left()
    })
}

/// Reads the packets, whatever they are worth.
fn read(packets: &mut Packets, request: &Request, purse: &mut Purse) {
    let outcome = packets.read(request, purse);
    assert!(outcome.is_ok_and(|outcome| !outcome.lacks_memory));
}

/// No less than that, and hardly more.
#[track_caller]
fn check(name: &str, steps: u64, least: u64) {
    println!("{name}: {steps} steps, {least} at least");
    assert!((least..least + least / 2).contains(&steps), "{name}: {steps} steps for {least}");
}

/// The main header of tiles of 64 x 64 with so many components, one in two of which has samples `step` apart.
pub fn many_components(components: usize, levels: u8, step: u8) -> (Header, Vec<u8>) {
    let header = Header {
        size: (256, 256),
        tile: (64, 64),
        components,
        levels,
        ..Header::default()
    };
    let mut file = header.start();
    // SOC, the marker and the length of SIZ, 36 bytes, then three for each component
    for component in (1..header.components).step_by(2) {
        file[2 + 4 + 36 + 3 * component + 1..][..2].fill(step);
    }
    (header, file)
}

#[test]
fn a_tile_pays_for_the_components_that_it_goes_through() {
    let prepare = |packets: &mut Packets, request: &Request, purse: &mut Purse| {
        packets.prepare(request, purse).expect("a sound tile");
    };
    let count = 16_384;
    // alike: one after the other
    let (_, mut file) = many_components(16_384, 0, 1);
    part(&mut file, 0, 0, &[], &[]);
    check("components that are alike", steps(&file, 0, prepare), 16 * count);
    // two kinds in turn: their resolutions as well
    let (_, mut file) = many_components(16_384, 32, 2);
    part(&mut file, 0, 0, &[], &[]);
    check("components of 33 resolutions", steps(&file, 0, prepare), 33 * 32 * count);
    // away from the edges of the picture, the lowest ones of them have no sample
    let (_, mut file) = many_components(16_384, 32, 2);
    part(&mut file, 5, 0, &[], &[]);
    let paid = steps(&file, 5, |packets, request, purse| {
        prepare(packets, request, purse);
        assert_eq!([4, 5].map(|component| packets.geometry.resolutions(component).len()), [7, 6]);
        // and one below them, for the wavelet of a component that is drawn
        assert_eq!([2, 3].map(|component| packets.geometry.resolutions(component).len()), [8, 7]);
    });
    check("components with samples in six or seven of them", paid, (6 + 7) * 32 * count / 2);
    // two kinds that have no sample in the tile, between the 255th column and the 128th one: a look at each run of them
    let (header, _) = many_components(16_384, 0, 1);
    let header = Header {
        step: (254, 254),
        ..header
    };
    let mut file = header.start();
    for component in (1..header.components).step_by(2) {
        file[2 + 4 + 36 + 3 * component + 1..][..2].fill(255);
    }
    part(&mut file, 5, 0, &[], &[]);
    let paid = steps(&file, 5, |packets, request, purse| {
        prepare(packets, request, purse);
        assert_eq!(packets.geometry.components.len(), 4, "those that a picture may use");
    });
    check("components without a sample", paid, 4 * count);
}

#[test]
fn a_tile_pays_for_the_order_of_its_packets() {
    let count = 16_384;
    // the parts of a stretch are put in order, and wait in a queue for their places
    let header = Header {
        components: count as usize,
        levels: 32,
        order: 3,
        ..Header::of_one_tile(64, 64)
    };
    check(
        "half a million resolutions",
        steps(&header.file(&[0; 300]), 0, read),
        16 * 33 * count,
    );
    // a change looks at each resolution that it names, even when nothing is left of it (none of them names the last one, whose packet is
    // waited for)
    let header = Header {
        components: 1,
        levels: 32,
        ..header
    };
    let mut file = header.start();
    (0..3).for_each(|_| segment(&mut file, 0xFF5F, &[0, 0, 0, 1, 32, 1, 0].repeat(9000)));
    part(&mut file, 0, 0, &[], &[0; 33]);
    check("27000 changes over 32 resolutions", steps(&file, 0, read), 27_000 * 32);
    // the places on the reference grid, one for each precinct
    let of_order = |order: u8| {
        let header = Header {
            components: 1,
            levels: 0,
            block: (2, 2),
            precinct: Some(1),
            order,
            ..Header::of_one_tile(400, 400)
        };
        steps(&header.file(&[0; 40_000]), 0, read)
    };
    check("40000 places", of_order(2) - of_order(1), 16 * 40_000);
}

#[test]
fn a_tile_pays_for_its_packets_and_for_their_blocks() {
    let tiny = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        precinct: Some(1),
        ..Header::of_one_tile(400, 400)
    };
    check("40000 empty packets", steps(&tiny.file(&[0; 40_000]), 0, read), 32 * 40_000);
    // a block with more empty planes than any band has: the first packet is the last one and has all the bytes, and the precincts were there
    let nonsense = [&[0xC0][..], &[0; 39_999]].concat();
    check("40000 precincts", steps(&tiny.file(&nonsense), 0, read), 40_000 + 40_000 / 4);
    let one_precinct = Header {
        precinct: None,
        ..tiny.clone()
    };
    // "something, but nothing in any block": then they have to be there
    let nothing = [&[0x80][..], &[0; 1999]].concat();
    check("room for 10000 blocks", steps(&one_precinct.file(&nothing), 0, read), 2 * 10_000);
    // the first of a hundred layers tells of all the blocks, and each of the others says that nothing comes for any
    let layers = Header {
        layers: 100,
        ..one_precinct.clone()
    };
    let more = [&[0x80][..], &[0; 1250]].concat().repeat(99);
    let packets = [full_blocks(100, 100, 1), more].concat();
    check(
        "100 layers over 10000 blocks",
        steps(&layers.file(&packets), 0, read),
        100 * 4 * 10_000,
    );
    // Few blocks in use among many: a header speaks for hundreds of the others at once. With less bytes than blocks, there is a list of
    // what it speaks of
    let few = |layers: u16| {
        let header = Header {
            size: (1200, 1200),
            tile: (1200, 1200),
            layers,
            ..one_precinct
        };
        steps(&header.file(&few_blocks(300, 300, layers.into())), 0, read)
    };
    check("100 layers over 900 blocks among 90000", few(100), 2_300_000);
    check("4 layers over 900 blocks among 90000", few(4), 220_000);
    // and a proof looks for markers in all the bytes
    let long = Header {
        block: (6, 6),
        ..Header {
            size: (512, 512),
            tile: (512, 512),
            precinct: None,
            ..tiny
        }
    };
    let packets = blocks_of(&[0x5A; 8000], 8, 8, 1, 1);
    check("512000 bytes in 64 blocks", steps(&long.file(&packets), 0, read), 8000 * 64 / 16);
}

/// What is left of a purse that cannot pay goes as well, and it is said: what it was to pay for was not seen to its end.
#[test]
fn a_purse_that_cannot_pay_is_overdrawn() {
    let mut purse = Purse::with(100);
    let mut paid = |steps: u64| (purse.pay(steps), purse.left(), purse.is_overdrawn());
    assert_eq!(paid(60), (true, 40, false));
    assert_eq!(paid(40), (true, 0, false));
    assert_eq!(paid(0), (true, 0, false));
    assert_eq!(paid(1), (false, 0, true));
    assert_eq!(paid(0), (true, 0, true));
    assert_eq!((Purse::with(100).pay(u64::MAX), Purse::for_file(0).left()), (false, 1 << 20));
}

/// The packets are read again for each guess about their headers: from the packet that it is about, and up to the first thing that is
/// wrong.
#[test]
fn a_guess_pays_for_what_it_reads_again() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        precinct: Some(1),
        ..Header::of_one_tile(400, 400)
    };
    let mut packed = header.start();
    let mut headers = vec![];
    segment(&mut headers, 0xFF61, &[0; 1 + 40_000]);
    part(&mut packed, 0, 0, &headers, &[]);
    packed.extend(EOC);
    for file in [header.file(&[0; 40_000]), packed] {
        with_packets(&file, 0, |packets, request, purse| {
            packets.prepare(request, purse).expect("a sound tile");
            packets.trace(request, purse);
            assert!(packets.open_headers(request).is_ok() && packets.keep(10_000, request, purse));
            let mut check = |name: &str, header: u8, is_right: bool, least: u64| {
                packets.header_bytes(request)[10_000] = header;
                let before = purse.left();
                assert_eq!(packets.guess_on(request, purse).is_exact, is_right, "{name}");
                check(name, before - purse.left(), least);
            };
            check("30000 packets once more", 0, true, 32 * 30_000);
            // (a copy of what was told of 40000 precincts)
            check("something in the bits that fill the last byte", 1, false, 40_000 / 8);
            check("more empty planes than any band has", 0xC0, false, 30_000 + 40_000 / 8);
            // where the headers are together, the bytes of the packets are over, and there are none
            if request.tile.has_packed_headers {
                check("a byte that is not there", 0xE1, false, 40_000 / 8);
            }
        });
    }
}

/// The guesses end with their purse, and each of them takes something out of it: those about a main header, whose tile-parts may have to be
/// found again, and those about packet headers.
#[test]
fn the_guesses_end_with_their_purse() {
    // noise in 200 parts
    let header = Header {
        components: 1,
        ..Header::of_one_tile(512, 512)
    };
    let noise: Vec<u8> = (0..400).map(|index| (index * 131 % 251) as u8).collect();
    let mut file = header.start();
    (0..200).for_each(|number| part(&mut file, 0, number, &[], &noise));
    file.extend(EOC);
    let cycles = |steps: u64| {
        let mut purse = Purse::with(steps);
        let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse));
        assert!(repaired.is_none());
        println!(
            "{} steps of {steps} for the main header, {} cycles",
            steps - purse.left(),
            taken.cycles
        );
        taken.cycles
    };
    assert!(5 * cycles(200_000) <= cycles(PLENTY));
}

/// A guess that changes the tiles has all their parts read again.
#[test]
fn a_guess_pays_for_the_parts_that_it_reads_again() {
    let header = Header {
        size: (512, 512),
        tile: (128, 128),
        components: 1,
        ..Header::default()
    };
    let mut file = header.start();
    for (tile, number) in (0..16).flat_map(|tile| (0..255).map(move |number| (tile, number))) {
        part(&mut file, tile, number, &[], &[0x5A; 3]);
    }
    file.extend(EOC);
    let (_, once) = cost(|| Codestream::read(&file).is_ok());
    // that of five or so
    let mut purse = Purse::with(1 << 20);
    let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse));
    println!("{} cycles, and {} to read them once", taken.cycles, once.cycles);
    assert!(repaired.is_none() && purse.left() == 0);
    assert!(taken.cycles <= 20 * once.cycles, "{} cycles, {} once", taken.cycles, once.cycles);
}

/// The tile-parts are the same whatever the main header says: where there is no memory for them, no other guess is tried.
#[test]
fn no_guess_is_tried_without_memory_for_the_headers() {
    let header = Header {
        size: (512, 512),
        tile: (4, 4),
        components: 1,
        ..Header::default()
    };
    let mut file = header.start();
    (0..128 * 128).for_each(|tile| part(&mut file, tile, 0, &[], &[0x5A; 3]));
    file.extend(EOC);
    let (stream, once) = cost(|| Codestream::read(&file).expect("a main header"));
    let memory = file.len() + 2 * stream.held;
    let mut purse = Purse::with(PLENTY);
    let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, memory, &mut purse));
    println!("{} cycles, and {} to read them once", taken.cycles, once.cycles);
    assert!(repaired.is_none() && picture::has_lacked_memory());
    assert!(taken.cycles <= 3 * once.cycles, "{} cycles, {} once", taken.cycles, once.cycles);
}

/// Nor does a guess go through the tiles that have no packet, however many come before the first one that has some.
#[test]
fn a_guess_does_not_go_through_the_empty_tiles() {
    let header = Header {
        size: (1020, 1020),
        tile: (4, 4),
        components: 1,
        ..Header::default()
    };
    // (the guesses about the settings leave the tiles as they are)
    let coding = [&[0, 0][..], &header.style()].concat();
    let cycles = |full: u32| {
        let mut file = header.start();
        (0..800).for_each(|_| segment(&mut file, 0xFF53, &coding));
        (0..255 * 255).for_each(|tile| part(&mut file, tile, 0, &[], if tile == full { &[0x5A; 3] } else { &[] }));
        file.extend(EOC);
        let mut purse = Purse::with(20_000_000);
        let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse));
        assert!(repaired.is_none() && purse.left() == 0);
        taken.cycles
    };
    let (first, last) = (cycles(0), cycles(255 * 255 - 1));
    println!("{first} cycles when the first tile has packets, {last} when the last one has them");
    assert!(last <= 3 * first, "{last} cycles for {first}");
}

/// All the segments of the main header are read again at each guess about one of them.
#[test]
fn a_guess_pays_for_the_segments_that_it_reads_again() {
    let header = Header {
        components: 1,
        ..Header::of_one_tile(64, 64)
    };
    let mut file = header.start();
    // some quantisers with an exponent far from the others, which have the first guesses, then the coding of a component, again and again
    let mut exponents = [9 << 3; 16];
    exponents[7] = 25 << 3;
    let (quantiser, coding) = ([&[0, 0x40], &exponents[..]].concat(), [&[0, 0][..], &header.style()].concat());
    (0..7).for_each(|_| segment(&mut file, 0xFF5D, &quantiser));
    (0..4000).for_each(|_| segment(&mut file, 0xFF53, &coding));
    part(&mut file, 0, 0, &[], &[0x5A; 100]);
    file.extend(EOC);
    let (_, once) = cost(|| Codestream::read(&file).is_ok());
    let mut purse = Purse::with(1 << 20);
    let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse));
    println!("{} cycles, and {} to read them once", taken.cycles, once.cycles);
    assert!(repaired.is_none() && purse.left() == 0);
    assert!(taken.cycles <= 30 * once.cycles, "{} cycles, {} once", taken.cycles, once.cycles);
}

/// The guesses about the packet headers of a tile, as many times 255 as there are bytes in them.
#[test]
fn the_guesses_about_packets_end_with_their_purse() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        precinct: Some(1),
        ..Header::of_one_tile(200, 200)
    };
    // two of 10000 packets make no sense: no guess about one of them is right
    let mut packets = vec![0; 10_000];
    (packets[5000], packets[5010]) = (0xC0, 0xC0);
    let file = header.file(&packets);
    let cycles = |plenty: u64| {
        let mut taken = 0;
        steps(&file, 0, |packets, request, _| {
            let mut purse = Purse::with(plenty);
            let (verdict, cost) = cost(|| repair::packet_header(packets, request, &mut purse));
            assert!(matches!(verdict, Verdict::Wrong(_)) && purse.left() == 0);
            taken = cost.cycles;
        });
        println!("{taken} cycles for {plenty} steps");
        taken
    };
    // (the packets are gone through once before the first guess)
    let least = cycles(400_000);
    assert!(cycles(4_000_000) <= 20 * least);
}

/// And at once: the header of a single packet may have hundreds of thousands of bits to guess about.
#[test]
fn nothing_is_guessed_without_a_purse() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        ..Header::of_one_tile(1024, 1024)
    };
    // in the middle of it, a block that has more empty planes than there are planes
    let mut packet = full_blocks(256, 256, 1);
    packet[30_000..30_010].fill(0);
    let file = header.file(&packet);
    steps(&file, 0, |packets, request, _| {
        let (_, once) = cost(|| repair::doubt(packets, request, &mut Purse::with(1 << 22)).is_ok());
        let mut purse = Purse::with(1 << 22);
        let (verdict, taken) = cost(|| repair::packet_header(packets, request, &mut purse));
        assert!(matches!(verdict, Verdict::Wrong(_)) && purse.left() == 0);
        println!("{} cycles, and {} to go through them once", taken.cycles, once.cycles);
        assert!(taken.cycles <= 8 * once.cycles, "{} cycles, {} once", taken.cycles, once.cycles);
    });
}

/// The header of a packet may be as long as the file, and each guess reads it again: its bytes are paid.
#[test]
fn a_long_packet_header_is_paid() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        block_style: 0x04,
        ..Header::of_one_tile(160, 160)
    };
    // ones that say how many bits a length has, then more passes than a block has planes for, each with a length of its own
    let ones = [&[0xEF][..], &[0xFF, 0x7F].repeat(50_000)].concat();
    for packet in [ones, hollow_blocks(40, 40, 1, 164)] {
        let paid = steps(&header.file(&packet), 0, read);
        assert!(paid > 100_000, "{paid} steps for {} bytes", packet.len());
    }
}

/// A guess is over at the first block that makes no sense, however many come after it.
#[test]
fn a_guess_is_over_at_the_first_odd_block() {
    let header = Header {
        components: 1,
        levels: 0,
        block: (2, 2),
        block_style: 0x04,
        ..Header::of_one_tile(160, 160)
    };
    // each block has more passes than its planes can have
    let file = header.file(&hollow_blocks(40, 40, 1, 164));
    let paid = steps(&file, 0, |packets, request, purse| {
        packets.prepare(request, purse).expect("a sound main header");
        assert!(!packets.guess(request, purse).is_exact);
    });
    assert!(paid < 10_000, "{paid} steps for {} bytes", file.len());
}

/// A guess that changes the tiles has the headers of all their parts read again, whatever their segments say.
#[test]
fn a_guess_pays_for_the_headers_of_the_parts_that_it_reads_again() {
    let header = Header {
        size: (1 << 24, 1 << 24),
        tile: (1 << 20, 1 << 20),
        components: 1,
        ..Header::default()
    };
    // regions of interest, then comments without a word
    for (marker, body) in [(0xFF5E, &[0, 0, 0][..]), (0xFF64, &[])] {
        let mut segments = vec![];
        (0..10_000).for_each(|_| segment(&mut segments, marker, body));
        let mut file = header.start();
        part(&mut file, 0, 0, &segments, &[0x5A; 3]);
        file.extend(EOC);
        // they are read again some thirty times, and no guess comes after that
        let mut purse = Purse::with(PLENTY);
        let repaired = repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse);
        let paid = PLENTY - purse.left();
        assert!(repaired.is_none() && paid < 1 << 20, "{paid} steps for the guesses");
    }
}

/// No guess moves the codestream, and what comes before it may be long.
#[test]
fn no_guess_goes_through_what_is_before_the_codestream() {
    let header = Header {
        components: 1,
        ..Header::of_one_tile(64, 64)
    };
    let [alone, behind] = [0, 100_000].map(|before| {
        let file = [vec![0; before], header.file(&[0x5A; 100])].concat();
        let mut purse = Purse::with(1 << 20);
        let (repaired, taken) = cost(|| repair::main_header(&file, &mut Packets::default(), 0, 1 << 30, &mut purse));
        println!("{} cycles behind {before} bytes", taken.cycles);
        assert!(repaired.is_none() && purse.left() == 0);
        taken.cycles
    });
    assert!(behind <= 4 * alone, "{behind} cycles behind 100000 bytes, {alone} alone");
}

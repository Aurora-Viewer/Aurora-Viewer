//! What the reader leaves to the general path, and what it says of it: other profiles, damage, and files made to be slow or to take memory.

use super::*;

const SIZ: u8 = 0x51;
const COD: u8 = 0x52;
const QCD: u8 = 0x5C;

#[test]
fn what_is_not_of_this_profile_is_refused_and_why() {
    let mut texture = Texture::default();
    let mut read = |bytes: &[u8]| read_in(&mut texture, bytes, 0);
    let [lossy, lossless] = [false, true].map(|lossless| plain_file(lossless).1.bytes);
    assert_eq!([read(&lossy), read(&lossless)], [Ok(()); 2]);
    let [offset, depth] = ["offset or tiles", "depth or subsampling"].map(Refusal);
    let [order, layers, blocks] = ["order of the packets", "layers", "blocks"].map(Refusal);
    // a field of the lossy file, by its segment and its place there, and what it holds instead
    let changes: [(u8, usize, &[u8], Refusal); 32] = [
        (SIZ, 2, &[0, 0, 0x40, 1], offset),
        (SIZ, 6, &[0, 0, 0x40, 1], offset),
        (SIZ, 2, &[0; 4], NO_HEADERS),
        (SIZ, 6, &[0; 4], NO_HEADERS),
        (SIZ, 13, &[1], offset),
        (SIZ, 17, &[1], offset),
        (SIZ, 21, &[99], offset),
        (SIZ, 25, &[89], offset),
        // (a tile that starts after its picture)
        (SIZ, 29, &[1], NO_HEADERS),
        (SIZ, 33, &[1], NO_HEADERS),
        // the length of the segment says how many components there are
        (SIZ, 35, &[0], DAMAGED),
        (SIZ, 35, &[6], DAMAGED),
        (SIZ, 35, &[4], DAMAGED),
        (SIZ, 36, &[8], depth),
        (SIZ, 39, &[0x88], depth),
        (SIZ, 40, &[2], depth),
        (SIZ, 44, &[2], depth),
        (COD, 0, &[2], Refusal("markers between the packets")),
        (COD, 0, &[4], Refusal("markers between the packets")),
        (COD, 1, &[2], order),
        (COD, 1, &[5], NO_HEADERS),
        (COD, 2, &[0, 0], NO_HEADERS),
        (COD, 2, &[0, 255], layers),
        (COD, 4, &[2], NO_HEADERS),
        (COD, 5, &[17], Refusal("levels")),
        (COD, 6, &[3], blocks),
        (COD, 7, &[3], blocks),
        (COD, 7, &[5], NO_HEADERS),
        (COD, 8, &[1], blocks),
        (COD, 9, &[2], NO_HEADERS),
        (COD, 9, &[1], Refusal("quantisation")),
        (SOT, 1, &[1], DAMAGED),
    ];
    for (marker, place, value, refusal) in changes {
        let mut bytes = lossy.clone();
        let at = segment_at(&bytes, marker) + place;
        bytes[at..at + value.len()].copy_from_slice(value);
        assert_eq!(read(&bytes), Err(refusal), "marker {marker:x}, byte {place}: {value:?}");
    }

    // a side past the longest one, with its tile
    for side in [2, 6] {
        let mut bytes = lossy.clone();
        for place in [side, side + 16] {
            let at = segment_at(&bytes, SIZ) + place;
            bytes[at..at + 4].copy_from_slice(&[0, 0, 0x40, 1]);
        }
        assert_eq!(read(&bytes), Err(Refusal("size")));
    }
    // six components
    let mut six = plain_file(true).0;
    six.components = 6;
    assert_eq!(
        read(&write(&six, &six.blocks(), &mut Dice::new(1)).bytes),
        Err(Refusal("components"))
    );

    // a segment more, in the main header or in that of the tile-part
    let with = |bytes: &[u8], is_main: bool, segment: &[u8]| {
        let mut bytes = bytes.to_vec();
        let first_tile_part = segment_at(&bytes, SOT);
        let at = if is_main { first_tile_part - 4 } else { first_tile_part + 8 };
        bytes.splice(at..at, segment.iter().copied());
        if !is_main {
            let length = &mut bytes[first_tile_part + 2..][..4];
            let longer = u32::from_be_bytes([length[0], length[1], length[2], length[3]]) + segment.len() as u32;
            length.copy_from_slice(&longer.to_be_bytes());
        }
        bytes
    };
    let of_component = Err(Refusal("settings that change by component"));
    for is_main in [true, false] {
        // POC; RGN of the first component, or of all three; PPM or PPT; a comment; and what is not known
        let of_region = |component| [0xFF, 0x5E, 0, 5, component, 0, 1];
        let segments: [(&[u8], Result<(), Refusal>); 6] = [
            (
                &[0xFF, 0x5F, 0, 9, 0, 0, 0, 1, 3, 3, 0],
                Err(Refusal("order of the packets that changes")),
            ),
            (&of_region(0), of_component),
            (&[0, 1, 2].map(of_region).concat(), Err(Refusal("region of interest"))),
            (
                &[0xFF, if is_main { 0x60 } else { 0x61 }, 0, 4, 0, 0],
                Err(Refusal("packet headers away from their packets")),
            ),
            (&[0xFF, 0x64, 0, 4, 0, 0], Ok(())),
            (&[0xFF, 0x77, 0, 4, 0, 0], Ok(())),
        ];
        for (segment, expected) in segments {
            assert_eq!(
                read(&with(&lossy, is_main, segment)),
                expected,
                "{segment:x?}, main header: {is_main}"
            );
        }
        // a quantiser, and settings, of a component on its own
        assert_eq!(read(&with(&lossless, is_main, &[0xFF, 0x5D, 0, 5, 1, 0x40, 0x48])), of_component);
        assert_eq!(read(&with(&lossy, is_main, &[0xFF, 0x53, 0, 9, 1, 0, 1, 4, 4, 0, 0])), of_component);
        assert_eq!(read(&with(&lossy, is_main, &[0xFF, 0x53, 0, 9, 1, 0, 2, 4, 4, 0, 0])), Ok(()));
    }
    // those of the tile-part count, and may be others than those of the main header: by resolution, or the other wavelet
    let of_tile = |order, wavelet| with(&lossy, false, &[0xFF, 0x52, 0, 12, 0, order, 0, 1, 1, 2, 4, 4, 0, wavelet]);
    assert_eq!(read(&of_tile(1, 0)), Ok(()));
    assert_eq!(read(&of_tile(1, 1)), Err(Refusal("quantisation")));
    // precincts of 2^15, as large as can be, are none; smaller ones are for the other path
    for (side, expected) in [(0xFF, Ok(())), (0x7F, Err(Refusal("precincts")))] {
        let mut bytes = lossy.clone();
        let at = segment_at(&bytes, COD);
        bytes[at] = 1;
        bytes[at - 1] += 3;
        bytes.splice(at + 10..at + 10, [0xFF, side, 0xFF]);
        assert_eq!(read(&bytes), expected);
    }

    // no quantiser at all where there should be steps; and one of another kind than its length says
    for (marker, place, value, refusal) in [(COD, 9, 0, Refusal("quantisation")), (QCD, 0, 0x41, DAMAGED)] {
        let mut bytes = lossless.clone();
        bytes[segment_at(&lossless, marker) + place] = value;
        assert_eq!(read(&bytes), Err(refusal));
    }
    // colours of two components
    let mut two = plain_file(true).0;
    two.components = 2;
    let blocks = two.blocks();
    assert_eq!(
        read(&write(&two, &blocks, &mut Dice::new(1)).bytes),
        Err(Refusal("colour transform without colours"))
    );
    // what the machines could take, and the strips could not; and the other way round
    for (planes, exponent, refusal) in [(14, 11, "range"), (15, 31, "bit-planes")] {
        let mut large = plain_file(false).0;
        large.steps[0] = (exponent, 0);
        large.guard_bits = 7;
        let mut blocks = large.blocks();
        for (planes, is_right) in [(planes, false), (planes - 1, true)] {
            (blocks[0].planes, blocks[0].layers[0]) = (planes, (1, vec![0]));
            let bytes = write(&large, &blocks, &mut Dice::new(1)).bytes;
            assert_eq!(read(&bytes), if is_right { Ok(()) } else { Err(Refusal(refusal)) });
        }
    }
    // a file in a box of a JP2 file is one like any other
    let boxed = [b"\0\0\0\x0CjP  \r\n\x87\n\0\0\0\0jp2c", &lossy[..]].concat();
    assert_eq!(read(&boxed), Ok(()));
    let blocks = listed(&texture, &boxed);
    assert_eq!(read_in(&mut texture, &lossy, 0), Ok(()));
    assert!(blocks == listed(&texture, &lossy));
}

/// More bit-planes than any machine takes only matter where they are wanted; a block without one is damage, wherever it is.
#[test]
fn a_block_has_a_bit_plane_at_least_and_not_too_many() {
    let mut texture = Texture::default();
    // bands of one block each, then of several
    for side in [100, 400] {
        let mut header = plain_file(false).0;
        (header.width, header.height, header.layers, header.guard_bits) = (side, side, 2, 7);
        header.steps[4..].fill((31, 0));
        let mut read = |planes: usize, discard: usize| {
            let mut blocks = header.blocks();
            // in the finest level, and in the first of two layers: its header is read even when only the others are wanted
            let block = blocks
                .iter_mut()
                .find(|block| block.band.resolution == 2)
                .expect("a block of the last level");
            (block.planes, block.layers[0]) = (planes, (1, vec![0]));
            read_in(&mut texture, &write(&header, &blocks, &mut Dice::new(1)).bytes, discard)
        };
        assert_eq!(read(37, 0), Err(Refusal("bit-planes")));
        assert_eq!(read(37, 1), Ok(()));
        for discard in [0, 1] {
            assert_eq!(read(0, discard), Err(Refusal("packet header")));
        }
    }
}

/// The zeros of a block may be the last bits of a file that is cut, and are no damage then: but for as many of them as it may have planes.
#[test]
fn empty_bit_planes_that_a_cut_may_have_ended_are_no_damage() {
    let mut texture = Texture::default();
    let mut header = plain_file(false).0;
    for (guard_bits, exponent) in (1..8).flat_map(|guard_bits| (1..32).map(move |exponent| (guard_bits, exponent))) {
        (header.guard_bits, header.steps[0]) = (guard_bits, (exponent, 0));
        let mut blocks = header.blocks();
        (blocks[0].planes, blocks[0].layers[0]) = (0, (1, vec![0; 9]));
        let file = write(&header, &blocks, &mut Dice::new(1));
        // a bit for the packet and one for the block, then a zero for each plane
        let zeros = 2 + header.most_planes(0);
        for length in 0..=zeros / 8 + 2 {
            let read = read_in(&mut texture, &file.bytes[..file.start + length], 0);
            let right = if 8 * length >= zeros {
                Err(Refusal("packet header"))
            } else {
                Ok(())
            };
            assert_eq!(
                read, right,
                "{length} bytes of the packet, {guard_bits} guard bits, exponent {exponent}"
            );
            assert!(!texture.is_complete() && texture.blocks().is_empty());
        }
    }
}

/// A node of a tree may lack more bit-planes than there are, by one or by several, and all the blocks under it too: that is seen, wherever
/// the node is, by the first of them that comes. Until then the file is only cut.
#[test]
fn a_tree_that_leaves_blocks_without_a_bit_plane_is_damage() {
    let (mut dice, mut texture) = (Dice::new(8), Texture::default());
    for _ in 0..400 {
        let header = any_header(&mut dice, 1000);
        let mut blocks = any_blocks(&header, &mut dice);
        let (chosen, level) = (dice.below(blocks.len()), dice.below(5));
        let node = |block: &writer::Block| (block.component, block.band, block.row >> level, block.column >> level);
        let of_chosen = node(&blocks[chosen]);
        let too_many = dice.below(3);
        for block in blocks.iter_mut().filter(|block| node(block) == of_chosen) {
            block.planes = 0_usize.wrapping_sub(too_many + dice.below(3));
        }
        blocks[chosen].layers[dice.below(header.layers)].0 = 1;
        let file = write(&header, &blocks, &mut dice);
        let damaged = Err(Refusal("packet header"));
        assert_eq!(read_in(&mut texture, &file.bytes, 0), damaged, "{header:?}");
        // (the packet that says so, and the end of its header)
        let mut packets = file.packets.iter();
        let is_wrong = |packet: &&writer::Packet| packet.pieces.iter().any(|piece| node(&blocks[piece.block]) == of_chosen);
        let end = packets.find(is_wrong).expect("one of them comes").header_end;
        let cuts = (file.start..=end)
            .rev()
            .take(40)
            .map(|length| read_in(&mut texture, &file.bytes[..length], 0));
        let cuts: Vec<_> = cuts.collect();
        assert_eq!(cuts[0], damaged, "{header:?}");
        let seen = cuts.iter().take_while(|cut| **cut == damaged).count();
        assert!(cuts[seen..].iter().all(|cut| cut.is_ok()), "{cuts:?}, {header:?}");
    }
}

/// A few bytes that announce a great deal cost nothing.
#[test]
fn a_picture_far_larger_than_its_file_is_refused() {
    let (_, file) = plain_file(false);
    let mut texture = Texture::default();
    let mut read = |width: u32, height: u32, discard: usize| {
        // its headers alone, those of its tile-part included
        let mut bytes = file.bytes[..file.start].to_vec();
        let size = segment_at(&bytes, SIZ);
        for (place, side) in [(2, width), (6, height), (18, width), (22, height)] {
            bytes[size + place..][..4].copy_from_slice(&side.to_be_bytes());
        }
        read_in(&mut texture, &bytes, discard)
    };
    let refused = Err(Refusal("announces far more pixels than it holds"));
    // three components, each of 2^24 pixels, then of a third of 2^25
    assert_eq!(read(16384, 1024, 0), refused);
    assert_eq!(read(4096, 2720, 0), Ok(()));
    // what comes out counts
    assert_eq!(read(16384, 16384, 1), refused);
    assert_eq!(read(16384, 10880, 2), Ok(()));
}

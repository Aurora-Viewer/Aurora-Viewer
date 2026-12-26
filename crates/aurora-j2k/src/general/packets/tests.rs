//! The two ways to keep what the packets say of a band: its blocks in rows, or the list of a precinct that is nearly empty.

use super::bits::HeaderBits;
use super::contributions::Contributions;
use super::header::BandHeader;
use super::packet::Stop;
use super::sparse::Sparse;
use super::states::{BlockState, Pair, Pairs};
use super::tag_tree::TagTree;
use super::{Packets, Request};
use crate::codestream::{BlockStyle, Codestream};
use crate::general::purse::Purse;
use crate::general::tests::maker::bits::{BitWriter, TagTree as Writer};
use crate::general::tests::maker::by_hand::{Header, full_blocks};
use crate::witness::blocks::Dice;

/// Bytes of memory: enough for any of these.
const MEMORY: usize = 1 << 26;

/// What a header said of a band, in all.
#[derive(Debug, PartialEq)]
struct Said {
    is_whole: bool,
    /// Where it ended, unless its bits were over.
    end: Option<usize>,
    length: usize,
    oddities: u32,
    filled: usize,
}

/// The headers that tell of a band, layer after layer: some of its blocks come in one of them, and in some of those that follow.
fn headers(dice: &mut Dice, (across, down): (u32, u32), layers: u32) -> Vec<Vec<u8>> {
    let count = (across * down) as usize;
    // from one block in two to one in a thousand, often close to each other
    let rarity = 2 << dice.below(10);
    let mut first_layers = vec![];
    for _ in 0..count {
        let is_near = first_layers.last().is_some_and(|&last| last != u32::MAX) && dice.one_in(2);
        let is_there = is_near || dice.one_in(rarity);
        first_layers.push(if is_there { dice.below(layers as usize) as u32 } else { u32::MAX });
    }
    let empty_planes: Vec<u32> = (0..count).map(|_| dice.below(12) as u32).collect();
    let mut trees = [&first_layers, &empty_planes].map(|values| Writer::new(across as usize, values));
    let mut length_bits = vec![3; count];
    let of_layer = |layer: u32| {
        let mut bits = BitWriter::default();
        for (index, &first) in first_layers.iter().enumerate() {
            let place = (index % across as usize, index / across as usize);
            let is_there = if first < layer {
                let is_there = dice.one_in(3);
                bits.put(is_there.into());
                is_there
            } else {
                trees[0].tell(&mut bits, place, layer + 1);
                if first == layer {
                    trees[1].tell(&mut bits, place, u32::MAX);
                }
                first == layer
            };
            if is_there {
                // one pass, sometimes a longer length, from there on, and a few bytes
                bits.put(0);
                let more = u32::from(dice.one_in(20));
                bits.number(0b10 * more, 1 + more);
                length_bits[index] += more;
                bits.number(dice.below(8) as u32, length_bits[index]);
            }
        }
        bits.end_header()
    };
    (0..layers).map(of_layer).collect()
}

/// Reads a header into one of the two.
fn read(bytes: &[u8], layer: u32, kept: &mut Contributions, of_band: impl FnOnce(&mut BandHeader) -> Result<(), Stop>) -> Said {
    let (mut free, mut length, mut oddities) = (MEMORY, 0, 0);
    let mut bits = HeaderBits::new(bytes, 0);
    let mut header = BandHeader {
        bits: &mut bits,
        planes: 12,
        style: BlockStyle::from_bits(0).expect("the usual style"),
        layer,
        packet: layer,
        length: &mut length,
        contributions: Some(kept),
        lengths: None,
        free: &mut free,
        oddities: &mut oddities,
        is_guess: false,
        steps: 0,
        filled: 0,
    };
    let is_read = of_band(&mut header).is_ok();
    let filled = header.filled;
    Said {
        // (once the bits are over, nothing that follows counts)
        is_whole: is_read && !bits.are_over(),
        end: (!bits.are_over()).then(|| bits.end()),
        length,
        oddities,
        filled,
    }
}

#[test]
fn a_nearly_empty_band_says_the_same_in_a_list_as_in_rows() {
    let dice = &mut Dice::new(4);
    let mut cut = 0;
    for number in 0..400 {
        let mut side = || 1 + dice.below(if number % 4 == 0 { 200 } else { 24 }) as u32;
        let (across, down) = if number % 8 == 0 {
            (side(), 1 + number % 3)
        } else {
            (side() % 24 + 1, side() % 24 + 1)
        };
        let layers = 1 + dice.below(20) as u32;
        let mut headers = headers(dice, (across, down), layers);
        if dice.one_in(3) {
            // from there on, noise, or less than there was
            let damaged = &mut headers[dice.below(layers as usize)];
            let kept = dice.below(damaged.len() + 1);
            damaged.truncate(kept);
            let noise = dice.below(40);
            damaged.extend((0..noise).map(|_| dice.bits() as u8));
        }
        let mut free = MEMORY;
        let (tree, mut pairs, mut in_rows) = (TagTree::new(across, down), Pairs::default(), Contributions::default());
        let place = pairs.add(tree.node_count(), &mut free).expect("the memory of a test");
        let (mut sparse, mut in_list) = (Sparse::default(), Contributions::default());
        let band = sparse.add((across, down), &mut free).expect("the memory of a test");
        for (layer, bytes) in (0..).zip(&headers) {
            let rows = read(bytes, layer, &mut in_rows, |header| {
                header.read((across, down), &tree, pairs.at_mut(place, tree.node_count()))
            });
            let list = read(bytes, layer, &mut in_list, |header| sparse.read(band, header));
            assert_eq!(rows, list, "{across} x {down} blocks, layer {layer}");
            let blocks = (0..).zip(pairs.at(place, (across * down) as usize));
            let included = blocks.filter(|(_, pair)| BlockState::is_included(**pair));
            let of_list: Vec<(u32, Pair)> = sparse.included(band, 0..down).collect();
            assert!(
                included.map(|(index, &pair)| (index, pair)).eq(of_list),
                "{across} x {down} blocks, layer {layer}"
            );
            if !rows.is_whole {
                cut += 1;
                break;
            }
        }
    }
    assert!(cut > 50, "{cut}");
}

/// Two resolutions, with 64 blocks in the only band of one and in each of the three of the other.
#[test]
fn a_look_at_the_blocks_ends_where_it_is_told_to() {
    let header = Header {
        components: 1,
        levels: 1,
        block: (4, 4),
        ..Header::of_one_tile(256, 256)
    };
    let file = header.file(&[full_blocks(8, 8, 1), full_blocks(8, 8, 3)].concat());
    let stream = Codestream::read(&file).expect("a sound file");
    let (number, tile) = stream.first_tile().expect("a tile");
    let request = Request {
        file: &file,
        stream: &stream,
        number,
        tile,
        discard: 0,
        proves: true,
        memory: MEMORY,
    };
    let mut packets = Packets::default();
    let read = packets.read(&request, &mut Purse::for_file(file.len()));
    assert!(read.is_ok_and(|outcome| outcome.is_exact) && packets.block_count() == 256);
    for most in [1, 2, 63, 64, 65, 128, 255, 256, 300] {
        let mut seen = 0;
        packets.blocks_backwards(|_, _, block| {
            assert_eq!((block.width, block.height, block.length), (16, 16, 1));
            seen += 1;
            seen < most
        });
        assert_eq!(seen, most.min(256));
    }
}

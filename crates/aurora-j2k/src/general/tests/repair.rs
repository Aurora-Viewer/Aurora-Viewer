//! One wrong bit in a header of a file that is whole: the packets tell which one it was, and the picture comes back.

use super::maker::by_hand::{Header, RowOfBlocks, part};
use super::maker::codestream::{EOC, segment};
use super::maker::options::{Options, Place};
use super::maker::rect::Rect;
use super::maker::{Example, choices};
use super::steps::with_packets;
use super::{PROOF, Reader, check_all};
use crate::general::{Order, repair};
use crate::picture::Limits;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Choices that change how the packets are read.
const NAMES: [&str; 14] = [
    "LRCP",
    "RPCL",
    "CPRL",
    "4 tiles",
    "PPM",
    "PPT",
    "SOP",
    "EPH",
    "9 components",
    "tile-parts in turn",
    "symbols at the end of the planes",
    "JP2",
    "precincts of 256 x 64",
    "blocks of 16 x 16",
];

/// The bytes of the marker segments of the main header that are of these `kinds`, without their lengths.
fn fields(file: &[u8], kinds: &[u8]) -> Vec<usize> {
    let start = file.windows(4).position(|four| four == [0xFF, 0x4F, 0xFF, 0x51]);
    let mut at = start.expect("a codestream") + 2;
    let mut places = vec![];
    while file[at + 1] != 0x90 {
        let end = at + 2 + usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]]));
        if kinds.contains(&file[at + 1]) {
            places.extend(at + 4..end);
        }
        at = end;
    }
    places
}

/// The picture that the bytes give as they are, whatever is against them.
fn as_it_stands(reader: &mut Reader, file: &[u8]) -> Option<Vec<u8>> {
    let order = Order {
        file,
        discard: 0,
        want: PROOF,
        limits: &Limits::default(),
        is_careful: false,
    };
    let mut pixels = vec![];
    let made = reader.general.draw(&order, &mut reader.blocks, &mut pixels, true);
    made.is_ok().then_some(pixels)
}

/// How many damages, of a byte each, had which end.
#[derive(Default)]
struct Ends {
    tried: AtomicU32,
    /// The picture came back, and it is said that something had to be guessed.
    mended: AtomicU32,
    /// The file makes sense as it stands: nothing that the picture needs tells that a bit is wrong.
    unnoticed: AtomicU32,
}

impl Ends {
    /// Changes some bits of the bytes at `places`, one at a time, `step` bits apart.
    fn try_bits(&self, reader: &mut Reader, file: &[u8], places: &[usize], step: usize) {
        let bits = (0..8 * places.len()).step_by(step).map(|bit| (places[bit / 8], 1 << (bit % 8)));
        self.try_changes(reader, file, bits);
    }

    /// Changes some bytes of a file, one at a time: where they are, and the bits that change.
    fn try_changes(&self, reader: &mut Reader, file: &[u8], changes: impl Iterator<Item = (usize, u8)>) {
        let (made, picture) = reader.read(file, 0, PROOF).expect("a sound file");
        assert!(made.is_complete && made.has_enough);
        for (place, bits) in changes {
            let mut damaged = file.to_vec();
            damaged[place] ^= bits;
            let read = reader.read(&damaged, 0, PROOF);
            self.tried.fetch_add(1, Relaxed);
            let Ok((made, pixels)) = read else { continue };
            assert!(made.has_enough || !made.is_complete);
            if made.has_enough {
                self.unnoticed.fetch_add(1, Relaxed);
            } else if pixels == picture {
                self.mended.fetch_add(1, Relaxed);
            }
        }
    }

    /// Fails when fewer pictures came back than when this was written: `before`, of so many bits that can be noticed.
    #[track_caller]
    fn check(self, before: (u32, u32)) {
        let (tried, mended, unnoticed) = (self.tried.into_inner(), self.mended.into_inner(), self.unnoticed.into_inner());
        println!("{mended} mended and {unnoticed} unnoticed of {tried}");
        assert!(
            (mended, tried - unnoticed) >= before,
            "{mended} mended of {}, and not {before:?}",
            tried - unnoticed
        );
    }
}

#[test]
fn a_wrong_bit_in_the_settings_is_found_by_the_packets() {
    let ends = Ends::default();
    check_all(2 * NAMES.len(), |reader, number| {
        let file = Example::named(NAMES[number / 2], 10 + number as u64, number % 2 == 0).file;
        // COD, COC, QCD, QCC, POC
        ends.try_bits(reader, &file, &fields(&file, &[0x52, 0x53, 0x5C, 0x5D, 0x5F]), 11);
        None
    });
    ends.check((268, 268));
}

/// The quantiser under the name of the packed packet headers, of the sizes, of a comment.
#[test]
fn a_marker_that_became_another_one_comes_back() {
    let ends = Ends::default();
    check_all(2, |reader, number| {
        let file = Example::named("LRCP", number as u64, number == 0).file;
        let marker = fields(&file, &[0x5C])[0] - 3;
        ends.try_changes(reader, &file, [0x60, 0x51, 0x64].map(|value| (marker, 0x5C ^ value)).into_iter());
        None
    });
    ends.check((6, 6));
}

/// Packets that bring nothing, with all their headers in one segment: a guess that gives it another name leaves no packet at all.
#[test]
fn a_file_of_packet_headers_alone_comes_back() {
    let header = Header {
        layers: 5,
        ..Header::default()
    };
    let mut file = header.start();
    // 3 components, 6 resolutions, 5 layers
    segment(&mut file, 0xFF60, &[&[0, 0, 0, 0, 90][..], &[0; 90]].concat());
    part(&mut file, 0, 0, &[], &[]);
    file.extend(EOC);
    let ends = Ends::default();
    ends.try_bits(&mut Reader::default(), &file, &fields(&file, &[0x52]), 1);
    ends.check((48, 48));
}

/// The packets tell that an exponent is too small, and many a larger one would do for them. What comes back is that of an encoder, in line
/// with the others.
#[test]
fn an_exponent_out_of_line_comes_back() {
    let ends = Ends::default();
    check_all(4, |reader, number| {
        let file = Example::named(["LRCP", "2 levels"][number / 2], number as u64, number % 2 == 0).file;
        // behind the kind of the quantiser: a byte for each band, or two
        let places = fields(&file, &[0x5C]).into_iter().skip(1).step_by(1 + number % 2);
        let changes = places.flat_map(|place| (1..32).step_by(4).map(move |change| (place, change << 3)));
        ends.try_changes(reader, &file, changes);
        None
    });
    ends.check((82, 89));
}

/// A quantiser of one step has nothing to be in line with: the packets would take any exponent that is large enough, where it was the guard
/// bits that lost one.
#[test]
fn an_exponent_that_stands_alone_is_not_doubted_first() {
    let ends = Ends::default();
    check_all(6, |reader, number| {
        let file = Example::named("steps that follow from one", number as u64, false).file;
        ends.try_changes(reader, &file, [(fields(&file, &[0x5C])[0], 0x40)].into_iter());
        None
    });
    ends.check((6, 6));
}

/// Where the picture and its tiles start and end, how many components there are, and how far apart their samples.
#[test]
fn a_wrong_bit_in_the_size_is_found_by_the_packets() {
    let ends = Ends::default();
    // (the last one stays a single tile, however large a picture its header says)
    let names = [&NAMES[..], &["a tile far larger than the picture"; 2]].concat();
    check_all(2 * names.len(), |reader, number| {
        let file = Example::named(names[number / 2], 30 + number as u64, number % 2 == 0).file;
        ends.try_bits(reader, &file, &fields(&file, &[0x51]), 13);
        None
    });
    // (most of the others make a picture that is far too large, or none)
    ends.check((413, 523));
}

/// Many a value may fit the first tile as well as the right one: that which leaves no tile missing comes first.
#[test]
fn a_picture_whose_tiles_are_all_there_comes_before_a_larger_one() {
    let header = Header {
        size: (256, 64),
        tile: (64, 64),
        ..Header::default()
    };
    let mut file = header.start();
    // nothing in the first tile: as many packets whatever its width
    part(&mut file, 0, 0, &[], &[0; 18]);
    let (packet, body) = RowOfBlocks::new(&[(0, 2)]).packet(&[vec![(4, &[0x12; 10])]]);
    let packets = [[packet, body].concat().repeat(3), vec![0; 15]].concat();
    (1..4).for_each(|tile| part(&mut file, tile, 0, &[], &packets));
    file.extend(EOC);
    let mut reader = Reader::default();
    let (made, picture) = reader.read(&file, 0, PROOF).expect("a sound file");
    let [first, second] = [0, 64].map(|column| &picture[4 * column..][..4]);
    assert!(made.has_enough && first != second, "{made:?}, {second:?}");
    // the width of a tile becomes 0
    let width = fields(&file, &[0x51])[21];
    assert_eq!(std::mem::take(&mut file[width]), 64);
    let (made, mended) = reader.read(&file, 0, PROOF).expect("a file that can be mended");
    assert!(!made.has_enough && mended == picture, "{:?}", made.levels);
}

/// A picture whose tiles are all there is as large as it says: a guess that would have others is wrong, however well the first one fits
/// then.
#[test]
fn a_picture_that_has_all_its_tiles_gets_no_others() {
    let mut options = Options {
        place: Rect::new(0..64, 0..64),
        tile_size: (64, 64),
        ..Options::default()
    };
    options.components.truncate(1);
    let mut file = Example::new(options).file;
    // Two numbers are damaged, and the tile is as wide as 256 of them. One byte makes it as narrow as it was, but not the picture; and no
    // other does: neither the end of the picture, nor its start, nor how far apart the samples are
    let size = fields(&file, &[0x51]);
    for (at, width) in [(2, 0x4000u32), (18, 0x4040)] {
        file[size[at]..][..4].copy_from_slice(&width.to_be_bytes());
    }
    let mut reader = Reader::default();
    let (made, picture) = reader.read(&file, 0, PROOF).expect("a picture of some kind");
    assert!(!made.has_enough && Some(picture) == as_it_stands(&mut reader, &file));
    // (and the packets are against that header)
    let is_in_doubt = with_packets(&file, 0, |packets, request, purse| {
        repair::doubt(packets, request, purse).expect("sound settings").is_some()
    });
    assert!(is_in_doubt);
}

/// Bytes that are missing at the end of a tile, or too many there, prove nothing against its headers: the picture is that of a file that
/// stops there, whose headers nobody doubts.
#[test]
fn a_tile_that_ends_too_early_or_too_late_is_read_as_it_is() {
    const NAMES: [&str; 6] = ["LRCP", "SOP", "EPH", "20 layers", "blocks of 4 x 4", "each pass ended"];
    check_all(2 * NAMES.len(), |reader, number| {
        let name = NAMES[number / 2];
        let file = Example::named(name, number as u64, number % 2 == 0).file;
        // one tile in one part, that ends before the end mark
        let start = file.windows(4).position(|four| four == [0xFF, 0x90, 0, 10]).expect("a SOT segment");
        let end = file.len() - 2;
        let with_length = |mut file: Vec<u8>| {
            let length = (file.len() - 2 - start) as u32;
            file[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
            file
        };
        let mut pixels = |file: &[u8]| reader.read(file, 0, PROOF).map(|(_, pixels)| pixels);
        for missing in (1..40).chain([80, 130, 210]).filter(|missing| start + 14 + missing < end) {
            let short = with_length([&file[..end - missing], &file[end..]].concat());
            if pixels(&short) != pixels(&file[..end - missing]) {
                return Some(format!("{name}, {number}: {missing} bytes missing"));
            }
        }
        for more in 1..20 {
            let noise: Vec<u8> = (0..more).map(|index| (index * 91 + number) as u8 & 0x7F).collect();
            let long = with_length([&file[..end], &noise, &file[end..]].concat());
            if pixels(&long) != pixels(&file) {
                return Some(format!("{name}, {number}: {more} bytes too many"));
            }
        }
        None
    });
}

#[test]
fn a_wrong_bit_in_a_packet_header_is_found_by_the_others() {
    let ends = Ends::default();
    check_all(12, |reader, number| {
        let is_packed = number % 2 == 0;
        let file = Example::named(if is_packed { "PPM" } else { "SOP" }, number as u64, number % 4 < 2).file;
        let places: Vec<usize> = if is_packed {
            // behind the number of the segment and the length of the headers
            fields(&file, &[0x60]).into_iter().skip(5).collect()
        } else {
            let markers = file.windows(4).enumerate().filter(|(_, four)| *four == [0xFF, 0x91, 0, 4]);
            markers.flat_map(|(at, _)| at + 6..at + 8).collect()
        };
        ends.try_bits(reader, &file, &places, 11);
        None
    });
    ends.check((432, 465));
}

/// Where a file is cut, nothing is put right: more of it may come, and then the guesses are judged by all of it.
#[test]
fn nothing_is_put_right_in_a_file_that_is_cut() {
    let mended = AtomicU32::new(0);
    check_all(80, |reader, number| {
        let mut options = choices::named("4 tiles", number as u64, number % 4 < 2);
        options.packed_headers = Place::MainHeader;
        let mut file = Example::new(options).file;
        // one bit in the headers of the first tile, or a wavelet that does not exist
        let (kind, index) = if number % 2 == 0 { (0x60, 6 + number / 2) } else { (0x52, 9) };
        let place = fields(&file, &[kind])[index];
        file[place] ^= 0x20;
        for missing in [0, 3, 40] {
            let cut = &file[..file.len() - missing];
            let picture = reader.read(cut, 0, PROOF).ok().map(|(_, pixels)| pixels);
            if picture != as_it_stands(reader, cut) {
                if missing > 0 {
                    return Some(format!("{number}, {missing} bytes missing: another picture"));
                }
                mended.fetch_add(1, Relaxed);
            }
        }
        None
    });
    let mended = mended.into_inner();
    println!("{mended} of 80 mended when they were whole");
    assert!(mended > 60, "{mended} of 80");
}

/// The passes of a block that is cut ask for more than there is of it. When they leave some, its length is wrong, and with it the header.
#[test]
fn a_cut_block_whose_passes_leave_bytes_is_in_doubt() {
    let header = Header {
        components: 1,
        levels: 0,
        ..Header::of_one_tile(64, 1)
    };
    let is_in_doubt = |passes: u32| {
        // the packet says a thousand bytes, and thirty are there
        let (mut packet, body) = RowOfBlocks::new(&[(0, 0)]).packet(&[vec![(passes, &[0x35; 1000])]]);
        packet.extend(&body[..30]);
        with_packets(&header.file(&packet), 0, |packets, request, purse| {
            repair::doubt(packets, request, purse).expect("sound settings").is_some()
        })
    };
    assert_eq!([3, 28].map(is_in_doubt), [true, false]);
}

/// A packet header whose first byte became 0xFF may look like the marker of a SOP segment: nothing is passed over for that.
#[test]
fn a_damaged_header_that_looks_like_a_marker_comes_back() {
    let names = ["LRCP", "RPCL", "20 layers", "blocks of 4 x 4"];
    let mut reader = Reader::default();
    let (mut tried, mut right) = (0, 0);
    for (name, seed) in names.into_iter().flat_map(|name| (9000..9060).map(move |seed| (name, seed))) {
        let file = Example::named(name, seed, seed % 2 == 0).file;
        let places: Vec<usize> = with_packets(&file, 0, |packets, request, purse| {
            packets.prepare(request, purse).expect("a sound tile");
            packets.trace(request, purse);
            let body = request.tile.parts[0].body.start;
            let starts = packets
                .headers
                .iter()
                .filter(|header| header.len() > 1)
                .map(|header| body + header.start);
            starts.filter(|&at| file[at] != 0xFF && file[at + 1] == 0x91).collect()
        });
        let expected = reader.read(&file, 0, PROOF).expect("a sound file").1;
        for at in places {
            let mut damaged = file.clone();
            damaged[at] = 0xFF;
            let found = reader.read(&damaged, 0, PROOF);
            tried += 1;
            right += u32::from(found.is_ok_and(|(made, pixels)| !made.has_enough && pixels == expected));
        }
    }
    println!("{right} of {tried} come back");
    assert!(tried > 10 && right + 1 >= tried, "{right} of {tried} come back");
}

/// A file whose main header was put right is there twice, and the copy comes out of the budget of its picture.
#[test]
fn the_copy_of_a_file_is_counted() {
    let mut file = Example::named("LRCP", 1, true).file;
    let mut reader = Reader::default();
    let (_, picture) = reader.read(&file, 0, PROOF).expect("a sound file");
    // one level more
    let levels = fields(&file, &[0x52])[5];
    file[levels] += 1;
    let mut comes_back = |bytes: usize| {
        let limits = Limits {
            bytes: bytes as u64,
            ..Limits::default()
        };
        let read = reader.read_within(&limits, &file, 0, PROOF);
        read.is_ok_and(|(_, pixels)| pixels == picture)
    };
    let both = picture.len() + file.len();
    assert!(comes_back(both) && !comes_back(both - 1));
}

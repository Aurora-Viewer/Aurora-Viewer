//! On headers made here. The pictures themselves were judged once, on real
//! files: the figures are beside the constants that they gave.

use super::*;

/// The usual texture: one tile, six layers sent one after the other, five
/// halvings, the 9/7 wavelet.
#[derive(Clone, Copy)]
struct Headers {
    width: u32,
    height: u32,
    tile: u32,
    components: u16,
    progression: u8,
    layers: u16,
    levels: u8,
    wavelet: u8,
}
const USUAL: Headers = Headers {
    width: 1024,
    height: 1024,
    tile: 1024,
    components: 3,
    progression: 0,
    layers: 6,
    levels: 5,
    wavelet: 0,
};

impl Headers {
    /// As far as the first packet, with some more segments in the main header.
    fn with(self, more: &[u8]) -> Vec<u8> {
        let mut b = vec![0xff, 0x4f, 0xff, 0x51];
        b.extend((38 + 3 * self.components).to_be_bytes());
        b.extend([0, 0]);
        for side in [self.width, self.height, 0, 0, self.tile, self.tile, 0, 0] {
            b.extend(side.to_be_bytes());
        }
        b.extend(self.components.to_be_bytes());
        b.extend([7, 1, 1].repeat(self.components.into()));
        b.extend([0xff, 0x52, 0, 12, 0, self.progression]);
        b.extend(self.layers.to_be_bytes());
        b.extend([1, self.levels, 4, 4, 0, self.wavelet]);
        b.extend(more);
        b.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0x93]);
        b
    }
    fn read(self) -> File {
        File::read(&self.with(&[])).expect("whole headers")
    }
}

/// What the viewer asks for, for a 1024 x 1024 by halvings.
const USUAL_BYTES: [usize; 7] = [usize::MAX, 176_728, 45_656, 12_888, 4_696, 2_648, 600];

/// Of a wanted size that all the bytes of the file finish.
fn shown(file: &File, held: usize) -> (u8, usize) {
    let show = show(file, held, 0, usize::MAX, SPREAD).expect("a picture");
    (show.discard, show.again)
}

#[test]
fn a_usual_texture_is_decoded_at_full_size_from_its_first_16_kilobytes() {
    let file = USUAL.read();
    // a byte for 64 pixels; then the next end of a layer that is far enough
    assert_eq!(shown(&file, 16_384), (0, 32_600));
    assert_eq!(shown(&file, 16_383), (1, 32_600));
    assert_eq!(shown(&file, 8_200), (1, 32_600));
    assert_eq!(shown(&file, 2_100), (2, 8_200));
    assert_eq!(shown(&file, 45_656), (0, 130_200));
    assert_eq!(shown(&file, 176_728), (0, 520_600));
    // half as many bytes again are far enough, no less
    assert_eq!((shown(&file, 5_466).1, shown(&file, 5_467).1), (8_200, 32_600));
    // other textures wait: 8 pixels a byte
    assert_eq!(
        show(&file, 16_384, 0, usize::MAX, SPREAD_BUSY),
        Some(Show { discard: 2, again: 32_600 })
    );
}

#[test]
fn a_picture_is_never_finer_than_wanted_and_the_last_one_says_so() {
    let file = USUAL.read();
    let at = |held| show(&file, held, 2, 45_656, SPREAD).map(|show| (show.discard, show.again));
    // the end of the third layer is too near that of the size itself
    assert_eq!(at(16_384), Some((2, 45_656)));
    assert_eq!(at(5_000), Some((2, 8_200)));
    assert_eq!(at(45_655), Some((2, 45_656)));
    assert_eq!(at(45_656), Some((2, usize::MAX)));
    // coarser than the file can give: its coarsest size
    assert_eq!(
        show(&file, 700, 6, 600, SPREAD),
        Some(Show {
            discard: 5,
            again: usize::MAX
        })
    );
    // the last picture is worth waiting for from two thirds of its bytes on
    let again = |enough| show(&file, 10_000, 0, enough, SPREAD).unwrap().again;
    assert_eq!((again(48_900), again(48_901)), (48_900, 32_600));
}

#[test]
fn too_few_bytes_show_nothing_but_a_size_that_they_finish() {
    let file = USUAL.read();
    assert_eq!(show(&file, 1_999, 0, usize::MAX, SPREAD), None);
    assert_eq!(shown(&file, 2_000), (2, 8_200));
    assert_eq!(
        show(&file, 600, 5, 600, SPREAD),
        Some(Show {
            discard: 5,
            again: usize::MAX
        })
    );
}

#[test]
fn a_size_is_judged_by_the_pixels_that_it_really_has() {
    let busy = |headers: Headers, held| show(&headers.read(), held, 0, usize::MAX, SPREAD_BUSY).unwrap().discard;
    // a quarter of 1001 is 251, not 250: 63 001 pixels
    let odd = Headers {
        width: 1001,
        height: 1001,
        ..USUAL
    };
    assert_eq!((busy(odd, 7_875), busy(odd, 7_876)), (3, 2));
    let (wide, tall) = (
        Headers {
            width: 2048,
            height: 512,
            tile: 2048,
            ..USUAL
        },
        Headers {
            width: 512,
            height: 2048,
            tile: 2048,
            ..USUAL
        },
    );
    assert_eq!(
        [wide, tall, USUAL].map(|headers| (busy(headers, 32_767), busy(headers, 32_768))),
        [(2, 1); 3]
    );
    // more bytes than any file has
    assert_eq!(busy(USUAL, 1 << 61), 0);
}

#[test]
fn more_bytes_never_make_a_coarser_picture_and_the_last_one_always_comes() {
    for (width, height) in [(1, 1), (16, 9), (64, 64), (200, 1024), (512, 512), (2048, 1024), (8192, 8192)] {
        for (layers, progression, spread) in [(1, 0, SPREAD), (2, 1, SPREAD), (3, 0, SPREAD), (6, 0, SPREAD_BUSY), (6, 2, SPREAD)] {
            let file = Headers {
                width,
                height,
                tile: 8192,
                layers,
                progression,
                ..USUAL
            }
            .read();
            for wanted in 0..=6 {
                let enough = file.enough(wanted, USUAL_BYTES[usize::from(wanted)]);
                let (mut last, mut due) = (u8::MAX, 0);
                for held in (0..3_000_000).step_by(997) {
                    let Some(now) = show(&file, held, wanted, enough, spread) else {
                        assert!(
                            held < 2_000 && last == u8::MAX,
                            "{width}x{height}: a picture was there before {held} bytes"
                        );
                        continue;
                    };
                    assert!(
                        (wanted.min(5)..=5).contains(&now.discard) && now.discard <= last,
                        "{width}x{height}: {now:?} after {last}, {held} bytes"
                    );
                    assert!(now.again > held && now.again >= due, "{width}x{height}: {now:?} at {held} bytes");
                    assert!(
                        held < enough
                            || now
                                == Show {
                                    discard: wanted.min(5),
                                    again: usize::MAX
                                },
                        "{width}x{height}: {now:?} at {held} bytes"
                    );
                    // not before it is worth it, and never for ever
                    assert!(
                        held < enough / 2 || now.again >= enough,
                        "{width}x{height}: {now:?} at {held} bytes"
                    );
                    assert!(
                        now.again <= 9 * held || now.again == usize::MAX,
                        "{width}x{height}: {now:?} at {held} bytes"
                    );
                    (last, due) = (now.discard, now.again);
                }
            }
        }
    }
}

#[test]
fn a_file_that_comes_size_after_size_is_followed_from_one_to_the_next() {
    assert_eq!(Headers { layers: 3, ..USUAL }.read(), USUAL.read());
    let one_layer = Headers { layers: 1, ..USUAL }.read();
    for headers in [
        Headers { layers: 2, ..USUAL },
        Headers { progression: 1, ..USUAL },
        Headers { progression: 2, ..USUAL },
    ] {
        assert_eq!(headers.read(), one_layer);
    }
    // 3 pixels a byte, whatever the decoder has to do; then twice the bytes
    assert_eq!(shown(&one_layer, 16_384), (3, 32_768));
    assert_eq!(shown(&one_layer, 87_381), (2, 174_762));
    assert_eq!(shown(&one_layer, 87_382), (1, 174_764));
    assert_eq!(shown(&one_layer, 349_526), (0, 699_052));
    assert_eq!(show(&one_layer, 16_384, 0, usize::MAX, SPREAD_BUSY).unwrap().discard, 3);
}

#[test]
fn a_file_that_comes_place_after_place_shows_nothing_before_its_end() {
    let changing = File::read(&USUAL.with(&[0xff, 0x5f, 0, 9, 0, 0, 0, 6, 5, 3, 1])).unwrap();
    let others = [
        Headers { progression: 3, ..USUAL },
        Headers { progression: 4, ..USUAL },
        Headers { tile: 1023, ..USUAL },
        Headers {
            width: 1025,
            layers: 1,
            ..USUAL
        },
        Headers {
            height: 1025,
            progression: 1,
            ..USUAL
        },
    ];
    for file in others.map(Headers::read).into_iter().chain([changing]) {
        assert_eq!(file.enough(2, 45_656), usize::MAX);
        assert_eq!(show(&file, 300_000, 2, usize::MAX, SPREAD), None);
        assert_eq!(
            show(&file, 300_000, 2, 300_000, SPREAD),
            Some(Show {
                discard: 2,
                again: usize::MAX
            })
        );
    }
}

#[test]
fn a_file_that_is_exact_or_without_layers_asks_for_four_times_as_much() {
    let lossless = Headers { wavelet: 1, ..USUAL }.read();
    let one_layer = Headers { layers: 1, ..USUAL }.read();
    assert_eq!(USUAL.read().enough(2, 45_656), 45_656);
    assert_eq!((lossless.enough(2, 45_656), one_layer.enough(2, 45_656)), (182_624, 182_624));
    assert_eq!(lossless.enough(2, usize::MAX / 2), usize::MAX);
    // the full size: the estimate would miss the last layers
    for file in [USUAL.read(), lossless, one_layer] {
        assert_eq!(file.enough(0, 45_656), usize::MAX);
    }
    // until then it is shown like any other
    assert_eq!(
        show(&lossless, 45_656, 2, 182_624, SPREAD),
        Some(Show {
            discard: 2,
            again: 182_624
        })
    );
}

#[test]
fn a_component_of_its_own_and_the_header_of_the_first_tile_are_heard() {
    let levels = |more: &[u8], headers: Headers| File::read(&headers.with(more)).unwrap().levels;
    assert_eq!(levels(&[0xff, 0x53, 0, 9, 1, 0, 2, 4, 4, 0, 0], USUAL), 2);
    assert_eq!(levels(&[0xff, 0x53, 0, 9, 1, 0, 7, 4, 4, 0, 0], USUAL), 5);
    // past 256 components their number takes two bytes
    let many = Headers { components: 257, ..USUAL };
    assert_eq!(levels(&[0xff, 0x53, 0, 10, 0, 1, 0, 3, 4, 4, 0, 0], many), 3);
    assert_eq!(levels(&[], Headers { levels: 32, ..USUAL }), 32);
    // segments that say nothing here are passed over
    assert_eq!(levels(&[0xff, 0x5c, 0, 5, 0x40, 0x40, 0x40, 0xff, 0x64, 0, 3, 0], USUAL), 5);

    let mut in_tile = USUAL.with(&[]);
    let packets = in_tile.len() - 2;
    in_tile.splice(packets..packets, [0xff, 0x52, 0, 12, 0, 0, 0, 1, 1, 4, 4, 4, 0, 1]);
    let expected = Headers {
        layers: 1,
        levels: 4,
        wavelet: 1,
        ..USUAL
    }
    .read();
    assert_eq!(File::read(&in_tile), Some(expected));
}

#[test]
fn a_picture_is_measured_from_its_own_corner() {
    // the numbers of the first segment: far corner, near corner, tile, corner of the tiles
    let placed = |numbers: [u32; 8]| {
        let mut headers = USUAL.with(&[]);
        headers[8..40].copy_from_slice(numbers.map(u32::to_be_bytes).as_flattened());
        File::read(&headers)
    };
    let usual = Some(USUAL.read());
    assert_eq!(placed([1034, 1124, 10, 100, 1034, 1124, 0, 0]), usual);
    assert_eq!(placed([1034, 1124, 10, 100, 1024, 1024, 10, 100]), usual);
    // a tile that ends before the picture, across or down
    for numbers in [[1034, 1124, 10, 100, 1023, 1124, 10, 0], [1034, 1124, 10, 100, 1034, 1023, 0, 100]] {
        assert_eq!(placed(numbers).unwrap().sequence, Sequence::Places);
    }
    // nothing between the two corners
    for numbers in [[10, 1124, 10, 100, 1034, 1124, 0, 0], [1034, 99, 10, 100, 1034, 1124, 0, 0]] {
        assert_eq!(placed(numbers), None);
    }
}

#[test]
fn a_box_around_the_file_changes_nothing() {
    let bare = USUAL.with(&[]);
    let signature = [0, 0, 0, 12, b'j', b'P', b' ', b' ', 13, 10, 0x87, 10];
    let kind = [0, 0, 0, 20, b'f', b't', b'y', b'p', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let long = [0, 0, 0, 1, b'x', b'm', b'l', b' ', 0, 0, 0, 0, 0, 0, 0, 17, b'?'];
    let ends: [&[u8]; 2] = [
        &[0, 0, 0, 0, b'j', b'p', b'2', b'c'],
        &[0, 0, 0, 1, b'j', b'p', b'2', b'c', 0, 0, 0, 0, 0, 0, 9, 9],
    ];
    for end in ends {
        let boxed = [&signature[..], &kind, &long, end, &bare].concat();
        assert_eq!(File::read(&boxed), File::read(&bare));
        // boxes that lie: no harm, and never another file than this one
        for (at, value) in (0..boxed.len() - bare.len()).flat_map(|at| [0, 1, 7, 8, 127, 255].map(|value| (at, value))) {
            let mut lying = boxed.clone();
            lying[at] = value;
            assert!(File::read(&lying).is_none_or(|file| Some(file) == File::read(&bare)));
        }
    }
    let after = |boxes: &[&[u8]]| File::read(&[&boxes.concat()[..], ends[0], &bare].concat());
    assert!(after(&[&signature]).is_some());
    // one that goes nowhere, one longer than any file, a first one that is not that of a JP2 file: it is found all the same
    let damaged: [&[&[u8]]; 3] = [
        &[&signature, &[0, 0, 0, 7, b'f', b'r', b'e', b'e']],
        &[&signature, &[0, 0, 0, 1, b'x', b'm', b'l', b' ', 0, 0, 0, 1, 0, 0, 0, 16]],
        &[&[0, 0, 0, 12, b'j', b'P', b' ', b'?', 13, 10, 0x87, 10]],
    ];
    for boxes in damaged {
        assert_eq!(after(boxes), File::read(&bare), "{boxes:?}");
    }
}

#[test]
fn headers_that_are_cut_are_not_a_file_yet() {
    let whole = USUAL.with(&[]);
    // the main header, then the marker of the first tile
    let main = whole.len() - 14;
    for held in 0..whole.len() {
        assert_eq!(File::read(&whole[..held]).is_some(), held >= main + 2, "{held} bytes");
    }
    // what follows them is not looked at
    let packets = [0, 0, 0xff, 0x52, 0, 12, 0, 4, 0, 1, 1, 1, 4, 4, 0, 1];
    assert_eq!(File::read(&[&whole[..], &packets].concat()), File::read(&whole));
    // nor is there a file without its settings, or with some that make no sense
    let coding = whole.windows(2).position(|pair| pair == [0xff, 0x52]).unwrap();
    assert_eq!(File::read(&[&whole[..coding], &whole[main..]].concat()), None);
    for headers in [Headers { progression: 9, ..USUAL }, Headers { levels: 33, ..USUAL }] {
        assert_eq!(File::read(&headers.with(&[])), None);
    }
    // the four bytes that start it are known by three of them
    for start in 0..4 {
        let mut other = whole.clone();
        other[start] ^= 1;
        assert_eq!(File::read(&other), File::read(&whole), "byte {start}");
        other[(start + 1) % 4] ^= 1;
        assert_eq!(File::read(&other), None, "byte {start} and the next one");
    }
}

#[test]
fn damaged_headers_are_read_without_harm() {
    let headers = Headers { components: 2, ..USUAL }.with(&[0xff, 0x53, 0, 9, 1, 0, 2, 4, 4, 0, 0]);
    for (at, value) in (0..headers.len()).flat_map(|at| (0..=255).map(move |value| (at, value))) {
        let mut damaged = headers.clone();
        damaged[at] = value;
        let Some(file) = File::read(&damaged) else { continue };
        assert!(file.width > 0 && file.height > 0 && file.levels <= 32);
        for held in [0, 2_000, 16_384, usize::MAX / 2, usize::MAX - 1, usize::MAX] {
            for (wanted, spread) in [(0, SPREAD), (3, SPREAD_BUSY), (255, u32::MAX)] {
                let enough = file.enough(wanted, 45_656);
                if let Some(now) = show(&file, held, wanted, enough, spread) {
                    assert!(now.discard <= file.levels && now.again > held.min(usize::MAX - 1));
                }
            }
        }
    }
}

/// The bytes that follow the headers may be many, and are asked about at each piece that comes: they are not gone through.
#[test]
fn a_file_is_looked_at_no_further_than_its_headers_go() {
    // The first part of the tile is said to be longer than what has come; another one, that changes the order of the packets, comes sooner.
    let with_another_at = |place: usize| {
        let mut file = USUAL.with(&[]);
        let end = file.len();
        file[end - 8..end - 2].copy_from_slice(&[0, 15, 0, 0, 0, 2]);
        file.resize(place, 0);
        file.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 1, 2]);
        file.extend([0xff, 0x5f, 0, 9, 0, 0, 0, 6, 5, 3, 1, 0xff, 0x93]);
        File::read(&file)
    };
    assert_eq!(with_another_at(HEADERS - 50).unwrap().sequence, Sequence::Places);
    assert_eq!(with_another_at(HEADERS), Some(USUAL.read()));
    // but as far as that, the one of the first tile included, whatever the length of a comment
    let in_tile = [0xff, 0x52, 0, 12, 0, 0, 0, 1, 1, 4, 4, 4, 0, 1];
    let expected = Headers {
        layers: 1,
        levels: 4,
        wavelet: 1,
        ..USUAL
    };
    for length in (300..HEADERS).chain([20_000]) {
        let mut comment = vec![0xff, 0x64];
        comment.extend((length as u16).to_be_bytes());
        comment.resize(length + 2, 0);
        let mut file = USUAL.with(&comment);
        let packets = file.len() - 2;
        file.splice(packets..packets, in_tile);
        file.resize(file.len() + 1_000, 0);
        assert_eq!(File::read(&file), Some(expected.read()), "a comment of {length} bytes");
    }
}

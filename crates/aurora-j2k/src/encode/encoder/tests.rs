//! What is in a file: the samples that it should have, and as many as its room allows.

use super::super::bit_planes::tests::samples_in;
use super::super::layers::{A_BLOCK, A_PASS_IN_A_LAYER, Corner};
use super::super::tests::packet_reader::PacketReader;
use super::super::tests::{Look, MadeUp, error, read};
use super::super::{TextureContent, encode, passes};
use super::*;
use crate::witness::blocks::{Block, Dice};
use crate::witness::{place, samples};

/// Where the packets of a file start.
fn first_packet(file: &[u8]) -> usize {
    file.windows(2).position(|two| two == [0xFF, 0x93]).expect("a tile") + 2
}

#[test]
fn layers_end_where_viewers_ask_for_more() {
    assert_eq!(layer_ends(4 * 4 * 3, false), [Some(600)]);
    assert_eq!(layer_ends(64 * 64 * 3, false), [Some(600), Some(1536)]);
    assert_eq!(
        layer_ends(128 * 128 * 4, true),
        [Some(600), Some(2000), Some(8000), Some(8192), None]
    );
    let ends = layer_ends(1024 * 1024 * 3, false);
    assert_eq!(ends, [600, 2000, 8000, 32_000, 128_000, 393_216].map(Some));
}

/// An encoder that has the samples of a picture as they are, without the colour transform.
fn encoder(made_up: &MadeUp, lossless: bool) -> Encoder {
    Encoder::new(Instructions::best(), &made_up.picture(), lossless, false)
}

/// The lossy file of a picture whose passes are all coded, so that nothing is left to a guess.
fn with_all_passes(made_up: &MadeUp) -> Vec<u8> {
    let mut encoder = encoder(made_up, false);
    let mut ends = layer_ends(made_up.pixels.len(), false);
    let mut file = vec![];
    let tile = markers::open(&mut file, &encoder.layout, ends.len() as u8);
    ends.iter_mut().flatten().for_each(|end| *end -= file.len());
    *ends.iter_mut().flatten().last().expect("the first layer has an end") -= markers::END.len();
    encoder.code(ends.len(), None);
    encoder.write(encoder.packets(), &ends, &mut file);
    markers::close_tile(&mut file, tile);
    file
}

/// The corners of a block tell what a file gains by it, in the error of the picture, for each byte that it takes, with those of the
/// headers.
#[test]
fn corners_add_up_to_all_that_a_block_takes_off_the_error() {
    let mut dice = Dice::new(23);
    let layers = 5;
    for look in BUSY {
        let made_up = MadeUp::new(100, 120, 1, look, &mut dice);
        let mut encoder = encoder(&made_up, false);
        encoder.code(layers, None);
        for band in &encoder.layout.bands {
            for block in band.blocks() {
                // a decoder has 0 for a sample that it does not know, and then the middle of its step
                let samples = samples_in(&encoder.blocks.of(block));
                let sizes = samples.iter().flatten().map(|sample| f64::from(sample.unsigned_abs()));
                let error: f64 = sizes.filter(|&size| size > 0.0).map(|size| (size + 0.5).powi(2)).sum();
                let coded = encoder.coded.of(block);
                let (mut before, mut gain) = (0.0, 0.0);
                for corner in coded.corners {
                    let lengths = &coded.lengths[..corner.passes.into()];
                    let own = lengths.iter().scan(0, |last, &bytes| Some(bytes > std::mem::replace(last, bytes)));
                    let headers = A_BLOCK + own.filter(|&has_bytes| has_bytes).count() as f64 * A_PASS_IN_A_LAYER * layers as f64;
                    let cost = f64::from(corner.bytes) + headers;
                    gain += f64::from(corner.slope) * (cost - before);
                    before = cost;
                }
                // (the last passes of some blocks take samples a little further from their values: no corner is there)
                let wanted = error * band.weight;
                assert!(
                    (wanted * 0.9999..=wanted * 1.01).contains(&gain),
                    "{made_up}: {gain} for {wanted}, {band:?}"
                );
            }
        }
    }
}

/// Pictures whose passes all have their room, down to the last one.
#[test]
fn the_smallest_pictures_have_everything_in_their_files() {
    let mut dice = Dice::new(24);
    for (width, height, components) in [(4, 4, 3), (4, 4, 4), (8, 8, 3), (3, 17, 2), (1, 60, 1)] {
        for look in Look::ALL {
            let made_up = MadeUp::new(width, height, components, look, &mut dice);
            let file = encode(&made_up.picture(), false, TextureContent::Data).expect("a picture");
            assert!(file == with_all_passes(&made_up), "{made_up}");
        }
    }
}

/// Pictures that need more room than there is, but for the last kind.
const BUSY: [Look; 4] = [Look::Clouds, Look::Squares, Look::Noise, Look::Points];

/// How much worse an error is than another, in decibels. Nobody sees half a grey level: what is under it is as good.
fn loss(own: f64, best: f64) -> f64 {
    10.0 * (own.max(0.25) / best.max(0.25)).log10()
}

/// What the passes that are chosen leave of the error, against all of them: 0.004 dB more on average, measured on 60 pictures of each look
/// and size on 2026-12-26. (0.1 dB more at worst in clouds and noise. Squares may lose or gain 0.4 dB by one piece at their end.)
#[test]
fn the_passes_that_are_not_coded_are_hardly_missed() {
    let mut dice = Dice::new(17);
    let mut sum = 0.0;
    for (width, height, components) in [(64, 64, 3), (100, 70, 4), (128, 128, 3), (190, 120, 3), (256, 256, 1)] {
        for look in BUSY {
            let made_up = MadeUp::new(width, height, components, look, &mut dice);
            let file = encode(&made_up.picture(), false, TextureContent::Data).expect("a picture");
            let all = with_all_passes(&made_up);
            let [own, best] = [&file, &all].map(|file| error(&read(file, 0).1, &made_up.shown()));
            let loss = loss(own, best);
            assert!(loss < 0.2, "{made_up}: {loss} dB");
            assert!(file.len() <= all.len() + 2, "{made_up}: {} bytes for {}", file.len(), all.len());
            sum += loss;
        }
    }
    assert!(sum / 20.0 < 0.01, "{} dB", sum / 20.0);
}

/// The samples of a pattern are alike: one of its passes may take much off the error where the next one takes nothing, or the other way round.
/// The choice does not believe that they are all as good, or as bad.
#[test]
fn the_passes_of_a_pattern_are_hardly_missed_either() {
    for (width, height, components, across, down, ink) in [
        (128, 128, 1, 3, 3, 255),
        (128, 128, 1, 16, 16, 255),
        (256, 128, 1, 6, 16, 255),
        (256, 128, 1, 5, 6, 100),
        (128, 128, 3, 7, 6, 100),
    ] {
        let pixels = (0..width * height).flat_map(|at: usize| {
            let is_ink = (at % width / across + at / width / down).is_multiple_of(2);
            vec![if is_ink { ink } else { 0 }; components]
        });
        let made_up = MadeUp {
            width,
            height,
            components,
            look: Look::Squares,
            pixels: pixels.collect(),
        };
        let file = encode(&made_up.picture(), false, TextureContent::Data).expect("a picture");
        let [own, best] = [file, with_all_passes(&made_up)].map(|file| error(&read(&file, 0).1, &made_up.shown()));
        let loss = loss(own, best);
        assert!(loss < 0.1, "{made_up}, {across} x {down} of {ink}: {loss} dB");
    }
}

/// All that is left of the passes that were chosen may be too large for the end of a small file: some others are then coded for it. (Of 240
/// clouds of 128 x 128, the files were 97.3 % full on average before that, and 93.8 % at worst. They are 99.8 % and 98.6 %.)
#[test]
fn a_small_file_that_needs_all_its_room_has_little_of_it_left() {
    let mut dice = Dice::new(27);
    for (width, height, components) in [(64, 64, 3), (100, 70, 4), (128, 128, 3), (256, 256, 1)] {
        for look in [Look::Clouds, Look::Clouds, Look::Clouds, Look::Noise] {
            let made_up = MadeUp::new(width, height, components, look, &mut dice);
            let file = encode(&made_up.picture(), false, TextureContent::Data).expect("a picture");
            let room = made_up.pixels.len() / COMPRESSION;
            assert!(file.len() + room / 80 >= room, "{made_up}: {} bytes for {room}", file.len());
        }
    }
}

/// The blocks that go on for the end of a file keep the corners that they had, and the layers before the last one their passes.
#[test]
fn what_fills_the_end_of_a_file_is_in_its_last_layer_alone() {
    let mut dice = Dice::new(29);
    let ends = [600, 2000, 6100].map(Some);
    let (mut files, mut blocks_with_late, mut blocks_with_others) = (0, 0, 0);
    for _ in 0..12 {
        let made_up = MadeUp::new(128, 128, 3, Look::Clouds, &mut dice);
        let mut encoder = encoder(&made_up, false);
        let mut choice = encoder.code_what_is_worth_it(ends.len(), 6100);
        // the packets of the file, how much room is left, and the passes of the blocks after each layer
        let file = |encoder: &Encoder| {
            let mut file = vec![];
            let packets = encoder.write(encoder.packets(), &ends, &mut file);
            let mut reader = PacketReader::new(&encoder.layout);
            let mut at = 0;
            let passes = ends.map(|_| {
                at += reader.layer(&file[at..]);
                let passes = reader.blocks.iter().map(|block| block.passes);
                passes.collect::<Vec<u32>>()
            });
            (packets, 6100 - file.len(), passes)
        };
        let corners = |encoder: &Encoder| {
            let all = (0..encoder.blocks.len()).map(|block| encoder.coded.of(block).corners.to_vec());
            all.collect::<Vec<_>>()
        };
        let ((packets, gap, passes), before) = (file(&encoder), corners(&encoder));
        let (coded, in_file) = (|block| encoder.coded.of(block), |block| packets.passes(block));
        if gap <= 6100 / MUCH_ROOM || !choice.fill_the_end(gap, coded, in_file) {
            continue;
        }
        encoder.code(ends.len(), Some(&mut choice));
        let ((_, gap_after, passes_after), after) = (file(&encoder), corners(&encoder));
        assert!(
            gap_after <= 6100 / 80 && gap_after < gap,
            "{made_up}: {gap}, then {gap_after} bytes are left"
        );
        assert_eq!(passes_after[..2], passes[..2], "{made_up}: the first layers have other passes");
        assert!(passes_after[2].iter().zip(&passes[2]).all(|(after, before)| after >= before));
        for (before, after) in before.iter().zip(&after) {
            let late = after.partition_point(|corner| !corner.late);
            let passes = |corners: &[Corner]| corners.iter().map(|corner| corner.passes).collect::<Vec<u8>>();
            blocks_with_late += usize::from(late < after.len());
            blocks_with_others += usize::from(passes(&after[..late]) != passes(before));
        }
        files += 1;
    }
    // (where a code string goes on, the last lengths before may change by a byte, and with them a corner: in one block here)
    assert!(files > 2 && blocks_with_late > 40, "{files} files, {blocks_with_late} blocks");
    assert!(blocks_with_others < 4, "{blocks_with_others} blocks have other corners than before");
}

/// A picture that needs less than its room has no end to fill: its file has nothing but the passes that were worth it.
#[test]
fn a_file_that_does_not_need_its_room_is_not_filled() {
    let mut dice = Dice::new(31);
    for (width, height, components) in [(64, 64, 3), (100, 100, 3), (128, 128, 3), (200, 160, 1)] {
        let made_up = MadeUp::new(width, height, components, Look::Waves, &mut dice);
        let file = encode(&made_up.picture(), false, TextureContent::Data).expect("a picture");
        let (start, room) = (first_packet(&file), made_up.pixels.len() / COMPRESSION);
        assert!(file.len() < room * 9 / 10, "{made_up}: {} bytes for {room}", file.len());
        let layers = layer_ends(made_up.pixels.len(), false).len();
        let mut encoder = encoder(&made_up, false);
        encoder.code_what_is_worth_it(layers, room - start - markers::END.len());
        let mut reader = PacketReader::new(&encoder.layout);
        (0..layers).fold(start, |at, _| at + reader.layer(&file[at..]));
        for (block, seen) in reader.blocks.iter().enumerate() {
            let worth_it = encoder.coded.of(block).lengths.len();
            assert!(seen.passes as usize <= worth_it, "{made_up}: {} passes for {worth_it}", seen.passes);
        }
    }
}

#[test]
fn every_layer_ends_where_it_should_and_is_full_if_there_is_enough() {
    let mut dice = Dice::new(18);
    // (the last layer of 58 x 92 pixels ends a byte after the one before, though a packet takes a byte)
    for (width, height, components) in [(8, 8, 3), (30, 50, 2), (64, 64, 4), (58, 92, 3), (180, 100, 3)] {
        for look in BUSY {
            for lossless in [false, true] {
                let made_up = MadeUp::new(width, height, components, look, &mut dice);
                let content = dice.of(&[TextureContent::Colour, TextureContent::Data]);
                let file = encode(&made_up.picture(), lossless, content).expect("a picture");
                let ends = layer_ends(made_up.pixels.len(), lossless);
                let layout = encoder(&made_up, lossless).layout;
                let mut reader = PacketReader::new(&layout);
                let mut at = first_packet(&file);
                for (layer, end) in ends.iter().enumerate() {
                    at += reader.layer(&file[at..]);
                    let is_last = layer + 1 == ends.len();
                    let Some(end) = *end else { break };
                    let whole = at + if is_last { markers::END.len() } else { 0 };
                    assert!(whole <= end, "{made_up}: layer {layer} ends at {whole} for {end}");
                    // (what comes after a layer that is not full is little: the file is about to end)
                    let is_full = whole + 8 + end / 50 >= end;
                    assert!(
                        is_full || file.len() < end + end / 10 || lossless,
                        "{made_up}: layer {layer} ends at {whole} for {end}"
                    );
                }
                assert_eq!(at + markers::END.len(), file.len());
            }
        }
    }
}

/// The bytes FF of the headers take a bit more than was counted: a layer that fills its room may then be too large, and is made again. That
/// takes few pictures out of many, and one room in 75 in these.
#[test]
fn no_layer_is_a_byte_too_large_whatever_its_room() {
    let mut dice = Dice::new(22);
    for _ in 0..3 {
        let made_up = MadeUp::new(300, 300, 1, Look::Points, &mut dice);
        let mut encoder = encoder(&made_up, false);
        encoder.code(1, None);
        let mut file = vec![];
        for room in encoder.layout.packets()..2000 {
            file.clear();
            encoder.write(encoder.packets(), &[Some(room)], &mut file);
            assert!(file.len() <= room, "{made_up}: {} bytes for {room}", file.len());
        }
    }
}

/// The decoder of the standard finds in each block, after as many passes as the file has of it, what the transform has left there.
#[test]
fn every_block_of_a_file_has_the_samples_that_the_transform_gave_it() {
    let mut dice = Dice::new(19);
    for (width, height, components, look) in [(150, 90, 3, Look::Clouds), (70, 133, 1, Look::Noise), (40, 50, 4, Look::Soft)] {
        for lossless in [false, true] {
            let made_up = MadeUp::new(width, height, components, look, &mut dice);
            let file = encode(&made_up.picture(), lossless, TextureContent::Data).expect("a picture");
            let Encoder { layout, blocks, .. } = encoder(&made_up, lossless);
            let mut reader = PacketReader::new(&layout);
            let mut at = first_packet(&file);
            layer_ends(made_up.pixels.len(), lossless)
                .iter()
                .for_each(|_| at += reader.layer(&file[at..]));
            for band in &layout.bands {
                for number in band.blocks() {
                    let (truth, seen) = (blocks.of(number), &reader.blocks[number]);
                    let (w, h) = band.size_of(number);
                    let planes = truth.planes();
                    assert!(
                        !lossless || seen.passes as usize == passes::of_planes(planes),
                        "{made_up}: passes are missing"
                    );
                    if seen.passes == 0 {
                        continue;
                    }
                    assert_eq!(seen.lacking as usize, band.planes - planes);
                    let read = samples(&Block {
                        data: seen.bytes.clone(),
                        w: w as u8,
                        h: h as u8,
                        band: band.orientation,
                        planes: planes as u8,
                        passes: seen.passes as u8,
                        lossless,
                    });
                    let last_plane = planes - 1 - (seen.passes as usize - 1).div_ceil(3);
                    let truth = samples_in(&truth);
                    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                        let magnitude = u32::from(truth[y][x].unsigned_abs());
                        let negative = u32::from(truth[y][x] < 0);
                        let (i, known) = (place(x, y), read.known[place(x, y)]);
                        if read.significant[i] == 1 {
                            assert_eq!(
                                (read.magnitude[i], read.negative[i]),
                                (magnitude >> known << known, negative),
                                "{made_up}"
                            );
                        } else {
                            assert_eq!(magnitude >> last_plane >> 1, 0, "{made_up}");
                        }
                    }
                }
            }
        }
    }
}

/// What the passes of pictures take and give, against what was guessed from their planes, and once their samples were found.
#[test]
fn guesses_are_near_what_the_passes_take_and_give() {
    let mut dice = Dice::new(21);
    let (mut guessed, mut taken, mut gains) = ([0.0; 2], [0.0; 2], [0.0; 2]);
    for look in [Look::Clouds, Look::Noise, Look::Clouds, Look::Soft] {
        let made_up = MadeUp::new(260, 200, 1, look, &mut dice);
        let mut encoder = encoder(&made_up, false);
        let choice = encoder.code_what_is_worth_it(1, 13_000);
        for block in 0..encoder.blocks.len() {
            let coded = encoder.coded.of(block);
            let (mut before, mut last_two) = (0.0, [0.0; 2]);
            for (step, passes) in choice.guesses(block) {
                let Some(&bytes) = coded.lengths.get(passes - 1) else { break };
                let with_headers = f64::from(bytes) + A_BLOCK + A_PASS_IN_A_LAYER * passes as f64;
                guessed[usize::from(step.seen)] += f64::from(step.bytes);
                taken[usize::from(step.seen)] += with_headers - before;
                (before, last_two) = (with_headers, [last_two[1], f64::from(step.gain)]);
            }
            gains[0] += last_two[0] + last_two[1];
            gains[1] += coded.recent;
        }
    }
    // (0.93, 0.996 and 1.06 on 2026-12-26)
    let [from_planes, once_found] = [0, 1].map(|seen| guessed[seen] / taken[seen]);
    assert!((0.8..1.2).contains(&from_planes), "{from_planes}");
    assert!((0.94..1.06).contains(&once_found), "{once_found}");
    assert!((0.85..1.25).contains(&(gains[0] / gains[1])), "{}", gains[0] / gains[1]);
}

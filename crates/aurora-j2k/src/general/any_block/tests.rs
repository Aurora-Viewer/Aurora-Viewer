//! Blocks of every style and shape: true ones, and what is left of them once they are cut or damaged. What this decoder makes of them is
//! held against the passes of the standard, one sample at a time, on every kind of processor.

use super::*;
use crate::general::tests::counting::cost;
use crate::general::tests::maker::block::{self, Sample, Segment};
use crate::processor::Processor;
use crate::states::STATES;
use crate::witness::blocks::Dice;

struct Trial {
    shape: BlockShape,
    /// The same for the passes that it is held against.
    plain: block::Shape,
    samples: Vec<Sample>,
    /// The bytes of each segment, and its passes.
    segments: Vec<(Vec<u8>, u32)>,
}

/// The sides of a block: 4 samples to 1024, 4096 of them at most, and what the edge of a band leaves of these.
fn sides(dice: &mut Dice) -> (usize, usize) {
    loop {
        let mut side = || match dice.below(5) {
            0 => 1 + dice.below(8),
            1 => 1 << dice.below(11),
            2 => 64,
            _ => 1 + dice.below(64),
        };
        let (width, height) = (side(), side());
        // (long ones take their time without a compiler that helps)
        if width * height <= 1024 || width * height <= 4096 && dice.one_in(8) {
            return (width, height);
        }
    }
}

impl Trial {
    /// A sound block of `most_planes` planes at most, all its passes there, of samples that are of every size, often alike.
    fn new(most_planes: u32, dice: &mut Dice) -> Trial {
        let (width, height) = sides(dice);
        let most_bits = 1 + dice.below(most_planes as usize) as u32;
        let (is_dense, is_smooth) = (dice.one_in(2), dice.one_in(3));
        let mut samples: Vec<Sample> = vec![];
        for index in 0..width * height {
            let bits = if is_dense || dice.one_in(8) {
                dice.below(most_bits as usize + 1)
            } else {
                0
            };
            let sample = Sample {
                magnitude: u128::from(dice.bits()) & ((1 << bits) - 1),
                is_negative: dice.one_in(2),
                ..Sample::default()
            };
            let is_like_the_last = is_smooth && index % width != 0 && !dice.one_in(3);
            samples.push(if is_like_the_last { samples[index - 1] } else { sample });
        }
        // a region of interest is above all the planes of the others
        let region_shift = if dice.one_in(4) { most_bits + dice.below(3) as u32 } else { 0 };
        for sample in samples.iter_mut().filter(|_| region_shift > 0) {
            sample.shift = if dice.one_in(3) { region_shift } else { 0 };
        }
        let plain = block::Shape {
            width,
            height,
            band: dice.below(4) as u32,
            style: dice.below(64) as u8,
        };
        let (planes, segments) = block::write(plain, &samples);
        let with_passes = |Segment { bytes, needed }| (bytes, needed.len() as u32);
        Trial {
            shape: BlockShape {
                width,
                height,
                band: plain.band as u8,
                style: BlockStyle::from_bits(plain.style).expect("a style of Part 1"),
                planes,
                region_shift,
                band_planes: most_bits,
            },
            plain,
            samples,
            segments: segments.into_iter().map(with_passes).collect(),
        }
    }

    /// Leaves some of the block out, and changes some of the rest.
    fn damage(&mut self, dice: &mut Dice) {
        if dice.one_in(3) && !self.segments.is_empty() {
            // the last passes are not there, and maybe not all the bytes of those that are
            self.segments.truncate(1 + dice.below(self.segments.len()));
            if let Some((bytes, passes)) = self.segments.last_mut() {
                *passes = 1 + dice.below(*passes as usize) as u32;
                bytes.truncate(dice.below(bytes.len() + 1));
            }
        }
        for (bytes, _) in &mut self.segments {
            match dice.below(6) {
                0 => bytes.extend(dice.bits().to_le_bytes()),
                1 | 2 if !bytes.is_empty() => {
                    let at = dice.below(bytes.len());
                    // a wrong bit, or what stops the coder, or a carry that comes late
                    let changes = [bytes[at] ^ 1 << dice.below(8), 0xFF, dice.bits() as u8];
                    bytes[at] = dice.of(&changes);
                    if let Some(next) = bytes.get_mut(at + 1).filter(|_| dice.one_in(4)) {
                        *next = 0x80 + dice.below(32) as u8;
                    }
                }
                _ => {}
            }
        }
        // a damaged header may say something else of its planes
        if dice.one_in(6) {
            self.shape.planes = self.shape.planes.saturating_add_signed(dice.of(&[-2, -1, 1, 2])).max(1);
        }
    }
}

/// What a sample is worth, in halves of a quantiser step: what is not known of it counts for its middle.
fn value(shape: &BlockShape, sample: &Sample, is_lossless: bool) -> i64 {
    if sample.magnitude == 0 {
        return 0;
    }
    let shift = shape.region_shift;
    let is_inside = shift > 0 && sample.magnitude >> shift != 0;
    let (magnitude, known) = if is_inside {
        (sample.magnitude >> shift, sample.known.max(shift) - shift)
    } else {
        // A damaged block may have bits between the planes of its band and the region of interest: they do not count. (A sample that has no
        // other one is worth the half alone.)
        (
            sample.magnitude & ((1 << shape.band_planes) - 1),
            sample.known.min(shape.band_planes),
        )
    };
    let value = (2 * magnitude as i64 + (1 << known)) & !i64::from(is_lossless);
    if sample.is_negative { -value } else { value }
}

/// Decodes the segments of a block on every kind of processor. Whether they make sense, and the samples. `late`: samples that its late
/// planes may pass by, once its bytes are far behind.
fn decode(shape: &BlockShape, segments: &[(Vec<u8>, u32)], is_lossless: bool, late: u64) -> (bool, Vec<i64>) {
    let (mut bytes, mut pieces) = (vec![], vec![]);
    for (segment, passes) in segments {
        // a segment comes in one packet, or in two with something between them
        let first = if segment.len() % 2 == 0 { passes / 2 } else { 0 };
        let (one, two) = segment.split_at(if first > 0 { segment.len() / 3 } else { 0 });
        for (piece, passes) in [(one, first), (two, passes - first)] {
            if passes > 0 {
                pieces.push((bytes.len()..bytes.len() + piece.len(), passes));
                bytes.extend(piece);
                bytes.push(0x5A);
            }
        }
    }
    let mut found = None;
    Processor::each(|kind| {
        let mut decoder = BlockDecoder {
            late: Purse::with(late),
            ..BlockDecoder::default()
        };
        let is_sound = decoder.decode(shape, &bytes, pieces.iter().cloned());
        let count = shape.width * shape.height;
        let mut wide = vec![0i64; count];
        decoder.write_64(is_lossless, shape.width, &mut wide);
        // the same in smaller numbers where they are large enough
        if shape.bits() < 32 {
            let mut numbers = vec![0i32; count];
            decoder.write_32(is_lossless, shape.width, &mut numbers);
            assert!(numbers.iter().map(|&number| i64::from(number)).eq(wide.iter().copied()));
        }
        if shape.bits() < 16 {
            let mut numbers = vec![0i16; count];
            decoder.write_16(is_lossless, shape.width, &mut numbers);
            assert!(numbers.iter().map(|&number| i64::from(number)).eq(wide.iter().copied()));
        }
        let result = (is_sound, wide);
        let first = found.get_or_insert_with(|| result.clone());
        assert!(*first == result, "another block on {kind:?}: {shape:?}");
    });
    found.expect("a processor at least")
}

#[test]
fn a_block_of_any_style_gives_its_samples_back() {
    let dice = &mut Dice::new(1);
    for number in 0..400 {
        let trial = Trial::new(if number % 4 == 0 { 38 } else { 14 }, dice);
        let (is_sound, found) = decode(&trial.shape, &trial.segments, true, 0);
        assert!(is_sound, "{:?}", trial.shape);
        let right = trial.samples.iter().map(|sample| {
            let magnitude = 2 * sample.magnitude as i64;
            if sample.is_negative { -magnitude } else { magnitude }
        });
        assert!(found.into_iter().eq(right), "{:?}", trial.shape);
    }
}

#[test]
fn what_is_left_of_a_block_is_what_the_standard_says_of_it() {
    let dice = &mut Dice::new(2);
    let mut unsound = 0;
    for _ in 0..600 {
        // (its passes are few enough for none to end it early)
        let mut trial = Trial::new(6, dice);
        trial.damage(dice);
        let shape = &trial.shape;
        let segments: Vec<(&[u8], u32)> = trial.segments.iter().map(|(bytes, passes)| (&bytes[..], *passes)).collect();
        let (samples, is_sound) = block::read(trial.plain, shape.planes, &segments);
        for is_lossless in [true, false] {
            let found = decode(shape, &trial.segments, is_lossless, 0);
            let right: Vec<i64> = samples.iter().map(|sample| value(shape, sample, is_lossless)).collect();
            assert!(found == (is_sound, right), "{shape:?}, sound: {is_sound}, lossless: {is_lossless}");
        }
        unsound += u32::from(!is_sound);
    }
    assert!(unsound > 50, "{unsound}");
}

/// The byte after 0xFF is one of the segment up to 0x8F. From 0x90 on it is a marker, and nothing comes after it.
#[test]
fn a_segment_ends_at_a_marker() {
    let shape = BlockShape {
        width: 8,
        height: 8,
        band: 0,
        style: BlockStyle::from_bits(0).expect("a style of Part 1"),
        planes: 10,
        region_shift: 0,
        band_planes: 10,
    };
    let samples = |bytes: &[u8]| decode(&shape, &[(bytes.to_vec(), 28)], true, 0).1;
    for before in 0..8 {
        let start = &[0x21, 0x43, 0x65, 0x17, 0x39, 0x5B, 0x7D][..before];
        let with = |more: &[u8]| samples(&[start, more].concat());
        let ended = with(&[0xFF]);
        assert!(with(&[0xFF, 0x8F, 0x12, 0x34]) != ended, "after {before} bytes");
        for marker in [0x90, 0x91, 0xD9, 0xFF] {
            assert!(with(&[0xFF, marker, 0x12, 0x34]) == ended, "after {before} bytes: {marker:x}");
        }
    }
}

/// The planes that come long after the bytes of a block are over are decoded like the others as long as something pays for them. Then the
/// block ends.
#[test]
fn late_planes_mean_what_the_standard_says_when_they_are_paid_for() {
    let dice = &mut Dice::new(3);
    let mut ended = 0;
    for _ in 0..150 {
        let mut trial = Trial::new(38, dice);
        for (bytes, _) in &mut trial.segments {
            let kept = dice.below(4);
            bytes.truncate(if dice.one_in(3) { bytes.len() } else { kept });
        }
        let segments: Vec<(&[u8], u32)> = trial.segments.iter().map(|(bytes, passes)| (&bytes[..], *passes)).collect();
        let (samples, is_sound) = block::read(trial.plain, trial.shape.planes, &segments);
        let right: Vec<i64> = samples.iter().map(|sample| value(&trial.shape, sample, true)).collect();
        let found = decode(&trial.shape, &trial.segments, true, u64::MAX);
        assert!(found == (is_sound, right), "{:?}, sound: {is_sound}", trial.shape);
        ended += u32::from(is_sound && !decode(&trial.shape, &trial.segments, true, 0).0);
    }
    assert!(ended > 10, "{ended}");
}

/// A decision takes as many bits of its segment as it shifts the interval, until that is above half again. What a context can be ahead of
/// 17 bits in three decisions is the longest way through its states: that there is a longest one means that none goes round and gains.
#[test]
fn no_pass_can_read_more_than_the_most_that_there_is_for_it() {
    // (in thirds of a bit)
    let mut ahead = [0i64; STATES.len()];
    for round in 0.. {
        assert!(round < 1000, "some context takes more for ever: {ahead:?}");
        let shifts = |interval: u16| i64::from(interval.leading_zeros());
        let next = STATES.map(|state| {
            // (the two symbols change places where the interval of the likely one would be the smaller one: it is above a quarter then)
            let smallest = state.qe.min(0x8000 - state.qe);
            [(state.next_likely, 1), (state.next_unlikely, shifts(smallest))]
                .map(|(state, bits)| 3 * bits - 17 + ahead[usize::from(state)])
                .into_iter()
                .fold(0, i64::max)
        });
        if next == ahead {
            break;
        }
        ahead = next;
    }
    // the 19 contexts, the four decisions of the symbols, and what the decoder reads before the first one and beyond the last one
    let rest = 19 * ahead.into_iter().max().unwrap_or(0) as usize / 3 + 4 * 2 + 8 * 8;
    for samples in [1usize, 3, 4, 16, 1000, 4096] {
        for passes in 1..=871 {
            // the first pass of a plane is every third one, from the second on
            let plane = |pass: usize| pass.div_ceil(3);
            let planes = (0..3).map(|first| plane(first + passes - 1) - plane(first) + 1).max().unwrap_or(0);
            let decisions = (6 * samples).div_ceil(4) * planes + samples;
            let bytes = ((17 * decisions).div_ceil(3) + rest) * 2 / 15 + 1;
            let most = most_bytes(samples, passes as u32);
            assert!(bytes <= most, "{samples} samples, {passes} passes: {bytes} bytes, {most} at most");
        }
    }
}

#[test]
fn bytes_that_no_pass_can_read_cost_nothing() {
    let dice = &mut Dice::new(4);
    for number in 0..40 {
        let mut trial = Trial::new(14, dice);
        for (bytes, _) in &mut trial.segments {
            // noise; or a carry in every second byte
            let noise = (0..25_000).flat_map(|_| dice.bits().to_le_bytes());
            *bytes = if number % 2 == 0 {
                noise.collect()
            } else {
                [0xFF, 0x80].repeat(100_000)
            };
        }
        let shape = &trial.shape;
        let segments: Vec<(&[u8], u32)> = trial.segments.iter().map(|(bytes, passes)| (&bytes[..], *passes)).collect();
        let (samples, is_sound) = block::read(trial.plain, shape.planes, &segments);
        let right: Vec<i64> = samples.iter().map(|sample| value(shape, sample, true)).collect();
        let found = decode(shape, &trial.segments, true, u64::MAX);
        assert!(found == (is_sound, right), "{shape:?}, sound: {is_sound}");
        // whether they are in one piece or not
        for (bytes, passes) in &trial.segments {
            for middle in [0, 1000] {
                let pieces = [(0..middle, 0), (middle..bytes.len(), *passes)];
                let pieces = pieces.iter().filter(|(place, _)| !place.is_empty()).cloned();
                let (_, taken) = cost(|| {
                    let mut decoder = BlockDecoder::default();
                    decoder.decode(shape, bytes, pieces);
                    decoder
                });
                let most: usize = BlockDecoder::memory(shape, *passes, bytes.len(), middle > 0).iter().sum();
                assert!(taken.bytes <= most as isize, "{} bytes for {most}: {shape:?}", taken.bytes);
            }
        }
    }
}

/// And no more memory than was said before for the planes that it has, however many passes it announces, in one piece or in many. (A region
/// of interest may be 255 planes above the others: its samples then take more than its bytes.) Nor does a decoder that has them all, one
/// after the other, hold more than what each of its lists may take for one of them.
#[test]
fn a_decoder_holds_no_more_than_it_said() {
    let dice = &mut Dice::new(5);
    let noise: Vec<u8> = (0..1 << 17).flat_map(|_| dice.bits().to_le_bytes()).collect();
    // (in the first one the last plane makes a list twice as long, and in the third one the last piece)
    let blocks = [
        ((64, 64), 156, 128, 466, 1, 100),
        ((64, 64), 10, 0, 3, 1, 1 << 20),
        ((64, 64), 10, 0, 28, 33, 1 << 20),
        ((64, 64), 1, 0, 150, 1, 1 << 20),
        ((64, 64), 280, 255, 1000, 1, 1 << 20),
        ((1024, 4), 280, 255, 838, 1, 1 << 20),
        ((1, 1024), 280, 255, 838, 40, 1 << 20),
    ];
    let (mut of_all, mut held) = (BlockDecoder::default(), 0);
    let mut most = [0; 3];
    for ((width, height), planes, region_shift, passes, count, length) in blocks {
        let shape = BlockShape {
            width,
            height,
            band: 0,
            style: BlockStyle::from_bits(0).expect("a style of Part 1"),
            planes,
            region_shift,
            band_planes: planes - region_shift,
        };
        let piece = length / count;
        let decode = |mut decoder: BlockDecoder| {
            // (all the bits that it may want, whatever its bytes are)
            decoder.late = Purse::with(u64::MAX);
            let pieces = (0..count).map(|number| (number * piece..(number + 1) * piece, if number == 0 { passes } else { 0 }));
            cost(|| {
                decoder.decode(&shape, &noise, pieces);
                decoder
            })
        };
        let said = BlockDecoder::memory(&shape, passes, piece * count, count > 1);
        let (_, taken) = decode(BlockDecoder::default());
        println!(
            "{width} x {height}, {planes} planes, {passes} passes, {length} bytes in {count} pieces: {} taken, {said:?} said",
            taken.bytes
        );
        assert!(
            taken.bytes <= said.iter().sum::<usize>() as isize,
            "{} bytes for {said:?}",
            taken.bytes
        );
        most.iter_mut().zip(said).for_each(|(most, said)| *most = said.max(*most));
        let after;
        (of_all, after) = decode(of_all);
        assert!(
            held + after.bytes <= most.iter().sum::<usize>() as isize,
            "{held} bytes, then {}, for {most:?}",
            after.bytes
        );
        held += after.kept;
    }
}

/// It has seen that a segment ends wrong once its passes go on long after its bytes: what these find then is noise, in every sample.
#[test]
fn a_judge_leaves_a_block_whose_bytes_are_over() {
    for (width, height) in [(64, 64), (4, 64)] {
        let shape = BlockShape {
            width,
            height,
            band: 0,
            style: BlockStyle::from_bits(0).expect("a style of Part 1"),
            planes: 14,
            region_shift: 0,
            band_planes: 14,
        };
        let passes = |mut decoder: BlockDecoder| {
            assert!(
                decoder.decode(&shape, &[0x5A, 0x12], std::iter::once((0..2, 40))),
                "{width} x {height}"
            );
            (decoder.passes, decoder.ends)
        };
        let (made, ends) = passes(BlockDecoder::judge());
        assert!(made < 10, "{width} x {height}: {made} passes");
        let expected = SegmentEnds {
            segments: 1,
            doubtful: 1,
            wrong: 1,
            proof: 0,
        };
        assert_eq!(ends, expected, "{width} x {height}");
        // (they mean something all the same, for a picture)
        assert_eq!(passes(BlockDecoder::default()), (40, SegmentEnds::default()));
    }
}

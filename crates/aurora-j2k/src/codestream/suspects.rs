//! Which bytes of a main header may be wrong, when the packets do not follow it: those that change how the packets are read, and in them
//! the bits that do. A guess about any other one would be a waste, for no packet could tell whether it is right.

use super::fields::Fields;
use super::markers::{COC, COD, MainHeaderEnd, POC, QCC, QCD, RGN, SIZ, segment, word};
use super::quantiser::Quantiser;
use super::settings::Settings;
use super::{SIZ_COUNT, WIDE_COMPONENTS, boxes};
use crate::picture::Full;
use std::ops::Range;

/// How many quantisers have their exponents put in line, and how many of the values that do it best are kept.
const QUANTISERS: usize = 8;
const IN_LINE: usize = 96;

/// A byte that may be wrong.
#[derive(Clone, Copy)]
pub struct Suspect {
    pub place: usize,
    /// Its bits that change how the packets are read, and those that are zeros in every header that makes sense.
    free: u8,
    zero: u8,
}

impl Suspect {
    /// Whether `value` may be the right one where there is `read`.
    pub fn may_be(&self, value: u8, read: u8) -> bool {
        value & self.zero == 0 && (value ^ read) & !(self.free | self.zero) == 0
    }
}

/// Those of a main header.
pub struct Suspects {
    /// Where the codestream is in the file: none of them can move it.
    pub codestream: Range<usize>,
    /// In the segments that the packets depend on.
    pub settings: Vec<Suspect>,
    /// The second bytes of the markers: the first ones are always 0xFF.
    pub markers: Vec<usize>,
    /// Places of bytes that hold the exponent of a quantiser step, each with the value that puts it in line with the others: the best ones
    /// first. The packets would take many a wrong one as well, for they only tell when an exponent is too small.
    pub in_line: Vec<(usize, u8)>,
    /// Bytes of the header.
    pub length: usize,
}

impl Suspects {
    /// `None` when there is no main header, or when a length in it is wrong: then that is the damaged byte, and it was put right already.
    /// Also when all this would take more than `memory` bytes.
    pub fn find(file: &[u8], memory: usize) -> Option<Suspects> {
        let start = boxes::codestream(file).ok()?.0;
        let bytes = &file[start.clone()];
        let has_wide_numbers = usize::from(word(bytes, SIZ_COUNT)?) >= WIDE_COMPONENTS;
        let (mut settings, mut markers) = (vec![], vec![]);
        let (mut in_line, mut quantisers) = (vec![], 0);
        // after SOC
        let (mut at, mut end) = (2, MainHeaderEnd::default());
        while !end.is_at(bytes, at) {
            let segment = segment(bytes, at).filter(|segment| segment.has_right_length && segment.next > at + 2)?;
            // (the first one is SIZ, or this would be no file)
            if at > 2 {
                markers.push(start.start + at + 1);
            }
            let is_suspect = segment.marker == SIZ || Settings::have(segment.marker);
            let length = if is_suspect { segment.body.len() } else { 0 };
            // (a list that grows is there twice for a moment, and may have twice the room that it needs; that of the guesses is short)
            let most = 3 * (size_of_val(&settings[..]) + length * size_of::<Suspect>() + size_of_val(&markers[..]));
            memory.checked_sub(most).ok_or_else(Full::now).ok()?;
            if is_suspect {
                let bits = (0..length).map(|index| telling_bits(segment.marker, index, length, has_wide_numbers));
                let suspects = bits.enumerate().map(|(index, (free, zero))| Suspect {
                    place: start.start + at + 4 + index,
                    free,
                    zero,
                });
                settings.extend(suspects.filter(|suspect| suspect.free | suspect.zero != 0));
            }
            if matches!(segment.marker, QCD | QCC) && quantisers < QUANTISERS {
                quantisers += 1;
                // behind the number of the component, then the kind of the quantiser
                let number = if segment.marker == QCD { 0 } else { number_size(has_wide_numbers) };
                if let Ok((quantiser, _)) = Quantiser::read(&mut Fields(segment.body.get(number..)?)) {
                    in_line.extend(quantiser.better_exponents().map(|(change, byte, exponent)| {
                        let index = number + 1 + byte;
                        (change, start.start + at + 4 + index, exponent << 3 | segment.body[index] & 7)
                    }));
                    in_line.sort_unstable();
                    in_line.truncate(IN_LINE);
                }
            }
            at = segment.next;
        }
        Some(Suspects {
            codestream: start,
            settings,
            markers,
            in_line: in_line.into_iter().map(|(_, place, value)| (place, value)).collect(),
            length: at,
        })
    }

    /// Bytes that they hold on to.
    pub fn held(&self) -> usize {
        let guesses = self.in_line.capacity() * size_of::<(usize, u8)>();
        self.settings.capacity() * size_of::<Suspect>() + self.markers.capacity() * size_of::<usize>() + guesses
    }
}

/// Bytes of the number of a component.
fn number_size(is_wide: bool) -> usize {
    1 + usize::from(is_wide)
}

/// The bits of byte `index` of a segment, its length left out: those that change how the packets are read, and those that are always zeros.
fn telling_bits(marker: u16, index: usize, length: usize, has_wide_numbers: bool) -> (u8, u8) {
    const ALL: (u8, u8) = (0xFF, 0);
    const NOTHING: (u8, u8) = (0, 0);
    let number = number_size(has_wide_numbers);
    match marker {
        SIZ => match index {
            // the profile
            0 | 1 => NOTHING,
            // the depth of a component
            36.. if index.is_multiple_of(3) => (0, 0x40),
            _ => ALL,
        },
        COD => match index {
            // precincts, SOP, EPH; the order; the layers; the transform of the colours
            0 => (0x07, 0),
            1 => (0x07, 0xF8),
            2 | 3 => ALL,
            4 => (0, 0xFE),
            _ => coding_bits(index - 5),
        },
        COC if index == number => (1, 0),
        COC if index > number => coding_bits(index - number - 1),
        QCD => quantiser_bits(index, length),
        QCC if index >= number => quantiser_bits(index - number, length - number),
        // the kind of a region of interest
        RGN if index == number => (0, 0xFF),
        COC | QCC | RGN | POC => ALL,
        _ => NOTHING,
    }
}

/// How the blocks are: levels, two sides, style, wavelet, then the precincts.
fn coding_bits(index: usize) -> (u8, u8) {
    match index {
        0 | 3 => (0x3F, 0xC0),
        1 | 2 => (0x0F, 0),
        4 => (0, 0xFE),
        _ => (0xFF, 0),
    }
}

/// How many guard bits, then a step for each band, of which the packets see the exponent alone.
fn quantiser_bits(index: usize, length: usize) -> (u8, u8) {
    // steps of one byte, or of two with the exponent in the first one: there are one and three more a level, and the first byte of all
    let has_exponent = !length.is_multiple_of(3) || index % 2 == 1;
    match index {
        0 => (0xFF, 0),
        _ if has_exponent => (0xF8, 0),
        _ => (0, 0),
    }
}

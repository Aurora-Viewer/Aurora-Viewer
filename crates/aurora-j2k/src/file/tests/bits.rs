//! The bits of the packet headers, taken by the dozen, against a reader that takes them one by one.

use super::super::packet_bits::{Arrival, PacketBits};
use super::writer::Bits;
use crate::witness::blocks::Dice;

/// Where a header is, bit by bit: after a byte FF, the first bit of the next one does not count (B.10.1).
struct OneByOne<'a> {
    data: &'a [u8],
    start: usize,
    next: usize,
    /// Bits that are left in the byte before `next`.
    left: u32,
    is_over: bool,
}

impl OneByOne<'_> {
    fn bit(&mut self) -> bool {
        if self.left == 0 {
            let Some(_) = self.data.get(self.next) else {
                self.is_over = true;
                return false;
            };
            self.left = if self.next > self.start && self.data[self.next - 1] == 0xFF {
                7
            } else {
                8
            };
            self.next += 1;
        }
        self.left -= 1;
        self.data[self.next - 1] >> self.left & 1 == 1
    }

    fn number(&mut self, bits: u32) -> u32 {
        (0..bits).fold(0, |number, _| number << 1 | u32::from(self.bit()))
    }

    fn zeros(&mut self, most: u32) -> (u32, bool) {
        let zeros = (0..most).take_while(|_| !self.bit()).count() as u32;
        (zeros, zeros < most)
    }

    /// Table B.4.
    fn passes(&mut self) -> u32 {
        match (0..4).take_while(|_| self.bit()).count() {
            0 => 1,
            1 => 2,
            2 => 3 + self.number(1),
            3 => 5,
            _ => match self.number(5) {
                31 => 37 + self.number(7),
                more => 6 + more,
            },
        }
    }

    fn arrival(&mut self, length_bits: u32) -> Option<Arrival> {
        let passes = self.passes();
        let mut more_bits = 0;
        while self.bit() {
            more_bits += 1;
        }
        let width = length_bits + more_bits + passes.ilog2();
        (width < 32).then(|| Arrival {
            passes,
            more_bits,
            length: self.number(width),
        })
    }

    fn end(&self) -> usize {
        self.next + usize::from(self.data[self.next - 1] == 0xFF)
    }
}

#[test]
fn bits_by_the_dozen_are_those_one_by_one() {
    let mut dice = Dice::new(9);
    let (mut refused, mut ends) = (0, 0);
    for _ in 0..20_000 {
        // long rows of ones, long rows of zeros, and bytes FF one after the other or not
        let ones = 1 + dice.below(6);
        let data: Vec<u8> = (0..1 + dice.below(40))
            .map(|_| match dice.below(8) {
                n if n < ones => 0xFF,
                n if n == ones => 0x7F,
                n if n == ones + 1 => 0,
                _ => dice.bits() as u8,
            })
            .collect();
        let start = dice.below(data.len());
        let mut bits = PacketBits::new(&data, start);
        let mut right = OneByOne {
            data: &data,
            start,
            next: start,
            left: 0,
            is_over: false,
        };
        assert_eq!(bits.bit(), right.bit());
        while !right.is_over {
            assert_eq!(bits.end(), right.end(), "{data:X?} from {start}");
            ends += 1;
            match dice.below(4) {
                0 => {
                    let count = dice.below(32) as u32;
                    assert_eq!(bits.take(count), right.number(count), "{data:X?} from {start}");
                }
                1 => {
                    let most = dice.below(49) as u32;
                    assert_eq!(bits.zeros(most), right.zeros(most), "{data:X?} from {start}");
                }
                _ => {
                    bits.need(32);
                    let most = if dice.one_in(3) { 29 } else { 9 };
                    let length_bits = 3 + dice.below(most) as u32;
                    let arrival = right.arrival(length_bits);
                    assert_eq!(bits.arrival(length_bits), arrival, "{data:X?} from {start}");
                    if arrival.is_none() {
                        refused += 1;
                        break;
                    }
                }
            }
            assert_eq!(bits.are_over(), right.is_over, "{data:X?} from {start}");
        }
    }
    assert!(refused > 1000 && ends > 10_000, "{refused} refused, {ends} ends");
}

/// Past the end of a file that is cut the bits are zeros: of what a number could have been, the smallest. Else the file would look damaged.
#[test]
fn a_number_of_passes_that_is_cut_is_never_more_than_it_was() {
    for (passes, before) in (1..=164).flat_map(|passes| (0..16).map(move |before| (passes, before))) {
        let mut bits = Bits::default();
        bits.number(0, before);
        bits.passes(passes);
        let (bytes, said) = bits.end();
        for length in 0..=said {
            let mut bits = PacketBits::new(&bytes[..length], 0);
            bits.take(before as u32);
            let read = bits.passes() as usize;
            let is_right = if length == said {
                read == passes
            } else {
                (1..=passes).contains(&read)
            };
            assert!(is_right, "{passes} passes after {before} bits, {length} bytes of {said}: {read}");
        }
    }
}

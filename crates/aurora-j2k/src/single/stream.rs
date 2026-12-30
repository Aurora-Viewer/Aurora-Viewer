//! The segment of a block as one plain binary number, for the arithmetic decoder to take as many bits as it likes at a time.
//!
//! Two things stand in the way in the segment itself. Bytes FF: the encoder leaves the first bit of the byte that follows free, for a carry
//! that comes late. And that carry, where there is one: the bit weighs as much as the last one of the FF, and the decoder of the standard
//! adds it when it reads that byte, not before. An encoder makes sure that this changes nothing, but a damaged segment shows the
//! difference. So the carries are not added here: the free bits are taken out, and the places of the carries kept, for the decoder to take
//! each into account at the very moment when the one of the standard does.

/// The most that a decoder reads past the last byte of the number, zeros: a window of 8 bytes from anywhere up to there.
const TAIL: usize = 24;
/// The place of a carry that never comes, behind the last one.
pub const NEVER: u64 = u64::MAX;

/// The number. Its memory goes from block to block.
#[derive(Default)]
pub struct Stream {
    /// The bits, complemented (`coder` says why), the first one at the top of the first byte; [`TAIL`] zeros behind them, which is ones for
    /// the decoder of the standard past the end of a segment.
    pub bits: Vec<u8>,
    /// How many bits come before each late carry, in their order; then [`NEVER`]. A carry weighs as much as the last of those bits.
    pub late: Vec<u64>,
}

impl Stream {
    /// How many bits may be asked for, zeros at the end included, with 8 bytes left to read from there.
    pub fn len(&self) -> u64 {
        (self.bits.len() as u64 - 8) * 8
    }

    /// Reads a segment, up to its end or to a marker: an FF, then a byte above 8F.
    pub fn read(&mut self, segment: &[u8]) {
        let Stream { bits, late } = self;
        bits.clear();
        late.clear();
        bits.reserve(segment.len() + 8 + TAIL);
        // `count` bits, fewer than 8 between two bytes, are in the low end of `pending`, not complemented yet
        let (mut pending, mut count) = (0u64, 0u32);
        let (mut last, mut i) = (0u8, 0);
        while i < segment.len() {
            // 8 bytes at a time while none of them, nor the one before, is an FF: most of a segment
            if last != 0xFF
                && let Some((eight, _)) = segment[i..].split_first_chunk::<8>()
            {
                let v = u64::from_be_bytes(*eight);
                // (the top bit of every byte that is FF: 7F + 1 is the only sum that reaches it, and none goes past its byte)
                let any = v & (v & 0x7F7F_7F7F_7F7F_7F7F).wrapping_add(0x0101_0101_0101_0101) & 0x8080_8080_8080_8080;
                if any == 0 {
                    let word = if count == 0 { v } else { pending << (64 - count) | v >> count };
                    bits.extend_from_slice(&(!word).to_be_bytes());
                    pending = v & ((1 << count) - 1);
                    last = eight[7];
                    i += 8;
                    continue;
                }
            }
            let byte = segment[i];
            i += 1;
            if last == 0xFF {
                if byte > 0x8F {
                    break;
                }
                if byte & 0x80 != 0 {
                    late.push(bits.len() as u64 * 8 + u64::from(count));
                }
                pending = pending << 7 | u64::from(byte & 0x7F);
                count += 7;
            } else {
                pending = pending << 8 | u64::from(byte);
                count += 8;
            }
            if count >= 8 {
                count -= 8;
                bits.push(!((pending >> count) as u8));
                pending &= (1 << count) - 1;
            }
            last = byte;
        }
        if count > 0 {
            // ones behind the last bits
            let ones = (1 << (8 - count)) - 1;
            bits.push(!((pending << (8 - count) | ones) as u8));
        }
        bits.extend_from_slice(&[0; TAIL]);
        late.push(NEVER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::witness::blocks::Dice;

    /// The same, bit after bit.
    fn slowly(segment: &[u8]) -> (Vec<bool>, Vec<u64>) {
        let (mut bits, mut late) = (Vec::new(), Vec::new());
        let mut last = 0;
        for &byte in segment {
            if last == 0xFF && byte > 0x8F {
                break;
            }
            if last == 0xFF && byte >= 0x80 {
                late.push(bits.len() as u64);
            }
            bits.extend((0..if last == 0xFF { 7 } else { 8 }).rev().map(|k| byte >> k & 1 == 0));
            last = byte;
        }
        late.push(NEVER);
        (bits, late)
    }

    #[test]
    fn a_segment_read_by_eight_bytes_is_the_one_read_bit_by_bit() {
        let mut dice = Dice::new(3);
        let mut stream = Stream::default();
        for _ in 0..2000 {
            let length = dice.below(80);
            let rare = dice.of(&[2, 10, 1000]);
            let segment: Vec<u8> = (0..length)
                .map(|_| match dice.below(rare) {
                    0 => 0xFF,
                    1 => 0x80 | dice.below(17) as u8,
                    _ => dice.bits() as u8,
                })
                .collect();
            stream.read(&segment);
            let (bits, late) = slowly(&segment);
            assert_eq!(stream.late, late, "{segment:02X?}");
            assert!(stream.len() >= bits.len() as u64 && stream.bits.len() as u64 * 8 == stream.len() + 64);
            for i in 0..stream.bits.len() * 8 {
                let bit = stream.bits[i / 8] >> (7 - i % 8) & 1 == 1;
                assert_eq!(bit, bits.get(i).is_some_and(|bit| *bit), "bit {i} of {segment:02X?}");
            }
        }
    }
}

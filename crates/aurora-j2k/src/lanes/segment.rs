//! The segment of a block as one plain binary number, as `single::stream` makes it, thirty-two bytes at a time.
//!
//! What it takes out are the bits that the encoder has left free, one after each byte FF: in a segment as they are, one byte in 250.
//! Between two of them the number is the segment itself, a few bits further: a shift of whole registers.

use super::registers::{Kind, Register};
use crate::single::stream::{NEVER, Stream};

/// Bytes of a register; of a word, which looks at the one before it.
const WIDE: usize = 32;
const WORD: usize = 8;
/// Zeros behind the number, as many as `Stream::read` puts there.
pub const TAIL: usize = 24;
/// The segment is first copied into the memory of its number, that many bytes further. The number never gets longer than what has been
/// read, so that a register that is written ends before the next word to read: `AHEAD >= WIDE + WORD`.
const AHEAD: usize = 64;

/// Makes `stream` what [`Stream::read`] would have made of it.
///
/// # Safety
/// This processor is a `K`.
pub unsafe fn read<K: Kind>(stream: &mut Stream, segment: &[u8]) {
    // SAFETY: asked of the caller.
    unsafe {
        K::with(
            #[inline(always)]
            move || read_by::<K::Stripe>(stream, segment),
        )
    }
}

/// # Safety
/// The processor has the instructions of these registers.
#[inline(always)]
unsafe fn read_by<R: Register>(stream: &mut Stream, segment: &[u8]) {
    const { assert!(R::BYTES == WIDE) }
    /// The bytes of each pair of words the other way round; and the first bit of a register.
    static TURNED: [u8; 16] = [7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8];
    static FIRST: [u8; WIDE] = {
        let mut bytes = [0; WIDE];
        bytes[7] = 0x80;
        bytes
    };
    let Stream { bits, late } = stream;
    late.clear();
    bits.clear();
    bits.reserve(AHEAD + segment.len() + WIDE);
    let to = bits.as_mut_ptr();
    // SAFETY: asked of the caller; 32 bytes.
    let (turned, ones, first) = unsafe { (R::sides(&TURNED), R::all_8(0xFF), R::read(FIRST.as_ptr())) };
    // SAFETY: there is room for a word, the segment and a register from `AHEAD - WORD` on, and `TAIL < AHEAD`. All of them are written
    // first. In the loop, `taken` is below the length of the segment, and `count / 8` is `taken` at most: what is read lies between the
    // word before the segment and the register behind it, and what is written, before what is read next.
    unsafe {
        let from = to.add(AHEAD);
        from.sub(WORD).write_bytes(0, WORD);
        from.copy_from_nonoverlapping(segment.as_ptr(), segment.len());
        from.add(segment.len()).write_bytes(0xFF, WIDE);
        // Bytes read, bits written. The bit that a byte leaves free after an FF gets the last bit of the FF once more, a one, in its place
        let (mut taken, mut count) = (0, 0);
        let mut within = 0;
        let mut free = R::zero();
        while taken < segment.len() {
            let bytes = R::read(from.add(taken));
            let here = bytes.look_up(turned) | free;
            let words_before = R::read(from.add(taken).sub(WORD)).look_up(turned);
            let all = here.down_64_by(within) | words_before.up_64_by(64 - within);
            (all.look_up(turned) ^ ones).write(to.add(count / 8));
            let marks = bytes.is_8(ones).tops_8();
            free = R::zero();
            if marks == 0 {
                taken += WIDE;
                count += 8 * WIDE;
                continue;
            }
            // up to the first FF, which may be the one behind the segment
            let more = marks.trailing_zeros() as usize + 1;
            taken += more;
            count += 8 * more;
            if taken >= segment.len() {
                break;
            }
            let byte = from.add(taken).read();
            if byte >= 0x80 {
                if byte > 0x8F {
                    // (a marker: the segment ends there)
                    break;
                }
                late.push(count as u64);
            }
            count -= 1;
            free = first;
            within = count as u32 % 8;
        }
        let beyond = taken.saturating_sub(segment.len());
        (taken, count) = (taken - beyond, count - 8 * beyond);
        let mut length = count / 8;
        if count % 8 > 0 {
            // ones behind the last bits, which are at the bottom of the last byte
            let last = u32::from(from.add(taken).sub(1).read()) << (8 - count % 8) | 0xFF >> (count % 8);
            to.add(length).write(!last as u8);
            length += 1;
        }
        to.add(length).write_bytes(0, TAIL);
        bits.set_len(length + TAIL);
    }
    late.push(NEVER);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::tests::for_every_kind;
    use crate::witness::blocks::Dice;

    fn try_segments<K: Kind>(name: &str) {
        let mut dice = Dice::new(4);
        let (mut fast, mut slow) = (Stream::default(), Stream::default());
        for i in 0..4000 {
            let length = if i < 200 { i } else { dice.below(300) };
            let rare = dice.of(&[2, 10, 60, 1000]);
            let segment: Vec<u8> = (0..length)
                .map(|_| match dice.below(rare) {
                    0 => 0xFF,
                    1 => 0x80 | dice.below(17) as u8,
                    _ => dice.bits() as u8,
                })
                .collect();
            // SAFETY: this processor is one.
            unsafe { read::<K>(&mut fast, &segment) };
            slow.read(&segment);
            assert_eq!(fast.bits, slow.bits, "{name}: {segment:02X?}");
            assert_eq!(fast.late, slow.late, "{name}: {segment:02X?}");
        }
    }

    #[test]
    fn a_segment_read_by_registers_is_the_one_read_by_eight_bytes() {
        for_every_kind!(try_segments);
    }
}

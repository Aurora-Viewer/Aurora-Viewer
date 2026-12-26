//! What the ways whose windows are words, 18 bits in each, have in common.

use crate::lanes::look::Look;
use crate::lanes::registers::{ForWords, Kind, Register, inlined};
use crate::lanes::tables::{AROUND, CROSS};

/// A register full of each of the halves and of the words that they ask for, like those of [`Look::byte`].
#[repr(C)]
pub struct Numbers<R> {
    halves: [R; HALVES.len()],
    words: [R; WORDS.len()],
}
const HALVES: [u16; 3] = [0x0102, AROUND as u16, CROSS as u16];
const WORDS: [u32; 4] = [AROUND, CROSS, 0x3FFFF, 1 << 16];

impl<R: Register> Numbers<R> {
    /// # Safety
    /// The processor has the instructions of these registers.
    pub unsafe fn new() -> Self {
        // SAFETY: asked of the caller.
        unsafe {
            Numbers {
                halves: HALVES.map(|half| R::all_16(half)),
                words: WORDS.map(|word| R::all_32(word)),
            }
        }
    }

    #[inline(always)]
    pub fn half<const V: u16>(&self) -> R {
        const fn place(value: u16) -> usize {
            let mut i = 0;
            while HALVES[i] != value {
                i += 1;
            }
            i
        }
        self.halves[const { place(V) }]
    }
    #[inline(always)]
    pub fn word<const V: u32>(&self) -> R {
        const fn place(value: u32) -> usize {
            let mut i = 0;
            while WORDS[i] != value {
                i += 1;
            }
            i
        }
        self.words[const { place(V) }]
    }
}

/// [`super::Way::neighbours`], from windows that are words. In a significance pass, those that are `FROM_BIT_16` have their first fifteen bits
/// from there on, and anything below; the others are like those of a clean-up: all their 18 bits from bit 0 on, and anything above.
#[inline(always)]
pub fn neighbours<K: Kind<Lanes: ForWords>, const FROM_BIT_16: bool, const WORD: u32, const HALF: u16>(
    windows: &[K::Lanes; 4],
    look: &Look<K>,
) -> K::Lanes {
    const { assert!(WORD == HALF as u32) }
    // (the bits of the low byte, twice as heavy, fall between those of the high byte)
    let weights = look.numbers.half::<0x0102>();
    let two = inlined(
        #[inline(always)]
        |i: usize| {
            let halves = if FROM_BIT_16 {
                windows[i].down_32::<16>().pack_unsigned_32(windows[i + 1].down_32::<16>()) & look.numbers.half::<HALF>()
            } else {
                let kept = look.numbers.word::<WORD>();
                (windows[i] & kept).pack_unsigned_32(windows[i + 1] & kept)
            };
            halves.weigh(weights)
        },
    );
    two(0).pack_unsigned_16(two(2))
}
/// [`super::Way::occupied`], from such windows.
#[inline(always)]
pub fn occupied<K: Kind<Lanes: ForWords>>(windows: &[K::Lanes; 4], look: &Look<K>) -> K::Lanes {
    let all = look.numbers.word::<0x3FFFF>();
    let [a, b, c, d] = *windows;
    (a & all).pack_32(b & all).pack_unsigned_16((c & all).pack_32(d & all))
}

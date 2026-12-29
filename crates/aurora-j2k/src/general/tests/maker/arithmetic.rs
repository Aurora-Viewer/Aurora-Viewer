//! The arithmetic coder of annex C, with what the styles of blocks ask of it beyond [`crate::witness::arithmetic::Encoder`]: how many bytes
//! a decoder needs after each pass, contexts that start again without the coder, and an end that tells of damage.

use crate::states::STATES;

/// What is known of a context: its state, and its more likely symbol.
#[derive(Clone, Copy, Default)]
pub struct Context {
    state: u8,
    likely: u32,
}

/// Contexts of a block: 0 to 8 whether a sample becomes significant, 9 to 13 its sign, 14 to 16 the next bit of its magnitude, and two
/// more.
pub const RUN_LENGTH: usize = 17;
pub const UNIFORM: usize = 18;
pub type Contexts = [Context; 19];

/// Those that a block starts with, table D.7.
pub fn first_contexts() -> Contexts {
    let mut contexts = Contexts::default();
    contexts[0].state = 4;
    contexts[RUN_LENGTH].state = 3;
    contexts[UNIFORM].state = 46;
    contexts
}

/// The registers have the names of the standard.
pub struct Coder {
    a: u32,
    c: u32,
    ct: u32,
    /// What is written, behind a byte that stands for the one before the first.
    bytes: Vec<u8>,
}

impl Coder {
    pub fn new() -> Coder {
        Coder {
            a: 0x8000,
            c: 0,
            ct: 12,
            bytes: vec![0],
        }
    }

    pub fn decision(&mut self, context: &mut Context, symbol: u32) {
        let state = STATES[usize::from(context.state)];
        let qe = u32::from(state.qe);
        self.a -= qe;
        let is_likely = symbol == context.likely;
        if is_likely && self.a & 0x8000 != 0 {
            self.c += qe;
            return;
        }
        // the larger part of the interval is for the likely symbol, whichever that is
        if is_likely == (self.a < qe) {
            self.a = qe;
        } else {
            self.c += qe;
        }
        if is_likely {
            context.state = state.next_likely;
        } else {
            context.state = state.next_unlikely;
            context.likely ^= u32::from(state.switch);
        }
        while self.a & 0x8000 == 0 {
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.ct == 0 {
                self.byte_out();
            }
        }
    }

    fn byte_out(&mut self) {
        let last = self.bytes.last_mut().expect("a byte from the start");
        if *last != 0xFF && self.c >= 1 << 27 {
            // a carry
            *last += 1;
            self.c &= (1 << 27) - 1;
        }
        // the first bit after 0xFF is left free for a carry
        self.ct = if *last == 0xFF { 7 } else { 8 };
        let left = 27 - self.ct;
        self.bytes.push((self.c >> left) as u8);
        self.c &= (1 << left) - 1;
    }

    /// Bytes that surely say all that was coded so far, whatever comes after.
    pub fn bytes_needed(&self) -> usize {
        self.bytes.len() - 1 + 5
    }

    /// The segment. With a predictable end, a decoder can tell whether the bits that are left over are those of an encoder (D.4.2).
    pub fn end(mut self, is_predictable: bool) -> Vec<u8> {
        if is_predictable {
            let mut left = 12 - self.ct as i32;
            while left > 0 {
                self.c <<= self.ct;
                self.byte_out();
                left -= self.ct as i32;
            }
            if self.bytes.last() != Some(&0xFF) {
                self.c <<= self.ct;
                self.byte_out();
            }
        } else {
            let top = self.c + self.a;
            self.c |= 0xFFFF;
            if self.c >= top {
                self.c -= 0x8000;
            }
            for _ in 0..2 {
                self.c <<= self.ct;
                self.byte_out();
            }
        }
        if self.bytes.last() == Some(&0xFF) {
            self.bytes.pop();
        }
        self.bytes.remove(0);
        self.bytes
    }
}

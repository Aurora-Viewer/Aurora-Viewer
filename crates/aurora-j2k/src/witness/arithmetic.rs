//! The arithmetic coder of annex C, both ways, figure after figure and with the names that the standard gives. Its registers have 32 bits
//! and overflow as they do there: on a damaged segment, the samples depend on it.

/// A row of table C.2.
struct State {
    /// Size of the less likely part of the interval.
    qe: u32,
    /// The states after the more and the less likely symbol.
    nmps: u8,
    nlps: u8,
    /// Whether the less likely symbol becomes the more likely one.
    switch: bool,
}

const fn state(qe: u32, nmps: u8, nlps: u8, switch: u8) -> State {
    State {
        qe,
        nmps,
        nlps,
        switch: switch == 1,
    }
}

/// Table C.2.
#[rustfmt::skip]
static STATES: [State; 47] = [
    state(0x5601, 1, 1, 1),    state(0x3401, 2, 6, 0),    state(0x1801, 3, 9, 0),    state(0x0AC1, 4, 12, 0),
    state(0x0521, 5, 29, 0),   state(0x0221, 38, 33, 0),  state(0x5601, 7, 6, 1),    state(0x5401, 8, 14, 0),
    state(0x4801, 9, 14, 0),   state(0x3801, 10, 14, 0),  state(0x3001, 11, 17, 0),  state(0x2401, 12, 18, 0),
    state(0x1C01, 13, 20, 0),  state(0x1601, 29, 21, 0),  state(0x5601, 15, 14, 1),  state(0x5401, 16, 14, 0),
    state(0x5101, 17, 15, 0),  state(0x4801, 18, 16, 0),  state(0x3801, 19, 17, 0),  state(0x3401, 20, 18, 0),
    state(0x3001, 21, 19, 0),  state(0x2801, 22, 19, 0),  state(0x2401, 23, 20, 0),  state(0x2201, 24, 21, 0),
    state(0x1C01, 25, 22, 0),  state(0x1801, 26, 23, 0),  state(0x1601, 27, 24, 0),  state(0x1401, 28, 25, 0),
    state(0x1201, 29, 26, 0),  state(0x1101, 30, 27, 0),  state(0x0AC1, 31, 28, 0),  state(0x09C1, 32, 29, 0),
    state(0x08A1, 33, 30, 0),  state(0x0521, 34, 31, 0),  state(0x0441, 35, 32, 0),  state(0x02A1, 36, 33, 0),
    state(0x0221, 37, 34, 0),  state(0x0141, 38, 35, 0),  state(0x0111, 39, 36, 0),  state(0x0085, 40, 37, 0),
    state(0x0049, 41, 38, 0),  state(0x0025, 42, 39, 0),  state(0x0015, 43, 40, 0),  state(0x0009, 44, 41, 0),
    state(0x0005, 45, 42, 0),  state(0x0001, 45, 43, 0),  state(0x5601, 46, 46, 0),
];

/// Contexts of a block: 0 to 8 whether a sample becomes significant, 9 to 13 its sign, 14 to 16 the next bit of its magnitude,
/// [`RUN_LENGTH`] and [`UNIFORM`].
pub const CONTEXTS: usize = 19;
pub const RUN_LENGTH: usize = 17;
pub const UNIFORM: usize = 18;

/// What is known of a context: the number of its state, and its more likely symbol.
#[derive(Clone, Copy, Default)]
pub struct Context {
    pub index: u8,
    pub mps: u32,
}

impl Context {
    /// Table D.7: how a block begins.
    fn initial() -> [Context; CONTEXTS] {
        let mut contexts = [Context::default(); CONTEXTS];
        contexts[0].index = 4;
        contexts[RUN_LENGTH].index = 3;
        contexts[UNIFORM].index = 46;
        contexts
    }

    fn state(self) -> &'static State {
        &STATES[usize::from(self.index)]
    }

    /// The state after the more likely symbol, which is the answer.
    fn more_likely(&mut self) -> u32 {
        self.index = self.state().nmps;
        self.mps
    }

    /// The state after the less likely symbol, which is the answer.
    fn less_likely(&mut self) -> u32 {
        let (symbol, state) = (1 - self.mps, self.state());
        if state.switch {
            self.mps = symbol;
        }
        self.index = state.nlps;
        symbol
    }
}

/// The decoder, C.3.
pub struct Decoder<'a> {
    data: &'a [u8],
    /// BP, the place of the byte B.
    at: usize,
    pub a: u32,
    pub c: u32,
    ct: u32,
    pub contexts: [Context; CONTEXTS],
    /// How many bits of the segment, those that are left free after an FF not counted, have reached the high half of C.
    pub taken: u64,
    /// The code has left the interval: C is above A, which happens to no segment that an encoder made.
    pub outside: bool,
}

impl<'a> Decoder<'a> {
    /// INITDEC, figure C.20.
    pub fn new(data: &'a [u8]) -> Self {
        let mut decoder = Decoder {
            data,
            at: 0,
            a: 0x8000,
            c: 0,
            ct: 0,
            contexts: Context::initial(),
            taken: 15,
            outside: false,
        };
        decoder.c = decoder.byte(0) << 16;
        decoder.byte_in();
        decoder.c <<= 7;
        decoder.ct -= 7;
        decoder.outside = decoder.c >> 16 >= decoder.a;
        decoder
    }

    /// A byte of the segment. Past its end there are only FF, so that BYTEIN finds a marker there and gives ones (D.4.1).
    fn byte(&self, at: usize) -> u32 {
        self.data.get(at).map_or(0xFF, |byte| u32::from(*byte))
    }

    /// BYTEIN, figure C.19.
    fn byte_in(&mut self) {
        let next = self.byte(self.at + 1);
        if self.byte(self.at) != 0xFF {
            self.at += 1;
            self.c = self.c.wrapping_add(next << 8);
            self.ct = 8;
        } else if next > 0x8F {
            self.c = self.c.wrapping_add(0xFF00);
            self.ct = 8;
        } else {
            self.at += 1;
            self.c = self.c.wrapping_add(next << 9);
            self.ct = 7;
        }
    }

    /// DECODE, figure C.15.
    pub fn decision(&mut self, context: usize) -> u32 {
        let cx = &mut self.contexts[context];
        let qe = cx.state().qe;
        self.a -= qe;
        let symbol = if self.c >> 16 < qe {
            // LPS_EXCHANGE, figure C.17
            let symbol = if self.a < qe { cx.more_likely() } else { cx.less_likely() };
            self.a = qe;
            symbol
        } else {
            self.c -= qe << 16;
            if self.a & 0x8000 != 0 {
                return cx.mps;
            }
            // MPS_EXCHANGE, figure C.16
            if self.a < qe { cx.less_likely() } else { cx.more_likely() }
        };
        // RENORMD, figure C.18
        while self.a & 0x8000 == 0 {
            if self.ct == 0 {
                self.byte_in();
            }
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            self.taken += 1;
        }
        self.outside |= self.c >> 16 >= self.a;
        symbol
    }
}

/// The encoder, C.2.
pub struct Encoder {
    /// What is written, behind a zero: B is the last byte, and there must be one before the first (figure C.10).
    bytes: Vec<u8>,
    a: u32,
    c: u32,
    ct: u32,
    contexts: [Context; CONTEXTS],
}

impl Encoder {
    /// INITENC, figure C.10.
    pub fn start() -> Self {
        Encoder {
            bytes: vec![0],
            a: 0x8000,
            c: 0,
            ct: 12,
            contexts: Context::initial(),
        }
    }

    /// ENCODE, figures C.3 to C.7.
    pub fn decision(&mut self, context: usize, symbol: u32) {
        let cx = &mut self.contexts[context];
        let qe = cx.state().qe;
        self.a -= qe;
        if symbol == cx.mps {
            if self.a & 0x8000 != 0 {
                self.c += qe;
                return;
            }
            if self.a < qe {
                self.a = qe
            } else {
                self.c += qe
            }
            cx.more_likely();
        } else {
            if self.a < qe {
                self.c += qe
            } else {
                self.a = qe
            }
            cx.less_likely();
        }
        // RENORME, figure C.8
        while self.a & 0x8000 == 0 {
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.ct == 0 {
                self.byte_out();
            }
        }
    }

    /// BYTEOUT, figure C.9.
    fn byte_out(&mut self) {
        let last = self.bytes.last_mut().expect("the first byte is there from the start");
        if *last != 0xFF && self.c >= 0x800_0000 {
            // a carry
            *last += 1;
            if *last == 0xFF {
                self.c &= 0x7FF_FFFF;
            }
        }
        if *last == 0xFF {
            self.bytes.push((self.c >> 20) as u8);
            self.c &= 0xF_FFFF;
            self.ct = 7;
        } else {
            self.bytes.push((self.c >> 19) as u8);
            self.c &= 0x7_FFFF;
            self.ct = 8;
        }
    }

    /// FLUSH, figure C.11: the segment.
    pub fn flush(mut self) -> Vec<u8> {
        // SETBITS, figure C.12
        let top = self.c + self.a;
        self.c |= 0xFFFF;
        if self.c >= top {
            self.c -= 0x8000;
        }
        for _ in 0..2 {
            self.c <<= self.ct;
            self.byte_out();
        }
        if self.bytes.last() == Some(&0xFF) {
            self.bytes.pop();
        }
        self.bytes.remove(0);
        self.bytes
    }
}

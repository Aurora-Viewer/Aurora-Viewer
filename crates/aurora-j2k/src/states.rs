//! The states of the arithmetic coder of the blocks: the decoders and the encoder make their own tables from this one.

/// How a context of the coder estimates its next symbol, and where that symbol leads it: a row of table C.2 of the standard.
#[derive(Clone, Copy)]
pub struct State {
    /// How much of the interval the less likely symbol takes: Qe in the standard.
    pub qe: u16,
    /// The states after the more likely symbol and after the less likely one, by number.
    pub next_likely: u8,
    pub next_unlikely: u8,
    /// Whether a less likely symbol becomes the more likely one.
    pub switch: bool,
}

const fn state(qe: u16, next_likely: u8, next_unlikely: u8, switch: u8) -> State {
    State {
        qe,
        next_likely,
        next_unlikely,
        switch: switch == 1,
    }
}

/// Table C.2.
#[rustfmt::skip]
pub const STATES: [State; 47] = [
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

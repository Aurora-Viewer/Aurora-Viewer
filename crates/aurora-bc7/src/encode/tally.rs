//! How close each level is to a refusal.

/// Levels that are counted together at most.
pub(crate) const LEVELS: usize = 32;
/// The level of a block that does not count.
pub(super) const NONE: u8 = 255;

/// Of each level, the blocks that count for the verdict (`rule::Looked`).
pub(crate) struct Tally {
    /// Those that are off for good, and how many may be.
    pub(crate) off: [u32; LEVELS],
    pub(crate) may_be_off: [u32; LEVELS],
    /// Those that no kernel has seen yet; those that are off so far, and will be looked at again.
    asked: [u32; LEVELS],
    in_doubt: [u32; LEVELS],
    /// A level has more of them off than it may.
    pub(super) refused: bool,
}

impl Tally {
    pub(crate) fn new() -> Self {
        Tally {
            off: [0; LEVELS],
            may_be_off: [0; LEVELS],
            asked: [0; LEVELS],
            in_doubt: [0; LEVELS],
            refused: false,
        }
    }

    /// A block waits for its first kernel.
    pub(super) fn ask(&mut self, level: u8) {
        if level != NONE {
            self.asked[usize::from(level)] += 1;
        }
    }

    /// That kernel has seen it: it is good, or off so far.
    pub(super) fn answer(&mut self, level: u8, off: bool) {
        if level != NONE {
            self.asked[usize::from(level)] -= 1;
            self.in_doubt[usize::from(level)] += u32::from(off);
        }
    }

    /// A block that did not have to wait is off so far.
    pub(super) fn doubt(&mut self, level: u8) {
        if level != NONE {
            self.in_doubt[usize::from(level)] += 1;
        }
    }

    /// A block that was off so far is good, or off for good.
    pub(super) fn settle(&mut self, level: u8, off: bool) {
        if level != NONE {
            let level = usize::from(level);
            self.in_doubt[level] -= 1;
            self.off[level] += u32::from(off);
            self.refused |= self.off[level] > self.may_be_off[level];
        }
    }

    /// Whether the level would be refused if none of its blocks in doubt were saved.
    pub(super) fn at_risk(&self, level: u8) -> bool {
        let level = usize::from(level);
        self.off[level] + self.in_doubt[level] > self.may_be_off[level]
    }

    /// The same if those that no kernel has seen were off as well.
    pub(super) fn may_be_at_risk(&self, level: u8) -> bool {
        let level = usize::from(level);
        self.off[level] + self.in_doubt[level] + self.asked[level] > self.may_be_off[level]
    }
}

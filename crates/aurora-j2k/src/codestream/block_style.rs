//! The styles of a code-block: what may set it apart from the common one, a single arithmetic-coded segment of all its passes.
//!
//! Passes are numbered from 0, the clean-up of the highest plane. The planes below have three each: significance, refinement, clean-up; so
//! a clean-up is a multiple of three.

/// The first pass that may be raw bits: the significance pass of the fifth plane.
const FIRST_RAW: u32 = 10;

/// The style bits of a COD or a COC segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockStyle(u8);

impl BlockStyle {
    /// `None` when they have a bit that Part 1 does not: another block coder.
    pub fn from_bits(bits: u8) -> Option<BlockStyle> {
        (bits & 0xC0 == 0).then_some(BlockStyle(bits))
    }

    /// From the fifth plane on, the significance and refinement passes are raw bits, without the arithmetic coder.
    pub fn bypasses(self) -> bool {
        self.0 & 1 != 0
    }

    /// Each pass starts with fresh contexts.
    pub fn resets(self) -> bool {
        self.0 & 2 != 0
    }

    /// Each pass is a codeword segment of its own.
    pub fn terminates(self) -> bool {
        self.0 & 4 != 0
    }

    /// Nothing looks at the stripe below.
    pub fn is_causal(self) -> bool {
        self.0 & 8 != 0
    }

    // Bit 4 tells how the encoder ended its segments: nothing to a decoder.

    /// Each clean-up ends with four known decisions, a check for the decoder.
    pub fn has_symbols(self) -> bool {
        self.0 & 32 != 0
    }

    pub fn is_raw(self, pass: u32) -> bool {
        self.bypasses() && pass >= FIRST_RAW && !pass.is_multiple_of(3)
    }

    /// Whether that pass starts a codeword segment.
    pub fn starts_segment(self, pass: u32) -> bool {
        pass == 0 || self.passes_left(pass - 1) == 1
    }

    /// Passes that the codeword segment of pass `pass` may still take, this one included.
    pub fn passes_left(self, pass: u32) -> u32 {
        if self.terminates() {
            1
        } else if !self.bypasses() {
            u32::MAX
        } else if pass < FIRST_RAW {
            FIRST_RAW - pass
        } else {
            // the two raw passes of a plane together, then its clean-up
            [2, 1, 1][(pass - FIRST_RAW) as usize % 3]
        }
    }

    /// Whether a block of `passes` passes and `height` rows is the same, byte for byte, as one of the common style. In a file of any other
    /// style, that is most blocks of a texture seen from far: one pass has nothing after it, ten are arithmetic-coded in one go whatever
    /// the style, and one stripe has none below.
    pub fn is_common(self, passes: u32, height: u32) -> bool {
        !self.has_symbols()
            && (passes == 1 || !(self.resets() || self.terminates()))
            && (passes <= FIRST_RAW || !self.bypasses())
            && (height <= 4 || !self.is_causal())
    }
}

#[cfg(test)]
mod tests {
    use super::BlockStyle;

    fn style(bits: u8) -> BlockStyle {
        BlockStyle::from_bits(bits).expect("bits of Part 1")
    }

    #[test]
    fn the_two_highest_bits_are_not_of_part_1() {
        assert!((0..64).all(|bits| BlockStyle::from_bits(bits).is_some()));
        assert!((64..=255).all(|bits| BlockStyle::from_bits(bits).is_none()));
    }

    /// The segments, from what the standard says of each style: they end where the coder changes, or at each pass.
    #[test]
    fn a_segment_ends_where_the_coder_changes() {
        let starts = |bits: u8| (0..20).filter(|&pass| style(bits).starts_segment(pass)).collect::<Vec<_>>();
        assert_eq!(starts(0b11_1010), [0]);
        assert_eq!(starts(0b00_0001), [0, 10, 12, 13, 15, 16, 18, 19]);
        assert_eq!(starts(0b00_0101), (0..20).collect::<Vec<_>>());
        let raw = |bits: u8| (0..20).filter(|&pass| style(bits).is_raw(pass)).collect::<Vec<_>>();
        assert_eq!(raw(0b00_0001), [10, 11, 13, 14, 16, 17, 19]);
        assert_eq!(raw(0b11_1110), []);
    }

    /// What a machine for the common blocks may take, whatever the style says.
    #[test]
    fn a_block_is_common_when_its_style_shows_nowhere_in_it() {
        let most_passes = |bits: u8| (1..=40).take_while(|&passes| style(bits).is_common(passes, 64)).count();
        // bypass, reset, terminate, causal, predictable ends, symbols
        assert_eq!([1, 2, 4, 8, 16, 32].map(most_passes), [10, 1, 1, 0, 40, 0]);
        assert_eq!([4, 5].map(|rows| style(8).is_common(40, rows)), [true, false]);
    }
}

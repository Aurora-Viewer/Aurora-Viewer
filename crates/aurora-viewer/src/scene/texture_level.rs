//! Which reduction of a texture fits a size: a JPEG 2000 file, the card and
//! the disk cache all hold it at sides halved over and over, its discard
//! levels.

/// The level to load for `want` when no side may be longer than `side`, for a
/// file of `levels` reductions.
pub fn limited_discard(want: u8, width: u32, height: u32, levels: u8, side: u32) -> u8 {
    want.max(
        discard_for_side(width, height, side)
            .min(levels)
            .min(aurora_assets::j2k::MAX_DISCARD_LEVEL),
    )
}

pub fn preview_discard(width: u32, height: u32) -> u8 {
    discard_for_side(width, height, 256)
}

pub fn discard_for_side(mut width: u32, mut height: u32, side: u32) -> u8 {
    let mut discard = 0;
    while width.max(height) > side && discard < 15 {
        (width, height) = (width.div_ceil(2), height.div_ceil(2));
        discard += 1;
    }
    discard
}

/// Dimensions of a texture level at `discard`.
pub fn discard_size(width: u32, height: u32, discard: u8) -> (u32, u32) {
    let divisor = 1u32 << discard.min(31);
    (width.div_ceil(divisor), height.div_ceil(divisor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_on_the_sides_never_asks_for_more_reductions_than_the_file_has() {
        assert_eq!(limited_discard(0, 2048, 1024, 5, 256), 3);
        assert_eq!(limited_discard(0, 1300, 410, 5, 512), 2);
        assert_eq!(limited_discard(0, 2048, 1024, 1, 256), 1);
        assert_eq!(limited_discard(4, 2048, 1024, 5, 256), 4, "coarser is wanted already");
    }

    #[test]
    fn each_reduction_halves_the_sides_of_a_level() {
        assert_eq!(discard_size(1024, 512, 2), (256, 128));
    }
}

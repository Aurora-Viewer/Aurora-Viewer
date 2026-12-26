//! The numbers that a picture is made with, between its blocks and its bytes: whole ones for the lossless wavelet, 32 bits wide or 64,
//! and `f32` for the other one.

/// Bits, of a sample or of the magnitudes of a band, up to which a component fits in an `i32`: the wavelet and the colours add two or
/// three.
pub const I32_BITS: u32 = 26;

pub trait Sample: Copy + Default + Send + 'static {
    /// Liftings that undo a level of the wavelet.
    const LIFTS: usize;
    /// Lifting `step` of `value`, whose neighbours are `before` and `after`.
    fn lift(step: usize, value: Self, before: Self, after: Self) -> Self;
    /// A sample alone on its line, at an odd place: it was doubled.
    fn halve(self) -> Self;
    /// From a value in halves of a quantiser step, each of which is worth `scale`: whole numbers have no use for it.
    fn from_16(value: i16, scale: f32) -> Self;
    fn from_32(value: i32, scale: f32) -> Self;
    fn from_64(value: i64, scale: f32) -> Self;
    /// Undoes the colour transform: luma and two chromas to red, green and blue.
    fn colours(luma: Self, blue: Self, red: Self) -> [Self; 3];
    /// The eight highest bits of the sample, brought between 0 and `2^bits - 1`; all of its bits when it has fewer.
    fn to_byte(self, depth: Depth) -> u8;
}

/// What the last conversion needs to know of the depth of a component.
#[derive(Clone, Copy, Debug)]
pub struct Depth {
    /// What a sample of 0 stands for: the middle grey.
    pub half: i64,
    most: i64,
    /// Bits below the highest eight.
    shift: u32,
    half_real: f32,
    most_real: f32,
    shift_real: f32,
}

impl Depth {
    /// For samples of `bits` bits, 1 to 38.
    pub fn new(bits: u32) -> Depth {
        let (half, most, shift) = (1i64 << (bits - 1), (1i64 << bits) - 1, bits.saturating_sub(8));
        Depth {
            half,
            most,
            shift,
            half_real: half as f32,
            most_real: (most >> shift) as f32,
            shift_real: 1.0 / (1i64 << shift) as f32,
        }
    }
}

macro_rules! whole_number {
    ($type:ty) => {
        // damaged bytes may announce more than fits: then it wraps
        impl Sample for $type {
            const LIFTS: usize = 2;
            #[inline(always)]
            fn lift(step: usize, value: Self, before: Self, after: Self) -> Self {
                let sum = before.wrapping_add(after);
                if step == 0 {
                    value.wrapping_sub(sum.wrapping_add(2) >> 2)
                } else {
                    value.wrapping_add(sum >> 1)
                }
            }
            #[inline(always)]
            fn halve(self) -> Self {
                // even as it was coded: when it is odd its last plane is missing, and what is known is nearer to zero
                self / 2
            }
            #[inline(always)]
            fn from_16(value: i16, _scale: f32) -> Self {
                <$type>::from(value >> 1)
            }
            #[inline(always)]
            fn from_32(value: i32, _scale: f32) -> Self {
                <$type>::from(value >> 1)
            }
            #[inline(always)]
            fn from_64(value: i64, _scale: f32) -> Self {
                (value >> 1) as $type
            }
            #[inline(always)]
            fn colours(luma: Self, blue: Self, red: Self) -> [Self; 3] {
                let green = luma.wrapping_sub(blue.wrapping_add(red) >> 2);
                [red.wrapping_add(green), green, blue.wrapping_add(green)]
            }
            #[inline(always)]
            fn to_byte(self, depth: Depth) -> u8 {
                (self.saturating_add(depth.half as $type).clamp(0, depth.most as $type) >> depth.shift) as u8
            }
        }
    };
}
whole_number!(i32);
whole_number!(i64);

/// The liftings of the 9/7 wavelet, in the order in which they are undone: Table F.4 of the standard.
const LIFTS: [f32; 4] = [0.443_506_85, 0.882_911_1, -0.052_980_12, -1.586_134_3];
/// What a level multiplies its low halves by, and divides its high halves by.
const GAIN: f64 = 1.230_174_104_914_001;

impl Sample for f32 {
    const LIFTS: usize = 4;
    #[inline(always)]
    fn lift(step: usize, value: f32, before: f32, after: f32) -> f32 {
        value - LIFTS[step] * (before + after)
    }
    #[inline(always)]
    fn halve(self) -> f32 {
        self * 0.5
    }
    #[inline(always)]
    fn from_16(value: i16, scale: f32) -> f32 {
        f32::from(value) * scale
    }
    #[inline(always)]
    fn from_32(value: i32, scale: f32) -> f32 {
        value as f32 * scale
    }
    #[inline(always)]
    fn from_64(value: i64, scale: f32) -> f32 {
        value as f32 * scale
    }
    #[inline(always)]
    fn colours(luma: f32, blue: f32, red: f32) -> [f32; 3] {
        [luma + 1.402 * red, luma - 0.344_136 * blue - 0.714_136 * red, luma + 1.772 * blue]
    }
    #[inline(always)]
    fn to_byte(self, depth: Depth) -> u8 {
        // A half goes to the even number: upwards each time, a flat grey that lies between two levels would come out a level too bright all
        // over, and the mean of a picture would move. `max` gives 0 for what is not a number.
        let value = (self.round_ties_even() + depth.half_real) * depth.shift_real;
        let value = value.max(0.0).min(depth.most_real);
        // SAFETY: it is between 0 and 255.
        unsafe { value.to_int_unchecked::<i32>() as u8 }
    }
}

/// What a level of the 9/7 wavelet multiplies a band by, 1 for the 5/3: once and for all, in the steps of the bands, so that a level only
/// lifts. `band`: 0 for the low half both ways, 1 high across, 2 high down, 3 both; `size`: that of the picture of the level. A line of one
/// sample is left as it is.
pub fn gain(band: u8, size: (u32, u32)) -> f64 {
    let along = |is_high: bool, length: u32| match (length, is_high) {
        (1, _) => 1.0,
        (_, true) => 1.0 / GAIN,
        (_, false) => GAIN,
    };
    along(band & 1 != 0, size.0) * along(band & 2 != 0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat grey between two levels stays where it is on the whole; and the mean of what is above the middle and below it too.
    #[test]
    fn a_half_goes_to_the_even_number() {
        let byte = |value: f32| value.to_byte(Depth::new(8));
        assert_eq!([-1.5, -0.5, 0.5, 1.5, 2.5].map(byte), [126, 128, 128, 130, 130]);
        assert_eq!([-0.51, 0.49, 0.51].map(byte), [127, 128, 129]);
    }

    /// What is no colour at all becomes the nearest one.
    #[test]
    fn a_sample_stays_within_its_depth() {
        for bits in [1, 5, 8, 12, 20] {
            let depth = Depth::new(bits);
            let most = ((1u32 << bits.min(8)) - 1) as u8;
            let far = 1i64 << 40;
            assert_eq!([(-far).to_byte(depth), far.to_byte(depth)], [0, most]);
            assert_eq!([i32::MIN.to_byte(depth), i32::MAX.to_byte(depth)], [0, most]);
            let reals = [f32::NEG_INFINITY, f32::INFINITY, f32::NAN].map(|value| value.to_byte(depth));
            assert_eq!(reals, [0, most, 0]);
        }
    }

    #[test]
    fn what_is_known_of_a_sample_that_was_doubled_is_nearer_to_zero() {
        assert_eq!([-4i32, -3, -1, 1, 3, 4].map(Sample::halve), [-2, -1, 0, 0, 1, 2]);
        assert_eq!([-3i64, 3].map(Sample::halve), [-1, 1]);
    }
}

//! The arithmetic of the two wavelets: numbers of 32 bits for the 9/7, whole numbers of 16 for the reversible 5/3 (annexes F and G).

#[cfg(target_arch = "x86_64")]
use super::avx2::{Integers, Reals, Vector};

/// What the 9/7 wavelet scales the low and the high half of each level by, after its steps: 1/K and K of annex F. The low half then keeps
/// an even colour as it is, and the high one doubles what changes from each sample to the next.
pub const LOW: f64 = 0.812_893_066_115_961;
pub const HIGH: f64 = 1.230_174_104_914_001;

/// What the steps of the 9/7 wavelet multiply by the two samples next to each: alpha, beta, gamma and delta of annex F.
pub const BY: [f32; 4] = [-1.586_134_3, -0.052_980_12, 0.882_911_1, 0.443_506_85];

/// A number of a wavelet.
pub trait Sample: Copy + Default {
    /// Several of them, for a processor that has AVX2.
    #[cfg(target_arch = "x86_64")]
    type Vector: Vector<Sample = Self>;

    /// How many times samples are lifted: the odd ones, then the even ones, and so on.
    const STEPS: usize;

    /// A sample after a step, from the two next to it.
    fn lifted<const STEP: usize>(self, before: Self, after: Self) -> Self;

    /// Red, green and blue through the colour transform: what the eye sees best, then what blue and red have more than that.
    fn coloured(red: &[u8; 16], green: &[u8; 16], blue: &[u8; 16]) -> [[Self; 16]; 3];

    /// The bytes of a component that stays as it is, from -128 on.
    fn plain(bytes: &[u8; 16]) -> [Self; 16];

    /// How many steps of the quantiser each sample has: one step is one over `scale`.
    fn quantise(samples: &[Self], scale: f32, to: &mut [i16]);
}

impl Sample for f32 {
    #[cfg(target_arch = "x86_64")]
    type Vector = Reals;
    const STEPS: usize = 4;

    #[inline(always)]
    fn lifted<const STEP: usize>(self, before: f32, after: f32) -> f32 {
        self + BY[STEP] * (before + after)
    }

    #[inline(always)]
    fn coloured(red: &[u8; 16], green: &[u8; 16], blue: &[u8; 16]) -> [[f32; 16]; 3] {
        let [mut y, mut blueness, mut redness] = [[0.0; 16]; 3];
        for i in 0..16 {
            let (red, green, blue) = (f32::from(red[i]), f32::from(green[i]), f32::from(blue[i]));
            let luma = 0.299 * red + 0.587 * green + 0.114 * blue;
            y[i] = luma - 128.0;
            blueness[i] = (blue - luma) * (0.5 / 0.886);
            redness[i] = (red - luma) * (0.5 / 0.701);
        }
        [y, blueness, redness]
    }

    #[inline(always)]
    fn plain(bytes: &[u8; 16]) -> [f32; 16] {
        bytes.map(|byte| f32::from(byte) - 128.0)
    }

    #[inline(always)]
    fn quantise(samples: &[f32], scale: f32, to: &mut [i16]) {
        samples.iter().zip(to).for_each(|(sample, to)| *to = (sample * scale) as i16);
    }
}

impl Sample for i16 {
    #[cfg(target_arch = "x86_64")]
    type Vector = Integers;
    const STEPS: usize = 2;

    #[inline(always)]
    fn lifted<const STEP: usize>(self, before: i16, after: i16) -> i16 {
        if STEP == 0 {
            self - ((before + after) >> 1)
        } else {
            self + ((before + after + 2) >> 2)
        }
    }

    #[inline(always)]
    fn coloured(red: &[u8; 16], green: &[u8; 16], blue: &[u8; 16]) -> [[i16; 16]; 3] {
        let [mut y, mut blueness, mut redness] = [[0; 16]; 3];
        for i in 0..16 {
            let (red, green, blue) = (i16::from(red[i]), i16::from(green[i]), i16::from(blue[i]));
            y[i] = ((red + 2 * green + blue) >> 2) - 128;
            blueness[i] = blue - green;
            redness[i] = red - green;
        }
        [y, blueness, redness]
    }

    #[inline(always)]
    fn plain(bytes: &[u8; 16]) -> [i16; 16] {
        bytes.map(|byte| i16::from(byte) - 128)
    }

    #[inline(always)]
    fn quantise(samples: &[i16], _: f32, to: &mut [i16]) {
        to.copy_from_slice(samples);
    }
}

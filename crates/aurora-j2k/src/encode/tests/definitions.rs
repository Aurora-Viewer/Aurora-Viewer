//! The two wavelets and the colour transforms as the standard defines them (annexes F and G), written as plainly as can be: what the fast
//! ones are compared with.

/// The steps of a wavelet along a row or a column, by what each adds of the two samples next to each: to the odd ones, then to the even
/// ones, and so on.
pub struct Wavelet {
    steps: &'static [f64],
    /// What the low and the high half are multiplied by in the end.
    scales: [f64; 2],
    /// Whether each step adds a whole number, the nearest one.
    rounds: bool,
}

pub const REVERSIBLE: Wavelet = Wavelet {
    steps: &[-0.5, 0.25],
    scales: [1.0, 1.0],
    rounds: true,
};

pub const IRREVERSIBLE: Wavelet = Wavelet {
    steps: &[
        -1.586_134_342_059_924,
        -0.052_980_118_572_961,
        0.882_911_075_530_934,
        0.443_506_852_043_971,
    ],
    scales: [1.0 / 1.230_174_104_914_001, 1.230_174_104_914_001],
    rounds: false,
};

impl Wavelet {
    /// The same without rounding, whose samples are sums of those of the picture.
    pub fn linear(self) -> Self {
        Wavelet { rounds: false, ..self }
    }

    fn step(&self, samples: &mut [f64], step: usize, sign: f64) {
        let last = samples.len() - 1;
        for at in ((step + 1) % 2..=last).step_by(2) {
            // past its ends, a row goes on as in a mirror
            let before = if at == 0 { 1 } else { at - 1 };
            let after = if at == last { at - 1 } else { at + 1 };
            let change = self.steps[step] * (samples[before] + samples[after]);
            samples[at] += sign * if self.rounds { (change + 0.5).floor() } else { change };
        }
    }

    /// A level of the forward one: the low half of the samples, then the high one.
    pub fn split(&self, samples: &mut [f64]) {
        if samples.len() == 1 {
            return;
        }
        (0..self.steps.len()).for_each(|step| self.step(samples, step, 1.0));
        let half = |high: usize| samples.iter().skip(high).step_by(2).map(move |sample| sample * self.scales[high]);
        let halves: Vec<f64> = half(0).chain(half(1)).collect();
        samples.copy_from_slice(&halves);
    }

    /// A level of the inverse one.
    pub fn join(&self, samples: &mut [f64]) {
        if samples.len() == 1 {
            return;
        }
        let (low, high) = samples.split_at(samples.len().div_ceil(2));
        let in_order = |at: usize| [low, high][at % 2][at / 2] / self.scales[at % 2];
        let mut whole: Vec<f64> = (0..samples.len()).map(in_order).collect();
        (0..self.steps.len()).rev().for_each(|step| self.step(&mut whole, step, -1.0));
        samples.copy_from_slice(&whole);
    }

    /// Some levels of the forward one on the rows of a component: each splits the columns, then the rows, of what the one before has left
    /// low.
    pub fn split_rows(&self, rows: &mut [Vec<f64>], levels: usize) {
        let (mut width, mut height) = (rows[0].len(), rows.len());
        for _ in 0..levels {
            for x in 0..width {
                let mut column: Vec<f64> = rows[..height].iter().map(|row| row[x]).collect();
                self.split(&mut column);
                rows.iter_mut().zip(column).for_each(|(row, sample)| row[x] = sample);
            }
            rows[..height].iter_mut().for_each(|row| self.split(&mut row[..width]));
            (width, height) = (width.div_ceil(2), height.div_ceil(2));
        }
    }
}

/// The samples of a pixel, from -128 on; the first three through the colour transform, if they are colours.
pub fn samples_of(pixel: &[u8], colour: bool, lossless: bool) -> Vec<f64> {
    let mut samples: Vec<f64> = pixel.iter().map(|&byte| f64::from(byte) - 128.0).collect();
    if colour {
        let [red, green, blue, ..] = samples[..] else {
            panic!("three components")
        };
        let coloured = if lossless {
            [((red + 2.0 * green + blue) / 4.0).floor(), blue - green, red - green]
        } else {
            let luma = 0.299 * red + 0.587 * green + 0.114 * blue;
            [luma, 0.5 * (blue - luma) / (1.0 - 0.114), 0.5 * (red - luma) / (1.0 - 0.299)]
        };
        samples[..3].copy_from_slice(&coloured);
    }
    samples
}

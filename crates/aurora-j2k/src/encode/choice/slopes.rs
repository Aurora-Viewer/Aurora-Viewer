//! How many bytes there are at each slope.

/// The exponent of a slope and four bits of its mantissa: sixteen places for each octave.
const PLACES: usize = 1 << 12;

fn place_of(slope: f32) -> usize {
    (slope.to_bits() >> 19) as usize % PLACES
}

fn slope_of(place: usize) -> f32 {
    f32::from_bits((place as u32) << 19)
}

pub struct Slopes {
    bytes: Vec<f32>,
    /// The lowest and the highest place that have something.
    lowest: usize,
    highest: usize,
}

impl Default for Slopes {
    fn default() -> Self {
        Slopes {
            bytes: vec![0.0; PLACES],
            lowest: PLACES,
            highest: 0,
        }
    }
}

impl Slopes {
    pub fn clear(&mut self) {
        if self.lowest <= self.highest {
            self.bytes[self.lowest..=self.highest].fill(0.0);
        }
        (self.lowest, self.highest) = (PLACES, 0);
    }

    /// `slope` is above zero.
    #[inline(always)]
    pub fn add(&mut self, slope: f32, bytes: f32) {
        let place = place_of(slope);
        self.bytes[place] += bytes;
        (self.lowest, self.highest) = (self.lowest.min(place), self.highest.max(place));
    }

    /// The slope that the best `room` bytes go down to, 0 when there are not so many, and what they take off the error.
    pub fn best(&self, room: f32) -> (f32, f64) {
        let (mut left, mut gain) = (room, 0.0);
        for place in (self.lowest..=self.highest).rev() {
            let (slope, bytes) = (slope_of(place), self.bytes[place]);
            gain += f64::from(bytes.min(left)) * f64::from(slope);
            left -= bytes;
            if left < 0.0 {
                return (slope, gain);
            }
        }
        (0.0, gain)
    }
}

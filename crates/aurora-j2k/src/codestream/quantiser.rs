//! What a quantiser step is worth in each band of a component: the QCD and QCC segments.

use super::fields::Fields;
use crate::picture::Error::{self, Damaged};

/// The most bands whose exponents are worth a guess: those of ten levels, and an encoder makes five.
const MOST_BANDS: usize = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Samples as they are, for the lossless wavelet: only the exponents.
    None,
    /// One step, for the lowest band: those of the others follow from it.
    Derived,
    /// One step a band.
    Expounded,
}

impl Kind {
    /// Whether a segment of that kind may have `length` bytes of steps: there are one band and three more a level.
    fn fits(self, length: usize) -> bool {
        match self {
            Kind::None => length % 3 == 1,
            Kind::Derived => length == 2,
            Kind::Expounded => length % 6 == 2,
        }
    }
}

/// `2^-exponent * (1 + mantissa / 2048)`, for samples that lie between -0.5 and 0.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub exponent: u32,
    pub mantissa: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quantiser {
    kind: Kind,
    /// Planes that a band has beyond those that its exponent says, less one.
    pub guard_bits: u32,
    /// From the lowest band to the highest ones.
    steps: Vec<Step>,
}

impl Quantiser {
    /// From what is left of a segment; and whether that agrees with itself: nothing of it had to be put right, and a quantiser may have
    /// as many bytes.
    pub fn read(fields: &mut Fields) -> Result<(Quantiser, bool), Error> {
        let style = fields.u8()?;
        let length = fields.0.len();
        let stated = match style & 31 {
            0 => Some(Kind::None),
            1 => Some(Kind::Derived),
            2 => Some(Kind::Expounded),
            _ => None,
        };
        // the length says the kind as well: where they disagree, it is the kind that is damaged
        let kind = stated
            .filter(|kind| kind.fits(length))
            .or_else(|| {
                [Kind::Derived, Kind::Expounded, Kind::None]
                    .into_iter()
                    .find(|kind| kind.fits(length))
            })
            .or(stated)
            .ok_or(Damaged("the kind of the quantiser"))?;
        let mut steps = vec![];
        if kind == Kind::None {
            while !fields.is_empty() {
                steps.push(Step {
                    exponent: u32::from(fields.u8()? >> 3),
                    mantissa: 0,
                });
            }
        } else {
            while let Ok(step) = fields.u16() {
                steps.push(Step {
                    exponent: u32::from(step >> 11),
                    mantissa: u32::from(step & 2047),
                });
            }
        }
        if steps.is_empty() {
            return Err(Damaged("no quantiser step"));
        }
        let quantiser = Quantiser {
            kind,
            guard_bits: u32::from(style >> 5),
            steps,
        };
        Ok((quantiser, Some(kind) == stated && kind.fits(length)))
    }

    /// The body of a QCD segment that says all this of the first `bands` bands, one and three more a level.
    pub fn to_segment(&self, bands: usize) -> Vec<u8> {
        let (style, bands) = match self.kind {
            Kind::None => (0, bands),
            Kind::Derived => (1, 1),
            Kind::Expounded => (2, bands),
        };
        let mut segment = vec![(self.guard_bits as u8) << 5 | style];
        for &Step { exponent, mantissa } in self.steps.iter().take(bands) {
            if self.kind == Kind::None {
                segment.push((exponent as u8) << 3);
            } else {
                segment.extend(((exponent << 11 | mantissa) as u16).to_be_bytes());
            }
        }
        segment
    }

    /// The samples stay as they are.
    pub fn is_lossless(&self) -> bool {
        self.kind == Kind::None
    }

    /// The step of band `band` (0 in the lowest resolution; 1 high across, 2 high down, 3 both) of resolution `resolution`.
    pub fn step(&self, resolution: u32, band: u32) -> Result<Step, Error> {
        if self.kind == Kind::Derived {
            // one exponent less at each level above the first
            let Step { exponent, mantissa } = self.steps[0];
            let exponent = exponent.saturating_sub(resolution.saturating_sub(1));
            return Ok(Step { exponent, mantissa });
        }
        let index = if resolution == 0 { 0 } else { 3 * (resolution - 1) + band };
        self.steps.get(index as usize).copied().ok_or(Damaged("too few quantiser steps"))
    }

    /// How far its exponents are from what an encoder computes, for the repair of damaged headers: the same for the two bands that mirror
    /// each other, steady from a level to the next, and as much between the lowest band and one of the next three as between the other one
    /// and the double high one.
    pub fn unevenness(&self) -> u32 {
        if self.kind == Kind::Derived {
            return 0;
        }
        let exponent = |band: usize| self.steps.get(band).map(|step| step.exponent as i32);
        let apart = |one: Option<i32>, other: Option<i32>| one.zip(other).map_or(0, |(one, other)| one.abs_diff(other));
        let sum = |one: Option<i32>, other: Option<i32>| one.zip(other).map(|(one, other)| one + other);
        let lowest = apart(sum(exponent(0), exponent(3)), sum(exponent(1), exponent(2)));
        let level = |first: usize| {
            let steady = |band: usize| apart(sum(exponent(band), exponent(band + 6)), exponent(band + 3).map(|middle| 2 * middle));
            apart(exponent(first), exponent(first + 1)) + (first..first + 3).map(steady).sum::<u32>()
        };
        lowest + (1..self.steps.len()).step_by(3).map(level).sum::<u32>()
    }

    /// The exponents that would put a step better in line with the others: what each does to the unevenness, which byte of the steps says
    /// it, and the exponent. None for a quantiser of too many bands.
    pub fn better_exponents(&self) -> impl Iterator<Item = (i32, usize, u8)> {
        let (before, size) = (self.unevenness() as i32, if self.kind == Kind::None { 1 } else { 2 });
        let mut changed = self.clone();
        let steps = 0..if self.steps.len() > MOST_BANDS { 0 } else { self.steps.len() };
        steps
            .flat_map(|step| (0..32).map(move |exponent| (step, exponent)))
            .filter_map(move |(step, exponent)| {
                let own = std::mem::replace(&mut changed.steps[step].exponent, exponent);
                let change = changed.unevenness() as i32 - before;
                changed.steps[step].exponent = own;
                // (nothing speaks for one that is only as good: in a quantiser of one step the packets would take any that is large enough)
                (change < 0).then_some((change, step * size, exponent as u8))
            })
    }
}

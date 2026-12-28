//! The instructions that the encoder makes use of. The bytes of a file do not depend on them.

#[cfg(target_arch = "x86_64")]
use crate::processor::Processor;

#[derive(Clone, Copy, Debug)]
pub enum Instructions {
    /// Plain Rust, any processor.
    Portable,
    /// An x86-64 processor with AVX2, BMI1, BMI2, LZCNT and POPCNT: Intel since 2013, AMD since 2015.
    #[cfg(target_arch = "x86_64")]
    Avx2(Avx2),
}

/// The plain loops, for the functions that are written once for all instructions.
#[derive(Clone, Copy, Debug)]
pub struct Portable;

/// The proof that this processor has the instructions of [`Instructions::Avx2`]: nobody else makes one. A function that takes it may use
/// them.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy, Debug)]
pub struct Avx2(());

impl Instructions {
    /// The best ones that this processor has.
    pub fn best() -> Self {
        #[cfg(target_arch = "x86_64")]
        if Processor::best() >= Processor::Avx2 {
            return Instructions::Avx2(Avx2(()));
        }
        Instructions::Portable
    }
}

#[cfg(test)]
impl Instructions {
    /// All those that this processor has.
    pub fn all() -> Vec<Self> {
        let best = Self::best();
        if matches!(best, Instructions::Portable) {
            vec![best]
        } else {
            vec![Instructions::Portable, best]
        }
    }
}

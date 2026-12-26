//! Loops compiled twice: for any processor, and for those that have AVX2.
//!
//! They are plain Rust, that the compiler turns into eight lanes or more where it may. The results are the same: the compiler never fuses
//! a product and a sum by itself.

/// Defines a function `name(arguments)` in both versions, that runs the best one.
macro_rules! wide {
    (
        $(#[$doc:meta])*
        $visibility:vis fn $name:ident $(<$($sample:ident: $bound:ident),+>)? ($($argument:ident: $type:ty),* $(,)?) $body:block
    ) => {
        $(#[$doc])*
        $visibility fn $name $(<$($sample: $bound),+>)? ($($argument: $type),*) {
            #[inline(always)]
            fn anywhere $(<$($sample: $bound),+>)? ($($argument: $type),*) $body
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "avx2")]
            fn with_avx2 $(<$($sample: $bound),+>)? ($($argument: $type),*) {
                anywhere $(::<$($sample),+>)? ($($argument),*)
            }
            #[cfg(target_arch = "x86_64")]
            if $crate::processor::Processor::best() >= $crate::processor::Processor::Avx2 {
                // SAFETY: the processor has AVX2, which is all that the function asks.
                return unsafe { with_avx2 $(::<$($sample),+>)? ($($argument),*) };
            }
            anywhere $(::<$($sample),+>)? ($($argument),*)
        }
    };
}
pub(crate) use wide;

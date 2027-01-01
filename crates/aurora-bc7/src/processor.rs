//! The same code compiled for each set of instructions, and the choice of one
//! when the program runs.

#[cfg(any(target_arch = "aarch64", test))]
use crate::wide::Neon;
#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
use crate::wide::Portable;
#[cfg(target_arch = "x86_64")]
use crate::wide::{Avx2, Sse2, Sse41};
use crate::{
    bits::Stored,
    decode,
    encode::{self, Band, Queues, Tally},
    first_look::{self, Seen},
    forms::{
        Form,
        lines::{self, Requests},
    },
    one_colour,
    one_line::{self, Found},
    opaque,
    texels::{BATCH, GROUPS},
    wide::Wide,
    with_alpha,
};

/// Declares the kernels, and compiles each of them as a whole for every set of instructions: into a function that is not
/// inlined, so that everything inlined in it has these instructions.
macro_rules! kernels {
    (@declared $(
        $(#[$doc:meta])*
        fn $name:ident$(<$($flag:ident: $kind:ident),+>)?($($argument:ident: $type:ty),* $(,)?) $(-> $result:ty)?
            = $module:ident::$function:ident;
    )*) => {
        /// What [`Processor`], `encode` and each other call. Most are the function of the module that has their name, or `first`
        /// and `again` where there are two.
        ///
        /// # Safety
        ///
        /// The processor has the instructions of the type; the rest is said by the function itself.
        pub(crate) trait Kernels: Wide {
            $($(#[$doc])* unsafe fn $name$(<$(const $flag: $kind),+>)?($($argument: $type),*) $(-> $result)?;)*
        }
    };
    (@compiled $registers:ident, $instructions:meta; $(
        $(#[$doc:meta])*
        fn $name:ident$(<$($flag:ident: $kind:ident),+>)?($($argument:ident: $type:ty),* $(,)?) $(-> $result:ty)?
            = $module:ident::$function:ident;
    )*) => {
        impl Kernels for $registers {
            $(
                #[inline(always)]
                unsafe fn $name$(<$(const $flag: $kind),+>)?($($argument: $type),*) $(-> $result)? {
                    #[$instructions]
                    #[inline(never)]
                    unsafe fn compiled$(<$(const $flag: $kind),+>)?($($argument: $type),*) $(-> $result)? {
                        // SAFETY: as the caller's.
                        unsafe { $module::$function::<$registers $($(, $flag)+)?>($($argument),*) }
                    }
                    // SAFETY: as the caller's.
                    unsafe { compiled$(::<$($flag),+>)?($($argument),*) }
                }
            )*
        }
    };
    ($($kernels:tt)*) => {
        kernels!(@declared $($kernels)*);
        #[cfg(target_arch = "x86_64")]
        kernels!(@compiled Avx2, target_feature(enable = "avx2"); $($kernels)*);
        #[cfg(target_arch = "x86_64")]
        kernels!(@compiled Sse41, target_feature(enable = "sse4.1"); $($kernels)*);
        #[cfg(target_arch = "x86_64")]
        kernels!(@compiled Sse2, target_feature(enable = "sse2"); $($kernels)*);
        // (all the code for ARM is compiled with its instructions)
        #[cfg(any(target_arch = "aarch64", test))]
        kernels!(@compiled Neon, doc = "ARM of 64 bits."; $($kernels)*);
        #[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
        kernels!(@compiled Portable, doc = "Any processor."; $($kernels)*);
    };
}
kernels! {
    fn first_look<ALPHA: bool>(
        from: &[*const u8; GROUPS],
        stride: usize,
        out: &[*mut u8; GROUPS],
        groups: usize,
        seen: &mut Seen,
    ) = first_look::look;
    fn one_line<ALPHA: bool>(
        blocks: &[*const u8; BATCH],
        stride: usize,
        alpha: &[u32; BATCH],
        out: &[*mut u8; BATCH],
        groups: usize,
        found: &mut Found,
    ) = one_line::fit;
    fn one_colour(blocks: &[*const u8; BATCH], out: &[*mut u8; BATCH], count: usize) = one_colour::fit;
    fn opaque(blocks: &[*const u8; BATCH], loss: &mut [u32; BATCH], out: &[*mut u8; BATCH], count: usize) -> u64 = opaque::first;
    fn opaque_again(blocks: &[*const u8], loss: &[u32; BATCH], out: &[*mut u8]) -> u64 = opaque::again;
    fn with_alpha(
        blocks: &[*const u8; BATCH],
        loss: &mut [u32; BATCH],
        out: &[*mut u8; BATCH],
        count: usize,
        forms: &mut [Form; BATCH],
    ) -> u64 = with_alpha::first;
    fn with_alpha_again(blocks: &[*const u8], loss: &[u32; BATCH], forms: &[Form; BATCH], out: &[*mut u8]) -> u64
        = with_alpha::again;
    /// The lines of the forms (`Trials`): apart from the kernels that try forms, so as to be compiled once for all of them.
    fn fit_lines<CHANNELS: usize, SHOWN: bool, N: usize>(requests: &Requests<N>, stored: &mut Stored<N>, twice: bool)
        = lines::fit_lines;
    fn fit_channels<ALPHA: bool, SHOWN: bool, N: usize>(requests: &Requests<N>, stored: &mut Stored<N>) = lines::fit_channels;
    fn encode<ALPHA: bool>(bands: &[Band], queues: &mut Queues, tally: &mut Tally) -> bool = encode::run;
    fn decode(blocks: *const u8, width: usize, height: usize, texels: *mut u8) = decode::level;
}

/// A set of instructions that this processor has: [`Processor::all`] makes them, and nothing else. They all give the same
/// blocks and the same texels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Processor(Instructions);
#[derive(Clone, Copy, Debug)]
enum Instructions {
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Sse41,
    #[cfg(target_arch = "x86_64")]
    Sse2,
    /// (In a test, on any processor: `neon`.)
    #[cfg(any(target_arch = "aarch64", test))]
    Neon,
    #[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
    Portable,
}

/// A function of [`Kernels`], for the instructions of a [`Processor`].
macro_rules! with {
    ($processor:expr, $function:ident$(::<$flag:literal>)?($($argument:expr),*)) => {
        match $processor.0 {
            #[cfg(target_arch = "x86_64")]
            Instructions::Avx2 => Avx2::$function$(::<$flag>)?($($argument),*),
            #[cfg(target_arch = "x86_64")]
            Instructions::Sse41 => Sse41::$function$(::<$flag>)?($($argument),*),
            #[cfg(target_arch = "x86_64")]
            Instructions::Sse2 => Sse2::$function$(::<$flag>)?($($argument),*),
            #[cfg(any(target_arch = "aarch64", test))]
            Instructions::Neon => Neon::$function$(::<$flag>)?($($argument),*),
            #[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
            Instructions::Portable => Portable::$function$(::<$flag>)?($($argument),*),
        }
    };
}
impl Processor {
    /// Those of this processor, the fastest first.
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        let sets = [
            #[cfg(target_arch = "x86_64")]
            is_x86_feature_detected!("avx2").then_some(Instructions::Avx2),
            #[cfg(target_arch = "x86_64")]
            is_x86_feature_detected!("sse4.1").then_some(Instructions::Sse41),
            #[cfg(target_arch = "x86_64")]
            Some(Instructions::Sse2),
            #[cfg(any(target_arch = "aarch64", test))]
            Some(Instructions::Neon),
            #[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
            Some(Instructions::Portable),
        ];
        sets.into_iter().flatten().map(Processor)
    }

    pub(crate) fn best() -> Self {
        Self::all().next().expect("the last set of each architecture asks for nothing")
    }

    /// [`encode::run`]
    ///
    /// # Safety
    ///
    /// As that one, the instructions aside.
    pub(crate) unsafe fn encode(self, alpha: bool, bands: &[Band], queues: &mut Queues, tally: &mut Tally) -> bool {
        // SAFETY: by contract; and the processor has the instructions of every `Processor`.
        unsafe {
            if alpha {
                with!(self, encode::<true>(bands, queues, tally))
            } else {
                with!(self, encode::<false>(bands, queues, tally))
            }
        }
    }

    /// [`decode::level`]
    ///
    /// # Safety
    ///
    /// As that one, the instructions aside.
    pub(crate) unsafe fn decode(self, blocks: *const u8, width: usize, height: usize, texels: *mut u8) {
        // SAFETY: as above.
        unsafe { with!(self, decode(blocks, width, height, texels)) }
    }
}

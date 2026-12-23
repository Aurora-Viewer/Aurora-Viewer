//! Values that the compiler takes for new ones: it can neither foresee them nor work them out elsewhere. It then keeps the instructions of
//! the hot loops as they are written, where it would undo what was measured.
//!
//! These are the only `asm!` of the crate, and none holds an instruction. On other processors the values pass as they are.

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
use std::arch::asm;

/// A number. `asm!` without `pure`: it stays in its place, whatever becomes of the value.
#[inline(always)]
pub(crate) fn in_place(x: u64) -> u64 {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    let x = {
        let mut x = x;
        // SAFETY: no instruction, only a register the compiler believes changed.
        unsafe { asm!("/* {0} */", inout(reg) x, options(nomem, nostack, preserves_flags)) };
        x
    };
    x
}

/// Nothing, in a branch: the compiler does not make a choice without a jump out of it.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(crate) fn branch() {
    // SAFETY: no instruction.
    unsafe { asm!("", options(nomem, nostack, preserves_flags)) };
}

macro_rules! hidden {
    ($(#[$doc:meta])* $name:ident($class:ident: $t:ty) $($feature:meta)?) => {
        $(#[$doc])*
        #[cfg(target_arch = "x86_64")]
        #[inline]
        $(#[$feature])?
        pub(crate) fn $name(x: $t) -> $t {
            let mut x = x;
            // SAFETY: no instruction, `x` keeps its value.
            unsafe { asm!("/* {0} */", inout($class) x, options(pure, nomem, nostack, preserves_flags)) };
            x
        }
    };
}
hidden!(
    /// An index.
    index(reg: usize)
);
hidden!(
    /// A vector of 16 bytes: a shuffle whose mask is not known stays one shuffle.
    vector(xmm_reg: std::arch::x86_64::__m128i)
);
hidden!(
    /// One of 32 bytes.
    wide(ymm_reg: std::arch::x86_64::__m256i) target_feature(enable = "avx")
);

/// A pointer.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
#[allow(clippy::pointers_in_nomem_asm_block)] // the pointer goes through, nothing is read
pub(crate) fn pointer<T>(x: *const T) -> *const T {
    let mut x = x;
    // SAFETY: as above.
    unsafe { asm!("/* {0} */", inout(reg) x, options(pure, nomem, nostack, preserves_flags)) };
    x
}

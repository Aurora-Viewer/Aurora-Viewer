//! What the processor has. A module with functions for several kinds of processors chooses them by this; what they give is the same to the
//! byte.

#[cfg(target_arch = "x86_64")]
use std::arch::is_x86_feature_detected;
use std::sync::OnceLock;

/// A kind of processor. Each has all that those before it have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code, reason = "all the others are x86-64"))]
pub enum Processor {
    /// Any one: plain Rust.
    Portable,
    /// ARM of 64 bits: all of them have NEON. (In a test, any one: `neon`.)
    #[cfg(any(target_arch = "aarch64", test))]
    Neon,
    /// x86-64 with SSE4.1, SSSE3 and POPCNT: from 2008 on.
    Sse41,
    /// With AVX. The same operations, by instructions of three operands: 3 to 9 % less time where they are many (December 2026).
    Avx,
    /// With AVX2, BMI1, BMI2 and LZCNT: Intel since 2013, AMD since 2015.
    Avx2,
    /// Whose PEXT and PDEP are operations like the others: not AMD before 2020.
    Avx2Pext,
}

impl Processor {
    /// This one.
    #[inline]
    pub fn best() -> Processor {
        // (kept: some of the answers come from CPUID, tens of microseconds under a hypervisor)
        static BEST: OnceLock<Processor> = OnceLock::new();
        let best = *BEST.get_or_init(detect);
        #[cfg(test)]
        let best = best.min(tests::MOST.get());
        best
    }
}

fn detect() -> Processor {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sse4.1") && is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("popcnt") {
        let bits = is_x86_feature_detected!("bmi1") && is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("lzcnt");
        return if !is_x86_feature_detected!("avx") {
            Processor::Sse41
        } else if !is_x86_feature_detected!("avx2") || !bits {
            Processor::Avx
        } else if has_slow_pext() {
            Processor::Avx2
        } else {
            Processor::Avx2Pext
        };
    }
    #[cfg(target_arch = "aarch64")]
    return Processor::Neon;
    #[cfg(not(target_arch = "aarch64"))]
    Processor::Portable
}

/// AMD before Zen 3 (family 19h), and Hygon, run PEXT and PDEP one bit at a time.
#[cfg(target_arch = "x86_64")]
fn has_slow_pext() -> bool {
    use std::arch::x86_64::__cpuid;
    let (vendor, version) = (__cpuid(0), __cpuid(1).eax);
    let family = version >> 8 & 15;
    let family = family + if family == 15 { version >> 20 & 255 } else { 0 };
    let name = [vendor.ebx, vendor.edx, vendor.ecx].map(u32::to_le_bytes);
    matches!(name.as_flattened(), b"AuthenticAMD" | b"HygonGenuine") && family < 0x19
}

/// Changes every vector of an array. `array::map` would do, but it is not inlined into the functions that have more instructions than the
/// rest of the crate: vectors then go through memory and back for each call, which made the whole encoder a third slower (measured
/// 2026-12-23).
#[inline(always)]
pub fn each<V: Copy, const N: usize>(mut vectors: [V; N], change: impl Fn(V) -> V) -> [V; N] {
    for vector in &mut vectors {
        *vector = change(*vector);
    }
    vectors
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// The most that `best` gives on this thread.
        pub static MOST: Cell<Processor> = const { Cell::new(Processor::Avx2Pext) };
    }

    impl Processor {
        /// Does `test` for each kind that this processor is of, from the least one on: meanwhile that is the one that `best` gives on this
        /// thread.
        pub fn each(mut test: impl FnMut(Processor)) {
            use Processor::*;
            let before = MOST.replace(Avx2Pext);
            let best = Processor::best();
            for kind in [Portable, Neon, Sse41, Avx, Avx2, Avx2Pext]
                .into_iter()
                .filter(|kind| *kind <= best)
            {
                MOST.set(kind);
                test(kind);
            }
            MOST.set(before);
        }
    }

    #[test]
    fn a_test_goes_through_every_kind_up_to_this_one() {
        let (here, mut seen) = (Processor::best(), vec![]);
        Processor::each(|kind| {
            assert_eq!(Processor::best(), kind);
            // (one in the other: none is left out, and the first one goes on as before)
            let mut inside = 0;
            Processor::each(|_| inside += 1);
            assert_eq!(Processor::best(), kind);
            seen.push((kind, inside));
        });
        assert_eq!(Processor::best(), here);
        assert_eq!((seen[0].0, seen[seen.len() - 1].0), (Processor::Portable, here));
        assert!(seen.is_sorted() && seen.iter().all(|&(_, inside)| inside == seen.len()));
    }
}

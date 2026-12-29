//! The kind of the core that runs this thread right now: a hybrid processor has large ones and small ones, and what is fast on one is not
//! on the other. The system may move a thread at any time: the answer is good for a texture, not for ever.

/// All cores are large on a processor that has one kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code, reason = "nobody asks the others yet"))]
pub enum CoreKind {
    Large,
    Small,
}

impl CoreKind {
    /// That of this thread, in some 30 cycles.
    #[cfg(target_arch = "x86_64")]
    pub fn here() -> CoreKind {
        use std::arch::x86_64::{__cpuid, __cpuid_count};
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

        static IS_HYBRID: OnceLock<bool> = OnceLock::new();
        /// By number of processor: 0 for one not seen yet, then as below. CPUID says it, but where the system runs under a hypervisor that
        /// is a trap of thousands of cycles.
        static KINDS: [AtomicU8; 1024] = [const { AtomicU8::new(0) }; 1024];
        const LARGE: u8 = 1;
        const SMALL: u8 = 2;

        // (leaf 7, bit 15 of EDX: the processor is hybrid; leaf 0x8000_0001, bit 27: it has RDTSCP, which a hypervisor may hide)
        let says = |leaf: u32, bit: u32| __cpuid_count(leaf, 0).edx >> bit & 1 == 1;
        if !*IS_HYBRID.get_or_init(|| __cpuid(0).eax >= 0x1A && says(7, 15) && says(0x8000_0001, 27)) {
            return CoreKind::Large;
        }
        let processor = number_of_processor();
        let known = KINDS.get(processor as usize);
        let kind = match known.map_or(0, |kind| kind.load(Relaxed)) {
            0 => {
                // (leaf 0x1A, the high byte of EAX: 0x20 a small core, 0x40 a large one)
                let kind = if __cpuid_count(0x1A, 0).eax >> 24 == 0x20 { SMALL } else { LARGE };
                // unless the thread has moved meanwhile
                if let Some(known) = known.filter(|_| number_of_processor() == processor) {
                    known.store(kind, Relaxed);
                }
                kind
            }
            kind => kind,
        };
        if kind == SMALL { CoreKind::Small } else { CoreKind::Large }
    }

    #[cfg(not(target_arch = "x86_64"))]
    pub fn here() -> CoreKind {
        CoreKind::Large
    }
}

/// Where the systems keep it for whoever asks. (Not all of them give the same number to the same processor, but each says it always.)
#[cfg(target_arch = "x86_64")]
fn number_of_processor() -> u32 {
    let mut number = 0;
    // SAFETY: only processors that say that they have RDTSCP come here.
    unsafe { std::arch::x86_64::__rdtscp(&mut number) };
    number
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use std::arch::x86_64::{__cpuid, __cpuid_count};

    #[test]
    fn a_core_is_of_the_kind_that_the_processor_says() {
        let says = |leaf: u32, bit: u32| __cpuid_count(leaf, 0).edx >> bit & 1 == 1;
        let is_hybrid = __cpuid(0).eax >= 0x1A && says(7, 15) && says(0x8000_0001, 27);
        std::thread::scope(|scope| {
            // (more threads than most processors have cores: they are on many of them)
            for _ in 0..32 {
                scope.spawn(|| {
                    for _ in 0..200 {
                        if !is_hybrid {
                            assert_eq!(CoreKind::here(), CoreKind::Large);
                            continue;
                        }
                        let before = number_of_processor();
                        let (kind, is_small) = (CoreKind::here(), __cpuid_count(0x1A, 0).eax >> 24 == 0x20);
                        if number_of_processor() == before {
                            assert_eq!(kind == CoreKind::Small, is_small, "processor {before}");
                        }
                    }
                });
            }
        });
    }
}

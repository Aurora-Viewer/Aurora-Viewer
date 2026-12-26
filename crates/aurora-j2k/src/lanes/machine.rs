//! The lanes of each kind of processor, and which of them this one has.

use super::Machine;
use super::registers::Kind;
#[cfg(any(target_arch = "aarch64", test))]
use super::registers::neon::Neon;
#[cfg(target_arch = "x86_64")]
use super::registers::x86::{Avx, Avx2, Sse41};
use super::round::Units;
use super::schedule::{Batch, Schedule};
use crate::block::Feed;
use crate::processor::Processor;
use crate::single::Decoder;

/// The best ones that this processor has, if it has some.
pub fn best() -> Option<Box<dyn Machine>> {
    match Processor::best() {
        #[cfg(any(target_arch = "aarch64", test))]
        Processor::Neon => of::<Neon>(),
        #[cfg(target_arch = "x86_64")]
        Processor::Sse41 => of::<Sse41>(),
        #[cfg(target_arch = "x86_64")]
        Processor::Avx => of::<Avx>(),
        #[cfg(target_arch = "x86_64")]
        Processor::Avx2 => of::<Avx2<false>>(),
        #[cfg(target_arch = "x86_64")]
        Processor::Avx2Pext => of::<Avx2<true>>(),
        _ => None,
    }
}

/// Those of a kind of processor, if this one is of that kind.
pub fn of<K: Kind>() -> Option<Box<dyn Machine>> {
    K::is_here().then(|| Box::new(Of::<K>(None)) as Box<dyn Machine>)
}

/// With their memory, once they have worked. This processor is a `K`.
struct Of<K: Kind>(Option<(Box<Units<K>>, Box<Schedule<K>>)>);

// SAFETY: its pointers go to its own blocks, on the heap. Nothing of it is anybody else's.
unsafe impl<K: Kind> Send for Of<K> {}

impl<K: Kind> Machine for Of<K> {
    unsafe fn feed<'a>(&mut self, feed: &mut dyn Feed<'a>, single: &mut Decoder) {
        // Put back only when all is over: after a panic of the feed's, blocks are left in the lanes, and the next call starts with new ones
        let (mut units, mut schedule) = self.0.take().unwrap_or_else(|| {
            // SAFETY: this processor is a `K`.
            let mut units = unsafe { Units::new() };
            let schedule = Schedule::new(&mut units);
            (units, Box::new(schedule))
        });
        // SAFETY: asked of the caller.
        unsafe { schedule.run(&mut units, &mut Batch::new::<K>(feed, single)) }
        self.0 = Some((units, schedule));
    }
}

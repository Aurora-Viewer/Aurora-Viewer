//! What the decoder has for each kind of processor. The samples do not depend on it.

use super::close::{self, Close};
#[cfg(target_arch = "x86_64")]
use super::lanes::{self, Decode, Refine};
use super::open_block::{Desk, OpenBlock};
use super::passes::{CLEANUP, REFINEMENT, SIGNIFICANCE};
use super::portable;
#[cfg(target_arch = "x86_64")]
use super::{avx2, pext, sse41};
use crate::processor::Processor;

/// A coding pass of the block that has the desk, on one of its planes, 0 for the first one decoded.
pub type Pass = unsafe fn(&mut Desk, &mut OpenBlock, usize);

/// The functions of a kind of processor. Unsafe to call for one reason: the processor must be of that kind.
#[derive(Clone, Copy)]
pub struct Functions {
    /// By band, the passes of a plane in their order.
    pub passes: [[Pass; 3]; 4],
    pub close: Close,
    /// Refinement for several blocks at a time, where there is one.
    #[cfg(target_arch = "x86_64")]
    pub refinement: Option<ThreeSteps>,
}

/// The three steps of `laid_out`, the second one by one block or by many.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub struct ThreeSteps {
    pub lay_out: unsafe fn(&mut Desk, &mut OpenBlock),
    pub decode: Decode,
    pub refine: Refine,
    pub put_back: unsafe fn(&mut OpenBlock, usize),
}

impl Functions {
    /// The fastest ones that this processor runs.
    pub fn best() -> Functions {
        /// The passes of the four bands, by the function of a kind of processor.
        macro_rules! passes {
            ($pass:path) => {{
                use $pass as pass;
                const fn of<const BAND: usize>() -> [Pass; 3] {
                    [pass::<BAND, SIGNIFICANCE>, pass::<BAND, REFINEMENT>, pass::<BAND, CLEANUP>]
                }
                // (LH has the contexts of LL)
                [of::<0>(), of::<1>(), of::<0>(), of::<3>()]
            }};
        }
        match Processor::best() {
            #[cfg(target_arch = "x86_64")]
            Processor::Avx2Pext => {
                let ThreeSteps { decode, refine, .. } = AVX2;
                Functions {
                    passes: passes!(avx2::pass).map(|[significance, _, cleanup]| [significance, pext::pass, cleanup]),
                    close: close::avx2,
                    refinement: Some(ThreeSteps {
                        lay_out: pext::lay_out,
                        decode,
                        refine,
                        put_back: pext::put_back,
                    }),
                }
            }
            #[cfg(target_arch = "x86_64")]
            Processor::Avx2 => Functions {
                passes: passes!(avx2::pass),
                close: close::avx2,
                refinement: Some(AVX2),
            },
            #[cfg(target_arch = "x86_64")]
            Processor::Sse41 | Processor::Avx => Functions {
                passes: passes!(portable::pass).map(|[significance, _, cleanup]| [significance, sse41::pass, cleanup]),
                close: close::sse41,
                refinement: Some(SSE41),
            },
            _ => Functions {
                passes: passes!(portable::pass),
                close: close::portable,
                #[cfg(target_arch = "x86_64")]
                refinement: None,
            },
        }
    }
}

#[cfg(target_arch = "x86_64")]
const AVX2: ThreeSteps = ThreeSteps {
    lay_out: avx2::lay_out,
    decode: avx2::decode,
    refine: lanes::avx2,
    put_back: avx2::put_back,
};
#[cfg(target_arch = "x86_64")]
const SSE41: ThreeSteps = ThreeSteps {
    lay_out: sse41::lay_out,
    decode: sse41::decode,
    refine: lanes::sse41,
    put_back: sse41::put_back,
};

//! All that a step and a filling look up, as registers beside those of their unit. The compiler then knows nothing of what is there: from
//! the constants of the program, it would make two or three operations of nearly every shuffle, and a load of its own of most numbers.

use super::registers::{Kind, Register};
use super::tables::{self, Mix, Next, States, Table};
use super::way::Way;

#[repr(C)]
pub struct Look<K: Kind> {
    pub mix: Mix<K::Lanes>,
    pub crossed: [K::Lanes; 6],
    pub states: States<K::Lanes>,
    pub next: [Next<K::Lanes>; 2],
    pub away: [K::Lanes; 2],
    pub uniform_state: K::Lanes,
    pub after: K::Lanes,
    pub of_group: [[K::Lanes; 4]; 2],
    pub group: [K::Lanes; 4],
    pub way: <K::Way as Way<K>>::Look,
    pub own: <K::Lanes as Register>::Own,
    bytes: [K::Lanes; tables::BYTES.len()],
    halves: [K::Lanes; tables::HALVES.len()],
    words: [K::Lanes; tables::WORDS.len()],
}

impl<K: Kind> Look<K> {
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn new() -> Look<K> {
        // SAFETY: asked of the caller. That holds for all the registers here.
        let all = |table: Table| unsafe { <K::Lanes>::sides(&table) };
        let Mix {
            count,
            sides,
            corners,
            context,
        } = tables::MIX;
        let States { half_qe, likely, unlikely } = tables::STATES;
        // SAFETY: the same.
        unsafe {
            Look {
                mix: Mix {
                    count: count.map(all),
                    sides: sides.map(all),
                    corners: all(corners),
                    context: all(context),
                },
                crossed: tables::CROSSED.map(all),
                states: States {
                    half_qe: half_qe.map(|tables| tables.map(all)),
                    likely: all(likely),
                    unlikely: unlikely.map(all),
                },
                next: tables::NEXT.map(|Next { phase, done }| Next {
                    phase: all(phase),
                    done: all(done),
                }),
                away: <K::Way>::AWAY.map(all),
                uniform_state: all(tables::UNIFORM_STATE),
                after: all(tables::AFTER),
                of_group: tables::OF_GROUP.map(|tables| tables.map(all)),
                group: tables::GROUP.map(all),
                way: <K::Way>::look(),
                own: <K::Lanes>::own(),
                bytes: tables::BYTES.map(|byte| <K::Lanes>::all_8(byte)),
                halves: tables::HALVES.map(|half| <K::Lanes>::all_16(half)),
                words: tables::WORDS.map(|word| <K::Lanes>::all_32(word)),
            }
        }
    }

    /// A register full of that byte, one of `tables::BYTES`.
    #[inline(always)]
    pub fn byte<const V: u8>(&self) -> K::Lanes {
        const fn place(value: u8) -> usize {
            let mut i = 0;
            while tables::BYTES[i] != value {
                i += 1;
            }
            i
        }
        let place = const { place(V) };
        if <K::Lanes>::MADE {
            // SAFETY: the processor has the registers of those here.
            unsafe { <K::Lanes>::all_8(V) }
        } else {
            self.bytes[place]
        }
    }
    /// Of that half, one of `tables::HALVES`.
    #[inline(always)]
    pub fn half<const V: u16>(&self) -> K::Lanes {
        const fn place(value: u16) -> usize {
            let mut i = 0;
            while tables::HALVES[i] != value {
                i += 1;
            }
            i
        }
        self.halves[const { place(V) }]
    }
    /// Of that word, one of `tables::WORDS`.
    #[inline(always)]
    pub fn word<const V: u32>(&self) -> K::Lanes {
        const fn place(value: u32) -> usize {
            let mut i = 0;
            while tables::WORDS[i] != value {
                i += 1;
            }
            i
        }
        self.words[const { place(V) }]
    }
}

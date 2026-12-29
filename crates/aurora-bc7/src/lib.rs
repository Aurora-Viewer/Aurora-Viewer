//! BC7 blocks for textures: sixteen texels in sixteen bytes, a quarter of RGBA8,
//! which the graphics card reads as they are. The encoder, the rule that says
//! which textures blocks would harm, and a reader of blocks. The standard library
//! alone.
//!
//! One thread, all the levels of a texture and the rule included, on the textures
//! of a viewer's cache (i9-12900K, the best of 6 turns, December 2026):
//!
//! | | opaque | with alpha |
//! |---|---|---|
//! | textures | 284 | 153 |
//! | cycles a texel of the first level, those given up included | 4.6 | 3.1 |
//! | how many go to the card as blocks | 258 | 88 |
//! | how near these are to their source, in the median | 49.8 dB | 70.2 dB |
//! | at worst | 35.3 dB | 43.1 dB |
//!
//! (The peak signal-to-noise ratio of the first level, where a colour counts as
//! much as its alpha shows it.)
//!
//! # What to call
//!
//! - [`encode_chain`] for a texture. None: it stays RGBA8, because blocks would
//!   harm it (`rule`), or because it cannot be made of them.
//! - [`encode_opaque`] for a picture that has to be in blocks whatever they lose.
//! - [`Level`] for a level of which some rows are there and the others not yet:
//!   each band of rows is encoded where it was decoded, on any thread, while it
//!   is still in the processor's cache.
//! - [`encode_into`]: [`encode_chain`] in memory that the caller has.
//! - [`encode_parts`] for the small levels of such a texture, all in one call.
//! - [`decode_level`] reads the blocks of any encoder.
//!
//! # What is sure
//!
//! - Blocks follow from the texels alone, to the byte. The processor, the bands,
//!   the threads and what was encoded before change nothing (`wide`, `encode`).
//! - Without alpha, every texel shows 255. With it, 0 stays 0 and 255 stays 255
//!   in every block, and one that is from 250 to 254 all over shows no 255: where
//!   a texture is cut out by its alpha, the smallest error there makes a hole, or
//!   a speck.
//! - Any size, any number of levels. A size alone is not believed: a level that is
//!   short of texels is refused, or completed by [`encode_opaque`] within what a
//!   card takes. Nothing is read or written beyond what is given.
//!
//! # How
//!
//! A block of BC7 has one of eight *modes*. A mode shares the 128 bits out
//! between the two endpoints of a *line* through the colours, the *index* of each
//! texel, that is its place on the line, and, in most modes, a *partition* that
//! gives two or three lines their texels, or a channel stored *apart* with
//! indices of its own. Few of these forms suit a given block, and there are
//! hundreds of them; the work is to know which without making them.
//!
//! 1. `encode` takes the blocks 64 at a time. The `first_look` at them writes the
//!    easy ones, three in four of the opaque blocks that have several colours: one
//!    line, from dark to light. Those of one texel, and those of one colour under a
//!    varying alpha (`one_colour`), have forms of their own, exact most of the time.
//! 2. The others get one line where they spread the most (`one_line`), the better of
//!    two forms when their alpha varies too (`with_alpha`), and their exact error.
//!    For most of them that is all.
//! 3. The rest wait in queues until 64 of them are there. `foretell` computes
//!    from sums what each of the other forms would leave, for several blocks at
//!    once; `opaque` and `with_alpha` make the most promising ones (`forms`,
//!    `fit`) and keep the best.
//! 4. The errors being exact, the blocks that the rule still finds *off* are counted
//!    as they are made. A texture that has to stay RGBA8 is given up as soon as that
//!    is sure: the levels that can say so go first, the smallest of them before the
//!    others.
//!
//! The kernels are written once, for eight blocks side by side and any set of
//! instructions (`wide`), and compiled for each (`processor`).
#![allow(clippy::needless_range_loop, reason = "the kernels go through several arrays by the same index")]

mod bits;
mod chain;
mod decode;
mod encode;
mod first_look;
mod fit;
mod fit_channel;
mod foretell;
mod forms;
mod level;
mod line_format;
#[cfg(any(target_arch = "aarch64", test))]
mod neon;
mod one_colour;
mod one_line;
mod opaque;
mod parts;
mod processor;
mod rule;
mod tables;
#[cfg(test)]
mod tests;
mod texels;
mod wide;
mod with_alpha;

pub use chain::{Chain, encode_chain, encode_into, encode_opaque, level_size};
pub use decode::decode_level;
pub use level::Level;
pub use parts::{Part, encode_parts};

/// The memory that an encoder works in, some 40 KB, one for each thread: for the caller to put where it has room for that, and to
/// use again from call to call. Between two calls it has 200 KB more at the most, during one 24 bytes a block. It holds nothing
/// else: what a call gives never depends on the ones before.
pub struct Keep {
    queues: encode::Queues,
}

impl Default for Keep {
    fn default() -> Self {
        Keep {
            queues: encode::Queues::new(),
        }
    }
}

// SAFETY: the pointers in there are written before they are read in each call, and nobody else sees them: between two calls it
// is memory like any other.
unsafe impl Send for Keep {}
// SAFETY: as above; and nothing can be done with a shared one.
unsafe impl Sync for Keep {}

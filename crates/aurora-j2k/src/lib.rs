//! JPEG 2000 for the textures of the world: from the bytes of a file, whole, cut or damaged, to its pixels, their mips and their BC7
//! blocks; and from pixels to a file. Any file of Part 1 of the standard (ISO/IEC 15444-1), by this crate and `aurora-bc7` alone.
//!
//! What it is for, and where:
//! - [`workshop`]: the textures of a scene, by all the threads that the caller lends;
//! - [`record`]: what a cache keeps of a texture, from which the workshop makes it again 3.6 times sooner than from its file at full size,
//!   16 times at 1/8;
//! - [`early`]: which picture the first bytes of a file already give, while the rest is on its way;
//! - [`one_picture`]: one picture on one thread, with the proof that its file is whole;
//! - [`encode`]: a file from pixels;
//! - [`picture`]: what they all speak of: levels, alpha, limits, errors.
//!
//! How a file becomes pixels: `codestream` reads its headers. `file` finds the blocks of the files that textures are, and `bands` puts
//! their samples together, strip by strip (wavelets, colours, mips); `general` does both for any other file, and for a damaged one. In
//! between, the blocks are decoded: many side by side in vectors (`lanes`), or one at a time (`single`). `samples` packs what a block
//! decoder gave, for the records.
//!
//! Every loop that counts has a form for each kind of processor, chosen while the program runs (`processor`), and one without any
//! instruction of its own: they all give the same bytes.
#![warn(clippy::undocumented_unsafe_blocks)]

pub mod early;
pub mod encode;
pub mod one_picture;
pub mod picture;
pub mod record;
pub mod workshop;

mod bands;
mod block;
mod codestream;
mod file;
mod general;
mod lanes;
mod memory;
#[cfg(any(target_arch = "aarch64", test))]
#[path = "../../aurora-bc7/src/neon.rs"]
mod neon;
mod processor;
mod samples;
mod single;
mod states;
#[cfg(test)]
mod witness;

pub use bands::Class;
pub use general::Made;

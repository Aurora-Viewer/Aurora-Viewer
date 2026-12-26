//! JPEG 2000 for the textures of the world: from the bytes of a file to its pixels, and from pixels to a file. Any file of Part 1 of the
//! standard (ISO/IEC 15444-1), by this crate and `aurora-bc7` alone.
//!
//! It comes in four parts, each in its pull request. The first one decodes the blocks of a file: many side by side in vectors (`lanes`),
//! or one at a time (`single`). `memory` is where a picture is made.
//!
//! Every loop that counts has a form for each kind of processor, chosen while the program runs (`processor`), and one without any
//! instruction of its own: they all give the same bytes.
#![warn(clippy::undocumented_unsafe_blocks)]
#![allow(dead_code, unused_imports, reason = "what uses them comes with the next pull request")]

mod block;
mod lanes;
mod memory;
mod processor;
mod single;
mod states;
#[cfg(test)]
mod witness;

// (its blocks are made by the last part)
use aurora_bc7 as _;

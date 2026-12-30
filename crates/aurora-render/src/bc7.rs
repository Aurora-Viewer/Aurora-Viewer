//! BC7 compression of the textures: an RGBA8 mip chain becomes blocks of 4×4
//! texels — a quarter of the video memory, and of the copy to the GPU — when
//! the texture comes out of it unharmed. The encoder and the reader are
//! Aurora's own (`aurora_bc7`), as fast as each processor allows and with the
//! same bytes on all of them.
//!
//! Every level of 64 whole blocks or more is compared with its source: with
//! too many blocks off, the texture stays RGBA8. With alpha, the texels at an
//! end of alpha (0 or 255) are exact on top of that, in every block, and a
//! block just under opaque stays under: a mask cutoff at an end turns the
//! smallest error there into holes or specks. Without alpha, every block
//! decodes at alpha 255 for the same reason.
//!
//! The textures of the scene are compressed where they are decoded, strip
//! after strip (the viewer's `scene/texture_arrival.rs`); whole chains are
//! made here, for the far terrain (blocks whatever they lose,
//! [`encode_opaque`]) and the tests. What the encoder gives on a folder of
//! textures: `cargo run --release -p aurora-render --example bc7_check --
//! <folder>`.

pub use aurora_bc7::{Chain, decode_level, encode_chain, encode_opaque};

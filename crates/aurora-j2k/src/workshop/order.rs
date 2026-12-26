//! What the caller asks for: a texture, in a size, and what is wanted of it.

use std::sync::Arc;

/// The bytes of a file, or of what the caller has kept of one. They are shared: an `Arc<Vec<u8>>` becomes one by itself. The workshop keeps
/// them until the texture is refused, or until the `Made` that it gives is dropped.
pub type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// What the caller wants of a texture. (With `..Want::default()`, what is added here one day changes nothing for him.)
#[derive(Clone, Copy, Debug)]
pub struct Want {
    /// BC7 blocks beside the RGBA8 levels, unless they harm the texture.
    pub bc7: bool,
    /// For a texture whose alphas are nearly all 0 or 255: the alpha test whose share of texels every level must keep.
    pub cutoff: Option<u8>,
    /// A picture of one colour may be given as 4 x 4 texels.
    pub small_flat: bool,
    /// Somebody looks at it: as soon as possible, though the others then take a little longer. For the few that are in front of the camera;
    /// the order of the source does for the rest.
    pub soon: bool,
    /// A record beside the picture (`Made::record`), which gives that picture again, and the smaller ones.
    pub record: bool,
}

impl Default for Want {
    fn default() -> Self {
        Want {
            bc7: true,
            cutoff: Some(128),
            small_flat: false,
            soon: false,
            record: false,
        }
    }
}

/// A texture to make, from its file, whole or cut, or from its record.
#[derive(Clone)]
pub struct Order {
    pub bytes: Bytes,
    /// How many times it is halved.
    pub discard: u32,
    pub want: Want,
    /// The record that an earlier picture of the same file has left, and how many of its bytes that one was made from
    /// ([`Order::after_part`]).
    pub earlier: Option<(Bytes, usize)>,
}

impl Order {
    pub fn new(bytes: Bytes, discard: u32) -> Order {
        Order {
            bytes,
            discard,
            want: Want::default(),
            earlier: None,
        }
    }

    /// A picture was made before from the first `bytes` bytes of this file, and has left this record: the blocks that were whole there are
    /// not decoded again. The same picture comes out, with the same record, sooner.
    ///
    /// Measured in December 2026 on textures of 1024 x 1024 without BC7, by turns: full size after half size takes 1.26 times less time on
    /// one thread, 1.18 with 22 workers; half size after a quarter 1.12 and 1.05; below, and two sizes apart, nothing is won and nothing
    /// lost.
    ///
    /// That the record is of this file, and of so many bytes of it, is the caller's word. One of another file is seen in nearly every case,
    /// and then counts for nothing: its headers are others, or the bit-planes of a block. (Of 42,206 pairs of textures of one size none was
    /// taken for the other from half size to full size, nor from a quarter to half size; 86 were from 1/32 to 1/16, where blocks are few.)
    /// So is a number of bytes that would have made another resolution whole. Where that is not seen, or where bytes of the record were
    /// damaged since then, the picture is wrong, and nothing worse.
    pub fn after_part(self, record: Bytes, bytes: usize) -> Order {
        Order {
            earlier: Some((record, bytes)),
            ..self
        }
    }
}

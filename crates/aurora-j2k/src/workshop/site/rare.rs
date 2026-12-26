//! The decoder of the files that are not for the fast path.

use crate::block::Blocks;
use crate::general;
use crate::one_picture::block_machine;

/// With its block machine. (A new one for each worker that comes takes five to ten times as long as a small picture of that kind.)
pub struct Rare {
    pub decoder: general::Decoder,
    pub machine: Box<dyn Blocks + Send>,
}

impl Default for Rare {
    fn default() -> Rare {
        Rare {
            decoder: general::Decoder::default(),
            machine: block_machine(),
        }
    }
}

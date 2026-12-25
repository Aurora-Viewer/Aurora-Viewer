//! What a thread works with, from one texture to the next.

use super::machines::Machines;
use super::stock::{Cells, Stock};
use crate::bands::{Decoded, StripMaker};
use crate::memory::{Ground, Owned};
use crate::samples;
use crate::single;
use aurora_bc7::Keep;

pub struct Hand {
    pub machines: Machines,
    pub tools: Tools,
}

/// All of it, but the machines that ask for their blocks themselves.
pub struct Tools {
    pub stock: &'static Stock,
    /// The free cells that this thread has at hand.
    pub cells: Cells,
    /// For blocks one by one.
    pub one: single::Decoder,
    /// For the blocks of the records, and for the form of the last one that went to one.
    pub reader: samples::Reader,
    pub form: Vec<u8>,
    /// For the strips, and the texture that they are of ([`Site::id`](super::site::Site::id)).
    pub strips: StripMaker,
    pub strips_of: u64,
    pub decoded: Vec<Decoded>,
    /// For the BC7 blocks. (The memory of the encoder is too large for the stack of a thread.)
    pub keep: Owned<Keep>,
}

impl Hand {
    pub fn new(stock: &'static Stock) -> Hand {
        Hand {
            machines: Machines::new(),
            tools: Tools::new(stock),
        }
    }
}

impl Tools {
    pub fn new(stock: &'static Stock) -> Tools {
        Tools {
            stock,
            cells: stock.cells(),
            one: single::Decoder::new(),
            reader: samples::Reader::default(),
            form: Vec::new(),
            strips: StripMaker::default(),
            strips_of: 0,
            decoded: Vec::new(),
            keep: Ground::new(Ground::room::<Keep>(1)).put(Keep::default()),
        }
    }
}

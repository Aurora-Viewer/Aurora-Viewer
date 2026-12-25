//! The numbers of a marker segment, one after the other, the high byte first.

use crate::picture::Error::{self, Damaged};

/// What is left to read of a segment.
pub struct Fields<'a>(pub &'a [u8]);

impl<'a> Fields<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn take<const COUNT: usize>(&mut self) -> Result<[u8; COUNT], Error> {
        let (bytes, rest) = self.0.split_first_chunk().ok_or(Damaged("a marker segment that is cut"))?;
        self.0 = rest;
        Ok(*bytes)
    }

    pub fn u8(&mut self) -> Result<u8, Error> {
        self.take().map(u8::from_be_bytes)
    }

    pub fn u16(&mut self) -> Result<u16, Error> {
        self.take().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        self.take().map(u32::from_be_bytes)
    }

    /// The number of a component, in a codestream that has `count` of them: one byte below 257 components, two from there on.
    pub fn component(&mut self, count: usize) -> Result<u32, Error> {
        if count < 257 {
            self.u8().map(u32::from)
        } else {
            self.u16().map(u32::from)
        }
    }

    /// The next `count` bytes, or as many as there are.
    pub fn up_to(&mut self, count: usize) -> &'a [u8] {
        let (bytes, rest) = self.0.split_at(count.min(self.0.len()));
        self.0 = rest;
        bytes
    }
}

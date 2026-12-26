//! What the workshop gives: a texture, and what it leaves for the next time.

use super::held::Held;
use crate::bands::Class;
use crate::picture::Mip;
use std::fmt;
use std::ops::Deref;

/// A texture that is ready. It has its own memory, which serves for another one once this is dropped. The bytes that it was made from stay
/// until then too.
pub struct Made(Held);

impl Made {
    /// `site`: a texture that is over, and whole.
    pub(super) fn new(site: Held) -> Made {
        Made(site)
    }

    pub fn picture(&self) -> Picture<'_> {
        self.0.picture().expect("a texture is given once it is whole")
    }

    /// Its record, once, if one was asked for (`Want::record`). It outlives the picture. There is none, `None`, of a texture that came
    /// from its record, of one that the general decoder has made (a rare file, or one that the fast path has tripped over), or of one whose
    /// samples are too large for a record, or for a smaller size that would be made from it.
    pub fn record(&mut self) -> Option<Record> {
        self.0.take_record()
    }
}

impl fmt::Debug for Made {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Made({:?})", self.picture().levels[0])
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Picture<'a> {
    pub levels: &'a [Mip],
    /// RGBA8, the levels one after the other (`Mip::start`).
    pub pixels: &'a [u8],
    /// BC7, the levels one after the other, if the texture may go to the graphics card that way.
    pub packed: Option<&'a [u8]>,
    pub alpha: Class,
    /// The file has an alpha channel, whatever it holds.
    pub has_alpha_channel: bool,
    /// How many times it is halved: as many as were asked for, or as the file has levels.
    pub discard: u32,
    /// Every byte that counts at this size was there. That may be so for a file that is cut, too.
    pub is_complete: bool,
    pub one_colour: Option<[u8; 4]>,
}

/// What a texture leaves for the caller's cache: bytes to give back in an `Order`, all of them, or the first
/// [`useful`](crate::record::useful) ones.
pub struct Record(Vec<u8>);

impl Record {
    pub(super) fn new(bytes: Vec<u8>) -> Record {
        Record(bytes)
    }

    /// The bytes themselves: nothing is copied.
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}

impl Deref for Record {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for Record {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Record({} bytes)", self.len())
    }
}

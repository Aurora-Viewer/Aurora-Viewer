//! One picture on one thread: a thumbnail, an import, an export to check. And which path a file takes, here and in the workshop.
//!
//! There are two. The fast one (`file`, then `bands`) knows the files that textures are: one tile at the origin, 8 bits, blocks of 64 x 64
//! in the common style; and it takes their headers at their word. The general one (`general`) reads any file and puts right what is
//! damaged: it has the last word on all that the fast one refuses.

#[cfg(test)]
mod tests;

use crate::bands::{self, Work};
use crate::block::Blocks;
use crate::codestream::Codestream;
use crate::file::Texture;
use crate::general::{self, Made, Want};
use crate::lanes::Lanes;
use crate::picture::{self, Error, Limits};
use crate::record::Start;
use crate::single;

/// Bytes that the headers may take for the fast path: far more than those of a texture do, and far less than what is always allowed
/// besides the pixels ([`Limits::bytes`]). The other path has the caller's limits for them.
const HEADERS: usize = 1 << 20;

/// The headers of `file`, if the fast path takes it: `texture` has then read its packets, for a picture halved `discard` times.
pub(crate) fn on_fast_path(file: &[u8], discard: u32, texture: &mut Texture) -> Option<Codestream> {
    let headers = Codestream::read_within(file, HEADERS).ok()?;
    texture.read(file, &headers, discard as usize).ok()?;
    // (packets that make sense but do not end where their tile does: a byte of their headers is damaged, unless the file is cut)
    (!headers.is_whole || texture.is_full()).then_some(headers)
}

/// The block machine of a thread that has whole lists of blocks: the lanes, which leave short lists to `single`, where the processor has
/// them.
pub(crate) fn block_machine() -> Box<dyn Blocks + Send> {
    match Lanes::new() {
        Some(lanes) => Box::new(lanes),
        None => Box::new(single::Decoder::new()),
    }
}

/// A decoder for a thread that has one picture to make. It keeps its memory, a few megabytes, from one picture to the next.
pub struct Decoder {
    machine: Box<dyn Blocks + Send>,
    texture: Texture,
    work: Work,
    general: general::Decoder,
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder {
            machine: block_machine(),
            texture: Texture::default(),
            work: Work::default(),
            general: general::Decoder::default(),
        }
    }
}

impl Decoder {
    /// The picture of `file`, `discard` times halved, in RGBA8: rows from top to bottom, without mips. With it, whether the file is whole
    /// ([`Made::is_complete`]): the proof costs a hundredth of the time of the picture.
    pub fn picture(&mut self, file: &[u8], discard: u32, limits: &Limits) -> Result<(Made, Vec<u8>), Error> {
        picture::begin();
        if Start::marks_any(file) {
            return Err(Error::Damaged("a record, not a file"));
        }
        let mut pixels = Vec::new();
        let made = match self.by_fast_path(file, discard, limits, &mut pixels) {
            Some(made) => made,
            None => {
                let want = Want { mips: false, proof: true };
                self.general.decode(file, discard, want, limits, &mut *self.machine, &mut pixels)?
            }
        };
        Ok((made, pixels))
    }

    /// `None`: it is for the general path.
    fn by_fast_path(&mut self, file: &[u8], discard: u32, limits: &Limits, pixels: &mut Vec<u8>) -> Option<Made> {
        let texture = &mut self.texture;
        let headers = on_fast_path(file, discard, texture)?;
        // (this path makes the mips on its way, wanted or not: a picture that is within the limits without them is for the other one)
        limits
            .allow(texture.width() as u64, texture.height() as u64, texture.size() as u64)
            .ok()?;
        let alpha = bands::picture(texture, file, &mut *self.machine, &mut self.work, pixels).ok()?;
        let picture = texture.levels()[0];
        // (their memory stays)
        pixels.truncate(picture.bytes());
        let has_enough = texture.is_complete();
        Some(Made {
            levels: vec![picture],
            discard: texture.discard() as u32,
            components: texture.components(),
            alpha,
            is_lossless: texture.is_lossless(),
            has_enough,
            is_complete: has_enough && self.general.is_whole(file, &headers, limits.room(texture.size())),
        })
    }
}

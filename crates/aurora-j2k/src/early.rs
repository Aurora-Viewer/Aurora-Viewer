//! What the first bytes of a file are worth: at which size to decode a texture
//! that is still arriving, and when to decode it again.
//!
//! The reference viewers show the size that the bytes held are enough for, and
//! let the card enlarge it. The bytes hold far more: the quality layers that
//! begin nearly every file of the grid describe all its sizes at once. The
//! same 16 KB of a 1024 x 1024 texture, against the finished picture, give
//! 24.1 dB as an eighth of its size, enlarged, and 32.0 dB decoded at full
//! size (medians of 210 files, December 2026). So a texture is decoded at the
//! size that the screen asks for from its first bytes on, as long as no byte
//! has too many pixels to describe.
//!
//! Nothing is decoded here: this module holds the rule, and a few numbers of the
//! headers that it needs.

use crate::codestream::{Codestream, Progression, Tile};
use crate::record::Start;

/// Pixels that a byte may have to describe. Measured against the picture that
/// the reference viewers show of the same bytes, on 525 files cut at 16 lengths
/// from 2 100 bytes up, for the six sizes that a screen may ask for (28 920
/// cases, December 2026):
///
/// | pixels a byte | better by (median) | worst case | pixels to decode |
/// |---|---|---|---|
/// | 64 | 10.4 dB | -0.32 dB, on a picture at 52 dB | x 11.4 |
/// | 8 | 7.7 dB | -0.32 dB | x 5.3 |
pub const SPREAD: u32 = 64;
/// The same while other textures wait for a decode: half of the pixels on
/// average, and most of the gain.
pub const SPREAD_BUSY: u32 = 8;

/// Bytes below which a finer size is not sure to be better: the first layer of
/// a usual file ends just past them.
const LEAST: usize = 2_000;
/// Where the first layer of a usual file ends. The next ones end near 8 200,
/// 32 600, 130 200... bytes, whatever the size of the picture: each time four
/// times as far, less 200.
const FIRST_LAYER: usize = 2_100;
/// Bytes that hold the headers of a usual file: 368 at most in 695 textures
/// (December 2026).
const HEADERS: usize = 512;

/// What the headers of a file say of the way in which its picture comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    width: u32,
    height: u32,
    /// Times that every one of its components can be halved.
    levels: u8,
    /// It has the 5/3 wavelet: it is meant to be exact, and several times
    /// longer than the others.
    lossless: bool,
    sequence: Sequence,
}

/// What comes first in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sequence {
    /// The whole picture, better and better: one quality layer after the other.
    Layers,
    /// The whole picture, larger and larger: one size after the other. So does a
    /// file of one or two layers, whatever it says first.
    Sizes,
    /// One place, one colour or one tile after the other: the first bytes leave
    /// whole parts of the picture out.
    Places,
}

/// What to do with the bytes held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Show {
    /// The size to decode now, in halvings of the full one.
    pub discard: u8,
    /// How many bytes make the picture worth decoding again; `usize::MAX`: none,
    /// this one is the last.
    pub again: usize,
}

impl File {
    /// Reads the headers of a file from its first bytes. `None` if they are not
    /// those of a file, or stop before its first tile.
    ///
    /// It looks no further than they go: the packets of a file that is still
    /// coming would be searched for the header of another tile-part, which took
    /// 22 us when 130 KB were there, and a caller asks again at each piece.
    pub fn read(bytes: &[u8]) -> Option<File> {
        if Start::marks_any(bytes) {
            return None;
        }
        let mut most = HEADERS;
        loop {
            let start = &bytes[..most.min(bytes.len())];
            let stream = Codestream::read(start);
            if start.len() == bytes.len() || stream.as_ref().is_ok_and(|stream| stream.first_tile().is_some()) {
                return File::of(&stream.ok()?);
            }
            most = most.saturating_mul(4);
        }
    }

    fn of(stream: &Codestream) -> Option<File> {
        // (the header of the first tile may still be cut: it hardly ever changes
        // anything)
        let unknown = Tile::default();
        let settings = stream.settings(stream.tiles.get(&0).unwrap_or(&unknown));
        let codings = (0..stream.grid.components.len()).map(|component| settings.coding(component as u32));
        let levels = codings.filter_map(|coding| Some(coding.ok()?.levels)).min()?;
        let packaging = settings.packaging().ok()?;
        // LRCP, RLCP and RPCL: a layer or a size first; the others go by places
        // or by components
        let sequence = match packaging.progression {
            _ if stream.grid.tile_count() > 1 || !settings.stretches().is_empty() => Sequence::Places,
            Progression::Lrcp if packaging.layers > 2 => Sequence::Layers,
            Progression::Lrcp | Progression::Rlcp | Progression::Rpcl => Sequence::Sizes,
            Progression::Pcrl | Progression::Cprl => Sequence::Places,
        };
        let (columns, rows) = &stream.grid.picture;
        Some(File {
            width: (columns.end - columns.start) as u32,
            height: (rows.end - rows.start) as u32,
            levels: levels as u8,
            lossless: settings.coding(0).ok()?.is_reversible,
            sequence,
        })
    }

    /// Bytes that finish the size `wanted`, in halvings; `usize::MAX` for the
    /// whole file, however long. `usual`: those that the reference viewers ask
    /// for, and stop at.
    ///
    /// They do for a usual file. One that is meant to be exact, or that has no
    /// layers, needs four times as many: stopped there it stays blurred for good
    /// (a 1024 x 1024 at a quarter of its size, with 45 KB: median 30 dB, worst
    /// 22). One that comes place by place needs them all.
    pub fn enough(&self, wanted: u8, usual: usize) -> usize {
        match self.sequence {
            _ if wanted == 0 => usize::MAX,
            Sequence::Places => usize::MAX,
            Sequence::Layers if !self.lossless => usual,
            _ => usual.saturating_mul(4),
        }
    }

    fn pixels(&self, discard: u8) -> u64 {
        let side = |full: u32| u64::from(full).div_ceil(1 << discard);
        side(self.width) * side(self.height)
    }
}

/// At which size to decode the first `held` bytes of a file, when the screen asks
/// for the size `wanted` (in halvings), and from how many bytes on to decode it
/// again. `enough`: the bytes that finish that size ([`File::enough`]); `spread`:
/// [`SPREAD`] or [`SPREAD_BUSY`].
///
/// `None` when nothing true can be shown yet: these bytes say too little, or leave
/// parts of the picture out. The size is never finer than the wanted one.
///
/// A picture made before `enough` bytes is provisional, even at the wanted size: a
/// caller that only remembers the size of what it shows would take it for
/// finished, and a cache that keeps it would show it blurred for good.
pub fn show(file: &File, held: usize, wanted: u8, enough: usize, spread: u32) -> Option<Show> {
    let wanted = wanted.min(file.levels);
    if held >= enough {
        return Some(Show {
            discard: wanted,
            again: usize::MAX,
        });
    }
    if held < LEAST {
        return None;
    }
    // the pixels that the bytes held can describe, and the bytes that will say
    // much more than they do
    let (reach, again) = match file.sequence {
        Sequence::Places => return None,
        // between the ends of two layers the bytes bring almost nothing (0.6 dB
        // from 8 to 16 KB, as from 32 to 64), the end of one 3 to 6 dB
        Sequence::Layers => (
            (held as u64).saturating_mul(spread.into()),
            std::iter::successors(Some(FIRST_LAYER), |end| end.checked_mul(4)?.checked_sub(200))
                .find(|&end| end > held.saturating_add(held / 2)),
        ),
        // the sizes come one after the other, at about a byte a pixel: with a
        // third of that the size below is whole, and this one has begun
        Sequence::Sizes => ((held as u64).saturating_mul(3), held.checked_mul(2)),
    };
    let discard = (wanted..file.levels)
        .find(|&discard| file.pixels(discard) <= reach)
        .unwrap_or(file.levels);
    let again = again.unwrap_or(usize::MAX);
    Some(Show {
        discard,
        // (one more picture just before the finished one is not worth its time)
        again: if again >= enough - enough / 3 { enough } else { again },
    })
}

#[cfg(test)]
mod tests;

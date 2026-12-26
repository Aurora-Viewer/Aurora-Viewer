// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/lltexturefetch.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A texture is shown at the size that the screen asks from its first bytes
//! on. The quality layers that begin a file describe every size at once: the
//! same 16 KB of a 1024 x 1024 give 24 dB as the eighth of its size that they
//! are enough for, enlarged by the card, and 32 dB decoded at full size
//! (medians of 210 files). So the bytes held tell at which size it is
//! worth decoding them. Such a picture is provisional: made again once enough
//! more came, and never written to the disk cache. Only a texture whose rest
//! is late gets one ([`Moment::late`]), and one that already shows something,
//! only from a worker at rest ([`Moment::rests`]).
//!
//! `AURORA_TEXTURE_EARLY=0`, to compare: the level that the bytes are enough
//! for, as in the reference viewers.

use aurora_assets::{J2kInfo, bytes_for_discard, j2k::MAX_DISCARD_LEVEL};

/// `Picture::from` of the picture that a level ends with.
pub const FINISHED: usize = usize::MAX;

/// A picture of a texture: its discard level, and the bytes of the file it
/// was made from ([`FINISHED`]: as many as that level needs).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Picture {
    pub level: u8,
    pub from: usize,
}

impl Picture {
    pub fn finished(level: u8) -> Self {
        Self { level, from: FINISHED }
    }

    /// In one word, for the threads that share it; 0 is no picture.
    pub fn to_word(picture: Option<Self>) -> u64 {
        picture.map_or(0, |p| ((u64::from(p.level) + 1) << 56) | (p.from as u64).min(Self::ALL))
    }

    pub fn from_word(word: u64) -> Option<Self> {
        let level = (word >> 56).checked_sub(1)? as u8;
        let from = match word & Self::ALL {
            Self::ALL => FINISHED,
            from => from as usize,
        };
        Some(Self { level, from })
    }

    /// [`FINISHED`] in the word.
    const ALL: u64 = (1 << 56) - 1;

    /// Finer than the one shown, or as fine and made from more bytes.
    pub fn beats(self, shown: Option<Picture>) -> bool {
        shown.is_none_or(|shown| self.level < shown.level || (self.level == shown.level && self.from > shown.from))
    }
}

pub fn on() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("AURORA_TEXTURE_EARLY").as_deref() != Ok("0"));
    *ON
}

/// The moment at which a picture is chosen.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    /// Others wait for a decode: half of the pixels, and most of the gain.
    pub busy: bool,
    /// What is missing takes a while to come. Else its picture is the first
    /// one made: a provisional one would go before anybody sees it, and it
    /// takes a worker and a page of the card like any other (a third of the
    /// decoding time of a visit to busy regions, for pictures that stayed 40
    /// to 90 ms).
    pub late: bool,
    /// A worker has nothing to do. A provisional picture of a texture that
    /// already shows something is worth no more than that: it brings the finer
    /// one 0.15 s sooner, and on the grid they took a seventh of the decoding
    /// time of an arrival, nearly all of it while every worker was busy.
    pub rests: bool,
}

/// What is held of a file.
pub struct Held<'a> {
    file: aurora_j2k::early::File,
    info: &'a J2kInfo,
    len: usize,
    complete: bool,
}

impl<'a> Held<'a> {
    /// `len` bytes of a file, which begin with `head`. None: headers that
    /// cannot be read, left to the usual rule and to the decoder's refusal.
    pub fn of(info: &'a J2kInfo, head: &[u8], len: usize, complete: bool) -> Option<Self> {
        Some(Self {
            file: aurora_j2k::early::File::read(head)?,
            info,
            len,
            complete,
        })
    }

    /// Bytes that finish the level `want`: those that the reference viewers
    /// ask for, and more for a lossless file or one without layers, which
    /// stays blurred for good when it is stopped there.
    pub fn needed(&self, want: u8) -> usize {
        // (past its last halving, a file gives its smallest size again, even
        // with all its bytes. Its tile may have fewer than its header says.)
        let all = aurora_j2k::early::show(&self.file, usize::MAX, want, usize::MAX, aurora_j2k::early::SPREAD);
        let want = all.map_or(want, |all| all.discard);
        // full resolution: the whole file (LLTextureFetch::createRequest),
        // the size estimate would miss the last quality layers
        if want == 0 {
            return usize::MAX;
        }
        self.file.enough(want, bytes_for_discard(self.info, want))
    }

    /// The picture shown is worth the one that the level `want` ends with.
    pub fn serves(&self, shown: Picture, want: u8) -> bool {
        shown.level <= want && (shown.from == FINISHED || shown.from >= self.needed(want))
    }

    /// The picture to make now of a texture whose level `want` is wanted.
    /// None: these bytes give nothing better than what is `shown`, or what
    /// would replace it is on its way.
    pub fn next(&self, want: u8, shown: Option<Picture>, moment: Moment) -> Option<Picture> {
        if shown.is_some_and(|shown| self.serves(shown, want)) {
            return None;
        }
        // (one shown finer than wanted, before the camera went away, is made
        // again as fine: a coarser one never takes its place)
        let level = shown.map_or(want, |shown| shown.level.min(want));
        let made = if self.complete {
            Picture::finished(level)
        } else {
            let spread = if moment.busy {
                aurora_j2k::early::SPREAD_BUSY
            } else {
                aurora_j2k::early::SPREAD
            };
            let at = |held| aurora_j2k::early::show(&self.file, held, level, self.needed(level), spread);
            let now = at(self.len)?;
            // as fine as the one shown: only once enough more came
            if let Some(shown) = shown.filter(|shown| shown.level == now.discard) {
                let due = at(shown.from).map_or(0, |before| before.again);
                if self.len < due.min(self.needed(want)) {
                    return None;
                }
            }
            Picture {
                level: now.discard,
                from: if now.again == usize::MAX { FINISHED } else { self.len },
            }
        };
        let provisional = moment.late && (moment.rests || shown.is_none());
        (made.beats(shown) && (provisional || self.serves(made, want))).then_some(made)
    }
}

/// The bytes held of a file give its level `level` all that it shows: that
/// picture may be kept, or taken once for good. (The usual rule may stop
/// before that, at a lossless file above all.)
pub fn enough(info: &J2kInfo, data: &[u8], complete: bool, level: u8) -> bool {
    let needed = || {
        let held = Held::of(info, data, data.len(), complete);
        held.map_or_else(|| bytes_for_discard(info, level), |held| held.needed(level))
    };
    complete || (level > 0 && data.len() >= needed())
}

/// The finest level that these first bytes of a file, or all of them, finish
/// ([`enough`]).
pub fn finest(info: &J2kInfo, data: &[u8], complete: bool) -> Option<u8> {
    if complete {
        return Some(0);
    }
    let held = Held::of(info, data, data.len(), false)?;
    (1..=info.levels.min(MAX_DISCARD_LEVEL)).find(|&level| held.needed(level) <= data.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The headers of a square file of six quality layers (five levels, 9/7
    /// or 5/3), then zeros up to `len` bytes.
    fn file(side: u32, reversible: bool, len: usize) -> (J2kInfo, Vec<u8>) {
        halved((5, 5), side, reversible, len)
    }

    /// The same with these levels: those that its header says, those of its
    /// only tile.
    fn halved((header, tile): (u8, u8), side: u32, reversible: bool, len: usize) -> (J2kInfo, Vec<u8>) {
        let style = |levels| [0xff, 0x52, 0, 12, 0, 0, 0, 6, 1, levels, 4, 4, 0, u8::from(reversible)];
        let mut b = vec![0xff, 0x4f, 0xff, 0x51, 0, 47, 0, 0];
        for v in [side, side, 0, 0, side, side, 0, 0] {
            b.extend(v.to_be_bytes());
        }
        b.extend([0, 3, 7, 1, 1, 7, 1, 1, 7, 1, 1]);
        b.extend(style(header));
        b.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1]);
        b.extend(style(tile));
        b.extend([0xff, 0x93]);
        b.resize(len.max(b.len()), 0);
        let info = aurora_assets::j2k_info(&b).expect("headers of a file");
        assert_eq!((info.width, info.levels), (side, header));
        (info, b)
    }

    /// The rest is late: others wait for a decode, or not.
    const FREE: Moment = Moment {
        busy: false,
        late: true,
        rests: true,
    };
    const BUSY: Moment = Moment { busy: true, ..FREE };
    /// It is late, and every worker has something to do.
    const FULL: Moment = Moment { rests: false, ..FREE };
    /// It comes soon.
    const SOON: Moment = Moment { late: false, ..FREE };

    fn next(len: usize, want: u8, shown: Option<Picture>, moment: Moment) -> Option<Picture> {
        let (info, data) = file(1024, false, len);
        Held::of(&info, &data, data.len(), false).unwrap().next(want, shown, moment)
    }

    #[test]
    fn a_picture_fits_a_word() {
        let some = |level, from| Some(Picture { level, from });
        for picture in [
            None,
            some(0, 0),
            some(0, FINISHED),
            some(5, 20_000),
            some(31, 1),
            some(254, FINISHED),
        ] {
            assert_eq!(Picture::from_word(Picture::to_word(picture)), picture);
        }
    }

    #[test]
    fn the_first_bytes_show_a_texture_at_the_size_wanted() {
        // 16 KB of a 1024: a byte for 64 pixels
        assert_eq!(next(16_384, 0, None, FREE), Some(Picture { level: 0, from: 16_384 }));
        // others wait: larger pixels
        assert_eq!(next(16_384, 0, None, BUSY), Some(Picture { level: 2, from: 16_384 }));
        // enough for the level wanted: that is its last picture
        assert_eq!(next(45_656, 2, None, FREE), Some(Picture::finished(2)));
        // too little to say anything
        assert_eq!(next(700, 0, None, FREE), None);
    }

    #[test]
    fn nothing_is_made_that_the_rest_replaces_at_once() {
        assert_eq!(next(16_384, 0, None, SOON), None);
        assert_eq!(next(45_656, 0, Some(Picture::finished(2)), SOON), None);
        // the last one of the level wanted, and one that is worth it
        assert_eq!(next(45_656, 2, None, SOON), Some(Picture::finished(2)));
        let shown = Picture { level: 0, from: 16_384 };
        assert_eq!(next(45_656, 2, Some(shown), SOON), Some(Picture { level: 0, from: 45_656 }));
    }

    #[test]
    fn with_every_worker_busy_what_shows_something_waits_for_its_rest() {
        let quarter = Some(Picture::finished(2));
        assert_eq!(next(45_656, 0, quarter, FREE), Some(Picture { level: 0, from: 45_656 }));
        assert_eq!(next(45_656, 0, quarter, FULL), None);
        // what shows nothing never does, and no last picture either
        assert_eq!(next(16_384, 0, None, FULL), next(16_384, 0, None, FREE));
        let blurred = Some(Picture { level: 2, from: 16_384 });
        assert_eq!(next(45_656, 2, blurred, FULL), Some(Picture::finished(2)));
    }

    #[test]
    fn a_picture_is_made_again_once_enough_more_came_and_at_its_end() {
        let shown = Picture { level: 0, from: 16_384 };
        // the third layer ends near 32 KB
        assert_eq!(next(20_000, 0, Some(shown), FREE), None);
        assert_eq!(next(45_656, 0, Some(shown), FREE), Some(Picture { level: 0, from: 45_656 }));
        let (info, data) = file(1024, false, 45_656);
        let whole = Held::of(&info, &data, data.len(), true).unwrap();
        assert_eq!(whole.next(0, Some(shown), FREE), Some(Picture::finished(0)));
        assert_eq!(whole.next(0, Some(Picture::finished(0)), FREE), None, "that was the last");
        // the camera comes closer: the bytes held have more to say at once
        assert_eq!(next(45_656, 2, Some(Picture::finished(2)), FREE), None);
        assert_eq!(
            next(45_656, 0, Some(Picture::finished(2)), FREE),
            Some(Picture { level: 0, from: 45_656 })
        );
    }

    #[test]
    fn a_picture_shown_finer_than_wanted_is_never_replaced_by_a_coarser_one() {
        let shown = Picture { level: 0, from: 16_384 };
        let (info, data) = file(1024, false, 45_656);
        let held = Held::of(&info, &data, data.len(), false).unwrap();
        // it does not show all that a quarter of its size ends with...
        assert!(!held.serves(shown, 2));
        let again = held.next(2, Some(shown), FREE).unwrap();
        assert_eq!(again, Picture { level: 0, from: 45_656 });
        // ... and now it does, without being its own last one
        assert!(held.serves(again, 2) && !held.serves(again, 1) && !held.serves(again, 0));
        assert_eq!(held.next(2, Some(again), FREE), None);
    }

    #[test]
    fn a_lossless_file_is_not_finished_at_the_bytes_of_a_lossy_one() {
        let usual = bytes_for_discard(&file(1024, false, 0).0, 2);
        let (info, data) = file(1024, true, usual);
        let held = Held::of(&info, &data, data.len(), false).unwrap();
        assert_eq!((held.needed(2), held.needed(0)), (4 * usual, usize::MAX));
        let first = held.next(2, None, FREE).unwrap();
        assert_eq!(first, Picture { level: 2, from: usual });
        assert!(!held.serves(first, 2));
        let (info, data) = file(1024, true, 4 * usual);
        let held = Held::of(&info, &data, data.len(), false).unwrap();
        assert_eq!(held.next(2, Some(first), FREE), Some(Picture::finished(2)));
    }

    #[test]
    fn a_picture_is_kept_only_when_its_bytes_finish_its_level() {
        for reversible in [false, true] {
            let (info, data) = file(1024, reversible, 400_000);
            let needed = Held::of(&info, &data, data.len(), false).unwrap().needed(2);
            assert!(!enough(&info, &data[..needed - 1], false, 2));
            assert!(enough(&info, &data[..needed], false, 2));
            // (the usual rule would have it kept blurred)
            let usual = bytes_for_discard(&info, 2);
            assert_eq!(enough(&info, &data[..usual], false, 2), !reversible);
            assert!(!enough(&info, &data, false, 0), "the size of a file is only guessed");
            assert!(enough(&info, &data, true, 0) && enough(&info, &data[..700], true, 5));
            // a file that is halved once has no picture as small as the others,
            // whatever its header says
            for levels in [(1, 1), (5, 1)] {
                let (info, data) = halved(levels, 1024, reversible, needed);
                assert!(!enough(&info, &data, false, 2) && finest(&info, &data, false).is_none());
            }
        }
    }

    #[test]
    fn whatever_the_bytes_the_last_picture_comes_and_none_is_made_twice() {
        let (info, data) = file(1024, false, 400_000);
        for (want, moment) in (0..=5).flat_map(|want| [FREE, BUSY, FULL, SOON].map(|moment| (want, moment))) {
            let mut shown = None;
            let mut made = 0;
            for len in (500..=data.len()).step_by(500) {
                let held = Held::of(&info, &data[..len], len, len == data.len()).unwrap();
                if let Some(picture) = held.next(want, shown, moment) {
                    assert!(picture.beats(shown) && picture.level >= want);
                    shown = Some(picture);
                    made += 1;
                    assert_eq!(held.next(want, shown, moment), None, "twice from the same bytes");
                }
                // (no texture waits for ever: the bytes that finish it do)
                assert!(len < held.needed(want) || shown.is_some_and(|shown| held.serves(shown, want)));
            }
            assert_eq!(shown, Some(Picture::finished(want)), "{want} {moment:?}");
            let most = if moment.late { 9 } else { 1 };
            assert!(made <= most, "{made} pictures for {want} {moment:?}");
        }
    }
}

//! One damaged byte of a header, put right by the packets.
//!
//! The packets of a tile are a chain of lengths: read with a wrong header, they soon say something impossible. The passes of a block end
//! where its bytes do, which no wrong length or number of passes achieves but by luck. And the bits that fill the last byte of a packet
//! header are zeros: COUNTED in December 2026 on the 282 214 of them in 695 textures, without an exception. The format has no checksum, but
//! these are as good as one: they judge any guess about a header, and guesses are cheap, for most of them fail at their first packet.
//!
//! What they prove is counted in bits ([`worth`]), for the bytes as they are and for each guess. A file is the best witness of itself: it
//! is read as it stands unless something in it is against it, and a guess must be worth more than what it says, by what luck would give to
//! so many guesses. Bytes too many or too few are against nothing: they were taken for a damage at first, and 166 sound pictures of 19 998
//! were lost that way for a few bytes too many at the end of a tile.
//!
//! COUNTED in December 2026 on 800 000 made-up files with a wrong byte: some 255 000 pictures are nearer to the right one than those of the
//! decoder that Aurora had until then, and 11 400 are further from it.

use super::any_block::{BlockDecoder, BlockShape, SegmentEnds};
use super::memory::{Full, held};
use super::packets::{Outcome, Packets, Request};
use super::purse::Purse;
use crate::codestream::{Codestream, SETTINGS, Suspect, Suspects};
use crate::picture::Error;
use std::ops::Range;

/// Steps that the blocks of one guess may take.
const LOOK: u64 = 1 << 17;
/// What a guess costs before anything is read, about the main header and about a packet header.
const MAIN_GUESS: u64 = 128;
const PACKET_GUESS: u64 = 32;
/// What a segment of a header costs each time: a file may have thousands of them, where the 695 textures have three to five.
const SEGMENT_STEPS: u64 = 32;
/// What each tile-part costs when they are read again.
const PART_STEPS: u64 = 64;

/// What a thing that no encoder writes takes away from the worth of a reading, in bits.
const FAULT: u32 = 8;
/// How many faults of a kind count: what an odd encoder does once, it does everywhere.
const FAULTS: u32 = 2;
/// What a guess must be worth beyond the bytes as they are, and beyond the number of guesses before it.
const MARGIN: u32 = 4;
/// Bytes that the passes of a cut piece may leave: no more than those of a whole one.
const UNREAD: usize = 3;
/// Thousandths of the codeword segments that hardly end where their bytes do: below that, as good as none.
const FEW: u32 = 10;
/// Most of the bytes of a main header are below that one.
const USUAL: u16 = 2;

/// What may be the right value of a damaged byte.
#[derive(Clone, Copy)]
struct Guess {
    place: usize,
    value: u8,
}

/// The guesses about the bytes of a main header that one wrong bit would explain.
fn one_bit<'a>(suspects: &'a [Suspect], file: &'a [u8]) -> impl Iterator<Item = Guess> + 'a {
    suspects.iter().flat_map(|suspect| {
        let (place, before) = (suspect.place, file[suspect.place]);
        let values = (0..8).map(move |bit| before ^ 1 << bit);
        values
            .filter(move |&value| suspect.may_be(value, before))
            .map(move |value| Guess { place, value })
    })
}

/// Those with one of `values`, each value in all the places before the next one.
fn any_value<'a>(suspects: &'a [Suspect], values: Range<u16>, file: &'a [u8]) -> impl Iterator<Item = Guess> + 'a {
    values.flat_map(move |value| {
        let value = value as u8;
        let may_be = move |suspect: &&Suspect| value != file[suspect.place] && suspect.may_be(value, file[suspect.place]);
        let place = |suspect: &Suspect| suspect.place;
        suspects.iter().filter(may_be).map(place).map(move |place| Guess { place, value })
    })
}

/// How the codeword segments of the blocks that the packets gave end, as far as `look` steps go; when `is_strict`, up to the first one that
/// ends wrong. `cut_block`: the block whose bytes stop too early, if there is one.
fn segment_ends(
    packets: &Packets,
    request: &Request,
    cut_block: Option<u32>,
    is_strict: bool,
    mut look: u64,
    purse: &mut Purse,
) -> SegmentEnds {
    let mut decoder = BlockDecoder::judge();
    purse.pay(packets.look_steps());
    // from the last one: what a wrong header spoils comes after it
    packets.blocks_backwards(|component, band, block| {
        let (width, height) = (usize::from(block.width), usize::from(block.height));
        // a sample costs something at each pass, even when a single byte says it all
        let steps = 16 + 8 * block.length as u64 + u64::from(block.passes) * (width * height) as u64 / 32;
        let Some(rest) = look.checked_sub(steps) else { return false };
        look = rest;
        purse.pay(steps);
        let shape = BlockShape {
            width,
            height,
            band: band.kind,
            style: component.style,
            planes: block.planes.into(),
            region_shift: component.region_shift,
            band_planes: band.planes,
        };
        let before = decoder.ends;
        let is_sound = decoder.decode(&shape, packets.bytes(request.file), packets.pieces(component.style, block.last));
        if cut_block == Some(block.last) {
            // its last passes ask for more than there is: if they do not, its length is wrong
            let is_wrong = is_sound && decoder.unread > UNREAD;
            decoder.ends = SegmentEnds {
                wrong: before.wrong + u32::from(is_wrong),
                ..before
            };
        } else {
            decoder.ends.wrong += u32::from(!is_sound);
        }
        !is_strict || decoder.ends.wrong == 0
    });
    decoder.ends
}

/// What a reading of the packets is worth, in bits: what the ends of the segments prove, and the zeros that fill the last byte of each
/// packet header, for noise would have `n` of them once in 2^n times; less what speaks against it.
fn worth(outcome: &Outcome, ends: &SegmentEnds) -> u32 {
    let faults = ends.wrong.min(FAULTS) + outcome.faults.min(FAULTS);
    (ends.proof + outcome.padding).saturating_sub(FAULT * faults)
}

/// The best guess so far, and what a guess must be worth to be taken.
struct Search {
    /// What the bytes are worth as they are.
    bar: u32,
    tried: u32,
    /// How badly it fits.
    best: Option<(u32, Guess)>,
}

impl Search {
    fn new(bar: u32) -> Search {
        Search { bar, tried: 0, best: None }
    }

    /// Looks at a guess with which the packets read so. `more`: what else speaks against it. True when it is good enough to look no
    /// further.
    fn weigh(&mut self, guess: Guess, (outcome, ends): (Outcome, SegmentEnds), more: u32) -> bool {
        // one of the guesses before it was to end that well by luck
        if worth(&outcome, &ends) < self.bar + MARGIN + self.tried.max(1).ilog2() {
            return false;
        }
        let misfit = (1000 * ends.doubtful / ends.segments.max(1)).saturating_sub(FEW) + more;
        if self.best.is_none_or(|(least, _)| misfit < least) {
            self.best = Some((misfit, guess));
        }
        misfit == 0
    }
}

/// Reads all the packets of the tile that was prepared, from the packet before which things were kept when it `resumes`: how, if they are
/// all there, fill the tile to its last byte and have nothing against them. And if the purse could pay for the whole look at them: with
/// half of it the last guesses would seem better than those before them, for the little that was seen.
fn fit(packets: &mut Packets, request: &Request, resumes: bool, purse: &mut Purse) -> Option<(Outcome, SegmentEnds)> {
    let outcome = if resumes {
        packets.guess_on(request, purse)
    } else {
        packets.guess(request, purse)
    };
    if !outcome.is_exact || outcome.has_dirty_padding {
        return None;
    }
    let ends = segment_ends(packets, request, None, true, LOOK, purse);
    (ends.wrong == 0 && !purse.is_overdrawn()).then_some((outcome, ends))
}

/// What the packets of a tile say of the headers that they were read with.
pub enum Verdict {
    /// Nothing against them.
    Sound,
    /// They were wrong, and one byte with another value puts them right: the packets were read so.
    Mended(Outcome),
    /// They are wrong, and worth that many bits all the same.
    Wrong(u32),
}

/// The headers of a file, if they make sense. An outer `None` ends the search, when they take more than `memory` bytes: those of the other
/// guesses take as much, for the tile-parts are the same, and each would cost as much time to find it out.
fn read_headers(file: &[u8], memory: usize) -> Option<Option<Codestream>> {
    match Codestream::read_within(file, memory) {
        Err(Error::TooLarge) => None,
        read => Some(read.ok()),
    }
}

/// A copy of `file` with another value for one byte of its main header, such that the packets of its first tile fit. `None` when there is
/// no such value, or when it was not found in time, or within `memory` bytes. `bar`: what the packets are worth as they are.
pub fn main_header(file: &[u8], packets: &mut Packets, bar: u32, memory: usize, purse: &mut Purse) -> Option<Vec<u8>> {
    // (the file is there twice)
    let memory = memory.checked_sub(file.len()).ok_or_else(Full::now).ok()?;
    let suspects = Suspects::find(file, memory / 2)?;
    // the headers are there twice as well, for a moment at each guess; the packets have as much as both
    let headers = memory.checked_sub(suspects.held()).ok_or_else(Full::now).ok()? / 4;
    // (no guess goes through what comes before it, which may be long)
    let codestream = || suspects.codestream.clone();
    // The tile-parts stay as they are whatever the main header says, but for the number of tiles, which changes whose they are
    let mut stream = read_headers(&file[codestream()], headers)?;
    let has_all_tiles = |stream: &Codestream| stream.tiles.len() as u64 == stream.grid.tile_count();
    let had_all_tiles = stream.as_ref().is_some_and(has_all_tiles);
    let (mut copy, mut search) = (file.to_vec(), Search::new(bar));
    // The segments of the tile-parts have a purse of their own: a file that has some gets as many guesses as another one
    let mut own_purse = Purse::for_file(file.len());

    // an exponent out of line, a segment under the name of another one, then the bytes of the segments
    let in_line = suspects.in_line.iter().map(|&(place, value)| Guess { place, value });
    let renamed = suspects.markers.iter().flat_map(|&place| {
        SETTINGS.into_iter().map(move |marker| Guess {
            place,
            value: marker as u8,
        })
    });
    let guesses = in_line
        .chain(renamed)
        .chain(any_value(&suspects.settings, 0..USUAL, file))
        .chain(one_bit(&suspects.settings, file))
        .chain(any_value(&suspects.settings, USUAL..256, file));
    for guess in guesses {
        let steps = MAIN_GUESS + SEGMENT_STEPS * suspects.markers.len() as u64 + suspects.length as u64 / 4;
        if own_purse.is_overdrawn() || !purse.pay(steps) {
            break;
        }
        search.tried += 1;
        copy[guess.place] = guess.value;
        let bytes = &copy[codestream()];
        let mut has_right_tiles = true;
        let mut is_changed = stream
            .as_mut()
            .map_or(Ok(false), |stream| stream.change_main_header(bytes, headers));
        if is_changed == Ok(false) {
            stream = read_headers(bytes, headers)?;
            if let Some(stream) = &stream {
                let parts: usize = stream.tiles.values().map(|tile| tile.parts.len()).sum();
                purse.pay(stream.searched_bytes as u64 / 2 + PART_STEPS * parts as u64);
                // (what a segment holds tells how long it takes to read)
                let (segments, held) = stream.own_segments;
                own_purse.pay(SEGMENT_STEPS * segments as u64 + held as u64 / 8);
            }
            // every tile was there: then the picture is as large as it says
            has_right_tiles = !had_all_tiles || stream.as_ref().is_some_and(has_all_tiles);
            is_changed = Ok(true);
        }
        if let Some(stream) = stream.as_ref().filter(|_| is_changed.is_ok() && has_right_tiles) {
            // a file that is cut has no last byte to end on
            if !stream.is_whole {
                return None;
            }
            // (a guess that renames the segment of all the packet headers leaves no packet, when these bring nothing)
            let Some((number, tile)) = stream.first_tile() else {
                copy[guess.place] = file[guess.place];
                continue;
            };
            let request = Request {
                file: bytes,
                stream,
                number,
                tile,
                discard: 0,
                proves: true,
                memory: 2 * headers,
            };
            // One guard bit more hides a wrong exponent as well as the right exponent does: among those that fit, the regular quantisers
            // come first. And a picture whose tiles are all there comes before a larger one
            let more = (FEW + 1) * stream.main.unevenness() + u32::from(!has_all_tiles(stream));
            let fitting = match packets.prepare(&request, purse) {
                Ok(()) => fit(packets, &request, false, purse),
                Err(_) => None,
            };
            if fitting.is_some_and(|fitting| search.weigh(guess, fitting, more)) {
                break;
            }
        }
        copy[guess.place] = file[guess.place];
    }
    let (_, guess) = search.best?;
    copy[guess.place] = guess.value;
    Some(copy)
}

/// Reads all the packets of a tile with the headers as they are. `None` when nothing in them is against these headers; else how much they
/// are worth all the same, and how they read. Also `None` when there is no memory for the search that would come next. An error when the
/// headers of the tile make no sense by themselves.
pub fn doubt(packets: &mut Packets, request: &Request, purse: &mut Purse) -> Result<Option<(u32, Outcome)>, Error> {
    let request = Request {
        discard: 0,
        proves: true,
        ..*request
    };
    packets.prepare(&request, purse)?;
    let outcome = packets.trace(&request, purse);
    if outcome.lacks_memory {
        return Ok(None);
    }
    let cut_block = packets.take_cut_piece();
    let ends = segment_ends(packets, &request, cut_block, false, LOOK.min(purse.left()), purse);
    Ok((ends.wrong + outcome.faults > 0).then(|| (worth(&outcome, &ends), outcome)))
}

/// In which order the headers before the damage are doubted: from how many packets before the first one that looks wrong to how many, and
/// whether for one bit only. COUNTED on 460 damaged files: the damage is in that packet or in the one before in 88 % of them, in one of
/// the four before in 95 %. And a wrong bit is found within 8 guesses a byte, a wrong byte within 255.
const TURNS: [(usize, usize, bool); 10] = [
    (0, 2, true),
    (2, 6, true),
    (0, 2, false),
    (6, 14, true),
    (14, 30, true),
    (30, 62, true),
    (62, usize::MAX, true),
    (2, 6, false),
    (6, 14, false),
    (14, usize::MAX, false),
];

/// Judges the headers of a tile by its packets, that do not end on its last byte; and if they are wrong, reads the packets as if one byte
/// of their own headers had another value, such that they fit.
pub fn packet_header(packets: &mut Packets, request: &Request, purse: &mut Purse) -> Verdict {
    let (bar, outcome) = match doubt(packets, request, purse) {
        Ok(None) => return Verdict::Sound,
        Ok(Some(doubt)) => doubt,
        Err(_) => return Verdict::Wrong(0),
    };
    // the damage is not after the first one that looks wrong
    let mut headers = std::mem::take(&mut packets.headers);
    headers.truncate(outcome.first_wrong + 1);
    let all = Request {
        discard: 0,
        proves: true,
        memory: request.memory.saturating_sub(held(&headers)),
        ..*request
    };
    if packets.open_headers(&all).is_err() {
        return Verdict::Wrong(bar);
    }
    purse.pay(packets.header_bytes(&all).len() as u64 / 32);
    let Some(guess) = search_packet_headers(packets, &all, &headers, bar, purse) else {
        return Verdict::Wrong(bar);
    };
    set(packets, &all, guess);
    Verdict::Mended(packets.read_again(&Request { proves: false, ..*request }))
}

fn set(packets: &mut Packets, request: &Request, guess: Guess) {
    if let Some(byte) = packets.header_bytes(request).get_mut(guess.place) {
        *byte = guess.value;
    }
}

/// What a guess does to a byte of a packet header: the list of all of them would be longer than the file.
#[derive(Clone, Copy)]
enum Change {
    Flip(u8),
    To(u8),
}

/// The best guess about a byte of `headers`, the last of which is the first one that looks wrong.
fn search_packet_headers(packets: &mut Packets, request: &Request, headers: &[Range<usize>], bar: u32, purse: &mut Purse) -> Option<Guess> {
    let mut search = Search::new(bar);
    for (nearest, farthest, is_one_bit) in TURNS {
        let first = headers.len().saturating_sub(farthest);
        let last = headers.len().saturating_sub(nearest);
        // what comes before them is read once for all the guesses about them
        if first == last || !packets.keep(first as u32, request, purse) {
            continue;
        }
        let places = headers[first..last].iter().rev().flat_map(Range::clone);
        let mut flips = places
            .clone()
            .flat_map(|place| (0..8).map(move |bit| (place, Change::Flip(1 << bit))));
        let mut others = (0..=255).flat_map(|value| places.clone().map(move |place| (place, Change::To(value))));
        let guesses: &mut dyn Iterator<Item = (usize, Change)> = if is_one_bit { &mut flips } else { &mut others };
        for (place, change) in guesses {
            let Some(&before) = packets.header_bytes(request).get(place) else {
                continue;
            };
            let value = match change {
                Change::Flip(bit) => before ^ bit,
                // (one bit was tried before)
                Change::To(value) if (value ^ before).count_ones() < 2 => continue,
                Change::To(value) => value,
            };
            let guess = Guess { place, value };
            if !purse.pay(PACKET_GUESS) {
                return search.best.map(|best| best.1);
            }
            search.tried += 1;
            set(packets, request, guess);
            let fitting = fit(packets, request, true, purse);
            let is_found = fitting.is_some_and(|fitting| search.weigh(guess, fitting, 0));
            set(packets, request, Guess { place, value: before });
            if is_found {
                return Some(guess);
            }
        }
    }
    search.best.map(|best| best.1)
}

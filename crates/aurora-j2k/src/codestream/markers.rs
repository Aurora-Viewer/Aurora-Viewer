//! Markers and their segments, one after the other, in headers that may have a damaged byte.
//!
//! A codestream says most things twice: a length and the marker that comes after it, the end of a tile-part and the start of the next one.
//! Where the two disagree a byte is damaged, and the marker is believed: nothing in the packets looks like one. The other way round, what
//! is right as it stands is taken as it stands, however odd it looks: headers may hold segments that this crate does not know.

pub const SOC: u16 = 0xFF4F;
pub const CAP: u16 = 0xFF50;
pub const SIZ: u16 = 0xFF51;
pub const COD: u16 = 0xFF52;
pub const COC: u16 = 0xFF53;
pub const QCD: u16 = 0xFF5C;
pub const QCC: u16 = 0xFF5D;
pub const RGN: u16 = 0xFF5E;
pub const POC: u16 = 0xFF5F;
pub const PPM: u16 = 0xFF60;
pub const PPT: u16 = 0xFF61;
pub const SOT: u16 = 0xFF90;
pub const SOP: u16 = 0xFF91;
pub const EPH: u16 = 0xFF92;
pub const SOD: u16 = 0xFF93;
pub const EOC: u16 = 0xFFD9;

/// Bytes of a SOT segment after its marker: always so many.
pub const SOT_LENGTH: u16 = 10;
/// Bytes from a SOT marker to the next one of the same header.
pub const SOT_SIZE: usize = 2 + SOT_LENGTH as usize;

/// The two bytes at `at`, the high one first.
pub fn word(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

/// A marker without a segment, that means nothing to a decoder.
pub fn is_bare(marker: u16) -> bool {
    (0xFF30..=0xFF3F).contains(&marker)
}

/// Those that the headers of a file of Part 1 may hold, with the ones that end them.
pub fn is_known(marker: u16) -> bool {
    matches!(marker, SIZ | COD | COC | QCD..=PPT | SOT | SOD | EOC) || is_note(marker)
}

/// Those that say nothing of the pixels: lengths of tile-parts and packets, places of the components, comments.
fn is_note(marker: u16) -> bool {
    matches!(marker, 0xFF55 | 0xFF57 | 0xFF58 | 0xFF63 | 0xFF64)
}

/// Is there a marker at `at`, whichever it is?
pub fn is_marker(bytes: &[u8], at: usize) -> bool {
    word(bytes, at).is_some_and(|marker| marker >= 0xFF30)
}

/// Does the length after the marker at `at` lead to another marker? (One below 2 leads into itself, and nothing in there looks like one.)
pub fn leads_to_marker(bytes: &[u8], at: usize) -> bool {
    word(bytes, at + 2).is_some_and(|length| is_marker(bytes, at + 2 + usize::from(length)))
}

/// Is there one beyond doubt: known, with a segment that ends where another one starts?
fn is_certain(bytes: &[u8], at: usize) -> bool {
    match word(bytes, at) {
        Some(SOD | EOC) => true,
        Some(SOT) => word(bytes, at + 2) == Some(SOT_LENGTH),
        Some(marker) => is_known(marker) && leads_to_marker(bytes, at),
        None => false,
    }
}

/// Does a tile-part start at `at`, with one byte of its marker damaged maybe? Only for a place where nothing else may be: a segment that
/// is not known may be as long as that of a SOT.
pub fn is_tile_part(bytes: &[u8], at: usize) -> bool {
    word(bytes, at).is_some_and(|marker| {
        let one_byte_right = marker >> 8 == 0xFF || marker & 0xFF == SOT & 0xFF;
        marker == SOT || (!is_known(marker) && one_byte_right && word(bytes, at + 2) == Some(SOT_LENGTH))
    })
}

/// Does a header go on at `at`? With a marker, or with what was one before a byte of it got damaged: its length then leads to another one.
fn goes_on(bytes: &[u8], at: usize) -> bool {
    is_marker(bytes, at) || is_tile_part(bytes, at) || leads_to_marker(bytes, at)
}

/// A marker of a header and its segment.
pub struct Segment<'a> {
    pub marker: u16,
    /// Its bytes, without the length.
    pub body: &'a [u8],
    /// Where the next marker is.
    pub next: usize,
    /// It is where the length says.
    pub has_right_length: bool,
    /// Nothing had to be put right.
    pub is_sound: bool,
}

/// The one at `at`; `None` past the end, or where nothing makes sense any more.
pub fn segment(bytes: &[u8], at: usize) -> Option<Segment<'_>> {
    let read = word(bytes, at)?;
    // (that of a tile-part has a segment, for who reads tile-parts: here it ends a header, as the two others do)
    if is_bare(read) || matches!(read, SOT | SOD | EOC) {
        return Some(Segment {
            marker: read,
            body: &[],
            next: at + 2,
            has_right_length: true,
            is_sound: true,
        });
    }
    let length = usize::from(word(bytes, at + 2)?);
    let stated = at + 2 + length;
    let has_right_length = length >= 2 && goes_on(bytes, stated);
    let next = if has_right_length {
        stated
    } else {
        (at + 4..bytes.len()).find(|&place| is_certain(bytes, place))?
    };
    // the first byte of a marker is no secret
    let marker = if is_known(read | 0xFF00) { read | 0xFF00 } else { read };
    Some(Segment {
        marker,
        body: bytes.get(at + 4..next)?,
        next,
        has_right_length,
        is_sound: has_right_length && read >= 0xFF30,
    })
}

/// Finds the end of the main header, which the first tile-part ends, even a damaged one.
#[derive(Default)]
pub struct MainHeaderEnd {
    /// Up to there, what looks like a damaged SOT is something else.
    not_before: usize,
}

impl MainHeaderEnd {
    /// Is it at `at`, asked from marker to marker? A segment that is not known may be as long as a SOT there. It is a damaged SOT if the
    /// packets of a tile-part come before another tile-part does. Each byte is looked at once, however many such segments there are.
    pub fn is_at(&mut self, bytes: &[u8], at: usize) -> bool {
        if word(bytes, at) == Some(SOT) {
            return true;
        }
        if at < self.not_before || !is_tile_part(bytes, at) {
            return false;
        }
        let mut ahead = at + SOT_SIZE;
        while let Some(segment) = segment(bytes, ahead) {
            match segment.marker {
                SOD => return true,
                SOT | EOC => break,
                _ => ahead = segment.next,
            }
        }
        self.not_before = ahead;
        false
    }
}

/// Searches in the packets, for tile-parts that do not end where they say. The answers are kept: each byte is looked at once, however many
/// parts ask, or a file made on purpose would take hours.
#[derive(Default)]
pub struct Search {
    /// From where on, and the first tile-part found: it is the answer for every place between the two.
    tile_part: Option<(usize, usize)>,
    /// From where on, up to that tile-part, and the last SOD in between.
    last_packets: Option<(usize, usize, Option<usize>)>,
    /// Bytes gone through.
    pub bytes: usize,
}

impl Search {
    /// The first place from `at` on where the packets of a tile-part end for certain: another one, or the end of the codestream.
    pub fn tile_part(&mut self, bytes: &[u8], at: usize) -> usize {
        /// Most stretches of so many bytes have no 0xFF, and that is seen at once.
        const STRETCH: usize = 32;
        let end = without_eoc(bytes);
        if at >= end {
            return end;
        }
        if let Some((from, found)) = self.tile_part
            && (from..=found).contains(&at)
        {
            return found;
        }
        let is_one = |place: usize| word(bytes, place) == Some(SOT) && word(bytes, place + 2) == Some(SOT_LENGTH);
        let found = (at..end).step_by(STRETCH).find_map(|from| {
            let to = end.min(from + STRETCH);
            let may_have_one = bytes[from..to].iter().fold(false, |any, &byte| any | (byte == 0xFF));
            may_have_one.then(|| (from..to).find(|&place| is_one(place)))?
        });
        let found = found.unwrap_or(end);
        self.tile_part = Some((at, found));
        self.bytes += found - at;
        found
    }

    /// Whether the packets of the tile-part whose header is being read at `at` may still start further on.
    pub fn packets_to_come(&mut self, bytes: &[u8], at: usize) -> bool {
        let end = self.tile_part(bytes, at);
        let last = match self.last_packets {
            Some((from, up_to, last)) if up_to == end && from <= at => last,
            _ => {
                let from = at.min(end);
                let last = bytes[from..end]
                    .windows(2)
                    .rposition(|pair| pair == SOD.to_be_bytes())
                    .map(|n| from + n);
                self.last_packets = Some((at, end, last));
                self.bytes += end - from;
                last
            }
        };
        last.is_some_and(|last| last >= at)
    }
}

/// Where the last tile-part of a codestream ends at most: at its end marker, if it has one.
pub fn without_eoc(bytes: &[u8]) -> usize {
    bytes.len() - if bytes.ends_with(&EOC.to_be_bytes()) { 2 } else { 0 }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcommon/llsdserialize.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Binary LLSD read in place: the document is validated from end to end in one forward pass, nothing is copied, and the
//! consumer keeps [`View`]s (a position in the document) of the values it wants.
//!
//! [`Reader`] is a pull parser. `enter` opens one value, `key` reads one map key, `value` validates a whole value and gives its
//! view, `leave_*` checks a closing mark. A consumer that opens containers itself therefore meets the very same errors, in the
//! same order, as one that asks for the whole document with [`validate`].
//!
//! Work and memory are linear in the document. Nothing is allocated, except by [`View::to_text`], where a payload that is not valid UTF-8
//! is asked for as text ([`View::as_binary`], [`View::as_text`]) or a map of too many entries is counted ([`View::len_up_to`]).
//!
//! Follows the format of `LLSDBinaryParser` (Second Life viewer, indra/llcommon/llsdserialize.cpp, originally LGPL 2.1).

use std::borrow::Cow;

/// The deepest value accepted; the root has depth 0.
pub const MAX_DEPTH: u32 = 128;
const MAGIC: &[u8] = b"<? LLSD/Binary ?>";
const BUDGET_PER_BYTE: usize = 16;
const BUDGET_BASE: usize = 65_536;
const BUDGET_MAX: usize = 134_217_728;
/// The smallest encodings: one tag for an element, `k` + length + tag for a map entry.
const MIN_ELEMENT: u64 = 1;
const MIN_ENTRY: u64 = 6;

/// What a document is charged for, in bytes of the tree it once became. Nothing is allocated any more: the figures only decide
/// which documents are refused, so that they stay the same ones.
#[derive(Clone, Copy, Debug)]
pub struct Costs {
    /// Of the root and of each array element.
    pub value: usize,
    /// Of each map entry, on top of its key's bytes.
    pub map_entry: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlsdError {
    /// The document stops before its end.
    Eof,
    /// The memory budget is spent.
    TooLarge,
    Invalid(&'static str),
}

const NESTING: LlsdError = LlsdError::Invalid("nesting too deep");
const UNKNOWN_TAG: LlsdError = LlsdError::Invalid("unknown binary type tag");
const MISSING_BRACKET: LlsdError = LlsdError::Invalid("missing ']'");
const MISSING_BRACE: LlsdError = LlsdError::Invalid("missing '}'");
const EXPECTED_KEY: LlsdError = LlsdError::Invalid("expected map key");

/// What [`Reader::enter`] found: a container to walk (or to give to [`Reader::finish`]), or a scalar, already read.
#[derive(Clone, Copy, Debug)]
pub enum Node<'a> {
    Array(u32),
    Map(u32),
    Leaf(View<'a>),
}

#[derive(Clone, Debug)]
pub struct Reader<'a> {
    doc: &'a [u8],
    pos: usize,
    budget: usize,
    costs: Costs,
}

/// The bytes before a key's name: `k` and the length.
const KEY_MARKS: usize = 5;

/// How a key is written, for [`Reader::key_is`]; with room for one byte more, followed by the tag of its value, for
/// [`Reader::binary_of`].
pub const fn marks<const LEN: usize>(key: &str, tag: Option<u8>) -> [u8; LEN] {
    let key = key.as_bytes();
    let mut out = [0; LEN];
    out[0] = b'k';
    let len = (key.len() as u32).to_be_bytes();
    let mut i = 0;
    while i < 4 {
        out[1 + i] = len[i];
        i += 1;
    }
    let mut i = 0;
    while i < key.len() {
        assert!(key[i].is_ascii());
        out[KEY_MARKS + i] = key[i];
        i += 1;
    }
    if let Some(tag) = tag {
        out[KEY_MARKS + key.len()] = tag;
    }
    assert!(LEN == KEY_MARKS + key.len() + tag.is_some() as usize);
    out
}

/// The length of the optional header line and the white space after it (0 without the header).
pub fn header_len(doc: &[u8]) -> usize {
    let Some(rest) = doc.strip_prefix(MAGIC) else { return 0 };
    MAGIC.len() + rest.iter().take_while(|b| b.is_ascii_whitespace()).count()
}

/// Whether `doc` is no more than the optional header line or its beginning.
pub fn is_only_header(doc: &[u8]) -> bool {
    MAGIC.starts_with(doc)
}

/// Validates a whole document: its root, and where it ends. What follows the root is ignored.
pub fn validate(doc: &[u8], costs: Costs) -> Result<(View<'_>, usize), LlsdError> {
    let mut reader = Reader::new(doc, costs)?;
    let root = reader.value(0)?;
    Ok((root, reader.position()))
}

impl<'a> Reader<'a> {
    /// Stands on the root value, which is charged here.
    pub fn new(doc: &'a [u8], costs: Costs) -> Result<Self, LlsdError> {
        let budget = doc
            .len()
            .saturating_mul(BUDGET_PER_BYTE)
            .saturating_add(BUDGET_BASE)
            .min(BUDGET_MAX);
        let mut reader = Self {
            doc,
            pos: header_len(doc),
            budget,
            costs,
        };
        reader.charge(costs.value)?;
        Ok(reader)
    }

    /// The value at the current position, to be asked only once it is read.
    pub fn view(&self) -> View<'a> {
        View {
            doc: self.doc,
            at: self.pos,
        }
    }

    /// Bytes read so far; after the root value, the length of the document.
    pub fn position(&self) -> usize {
        self.pos
    }

    #[inline(always)]
    fn charge(&mut self, bytes: usize) -> Result<(), LlsdError> {
        self.budget = self.budget.checked_sub(bytes).ok_or(LlsdError::TooLarge)?;
        Ok(())
    }

    #[inline(always)]
    fn byte(&mut self) -> Result<u8, LlsdError> {
        let b = *self.doc.get(self.pos).ok_or(LlsdError::Eof)?;
        self.pos += 1;
        Ok(b)
    }

    #[inline(always)]
    fn skip(&mut self, bytes: usize) -> Result<(), LlsdError> {
        // `pos` never passes the end, so the subtraction holds.
        if bytes > self.doc.len() - self.pos {
            return Err(LlsdError::Eof);
        }
        self.pos += bytes;
        Ok(())
    }

    #[inline(always)]
    fn u32(&mut self) -> Result<u32, LlsdError> {
        let v = be_u32(self.doc, self.pos).ok_or(LlsdError::Eof)?;
        self.pos += 4;
        Ok(v)
    }

    /// The count of a container, refused at once when the document cannot hold that many entries and the closing mark.
    #[inline(always)]
    fn count(&mut self, min: u64) -> Result<u32, LlsdError> {
        let count = self.u32()?;
        if u64::from(count) * min + 1 > (self.doc.len() - self.pos) as u64 {
            return Err(LlsdError::Eof);
        }
        Ok(count)
    }

    /// Length and bytes of a binary, string, URI or key.
    #[inline(always)]
    fn payload(&mut self, text: bool) -> Result<&'a [u8], LlsdError> {
        let len = self.u32()? as usize;
        let start = self.pos;
        self.skip(len)?;
        self.charge(len)?;
        let bytes = &self.doc[start..start + len];
        if text && !bytes.is_ascii() {
            self.charge(lossy_growth(bytes))?;
        }
        Ok(bytes)
    }

    /// Opens the value at the current position. A scalar is read whole; a container's entries follow, `count` of them, then
    /// its closing mark ([`Self::leave_array`], [`Self::leave_map`]).
    #[inline(always)]
    pub fn enter(&mut self, depth: u32) -> Result<Node<'a>, LlsdError> {
        if depth > MAX_DEPTH {
            return Err(NESTING);
        }
        let view = View {
            doc: self.doc,
            at: self.pos,
        };
        match self.byte()? {
            b'r' | b'd' => self.skip(8)?,
            b'b' => drop(self.payload(false)?),
            b'i' => self.skip(4)?,
            b'[' => {
                let count = self.count(MIN_ELEMENT)?;
                self.charge((count as usize).saturating_mul(self.costs.value))?;
                return Ok(Node::Array(count));
            }
            b'{' => return Ok(Node::Map(self.count(MIN_ENTRY)?)),
            b'!' | b'1' | b'0' => {}
            b'u' => self.skip(16)?,
            b's' | b'l' => drop(self.payload(true)?),
            _ => return Err(UNKNOWN_TAG),
        }
        Ok(Node::Leaf(view))
    }

    /// The next key of the map that is open. An undecodable key keeps its raw bytes: it equals no valid name, and decoded it
    /// would hold U+FFFD, which no known name has either.
    #[inline(always)]
    pub fn key(&mut self) -> Result<&'a [u8], LlsdError> {
        if self.byte()? != b'k' {
            return Err(EXPECTED_KEY);
        }
        self.charge(self.costs.map_entry)?;
        self.payload(true)
    }

    #[inline(always)]
    pub fn leave_array(&mut self) -> Result<(), LlsdError> {
        if self.byte()? == b']' { Ok(()) } else { Err(MISSING_BRACKET) }
    }

    #[inline(always)]
    pub fn leave_map(&mut self) -> Result<(), LlsdError> {
        if self.byte()? == b'}' { Ok(()) } else { Err(MISSING_BRACE) }
    }

    /// Steps over `LEN` bytes at once when `is` recognises them, and charges `cost`. `None`, with nothing read, when it does not
    /// or when the document or the budget is too short: the caller then reads them the long way and meets the right error.
    ///
    /// `is` answers for what the other methods would have checked: whole values (and keys) no deeper than [`MAX_DEPTH`], valid
    /// texts, a charge of `cost` in all.
    #[inline(always)]
    pub fn known<const LEN: usize>(&mut self, cost: usize, is: impl FnOnce(&[u8; LEN]) -> bool) -> Option<&'a [u8; LEN]> {
        let bytes = self.doc[self.pos..].first_chunk::<LEN>().filter(|b| is(b))?;
        self.budget = self.budget.checked_sub(cost)?;
        self.pos += LEN;
        Some(bytes)
    }

    /// The value of the next map entry, when it is a binary under the key that `marks` spells (see [`marks`], tag `b`). `None`,
    /// with nothing read, for any other entry or when something is short: [`Self::key`] then tells.
    #[inline(always)]
    pub fn binary_of<const LEN: usize>(&mut self, marks: &[u8; LEN]) -> Option<View<'a>> {
        let rest = self.doc.get(self.pos..)?;
        let (head, rest) = rest.split_first_chunk::<LEN>()?;
        let (len, rest) = rest.split_first_chunk::<4>()?;
        let len = u32::from_be_bytes(*len) as usize;
        if head != marks || len > rest.len() {
            return None;
        }
        let key = LEN - KEY_MARKS - 1;
        self.budget = self.budget.checked_sub(self.costs.map_entry.checked_add(key + len)?)?;
        let view = View {
            doc: self.doc,
            at: self.pos + LEN - 1,
        };
        self.pos += LEN + 4 + len;
        Some(view)
    }

    /// Steps over the next key when it is the one `marks` spells (no tag). `None` with nothing read otherwise.
    #[inline(always)]
    pub fn key_is<const LEN: usize>(&mut self, marks: &[u8; LEN]) -> Option<()> {
        self.known(self.costs.map_entry + LEN - KEY_MARKS, |b| b == marks).map(drop)
    }

    /// Validates the rest of a value just opened at `depth`.
    pub fn finish(&mut self, node: Node<'a>, depth: u32) -> Result<(), LlsdError> {
        // Recursion is bounded: `enter` refuses a depth past `MAX_DEPTH`.
        match node {
            Node::Leaf(_) => Ok(()),
            Node::Array(mut count) => {
                // Reals come in long rows. Eight at once cost nothing more to charge: their array has paid for them.
                while depth < MAX_DEPTH
                    && count >= 8
                    && let Some(row) = self.doc[self.pos..].first_chunk::<72>()
                    && are_reals(row)
                {
                    self.pos += 72;
                    count -= 8;
                }
                for _ in 0..count {
                    match self.enter(depth + 1)? {
                        Node::Leaf(_) => {}
                        inner => self.finish(inner, depth + 1)?,
                    }
                }
                self.leave_array()
            }
            Node::Map(count) => {
                for _ in 0..count {
                    self.key()?;
                    match self.enter(depth + 1)? {
                        Node::Leaf(_) => {}
                        inner => self.finish(inner, depth + 1)?,
                    }
                }
                self.leave_map()
            }
        }
    }

    /// Validates the whole value at the current position.
    #[inline(always)]
    pub fn value(&mut self, depth: u32) -> Result<View<'a>, LlsdError> {
        let view = View {
            doc: self.doc,
            at: self.pos,
        };
        match self.enter(depth)? {
            Node::Leaf(_) => {}
            node => self.finish(node, depth)?,
        }
        Ok(view)
    }
}

/// A value of a document that was read through a [`Reader`], or the undefined value ([`View::default`]). The conversions never
/// fail: a value of another type gives the empty or zero value.
#[derive(Clone, Copy, Debug, Default)]
pub struct View<'a> {
    doc: &'a [u8],
    at: usize,
}

/// The bytes of a payload, and all that the document has after them: a wide load may read past the first, never past the second.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stream<'a> {
    readable: &'a [u8],
    len: usize,
}

impl<'a> Stream<'a> {
    /// The first `len` bytes of `readable`, or no byte when it has fewer.
    #[inline(always)]
    pub fn new(readable: &'a [u8], len: usize) -> Self {
        Self {
            readable,
            len: if len <= readable.len() { len } else { 0 },
        }
    }

    #[inline(always)]
    pub fn bytes(self) -> &'a [u8] {
        &self.readable[..self.len]
    }

    /// Starts with [`Self::bytes`].
    #[inline(always)]
    pub fn readable(self) -> &'a [u8] {
        self.readable
    }

    #[inline(always)]
    pub fn len(self) -> usize {
        self.len
    }

    #[inline(always)]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl<'a> View<'a> {
    /// `!` past the end, which only the undefined value has.
    #[inline(always)]
    fn tag(self) -> u8 {
        self.doc.get(self.at).copied().unwrap_or(b'!')
    }

    #[inline(always)]
    fn fixed<const N: usize>(self) -> [u8; N] {
        self.doc.get(self.at + 1..).and_then(|b| b.first_chunk()).copied().unwrap_or([0; N])
    }

    #[inline(always)]
    fn payload(self) -> Stream<'a> {
        let len = u32::from_be_bytes(self.fixed()) as usize;
        let readable = self.doc.get(self.at + 5..).unwrap_or(&[]);
        Stream::new(readable, len)
    }

    pub fn is_map(self) -> bool {
        self.tag() == b'{'
    }

    pub fn is_array(self) -> bool {
        self.tag() == b'['
    }

    pub fn as_f64(self) -> f64 {
        match self.tag() {
            b'r' => f64::from_be_bytes(self.fixed()),
            b'd' => f64::from_le_bytes(self.fixed()),
            b'1' => 1.0,
            b'i' => f64::from(i32::from_be_bytes(self.fixed())),
            b's' => self.as_text().trim().parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    #[inline(always)]
    pub fn as_f32(self) -> f32 {
        self.as_f64() as f32
    }

    pub fn as_i32(self) -> i32 {
        match self.tag() {
            b'1' => 1,
            b'i' => i32::from_be_bytes(self.fixed()),
            // `as` truncates, saturates and takes NaN to 0.
            b'r' | b'd' => self.as_f64() as i32,
            b's' => {
                let text = self.as_text();
                let text = text.trim();
                text.parse::<i64>()
                    .map_or_else(|_| text.parse::<f64>().unwrap_or(0.0) as i32, |v| v as i32)
            }
            b'b' => self.payload().bytes().first_chunk().map_or(0, |b| i32::from_be_bytes(*b)),
            _ => 0,
        }
    }

    pub fn as_bool(self) -> bool {
        match self.tag() {
            b'1' => true,
            b'i' => self.fixed::<4>() != [0; 4],
            b'r' => {
                let v = f64::from_be_bytes(self.fixed());
                !v.is_nan() && v != 0.0
            }
            b's' => !self.payload().is_empty(),
            _ => false,
        }
    }

    /// The 16 bytes of a UUID: a UUID, a text in one of its written forms, or a binary of 16 bytes. Nil otherwise.
    pub fn as_uuid(self) -> [u8; 16] {
        match self.tag() {
            b'u' => self.fixed(),
            b's' => parse_uuid(self.as_text().trim()).unwrap_or_default(),
            b'b' => self.payload().bytes().try_into().unwrap_or_default(),
            _ => [0; 16],
        }
    }

    /// A string or URI, invalid UTF-8 replaced with U+FFFD; empty for any other type.
    pub fn as_text(self) -> Cow<'a, str> {
        match self.tag() {
            b's' | b'l' => String::from_utf8_lossy(self.payload().bytes()),
            _ => Cow::Borrowed(""),
        }
    }

    /// The bytes of a binary, or of a string's decoded text (not of a URI).
    pub fn as_binary(self) -> Cow<'a, [u8]> {
        match self.tag() {
            b'b' => Cow::Borrowed(self.payload().bytes()),
            b's' => match self.as_text() {
                Cow::Borrowed(t) => Cow::Borrowed(t.as_bytes()),
                Cow::Owned(t) => Cow::Owned(t.into_bytes()),
            },
            _ => Cow::Borrowed(&[]),
        }
    }

    /// The bytes [`Self::as_binary`] gives, with what the document holds after them, when they stand in the document as they
    /// are; `None` for a string that has to be decoded.
    #[inline(always)]
    pub fn as_stream(self) -> Option<Stream<'a>> {
        match self.tag() {
            b'b' => Some(self.payload()),
            b's' => std::str::from_utf8(self.payload().bytes()).is_ok().then(|| self.payload()),
            _ => Some(Stream::default()),
        }
    }

    /// The text of any scalar, as LLSD converts it.
    pub fn to_text(self) -> String {
        match self.tag() {
            b'1' => "true".to_owned(),
            b'i' => i32::from_be_bytes(self.fixed()).to_string(),
            b'r' => f64::from_be_bytes(self.fixed()).to_string(),
            b'd' => date_text(f64::from_le_bytes(self.fixed())),
            b'u' => uuid_text(self.fixed()),
            b's' | b'l' => self.as_text().into_owned(),
            b'b' => String::from_utf8_lossy(self.payload().bytes()).into_owned(),
            _ => String::new(),
        }
    }

    /// The elements of an array; none for any other type.
    #[inline(always)]
    pub fn elements(self) -> Elements<'a> {
        let left = if self.is_array() { u32::from_be_bytes(self.fixed()) } else { 0 };
        Elements {
            next: View {
                doc: self.doc,
                at: self.at + 5,
            },
            left,
        }
    }

    /// The entries of a map in the order of the document, repeated keys included; none for any other type.
    #[inline(always)]
    pub fn entries(self) -> Entries<'a> {
        let left = if self.is_map() { u32::from_be_bytes(self.fixed()) } else { 0 };
        Entries {
            next: View {
                doc: self.doc,
                at: self.at + 5,
            },
            left,
        }
    }

    /// The first `N` elements as numbers; 0 where there is none.
    pub fn as_f32s<const N: usize>(self) -> [f32; N] {
        let mut out = [0.0; N];
        // Reals side by side are what every mesh has: nothing to walk.
        let plain = self
            .is_array()
            .then(|| self.doc.get(self.at + 1..))
            .flatten()
            .and_then(|b| b.split_first_chunk::<4>());
        if let Some((count, body)) = plain
            && u32::from_be_bytes(*count) as usize >= N
            && let Some(body) = body.get(..N * 9)
            && are_reals(body)
        {
            return reals(body);
        }
        for (o, v) in out.iter_mut().zip(self.elements()) {
            *o = v.as_f32();
        }
        out
    }

    /// The number of entries of a container, a repeated key counting once, or `limit + 1` when there are more than `limit`.
    pub fn len_up_to(self, limit: usize) -> usize {
        let entries = self.elements().left.max(self.entries().left) as usize;
        if entries <= limit || self.is_array() {
            return entries.min(limit + 1);
        }
        // Only a damaged or hostile map comes here; the set never holds more than `limit + 1` keys.
        let mut keys = std::collections::HashSet::with_capacity(limit + 1);
        for (key, _) in self.entries() {
            keys.insert(String::from_utf8_lossy(key));
            if keys.len() > limit {
                break;
            }
        }
        keys.len()
    }

    /// Where the value ends. The document was validated: the nesting is bounded and no length passes its end.
    fn end(self) -> usize {
        let at = self.at;
        match self.tag() {
            b'r' | b'd' => at + 9,
            b'i' => at + 5,
            b'u' => at + 17,
            b's' | b'l' | b'b' => at + 5 + self.payload().len(),
            b'[' => {
                let mut all = self.elements();
                all.by_ref().for_each(drop);
                all.next.at + 1
            }
            b'{' => {
                let mut all = self.entries();
                all.by_ref().for_each(drop);
                all.next.at + 1
            }
            _ => at + 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Elements<'a> {
    next: View<'a>,
    left: u32,
}

impl<'a> Iterator for Elements<'a> {
    type Item = View<'a>;

    #[inline(always)]
    fn next(&mut self) -> Option<View<'a>> {
        self.left = self.left.checked_sub(1)?;
        let v = self.next;
        self.next.at = v.end();
        Some(v)
    }
}

#[derive(Clone, Debug)]
pub struct Entries<'a> {
    next: View<'a>,
    left: u32,
}

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a [u8], View<'a>);

    #[inline(always)]
    fn next(&mut self) -> Option<(&'a [u8], View<'a>)> {
        self.left = self.left.checked_sub(1)?;
        // A key has the layout of a string: `k`, length, bytes.
        let key = self.next.payload().bytes();
        let v = View {
            doc: self.next.doc,
            at: self.next.at + 5 + key.len(),
        };
        self.next.at = v.end();
        Some((key, v))
    }
}

#[inline(always)]
fn be_u32(doc: &[u8], at: usize) -> Option<u32> {
    doc.get(at..)?.first_chunk().map(|b| u32::from_be_bytes(*b))
}

/// By how much a text grows when each invalid sequence becomes U+FFFD, three bytes long. No such sequence is longer.
#[cold]
fn lossy_growth(raw: &[u8]) -> usize {
    raw.utf8_chunks().map(|c| c.invalid().len()).filter(|&n| n > 0).map(|n| 3 - n).sum()
}

/// Whether every ninth byte is the tag of a real, without a branch per number.
#[inline(always)]
pub fn are_reals(row: &[u8]) -> bool {
    row.as_chunks::<9>().0.iter().fold(0, |odd, e| odd | (e[0] ^ b'r')) == 0
}

/// The first `N` of reals side by side, tags included; 0 where there is none.
#[inline(always)]
pub fn reals<const N: usize>(row: &[u8]) -> [f32; N] {
    let mut out = [0.0; N];
    for (o, [_, v @ ..]) in out.iter_mut().zip(row.as_chunks::<9>().0) {
        *o = f64::from_be_bytes(*v) as f32;
    }
    out
}

fn uuid_text(id: [u8; 16]) -> String {
    let h = u128::from_be_bytes(id);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        h >> 96,
        (h >> 80) as u16,
        (h >> 64) as u16,
        (h >> 48) as u16,
        h & 0xffff_ffff_ffff
    )
}

/// The written forms of a UUID: 32 digits, the same with hyphens (8-4-4-4-12), the latter in braces or after `urn:uuid:`.
fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let digits = match text.len() {
        32 => text,
        36 => text,
        38 => text.strip_prefix('{')?.strip_suffix('}')?,
        45 if text.get(..9)?.eq_ignore_ascii_case("urn:uuid:") => &text[9..],
        _ => return None,
    };
    let mut value = 0u128;
    for (i, c) in digits.bytes().enumerate() {
        if digits.len() == 36 && matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return None;
            }
            continue;
        }
        value = value << 4 | u128::from(char::from(c).to_digit(16)?);
    }
    Some(value.to_be_bytes())
}

/// The days a calendar text can name: years -262143 to +262142. Any other date is written as the epoch.
const DATE_DAYS: std::ops::RangeInclusive<i64> = -96_465_292..=95_026_236;

/// `YYYY-MM-DDTHH:MM:SS.mmmZ`, in UTC, the fraction rounded to nanoseconds and cut to milliseconds. Years past 9999 carry a sign.
fn date_text(seconds: f64) -> String {
    let whole = seconds.floor();
    // Rounding never carries into the seconds.
    let nanos = (((seconds - whole) * 1e9).round() as u32).min(999_999_999);
    let whole = whole as i64;
    let (days, secs) = (whole.div_euclid(86_400), whole.rem_euclid(86_400));
    if !DATE_DAYS.contains(&days) {
        return "1970-01-01T00:00:00Z".to_owned();
    }
    // Years are counted from a 1 March, which puts the leap day at the end: 146,097 days make 400 years, and 719,468 days
    // separate 0000-03-01 from the epoch.
    let since = days + 719_468;
    let (cycle, mut day) = (since.div_euclid(146_097), since.rem_euclid(146_097));
    // The last century of a cycle and the last year of four hold one day more: they are capped, not divided.
    let century = (day / 36_524).min(3);
    day -= century * 36_524;
    let fours = day / 1_461;
    day -= fours * 1_461;
    let single = (day / 365).min(3);
    day -= single * 365;
    let mut year = cycle * 400 + century * 100 + fours * 4 + single;
    let mut month = 0;
    for length in [31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31] {
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    // 0 is March; January and February belong to the next calendar year.
    let month = if month < 10 {
        month + 3
    } else {
        year += 1;
        month - 9
    };
    let sign = match year {
        10_000.. => "+",
        ..0 => "-",
        _ => "",
    };
    let ms = nanos / 1_000_000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    format!("{sign}{:04}-{month:02}-{:02}T{h:02}:{m:02}:{s:02}.{ms:03}Z", year.abs(), day + 1)
}

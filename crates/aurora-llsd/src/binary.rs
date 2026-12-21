// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llsdserialize.cpp, llcommon/llsdserialize.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLSD binary format (`application/llsd+binary`), as used by mesh asset headers.

use crate::{Budget, Llsd, LlsdError, MAP_ENTRY_COST, Map, VALUE_COST};
use uuid::Uuid;

const MAX_DEPTH: usize = 128;
const HEADER: &[u8] = b"<? LLSD/Binary ?>";

/// Smallest encoding of one map entry: `k`, the key length and a one-byte value.
const MIN_MAP_ENTRY_BYTES: usize = 6;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    budget: Budget,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LlsdError> {
        let end = self.pos.checked_add(n).ok_or(LlsdError::Eof)?;
        if end > self.data.len() {
            return Err(LlsdError::Eof);
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, LlsdError> {
        Ok(self.take(1)?[0])
    }

    fn u32_be(&mut self) -> Result<u32, LlsdError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn len(&mut self) -> Result<usize, LlsdError> {
        let n = self.u32_be()? as usize;
        if n > self.remaining() {
            return Err(LlsdError::Eof);
        }
        Ok(n)
    }

    /// A count of items that each take at least `min_bytes`, followed by a
    /// one-byte closing tag: a count the rest of the input cannot hold is
    /// refused before anything is reserved for it.
    fn count(&mut self, min_bytes: usize) -> Result<usize, LlsdError> {
        let n = self.u32_be()? as usize;
        let needed = n.checked_mul(min_bytes).and_then(|b| b.checked_add(1)).ok_or(LlsdError::Eof)?;
        if needed > self.remaining() {
            return Err(LlsdError::Eof);
        }
        Ok(n)
    }

    /// A length-prefixed payload, charged to the budget before it is copied.
    fn payload(&mut self) -> Result<&'a [u8], LlsdError> {
        let n = self.len()?;
        self.budget.charge(n)?;
        self.take(n)
    }

    fn string(&mut self) -> Result<String, LlsdError> {
        Ok(self.text()?.into_owned())
    }

    fn text(&mut self) -> Result<std::borrow::Cow<'a, str>, LlsdError> {
        let raw = self.payload()?;
        let s = String::from_utf8_lossy(raw);
        // invalid bytes grow into U+FFFD
        self.budget.charge(s.len().saturating_sub(raw.len()))?;
        Ok(s)
    }

    fn array_len(&mut self) -> Result<usize, LlsdError> {
        // Every element takes at least one byte. Charge the slots here
        // and the heap of each element while reading that element.
        let n = self.count(1)?;
        self.budget.charge_values(n)?;
        Ok(n)
    }

    fn map<const N: usize>(&mut self, depth: usize, names: &[&str; N]) -> Result<Record<'a, N>, LlsdError> {
        let mut blobs = [None; N];
        let fields = self.select(depth, names, &mut blobs, |r| {
            if r.data.get(r.pos) != Some(&b'b') {
                return Ok(None);
            }
            r.pos += 1;
            r.payload().map(Some)
        })?;
        Ok(Record { fields, blobs })
    }

    /// The caller can take a view of a top-level field. On None, the
    /// cursor and budget must be untouched for normal value decoding.
    fn select<T, const N: usize>(
        &mut self,
        depth: usize,
        names: &[&str; N],
        views: &mut [Option<T>; N],
        mut view: impl FnMut(&mut Self) -> Result<Option<T>, LlsdError>,
    ) -> Result<Llsd, LlsdError> {
        let n = self.count(MIN_MAP_ENTRY_BYTES)?;
        let mut fields = Map::new();
        for _ in 0..n {
            if self.u8()? != b'k' {
                return Err(LlsdError::Invalid("expected map key"));
            }
            self.budget.charge(MAP_ENTRY_COST)?;
            let key = self.text()?;
            if let Some(slot) = names.iter().position(|&s| s == key) {
                // A later occurrence replaces the first, even if its type
                // changed. Only top-level records select borrowed fields.
                views[slot] = view(self)?;
                if views[slot].is_some() {
                    fields.remove(key.as_ref());
                    continue;
                }
            }
            fields.insert(key.into_owned(), self.value(depth + 1)?);
        }
        if self.u8()? != b'}' {
            return Err(LlsdError::Invalid("missing '}'"));
        }
        Ok(Llsd::Map(fields))
    }

    /// Check the entire shape, including the actual type of every cell.
    /// Mixed numeric types or short rows need ordinary LLSD coercion.
    fn real_rows<const W: usize>(&mut self, limit: usize) -> Result<Option<RealRows<'a, W>>, LlsdError> {
        let [b'[', a, b, c, d, rest @ ..] = &self.data[self.pos..] else {
            return Ok(None);
        };
        let count = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        if count > limit {
            return Ok(None);
        }
        let Ok(width) = u32::try_from(W) else {
            return Ok(None);
        };
        let stride = RealRows::<W>::STRIDE;
        let Some(len) = stride.checked_mul(count) else {
            return Ok(None);
        };
        if rest.get(len) != Some(&b']') {
            return Ok(None);
        }
        let bytes = &rest[..len];
        for row in bytes.chunks_exact(stride) {
            if row[0] != b'['
                || row[1..5] != width.to_be_bytes()
                || row[stride - 1] != b']'
                || row[5..stride - 1].as_chunks::<9>().0.iter().any(|v| v[0] != b'r')
            {
                return Ok(None);
            }
        }
        // Charge the same outer array and row elements as value(). Their
        // total count cannot exceed the validated encoding's byte length.
        self.budget.charge_values(count + count * W)?;
        self.pos += len + 6;
        Ok(Some(RealRows { bytes }))
    }

    fn value(&mut self, depth: usize) -> Result<Llsd, LlsdError> {
        if depth > MAX_DEPTH {
            return Err(LlsdError::Invalid("nesting too deep"));
        }
        let t = self.u8()?;
        Ok(match t {
            b'!' => Llsd::Undef,
            b'1' => Llsd::Boolean(true),
            b'0' => Llsd::Boolean(false),
            b'i' => Llsd::Integer(self.u32_be()? as i32),
            b'r' => {
                let b = self.take(8)?;
                let mut a = [0u8; 8];
                a.copy_from_slice(b);
                Llsd::Real(f64::from_be_bytes(a))
            }
            b'd' => {
                let b = self.take(8)?;
                let mut a = [0u8; 8];
                a.copy_from_slice(b);
                Llsd::Date(f64::from_le_bytes(a))
            }
            b'u' => Llsd::Uuid(Uuid::from_slice(self.take(16)?).unwrap_or(Uuid::nil())),
            b's' => Llsd::String(self.string()?),
            b'l' => Llsd::Uri(self.string()?),
            b'b' => Llsd::Binary(self.payload()?.to_vec()),
            b'[' => {
                let n = self.array_len()?;
                let mut a = Vec::with_capacity(n);
                for _ in 0..n {
                    a.push(self.value(depth + 1)?);
                }
                if self.u8()? != b']' {
                    return Err(LlsdError::Invalid("missing ']'"));
                }
                Llsd::Array(a)
            }
            b'{' => self.map(depth, &[])?.fields,
            _ => return Err(LlsdError::Invalid("unknown binary type tag")),
        })
    }
}

/// One map from a binary LLSD array. The selected binary fields are
/// slices of the input, in the requested order. All other fields,
/// including non-binary values under the requested keys, stay in `fields`.
pub struct Record<'a, const N: usize> {
    pub fields: Llsd,
    pub blobs: [Option<&'a [u8]>; N],
}

/// Read a bounded array of maps without copying the large blobs of
/// each record. Uses the same budget, depth and duplicate-key rules as
/// `from_binary`. For another shape or a larger array, return `Ok(None)`
/// to let the caller use the general parser.
pub fn from_binary_records<'a, const N: usize>(
    data: &'a [u8],
    names: &[&str; N],
    limit: usize,
) -> Result<Option<Vec<Record<'a, N>>>, LlsdError> {
    let mut r = reader(data, Budget::for_input(data.len()))?;
    if r.u8()? != b'[' {
        return Ok(None);
    }
    let count = r.array_len()?;
    if count > limit || r.budget.charge(count.saturating_mul(size_of::<[Option<&[u8]>; N]>())).is_err() {
        return Ok(None);
    }
    let mut records = Vec::with_capacity(count);
    for _ in 0..count {
        if r.u8()? != b'{' {
            return Ok(None);
        }
        // The views also take space. If this tips the parse over its
        // budget, let the general reader make the usual budget decision.
        match r.map(1, names) {
            Ok(record) => records.push(record),
            Err(LlsdError::TooLarge) => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    if r.u8()? != b']' {
        return Err(LlsdError::Invalid("missing ']'"));
    }
    Ok(Some(records))
}

/// Fixed-width arrays of real numbers borrowed from binary LLSD.
#[derive(Clone, Copy)]
pub struct RealRows<'a, const W: usize> {
    bytes: &'a [u8],
}

impl<'a, const W: usize> RealRows<'a, W> {
    // '[' u32, W repetitions of 'r' f64, ']'. An unrepresentable
    // stride cannot fit in a byte slice with even a single row.
    const STRIDE: usize = W.saturating_mul(9).saturating_add(6);

    /// The same rounding as Llsd::as_f32, without an intermediate tree.
    pub fn into_f32(self) -> impl ExactSizeIterator<Item = [f32; W]> + 'a {
        self.bytes.chunks(Self::STRIDE).map(|row| {
            let (items, _) = row[5..Self::STRIDE - 1].as_chunks::<9>();
            std::array::from_fn(|i| {
                let [_, a, b, c, d, e, f, g, h] = items[i];
                f64::from_be_bytes([a, b, c, d, e, f, g, h]) as f32
            })
        })
    }
}

/// A value with selected real tables removed and borrowed in name order.
pub struct RowRecord<'a, const W: usize, const N: usize> {
    pub fields: Llsd,
    pub tables: [Option<RealRows<'a, W>>; N],
}

/// Read up to `limit` rows per selected field directly from the
/// input. Irregular or longer tables stay in the ordinary LLSD tree.
pub fn from_binary_rows<'a, const W: usize, const N: usize>(
    data: &'a [u8],
    names: &[&str; N],
    limit: usize,
) -> Result<RowRecord<'a, W, N>, LlsdError> {
    let mut r = reader(data, Budget::for_input(data.len()))?;
    let mut tables = [None; N];
    let fields = if r.data.get(r.pos) == Some(&b'{') {
        r.pos += 1;
        r.select(0, names, &mut tables, |r| r.real_rows(limit))?
    } else {
        r.value(0)?
    };
    Ok(RowRecord { fields, tables })
}

/// Parse binary LLSD; returns the value and the number of bytes consumed.
///
/// The tree may hold at most a few times the input in estimated heap (and
/// never more than [`crate::MAX_PARSED_BYTES`]): a value in memory can be
/// far larger than its encoding.
/// Past that, the parse fails with [`LlsdError::TooLarge`].
pub fn from_binary(data: &[u8]) -> Result<(Llsd, usize), LlsdError> {
    parse(data, Budget::for_input(data.len())).map(|(v, used, _)| (v, used))
}

/// [`from_binary`] for files the viewer wrote itself (the inventory cache,
/// the saved environment): the same per-byte rule, without the fixed cap,
/// which a large inventory exceeds.
pub fn from_binary_local(data: &[u8]) -> Result<(Llsd, usize), LlsdError> {
    parse(data, Budget::for_local_input(data.len())).map(|(v, used, _)| (v, used))
}

fn reader(data: &[u8], budget: Budget) -> Result<Reader<'_>, LlsdError> {
    let mut r = Reader { data, pos: 0, budget };
    r.budget.charge(VALUE_COST)?;
    if data.starts_with(HEADER) {
        r.pos = HEADER.len();
        while r.pos < data.len() && data[r.pos].is_ascii_whitespace() {
            r.pos += 1;
        }
    }
    Ok(r)
}

/// The value, the bytes consumed and the budget left.
fn parse(data: &[u8], budget: Budget) -> Result<(Llsd, usize, Budget), LlsdError> {
    let mut r = reader(data, budget)?;
    let v = r.value(0)?;
    Ok((v, r.pos, r.budget))
}

/// Where a [`Writer`] puts its bytes: a buffer, or only their count.
pub trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// A sink that only counts: the exact length of an encoding, to size its
/// buffer before the real pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub usize);

impl Sink for Count {
    fn put(&mut self, bytes: &[u8]) {
        self.0 += bytes.len();
    }
}

/// Binary LLSD written as it goes, without building the [`Llsd`] tree: for
/// a large document made from data the caller already holds (the inventory
/// cache, where the tree was several times the size of its encoding). A map
/// or an array is opened with its exact count of entries, then each entry
/// follows (a map's as [`Writer::key`] then its value) and it is closed;
/// the counts are the caller's to get right, as the format has no other
/// end marker a reader trusts.
pub struct Writer<S> {
    out: S,
}

impl<S: Sink> Writer<S> {
    pub fn new(out: S) -> Self {
        Writer { out }
    }

    pub fn into_inner(self) -> S {
        self.out
    }

    fn sized(&mut self, tag: u8, bytes: &[u8]) {
        self.out.put(&[tag]);
        self.out.put(&(bytes.len() as u32).to_be_bytes());
        self.out.put(bytes);
    }

    pub fn undef(&mut self) {
        self.out.put(b"!");
    }

    pub fn boolean(&mut self, b: bool) {
        self.out.put(if b { b"1" } else { b"0" });
    }

    pub fn integer(&mut self, i: i32) {
        self.out.put(b"i");
        self.out.put(&i.to_be_bytes());
    }

    pub fn real(&mut self, r: f64) {
        self.out.put(b"r");
        self.out.put(&r.to_be_bytes());
    }

    pub fn date(&mut self, d: f64) {
        self.out.put(b"d");
        self.out.put(&d.to_le_bytes());
    }

    pub fn uuid(&mut self, u: &Uuid) {
        self.out.put(b"u");
        self.out.put(u.as_bytes());
    }

    pub fn string(&mut self, s: &str) {
        self.sized(b's', s.as_bytes());
    }

    pub fn uri(&mut self, s: &str) {
        self.sized(b'l', s.as_bytes());
    }

    pub fn binary(&mut self, b: &[u8]) {
        self.sized(b'b', b);
    }

    /// Open an array of `len` values.
    pub fn begin_array(&mut self, len: usize) {
        self.out.put(b"[");
        self.out.put(&(len as u32).to_be_bytes());
    }

    pub fn end_array(&mut self) {
        self.out.put(b"]");
    }

    /// Open a map of `len` entries.
    pub fn begin_map(&mut self, len: usize) {
        self.out.put(b"{");
        self.out.put(&(len as u32).to_be_bytes());
    }

    /// A map entry's key; its value is the next one written.
    pub fn key(&mut self, k: &str) {
        self.sized(b'k', k.as_bytes());
    }

    pub fn end_map(&mut self) {
        self.out.put(b"}");
    }

    /// A whole [`Llsd`] value.
    pub fn value(&mut self, v: &Llsd) {
        match v {
            Llsd::Undef => self.undef(),
            Llsd::Boolean(b) => self.boolean(*b),
            Llsd::Integer(i) => self.integer(*i),
            Llsd::Real(r) => self.real(*r),
            Llsd::Date(d) => self.date(*d),
            Llsd::Uuid(u) => self.uuid(u),
            Llsd::String(s) => self.string(s),
            Llsd::Uri(s) => self.uri(s),
            Llsd::Binary(b) => self.binary(b),
            Llsd::Array(a) => {
                self.begin_array(a.len());
                for e in a {
                    self.value(e);
                }
                self.end_array();
            }
            Llsd::Map(m) => {
                self.begin_map(m.len());
                for (k, e) in m {
                    self.key(k);
                    self.value(e);
                }
                self.end_map();
            }
        }
    }
}

pub fn to_binary(v: &Llsd) -> Vec<u8> {
    let mut w = Writer::new(Vec::new());
    w.value(v);
    w.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llsd_map;

    #[test]
    fn roundtrip() {
        let v = llsd_map! { "high_lod" => llsd_map!{"offset" => 0, "size" => 1234}, "x" => 1.5, "u" => Uuid::from_u128(7) };
        let b = to_binary(&v);
        let (back, used) = from_binary(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(v, back);
    }

    /// `[`, a count, `count` one-byte values and `]`.
    fn array_of(count: usize, value: &[u8]) -> Vec<u8> {
        let mut b = vec![b'['];
        b.extend_from_slice(&(count as u32).to_be_bytes());
        for _ in 0..count {
            b.extend_from_slice(value);
        }
        b.push(b']');
        b
    }

    #[test]
    fn records_borrow_only_the_selected_binary_fields() {
        let map = llsd_map! {
            "vertices" => Llsd::Binary(vec![1, 2, 3]),
            "empty" => Llsd::Binary(Vec::new()),
            "text" => "payload",
            "other" => Llsd::Binary(vec![8, 9]),
        };
        let mut bytes = b"<? LLSD/Binary ?> \n".to_vec();
        bytes.extend(to_binary(&Llsd::Array(vec![map.clone()])));
        let keys = ["vertices", "empty", "text", "absent"];
        let records = from_binary_records(&bytes, &keys, 1).unwrap().unwrap();
        let row = &records[0];
        let verts = row.blobs[0].unwrap();
        assert_eq!(verts, &[1, 2, 3]);
        assert!(bytes.as_ptr_range().contains(&verts.as_ptr()));
        assert_eq!(row.blobs[1], Some([].as_slice()));
        assert_eq!(&row.blobs[2..], &[None, None]);
        assert!(!row.fields.has("vertices"));
        assert_eq!(row.fields["text"], map["text"]);
        assert_eq!(row.fields["other"], map["other"]);
        assert!(from_binary_records(&bytes, &keys, 0).unwrap().is_none());
        assert!(from_binary_records(&array_of(1, b"!"), &keys, 1).unwrap().is_none());
        for n in 0..bytes.len() {
            assert!(!matches!(from_binary_records(&bytes[..n], &keys, 1), Ok(Some(_))));
        }
    }

    #[test]
    fn real_rows_borrow_only_complete_tables_and_charge_the_usual_budget() {
        let table = Llsd::Array(vec![Llsd::Array(vec![Llsd::Real(-0.), Llsd::Real(0.1)]); 3]);
        let raw = to_binary(&llsd_map! { "table" => table.clone(), "other" => true });
        let result = from_binary_rows::<2, 1>(&raw, &["table"], 3).unwrap();
        assert!(!result.fields.has("table"));
        assert!(result.fields["other"].as_bool());
        let rows = result.tables[0].unwrap();
        assert!(raw.as_ptr_range().contains(&rows.bytes.as_ptr()));
        let mut iter = rows.into_f32();
        assert_eq!(iter.len(), 3);
        assert_eq!(iter.next().unwrap().map(f32::to_bits), [-0.0f32, 0.1].map(f32::to_bits));
        for n in 0..raw.len() {
            assert!(from_binary_rows::<2, 1>(&raw[..n], &["table"], 3).is_err());
        }
        let full = from_binary(&raw).unwrap().0;
        assert_eq!(from_binary_rows::<2, 1>(&raw, &["table"], 2).unwrap().fields, full);
        assert_eq!(from_binary_rows::<1, 1>(&raw, &["table"], 3).unwrap().fields, full);

        let array = to_binary(&table);
        let mut r = reader(&array, Budget::for_input(array.len())).unwrap();
        assert!(r.real_rows::<2>(3).unwrap().is_some());
        let (_, used, budget) = parse(&array, Budget::for_input(array.len())).unwrap();
        assert_eq!((r.pos, r.budget.left), (used, budget.left));
        let short = Budget { left: VALUE_COST * 10 - 1 };
        assert!(matches!(reader(&array, short).unwrap().real_rows::<2>(3), Err(LlsdError::TooLarge)));
    }

    #[test]
    fn real_row_views_follow_the_last_key_even_for_a_mixed_table() {
        let dense = Llsd::Array(vec![Llsd::Array(vec![Llsd::Real(1.), Llsd::Real(2.)])]);
        let mixed = Llsd::Array(vec![Llsd::Array(vec![Llsd::Real(1.), Llsd::Date(2.)])]);
        for borrowed in [true, false] {
            let mut writer = Writer::new(Vec::new());
            writer.begin_map(2);
            for table in if borrowed { [&mixed, &dense] } else { [&dense, &mixed] } {
                writer.key("table");
                writer.value(table);
            }
            writer.end_map();
            let raw = writer.into_inner();
            let result = from_binary_rows::<2, 1>(&raw, &["table"], 1).unwrap();
            assert_eq!(result.tables[0].is_some(), borrowed);
            if borrowed {
                assert!(!result.fields.has("table"));
            } else {
                assert_eq!(result.fields["table"], mixed);
            }
        }
    }

    #[test]
    fn records_keep_the_last_key_across_changes_of_type() {
        let binary = Llsd::Binary(vec![17, 18]);
        let text = Llsd::String("value".to_owned());
        for pair in [[&binary, &text], [&text, &binary], [&binary, &binary]] {
            let mut item = b"{\0\0\0\x02".to_vec();
            for value in pair {
                item.extend_from_slice(b"k\0\0\0\x01x");
                item.extend(to_binary(value));
            }
            item.push(b'}');
            let bytes = array_of(1, &item);
            let records = from_binary_records(&bytes, &["x"], 1).unwrap().unwrap();
            let row = &records[0];
            let value = row.blobs[0].unwrap_or_else(|| row.fields["x"].as_binary());
            assert_eq!(value, from_binary(&bytes).unwrap().0.at(0)["x"].as_binary());
            assert_eq!(row.blobs[0].is_some(), pair[1] == &binary);
            assert_eq!(row.fields.has("x"), pair[1] == &text);
        }
    }

    #[test]
    fn the_tree_stays_within_its_budget() {
        // 32 bytes of tree per input byte: a few thousand still parse...
        let (v, _) = from_binary(&array_of(1000, b"!")).unwrap();
        assert_eq!(v.len(), 1000);
        // ...a megabyte of them is twice the per-byte allowance
        assert!(matches!(from_binary(&array_of(1 << 20, b"!")), Err(LlsdError::TooLarge)));
        assert!(matches!(from_binary(&array_of(1 << 20, b"1")), Err(LlsdError::TooLarge)));
    }

    #[test]
    fn counts_the_input_cannot_hold_are_refused() {
        // an array of 2^32-1 items in 9 bytes: refused before any reservation
        let mut b = vec![b'['];
        b.extend_from_slice(&u32::MAX.to_be_bytes());
        b.extend_from_slice(b"!!!]");
        assert!(matches!(from_binary(&b), Err(LlsdError::Eof)));
        // each map entry takes at least 6 bytes
        let mut m = vec![b'{'];
        m.extend_from_slice(&3u32.to_be_bytes());
        m.extend_from_slice(b"k\0\0\0\0!k\0\0\0\0!}");
        assert!(matches!(from_binary(&m), Err(LlsdError::Eof)));
    }

    #[test]
    fn real_shaped_data_parses_within_budget() {
        // a mesh-like LOD: big blobs, domains of reals, named keys
        let blob = Llsd::Binary(vec![7u8; 1 << 20]);
        let face = llsd_map! {
            "Position" => blob.clone(),
            "TriangleList" => blob,
            "PositionDomain" => llsd_map!{"Min" => Llsd::Array(vec![Llsd::Real(-0.5); 3]), "Max" => Llsd::Array(vec![Llsd::Real(0.5); 3])},
        };
        let b = to_binary(&Llsd::Array(vec![face; 4]));
        assert_eq!(from_binary(&b).unwrap().0.len(), 4);
        // many small maps with named keys and integers
        let rows = (0..20_000)
            .map(|i| llsd_map! {"offset" => i, "size" => i * 2, "name" => format!("joint{i}")})
            .collect::<Vec<_>>();
        assert_eq!(from_binary(&to_binary(&Llsd::Array(rows))).unwrap().0.len(), 20_000);
    }

    /// A document shaped like the viewer's inventory cache
    /// (`Inventory::save_cache`): `{version, folders, items}`, `count` items
    /// of 23 fields with short keys, built from one encoded item.
    fn inventory_cache(count: usize) -> Vec<u8> {
        let u = Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        let item = to_binary(&llsd_map! {
            "id" => u, "parent" => u, "name" => "Wooden chair (copy)", "desc" => "",
            "asset_type" => 6, "inv_type" => 6, "asset_id" => u, "flags" => 0,
            "favorite" => false, "thumbnail" => Uuid::nil(), "base_mask" => -1, "owner_mask" => -1,
            "last_owner" => u, "group_id" => Uuid::nil(), "group_owned" => false,
            "sale_type" => 0, "sale_price" => 10, "creator" => u, "created_at" => 1_700_000_000,
            "owner" => u, "group_mask" => 0, "everyone_mask" => 0, "next_owner_mask" => 581632,
        });
        let head = to_binary(&llsd_map! {"version" => 3, "folders" => Llsd::Array(vec![])});
        // splice an "items" entry into the map: one more key, then the array
        let mut b = vec![b'{'];
        b.extend_from_slice(&3u32.to_be_bytes());
        b.extend_from_slice(&head[5..head.len() - 1]);
        b.push(b'k');
        b.extend_from_slice(&5u32.to_be_bytes());
        b.extend_from_slice(b"items[");
        b.extend_from_slice(&(count as u32).to_be_bytes());
        for _ in 0..count {
            b.extend_from_slice(&item);
        }
        b.extend_from_slice(b"]}");
        b
    }

    #[test]
    fn inventory_cache_shape_stays_far_under_the_per_byte_rule() {
        let doc = inventory_cache(2000);
        let (v, used, left) = parse(&doc, Budget::for_local_input(doc.len())).unwrap();
        assert_eq!(used, doc.len());
        assert_eq!(v["items"].len(), 2000);
        assert_eq!(v["version"].as_i32(), 3);
        let spent = Budget::for_local_input(doc.len()).left - left.left;
        let ratio = spent as f64 / doc.len() as f64;
        println!(
            "inventory cache: {} bytes per item, {ratio:.2} bytes of tree per byte",
            doc.len() / 2000
        );
        assert!(ratio < 8.0, "{ratio}");
    }

    #[test]
    fn the_viewers_own_files_have_no_fixed_cap() {
        // 100,000 items: about 300 MB of estimated tree, over the cap
        let doc = inventory_cache(100_000);
        assert!(matches!(from_binary(&doc), Err(LlsdError::TooLarge)));
        let (v, used) = from_binary_local(&doc).unwrap();
        assert_eq!(used, doc.len());
        assert_eq!(v["items"].len(), 100_000);
        // the per-byte rule still holds there
        assert!(matches!(from_binary_local(&array_of(1 << 20, b"!")), Err(LlsdError::TooLarge)));
    }

    #[test]
    fn truncated_is_error() {
        let b = to_binary(&llsd_map! {"a" => "hello"});
        for n in 0..b.len() {
            assert!(from_binary(&b[..n]).is_err());
        }
    }
}

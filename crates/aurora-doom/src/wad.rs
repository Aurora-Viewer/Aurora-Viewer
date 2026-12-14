//! A game file (a WAD): named pieces ("lumps") one after the other. It is
//! the user's own, so nothing in it is trusted: every read is checked, and a
//! level or a picture that does not hold together is left out.

use std::collections::HashMap;

#[derive(Debug)]
struct Lump {
    /// In capitals, zeros after its end.
    name: [u8; 8],
    at: usize,
    length: usize,
}

#[derive(Debug)]
pub struct Wad {
    bytes: Vec<u8>,
    lumps: Vec<Lump>,
    /// The last lump of each name.
    names: HashMap<[u8; 8], usize>,
}

/// The name of a lump as the directory writes it.
fn lump_name(raw: &[u8]) -> [u8; 8] {
    let mut name = [0u8; 8];
    for (to, from) in name.iter_mut().zip(raw.iter().take_while(|b| **b != 0)) {
        *to = from.to_ascii_uppercase();
    }
    name
}

impl Wad {
    pub fn read(bytes: Vec<u8>) -> Option<Self> {
        let mut head = Reader(&bytes);
        if !matches!(head.bytes(4)?, b"IWAD" | b"PWAD") {
            return None;
        }
        let count = usize::try_from(head.i32()?).ok()?;
        let directory = usize::try_from(head.i32()?).ok()?;
        let mut entries = Reader(bytes.get(directory..)?);
        let mut lumps = Vec::new();
        for _ in 0..count {
            let at = usize::try_from(entries.i32()?).ok()?;
            let length = usize::try_from(entries.i32()?).ok()?;
            let name = lump_name(entries.bytes(8)?);
            // a marker has no bytes, and its place may be anything
            let fits = at.checked_add(length).is_some_and(|end| end <= bytes.len());
            lumps.push(Lump {
                name,
                at: if fits { at } else { 0 },
                length: if fits { length } else { 0 },
            });
        }
        let names = lumps.iter().enumerate().map(|(i, l)| (l.name, i)).collect();
        Some(Self { bytes, lumps, names })
    }

    /// The lump of that name; the last one counts, as for the engine.
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        self.names.get(&lump_name(name)).copied()
    }

    /// Empty for a lump that is not there.
    pub fn lump(&self, index: usize) -> &[u8] {
        self.lumps
            .get(index)
            .and_then(|l| self.bytes.get(l.at..l.at + l.length))
            .unwrap_or_default()
    }

    pub fn name(&self, index: usize) -> [u8; 8] {
        self.lumps.get(index).map(|l| l.name).unwrap_or_default()
    }
}

/// Reads numbers (little endian) one after the other.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(bytes)
    }

    pub fn i16(&mut self) -> Option<i16> {
        Some(i16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }

    pub fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A game file of these lumps.
    pub(crate) fn wad(lumps: &[(&str, Vec<u8>)]) -> Wad {
        let mut body: Vec<u8> = Vec::new();
        let mut directory = Vec::new();
        for (name, bytes) in lumps {
            directory.extend((12 + body.len() as i32).to_le_bytes());
            directory.extend((bytes.len() as i32).to_le_bytes());
            let mut raw = [0u8; 8];
            raw[..name.len()].copy_from_slice(name.as_bytes());
            directory.extend(raw);
            body.extend(bytes);
        }
        let mut file = b"IWAD".to_vec();
        file.extend((lumps.len() as i32).to_le_bytes());
        file.extend((12 + body.len() as i32).to_le_bytes());
        file.extend(body);
        file.extend(directory);
        Wad::read(file).expect("a whole file")
    }

    #[test]
    fn lumps_are_found_by_name_and_the_last_one_counts() {
        let wad = wad(&[("one", vec![1]), ("TWO", vec![2, 3]), ("ONE", vec![4])]);
        assert_eq!(wad.find(b"one"), Some(2));
        assert_eq!(wad.lump(1), [2, 3]);
        assert_eq!(wad.find(b"three"), None);
        assert!(wad.lump(99).is_empty());
    }

    #[test]
    fn a_file_cut_short_is_refused_and_a_lump_out_of_it_is_empty() {
        assert!(Wad::read(b"IWAD".to_vec()).is_none());
        assert!(Wad::read(b"JPEG12345678".to_vec()).is_none());
        let mut file = b"IWAD".to_vec();
        file.extend(1i32.to_le_bytes());
        file.extend(12i32.to_le_bytes());
        file.extend(12i32.to_le_bytes());
        file.extend(1_000_000i32.to_le_bytes());
        file.extend(b"BROKEN\0\0");
        let wad = Wad::read(file.clone()).expect("its directory is whole");
        assert!(wad.lump(0).is_empty());
        file.pop();
        assert!(Wad::read(file).is_none());
    }
}

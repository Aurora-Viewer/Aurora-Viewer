//! Another decoder (flate2, a dependency of the tests only), as a black box to compare with, and the ways to share out the work of ours.
#![allow(dead_code)]
use aurora_mesh::inflate::{Error, Inflater, Prefix, Tuning, adler32};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::io::Write;

/// The most output allowed for a mesh section.
pub const LIMIT: usize = 32 << 20;

/// The whole stream. Without more input to give, a call that does nothing means the input is too short.
pub fn whole(input: &[u8]) -> Result<Vec<u8>, Error> {
    if input.is_empty() {
        return Err(Error::Empty);
    }
    let mut d = Decompress::new(true);
    let mut out = Vec::with_capacity(input.len() * 4 + 64);
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity());
        }
        let before = (d.total_in(), d.total_out());
        match d.decompress_vec(&input[before.0 as usize..], &mut out, FlushDecompress::None) {
            Err(_) => return Err(Error::Corrupt("")),
            Ok(Status::StreamEnd) => return Ok(out),
            Ok(_) if before == (d.total_in(), d.total_out()) => return Err(Error::Truncated),
            Ok(_) => {}
        }
    }
}

/// One call with little room for the output.
pub fn prefix(input: &[u8], out: &mut [u8]) -> Result<Prefix, Error> {
    if input.is_empty() {
        return Err(Error::Empty);
    }
    let mut d = Decompress::new(true);
    match d.decompress(input, out, FlushDecompress::None) {
        Err(_) => Err(Error::Corrupt("")),
        Ok(status) => Ok(Prefix {
            len: d.total_out() as usize,
            finished: status == Status::StreamEnd,
        }),
    }
}

/// Gives a damaged stream the checksum of what it now contains, when it still has an end: its content is then compared too, where a wrong
/// checksum would hide it.
pub fn repair(z: &mut Vec<u8>) {
    let Some(blocks) = z.get(2..) else { return };
    let mut d = Decompress::new(false);
    let mut out = Vec::with_capacity(blocks.len() * 4 + 64);
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity());
        }
        let before = (d.total_in(), d.total_out());
        match d.decompress_vec(&blocks[before.0 as usize..], &mut out, FlushDecompress::None) {
            Ok(Status::StreamEnd) => break,
            Ok(_) if before != (d.total_in(), d.total_out()) => {}
            _ => return,
        }
    }
    let end = 2 + d.total_in() as usize;
    z.truncate(end);
    z.extend(adler32(&out).to_be_bytes());
}

/// The decoder with several ways to share out its work, all to give the same results.
pub struct Pair {
    pub decoders: Vec<(&'static str, Inflater)>,
    out: Vec<u8>,
}

impl Default for Pair {
    fn default() -> Self {
        // Lanes from 30 symbols on, whatever is left of the input, in runs of `steps` with `sync` symbols to synchronise.
        let lanes = |portable, steps, sync| Tuning {
            portable,
            lanes_from: Some(0),
            min_symbols: 30,
            sync,
            steps,
            ..Default::default()
        };
        // With SSSE3 or in plain Rust; `large_from`: as it chooses, large tables only, small ones only.
        // No lanes.
        let narrow = |portable, large_from| Tuning {
            portable,
            narrow: true,
            large_from,
            lanes_from: large_from.map(|_| usize::MAX),
            ..Default::default()
        };
        let one = |portable| Tuning {
            portable,
            lanes_from: Some(usize::MAX),
            ..Default::default()
        };
        let usual = Tuning::default();
        let decoders = [
            ("usual", usual),
            ("portable", Tuning { portable: true, ..usual }),
            ("lanes", lanes(false, 4096, 38)),
            ("lanes, short runs", lanes(false, 64, 6)),
            ("lanes, portable, short runs", lanes(true, 128, 12)),
            ("one chain", one(false)),
            ("one chain, portable", one(true)),
            ("narrow", narrow(false, None)),
            ("narrow, large tables", narrow(false, Some(0))),
            ("narrow, small tables", narrow(false, Some(usize::MAX))),
            ("narrow, plain", narrow(true, None)),
            ("narrow, plain, large tables", narrow(true, Some(0))),
            ("narrow, plain, small tables", narrow(true, Some(usize::MAX))),
        ];
        Self {
            decoders: decoders.map(|(name, tuning)| (name, Inflater::tuned(tuning))).into(),
            out: Vec::new(),
        }
    }
}

/// The error without its reason, which the reference words in its own way.
pub fn kind(e: Error) -> Error {
    if let Error::Corrupt(_) = e { Error::Corrupt("") } else { e }
}

impl Pair {
    /// Decodes `input` whole, then its beginning into each of these sizes, and compares everything with the reference: bytes, end, kind
    /// of error. Returns the reference's result, or what differs.
    pub fn check(&mut self, input: &[u8], prefixes: &[usize]) -> Result<Result<Vec<u8>, Error>, String> {
        let want = whole(input);
        let starts: Vec<_> = prefixes
            .iter()
            .map(|&size| {
                let mut out = vec![0; size];
                (prefix(input, &mut out), out)
            })
            .collect();
        for (name, decoder) in &mut self.decoders {
            let got = decoder.zlib(input, LIMIT, &mut self.out);
            let same = match (&got, &want) {
                (Ok(()), Ok(want)) => *want == self.out,
                (Err(got), Err(want)) => kind(*got) == *want && self.out.is_empty(),
                _ => false,
            };
            if !same {
                let want = want.as_ref().map(|w| w.len());
                return Err(format!("{name}: {got:?} with {} bytes, {want:?} wanted", self.out.len()));
            }
            for (want, bytes) in &starts {
                let mut out = vec![0xaa; bytes.len()];
                let got = decoder.zlib_prefix(input, &mut out);
                let n = want.map_or(0, |p| p.len);
                if got.map_err(kind) != *want || out[..n] != bytes[..n] {
                    return Err(format!("{name}, first {} bytes: {got:?}, {want:?} wanted", bytes.len()));
                }
            }
        }
        Ok(want)
    }

    /// Decodes `input` with at most `max` bytes allowed, and compares with what the reference does when it is stopped there. `whole` is
    /// the reference's result without a limit.
    pub fn check_limit(&mut self, input: &[u8], whole: &Result<Vec<u8>, Error>, max: usize) -> Result<(), String> {
        let mut start = vec![0; max + 1];
        // The second one: when the stream is wrong right after the byte too many, the reference may see both.
        let (want, or) = match (whole, prefix(input, &mut start)) {
            (Ok(all), _) if all.len() <= max => (Ok(()), None),
            (Ok(_), _) => (Err(Error::TooLarge), None),
            (Err(e), Ok(p)) => (Err(if p.len > max { Error::TooLarge } else { *e }), None),
            (Err(e), Err(_)) => (Err(*e), Some(Err(Error::TooLarge))),
        };
        for (name, decoder) in &mut self.decoders {
            let got = decoder.zlib(input, max, &mut self.out).map_err(kind);
            let right = match whole {
                Ok(all) if got.is_ok() => self.out == *all,
                _ => self.out.is_empty(),
            };
            if !right || got != want && Some(got) != or {
                return Err(format!("{name}, {max} bytes allowed: {got:?}, {want:?} or {or:?} wanted"));
            }
        }
        Ok(())
    }
}

/// A small generator of numbers (xorshift).
pub struct Random(pub u64);

impl Random {
    pub fn number(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 11
    }

    /// Below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.number() % n.max(1) as u64) as usize
    }

    /// Below one of these limits.
    pub fn below_one_of(&mut self, limits: &[usize]) -> usize {
        let limit = limits[self.below(limits.len())];
        self.below(limit)
    }
}

/// A stream of the reference's compressor.
pub fn compress(data: &[u8], level: u32) -> Vec<u8> {
    let mut e = ZlibEncoder::new(vec![], Compression::new(level));
    e.write_all(data).expect("writes to memory");
    e.finish().expect("writes to memory")
}

/// Data like a mesh section's, more or less: numbers close to the ones before, texts, runs, noise.
pub fn data(random: &mut Random, n: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(n + 64);
    let mut x = 30_000i64;
    while v.len() < n {
        match random.below(12) {
            0 => v.extend(b"\x08Positionk\x00\x00\x00\x0eTriangleList"),
            1 => (0..random.below(300)).for_each(|_| v.push(7)),
            2 => (0..random.below(60)).for_each(|_| v.push(random.number() as u8)),
            3 if v.len() > 100 => {
                let from = random.below(v.len() - 90);
                let part = v[from..from + random.below(90)].to_vec();
                v.extend(part);
            }
            _ => (0..random.below(40)).for_each(|_| {
                x = (x + random.below(700) as i64 - 350).clamp(0, 65535);
                v.extend((x as u16).to_le_bytes());
            }),
        }
    }
    v.truncate(n);
    v
}

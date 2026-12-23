//! Each rule of acceptance, on hand-made streams, against the reference decoder; then streams made at random from the format's grammar.
use super::reference::{Pair, Random};
use aurora_mesh::inflate::Error;

/// Writes bits as DEFLATE packs them.
#[derive(Clone, Default)]
struct Bits {
    bytes: Vec<u8>,
    free: u32,
}

impl Bits {
    fn put(&mut self, value: u32, n: u32) {
        for i in 0..n {
            if self.free == 0 {
                self.bytes.push(0);
                self.free = 8;
            }
            *self.bytes.last_mut().unwrap() |= (value.checked_shr(i).unwrap_or(0) as u8 & 1) << (8 - self.free);
            self.free -= 1;
        }
    }

    /// A Huffman code: its first bit is the highest.
    fn code(&mut self, (code, n): (u32, u32)) {
        for i in (0..n).rev() {
            self.put(code >> i & 1, 1);
        }
    }
}

/// The codes of a set of lengths, as RFC 1951 numbers them; nothing is checked.
fn codes(lens: &[u8]) -> Vec<(u32, u32)> {
    let (mut next, mut code) = ([0u32; 17], 0);
    for (n, next) in next.iter_mut().enumerate().skip(1) {
        code = (code + lens.iter().filter(|&&l| l as usize == n - 1 && l > 0).count() as u32) << 1;
        *next = code;
    }
    lens.iter()
        .map(|&n| {
            next[n as usize] += 1;
            (next[n as usize] - 1, n as u32)
        })
        .collect()
}

const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// The header of a dynamic block that sends each length by itself: 13 code length codes of 4 bits and 6 of 5.
fn dynamic(b: &mut Bits, last: bool, literals: &[u8], distances: &[u8]) {
    let mut lens = [4u8; 19];
    lens[13..].fill(5);
    start_dynamic(b, last, literals.len(), distances.len(), &lens);
    let codes = codes(&lens);
    for &n in literals.iter().chain(distances) {
        b.code(codes[n as usize]);
    }
}

fn start_dynamic(b: &mut Bits, last: bool, literals: usize, distances: usize, lens: &[u8; 19]) {
    b.put(last as u32, 1);
    b.put(2, 2);
    b.put(literals as u32 - 257, 5);
    b.put(distances as u32 - 1, 5);
    b.put(15, 4);
    for i in ORDER {
        b.put(lens[i] as u32, 3);
    }
}

fn adler(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

/// The stream around DEFLATE blocks whose output is `data`.
fn zlib(blocks: &Bits, data: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x9c];
    z.extend(&blocks.bytes);
    z.extend(adler(data).to_be_bytes());
    z
}

/// Compares, and says whether the stream is accepted.
#[track_caller]
fn check(pair: &mut Pair, z: &[u8]) -> Result<Vec<u8>, Error> {
    pair.check(z, &[0, 1, 2, 3, 5, 8, 64, 300])
        .unwrap_or_else(|why| panic!("{why}, stream {z:02x?}"))
}

/// The same at every length of the stream.
#[track_caller]
fn check_cut(pair: &mut Pair, z: &[u8]) -> Result<Vec<u8>, Error> {
    for n in 0..z.len() {
        assert!(check(pair, &z[..n]).is_err());
    }
    let with_more: Vec<u8> = z.iter().copied().chain([1, 2, 3, 4, 5]).collect();
    let whole = check(pair, z);
    assert_eq!(whole, check(pair, &with_more));
    whole
}

/// 256 literals and the end on 8 and 9 bits, and 29 lengths: a complete code.
fn usual_literals() -> Vec<u8> {
    let mut lens = vec![0u8; 286];
    // 226 codes of 8 bits and 60 of 9.
    lens[..226].fill(8);
    lens[226..].fill(9);
    lens
}

/// 30 distances: 2 of 4 bits, 28 of 5.
fn usual_distances() -> Vec<u8> {
    let mut lens = vec![5u8; 30];
    lens[..2].fill(4);
    lens
}

#[test]
fn the_helpers_make_complete_codes() {
    let sum = |lens: &[u8]| lens.iter().filter(|&&n| n > 0).map(|&n| 1 << (15 - n)).sum::<u32>();
    assert_eq!((sum(&usual_literals()), sum(&usual_distances())), (1 << 15, 1 << 15));
}

#[test]
fn zlib_headers() {
    let mut pair = Pair::default();
    let mut accepted = 0;
    for head in 0..=u16::MAX {
        let [cmf, flg] = head.to_be_bytes();
        // One fixed block: "a".
        let mut z = vec![cmf, flg, 0x4b, 0x04, 0x00];
        z.extend(adler(b"a").to_be_bytes());
        accepted += pair.check(&z, &[1]).unwrap().is_ok() as u32;
        // Cut anywhere: a dictionary is refused once its name is there, not before.
        for n in (0..z.len()).filter(|_| head % 31 == 0) {
            assert!(pair.check(&z[..n], &[0, 1]).unwrap().is_err(), "{head:x}, {n} bytes");
        }
    }
    // 8 window sizes, 4 levels.
    assert_eq!(accepted, 32);
}

#[test]
fn a_reference_outside_the_advertised_history_is_rejected() {
    let mut pair = Pair::default();
    let data: Vec<u8> = (0..40_000u32).map(|i| ((i * i) >> 7) as u8).collect();
    let mut b = Bits::default();
    b.put(0, 3);
    b.put(0, 5);
    b.bytes.extend([0xff, 0x7f, 0x00, 0x80]);
    b.bytes.extend(&data[..0x7fff]);
    // A match of 3 at distance 32,767.
    let fixed = fixed();
    b.free = 0;
    b.put(1, 1);
    b.put(1, 2);
    b.code(fixed[257]);
    b.code((29, 5));
    b.put(8190, 13);
    b.code(fixed[256]);
    let mut want = data[..0x7fff].to_vec();
    want.extend(&data[..3]);
    let mut z = zlib(&b, &want);
    assert_eq!(check(&mut pair, &z).as_ref(), Ok(&want));
    // The test oracle accepts a reference outside a smaller advertised
    // window. Quasar intentionally enforces the header on every CPU.
    for size in 0..7 {
        let cmf = size * 16 + 8;
        (z[0], z[1]) = (cmf, (31 - (u16::from(cmf) * 256) % 31) as u8);
        let mut decoder = aurora_mesh::inflate::Inflater::new();
        let mut data = Vec::new();
        assert!(matches!(decoder.zlib(&z, want.len(), &mut data), Err(Error::Corrupt(_))));
        assert!(data.is_empty());
        assert!(matches!(decoder.zlib_prefix(&z, &mut vec![0; want.len()]), Err(Error::Corrupt(_))));
    }
}

fn fixed() -> Vec<(u32, u32)> {
    let mut lens = vec![8u8; 288];
    lens[144..256].fill(9);
    lens[256..280].fill(7);
    codes(&lens)
}

#[test]
fn block_types_and_stored_blocks() {
    let mut pair = Pair::default();
    for last in 0..2 {
        let mut b = Bits::default();
        b.put(last | 3 << 1, 3);
        assert!(matches!(check(&mut pair, &zlib(&b, b"")), Err(Error::Corrupt(_))));
    }
    for (len, check_bits, ok) in [
        (0u16, 0xffffu16, true),
        (5, 0xfffa, true),
        (5, 0xfffb, false),
        (5, 5, false),
        (0, 0, false),
        (300, !300, true),
    ] {
        let data: Vec<u8> = (0..len).map(|i| i as u8).collect();
        let mut b = Bits::default();
        // An empty stored block first, then one after a literal: both start at a byte.
        b.put(0, 8);
        b.bytes.extend([0, 0, 0xff, 0xff]);
        b.free = 0;
        b.put(1 << 1, 3);
        let fixed = fixed();
        b.code(fixed[b'x' as usize]);
        b.code(fixed[256]);
        b.put(1, 3);
        b.free = 0;
        b.bytes.extend(len.to_le_bytes());
        b.bytes.extend(check_bits.to_le_bytes());
        b.bytes.extend(&data);
        let whole: Vec<u8> = [b"x", &data[..]].concat();
        let got = check_cut(&mut pair, &zlib(&b, &whole));
        assert_eq!(got.is_ok(), ok);
    }
}

#[test]
fn numbers_of_codes() {
    let mut pair = Pair::default();
    let mut refused = vec![];
    for literals in 257..=288 {
        for distances in 1..=32 {
            // Complete codes whatever their number: "a", the end, a length; two distances.
            let mut lit = vec![0u8; literals];
            (lit[97], lit[256]) = (1, 1);
            let mut dist = vec![0u8; distances];
            dist[0] = 1;
            let mut b = Bits::default();
            dynamic(&mut b, true, &lit, &dist);
            b.put(0, 1);
            b.put(1, 1);
            if check(&mut pair, &zlib(&b, b"a")).is_err() {
                refused.push((literals, distances));
            }
        }
    }
    let want: Vec<_> = (257..=288)
        .flat_map(|l| (1..=32).map(move |d| (l, d)))
        .filter(|&(l, d)| l > 286 || d > 30)
        .collect();
    assert_eq!(refused, want);
}

#[test]
fn code_length_codes() {
    let mut pair = Pair::default();
    // By hand: none (accepted, each length is then one bit that says 0: no end-of-block code), one code, incomplete, over-subscribed.
    let mut sets = vec![[0u8; 19]];
    for (lens, values) in [
        (&[1u8][..], &[0usize][..]),
        (&[1], &[8]),
        (&[7], &[1]),
        (&[1, 2], &[0, 8]),
        (&[1, 1, 1], &[0, 8, 9]),
        (&[1, 1], &[0, 1]),
    ] {
        let mut set = [0u8; 19];
        for (&n, &v) in lens.iter().zip(values) {
            set[v] = n;
        }
        sets.push(set);
    }
    let mut random = Random(0x1234_5678_9abc);
    for _ in 0..3000 {
        sets.push(std::array::from_fn(|_| if random.below(3) > 0 { random.below(8) as u8 } else { 0 }));
    }
    // Complete ones: a split code, spread over random symbols.
    for _ in 0..3000 {
        let mut lens = vec![0u8];
        while lens.len() < 2 + random.below(18) {
            let i = random.below(lens.len());
            if lens[i] < 7 {
                lens[i] += 1;
                lens.push(lens[i]);
            }
        }
        lens.resize(19, 0);
        for i in 0..19 {
            lens.swap(i, random.below(19));
        }
        sets.push(std::array::from_fn(|i| lens[i]));
    }
    let mut kinds = [0; 2];
    for set in sets {
        let mut b = Bits::default();
        start_dynamic(&mut b, true, 257 + random.below(30), 1 + random.below(30), &set);
        for _ in 0..100 {
            b.put(random.number() as u32, 32);
        }
        kinds[check(&mut pair, &zlib(&b, b"")).is_err() as usize] += 1;
    }
    assert!(kinds[1] > 5000);
}

#[test]
fn repeated_lengths() {
    let mut pair = Pair::default();
    // Codes of 2 bits for 0, 16, 18 and 1.
    let mut lens = [0u8; 19];
    (lens[0], lens[1], lens[16], lens[18]) = (2, 2, 2, 2);
    let c = codes(&lens);
    // Each item: symbol, extra bits' value. 97 zeros, 1 (a), 158 zeros, 1 (end), then the distances.
    let zeros = |n: u32| (18usize, n - 11);
    let start = [zeros(97), (1, 0), zeros(138), zeros(20), (1, 0)];
    type Items<'a> = &'a [(usize, u32)];
    let cases: [(Items, usize, bool); 9] = [
        (&[(1, 0)], 1, true),
        // The end's length repeated by the distances: four codes of one bit.
        (&[(16, 1)], 4, false),
        (&[(0, 0), (16, 0)], 4, true),
        (&[(0, 0), (16, 1)], 4, false),
        (&[(0, 0), (16, 3)], 4, false),
        (&[zeros(11)], 11, true),
        (&[zeros(12)], 11, false),
        (&[(1, 0), (0, 0), (16, 3)], 8, true),
        (&[(1, 0), (1, 0), zeros(28)], 30, true),
    ];
    for (items, distances, ok) in cases {
        let mut b = Bits::default();
        start_dynamic(&mut b, true, 257, distances, &lens);
        for &(symbol, extra) in start.iter().chain(items) {
            b.code(c[symbol]);
            b.put(extra, [2, 0, 7][if symbol < 16 { 1 } else { symbol - 16 }]);
        }
        b.put(0b100, 3);
        let got = check_cut(&mut pair, &zlib(&b, b"aa"));
        assert_eq!(got.is_ok(), ok, "{items:?}");
    }
    // A repetition with nothing before it.
    let mut b = Bits::default();
    start_dynamic(&mut b, true, 257, 1, &lens);
    b.code(c[16]);
    b.put(0, 300);
    assert!(check_cut(&mut pair, &zlib(&b, b"")).is_err());
}

#[test]
fn sets_of_literal_codes() {
    let mut pair = Pair::default();
    let mut try_set = |lens: &[(usize, u8)], bits: (u32, u32), data: &[u8]| {
        let mut lit = vec![0u8; 286];
        lens.iter().for_each(|&(symbol, n)| lit[symbol] = n);
        let mut b = Bits::default();
        dynamic(&mut b, true, &lit, &[0]);
        b.code(bits);
        check_cut(&mut pair, &zlib(&b, data)).is_ok()
    };
    // Only the end, on one bit: accepted, and its other value refused when met.
    assert!(try_set(&[(256, 1)], (0, 1), b""));
    assert!(!try_set(&[(256, 1)], (1, 1), b""));
    // Incomplete otherwise.
    assert!(!try_set(&[(256, 2)], (0, 2), b""));
    assert!(!try_set(&[(256, 2), (97, 2), (98, 2)], (0b0010, 4), b"a"));
    // No end-of-block code, complete or not.
    assert!(!try_set(&[(97, 1), (98, 1)], (0, 1), b"a"));
    assert!(!try_set(&[(97, 1)], (0, 1), b"a"));
    // Over-subscribed, with and without a code of 15 bits.
    assert!(!try_set(&[(97, 1), (98, 1), (256, 1)], (1, 1), b""));
    assert!(!try_set(&[(97, 1), (256, 1), (98, 15)], (1, 1), b""));
    // Complete.
    assert!(try_set(&[(97, 1), (98, 2), (256, 2)], (0b01011, 5), b"ab"));
    let ladder: Vec<(usize, u8)> = (1..15).map(|n| (n as usize, n)).chain([(200, 15), (256, 15)]).collect();
    assert!(try_set(&ladder, ((0x7ffe << 15) | 0x7fff, 30), &[200]));
}

#[test]
fn sets_of_distance_codes() {
    let mut pair = Pair::default();
    let mut lit = vec![0u8; 258];
    (lit[97], lit[256], lit[257]) = (1, 2, 2);
    // "a", then a match of 3 whose distance has these bits, then the end.
    let mut try_set = |lens: &[u8], bits: (u32, u32), extra: (u32, u32)| {
        let mut b = Bits::default();
        dynamic(&mut b, true, &lit, lens);
        for _ in 0..5 {
            b.code((0, 1));
        }
        b.code((3, 2));
        b.code(bits);
        b.put(extra.0, extra.1);
        b.code((2, 2));
        check_cut(&mut pair, &zlib(&b, b"aaaaaaaa"))
    };
    let no = |r: Result<Vec<u8>, Error>| assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
    // None: accepted if it is not used.
    no(try_set(&[0], (0, 1), (0, 0)));
    // One of one bit: accepted, its other value refused when met.
    assert!(try_set(&[1], (0, 1), (0, 0)).is_ok());
    no(try_set(&[1], (1, 1), (0, 0)));
    no(try_set(&[2], (0, 2), (0, 0)));
    no(try_set(&[1, 2], (0, 1), (0, 0)));
    assert!(try_set(&[1, 1], (1, 1), (0, 0)).is_ok());
    no(try_set(&[1, 1, 1], (0, 1), (0, 0)));
    // Distances 5 and 6: at the start of the output, and before it.
    assert!(try_set(&[1, 0, 0, 0, 1], (1, 1), (0, 1)).is_ok());
    no(try_set(&[1, 0, 0, 0, 1], (1, 1), (1, 1)));
    let mut ladder: Vec<u8> = (1..16).collect();
    ladder.push(15);
    no(try_set(&ladder, (0x7fff, 15), (0, 6)));
    ladder.reverse();
    assert!(try_set(&ladder, (0x7ffe, 15), (0, 0)).is_ok());
    // Unused.
    let mut b = Bits::default();
    dynamic(&mut b, true, &lit, &[0]);
    b.code((0b010, 3));
    assert_eq!(check_cut(&mut pair, &zlib(&b, b"a")), Ok(b"a".to_vec()));
}

/// A code that means nothing right at the end of the input, wherever that is in a byte: the input is too short, not wrong, as long as no
/// bit of the code is there.
#[test]
fn invalid_codes_at_the_end_of_the_input() {
    let mut pair = Pair::default();
    let mut lit = vec![0u8; 258];
    (lit[97], lit[256], lit[257]) = (1, 2, 2);
    for distances in [&[0u8][..], &[1]] {
        for before in 1..60 {
            let mut b = Bits::default();
            dynamic(&mut b, true, &lit, distances);
            (0..before).for_each(|_| b.code((0, 1)));
            b.code((3, 2));
            b.put(0xffff, 16);
            assert!(check_cut(&mut pair, &zlib(&b, b"")).is_err());
        }
    }
    // The other value of an end-of-block code alone.
    let mut lit = vec![0u8; 257];
    lit[256] = 1;
    for sent in 1..9 {
        let mut b = Bits::default();
        // Empty fixed blocks, of 10 bits.
        (0..sent).for_each(|_| b.put(2, 10));
        dynamic(&mut b, true, &lit, &[0]);
        b.put(0xff, 8);
        let _ = check_cut(&mut pair, &zlib(&b, b""));
    }
}

#[test]
fn reserved_symbols_of_the_fixed_code() {
    let mut pair = Pair::default();
    let fixed = fixed();
    for before in [0, 1, 7, 64, 200] {
        let start = |b: &mut Bits| {
            b.put(3, 3);
            (0..before).for_each(|i| b.code(fixed[(i * 37 % 256) as usize]));
        };
        for (symbol, &code) in fixed.iter().enumerate().skip(257) {
            let mut b = Bits::default();
            start(&mut b);
            b.code(code);
            b.put(0, 40);
            let got = check_cut(&mut pair, &zlib(&b, b""));
            assert!(got.is_err() && (symbol < 286 || matches!(got, Err(Error::Corrupt(_)))));
        }
        for distance in 0..32 {
            let mut b = Bits::default();
            start(&mut b);
            b.code(fixed[257]);
            b.code((distance, 5));
            b.put(0, 40);
            assert!(check_cut(&mut pair, &zlib(&b, b"")).is_err());
        }
    }
}

#[test]
fn every_match_of_the_fixed_code() {
    let mut pair = Pair::default();
    let mut random = Random(77);
    let fixed = fixed();
    for len in 3..=258u32 {
        for _ in 0..12 {
            let distance = 1 + random.below_one_of(&[2, 8, 16, 40, 300, 5000]);
            let mut b = Bits::default();
            b.put(3, 3);
            let mut data = vec![];
            for _ in 0..distance + random.below(4) {
                data.push(random.number() as u8);
                b.code(fixed[data[data.len() - 1] as usize]);
            }
            for _ in 0..3 {
                put_match(&mut b, &fixed, &(0..32).map(|i| (i, 5)).collect::<Vec<_>>(), len, distance as u32);
                (0..len).for_each(|_| data.push(data[data.len() - distance]));
            }
            b.code(fixed[256]);
            assert_eq!(check(&mut pair, &zlib(&b, &data)), Ok(data));
        }
    }
}

/// The symbol, extra bits and their number of a value, in a table of `(base, extra)`.
fn symbol(value: u32, table: impl Iterator<Item = (u32, u32)>) -> (usize, u32, u32) {
    let (i, (base, extra)) = table.enumerate().filter(|&(_, (base, _))| base <= value).last().unwrap();
    (i, value - base, extra)
}

fn put_match(b: &mut Bits, literals: &[(u32, u32)], distances: &[(u32, u32)], len: u32, distance: u32) {
    const BASES: [u32; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
    ];
    let extra = |i: usize| if (8..28).contains(&i) { i as u32 / 4 - 1 } else { 0 };
    let (i, rest, n) = symbol(len, (0..29).map(|i| (BASES[i], extra(i))));
    b.code(literals[257 + i]);
    b.put(rest, n);
    let mut base = 1;
    let (i, rest, n) = symbol(
        distance,
        (0..30u32).map(|i| {
            let extra = (i / 2).saturating_sub(1);
            base += 1 << extra;
            (base - (1 << extra), extra)
        }),
    );
    b.code(distances[i]);
    b.put(rest, n);
}

/// A complete code of `n` symbols among `lens`, none longer than `max`: a tree split at random.
fn split_code(random: &mut Random, lens: &mut [u8], must: &[usize], n: usize, max: u8) {
    let n = n.clamp(2, lens.len());
    let mut leaves = vec![0u8];
    // A bias toward deep leaves now and then, for long codes.
    let deep = random.below(3) == 0;
    while leaves.len() < n {
        let i = if deep && random.below(4) > 0 {
            leaves.len() - 1
        } else {
            random.below(leaves.len())
        };
        if leaves[i] < max {
            leaves[i] += 1;
            leaves.push(leaves[i]);
        }
    }
    for i in 0..n {
        leaves.swap(i, random.below(n));
    }
    let mut symbols: Vec<usize> = (0..lens.len()).filter(|s| !must.contains(s)).collect();
    for i in 0..symbols.len() {
        symbols.swap(i, random.below(lens.len() - must.len()));
    }
    for (&s, &l) in must.iter().chain(&symbols).zip(&leaves) {
        lens[s] = l;
    }
}

/// Streams of the right form, with random codes and symbols, and sometimes a mistake.
#[test]
fn random_streams_of_the_grammar() {
    let mut pair = Pair::default();
    let mut random = Random(0xdead_beef_1234);
    let (mut good, mut bad) = (0, 0);
    let rounds = if cfg!(debug_assertions) { 600 } else { 6000 };
    for round in 0..rounds {
        let (mut b, mut data) = (Bits::default(), Vec::<u8>::new());
        let blocks = 1 + random.below(3);
        for block in 0..blocks {
            let last = block + 1 == blocks;
            let (mut lit, mut dist) = (vec![0u8; 257 + random.below(30)], vec![0u8; 1 + random.below(30)]);
            let (lit, dist) = if random.below(4) == 0 {
                b.put(last as u32 | 2, 3);
                (fixed(), (0..32).map(|i| (i, 5)).collect::<Vec<_>>())
            } else {
                let n = 2 + random.below_one_of(&[10, 100, lit.len()]);
                split_code(&mut random, &mut lit, &[256], n, 15);
                match random.below(5) {
                    0 => {}
                    1 => dist[0] = 1,
                    _ => {
                        let n = 2 + random.below(dist.len());
                        if dist.len() > 1 {
                            split_code(&mut random, &mut dist, &[], n, 15);
                        }
                    }
                }
                // Now and then, one length changed: a code over-subscribed or incomplete.
                if random.below(12) == 0 {
                    let i = random.below(lit.len());
                    lit[i] = random.below(16) as u8;
                }
                if random.below(12) == 0 {
                    let i = random.below(dist.len());
                    dist[i] = random.below(16) as u8;
                }
                dynamic(&mut b, last, &lit, &dist);
                (codes(&lit), codes(&dist))
            };
            let literals: Vec<usize> = (0..256).filter(|&i| lit[i].1 > 0).collect();
            for _ in 0..random.below_one_of(&[5, 60, 800]) {
                let (len, distance) = (3 + random.below_one_of(&[8, 40, 256]) as u32, 1 + random.below(data.len().max(1)));
                let (symbol, _, _) = symbol(
                    distance as u32,
                    (0..30u32).map(|i| (if i < 2 { i + 1 } else { ((2 + i % 2) << (i / 2 - 1)) + 1 }, 0)),
                );
                let known = len < 259 && !data.is_empty() && symbol < dist.len() && dist[symbol].1 > 0;
                if known && random.below(3) == 0 && length_symbol(len) + 257 < lit.len() && lit[257 + length_symbol(len)].1 > 0 {
                    put_match(&mut b, &lit, &dist, len, distance as u32);
                    (0..len).for_each(|_| data.push(data[data.len() - distance]));
                } else if random.below(600) == 0 {
                    // Any bits.
                    b.put(random.number() as u32, 16);
                } else if let Some(&s) = literals.get(random.below(literals.len())) {
                    b.code(lit[s]);
                    data.push(s as u8);
                }
            }
            b.code(lit[256]);
        }
        let z = zlib(&b, &data);
        let sizes = [0, 1, 64, data.len(), data.len() + 1, random.below(data.len() + 2)];
        let got = pair.check(&z, &sizes).unwrap_or_else(|why| panic!("{round}: {why}"));
        if got.is_ok() {
            good += 1
        } else {
            bad += 1
        }
        for _ in 0..3 {
            let n = random.below(z.len());
            let _ = pair
                .check(&z[..n], &sizes)
                .unwrap_or_else(|why| panic!("{round}, cut at {n}: {why}"));
            let mut z = z.clone();
            for _ in 0..1 + random.below(3) {
                let bit = random.below(z.len() * 8);
                z[bit / 8] ^= 1 << (bit % 8);
            }
            let _ = pair.check(&z, &sizes).unwrap_or_else(|why| panic!("{round}, bits changed: {why}"));
        }
    }
    assert!(good > rounds / 6 && bad > rounds / 12, "{good} good, {bad} bad");
}

fn length_symbol(len: u32) -> usize {
    match len {
        258 => 28,
        3..=10 => len as usize - 3,
        _ => {
            let top = (len - 3).ilog2();
            (4 * (top - 1) + ((len - 3) >> (top - 2) & 3)) as usize
        }
    }
}

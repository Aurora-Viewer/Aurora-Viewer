//! What the lanes could get wrong: steps of the most bits, long codes, distances at the limit, lanes that never fall on the true symbols,
//! blocks of every size around the thresholds.
use super::make::{Block, distance_of, length_of, random_code, random_stream};
use super::reference::{LIMIT, Pair, Random, compress, repair};
use aurora_mesh::inflate::Error;

/// The most bits per step there can be: only matches, their codes long, their extra bits many, at any phase of the refills.
#[test]
fn matches_of_the_most_bits() {
    let mut pair = Pair::default();
    let mut r = Random(31);
    for round in 0..60 {
        // Lengths with extra bits on 8 to 10 bits or more, distances with 9 to 13 extra bits on 3 to 15.
        let mut ll = vec![0u8; 286];
        let deep = 9 + round % 5;
        (ll[0], ll[1], ll[2], ll[3]) = (1, 2, 3, 4);
        // The last sixteenth: 28 codes in a comb down to `deep` bits, whose last leaves hold the lengths of 1 to 5 extra bits.
        let mut leaves = vec![4u8];
        while leaves.len() < 28 {
            let i = (0..leaves.len()).filter(|i| leaves[*i] < deep as u8).min_by_key(|i| leaves[*i]);
            let Some(i) = i else { break };
            leaves[i] += 1;
            leaves.push(leaves[i]);
        }
        let mut names: Vec<usize> = (256..286).collect();
        let shift = r.below(names.len());
        names[1..].rotate_left(shift.min(28));
        leaves.iter().zip(&names).for_each(|(l, s)| ll[*s] = *l);
        let d = random_code(&mut r, 30, 30, None, [15, 10, 7][round % 3]);
        let mut b = Block::new(&ll, &d);
        for i in 0..33_000 {
            b.literal((i % 4) as u8);
        }
        let lengths: Vec<usize> = (0..29).filter(|s| ll[257 + s] > 0).collect();
        for _ in 0..6000 {
            for _ in 0..r.below(5) / 3 {
                b.literal(r.below(4) as u8);
            }
            let l = lengths[r.below(lengths.len())];
            let ds = 30 - 1 - r.below(12);
            let (extra, dextra) = (r.number() as u32, r.number() as u32);
            b.copy(l, extra & ((1 << length_of(l).1) - 1), ds, dextra & ((1 << distance_of(ds).1) - 1));
        }
        let (z, out) = b.end();
        assert!(pair.check(&z, &[64]).unwrap() == Ok(out), "round {round}");
    }
}

/// 264 codes of 11 to 15 bits fill five pages of the long codes, the most there can be.
#[test]
fn every_page_of_long_codes() {
    let mut lens = vec![1u8, 2, 4, 5, 6, 7, 8, 9];
    lens.extend([11; 259]);
    lens.extend([12, 13, 14, 15, 15]);
    assert_eq!(lens.iter().map(|l| 1u32 << (15 - l)).sum::<u32>(), 1 << 15);
    let mut pair = Pair::default();
    let mut r = Random(17);
    for round in 0..20 {
        let mut ll = vec![0u8; 286];
        let mut names: Vec<usize> = (0..286).collect();
        for i in 0..286 {
            names.swap(i, i + r.below(286 - i));
        }
        let at = names.iter().position(|s| *s == 256).unwrap();
        names.swap(at, r.below(lens.len()));
        lens.iter().zip(&names).for_each(|(l, s)| ll[*s] = *l);
        let mut b = Block::new(&ll, &[1, 1]);
        let used: Vec<usize> = names[..lens.len()].iter().copied().filter(|s| *s != 256).collect();
        let first = used.iter().find(|s| **s < 256).copied().unwrap();
        (0..2).for_each(|_| b.literal(first as u8));
        for _ in 0..12_000 {
            let s = used[r.below(used.len())];
            if s < 256 {
                b.literal(s as u8);
            } else {
                let extra = r.number() as u32 & ((1 << length_of(s - 257).1) - 1);
                b.copy(s - 257, extra, r.below(2), 0);
            }
        }
        let (z, out) = b.end();
        assert!(pair.check(&z, &[64]).unwrap() == Ok(out), "round {round}");
    }
}

/// A distance of all the bytes produced is right, one more is refused: wherever it stands, by the chain or by any lane.
#[test]
fn distances_at_the_limit() {
    let mut other = vec![];
    let mut pair = Pair::default();
    let mut ll = vec![0u8; 286];
    ll[..8].fill(4);
    ll[8] = 2;
    ll[9..13].fill(5);
    ll[256..258].fill(4);
    let d: Vec<u8> = (0..30).map(|i| if i < 2 { 4 } else { 5 }).collect();
    let mut r = Random(6);
    for before in (1..300).chain((300..12_000).step_by(371)) {
        for over in [0, 1] {
            let mut b = Block::new(&ll, &d);
            (0..before).for_each(|_| b.literal(r.below(9) as u8));
            let dist = before as u32 + over;
            let s = (0..30).rev().find(|s| distance_of(*s).0 <= dist).unwrap();
            b.copy(0, 0, s, dist - distance_of(s).0);
            (0..2500).for_each(|_| b.literal(r.below(9) as u8));
            let (z, out) = b.end();
            let expected = if over == 0 { Ok(out) } else { Err(Error::Corrupt("")) };
            assert!(pair.check(&z, &[64]).unwrap() == expected, "{before} bytes, {over} too far");
            // Refused for its distance: a refusal by the checksum would mean that a byte before the output was read.
            for (name, i) in pair.decoders.iter_mut().filter(|_| over == 1) {
                assert_eq!(
                    i.zlib(&z, LIMIT, &mut other),
                    Err(Error::Corrupt("distance before the start of the output")),
                    "{name}, {before} bytes"
                );
            }
        }
    }
}

#[test]
fn random_codes() {
    let mut pair = Pair::default();
    let mut r = Random(0x1234_5678_9abc_def1);
    for i in 0..if cfg!(debug_assertions) { 40 } else { 400 } {
        let (blocks, most) = (1 + r.below(4), [40, 600, 3000, 20_000][i % 4]);
        let z = random_stream(&mut r, blocks, most);
        let whole = pair.check(&z, &[0, 1, 64, 1000]).unwrap_or_else(|why| panic!("{i}: {why}"));
        assert!(whole.is_ok(), "the generator makes valid streams: {i}");
        // The same ones damaged and cut.
        for _ in 0..12 {
            let mut bad = z.clone();
            let bit = r.below(8 * bad.len());
            bad[bit / 8] ^= 1 << (bit % 8);
            let mut again = bad.clone();
            repair(&mut again);
            for z in [&bad[..], &again, &z[..r.below(z.len())]] {
                let _ = pair.check(z, &[64]).unwrap_or_else(|why| panic!("{i}, damaged: {why}"));
            }
        }
    }
}

/// With codes of one length, a lane that starts between two symbols never falls on one: each run of the lanes gives the first one's work
/// only, and the single chain does the rest.
#[test]
fn lanes_that_never_synchronise() {
    let mut pair = Pair::default();
    let mut r = Random(8);
    for (bits, distances) in [(8u8, 0usize), (8, 16), (7, 4), (6, 0), (5, 2)] {
        let n = 1 << bits;
        for symbols in [100, 700, 5000, 40_000] {
            // As many lengths of match as distances, the end of the block, then literals.
            let mut ll = vec![0u8; 286];
            let lengths = if distances > 0 { 8 } else { 0 };
            ll[256..257 + lengths].fill(bits);
            ll[..n - 1 - lengths].fill(bits);
            let d = vec![distances.max(2).ilog2() as u8; distances.max(2)];
            let mut b = Block::new(&ll, &d);
            for i in 0..symbols {
                if lengths > 0 && i > 300 && r.below(3) == 0 {
                    let ds = r.below(distances);
                    b.copy(r.below(lengths), 0, ds, r.number() as u32 & ((1 << distance_of(ds).1) - 1));
                } else {
                    b.literal(r.below(n - 1 - lengths) as u8);
                }
            }
            let (z, out) = b.end();
            assert!(
                pair.check(&z, &[64]).unwrap() == Ok(out),
                "{bits} bits, {distances} distances, {symbols} symbols"
            );
        }
    }
}

/// Every number of symbols around the sizes where the way to decode changes, and the output limit at the end and near it.
#[test]
fn blocks_of_every_size() {
    let mut pair = Pair::default();
    let mut r = Random(21);
    let ll = random_code(&mut r, 286, 200, Some(256), 12);
    let d = random_code(&mut r, 30, 20, None, 9);
    let literals: Vec<u8> = (0..256).filter(|&s| ll[s] > 0).map(|s| s as u8).collect();
    for symbols in (0..80).chain((80..3000).step_by(13)).chain((3000..40_000).step_by(1999)) {
        let mut b = Block::new(&ll, &d);
        (0..symbols).for_each(|_| b.literal(literals[r.below(literals.len())]));
        let (z, out) = b.end();
        let n = out.len();
        let whole = pair.check(&z, &[64, n]).unwrap();
        assert!(whole.as_ref() == Ok(&out), "{symbols} symbols");
        for max in [0, n / 2, n.saturating_sub(1), n, n + 1] {
            pair.check_limit(&z, &whole, max).unwrap();
        }
    }
}

/// A block that never ends within the input, or a bomb, stays within the output limit in memory.
#[test]
fn memory_is_bounded() {
    let z = compress(&vec![7; 200 << 20], 9);
    for (name, inflater) in &mut Pair::default().decoders {
        let mut out = vec![];
        assert_eq!(inflater.zlib(&z, 1 << 20, &mut out), Err(Error::TooLarge));
        assert!(out.capacity() < 8 << 20, "{name}: {}", out.capacity());
    }
}

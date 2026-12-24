//! Streams of a real compressor, whole, cut, damaged; limits of the output.
use super::reference::{LIMIT, Pair, Random, compress, data, prefix, repair};
use aurora_mesh::inflate::{Error, Inflater, Prefix};

#[test]
fn round_trips() {
    let (mut random, mut pair) = (Random(1), Pair::default());
    for round in 0..if cfg!(debug_assertions) { 100 } else { 500 } {
        let n = [random.below(20), random.below(1000), random.below(5000), random.below(200_000)][round % 4];
        let data = data(&mut random, n);
        for level in [0, 1, 6, 9] {
            let z = compress(&data, level);
            assert_eq!(pair.check(&z, &[64, 1000]).unwrap().as_ref(), Ok(&data), "{n} bytes, level {level}");
        }
    }
}

#[test]
fn every_cut_of_a_few_streams() {
    let (mut random, mut pair) = (Random(2), Pair::default());
    for (n, level) in [(1, 6), (40, 6), (300, 6), (900, 9), (2500, 6), (2500, 0), (6000, 1)] {
        let z = compress(&data(&mut random, n), level);
        for cut in 0..z.len() {
            assert!(pair.check(&z[..cut], &[64]).unwrap().is_err(), "{n} bytes cut at {cut}");
        }
    }
}

#[test]
fn damaged_streams() {
    let (mut random, mut pair) = (Random(3), Pair::default());
    let (mut accepted, mut repaired) = (0, 0);
    let rounds = if cfg!(debug_assertions) { 30 } else { 200 };
    for round in 0..rounds {
        let n = [200, 2000, 30_000][round % 3];
        let z = compress(&data(&mut random, n), [1, 6, 9][round % 3]);
        for _ in 0..100 {
            let mut z = z.clone();
            for _ in 0..1 + random.below(3) {
                // Often in the headers, where the rules are.
                let at = if random.below(2) == 0 {
                    random.below(120.min(z.len()))
                } else {
                    random.below(z.len())
                };
                match random.below(3) {
                    0 => z[at] = random.number() as u8,
                    _ => z[at] ^= 1 << random.below(8),
                }
            }
            accepted += pair.check(&z, &[64]).unwrap().is_ok() as u32;
            // With the checksum of the new content: the bytes themselves are compared.
            repair(&mut z);
            repaired += pair.check(&z, &[64]).unwrap().is_ok() as u32;
        }
    }
    assert!(accepted < rounds as u32 && repaired > 25 * rounds as u32, "{accepted}, {repaired}");
}

#[test]
fn random_bytes() {
    let (mut random, mut pair) = (Random(4), Pair::default());
    for _ in 0..200_000 {
        let mut z = vec![0x78, 0x9c];
        // The block's type chosen, a dynamic one most often.
        z.push(random.number() as u8 & !6 | [0, 2, 4, 4, 4, 6][random.below(6)]);
        z.extend((0..random.below(200)).map(|_| random.number() as u8));
        let _ = pair.check(&z, &[3, 64]).unwrap();
    }
}

#[test]
fn limits_of_the_output() {
    let mut random = Random(5);
    let mut out = vec![1, 2, 3];
    for (_, mut inflater) in Pair::default().decoders {
        for n in [0, 1, 2, 31, 32, 33, 700, 5000, 100_000] {
            for data in [data(&mut random, n), vec![0; n]] {
                for level in [0, 6] {
                    let z = compress(&data, level);
                    assert_eq!(inflater.zlib(&z, n, &mut out), Ok(()));
                    assert_eq!(out, data);
                    for max in (n.saturating_sub(300)..n).chain([0, n / 2]).filter(|&max| max < n) {
                        assert_eq!(inflater.zlib(&z, max, &mut out), Err(Error::TooLarge), "{n} bytes, {max} allowed");
                        assert!(out.is_empty());
                    }
                }
            }
        }
        assert_eq!(inflater.zlib(&[], LIMIT, &mut out), Err(Error::Empty));
        assert_eq!(inflater.zlib(&[0x78], LIMIT, &mut out), Err(Error::Truncated));
    }
}

/// The limit of a mesh section, and which error wins when the output is too large and the stream is wrong or cut after that.
#[test]
fn limit_of_a_section() {
    let mut out = vec![];
    for level in [0, 9] {
        let exact = compress(&vec![0; LIMIT], level);
        let over = compress(&vec![0; LIMIT + 1], level);
        let far = compress(&vec![0; LIMIT + 200_000], level);
        let mut broken = far.clone();
        let at = broken.len() - 20;
        broken[at..].fill(0xff);
        for (z, wanted) in [
            (&exact[..], Ok(())),
            (&over, Err(Error::TooLarge)),
            (&far, Err(Error::TooLarge)),
            (&broken, Err(Error::TooLarge)),
            (&far[..far.len() - 30], Err(Error::TooLarge)),
            (&exact[..exact.len() - 4], Err(Error::Truncated)),
        ] {
            for (name, mut inflater) in Pair::default().decoders {
                assert_eq!(inflater.zlib(z, LIMIT, &mut out), wanted, "{name}, level {level}");
            }
        }
    }
}

#[test]
fn beginnings() {
    let mut random = Random(6);
    let mut inflater = Inflater::new();
    let data = data(&mut random, 5000);
    let z = compress(&data, 6);
    let mut out = [0; 64];
    // What the viewer asks: the first bytes of the output from those of the input.
    assert_eq!(inflater.zlib_prefix(&z[..1024], &mut out), Ok(Prefix { len: 64, finished: false }));
    assert_eq!(out, data[..64]);
    let short = compress(&data[..64], 6);
    assert_eq!(inflater.zlib_prefix(&short, &mut out), Ok(Prefix { len: 64, finished: true }));
    assert_eq!(
        inflater.zlib_prefix(&short[..short.len() - 1], &mut out),
        Ok(Prefix { len: 64, finished: false })
    );
    assert_eq!(inflater.zlib_prefix(&short[..1], &mut out), Ok(Prefix { len: 0, finished: false }));
    assert_eq!(inflater.zlib_prefix(&[], &mut out), Err(Error::Empty));
}

/// One per thread, or handed from one to another.
#[test]
fn a_decoder_can_change_threads() {
    let mut inflater = Inflater::new();
    let data = data(&mut Random(7), 100_000);
    let z = compress(&data, 6);
    for _ in 0..3 {
        let (z, data) = (&z, &data);
        inflater = std::thread::scope(|s| {
            let work = s.spawn(move || {
                let mut out = vec![];
                assert_eq!(inflater.zlib(z, LIMIT, &mut out), Ok(()));
                assert!(out == *data);
                inflater
            });
            work.join().unwrap()
        });
    }
}

/// Bits read past the end of the input are zeros of the decoder's own, and what they decode to does not count: a stream cut there is too
/// large only if what it really holds is.
#[test]
fn cut_near_the_limit() {
    let mut random = Random(7);
    let mut out = vec![];
    let mut too_large = 0;
    for (n, level) in [(300, 9), (1500, 6), (1500, 0), (4000, 9), (4000, 1)] {
        // Few values: a code of zeros only is then a literal or a match of a dynamic block.
        let data: Vec<u8> = (0..n)
            .map(|_| [7, 7, 7, 9, 12, 200, 31, 5][random.below(8)] + random.below(2) as u8)
            .collect();
        let z = compress(&data, level);
        for (_, mut inflater) in Pair::default().decoders {
            for cut in (2..z.len()).step_by(if cfg!(debug_assertions) || n > 2000 { 7 } else { 1 }) {
                let z = &z[..cut];
                let there = prefix(z, &mut vec![0; n + 1]).unwrap().len;
                for max in there.saturating_sub(3)..there + 300.min(n) {
                    if max > there + 5 && max % 41 != 0 {
                        continue;
                    }
                    let want = if there > max { Error::TooLarge } else { Error::Truncated };
                    too_large += (there > max) as u32;
                    assert_eq!(
                        inflater.zlib(z, max, &mut out),
                        Err(want),
                        "{n} bytes, level {level}, cut at {cut}, {there} there, {max} allowed"
                    );
                }
            }
        }
    }
    assert!(too_large > 100);
}

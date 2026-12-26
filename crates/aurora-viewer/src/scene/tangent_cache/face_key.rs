//! The name of a mesh level in the cache of the tangents: 128 bits of all that
//! its tangents are made of, and of a secret of the cache.
//!
//! Four sums go through the level side by side, 32 bytes at a time. Each word of
//! 64 bits goes in two of them, beside two different words: two levels that
//! differ anywhere have the same name only when two sums meet by chance, some
//! 2^-120 for two levels chosen by whoever does not know the secret. A step is
//! one multiplication of 64 bits by 64, its two halves folded into one, which any
//! processor has. SHA-256 took 143 ns a triangle on one without instructions for
//! it, more than the tangents themselves; this takes 4 (a Core i3-3240,
//! 2026-12-24).
//!
//! The numbers are checked on the way: a level with one that is infinite or not a
//! number has no name.

/// What a cache names its levels with.
#[derive(Clone)]
pub(super) struct Secret {
    first: [u64; 4],
    with: [u64; 4],
    last: [u64; 8],
}

/// All that the tangents of a face are made of, but for the matrix that brings
/// its vertices.
#[derive(Clone, Copy)]
pub(super) struct Content<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub uvs: &'a [[f32; 2]],
    pub indices: &'a [u16],
    pub scale: [f32; 3],
}

#[inline(always)]
fn fold(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

/// The end of SplitMix64: each bit of the input changes half of those of the
/// output.
fn stir(x: u64) -> u64 {
    let x = (x ^ x >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ x >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ x >> 31
}

impl Secret {
    /// `about`: what else the tangents depend on (the format of the cache, the
    /// system, the processor).
    pub fn new(seed: [u64; 4], about: &str) -> Self {
        let mut seed = seed.map(|s| s ^ about.len() as u64);
        for (i, bytes) in about.as_bytes().chunks(8).enumerate() {
            let word = bytes.iter().fold(0, |word, &b| word << 8 | u64::from(b));
            seed[i % 4] = stir(seed[i % 4] ^ word);
        }
        // Each number is made of all four words.
        let made = |i: usize| (0..4).fold(i as u64 + 1, |x, k| stir(x.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed[(i + k) % 4]));
        Self {
            first: std::array::from_fn(made),
            with: std::array::from_fn(|i| made(i + 4)),
            last: std::array::from_fn(|i| made(i + 8)),
        }
    }

    /// The name of a level, from its faces in their order and the matrix that
    /// brings their vertices; none where one of the numbers is not finite.
    pub fn name<'a>(&self, faces: impl IntoIterator<Item = Content<'a>>, bind: Option<&[f32; 16]>) -> Option<u128> {
        let mut sums = Sums {
            of: self.first,
            with: self.with,
            odd: 0,
        };
        sums.eat([u64::from(bind.is_some()), 0, 0, 0]);
        if let Some(bind) = bind {
            sums.numbers(bind);
        }
        for face in faces {
            // The numbers of each kind are known from these: the zeros that fill
            // the last 32 bytes of each cannot be taken for others.
            sums.eat([face.positions.len(), face.normals.len(), face.uvs.len(), face.indices.len()].map(|n| n as u64));
            let [x, y, z] = face.scale;
            sums.numbers(&[x, y, z]);
            sums.numbers(face.positions.as_flattened());
            sums.numbers(face.normals.as_flattened());
            sums.numbers(face.uvs.as_flattened());
            sums.indices(face.indices);
        }
        (sums.odd & ODD == 0).then(|| {
            let ([a, b, c, d], last) = (sums.of, &self.last);
            let high = fold(a ^ last[0], b ^ last[1]) ^ fold(c ^ last[2], d ^ last[3]);
            let low = fold(a ^ last[4], c ^ last[5]).wrapping_add(fold(b ^ last[6], d ^ last[7]));
            u128::from(high) << 64 | u128::from(low)
        })
    }
}

/// The exponents of two numbers: all ones when infinite or not a number, and only
/// then does the step below reach the bit above.
const EXPONENTS: u64 = 0x7F80_0000_7F80_0000;
const STEP: u64 = 0x0080_0000_0080_0000;
const ODD: u64 = 0x8000_0000_8000_0000;

struct Sums {
    of: [u64; 4],
    with: [u64; 4],
    odd: u64,
}

impl Sums {
    #[inline(always)]
    fn eat(&mut self, [a, b, c, d]: [u64; 4]) {
        let (of, with) = (&mut self.of, &self.with);
        of[0] = fold(of[0] ^ a, with[0] ^ b);
        of[1] = fold(of[1] ^ c, with[1] ^ d);
        of[2] = fold(of[2] ^ b, with[2] ^ c);
        of[3] = fold(of[3] ^ d, with[3] ^ a);
    }

    #[inline(always)]
    fn eight(&mut self, x: &[f32; 8]) {
        let pair = |k: usize| u64::from(x[k].to_bits()) | u64::from(x[k + 1].to_bits()) << 32;
        let words = [pair(0), pair(2), pair(4), pair(6)];
        let odd = |w: u64| (w & EXPONENTS) + STEP;
        self.odd |= odd(words[0]) | odd(words[1]) | odd(words[2]) | odd(words[3]);
        self.eat(words);
    }

    fn numbers(&mut self, all: &[f32]) {
        let (whole, rest) = all.as_chunks::<8>();
        whole.iter().for_each(|x| self.eight(x));
        if !rest.is_empty() {
            let mut last = [0.0; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.eight(&last);
        }
    }

    fn indices(&mut self, all: &[u16]) {
        let words =
            |x: &[u16; 16]| -> [u64; 4] { std::array::from_fn(|w| (0..4).fold(0, |word, k| word | u64::from(x[4 * w + k]) << (16 * k))) };
        let (whole, rest) = all.as_chunks::<16>();
        whole.iter().for_each(|x| self.eat(words(x)));
        if !rest.is_empty() {
            let mut last = [0; 16];
            last[..rest.len()].copy_from_slice(rest);
            self.eat(words(&last));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const SEED: [u64; 4] = [
        0x0123_4567_89AB_CDEF,
        0x1122_3344_5566_7788,
        0x99AA_BBCC_DDEE_FF00,
        0xDEAD_BEEF_0BAD_F00D,
    ];

    #[derive(Clone, Default)]
    struct Face {
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        uvs: Vec<[f32; 2]>,
        indices: Vec<u16>,
        bind: Option<[f32; 16]>,
        scale: [f32; 3],
    }

    impl Face {
        /// `n` vertices on the 16-bit grid of an asset, `corners` corners.
        fn new(n: usize, corners: usize, seed: u64) -> Self {
            let mut x = seed;
            let mut next = move || {
                x = stir(x.wrapping_add(0x9E37_79B9_7F4A_7C15));
                (x >> 48) as u16
            };
            let mut on = |low: f32, high: f32| f32::from(next()) / 65535.0 * (high - low) + low;
            Self {
                positions: (0..n).map(|_| [on(-0.5, 0.5), on(-0.5, 0.5), on(-0.3, 0.2)]).collect(),
                normals: (0..n).map(|_| [on(-1.0, 1.0), on(-1.0, 1.0), on(-1.0, 1.0)]).collect(),
                uvs: (0..n).map(|_| [on(0.0, 1.0), on(0.0, 2.0)]).collect(),
                indices: (0..corners).map(|c| (c * 7 % n.max(1)) as u16).collect(),
                bind: None,
                scale: [1.0, 0.5, 1.5],
            }
        }

        fn content(&self) -> Content<'_> {
            Content {
                positions: &self.positions,
                normals: &self.normals,
                uvs: &self.uvs,
                indices: &self.indices,
                scale: self.scale,
            }
        }

        /// That of a level with this face alone.
        fn name(&self, secret: &Secret) -> Option<u128> {
            secret.name([self.content()], self.bind.as_ref())
        }
    }

    #[test]
    fn one_bit_changed_anywhere_changes_the_name() {
        let secret = Secret::new(SEED, "test");
        for (n, corners) in [(1, 3), (4, 6), (5, 9), (8, 48), (43, 129), (100, 390)] {
            for bind in [None, Some([0.25; 16])] {
                let face = Face {
                    bind,
                    ..Face::new(n, corners, n as u64)
                };
                let mut names = HashSet::from([face.name(&secret).unwrap()]);
                let mut asked = 1;
                let mut look = |other: &Face| {
                    // (a bit of an exponent can make a number that is not finite:
                    // no name)
                    if let Some(name) = other.name(&secret) {
                        asked += 1;
                        names.insert(name);
                    }
                };
                let mut other = face.clone();
                macro_rules! each {
                    ($numbers:expr) => {
                        for i in 0..$numbers.len() {
                            for bit in 0..32 {
                                let was = $numbers[i];
                                $numbers[i] = f32::from_bits(was.to_bits() ^ 1 << bit);
                                look(&other);
                                $numbers[i] = was;
                            }
                        }
                    };
                }
                each!(other.positions.as_flattened_mut());
                each!(other.normals.as_flattened_mut());
                each!(other.uvs.as_flattened_mut());
                each!(other.scale);
                if bind.is_some() {
                    each!(other.bind.as_mut().unwrap());
                }
                for i in 0..corners {
                    for bit in 0..16 {
                        other.indices[i] ^= 1 << bit;
                        look(&other);
                        other.indices[i] ^= 1 << bit;
                    }
                }
                assert_eq!(names.len(), asked, "{n} vertices, {corners} corners");
                assert!(asked > 32 * 7 * n);
            }
        }
    }

    /// What no name shows: a word in one sum only, or a sum with a part of the
    /// secret only, still gives other names, which more levels would share.
    #[test]
    fn each_word_is_in_two_sums_and_each_sum_has_the_whole_secret() {
        let secret = Secret::new(SEED, "test");
        let sums = |words| {
            let mut sums = Sums {
                of: secret.first,
                with: secret.with,
                odd: 0,
            };
            sums.eat(words);
            sums.of
        };
        let nothing = sums([0; 4]);
        let changed = std::array::from_fn(|word| {
            let of = sums(std::array::from_fn(|i| u64::from(i == word) << 40));
            (0..4).filter(|&i| of[i] != nothing[i]).collect::<Vec<_>>()
        });
        assert_eq!(changed, [[0, 3], [0, 2], [1, 2], [1, 3]]);
        let all = |secret: &Secret| [&secret.first[..], &secret.with, &secret.last].concat();
        for word in 0..4 {
            let mut seed = SEED;
            seed[word] ^= 1;
            let other = all(&Secret::new(seed, "test"));
            assert!(all(&secret).iter().zip(&other).all(|(a, b)| a != b), "word {word}");
        }
    }

    #[test]
    fn zeros_at_the_end_are_not_a_longer_or_a_shorter_face() {
        let secret = Secret::new(SEED, "test");
        let mut names = HashSet::new();
        let mut asked = 0;
        for n in 0..40 {
            for corners in (0..100).step_by(3) {
                for bind in [None, Some([0.0; 16])] {
                    let face = Face {
                        positions: vec![[0.0; 3]; n],
                        normals: vec![[0.0; 3]; n],
                        uvs: vec![[0.0; 2]; n],
                        indices: vec![0; corners],
                        bind,
                        scale: [0.0; 3],
                    };
                    names.insert(face.name(&secret).unwrap());
                    asked += 1;
                }
            }
        }
        // the same numbers, one vertex or one kind further
        for (positions, normals, uvs) in [(2, 1, 0), (1, 2, 0), (1, 1, 2), (0, 2, 3), (2, 2, 0)] {
            let face = Face {
                positions: vec![[0.0; 3]; positions],
                normals: vec![[0.0; 3]; normals],
                uvs: vec![[0.0; 2]; uvs],
                ..Default::default()
            };
            names.insert(face.name(&secret).unwrap());
            asked += 1;
        }
        assert_eq!(names.len(), asked);
    }

    #[test]
    fn a_level_is_its_faces_in_their_order() {
        let secret = Secret::new(SEED, "test");
        let faces: Vec<_> = (0..4).map(|i| Face::new(20 + i, 60, i as u64)).collect();
        let empty = Face::default();
        let of = |faces: &[&Face]| secret.name(faces.iter().map(|f| f.content()), None).unwrap();
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| &faces[i]);
        let levels: &[&[&Face]] = &[
            &[],
            &[&empty],
            &[&empty, &empty],
            &[a],
            &[a, &empty],
            &[&empty, a],
            &[a, a],
            &[a, b],
            &[b, a],
            &[a, b, c, d],
            &[a, b, d, c],
            &[a, b, c],
        ];
        let names: HashSet<u128> = levels.iter().map(|level| of(level)).collect();
        assert_eq!(names.len(), levels.len());
        assert_eq!(of(&[a, b]), of(&[&a.clone(), &b.clone()]));
        // a matrix of zeros is no face of nothing
        assert_ne!(secret.name([], Some(&[0.0; 16])), secret.name([empty.content()], None));
        let mut bad = b.clone();
        bad.uvs[19][1] = f32::NAN;
        assert!(secret.name([a, &bad, c].map(Face::content), None).is_none());
    }

    #[test]
    fn numbers_that_are_not_finite_have_no_name() {
        let secret = Secret::new(SEED, "test");
        for n in [1, 3, 4, 5, 9] {
            let mut face = Face::new(n, 3 * n, 5);
            face.bind = Some([1.0; 16]);
            assert!(face.name(&secret).is_some());
            // the largest numbers, those next to zero and both zeros are numbers
            // as others
            for good in [f32::MAX, f32::MIN, f32::MIN_POSITIVE, f32::from_bits(1), -0.0] {
                let mut face = face.clone();
                face.positions.as_flattened_mut().fill(good);
                assert!(face.name(&secret).is_some());
            }
            for bad in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN, f32::from_bits(0x7F80_0001)] {
                macro_rules! each {
                    ($numbers:expr) => {
                        for i in 0..$numbers.len() {
                            let was = std::mem::replace(&mut $numbers[i], bad);
                            assert_eq!(face.name(&secret), None);
                            $numbers[i] = was;
                        }
                    };
                }
                each!(face.positions.as_flattened_mut());
                each!(face.normals.as_flattened_mut());
                each!(face.uvs.as_flattened_mut());
                each!(face.scale);
                each!(face.bind.as_mut().unwrap());
            }
            assert!(face.name(&secret).is_some());
        }
    }

    /// Bits that differ between two names, on average, for a change that should
    /// change half of them.
    fn close_to_half(apart: impl Iterator<Item = u128>, what: &str) {
        let (mut sum, mut count, mut by_bit) = (0, 0, [0u32; 128]);
        for x in apart {
            sum += x.count_ones();
            count += 1;
            (0..128).for_each(|b| by_bit[b] += (x >> b & 1) as u32);
        }
        // 64 each, give or take five times the spread of a throw of 128 coins
        let (mean, spread) = (f64::from(sum) / f64::from(count), 5.0 * (32.0 / f64::from(count)).sqrt());
        assert!((mean - 64.0).abs() < spread, "{what}: {mean} bits of 128");
        let edge = 6.0 * (0.25 * f64::from(count)).sqrt();
        for (bit, changed) in by_bit.into_iter().enumerate() {
            let off = (f64::from(changed) - f64::from(count) / 2.0).abs();
            assert!(off < edge, "{what}: bit {bit} changes {changed} times in {count}");
        }
    }

    #[test]
    fn the_seed_and_what_it_is_about_change_everything() {
        let face = Face::new(50, 144, 3);
        let name = |seed: [u64; 4], about: &str| face.name(&Secret::new(seed, about)).unwrap();
        let one = name(SEED, "a");
        let bits = (0..256).map(|b| {
            let mut seed = SEED;
            seed[b / 64] ^= 1 << (b % 64);
            seed
        });
        close_to_half(bits.map(|seed| one ^ name(seed, "a")), "a bit of the seed");
        let abouts: HashSet<u128> = [
            "",
            "a",
            "b",
            "aa",
            "a\0",
            "\0a",
            "7 windows x86_64",
            "7 linux x86_64",
            "8 windows x86_64",
        ]
        .into_iter()
        .map(|about| name(SEED, about))
        .collect();
        assert_eq!(abouts.len(), 9);
        // two seeds never agree on what is close
        close_to_half(
            (0..4000u64).map(|i| {
                let face = Face::new(20, 60, i);
                face.name(&Secret::new(SEED, "a")).unwrap() ^ face.name(&Secret::new([1, 2, 3, 4], "a")).unwrap()
            }),
            "another seed",
        );
    }

    #[test]
    fn a_bit_of_the_face_changes_half_of_the_name() {
        let secret = Secret::new(SEED, "test");
        let face = Face::new(130, 390, 9);
        let one = face.name(&secret).unwrap();
        let mut other = face.clone();
        close_to_half(
            (0..130 * 3 * 23).map(|k| {
                let x = &mut other.positions.as_flattened_mut()[k / 23];
                *x = f32::from_bits(x.to_bits() ^ 1 << (k % 23));
                let name = other.name(&secret).unwrap();
                other.positions.as_flattened_mut()[k / 23] = face.positions.as_flattened()[k / 23];
                one ^ name
            }),
            "a bit of a position",
        );
        close_to_half(
            (0..390 * 16).map(|k| {
                other.indices[k / 16] ^= 1 << (k % 16);
                let name = other.name(&secret).unwrap();
                other.indices[k / 16] ^= 1 << (k % 16);
                one ^ name
            }),
            "a bit of an index",
        );
    }

    /// Faces that differ by one vertex moved by some notches of the asset's grid:
    /// no two of the same name, and parts of the names meet as often as those of
    /// numbers drawn at random.
    fn faces_close_to_one_another(count: usize, seed: [u64; 4]) {
        const VERTICES: usize = 128;
        let secret = Secret::new(seed, "test");
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let mut names: Vec<u128> = std::thread::scope(|s| {
            let parts: Vec<_> = (0..threads)
                .map(|t| {
                    let secret = &secret;
                    s.spawn(move || {
                        let face = Face::new(VERTICES, 390, 1);
                        let mut other = face.clone();
                        (t..count)
                            .step_by(threads)
                            .map(|i| {
                                let (at, notch) = (i % (VERTICES * 3), i / (VERTICES * 3) + 1);
                                let was = face.positions.as_flattened()[at];
                                other.positions.as_flattened_mut()[at] = was + notch as f32 / 65535.0;
                                let name = other.name(secret).unwrap();
                                other.positions.as_flattened_mut()[at] = was;
                                name
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        });
        names.sort_unstable();
        assert_eq!(names.len(), count);
        assert!(names.windows(2).all(|p| p[0] != p[1]), "two faces of the same name");
        // Each half alone, then what fewer bits give: as many meetings as
        // pairs / 2^bits.
        let bits = 2 * count.ilog2() - 6;
        for (what, shift) in [("high", 64), ("low", 0)] {
            let mut half: Vec<u64> = names.iter().map(|&n| (n >> shift) as u64).collect();
            half.sort_unstable();
            assert!(half.windows(2).all(|p| p[0] != p[1]), "two faces of the same {what} half");
            for (end, down) in [("top", 64 - bits), ("bottom", 0)] {
                let mut part: Vec<u64> = half.iter().map(|&n| n >> down & ((1 << bits) - 1)).collect();
                part.sort_unstable();
                let met = part.windows(2).filter(|p| p[0] == p[1]).count() as f64;
                let expected = count as f64 * count as f64 / 2.0 / (1u64 << bits) as f64;
                let off = (met - expected).abs();
                assert!(off < 6.0 * expected.sqrt() + 3.0, "{what} {end}: {met} meetings for {expected:.1}");
            }
        }
    }

    #[test]
    fn faces_that_are_close_have_names_that_are_not() {
        faces_close_to_one_another(200_000, SEED);
    }

    /// Ten millions: a few seconds and 400 MB, in release only.
    #[test]
    #[ignore]
    fn ten_million_faces_that_are_close_have_names_that_are_not() {
        faces_close_to_one_another(10_000_000, SEED);
        faces_close_to_one_another(10_000_000, [0; 4]);
    }

    /// Any order of the kinds, any order of the blocks: what a sum without order
    /// would miss.
    #[test]
    fn what_changes_places_changes_the_name() {
        let secret = Secret::new(SEED, "test");
        let face = Face::new(64, 192, 11);
        let mut names = HashSet::from([face.name(&secret).unwrap()]);
        let mut asked = 1;
        for a in 0..64 {
            for b in 0..a {
                for kind in 0..4 {
                    let mut other = face.clone();
                    match kind {
                        0 => other.positions.swap(a, b),
                        1 => other.normals.swap(a, b),
                        2 => other.uvs.swap(a, b),
                        _ => {
                            other.positions.swap(a, b);
                            other.normals.swap(a, b);
                            other.uvs.swap(a, b);
                        }
                    }
                    names.insert(other.name(&secret).unwrap());
                    asked += 1;
                }
            }
        }
        let mut other = face.clone();
        std::mem::swap(&mut other.positions, &mut other.normals);
        names.insert(other.name(&secret).unwrap());
        assert_eq!(names.len(), asked + 1);
    }
}

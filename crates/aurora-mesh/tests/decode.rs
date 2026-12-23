//! Made-up documents, sound or damaged, given to the plain decoder and to every path of the fast one: every output bit and every refusal
//! the same.

mod common;
use aurora_mesh::*;
use common::*;

/// The documents tried for each kind; `AURORA_MESH_TEST_ROUNDS` multiplies them.
fn rounds(n: usize) -> usize {
    n * std::env::var("AURORA_MESH_TEST_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

struct Seen {
    accepted: usize,
    refused: usize,
}

impl Seen {
    fn new() -> Self {
        Self { accepted: 0, refused: 0 }
    }
    #[track_caller]
    fn add(&mut self, outcome: Outcome<bool>, round: usize) {
        match outcome {
            Ok(true) => self.accepted += 1,
            Ok(false) => self.refused += 1,
            Err(e) => panic!("round {round}: {e}"),
        }
    }
    /// A generator that only makes documents of one fate tests little.
    #[track_caller]
    fn both_fates(&self) {
        assert!(
            self.accepted > 20 && self.refused > 20,
            "accepted {}, refused {}",
            self.accepted,
            self.refused
        );
    }
}

fn weights(rng: &mut Rng, vertices: usize) -> Vec<u8> {
    let mut out = vec![];
    let (mut kind, mut left) = (4, 0);
    for _ in 0..vertices {
        if left == 0 {
            kind = rng.below(6);
            left = 1 + rng.below(40);
        }
        left -= 1;
        let n = if kind == 5 { rng.below(5) } else { kind };
        for _ in 0..n {
            out.push(if rng.one_in(30) { 0xFE } else { rng.below(110) as u8 });
            let w = match rng.below(6) {
                0 => rng.below(70) as u16,
                1 => 65_535 - rng.below(70) as u16,
                _ => rng.next() as u16,
            };
            out.extend(w.to_le_bytes());
        }
        if n < 4 {
            out.push(0xFF);
        }
    }
    out
}

fn bytes(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.next() as u8).collect()
}

/// One value that a face may have under a stream's key: nearly always a binary.
fn stream(d: &mut Doc, rng: &mut Rng, data: &[u8]) {
    match rng.below(40) {
        0 => any(d, rng, 1),
        1 => d.payload(b's', data),
        2 => d.payload(b'l', data),
        3 => {
            let text: Vec<u8> = data.iter().map(|b| b & 0x7f).collect();
            d.payload(b's', &text)
        }
        _ => d.payload(b'b', data),
    }
}

fn domain(d: &mut Doc, rng: &mut Rng, n: usize) {
    if rng.one_in(25) {
        return any(d, rng, 2);
    }
    let odd = rng.one_in(6);
    let mut entries = vec!["Max", "Min"];
    if odd {
        entries = (0..rng.below(4)).map(|_| *rng.pick(&[&"Max", &"Min", &"Mid"])).collect();
    }
    d.open(b'{', entries.len());
    for e in entries {
        d.key(e);
        let count = if odd { rng.below(5) } else { n };
        if odd && rng.one_in(4) {
            any(d, rng, 1);
            continue;
        }
        d.open(b'[', count);
        for _ in 0..count {
            if odd && rng.one_in(3) {
                any(d, rng, 1)
            } else {
                d.real(if rng.one_in(8) {
                    real(rng)
                } else {
                    rng.below(2000) as f64 / 300.0 - 3.0
                })
            }
        }
        d.0.push(b']');
    }
    d.0.push(b'}');
}

fn face(d: &mut Doc, rng: &mut Rng, vertices: usize) {
    if rng.one_in(30) {
        return any(d, rng, 2);
    }
    let mut keys = vec![
        "Normal",
        "Position",
        "PositionDomain",
        "TexCoord0",
        "TexCoord0Domain",
        "TriangleList",
    ];
    if rng.one_in(2) {
        keys.push("Weights");
    }
    if rng.one_in(5) {
        keys.insert(1, "NormalizedScale");
    }
    match rng.below(12) {
        0 => {
            keys.remove(rng.below(keys.len()));
        }
        1 => {
            let k = keys[rng.below(keys.len())];
            keys.insert(rng.below(keys.len()), k);
        }
        2 => {
            let (a, b) = (rng.below(keys.len()), rng.below(keys.len()));
            keys.swap(a, b);
        }
        3 => keys.insert(rng.below(keys.len()), "Unknown"),
        4 if rng.one_in(3) => keys.push("NoGeometry"),
        _ => {}
    }
    d.open(b'{', keys.len());
    for k in keys {
        d.key(k);
        // Lengths are now and then too short, too long or odd.
        let off = |rng: &mut Rng, n: usize| match rng.below(12) {
            0 => rng.below(n + 1),
            1 => n + rng.below(40),
            2 => n + 1,
            _ => n,
        };
        match k {
            "Position" => {
                let n = if rng.one_in(3) { off(rng, vertices * 6) } else { vertices * 6 };
                let data = bytes(rng, n);
                stream(d, rng, &data)
            }
            "Normal" => {
                let n = off(rng, vertices * 6);
                let data = bytes(rng, n);
                stream(d, rng, &data)
            }
            "TexCoord0" => {
                let n = off(rng, vertices * 4);
                let data = bytes(rng, n);
                stream(d, rng, &data)
            }
            "PositionDomain" => domain(d, rng, 3),
            "TexCoord0Domain" => domain(d, rng, 2),
            "NormalizedScale" => {
                d.open(b'[', 3);
                for _ in 0..3 {
                    d.real(if rng.one_in(9) { real(rng) } else { 0.5 });
                }
                d.0.push(b']');
            }
            "TriangleList" => {
                let n = rng.below(vertices * 2 + 4) * 3;
                let beyond = if rng.one_in(6) { 1 + rng.below(3) } else { 0 };
                let mut data: Vec<u8> = (0..n)
                    .flat_map(|_| ((rng.below(vertices + beyond).min(65_535)) as u16).to_le_bytes())
                    .collect();
                if rng.one_in(10) {
                    data.push(0);
                    data.extend(vec![0; rng.below(5)]);
                }
                stream(d, rng, &data)
            }
            "Weights" => {
                let n = match rng.below(12) {
                    0 => rng.below(vertices + 1),
                    1 => vertices + 1 + rng.below(4),
                    _ => vertices,
                };
                let mut data = weights(rng, n);
                match rng.below(12) {
                    0 => data.truncate(rng.below(data.len() + 1)),
                    1 => data = bytes(rng, vertices * 7),
                    _ => {}
                }
                stream(d, rng, &data)
            }
            _ => any(d, rng, 2),
        }
    }
    d.0.push(b'}');
}

fn lod(rng: &mut Rng) -> Vec<u8> {
    let mut d = Doc::default();
    if rng.one_in(10) {
        d.0.extend(b"<? LLSD/Binary ?>");
        d.0.extend(rng.pick::<[u8]>(&[b"\n", b"", b" \t\r\n", b"\x0c"]));
    }
    let faces = rng.below(6);
    d.open(b'[', faces);
    for _ in 0..faces {
        let vertices = 1 + match rng.below(4) {
            0 => rng.below(8),
            1 => rng.below(30),
            2 => rng.below(120),
            _ => rng.below(400),
        };
        face(&mut d, rng, vertices);
    }
    d.0.push(b']');
    d.0.extend(vec![b'x'; rng.below(3) * rng.below(40)]);
    d.0
}

#[test]
fn lods() {
    all_paths(|_| {
        let (mut rng, mut seen, mut decoder) = (Rng(0x9e37_79b9_7f4a_7c15), Seen::new(), LodDecoder::default());
        for round in 0..rounds(4_000) {
            let mut doc = lod(&mut rng);
            if round % 3 == 0 {
                let spots = structure(&doc);
                damage(&mut doc, &mut rng, &spots);
            }
            seen.add(compare_lod(decode_lod(&doc), &doc), round);
            let mut faces = vec![];
            let done = decoder.decode_each(&doc, &mut |_| {}, &mut |f| faces.push(f.clone()));
            seen.add(compare_lod(done.map(|()| faces), &doc), round);
            seen.add(compare_count(&doc), round);
            seen.add(compare_reader(&doc), round);
        }
        seen.both_fates();
    });
}

fn plain_face(d: &mut Doc, vertices: usize, triangles: &[u16]) {
    d.open(b'{', 2);
    d.key("Position");
    d.payload(b'b', &vec![7; vertices * 6]);
    d.key("TriangleList");
    d.payload(b'b', &triangles.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>());
    d.0.push(b'}');
}

#[test]
fn face_limits() {
    let check = |doc: &[u8], accepted: bool| {
        assert_eq!(compare_lod(decode_lod(doc), doc), Ok(accepted));
        assert_eq!(compare_count(doc), Ok(accepted || doc.len() > 64));
        assert_eq!(lod_face_count(doc).ok(), decode_lod(doc).ok().map(|f| f.len()));
    };
    all_paths(|_| {
        for (vertices, accepted) in [(65_535, true), (65_536, false)] {
            let mut d = Doc::default();
            d.open(b'[', 2);
            plain_face(&mut d, 3, &[0, 1, 2]);
            plain_face(&mut d, vertices, &[0, 1, 65_534]);
            d.0.push(b']');
            check(&d.0, accepted);
            // An error of the document wins over the face's.
            *d.0.last_mut().unwrap() = b'x';
            check(&d.0, false);
            assert_eq!(decode_lod(&d.0), Err(DecodeError::Llsd("missing ']'")));
        }
        // Too many vertices do not matter without a triangle, nor past the 255th face.
        for faces in [254, 255, 256, 300] {
            let mut d = Doc::default();
            d.open(b'[', faces);
            plain_face(&mut d, 65_536, &[0, 1]);
            for _ in 1..faces.min(255) {
                plain_face(&mut d, 1, &[0, 0, 0]);
            }
            for _ in 255..faces {
                plain_face(&mut d, 65_536, &[0, 1, 2]);
            }
            d.0.push(b']');
            check(&d.0, true);
            assert_eq!(decode_lod(&d.0).unwrap().len(), faces.min(255));
        }
    });
}

#[test]
fn every_value_of_a_stream() {
    // All 65,536 words through positions, normals and texture coordinates, over domains that round every way.
    let words: Vec<u8> = (0..=65_535u16).flat_map(u16::to_le_bytes).collect();
    let domains = [
        (-0.5, 0.5),
        (0.0, 0.0),
        (-1.7, 3.3),
        (1e-30, 3e-30),
        (0.0, 1e-41),
        (-3e38, 3e38),
        (5.0, 5.0 + 1e-6),
        (2.0, -1.0),
        (1e20, 1.0001e20),
    ];
    all_paths(|_| {
        for (min, max) in domains {
            let mut d = Doc::default();
            d.open(b'[', 3);
            for shift in 0..3 {
                // Three faces, so that each word meets each component.
                let data = [&words[words.len() - shift * 2..], &words[..words.len() - shift * 2]].concat();
                let vertices = data.len() / 6;
                d.open(b'{', 6);
                d.key("Normal");
                d.payload(b'b', &data);
                d.key("Position");
                d.payload(b'b', &data);
                for (key, n) in [("PositionDomain", 3), ("TexCoord0Domain", 2)] {
                    d.key(key);
                    d.open(b'{', 2);
                    for (k, v) in [("Max", max), ("Min", min)] {
                        d.key(k);
                        d.open(b'[', n);
                        for i in 0..n {
                            d.real(v * (1.0 + i as f64 / 8.0));
                        }
                        d.0.push(b']');
                    }
                    d.0.push(b'}');
                }
                d.key("TexCoord0");
                d.payload(b'b', &data[..vertices * 4]);
                d.key("TriangleList");
                d.payload(b'b', &[0; 6]);
                d.0.push(b'}');
            }
            d.0.push(b']');
            assert_eq!(compare_lod(decode_lod(&d.0), &d.0), Ok(true), "{min} {max}");
        }
    });
}

#[test]
fn every_weight() {
    // Each word as the weight of a record of each length, beside weights that vary.
    all_paths(|_| {
        for n in 1..=4usize {
            let mut data = vec![];
            for w in 0..65_535u16 {
                for i in 0..n {
                    data.push(i as u8);
                    data.extend([w, w.rotate_left(5) ^ 0x5a5a, w.wrapping_mul(40_503), !w][(i + usize::from(w)) % 4].to_le_bytes());
                }
                if n < 4 {
                    data.push(0xFF);
                }
            }
            let mut d = Doc::default();
            d.open(b'[', 1);
            d.open(b'{', 3);
            d.key("Position");
            d.payload(b'b', &vec![0; 65_535 * 6]);
            d.key("TriangleList");
            d.payload(b'b', &[0; 6]);
            d.key("Weights");
            d.payload(b'b', &data);
            d.0.extend(b"}]");
            assert_eq!(compare_lod(decode_lod(&d.0), &d.0), Ok(true), "{n} influences");
        }
    });
}

#[test]
fn readers() {
    let (mut rng, mut seen) = (Rng(0x0dd_ba11), Seen::new());
    for round in 0..rounds(60_000) {
        let mut d = Doc::default();
        any(&mut d, &mut rng, 1 + round % 6);
        if round % 2 == 0 {
            let spots = structure(&d.0);
            damage(&mut d.0, &mut rng, &spots);
        }
        seen.add(compare_reader(&d.0), round);
    }
    seen.both_fates();
}

#[test]
fn depth_and_budget_limits() {
    // Arrays, maps with a key, and both in turn, around the deepest nesting; whole, then cut at each of the last bytes.
    for kind in 0..3 {
        for depth in 126..131usize {
            let mut d = Doc::default();
            let mut close = vec![];
            for level in 0..depth {
                if kind == 0 || (kind == 2 && level % 2 == 0) {
                    d.open(b'[', 1);
                    close.push(b']');
                } else {
                    d.open(b'{', 1);
                    d.key("ab");
                    close.push(b'}');
                }
            }
            for inner in [&b"!"[..], b"z", b"r12345678", b"[\0\0\0\0]", b""] {
                let mut doc = [&d.0[..], inner].concat();
                doc.extend(close.iter().rev());
                for cut in 0..(depth + 24).min(doc.len()) {
                    compare_reader(&doc[..doc.len() - cut]).unwrap();
                }
            }
            // Eight reals and more at the deepest level take the short way through a row.
            let mut row = d.0.clone();
            row.extend(b"[\0\0\0\x14");
            row.extend((0..20).flat_map(|_| *b"r\0\0\0\0\0\0\0\0"));
            row.push(b']');
            row.extend(close.iter().rev());
            compare_reader(&row).unwrap();
        }
    }
    // The budget to the byte: elements, entries, payloads and what a text grows by, each padded until it fits.
    let mut seen = Seen::new();
    for (element, count) in [
        (&b"!"[..], 4_000..4_200),
        (b"[\0\0\0\0]", 6_000..6_020),
        (b"s\0\0\0\x02\xff\xff", 3_000..3_010),
        (b"s\0\0\0\x03\xe2\x82a", 3_000..3_010),
        (b"{\0\0\0\x01k\0\0\0\0!}", 0..0),
    ] {
        for n in count {
            let mut d = Doc::default();
            d.open(b'[', n);
            (0..n).for_each(|_| d.0.extend(element));
            d.0.push(b']');
            seen.add(compare_reader(&d.0), n);
        }
    }
    for key in [&b""[..], b"a", b"ab", b"\xff", b"\xf0\x9f\x98"] {
        // How many entries fit is found by halving, then its neighbours are compared one by one, trailing bytes adding 16 each.
        let build = |n: usize, trailing: usize| {
            let mut d = Doc::default();
            d.open(b'{', n);
            for _ in 0..n {
                d.payload(b'k', key);
                d.0.push(b'1');
            }
            d.0.push(b'}');
            d.0.extend(vec![0; trailing]);
            d.0
        };
        let (mut fits, mut not) = (0, 100_000);
        while not - fits > 1 {
            let mid = (fits + not) / 2;
            if llsd::validate(&build(mid, 0), COSTS).is_ok() {
                fits = mid
            } else {
                not = mid
            }
        }
        for n in fits.saturating_sub(2)..fits + 4 {
            for trailing in 0..24 {
                seen.add(compare_reader(&build(n, trailing)), n);
            }
        }
    }
    seen.both_fates();
}

/// A skin whose lists of joints agree most of the time.
fn skin(rng: &mut Rng) -> Vec<u8> {
    let mut d = Doc::default();
    let joints = rng.below(12);
    let mut keys = vec![
        "alt_inverse_bind_matrix",
        "bind_shape_matrix",
        "inverse_bind_matrix",
        "joint_names",
        "lock_scale_if_joint_position",
        "pelvis_offset",
    ];
    if rng.one_in(3) {
        keys.remove(rng.below(keys.len()));
    }
    if rng.one_in(4) {
        let k = keys[rng.below(keys.len())];
        keys.push(k);
    }
    d.open(b'{', keys.len());
    for k in keys {
        d.key(k);
        let n = if rng.one_in(10) { rng.below(12) } else { joints };
        if rng.one_in(12) {
            any(&mut d, rng, 3);
            continue;
        }
        match k {
            "joint_names" => {
                d.open(b'[', n);
                for _ in 0..n {
                    if rng.one_in(3) {
                        any(&mut d, rng, 1)
                    } else {
                        d.payload(b's', b"mPelvis")
                    }
                }
                d.0.push(b']');
            }
            "alt_inverse_bind_matrix" | "inverse_bind_matrix" => {
                d.open(b'[', n);
                for _ in 0..n {
                    matrix(&mut d, rng);
                }
                d.0.push(b']');
            }
            "bind_shape_matrix" => matrix(&mut d, rng),
            _ => any(&mut d, rng, 1),
        }
    }
    d.0.push(b'}');
    d.0
}

fn matrix(d: &mut Doc, rng: &mut Rng) {
    if rng.one_in(20) {
        return any(d, rng, 2);
    }
    let n = if rng.one_in(10) { rng.below(20) } else { 16 };
    d.open(b'[', n);
    let odd = rng.one_in(5);
    for _ in 0..n {
        if odd && rng.one_in(6) {
            any(d, rng, 1)
        } else {
            d.real(if odd { real(rng) } else { rng.below(1000) as f64 / 77.0 })
        }
    }
    d.0.push(b']');
}

#[test]
fn skins() {
    let (mut rng, mut seen) = (Rng(0x5eed_5eed), Seen::new());
    for round in 0..rounds(12_000) {
        let mut doc = skin(&mut rng);
        if round % 4 == 0 {
            let spots = structure(&doc);
            damage(&mut doc, &mut rng, &spots);
        }
        seen.add(compare_skin(decode_skin(&doc), &doc), round);
    }
    seen.both_fates();
    // Lists of 1,024 and 1,025 entries: arrays, maps of distinct keys, and maps where a key comes twice.
    for key in ["joint_names", "inverse_bind_matrix", "alt_inverse_bind_matrix"] {
        for (n, twice) in [(1_024usize, 0), (1_025, 0), (1_025, 1), (1_026, 1), (5_000, 4_000)] {
            for map in [false, true] {
                let mut d = Doc::default();
                d.open(b'{', 1);
                d.key(key);
                d.open(if map { b'{' } else { b'[' }, n);
                for i in 0..n {
                    if map {
                        // Two broken keys decode to the same text, and so are one.
                        let name = if i < twice {
                            vec![0xff - (i % 3) as u8]
                        } else {
                            format!("{i}").into_bytes()
                        };
                        d.payload(b'k', &name);
                    }
                    d.0.push(b'!');
                }
                d.0.push(if map { b'}' } else { b']' });
                d.0.push(b'}');
                compare_skin(decode_skin(&d.0), &d.0).unwrap_or_else(|e| panic!("{key} {n} {twice} {map}: {e}"));
            }
        }
    }
}

#[test]
fn headers() {
    const SECTIONS: [&str; 7] = [
        "lowest_lod",
        "low_lod",
        "medium_lod",
        "high_lod",
        "skin",
        "physics_convex",
        "physics_mesh",
    ];
    let (mut rng, mut seen) = (Rng(0xfeed_f00d), Seen::new());
    for round in 0..rounds(60_000) {
        let mut d = Doc::default();
        if rng.one_in(8) {
            d.0.extend(b"<? LLSD/Binary ?>");
            d.0.extend(rng.pick::<[u8]>(&[b"\n", b"", b" \t\r\n\x0c", b"\x0b"]));
        }
        let n = 1 + rng.below(9);
        d.open(b'{', n);
        for _ in 0..n {
            match rng.below(14) {
                0 => {
                    d.key("version");
                    if rng.one_in(2) {
                        any(&mut d, &mut rng, 1)
                    } else {
                        d.int(990 + rng.below(20) as i32)
                    }
                }
                1 | 2 => {
                    d.key("creator");
                    any(&mut d, &mut rng, 1);
                }
                3 if rng.one_in(6) => {
                    d.key("404");
                    any(&mut d, &mut rng, 1);
                }
                4 => {
                    d.key("other");
                    any(&mut d, &mut rng, 2);
                }
                _ => {
                    d.key(rng.pick(&SECTIONS));
                    if rng.one_in(15) {
                        any(&mut d, &mut rng, 2);
                        continue;
                    }
                    let entries = 1 + rng.below(3);
                    d.open(b'{', entries);
                    for _ in 0..entries {
                        d.key(rng.pick(&["offset", "size", "size", "hash"]));
                        if rng.one_in(4) {
                            any(&mut d, &mut rng, 1)
                        } else {
                            d.int(rng.below(1 << 20) as i32 - 9)
                        }
                    }
                    d.0.push(b'}');
                }
            }
        }
        d.0.push(b'}');
        d.0.extend(vec![1; rng.below(60)]);
        if round % 5 == 0 {
            let spots = structure(&d.0);
            damage(&mut d.0, &mut rng, &spots);
        }
        seen.add(compare_header(parse_header(&d.0), &d.0), round);
    }
    seen.both_fates();
}

#[test]
fn texts() {
    // Dates, numbers and UUIDs as joint names; the UUID forms as a creator.
    let mut rng = Rng(0xda7e);
    let names = |fill: &dyn Fn(&mut Doc, usize), n: usize| {
        let mut d = Doc::default();
        d.open(b'{', 1);
        d.key("joint_names");
        d.open(b'[', n);
        (0..n).for_each(|i| fill(&mut d, i));
        d.0.extend(b"]}");
        compare_skin(decode_skin(&d.0), &d.0).unwrap();
    };
    for round in 0..rounds(300) {
        let values: Vec<f64> = (0..200)
            .map(|i| match (round + i) % 6 {
                0 => real(&mut rng),
                // Days near the ends of months and years, over the whole range and past it.
                1 => (rng.below(192_000_000) as f64 - 96_500_000.0) * 86_400.0 + rng.below(86_400_000) as f64 / 1000.0,
                2 => rng.below(4_000_000_000) as f64 + rng.below(1000) as f64 / 1000.0,
                3 => -(rng.below(4_000_000_000) as f64) / 1000.0,
                4 => (-96_465_292.0 + rng.below(3) as f64 - 1.0) * 86_400.0 + rng.below(3) as f64 / 1000.0 - 0.001,
                _ => (95_026_237.0 + rng.below(3) as f64 - 1.0) * 86_400.0 + rng.below(3) as f64 / 1000.0 - 0.001,
            })
            .collect();
        names(&|d, i| d.date(values[i]), values.len());
        names(&|d, i| d.real(values[i]), values.len());
    }
    let mut seen = Seen::new();
    for round in 0..rounds(40_000) {
        let id = u128::from(rng.next()) << 64 | u128::from(rng.next());
        let simple = format!("{id:032x}");
        let hyphens = format!(
            "{}-{}-{}-{}-{}",
            &simple[..8],
            &simple[8..12],
            &simple[12..16],
            &simple[16..20],
            &simple[20..]
        );
        let mut text = match rng.below(5) {
            0 => simple,
            1 => format!("{{{hyphens}}}"),
            2 => format!("urn:uuid:{hyphens}"),
            3 => format!("{{{simple}}}"),
            _ => hyphens,
        }
        .into_bytes();
        for _ in 0..rng.below(3) {
            let at = rng.below(text.len());
            match rng.below(5) {
                0 => text[at] = text[at].to_ascii_uppercase(),
                1 => text[at] = b" -{}:gG+0_\xc3"[rng.below(11)],
                2 => drop(text.remove(at)),
                3 => text.insert(at, b" -0f\t"[rng.below(5)]),
                _ => text.make_ascii_uppercase(),
            }
        }
        let mut d = Doc::default();
        d.open(b'{', 2);
        d.key("high_lod");
        d.open(b'{', 1);
        d.key("size");
        d.int(1);
        d.0.push(b'}');
        d.key("creator");
        d.payload(b's', &text);
        d.0.push(b'}');
        let ours = parse_header(&d.0);
        let nil = ours.is_ok_and(|h| h.creator == [0; 16]);
        compare_header(ours, &d.0).unwrap_or_else(|e| panic!("round {round}: {e}"));
        seen.add(Ok(!nil), round);
    }
    seen.both_fates();
}

/// Room for the last groups of eight would wrap to nothing, and the kernels write by the count.
#[test]
#[should_panic(expected = "a count of vertices")]
fn a_count_no_memory_holds() {
    let _ = aurora_mesh::weights::unpack(
        aurora_mesh::llsd::Stream::new(&[0; 1200], 1200),
        usize::MAX,
        &mut Vec::new(),
        &mut Vec::new(),
    );
}

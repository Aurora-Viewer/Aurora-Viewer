use super::{MAX_DECOMPRESSED_SIZE, adler, expand, prefix};

fn stored(data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap();
    let mut stream = vec![0x78, 0x01, 1];
    stream.extend(len.to_le_bytes());
    stream.extend((!len).to_le_bytes());
    stream.extend_from_slice(data);
    stream.extend(adler(data).to_be_bytes());
    stream
}

#[test]
fn prefix_only_certifies_a_short_checksummed_stream() {
    let mut out = vec![42; 80];
    for len in [0, 1, 63, 64, 65, 65535] {
        let data = vec![7; len];
        let mut stream = stored(&data);
        assert_eq!(prefix(&stream, &mut out).unwrap(), len < 64);
        assert_eq!(out, &data[..len.min(64)]);
        expand(&stream, &mut out).unwrap();
        assert_eq!(out, data);
        *stream.last_mut().unwrap() ^= 1;
        assert!(expand(&stream, &mut out).is_err());
        if len < 64 {
            assert!(prefix(&stream, &mut out).is_err());
        } else {
            assert!(!prefix(&stream, &mut out).unwrap());
            assert_eq!(out, &data[..64]);
        }
    }
}

#[test]
fn overlapping_copies_and_an_empty_distance_tree() {
    // Fixed codes, dynamic codes, then a dynamic block with only the end symbol.
    let fixed = b"\x78\x9c\xab\xa8\xa0\x2e\x00\x00\xef\x5b\x25\x81";
    let dynamic =
        b"\x78\x9c\xed\xc3\x31\x0d\x00\x00\x08\x03\x30\x6d\x83\xf9\xd7\x84\x0c\x9e\x36\x69\x66\x1b\x55\x55\x55\xf5\xf5\x01\x8c\x77\x0f\x4d";
    let empty = b"\x78\x01\x05\xc0\x81\x08\x00\x00\x00\x00\x20\x7f\xeb\x03\x00\x00\x00\x01";
    let mut out = Vec::new();
    for (stream, data) in [
        (fixed.as_slice(), vec![b'x'; 80]),
        (dynamic.as_slice(), b"ABCD".repeat(1000)),
        (empty.as_slice(), vec![]),
    ] {
        for end in 0..stream.len() {
            assert!(expand(&stream[..end], &mut out).is_err(), "cut at {end}");
        }
        expand(&[stream, fixed].concat(), &mut out).unwrap();
        assert_eq!(out, data);
        assert_eq!(prefix(stream, &mut out).unwrap(), data.len() < 64);
        assert_eq!(out, &data[..data.len().min(64)]);
    }
}

#[test]
fn a_fixed_block_can_reach_back_a_full_window_into_a_stored_block() {
    let mut data: Vec<u8> = (0..32768).map(|i| i as u8).collect();
    let mut stream = stored(&data);
    stream[2] = 0;
    stream.truncate(stream.len() - 4);
    stream.extend([0x1b, 0xbd, 0xff, 0x1f, 0]); // 258 bytes at distance 32768, then end.
    data.extend_from_within(..258);
    stream.extend(adler(&data).to_be_bytes());
    let mut out = Vec::new();
    expand(&stream, &mut out).unwrap();
    assert_eq!(out, data);
}

#[test]
fn reject_invalid_headers_trees_and_references() {
    let mut out = Vec::new();
    for bad in [
        &b"\x78\x00\x03\x00\x00\x00\x00\x01"[..],            // header check
        b"\x78\x20\x00\x00\x00\x01\x03\x00\x00\x00\x00\x01", // dictionary
        b"\x78\x01\x07\x00\x00\x00\x01",                     // reserved block
        b"\x78\x01\x01\x00\x00\x00\x00\x00\x00\x00\x01",     // stored length complement
        b"\x78\x01\x05\x00\x92\x04\x00\x00\x00\x01",         // oversubscribed code lengths
        b"\x78\x01\x05\x00\xb6\x0d\x00\x00\x00\x01",         // incomplete code lengths
        b"\x78\x01\x03\x02\x00\x00\x00\x00\x01",             // distance before first literal
        b"\x78\x01\x1b\x03\x00\x00\x00\x00\x01",             // reserved length
        b"\x78\x01\x03\x3e\x00\x00\x00\x00\x01",             // reserved distance
    ] {
        assert!(expand(bad, &mut out).is_err());
        assert!(prefix(bad, &mut out).is_err());
    }
}

#[test]
fn enforce_the_output_limit_even_inside_a_match() {
    let mut out = Vec::new();
    for size in [MAX_DECOMPRESSED_SIZE, MAX_DECOMPRESSED_SIZE + 1] {
        let mut stream = stored(&vec![0; size % 258]);
        stream[2] = 0;
        stream.truncate(stream.len() - 4);
        // Dynamic one-bit codes: 1 then 0 copies 258 bytes at distance 1.
        // A final zero bit ends the block. The Adler sum of zeroes is (size mod 65521, 1).
        stream.extend_from_slice(b"\xed\xe0\x81\x08\x00\x00\x00\x00\x20\xf8\x5b\x2f\xf2");
        let copies = size / 258;
        stream.extend(std::iter::repeat_n(0x55, copies / 4));
        stream.push(0x55 & ((1 << (copies % 4 * 2)) - 1));
        stream.extend((((size as u32 % 65521) << 16) | 1).to_be_bytes());
        if size == MAX_DECOMPRESSED_SIZE {
            expand(&stream, &mut out).unwrap();
            assert_eq!(out.len(), size);
        } else {
            assert!(expand(&stream, &mut out).is_err());
        }
        assert!(out.len() <= MAX_DECOMPRESSED_SIZE);
    }
}

#[test]
fn adler_reduces_full_groups_and_the_tail() {
    let data = [255; 11105];
    assert_eq!(adler(&[]), 1);
    assert_eq!(adler(&data[..5552]), 0xf18f_9b8c);
    assert_eq!(adler(&data), 0x37a3_3825);
}

#[test]
fn a_long_literal_and_four_short_codes_cross_the_last_refill_boundary() {
    // At bit 164 of a final dynamic block the next five literals occupy
    // 15 + 4 * 10 bits. Only 14 bytes remain from the current byte, so
    // the tail refill must account for all 55 bits before the end code.
    let stream = [
        0x78, 0x01, 0x05, 0xe0, 0x01, 0x82, 0x24, 0x49, 0x92, 0x24, 0x49, 0x02, 0x12, 0x8b, 0x9a, 0x47, 0x56, 0xcf, 0xde, 0xff, 0x9f, 0x7b,
        0xf0, 0xff, 0xfb, 0xef, 0xbf, 0xff, 0xfe, 0xfb, 0xff, 0x03, 0x00, 0xa5, 0x00, 0x33,
    ];
    let mut out = Vec::new();
    for end in 0..stream.len() {
        assert!(expand(&stream[..end], &mut out).is_err(), "cut at {end}");
        assert!(prefix(&stream[..end], &mut out).is_err(), "probe cut at {end}");
    }
    expand(&stream, &mut out).unwrap();
    assert_eq!(out, [14, 9, 9, 9, 9]);
    assert!(prefix(&stream, &mut out).unwrap());
    assert_eq!(out, [14, 9, 9, 9, 9]);
}

#[test]
fn short_matches_overlap_and_the_next_dynamic_block_has_no_distances() {
    // The first tree emits AB and six 14-byte groups made of lengths
    // 4,4,3,3 at distances 2,4,2,2. A new tree then emits 67 Cs.
    let stream = b"\x78\x01\x14\x83\x01\x09\x00\x00\x00\x82\xb6\xe9\xff\x51\x96\x2a\xde\x3f\xe7\xfd\x73\xde\
        \x3f\xe7\xfd\x73\xde\x3f\xe7\xfd\x73\x56\x00\x18\x90\x00\x00\x00\x20\x68\x9b\xfa\xff\x93\
        \x54\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x55\x03\xd4\xc9\x27\x8b";
    let mut expected = b"AB".repeat(43);
    expected.extend([b'C'; 67]);
    let mut out = vec![0xff; 4096];
    expand(stream, &mut out).unwrap();
    assert_eq!(out, expected);
    assert!(!prefix(stream, &mut out).unwrap());
    assert_eq!(out, &expected[..64]);
    for cut in 0..stream.len() {
        assert!(expand(&stream[..cut], &mut out).is_err(), "cut at {cut}");
    }
}

#[test]
fn short_matches_check_both_history_and_the_declared_window() {
    // A length-three match at distance two before the first literal.
    let early = b"\x78\x01\x15\x83\x01\x09\x00\x00\x00\x82\xb6\xe9\xff\x51\x96\xea\xc4\xfb\xe7\xbc\x7f\xce\
        \xfb\xe7\x0c\xfd\x71\x0b\x43";
    let mut out = vec![0; 4096];
    assert!(expand(early, &mut out).is_err());
    // The prefix now supplies enough history. A four-byte match at
    // distance 258 uses seven extra bits after the two short codes.
    let mut long = *b"\x78\x01\x15\x90\x01\x09\x00\x00\x00\x82\xb6\xe9\xff\x51\x96\xba\x40\xbc\x77\xce\x7b\xe7\
        \xbc\x77\xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\
        \xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\xce\x7b\xe7\xbc\x77\xce\x1f\
        \xb8\x3f\x70\x7f\xe0\xfe\xc0\xfd\x81\xfb\x03\xf7\x07\xee\x0f\xdc\x1f\x08\x9a\x00\x55\xf9";
    expand(&long, &mut out).unwrap();
    assert_eq!(out, b"AB".repeat(168));
    long[..2].copy_from_slice(&[0x08, 0x1d]); // Valid header, 256-byte window.
    assert!(expand(&long, &mut out).is_err());
}

#[test]
fn adler_matches_a_byte_at_a_time_across_row_and_reduction_boundaries() {
    let data: Vec<_> = (0..16577u32).map(|i| (i.wrapping_mul(796_937_867) >> 18) as u8).collect();
    for size in [
        0, 1, 7, 8, 31, 32, 63, 64, 255, 256, 257, 287, 288, 2047, 2048, 2049, 5503, 5504, 5505, 5552, 11007, 11008, 11009, 16577,
    ] {
        let bytes = &data[..size];
        let (mut a, mut b) = (1u32, 0u32);
        for &v in bytes {
            a = (a + u32::from(v)) % 65521;
            b = (b + a) % 65521;
        }
        let expected = (b << 16) | a;
        assert_eq!(adler(bytes), expected, "{size} bytes");
        assert_eq!(super::adler_portable(1, bytes), expected, "{size} portable");
        let (first, rest) = bytes.split_at(size / 3);
        assert_eq!(super::extend_adler(adler(first), rest), expected, "{size} split");
    }
}

#[test]
fn fused_entries_agree_with_separate_length_and_distance_codes() {
    use super::{LITERAL_SLOTS, PAIR, Trees, pair, value};

    let mut trees = Trees::empty();
    let mut sizes = [0u8; 259];
    sizes[65] = 2;
    sizes[66] = 2;
    sizes[256..].copy_from_slice(&[2, 3, 3]);
    trees.literals.rebuild(&sizes).unwrap();
    let original = trees.literals.lookup;
    let mut seen = 0;
    for symbol in 1..30 {
        let mut distances = [0; 30];
        distances[0] = 1;
        distances[symbol] = 1;
        trees.distances.rebuild(&distances).unwrap();
        for window in [256, 32768] {
            trees.literals.lookup = original;
            trees.join(window);
            for (i, &e) in trees.literals.lookup.iter().enumerate() {
                if e < PAIR {
                    assert_eq!(e, original[i]);
                    continue;
                }
                seen += 1;
                for extra in [0, u64::MAX] {
                    let word = i as u64 | (extra & !(LITERAL_SLOTS as u64 - 1));
                    let len = original[i];
                    let rest = word.wrapping_shr(len);
                    let d = trees.distances.read(rest).unwrap();
                    let expected = (value(len, word) - 256, value(d, rest));
                    assert_eq!(pair(e, word), expected);
                    assert_eq!(e as u8, len as u8 + d as u8);
                    assert!((3..=4).contains(&expected.0));
                    assert!(expected.1 <= window && (expected.1 == 2 || expected.1 >= expected.0));
                }
            }
        }
    }
    assert!(seen > 0);
    // Rebuilding an empty tree must remove every old distance.
    trees.distances.rebuild(&[0]).unwrap();
    for word in 0..256 {
        assert!(trees.distances.read(word).is_err());
    }
}

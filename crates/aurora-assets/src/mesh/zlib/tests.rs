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

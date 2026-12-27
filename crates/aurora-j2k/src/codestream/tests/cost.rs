//! What the headers of a file cost, however much they say: memory, and time.

use crate::codestream::Codestream;
use crate::codestream::suspects::Suspects;
use crate::general::tests::counting::cost;
use crate::general::tests::maker::by_hand::{Header, part};
use crate::general::tests::maker::codestream::segment;
use crate::picture::Error;

/// The headers alone may take sixteen times the bytes of the file. They say how much it is at most, and are not read past what the caller
/// allows.
#[test]
fn the_headers_take_no_more_than_they_say() {
    let tiny_tiles = Header {
        size: (250, 200),
        tile: (1, 1),
        ..Header::default()
    };
    let mut files = vec![("50000 tiles", tiny_tiles.file(&[]))];
    let one_tile = Header {
        components: 16_384,
        ..Header::of_one_tile(100, 100)
    };
    let (mut styles, mut steps, mut order, mut headers) = (vec![], vec![], vec![], vec![]);
    for component in 0..16_384u16 {
        let component = component.to_be_bytes();
        segment(&mut styles, 0xFF53, &[&component[..], &[0], &one_tile.style()].concat());
        segment(&mut steps, 0xFF5D, &[&component[..], &[0x40], &[0x48; 16]].concat());
    }
    (0..4).for_each(|_| segment(&mut order, 0xFF5F, &[0, 0, 0, 0, 1, 33, 0x40, 0, 2].repeat(7000)));
    (0..9).for_each(|number| segment(&mut headers, 0xFF61, &[&[number][..], &[0; 60_000]].concat()));
    let of_one_part = [
        ("a style for each component", styles),
        ("a quantiser for each component", steps),
        ("28000 changes of the order", order),
        ("540000 bytes of packet headers", headers),
    ];
    for (name, segments) in of_one_part {
        let mut file = one_tile.start();
        part(&mut file, 0, 0, &segments, &[]);
        files.push((name, file));
    }
    // (each component has other steps than the one before)
    let mut file = one_tile.start();
    (0..16_384).step_by(2).for_each(|component| file[43 + 3 * component] = 2);
    part(&mut file, 0, 0, &[], &[]);
    files.push(("16384 runs of components", file));
    let mut file = one_tile.start();
    (0..20_000).for_each(|number| part(&mut file, 0, number as u8, &[], &[]));
    files.push(("20000 parts", file));
    // a table has room for many components from the first on
    let own = [&[0xFF, 0x53, 0, 9, 0, 0, 0, 4, 4, 0, 1][..], &[0xFF, 0x5D, 0, 5, 0, 0x40, 9 << 3]].concat();
    let mut file = Header {
        components: 1,
        levels: 0,
        ..tiny_tiles
    }
    .start();
    (0..50_000).for_each(|tile| part(&mut file, tile, 0, &own, &[]));
    files.push(("50000 tiles with settings of their own", file));
    for (name, file) in files {
        let (stream, taken) = cost(|| Codestream::read(&file).expect(name));
        println!("{name}: {} bytes, {} taken, {} said", file.len(), taken.bytes, stream.held);
        assert!(
            taken.bytes <= stream.held as isize,
            "{name}: {} bytes, {} said",
            taken.bytes,
            stream.held
        );
        assert!(stream.held < 100_000 + 48 * file.len(), "{name}: {} bytes said", stream.held);
        assert!(Codestream::read_within(&file, stream.held).is_ok(), "{name}");
        let (less, taken) = cost(|| Codestream::read_within(&file, stream.held / 2).err());
        assert_eq!(less, Some(Error::TooLarge), "{name}");
        assert!(taken.bytes <= stream.held as isize / 2, "{name}: {} bytes", taken.bytes);
    }
}

/// A header may have a quantiser for each of thousands of components. The search for a damaged byte puts the exponents of a few of them in
/// line, and goes over the others as over any other segment.
#[test]
fn a_search_does_not_work_out_every_quantiser() {
    let header = Header {
        components: 4000,
        levels: 10,
        ..Header::of_one_tile(100, 100)
    };
    // segments of one length that have a wavelet for each component, or a quantiser
    let cycles = [(0xFF53, 0), (0xFF5D, 0x40)].map(|(marker, kind)| {
        let mut file = header.start();
        for component in 0..4000u16 {
            segment(&mut file, marker, &[&component.to_be_bytes()[..], &[kind], &[0x48; 31]].concat());
        }
        part(&mut file, 0, 0, &[], &[]);
        let (suspects, taken) = cost(|| Suspects::find(&file, 1 << 26).expect("a main header"));
        println!(
            "{} suspects, {} in line, {} cycles",
            suspects.settings.len(),
            suspects.in_line.len(),
            taken.cycles
        );
        taken.cycles
    });
    assert!(cycles[1] <= 8 * cycles[0], "{cycles:?} cycles");
}

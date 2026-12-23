//! Every allocation ends against a page that cannot be touched: a load or a store past a document, or past the room of an output
//! vector, ends the test at once. This is what checks the bounds the vector kernels claim.
#![cfg(windows)]

mod common;
#[path = "inflate/make.rs"]
mod make;
#[path = "inflate/reference.rs"]
mod reference;
use aurora_mesh::build::{Bounds, Builder, Shared};
use aurora_mesh::llsd::Stream;
use aurora_mesh::unpack::{Domain, copy_indices, unpack};
use aurora_mesh::{decode_lod, weights};
use common::{Rng, all_paths, alone};
use reference::{Pair, Random, compress, data};
use std::alloc::{GlobalAlloc, Layout};
use std::ffi::c_void;

const PAGE: usize = 4096;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(address: *mut c_void, size: usize, kind: u32, protection: u32) -> *mut c_void;
    fn VirtualFree(address: *mut c_void, size: usize, kind: u32) -> i32;
}

struct Guard;

// SAFETY: each block is made of whole pages of its own, long enough and aligned as asked.
unsafe impl GlobalAlloc for Guard {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        const RESERVE: u32 = 0x2000;
        const COMMIT: u32 = 0x1000;
        const NO_ACCESS: u32 = 1;
        const READ_WRITE: u32 = 4;
        if layout.align() > PAGE {
            return std::ptr::null_mut();
        }
        let size = layout.size().next_multiple_of(PAGE);
        // SAFETY: one page more is reserved, and never committed: it is the guard.
        unsafe {
            let base = VirtualAlloc(std::ptr::null_mut(), size + PAGE, RESERVE, NO_ACCESS);
            if base.is_null() || VirtualAlloc(base, size, COMMIT, READ_WRITE).is_null() {
                return std::ptr::null_mut();
            }
            // Flush against the guard, but for what the alignment asks.
            base.cast::<u8>().add((size - layout.size()) / layout.align() * layout.align())
        }
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        const RELEASE: u32 = 0x8000;
        let size = layout.size().next_multiple_of(PAGE);
        // SAFETY: the block comes from `alloc` with that layout: its first page is where the last `size` bytes before the guard start.
        unsafe {
            VirtualFree(
                p.sub(p.addr() % PAGE + (p.addr() % PAGE + layout.size()).next_multiple_of(PAGE) - size)
                    .cast(),
                0,
                RELEASE,
            );
        }
    }
}

#[global_allocator]
static GUARD: Guard = Guard;

/// A copy whose last byte is the last before the guard.
fn flush(bytes: &[u8]) -> Box<[u8]> {
    bytes.into()
}

#[test]
fn kernels_stay_within_their_buffers() {
    all_paths(|_| kernels());
}

fn kernels() {
    let mut rng = Rng(0x6a4d);
    let domain = Domain::new([-1.5; 3], [2.5; 3]);
    for after in [0, 1, 2, 13, 47, 63, 64, 200] {
        for count in (0..70).chain([127, 341, 342, 343, 511, 700]) {
            let mut stream = |len: usize| flush(&(0..len + after).map(|_| rng.next() as u8).collect::<Vec<_>>());
            for cut in [0, 1, 5] {
                let len = (count * 6usize).saturating_sub(cut);
                unpack(Stream::new(&stream(len), len), count, &domain, &mut vec![]);
                let len = (count * 4usize).saturating_sub(cut);
                unpack(Stream::new(&stream(len), len), count, &Domain::new([0.0; 2], [1.0; 2]), &mut vec![]);
            }
            copy_indices(&flush(&stream(count)[..count]), count, &mut vec![]);
        }
    }
    for round in 0..40_000usize {
        // Records of every kind, or of one, cut anywhere, followed by a few bytes or none.
        let vertices = match round % 50 {
            0 => 900,
            1..20 => 60 + rng.below(80),
            _ => 1 + rng.below(60),
        };
        let kind = rng.below(7);
        let mut data = vec![];
        for _ in 0..vertices {
            let n = if kind < 5 { kind } else { rng.below(5) };
            for _ in 0..n * 3 {
                data.push(rng.below(255) as u8);
            }
            if n < 4 {
                data.push(0xFF);
            }
        }
        let len = match round % 3 {
            0 => rng.below(data.len() + 1),
            // In the last records.
            1 => data.len().saturating_sub(rng.below(100)),
            _ => data.len(),
        };
        data.truncate(len + if round % 2 == 0 { 0 } else { rng.below(90) });
        let len = len.min(data.len());
        let count = (vertices + rng.below(5)).saturating_sub(rng.below(3));
        let (mut joints, mut weights) = (vec![], vec![]);
        weights::unpack(Stream::new(&flush(&data), len), count, &mut joints, &mut weights);
        assert!(joints.len() == count && weights.len() == count);
    }
}

#[test]
fn a_document_ends_anywhere() {
    all_paths(|_| document());
}

fn document() {
    // A small section of two faces, whole and cut at each byte.
    let mut d = common::Doc::default();
    d.open(b'[', 2);
    for vertices in [5usize, 33] {
        d.open(b'{', 5);
        d.key("Normal");
        d.payload(b'b', &vec![1; vertices * 6]);
        d.key("Position");
        d.payload(b'b', &vec![2; vertices * 6]);
        d.key("TexCoord0");
        d.payload(b'b', &vec![3; vertices * 4]);
        d.key("TriangleList");
        d.payload(b'b', &[0; 18]);
        d.key("Weights");
        d.payload(b'b', &vec![[4, 4, 4, 0xFF]; vertices].concat());
        d.0.push(b'}');
    }
    d.0.push(b']');
    for len in 0..=d.0.len() {
        assert_eq!(decode_lod(&flush(&d.0[..len])).is_ok(), len == d.0.len());
    }
}

#[test]
fn streams_stay_within_their_buffers() {
    let _alone = alone();
    let mut random = Random(0x9_1234_5678);
    for round in 0..if cfg!(debug_assertions) { 200 } else { 1500 } {
        // The input ends its block of memory: a copy of exactly its size.
        let mut z = if round % 4 == 0 {
            let most = [100, 3000, 12_000][random.below(3)];
            make::random_stream(&mut random, 1 + round % 3, most)
        } else {
            let n = random.below_one_of(&[100, 1500, 3000, 20_000]);
            compress(&data(&mut random, n), [1, 6, 9][round % 3])
        };
        if round % 2 == 1 {
            for _ in 0..1 + random.below(3) {
                let bit = random.below(z.len() * 8);
                z[bit / 8] ^= 1 << (bit % 8);
            }
        }
        if round % 5 == 4 {
            z.truncate(random.below(z.len()));
        }
        let z = z.into_boxed_slice();
        // New decoders: their memory ends at a page too, and the output grows from nothing.
        let mut pair = Pair::default();
        let whole = pair.check(&z, &[0, 1, 64, random.below(20_000)]).unwrap();
        let n = whole.as_ref().map_or(20_000, |out| out.len());
        for max in [n.saturating_sub(1), random.below(n + 1)] {
            pair.check_limit(&z, &whole, max).unwrap();
        }
        // The input's end is read from a copy of 1,024 bytes at most: that many after the header, cut there, so that the steps begun at the
        // last bit go as far after them as they can.
        if let Some(cut) = z.get(..1026) {
            pair.check(&Box::<[u8]>::from(cut), &[64, 5000]).unwrap().unwrap_err();
        }
    }
}

/// The geometry of random surfaces, by builders whose memory has never been used.
#[test]
fn surfaces_stay_within_their_buffers() {
    all_paths(|_| {
        let mut rng = common::surfaces::Rng(0x77);
        for round in 0..if cfg!(debug_assertions) { 60 } else { 400 } {
            let (mut face, bind) = common::surfaces::surface(&mut rng);
            if round % 3 == 0 {
                face.joints = vec![[0, 1, 2, 3]; face.positions.len()];
                face.weights = vec![[0.5, 0.25, 0.125, 0.125]; face.positions.len()];
            }
            // Vectors of exactly their size: a clone has no room left.
            let face = face.clone();
            let made = Builder::default().face(&face, &Shared::new(bind, None), &mut Bounds::default(), true);
            assert!(made.is_some_and(|g| g.indices.len() == face.indices.len()), "{round}");
        }
    });
}

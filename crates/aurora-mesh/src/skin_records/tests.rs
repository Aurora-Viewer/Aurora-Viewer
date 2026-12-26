use super::*;
use crate::cpu::PATHS;

/// xorshift64*: the tests need no more.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn weight(&mut self) -> f32 {
        match self.below(9) {
            0 => f32::from_bits(self.next() as u32),
            1 => [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 3e9, -3e9, -0.0][self.below(6)],
            2 => (self.below(65536) as f32 + 0.5) / 65535.0,
            _ => (self.next() & 0xff_ffff) as f32 / 16_777_216.0,
        }
    }
}

type Plain = Vec<([u8; 4], [u16; 4])>;

fn bare(v: &[SkinVertex]) -> Plain {
    v.iter().map(|v| (v.joints, v.weights)).collect()
}

fn compare(face: Rigging, map: &[u8]) {
    let truth = plain(face, map).map(|v| bare(&v));
    let ready = JointMap::new(map).unwrap();
    for path in PATHS.into_iter().filter(|p| p.supported()) {
        let mut out = vec![];
        let some = records_on(path, face, &ready, &mut out);
        assert_eq!(
            some.then(|| bare(&out)),
            truth,
            "{path:?}, {} vertices, a map of {}",
            face.n,
            map.len()
        );
        assert!(some || out.is_empty());
    }
}

#[test]
fn any_lengths_joints_weights_and_sources() {
    let mut r = Rng(5);
    for _ in 0..60_000 {
        let n = r.below(50);
        let reach = [16, 40, 256][r.below(3)];
        let short = usize::from(n > 0 && r.below(30) == 0);
        let joints: Vec<[u8; 4]> = (0..n - short).map(|_| std::array::from_fn(|_| r.below(reach) as u8)).collect();
        let short = usize::from(n > 0 && r.below(30) == 0);
        let weights: Vec<[f32; 4]> = (0..n - short).map(|_| std::array::from_fn(|_| r.weight())).collect();
        let long = [20, 60, 110, 128, 129, 300][r.below(6)];
        let map: Vec<u8> = (0..1 + r.below(long)).map(|_| r.next() as u8).collect();
        let count = r.below(2 * n + 2);
        let mut at = 0;
        let mut jumps = r.below(4) * 5;
        if r.below(20) == 0 {
            // a source past the end
            jumps = 100;
        }
        let sources: Vec<u16> = (0..count)
            .map(|_| {
                at = if r.below(100) < jumps {
                    r.below((n + usize::from(jumps == 100)).max(1))
                } else {
                    (at + 1) % n.max(1)
                };
                at as u16
            })
            .collect();
        let sources = match r.below(4) {
            0 => None,
            1 => Some((0..n as u16).collect()),
            _ => Some(sources),
        };
        compare(
            Rigging {
                n,
                joints: &joints,
                weights: &weights,
                sources: sources.as_deref(),
            },
            &map,
        );
    }
}

/// `trunc(w * 65535 + almost a half)` and its fused form with a true half against the rule itself, `(trunc(w * 131070) + 1) >> 1`.
fn floats(step: usize) {
    const N: usize = 1024;
    let map = JointMap::new(&[0]).unwrap();
    let joints = [[0u8; 4]; N];
    let (mut weights, mut out) = (vec![[0.0f32; 4]; N], vec![]);
    for block in (0..1u32 << 20).step_by(step) {
        for (k, w) in weights.as_flattened_mut().iter_mut().enumerate() {
            *w = f32::from_bits(block << 12 | k as u32);
        }
        for path in PATHS.into_iter().filter(|p| p.supported()) {
            assert!(records_on(
                path,
                Rigging {
                    n: N,
                    joints: &joints,
                    weights: &weights,
                    sources: None
                },
                &map,
                &mut out
            ));
            for (w, o) in weights.iter().flatten().zip(out.iter().flat_map(|o| o.weights)) {
                let rule = (((w.clamp(0.0, 1.0) * 131070.0) as u32 + 1) >> 1) as u16;
                assert_eq!(o, rule, "{path:?}: {w:e}");
            }
        }
    }
}

#[test]
fn weights_of_one_block_of_floats_in_a_hundred() {
    floats(97);
}

#[test]
#[ignore = "all the 2^32 floats: a minute"]
fn weights_of_every_float() {
    floats(1);
}

#[test]
fn exact_capacity_and_no_map() {
    assert!(JointMap::new(&[]).is_none());
    let map = JointMap::new(&[9, 8]).unwrap();
    let face = Rigging {
        n: 13,
        joints: &[[0, 1, 2, 255]; 13],
        weights: &[[1.0, 0.5, 0.0, 2.0]; 13],
        sources: None,
    };
    let v = records(face, &map).unwrap();
    assert_eq!((v.len(), v.capacity()), (13, 13));
    assert!(v.iter().all(|v| v.joints == [9, 8, 8, 8] && v.weights == [65535, 32768, 0, 65535]));
    // no rigging: the map's first joint holds the face
    let v = records(Rigging { joints: &[], ..face }, &map).unwrap();
    assert!(v.len() == 13 && v.iter().all(|v| v.joints == [9; 4] && v.weights == [65535, 0, 0, 0]));
}

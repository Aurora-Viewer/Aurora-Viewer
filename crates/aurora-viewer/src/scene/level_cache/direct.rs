//! Self-contained levels. The simplifier keeps positions and UVs from
//! the original grid. Try its usual domains and keep the 16-bit stream
//! only when decoding every word gives the original float bits. A custom
//! domain, a smoothed normal or even a negative zero can need full floats.

use super::{Cursor, MeshFace, NORMALS, SCALE, SKIN, UVS, finite, write_floats};

/// Space for a fully expanded face, plus one byte per present stream
/// for the representation. Use this same bound before allocating on read.
pub(super) fn size(n: usize, indices: usize, bits: u8) -> usize {
    9 + 12 * usize::from(bits & SCALE != 0)
        + 1
        + 12 * n
        + usize::from(bits & UVS != 0) * (1 + 8 * n)
        + usize::from(bits & NORMALS != 0) * (1 + 12 * n)
        + usize::from(bits & SKIN != 0) * (1 + 20 * n)
        + 2 * indices
}

/// Write whole groups of twelve components: four positions or six UVs.
/// Any failed trial is discarded by the caller.
fn try_grid(out: &mut Vec<u8>, values: &[f32], scale: f32, offset: f32) -> bool {
    let factor = 65535.0 / scale;
    // At 1.5 * 2^23 the spacing of f32 numbers is one. The low bits
    // are the rounded word. The round trip below also guards the range.
    let code = |x: f32| ((x - offset) * factor + 12_582_912.0).to_bits() as u16;
    let exact = |x: f32, word: u16| {
        let v = f32::from(word);
        // Same split reciprocal as mesh::decode_components.
        let unit = v * (1.0 / 65536.0) + v * (1.0 / 65536.0 / 65535.0);
        (unit * scale + offset).to_bits() == x.to_bits()
    };
    let (batches, tail) = values.as_chunks::<12>();
    for batch in batches {
        let words = batch.map(code);
        if !batch.iter().zip(words).fold(true, |valid, (&x, word)| valid & exact(x, word)) {
            return false;
        }
        out.extend(words.into_iter().flat_map(u16::to_le_bytes));
    }
    for &x in tail {
        let word = code(x);
        if !exact(x, word) {
            return false;
        }
        out.extend_from_slice(&word.to_le_bytes());
    }
    true
}

fn write_grid<const N: usize>(out: &mut Vec<u8>, values: &[[f32; N]], scale: f32, offset: f32) {
    let start = out.len();
    out.push(1);
    if values.len() < 8 || !try_grid(out, values.as_flattened(), scale, offset) {
        out.truncate(start);
        out.push(0);
        write_floats(out, values);
    }
}

fn write_skin(out: &mut Vec<u8>, f: &MeshFace) {
    // Omit only lanes whose exact values follow from the record type.
    if f.weights.iter().all(|w| w.map(f32::to_bits) == [1f32.to_bits(), 0, 0, 0]) && f.joints.iter().all(|j| j[1..] == [0; 3]) {
        out.push(1);
        out.extend(f.joints.iter().map(|j| j[0]));
    } else if f.weights.iter().all(|w| w[2].to_bits() | w[3].to_bits() == 0) && f.joints.iter().all(|j| j[2..] == [0; 2]) {
        out.push(2);
        out.extend(f.joints.iter().flat_map(|j| [j[0], j[1]]));
        out.extend(f.weights.iter().flat_map(|w| [w[0], w[1]]).flat_map(f32::to_le_bytes));
    } else {
        out.push(4);
        out.extend_from_slice(f.joints.as_flattened());
        write_floats(out, &f.weights);
    }
}

pub(super) fn write(out: &mut Vec<u8>, f: &MeshFace, bits: u8) {
    write_floats(out, f.normalized_scale.as_slice());
    write_grid(out, &f.positions, 1.0, -0.5);
    if bits & UVS != 0 {
        write_grid(out, &f.uvs, 1.0, 0.0);
    }
    if bits & SKIN != 0 {
        write_skin(out, f);
    }
    if bits & NORMALS != 0 {
        write_grid(out, &f.normals, 2.0, -1.0);
    }
}

impl Cursor<'_> {
    fn grid<const N: usize>(&mut self, n: usize, scale: f32, offset: f32) -> Option<Vec<[f32; N]>> {
        match self.byte()? {
            0 => self.floats(n),
            1 => aurora_assets::mesh::expand_grid(self.take(2 * N * n)?, scale, offset),
            _ => None,
        }
    }

    fn skin(&mut self, n: usize, f: &mut MeshFace) -> Option<()> {
        match self.byte()? {
            1 => {
                f.joints = self.take(n)?.iter().map(|&j| [j, 0, 0, 0]).collect();
                f.weights = vec![[1., 0., 0., 0.]; n];
            }
            2 => {
                f.joints = self.take(2 * n)?.as_chunks::<2>().0.iter().map(|&[a, b]| [a, b, 0, 0]).collect();
                let pairs = self.take(8 * n)?.as_chunks::<4>().0.as_chunks::<2>().0;
                f.weights = pairs
                    .iter()
                    .map(|&[a, b]| [f32::from_le_bytes(a), f32::from_le_bytes(b), 0., 0.])
                    .collect();
                if !finite(f.weights.as_flattened()) {
                    return None;
                }
            }
            4 => {
                f.joints = self.take(4 * n)?.as_chunks::<4>().0.to_vec();
                f.weights = self.floats(n)?;
            }
            _ => return None,
        }
        Some(())
    }

    pub(super) fn direct(&mut self, n: usize, bits: u8) -> Option<MeshFace> {
        if bits & !(NORMALS | UVS | SKIN | SCALE) != 0 {
            return None;
        }
        let mut f = MeshFace::default();
        if bits & SCALE != 0 {
            let scale = self.xyz()?;
            if !scale.iter().all(|v| v.is_finite() && *v > 0.0) {
                return None;
            }
            f.normalized_scale = Some(scale);
        }
        f.positions = self.grid(n, 1.0, -0.5)?;
        if bits & UVS != 0 {
            f.uvs = self.grid(n, 1.0, 0.0)?;
        }
        if bits & SKIN != 0 {
            self.skin(n, &mut f)?;
        }
        if bits & NORMALS != 0 {
            f.normals = self.grid(n, 2.0, -1.0)?;
        }
        Some(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_domains_preserve_every_word_and_fall_back_for_one_different_bit() {
        fn check<const N: usize>(scale: f32, origin: f32) {
            let mut rows: Vec<_> = (0..=u16::MAX)
                .map(|i| {
                    let v = f32::from(i) / 65535.0 * scale + origin;
                    [v; N]
                })
                .collect();
            let round_trip = |rows: &[[f32; N]], tag| {
                let mut bytes = vec![7];
                write_grid(&mut bytes, rows, scale, origin);
                assert_eq!(bytes[0..2], [7, tag]);
                let mut c = Cursor(&bytes[1..]);
                let back = c.grid::<N>(rows.len(), scale, origin).unwrap();
                assert!(c.0.is_empty());
                assert_eq!(rows.len(), back.len());
                assert!(rows.iter().zip(back).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
                assert!(Cursor(&bytes[1..bytes.len() - 1]).grid::<N>(rows.len(), scale, origin).is_none());
            };
            for n in 0..24 {
                round_trip(&rows[..n], u8::from(n >= 8));
            }
            round_trip(&rows, 1);
            let last = &mut rows.last_mut().unwrap()[N - 1];
            *last = f32::from_bits(last.to_bits() ^ 1);
            round_trip(&rows, 0);
            rows[0][0] = -0.0;
            round_trip(&rows[..32], 0);
            assert!(Cursor(&[2; 128]).grid::<N>(8, scale, origin).is_none());
        }
        check::<3>(1.0, -0.5);
        check::<3>(2.0, -1.0);
        check::<2>(1.0, 0.0);
    }

    #[test]
    fn skin_omits_only_exact_default_lanes() {
        let cases = [
            (1, [1., 0., 0., 0.], [7, 0, 0, 0]),
            (2, [1., 0., 0., 0.], [7, 8, 0, 0]),
            (2, [0.25, 0.75, 0., 0.], [7, 8, 0, 0]),
            (4, [1., 0., -0., 0.], [7, 0, 0, 0]),
            (4, [0.25, 0.75, 0., 0.], [7, 8, 233, 0]),
            (4, [0.25, 0.25, 0.25, 0.25], [7, 8, 233, 255]),
        ];
        for (tag, weights, joints) in cases {
            let f = MeshFace {
                joints: vec![joints; 13],
                weights: vec![weights; 13],
                ..Default::default()
            };
            let mut bytes = Vec::new();
            write_skin(&mut bytes, &f);
            assert_eq!(bytes[0], tag);
            let mut back = MeshFace::default();
            let mut c = Cursor(&bytes);
            c.skin(13, &mut back).unwrap();
            assert!(c.0.is_empty());
            assert_eq!(back.joints, f.joints);
            assert_eq!(back.weights.len(), 13);
            assert!(back.weights.iter().all(|w| w.map(f32::to_bits) == weights.map(f32::to_bits)));
            assert!(Cursor(&bytes[..bytes.len() - 1]).skin(13, &mut back).is_none());
            if tag != 1 {
                let n = bytes.len();
                bytes[n - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
                assert!(Cursor(&bytes).skin(13, &mut back).is_none());
            }
        }
        assert!(Cursor(&[3; 128]).skin(1, &mut MeshFace::default()).is_none());
    }
}

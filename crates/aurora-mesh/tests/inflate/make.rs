//! Streams made by hand: any code, any symbol, valid or not.
#![allow(dead_code)]
use super::reference::Random;

/// Writes a stream bit by bit.
#[derive(Clone)]
pub struct W {
    pub v: Vec<u8>,
    pub n: usize,
}
impl W {
    pub fn new(header: &[u8]) -> W {
        W {
            v: header.to_vec(),
            n: 8 * header.len(),
        }
    }
    pub fn zlib() -> W {
        W::new(&[0x78, 0x9c])
    }
    pub fn bits(&mut self, x: u32, n: u32) -> &mut W {
        for i in 0..n {
            if self.n & 7 == 0 {
                self.v.push(0);
            }
            *self.v.last_mut().unwrap() |= ((x >> i & 1) as u8) << (self.n & 7);
            self.n += 1;
        }
        self
    }
    /// A Huffman code goes from its first bit, the highest one.
    pub fn code(&mut self, x: u32, n: u32) -> &mut W {
        for i in (0..n).rev() {
            self.bits(x >> i & 1, 1);
        }
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut W {
        self.v.extend(b);
        self.n = 8 * self.v.len();
        self
    }
    pub fn adler(&mut self, data: &[u8]) -> &mut W {
        self.bytes(&aurora_mesh::inflate::adler32(data).to_be_bytes())
    }
    /// Header of a dynamic block with the lengths sent plainly, 4 bits each.
    pub fn dynamic(&mut self, last: bool, ll: &[u8], d: &[u8]) -> &mut W {
        self.header(last, ll.len(), d.len(), &std::array::from_fn(|i| if i < 16 { 4 } else { 0 }));
        for l in ll.iter().chain(d) {
            self.code(*l as u32, 4);
        }
        self
    }
    pub fn header(&mut self, last: bool, ll: usize, d: usize, cl: &[u8; 19]) -> &mut W {
        self.bits(last as u32, 1)
            .bits(2, 2)
            .bits(ll as u32 - 257, 5)
            .bits(d as u32 - 1, 5)
            .bits(15, 4);
        for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15] {
            self.bits(cl[i] as u32, 3);
        }
        self
    }
}

/// A random complete code over `n` of `of` symbols, `must` among them, no longer than `max` bits.
pub fn random_code(r: &mut Random, of: usize, n: usize, must: Option<usize>, max: u8) -> Vec<u8> {
    let mut leaves = vec![0u8];
    while leaves.len() < n {
        // Some codes are splayed: splitting the last leaf again and again makes the longest ones.
        let i = if r.below(3) == 0 { leaves.len() - 1 } else { r.below(leaves.len()) };
        if leaves[i] < max {
            leaves[i] += 1;
            leaves.push(leaves[i]);
        } else if leaves.iter().all(|l| *l == max) {
            break;
        }
    }
    if n == 1 {
        leaves[0] = 1;
    }
    let mut symbols: Vec<usize> = (0..of).collect();
    for i in 0..of {
        symbols.swap(i, i + r.below(of - i));
    }
    if let Some(m) = must {
        let at = symbols.iter().position(|s| *s == m).unwrap();
        let to = r.below(leaves.len());
        symbols.swap(at, to);
    }
    let mut v = vec![0; of];
    leaves.iter().zip(symbols).for_each(|(l, s)| v[s] = *l);
    v
}

/// The canonical codes of `lens`.
pub fn canonical(lens: &[u8]) -> Vec<u32> {
    let mut codes = vec![0; lens.len()];
    let mut code = 0;
    for l in 1..=15 {
        code <<= 1;
        for (s, _) in lens.iter().enumerate().filter(|x| *x.1 == l) {
            codes[s] = code;
            code += 1;
        }
    }
    codes
}

/// A valid stream of random blocks whose codes have nothing usual: any lengths up to 15 bits, any symbols.
pub fn random_stream(r: &mut Random, blocks: usize, most: usize) -> Vec<u8> {
    let base = |s: usize, first: u32, group: usize| -> (u32, u32) {
        // Lengths (from 3, by groups of 4) and distances (from 1, by groups of 2) follow the same law.
        let x = if s < 2 * group { 0 } else { (s / group - 1) as u32 };
        (
            first
                + if s < 2 * group {
                    s as u32
                } else {
                    ((group + s % group) as u32) << x
                },
            x,
        )
    };
    let mut w = W::zlib();
    let mut out = Vec::<u8>::new();
    for b in 0..blocks {
        let last = b + 1 == blocks;
        if r.below(8) == 0 {
            let data: Vec<u8> = (0..r.below(300)).map(|_| r.number() as u8).collect();
            let n = data.len() as u16;
            w.bits(last as u32, 3);
            w.bytes(&n.to_le_bytes()).bytes(&(!n).to_le_bytes()).bytes(&data);
            out.extend(&data);
            continue;
        }
        let max = [15, 15, 14, 12, 11, 10, 9][r.below(7)];
        let n = [285, 60, 8][r.below(3)];
        let n = 2 + r.below(n);
        let ll = random_code(r, 286, n, Some(256), max);
        let n = [1, 2, 5, 12, 30][r.below(5)];
        let max = [15, 13, 10][r.below(3)];
        let d = random_code(r, 30, n, None, max);
        w.dynamic(last, &ll, &d);
        let (lc, dc) = (canonical(&ll), canonical(&d));
        let distances: Vec<usize> = (0..30).filter(|s| d[*s] > 0).collect();
        // Symbols drawn as their code lengths say, by random bits: the first ones of the table by a scan would be too slow.
        let used: Vec<usize> = (0..286).filter(|s| ll[*s] > 0 && *s != 256).collect();
        for _ in 0..r.below(most) {
            let s = loop {
                let s = used[r.below(used.len())];
                // Uniform over the symbols: long codes are as frequent as short ones, the opposite of an encoder's block.
                if r.below(4) > 0 || ll[s] <= 8 {
                    break s;
                }
            };
            if s < 256 {
                w.code(lc[s], ll[s] as u32);
                out.push(s as u8);
                continue;
            }
            let (from, x) = if s == 285 { (258, 0) } else { base(s - 257, 3, 4) };
            let extra = r.number() as u32 & ((1 << x) - 1);
            let len = (from + extra) as usize;
            let ds = distances[r.below(distances.len())];
            let (dbase, dx) = base(ds, 1, 2);
            let room = out.len() as i64 - dbase as i64;
            if room < 0 {
                continue;
            }
            let dextra = r.below((room as usize + 1).min(1 << dx)) as u32;
            let dist = (dbase + dextra) as usize;
            w.code(lc[s], ll[s] as u32)
                .bits(extra, x)
                .code(dc[ds], d[ds] as u32)
                .bits(dextra, dx);
            for _ in 0..len {
                out.push(out[out.len() - dist]);
            }
        }
        w.code(lc[256], ll[256] as u32);
    }
    w.adler(&out);
    w.v
}

/// (base, extra bits) of the length symbol 257 + `s`.
pub fn length_of(s: usize) -> (u32, u32) {
    if s == 28 {
        return (258, 0);
    }
    let x = if s < 8 { 0 } else { (s / 4 - 1) as u32 };
    (3 + if s < 8 { s as u32 } else { ((4 + s % 4) as u32) << x }, x)
}
/// (base, extra bits) of the distance symbol `s`.
pub fn distance_of(s: usize) -> (u32, u32) {
    let x = if s < 4 { 0 } else { (s / 2 - 1) as u32 };
    (1 + if s < 4 { s as u32 } else { ((2 + s % 2) as u32) << x }, x)
}

/// One block with the codes given, and what it means.
pub struct Block {
    pub w: W,
    pub out: Vec<u8>,
    pub ll: Vec<u8>,
    pub d: Vec<u8>,
    codes: (Vec<u32>, Vec<u32>),
}
impl Block {
    pub fn new(ll: &[u8], d: &[u8]) -> Block {
        let mut w = W::zlib();
        w.dynamic(true, ll, d);
        Block {
            w,
            out: vec![],
            ll: ll.to_vec(),
            d: d.to_vec(),
            codes: (canonical(ll), canonical(d)),
        }
    }
    pub fn literal(&mut self, b: u8) {
        self.w.code(self.codes.0[b as usize], self.ll[b as usize] as u32);
        self.out.push(b);
    }
    /// A match by symbols and extra bits. A distance that is not there gives a stream to refuse.
    pub fn copy(&mut self, l: usize, extra: u32, d: usize, dextra: u32) {
        let ((base, x), (dbase, dx)) = (length_of(l), distance_of(d));
        self.w.code(self.codes.0[257 + l], self.ll[257 + l] as u32).bits(extra, x);
        self.w.code(self.codes.1[d], self.d[d] as u32).bits(dextra, dx);
        let dist = (dbase + dextra) as usize;
        for _ in 0..base + extra {
            let n = self.out.len();
            self.out.push(if dist > n { 0 } else { self.out[n - dist] });
        }
    }
    pub fn end(mut self) -> (Vec<u8>, Vec<u8>) {
        self.w.code(self.codes.0[256], self.ll[256] as u32).adler(&self.out);
        (self.w.v, self.out)
    }
}

//! A refinement pass as a list of decisions, in the order of the scan: what a lane is given, and what it gives back.
//!
//! With PEXT and PDEP, the bits of a stripe go to the lists and back by its four pairs of tiles. Without them, those of four tiles do it at
//! once in a register, and only the tiles that have some: two thirds of them have none.

use crate::lanes::in_flight::{InFlight, STRIPES, TILES, Words};
use crate::lanes::registers::{Kind, Register, inlined};
use crate::lanes::stripe;

/// A bit a decision, the first one lowest in the first word: 4096 of them, and what is read and written past the last one.
pub type List = [u32; 128 + 4];
pub const EMPTY: List = [0; 128 + 4];

/// Eight bytes from byte `at` on.
///
/// # Safety
/// `at` is 520 at most.
#[inline(always)]
unsafe fn read_8(list: &List, at: usize) -> u64 {
    debug_assert!(at <= 520);
    // SAFETY: asked of the caller.
    unsafe { list.as_ptr().cast::<u8>().add(at).cast::<u64>().read_unaligned() }
}
/// # Safety
/// The same.
#[inline(always)]
unsafe fn write_8(list: &mut List, at: usize, word: u64) {
    debug_assert!(at <= 520);
    // SAFETY: asked of the caller.
    unsafe { list.as_mut_ptr().cast::<u8>().add(at).cast::<u64>().write_unaligned(word) }
}

/// Lists the refinement pass that `block` is at, and gives how many decisions it has. A sample has a bit in each list: whether it is
/// refined for the first time; and whether it has a significant neighbour. `new` is room to work in.
///
/// The words of the block are those of the pass from there on: `refined` has its samples, and `near` those that have a neighbour, which the
/// clean-up pass looks up next.
///
/// # Safety
/// This processor is a `K`.
pub unsafe fn lay_out<K: Kind>(block: &mut InFlight, first: &mut List, near: &mut List, new: &mut Words) -> usize {
    let work = inlined(
        #[inline(always)]
        move || {
            let stripes = block.stripes.min(STRIPES);
            let mut full = Full::new();
            // SAFETY: asked of the caller.
            let mut words = unsafe { stripe::Rolling::<K::Stripe>::new(stripes) };
            let read = inlined(
                #[inline(always)]
                |words: &Words, stripe: usize| {
                    // SAFETY: the same.
                    unsafe { stripe::read::<K::Stripe>(words, stripe) }
                },
            );
            for stripe in 0..stripes {
                let beside = words.next(&block.words);
                // those that were significant when their plane began
                let now = beside[1].without(read(&block.visited, stripe));
                stripe::write(new, stripe, now.without(read(&block.refined, stripe)));
                stripe::write(&mut block.refined, stripe, now);
                stripe::write(&mut block.near, stripe, stripe::neighbours(beside));
                if !K::PEXT {
                    full.add(stripe, now);
                }
            }
            let mut to = Writer {
                lists: [first, near],
                count: 0,
                last: [0; 2],
            };
            // SAFETY: the same.
            unsafe {
                if K::PEXT {
                    write_pairs::<K>(&mut to, stripes, &block.refined, [new, &block.near]);
                } else {
                    write_fours::<K::Words>(&mut to, &full, &block.refined, [new, &block.near]);
                }
            }
            to.end()
        },
    );
    // SAFETY: the same.
    unsafe { K::with(work) }
}

/// Puts what a list gave in the plane of the pass, whose samples are those that `lay_out` left in `refined`.
///
/// # Safety
/// This processor is a `K`.
pub unsafe fn put_back<K: Kind>(block: &mut InFlight, ones: &List) {
    let stripes = block.stripes.min(STRIPES);
    let (now, plane) = (&block.refined, &mut block.magnitude[block.next / 3]);
    let work = inlined(
        #[inline(always)]
        move || {
            // SAFETY: asked of the caller.
            unsafe {
                if K::PEXT {
                    read_pairs::<K>(ones, stripes, now, plane);
                } else {
                    *plane = [0; TILES];
                    let mut full = Full::new();
                    for stripe in 0..stripes {
                        full.add(stripe, stripe::read::<K::Stripe>(now, stripe));
                    }
                    read_fours::<K::Words>(ones, &full, now, plane);
                }
            }
        },
    );
    // SAFETY: the same.
    unsafe { K::with(work) }
}

/// Two lists as they are written, 64 bits at most at a time.
struct Writer<'a> {
    lists: [&'a mut List; 2],
    count: usize,
    /// The bits that wait to be written, from the last multiple of 8 on.
    last: [u64; 2],
}

impl Writer<'_> {
    /// `more` bits, `SHORT` of 56 at most.
    ///
    /// # Safety
    /// There were 4096 at most before them.
    #[inline(always)]
    unsafe fn push<const SHORT: bool>(&mut self, bits: [u64; 2], more: u32) {
        let (at, shift) = (self.count >> 3, self.count & 7);
        let written = (shift + more as usize) & !7;
        self.count += more as usize;
        for ((list, last), bits) in self.lists.iter_mut().zip(&mut self.last).zip(bits) {
            let all = *last | bits << shift;
            // SAFETY: asked of the caller.
            unsafe { write_8(list, at, all) }
            *last = if SHORT || written < 64 {
                all >> written
            } else {
                // (what the shift had pushed out at the top)
                bits >> 1 >> (63 - shift)
            };
        }
    }

    /// The last bits, with zeros behind them. Gives how many there are in all.
    #[inline(always)]
    fn end(mut self) -> usize {
        assert!(self.count <= 32 * TILES);
        // SAFETY: just checked.
        unsafe { self.push::<true>([0; 2], 0) }
        self.count
    }
}

/// The words of a stripe, two tiles in each.
type Pairs = [u64; 4];

#[inline(always)]
fn pairs(words: &Words, stripe: usize) -> Pairs {
    let two = words.as_chunks::<8>().0[stripe].as_chunks::<2>().0;
    std::array::from_fn(
        #[inline(always)]
        |pair| u64::from(two[pair][0]) | u64::from(two[pair][1]) << 32,
    )
}
/// How many decisions of a stripe come before those of each of its pairs of tiles, and how many there are in all.
#[inline(always)]
fn places(now: Pairs) -> ([u32; 4], u32) {
    let [a, b, c, d] = [now[0].count_ones(), now[1].count_ones(), now[2].count_ones(), now[3].count_ones()];
    ([0, a, a + b, a + b + c], a + b + c + d)
}

/// The bits of some words that are at those of `now`. A stripe has 26 of them on average at full size: its four pairs of tiles go to the
/// lists together, as a rule.
///
/// # Safety
/// This processor is a `K`, and it has PEXT.
#[inline(always)]
unsafe fn write_pairs<K: Kind>(to: &mut Writer, stripes: usize, now: &Words, bits: [&Words; 2]) {
    // (by way of the memory: out of a register, each word would take one operation more)
    for stripe in 0..stripes {
        let now = pairs(now, stripe);
        let together = inlined(
            #[inline(always)]
            |bits: &Words| {
                let bits = pairs(bits, stripe);
                // SAFETY: asked of the caller.
                unsafe {
                    [
                        K::together(bits[0], now[0]),
                        K::together(bits[1], now[1]),
                        K::together(bits[2], now[2]),
                        K::together(bits[3], now[3]),
                    ]
                }
            },
        );
        let (first, near) = (together(bits[0]), together(bits[1]));
        let (places, all) = places(now);
        // SAFETY: the samples of the stripes before this one, 256 in each.
        unsafe {
            if all <= 56 {
                let one = inlined(
                    #[inline(always)]
                    |bits: Pairs| bits[0] | bits[1] << places[1] | bits[2] << places[2] | bits[3] << places[3],
                );
                to.push::<true>([one(first), one(near)], all);
            } else {
                for pair in 0..4 {
                    to.push::<false>([first[pair], near[pair]], now[pair].count_ones());
                }
            }
        }
    }
}

/// Back to the places of `now`, in the words of `plane`.
///
/// # Safety
/// That of [`write_pairs`].
#[inline(always)]
unsafe fn read_pairs<K: Kind>(ones: &List, stripes: usize, now: &Words, plane: &mut Words) {
    let mut count = 0;
    for (stripe, plane) in plane.as_chunks_mut::<8>().0[..stripes].iter_mut().enumerate() {
        let now = pairs(now, stripe);
        let (places, all) = places(now);
        // 57 bits at least, from the byte of the first one
        // SAFETY: there are 4096 decisions at most.
        let from = |first: usize| unsafe { read_8(ones, first >> 3) } >> (first & 7);
        let few = (all <= 57).then(|| from(count));
        for (pair, two) in plane.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let found = match few {
                Some(bits) => bits >> places[pair],
                None => {
                    // (and those that lack from the next bytes)
                    let first = count + places[pair] as usize;
                    // SAFETY: the same: 8 bytes further than byte 512 at most.
                    from(first) | unsafe { read_8(ones, (first >> 3) + 8) } << 1 << (63 - (first & 7))
                }
            };
            // SAFETY: asked of the caller.
            let bits = unsafe { K::apart(found, now[pair]) };
            *two = [bits as u32, (bits >> 32) as u32];
        }
        count += all as usize;
    }
}

/// The tiles that have decisions, by number in the order of the scan. What is behind them is the number of some tile.
struct Full {
    tiles: [u8; TILES + 8],
    count: usize,
}

impl Full {
    #[inline(always)]
    fn new() -> Full {
        Full {
            tiles: [0; TILES + 8],
            count: 0,
        }
    }

    /// Those of a stripe, whose decisions are `now`.
    #[inline(always)]
    fn add<S: Register>(&mut self, stripe: usize, now: S) {
        /// The places of the bits of a byte, a byte each, the first one lowest, and zeros behind them.
        static PLACES: [u64; 256] = {
            let (mut all, mut byte) = ([0; 256], 0);
            while byte < 256 {
                let (mut bits, mut n) = (byte as u32, 0);
                while bits != 0 {
                    all[byte] |= (bits.trailing_zeros() as u64) << (8 * n);
                    bits &= bits - 1;
                    n += 1;
                }
                byte += 1;
            }
            all
        };
        let some = !now.zeros_32() as usize & 0xFF;
        // (numbers below 128: no byte carries into the next)
        let numbers = PLACES[some] + 0x0808_0808_0808_0808 * stripe as u64;
        self.tiles[self.count..][..8].copy_from_slice(&numbers.to_le_bytes());
        self.count += some.count_ones() as usize;
    }

    /// The next four, from `at` on, all of them below [`TILES`]; and a mask of those that are there.
    ///
    /// # Safety
    /// The processor has the instructions of these registers.
    #[inline(always)]
    unsafe fn four<W: Register>(&self, at: usize) -> ([usize; 4], W) {
        static THERE: [u32; 8] = [!0, !0, !0, !0, 0, 0, 0, 0];
        let there = &THERE[4 - (self.count - at).min(4)..][..4];
        let [a, b, c, d] = *self.tiles[at..].first_chunk().expect("eight more tiles than there may be");
        // SAFETY: asked of the caller; 16 bytes.
        ([a.into(), b.into(), c.into(), d.into()], unsafe { W::read(there.as_ptr().cast()) })
    }
}

/// Four words of a block.
///
/// # Safety
/// The processor has the instructions of these registers, and the tiles come from [`Full::four`].
#[inline(always)]
unsafe fn read_4<W: Register>(words: &Words, tiles: [usize; 4]) -> W {
    const { assert!(W::BYTES == 16) }
    let word = inlined(
        #[inline(always)]
        |i: usize| {
            debug_assert!(tiles[i] < TILES);
            // SAFETY: asked of the caller.
            unsafe { *words.get_unchecked(tiles[i]) }
        },
    );
    // SAFETY: the same.
    unsafe { W::words([word(0), word(1), word(2), word(3)]) }
}
/// How many ones the first word of each pair has, and how many both have.
#[inline(always)]
fn counts<W: Register>(now: W) -> ([u32; 2], [u32; 2]) {
    let [ab, cd] = now.pairs();
    (
        [(ab as u32).count_ones(), (cd as u32).count_ones()],
        [ab.count_ones(), cd.count_ones()],
    )
}

/// What [`write_pairs`] does, for the tiles that have decisions.
///
/// # Safety
/// The processor has the instructions of these registers.
#[inline(always)]
unsafe fn write_fours<W: Register>(to: &mut Writer, full: &Full, now: &Words, bits: [&Words; 2]) {
    for at in (0..full.count).step_by(4) {
        // SAFETY: asked of the caller.
        let (now, bits) = unsafe {
            let (tiles, there) = full.four::<W>(at);
            (read_4::<W>(now, tiles) & there, [read_4(bits[0], tiles), read_4(bits[1], tiles)])
        };
        let (of_first, of_two) = counts(now);
        let [first, near] = together(now, bits);
        let (first, near) = (first.closed_up(of_first), near.closed_up(of_first));
        let all = of_two[0] + of_two[1];
        // SAFETY: the samples of the tiles before these, 32 in each.
        unsafe {
            if all <= 56 {
                to.push::<true>([first[0] | first[1] << of_two[0], near[0] | near[1] << of_two[0]], all);
            } else {
                to.push::<false>([first[0], near[0]], of_two[0]);
                to.push::<false>([first[1], near[1]], of_two[1]);
            }
        }
    }
}

/// What [`read_pairs`] does. The words of the other tiles are zeros already.
///
/// # Safety
/// That of [`write_fours`].
#[inline(always)]
unsafe fn read_fours<W: Register>(ones: &List, full: &Full, now: &Words, plane: &mut Words) {
    let mut count = 0;
    for at in (0..full.count).step_by(4) {
        // SAFETY: asked of the caller.
        let (tiles, now) = unsafe {
            let (tiles, there) = full.four::<W>(at);
            (tiles, read_4::<W>(now, tiles) & there)
        };
        let ([a, c], [ab, cd]) = counts(now);
        let from = inlined(
            #[inline(always)]
            |place: u32| {
                let first = count + place as usize;
                // SAFETY: there are 4096 decisions at most.
                (unsafe { read_8(ones, first >> 3) } >> (first & 7)) as u32
            },
        );
        // SAFETY: asked of the caller.
        let found = unsafe { W::words([from(0), from(a), from(ab), from(ab + c)]) };
        count += (ab + cd) as usize;
        // (the tiles that are not there are some others, which keep what they have)
        let [ab, cd] = apart(now, found).pairs();
        for (tile, word) in tiles.into_iter().zip([ab as u32, (ab >> 32) as u32, cd as u32, (cd >> 32) as u32]) {
            // SAFETY: a tile that comes from `four`.
            unsafe { *plane.get_unchecked_mut(tile) |= word }
        }
    }
}

/// What the bits of `mask` have to do to come together at the bottom of their word: those that move by 1 place, then by 2, 4, 8 and 16.
/// A bit goes down by the number of holes below it, one binary digit of that number at a time.
#[inline(always)]
fn moves<W: Register>(mut mask: W) -> [W; 5] {
    /// Those that move by `BY`, which do.
    #[inline(always)]
    fn digit<W: Register, const BY: i32>(mask: &mut W, holes: &mut W) -> W {
        // the places that have an odd number of holes below them
        let odd = *holes ^ holes.add_32(*holes);
        let odd = odd ^ odd.up_32::<2>();
        let odd = odd ^ odd.up_32::<4>();
        let odd = odd ^ odd.up_32::<8>();
        let odd = odd ^ odd.up_32::<16>();
        let moving = odd & *mask;
        *mask = mask.without(odd) | moving.down_32::<BY>();
        // one hole out of two is left, each for two
        *holes = holes.without(odd);
        moving
    }
    // (a hole is marked one place higher, for the places above it to count it)
    // SAFETY: the processor has registers.
    let mut holes = unsafe { W::all_32(!1) }.without(mask.add_32(mask));
    let (mask, holes) = (&mut mask, &mut holes);
    [
        digit::<W, 1>(mask, holes),
        digit::<W, 2>(mask, holes),
        digit::<W, 4>(mask, holes),
        digit::<W, 8>(mask, holes),
        digit::<W, 16>(mask, holes),
    ]
}

/// PEXT for four words at once, twice.
#[inline(always)]
fn together<W: Register>(mask: W, bits: [W; 2]) -> [W; 2] {
    #[inline(always)]
    fn down<W: Register, const BY: i32>(bits: W, moving: W) -> W {
        let moved = bits & moving;
        bits ^ moved | moved.down_32::<BY>()
    }
    let [a, b, c, d, e] = moves(mask);
    let of = inlined(
        #[inline(always)]
        |bits: W| {
            let bits = down::<W, 2>(down::<W, 1>(bits & mask, a), b);
            down::<W, 16>(down::<W, 8>(down::<W, 4>(bits, c), d), e)
        },
    );
    [of(bits[0]), of(bits[1])]
}

/// PDEP for four words at once.
#[inline(always)]
fn apart<W: Register>(mask: W, bits: W) -> W {
    /// (`moving` tells where they come from: where they go back to.)
    #[inline(always)]
    fn up<W: Register, const BY: i32>(bits: W, moving: W) -> W {
        bits.without(moving) | bits.up_32::<BY>() & moving
    }
    // the same way backwards
    let [a, b, c, d, e] = moves(mask);
    let bits = up::<W, 4>(up::<W, 8>(up::<W, 16>(bits, e), d), c);
    up::<W, 1>(up::<W, 2>(bits, b), a) & mask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::tests::for_every_kind;
    use crate::witness::blocks::Dice;

    #[test]
    fn bits_come_together_and_go_back_as_with_pext_and_pdep() {
        fn try_words<K: Kind>(name: &str) {
            let mut dice = Dice::new(5);
            for _ in 0..500 {
                let mut four = |sparse: bool| [0; 4].map(|_: u32| (dice.bits() & if sparse { dice.bits() } else { !0 }) as u32);
                let (mask, low, high) = (four(true), four(false), four(false));
                let words = |register: K::Words| {
                    let [a, b] = register.pairs();
                    [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
                };
                // SAFETY: this processor is one of them.
                let (gathered, back) = unsafe {
                    let [mask, low, high] = [mask, low, high].map(|four| <K::Words>::words(four));
                    (together(mask, [low, high]).map(words), words(apart(mask, low)))
                };
                for i in 0..4 {
                    let places: Vec<u32> = (0..32).filter(|place| mask[i] >> place & 1 == 1).collect();
                    let at = |i: usize| places.get(i).copied();
                    let gather = |bits: u32| (0..32).fold(0, |all, n| all | at(n).map_or(0, |place| (bits >> place & 1) << n));
                    let scatter = |bits: u32| (0..32).fold(0, |all, n| all | at(n).map_or(0, |place| (bits >> n & 1) << place));
                    assert_eq!(gathered[0][i], gather(low[i]), "{name}");
                    assert_eq!(gathered[1][i], gather(high[i]), "{name}");
                    assert_eq!(back[i], scatter(low[i]), "{name}");
                }
            }
        }
        for_every_kind!(try_words);
    }
}

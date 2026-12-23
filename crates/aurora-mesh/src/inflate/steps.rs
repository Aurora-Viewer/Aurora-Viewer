//! The decoding tables of the lanes and of the glue between them, as one state machine.
//!
//! A *step* reads the next 10 bits of the stream, looks up the entry of the current state, consumes the bits it says and moves to
//! the state it names. Literal, length and distance take the same instructions, so a lane needs no branch at all, and the rare cases
//! (long codes, many extra bits) are only one more step.
//!
//! Entry, 64 bits:
//! - 0..6: bits consumed by the step (a 64-bit shift ignores the two flags above);
//! - 6: [`RARE`], the token needs the careful path of the execution;
//! - 7: [`MARK`], the token starts at a literal/length position and is not a literal;
//! - 8..16: payload: the literal, the match length less 3, the distance symbol, or what a rare token is;
//! - 16..64: address of the table of the next state, so that naming it costs one shift.
//!
//! The low 16 bits are the *token*: all a lane writes. Tokens by (MARK, RARE):
//! - (0, 0): a literal; after a length, a distance symbol whose extra bits end the consumed bits;
//! - (1, 0): a match length;
//! - (1, 1): [`T_GAP`], [`T_END`], [`T_BAD`], [`T_HALT`], or [`T_LEN`] + length symbol, its extra bits being the payload of the next step;
//! - (0, 1): after a length only: [`T_GAP`], [`T_BAD`], or [`T_FAR`] + symbol, its extra bits being the next step's bits.
//!
//! What a step may consume is bounded so that four steps always fit in the 56 bits of one refill, see [`FOUR_STEPS`].

pub(super) use super::canon::dist_extra;
use super::canon::{self, Canon, LENGTHS, complete};

pub(super) const INDEX_BITS: u32 = 10;
pub(super) const TABLE: usize = 1 << INDEX_BITS;
pub(super) const RARE: u16 = 1 << 6;
pub(super) const MARK: u16 = 1 << 7;
pub(super) const SHIFT: u16 = 63;

/// The prefix of a long code: nothing produced.
pub(super) const T_GAP: u16 = 0;
pub(super) const T_END: u16 = 1;
pub(super) const T_BAD: u16 = 2;
/// What a lane writes for ever after one of the two above.
pub(super) const T_HALT: u16 = 3;
pub(super) const T_LEN: u16 = 64;
pub(super) const T_FAR: u16 = 64;

// The states, as numbers of tables. `build` writes the first cell of the table after the one it fills: these three are in this order.
const LITLEN: usize = 0;
const DIST: usize = 1;
/// Distance codes longer than 10 bits, after their common prefix.
const DIST_LONG: usize = 2;
/// Literal/length codes longer than 10 bits, by prefix.
const LIT_LONG: usize = 3;
/// A code longer than 10 bits takes 2^-11 of the code space at most, and there are 286 of them at most: 0.14 of the space, the end of
/// it, in pages of 2^-5 or more.
const LIT_PAGES: usize = 5;
/// Reads the 1 to 5 extra bits of a length that did not fit in the 10 bits of its code's step.
const LEN_EXTRA: usize = LIT_LONG + LIT_PAGES;
/// After the end of the block or an invalid code: a lane runs on without meaning.
const HALT: usize = LEN_EXTRA + 5;
/// Skips the 9 to 13 extra bits of a distance that did not fit in its own step.
const SKIP: usize = HALT + 1;
const STATES: usize = SKIP + 5;

/// Largest consumption of a distance step whose extra bits are included.
const MAX_DIST_STEP: u32 = 18;
/// The bound the refills rely on. A literal/length step consumes at most 10 bits, a distance step 18, a distance step that
/// continues elsewhere 10, a skip 13. Two distances are at least one literal/length step apart, so the worst runs of four are
/// distance, length, distance, length (18 + 10 + 18 + 10) and prefix, long distance, length, distance (10 + 18 + 10 + 18).
pub(super) const FOUR_STEPS: u32 = 56;

/// (base, extra bits) by length symbol less 257, for the rare tokens.
pub(super) const fn length(sym: usize) -> (u16, u8) {
    LENGTHS[if sym < 29 { sym } else { 28 }]
}
/// A distance symbol's value: `base` + its `extra` bits (`mask`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(super) struct Dist {
    pub base: u32,
    pub mask: u32,
    pub extra: u32,
}
/// By symbol; 256 entries so that any payload indexes it, those of no symbol at a distance that no output has.
pub(super) static DISTS: [Dist; 256] = {
    let mut t = [Dist {
        base: 1 << 31,
        mask: 0,
        extra: 0,
    }; 256];
    let (mut i, mut base) = (0, 1u32);
    while i < 30 {
        let extra = dist_extra(i as u32);
        t[i] = Dist {
            base,
            mask: (1 << extra) - 1,
            extra,
        };
        base += 1 << extra;
        i += 1;
    }
    t
};

/// What the lanes need to know of a block besides its tables.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Costs {
    /// Average compressed bits per symbol, a match with its distance being one, in 1/65,536 bit: the encoder derived the code
    /// lengths from the block's own frequencies, so 2^-length is close to the share of each symbol.
    pub bits: u32,
    /// Average steps per symbol, same unit.
    pub steps: u32,
}

/// The tables of a block, built.
#[derive(Clone, Copy)]
pub(super) struct Start<'a> {
    litlen: &'a [u64; TABLE],
    pub costs: Costs,
}

impl Start<'_> {
    /// The entry of the literal/length table at the low bits of `w`.
    #[inline(always)]
    pub fn litlen(&self, w: u64) -> u64 {
        self.litlen[w as usize & (TABLE - 1)]
    }

    /// Address of the literal/length table, as the entries give it.
    pub fn table(&self) -> u64 {
        self.litlen.as_ptr().addr() as u64
    }

    /// The entry that follows `entry`, at the low bits of `w`.
    ///
    /// # Safety
    /// `entry` comes from these tables.
    #[inline(always)]
    pub unsafe fn follow(&self, entry: u64, w: u64) -> u64 {
        // SAFETY: the tables are borrowed by `self`, so they are alive and not being rebuilt.
        unsafe { look(entry >> 16, w) }
    }
}

/// The memory of the tables, allocated by the first long block.
#[derive(Default)]
pub(super) struct Tables {
    /// `STATES` tables side by side, from `from` on so that they start with a cache line. Never reallocated: the entries hold addresses
    /// inside.
    t: Box<[u64]>,
    from: usize,
    /// The entries by symbol, without the bits of the code: these never change, since the tables stay where they are.
    entries: Entries,
}

#[derive(Clone, Copy, Default)]
struct Entries {
    /// In a cell that no code has written yet. A valid entry too: whatever a lane reads leads to a table.
    empty: u64,
    /// The literal 0.
    literal: u64,
    end: u64,
    bad: u64,
    /// By length symbol less 257: with its first length and its extra bits, for a step that reads them.
    length: [u64; 29],
    /// The same for a step that leaves them to the next one.
    length_alone: [u64; 29],
    /// By symbol, with its extra bits, then without for a step that leaves them.
    dist: [u64; 32],
    dist_alone: [u64; 32],
    bad_dist: u64,
}

/// The entry at `index` (its low 10 bits) of the table that starts at `table`.
///
/// # Safety
/// `table` is the address part of an entry, or `Start::table`, of `Tables` still alive and not being rebuilt.
#[inline(always)]
pub(super) unsafe fn look(table: u64, index: u64) -> u64 {
    // SAFETY: such an address starts `TABLE` entries inside the slice that `Tables::build` exposed after the last write.
    unsafe {
        std::ptr::with_exposed_provenance::<u64>(table as usize)
            .add(index as usize & (TABLE - 1))
            .read()
    }
}

impl Tables {
    #[cold]
    fn new() -> Self {
        let mut t = Tables {
            t: vec![0; STATES * TABLE + 8].into_boxed_slice(),
            from: 0,
            entries: Entries::default(),
        };
        // An offset is a wish that the function may refuse: then the tables only are less well placed.
        t.from = t.t.as_ptr().align_offset(64).min(8);
        // What the entries can hold. True of every user-space address of the systems we build for; checked once, not assumed.
        assert!((t.t.as_ptr_range().end as usize as u64) < 1 << 48, "table addresses over 48 bits");
        let rare = (MARK | RARE) as u64;
        // Every entry of every table names an existing table from now on, whatever a lane reads.
        let halt = t.entry(8, T_HALT, HALT) | rare;
        t.t.fill(halt);
        for i in 0..5 {
            let skip = t.entry(9 + i as u32, 0, LITLEN);
            t.table(SKIP + i).fill(skip);
        }
        for x in 1..=5 {
            let extra: [u64; 32] = std::array::from_fn(|v| t.entry(x as u32, v as u16, DIST));
            for (i, e) in t.table(LEN_EXTRA + x - 1).iter_mut().enumerate() {
                *e = extra[i & ((1 << x) - 1)];
            }
        }
        let bad_dist = t.entry(0, T_BAD, HALT) | RARE as u64;
        let dist = |extra: bool| {
            std::array::from_fn(|s| match dist_extra(s as u32) {
                _ if s >= 30 => bad_dist,
                x if extra || x < 9 => t.entry(x, s as u16, LITLEN),
                x => t.entry(0, T_FAR + s as u16, SKIP + x as usize - 9) | RARE as u64,
            })
        };
        t.entries = Entries {
            empty: halt,
            literal: t.entry(0, 0, LITLEN),
            end: t.entry(0, T_END, HALT) | rare,
            bad: t.entry(0, T_BAD, HALT) | rare,
            length: LENGTHS.map(|(base, x)| t.entry(x as u32, base - 3, DIST) | MARK as u64),
            length_alone: std::array::from_fn(|s| match LENGTHS[s] {
                // Never too long for a step: `length` serves.
                (_, 0) => halt,
                (_, x) => t.entry(0, T_LEN + s as u16, LEN_EXTRA + x as usize - 1) | rare,
            }),
            dist: dist(true),
            dist_alone: dist(false),
            bad_dist,
        };
        t
    }

    fn entry(&self, bits: u32, payload: u16, next: usize) -> u64 {
        // At most 48 bits, see `new`. Only a number here: `build` exposes the tables when they are ready to be read.
        (self.t[self.from + next * TABLE..].as_ptr().addr() as u64) << 16 | (payload as u64) << 8 | bits as u64
    }

    fn table(&mut self, state: usize) -> &mut [u64; TABLE] {
        &mut self.t[self.from..].as_chunks_mut::<TABLE>().0[state]
    }

    /// A table to fill, its first `n` cells empty, and the next one: its first cell takes what must not be written.
    #[inline(always)]
    fn clear(&mut self, state: usize, n: usize) -> &mut [u64; 2 * TABLE] {
        let empty = self.entries.empty;
        let t = &mut self.t[self.from + state * TABLE..].as_chunks_mut::<{ 2 * TABLE }>().0[0];
        t[..n].fill(empty);
        t
    }

    /// The tables of the code lengths read from a block's header: `lens` holds `literals` lengths, then those of the distances, then
    /// zeros.
    #[inline(always)]
    pub fn build<const WIDE: bool>(&mut self, lens: &[u8; 512], literals: usize) -> Result<Start<'_>, &'static str> {
        if self.t.is_empty() {
            *self = Self::new();
        }

        let canon = Canon::new::<WIDE>(lens, literals)?;
        let (bits, matches) = self.build_litlen::<WIDE>(&canon);
        let dist = self.build_dist::<WIDE>(&canon);
        let costs = Costs {
            bits: bits + ((dist as u64 * matches as u64) >> 16) as u32,
            steps: (1 << 16) + matches,
        };
        // All the tables, since the entries lead from one to the others.
        self.t.as_ptr().expose_provenance();
        Ok(Start {
            litlen: &self.t[self.from..].as_chunks().0[LITLEN],
            costs,
        })
    }

    /// Returns the average bits of a symbol without the distances, and the share of the matches, both in 1/65,536.
    #[inline(always)]
    fn build_litlen<const WIDE: bool>(&mut self, canon: &Canon) -> (u32, u32) {
        let e = self.entries;

        let t = self.clear(LITLEN, TABLE);
        let (lens, codes) = (&canon.lens, canon.codes.as_flattened());
        let mut places = [0u16; 288];
        for (place, (&code, &n)) in places.iter_mut().zip(codes.iter().zip(lens)) {
            *place = canon::place(code, n, TABLE);
        }
        // The codes too long for the table are written here as if they were not, and again after.
        for (s, (&at, &n)) in places[..256].iter().zip(lens).enumerate() {
            t[at as usize & (2 * TABLE - 1)] = e.literal + ((s as u64) << 8) + n as u64;
        }
        t[places[256] as usize & (2 * TABLE - 1)] = e.end + lens[256] as u64;
        if canon.max == 1 && canon.first[16] < 1 << 16 {
            // Only an end-of-block code: the other value of its bit means nothing.
            t[1] = e.bad;
        }
        // The symbols 286 and 287 exist in the fixed code only.
        let (mut share, mut matches) = (0, 0);
        for s in 0..29 {
            let n = lens[257 + s] as u32;
            if n == 0 {
                continue;
            }
            let x = LENGTHS[s].1 as u32;
            matches += 1 << (16 - n);
            share += x << (16 - n);
            let at = places[257 + s] as usize & (TABLE - 1);
            if n + x <= INDEX_BITS {
                for v in 0..1usize << x {
                    t[(at | v << n) & (TABLE - 1)] = e.length[s] + ((v as u64) << 8) + n as u64;
                }
            } else {
                t[at] = (if x == 0 { e.length[s] } else { e.length_alone[s] }) + n as u64;
            }
        }
        if canon.max > INDEX_BITS {
            self.long_codes(canon);
        }
        complete::<WIDE, _>(self.table(LITLEN), 0, INDEX_BITS, e.empty);
        (share + average(&canon.counts), matches)
    }

    /// The pages of the codes longer than the index, and what leads to them: a few cells, for few symbols have such codes.
    #[inline(always)]
    fn long_codes(&mut self, canon: &Canon) {
        let e = self.entries;
        let (max, codes) = (canon.max, canon.codes.as_flattened());
        // One page per value of the first k bits. The longer codes hold the end of the code space, so pages count from the last value.
        let k = max - INDEX_BITS;
        // Listed first, without a branch to predict.
        let (mut list, mut count) = ([0u16; 296], 0);
        for (i, lens) in canon.lens.as_chunks::<8>().0.iter().enumerate() {
            // The top bit of a byte is set where the length is over 10.
            let mut long = (u64::from_le_bytes(*lens) + 0x0101_0101_0101_0101 * (127 - INDEX_BITS as u64)) & 0x8080_8080_8080_8080;
            // Adding up bytes by a product: one instruction everywhere, which a count of bits is not.
            let n = ((long >> 7).wrapping_mul(0x0101_0101_0101_0101) >> 56) as usize;
            for slot in &mut list[count..count + 4] {
                *slot = (8 * i) as u16 + long.trailing_zeros() as u16 / 8;
                long &= long.wrapping_sub(1);
            }
            if n > 4 {
                for slot in &mut list[count + 4..count + 8] {
                    *slot = (8 * i) as u16 + long.trailing_zeros() as u16 / 8;
                    long &= long.wrapping_sub(1);
                }
            }
            count += n;
        }
        for &s in &list[..count] {
            let s = s as usize;
            let entry = match s {
                0..256 => e.literal + ((s as u64) << 8),
                256 => e.end,
                _ if LENGTHS[(s - 257) % 29].1 == 0 => e.length[(s - 257) % 29],
                _ => e.length_alone[(s - 257) % 29],
            };
            let page = ((1 << k) - 1 - (codes[s] as u32 >> (16 - k))) as usize;
            self.long_code(
                canon.lens[s] as u32,
                codes[s],
                max,
                [LITLEN, LIT_LONG + page.min(LIT_PAGES - 1)],
                entry,
                MARK | RARE,
            );
        }
    }

    /// The cells of a code of `n` bits, more than the index, in a table completed by pages for codes of `max` bits at most: the step that
    /// leads to its page, which reads max - 10 bits, then `entry` for the rest. The page's cells that no long code leads to are left as
    /// they are, with entries of older blocks: a lane comes to a page after the first bits of a long code only.
    #[inline(always)]
    fn long_code(&mut self, n: u32, code: u16, max: u32, [table, page]: [usize; 2], entry: u64, flags: u16) {
        let k = max - INDEX_BITS;
        let gap = self.entry(k, T_GAP, page) | flags as u64;
        let at = code.reverse_bits() as usize;
        // Every code with the same first 10 bits writes the same.
        self.table(table)[at & (TABLE - 1)] = gap;
        let page = self.table(page);
        for i in 0..1 << (max - n) {
            page[(at >> k | i << (n - k)) & (TABLE - 1)] = entry + (n - k) as u64;
        }
    }

    /// Returns the average bits of a distance in 1/65,536.
    #[inline(always)]
    fn build_dist<const WIDE: bool>(&mut self, canon: &Canon) -> u32 {
        let e = self.entries;
        // The longest code is short: the cells after 2^bits repeat the others.
        let bits = canon.dist_max.clamp(1, INDEX_BITS);
        let t = self.clear(DIST, 1 << bits);
        if canon.dist_max < 2 {
            // No code, or one of one bit: the other values are invalid.
            (t[0], t[1]) = (e.bad_dist, e.bad_dist);
        }
        // A step reads the extra bits too when it can: `rest` is what it reads of the code.
        let entry = |s: usize, rest: u32| {
            let whole = rest + dist_extra(s as u32) <= MAX_DIST_STEP;
            std::hint::select_unpredictable(whole, e.dist[s], e.dist_alone[s])
        };
        let mut share = 0;
        for (s, (&code, &n)) in canon.dist_codes.iter().zip(&canon.dist_lens).enumerate() {
            t[canon::place(code, n, TABLE) as usize & (2 * TABLE - 1)] = entry(s, n as u32) + n as u64;
            share += (dist_extra(s as u32) << 16 >> n) * (n > 0) as u32;
        }
        if canon.dist_max > INDEX_BITS {
            // At most 30 codes, hence 15 cells of 10 bits: all under the prefix of 5 ones or less that one page is for.
            for (s, (&code, &n)) in canon.dist_codes.iter().zip(&canon.dist_lens).enumerate() {
                if n as u32 > INDEX_BITS {
                    let entry = entry(s, n as u32 + INDEX_BITS - canon.dist_max);
                    self.long_code(n as u32, code, canon.dist_max, [DIST, DIST_LONG], entry, RARE);
                }
            }
        }
        let t = self.table(DIST);
        complete::<WIDE, _>(t, 0, bits, e.empty);
        for level in bits..INDEX_BITS {
            t.copy_within(..1 << level, 1 << level);
        }
        share + average(&canon.dist_counts)
    }
}

/// Average bits of a code by its own lengths, in 1/65,536.
fn average(counts: &[u32; 16]) -> u32 {
    (1..16).map(|n| (n * counts[n as usize]) << (16 - n)).sum()
}

//! The code string of a block, kept as the number that it is while its passes are coded, and turned into bytes at the end.
//!
//! What has left the interval of a coder is a number in binary, to which a later decision may only add one in its last place. So the bits
//! are put one after the other, and a carry goes up as far as it finds ones, which is rare. The bytes of the file, with a stuffed bit after
//! each FF, are made of the whole number at the end; and the fewest bytes that still give a pass come from comparing two numbers.

/// Where a pass ends in a string.
#[derive(Clone, Copy)]
pub struct PassEnd {
    /// Bits that have left the 16 of the interval, with the first one, which is always 0.
    shifts: u32,
    low: u16,
    range: u16,
}

/// A code string under way: the bits that have left the interval, its highest ones first.
pub struct CodeString {
    /// The first `whole` bytes, and always [`ROOM`] more to write on: a lane that has no block yet writes there, too.
    bytes: Vec<u8>,
    whole: usize,
    /// The bits that follow them, and how many: seven at most.
    pub(super) tail: u64,
    pub(super) tail_bits: u32,
    passes: Vec<PassEnd>,
    /// Memory for `finish`.
    needs: Vec<u32>,
}

const ROOM: usize = 32;

impl Default for CodeString {
    fn default() -> Self {
        CodeString {
            // (enough for the blocks of small pictures)
            bytes: vec![0; 256],
            whole: 0,
            tail: 0,
            tail_bits: 0,
            passes: Vec::new(),
            needs: Vec::new(),
        }
    }
}

impl CodeString {
    /// That of a block without a pass.
    pub fn clear(&mut self) {
        (self.whole, self.tail, self.tail_bits) = (0, 0, 0);
        self.passes.clear();
    }

    /// Appends what [`CodeString::restore`] needs to go on with the string later.
    pub fn save(&self, bytes: &mut Vec<u8>, passes: &mut Vec<PassEnd>) {
        bytes.extend_from_slice(&self.bytes[..self.whole]);
        bytes.push(self.tail as u8);
        passes.extend_from_slice(&self.passes);
    }

    /// The string of one pass or more from which `save` has made this.
    pub fn restore(&mut self, bytes: &[u8], passes: &[PassEnd]) {
        self.clear();
        self.passes.extend_from_slice(passes);
        let (tail, whole) = bytes.split_last().expect("`save` appends a byte at least");
        self.tail = u64::from(*tail);
        self.tail_bits = passes.last().map_or(0, |last| last.shifts % 8);
        self.bytes.resize(self.bytes.len().max(whole.len() + ROOM), 0);
        self.bytes[..whole.len()].copy_from_slice(whole);
        self.whole = whole.len();
    }

    /// Appends `count` bits, 56 at most. A one above them is a carry into those that were there.
    #[inline(always)]
    pub(super) fn add(&mut self, bits: u64, count: u32) {
        let (all, total) = ((self.tail << count) + bits, self.tail_bits + count);
        self.tail_bits = total % 8;
        self.tail = all & ((1 << self.tail_bits) - 1);
        self.push(all.wrapping_shl(64 - total), total as usize / 8);
        if all >> total != 0 {
            self.carry(total as usize / 8);
        }
    }

    /// Appends the `count` highest bytes of `word`, seven at most, to the whole ones.
    #[inline(always)]
    pub(super) fn push(&mut self, word: u64, count: usize) {
        let room = self.bytes[self.whole..].first_chunk_mut().expect("there is always room");
        *room = word.to_be_bytes();
        self.whole += count;
        if self.bytes.len() < self.whole + ROOM {
            self.grow();
        }
    }

    #[cold]
    fn grow(&mut self) {
        self.bytes.resize(2 * self.whole + 1024, 0);
    }

    /// Adds one in the last place of the bytes that come before the last `count` whole ones.
    #[inline(never)]
    pub(super) fn carry(&mut self, count: usize) {
        for byte in self.bytes[..self.whole - count].iter_mut().rev() {
            *byte = byte.wrapping_add(1);
            if *byte != 0 {
                break;
            }
        }
    }

    /// How many bits have left the interval.
    pub(super) fn shifts(&self) -> u32 {
        8 * self.whole as u32 + self.tail_bits
    }

    /// A pass is over: so many bits had left, and this interval was there.
    pub(super) fn end_pass(&mut self, shifts: u32, low: u16, range: u16) {
        self.passes.push(PassEnd { shifts, low, range });
    }

    /// Ends the string (C.2.9) and appends its bytes to `out`; and to `lengths`, for each pass, how many of them a decoder needs that stops
    /// after it.
    pub fn finish(&mut self, out: &mut Vec<u8>, lengths: &mut Vec<u32>) {
        let Some(&last) = self.passes.last() else { return };
        // of the last interval, the value that ends with the most ones: a decoder makes ones up when it is past the end of a string
        let to_the_end = u32::from(last.low) + u32::from(last.range) > 0xFFFF;
        self.add(if to_the_end { 0xFFFF } else { 0x7FFF }, 16);
        // these ones, as far as anything below looks
        self.bytes[self.whole] = (self.tail << (8 - self.tail_bits)) as u8 | (0xFF_u32 >> self.tail_bits) as u8;
        self.bytes[self.whole + 1..][..16].fill(0xFF);
        // the 64 bits that start with bit number `bit`
        let window = |bit: u32| -> u64 {
            let nine: &[u8; 9] = self.bytes[bit as usize / 8..].first_chunk().expect("ones follow the string");
            let [first @ .., last] = nine;
            u64::from_be_bytes(*first) << (bit % 8) | u64::from(*last) >> (8 - bit % 8)
        };
        // A pass needs the shortest beginning that, followed by ones, is still under the end of the interval that the pass has left. (The
        // string is above its start wherever it is cut: what follows only adds to it, and ones are the most that can follow.)
        self.needs.clear();
        for pass in &self.passes {
            // the string down to the last bit of the interval, 16 after those that had left it, and the largest value of the interval there
            let end = pass.shifts + 16;
            let string = if end >= 64 { window(end - 64) } else { window(0) >> (64 - end) };
            let into = u64::from((string as u16).wrapping_sub(pass.low));
            let largest = string.wrapping_add(u64::from(pass.range) - 1 - into);
            // The low bits that may be ones: all those under the highest one where the two differ. Those that are ones in the largest value
            // may be, too.
            let differ = (string ^ largest).checked_ilog2().unwrap_or(0);
            let free = differ.max(largest.trailing_ones());
            self.needs.push(end - free.min(end - 1));
        }
        self.write(window, out, lengths);
    }

    /// The bytes that a file holds (C.2.7): without the first bit, and with a 0 put in after each FF.
    fn write(&self, window: impl Fn(u32) -> u64, out: &mut Vec<u8>, lengths: &mut Vec<u32>) {
        let first = out.len();
        // seven bits a byte at least, and room for a word
        let bits = self.needs.last().map_or(0, |&need| need as usize);
        out.resize(first + bits / 7 + 16, 0);
        let to = &mut out[first..];
        let (mut bit, mut at, mut length) = (1, 0, 0);
        let mut after_full = false;
        // (a pass never needs less than the one before)
        for &need in &self.needs {
            while bit < need {
                let word = window(bit);
                if after_full {
                    to[at] = (word >> 57) as u8;
                    (bit, at, after_full) = (bit + 7, at + 1, false);
                    continue;
                }
                let next: &mut [u8; 8] = to[at..].first_chunk_mut().expect("there is room for a word");
                *next = word.to_be_bytes();
                let highs = 0x8080_8080_8080_8080;
                // the highest bit of each byte that is FF
                let full = ((word & !highs) + (highs >> 7)) & word & highs;
                if full == 0 {
                    (bit, at) = (bit + 64, at + 8);
                    continue;
                }
                // up to the first of them
                let bytes = full.leading_zeros() / 8 + 1;
                (bit, at, after_full) = (bit + 8 * bytes, at + bytes as usize, true);
            }
            // Without the bytes that are only there because words have eight; nor an FF at the end, which would look like a marker with
            // what follows in a file, and says nothing. (A need ends with a 0, but when there are more ones before its end than a window
            // shows.)
            length = at - (bit - need) as usize / 8;
            length -= usize::from(length > 0 && to[length - 1] == 0xFF);
            lengths.push(length as u32);
        }
        out.truncate(first + length);
    }
}

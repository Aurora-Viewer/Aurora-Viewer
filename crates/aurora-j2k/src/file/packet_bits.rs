//! The bits of a packet header, taken by the dozen: most headers have three bytes, and nearly always the same few branches.

/// The most zeros that [`PacketBits::zeros`] looks for.
pub const MOST_ZEROS: u32 = 48;

/// Bits of a packet header, from the left of `buffer` on. Past the end of the data they are zeros, and [`PacketBits::are_over`] says that
/// some of these were used.
///
/// (No function that stays apart from its caller takes a reference to them: the loops then keep them in registers.)
#[derive(Clone, Copy)]
pub struct PacketBits<'a> {
    data: &'a [u8],
    /// The next byte to load, and the first one of the header: the byte before that one does not count for the stuffing.
    next: usize,
    start: usize,
    buffer: u64,
    /// Bits of `buffer` that come from the data; below 0 once more were used than there were.
    count: i32,
}

/// One in each byte.
const ONES: u64 = u64::MAX / 255;

/// Not zero when one of the eight bytes is FF.
#[inline(always)]
fn has_ff(bytes: u64) -> bool {
    (!bytes).wrapping_sub(ONES) & bytes & (ONES << 7) != 0
}

/// Whether byte `next` follows an FF of the header that starts at `start`: its top bit is then only there to tell the header from a marker.
#[inline(always)]
fn is_after_ff(data: &[u8], start: usize, next: usize) -> bool {
    next > start && data[next - 1] == 0xFF
}

/// What a packet brings to a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrival {
    pub passes: u32,
    /// Bits that the lengths of the block have from now on, on top of those that they had.
    pub more_bits: u32,
    pub length: u32,
}

impl<'a> PacketBits<'a> {
    #[inline(always)]
    pub fn new(data: &'a [u8], start: usize) -> Self {
        let mut bits = PacketBits {
            data,
            next: start,
            start,
            buffer: 0,
            count: 0,
        };
        bits.load();
        bits
    }

    /// At least `count` bits in the buffer, 49 at most, or all that is left.
    #[inline(always)]
    pub fn need(&mut self, count: u32) {
        if self.count < count as i32 {
            self.load();
        }
    }

    /// At least 49 bits in the buffer, or all that is left. There were not that many yet.
    #[inline(always)]
    fn load(&mut self) {
        // eight bytes at once when none of them is FF, nor the one before them
        if let Some(bytes) = self.data.get(self.next..).and_then(|rest| rest.first_chunk()) {
            let bytes = u64::from_be_bytes(*bytes);
            if !has_ff(bytes) && !is_after_ff(self.data, self.start, self.next) {
                // as many whole bytes as there is room for (the bits past them are right as well, and come again with the next load)
                self.buffer |= bytes >> self.count;
                self.next += (63 - self.count) as usize / 8;
                self.count |= 56;
                return;
            }
        }
        (self.next, self.buffer, self.count) = load_one_by_one(self.data, self.start, self.next, self.buffer, self.count);
    }

    #[inline(always)]
    pub fn are_over(&self) -> bool {
        self.count < 0
    }

    /// 63 at most.
    #[inline(always)]
    fn skip(&mut self, count: u32) {
        self.buffer <<= count;
        self.count -= count as i32;
    }

    /// The next `count` bits, 0 to 31.
    #[inline(always)]
    pub fn take(&mut self, count: u32) -> u32 {
        self.need(count);
        let bits = (self.buffer >> 32 >> (32 - count)) as u32;
        self.skip(count);
        bits
    }

    /// The next bit, when the buffer has one or none is left.
    #[inline(always)]
    pub fn bit(&mut self) -> bool {
        let is_set = self.buffer >> 63 == 1;
        self.skip(1);
        is_set
    }

    /// The zeros before the next one, `most` of them at most ([`MOST_ZEROS`]), and whether that one was reached: it is then taken too.
    #[inline(always)]
    pub fn zeros(&mut self, most: u32) -> (u32, bool) {
        self.need(most);
        self.zeros_here(most)
    }

    /// The same, when the buffer has as many bits as that or none is left.
    #[inline(always)]
    pub fn zeros_here(&mut self, most: u32) -> (u32, bool) {
        let zeros = self.buffer.leading_zeros();
        if zeros < most {
            self.skip(zeros + 1);
            return (zeros, true);
        }
        self.skip(most);
        (most, false)
    }

    /// The ones before the next zero, that is taken too. Above 48 there may be more of them than it says.
    fn ones(&mut self) -> u32 {
        // past the bits of the buffer there are zeros: ones up to them may go on
        if (!self.buffer).leading_zeros() as i32 >= self.count {
            self.load();
        }
        let ones = (!self.buffer).leading_zeros().min(62);
        self.skip(ones + 1);
        ones
    }

    /// A number of coding passes, 1 to 164. Its bits, 16 at most, are in the buffer, or none is left.
    pub fn passes(&mut self) -> u32 {
        let code = PassesCode::of(self.buffer);
        if code.bits == PassesCode::LONG {
            let passes = 37 + (self.buffer >> 48 & 127) as u32;
            self.skip(16);
            return passes;
        }
        self.skip(code.bits.into());
        code.passes.into()
    }

    /// What comes for a block whose lengths had so many bits, once a bit has said that something does. `None`: a length of 32 bits or more,
    /// that nothing right has.
    #[inline(always)]
    pub fn arrival(&mut self, length_bits: u32) -> Option<Arrival> {
        // all of it from the buffer: that is one time in a thousand not enough
        let code = PassesCode::of(self.buffer);
        let rest = self.buffer << code.bits;
        let more_bits = (!rest).leading_zeros();
        let width = length_bits + more_bits + u32::from(code.log);
        let used = u32::from(code.bits) + more_bits + 1 + width;
        if used as i32 > self.count || width > 31 {
            let arrival;
            (*self, arrival) = long_arrival(*self, length_bits);
            return arrival;
        }
        self.skip(used);
        Some(Arrival {
            passes: code.passes.into(),
            more_bits,
            length: (rest << more_bits << 1 >> 32 >> (32 - width)) as u32,
        })
    }

    /// Where the packet goes on: after the last byte that gave a bit, and after the stuffed one if that is an FF.
    #[inline(always)]
    pub fn end(&self) -> usize {
        let PacketBits {
            data, start, next, count, ..
        } = *self;
        // (the bytes that no bit was taken of are among the last seven, and the one before them may be the first of the header)
        if let Some(bytes) = data[..next].last_chunk()
            && !has_ff(u64::from_be_bytes(*bytes))
        {
            return next - count as usize / 8;
        }
        end_one_by_one(data, start, next, count)
    }
}

#[inline(never)]
fn load_one_by_one(data: &[u8], start: usize, mut next: usize, mut buffer: u64, mut count: i32) -> (usize, u64, i32) {
    while (0..=48).contains(&count) {
        let Some(&byte) = data.get(next) else { break };
        let wide = 8 - i32::from(is_after_ff(data, start, next));
        buffer |= (u64::from(byte) & ((1 << wide) - 1)) << (64 - wide) >> count;
        count += wide;
        next += 1;
    }
    (next, buffer, count)
}

#[inline(never)]
fn end_one_by_one(data: &[u8], start: usize, mut end: usize, mut unused: i32) -> usize {
    while unused >= 7 {
        let wide = 8 - i32::from(is_after_ff(data, start, end - 1));
        if unused < wide {
            break;
        }
        unused -= wide;
        end -= 1;
    }
    end + usize::from(data[end - 1] == 0xFF)
}

/// [`PacketBits::arrival`], a number after the other.
#[inline(never)]
fn long_arrival(mut bits: PacketBits, length_bits: u32) -> (PacketBits, Option<Arrival>) {
    let passes = bits.passes();
    let more_bits = bits.ones();
    let width = length_bits + more_bits + passes.ilog2();
    if width > 31 {
        return (bits, None);
    }
    let length = bits.take(width);
    let arrival = Arrival { passes, more_bits, length };
    (bits, Some(arrival))
}

/// The codes of the numbers of passes, table B.4 of the standard: 0, 10, 11aa, 1111bbbbb, and 111111111 before a number of 7 bits.
#[derive(Clone, Copy)]
struct PassesCode {
    passes: u8,
    bits: u8,
    /// The logarithm of `passes`, rounded down.
    log: u8,
}

impl PassesCode {
    /// The bits that the longest code is said to have: more than what a buffer holds.
    const LONG: u8 = 63;

    /// By the next nine bits.
    const ALL: [PassesCode; 512] = {
        let mut codes = [PassesCode {
            passes: 1,
            bits: 1,
            log: 0,
        }; 512];
        let mut top = 256;
        while top < 512 {
            let (passes, bits) = match top >> 5 {
                8..=11 => (2, 2),
                12..=14 => ((top >> 5) - 9, 4),
                _ if top < 511 => (6 + (top & 31), 9),
                _ => (37, PassesCode::LONG),
            };
            codes[top] = PassesCode {
                passes: passes as u8,
                bits,
                log: passes.ilog2() as u8,
            };
            top += 1;
        }
        codes
    };

    /// The code that these bits start with.
    #[inline(always)]
    fn of(buffer: u64) -> PassesCode {
        Self::ALL[(buffer >> 55) as usize]
    }
}

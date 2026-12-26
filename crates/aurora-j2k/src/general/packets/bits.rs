//! The bits of a packet header.

/// They are taken from the high end of a byte on. After a byte of 0xFF the next one has seven: its high bit is there so that nothing looks
/// like a marker.
pub struct HeaderBits<'a> {
    bytes: &'a [u8],
    /// Next byte to load, and first byte of the header: what comes before it does not count for the bit after 0xFF.
    at: usize,
    start: usize,
    /// The next bits, from the highest one down, and how many of them come from `bytes`: below 0 once more were taken than there were.
    /// These are zeros.
    buffer: u64,
    available: i32,
}

impl<'a> HeaderBits<'a> {
    pub fn new(bytes: &'a [u8], start: usize) -> Self {
        let mut bits = HeaderBits {
            bytes,
            at: start,
            start,
            buffer: 0,
            available: 0,
        };
        bits.load();
        bits
    }

    /// Fills the buffer up to 49 bits at least, or with all that is left.
    fn load(&mut self) {
        while (0..=48).contains(&self.available) {
            let Some(&byte) = self.bytes.get(self.at) else { return };
            let width = 8 - i32::from(self.at > self.start && self.bytes[self.at - 1] == 0xFF);
            let bits = u64::from(byte) & ((1 << width) - 1);
            self.buffer |= bits << (64 - width) >> self.available;
            self.available += width;
            self.at += 1;
        }
    }

    /// Whether more bits were taken than there were.
    pub fn are_over(&self) -> bool {
        self.available < 0
    }

    /// Below 64.
    #[inline(always)]
    fn skip(&mut self, count: u32) {
        self.buffer <<= count;
        self.available -= count as i32;
    }

    /// A number of `count` bits, 31 at most.
    #[inline(always)]
    pub fn take(&mut self, count: u32) -> u32 {
        if self.available < count as i32 {
            self.load();
        }
        // in two steps, for none is asked as well
        let value = (self.buffer >> 32 >> (32 - count)) as u32;
        self.skip(count);
        value
    }

    #[inline(always)]
    pub fn bit(&mut self) -> bool {
        self.take(1) == 1
    }

    /// The zeros before the next one, `most` (1 to 48) at most, and whether that one was reached: then it is taken too.
    #[inline(always)]
    pub fn zeros(&mut self, most: u32) -> (u32, bool) {
        if self.available < most as i32 {
            self.load();
        }
        let zeros = self.buffer.leading_zeros();
        let found = zeros < most;
        self.skip(zeros.min(most) + u32::from(found));
        (zeros.min(most), found)
    }

    /// The ones before the next zero, which is taken too.
    pub fn ones(&mut self) -> u32 {
        let mut count = 0;
        while self.bit() {
            count += 1;
        }
        count
    }

    /// Bytes that were loaded until now.
    pub fn loaded(&self) -> usize {
        self.at - self.start
    }

    /// A number of any count of bits; `None` when it does not fit in 31.
    #[inline(always)]
    pub fn long(&mut self, mut count: u32) -> Option<u32> {
        while count > 31 {
            let some = (count - 31).min(31);
            if self.take(some) != 0 {
                return None;
            }
            count -= some;
        }
        Some(self.take(count))
    }

    /// The number of coding passes that a packet adds to a block, 1 to 164, in the code of the standard: 0, 10, 11xx, 1111xxxxx,
    /// 111111111xxxxxxx.
    pub fn passes(&mut self) -> u32 {
        if !self.bit() {
            return 1;
        }
        if !self.bit() {
            return 2;
        }
        match self.take(2) {
            3 => match self.take(5) {
                31 => 37 + self.take(7),
                more => 6 + more,
            },
            more => 3 + more,
        }
    }

    /// What is left of the last byte that gave a bit: how many bits, and whether they are all zeros, as every encoder has them.
    pub fn padding(&self) -> (u32, bool) {
        let (mut at, mut unused) = (self.at, self.available);
        loop {
            let width = 8 - i32::from(at >= self.start + 2 && self.bytes[at - 2] == 0xFF);
            if unused < width {
                break;
            }
            unused -= width;
            at -= 1;
        }
        (unused as u32, unused == 0 || self.buffer >> (64 - unused) == 0)
    }

    /// Where the header ends: after the last byte that gave a bit, and after the one that follows 0xFF, always there.
    pub fn end(&self) -> usize {
        let (mut at, mut unused) = (self.at, self.available);
        while unused >= 7 {
            let width = 8 - i32::from(at >= self.start + 2 && self.bytes[at - 2] == 0xFF);
            if unused < width {
                break;
            }
            unused -= width;
            at -= 1;
        }
        at + usize::from(self.bytes[at - 1] == 0xFF)
    }
}

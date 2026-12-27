//! Plain loops, for any processor. On x86-64 and on ARM only the tests have them, to
//! hold the others against.

use super::Wide;

#[derive(Clone, Copy)]
#[repr(align(32))]
pub(crate) struct Portable([u32; 8]);

/// An operation on each i16 of two registers.
macro_rules! by_i16 {
    ($x:expr, $y:expr, $operation:expr) => {{
        let (x, y) = ($x.0, $y.0);
        Portable(std::array::from_fn(|lane| {
            let half = |shift: u32| u32::from($operation((x[lane] >> shift) as i16, (y[lane] >> shift) as i16) as u16) << shift;
            half(0) | half(16)
        }))
    }};
}
/// The same on each i32.
macro_rules! by_i32 {
    ($x:expr, $y:expr, $operation:expr) => {{
        let (x, y) = ($x.0, $y.0);
        Portable(std::array::from_fn(|lane| $operation(x[lane] as i32, y[lane] as i32) as u32))
    }};
}
/// The same on each f32.
macro_rules! by_f32 {
    ($x:expr, $y:expr, $operation:expr) => {{
        let (x, y) = ($x.0, $y.0);
        Portable(std::array::from_fn(|lane| {
            f32::to_bits($operation(f32::from_bits(x[lane]), f32::from_bits(y[lane])))
        }))
    }};
}

impl Portable {
    #[inline(always)]
    fn bytes(self) -> [u8; 32] {
        std::array::from_fn(|i| (self.0[i / 4] >> (8 * (i % 4))) as u8)
    }

    #[inline(always)]
    fn from_bytes(bytes: [u8; 32]) -> Self {
        Portable(std::array::from_fn(|lane| {
            u32::from_le_bytes([bytes[4 * lane], bytes[4 * lane + 1], bytes[4 * lane + 2], bytes[4 * lane + 3]])
        }))
    }

    #[inline(always)]
    fn i16_at(self, i: usize) -> i16 {
        (self.0[i / 2] >> (16 * (i % 2))) as i16
    }

    /// Groups of `N` i32 from each half of two registers, one of each in turn, from the i32 `from` of the half on.
    #[inline(always)]
    fn zip<const N: usize>(self, other: Self, from: usize) -> Self {
        Portable(std::array::from_fn(|lane| {
            let (half, lane) = (lane / 4 * 4, lane % 4);
            let source = if (lane / N).is_multiple_of(2) { &self.0 } else { &other.0 };
            source[half + from + lane / (2 * N) * N + lane % N]
        }))
    }
}

impl Wide for Portable {
    #[inline(always)]
    unsafe fn load(from: *const u8) -> Self {
        // SAFETY: 32 readable bytes, by contract.
        Portable::from_bytes(unsafe { from.cast::<[u8; 32]>().read_unaligned() })
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut u8) {
        // SAFETY: room for 32 bytes, by contract.
        unsafe { to.cast::<[u8; 32]>().write_unaligned(self.bytes()) }
    }
    #[inline(always)]
    unsafe fn load_halves(first: *const u8, second: *const u8) -> Self {
        // SAFETY: 16 readable bytes at each, by contract.
        let (first, second) = unsafe {
            (
                first.cast::<[u8; 16]>().read_unaligned(),
                second.cast::<[u8; 16]>().read_unaligned(),
            )
        };
        Portable::from_bytes(std::array::from_fn(|i| if i < 16 { first[i] } else { second[i - 16] }))
    }
    #[inline(always)]
    unsafe fn store_halves(self, first: *mut u8, second: *mut u8) {
        let bytes = self.bytes();
        // SAFETY: room for 16 bytes at each, by contract.
        unsafe {
            first.cast::<[u8; 16]>().write_unaligned(std::array::from_fn(|i| bytes[i]));
            second.cast::<[u8; 16]>().write_unaligned(std::array::from_fn(|i| bytes[16 + i]));
        }
    }

    #[inline(always)]
    unsafe fn all16(x: i16) -> Self {
        Portable([u32::from(x as u16) * 0x1_0001; 8])
    }
    #[inline(always)]
    unsafe fn all32(x: i32) -> Self {
        Portable([x as u32; 8])
    }
    #[inline(always)]
    unsafe fn allf(x: f32) -> Self {
        Portable([x.to_bits(); 8])
    }
    #[inline(always)]
    unsafe fn in_both_halves(bytes: &[u8; 16]) -> Self {
        Portable::from_bytes(std::array::from_fn(|i| bytes[i % 16]))
    }

    #[inline(always)]
    unsafe fn add16(self, other: Self) -> Self {
        by_i16!(self, other, i16::wrapping_add)
    }
    #[inline(always)]
    unsafe fn sub16(self, other: Self) -> Self {
        by_i16!(self, other, i16::wrapping_sub)
    }
    #[inline(always)]
    unsafe fn add16_saturating(self, other: Self) -> Self {
        by_i16!(self, other, i16::saturating_add)
    }
    #[inline(always)]
    unsafe fn sub_u16_saturating(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| (a as u16).saturating_sub(b as u16) as i16)
    }
    #[inline(always)]
    unsafe fn mul16(self, other: Self) -> Self {
        by_i16!(self, other, i16::wrapping_mul)
    }
    #[inline(always)]
    unsafe fn mul_q15(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| ((i32::from(a) * i32::from(b) + 0x4000) >> 15) as i16)
    }
    #[inline(always)]
    unsafe fn min16(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| a.min(b))
    }
    #[inline(always)]
    unsafe fn max16(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| a.max(b))
    }
    #[inline(always)]
    unsafe fn gt16(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| -i16::from(a > b))
    }
    #[inline(always)]
    unsafe fn eq16(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| -i16::from(a == b))
    }
    #[inline(always)]
    unsafe fn abs16(self) -> Self {
        by_i16!(self, self, |a: i16, _| a.wrapping_abs())
    }
    #[inline(always)]
    unsafe fn dot16(self, other: Self) -> Self {
        let product = |i: usize| i32::from(self.i16_at(i)) * i32::from(other.i16_at(i));
        Portable(std::array::from_fn(|lane| {
            product(2 * lane).wrapping_add(product(2 * lane + 1)) as u32
        }))
    }

    #[inline(always)]
    unsafe fn dot8(self, other: Self) -> Self {
        by_i16!(self, other, |a: i16, b: i16| {
            let ([a, c], [b, d]) = (a.to_le_bytes(), b.to_le_bytes());
            (i16::from(a) * i16::from(b as i8)).saturating_add(i16::from(c) * i16::from(d as i8))
        })
    }

    #[inline(always)]
    unsafe fn add32(self, other: Self) -> Self {
        by_i32!(self, other, i32::wrapping_add)
    }
    #[inline(always)]
    unsafe fn sub32(self, other: Self) -> Self {
        by_i32!(self, other, i32::wrapping_sub)
    }
    #[inline(always)]
    unsafe fn eq32(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| -i32::from(a == b))
    }
    #[inline(always)]
    unsafe fn gt32(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| -i32::from(a > b))
    }

    #[inline(always)]
    unsafe fn and(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| a & b)
    }
    #[inline(always)]
    unsafe fn or(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| a | b)
    }
    #[inline(always)]
    unsafe fn xor(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| a ^ b)
    }
    #[inline(always)]
    unsafe fn and_not(self, other: Self) -> Self {
        by_i32!(self, other, |a: i32, b: i32| a & !b)
    }

    #[inline(always)]
    unsafe fn shl16<const N: i32>(self) -> Self {
        by_i16!(self, self, |a: i16, _| a << N)
    }
    #[inline(always)]
    unsafe fn shr16<const N: i32>(self) -> Self {
        by_i16!(self, self, |a: i16, _| (a as u16 >> N) as i16)
    }
    #[inline(always)]
    unsafe fn shr16_signed<const N: i32>(self) -> Self {
        by_i16!(self, self, |a: i16, _| a >> N)
    }
    #[inline(always)]
    unsafe fn shl32<const N: i32>(self) -> Self {
        by_i32!(self, self, |a: i32, _| a << N)
    }
    #[inline(always)]
    unsafe fn shr32<const N: i32>(self) -> Self {
        by_i32!(self, self, |a: i32, _| (a as u32 >> N) as i32)
    }
    #[inline(always)]
    unsafe fn shr32_signed<const N: i32>(self) -> Self {
        by_i32!(self, self, |a: i32, _| a >> N)
    }

    #[inline(always)]
    unsafe fn pick(self, places: Self) -> Self {
        let (bytes, places) = (self.bytes(), places.bytes());
        Portable::from_bytes(std::array::from_fn(|i| {
            if places[i] > 127 {
                0
            } else {
                bytes[i / 16 * 16 + usize::from(places[i] & 15)]
            }
        }))
    }
    #[inline(always)]
    unsafe fn pack_i16(self, other: Self) -> Self {
        let one = |i: usize| {
            let from = if i % 8 < 4 { self } else { other };
            u32::from((from.0[i / 8 * 4 + i % 4] as i32).clamp(-32768, 32767) as u16)
        };
        Portable(std::array::from_fn(|lane| one(2 * lane) | one(2 * lane + 1) << 16))
    }
    #[inline(always)]
    unsafe fn pack_u8(self, other: Self) -> Self {
        Portable::from_bytes(std::array::from_fn(|i| {
            let from = if i % 16 < 8 { self } else { other };
            from.i16_at(i / 16 * 8 + i % 8).clamp(0, 255) as u8
        }))
    }
    #[inline(always)]
    unsafe fn min_u8(self, other: Self) -> Self {
        let (a, b) = (self.bytes(), other.bytes());
        Portable::from_bytes(std::array::from_fn(|i| a[i].min(b[i])))
    }
    #[inline(always)]
    unsafe fn zip_low32(self, other: Self) -> Self {
        self.zip::<1>(other, 0)
    }
    #[inline(always)]
    unsafe fn zip_high32(self, other: Self) -> Self {
        self.zip::<1>(other, 2)
    }
    #[inline(always)]
    unsafe fn zip_low64(self, other: Self) -> Self {
        self.zip::<2>(other, 0)
    }
    #[inline(always)]
    unsafe fn zip_high64(self, other: Self) -> Self {
        self.zip::<2>(other, 2)
    }
    #[inline(always)]
    unsafe fn top_bits(self) -> u32 {
        (0..8).fold(0, |bits, lane| bits | self.0[lane] >> 31 << lane)
    }

    #[inline(always)]
    unsafe fn addf(self, other: Self) -> Self {
        by_f32!(self, other, |a: f32, b: f32| a + b)
    }
    #[inline(always)]
    unsafe fn subf(self, other: Self) -> Self {
        by_f32!(self, other, |a: f32, b: f32| a - b)
    }
    #[inline(always)]
    unsafe fn mulf(self, other: Self) -> Self {
        by_f32!(self, other, |a: f32, b: f32| a * b)
    }
    #[inline(always)]
    unsafe fn divf(self, other: Self) -> Self {
        by_f32!(self, other, |a: f32, b: f32| a / b)
    }
    #[inline(always)]
    unsafe fn sqrtf(self) -> Self {
        by_f32!(self, self, |a: f32, _| a.sqrt())
    }
    #[inline(always)]
    unsafe fn minf(self, other: Self) -> Self {
        // (not `f32::min`, which never gives back what is not a number)
        by_f32!(self, other, |a: f32, b: f32| if a < b { a } else { b })
    }
    #[inline(always)]
    unsafe fn maxf(self, other: Self) -> Self {
        by_f32!(self, other, |a: f32, b: f32| if a > b { a } else { b })
    }
    #[inline(always)]
    unsafe fn ltf(self, other: Self) -> Self {
        Portable(std::array::from_fn(|lane| {
            let less = f32::from_bits(self.0[lane]) < f32::from_bits(other.0[lane]);
            u32::from(less).wrapping_neg()
        }))
    }
    #[inline(always)]
    unsafe fn to_float(self) -> Self {
        Portable(self.0.map(|x| (x as i32 as f32).to_bits()))
    }
    #[inline(always)]
    unsafe fn rounded(self) -> Self {
        Portable(self.0.map(|x| {
            let x = f32::from_bits(x);
            // (false for what is not a number too)
            if (-2_147_483_648. ..2_147_483_648.).contains(&x) {
                x.round_ties_even() as i32 as u32
            } else {
                1 << 31
            }
        }))
    }
}

//! Every operation of every type, against the plain loops.

use super::*;

/// The i32 of a register; all that is not a number is the same when `FLOAT`.
fn lanes<W: Wide, const FLOAT: bool>(wide: W) -> [u32; 8] {
    let mut lanes = [0u32; 8];
    // SAFETY: 32 bytes of room.
    unsafe { wide.store(lanes.as_mut_ptr().cast()) };
    lanes.map(|lane| {
        if FLOAT && f32::from_bits(lane).is_nan() {
            f32::NAN.to_bits()
        } else {
            lane
        }
    })
}

/// Numbers of all kinds: any bits, the ends of each type, small ones, halves (that round to the even one), what is no number.
struct Numbers(u64);
impl Numbers {
    fn lane(&mut self) -> u32 {
        const ENDS: [u32; 16] = [
            0,
            1,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
            0x8000_7fff,
            0x7fff_8000,
            0x8000_8000,
            0x0000_ffff,
            0x0001_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0000,
            0x4f00_0000,
        ];
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let random = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        match (random >> 32) % 8 {
            0 => ENDS[(random >> 40) as usize % 16],
            1 => (random as u32 & 0x00ff_00ff) + 1,
            2 => ((random as i32 % 4000) as f32 / 2.).to_bits(),
            3 => ((random as i32 >> 8) as f32 / 64.).to_bits(),
            _ => random as u32,
        }
    }
}

/// The same without -32768, among its i16.
fn no_least(lane: u32) -> u32 {
    let half = |half: u32| if half == 0x8000 { 0x8001 } else { half };
    half(lane & 0xffff) | half(lane >> 16) << 16
}

/// # Safety
///
/// The instructions of `W`.
unsafe fn compare<W: Wide>() {
    let name = std::any::type_name::<W>();
    let mut numbers = Numbers(0x9E37_79B9_7F4A_7C15);
    for _ in 0..4000 {
        let inputs: [[u32; 8]; 3] = std::array::from_fn(|_| std::array::from_fn(|_| numbers.lane()));
        // SAFETY: by contract; there are 32 bytes behind each pointer.
        unsafe {
            let [a, b, c] = inputs.map(|input| W::load(input.as_ptr().cast()));
            let [x, y, z] = inputs.map(|input| Portable::load(input.as_ptr().cast()));
            macro_rules! same {
                ($float:literal, $what:expr, $wide:expr, $plain:expr) => {
                    assert_eq!(
                        lanes::<W, $float>($wide),
                        lanes::<Portable, $float>($plain),
                        "{name}, {}: {inputs:x?}",
                        $what
                    )
                };
            }
            macro_rules! of_two {
                ($float:literal: $($operation:ident)*) => {
                    $(same!($float, stringify!($operation), a.$operation(b), x.$operation(y));)*
                };
            }
            of_two!(false: add16 sub16 add16_saturating sub_u16_saturating mul16 min16 max16 gt16 eq16 dot16 dot8);
            of_two!(false: add32 sub32 eq32 gt32 and or xor and_not pack_i16 pack_u8 min_u8);
            of_two!(false: zip_low32 zip_high32 zip_low64 zip_high64 ltf);
            of_two!(true: addf subf mulf divf minf maxf);
            macro_rules! of_one {
                ($float:literal: $($operation:ident)*) => {
                    $(same!($float, stringify!($operation), a.$operation(), x.$operation());)*
                };
            }
            of_one!(false: abs16 to_float rounded);
            of_one!(true: sqrtf);
            macro_rules! shifts {
                ($($by:literal)*) => {
                    $(
                        same!(false, "shl16", a.shl16::<$by>(), x.shl16::<$by>());
                        same!(false, "shr16", a.shr16::<$by>(), x.shr16::<$by>());
                        same!(false, "shr16_signed", a.shr16_signed::<$by>(), x.shr16_signed::<$by>());
                        same!(false, "shl32", a.shl32::<$by>(), x.shl32::<$by>());
                        same!(false, "shr32", a.shr32::<$by>(), x.shr32::<$by>());
                        same!(false, "shr32_signed", a.shr32_signed::<$by>(), x.shr32_signed::<$by>());
                    )*
                };
            }
            shifts!(1 2 3 5 6 7 8 9 11 14 15);
            same!(false, "shl32", a.shl32::<28>(), x.shl32::<28>());
            same!(false, "shr32_signed", a.shr32_signed::<31>(), x.shr32_signed::<31>());
            same!(false, "when", a.when(b, c), x.when(y, z));
            assert_eq!(a.top_bits(), x.top_bits(), "{name}, top_bits");
            // (what these two never get)
            let (fraction, places) = (inputs[1].map(no_least), inputs[1].map(|lane| lane & 0x8f8f_8f8f));
            let (fraction, places) = (fraction.as_ptr().cast(), places.as_ptr().cast());
            same!(false, "mul_q15", a.mul_q15(W::load(fraction)), x.mul_q15(Portable::load(fraction)));
            same!(false, "pick", a.pick(W::load(places)), x.pick(Portable::load(places)));
            for places in [&LOW_TWICE, &HIGH_TWICE, &INTERLEAVE16, &BY_CHANNEL] {
                let (wide, plain) = (W::in_both_halves(places), Portable::in_both_halves(places));
                same!(false, "pick", a.pick(wide), x.pick(plain));
            }

            let (first, second) = (inputs[0].as_ptr().cast::<u8>(), inputs[1].as_ptr().cast::<u8>().add(3));
            same!(
                false,
                "load_halves",
                W::load_halves(first, second),
                Portable::load_halves(first, second)
            );
            let (mut halves, mut plain_halves) = ([[0u8; 16]; 2], [[0u8; 16]; 2]);
            let [first, second] = &mut halves;
            a.store_halves(first.as_mut_ptr(), second.as_mut_ptr());
            let [first, second] = &mut plain_halves;
            x.store_halves(first.as_mut_ptr(), second.as_mut_ptr());
            assert_eq!(halves, plain_halves, "{name}, store_halves");
            same!(
                false,
                "in_both_halves",
                W::in_both_halves(&halves[1]),
                Portable::in_both_halves(&halves[1])
            );
            let [number, other, ..] = inputs[2];
            let (number, other) = (number as i32, other as i32);
            same!(false, "all16", W::all16(number as i16), Portable::all16(number as i16));
            same!(false, "all32", W::all32(number), Portable::all32(number));
            same!(
                true,
                "allf",
                W::allf(f32::from_bits(number as u32)),
                Portable::allf(f32::from_bits(number as u32))
            );
            same!(
                false,
                "pairs16",
                W::pairs16(number as i16, other as i16),
                Portable::pairs16(number as i16, other as i16)
            );
        }
    }
}

#[test]
fn every_operation_gives_the_same_bits_on_every_processor() {
    // SAFETY: looked at just before; the instructions of ARM are either there, or plain Rust.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            if is_x86_feature_detected!("sse4.1") {
                compare::<Sse41>();
            }
            if is_x86_feature_detected!("avx2") {
                compare::<Avx2>();
            }
            compare::<Sse2>();
        }
        compare::<Neon>();
    }
}

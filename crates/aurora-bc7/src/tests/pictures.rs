//! Made-up pictures that take blocks through every step of the encoder.

use std::sync::LazyLock;

use super::reference::{Texel, read};
use crate::Chain;

/// Numbers that look random, the same at each run.
pub(crate) struct Dice(pub(crate) u64);
impl Dice {
    pub(crate) fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// From 0 to `most` - 1.
    pub(crate) fn below(&mut self, most: u32) -> u32 {
        (((self.roll() >> 32) * u64::from(most)) >> 32) as u32
    }
    /// From -`most` to `most`.
    pub(crate) fn around(&mut self, most: i32) -> i32 {
        self.below(2 * most as u32 + 1) as i32 - most
    }
    pub(super) fn byte(&mut self) -> u8 {
        self.below(256) as u8
    }
    pub(super) fn texel(&mut self) -> Texel {
        std::array::from_fn(|_| self.byte())
    }
}

pub(crate) fn image(width: u32, height: u32, mut texel: impl FnMut(u32, u32) -> Texel) -> Vec<u8> {
    (0..width * height).flat_map(|i| texel(i % width, i / width)).collect()
}

/// A picture and its halves, down to one texel.
pub(super) fn halves(width: u32, height: u32, texels: Vec<u8>) -> Chain {
    let mut levels = vec![(width, height, texels)];
    while let Some((width, height, texels)) = levels.last()
        && (*width > 1 || *height > 1)
    {
        let texel = |x: u32, y: u32| {
            let (x, y) = (x.min(width - 1), y.min(height - 1));
            texels.as_chunks::<4>().0[(y * width + x) as usize].map(u32::from)
        };
        let (half_width, half_height) = ((width / 2).max(1), (height / 2).max(1));
        let half = image(half_width, half_height, |x, y| {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| texel(2 * x + right, 2 * y + down));
            std::array::from_fn(|channel| ((four.iter().map(|texel| texel[channel]).sum::<u32>() + 2) / 4) as u8)
        });
        levels.push((half_width, half_height, half));
    }
    levels
}

pub(crate) struct Picture {
    pub(crate) name: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) keep_alpha: bool,
    pub(crate) texels: Vec<u8>,
}
impl Picture {
    pub(super) fn levels(&self) -> Chain {
        halves(self.width, self.height, self.texels.clone())
    }
}

/// Some are kept and some refused; all together they go through every kernel.
pub(crate) static PICTURES: LazyLock<Vec<Picture>> = LazyLock::new(|| {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let opaque = [
        ("slow colours", 128, 64, image(128, 64, |x, y| [2 * x as u8, 4 * y as u8, 90, 255])),
        ("one colour", 128, 64, image(128, 64, |_, _| [200, 13, 77, 255])),
        ("a light grain", 128, 128, grain(&mut dice, 4)),
        ("a strong grain", 128, 128, grain(&mut dice, 28)),
        ("noise", 64, 64, image(64, 64, |_, _| dice.texel())),
        ("blocks of all kinds", 128, 128, blocks_of_all_kinds(&mut dice, 128, 128, 24)),
        ("a row of blocks of all kinds", 252, 4, blocks_of_all_kinds(&mut dice, 252, 4, 6)),
        ("marks on one colour", 128, 64, marks(&mut dice, [40, 90, 160, 255])),
        ("one texel astray in each block", 128, 64, one_astray(&mut dice)),
        ("within reach", 128, 64, within_reach(&mut Dice(17), 128, 64, &[0, 1, 2])),
        ("one texel far from a long line", 64, 64, far_from_a_line(&mut Dice(23))),
        ("colours that one brightness has", 64, 64, one_brightness(&mut Dice(29))),
    ];
    let with_alpha = [
        (
            "blocks and alphas of all kinds",
            128,
            256,
            blocks_of_all_kinds(&mut dice, 128, 256, 24),
        ),
        ("a long one", 512, 8, blocks_of_all_kinds(&mut dice, 512, 8, 12)),
        ("marks on one colour, seen through", 128, 64, marks(&mut dice, [40, 90, 160, 200])),
        ("no whole blocks at its edges", 131, 74, blocks_of_all_kinds(&mut dice, 131, 74, 12)),
        (
            "a colour for each block, any alpha",
            256,
            64,
            one_colour_a_block(&mut dice, 256, 64),
        ),
        (
            "a soft alpha over one colour",
            128,
            64,
            image(128, 64, |x, y| [200, 101, 50, (x * 3 / 2 + y / 2) as u8]),
        ),
        (
            "within reach, with an alpha",
            128,
            64,
            within_reach(&mut Dice(19), 128, 64, &[4, 5, 6, 7]),
        ),
        ("two colours and holes", 128, 128, colours_and_holes(&mut Dice(20))),
        ("alphas that are hard to hold", 64, 32, hard_to_hold()),
        ("alphas just under opaque", 128, 64, just_under_opaque()),
        ("strands of hair", 64, 64, image(64, 64, hair)),
        ("colours on eight steps, hardly seen through", 64, 64, eight_steps(&mut dice)),
        (
            "cut out",
            128,
            64,
            image(128, 64, |x, y| {
                [x as u8, wave(y * 4) as u8, 90, if is_inside(x, y) { 255 } else { 0 }]
            }),
        ),
        (
            "nearly opaque",
            128,
            64,
            image(128, 64, |x, y| [2 * x as u8, 4 * y as u8, 90, 250 + (x / 8 % 5) as u8]),
        ),
        (
            "colours that nobody sees",
            64,
            64,
            image(64, 64, |x, y| {
                let [red, green, blue, _] = dice.texel();
                if x < 32 { [red, green, blue, 0] } else { [200, y as u8, 50, 255] }
            }),
        ),
    ];
    let picture = |keep_alpha: bool| {
        move |(name, width, height, texels)| Picture {
            name,
            width,
            height,
            keep_alpha,
            texels,
        }
    };
    let with_alpha = with_alpha.into_iter().map(picture(true));
    opaque.into_iter().map(picture(false)).chain(with_alpha).collect()
});

/// Up and down between 28 and 227 in 256 steps, round like a sine. (Whole numbers, so that every PC has the same pictures.)
fn wave(x: u32) -> i32 {
    let x = (x % 256) as i32;
    let half = if x < 128 { x } else { x - 128 };
    let bump = half * (128 - half) * 100 / 4096;
    if x < 128 { 127 + bump } else { 127 - bump }
}
/// Slow colours of 128 by 128 texels, each moved by up to `most`.
fn grain(dice: &mut Dice, most: i32) -> Vec<u8> {
    image(128, 128, |x, y| {
        let slow = [wave(2 * x + y), wave(x + 3 * y + 40), wave(3 * x + 90)];
        let [red, green, blue] = slow.map(|value| (value + dice.around(most)).clamp(0, 255) as u8);
        [red, green, blue, 255]
    })
}
/// One colour, but for a texel here and there: many blocks begin like the ones before, and are not all of that colour.
fn marks(dice: &mut Dice, colour: Texel) -> Vec<u8> {
    image(128, 64, |_, _| if dice.below(50) == 0 { dice.texel() } else { colour })
}
/// Blocks of slow colours where one texel leaves their line, by as much as the rule allows, or a little more.
fn one_astray(dice: &mut Dice) -> Vec<u8> {
    let blocks: Vec<(Texel, u32, u8)> = (0..32 * 16).map(|_| (dice.texel(), dice.below(16), dice.below(21) as u8)).collect();
    image(128, 64, |x, y| {
        let ([red, green, blue, _], astray, by) = blocks[(y / 4 * 32 + x / 4) as usize];
        let i = y % 4 * 4 + x % 4;
        let blue = blue / 2 + if i == astray { by } else { 0 };
        [red / 2 + 3 * i as u8, green / 2 + 3 * i as u8, blue, 255]
    })
}
/// Blocks that no form holds better than one line, and that are off all the same: sixteen steps in disorder, and a texel is away.
fn far_from_a_line(dice: &mut Dice) -> Vec<u8> {
    let blocks: Vec<[u32; 4]> = (0..16 * 16)
        .map(|_| {
            [
                dice.below(16),
                22 + dice.below(20),
                [3, 5, 7, 11][dice.below(4) as usize],
                dice.below(16),
            ]
        })
        .collect();
    image(64, 64, |x, y| {
        let [away, by, times, first] = blocks[(y / 4 * 16 + x / 4) as usize];
        let i = y % 4 * 4 + x % 4;
        let step = 10 + 13 * ((times * i + first) % 16);
        [step, step, step + if i == away { by } else { 0 }, 255].map(|value| value as u8)
    })
}
/// Two colours in each block, any two of the same brightness but for a level or two: it says little of where a texel is between them.
fn one_brightness(dice: &mut Dice) -> Vec<u8> {
    let blocks: Vec<([i32; 3], [i32; 2], i32)> = (0..16 * 16)
        .map(|_| {
            let colour = std::array::from_fn(|_| 40 + dice.below(176) as i32);
            let most = [4, 12, 40][dice.below(3) as usize];
            (colour, [dice.around(most), dice.around(most)], dice.below(3) as i32)
        })
        .collect();
    image(64, 64, |x, y| {
        let ([red, green, blue], [by, against], brighter) = blocks[(y / 4 * 16 + x / 4) as usize];
        let is_other = dice.below(2) as i32;
        let of = [
            red + is_other * by,
            green + is_other * (against + brighter),
            blue - is_other * (by + against),
        ];
        let [red, green, blue] = of.map(|value| (value + dice.around(1)).clamp(0, 255) as u8);
        [red, green, blue, 255]
    })
}
/// The low bits of the colour of a block, any of eight, over 100: they tell which endpoints a line may have.
fn low_bits(which: u32) -> [u8; 3] {
    [0, 1, 2].map(|bit| 100 + (which >> bit & 1) as u8)
}
/// One colour in each block, under the alphas that a search for the worst ones has found. Of the first four, the line that suits most
/// texels leaves another one more than 16 off; of the others, four values have most texels exactly, and not that one.
fn hard_to_hold() -> Vec<u8> {
    const ALPHAS: [[u8; 16]; 8] = [
        [94, 94, 94, 1, 94, 94, 24, 94, 94, 254, 94, 26, 26, 26, 94, 26],
        [26, 111, 1, 94, 26, 94, 26, 94, 111, 254, 111, 26, 111, 112, 94, 26],
        [94, 26, 26, 26, 94, 94, 94, 26, 94, 94, 254, 43, 94, 26, 94, 1],
        [9, 9, 9, 111, 95, 1, 9, 9, 111, 94, 96, 9, 94, 111, 254, 94],
        [1, 161, 77, 161, 161, 161, 162, 161, 161, 254, 161, 161, 161, 134, 161, 161],
        [25, 28, 1, 30, 28, 28, 28, 28, 28, 28, 248, 28, 28, 90, 168, 30],
        [237, 92, 1, 25, 88, 26, 92, 93, 92, 11, 243, 92, 92, 89, 21, 26],
        [4, 178, 180, 254, 23, 25, 179, 177, 98, 25, 178, 180, 181, 97, 25, 254],
    ];
    image(64, 32, |x, y| {
        let (block, texel) = (y / 4 * 16 + x / 4, y % 4 * 4 + x % 4);
        let [red, green, blue] = low_bits(block / 16);
        let alpha = ALPHAS[(block / 2 % 8) as usize][texel as usize];
        // (each of them upside down as well)
        [red, green, blue, if block % 2 == 0 { alpha } else { 255 - alpha }]
    })
}
/// One colour in each block, under every set of the alphas from 250 to 254, unevenly mixed.
pub(super) fn just_under_opaque() -> Vec<u8> {
    image(128, 64, |x, y| {
        let (block, texel) = (y / 4 * 32 + x / 4, y % 4 * 4 + x % 4);
        let [mut red, green, mut blue] = low_bits(block / 32 % 8);
        if block >= 256 {
            // (no value below one, none above the other)
            (red, blue) = (0, 255);
        }
        let set: Vec<u8> = (250..255).filter(|alpha| ((block % 32) >> (alpha - 250)) & 1 == 1).collect();
        let which = (7 * texel + block / 32 % 8) / 3;
        [red, green, blue, set.get(which as usize % set.len().max(1)).copied().unwrap_or(250)]
    })
}
fn is_inside(x: u32, y: u32) -> bool {
    (x as i32 - 64).pow(2) + 3 * (y as i32 - 32).pow(2) < 2500
}
/// Opaque and transparent strands, with soft edges, in the same blocks.
pub(super) fn hair(x: u32, y: u32) -> Texel {
    let alpha = match (x + y / 2) % 48 {
        n @ 0..18 => 255 - 15 * n,
        18..30 => 0,
        n @ 30..47 => 15 * (n - 29),
        _ => 255,
    };
    [(3 * x + y) as u8, (4 * y) as u8, (130 + x) as u8, alpha as u8]
}
/// One to four colours in each block, by an edge or at random, moved by up to `most`; an alpha that is often 0 or 255.
pub(super) fn blocks_of_all_kinds(dice: &mut Dice, width: u32, height: u32, most: u32) -> Vec<u8> {
    let mut texels = vec![0; (width * height * 4) as usize];
    for block in 0..width.div_ceil(4) * height.div_ceil(4) {
        let (left, top) = (block % width.div_ceil(4) * 4, block / width.div_ceil(4) * 4);
        let count = 1 + dice.below(4);
        let edge = (dice.below(4) > 0).then(|| [dice.around(3), dice.around(3), dice.around(5)]);
        let most = if dice.below(3) == 0 { 0 } else { dice.below(most + 1) as i32 };
        let alpha_kind = dice.below(9);
        let colours: [[i32; 4]; 4] = std::array::from_fn(|_| dice.texel().map(i32::from));
        for i in 0..16 {
            let (x, y) = (i % 4, i / 4);
            let which = match edge {
                Some([right, down, first]) => (right * x as i32 + down * y as i32 + first).unsigned_abs() / 3 % count,
                None => dice.below(count),
            };
            let [red, green, blue, alpha] = colours[which as usize];
            let alpha = match alpha_kind {
                0 => 255,
                1 => 0,
                2 => [0, 255][(which % 2) as usize],
                3 => 250 + dice.below(5) as i32,
                4 => 244 + dice.below(12) as i32,
                5 => dice.below(12) as i32,
                6 => colours[0][3] + dice.around(3),
                7 => colours[0][3],
                _ => alpha,
            };
            let [red, green, blue] = [red, green, blue].map(|value| value + dice.around(most));
            if left + x < width && top + y < height {
                let at = ((top + y) * width + left + x) as usize;
                texels.as_chunks_mut::<4>().0[at] = [red, green, blue, alpha].map(|value| value.clamp(0, 255) as u8);
            }
        }
    }
    texels
}
/// Two colours in each block, any two, and texels that nobody sees.
fn colours_and_holes(dice: &mut Dice) -> Vec<u8> {
    let colours: Vec<[Texel; 3]> = (0..32 * 32).map(|_| std::array::from_fn(|_| dice.texel())).collect();
    image(128, 128, |x, y| {
        let which = dice.below(3) as usize;
        let [red, green, blue, _] = colours[(y / 4 * 32 + x / 4) as usize][which];
        [red, green, blue, if which > 0 { 255 } else { 0 }]
    })
}
/// Blocks that a form of one of these modes holds within the rule: what a card shows of any block of that mode, each value moved by
/// up to 16, but for the alphas that have to come out as they are.
fn within_reach(dice: &mut Dice, width: u32, height: u32, modes: &[u32]) -> Vec<u8> {
    let columns = width.div_ceil(4);
    let blocks: Vec<[Texel; 16]> = (0..columns * height.div_ceil(4))
        .map(|_| {
            let mode = modes[dice.below(modes.len() as u32) as usize];
            let bits = u128::from(dice.roll()) << 64 | u128::from(dice.roll());
            read(&((bits << 1 | 1) << mode).to_le_bytes())
        })
        .collect();
    image(width, height, |x, y| {
        let texel = blocks[(y / 4 * columns + x / 4) as usize][(y % 4 * 4 + x % 4) as usize];
        std::array::from_fn(|channel| {
            let moved = i32::from(texel[channel]) + dice.around(16);
            match texel[channel] {
                end @ (0 | 255) if channel == 3 => end,
                _ if channel == 3 => moved.clamp(1, 254) as u8,
                _ => moved.clamp(0, 255) as u8,
            }
        })
    })
}
/// Blocks whose colours are on the eight steps of mode 4, between endpoints that it has, under alphas of 254 and 255.
fn eight_steps(dice: &mut Dice) -> Vec<u8> {
    let ends: Vec<[Texel; 2]> = (0..16 * 16)
        .map(|_| [(); 2].map(|_| dice.texel().map(|value| value & 248 | value >> 5)))
        .collect();
    image(64, 64, |x, y| {
        let [first, last] = ends[(y / 4 * 16 + x / 4) as usize].map(|end| end.map(i32::from));
        let weight = [0, 9, 18, 27, 37, 46, 55, 64][dice.below(8) as usize];
        let [red, green, blue, _] = std::array::from_fn(|c| ((first[c] * (64 - weight) + last[c] * weight + 32) >> 6) as u8);
        [red, green, blue, 254 + dice.below(2) as u8]
    })
}
/// One colour in each block, and an alpha of any kind: hardly moving, soft, cut out, of few values, near 0 or 255.
fn one_colour_a_block(dice: &mut Dice, width: u32, height: u32) -> Vec<u8> {
    let mut texels = vec![0; (width * height * 4) as usize];
    for block in 0..width / 4 * (height / 4) {
        let [red, green, blue, lone] = dice.texel();
        let few = dice.texel();
        let range = [3, 6, 7, 9, 13, 19, 24, 90, 255][block as usize % 9];
        let least = match dice.below(4) {
            0 => 0,
            1 => 255 - range,
            _ => dice.below(256 - range),
        };
        let (kind, cut) = (dice.below(6), dice.below(16));
        for i in 0..16 {
            let alpha = match kind {
                0 => {
                    if i <= cut {
                        255
                    } else {
                        0
                    }
                }
                1 => few[dice.below(3) as usize],
                2 if i == 5 => lone,
                _ => (least + dice.below(range + 1)) as u8,
            };
            let (x, y) = (block % (width / 4) * 4 + i % 4, block / (width / 4) * 4 + i / 4);
            texels.as_chunks_mut::<4>().0[(y * width + x) as usize] = [red, green, blue, alpha];
        }
    }
    texels
}

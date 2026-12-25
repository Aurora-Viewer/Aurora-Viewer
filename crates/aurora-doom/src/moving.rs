//! What moves in a level, as the engine tells it with each picture while the
//! viewer shows the level as a model (`aurora_doom_table`, platform.c): the
//! heights and the light of the sectors, the textures of the sides, the
//! things. What never moves is read from the game file (`level`).

/// The engine's fixed point: 16.16.
fn fixed(raw: i32) -> f32 {
    raw as f32 / 65536.0
}

/// The engine's angles: a whole turn is 2^32. Radians, counter-clockwise
/// from the east.
fn angle(raw: i32) -> f32 {
    raw as f32 / 2_147_483_648.0 * std::f32::consts::PI
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MovingSector {
    pub floor: f32,
    pub ceiling: f32,
    /// Numbers of flats, the first one of the game file being 0.
    pub floor_flat: u16,
    pub ceiling_flat: u16,
    /// 0 to 255.
    pub light: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MovingSide {
    pub offset: f32,
    pub row: f32,
    /// Numbers of textures; 0: none.
    pub top: u16,
    pub middle: u16,
    pub bottom: u16,
}

/// Something in the level: a monster, a shot, a lamp, the player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thing {
    /// The same from a picture to the next.
    pub id: u32,
    pub position: [f32; 3],
    pub angle: f32,
    /// The first letters of its sprites' names.
    pub sprite: [u8; 4],
    pub frame: u8,
    /// Nearly invisible.
    pub shadow: bool,
    /// Gives its own light.
    pub bright: bool,
    /// The one the user plays.
    pub player: bool,
    pub on_floor: bool,
    /// The sector it is in.
    pub sector: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moving {
    pub episode: i32,
    pub map: i32,
    /// The flat that stands for the sky.
    pub sky: u16,
    pub player: [f32; 3],
    pub player_angle: f32,
    /// The flash of a weapon lights everything by this many steps of 16.
    pub flash: u8,
    pub sectors: Vec<MovingSector>,
    pub sides: Vec<MovingSide>,
    /// Pictures that stand for another at the moment (animations).
    pub textures: Vec<(u16, u16)>,
    pub flats: Vec<(u16, u16)>,
    pub things: Vec<Thing>,
}

/// Reads the engine's numbers: `None` outside a level, or when they do not
/// hold together.
pub(crate) fn read(numbers: &[i32]) -> Option<Moving> {
    let (head, mut rest) = numbers.split_first_chunk::<14>()?;
    if head[0] == 0 {
        return None;
    }
    let count = |i: usize| usize::try_from(head[i]).ok();
    let mut part = |count: usize, width: usize| {
        let length = count.checked_mul(width).filter(|l| *l <= rest.len())?;
        let (part, after) = rest.split_at(length);
        rest = after;
        Some(part)
    };
    let number = |raw: i32| u16::try_from(raw).unwrap_or(0);
    let pair = |p: &[i32; 2]| (number(p[0]), number(p[1]));
    let sectors = part(count(9)?, 5)?;
    let sides = part(count(10)?, 5)?;
    let textures = part(count(11)?, 2)?;
    let flats = part(count(12)?, 2)?;
    let things = part(count(13)?, 8)?;
    Some(Moving {
        episode: head[1],
        map: head[2],
        sky: number(head[3]),
        player: [fixed(head[4]), fixed(head[5]), fixed(head[6])],
        player_angle: angle(head[7]),
        flash: head[8].clamp(0, 2) as u8,
        sectors: sectors
            .as_chunks::<5>()
            .0
            .iter()
            .map(|s| MovingSector {
                floor: fixed(s[0]),
                ceiling: fixed(s[1]),
                floor_flat: number(s[2]),
                ceiling_flat: number(s[3]),
                light: s[4].clamp(0, 255) as u8,
            })
            .collect(),
        sides: sides
            .as_chunks::<5>()
            .0
            .iter()
            .map(|s| MovingSide {
                offset: fixed(s[0]),
                row: fixed(s[1]),
                top: number(s[2]),
                middle: number(s[3]),
                bottom: number(s[4]),
            })
            .collect(),
        textures: textures.as_chunks::<2>().0.iter().map(pair).collect(),
        flats: flats.as_chunks::<2>().0.iter().map(pair).collect(),
        things: things
            .as_chunks::<8>()
            .0
            .iter()
            .map(|t| Thing {
                id: t[0].cast_unsigned(),
                position: [fixed(t[1]), fixed(t[2]), fixed(t[3])],
                angle: angle(t[4]),
                sprite: t[5].to_le_bytes(),
                frame: t[6].clamp(0, 28) as u8,
                shadow: t[7] & 1 != 0,
                bright: t[7] & 2 != 0,
                player: t[7] & 4 != 0,
                on_floor: t[7] & 8 != 0,
                sector: t[7].cast_unsigned() >> 8,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers() -> Vec<i32> {
        let one = 65536;
        let mut n = vec![1, 1, 3, 40, 10 * one, -20 * one, one / 2, 1 << 30, 1, 1, 1, 1, 0, 1];
        n.extend([-8 * one, 120 * one, 5, 40, 300]);
        n.extend([16 * one, 0, 0, 7, -1]);
        n.extend([7, 8]);
        n.extend([99, one, 2 * one, 0, i32::MIN, i32::from_le_bytes(*b"POSS"), 2, 5 << 8 | 0b1110]);
        n
    }

    #[test]
    fn the_engines_numbers_become_a_level_in_units_and_radians() {
        let moving = read(&numbers()).expect("a level");
        assert_eq!((moving.episode, moving.map, moving.sky), (1, 3, 40));
        assert_eq!(moving.player, [10.0, -20.0, 0.5]);
        assert!((moving.player_angle - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        let sector = moving.sectors[0];
        assert_eq!((sector.floor, sector.ceiling, sector.light), (-8.0, 120.0, 255));
        assert_eq!((moving.sides[0].middle, moving.sides[0].bottom), (7, 0));
        assert_eq!((moving.textures.as_slice(), moving.flats.len()), ([(7, 8)].as_slice(), 0));
        let thing = moving.things[0];
        assert_eq!((&thing.sprite, thing.frame), (b"POSS", 2));
        assert!((thing.angle.abs() - std::f32::consts::PI).abs() < 1e-6);
        assert!(!thing.shadow && thing.bright && thing.player && thing.on_floor);
        assert_eq!(thing.sector, 5);
    }

    #[test]
    fn numbers_cut_short_or_absurd_are_refused() {
        assert_eq!(read(&[0]), None, "no level");
        assert_eq!(read(&[]), None);
        let whole = numbers();
        for length in 0..whole.len() {
            assert_eq!(read(&whole[..length]), None, "{length}");
        }
        for count in 9..14 {
            for wrong in [-1, i32::MAX] {
                let mut n = whole.clone();
                n[count] = wrong;
                assert_eq!(read(&n), None, "{count}");
            }
        }
    }
}

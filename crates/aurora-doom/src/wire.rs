//! What travels between the viewer and the process of the game, over its
//! standard input and output: messages of a tag, a length (u32, little
//! endian) and their bytes. Nothing outside the PC ever reads it, but the two
//! ends check what they receive: the other one may have crashed half-way.

use crate::moving::{self, Moving};
use std::io::{self, Read, Write};

/// The game's own picture.
pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 200;
const PIXELS: usize = WIDTH * HEIGHT;
const PALETTE: usize = 256 * 3;
const STATUS: usize = 8 * 4;
/// The sound the game sends: stereo, at the rate of the viewer's output.
pub const SAMPLE_RATE: u32 = 48_000;
/// Longest message either end accepts.
const MAX_MESSAGE: usize = 2 * 1024 * 1024;
/// Longest name of a saved game (the game keeps 24 bytes, with the zero).
const MAX_NAME: usize = 23;

const PICTURE: u8 = 1;
const SOUND: u8 = 2;
const MOVING: u8 = 3;

/// Keys of the game (doomkeys.h). A key that types a character is that
/// character, in lower case.
pub mod key {
    pub const RIGHT: u8 = 0xae;
    pub const LEFT: u8 = 0xac;
    pub const UP: u8 = 0xad;
    pub const DOWN: u8 = 0xaf;
    pub const STRAFE_LEFT: u8 = 0xa0;
    pub const STRAFE_RIGHT: u8 = 0xa1;
    pub const USE: u8 = 0xa2;
    pub const FIRE: u8 = 0xa3;
    pub const ESCAPE: u8 = 27;
    pub const ENTER: u8 = 13;
    pub const BACKSPACE: u8 = 0x7f;
    pub const RUN: u8 = 0x80 + 0x36;
}

/// Where the game stands, with each picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// In a level (not the title, the score or the story screens).
    pub level: bool,
    /// One of the game's own menus is open over the picture.
    pub menu: bool,
    /// The user plays (the title screen plays recorded games).
    pub playing: bool,
    pub alive: bool,
    pub episode: i32,
    pub map: i32,
    pub skill: i32,
    /// The game file has numbered maps instead of episodes (DOOM II).
    pub maps_only: bool,
}

impl Status {
    /// The game can be saved: what the game itself asks (M_SaveGame).
    pub fn can_save(&self) -> bool {
        self.level && self.playing && self.alive
    }

    pub(crate) fn from_engine(raw: [i32; 8]) -> Self {
        Self {
            level: raw[0] == 0,
            menu: raw[1] != 0,
            playing: raw[2] != 0,
            alive: raw[3] != 0,
            episode: raw[4],
            map: raw[5],
            skill: raw[6],
            // GameMode_t: shareware, registered, commercial, retail
            maps_only: raw[7] == 2,
        }
    }
}

/// One picture of the game: a palette and an index per pixel, top row first.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub status: Status,
    palette: Vec<u8>,
    pixels: Vec<u8>,
}

impl Picture {
    /// The picture in RGBA, opaque.
    pub fn rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PIXELS * 4);
        for &i in &self.pixels {
            let c = usize::from(i) * 3;
            out.extend_from_slice(&[self.palette[c], self.palette[c + 1], self.palette[c + 2], 255]);
        }
        out
    }
}

/// What the game's process says.
pub(crate) enum FromGame {
    Picture(Picture),
    /// Stereo samples, interleaved.
    Sound(Vec<f32>),
    /// What moves in the level; `None` outside a level.
    Moving(Option<Moving>),
}

/// What the viewer asks of the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A key went down or up: its code (`key`) and the character it types
    /// (0: none), which the game's menus and cheat codes read.
    Key {
        code: u8,
        character: u8,
        down: bool,
    },
    /// The mouse buttons held (bit 0: left, bit 1: right) and how far it
    /// moved to the right.
    Mouse {
        buttons: u8,
        right: i16,
    },
    /// The game's clock stops, and its picture stays; or goes on.
    Pause(bool),
    NewGame {
        skill: u8,
        episode: u8,
        map: u8,
    },
    Save {
        slot: u8,
        name: String,
    },
    Load {
        slot: u8,
    },
    /// The viewer wants, or no longer, what moves in the level with each
    /// picture. Answered at once, also while the game is paused.
    Table(bool),
    /// Saves the settings of the game and ends its process.
    Quit,
}

impl Command {
    pub(crate) fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Key { code, character, down } => message(out, 1, &[&[*code, *character, u8::from(*down)]]),
            Self::Mouse { buttons, right } => message(out, 2, &[&[*buttons], &right.to_le_bytes()]),
            Self::Pause(on) => message(out, 3, &[&[u8::from(*on)]]),
            Self::NewGame { skill, episode, map } => message(out, 4, &[&[*skill, *episode, *map]]),
            Self::Save { slot, name } => message(out, 5, &[&[*slot], name.as_bytes()]),
            Self::Load { slot } => message(out, 6, &[&[*slot]]),
            Self::Quit => message(out, 7, &[]),
            Self::Table(on) => message(out, 8, &[&[u8::from(*on)]]),
        }
    }

    pub(crate) fn read(from: &mut impl Read) -> io::Result<Self> {
        let (tag, body) = read_message(from)?;
        Ok(match (tag, body.as_slice()) {
            (1, &[code, character, down]) => Self::Key {
                code,
                character,
                down: down != 0,
            },
            (2, &[buttons, a, b]) => Self::Mouse {
                buttons,
                right: i16::from_le_bytes([a, b]),
            },
            (3, &[on]) => Self::Pause(on != 0),
            (4, &[skill, episode, map]) => Self::NewGame { skill, episode, map },
            (5, [slot, name @ ..]) => Self::Save {
                slot: *slot,
                name: String::from_utf8_lossy(name).into_owned(),
            },
            (6, &[slot]) => Self::Load { slot },
            (7, &[]) => Self::Quit,
            (8, &[on]) => Self::Table(on != 0),
            _ => return Err(invalid("unknown command")),
        })
    }
}

/// The name of a saved game as the game can show it: its font has the
/// capitals, digits and signs of ASCII only.
pub(crate) fn save_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .map(|c| c.to_ascii_uppercase())
        .filter(|c| matches!(c, ' '..='_'))
        .take(MAX_NAME)
        .collect();
    if kept.trim().is_empty() { "AURORA".to_owned() } else { kept }
}

pub(crate) fn write_picture(out: &mut impl Write, status: [i32; 8], palette: &[u8], pixels: &[u8]) -> io::Result<()> {
    let mut raw = [0u8; STATUS];
    for (to, value) in raw.as_chunks_mut::<4>().0.iter_mut().zip(status) {
        *to = value.to_le_bytes();
    }
    message(out, PICTURE, &[&raw, palette, pixels])
}

pub(crate) fn write_sound(out: &mut impl Write, samples: &[i16]) -> io::Result<()> {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    message(out, SOUND, &[&bytes])
}

/// A level too large for a message is told as no level: the game goes on
/// without its model.
pub(crate) fn write_moving(out: &mut impl Write, numbers: &[i32]) -> io::Result<()> {
    let numbers = if numbers.len() * 4 > MAX_MESSAGE { &[0] } else { numbers };
    let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
    message(out, MOVING, &[&bytes])
}

pub(crate) fn read_from_game(from: &mut impl Read) -> io::Result<FromGame> {
    let (tag, body) = read_message(from)?;
    match tag {
        PICTURE if body.len() == STATUS + PALETTE + PIXELS => {
            let mut status = [0i32; 8];
            for (to, raw) in status.iter_mut().zip(body[..STATUS].as_chunks::<4>().0) {
                *to = i32::from_le_bytes(*raw);
            }
            Ok(FromGame::Picture(Picture {
                status: Status::from_engine(status),
                palette: body[STATUS..STATUS + PALETTE].to_vec(),
                pixels: body[STATUS + PALETTE..].to_vec(),
            }))
        }
        SOUND => Ok(FromGame::Sound(
            body.as_chunks::<2>()
                .0
                .iter()
                .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
                .collect(),
        )),
        MOVING => {
            let numbers: Vec<i32> = body.as_chunks::<4>().0.iter().map(|n| i32::from_le_bytes(*n)).collect();
            Ok(FromGame::Moving(moving::read(&numbers)))
        }
        _ => Err(invalid("unknown message")),
    }
}

fn message(out: &mut impl Write, tag: u8, parts: &[&[u8]]) -> io::Result<()> {
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let length = u32::try_from(length)
        .ok()
        .filter(|l| *l as usize <= MAX_MESSAGE)
        .ok_or_else(|| invalid("message too long"))?;
    out.write_all(&[tag])?;
    out.write_all(&length.to_le_bytes())?;
    for part in parts {
        out.write_all(part)?;
    }
    out.flush()
}

fn read_message(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if length > MAX_MESSAGE {
        return Err(invalid("message too long"));
    }
    let mut body = vec![0u8; length];
    from.read_exact(&mut body)?;
    Ok((head[0], body))
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_arrives_as_it_was_sent() {
        let commands = [
            Command::Key {
                code: key::UP,
                character: b'w',
                down: true,
            },
            Command::Mouse { buttons: 3, right: -300 },
            Command::Pause(true),
            Command::NewGame {
                skill: 2,
                episode: 1,
                map: 9,
            },
            Command::Save {
                slot: 4,
                name: "BEFORE THE DOOR".into(),
            },
            Command::Load { slot: 0 },
            Command::Table(true),
            Command::Quit,
        ];
        let mut pipe = Vec::new();
        for command in &commands {
            command.write(&mut pipe).expect("a vector takes everything");
        }
        let mut from = pipe.as_slice();
        for command in &commands {
            assert_eq!(&Command::read(&mut from).expect("a whole command"), command);
        }
        assert!(Command::read(&mut from).is_err(), "the end of the pipe");
    }

    #[test]
    fn a_picture_keeps_its_colours_and_the_state_of_the_game() {
        let mut palette = vec![0u8; PALETTE];
        palette[7 * 3..7 * 3 + 3].copy_from_slice(&[10, 20, 30]);
        let mut pixels = vec![0u8; PIXELS];
        pixels[1] = 7;
        let mut pipe = Vec::new();
        write_picture(&mut pipe, [0, 0, 1, 1, 1, 3, 2, 3], &palette, &pixels).expect("a vector takes everything");
        let Ok(FromGame::Picture(picture)) = read_from_game(&mut pipe.as_slice()) else {
            panic!("a picture");
        };
        let rgba = picture.rgba();
        assert_eq!(rgba.len(), PIXELS * 4);
        assert_eq!(rgba[..8], [0, 0, 0, 255, 10, 20, 30, 255]);
        assert!(picture.status.can_save() && !picture.status.menu && !picture.status.maps_only);
        assert_eq!((picture.status.episode, picture.status.map), (1, 3));
    }

    #[test]
    fn the_game_is_saved_only_while_a_level_is_played() {
        let playing = Status::from_engine([0, 0, 1, 1, 1, 1, 2, 2]);
        assert!(playing.can_save() && playing.maps_only);
        assert!(!Status { alive: false, ..playing }.can_save());
        assert!(!Status { playing: false, ..playing }.can_save(), "the title's recorded games");
        assert!(!Status { level: false, ..playing }.can_save(), "the score screen");
    }

    #[test]
    fn a_broken_message_is_refused() {
        assert!(
            read_from_game(&mut [PICTURE, 4, 0, 0, 0, 1, 2, 3, 4].as_slice()).is_err(),
            "short picture"
        );
        assert!(read_from_game(&mut [SOUND, 255, 255, 255, 255].as_slice()).is_err(), "endless");
        assert!(read_from_game(&mut [SOUND, 4, 0, 0, 0, 1].as_slice()).is_err(), "cut off");
        assert!(Command::read(&mut [9, 0, 0, 0, 0].as_slice()).is_err(), "unknown");
    }

    #[test]
    fn a_level_too_large_for_a_message_is_no_level() {
        let mut pipe = Vec::new();
        write_moving(&mut pipe, &vec![1; MAX_MESSAGE / 4 + 1]).expect("the game goes on");
        assert!(matches!(read_from_game(&mut pipe.as_slice()), Ok(FromGame::Moving(None))));
    }

    #[test]
    fn the_name_of_a_saved_game_is_one_the_game_can_show() {
        assert_eq!(save_name("Before the door!"), "BEFORE THE DOOR!");
        assert_eq!(save_name("{é}"), "AURORA");
        assert_eq!(save_name("a very long name that does not fit in there").len(), MAX_NAME);
    }
}

//! DOOM for Aurora Viewer: the engine id Software released, as doomgeneric
//! packages it (`native/doomgeneric`), in a process of its own.
//!
//! * `engine`: the engine's side. The viewer starts its own executable again
//!   with [`ARGUMENT`]; that process runs the game and nothing else of the
//!   viewer. The engine is C of 1993 that keeps everything in globals, trusts
//!   its game file and ends the process on an error: apart, none of it can
//!   reach the viewer.
//! * `host`: the viewer's side, [`Game`]: the last picture, the sound, the
//!   keys.
//! * `wire`: what travels between the two, over the process's standard input
//!   and output.
//! * `moving`: what moves in the level, for the viewer's model of it on a
//!   table. `wad`, `level` and `art` read the rest from the game file, and
//!   `model` makes the shapes of both.
//! * `mixer`: the sounds of the game, mixed for the viewer's audio output.
//!
//! The game file (a WAD) is never part of the viewer: see `doom/` in
//! `aurora-viewer`.

pub mod art;
mod engine;
mod host;
pub mod level;
mod mixer;
pub mod model;
pub mod moving;
pub mod wad;
pub mod wire;

/// The place the game saves itself in, after the six of its own menus: when
/// a level begins after another, and when the game ends with the player
/// alive. `Command::Load` takes it, `Command::Save` does not.
pub const AUTOSAVE: u8 = 6;

pub use engine::run_if_asked;
pub use host::{End, Game};
pub use wire::{Command, HEIGHT, Picture, SAMPLE_RATE, Status, WIDTH, key};

/// The argument that makes the viewer's executable run the game; the name of
/// the game file in the current folder follows.
pub const ARGUMENT: &str = "--aurora-doom-engine";

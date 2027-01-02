//! AURORA_DEMO_TEXTURE_RES=1: Preferences › Graphics › Maximum texture
//! resolution without a grid. The demo's own textures are drawn on the
//! spot, never streamed, so nothing in it ever went past 512 pixels; here
//! three boards east of the start position (8, 4 and 2 m wide) each wear a
//! 2048 × 2048 texture that goes through the streamer like a downloaded
//! one: the scenario draws the level the streamer asks for (`DemoSource`),
//! and the maximum resolution lowers it on the GPU as it would a grid
//! texture. Each level of the picture is tinted by its resolution, so what
//! the GPU shows reads at a glance: 2048 green, 1024 amber, 512 red,
//! smaller blue-grey, with 16 × 16 grid lines that get coarser as it drops.
//! The large board shows a close-up of its texture (a quarter of it across):
//! green under 2048, amber under 1024, red under 512. The two others show
//! it whole, smaller on screen: the GPU draws a coarser level there
//! whatever the setting, as the Legacy Viewer would.
//! `particles[,<n>]`: the same pictures on particles instead of boards, each
//! still and as steady as a sign: 4 m and 2 m cards, and a small one that
//! has no use for the finest level. A particle's texture was loaded for 128
//! pixels however large it stood on screen: every card was blue-grey. `n`
//! adds fountains around the plaza, about 125 particles each, that share
//! eight more textures (a particle-heavy scene, for the profile).
//! Not with AURORA_DEMO_STREAM, which has its own demo source.

use super::{HANDLE, floor_at, prim, shape, te};
use crate::scene::jobs::{AlphaKind, Jobs};
use crate::scene::textures::{DemoSource, TexSource, TextureStreamer, texture_result};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use aurora_render::Renderer;
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

/// The boards' textures, one each (apart from the demo's other fixed ids).
const TEXTURES: u128 = 0xde7e_7e50_0000_4000_8000_0000_0000_0000;
const FIRST_LOCAL_ID: u32 = 81_300;
/// Side of the textures at full resolution.
const SIDE: u32 = 2048;
/// Width of the boards, in metres, where they stand (in a row facing the
/// start position, in the direction the camera first looks) and their
/// texture's repeats. The large one shows a quarter of its texture across,
/// as a tiled floor would: up close the GPU then draws its finest level
/// even in a small window (the sizing counts the repeats, as the Legacy
/// Viewer's).
const BOARDS: [(f32, f32, f32, f32); 3] = [(8.0, 150.0, 138.0, 0.25), (4.0, 150.0, 131.0, 1.0), (2.0, 150.0, 127.5, 1.0)];
/// Width of the cards of `particles`, where the boards stand.
const CARDS: [f32; 3] = [4.0, 2.0, 0.25];
/// Textures the fountains of `particles` share, after the cards'.
const FOUNTAIN_TEXTURES: usize = 8;
/// The boards arrive once the loading screen is gone.
const ARRIVE_FRAME: u64 = 300;
/// The emitters of `particles` come this many frames after their textures.
/// The streamer takes a texture of unknown size for one of 512 pixels: noted
/// before its first level, a particle's 128 pixels loaded two levels too
/// fine, which the header of a real file never lets happen.
const EMITTERS_AFTER: u64 = 30;
/// The level the scenario shows first, as a texture's first bytes (64 px).
const FIRST_LEVEL: u8 = 5;

fn texture(i: u32) -> Uuid {
    Uuid::from_u128(TEXTURES | i as u128)
}

fn texture_index(id: &Uuid) -> Option<u32> {
    let n = id.as_u128();
    (n & !0xFF == TEXTURES && ((n & 0xFF) as usize) < BOARDS.len() + FOUNTAIN_TEXTURES).then_some(n as u32 & 0xFF)
}

/// The tint of a level of `side` pixels.
fn tint(side: u32) -> [u8; 3] {
    match side {
        2048.. => [52, 168, 83],
        1024.. => [232, 168, 36],
        512.. => [214, 64, 56],
        _ => [104, 118, 146],
    }
}

/// Mip chain of a board's texture from a discard level down to 1 × 1: each
/// level filled with the tint of its own resolution, crossed by 16 dark
/// lines a texel wide each way (the same grid at every level, finer the
/// larger the level).
pub fn texture_mips(discard: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut side = (SIDE >> discard.min(11)).max(1);
    loop {
        let c = tint(side);
        let dark = c.map(|v| v / 3);
        let cell = (side / 16).max(1);
        let mut px = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let line = side >= 16 && (x % cell == 0 || y % cell == 0);
                let p = if line { dark } else { c };
                px.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        out.push((side, side, px));
        if side == 1 {
            break;
        }
        side /= 2;
    }
    out
}

fn source() -> DemoSource {
    DemoSource {
        has: |id| texture_index(id).is_some(),
        texels: |_, discard| texture_mips(discard as u32),
    }
}

/// A card `width` metres wide showing a texture: one particle at a time on
/// its emitter, renewed before it goes.
fn card_particles(width: f32, image: Uuid) -> Vec<u8> {
    use aurora_prim::particles::*;
    let ufix16 = |v: f32| ((v * 256.0) as u16).to_le_bytes();
    let mut out = super::fountain_particles();
    out[4..8].copy_from_slice(&0u32.to_le_bytes()); // source flags
    out[8] = LL_PART_SRC_PATTERN_DROP;
    out[15..17].copy_from_slice(&ufix16(0.5)); // burst rate
    out[23] = 1; // particles per burst
    out[30..36].copy_from_slice(&[0, 128, 0, 128, 0, 128]); // no acceleration
    out[36..52].copy_from_slice(image.as_bytes());
    let part = PS_SYS_DATA_BLOCK_SIZE;
    let flags = LL_PART_FOLLOW_SRC_MASK | LL_PART_EMISSIVE_MASK;
    out[part..part + 4].copy_from_slice(&flags.to_le_bytes());
    out[part + 4..part + 6].copy_from_slice(&ufix16(1.0)); // max age
    out[part + 6..part + 14].copy_from_slice(&[255; 8]);
    out[part + 14..part + 18].copy_from_slice(&[(width * 32.0) as u8; 4]);
    out
}

/// The emitters of `particles`: the cards, then `fountains` around the plaza.
fn emitters(fountains: u32) -> Vec<aurora_net::objects::ObjectUpdate> {
    let cards = CARDS.iter().zip(&BOARDS).enumerate().map(|(i, (&width, &(_, x, y, _)))| {
        let height = CARDS[0] * 0.5 + 0.2;
        (Vec3::new(x, y, floor_at(x, y) + height), card_particles(width, texture(i as u32)))
    });
    let ring = (0..fountains).map(|i| {
        let turn = i as f32 / fountains as f32 * std::f32::consts::TAU;
        let (x, y) = (136.0 + 14.0 * turn.cos(), 128.0 + 14.0 * turn.sin());
        let mut particles = super::fountain_particles();
        let image = texture(BOARDS.len() as u32 + i % FOUNTAIN_TEXTURES as u32);
        particles[36..52].copy_from_slice(image.as_bytes());
        (Vec3::new(x, y, floor_at(x, y) + 0.6), particles)
    });
    cards
        .chain(ring)
        .enumerate()
        .map(|(i, (at, particles))| {
            let mut emitter = prim(
                FIRST_LOCAL_ID + i as u32,
                at,
                Quat::IDENTITY,
                Vec3::splat(0.05),
                shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
                te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            );
            emitter.particles = aurora_net::objects::ParticleUpdate::Set(particles);
            emitter
        })
        .collect()
}

pub struct TextureResDemo {
    sent: bool,
    emitted: bool,
    /// `particles`: cards instead of boards, and this many fountains.
    particles: Option<u32>,
}

/// The variable's value: None for the boards, else the number of fountains
/// beside the cards.
fn parse(value: &str) -> Option<Option<u32>> {
    match value.trim().split_once(',').unwrap_or((value.trim(), "0")) {
        ("1", _) => Some(None),
        ("particles", n) => n.trim().parse().ok().map(|n: u32| Some(n.min(500))),
        _ => None,
    }
}

impl TextureResDemo {
    pub fn from_env() -> Option<Self> {
        let particles = parse(&std::env::var("AURORA_DEMO_TEXTURE_RES").ok()?)?;
        Some(TextureResDemo {
            sent: false,
            emitted: false,
            particles,
        })
    }

    pub fn tick(
        &mut self,
        frame: u64,
        world: &mut crate::world::World,
        textures: &mut TextureStreamer,
        renderer: &mut Renderer,
        jobs: &Jobs,
    ) {
        if let Some(fountains) = self.particles
            && !self.emitted
            && frame >= ARRIVE_FRAME + EMITTERS_AFTER
        {
            self.emitted = true;
            world.apply(NetEvent::ObjectUpdates {
                handle: HANDLE,
                objects: emitters(fountains),
            });
            log::info!(
                "demo texture resolution: three particle cards and {fountains} fountains with 2048 px textures, maximum resolution {} px",
                textures.max_resolution()
            );
        }
        if self.sent || frame < ARRIVE_FRAME {
            return;
        }
        self.sent = true;
        textures.demo_source = Some(source());
        // the textures are held by the scenario (never evicted), and show
        // their first pixels as a download would; the streamer then asks
        // for the level their size on screen and the maximum resolution
        // allow
        let count = BOARDS.len() as u32 + self.particles.filter(|n| *n > 0).map_or(0, |_| FOUNTAIN_TEXTURES as u32);
        for i in 0..count {
            let _ = textures.acquire(renderer, texture(i), TexSource::Asset);
        }
        let pool = textures.staging.clone();
        jobs.spawn_many((0..count).collect(), move |i| {
            texture_result(
                texture(i),
                FIRST_LEVEL,
                texture_mips(FIRST_LEVEL as u32),
                (AlphaKind::Opaque, false),
                None,
                pool.as_deref(),
            )
        });
        if self.particles.is_some() {
            return;
        }
        let objects = BOARDS
            .iter()
            .enumerate()
            .map(|(i, &(width, x, y, repeats))| {
                let mut t = (*te([1.0; 4], 0, true, 0.0)).clone();
                for f in &mut t.faces {
                    f.texture = texture(i as u32);
                    f.scale_s = repeats;
                    f.scale_t = repeats;
                }
                prim(
                    FIRST_LOCAL_ID + i as u32,
                    Vec3::new(x, y, floor_at(x, y) + width * 0.5 + 0.2),
                    Quat::IDENTITY,
                    Vec3::new(0.05, width, width),
                    shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
                    Arc::new(t),
                    ExtraParams::default(),
                    "",
                )
            })
            .collect();
        world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
        log::info!(
            "demo texture resolution: three boards with 2048 px textures, maximum resolution {} px",
            textures.max_resolution()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_is_tinted_by_its_own_resolution() {
        let mips = texture_mips(1);
        assert_eq!(mips.len(), 11);
        assert_eq!((mips[0].0, mips[0].1), (1024, 1024));
        assert_eq!(mips.last().map(|m| (m.0, m.1)), Some((1, 1)));
        // a texel inside a cell (not on a grid line) of each level
        let at = |level: usize| {
            let (side, _, px) = &mips[level];
            let i = ((side / 32 + 1) * side + side / 32 + 1) as usize * 4;
            [px[i], px[i + 1], px[i + 2]]
        };
        assert_eq!(at(0), tint(1024));
        assert_eq!(at(1), tint(512));
        assert_eq!(at(2), tint(256));
        assert_ne!(tint(2048), tint(1024));
        assert_eq!(texture_mips(0)[0].0, 2048);
    }

    #[test]
    fn the_variable_chooses_boards_or_particles() {
        assert_eq!(parse("1"), Some(None));
        assert_eq!(parse("particles"), Some(Some(0)));
        assert_eq!(parse("particles,96"), Some(Some(96)));
        assert_eq!((parse("0"), parse("particles,x")), (None, None));
    }

    #[test]
    fn only_the_boards_textures_are_the_scenarios() {
        let count = (BOARDS.len() + FOUNTAIN_TEXTURES) as u32;
        for i in 0..count {
            assert_eq!(texture_index(&texture(i)), Some(i));
        }
        assert_eq!(texture_index(&texture(count)), None);
        assert_eq!(texture_index(&Uuid::from_u128(7)), None);
    }
}

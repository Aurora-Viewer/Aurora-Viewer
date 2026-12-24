// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/lldatapacker.cpp, llmessage/lldatapacker.h,
//   llmessage/llpartdata.cpp, llmessage/llpartdata.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerpartsim.cpp, newview/llviewerpartsim.h,
//   newview/llviewerpartsource.cpp, newview/llvopartgroup.cpp,
//   newview/llvopartgroup.h, newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Second Life particle systems: wire-format parsing (`PSBlock`) and CPU
//! simulation of the particles emitted by one scripted source.
//!
//! Portions ported from the Second Life Viewer source code,
//! Copyright (C) Linden Research, Inc., originally LGPL 2.1:
//! - `llmessage/llpartdata.{h,cpp}` (`LLPartData`, `LLPartSysData` unpacking),
//! - `newview/llviewerpartsource.cpp` (`LLViewerPartSourceScript::update`,
//!   `LLViewerPartSourceScript::unpackPSS`),
//! - `newview/llviewerpartsim.cpp` (`LLViewerPartGroup::updateParticles`;
//!   `LLViewerPartSim::updateSimulation` and `updatePartBurstRate`, how the
//!   particle limit is shared between the sources: [`ParticleSim`]),
//! - `newview/llviewerobject.cpp` (`LLViewerObject::unpackParticleSource`:
//!   a dead source is replaced, its particles stay with it).
//!
//! Rendering is out of scope: [`ParticleSource::particles`] exposes everything
//! a renderer needs (position, size, color, glow, blend funcs, ribbon links).

use glam::{Quat, Vec2, Vec3};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Constants (LLPartData / LLPartSysData enums)
// ---------------------------------------------------------------------------

/// Interpolate color/alpha from start to end over the particle lifetime.
pub const LL_PART_INTERP_COLOR_MASK: u32 = 0x01;
/// Interpolate scale from start to end over the particle lifetime.
pub const LL_PART_INTERP_SCALE_MASK: u32 = 0x02;
/// Bounce off the plane at the source's Z.
pub const LL_PART_BOUNCE_MASK: u32 = 0x04;
/// Affected by wind.
pub const LL_PART_WIND_MASK: u32 = 0x08;
/// Follows the source position (no rotation following).
pub const LL_PART_FOLLOW_SRC_MASK: u32 = 0x10;
/// Particles orient themselves along their velocity.
pub const LL_PART_FOLLOW_VELOCITY_MASK: u32 = 0x20;
/// Particles steer towards the target.
pub const LL_PART_TARGET_POS_MASK: u32 = 0x40;
/// Particles move linearly from the source to the target.
pub const LL_PART_TARGET_LINEAR_MASK: u32 = 0x80;
/// Full-bright ("emissive") instead of lit.
pub const LL_PART_EMISSIVE_MASK: u32 = 0x100;
/// Beam connecting source and target.
pub const LL_PART_BEAM_MASK: u32 = 0x200;
/// Particles are joined into one continuous triangle strip.
pub const LL_PART_RIBBON_MASK: u32 = 0x400;
/// System flag: the part block carries start/end glow bytes.
pub const LL_PART_DATA_GLOW: u32 = 0x10000;
/// System flag: the part block carries blend func bytes.
pub const LL_PART_DATA_BLEND: u32 = 0x20000;
/// Viewer-side only: particle belongs to a HUD attachment.
pub const LL_PART_HUD: u32 = 0x4000_0000;
/// Viewer-side only: particle is dead.
pub const LL_PART_DEAD_MASK: u32 = 0x8000_0000;

/// Source flag: accel and velocity are relative to the object rotation
/// (not implemented by the LL viewer either).
pub const LL_PART_SRC_OBJ_REL_MASK: u32 = 0x01;
/// Source flag: use the new "correct" angle parameters.
pub const LL_PART_USE_NEW_ANGLE: u32 = 0x02;

pub const LL_PART_SRC_PATTERN_DROP: u8 = 0x01;
pub const LL_PART_SRC_PATTERN_EXPLODE: u8 = 0x02;
pub const LL_PART_SRC_PATTERN_ANGLE: u8 = 0x04;
pub const LL_PART_SRC_PATTERN_ANGLE_CONE: u8 = 0x08;
pub const LL_PART_SRC_PATTERN_ANGLE_CONE_EMPTY: u8 = 0x10;

pub const LL_PART_BF_ONE: u8 = 0;
pub const LL_PART_BF_ZERO: u8 = 1;
pub const LL_PART_BF_DEST_COLOR: u8 = 2;
pub const LL_PART_BF_SOURCE_COLOR: u8 = 3;
pub const LL_PART_BF_ONE_MINUS_DEST_COLOR: u8 = 4;
pub const LL_PART_BF_ONE_MINUS_SOURCE_COLOR: u8 = 5;
pub const LL_PART_BF_UNSUPPORTED_DEST_ALPHA: u8 = 6;
pub const LL_PART_BF_SOURCE_ALPHA: u8 = 7;
pub const LL_PART_BF_UNSUPPORTED_ONE_MINUS_DEST_ALPHA: u8 = 8;
pub const LL_PART_BF_ONE_MINUS_SOURCE_ALPHA: u8 = 9;
pub const LL_PART_BF_COUNT: u8 = 10;

pub const PS_PART_DATA_GLOW_SIZE: usize = 2;
pub const PS_PART_DATA_BLEND_SIZE: usize = 2;
pub const PS_LEGACY_PART_DATA_BLOCK_SIZE: usize = 4 + 2 + 4 + 4 + 2 + 2; // 18
pub const PS_SYS_DATA_BLOCK_SIZE: usize = 68;
/// Largest `PSBlock` this viewer understands (bigger = newer, unsupported).
pub const PS_MAX_DATA_BLOCK_SIZE: usize =
    PS_SYS_DATA_BLOCK_SIZE + PS_LEGACY_PART_DATA_BLOCK_SIZE + PS_PART_DATA_BLEND_SIZE + PS_PART_DATA_GLOW_SIZE + 8; // two S32 size fields
/// Size of the legacy fixed-layout block (also used by compressed updates).
pub const PS_LEGACY_DATA_BLOCK_SIZE: usize = PS_SYS_DATA_BLOCK_SIZE + PS_LEGACY_PART_DATA_BLOCK_SIZE; // 86

/// Max particle scale accepted by the script setters (`MAX_PART_SCALE`).
pub const MAX_PART_SCALE: f32 = 4.0;
/// Hard cap on live particles in the LL viewer (`LL_MAX_PARTICLE_COUNT`).
pub const LL_MAX_PARTICLE_COUNT: usize = 8192;
/// `LLViewerPartSim::updateSimulation` clamps its frame delta to this.
pub const MAX_PARTICLE_DT: f32 = 0.1;
/// Minimum burst interval (`LLPartSysData::unpackSystem`).
pub const MIN_BURST_RATE: f32 = 0.01;

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------

/// Per-particle template parameters (`LLPartData`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartData {
    /// `LL_PART_*` flags.
    pub flags: u32,
    /// Particle lifetime in seconds.
    pub max_age: f32,
    /// Straight RGBA in [0, 1] (sRGB as sent by the simulator).
    pub start_color: [f32; 4],
    pub end_color: [f32; 4],
    pub start_scale: Vec2,
    pub end_scale: Vec2,
    pub start_glow: f32,
    pub end_glow: f32,
    /// `LL_PART_BF_*`.
    pub blend_func_source: u8,
    pub blend_func_dest: u8,
}

impl Default for PartData {
    /// The template set by the `LLPartSysData` constructor.
    fn default() -> Self {
        Self {
            flags: 0,
            max_age: 10.0,
            start_color: [1.0; 4],
            end_color: [1.0; 4],
            start_scale: Vec2::ONE,
            end_scale: Vec2::ONE,
            start_glow: 0.0,
            end_glow: 0.0,
            blend_func_source: LL_PART_BF_SOURCE_ALPHA,
            blend_func_dest: LL_PART_BF_ONE_MINUS_SOURCE_ALPHA,
        }
    }
}

impl PartData {
    pub fn has_glow(&self) -> bool {
        self.start_glow > 0.0 || self.end_glow > 0.0
    }

    pub fn has_blend_func(&self) -> bool {
        self.blend_func_source != LL_PART_BF_SOURCE_ALPHA || self.blend_func_dest != LL_PART_BF_ONE_MINUS_SOURCE_ALPHA
    }

    /// `LLPartData::validBlendFunc`.
    pub fn valid_blend_func(func: u8) -> bool {
        func < LL_PART_BF_COUNT && func != LL_PART_BF_UNSUPPORTED_DEST_ALPHA && func != LL_PART_BF_UNSUPPORTED_ONE_MINUS_DEST_ALPHA
    }

    /// `LLPartData::unpackLegacy` (18 bytes).
    fn unpack_legacy(&mut self, r: &mut Reader<'_>) -> Option<()> {
        self.flags = r.u32()?;
        self.max_age = r.ufixed16(8)?;
        self.start_color = r.color4u()?;
        self.end_color = r.color4u()?;
        let sx = r.ufixed8(5)?;
        let sy = r.ufixed8(5)?;
        let ex = r.ufixed8(5)?;
        let ey = r.ufixed8(5)?;
        self.start_scale = Vec2::new(sx, sy);
        self.end_scale = Vec2::new(ex, ey);
        self.start_glow = 0.0;
        self.end_glow = 0.0;
        self.blend_func_source = LL_PART_BF_SOURCE_ALPHA;
        self.blend_func_dest = LL_PART_BF_ONE_MINUS_SOURCE_ALPHA;
        Some(())
    }

    /// `LLPartData::unpack`: S32 size, legacy block, optional glow / blend.
    fn unpack(&mut self, r: &mut Reader<'_>) -> Option<()> {
        let mut size = i64::from(r.i32()?);
        self.unpack_legacy(r)?;
        size -= PS_LEGACY_PART_DATA_BLOCK_SIZE as i64;

        if self.flags & LL_PART_DATA_GLOW != 0 {
            if size < PS_PART_DATA_GLOW_SIZE as i64 {
                return None;
            }
            self.start_glow = f32::from(r.u8()?) / 255.0;
            self.end_glow = f32::from(r.u8()?) / 255.0;
            size -= PS_PART_DATA_GLOW_SIZE as i64;
        }

        if self.flags & LL_PART_DATA_BLEND != 0 {
            if size < PS_PART_DATA_BLEND_SIZE as i64 {
                return None;
            }
            self.blend_func_source = r.u8()?;
            self.blend_func_dest = r.u8()?;
            size -= PS_PART_DATA_BLEND_SIZE as i64;
        }

        // Leftover bytes are unrecognized parameters: LL refuses to show a
        // system it can't display properly.
        if size > 0 {
            return None;
        }
        Some(())
    }
}

/// Particle source parameters (`LLPartSysData`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartSysData {
    pub crc: u32,
    /// `LL_PART_SRC_OBJ_REL_MASK` / `LL_PART_USE_NEW_ANGLE`.
    pub flags: u32,
    /// `LL_PART_SRC_PATTERN_*`.
    pub pattern: u8,
    /// Source lifetime in seconds (0 = forever).
    pub max_age: f32,
    /// Age the source already had when this update was sent.
    pub start_age: f32,
    /// Radians.
    pub inner_angle: f32,
    /// Radians.
    pub outer_angle: f32,
    /// Seconds between bursts (>= [`MIN_BURST_RATE`] once parsed).
    pub burst_rate: f32,
    pub burst_part_count: u8,
    pub burst_radius: f32,
    pub burst_speed_min: f32,
    pub burst_speed_max: f32,
    /// Angular velocity of the emission axis (rad/s), a.k.a. omega.
    pub angular_velocity: Vec3,
    pub part_accel: Vec3,
    /// Texture of the particles (nil = default particle image).
    pub part_image_id: Uuid,
    pub target_id: Uuid,
    /// Template for the emitted particles.
    pub part: PartData,
}

impl Default for PartSysData {
    /// Values set by the `LLPartSysData` constructor.
    fn default() -> Self {
        Self {
            crc: 0,
            flags: 0,
            pattern: LL_PART_SRC_PATTERN_DROP,
            max_age: 0.0,
            start_age: 0.0,
            inner_angle: 0.0,
            outer_angle: 0.0,
            burst_rate: 0.1,
            burst_part_count: 1,
            burst_radius: 0.0,
            burst_speed_min: 1.0,
            burst_speed_max: 1.0,
            angular_velocity: Vec3::ZERO,
            part_accel: Vec3::ZERO,
            part_image_id: Uuid::nil(),
            target_id: Uuid::nil(),
            part: PartData::default(),
        }
    }
}

impl PartSysData {
    /// Same as the free function [`parse`].
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        parse(bytes)
    }

    /// `LLPartSysData::isLegacyCompatible`.
    pub fn is_legacy_compatible(&self) -> bool {
        !self.part.has_glow() && !self.part.has_blend_func()
    }

    /// `LLPartSysData::unpackSystem` (68 bytes).
    fn unpack_system(&mut self, r: &mut Reader<'_>) -> Option<()> {
        self.crc = r.u32()?;
        self.flags = r.u32()?;
        self.pattern = r.u8()?;
        self.max_age = r.ufixed16(8)?;
        self.start_age = r.ufixed16(8)?;
        self.inner_angle = r.ufixed8(5)?;
        self.outer_angle = r.ufixed8(5)?;
        self.burst_rate = r.ufixed16(8)?.max(MIN_BURST_RATE);
        self.burst_radius = r.ufixed16(8)?;
        self.burst_speed_min = r.ufixed16(8)?;
        self.burst_speed_max = r.ufixed16(8)?;
        self.burst_part_count = r.u8()?;
        self.angular_velocity = Vec3::new(r.sfixed16_8_7()?, r.sfixed16_8_7()?, r.sfixed16_8_7()?);
        self.part_accel = Vec3::new(r.sfixed16_8_7()?, r.sfixed16_8_7()?, r.sfixed16_8_7()?);
        self.part_image_id = r.uuid()?;
        self.target_id = r.uuid()?;
        Some(())
    }
}

/// Parse an object's `PSBlock` (full `ObjectUpdate`) or the 86-byte legacy
/// block of a compressed update.
///
/// Returns `None` when there is no particle system (`LLPartSysData::isNullPS`:
/// empty block, CRC 0, oversized/unknown layout) or when the block can't be
/// decoded (`unpackBlock` failure, truncation). In both cases the LL viewer
/// kills the object's existing source.
pub fn parse(bytes: &[u8]) -> Option<PartSysData> {
    let size = bytes.len();
    // isNullPS
    if size == 0 || size > PS_MAX_DATA_BLOCK_SIZE {
        return None;
    }
    let mut r = Reader::new(bytes);
    if size > PS_LEGACY_DATA_BLOCK_SIZE {
        // Non-legacy systems pack a size before the CRC.
        let sys_size = r.i32()?;
        if sys_size > PS_SYS_DATA_BLOCK_SIZE as i32 {
            return None;
        }
    }
    if r.u32()? == 0 {
        return None;
    }

    // unpackBlock
    let mut data = PartSysData::default();
    let mut r = Reader::new(bytes);
    if size == PS_LEGACY_DATA_BLOCK_SIZE {
        data.unpack_system(&mut r)?;
        data.part.unpack_legacy(&mut r)?;
    } else {
        // LLPartSysData::unpack: an unexpected system block size means a
        // format this viewer doesn't know.
        let sys_size = r.i32()?;
        if sys_size != PS_SYS_DATA_BLOCK_SIZE as i32 {
            return None;
        }
        data.unpack_system(&mut r)?;
        data.part.unpack(&mut r)?;
    }
    Some(data)
}

/// Little-endian bounded reader (`LLDataPackerBinaryBuffer`).
struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0 }
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let end = self.p.checked_add(N)?;
        let s = self.d.get(self.p..end)?;
        self.p = end;
        s.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take()?))
    }

    fn uuid(&mut self) -> Option<Uuid> {
        Some(Uuid::from_bytes(self.take()?))
    }

    fn color4u(&mut self) -> Option<[f32; 4]> {
        let c: [u8; 4] = self.take()?;
        Some(c.map(|v| f32::from(v) / 255.0))
    }

    /// `unpackFixed(.., false, int_bits, frac_bits)` with int+frac <= 8.
    fn ufixed8(&mut self, frac_bits: u32) -> Option<f32> {
        Some(f32::from(self.u8()?) / (1u32 << frac_bits) as f32)
    }

    /// `unpackFixed(.., false, int_bits, frac_bits)` with 8 < int+frac <= 16.
    fn ufixed16(&mut self, frac_bits: u32) -> Option<f32> {
        Some(f32::from(self.u16()?) / (1u32 << frac_bits) as f32)
    }

    /// `unpackFixed(.., true, 8, 7)`: 16 bits, offset by 2^8.
    fn sfixed16_8_7(&mut self) -> Option<f32> {
        Some(f32::from(self.u16()?) / 128.0 - 256.0)
    }
}

// ---------------------------------------------------------------------------
// Simulation
// ---------------------------------------------------------------------------

/// Per-frame state of the emitting object, supplied by the viewer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceContext {
    /// Render position of the source object (region/agent space).
    pub pos: Vec3,
    /// Render rotation of the source object.
    pub rot: Quat,
    /// Velocity of the source object. LL does not inherit it into particles;
    /// kept for callers / future use.
    pub vel: Vec3,
    /// Render position of the target object, if it is known. `None` makes
    /// the source its own target (as LL does when the target is missing).
    pub target: Option<Vec3>,
    /// Uniform wind for [`ParticleSource::update`]. The viewer uses
    /// [`ParticleSource::update_with_wind`] to sample each particle instead.
    pub wind: Vec3,
    /// How the source's bursts are thinned this frame ([`ParticleSim`]).
    pub throttle: Throttle,
}

impl Default for SourceContext {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            vel: Vec3::ZERO,
            target: None,
            wind: Vec3::ZERO,
            throttle: Throttle::default(),
        }
    }
}

/// How a source's bursts are thinned this frame, from [`ParticleSim`], and
/// the camera the distance is measured from. The default keeps every
/// particle: no limit near, no camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throttle {
    /// LLViewerPartSim::getBurstRate: the share of each burst that is made,
    /// the same for every source.
    pub burst_rate: f32,
    /// LLViewerPartSim::getRefRate (`sParticleAdaptiveRate`): how fast a far
    /// source loses its particles.
    pub ref_rate: f32,
    /// The camera's position and LLViewerCamera::getPixelMeterRatio (pixels
    /// per metre at 1 m, at the default field of view). `None`: no throttle
    /// by distance.
    pub camera: Option<(Vec3, f32)>,
    /// Aurora's second camera, while its window shows our avatar, as
    /// `camera`: its own picture's height and field of view. It draws the
    /// same particles, so a source keeps what the more generous of the two
    /// views allows (the Second Life viewer has only one camera).
    pub second: Option<(Vec3, f32)>,
}

impl Default for Throttle {
    fn default() -> Self {
        Self {
            burst_rate: 1.0,
            ref_rate: ParticleSim::START_ADAPTIVE_RATE,
            camera: None,
            second: None,
        }
    }
}

/// The particle limit shared between every source, as LLViewerPartSim shares
/// it (updateSimulation and updatePartBurstRate,
/// indra/newview/llviewerpartsim.cpp, originally LGPL 2.1; the same in
/// Firestorm and Alchemy). The sources are walked from a random one, in a
/// random direction, so that none always gets the free places first; and as
/// the count nears the limit, every source makes the same share of its
/// bursts, the far ones less. Without it, a busy place gave the limit to the
/// same emitters frame after frame, and an aura or a tip jar's hearts could
/// get nothing at all (#4558).
#[derive(Debug, Clone)]
pub struct ParticleSim {
    burst_rate: f32,
    adaptive_rate: f32,
    frame: u32,
    rng: Rng,
}

impl Default for ParticleSim {
    fn default() -> Self {
        Self::new(0x5041_5254_5349_4d00)
    }
}

impl ParticleSim {
    /// `sParticleBurstRate`'s start value.
    pub const START_BURST_RATE: f32 = 0.5;
    /// `sParticleAdaptiveRate`'s start value.
    pub const START_ADAPTIVE_RATE: f32 = 0.0625;

    pub fn new(seed: u64) -> Self {
        Self {
            burst_rate: Self::START_BURST_RATE,
            adaptive_rate: Self::START_ADAPTIVE_RATE,
            frame: 0,
            rng: Rng::new(seed),
        }
    }

    /// This frame's walk over `count` sources, each index once: from a
    /// random one, forward or backward at random (the start of
    /// LLViewerPartSim::updateSimulation).
    pub fn walk(&mut self, count: usize) -> impl Iterator<Item = usize> + use<> {
        let start = ((self.rng.frand() * count as f32) as usize).min(count.saturating_sub(1));
        let back = self.rng.frand() > 0.5;
        (0..count).map(move |k| if back { (start + count - k) % count } else { (start + k) % count })
    }

    /// What the sources read this frame.
    pub fn throttle(&self, camera: Option<(Vec3, f32)>, second: Option<(Vec3, f32)>) -> Throttle {
        Throttle {
            burst_rate: self.burst_rate,
            ref_rate: self.adaptive_rate,
            camera,
            second,
        }
    }

    pub fn burst_rate(&self) -> f32 {
        self.burst_rate
    }

    pub fn adaptive_rate(&self) -> f32 {
        self.adaptive_rate
    }

    /// The end of LLViewerPartSim::updateSimulation, once a frame, with the
    /// particles then alive and the limit: every 16th frame, the adaptive
    /// rate doubles near the limit and halves well under it, and the share
    /// of the bursts moves halfway towards the one that keeps the count at
    /// 90 % of the limit (updatePartBurstRate).
    ///
    /// One difference: updatePartBurstRate sets the share to zero once
    /// 8 192 particles are alive (MAX_PART_COUNT), and from there it climbs
    /// back by a ten-millionth, then a few hundredths, every 16 frames:
    /// nearly every particle of the place went out for the lifetime of the
    /// last ones and a few seconds more. Its default limit (4 096) rarely
    /// meets it; Aurora's highest presets set 8 192, where a busy place met
    /// it again and again. The share follows the same rule there as below
    /// it, and the budget the sources share (`max` less the particles
    /// alive) is what never lets the count pass the limit.
    pub fn end_frame(&mut self, count: usize, max: usize) {
        let frame = self.frame;
        self.frame = self.frame.wrapping_add(1);
        if !frame.is_multiple_of(16) {
            return;
        }
        let (count_f, max_f) = (count as f32, max as f32);
        if count_f > max_f * 0.875 && self.adaptive_rate < 2.0 {
            self.adaptive_rate *= 2.0;
        } else if count_f < max_f * 0.5 && self.adaptive_rate > 0.031_25 {
            self.adaptive_rate *= 0.5;
        }
        if count > 0 {
            if self.burst_rate > 0.000_000_1 {
                // the particles the sources would make at a full share
                let total = count_f / self.burst_rate;
                let new_rate = (0.9 * max_f / total).clamp(0.0, 1.0);
                let threshold = (0.1 * new_rate.max(self.burst_rate)).min(0.1);
                let delta = (new_rate - self.burst_rate).clamp(-threshold, threshold);
                self.burst_rate = (self.burst_rate + 0.5 * delta).clamp(0.0, 1.0);
            } else {
                self.burst_rate += 0.000_000_1;
            }
        } else {
            // no clamp, as LL: the next frame with particles brings it back
            self.burst_rate += 0.001_25;
        }
    }
}

/// One live particle (`LLViewerPart`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// Image at emission time. Later changes apply only to new particles.
    pub texture: Uuid,
    pub pos: Vec3,
    /// Ribbons: position of the neighbouring segment end towards the source
    /// (LL's `mParent`, the next-newer particle of the chain); the source
    /// position for the newest particle of a source that still emits; own
    /// `pos` when there is no neighbour (the source stopped, or was
    /// replaced by a restart) or the particle is not a ribbon.
    pub prev_pos: Vec3,
    pub vel: Vec3,
    pub accel: Vec3,
    pub size: Vec2,
    /// Straight (non-premultiplied) RGBA, sRGB-space as in SL.
    pub color: [f32; 4],
    /// Glow in [0, 1], quantized to 1/255 like LL's `mGlow`.
    pub glow: f32,
    pub age: f32,
    pub max_age: f32,
    /// `LL_PART_*` flags (emissive, ribbon, follow velocity, ...).
    pub flags: u32,
    pub blend_src: u8,
    pub blend_dst: u8,
    /// Ribbons: width axis of this segment end (source Z axis at spawn; zero
    /// for the first particle of a chain, as in LL).
    pub axis: Vec3,
    /// Ribbons: width axis at `prev_pos`.
    pub prev_axis: Vec3,
    /// Ribbons: width (x scale) at `prev_pos`.
    pub prev_width: f32,
    /// Ribbons: color at `prev_pos` (start color when there is no parent).
    pub prev_color: [f32; 4],
    /// Ribbons: glow at `prev_pos`.
    pub prev_glow: f32,

    start_color: [f32; 4],
    end_color: [f32; 4],
    start_scale: Vec2,
    end_scale: Vec2,
    start_glow: f32,
    end_glow: f32,
    /// Offset from the source for `LL_PART_FOLLOW_SRC_MASK`.
    pos_offset: Vec3,
    /// LL `mChild != NULL`: linked to the previous (older) particle in the
    /// vector.
    chained: bool,
}

impl Particle {
    pub fn is_ribbon(&self) -> bool {
        self.flags & LL_PART_RIBBON_MASK != 0
    }

    pub fn is_emissive(&self) -> bool {
        self.flags & LL_PART_EMISSIVE_MASK != 0
    }

    /// Normalized age in [0, 1].
    pub fn age_frac(&self) -> f32 {
        if self.max_age > 0.0 {
            (self.age / self.max_age).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Small deterministic PRNG (xorshift64*, seeded through splitmix64).
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Rng(if z == 0 { 0x2545_F491_4F6C_DD1D } else { z })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// `ll_frand()`: uniform in [0, 1).
    fn frand(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// LL stores glow in a U8 (`ll_round(glow * 255)`).
fn quantize_glow(g: f32) -> f32 {
    if g.is_finite() {
        (g * 255.0).round().clamp(0.0, 255.0) / 255.0
    } else {
        0.0
    }
}

/// `LLViewerPartSim::put` rejects particles beyond this squared distance.
const MAX_PART_POS_MAG2: f32 = 1_000_000.0 * 1_000_000.0;

/// What the particles of an earlier life of a source still read from it.
/// LLViewerObject::unpackParticleSource (indra/newview/llviewerobject.cpp,
/// originally LGPL 2.1) replaces a dead source with a new
/// LLViewerPartSourceScript, and the particles of the dead one keep their
/// pointer to it (LLViewerPart::mPartSourcep): its place and its target no
/// longer move, and its object is gone (LLViewerPartSourceScript::setDead,
/// indra/newview/llviewerpartsource.cpp).
#[derive(Debug, Clone, Copy)]
struct PastLife {
    /// Its particles still alive. The lives come in order in `particles`,
    /// the oldest first, before the particles of the current life.
    count: usize,
    pos: Vec3,
    target_pos: Vec3,
}

/// Names the life of each particle, walked in order: its place in `past`, or
/// `None` for the current life. A life's count is read as the walk enters
/// it, so the caller may take away the particles already walked.
struct LifeWalk {
    life: usize,
    left: usize,
}

impl LifeWalk {
    fn new(past: &[PastLife]) -> Self {
        Self {
            life: 0,
            left: past.first().map_or(0, |l| l.count),
        }
    }

    fn step(&mut self, past: &[PastLife]) -> Option<usize> {
        while self.left == 0 && self.life < past.len() {
            self.life += 1;
            self.left = past.get(self.life).map_or(0, |l| l.count);
        }
        if self.life < past.len() {
            self.left -= 1;
            Some(self.life)
        } else {
            None
        }
    }
}

/// A scripted particle source and its live particles
/// (`LLViewerPartSourceScript` + the particles it owns).
#[derive(Debug, Clone)]
pub struct ParticleSource {
    data: PartSysData,
    particles: Vec<Particle>,
    /// The earlier lives of the source that still have particles out.
    past: Vec<PastLife>,
    rng: Rng,
    /// Emission-axis rotation accumulated from `angular_velocity`.
    rotation: Quat,
    last_update_time: f32,
    last_part_time: f32,
    /// Source no longer emits (max age reached or stopped). Particles live on.
    source_dead: bool,
    /// LL `mLastPart != NULL`: the newest spawned particle is still alive
    /// (it is then the last element of `particles`).
    has_last_part: bool,
    pos: Vec3,
    rot: Quat,
    target_pos: Vec3,
    /// Context has been received at least once.
    have_pos: bool,
}

impl ParticleSource {
    pub fn new(data: PartSysData, seed: u64) -> Self {
        Self {
            data,
            particles: Vec::new(),
            past: Vec::new(),
            rng: Rng::new(seed),
            rotation: Quat::IDENTITY,
            last_update_time: 0.0,
            last_part_time: 0.0,
            source_dead: false,
            has_last_part: false,
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            target_pos: Vec3::ZERO,
            have_pos: false,
        }
    }

    /// Apply new parameters from an object update, keeping live particles
    /// (`LLViewerPartSourceScript::unpackPSS` on an existing source).
    ///
    /// Like LL, the source clock restarts when the new system has a max age
    /// and its max age or start age changed. A source that was dead (expired
    /// or [`stop`](Self::stop)ped) is restarted as a fresh one, as LL
    /// replaces a dead source with a new `LLViewerPartSourceScript`
    /// (LLViewerObject::unpackParticleSource): the particles already out
    /// stay with the dead one, where it was left ([`PastLife`]).
    pub fn set_data(&mut self, data: PartSysData) {
        if self.source_dead {
            let count = self.particles.len().saturating_sub(self.earlier());
            if count > 0 {
                self.past.push(PastLife {
                    count,
                    pos: self.pos,
                    target_pos: self.target_pos,
                });
            }
            self.source_dead = false;
            self.last_update_time = 0.0;
            self.last_part_time = 0.0;
            self.rotation = Quat::IDENTITY;
            self.has_last_part = false;
        } else if data.max_age != 0.0 && (self.data.max_age != data.max_age || self.data.start_age != data.start_age) {
            self.last_update_time = 0.0;
            self.last_part_time = 0.0;
        }
        self.data = data;
    }

    /// Stop emitting; existing particles live out their lifetime
    /// (`LLViewerObject::deleteParticleSource` / `setDead`).
    pub fn stop(&mut self) {
        self.source_dead = true;
    }

    /// Remove every live particle at once (e.g. owner muted).
    pub fn clear_particles(&mut self) {
        self.particles.clear();
        self.past.clear();
        self.has_last_part = false;
    }

    /// How many particles, the first of `particles`, are of earlier lives.
    fn earlier(&self) -> usize {
        self.past.iter().map(|l| l.count).sum()
    }

    /// The origin of the positions moved: the source and its particles keep
    /// their place in the world. Port of LLViewerPartSim::shift and
    /// LLViewerPartGroup::shift (indra/newview/llviewerpartsim.cpp,
    /// originally LGPL 2.1), called by LLWorld::shiftRegions.
    pub fn shift(&mut self, offset: Vec3) {
        self.pos += offset;
        self.target_pos += offset;
        for l in &mut self.past {
            l.pos += offset;
            l.target_pos += offset;
        }
        for p in &mut self.particles {
            p.pos += offset;
            p.prev_pos += offset;
        }
    }

    /// The particles `gone` names by their place leave at once, a ribbon's
    /// chain patched as when they expire (`update_particles`): those of a
    /// region that left the world (LLViewerPartSim::cleanupRegion,
    /// indra/newview/llviewerpartsim.cpp).
    pub fn remove_particles(&mut self, gone: impl Fn(Vec3) -> bool) {
        let n = self.particles.len();
        let mut w = 0;
        let mut removed_prev: Option<bool> = None;
        let mut walk = LifeWalk::new(&self.past);
        for r in 0..n {
            let mut p = self.particles[r];
            let life = walk.step(&self.past);
            if let Some(c) = removed_prev
                && p.chained
            {
                p.chained = c;
            }
            if gone(p.pos) {
                removed_prev = Some(p.chained);
                if let Some(l) = life.and_then(|l| self.past.get_mut(l)) {
                    l.count = l.count.saturating_sub(1);
                }
                if r + 1 == n {
                    self.has_last_part = false;
                }
            } else {
                self.particles[w] = p;
                w += 1;
                removed_prev = None;
            }
        }
        self.particles.truncate(w);
        self.past.retain(|l| l.count > 0);
    }

    /// Advance by `dt` seconds (clamped to [`MAX_PARTICLE_DT`] like
    /// `LLViewerPartSim::updateSimulation`): emit bursts, simulate existing
    /// particles and drop expired ones. Each spawned particle decrements
    /// `budget`; nothing is spawned once it reaches 0.
    pub fn update(&mut self, dt: f32, ctx: &SourceContext, budget: &mut usize) {
        self.update_with_wind(dt, ctx, budget, |_| ctx.wind);
    }

    /// Advance with world-space wind sampled at each wind-enabled particle,
    /// including particles that outlive their source. Port of
    /// LLViewerPartGroup::updateParticles (indra/newview/llviewerpartsim.cpp,
    /// originally LGPL 2.1).
    pub fn update_with_wind(&mut self, dt: f32, ctx: &SourceContext, budget: &mut usize, wind: impl Fn(Vec3) -> Vec3) {
        let dt = if dt.is_finite() { dt.clamp(0.0, MAX_PARTICLE_DT) } else { 0.0 };
        if !self.source_dead {
            self.update_source(dt, ctx, budget);
        }
        self.update_particles(dt, wind);
        self.link_ribbons();
    }

    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    /// Particle texture (`part_image_id`; nil = default particle image).
    pub fn texture(&self) -> Uuid {
        self.data.part_image_id
    }

    pub fn data(&self) -> &PartSysData {
        &self.data
    }

    /// The source still emits (not expired, not stopped).
    pub fn is_emitting(&self) -> bool {
        !self.source_dead
    }

    /// Source max age elapsed (or stopped) and no live particles remain.
    pub fn is_dead(&self) -> bool {
        self.source_dead && self.particles.is_empty()
    }

    /// `LLViewerPartSourceScript::update`.
    fn update_source(&mut self, dt: f32, ctx: &SourceContext, budget: &mut usize) {
        let old_update_time = self.last_update_time;
        self.last_update_time += dt;
        let mut dt_update = self.last_update_time - self.last_part_time;

        if ctx.pos.is_finite() {
            self.pos = ctx.pos;
            self.have_pos = true;
        }
        let rot = ctx.rot.normalize();
        self.rot = if rot.is_finite() { rot } else { Quat::IDENTITY };
        self.target_pos = match ctx.target {
            Some(t) if t.is_finite() => t,
            _ => self.pos,
        };

        let sd = &self.data;
        if sd.max_age != 0.0 && sd.start_age + self.last_update_time + dt_update > sd.max_age {
            // Outlived its max age.
            self.source_dead = true;
            return;
        }
        if !self.have_pos {
            return;
        }

        let mut first_run = old_update_time <= 0.0;
        // Guard against hand-built data: unpack already clamps this.
        let burst_rate = self.data.burst_rate.max(MIN_BURST_RATE);
        let max_time = (10.0 * burst_rate).max(1.0);
        dt_update = dt_update.min(max_time);

        while dt_update > burst_rate || first_run {
            first_run = false;

            // Rotate the emission axis by the angular velocity.
            let av = self.data.angular_velocity;
            let av_mag = av.length();
            if av_mag != 0.0 && av_mag.is_finite() {
                let dquat = Quat::from_axis_angle(av / av_mag, dt * av_mag);
                self.rotation = (dquat * self.rotation).normalize();
            } else {
                self.rotation = Quat::IDENTITY;
            }

            if *budget == 0 {
                // Above the particle limit: give up for this frame.
                self.last_part_time = self.last_update_time;
                break;
            }

            let Some(limited_rate) = self.distance_throttle(&ctx.throttle) else {
                self.last_part_time = self.last_update_time;
                break;
            };
            // the share of the burst left out: the same for every source,
            // more for a far one
            let skip = (1.0 - ctx.throttle.burst_rate).max(limited_rate);
            for _ in 0..self.data.burst_part_count {
                if *budget == 0 {
                    break;
                }
                // (no draw when nothing is left out: the same particles as
                // before the throttle, for the same seed)
                if skip > 0.0 && self.rng.frand() < skip {
                    continue;
                }
                if self.spawn() {
                    *budget -= 1;
                }
            }

            self.last_part_time = self.last_update_time;
            dt_update -= burst_rate;
        }
    }

    /// The share of a burst a source loses to its distance from the camera
    /// (`limited_rate` of LLViewerPartSourceScript::update), or `None` when
    /// the burst is not made at all: its particles would be under a pixel
    /// even 25 cm from the camera, or would die before a camera coming at
    /// them could see them. Within `max_dist` of the camera the particles
    /// cover a pixel or more and lose nothing; beyond it, the faster the
    /// adaptive rate (the nearer the limit), the more a source loses.
    /// Aurora's second camera draws the same particles: with it, the view
    /// that keeps more of the burst decides.
    fn distance_throttle(&self, throttle: &Throttle) -> Option<f32> {
        let Some(main) = throttle.camera else {
            return Some(0.0);
        };
        let pd = &self.data.part;
        let (s, e) = (pd.start_scale, pd.end_scale);
        // the greatest length the shortest side of a particle is expected
        // to have
        let max_short_side = s.x.min(s.y).max(e.x.min(e.y)).max(((s.x + e.x) / 2.0).min((s.y + e.y) / 2.0));
        let view = |(eye, pixel_meter_ratio): (Vec3, f32)| {
            let max_dist = max_short_side * pixel_meter_ratio;
            if max_dist.is_nan() || max_dist < 0.25 {
                return None;
            }
            let beyond = self.pos.distance(eye) - max_dist;
            if beyond > 0.0 {
                let travel = throttle.ref_rate.min(1.0);
                if beyond * travel > pd.max_age - 0.2 {
                    return None;
                }
                return Some(beyond * travel / pd.max_age);
            }
            Some(0.0)
        };
        match (view(main), throttle.second.and_then(view)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Create one particle (inner loop of `LLViewerPartSourceScript::update`).
    fn spawn(&mut self) -> bool {
        let sd = self.data;
        let pd = sd.part;
        let flags = pd.flags;

        let chained = flags & LL_PART_RIBBON_MASK != 0 && self.has_last_part;
        let axis = if chained { self.rot * Vec3::Z } else { Vec3::ZERO };

        let mut pos = self.pos;
        let mut vel = Vec3::ZERO;
        if sd.pattern & LL_PART_SRC_PATTERN_DROP != 0 {
            // At the source, no velocity.
        } else if sd.pattern & LL_PART_SRC_PATTERN_EXPLODE != 0 {
            let dir = self.random_direction();
            pos += sd.burst_radius * dir;
            let speed = sd.burst_speed_min + self.rng.frand() * (sd.burst_speed_max - sd.burst_speed_min);
            vel = dir * speed;
        } else if sd.pattern & (LL_PART_SRC_PATTERN_ANGLE | LL_PART_SRC_PATTERN_ANGLE_CONE) != 0 {
            let inner = sd.inner_angle;
            let outer = sd.outer_angle;
            // Random angle between inner and outer, on a random side.
            let mut angle = inner + self.rng.frand() * (outer - inner);
            if self.rng.frand() < 0.5 {
                angle = -angle;
            }
            // Both patterns rotate around the x axis first...
            let mut dir = Quat::from_rotation_x(angle) * Vec3::Z;
            // ...cones then spin around z.
            if sd.pattern & LL_PART_SRC_PATTERN_ANGLE_CONE != 0 {
                dir = Quat::from_rotation_z(self.rng.frand() * 4.0 * std::f32::consts::PI) * dir;
            }
            if sd.flags & LL_PART_USE_NEW_ANGLE == 0 {
                // Deprecated angle convention.
                dir = Quat::from_rotation_x(outer) * dir;
            }
            dir = self.rot * dir;
            dir = self.rotation * dir;
            pos += sd.burst_radius * dir;
            let speed = sd.burst_speed_min + self.rng.frand() * (sd.burst_speed_max - sd.burst_speed_min);
            vel = dir * speed;
        }
        // Unknown patterns (incl. ANGLE_CONE_EMPTY, which LL never
        // implemented): at the source, no velocity.

        if flags & (LL_PART_FOLLOW_SRC_MASK | LL_PART_TARGET_LINEAR_MASK) != 0 {
            // SVC-193, VWR-717: LL zeroes the radius after the first spawn.
            self.data.burst_radius = 0.0;
        }

        // LLViewerPartSim::addPart / put: drop out-of-range particles.
        if !pos.is_finite() || pos.length_squared() > MAX_PART_POS_MAG2 || !vel.is_finite() {
            return false;
        }

        self.particles.push(Particle {
            // LLViewerPartSourceScript::update passes mImagep to each new part.
            texture: sd.part_image_id,
            pos,
            prev_pos: pos,
            vel,
            accel: sd.part_accel,
            size: pd.start_scale,
            color: pd.start_color,
            glow: quantize_glow(pd.start_glow),
            age: 0.0,
            max_age: pd.max_age,
            flags,
            blend_src: pd.blend_func_source,
            blend_dst: pd.blend_func_dest,
            axis,
            prev_axis: axis,
            prev_width: pd.start_scale.x,
            prev_color: pd.start_color,
            prev_glow: quantize_glow(pd.start_glow),
            start_color: pd.start_color,
            end_color: pd.end_color,
            start_scale: pd.start_scale,
            end_scale: pd.end_scale,
            start_glow: pd.start_glow,
            end_glow: pd.end_glow,
            pos_offset: Vec3::ZERO,
            chained,
        });
        self.has_last_part = true;
        true
    }

    /// Uniform random unit vector by rejection sampling (EXPLODE pattern).
    fn random_direction(&mut self) -> Vec3 {
        for _ in 0..64 {
            let v = Vec3::new(
                self.rng.frand() * 2.0 - 1.0,
                self.rng.frand() * 2.0 - 1.0,
                self.rng.frand() * 2.0 - 1.0,
            );
            let mvs = v.length_squared();
            if (0.01..=1.0).contains(&mvs) {
                return v / mvs.sqrt();
            }
        }
        Vec3::Z
    }

    /// `LLViewerPartGroup::updateParticles` for this source's particles.
    /// Order-preserving in-place compaction keeps the ribbon chain in spawn
    /// order without allocating.
    fn update_particles(&mut self, dt: f32, wind: impl Fn(Vec3) -> Vec3) {
        let n = self.particles.len();
        let mut w = 0;
        // `Some(chained)` when the previous element was removed.
        let mut removed_prev: Option<bool> = None;
        let mut walk = LifeWalk::new(&self.past);

        for r in 0..n {
            let mut p = self.particles[r];
            // The source the particle reads is its own (mPartSourcep): the
            // one of an earlier life stays where it was left.
            let life = walk.step(&self.past);
            let (src_pos, target) = match life.and_then(|l| self.past.get(l)) {
                Some(l) => (l.pos, l.target_pos),
                None => (self.pos, self.target_pos),
            };

            // Patch up holes in the ribbon (~LLViewerPart).
            if let Some(c) = removed_prev
                && p.chained
            {
                p.chained = c;
            }

            let cur_time = p.age + dt;
            let frac = if p.max_age > 0.0 { cur_time / p.max_age } else { 1.0 };

            if p.flags & LL_PART_FOLLOW_SRC_MASK != 0 {
                p.pos = src_pos + p.pos_offset;
            }

            if p.flags & LL_PART_WIND_MASK != 0 {
                let sampled = wind(p.pos);
                let wind = if sampled.is_finite() { sampled } else { Vec3::ZERO };
                p.vel *= 1.0 - 0.1 * dt;
                p.vel += 0.1 * dt * wind;
            }

            if p.flags & LL_PART_TARGET_POS_MASK != 0 {
                let remaining = p.max_age - p.age;
                if remaining > 0.0 {
                    let step = (dt / remaining).clamp(0.0, 0.1) * 5.0;
                    let delta = (target - p.pos) / remaining;
                    p.vel = p.vel * (1.0 - step) + step * delta;
                }
            }

            if p.flags & LL_PART_TARGET_LINEAR_MASK != 0 {
                let delta = target - src_pos;
                p.pos = src_pos + frac * delta;
                p.vel = delta;
            } else {
                p.pos += dt * p.vel;
                p.pos += 0.5 * dt * dt * p.accel;
                p.vel += p.accel * dt;
            }

            if p.flags & LL_PART_BOUNCE_MASK != 0 {
                // LL only checks against the source height.
                let dz = p.pos.z - src_pos.z;
                if dz < 0.0 {
                    p.pos.z += -2.0 * dz;
                    p.vel.z *= -0.75;
                }
            }

            if p.flags & LL_PART_FOLLOW_SRC_MASK != 0 {
                p.pos_offset = p.pos - src_pos;
            }

            if p.flags & LL_PART_INTERP_COLOR_MASK != 0 {
                p.color = lerp4(p.start_color, p.end_color, frac);
            }

            if p.flags & LL_PART_INTERP_SCALE_MASK != 0 {
                p.size = p.start_scale * (1.0 - frac) + frac * p.end_scale;
            }

            p.glow = quantize_glow(p.start_glow + (p.end_glow - p.start_glow) * frac);
            p.age = cur_time;

            // (NaN max age from hand-built data counts as expired.)
            let alive = p.age <= p.max_age && p.pos.is_finite() && p.vel.is_finite() && p.pos.length_squared() <= MAX_PART_POS_MAG2;
            if alive {
                self.particles[w] = p;
                w += 1;
                removed_prev = None;
            } else {
                removed_prev = Some(p.chained);
                if let Some(l) = life.and_then(|l| self.past.get_mut(l)) {
                    l.count = l.count.saturating_sub(1);
                }
                if r + 1 == n {
                    // The newest particle died: next spawn starts a new chain.
                    self.has_last_part = false;
                }
            }
        }
        self.particles.truncate(w);
        self.past.retain(|l| l.count > 0);
    }

    /// Fill the `prev_*` fields from the ribbon chain (what
    /// `LLVOPartGroup::getGeometry` reads through `mParent`).
    fn link_ribbons(&mut self) {
        let n = self.particles.len();
        let src_alive = !self.source_dead && self.have_pos;
        let src_pos = self.pos;
        let src_axis = self.rot * Vec3::Z;
        // The newest link of an earlier life has no parent, and its source
        // has no object any more: "no source object, no parent, nothing to
        // draw". Run to the restarted source instead, each trail left
        // behind stretched to wherever the emitter went.
        let earlier = self.earlier();
        for i in 0..n {
            let parent = self.particles.get(i + 1).filter(|q| q.chained).copied();
            let p = &mut self.particles[i];
            if p.flags & LL_PART_RIBBON_MASK == 0 {
                p.prev_pos = p.pos;
                p.prev_axis = p.axis;
                p.prev_width = p.size.x;
                p.prev_color = p.color;
                p.prev_glow = p.glow;
                continue;
            }
            match parent {
                Some(q) => {
                    p.prev_pos = q.pos;
                    p.prev_axis = q.axis;
                    p.prev_width = q.size.x;
                    p.prev_color = q.color;
                    p.prev_glow = q.glow;
                }
                None => {
                    if src_alive && i >= earlier {
                        p.prev_pos = src_pos;
                        p.prev_axis = src_axis;
                        p.prev_width = p.start_scale.x;
                    } else {
                        p.prev_pos = p.pos;
                        p.prev_axis = p.axis;
                        p.prev_width = p.size.x;
                    }
                    p.prev_color = p.start_color;
                    p.prev_glow = quantize_glow(p.start_glow);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Encoders mirroring LLDataPacker::packFixed / LLPartSysData::pack.
    fn ufix8(v: f32, frac: u32) -> u8 {
        (v * (1u32 << frac) as f32) as u8
    }
    fn ufix16(v: f32, frac: u32) -> [u8; 2] {
        ((v * (1u32 << frac) as f32) as u16).to_le_bytes()
    }
    fn sfix16(v: f32) -> [u8; 2] {
        (((v + 256.0) * 128.0) as u16).to_le_bytes()
    }

    struct Sys {
        crc: u32,
        flags: u32,
        pattern: u8,
        max_age: f32,
        start_age: f32,
        inner: f32,
        outer: f32,
        burst_rate: f32,
        burst_radius: f32,
        speed_min: f32,
        speed_max: f32,
        count: u8,
        omega: [f32; 3],
        accel: [f32; 3],
        image: Uuid,
        target: Uuid,
    }

    fn sys_default() -> Sys {
        Sys {
            crc: 0x1234_5678,
            flags: LL_PART_USE_NEW_ANGLE,
            pattern: LL_PART_SRC_PATTERN_EXPLODE,
            max_age: 0.0,
            start_age: 0.0,
            inner: 0.5,
            outer: 1.25,
            burst_rate: 0.5,
            burst_radius: 0.25,
            speed_min: 1.0,
            speed_max: 2.5,
            count: 10,
            omega: [0.0, 0.0, 1.5],
            accel: [0.0, 0.0, -9.75],
            image: Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888),
            target: Uuid::nil(),
        }
    }

    fn pack_sys(s: &Sys, out: &mut Vec<u8>) {
        out.extend_from_slice(&s.crc.to_le_bytes());
        out.extend_from_slice(&s.flags.to_le_bytes());
        out.push(s.pattern);
        out.extend_from_slice(&ufix16(s.max_age, 8));
        out.extend_from_slice(&ufix16(s.start_age, 8));
        out.push(ufix8(s.inner, 5));
        out.push(ufix8(s.outer, 5));
        out.extend_from_slice(&ufix16(s.burst_rate, 8));
        out.extend_from_slice(&ufix16(s.burst_radius, 8));
        out.extend_from_slice(&ufix16(s.speed_min, 8));
        out.extend_from_slice(&ufix16(s.speed_max, 8));
        out.push(s.count);
        for v in s.omega {
            out.extend_from_slice(&sfix16(v));
        }
        for v in s.accel {
            out.extend_from_slice(&sfix16(v));
        }
        out.extend_from_slice(s.image.as_bytes());
        out.extend_from_slice(s.target.as_bytes());
    }

    fn pack_part_legacy(flags: u32, max_age: f32, out: &mut Vec<u8>) {
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&ufix16(max_age, 8));
        out.extend_from_slice(&[255, 128, 0, 255]); // start color
        out.extend_from_slice(&[0, 0, 255, 0]); // end color
        out.push(ufix8(0.5, 5));
        out.push(ufix8(0.25, 5));
        out.push(ufix8(2.0, 5));
        out.push(ufix8(3.5, 5));
    }

    fn legacy_block(s: &Sys, part_flags: u32, part_max_age: f32) -> Vec<u8> {
        let mut v = Vec::new();
        pack_sys(s, &mut v);
        pack_part_legacy(part_flags, part_max_age, &mut v);
        v
    }

    fn new_block(s: &Sys, part_flags: u32, glow: Option<(u8, u8)>, blend: Option<(u8, u8)>) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&(PS_SYS_DATA_BLOCK_SIZE as i32).to_le_bytes());
        pack_sys(s, &mut v);
        let mut flags = part_flags;
        let mut size = PS_LEGACY_PART_DATA_BLOCK_SIZE;
        if glow.is_some() {
            flags |= LL_PART_DATA_GLOW;
            size += PS_PART_DATA_GLOW_SIZE;
        }
        if blend.is_some() {
            flags |= LL_PART_DATA_BLEND;
            size += PS_PART_DATA_BLEND_SIZE;
        }
        v.extend_from_slice(&(size as i32).to_le_bytes());
        pack_part_legacy(flags, 4.0, &mut v);
        if let Some((a, b)) = glow {
            v.extend_from_slice(&[a, b]);
        }
        if let Some((a, b)) = blend {
            v.extend_from_slice(&[a, b]);
        }
        v
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn parse_legacy_block() {
        let s = sys_default();
        let bytes = legacy_block(&s, LL_PART_INTERP_COLOR_MASK | LL_PART_EMISSIVE_MASK, 3.0);
        assert_eq!(bytes.len(), PS_LEGACY_DATA_BLOCK_SIZE);
        let d = parse(&bytes).expect("legacy block parses");
        assert_eq!(d.crc, 0x1234_5678);
        assert_eq!(d.flags, LL_PART_USE_NEW_ANGLE);
        assert_eq!(d.pattern, LL_PART_SRC_PATTERN_EXPLODE);
        assert!(close(d.inner_angle, 0.5));
        assert!(close(d.outer_angle, 1.25));
        assert!(close(d.burst_rate, 0.5));
        assert!(close(d.burst_radius, 0.25));
        assert!(close(d.burst_speed_min, 1.0));
        assert!(close(d.burst_speed_max, 2.5));
        assert_eq!(d.burst_part_count, 10);
        assert!(close(d.angular_velocity.z, 1.5));
        assert!(close(d.part_accel.z, -9.75));
        assert_eq!(d.part_image_id, s.image);
        assert!(d.target_id.is_nil());
        assert_eq!(d.part.flags, LL_PART_INTERP_COLOR_MASK | LL_PART_EMISSIVE_MASK);
        assert!(close(d.part.max_age, 3.0));
        assert!(close(d.part.start_color[1], 128.0 / 255.0));
        assert_eq!(d.part.end_color, [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(d.part.start_scale, Vec2::new(0.5, 0.25));
        assert_eq!(d.part.end_scale, Vec2::new(2.0, 3.5));
        assert_eq!(d.part.blend_func_source, LL_PART_BF_SOURCE_ALPHA);
        assert_eq!(d.part.blend_func_dest, LL_PART_BF_ONE_MINUS_SOURCE_ALPHA);
        assert!(d.is_legacy_compatible());
    }

    #[test]
    fn parse_new_format_block() {
        let s = sys_default();
        let bytes = new_block(&s, LL_PART_RIBBON_MASK, Some((255, 51)), Some((LL_PART_BF_ONE, LL_PART_BF_ONE)));
        assert_eq!(bytes.len(), PS_MAX_DATA_BLOCK_SIZE);
        let d = parse(&bytes).expect("new block parses");
        assert_eq!(d.crc, s.crc);
        assert_eq!(d.burst_part_count, 10);
        assert_eq!(d.part.flags & LL_PART_RIBBON_MASK, LL_PART_RIBBON_MASK);
        assert!(close(d.part.start_glow, 1.0));
        assert!(close(d.part.end_glow, 0.2));
        assert_eq!(d.part.blend_func_source, LL_PART_BF_ONE);
        assert_eq!(d.part.blend_func_dest, LL_PART_BF_ONE);
        assert!(!d.is_legacy_compatible());

        // Glow only.
        let d = parse(&new_block(&s, 0, Some((10, 20)), None)).expect("glow only");
        assert!(close(d.part.start_glow, 10.0 / 255.0));
        assert_eq!(d.part.blend_func_source, LL_PART_BF_SOURCE_ALPHA);

        // Neither.
        let plain = new_block(&s, 0, None, None);
        assert_eq!(plain.len(), 94);
        assert!(parse(&plain).is_some());
    }

    #[test]
    fn parse_rejects_null_and_bad_blocks() {
        assert!(parse(&[]).is_none());
        assert!(parse(&[0u8; PS_LEGACY_DATA_BLOCK_SIZE]).is_none());
        let mut s = sys_default();
        s.crc = 0;
        assert!(parse(&legacy_block(&s, 0, 1.0)).is_none());

        let s = sys_default();
        // Too big.
        let mut big = new_block(&s, 0, Some((1, 1)), Some((1, 1)));
        big.push(0);
        assert!(parse(&big).is_none());
        // Unknown system block size.
        let mut bad = new_block(&s, 0, None, None);
        bad[0] = 67;
        assert!(parse(&bad).is_none());
        // Glow flag but no room for glow bytes.
        let mut v = new_block(&s, 0, None, None);
        let flags_at = 4 + PS_SYS_DATA_BLOCK_SIZE + 4;
        v[flags_at + 2] |= 0x01; // LL_PART_DATA_GLOW
        assert!(parse(&v).is_none());
        // Leftover unknown bytes in the part block.
        let mut v = new_block(&s, 0, None, None);
        let size_at = 4 + PS_SYS_DATA_BLOCK_SIZE;
        v[size_at] = 20;
        v.extend_from_slice(&[0, 0]);
        assert!(parse(&v).is_none());
        // Every truncation is handled.
        let full = new_block(&s, 0, Some((1, 2)), Some((3, 4)));
        for n in 0..full.len() {
            let _ = parse(&full[..n]);
        }
        let legacy = legacy_block(&s, 0, 1.0);
        for n in 0..legacy.len() {
            let _ = parse(&legacy[..n]);
        }
    }

    #[test]
    fn burst_rate_is_clamped() {
        let mut s = sys_default();
        s.burst_rate = 0.0;
        let d = parse(&legacy_block(&s, 0, 1.0)).expect("parses");
        assert!(close(d.burst_rate, MIN_BURST_RATE));
    }

    fn explode_data(count: u8, part_max_age: f32) -> PartSysData {
        let mut s = sys_default();
        s.count = count;
        s.burst_rate = 100.0;
        s.omega = [0.0; 3];
        s.accel = [0.0; 3];
        parse(&legacy_block(
            &s,
            LL_PART_INTERP_COLOR_MASK | LL_PART_INTERP_SCALE_MASK,
            part_max_age,
        ))
        .expect("parses")
    }

    #[test]
    fn particle_wind_samples_each_position_and_only_flagged_particles() {
        let mut src = ParticleSource::new(explode_data(3, 5.0), 42);
        let mut budget = 3;
        let ctx = SourceContext::default();
        src.update(0.0, &ctx, &mut budget);
        for (i, p) in src.particles.iter_mut().enumerate() {
            p.flags = if i < 2 { LL_PART_WIND_MASK } else { 0 };
            p.pos = Vec3::new(16.0 * i as f32, 5.0, 10.0);
            p.vel = Vec3::new(2.0, -1.0, 3.0);
            p.accel = Vec3::new(0.0, 0.0, -2.0);
        }
        let old = src.particles.clone();
        let samples = std::cell::RefCell::new(Vec::new());
        src.update_with_wind(0.1, &ctx, &mut budget, |p| {
            samples.borrow_mut().push(p);
            Vec3::new(p.x, 4.0, 0.0)
        });
        assert_eq!(*samples.borrow(), [old[0].pos, old[1].pos]);
        for (i, (p, old)) in src.particles.iter().zip(&old).enumerate() {
            let relaxed = if i < 2 {
                old.vel * 0.99 + Vec3::new(old.pos.x, 4.0, 0.0) * 0.01
            } else {
                old.vel
            };
            assert!((p.pos - (old.pos + relaxed * 0.1 + old.accel * 0.005)).length() < 1e-5);
            assert!((p.vel - (relaxed + old.accel * 0.1)).length() < 1e-5);
        }
        // A stopped source still samples its live particles; malformed wind
        // cannot poison their velocity or remove them.
        src.stop();
        src.update_with_wind(0.1, &ctx, &mut budget, |_| Vec3::splat(f32::NAN));
        assert_eq!(src.particles.len(), 3);
        assert!(src.particles.iter().all(|p| p.pos.is_finite() && p.vel.is_finite()));
    }

    #[test]
    fn particle_wind_samples_after_follow_source_and_before_target_motion() {
        let mut src = ParticleSource::new(explode_data(1, 5.0), 42);
        let mut budget = 1;
        let mut ctx = SourceContext::default();
        src.update(0.0, &ctx, &mut budget);
        src.particles[0].flags = LL_PART_WIND_MASK | LL_PART_FOLLOW_SRC_MASK;
        src.particles[0].pos_offset = Vec3::X;
        src.particles[0].vel = Vec3::ZERO;
        ctx.pos = Vec3::new(100.0, 50.0, 20.0);
        src.update_with_wind(0.1, &ctx, &mut budget, |position| {
            assert_eq!(position, ctx.pos + Vec3::X);
            Vec3::Y * 10.0
        });
        assert!((src.particles[0].vel.y - 0.1).abs() < 1e-5);
        src.particles[0].flags |= LL_PART_TARGET_LINEAR_MASK;
        ctx.target = Some(ctx.pos + Vec3::Z * 10.0);
        src.update_with_wind(0.1, &ctx, &mut budget, |_| Vec3::Y * 100.0);
        assert_eq!(src.particles[0].vel, Vec3::Z * 10.0);
        assert!((src.particles[0].pos - (ctx.pos + Vec3::Z * 0.4)).length() < 1e-5);
    }

    #[test]
    fn explode_spawns_ages_and_expires() {
        let data = explode_data(10, 1.0);
        let mut src = ParticleSource::new(data, 42);
        let ctx = SourceContext {
            pos: Vec3::new(128.0, 128.0, 25.0),
            ..Default::default()
        };
        let mut budget = 100;
        src.update(0.05, &ctx, &mut budget);
        assert_eq!(src.particles().len(), 10);
        assert_eq!(budget, 90);
        for p in src.particles() {
            // Spawned at burst radius, moving outward at 1..2.5 m/s.
            let speed = p.vel.length();
            assert!((0.99..=2.51).contains(&speed), "speed {speed}");
            let off = p.pos - ctx.pos;
            assert!(off.length() > 0.2 && off.length() < 0.5);
            assert!(close(p.age, 0.05));
        }
        // No new burst before burst_rate elapses; particles age and fade.
        for _ in 0..10 {
            src.update(0.05, &ctx, &mut budget);
        }
        assert_eq!(src.particles().len(), 10);
        assert_eq!(budget, 90);
        let p = src.particles()[0];
        assert!(close(p.age, 0.55));
        assert!(p.color[3] < 1.0);
        assert!(p.size.x > 0.5);
        // Expire.
        for _ in 0..20 {
            src.update(0.05, &ctx, &mut budget);
        }
        assert!(src.particles().is_empty());
        assert!(!src.is_dead()); // source itself has no max age
        src.stop();
        assert!(src.is_dead());
    }

    #[test]
    fn a_texture_change_only_affects_new_particles() {
        let mut data = explode_data(1, 5.0);
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        data.part_image_id = first;
        let mut source = ParticleSource::new(data, 42);
        assert!(source.spawn());
        data.part_image_id = second;
        source.set_data(data);
        assert!(source.spawn());
        assert_eq!(source.particles().iter().map(|p| p.texture).collect::<Vec<_>>(), [first, second]);
    }

    #[test]
    fn zero_budget_spawns_nothing() {
        let mut src = ParticleSource::new(explode_data(10, 1.0), 7);
        let ctx = SourceContext::default();
        let mut budget = 0;
        src.update(0.05, &ctx, &mut budget);
        assert!(src.particles().is_empty());
        assert_eq!(budget, 0);

        let mut src = ParticleSource::new(explode_data(10, 1.0), 7);
        let mut budget = 4;
        src.update(0.05, &ctx, &mut budget);
        assert_eq!(src.particles().len(), 4);
        assert_eq!(budget, 0);
    }

    #[test]
    fn source_max_age_kills_source() {
        let mut data = explode_data(2, 0.5);
        data.max_age = 0.3;
        data.burst_rate = 0.1;
        let mut src = ParticleSource::new(data, 1);
        let ctx = SourceContext::default();
        let mut budget = usize::MAX;
        for _ in 0..40 {
            src.update(0.05, &ctx, &mut budget);
        }
        assert!(!src.is_emitting());
        assert!(src.is_dead());
        // A new update with a different start age restarts it.
        let mut d2 = data;
        d2.start_age = 0.1;
        src.set_data(d2);
        src.update(0.05, &ctx, &mut budget);
        assert!(src.is_emitting());
        assert_eq!(src.particles().len(), 2);
    }

    #[test]
    fn ribbon_chain_links_to_newer_particle() {
        let data = PartSysData {
            crc: 1,
            pattern: LL_PART_SRC_PATTERN_DROP,
            burst_rate: 0.05,
            burst_part_count: 1,
            part_accel: Vec3::new(0.0, 0.0, 1.0),
            part: PartData {
                flags: LL_PART_RIBBON_MASK,
                max_age: 10.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = ParticleSource::new(data, 3);
        let mut budget = usize::MAX;
        let mut ctx = SourceContext::default();
        for i in 0..8 {
            ctx.pos = Vec3::new(i as f32, 0.0, 0.0);
            src.update(0.06, &ctx, &mut budget);
        }
        let ps = src.particles();
        assert!(ps.len() >= 4);
        for w in ps.windows(2) {
            assert_eq!(w[0].prev_pos, w[1].pos);
        }
        let newest = ps[ps.len() - 1];
        assert_eq!(newest.prev_pos, ctx.pos);
        assert_eq!(newest.axis, Vec3::Z);
        // First of the chain has no width axis (as in LL).
        assert_eq!(ps[0].axis, Vec3::ZERO);
    }

    /// A ribbon of a few links, its source moving along X.
    fn ribbon(links: usize) -> (ParticleSource, SourceContext) {
        let data = PartSysData {
            crc: 1,
            pattern: LL_PART_SRC_PATTERN_DROP,
            burst_rate: 0.05,
            burst_part_count: 1,
            part: PartData {
                flags: LL_PART_RIBBON_MASK,
                max_age: 10.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = ParticleSource::new(data, 3);
        let mut budget = usize::MAX;
        let mut ctx = SourceContext::default();
        for i in 0..links {
            ctx.pos = Vec3::new(i as f32, 0.0, 0.0);
            src.update(0.06, &ctx, &mut budget);
        }
        (src, ctx)
    }

    /// LLViewerPartSim::shift: the origin moved, the particles and their
    /// source moved with it, and the ribbon goes on from the same place.
    #[test]
    fn a_shift_moves_the_particles_and_their_source_together() {
        let (mut src, mut ctx) = ribbon(6);
        let before: Vec<(Vec3, Vec3)> = src.particles().iter().map(|p| (p.pos, p.prev_pos)).collect();
        let offset = Vec3::new(-256.0, 512.0, 0.0);
        src.shift(offset);
        for (p, (pos, prev)) in src.particles().iter().zip(&before) {
            assert_eq!((p.pos, p.prev_pos), (*pos + offset, *prev + offset));
        }
        // the source seen at its shifted place: the chain is whole
        ctx.pos += offset;
        src.update(0.0, &ctx, &mut 0);
        let ps = src.particles();
        for w in ps.windows(2) {
            assert_eq!(w[0].prev_pos, w[1].pos);
        }
        assert_eq!(ps[ps.len() - 1].prev_pos, ctx.pos);
    }

    /// A source that stopped keeps the place it had (its object went with
    /// the place left, the usual case at a teleport): the particles that
    /// follow it or are drawn to its target stay there after a shift, where
    /// an unmoved source would bring them back around the avatar.
    #[test]
    fn a_shift_moves_a_stopped_source_with_what_follows_it() {
        for flags in [LL_PART_FOLLOW_SRC_MASK, LL_PART_TARGET_POS_MASK, LL_PART_TARGET_LINEAR_MASK] {
            let data = PartSysData {
                crc: 1,
                pattern: LL_PART_SRC_PATTERN_DROP,
                burst_rate: 0.05,
                burst_part_count: 1,
                part: PartData {
                    flags,
                    max_age: 10.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let ctx = SourceContext {
                pos: Vec3::new(10.0, 20.0, 30.0),
                target: Some(Vec3::new(14.0, 20.0, 31.0)),
                ..Default::default()
            };
            let stopped = || {
                let mut src = ParticleSource::new(data, 5);
                let mut budget = usize::MAX;
                src.update(0.06, &ctx, &mut budget);
                src.stop();
                src
            };
            let offset = Vec3::new(-256.0, 512.0, 0.0);
            let (mut stayed, mut shifted) = (stopped(), stopped());
            assert!(!stayed.particles().is_empty());
            shifted.shift(offset);
            for src in [&mut stayed, &mut shifted] {
                src.update(0.1, &SourceContext::default(), &mut 0);
            }
            for (a, b) in stayed.particles().iter().zip(shifted.particles()) {
                assert!(
                    (a.pos + offset - b.pos).length() < 1e-3,
                    "flags {flags:#x}: {} then {}",
                    a.pos,
                    b.pos
                );
            }
        }
    }

    /// LLViewerObject::unpackParticleSource replaces a dead source with a new
    /// LLViewerPartSourceScript, and the links of the dead one keep their
    /// pointer to it, whose object is gone (LLViewerPartSourceScript::
    /// setDead): the newest of them has "no source object, no parent, nothing
    /// to draw" (LLVOPartGroup::getGeometry). Tied to the restarted source
    /// instead, each trail left behind stretched in a straight band to
    /// wherever the emitter went: a kart's skid marks, started again at every
    /// drift.
    #[test]
    fn a_restarted_ribbon_leaves_the_links_of_its_earlier_life_where_they_are() {
        let (mut src, mut ctx) = ribbon(6);
        let data = *src.data();
        let mut budget = usize::MAX;
        let old = src.particles().len();
        assert!(old >= 4);
        src.stop();
        src.update(0.06, &ctx, &mut budget);
        let head = src.particles()[old - 1];
        assert_eq!(head.prev_pos, head.pos);
        // the emitter drives away, and its script starts the trail again
        ctx.pos = Vec3::new(50.0, 30.0, 4.0);
        src.set_data(data);
        for _ in 0..4 {
            ctx.pos.x += 1.0;
            src.update(0.06, &ctx, &mut budget);
        }
        let ps = src.particles();
        assert!(ps.len() >= old + 3);
        // the trail left behind is whole, and ends where it ended
        for w in ps[..old].windows(2) {
            assert_eq!(w[0].prev_pos, w[1].pos);
        }
        assert_eq!(ps[old - 1].prev_pos, ps[old - 1].pos);
        // the new one begins at the new place and runs to the source
        assert!(!ps[old].chained);
        assert!(ps[old].pos.x >= 50.0);
        for w in ps[old..].windows(2) {
            assert_eq!(w[0].prev_pos, w[1].pos);
        }
        assert_eq!(ps[ps.len() - 1].prev_pos, ctx.pos);
    }

    /// Three lives, the second of short links that run out first: the first
    /// trail is still not tied to the source, and the third is whole.
    #[test]
    fn the_lives_of_a_ribbon_stay_apart_when_one_between_them_runs_out() {
        let (mut src, mut ctx) = ribbon(4);
        let long = *src.data();
        let mut short = long;
        short.part.max_age = 0.2;
        let mut budget = usize::MAX;
        let first = src.particles().len();
        src.stop();
        src.set_data(short);
        for _ in 0..3 {
            ctx.pos.y += 5.0;
            src.update(0.06, &ctx, &mut budget);
        }
        assert!(src.particles().len() > first);
        src.stop();
        src.set_data(long);
        for _ in 0..8 {
            ctx.pos.y += 5.0;
            src.update(0.06, &ctx, &mut budget);
        }
        let ps = src.particles();
        // the short links are gone, the first trail is as it was left
        assert!(ps[..first].iter().all(|p| p.pos.y == 0.0));
        assert!(ps[first..].iter().all(|p| p.max_age == 10.0 && p.pos.y > 15.0));
        assert_eq!(ps[first - 1].prev_pos, ps[first - 1].pos);
        assert!(!ps[first].chained);
        for w in ps[first..].windows(2) {
            assert_eq!(w[0].prev_pos, w[1].pos);
        }
        assert_eq!(ps[ps.len() - 1].prev_pos, ctx.pos);
        // a place that goes takes the links of every life it holds: here the
        // two oldest of the first trail, and all of the third but its newest
        let newest = ctx.pos.y;
        src.remove_particles(|at| (at.y == 0.0 && at.x < 1.5) || (at.y > 15.0 && at.y < newest));
        // (the source moves on without a new link: the newest runs to it)
        ctx.pos.y += 5.0;
        src.update(0.0, &ctx, &mut 0);
        let ps = src.particles();
        assert_eq!(ps.len(), first - 2 + 1);
        let kept = ps.iter().filter(|p| p.pos.y == 0.0).count();
        assert_eq!(kept, first - 2);
        assert_eq!(ps[kept - 1].prev_pos, ps[kept - 1].pos);
        assert_eq!((ps[kept].pos.y, ps[kept].prev_pos), (newest, ctx.pos));
        // and with every particle gone, nothing is left of the earlier lives
        src.clear_particles();
        src.update(0.06, &ctx, &mut budget);
        let at = ctx.pos;
        ctx.pos.y += 5.0;
        src.update(0.0, &ctx, &mut 0);
        let ps = src.particles();
        assert_eq!(ps.len(), 1);
        assert_eq!((ps[0].pos, ps[0].prev_pos), (at, ctx.pos));
    }

    /// The particles of a dead source read its place and its target as it
    /// left them (LLViewerPartGroup::updateParticles, through
    /// LLViewerPart::mPartSourcep): the source that replaces it does not take
    /// them along, before or after a shift of the origin.
    #[test]
    fn the_particles_of_an_earlier_life_keep_its_place_and_its_target() {
        for flags in [
            LL_PART_FOLLOW_SRC_MASK,
            LL_PART_TARGET_POS_MASK,
            LL_PART_TARGET_LINEAR_MASK,
            LL_PART_BOUNCE_MASK,
        ] {
            let data = PartSysData {
                crc: 1,
                pattern: LL_PART_SRC_PATTERN_DROP,
                burst_rate: 0.05,
                burst_part_count: 1,
                part_accel: Vec3::new(0.0, 0.0, -2.0),
                part: PartData {
                    flags,
                    max_age: 10.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let ctx = SourceContext {
                pos: Vec3::new(10.0, 20.0, 30.0),
                target: Some(Vec3::new(14.0, 20.0, 31.0)),
                ..Default::default()
            };
            let stopped = || {
                let mut src = ParticleSource::new(data, 5);
                let mut budget = usize::MAX;
                src.update(0.06, &ctx, &mut budget);
                src.update(0.06, &ctx, &mut budget);
                src.stop();
                src
            };
            let (mut left, mut restarted) = (stopped(), stopped());
            let n = left.particles().len();
            assert!(n >= 2);
            restarted.set_data(data);
            let offset = Vec3::new(-256.0, 512.0, 0.0);
            let mut moved = SourceContext {
                pos: Vec3::new(90.0, 5.0, 60.0),
                target: Some(Vec3::new(-40.0, 8.0, 2.0)),
                ..Default::default()
            };
            let mut budget = usize::MAX;
            for step in 0..4 {
                if step == 2 {
                    left.shift(offset);
                    restarted.shift(offset);
                    moved.pos += offset;
                    moved.target = moved.target.map(|t| t + offset);
                }
                left.update(0.1, &moved, &mut 0);
                restarted.update(0.1, &moved, &mut budget);
            }
            assert!(restarted.particles().len() > n);
            for (a, b) in left.particles().iter().zip(&restarted.particles()[..n]) {
                assert!((a.pos - b.pos).length() < 1e-3, "flags {flags:#x}: {} then {}", a.pos, b.pos);
            }
        }
    }

    /// LLViewerPartSim::cleanupRegion: the particles of a place go at once,
    /// and the next link of a ribbon whose newest went begins a new chain.
    #[test]
    fn the_particles_of_a_place_are_removed_and_a_ribbon_is_cut_there() {
        let (mut src, ctx) = ribbon(8);
        let n = src.particles().len();
        assert!(n >= 6);
        // the two oldest stay, the others go (the newest with them)
        let kept: Vec<Vec3> = src.particles()[..2].iter().map(|p| p.pos).collect();
        let border = (src.particles()[1].pos.x + src.particles()[2].pos.x) * 0.5;
        src.remove_particles(|at| at.x > border);
        assert_eq!(src.particles().iter().map(|p| p.pos).collect::<Vec<_>>(), kept);
        // the next particle begins a new chain: not linked to the survivors
        let mut budget = usize::MAX;
        src.update(0.06, &ctx, &mut budget);
        let newest = *src.particles().last().expect("a new particle");
        assert!(!newest.chained);
        // nothing named: nothing removed
        let all = src.particles().len();
        src.remove_particles(|_| false);
        assert_eq!(src.particles().len(), all);
    }

    #[test]
    fn angle_cone_emits_within_cone() {
        let data = PartSysData {
            crc: 1,
            flags: LL_PART_USE_NEW_ANGLE,
            pattern: LL_PART_SRC_PATTERN_ANGLE_CONE,
            inner_angle: 0.0,
            outer_angle: 0.3,
            burst_part_count: 50,
            burst_rate: 100.0,
            burst_speed_min: 1.0,
            burst_speed_max: 1.0,
            ..Default::default()
        };
        let mut src = ParticleSource::new(data, 9);
        let mut budget = usize::MAX;
        src.update(0.0, &SourceContext::default(), &mut budget);
        assert_eq!(src.particles().len(), 50);
        for p in src.particles() {
            let d = p.vel.normalize();
            assert!(d.angle_between(Vec3::Z) <= 0.3 + 1e-4);
        }
    }

    #[test]
    fn target_linear_reaches_target() {
        let data = PartSysData {
            crc: 1,
            burst_rate: 100.0,
            part: PartData {
                flags: LL_PART_TARGET_LINEAR_MASK,
                max_age: 1.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = ParticleSource::new(data, 5);
        let ctx = SourceContext {
            target: Some(Vec3::new(10.0, 0.0, 0.0)),
            ..Default::default()
        };
        let mut budget = usize::MAX;
        for _ in 0..10 {
            src.update(0.095, &ctx, &mut budget);
        }
        let p = src.particles()[0];
        assert!(close(p.pos.x, 10.0 * p.age));
    }

    /// A source making `per_burst` particles of `scale` every `burst_rate`
    /// seconds (or the next frame after), each living 1.6 s.
    fn steady(burst_rate: f32, per_burst: u8, scale: f32, seed: u64) -> ParticleSource {
        let mut data = PartSysData {
            pattern: LL_PART_SRC_PATTERN_DROP,
            burst_rate,
            burst_part_count: per_burst,
            ..Default::default()
        };
        data.part.max_age = 1.6;
        data.part.start_scale = Vec2::splat(scale);
        data.part.end_scale = Vec2::splat(scale);
        ParticleSource::new(data, seed)
    }

    /// `frames` frames of the viewer's walk (scene/particles.rs), each
    /// source from its frame in `starts`: the free places under `max` go to
    /// the sources in the order `sim` walks them, at the share it gives;
    /// without `sim`, always in the same order, at a full share. The
    /// particles each source has alive, summed over the last 120 frames.
    fn share_out(sources: &mut [ParticleSource], starts: &[usize], max: usize, frames: usize, mut sim: Option<ParticleSim>) -> Vec<usize> {
        let mut alive = vec![0; sources.len()];
        for frame in 0..frames {
            let live: usize = sources.iter().map(|s| s.particles().len()).sum();
            let mut budget = max.saturating_sub(live);
            let (order, throttle): (Vec<usize>, Throttle) = match &mut sim {
                Some(sim) => (sim.walk(sources.len()).collect(), sim.throttle(None, None)),
                None => ((0..sources.len()).collect(), Throttle::default()),
            };
            let ctx = SourceContext {
                throttle,
                ..Default::default()
            };
            for i in order {
                if frame >= starts[i] {
                    sources[i].update(1.0 / 60.0, &ctx, &mut budget);
                }
            }
            if let Some(sim) = &mut sim {
                sim.end_frame(sources.iter().map(|s| s.particles().len()).sum(), max);
            }
            if frame + 120 >= frames {
                for (sum, s) in alive.iter_mut().zip(sources.iter()) {
                    *sum += s.particles().len();
                }
            }
        }
        alive
    }

    #[test]
    fn an_aura_keeps_a_share_of_the_limit_in_a_busy_place() {
        // three greedy emitters, 50 particles every frame each, under a
        // limit of 1 000, and an aura of 4 particles every 0.05 s turned on
        // 5 s later: a busy club and the aura of #4558
        let sources = || {
            let mut sources: Vec<_> = (0..3).map(|i| steady(0.01, 50, 0.2, 100 + i)).collect();
            sources.push(steady(0.05, 4, 0.2, 200));
            sources
        };
        let starts = [0, 0, 0, 300];
        // walked always in the same order, the emitters before the aura took
        // every place that came free, and it got nothing
        let unfair = share_out(&mut sources(), &starts, 1000, 1200, None);
        assert_eq!(unfair[3], 0, "{unfair:?}");
        // walked from a random source, every one making the same share of
        // its bursts: the aura keeps a few particles out at all times
        let fair = share_out(&mut sources(), &starts, 1000, 1200, Some(ParticleSim::new(9)));
        assert!(fair[3] >= 120 * 2, "{fair:?}");
        assert!(fair.iter().sum::<usize>() <= 120 * 1000);
    }

    #[test]
    fn the_walk_visits_every_source_once_from_a_random_start_either_way() {
        let mut sim = ParticleSim::new(3);
        assert_eq!(sim.walk(0).count(), 0);
        assert_eq!(sim.walk(1).collect::<Vec<_>>(), [0]);
        let mut starts = std::collections::HashSet::new();
        let (mut forward, mut backward) = (false, false);
        for _ in 0..200 {
            let order: Vec<usize> = sim.walk(7).collect();
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..7).collect::<Vec<_>>());
            let step = (order[1] + 7 - order[0]) % 7;
            assert!(order.windows(2).all(|w| (w[1] + 7 - w[0]) % 7 == step), "{order:?}");
            forward |= step == 1;
            backward |= step == 6;
            starts.insert(order[0]);
        }
        assert_eq!(starts.len(), 7);
        assert!(forward && backward);
    }

    #[test]
    fn the_burst_share_settles_where_the_count_stays_under_the_limit() {
        // sources that would make 4 000 particles at a full share, under a
        // limit of 1 000: each keeps 0.9 × 1 000 / 4 000 of its bursts
        let mut sim = ParticleSim::default();
        for _ in 0..4000 {
            let count = (4000.0 * sim.burst_rate()) as usize;
            sim.end_frame(count, 1000);
        }
        assert!((sim.burst_rate() - 0.225).abs() < 0.01, "{}", sim.burst_rate());
        // at 90 % of the limit, the far sources are thinned at the top rate
        assert_eq!(sim.adaptive_rate(), 2.0);
    }

    #[test]
    fn the_burst_share_comes_back_to_full_when_the_place_empties() {
        let mut sim = ParticleSim::default();
        assert_eq!(sim.burst_rate(), ParticleSim::START_BURST_RATE);
        // +0.05 a step up to 0.95, then half the gap left at each step
        for _ in 0..16 * 20 {
            sim.end_frame(100, 4096);
        }
        assert!(sim.burst_rate() > 0.999 && sim.burst_rate() <= 1.0, "{}", sim.burst_rate());
        assert_eq!(sim.adaptive_rate(), 0.031_25);
        assert_eq!(sim.throttle(None, None).burst_rate, sim.burst_rate());
    }

    #[test]
    fn the_burst_share_at_the_hard_cap_goes_down_without_going_out() {
        // 8 192 particles alive under a limit of 8 192 (the highest
        // presets): LL's zero share would leave the place nearly empty
        let mut sim = ParticleSim::default();
        for _ in 0..16 * 20 {
            sim.end_frame(100, LL_MAX_PARTICLE_COUNT);
        }
        let before = sim.burst_rate();
        sim.end_frame(LL_MAX_PARTICLE_COUNT, LL_MAX_PARTICLE_COUNT);
        assert!(sim.burst_rate() < before);
        assert!(sim.burst_rate() >= 0.9, "{}", sim.burst_rate());
    }

    #[test]
    fn a_far_source_makes_fewer_particles_and_a_tiny_one_none() {
        // 100 pixels per metre at 1 m: 10 cm particles cover a pixel up to
        // 10 m from the camera
        let throttle = Throttle {
            burst_rate: 1.0,
            ref_rate: 1.0,
            camera: Some((Vec3::ZERO, 100.0)),
            second: None,
        };
        let made_with = |throttle: Throttle, pos: Vec3, scale: f32| {
            let mut src = steady(0.05, 4, scale, 11);
            let ctx = SourceContext {
                pos,
                throttle,
                ..Default::default()
            };
            let mut budget = usize::MAX;
            for _ in 0..600 {
                src.update(1.0 / 60.0, &ctx, &mut budget);
            }
            usize::MAX - budget
        };
        let made = |pos: Vec3, scale: f32| made_with(throttle, pos, scale);
        // within 10 m, every particle is made
        let near = made(Vec3::X * 5.0, 0.1);
        assert!(near >= 600, "{near}");
        // 0.7 m beyond: 0.7 / 1.6 of each burst is left out
        let kept = made(Vec3::X * 10.7, 0.1) as f32 / near as f32;
        assert!((0.45..0.68).contains(&kept), "{kept}");
        // 2 m beyond, more than the 1.4 m its particles live for
        assert_eq!(made(Vec3::X * 12.0, 0.1), 0);
        // the second camera 2 m from it: as near as the first source
        let second = Throttle {
            second: Some((Vec3::X * 14.0, 100.0)),
            ..throttle
        };
        assert_eq!(made_with(second, Vec3::X * 12.0, 0.1), near);
        // or as far as the main one, with a narrower view (twice the pixels
        // per metre: its particles cover a pixel up to 20 m)
        let narrow = Throttle {
            second: Some((Vec3::ZERO, 200.0)),
            ..throttle
        };
        assert_eq!(made_with(narrow, Vec3::X * 12.0, 0.1), near);
        // a second view that keeps less does not take what the main one shows
        let wide = Throttle {
            second: Some((Vec3::X * 50.0, 10.0)),
            ..throttle
        };
        assert_eq!(made_with(wide, Vec3::X * 5.0, 0.1), near);
        // a tenth of a pixel at 1 m: under one even at 25 cm
        assert_eq!(made(Vec3::X, 0.001), 0);
        // without a camera, nothing is thinned
        let mut src = steady(0.05, 4, 0.001, 11);
        let mut budget = usize::MAX;
        for _ in 0..600 {
            src.update(1.0 / 60.0, &SourceContext::default(), &mut budget);
        }
        assert_eq!(usize::MAX - budget, near);
    }
}

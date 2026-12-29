// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/lldatapacker.cpp, llmessage/lldatapacker.h,
//   llmessage/llgenericstreamingmessage.cpp,
//   llmessage/llgenericstreamingmessage.h, newview/llgltfmateriallist.cpp,
//   newview/llgltfmateriallist.h, llmessage/llpartdata.cpp,
//   llmessage/llpartdata.h, llprimitive/lltextureanim.cpp,
//   llprimitive/lltextureanim.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h, newview/llvoavatar.cpp,
//   newview/llvoavatar.h, newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Decoding of object update messages into plain data.
//!
//! Formats from `LLViewerObject::processUpdateMessage` and
//! `LLViewerObjectList::processCompressedObjectUpdate` (originally LGPL 2.1).

use aurora_msg::msgs;
use aurora_prim::params::{
    LL_PCODE_LEGACY_AVATAR, LL_PCODE_LEGACY_GRASS, LL_PCODE_LEGACY_TREE, LL_PCODE_TREE_NEW, LL_PCODE_VOLUME, RawShape,
};
use aurora_prim::{ExtraParams, TextureEntry, VolumeParams, parse_extra_params, parse_texture_entry};
use glam::{Quat, Vec3, Vec4};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextureAnim {
    pub mode: u8,
    pub face: i8,
    pub size_x: u8,
    pub size_y: u8,
    pub start: f32,
    pub length: f32,
    pub rate: f32,
}

impl TextureAnim {
    pub const ON: u8 = 0x01;
    pub const LOOP: u8 = 0x02;
    pub const REVERSE: u8 = 0x04;
    pub const PING_PONG: u8 = 0x08;
    pub const SMOOTH: u8 = 0x10;
    pub const ROTATE: u8 = 0x20;
    pub const SCALE: u8 = 0x40;

    /// TextureAnim block of a compressed update or of the object cache
    /// (LLTextureAnim::unpackTAMessage(LLDataPacker&): sizes as sent).
    pub fn parse(d: &[u8]) -> Option<TextureAnim> {
        if d.len() != 16 {
            return None;
        }
        let f = |o: usize| f32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
        Some(TextureAnim {
            mode: d[0],
            face: d[1] as i8,
            size_x: d[2],
            size_y: d[3],
            start: f(4),
            length: f(8),
            rate: f(12),
        })
    }

    /// TextureAnim block of a full ObjectUpdate
    /// (LLTextureAnim::unpackTAMessage(LLMessageSystem*)): the frame grid is
    /// at least 1 × 1 unless the animation is smooth.
    pub fn parse_message(d: &[u8]) -> Option<TextureAnim> {
        let mut a = Self::parse(d)?;
        if a.mode & Self::SMOOTH == 0 {
            a.size_x = a.size_x.max(1);
            a.size_y = a.size_y.max(1);
        }
        Some(a)
    }
}

/// What an object update says about the object's particle system.
///
/// The raw bytes are parsed viewer-side with
/// `aurora_prim::particles::parse` (`None` there also means "no system").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ParticleUpdate {
    /// Leave the current particle source untouched.
    #[default]
    Keep,
    /// The object has no particle system: kill its source
    /// (`LLViewerObject::deleteParticleSource`; live particles fade out).
    Clear,
    /// New `PSBlock` bytes (legacy 86-byte or size-prefixed new format).
    Set(Vec<u8>),
}

/// A full object description.
/// Sound attached to an object (llLoopSound / llPlaySound), as carried by
/// its updates: a nil id clears it (LLViewerObject::setAttachedSound).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AttachedSound {
    pub id: Uuid,
    pub gain: f32,
    /// LL_SOUND_FLAG_* (loop 1, sync master 2, sync slave 4, queue 16, stop 32).
    pub flags: u8,
    /// Cut-off radius (m, 0 = none: llSetSoundRadius).
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub struct ObjectUpdate {
    pub local_id: u32,
    pub full_id: Uuid,
    pub parent_id: u32,
    pub pcode: u8,
    pub state: u8,
    pub crc: u32,
    pub material: u8,
    pub click_action: u8,
    pub scale: Vec3,
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub acceleration: Vec3,
    pub angular_velocity: Vec3,
    pub update_flags: u32,
    pub owner_id: Uuid,
    pub volume: VolumeParams,
    pub texture_entry: Option<Arc<TextureEntry>>,
    pub extra: ExtraParams,
    pub name_values: String,
    pub text: String,
    pub text_color: [u8; 4],
    pub media_url: String,
    /// Tree species (legacy trees/grass).
    pub tree_species: Option<u8>,
    pub texture_anim: Option<TextureAnim>,
    pub foot_plane: Option<Vec4>,
    /// Particle system data carried by this update.
    pub particles: ParticleUpdate,
    pub sound: AttachedSound,
}

impl ObjectUpdate {
    pub fn is_avatar(&self) -> bool {
        self.pcode == LL_PCODE_LEGACY_AVATAR
    }

    /// Whether a face shows a media of its own (a web page, a video).
    pub fn has_media(&self) -> bool {
        let on_a_face = |te: &Arc<TextureEntry>| te.faces.iter().any(|f| f.has_media());
        !self.media_url.is_empty() || self.texture_entry.as_ref().is_some_and(on_a_face)
    }

    /// A thing that stands in the region, or a part of one: no avatar (`me`:
    /// the user's), and nothing an avatar wears. The state of a prim is its
    /// attachment point, and only what is worn has name values (AttachItemID);
    /// the state of a plant is its species, and plants are never linked.
    pub fn stands_in_region(&self, me: Uuid) -> bool {
        self.full_id != me
            && match self.pcode {
                LL_PCODE_VOLUME => self.state == 0 && self.name_values.is_empty(),
                LL_PCODE_LEGACY_TREE | LL_PCODE_TREE_NEW | LL_PCODE_LEGACY_GRASS => self.parent_id == 0,
                _ => false,
            }
    }

    /// Parse "FirstName STRING RW SV Foo\nLastName STRING RW SV Bar" pairs.
    pub fn name_value(&self, key: &str) -> Option<String> {
        for line in self.name_values.lines() {
            let mut it = line.splitn(5, ' ');
            let name = it.next()?;
            if name == key {
                let _ty = it.next();
                let _class = it.next();
                let _sendto = it.next();
                return it.next().map(|s| s.trim().to_owned());
            }
        }
        None
    }

    /// Attachment point index from the state byte.
    pub fn attachment_point(&self) -> u8 {
        ((self.state & 0xF0) >> 4) | ((self.state & 0x0F) << 4)
    }
}

/// Movement-only update.
#[derive(Debug, Clone)]
pub struct TerseUpdate {
    pub local_id: u32,
    pub state: u8,
    pub is_avatar: bool,
    pub foot_plane: Option<Vec4>,
    pub position: Vec3,
    pub velocity: Vec3,
    pub acceleration: Vec3,
    pub rotation: Quat,
    pub angular_velocity: Vec3,
    pub texture_entry: Option<Arc<TextureEntry>>,
}

#[inline]
pub fn u16_to_f32(v: u16, lower: f32, upper: f32) -> f32 {
    let delta = upper - lower;
    let mut val = v as f32 / 65535.0 * delta + lower;
    // Snap values that are within one quantum of zero.
    let max_error = delta / 65535.0;
    if val.abs() < max_error {
        val = 0.0;
    }
    val
}

struct Dp<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Dp<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }
    fn vec3(&mut self) -> Option<Vec3> {
        Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn vec4(&mut self) -> Option<Vec4> {
        Some(Vec4::new(self.f32()?, self.f32()?, self.f32()?, self.f32()?))
    }
    fn uuid(&mut self) -> Option<Uuid> {
        Uuid::from_slice(self.take(16)?).ok()
    }
    /// NUL-terminated string.
    fn cstr(&mut self) -> Option<String> {
        let rest = self.d.get(self.p..)?;
        let end = rest.iter().position(|&c| c == 0)?;
        let s = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.p += end + 1;
        Some(s)
    }
    /// S32 length-prefixed binary.
    fn binary(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

fn sanitize_quat(q: Quat) -> Quat {
    let n = q.normalize();
    if n.is_finite() { n } else { Quat::IDENTITY }
}

fn sanitize_vec(v: Vec3) -> Vec3 {
    if v.is_finite() { v } else { Vec3::ZERO }
}

fn str_of(b: &[u8]) -> String {
    aurora_msg::field_str(b)
}

fn apply_sculpt(volume: &mut VolumeParams, extra: &ExtraParams) {
    volume.sculpt = extra.sculpt;
}

/// Decode a full (uncompressed) `ObjectUpdate` block.
pub fn parse_full(b: &msgs::object_update::ObjectData) -> Option<ObjectUpdate> {
    let mut dp = Dp::new(&b.object_data);
    let mut foot_plane = None;
    let (position, velocity, acceleration, rotation, angular_velocity) = match b.object_data.len() {
        76 | 140 | 60 | 124 => {
            if matches!(b.object_data.len(), 76 | 140) {
                foot_plane = Some(dp.vec4()?);
            }
            let pos = dp.vec3()?;
            let vel = dp.vec3()?;
            let acc = dp.vec3()?;
            let rot = aurora_msg::unpack_quat(dp.vec3()?);
            let angv = dp.vec3()?;
            (pos, vel, acc, rot, angv)
        }
        _ => return None,
    };
    let raw = RawShape {
        path_curve: b.path_curve,
        profile_curve: b.profile_curve,
        path_begin: b.path_begin,
        path_end: b.path_end,
        path_scale_x: b.path_scale_x,
        path_scale_y: b.path_scale_y,
        path_shear_x: b.path_shear_x,
        path_shear_y: b.path_shear_y,
        path_twist: b.path_twist,
        path_twist_begin: b.path_twist_begin,
        path_radius_offset: b.path_radius_offset,
        path_taper_x: b.path_taper_x,
        path_taper_y: b.path_taper_y,
        path_revolutions: b.path_revolutions,
        path_skew: b.path_skew,
        profile_begin: b.profile_begin,
        profile_end: b.profile_end,
        profile_hollow: b.profile_hollow,
    };
    let extra = parse_extra_params(&b.extra_params);
    let mut volume = raw.to_params();
    apply_sculpt(&mut volume, &extra);
    let mut text_color = [0u8; 4];
    if b.text_color.len() == 4 {
        text_color.copy_from_slice(&b.text_color);
        text_color[3] = 255 - text_color[3];
    }
    let tree_species = if matches!(b.p_code, 0xFF | 0x6F | 0x5F) {
        b.data.first().copied()
    } else {
        None
    };
    Some(ObjectUpdate {
        local_id: b.id,
        full_id: b.full_id,
        parent_id: b.parent_id,
        pcode: b.p_code,
        state: b.state,
        crc: b.crc,
        material: b.material,
        click_action: b.click_action,
        scale: sanitize_vec(b.scale),
        position: sanitize_vec(position),
        rotation: sanitize_quat(rotation),
        velocity: sanitize_vec(velocity),
        acceleration: sanitize_vec(acceleration),
        angular_velocity: sanitize_vec(angular_velocity),
        update_flags: b.update_flags,
        owner_id: b.owner_id,
        volume,
        texture_entry: parse_texture_entry(&b.texture_entry).map(Arc::new),
        extra,
        name_values: str_of(&b.name_value),
        text: str_of(&b.text),
        text_color,
        media_url: str_of(&b.media_url),
        tree_species,
        texture_anim: TextureAnim::parse_message(&b.texture_anim),
        foot_plane,
        sound: AttachedSound {
            id: b.sound,
            gain: b.gain,
            flags: b.flags,
            radius: b.radius,
        },
        // Full updates always carry PSBlock; empty means no system.
        particles: if b.ps_block.is_empty() {
            ParticleUpdate::Clear
        } else {
            ParticleUpdate::Set(b.ps_block.clone())
        },
    })
}

/// The parent's local id of one `ObjectUpdateCompressed` data blob (0 for a
/// root), read from its fixed header without decoding the rest: the object
/// cache finds the children of a killed root with it (objcache.rs `kill`).
pub fn compressed_parent(data: &[u8]) -> Option<u32> {
    let mut dp = Dp::new(data);
    // full id, local id, pcode, state, crc, material, click action, scale,
    // position, rotation: as in `parse_compressed`
    dp.take(16 + 4 + 1 + 1 + 4 + 1 + 1 + 12 + 12 + 12)?;
    let flags = dp.u32()?;
    dp.take(16)?; // owner id
    if flags & 0x80 != 0 {
        dp.take(12)?; // angular velocity
    }
    Some(if flags & 0x20 != 0 { dp.u32()? } else { 0 })
}

/// The id and local id of an `ObjectUpdateCompressed` blob, what comes first
/// in it: to name one that does not decode.
pub fn compressed_ids(data: &[u8]) -> Option<(Uuid, u32)> {
    let mut dp = Dp::new(data);
    Some((dp.uuid()?, dp.u32()?))
}

/// Decode one `ObjectUpdateCompressed` data blob.
pub fn parse_compressed(data: &[u8], update_flags: u32) -> Option<ObjectUpdate> {
    let mut dp = Dp::new(data);
    let full_id = dp.uuid()?;
    let local_id = dp.u32()?;
    let pcode = dp.u8()?;
    let state = dp.u8()?;
    let crc = dp.u32()?;
    let material = dp.u8()?;
    let click_action = dp.u8()?;
    let scale = dp.vec3()?;
    let position = dp.vec3()?;
    let rotation = aurora_msg::unpack_quat(dp.vec3()?);
    let flags = dp.u32()?;
    let owner_id = dp.uuid()?;

    let mut angular_velocity = Vec3::ZERO;
    if flags & 0x80 != 0 {
        angular_velocity = dp.vec3()?;
    }
    let parent_id = if flags & 0x20 != 0 { dp.u32()? } else { 0 };
    let mut tree_species = None;
    if flags & 0x2 != 0 {
        tree_species = Some(dp.u8()?);
    } else if flags & 0x1 != 0 {
        let _size = dp.u32()?;
        let _ = dp.binary()?;
    }
    let mut text = String::new();
    let mut text_color = [0u8; 4];
    if flags & 0x4 != 0 {
        text = dp.cstr()?;
        let c = dp.take(4)?;
        text_color = [c[0], c[1], c[2], 255 - c[3]];
    }
    let mut media_url = String::new();
    if flags & 0x200 != 0 {
        media_url = dp.cstr()?;
    }
    // LLViewerObject::processUpdateMessage reads the legacy block here.
    // LLVOVolume::processUpdateMessage reads the extended block (0x400)
    // after the texture entry and animation below, not at this position.
    let particles = if flags & 0x8 != 0 {
        ParticleUpdate::Set(dp.take(86)?.to_vec())
    } else if flags & 0x400 != 0 {
        ParticleUpdate::Keep
    } else {
        ParticleUpdate::Clear
    };
    // Extra params: count, then {u16 type, binary}
    let ep_start = dp.p;
    let n = dp.u8()?;
    for _ in 0..n {
        dp.u16()?;
        dp.binary()?;
    }
    let extra = parse_extra_params(&data[ep_start..dp.p]);

    let mut sound = AttachedSound::default();
    if flags & 0x10 != 0 {
        sound = AttachedSound {
            id: dp.uuid()?,
            gain: dp.f32()?,
            flags: dp.u8()?,
            radius: dp.f32()?,
        };
    }
    let mut name_values = String::new();
    if flags & 0x100 != 0 {
        name_values = dp.cstr()?;
    }

    // Volume params (path then profile)
    let raw = RawShape {
        path_curve: dp.u8()?,
        path_begin: dp.u16()?,
        path_end: dp.u16()?,
        path_scale_x: dp.u8()?,
        path_scale_y: dp.u8()?,
        path_shear_x: dp.u8()?,
        path_shear_y: dp.u8()?,
        path_twist: dp.u8()? as i8,
        path_twist_begin: dp.u8()? as i8,
        path_radius_offset: dp.u8()? as i8,
        path_taper_x: dp.u8()? as i8,
        path_taper_y: dp.u8()? as i8,
        path_revolutions: dp.u8()?,
        path_skew: dp.u8()? as i8,
        profile_curve: dp.u8()?,
        profile_begin: dp.u16()?,
        profile_end: dp.u16()?,
        profile_hollow: dp.u16()?,
    };
    let mut volume = raw.to_params();
    apply_sculpt(&mut volume, &extra);

    let te = dp.binary().unwrap_or(&[]);
    let texture_entry = parse_texture_entry(te).map(Arc::new);

    let mut texture_anim = None;
    if flags & 0x40 != 0
        && let Some(ta) = dp.binary()
    {
        texture_anim = TextureAnim::parse(ta);
    }
    let particles = if flags & 0x400 != 0 {
        let start = dp.p;
        // Two S32-sized blocks: LLPartSysData followed by LLPartData.
        // A malformed system deletes its source without dropping the object
        // (LLViewerObject::unpackParticleSource / LLPartSysData::unpack).
        if dp.binary().is_some() && dp.binary().is_some() {
            ParticleUpdate::Set(data[start..dp.p].to_vec())
        } else {
            ParticleUpdate::Clear
        }
    } else {
        particles
    };

    Some(ObjectUpdate {
        local_id,
        full_id,
        parent_id,
        pcode,
        state,
        crc,
        material,
        click_action,
        scale: sanitize_vec(scale),
        position: sanitize_vec(position),
        rotation: sanitize_quat(rotation),
        velocity: Vec3::ZERO,
        acceleration: Vec3::ZERO,
        angular_velocity: sanitize_vec(angular_velocity),
        update_flags,
        owner_id,
        volume,
        texture_entry,
        extra,
        name_values,
        text,
        text_color,
        media_url,
        tree_species,
        texture_anim,
        foot_plane: None,
        particles,
        sound,
    })
}

/// The inverse of [`parse_compressed`], for the viewer's own copies of an
/// object (the worn-object cache): the layout of
/// `LLViewerObjectList::processCompressedObjectUpdate`. The particle system
/// is not written (it reads back as none), nor the velocity and
/// acceleration, which the compressed form does not carry.
pub fn encode_compressed(u: &ObjectUpdate) -> Vec<u8> {
    fn f32s(out: &mut Vec<u8>, v: &[f32]) {
        for f in v {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    fn cstr(out: &mut Vec<u8>, s: &str) {
        out.extend(s.bytes().filter(|&b| b != 0));
        out.push(0);
    }
    fn binary(out: &mut Vec<u8>, d: &[u8]) {
        out.extend_from_slice(&(d.len() as u32).to_le_bytes());
        out.extend_from_slice(d);
    }
    let mut flags = 0u32;
    if u.angular_velocity != Vec3::ZERO {
        flags |= 0x80;
    }
    if u.parent_id != 0 {
        flags |= 0x20;
    }
    if u.tree_species.is_some() {
        flags |= 0x2;
    }
    if !u.text.is_empty() {
        flags |= 0x4;
    }
    if !u.media_url.is_empty() {
        flags |= 0x200;
    }
    if !u.sound.id.is_nil() {
        flags |= 0x10;
    }
    if !u.name_values.is_empty() {
        flags |= 0x100;
    }
    if u.texture_anim.is_some() {
        flags |= 0x40;
    }
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(u.full_id.as_bytes());
    out.extend_from_slice(&u.local_id.to_le_bytes());
    out.extend_from_slice(&[u.pcode, u.state]);
    out.extend_from_slice(&u.crc.to_le_bytes());
    out.extend_from_slice(&[u.material, u.click_action]);
    f32s(&mut out, &u.scale.to_array());
    f32s(&mut out, &u.position.to_array());
    // the packed quaternion keeps x, y, z of the one with a positive w
    let q = if u.rotation.w < 0.0 { -u.rotation } else { u.rotation };
    f32s(&mut out, &[q.x, q.y, q.z]);
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(u.owner_id.as_bytes());
    if flags & 0x80 != 0 {
        f32s(&mut out, &u.angular_velocity.to_array());
    }
    if flags & 0x20 != 0 {
        out.extend_from_slice(&u.parent_id.to_le_bytes());
    }
    if let Some(species) = u.tree_species {
        out.push(species);
    }
    if flags & 0x4 != 0 {
        cstr(&mut out, &u.text);
        let c = u.text_color;
        out.extend_from_slice(&[c[0], c[1], c[2], 255 - c[3]]);
    }
    if flags & 0x200 != 0 {
        cstr(&mut out, &u.media_url);
    }
    out.extend_from_slice(&aurora_prim::extra::pack_extra_params(&u.extra));
    if flags & 0x10 != 0 {
        out.extend_from_slice(u.sound.id.as_bytes());
        out.extend_from_slice(&u.sound.gain.to_le_bytes());
        out.push(u.sound.flags);
        out.extend_from_slice(&u.sound.radius.to_le_bytes());
    }
    if flags & 0x100 != 0 {
        cstr(&mut out, &u.name_values);
    }
    let r = u.volume.to_raw();
    out.push(r.path_curve);
    out.extend_from_slice(&r.path_begin.to_le_bytes());
    out.extend_from_slice(&r.path_end.to_le_bytes());
    out.extend_from_slice(&[
        r.path_scale_x,
        r.path_scale_y,
        r.path_shear_x,
        r.path_shear_y,
        r.path_twist as u8,
        r.path_twist_begin as u8,
        r.path_radius_offset as u8,
        r.path_taper_x as u8,
        r.path_taper_y as u8,
        r.path_revolutions,
        r.path_skew as u8,
        r.profile_curve,
    ]);
    out.extend_from_slice(&r.profile_begin.to_le_bytes());
    out.extend_from_slice(&r.profile_end.to_le_bytes());
    out.extend_from_slice(&r.profile_hollow.to_le_bytes());
    let te = u
        .texture_entry
        .as_ref()
        .map(|te| aurora_prim::te::pack_texture_entry(te, te.faces.len()))
        .unwrap_or_default();
    binary(&mut out, &te);
    if let Some(a) = u.texture_anim {
        let mut ta = vec![a.mode, a.face as u8, a.size_x, a.size_y];
        f32s(&mut ta, &[a.start, a.length, a.rate]);
        binary(&mut out, &ta);
    }
    out
}

/// Decode an `ImprovedTerseObjectUpdate` block.
pub fn parse_terse(b: &msgs::improved_terse_object_update::ObjectData) -> Option<TerseUpdate> {
    let mut dp = Dp::new(&b.data);
    let local_id = dp.u32()?;
    let state = dp.u8()?;
    let is_avatar = dp.u8()? != 0;
    let foot_plane = if is_avatar { Some(dp.vec4()?) } else { None };
    let position = dp.vec3()?;
    let mut u = [0u16; 13];
    for v in u.iter_mut() {
        *v = dp.u16()?;
    }
    let velocity = Vec3::new(
        u16_to_f32(u[0], -128.0, 128.0),
        u16_to_f32(u[1], -128.0, 128.0),
        u16_to_f32(u[2], -128.0, 128.0),
    );
    let acceleration = Vec3::new(
        u16_to_f32(u[3], -64.0, 64.0),
        u16_to_f32(u[4], -64.0, 64.0),
        u16_to_f32(u[5], -64.0, 64.0),
    );
    let rotation = Quat::from_xyzw(
        u16_to_f32(u[6], -1.0, 1.0),
        u16_to_f32(u[7], -1.0, 1.0),
        u16_to_f32(u[8], -1.0, 1.0),
        u16_to_f32(u[9], -1.0, 1.0),
    );
    let angular_velocity = Vec3::new(
        u16_to_f32(u[10], -64.0, 64.0),
        u16_to_f32(u[11], -64.0, 64.0),
        u16_to_f32(u[12], -64.0, 64.0),
    );
    let texture_entry = if b.texture_entry.len() > 4 {
        // Terse TE is prefixed with its own u32 size.
        parse_texture_entry(&b.texture_entry[4..]).map(Arc::new)
    } else {
        None
    };
    Some(TerseUpdate {
        local_id,
        state,
        is_avatar,
        foot_plane,
        position: sanitize_vec(position),
        velocity: sanitize_vec(velocity),
        acceleration: sanitize_vec(acceleration),
        rotation: sanitize_quat(rotation),
        angular_velocity: sanitize_vec(angular_velocity),
        texture_entry,
    })
}

/// `LLGenericStreamingMessage::METHOD_GLTF_MATERIAL_OVERRIDE`.
pub const METHOD_GLTF_MATERIAL_OVERRIDE: u16 = 0x4175;

/// Faces an override message can address (`MAX_TES` of applyOverrideMessage).
const MAX_OVERRIDE_TES: usize = 45;

/// Payload of a GLTF material override message (LLGenericStreamingMessage::
/// unpack + LLGLTFMaterialList::applyOverrideMessage): LLSD notation
/// `{'id':<local id>,'te':[faces],'od':[override per face]}`. Returns the
/// local id and the (face, override) pairs; `None` for a malformed message
/// (no `te` array), which LL ignores. Faces outside 0..45 are dropped (LL
/// indexes its table with them unchecked).
pub fn parse_gltf_override(payload: &[u8]) -> Option<(u32, Vec<(u8, aurora_llsd::Llsd)>)> {
    // LL copies at most 7 KB (MAX_SIZE)
    let payload = &payload[..payload.len().min(7 * 1024)];
    let data = aurora_llsd::from_notation(payload).ok()?;
    let local_id = data.get("id").as_i32() as u32;
    let tes = data.get("te");
    if !tes.is_array() {
        return None;
    }
    let od = data.get("od");
    let sides = tes
        .as_array()
        .iter()
        .take(MAX_OVERRIDE_TES)
        .enumerate()
        .filter_map(|(i, te)| {
            let face = u8::try_from(te.as_i32()).ok().filter(|&f| (f as usize) < MAX_OVERRIDE_TES)?;
            Some((face, od.at(i).clone()))
        })
        .collect();
    Some((local_id, sides))
}

/// The worn objects an AvatarAppearance lists, as
/// LLVOAvatar::processAvatarAppearance keeps them in mSimAttachments
/// (indra/newview/llvoavatar.cpp, originally LGPL 2.1): entries with a nil
/// id ("pending") are left out, and an id listed twice counts once, with
/// its last point.
pub fn listed_attachments(blocks: impl IntoIterator<Item = (Uuid, u8)>) -> Vec<(Uuid, u8)> {
    let mut out: Vec<(Uuid, u8)> = Vec::new();
    for (id, point) in blocks {
        if id.is_nil() {
            continue;
        }
        match out.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = point,
            None => out.push((id, point)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_prims_and_plants_that_nobody_wears_stand_in_the_region() {
        use aurora_prim::params::LL_PCODE_LEGACY_PART_SYS;
        let me = Uuid::from_u128(1);
        let of = |pcode: u8, parent_id: u32, state: u8| {
            let mut u = parse_compressed(&[0; 200], 0).expect("decodes");
            (u.pcode, u.parent_id, u.state) = (pcode, parent_id, state);
            u
        };
        assert!(of(LL_PCODE_VOLUME, 0, 0).stands_in_region(me));
        assert!(of(LL_PCODE_VOLUME, 7, 0).stands_in_region(me));
        assert!(!of(LL_PCODE_VOLUME, 7, 0x32).stands_in_region(me));
        for plant in [LL_PCODE_LEGACY_TREE, LL_PCODE_TREE_NEW, LL_PCODE_LEGACY_GRASS] {
            assert!(of(plant, 0, 3).stands_in_region(me), "the state is the species");
            assert!(!of(plant, 7, 3).stands_in_region(me));
        }
        for other in [LL_PCODE_LEGACY_AVATAR, LL_PCODE_LEGACY_PART_SYS, 0] {
            assert!(!of(other, 0, 0).stands_in_region(me));
        }
        let mut u = of(LL_PCODE_VOLUME, 0, 0);
        u.full_id = me;
        assert!(!u.stands_in_region(me));
    }

    #[test]
    fn an_encoded_object_reads_back_the_same() {
        use aurora_prim::params::SculptParams;
        let raw = RawShape {
            path_curve: 16,
            profile_curve: 1,
            path_begin: 100,
            path_end: 200,
            path_scale_x: 100,
            path_scale_y: 150,
            path_shear_x: 3,
            path_shear_y: 250,
            path_twist: -5,
            path_twist_begin: 7,
            path_radius_offset: 2,
            path_taper_x: -10,
            path_taper_y: 20,
            path_revolutions: 4,
            path_skew: -3,
            profile_begin: 500,
            profile_end: 1000,
            profile_hollow: 2000,
        };
        let extra = ExtraParams {
            sculpt: Some(SculptParams {
                texture: Uuid::from_u128(77),
                sculpt_type: 5,
            }),
            render_materials: vec![(1, Uuid::from_u128(78))],
            ..Default::default()
        };
        let mut volume = raw.to_params();
        volume.sculpt = extra.sculpt;
        let mut te = TextureEntry::default();
        te.faces[0].texture = Uuid::from_u128(5);
        te.faces[1].color = [1.0, 0.0, 0.0, 0.5];
        te.faces[2].glow = 1.0;
        // what the wire keeps of it
        let te = parse_texture_entry(&aurora_prim::te::pack_texture_entry(&te, te.faces.len())).expect("te");
        let u = ObjectUpdate {
            local_id: 42,
            full_id: Uuid::from_u128(9),
            parent_id: 7,
            pcode: aurora_prim::params::LL_PCODE_VOLUME,
            state: 0x23,
            crc: 1234,
            material: 3,
            click_action: 1,
            scale: Vec3::new(0.5, 1.0, 2.0),
            position: Vec3::new(0.1, -0.2, 0.3),
            rotation: Quat::from_rotation_z(-2.5),
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::new(0.0, 0.0, 1.0),
            update_flags: 0x10,
            owner_id: Uuid::from_u128(3),
            volume,
            texture_entry: Some(Arc::new(te)),
            extra,
            name_values: "AttachItemID STRING RW SV 00000000-0000-0000-0000-000000000011".into(),
            text: "hello".into(),
            text_color: [10, 20, 30, 200],
            media_url: "https://example.invalid/".into(),
            tree_species: None,
            texture_anim: Some(TextureAnim {
                mode: TextureAnim::ON | TextureAnim::LOOP,
                face: -1,
                size_x: 4,
                size_y: 2,
                start: 0.0,
                length: 8.0,
                rate: 2.0,
            }),
            foot_plane: None,
            particles: ParticleUpdate::Clear,
            sound: AttachedSound {
                id: Uuid::from_u128(66),
                gain: 0.5,
                flags: 1,
                radius: 10.0,
            },
        };
        let back = parse_compressed(&encode_compressed(&u), u.update_flags).expect("decodes");
        // the parent read alone, after an angular velocity
        assert_eq!(compressed_parent(&encode_compressed(&u)), Some(7));
        assert_eq!(
            (back.local_id, back.full_id, back.parent_id, back.pcode),
            (42, u.full_id, 7, u.pcode)
        );
        assert_eq!((back.state, back.crc, back.material, back.click_action), (0x23, 1234, 3, 1));
        assert_eq!((back.scale, back.position), (u.scale, u.position));
        assert!(back.rotation.angle_between(u.rotation) < 1e-5);
        assert_eq!(back.angular_velocity, u.angular_velocity);
        assert_eq!(back.owner_id, u.owner_id);
        assert_eq!(back.volume, u.volume);
        assert_eq!(back.texture_entry, u.texture_entry);
        assert_eq!(back.extra, u.extra);
        assert_eq!((back.name_values, back.text, back.media_url), (u.name_values, u.text, u.media_url));
        assert_eq!(back.text_color, u.text_color);
        assert_eq!(back.texture_anim, u.texture_anim);
        assert_eq!(back.sound, u.sound);
        assert_eq!(back.particles, ParticleUpdate::Clear);

        // a root with nothing optional
        let bare = ObjectUpdate {
            parent_id: 0,
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
            name_values: String::new(),
            text: String::new(),
            media_url: String::new(),
            texture_anim: None,
            sound: AttachedSound::default(),
            extra: ExtraParams::default(),
            ..u
        };
        let back = parse_compressed(&encode_compressed(&bare), 0).expect("decodes");
        assert_eq!((back.parent_id, back.texture_entry.is_none(), back.texture_anim), (0, true, None));
        assert_eq!(compressed_parent(&encode_compressed(&bare)), Some(0));
        assert_eq!(compressed_parent(&[0; 10]), None, "too short");
        assert_eq!(back.extra, ExtraParams::default());
    }

    #[test]
    fn listed_attachments_skip_pending_entries_and_repeats() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let listed = listed_attachments([(a, 2), (Uuid::nil(), 9), (b, 5), (a, 7)]);
        assert_eq!(listed, vec![(a, 7), (b, 5)]);
        assert!(listed_attachments([(Uuid::nil(), 1)]).is_empty());
    }

    #[test]
    fn zero_subtype_sculpt_survives_full_and_compressed_updates() {
        use aurora_prim::params::*;
        let texture = Uuid::from_u128(587);
        for flags in [
            0,
            LL_SCULPT_FLAG_INVERT,
            LL_SCULPT_FLAG_MIRROR,
            LL_SCULPT_FLAG_INVERT | LL_SCULPT_FLAG_MIRROR,
        ] {
            let sculpt = SculptParams {
                texture,
                sculpt_type: flags,
            };
            let payload = aurora_prim::extra::pack_sculpt(&sculpt);
            let mut extra = vec![1];
            extra.extend(aurora_prim::extra::PARAMS_SCULPT.to_le_bytes());
            extra.extend((payload.len() as u32).to_le_bytes());
            extra.extend(payload);
            let full = msgs::object_update::ObjectData {
                p_code: LL_PCODE_VOLUME,
                path_curve: LL_PCODE_PATH_CIRCLE,
                profile_curve: LL_PCODE_PROFILE_CIRCLE,
                path_scale_x: 100,
                path_scale_y: 175,
                object_data: vec![0; 60],
                extra_params: extra.clone(),
                ..Default::default()
            };
            let mut compressed = vec![0; 84];
            compressed[20] = LL_PCODE_VOLUME;
            compressed.extend(extra);
            let mut shape = [0; 23];
            shape[0] = LL_PCODE_PATH_CIRCLE;
            shape[5] = 100;
            shape[6] = 175;
            shape[16] = LL_PCODE_PROFILE_CIRCLE;
            compressed.extend(shape);
            compressed.extend(0u32.to_le_bytes());
            for update in [parse_full(&full).unwrap(), parse_compressed(&compressed, 0).unwrap()] {
                assert_eq!(update.extra.sculpt, Some(sculpt));
                assert_eq!(update.volume.sculpt, Some(sculpt));
                assert!(update.volume.is_sculpt());
                assert!(!update.volume.is_mesh());
            }
        }
    }

    fn compressed_particle_object(flags: u32, legacy: &[u8], extended: &[u8]) -> Vec<u8> {
        let mut d = vec![0; 84];
        d[16..20].copy_from_slice(&7u32.to_le_bytes());
        d[20] = 47;
        d[64..68].copy_from_slice(&flags.to_le_bytes());
        d.extend_from_slice(legacy);
        d.push(0); // extra parameters
        d.extend_from_slice(&[0; 23]); // volume parameters
        d.extend_from_slice(&0u32.to_le_bytes()); // texture entry
        if flags & 0x40 != 0 {
            d.extend_from_slice(&16u32.to_le_bytes());
            d.extend_from_slice(&[3, 255, 1, 1]);
            for v in [0.0f32, 1.0, 2.0] {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        d.extend_from_slice(extended);
        d
    }

    #[test]
    fn compressed_flexible_path_keeps_its_extra_params() {
        use aurora_prim::params::*;

        let flexible = aurora_prim::extra::FlexibleParams {
            softness: 2,
            tension: 0.7,
            air_friction: 0.5,
            gravity: -0.3,
            wind_sensitivity: 0.8,
            user_force: glam::Vec3::new(0.1, 0.2, 0.3),
        };
        let payload = aurora_prim::extra::pack_flexible(&flexible);
        let mut data = vec![0; 84];
        data[20] = LL_PCODE_VOLUME;
        data.push(1); // one extra parameter
        data.extend_from_slice(&aurora_prim::extra::PARAMS_FLEXIBLE.to_le_bytes());
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(&payload);
        let mut shape = [0; 23];
        shape[0] = LL_PCODE_PATH_FLEXIBLE;
        shape[16] = LL_PCODE_PROFILE_CIRCLE;
        data.extend_from_slice(&shape);
        data.extend_from_slice(&0u32.to_le_bytes()); // empty texture entry

        let update = parse_compressed(&data, 0).expect("compressed flexible object");
        assert_eq!(update.volume.path.curve_type, LL_PCODE_PATH_FLEXIBLE);
        let decoded = update.extra.flexible.expect("flexible parameters");
        assert_eq!(decoded.softness, flexible.softness);
        assert!((decoded.tension - flexible.tension).abs() < 1e-6);
        assert!((decoded.air_friction - flexible.air_friction).abs() < 1e-6);
        assert!((decoded.gravity - flexible.gravity).abs() < 1e-5);
        assert!((decoded.wind_sensitivity - flexible.wind_sensitivity).abs() < 1e-6);
        assert!(decoded.user_force.abs_diff_eq(flexible.user_force, 1e-6));
    }

    #[test]
    fn compressed_extended_particles_follow_texture_animation() {
        use aurora_prim::particles::*;
        let mut legacy = [0; PS_LEGACY_DATA_BLOCK_SIZE];
        legacy[..4].copy_from_slice(&123u32.to_le_bytes());
        legacy[8] = LL_PART_SRC_PATTERN_ANGLE;
        legacy[36..52].copy_from_slice(Uuid::from_u128(456).as_bytes());
        legacy[68..72].copy_from_slice(&(LL_PART_EMISSIVE_MASK | LL_PART_FOLLOW_VELOCITY_MASK | LL_PART_DATA_GLOW).to_le_bytes());
        legacy[72..74].copy_from_slice(&512u16.to_le_bytes()); // 2 s
        legacy[74..78].copy_from_slice(&[255, 255, 255, 51]);
        legacy[78..82].copy_from_slice(&[255, 255, 255, 0]);
        legacy[82..86].copy_from_slice(&[4, 128, 2, 80]); // thin 4 m streak
        let mut extended = (PS_SYS_DATA_BLOCK_SIZE as u32).to_le_bytes().to_vec();
        extended.extend_from_slice(&legacy[..68]);
        extended.extend_from_slice(&20u32.to_le_bytes());
        extended.extend_from_slice(&legacy[68..]);
        extended.extend_from_slice(&[3, 0]); // glow
        for flags in [0x400, 0x440] {
            let d = compressed_particle_object(flags, &[], &extended);
            let o = parse_compressed(&d, 0).expect("extended particle object");
            assert_eq!(o.texture_anim.is_some(), flags & 0x40 != 0);
            assert_eq!(o.particles, ParticleUpdate::Set(extended.clone()));
            let ParticleUpdate::Set(bytes) = o.particles else {
                panic!("missing particles")
            };
            let ps = parse(&bytes).expect("decoded extended system");
            assert_eq!(ps.part_image_id, Uuid::from_u128(456));
            assert_eq!(ps.part.start_scale, glam::Vec2::new(0.125, 4.0));
            assert_eq!(ps.part.start_color[3], 0.2);
            assert_eq!(ps.part.start_glow, 3.0 / 255.0);
        }
    }

    #[test]
    fn compressed_legacy_and_removed_particles() {
        let legacy = vec![0; 86];
        let d = compressed_particle_object(0x8, &legacy, &[]);
        assert_eq!(
            parse_compressed(&d, 0).expect("legacy object").particles,
            ParticleUpdate::Set(legacy)
        );
        let d = compressed_particle_object(0, &[], &[]);
        assert_eq!(parse_compressed(&d, 0).expect("no particles").particles, ParticleUpdate::Clear);
    }

    #[test]
    fn compressed_truncated_particles_preserve_object() {
        let mut extended = 68u32.to_le_bytes().to_vec();
        extended.extend_from_slice(&[0; 68]);
        extended.extend_from_slice(&20u32.to_le_bytes());
        extended.extend_from_slice(&[0; 20]);
        for n in 0..extended.len() {
            let d = compressed_particle_object(0x400, &[], &extended[..n]);
            let o = parse_compressed(&d, 0).expect("object retained despite truncated particle data");
            assert_eq!(o.particles, ParticleUpdate::Clear);
        }
        let d = compressed_particle_object(0x400, &[], &u32::MAX.to_le_bytes());
        assert_eq!(
            parse_compressed(&d, 0).expect("invalid block size").particles,
            ParticleUpdate::Clear
        );
    }

    #[test]
    fn gltf_override_message() {
        let (id, sides) = parse_gltf_override(b"{'id':i1234,'te':[i0,i2,i99,i-1],'od':[{'ti':[{'s':[r10,r10]}]},{'mf':r0}]}\0").unwrap();
        assert_eq!(id, 1234);
        assert_eq!(sides.len(), 2, "out of range faces are dropped");
        assert_eq!(sides[0].0, 0);
        assert_eq!(sides[0].1.get("ti").at(0).get("s").at(0).as_f64(), 10.0);
        assert_eq!(sides[1].0, 2);
        let (_, cleared) = parse_gltf_override(b"{'id':i7,'te':[],'od':[]}").unwrap();
        assert!(cleared.is_empty());
        assert!(parse_gltf_override(b"{'id':i7}").is_none());
        assert!(parse_gltf_override(b"garbage").is_none());
    }

    #[test]
    fn texture_anim_blocks() {
        // ANIM_ON | LOOP, all sides, 0 × 0 grid, start 1, length 2, rate -0.5
        let mut d = vec![0x03, 0xFF, 0, 0];
        for v in [1.0f32, 2.0, -0.5] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let a = TextureAnim::parse(&d).expect("16 bytes");
        assert_eq!((a.mode, a.face, a.size_x, a.size_y), (3, -1, 0, 0));
        assert_eq!((a.start, a.length, a.rate), (1.0, 2.0, -0.5));
        let m = TextureAnim::parse_message(&d).expect("16 bytes");
        assert_eq!((m.size_x, m.size_y), (1, 1));
        d[0] |= TextureAnim::SMOOTH;
        let m = TextureAnim::parse_message(&d).expect("16 bytes");
        assert_eq!((m.size_x, m.size_y), (0, 0));
        assert!(TextureAnim::parse(&d[..15]).is_none());
    }

    #[test]
    fn u16_quant() {
        assert_eq!(u16_to_f32(32767, -1.0, 1.0), 0.0);
        assert!((u16_to_f32(65535, -1.0, 1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn compressed_garbage_is_safe() {
        for n in 0..200 {
            let d: Vec<u8> = (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(7)).collect();
            let _ = parse_compressed(&d, 0);
        }
    }

    #[test]
    fn name_values() {
        let mut o = parse_compressed(&[0u8; 0], 0);
        assert!(o.is_none());
        o = Some(ObjectUpdate {
            local_id: 1,
            full_id: Uuid::nil(),
            parent_id: 0,
            pcode: 47,
            state: 0,
            crc: 0,
            material: 0,
            click_action: 0,
            scale: Vec3::ONE,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            update_flags: 0,
            owner_id: Uuid::nil(),
            volume: Default::default(),
            texture_entry: None,
            extra: Default::default(),
            name_values: "FirstName STRING RW SV Jane\nLastName STRING RW SV Resident\nTitle STRING RW SV Group Name".into(),
            text: String::new(),
            text_color: [0; 4],
            media_url: String::new(),
            tree_species: None,
            texture_anim: None,
            foot_plane: None,
            particles: ParticleUpdate::Keep,
            sound: Default::default(),
        });
        let o = o.unwrap();
        assert_eq!(o.name_value("FirstName").as_deref(), Some("Jane"));
        assert_eq!(o.name_value("Title").as_deref(), Some("Group Name"));
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/lljoint.h, llcharacter/llkeyframemotion.cpp,
//   llcharacter/llkeyframemotion.h, llcharacter/llmotioncontroller.cpp,
//   llcharacter/llmotioncontroller.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Keyframe animation assets (`animatn`), port of
//! `LLKeyframeMotion::deserialize` (indra/llcharacter/llkeyframemotion.cpp,
//! Linden Research, originally LGPL 2.1).

use crate::{AssetError, ByteReader};
use glam::{Quat, Vec3};
use std::marker::PhantomData;

const MAX_ANIM_DURATION: f32 = 60.0;
const MAX_JOINTS: usize = 256;
const MAX_KEYS: usize = 16384;
/// How far an animation may move a joint on each axis (m).
pub const LL_MAX_PELVIS_OFFSET: f32 = 5.0;

#[derive(Debug, Clone, PartialEq)]
pub struct RotKey {
    pub time: f32,
    pub rotation: Quat,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PosKey {
    pub time: f32,
    pub position: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JointMotion {
    pub joint_name: String,
    pub priority: i32,
    pub rot_keys: Vec<RotKey>,
    pub pos_keys: Vec<PosKey>,
}

/// A keyframe animation. Its joints are `JointMotion`, whose keys can be
/// edited, or `StoredJoint` (`StoredAnimation`), whose keys are kept small.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation<J = JointMotion> {
    pub base_priority: i32,
    pub duration: f32,
    pub emote_name: String,
    pub loop_in: f32,
    pub loop_out: f32,
    pub looping: bool,
    /// Elapsed time after which a loop stops itself, from its raw loop
    /// points (`legacy_loop_end`); `None` for a loop that never does and
    /// for one-shots, whose timed stop comes from the duration.
    pub ends_after: Option<f32>,
    pub ease_in: f32,
    pub ease_out: f32,
    pub hand_pose: u32,
    pub joints: Vec<J>,
}

/// An animation kept for playback. Downloaded animations stay for the whole
/// session, as in the Second Life viewer (LLKeyframeDataCache), so their keys
/// keep the size they have in the file.
pub type StoredAnimation = Animation<StoredJoint>;

#[derive(Debug, Clone, PartialEq)]
pub struct StoredJoint {
    pub joint_name: String,
    pub priority: i32,
    pub rot_keys: Keys<RotKey>,
    pub pos_keys: Keys<PosKey>,
}

/// The keys of one track, sorted by time, without two at the same time.
#[derive(Debug, Clone, PartialEq)]
pub enum Keys<K> {
    /// Keys no file holds in 16 bits: those of a version 0.1 file, and of an
    /// animation built in code.
    Full(Vec<K>),
    /// The four numbers of each key as a version 1.0 file has them, 8 bytes a
    /// key where a `RotKey` takes 32. Unpacked each time one is read, by the
    /// same steps as `parse_animation`, so both give the same values.
    Packed { duration: f32, keys: Box<[[u16; 4]]> },
}

/// One key of a track: a time and three numbers in the file.
pub trait Key: Clone {
    type Value: Copy;
    /// The names of the three numbers, for the error of a file cut short.
    const FIELDS: [&'static str; 3];
    const INVALID: &'static str;
    fn unpack(raw: [u16; 4], duration: f32) -> Self;
    /// The key of a version 0.1 file.
    fn from_old(time: f32, v: Vec3) -> Self;
    fn time(&self) -> f32;
    fn value(&self) -> Self::Value;
    fn is_finite(&self) -> bool;
    fn between(a: Self::Value, b: Self::Value, u: f32) -> Self::Value;
}

fn unpack_time(raw: [u16; 4], duration: f32) -> f32 {
    u16_to_f32(raw[0], 0.0, duration)
}

fn unpack_vec(raw: [u16; 4], limit: f32) -> Vec3 {
    Vec3::new(
        u16_to_f32(raw[1], -limit, limit),
        u16_to_f32(raw[2], -limit, limit),
        u16_to_f32(raw[3], -limit, limit),
    )
}

impl Key for RotKey {
    type Value = Quat;
    const FIELDS: [&'static str; 3] = ["rx", "ry", "rz"];
    const INVALID: &'static str = "animation rotation key";
    fn unpack(raw: [u16; 4], duration: f32) -> Self {
        Self {
            time: unpack_time(raw, duration),
            rotation: unpack_quat(unpack_vec(raw, 1.0)),
        }
    }
    fn from_old(time: f32, v: Vec3) -> Self {
        Self {
            time,
            rotation: ll_euler(v),
        }
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn value(&self) -> Quat {
        self.rotation
    }
    fn is_finite(&self) -> bool {
        self.time.is_finite() && self.rotation.is_finite()
    }
    fn between(a: Quat, b: Quat, u: f32) -> Quat {
        a.slerp(b, u)
    }
}

impl Key for PosKey {
    type Value = Vec3;
    const FIELDS: [&'static str; 3] = ["px", "py", "pz"];
    const INVALID: &'static str = "animation position key";
    fn unpack(raw: [u16; 4], duration: f32) -> Self {
        Self {
            time: unpack_time(raw, duration),
            position: unpack_vec(raw, LL_MAX_PELVIS_OFFSET),
        }
    }
    fn from_old(time: f32, position: Vec3) -> Self {
        // LLKeyframeMotion::deserialize ("MAINT-6162"): no farther than a
        // version 1.0 key reaches. (f32::clamp keeps a NaN, left out then)
        let reach = |v: f32| v.clamp(-LL_MAX_PELVIS_OFFSET, LL_MAX_PELVIS_OFFSET);
        Self {
            time,
            position: Vec3::new(reach(position.x), reach(position.y), reach(position.z)),
        }
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn value(&self) -> Vec3 {
        self.position
    }
    fn is_finite(&self) -> bool {
        self.time.is_finite() && self.position.is_finite()
    }
    fn between(a: Vec3, b: Vec3, u: f32) -> Vec3 {
        a.lerp(b, u)
    }
}

impl<K: Key> Keys<K> {
    /// `count` keys of a file. Keys that are not finite are left out.
    fn read(r: &mut ByteReader, count: usize, old_version: bool, duration: f32, upload: bool) -> Result<Self, AssetError> {
        let [x, y, z] = K::FIELDS;
        let check = |key: &K| {
            if upload && !(key.is_finite() && (0.0..=duration).contains(&key.time())) {
                return Err(AssetError::invalid(K::INVALID));
            }
            Ok(())
        };
        if old_version {
            let mut keys = Vec::with_capacity(count);
            for _ in 0..count {
                let time = r.f32("time")?;
                let key = K::from_old(time, Vec3::new(r.f32(x)?, r.f32(y)?, r.f32(z)?));
                check(&key)?;
                if key.is_finite() {
                    keys.push(key);
                }
            }
            sort_keys(&mut keys, K::time);
            return Ok(Self::Full(keys));
        }
        let mut keys = Vec::with_capacity(count);
        for _ in 0..count {
            let raw = [r.u16("time")?, r.u16(x)?, r.u16(y)?, r.u16(z)?];
            check(&K::unpack(raw, duration))?;
            keys.push(raw);
        }
        sort_keys(&mut keys, |raw| unpack_time(*raw, duration));
        Ok(Self::Packed {
            duration,
            keys: keys.into_boxed_slice(),
        })
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Full(keys) => keys.len(),
            Self::Packed { keys, .. } => keys.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = K> + '_ {
        let (full, packed, duration) = match self {
            Self::Full(keys) => (keys.as_slice(), &[][..], 0.0),
            Self::Packed { duration, keys } => (&[][..], &keys[..], *duration),
        };
        full.iter().cloned().chain(packed.iter().map(move |raw| K::unpack(*raw, duration)))
    }

    fn into_vec(self) -> Vec<K> {
        match self {
            Self::Full(keys) => keys,
            Self::Packed { .. } => self.iter().collect(),
        }
    }

    fn sample(&self, t: f32, range: Option<(f32, f32)>, cursor: Option<&mut u16>) -> Option<K::Value> {
        match self {
            Self::Full(keys) => sample_curve(keys.as_slice(), t, range, cursor),
            Self::Packed { duration, keys } => sample_curve(
                &PackedTrack {
                    duration: *duration,
                    keys,
                    key: PhantomData::<K>,
                },
                t,
                range,
                cursor,
            ),
        }
    }
}

impl<K> From<Vec<K>> for Keys<K> {
    fn from(keys: Vec<K>) -> Self {
        Self::Full(keys)
    }
}

/// LLKeyframeMotion::deserialize assigns mKeys[time]: the last serialized
/// value wins when quantized timestamps coincide.
fn sort_keys<K: Clone>(keys: &mut Vec<K>, time: impl Fn(&K) -> f32) {
    keys.sort_by(|a, b| time(a).total_cmp(&time(b)));
    keys.dedup_by(|later, earlier| {
        let same = time(later) == time(earlier);
        if same {
            *earlier = later.clone();
        }
        same
    });
}

impl From<StoredJoint> for JointMotion {
    fn from(joint: StoredJoint) -> Self {
        Self {
            joint_name: joint.joint_name,
            priority: joint.priority,
            rot_keys: joint.rot_keys.into_vec(),
            pos_keys: joint.pos_keys.into_vec(),
        }
    }
}

impl From<JointMotion> for StoredJoint {
    fn from(joint: JointMotion) -> Self {
        Self {
            joint_name: joint.joint_name,
            priority: joint.priority,
            rot_keys: joint.rot_keys.into(),
            pos_keys: joint.pos_keys.into(),
        }
    }
}

impl From<StoredAnimation> for Animation {
    fn from(animation: StoredAnimation) -> Self {
        animation.with_joints()
    }
}

impl From<Animation> for StoredAnimation {
    fn from(animation: Animation) -> Self {
        animation.with_joints()
    }
}

#[inline]
fn u16_to_f32(v: u16, lower: f32, upper: f32) -> f32 {
    let delta = upper - lower;
    let mut val = v as f32 / 65535.0 * delta + lower;
    if val.abs() < delta / 65535.0 {
        val = 0.0;
    }
    val
}

fn unpack_quat(v: Vec3) -> Quat {
    let t = 1.0 - v.length_squared();
    let w = if t > 0.0 { t.sqrt() } else { 0.0 };
    let q = Quat::from_xyzw(v.x, v.y, v.z, w);
    let n = q.normalize();
    if n.is_finite() { n } else { Quat::IDENTITY }
}

/// Euler angles (radians) as LL's `LLQuaternion::setQuat(roll, pitch, yaw)`.
fn ll_euler(r: Vec3) -> Quat {
    let (sr, cr) = (r.x * 0.5).sin_cos();
    let (sp, cp) = (r.y * 0.5).sin_cos();
    let (sy, cy) = (r.z * 0.5).sin_cos();
    Quat::from_xyzw(
        sr * cp * cy - cr * sp * sy,
        cr * sp * cy + sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
        cr * cp * cy + sr * sp * sy,
    )
    .normalize()
}

fn cstring(r: &mut ByteReader) -> Result<String, AssetError> {
    let mut bytes = Vec::new();
    loop {
        let b = r.u8("string")?;
        if b == 0 {
            break;
        }
        bytes.push(b);
        if bytes.len() > 512 {
            return Err(AssetError::invalid("string too long"));
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn parse_animation(data: &[u8]) -> Result<Animation, AssetError> {
    parse(data, false).map(|(animation, _)| animation.into())
}

/// One joint constraint of a keyframe animation
/// (LLKeyframeMotion::JointConstraintSharedData).
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    pub chain_length: u8,
    /// `CONSTRAINT_TYPE_POINT` (0) or `CONSTRAINT_TYPE_PLANE` (1).
    pub constraint_type: u8,
    pub source_volume: String,
    pub source_offset: Vec3,
    /// A collision volume, or "GROUND".
    pub target_volume: String,
    pub target_offset: Vec3,
    pub target_dir: Vec3,
    pub ease_in_start: f32,
    pub ease_in_stop: f32,
    pub ease_out_start: f32,
    pub ease_out_stop: f32,
}

/// The animation with its constraints. A file that ends before them or holds
/// a malformed one still plays its keyframes, without constraints.
pub fn parse_animation_with_constraints(data: &[u8]) -> Result<(StoredAnimation, Vec<Constraint>), AssetError> {
    let (animation, Layout { length, .. }) = parse(data, false)?;
    let constraints = data
        .get(length..)
        .and_then(|tail| read_constraints(tail, animation.joints.len()))
        .unwrap_or_default();
    Ok((animation, constraints))
}

fn read_constraints(tail: &[u8], num_joints: usize) -> Option<Vec<Constraint>> {
    fn volume(r: &mut ByteReader, field: &'static str) -> Option<String> {
        let name = r.take(16, field).ok()?;
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        Some(String::from_utf8_lossy(&name[..end]).into_owned())
    }
    fn vector(r: &mut ByteReader, field: &'static str) -> Option<Vec3> {
        let v = Vec3::new(r.f32(field).ok()?, r.f32(field).ok()?, r.f32(field).ok()?);
        v.is_finite().then_some(v)
    }
    fn time(r: &mut ByteReader, field: &'static str) -> Option<f32> {
        r.f32(field).ok().filter(|v| v.is_finite())
    }
    let mut r = ByteReader::new(tail);
    let count = r.i32("constraints").ok()?;
    if !(0..=10).contains(&count) {
        return None;
    }
    let mut constraints = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let chain_length = r.u8("chain length").ok()?;
        let constraint_type = r.u8("constraint type").ok()?;
        if usize::from(chain_length) > num_joints || constraint_type > 1 {
            return None;
        }
        constraints.push(Constraint {
            chain_length,
            constraint_type,
            source_volume: volume(&mut r, "source volume")?,
            source_offset: vector(&mut r, "source offset")?,
            target_volume: volume(&mut r, "target volume")?,
            target_offset: vector(&mut r, "target offset")?,
            target_dir: vector(&mut r, "target direction")?,
            ease_in_start: time(&mut r, "ease in start")?,
            ease_in_stop: time(&mut r, "ease in stop")?,
            ease_out_start: time(&mut r, "ease out start")?,
            ease_out_stop: time(&mut r, "ease out stop")?,
        });
    }
    Some(constraints)
}

/// Validate the entire native file before paying for its upload. Playback
/// tolerates old files without constraints; imports retain and validate them.
pub fn parse_animation_upload(data: &[u8]) -> Result<Animation, AssetError> {
    parse_upload(data).map(|(animation, _)| animation.into())
}

/// The animation of a native file and the bytes to upload. The upload path
/// sends what LLKeyframeMotion::deserialize read back through dumpToFile, so
/// it never holds a priority above 6 nor anything past the last constraint.
pub fn prepare_animation_upload(data: &[u8]) -> Result<(Animation, Vec<u8>), AssetError> {
    let (animation, Layout { length, .. }) = parse_upload(data)?;
    let mut bytes = data[..length].to_vec();
    bytes[4..8].copy_from_slice(&animation.base_priority.to_le_bytes());
    Ok((animation.into(), bytes))
}

/// A joint's priority once the animation's base priority moves from `from` to
/// `to`. Port of LLKeyframeMotion::setPriority (indra/llcharacter/
/// llkeyframemotion.cpp): every joint moves by the same delta, because
/// LLKeyframeMotion::deserialize blends each joint at its own priority and
/// the base priority alone changes nothing for them. Two differences, both
/// so that the chosen priority is the one that plays: the clamp stops at 6,
/// Aurora's priority range, not HIGHEST_PRIORITY (4); and a joint stored as
/// USE_MOTION_PRIORITY (-1) stays so, as it already follows the base priority.
/// An unchanged base priority leaves every joint as the file has it (an
/// ADDITIVE_PRIORITY joint, 7, included).
pub fn shift_joint_priority(joint: i32, from: i32, to: i32) -> i32 {
    if joint == -1 || from == to {
        joint
    } else {
        joint.saturating_add(to - from).clamp(0, 6)
    }
}

/// The joint priorities a native file uploads with once its base priority is
/// `base_priority`, in joint order, from the file's own values: the import
/// preview shows what `rewrite_animation_upload` will send, without drifting
/// when the priority is changed several times.
pub fn native_joint_priorities(data: &[u8], base_priority: i32) -> Result<Vec<i32>, AssetError> {
    let (original, _) = parse_upload(data)?;
    Ok(original
        .joints
        .iter()
        .map(|joint| shift_joint_priority(joint.priority, original.base_priority, base_priority))
        .collect())
}

/// Encode edited import metadata while preserving the validated native motion
/// payload (joint keys and constraints) byte for byte. Only the joint
/// priorities change, with the base priority (`shift_joint_priority`);
/// `edited.joints` is not read.
pub fn rewrite_animation_upload(data: &[u8], edited: &Animation) -> Result<Vec<u8>, AssetError> {
    let (
        original,
        Layout {
            length,
            body: body_offset,
            joint_priorities,
        },
    ) = parse_upload(data)?;
    if !(-1..=6).contains(&edited.base_priority)
        || !edited.duration.is_finite()
        || edited.duration != original.duration
        || edited.emote_name.len() > 512
        || edited.emote_name.as_bytes().contains(&0)
        || ![edited.loop_in, edited.loop_out]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0 && *value <= edited.duration)
        || ![edited.ease_in, edited.ease_out]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
        || edited.hand_pose > 14
    {
        return Err(AssetError::invalid("animation upload metadata"));
    }

    let mut bytes = Vec::with_capacity(length + edited.emote_name.len().saturating_sub(original.emote_name.len()));
    bytes.extend_from_slice(&data[..4]);
    bytes.extend_from_slice(&edited.base_priority.to_le_bytes());
    bytes.extend_from_slice(&edited.duration.to_le_bytes());
    if edited.emote_name == original.emote_name {
        let emote = &data[12..body_offset];
        let end = emote
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| AssetError::invalid("animation emote name"))?;
        bytes.extend_from_slice(&emote[..end]);
    } else {
        bytes.extend_from_slice(edited.emote_name.as_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&edited.loop_in.to_le_bytes());
    bytes.extend_from_slice(&edited.loop_out.to_le_bytes());
    bytes.extend_from_slice(&(i32::from(edited.looping)).to_le_bytes());
    bytes.extend_from_slice(&edited.ease_in.to_le_bytes());
    bytes.extend_from_slice(&edited.ease_out.to_le_bytes());
    bytes.extend_from_slice(&edited.hand_pose.to_le_bytes());
    let header = bytes.len();
    bytes.extend_from_slice(&data[body_offset..length]);
    for (joint, at) in original.joints.iter().zip(joint_priorities) {
        let at = header + (at - body_offset);
        let priority = shift_joint_priority(joint.priority, original.base_priority, edited.base_priority);
        bytes[at..at + 4].copy_from_slice(&priority.to_le_bytes());
    }
    Ok(bytes)
}

/// Where the parts of a native file sit: `length` bytes were read, the joint
/// block starts at `body`, and each joint's priority is at the offsets of
/// `joint_priorities`, in joint order.
struct Layout {
    length: usize,
    body: usize,
    joint_priorities: Vec<usize>,
}

fn parse_upload(data: &[u8]) -> Result<(StoredAnimation, Layout), AssetError> {
    if data.len() > 64 * 1024 * 1024 {
        return Err(AssetError::TooLarge("animation file"));
    }
    parse(data, true)
}

/// The animation and where its parts sit in `data`.
fn parse(data: &[u8], upload: bool) -> Result<(StoredAnimation, Layout), AssetError> {
    let mut r = ByteReader::new(data);
    let version = r.u16("version")?;
    let sub_version = r.u16("sub_version")?;
    let old_version = match (version, sub_version) {
        (0, 1) => true,
        (1, 0) => false,
        _ => return Err(AssetError::Unsupported(format!("anim version {version}.{sub_version}"))),
    };
    let priority = r.i32("base_priority")?;
    // LLKeyframeMotion::deserialize lowers a priority above 6 and refuses only
    // those under USE_MOTION_PRIORITY (-1).
    if upload && priority < -1 {
        return Err(AssetError::invalid("animation priority"));
    }
    let base_priority = priority.clamp(-1, 6);
    let duration = r.f32("duration")?;
    if !duration.is_finite() || duration > MAX_ANIM_DURATION || duration < 0.0 {
        return Err(AssetError::invalid("bad duration"));
    }
    let emote_name = cstring(&mut r)?;
    let loop_in = r.f32("loop_in")?;
    let loop_out = r.f32("loop_out")?;
    let looping = r.i32("loop")? != 0;
    let ease_in = r.f32("ease_in")?;
    let ease_out = r.f32("ease_out")?;
    if ![loop_in, loop_out, ease_in, ease_out].iter().all(|v| v.is_finite()) {
        return Err(AssetError::invalid("bad animation timing"));
    }
    let hand_pose = r.u32("hand_pose")?;
    // LLKeyframeMotion::deserialize accepts finite loop/ease values, including
    // exporter -1 markers when looping is disabled. Bounds are normalized only
    // for sampling; a native upload writes the normalized values back
    // (rewrite_animation_upload). NUM_HAND_POSES is 14.
    if upload && hand_pose > 14 {
        return Err(AssetError::invalid("animation hand pose"));
    }
    let body_offset = r.pos();
    let num_joints = r.u32("num_joints")? as usize;
    if num_joints > MAX_JOINTS || (upload && num_joints > 216) {
        return Err(AssetError::invalid("too many joints"));
    }
    let mut joints = Vec::with_capacity(num_joints);
    let mut joint_priorities = Vec::with_capacity(num_joints);
    for _ in 0..num_joints {
        let joint_name = cstring(&mut r)?;
        joint_priorities.push(r.pos());
        let priority = r.i32("joint_priority")?;
        let nrot = r.i32("num_rot_keys")?;
        if nrot < 0 || nrot as usize > MAX_KEYS {
            return Err(AssetError::invalid("bad rot key count"));
        }
        let rot_keys = Keys::read(&mut r, nrot as usize, old_version, duration, upload)?;
        let npos = r.i32("num_pos_keys")?;
        if npos < 0 || npos as usize > MAX_KEYS {
            return Err(AssetError::invalid("bad pos key count"));
        }
        let pos_keys = Keys::read(&mut r, npos as usize, old_version, duration, upload)?;
        if joint_name != "mScreen" && joint_name != "mRoot" {
            joints.push(StoredJoint {
                joint_name,
                priority,
                rot_keys,
                pos_keys,
            });
        }
    }
    if upload {
        let constraints = r.i32("constraints")?;
        if !(0..=10).contains(&constraints) {
            return Err(AssetError::invalid("animation constraints count"));
        }
        for _ in 0..constraints {
            if usize::from(r.u8("chain length")?) > num_joints || r.u8("constraint type")? > 1 {
                return Err(AssetError::invalid("animation constraint chain or type"));
            }
            let _ = r.take(16, "source volume")?;
            for _ in 0..3 {
                if !r.f32("source offset")?.is_finite() {
                    return Err(AssetError::invalid("animation constraint offset"));
                }
            }
            let _ = r.take(16, "target volume")?;
            for _ in 0..10 {
                if !r.f32("constraint parameter")?.is_finite() {
                    return Err(AssetError::invalid("animation constraint parameter"));
                }
            }
        }
    }
    let animation = Animation {
        base_priority,
        duration,
        emote_name,
        loop_in: loop_in.clamp(0.0, duration),
        loop_out: loop_out.clamp(0.0, duration),
        looping,
        ends_after: if looping {
            legacy_loop_end(duration, loop_in, loop_out)
        } else {
            None
        },
        ease_in: ease_in.max(0.0),
        ease_out: ease_out.max(0.0),
        hand_pose,
        joints,
    };
    Ok((
        animation,
        Layout {
            length: data.len() - r.remaining(),
            body: body_offset,
            joint_priorities,
        },
    ))
}

/// When a loop ends itself in the Legacy Viewer: LLKeyframeMotion::onUpdate
/// returns false once its looped time passes the duration, and
/// LLMotionController::updateMotionsByType then stops the motion and tells
/// the simulator (requestStopMotion). The loop points are not clamped
/// there (LLKeyframeMotion::deserialize), so a loop-out past the duration,
/// or a loop-in past it, makes a "loop" play once (#2869). Returns the
/// elapsed time after which that happens, or `None` for a real loop.
///
/// The Legacy Viewer only sees the looped time of its frames, so the loop
/// ends when a frame falls in the part of the loop that lies past the
/// duration. A part of a frame or more is met on the first pass; one of
/// rounding width is practically never met and the animation loops for
/// good, as walks and runs saved with a loop-out a hair past their duration
/// do (#3311). `LOOP_END_TOLERANCE` separates the two, whatever our frame
/// rate.
fn legacy_loop_end(duration: f32, loop_in: f32, loop_out: f32) -> Option<f32> {
    if duration <= 0.0 {
        return None;
    }
    if loop_out >= loop_in {
        // looped time in [0, loop_out], the elapsed time itself on the
        // first pass: past the duration over (duration, loop_out]
        return (loop_out - duration > LOOP_END_TOLERANCE).then_some(duration);
    }
    // loop_in > loop_out: fmod by a negative span, looped time in
    // [loop_in, 2 loop_in - loop_out)
    let past = duration - loop_in;
    if past < 0.0 {
        // every looped frame is past the duration
        Some(loop_out.clamp(0.0, duration))
    } else if (loop_in - loop_out) - past > LOOP_END_TOLERANCE {
        Some((loop_out + past).max(0.0))
    } else {
        None
    }
}

/// Widest part of a loop past the duration that still loops, in seconds
/// (`legacy_loop_end`). Exporter rounding stays under it: half a millisecond
/// for times written to three decimals, far less for float rounding. The
/// nearest authored case, a loop point one key frame late, is 8 ms at
/// 120 frames per second.
const LOOP_END_TOLERANCE: f32 = 0.001;

impl<J> Animation<J> {
    fn with_joints<T: From<J>>(self) -> Animation<T> {
        Animation {
            base_priority: self.base_priority,
            duration: self.duration,
            emote_name: self.emote_name,
            loop_in: self.loop_in,
            loop_out: self.loop_out,
            looping: self.looping,
            ends_after: self.ends_after,
            ease_in: self.ease_in,
            ease_out: self.ease_out,
            hand_pose: self.hand_pose,
            joints: self.joints.into_iter().map(T::from).collect(),
        }
    }

    /// Local animation time for an animation started `elapsed` seconds ago.
    /// Port of LLKeyframeMotion::onUpdate; keep the introduction and the
    /// first passage through loop_out. Only key sampling narrows to f32.
    /// Loop points saved the wrong way round (loop_out before loop_in) loop
    /// as the Legacy Viewer's fmod makes them: from loop_in, over the length
    /// between the two, not frozen on loop_out.
    /// A loop that ends itself (`ends_after`) never wraps: its raw loop-out
    /// lies past the duration, so the Legacy Viewer's time runs straight to
    /// the end and, once stopped, holds the last frame (#2869). With
    /// reversed raw loop points this samples straight time, an
    /// approximation of the jump to loop-in before the end.
    pub fn local_time(&self, elapsed: f64) -> f64 {
        if self.duration <= 0.0 {
            return 0.0;
        }
        let (a, b) = (f64::from(self.loop_in), f64::from(self.loop_out));
        if self.looping && self.ends_after.is_none() && elapsed > b {
            // fmod keeps the sign of the dividend (elapsed - b > 0): `%`
            if b == a { b } else { a + (elapsed - b) % (b - a) }
        } else {
            elapsed.max(0.0).min(f64::from(self.duration))
        }
    }

    /// Blend weight from ease in/out (non-looping anims fade out at the end).
    pub fn weight(&self, elapsed: f64) -> f32 {
        let mut w = 1.0;
        if self.ease_in > 0.0 {
            w = cubic_step(elapsed / f64::from(self.ease_in));
        }
        if !self.looping && self.ease_out > 0.0 {
            w = w.min(cubic_step((f64::from(self.duration) - elapsed) / f64::from(self.ease_out)));
        }
        w
    }

    /// Periodic completion of missing boundary intervals is an intentional
    /// adaptation of Aurora's sampler, not Firestorm's clamped getValue.
    pub fn loop_range(&self) -> Option<(f32, f32)> {
        (self.looping && self.loop_out > self.loop_in).then_some((self.loop_in, self.loop_out))
    }
}

/// LLMotionController::updateMotionsByType, bounded cubic transition.
pub fn cubic_step(u: f64) -> f32 {
    let u = u.clamp(0.0, 1.0);
    (u * u * (3.0 - 2.0 * u)) as f32
}

/// Recent left keys for sampling one joint over consecutive frames.
/// Safe to reuse after seeking or switching tracks. No key values are cached.
#[derive(Clone, Copy, Default)]
pub struct JointCursor {
    rotation: u16,
    position: u16,
}

impl JointMotion {
    pub fn rotation_at(&self, t: f32) -> Option<Quat> {
        self.rotation_at_loop(t, None)
    }

    pub fn position_at(&self, t: f32) -> Option<Vec3> {
        self.position_at_loop(t, None)
    }

    pub fn rotation_at_loop(&self, t: f32, range: Option<(f32, f32)>) -> Option<Quat> {
        sample_curve(self.rot_keys.as_slice(), t, range, None)
    }

    /// Sample as in `rotation_at_loop`, using the previous interval when possible.
    #[inline]
    pub fn rotation_at_loop_with_cursor(&self, t: f32, range: Option<(f32, f32)>, cursor: &mut JointCursor) -> Option<Quat> {
        let cursor = (self.rot_keys.len() >= 3).then_some(&mut cursor.rotation);
        sample_curve(self.rot_keys.as_slice(), t, range, cursor)
    }

    pub fn position_at_loop(&self, t: f32, range: Option<(f32, f32)>) -> Option<Vec3> {
        sample_curve(self.pos_keys.as_slice(), t, range, None)
    }

    /// Sample as in `position_at_loop`, using the previous interval when possible.
    #[inline]
    pub fn position_at_loop_with_cursor(&self, t: f32, range: Option<(f32, f32)>, cursor: &mut JointCursor) -> Option<Vec3> {
        let cursor = (self.pos_keys.len() >= 3).then_some(&mut cursor.position);
        sample_curve(self.pos_keys.as_slice(), t, range, cursor)
    }
}

impl StoredJoint {
    pub fn rotation_at(&self, t: f32) -> Option<Quat> {
        self.rotation_at_loop(t, None)
    }

    pub fn position_at(&self, t: f32) -> Option<Vec3> {
        self.position_at_loop(t, None)
    }

    pub fn rotation_at_loop(&self, t: f32, range: Option<(f32, f32)>) -> Option<Quat> {
        self.rot_keys.sample(t, range, None)
    }

    /// Sample as in `rotation_at_loop`, using the previous interval when possible.
    #[inline]
    pub fn rotation_at_loop_with_cursor(&self, t: f32, range: Option<(f32, f32)>, cursor: &mut JointCursor) -> Option<Quat> {
        let cursor = (self.rot_keys.len() >= 3).then_some(&mut cursor.rotation);
        self.rot_keys.sample(t, range, cursor)
    }

    pub fn position_at_loop(&self, t: f32, range: Option<(f32, f32)>) -> Option<Vec3> {
        self.pos_keys.sample(t, range, None)
    }

    /// Sample as in `position_at_loop`, using the previous interval when possible.
    #[inline]
    pub fn position_at_loop_with_cursor(&self, t: f32, range: Option<(f32, f32)>, cursor: &mut JointCursor) -> Option<Vec3> {
        let cursor = (self.pos_keys.len() >= 3).then_some(&mut cursor.position);
        self.pos_keys.sample(t, range, cursor)
    }
}

/// What `sample_curve` reads. The time and the value of a key are asked for
/// apart: a search needs only times, and a packed rotation costs a square root.
trait Track {
    type Key: Key;
    fn len(&self) -> usize;
    fn time(&self, i: usize) -> f32;
    fn value(&self, i: usize) -> <Self::Key as Key>::Value;
    /// The first key past `t`.
    fn after(&self, t: f32) -> usize;
}

impl<K: Key> Track for [K] {
    type Key = K;
    fn len(&self) -> usize {
        self.len()
    }
    fn time(&self, i: usize) -> f32 {
        self[i].time()
    }
    fn value(&self, i: usize) -> K::Value {
        self[i].value()
    }
    fn after(&self, t: f32) -> usize {
        self.partition_point(|k| k.time() <= t)
    }
}

struct PackedTrack<'a, K> {
    duration: f32,
    keys: &'a [[u16; 4]],
    key: PhantomData<K>,
}

impl<K: Key> Track for PackedTrack<'_, K> {
    type Key = K;
    fn len(&self) -> usize {
        self.keys.len()
    }
    fn time(&self, i: usize) -> f32 {
        unpack_time(self.keys[i], self.duration)
    }
    fn value(&self, i: usize) -> K::Value {
        K::unpack(self.keys[i], self.duration).value()
    }
    fn after(&self, t: f32) -> usize {
        self.keys.partition_point(|raw| unpack_time(*raw, self.duration) <= t)
    }
}

fn sample_curve<T: Track + ?Sized>(
    keys: &T,
    t: f32,
    range: Option<(f32, f32)>,
    cursor: Option<&mut u16>,
) -> Option<<T::Key as Key>::Value> {
    let count = keys.len();
    let end_key = count.checked_sub(1)?;
    let time = |i: usize| f64::from(keys.time(i));
    let (first, last) = (time(0), time(end_key));
    let sample_time = f64::from(t);
    let between = |left: (f64, <T::Key as Key>::Value), right: (f64, <T::Key as Key>::Value)| {
        let span = right.0 - left.0;
        let u = if span > 0.0 {
            ((sample_time - left.0) / span).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        T::Key::between(left.1, right.1, u)
    };
    if let Some((a, b)) = range.filter(|&(a, b)| b > a && t >= a && t <= b) {
        let (start, end) = (f64::from(a), f64::from(b));
        // Never replace explicit keys at either boundary. When intro/exit
        // keys exist, sample their boundary value with the ordinary sampler.
        if sample_time < first && first <= end {
            let left = if last <= end {
                (last - (end - start), keys.value(end_key))
            } else {
                (start, sample_curve(keys, b, None, None)?)
            };
            return Some(between(left, (first, keys.value(0))));
        }
        if sample_time > last && last >= start {
            let right = if first >= start {
                (first + (end - start), keys.value(0))
            } else {
                (end, sample_curve(keys, a, None, None)?)
            };
            return Some(between((last, keys.value(end_key)), right));
        }
    }
    if sample_time <= first {
        return Some(keys.value(0));
    }
    let right = if let Some(cursor) = cursor {
        // Walk forward from a validated lower bound, including exact keys.
        // Fall back to the same binary search on seeks, wraps or large jumps.
        const MAX_STEPS: usize = 8;
        let left = usize::from(*cursor);
        let right = if left < count && keys.time(left) <= t {
            let mut next = left + 1;
            while next < count && next <= left + MAX_STEPS && keys.time(next) <= t {
                next += 1;
            }
            if next <= left + MAX_STEPS || next == count {
                next
            } else {
                keys.after(t)
            }
        } else {
            keys.after(t)
        };
        // Asset parsing caps track lengths at 16,384 keys.
        *cursor = u16::try_from(right - 1).unwrap_or_default();
        right
    } else {
        keys.after(t)
    };
    if right == count {
        Some(keys.value(end_key))
    } else {
        Some(between((time(right - 1), keys.value(right - 1)), (time(right), keys.value(right))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joint_cursor_matches_on_seeks_track_changes_and_loop_seams() {
        let dense: Vec<_> = (0..=64).map(|i| i as f32 / 64.0).collect();
        let tracks = [
            &[][..],
            &[0.3],
            &[0.1, 0.9],
            &[0.1, 0.4, 0.65, 0.9],
            &[0.1, 0.4, 0.65, 0.9],
            &[0.1, 0.18, 0.25, 0.9],
            &[0.0, 0.5, 0.8],
            &[0.2, 0.5, 1.0],
            &dense,
            &dense,
        ];
        let mut cursor = JointCursor::default();
        for range in [None, Some((0.0, 1.0)), Some((0.15, 0.85))] {
            for t in [-0.1, 0.0, 0.1, 0.15, 0.2, 0.4, 0.41, 0.5, 0.65, 0.85, 0.9, 1.0, 1.1, 0.35] {
                for (j, times) in tracks.iter().enumerate() {
                    let track = JointMotion {
                        joint_name: String::new(),
                        priority: 1,
                        rot_keys: times
                            .iter()
                            .map(|&time| RotKey {
                                time,
                                rotation: Quat::from_rotation_x(j as f32 * 0.2 + time),
                            })
                            .collect(),
                        pos_keys: times
                            .iter()
                            .rev()
                            .map(|&time| PosKey {
                                time: 1.0 - time,
                                position: Vec3::new(time, j as f32, -time),
                            })
                            .collect(),
                    };
                    let bits = |rotation: Quat| rotation.to_array().map(f32::to_bits);
                    assert_eq!(
                        track.rotation_at_loop_with_cursor(t, range, &mut cursor).map(bits),
                        track.rotation_at_loop(t, range).map(bits),
                        "rotation {j} at {t} in {range:?}"
                    );
                    let bits = |position: Vec3| position.to_array().map(f32::to_bits);
                    assert_eq!(
                        track.position_at_loop_with_cursor(t, range, &mut cursor).map(bits),
                        track.position_at_loop(t, range).map(bits),
                        "position {j} at {t} in {range:?}"
                    );
                }
            }
        }
    }

    fn build() -> Vec<u8> {
        build_keys(&[(0, 32767), (65535, 40000)], &[])
    }

    fn build_keys(rot: &[(u16, u16)], pos: &[(u16, u16)]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&0u16.to_le_bytes());
        v.extend_from_slice(&3i32.to_le_bytes());
        v.extend_from_slice(&2.0f32.to_le_bytes());
        v.extend_from_slice(b"\0");
        v.extend_from_slice(&0.0f32.to_le_bytes());
        v.extend_from_slice(&2.0f32.to_le_bytes());
        v.extend_from_slice(&1i32.to_le_bytes());
        v.extend_from_slice(&0.5f32.to_le_bytes());
        v.extend_from_slice(&0.5f32.to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(b"mShoulderLeft\0");
        v.extend_from_slice(&3i32.to_le_bytes());
        v.extend_from_slice(&(rot.len() as i32).to_le_bytes());
        for (t, z) in rot {
            v.extend_from_slice(&t.to_le_bytes());
            v.extend_from_slice(&32767u16.to_le_bytes());
            v.extend_from_slice(&32767u16.to_le_bytes());
            v.extend_from_slice(&z.to_le_bytes());
        }
        v.extend_from_slice(&(pos.len() as i32).to_le_bytes());
        for (t, x) in pos {
            v.extend_from_slice(&t.to_le_bytes());
            v.extend_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&32767u16.to_le_bytes());
            v.extend_from_slice(&32767u16.to_le_bytes());
        }
        v.extend_from_slice(&0i32.to_le_bytes()); // constraints
        v
    }

    #[test]
    fn parses_and_samples() {
        let a = parse_animation(&build()).unwrap();
        assert_eq!(a.joints.len(), 1);
        assert_eq!(a.joints[0].rot_keys.len(), 2);
        assert!((a.duration - 2.0).abs() < 1e-6);
        let r0 = a.joints[0].rotation_at(0.0).unwrap();
        assert!(r0.dot(Quat::IDENTITY).abs() > 0.999);
        let r1 = a.joints[0].rotation_at(2.0).unwrap();
        assert!(r1.z > 0.1);
        assert!((a.local_time(3.0) - 1.0).abs() < 1e-5);
    }
    #[test]
    fn native_uploads_validate_constraints_without_modifying_the_file() {
        let valid = build();
        assert!(parse_animation_upload(&valid).is_ok());
        assert!(parse_animation_upload(&valid[..valid.len() - 1]).is_err());
        let mut constrained = valid[..valid.len() - 4].to_vec();
        constrained.extend(1i32.to_le_bytes());
        constrained.extend([1, 0]);
        constrained.extend(b"HEAD\0\0\0\0\0\0\0\0\0\0\0\0");
        constrained.extend([0u8; 12]);
        constrained.extend(b"GROUND\0\0\0\0\0\0\0\0\0\0");
        constrained.extend([0u8; 40]);
        assert!(parse_animation_upload(&constrained).is_ok());
        let last = constrained.len() - 4;
        constrained[last..].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(parse_animation_upload(&constrained).is_err());
    }

    #[test]
    fn native_uploads_are_prepared_as_the_legacy_loader_reads_them() {
        let valid = build();
        let (_, bytes) = prepare_animation_upload(&valid).expect("valid file");
        assert_eq!(bytes, valid);

        let mut high = valid.clone();
        high[4..8].copy_from_slice(&7i32.to_le_bytes());
        high.extend([1, 2, 3, 4, 5]);
        let (animation, bytes) = prepare_animation_upload(&high).expect("high priority and trailing bytes");
        assert_eq!(animation.base_priority, 6);
        let mut expected = valid.clone();
        expected[4..8].copy_from_slice(&6i32.to_le_bytes());
        assert_eq!(bytes, expected);
        assert_eq!(prepare_animation_upload(&bytes).expect("stable").1, bytes);

        let mut low = valid.clone();
        low[4..8].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(prepare_animation_upload(&low).expect("motion priority").1, low);
        low[4..8].copy_from_slice(&(-2i32).to_le_bytes());
        assert!(prepare_animation_upload(&low).is_err());
    }

    #[test]
    fn native_upload_metadata_changes_preserve_keys_and_constraints() {
        let mut bytes = build();
        let constraint_tail = bytes.len() - 4;
        bytes.truncate(constraint_tail);
        bytes.extend(1i32.to_le_bytes());
        bytes.extend([1, 0]);
        bytes.extend(b"HEAD\0\0\0\0\0\0\0\0\0\0\0\0");
        bytes.extend([0u8; 12]);
        bytes.extend(b"GROUND\0\0\0\0\0\0\0\0\0\0");
        bytes.extend([0u8; 40]);

        let original = parse_animation_upload(&bytes).expect("valid source animation");
        let mut edited = original.clone();
        edited.base_priority = 5;
        edited.emote_name = "Imported motion".into();
        edited.looping = false;
        edited.loop_in = 0.25;
        edited.loop_out = 1.75;
        edited.ease_in = 0.1;
        edited.ease_out = 0.2;
        edited.hand_pose = 4;

        let rewritten = rewrite_animation_upload(&bytes, &edited).expect("metadata is valid");
        let parsed = parse_animation_upload(&rewritten).expect("rewritten animation remains valid");
        // The source joint is at 3 like its base: it follows the base to 5,
        // as LLKeyframeMotion::setPriority moves it, so the motion blends at
        // the chosen priority in-world.
        assert_eq!(native_joint_priorities(&bytes, 5).expect("priorities"), [5]);
        for joint in &mut edited.joints {
            joint.priority = 5;
        }
        assert_eq!(parsed, edited);
        let mut tracks = original.joints.clone();
        tracks[0].priority = 5;
        assert_eq!(parsed.joints, tracks, "only the joint priority changes");
        assert_eq!(
            parse_animation_with_constraints(&rewritten).expect("constraints remain valid").1,
            parse_animation_with_constraints(&bytes).expect("source constraints").1,
        );
        assert_eq!(rewrite_animation_upload(&rewritten, &parsed).expect("stable metadata"), rewritten);
        assert_eq!(rewrite_animation_upload(&bytes, &original).expect("same metadata"), bytes);
    }

    #[test]
    fn native_joint_priorities_follow_the_base_priority() {
        assert_eq!(shift_joint_priority(3, 3, 5), 5);
        assert_eq!(shift_joint_priority(2, 4, 1), 0, "clamped at LOW_PRIORITY");
        assert_eq!(shift_joint_priority(5, 3, 6), 6, "clamped at Aurora's top priority");
        assert_eq!(shift_joint_priority(-1, 3, 6), -1, "USE_MOTION_PRIORITY follows the base");
        assert_eq!(shift_joint_priority(2, -1, 4), 6, "from a base of USE_MOTION_PRIORITY");
        assert_eq!(shift_joint_priority(7, 4, 4), 7, "an unchanged base keeps ADDITIVE_PRIORITY");

        // A joint above its base keeps its lead; the shift is always from the
        // file's values, so 3 → 6 → 3 gives the joint back its own priority.
        let mut bytes = build();
        let joint = 13 + 24 + 4 + b"mShoulderLeft\0".len();
        assert_eq!(&bytes[joint..joint + 4], &3i32.to_le_bytes());
        bytes[joint..joint + 4].copy_from_slice(&4i32.to_le_bytes());
        let original = parse_animation_upload(&bytes).expect("joint above its base");
        assert_eq!(native_joint_priorities(&bytes, 5).expect("priorities"), [6]);
        let mut edited = original.clone();
        edited.base_priority = 6;
        let raised = rewrite_animation_upload(&bytes, &edited).expect("raised");
        assert_eq!(parse_animation_upload(&raised).expect("raised").joints[0].priority, 6);
        edited.base_priority = 3;
        let back = rewrite_animation_upload(&bytes, &edited).expect("back");
        assert_eq!(back, bytes);
        edited.base_priority = 0;
        let lowered = rewrite_animation_upload(&bytes, &edited).expect("lowered");
        assert_eq!(parse_animation_upload(&lowered).expect("lowered").joints[0].priority, 1);
    }

    #[test]
    fn native_upload_accepts_finite_exporter_loop_markers() {
        let mut bytes = build();
        bytes[13..17].copy_from_slice(&(-1.0f32).to_le_bytes());
        bytes[17..21].copy_from_slice(&(-1.0f32).to_le_bytes());
        bytes[21..25].copy_from_slice(&0i32.to_le_bytes());
        let parsed = parse_animation_upload(&bytes).expect("disabled exporter loop markers");
        assert!(!parsed.looping);
        assert_eq!((parsed.loop_in, parsed.loop_out), (0.0, 0.0));
        bytes[17..21].copy_from_slice(&3.0f32.to_le_bytes());
        bytes[33..37].copy_from_slice(&14u32.to_le_bytes());
        assert!(parse_animation_upload(&bytes).is_ok());
        bytes[33..37].copy_from_slice(&15u32.to_le_bytes());
        assert!(parse_animation_upload(&bytes).is_err());
        bytes[33..37].copy_from_slice(&0u32.to_le_bytes());
        bytes[13..17].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(parse_animation_upload(&bytes).is_err());
    }

    #[test]
    fn garbage_safe() {
        let b = build();
        for n in 0..b.len() {
            let _ = parse_animation(&b[..n]);
        }
    }

    fn curve(keys: &[(f32, f32)]) -> JointMotion {
        JointMotion {
            joint_name: "mPelvis".into(),
            priority: 3,
            rot_keys: keys
                .iter()
                .map(|&(time, angle)| RotKey {
                    time,
                    rotation: Quat::from_rotation_z(angle),
                })
                .collect(),
            pos_keys: keys
                .iter()
                .map(|&(time, x)| PosKey {
                    time,
                    position: Vec3::new(x, 0.0, 0.0),
                })
                .collect(),
        }
    }

    fn assert_pose_near(joint: &JointMotion, a: f32, b: f32, range: Option<(f32, f32)>, tolerance: f32) {
        let pa = joint.position_at_loop(a, range).expect("position");
        let pb = joint.position_at_loop(b, range).expect("position");
        let ra = joint.rotation_at_loop(a, range).expect("rotation") * Vec3::X;
        let rb = joint.rotation_at_loop(b, range).expect("rotation") * Vec3::X;
        assert!((pa - pb).length() < tolerance, "position {a} / {b}: {pa:?} / {pb:?}");
        assert!((ra - rb).length() < tolerance, "rotation {a} / {b}: {ra:?} / {rb:?}");
    }

    #[test]
    fn loop_seams_preserve_poses_for_one_hundred_cycles() {
        let mut a = parse_animation(&build()).expect("animation");
        a.duration = 1.0;
        a.loop_out = 1.0;
        // Different first/last poses, first key after A as in ordinary SL assets.
        let joint = curve(&[(1.0 / 15.0, 1.0), (0.5, 0.3), (1.0, -1.0)]);
        let unchanged = joint.clone();
        for cycle in 1..=100 {
            let before = a.local_time(f64::from(cycle) - 1e-6) as f32;
            let after = a.local_time(f64::from(cycle) + 1e-6) as f32;
            assert_pose_near(&joint, before, after, a.loop_range(), 5e-5);
        }
        let mid = joint.position_at_loop(1.0 / 30.0, a.loop_range()).expect("position");
        assert!(mid.x.abs() < 1e-5, "missing interval must interpolate: {mid:?}");
        let direction = joint.rotation_at_loop(1.0 / 30.0, a.loop_range()).expect("rotation") * Vec3::X;
        assert!((direction - Vec3::X).length() < 1e-5);
        assert_eq!(joint, unchanged);
    }

    #[test]
    fn both_missing_intervals_and_each_curve_use_their_own_neighbors() {
        let mut joint = curve(&[(0.2, 1.0), (0.8, -1.0)]);
        joint.pos_keys = curve(&[(0.1, 1.0), (0.9, -1.0)]).pos_keys;
        let range = Some((0.0, 1.0));
        assert_pose_near(&joint, 1.0 - 1e-6, 1e-6, range, 3e-5);
        assert!(joint.position_at_loop(0.05, range).expect("position").x > 0.49);
        let angle = joint.rotation_at_loop(0.05, range).expect("rotation").to_axis_angle().1;
        assert!((angle - 0.25).abs() < 1e-5);
    }

    #[test]
    fn partial_loops_use_exit_or_intro_values_at_the_missing_boundary() {
        let range = Some((1.0, 2.5));
        let exit = curve(&[(1.2, 1.0), (2.0, 0.5), (3.0, -0.5)]);
        assert_pose_near(&exit, 2.5 - 1e-6, 1.0 + 1e-6, range, 1e-5);
        let mid = exit.position_at_loop(1.1, range).expect("position").x;
        assert!((mid - 0.5).abs() < 1e-5);
        // Outside the loop, preserve normal exit sampling and pre-loop hold.
        assert_eq!(exit.position_at_loop(2.7, range), exit.position_at(2.7));
        assert_eq!(exit.rotation_at_loop(0.8, range), exit.rotation_at(0.8));

        let intro = curve(&[(0.0, -0.5), (1.5, 1.0), (2.0, -0.5)]);
        assert_pose_near(&intro, 2.5 - 1e-6, 1.0 + 1e-6, range, 1e-5);
        let mid = intro.position_at_loop(2.25, range).expect("position").x;
        assert!(mid.abs() < 1e-5);
        assert_eq!(intro.position_at_loop(0.5, range), intro.position_at(0.5));
        assert_eq!(intro.rotation_at_loop(2.8, range), intro.rotation_at(2.8));
    }

    #[test]
    fn explicit_discontinuities_empty_and_single_key_curves_are_preserved() {
        let joint = curve(&[(0.0, 1.0), (1.0, -1.0)]);
        let range = Some((0.0, 1.0));
        assert_eq!(joint.position_at_loop(0.0, range).expect("A").x, 1.0);
        assert_eq!(joint.position_at_loop(1.0, range).expect("B").x, -1.0);
        assert_eq!(joint.rotation_at_loop(0.0, range), joint.rotation_at(0.0));
        assert_eq!(joint.rotation_at_loop(1.0, range), joint.rotation_at(1.0));
        let single = curve(&[(0.3, 0.7)]);
        for t in [0.0, 0.2, 0.8, 1.0] {
            assert_eq!(single.position_at_loop(t, range), single.position_at(t));
            assert_eq!(single.rotation_at_loop(t, range), single.rotation_at(t));
        }
        assert_eq!(curve(&[]).rotation_at_loop(0.0, range), None);
        assert_eq!(curve(&[]).position_at_loop(0.0, range), None);
    }

    #[test]
    fn phase_keeps_first_passage_degenerate_bounds_and_short_loop_precision() {
        let mut a = parse_animation(&build()).expect("animation");
        a.loop_in = 0.5;
        a.loop_out = 1.5;
        for elapsed in [0.0, 0.25, 1.0, 1.5] {
            assert_eq!(a.local_time(elapsed), elapsed);
        }
        assert!((a.local_time(2.0) - 1.0).abs() < 1e-12);
        a.loop_out = a.loop_in;
        assert_eq!(a.local_time(100.0), 0.5);
        // reversed points: loop_in + fmod(t - loop_out, loop_out - loop_in)
        a.loop_out = 0.0;
        assert_eq!(a.local_time(100.0), 0.5);
        assert!((a.local_time(100.2) - 0.7).abs() < 1e-9);
        a.loop_in = 0.0;
        a.loop_out = 0.000005;
        let span = f64::from(a.loop_out);
        let elapsed = span * 10_000_000_000.0 + span * 0.25;
        assert!((a.local_time(elapsed) - span * 0.25).abs() < 1e-10);
        // No artificial minimum span in interpolation either.
        let joint = curve(&[(0.000001, 1.0), (0.000005, -1.0)]);
        assert!(joint.position_at_loop(0.0000005, a.loop_range()).expect("position").x.abs() < 1e-5);
    }

    /// LLKeyframeMotion::onUpdate's `mLastLoopedTime <= mDuration` with the
    /// raw loop points (#2869).
    #[test]
    fn a_loop_past_its_duration_ends_itself_like_the_legacy_viewer() {
        // ordinary loops, a held pose, a loop-in before zero: never
        for (loop_in, loop_out) in [(0.0, 1.56), (0.5, 1.0), (1.56, 1.56), (0.0, 0.0), (-1.0, 1.0)] {
            assert_eq!(legacy_loop_end(1.56, loop_in, loop_out), None, "{loop_in}..{loop_out}");
        }
        // loop-out past the duration: plays once, ends at the duration
        assert_eq!(legacy_loop_end(1.56, 0.0, 1.6), Some(1.56));
        assert_eq!(legacy_loop_end(1.56, 0.0, 100.0), Some(1.56));
        // loop-in past the duration: ends on the first wrap
        assert_eq!(legacy_loop_end(1.0, 2.0, 0.5), Some(0.5));
        // reversed points: the looped time climbs past the duration
        assert_eq!(legacy_loop_end(1.0, 0.75, 0.25), Some(0.5));
        assert_eq!(legacy_loop_end(1.0, 0.625, 0.0), Some(0.375));
        assert_eq!(legacy_loop_end(2.0, 0.75, 0.25), None);
        assert_eq!(legacy_loop_end(0.0, 0.0, 1.0), None);
        // the parser keeps the clamped points and the end
        let mut data = build();
        data[17..21].copy_from_slice(&5.0f32.to_le_bytes());
        let a = parse_animation(&data).expect("loop past its duration");
        assert!(a.looping);
        assert_eq!((a.loop_out, a.ends_after), (a.duration, Some(a.duration)));
    }

    /// A walk or a run saved with its loop-out a hair past its duration
    /// loops for good: the Legacy Viewer would need a frame inside that
    /// hair to end it (#3311).
    #[test]
    fn a_loop_out_a_hair_past_the_duration_still_loops() {
        // one float step, then a time an exporter rounded to three decimals
        for (duration, loop_out) in [(3.75f32, 3.75f32.next_up()), (3.7333, 3.734), (1.56, 1.5605)] {
            assert_eq!(legacy_loop_end(duration, 0.0, loop_out), None, "{duration}: loop-out {loop_out}");
            assert_eq!(legacy_loop_end(duration, 0.5, loop_out), None, "{duration}: loop-out {loop_out}");
        }
        // a few milliseconds are met within a few passes: plays once
        assert_eq!(legacy_loop_end(3.75, 0.0, 3.752), Some(3.75));
        assert_eq!(legacy_loop_end(3.75, 0.0, 3.75 + 1.0 / 120.0), Some(3.75));
        // reversed points: the same hair past the duration at the far end
        assert_eq!(legacy_loop_end(4.1667, 2.0835, 0.0), None);
        assert_eq!(legacy_loop_end(4.1667, 2.09, 0.0), Some(4.1667 - 2.09));
        // a loop-in past the duration ends on the first wrap, however close
        assert_eq!(legacy_loop_end(1.0, 1.0f32.next_up(), 0.5), Some(0.5));
        // the parsed animation wraps at its duration and never ends itself
        let mut data = build();
        data[17..21].copy_from_slice(&2.0f32.next_up().to_le_bytes());
        let a = parse_animation(&data).expect("loop-out a float step past the duration");
        assert!(a.looping);
        assert_eq!((a.loop_out, a.ends_after), (a.duration, None));
        assert!((a.local_time(5.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn reversed_loop_points_hold_the_second_half_not_the_first_frame() {
        // a worn hand pose saved with loop in 2.083 s and loop out 0 (4.167 s
        // long): the Legacy Viewer plays 2.083..4.167, a held arm, never its
        // rest pose at 0
        let mut a = parse_animation(&build()).expect("animation");
        a.duration = 4.167;
        a.loop_in = 2.083;
        a.loop_out = 0.0;
        for elapsed in [0.01, 1.0, 3.0, 10.0, 1000.0] {
            let t = a.local_time(elapsed);
            assert!((2.083..4.167).contains(&t), "{elapsed} s gives {t}");
        }
        let (start, end) = (f64::from(a.loop_in), f64::from(a.loop_out));
        assert!((a.local_time(10.0) - (start + (10.0 - end) % (end - start))).abs() < 1e-9);
    }

    #[test]
    fn quantized_duplicate_timestamps_keep_last_serialized_key() {
        let data = build_keys(&[(65535, 40000), (0, 32767), (65535, 45000)], &[(20000, 40000), (20000, 50000)]);
        let a = parse_animation(&data).expect("duplicates");
        let expected = parse_animation(&build_keys(&[(0, 32767), (65535, 45000)], &[(20000, 50000)])).expect("unique");
        assert_eq!(a.joints, expected.joints);
    }

    #[test]
    fn transitions_are_cubic_and_asset_timing_must_be_finite() {
        let a = parse_animation(&build()).expect("animation");
        assert!((a.weight(0.125) - 0.15625).abs() < 1e-6);
        assert_eq!(a.weight(10.0), 1.0); // ease-in never wraps with phase
        for offset in [13, 17, 25, 29] {
            let mut data = build();
            data[offset..offset + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            assert!(parse_animation(&data).is_err());
        }
        let mut data = build();
        data[17..21].copy_from_slice(&0.0f32.to_le_bytes());
        let zero = parse_animation(&data).expect("zero loop out");
        assert_eq!(zero.loop_out, 0.0);
        assert_eq!(zero.local_time(10.0), 0.0);
    }

    /// `build_keys` with the keys of a version 0.1 file: 32-bit floats.
    fn build_old_keys(rot: &[[f32; 4]], pos: &[[f32; 4]]) -> Vec<u8> {
        let head = build_keys(&[], &[]);
        // the two key counts and the constraint count end that file
        let mut v = head[..head.len() - 12].to_vec();
        v[..4].copy_from_slice(&[0, 0, 1, 0]);
        for keys in [rot, pos] {
            v.extend_from_slice(&(keys.len() as i32).to_le_bytes());
            for number in keys.iter().flatten() {
                v.extend_from_slice(&number.to_le_bytes());
            }
        }
        v.extend_from_slice(&0i32.to_le_bytes());
        v
    }

    fn rotation_bits(rotation: Quat) -> [u32; 4] {
        rotation.to_array().map(f32::to_bits)
    }

    fn position_bits(position: Vec3) -> [u32; 3] {
        position.to_array().map(f32::to_bits)
    }

    /// Every sample of the stored joint is, to the bit, that of its keys
    /// unpacked: the whole track, before and past it, and both ways of looping.
    fn assert_stored_samples_match(stored: &StoredJoint) {
        let full = JointMotion::from(stored.clone());
        let mut times: Vec<f32> = (-40..=440).map(|i| i as f32 * 0.005).collect();
        for time in full.rot_keys.iter().map(|k| k.time).chain(full.pos_keys.iter().map(|k| k.time)) {
            times.extend([time.next_down(), time, time.next_up()]);
        }
        // back and forth, so a cursor also has to seek
        let seeks: Vec<f32> = times.iter().rev().step_by(7).copied().collect();
        times.extend(seeks);
        let (mut stored_cursor, mut full_cursor) = (JointCursor::default(), JointCursor::default());
        for range in [None, Some((0.0, 2.0)), Some((0.3, 1.7)), Some((0.9, 1.1))] {
            for &t in &times {
                let rotation = full.rotation_at_loop(t, range).map(rotation_bits);
                assert_eq!(stored.rotation_at_loop(t, range).map(rotation_bits), rotation, "{t} in {range:?}");
                for sample in [
                    stored.rotation_at_loop_with_cursor(t, range, &mut stored_cursor),
                    full.rotation_at_loop_with_cursor(t, range, &mut full_cursor),
                ] {
                    assert_eq!(sample.map(rotation_bits), rotation, "cursor, {t} in {range:?}");
                }
                let position = full.position_at_loop(t, range).map(position_bits);
                assert_eq!(stored.position_at_loop(t, range).map(position_bits), position, "{t} in {range:?}");
                for sample in [
                    stored.position_at_loop_with_cursor(t, range, &mut stored_cursor),
                    full.position_at_loop_with_cursor(t, range, &mut full_cursor),
                ] {
                    assert_eq!(sample.map(position_bits), position, "cursor, {t} in {range:?}");
                }
            }
        }
    }

    #[test]
    fn stored_keys_sample_to_the_bit_as_the_unpacked_ones() {
        let dense: Vec<(u16, u16)> = (0..=300u16).map(|i| (i * 218, i.wrapping_mul(7919))).collect();
        let tracks: [&[(u16, u16)]; 6] = [
            &[],
            &[(30000, 65535)],
            &[(0, 0), (65535, 65535)],
            // out of order, two at one time, and ends inside the loop
            &[(50000, 40000), (9000, 0), (50000, 45000), (20000, 60000)],
            &[(0, 32767), (32767, 32768), (65535, 32767)],
            &dense,
        ];
        for (i, rot) in tracks.iter().enumerate() {
            let pos = tracks[tracks.len() - 1 - i];
            let (stored, _) = parse_animation_with_constraints(&build_keys(rot, pos)).expect("animation");
            assert_stored_samples_match(&stored.joints[0]);
        }
    }

    #[test]
    fn stored_keys_keep_an_overlong_quaternion_and_a_file_without_length() {
        // x and y at 1 as well: more than a unit quaternion has room for
        let mut data = build_keys(&[(0, 65535), (30000, 0), (65535, 65535)], &[]);
        let keys = data.len() - 8 - 3 * 8;
        data[keys + 2..keys + 6].copy_from_slice(&[0xff; 4]);
        let (stored, _) = parse_animation_with_constraints(&data).expect("animation");
        let first = stored.joints[0].rotation_at(0.0).expect("first key");
        assert!((first.length() - 1.0).abs() < 1e-6 && first.w == 0.0, "{first}");
        assert_stored_samples_match(&stored.joints[0]);

        // every key of an animation 0 s long is at one time: the last counts
        let mut data = build_keys(&[(0, 0), (30000, 50000), (65535, 40000)], &[(0, 0), (65535, 65535)]);
        data[8..12].copy_from_slice(&0.0f32.to_le_bytes());
        data[13..21].fill(0);
        let (stored, _) = parse_animation_with_constraints(&data).expect("animation");
        let joint = &stored.joints[0];
        assert_eq!((joint.rot_keys.len(), joint.pos_keys.len()), (1, 1));
        assert_eq!(joint.position_at(0.0).expect("position").x, LL_MAX_PELVIS_OFFSET);
        assert_stored_samples_match(joint);
    }

    #[test]
    fn stored_keys_take_the_size_of_the_file() {
        let (stored, _) = parse_animation_with_constraints(&build_keys(&[(0, 1), (9, 2), (65535, 3)], &[(5, 6)])).expect("animation");
        let joint = &stored.joints[0];
        let (Keys::Packed { keys: rot, .. }, Keys::Packed { keys: pos, .. }) = (&joint.rot_keys, &joint.pos_keys) else {
            panic!("a version 1.0 file keeps its 16-bit keys");
        };
        assert_eq!((size_of_val(&rot[..]), size_of_val(&pos[..])), (3 * 8, 8));
    }

    #[test]
    fn stored_keys_of_an_old_file_keep_their_floats() {
        let data = build_old_keys(
            &[
                [1.5, 0.1, 0.2, 0.3],
                [0.25, -0.4, 0.0, 1.0],
                [f32::NAN, 0.0, 0.0, 0.0],
                [1.5, 0.3, 0.2, 0.1],
            ],
            &[[0.123_456_7, 2.123_456_7, -4.999_999, 0.001]],
        );
        let (stored, _) = parse_animation_with_constraints(&data).expect("version 0.1");
        let joint = &stored.joints[0];
        assert!(matches!((&joint.rot_keys, &joint.pos_keys), (Keys::Full(_), Keys::Full(_))));
        let rot: Vec<_> = joint.rot_keys.iter().collect();
        assert_eq!(
            rot.iter().map(|k| k.time).collect::<Vec<_>>(),
            [0.25, 1.5],
            "sorted, the NaN left out"
        );
        assert_eq!(rot[1].rotation, ll_euler(Vec3::new(0.3, 0.2, 0.1)), "the last at one time counts");
        assert_eq!(joint.position_at(0.0), Some(Vec3::new(2.123_456_7, -4.999_999, 0.001)));
        assert_stored_samples_match(joint);
    }

    /// "MAINT-6162": an old file cannot put an avatar farther than a new one.
    #[test]
    fn positions_of_an_old_file_stay_within_reach() {
        let data = build_old_keys(
            &[],
            &[
                [0.0, 7.5, -9.25, 0.001],
                [0.5, f32::INFINITY, 1.0e30, -5.0],
                [1.0, f32::NAN, 0.0, 0.0],
            ],
        );
        let animation = parse_animation(&data).expect("version 0.1");
        let keys: Vec<_> = animation.joints[0].pos_keys.iter().map(|k| k.position).collect();
        assert_eq!(keys, [Vec3::new(5.0, -5.0, 0.001), Vec3::new(5.0, 5.0, -5.0)], "the NaN left out");
    }

    /// The bits are those the parser gave when it still unpacked every key at
    /// load, but for the reach of the version 0.1 position. They are written
    /// out, not worked out here, so a wrong field, range or rounding in the
    /// shared steps shows. The numbers are ones that round the same however a
    /// processor adds up and divides when it normalizes.
    #[test]
    fn stored_keys_unpack_to_the_known_bits() {
        let mut new = build_keys(&[(0, 0); 2], &[(0, 0); 2]);
        let end = new.len() - 4;
        let raw = |keys: [[u16; 4]; 2]| keys.as_flattened().iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
        new[end - 36..end - 20].copy_from_slice(&raw([[13107, 45000, 20000, 38000], [40000, 32767, 50000, 10000]]));
        new[end - 16..end].copy_from_slice(&raw([[13107, 45000, 20000, 38000], [40000, 32767, 0, 65535]]));
        let old = build_old_keys(&[[1.5, 0.7, 1.45, 0.35]], &[[0.5, 7.5, -9.25, 0.001]]);
        type Bits<const N: usize> = Vec<(u32, [u32; N])>;
        let files: [(&str, Vec<u8>, Bits<4>, Bits<3>); 2] = [
            (
                "version 1.0",
                new,
                vec![
                    (0x3ecc_cccd, [0x3ebf_22c0, 0xbec7_7ec8, 0x3e23_84a0, 0x3f53_9e23]),
                    (0x3f9c_409c, [0, 0x3f06_a186, 0xbf31_dfb2, 0x3efb_2b28]),
                ],
                vec![
                    (0x3ecc_cccd, [0x3fee_eb70, 0xbff9_5e7a, 0x3f4c_65c8]),
                    (0x3f9c_409c, [0, 0xc0a0_0000, 0x40a0_0000]),
                ],
            ),
            (
                "version 0.1",
                old,
                vec![(0x3fc0_0000, [0x3e13_be7a, 0x3f28_7977, 0xbdcf_dd08, 0x3f3b_6272])],
                vec![(0x3f00_0000, [0x40a0_0000, 0xc0a0_0000, 0x3a83_126f])],
            ),
        ];
        for (version, data, rot, pos) in files {
            let loaded = &parse_animation(&data).expect(version).joints[0];
            let keys: Vec<_> = loaded
                .rot_keys
                .iter()
                .map(|k| (k.time.to_bits(), rotation_bits(k.rotation)))
                .collect();
            assert_eq!(keys, rot, "rotation, {version}");
            let keys: Vec<_> = loaded
                .pos_keys
                .iter()
                .map(|k| (k.time.to_bits(), position_bits(k.position)))
                .collect();
            assert_eq!(keys, pos, "position, {version}");

            // before the first key and after the last, a sample is that key
            let (stored, _) = parse_animation_with_constraints(&data).expect(version);
            let joint = &stored.joints[0];
            for (t, i) in [(0.0, 0), (2.0, rot.len() - 1)] {
                assert_eq!(
                    joint.rotation_at(t).map(rotation_bits),
                    Some(rot[i].1),
                    "rotation at {t}, {version}"
                );
                assert_eq!(
                    joint.position_at(t).map(position_bits),
                    Some(pos[i].1),
                    "position at {t}, {version}"
                );
            }
        }
    }
}

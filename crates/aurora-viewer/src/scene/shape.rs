// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/character/avatar_lad.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h,
//   llappearance/lldriverparam.cpp, llappearance/lldriverparam.h,
//   llappearance/llpolymorph.cpp, llappearance/llpolyskeletaldistortion.cpp,
//   llappearance/llpolyskeletaldistortion.h,
//   llappearance/llviewervisualparam.h, llappearance/llwearable.cpp,
//   llappearance/llwearable.h, llappearance/llwearabletype.cpp,
//   llappearance/llwearabletype.h, llcharacter/llcharacter.cpp,
//   llcharacter/llcharacter.h, llcharacter/llvisualparam.cpp,
//   llcharacter/llvisualparam.h, llmath/llquantize.h, newview/llagent.cpp,
//   newview/llagent.h, newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.
// `moves_skeleton` is ported from MCD Next (MCDSLCore/src/appearance.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under GPL-3.0-or-later.

//! Avatar shape: the visual parameters of `avatar_lad.xml` applied to the
//! skeleton, ported from LLVisualParam / LLDriverParam /
//! LLPolySkeletalDistortion and LLAvatarAppearance::computeBodySize
//! (Second Life viewer, originally LGPL 2.1).
//!
//! The simulator sends the weights of the transmitted parameters (groups 0
//! and 3, by increasing id) as bytes. Driver parameters (height, "male",
//! face sliders...) set the weights of the parameters they drive; skeletal
//! parameters then scale and move bones: `scale = default + Σ w · Δscale`,
//! `position = default + Σ w · Δoffset`. Parameters made for the other sex
//! keep their default weight. Body morphs move and scale the collision
//! volumes (volume morphs); their vertex deformations of the system body
//! mesh are in `morph.rs`.

use super::anim::Rig;
use aurora_assets::Skeleton;
use aurora_llsd::xml;
use glam::Vec3;
use std::collections::{BTreeMap, HashMap};

const SEX_FEMALE: u8 = 1;
const SEX_MALE: u8 = 2;
const SEX_BOTH: u8 = 3;
/// "male" driver parameter.
const PARAM_MALE: i32 = 80;
/// "Hover" (raises the whole avatar).
const PARAM_HOVER: i32 = 11001;

#[derive(Debug, Clone)]
struct Driven {
    id: i32,
    min1: f32,
    max1: f32,
    max2: f32,
    min2: f32,
}

#[derive(Debug, Clone)]
struct BoneDelta {
    joint: usize,
    scale: Vec3,
    offset: Option<Vec3>,
}

#[derive(Debug, Clone)]
enum Kind {
    Skeleton(Vec<BoneDelta>),
    Driver(Vec<Driven>),
    Other,
}

#[derive(Debug, Clone)]
struct Param {
    /// `name=` (an appearance XML writes it next to the id).
    name: Box<str>,
    /// `label=`, or the name without one: LLViewerVisualParamInfo's display
    /// name, the `display=` of an appearance XML.
    display: Box<str>,
    /// The element that defines it (`param_morph`, `param_skeleton`,
    /// `param_driver`, `param_color`, `param_alpha`), the `type=` of an
    /// appearance XML (dump_visual_param, indra/newview/llvoavatar.cpp).
    element: &'static str,
    group: u8,
    min: f32,
    max: f32,
    default: f32,
    sex: u8,
    /// The wearable type that carries it (`wearable=`), as an index of
    /// LLWearableType.
    wearable: Option<u8>,
    kind: Kind,
}

/// The parameter definitions of `avatar_lad.xml`.
#[derive(Debug, Default)]
pub struct ShapeParams {
    params: BTreeMap<i32, Param>,
    /// Ids of the parameters sent in AvatarAppearance, in message order.
    transmitted: Vec<i32>,
}

/// One parameter of a wearable type, as [`ShapeParams::wearable_params`]
/// lists them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WearableParam<'a> {
    pub id: i32,
    pub name: &'a str,
    pub display: &'a str,
    pub element: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub group: u8,
}

/// Collision volume offsets (per unit of weight) of a body morph.
#[derive(Debug, Clone)]
pub struct VolumeMorph {
    pub min: f32,
    pub max: f32,
    /// Sexes it applies to; for the other one it keeps its default weight.
    pub female: bool,
    pub male: bool,
    pub offsets: Vec<(usize, Vec3)>,
}

/// Skeleton of one avatar: local joint positions and scales.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub local_pos: Vec<Vec3>,
    pub scale: Vec<Vec3>,
    pub male: bool,
    /// Hover parameter (m).
    pub hover: f32,
}

fn vec3(s: &str) -> Option<Vec3> {
    let v: Vec<f32> = s.split_whitespace().filter_map(|p| p.parse().ok()).collect();
    (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
}

fn f32_attr(e: &xml::Element, name: &str) -> Option<f32> {
    e.attr(name).and_then(|v| v.trim().parse().ok())
}

/// U8_to_F32 (llquantize.h).
fn u8_to_f32(v: u8, lower: f32, upper: f32) -> f32 {
    let delta = upper - lower;
    let val = v as f32 / 255.0 * delta + lower;
    if val.abs() < delta / 255.0 { 0.0 } else { val }
}

impl ShapeParams {
    /// Parse every `<param>` of the file (skeleton, meshes, layers and
    /// drivers). Bones are resolved against the skeleton; scale deltas are
    /// inherited by the bones' collision volumes, as LLPolySkeletalDistortion::setInfo.
    pub fn parse(lad: &[u8], sk: &Skeleton, rig: &Rig) -> ShapeParams {
        let mut out = ShapeParams::default();
        let Ok(root) = xml::parse(lad) else {
            log::warn!("avatar_lad.xml: cannot parse the visual parameters");
            return out;
        };
        let mut stack = vec![&root];
        while let Some(el) = stack.pop() {
            // Shared parameters keep their first template, as LLCharacter's
            // addSharedVisualParam. The head's Eye Pop precedes the eyelash
            // copy, which has a wider internal range and must not redefine it.
            if el.name == "param"
                && let Some(id) = el.attr("id").and_then(|v| v.trim().parse::<i32>().ok())
                && let Some(param) = Self::parse_param(el, sk, rig)
            {
                out.params.entry(id).or_insert(param);
            }
            stack.extend(el.elements().collect::<Vec<_>>().into_iter().rev());
        }
        out.transmitted = out
            .params
            .iter()
            .filter(|(_, p)| p.group == 0 || p.group == 3)
            .map(|(id, _)| *id)
            .collect();
        log::info!(
            "avatar shape: {} visual parameters, {} transmitted",
            out.params.len(),
            out.transmitted.len()
        );
        out
    }

    fn parse_param(e: &xml::Element, sk: &Skeleton, rig: &Rig) -> Option<Param> {
        let min = f32_attr(e, "value_min").unwrap_or(0.0);
        let max = f32_attr(e, "value_max").unwrap_or(1.0);
        let default = f32_attr(e, "value_default").map(|d| d.clamp(min, max)).unwrap_or(0.0);
        let sex = match e.attr("sex").unwrap_or("both") {
            "male" => SEX_MALE,
            "female" => SEX_FEMALE,
            _ => SEX_BOTH,
        };
        let group = e.attr("group").and_then(|g| g.trim().parse().ok()).unwrap_or(0);
        let kind = if let Some(s) = e.child("param_skeleton") {
            let mut deltas: Vec<BoneDelta> = Vec::new();
            let mut set = |joint: usize, scale: Vec3, offset: Option<Vec3>| {
                // later entries for the same joint replace earlier ones (map)
                match deltas.iter_mut().find(|d| d.joint == joint) {
                    Some(d) => {
                        d.scale = scale;
                        if offset.is_some() {
                            d.offset = offset;
                        }
                    }
                    None => deltas.push(BoneDelta { joint, scale, offset }),
                }
            };
            for b in s.elements().filter(|b| b.name == "bone") {
                let (Some(name), Some(scale)) = (b.attr("name"), b.attr("scale").and_then(vec3)) else {
                    continue;
                };
                let Some(&j) = rig.names.get(name) else {
                    continue;
                };
                let offset = b.attr("offset").and_then(vec3);
                set(j, scale, offset);
                // collision volumes inherit the scale deformation
                for (ci, child) in sk.joints.iter().enumerate().take(rig.len()) {
                    if child.parent == Some(j) && child.is_collision_volume {
                        set(ci, child.scale * scale, None);
                    }
                }
            }
            Kind::Skeleton(deltas)
        } else if let Some(m) = e.child("param_morph").filter(|m| m.elements().any(|v| v.name == "volume_morph")) {
            // body morphs also scale / move collision volumes: what fitted
            // meshes follow (LLPolyMorphTarget volume morphs)
            let deltas = m
                .elements()
                .filter(|v| v.name == "volume_morph")
                .filter_map(|v| {
                    let joint = *rig.names.get(v.attr("name")?)?;
                    Some(BoneDelta {
                        joint,
                        scale: v.attr("scale").and_then(vec3).unwrap_or(Vec3::ZERO),
                        offset: v.attr("pos").and_then(vec3),
                    })
                })
                .collect();
            Kind::Skeleton(deltas)
        } else if let Some(d) = e.child("param_driver") {
            let driven = d
                .elements()
                .filter(|x| x.name == "driven")
                .filter_map(|x| {
                    let id = x.attr("id")?.trim().parse().ok()?;
                    let min1 = f32_attr(x, "min1").unwrap_or(min);
                    let max1 = f32_attr(x, "max1").unwrap_or(max);
                    let max2 = f32_attr(x, "max2").unwrap_or(max1);
                    let min2 = f32_attr(x, "min2").unwrap_or(max1);
                    Some(Driven {
                        id,
                        min1,
                        max1,
                        max2,
                        min2,
                    })
                })
                .collect();
            Kind::Driver(driven)
        } else {
            Kind::Other
        };
        let element = ["param_morph", "param_skeleton", "param_driver", "param_color", "param_alpha"]
            .into_iter()
            .find(|name| e.child(name).is_some())
            .unwrap_or("unknown");
        let name = e.attr("name").unwrap_or_default();
        Some(Param {
            name: name.into(),
            display: e.attr("label").unwrap_or(name).into(),
            element,
            group,
            min,
            max,
            default,
            sex,
            wearable: e.attr("wearable").and_then(crate::world::inventory::wearable::kind_of),
            kind,
        })
    }

    /// Number of bytes in a complete AvatarAppearance parameter block.
    pub fn transmitted_count(&self) -> usize {
        self.transmitted.len()
    }

    /// Weight range of a parameter that a wearable of `kind` carries, as
    /// LLWearable::createVisualParams clones the avatar's parameters whose
    /// wearable type matches (indra/llappearance/llwearable.cpp).
    pub fn wearable_range(&self, id: i32, kind: u8) -> Option<(f32, f32)> {
        self.params.get(&id).filter(|p| p.wearable == Some(kind)).map(|p| (p.min, p.max))
    }

    /// The parameters a wearable of `kind` carries, by id, the same set as
    /// [`Self::wearable_range`] accepts.
    pub fn wearable_params(&self, kind: u8) -> impl Iterator<Item = WearableParam<'_>> {
        self.params
            .iter()
            .filter(move |(_, p)| p.wearable == Some(kind))
            .map(|(&id, p)| WearableParam {
                id,
                name: &p.name,
                display: &p.display,
                element: p.element,
                min: p.min,
                max: p.max,
                default: p.default,
                group: p.group,
            })
    }

    /// Range and default weight of a parameter.
    pub fn range(&self, id: i32) -> Option<(f32, f32, f32)> {
        self.params.get(&id).map(|p| (p.min, p.max, p.default))
    }

    /// Whether a parameter moves a bone or a collision volume, itself or
    /// through the parameters it drives: a mesh body follows it. The others
    /// change only the system body's morphs (the Shape Studio's "System
    /// only"; MCD Next `movesSkeleton`, MCDSLCore/src/appearance.cpp,
    /// Copyright (C) 2026 novamcdowell, GPL-3.0-or-later).
    pub fn moves_skeleton(&self, id: i32) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.params.get(&id).map(|p| &p.kind) {
                Some(Kind::Skeleton(deltas)) if !deltas.is_empty() => return true,
                Some(Kind::Driver(driven)) => todo.extend(driven.iter().map(|d| d.id)),
                _ => {}
            }
        }
        false
    }

    /// Whether a parameter applies to (female, male) avatars.
    pub fn sexes(&self, id: i32) -> Option<(bool, bool)> {
        self.params.get(&id).map(|p| (p.sex & SEX_FEMALE != 0, p.sex & SEX_MALE != 0))
    }

    /// The collision volume moves of a body morph (its volume morphs), for
    /// the driven parameters that avatar physics animates locally.
    pub fn volume_morph(&self, id: i32) -> Option<VolumeMorph> {
        let p = self.params.get(&id)?;
        let Kind::Skeleton(deltas) = &p.kind else {
            return None;
        };
        Some(VolumeMorph {
            min: p.min,
            max: p.max,
            female: p.sex & SEX_FEMALE != 0,
            male: p.sex & SEX_MALE != 0,
            offsets: deltas.iter().filter_map(|d| Some((d.joint, d.offset?))).collect(),
        })
    }

    /// LLDriverParam::getDrivenWeight.
    fn driven_weight(driver: &Param, d: &Driven, driven: &Param, input: f32) -> f32 {
        let (dmin, dmax) = (driven.min, driven.max);
        if input <= d.min1 {
            if d.min1 == d.max1 && d.min1 <= driver.min { dmax } else { dmin }
        } else if input <= d.max1 {
            let t = (input - d.min1) / (d.max1 - d.min1);
            dmin + t * (dmax - dmin)
        } else if input <= d.max2 {
            dmax
        } else if input <= d.min2 {
            let t = (input - d.max2) / (d.min2 - d.max2);
            dmax + t * (dmin - dmax)
        } else if d.max2 >= driver.max {
            dmax
        } else {
            dmin
        }
    }

    /// LLVisualParam::setWeight (clamped) and LLDriverParam::setWeight.
    fn set_weight(&self, weights: &mut HashMap<i32, f32>, id: i32, w: f32, depth: u32) {
        let Some(p) = self.params.get(&id) else {
            return;
        };
        let w = if w.is_finite() { w.clamp(p.min, p.max) } else { p.default };
        weights.insert(id, w);
        if depth > 4 {
            return;
        }
        if let Kind::Driver(list) = &p.kind {
            for d in list {
                if let Some(dp) = self.params.get(&d.id) {
                    let dw = Self::driven_weight(p, d, dp, w);
                    self.set_weight(weights, d.id, dw, depth + 1);
                }
            }
        }
    }

    /// Shape sex without expanding all visual-parameter drivers each frame.
    pub(super) fn is_male(&self, values: &[u8]) -> bool {
        let Some(param) = self.params.get(&PARAM_MALE) else { return false };
        let weight = self
            .transmitted
            .binary_search(&PARAM_MALE)
            .ok()
            .and_then(|index| values.get(index))
            .map_or(param.default, |value| u8_to_f32(*value, param.min, param.max));
        weight > 0.5
    }

    /// Weights of every parameter from the AvatarAppearance values (empty:
    /// defaults).
    pub fn weights(&self, values: &[u8]) -> HashMap<i32, f32> {
        let mut weights: HashMap<i32, f32> = self.params.iter().map(|(id, p)| (*id, p.default)).collect();
        // drivers push their default weight to what they drive
        for (id, p) in &self.params {
            if matches!(p.kind, Kind::Driver(_)) {
                self.set_weight(&mut weights, *id, p.default, 0);
            }
        }
        for (id, v) in self.transmitted.iter().zip(values) {
            if let Some(p) = self.params.get(id) {
                self.set_weight(&mut weights, *id, u8_to_f32(*v, p.min, p.max), 0);
            }
        }
        weights
    }

    /// The weight each parameter really has for these AvatarAppearance
    /// values: one made for the other sex keeps its default weight
    /// (LLPolyMorphTarget::apply, like the skeleton parameters below).
    pub fn effective_weights(&self, values: &[u8]) -> HashMap<i32, f32> {
        self.effective(self.weights(values))
    }

    /// Local wearable compositing also uses non-transmitted layer controls.
    /// Apply their drivers without quantizing the edited values to bytes.
    pub fn edited_weights(&self, base: &[u8], changed: &BTreeMap<i32, f32>) -> HashMap<i32, f32> {
        let mut weights = self.weights(base);
        for (&id, &weight) in changed {
            self.set_weight(&mut weights, id, weight, 0);
        }
        self.effective(weights)
    }

    /// AvatarAppearance values of the default shape with these parameters
    /// (id, weight) changed, as a simulator would send them (demo shapes).
    pub fn values_with(&self, changed: &[(i32, f32)]) -> Vec<u8> {
        self.transmitted
            .iter()
            .map(|id| {
                let Some(p) = self.params.get(id) else {
                    return 0;
                };
                let w = changed.iter().find(|(c, _)| c == id).map_or(p.default, |(_, w)| *w);
                let range = p.max - p.min;
                if range > 0.0 {
                    ((w.clamp(p.min, p.max) - p.min) / range * 255.0).round() as u8
                } else {
                    0
                }
            })
            .collect()
    }

    /// The transmitted values of worn wearables' parameters (the others at
    /// their default), quantised as LLAgent::sendAgentSetAppearance sends
    /// them: F32_to_U8 truncates (llquantize.h), where `values_with` rounds.
    pub fn transmit_values(&self, weights: &BTreeMap<i32, f32>) -> Vec<u8> {
        self.transmitted
            .iter()
            .map(|id| {
                let Some(p) = self.params.get(id) else {
                    return 0;
                };
                let w = weights.get(id).copied().filter(|w| w.is_finite()).unwrap_or(p.default);
                if p.max > p.min {
                    ((w.clamp(p.min, p.max) - p.min) / (p.max - p.min) * 255.0) as u8
                } else {
                    0
                }
            })
            .collect()
    }

    /// Edit the shape only, retaining the other wearables' transmitted values.
    /// F32_to_U8 uses truncation, as llquantize.h / LLAgent::sendAgentSetAppearance.
    pub fn edit_values(&self, base: &[u8], changed: &BTreeMap<i32, f32>) -> Vec<u8> {
        self.transmitted
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let Some(p) = self.params.get(id) else {
                    return 0;
                };
                if let Some(w) = changed.get(id).filter(|w| w.is_finite()) {
                    if p.max > p.min {
                        ((w.clamp(p.min, p.max) - p.min) / (p.max - p.min) * 255.0) as u8
                    } else {
                        0
                    }
                } else {
                    base.get(i).copied().unwrap_or_else(|| {
                        if p.max > p.min {
                            ((p.default - p.min) / (p.max - p.min) * 255.0) as u8
                        } else {
                            0
                        }
                    })
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub fn effective_weights_for_sex(&self, male: bool) -> HashMap<i32, f32> {
        let mut weights = self.weights(&[]);
        self.set_weight(&mut weights, PARAM_MALE, f32::from(male), 0);
        self.effective(weights)
    }

    fn effective(&self, mut weights: HashMap<i32, f32>) -> HashMap<i32, f32> {
        let male = weights.get(&PARAM_MALE).copied().unwrap_or(0.0) > 0.5;
        let sex = if male { SEX_MALE } else { SEX_FEMALE };
        for (id, p) in &self.params {
            if p.sex & sex == 0 {
                weights.insert(*id, p.default);
            }
        }
        weights
    }

    /// The avatar's skeleton for these AvatarAppearance values.
    pub fn shape(&self, values: &[u8], rig: &Rig) -> Shape {
        let weights = self.weights(values);
        self.shape_weights(weights, rig)
    }
    pub fn preview_shape(&self, male: bool, rig: &Rig) -> Shape {
        let mut weights = self.weights(&[]);
        self.set_weight(&mut weights, PARAM_MALE, f32::from(male), 0);
        self.shape_weights(weights, rig)
    }
    pub fn weights_with(&self, values: &[u8], changed: &BTreeMap<i32, f32>) -> HashMap<i32, f32> {
        let mut weights = self.weights(values);
        for (id, weight) in changed {
            if weight.is_finite() {
                self.set_weight(&mut weights, *id, *weight, 0);
            }
        }
        self.effective(weights)
    }
    pub fn shape_weights(&self, weights: HashMap<i32, f32>, rig: &Rig) -> Shape {
        let male = weights.get(&PARAM_MALE).copied().unwrap_or(0.0) > 0.5;
        let sex = if male { SEX_MALE } else { SEX_FEMALE };
        let mut local_pos = rig.local_pos.clone();
        let mut scale = rig.scale.clone();
        for (id, p) in &self.params {
            let Kind::Skeleton(deltas) = &p.kind else {
                continue;
            };
            let w = if p.sex & sex != 0 {
                weights.get(id).copied().unwrap_or(p.default)
            } else {
                p.default
            };
            if w == 0.0 {
                continue;
            }
            for d in deltas {
                if let Some(s) = scale.get_mut(d.joint) {
                    *s += d.scale * w;
                }
                if let (Some(o), Some(p)) = (d.offset, local_pos.get_mut(d.joint)) {
                    *p += o * w;
                }
            }
        }
        Shape {
            local_pos,
            scale,
            male,
            hover: weights.get(&PARAM_HOVER).copied().unwrap_or(0.0),
        }
    }
}

/// LLAvatarAppearance::computeBodySize: (pelvis to foot, body height).
pub fn body_size(rig: &Rig, local_pos: &[Vec3], scale: &[Vec3]) -> (f32, f32) {
    let j = |n: &str| rig.names.get(n).copied();
    let pos = |n: &str| j(n).and_then(|i| local_pos.get(i)).copied().unwrap_or(Vec3::ZERO);
    let sc = |n: &str| j(n).and_then(|i| scale.get(i)).copied().unwrap_or(Vec3::ONE);
    let pelvis_to_foot = pos("mHipLeft").z * sc("mPelvis").z
        - pos("mKneeLeft").z * sc("mHipLeft").z
        - pos("mAnkleLeft").z * sc("mKneeLeft").z
        - pos("mFootLeft").z * sc("mAnkleLeft").z;
    let height = pelvis_to_foot
        + std::f32::consts::SQRT_2 * (pos("mSkull").z * sc("mHead").z)
        + pos("mHead").z * sc("mNeck").z
        + pos("mNeck").z * sc("mChest").z
        + pos("mChest").z * sc("mTorso").z
        + pos("mTorso").z * sc("mPelvis").z;
    (pelvis_to_foot, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load() -> (Skeleton, Rig, ShapeParams) {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/character/");
        let sk = Skeleton::parse(&std::fs::read(format!("{dir}avatar_skeleton.xml")).unwrap()).unwrap();
        let rig = Rig::new(&sk);
        let p = ShapeParams::parse(&std::fs::read(format!("{dir}avatar_lad.xml")).unwrap(), &sk, &rig);
        (sk, rig, p)
    }

    #[test]
    fn gait_sex_matches_the_shape_for_partial_and_complete_appearances() {
        let (_, rig, p) = load();
        assert!(!ShapeParams::default().is_male(&[]));
        assert_eq!(p.is_male(&[]), p.shape(&[], &rig).male);
        let index = p.transmitted.binary_search(&PARAM_MALE).expect("male parameter");
        let mut values = p.values_with(&[]);
        for weight in [0, 127, 128, 255] {
            values[index] = weight;
            for len in [0, index, index + 1, values.len()] {
                let values = &values[..len];
                assert_eq!(p.is_male(values), p.shape(values, &rig).male);
            }
        }
    }

    #[test]
    fn shape_from_appearance_values() {
        let (_, rig, p) = load();
        assert_eq!(p.transmitted_count(), 253);
        // defaults: a female avatar of about 1.9 m (body size incl. head)
        let d = p.shape(&[], &rig);
        assert!(!d.male);
        let (p2f, h) = body_size(&rig, &d.local_pos, &d.scale);
        eprintln!("default pelvis to foot {p2f}, height {h}, root offset {}", 0.5 * h - p2f);
        assert!(p2f > 0.8 && p2f < 1.3, "pelvis to foot {p2f}");
        assert!(h > 1.5 && h < 2.3, "height {h}");
        // "male" at its maximum (index of param 80 in the message)
        let i80 = p.transmitted.iter().position(|id| *id == PARAM_MALE).unwrap();
        let mut v = vec![0u8; p.transmitted_count()];
        // keep every other parameter at its default value
        for (k, id) in p.transmitted.iter().enumerate() {
            let q = &p.params[id];
            v[k] = (((q.default - q.min) / (q.max - q.min)) * 255.0).round() as u8;
        }
        v[i80] = 255;
        let m = p.shape(&v, &rig);
        assert!(m.male);
        assert_ne!(m.scale, d.scale, "male skeleton changes bone scales");
        // the Height slider changes the body height
        let ih = p.transmitted.iter().position(|id| *id == 33).unwrap();
        let mut tall = v.clone();
        tall[ih] = 255;
        let mut short = v.clone();
        short[ih] = 0;
        let (s1, s2) = (p.shape(&tall, &rig), p.shape(&short, &rig));
        let ht = body_size(&rig, &s1.local_pos, &s1.scale).1;
        let hs = body_size(&rig, &s2.local_pos, &s2.scale).1;
        assert!(ht > hs + 0.2, "tall {ht} short {hs}");
        // body morphs carry collision volume deformations (fitted mesh)
        let belly = rig.names["BELLY"];
        assert!(
            p.params
                .values()
                .any(|q| matches!(&q.kind, Kind::Skeleton(d) if d.iter().any(|b| b.joint == belly)))
        );
    }

    #[test]
    fn shared_eye_pop_uses_the_head_range_and_editing_retains_other_wearables() {
        let (_, _, params) = load();
        assert_eq!((params.params[&664].min, params.params[&664].max), (-1.3, 1.3));
        let base = params.values_with(&[(664, 0.25), (80, 1.0)]);
        let edited = params.edit_values(&base, &BTreeMap::from([(664, 1.3)]));
        let eye = params.transmitted.iter().position(|id| *id == 664).expect("eye pop");
        assert_eq!(edited[eye], 255);
        for (index, id) in params.transmitted.iter().enumerate() {
            if *id != 664 {
                assert_eq!(edited[index], base[index]);
            }
        }
    }
}

#[cfg(test)]
mod transmit_tests {
    use crate::scene::avatar::AvatarLibrary;
    use std::collections::BTreeMap;

    #[test]
    fn transmitted_values_truncate_as_the_legacy_viewer_sends_them() {
        let lib = AvatarLibrary::load();
        let p = &lib.shape_params;
        let defaults = p.transmit_values(&BTreeMap::new());
        assert_eq!(defaults.len(), p.transmitted_count());
        // a weight a hair under a step goes down, where rounding goes up
        let id = p.transmitted[0];
        let param = &p.params[&id];
        let step = (param.max - param.min) / 255.0;
        let weight = param.min + step * 10.9;
        let values = p.transmit_values(&BTreeMap::from([(id, weight)]));
        assert_eq!(values[0], 10);
        assert_eq!(p.values_with(&[(id, weight)])[0], 11);
    }
}

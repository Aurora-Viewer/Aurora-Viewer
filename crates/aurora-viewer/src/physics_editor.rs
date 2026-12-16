// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llpaneleditwearable.cpp, newview/llpaneleditwearable.h,
//   newview/llviewerwearable.cpp, newview/llviewerwearable.h,
//   llappearance/llwearabletype.cpp, llappearance/llwearabletype.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/character/avatar_lad.xml,
//   newview/skins/default/xui/en/panel_edit_physics.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Editing the worn physics layer (wearable type 15) and "New physics".
//! LLPanelEditWearable's physics panel (indra/newview/llpaneleditwearable.cpp,
//! skins/default/xui/en/panel_edit_physics.xml) and
//! LLAgentWearables::createWearable / wear_and_edit_cb
//! (indra/newview/llagentwearables.cpp), originally LGPL 2.1.
//!
//! Dual-profile support (#1786):
//! - **Legacy fallback (`10000..=10032`)**: standard `LLPhysicsMotion` weights
//!   saved to the grid `LLWearable` asset and baked into `AvatarAppearance`
//!   for Default / Firestorm viewers.
//! - **Aurora (Enhanced)**: independent Enhanced-tuned slider weights stored
//!   locally per wearable item UUID in `Settings::aurora_physics_profiles` and
//!   whispered silently between nearby Aurora viewers over the LSL bridge's
//!   query channel (`<auroraPhysics>`).

use crate::scene::body_physics::Mode as PhysicsMode;
use crate::world::appearance::FT_CLOTHING;
use crate::{shape_editor::Draft, world::World};
use aurora_assets::wearable::Wearable;
use aurora_net::{
    NetCommand,
    bridge::query::{PHYSICS_HEX_LEN, PHYSICS_SOFT_HEX_LEN},
    inventory::InvItem,
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

/// Wearable type of a physics layer (LLWearableType::WT_PHYSICS).
pub const KIND: u8 = 15;
/// Sex parameter of the shape (above 0.5: male).
const PARAM_MALE: i32 = 80;
/// Legacy migration offset from earlier prototype wearables (`20000..=20032`).
const LEGACY_PROTO_OFFSET: i32 = 10000;

/// Which physics profile menu is currently being viewed and previewed in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Profile {
    /// Aurora-only Enhanced physics (saved locally per wearable + whispered to Aurora peers).
    #[default]
    Aurora,
    /// Standard `10000..=10032` physics saved to the grid wearable for Legacy viewers.
    Legacy,
}

/// One slider: a tweakable physics parameter of avatar_lad.xml.
#[derive(Debug, PartialEq)]
pub struct Param {
    pub id: i32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// `sex="female"`: hidden on a male avatar (getSortedParams).
    pub female: bool,
}

const fn param(id: i32, min: f32, max: f32, default: f32, female: bool) -> Param {
    Param {
        id,
        min,
        max,
        default,
        female,
    }
}

/// The physics parameters, in avatar_lad.xml's order (their display order).
pub const PARAMS: [Param; 33] = [
    param(10000, 0.1, 1.0, 0.1, true),
    param(10001, 0.0, 30.0, 0.0, true),
    param(10002, 0.0, 10.0, 1.0, true),
    param(10003, 0.0, 3.0, 0.0, true),
    param(10004, 0.0, 100.0, 10.0, true),
    param(10005, 1.0, 100.0, 10.0, true),
    param(10006, 0.0, 1.0, 0.2, true),
    param(10007, 0.0, 3.0, 0.0, true),
    param(10008, 0.0, 100.0, 10.0, true),
    param(10009, 1.0, 100.0, 10.0, true),
    param(10010, 0.0, 1.0, 0.2, true),
    param(10011, 0.1, 1.0, 0.1, false),
    param(10012, 0.0, 30.0, 0.0, false),
    param(10013, 0.0, 10.0, 1.0, false),
    param(10014, 0.0, 3.0, 0.0, false),
    param(10015, 0.0, 100.0, 10.0, false),
    param(10016, 1.0, 100.0, 10.0, false),
    param(10017, 0.0, 1.0, 0.2, false),
    param(10018, 0.1, 1.0, 0.1, false),
    param(10019, 0.0, 30.0, 0.0, false),
    param(10020, 0.0, 10.0, 1.0, false),
    param(10021, 0.0, 3.0, 0.0, false),
    param(10022, 0.0, 100.0, 10.0, false),
    param(10023, 1.0, 100.0, 10.0, false),
    param(10024, 0.0, 1.0, 0.2, false),
    param(10025, 0.0, 3.0, 0.0, false),
    param(10026, 0.0, 100.0, 10.0, false),
    param(10027, 1.0, 100.0, 10.0, false),
    param(10028, 0.0, 1.0, 0.2, false),
    param(10029, 0.0, 3.0, 0.0, true),
    param(10030, 0.0, 100.0, 10.0, true),
    param(10031, 1.0, 100.0, 10.0, true),
    param(10032, 0.0, 1.0, 0.2, true),
];

/// Accordion index of the Aurora-only `Soft contact deformation` section.
pub const SOFT_DEFORM_GROUP: usize = 7;

/// Aurora-only soft-contact mesh deformation parameters (`30001..=30004`),
/// displayed exclusively on [`Profile::Aurora`], stored locally per wearable
/// and synced between Aurora viewers via `<auroraPhysics>`, never uploaded to
/// standard 33-parameter `LLWearable` assets.
///
/// Range `0.0..=2.0` with `default: 1.0` maps to `0..=100` in the editor UI
/// with `50.0` as the balanced `1.0×` default (`0.0` = Off, `100.0` = `2.0×`).
pub const AURORA_SOFT_PARAMS: [Param; 4] = [
    param(30001, 0.0, 2.0, 1.0, true),
    param(30002, 0.0, 2.0, 1.0, false),
    param(30003, 0.0, 2.0, 1.0, false),
    param(30004, 0.0, 2.0, 1.0, false),
];

impl Param {
    pub fn label(&self) -> &'static str {
        match self.id {
            10000 => aurora_i18n::tr!("physics-breast-mass"),
            10001 => aurora_i18n::tr!("physics-breast-gravity"),
            10002 => aurora_i18n::tr!("physics-breast-drag"),
            10011 => aurora_i18n::tr!("physics-belly-mass"),
            10012 => aurora_i18n::tr!("physics-belly-gravity"),
            10013 => aurora_i18n::tr!("physics-belly-drag"),
            10018 => aurora_i18n::tr!("physics-butt-mass"),
            10019 => aurora_i18n::tr!("physics-butt-gravity"),
            10020 => aurora_i18n::tr!("physics-butt-drag"),
            30001 => aurora_i18n::tr!("physics-soft-breasts"),
            30002 => aurora_i18n::tr!("physics-soft-belly"),
            30003 => aurora_i18n::tr!("physics-soft-butt"),
            30004 => aurora_i18n::tr!("physics-soft-bulge"),
            // each motion: Max Effect, Spring, Gain, Damping
            _ => match GROUPS[..6].iter().find_map(|g| g.params.iter().position(|id| *id == self.id)) {
                Some(0) => aurora_i18n::tr!("physics-max-effect"),
                Some(1) => aurora_i18n::tr!("physics-spring"),
                Some(2) => aurora_i18n::tr!("physics-gain"),
                _ => aurora_i18n::tr!("physics-damping"),
            },
        }
    }
}

pub fn param_by_id(id: i32) -> Option<&'static Param> {
    PARAMS.iter().find(|p| p.id == id)
}

pub fn aurora_soft_param_by_id(id: i32) -> Option<&'static Param> {
    AURORA_SOFT_PARAMS.iter().find(|p| p.id == id)
}

/// One accordion tab of panel_edit_physics.xml (a SUBPART_PHYSICS_* entry):
/// the parameters of its edit_group, in display order.
pub struct Group {
    /// SEX_FEMALE subpart: the tab is hidden on a male avatar.
    pub female: bool,
    pub params: &'static [i32],
}

pub const GROUPS: [Group; 7] = [
    // physics_breasts_updown
    Group {
        female: true,
        params: &[10003, 10004, 10005, 10006],
    },
    // physics_breasts_inout
    Group {
        female: true,
        params: &[10007, 10008, 10009, 10010],
    },
    // physics_breasts_leftright
    Group {
        female: true,
        params: &[10029, 10030, 10031, 10032],
    },
    // physics_belly_updown
    Group {
        female: false,
        params: &[10014, 10015, 10016, 10017],
    },
    // physics_butt_updown
    Group {
        female: false,
        params: &[10021, 10022, 10023, 10024],
    },
    // physics_butt_leftright
    Group {
        female: false,
        params: &[10025, 10026, 10027, 10028],
    },
    // physics_advanced
    Group {
        female: false,
        params: &[10000, 10001, 10002, 10011, 10012, 10013, 10018, 10019, 10020],
    },
];

pub fn group_label(index: usize) -> &'static str {
    match index {
        0 => aurora_i18n::tr!("physics-group-breasts-bounce"),
        1 => aurora_i18n::tr!("physics-group-breasts-cleavage"),
        2 => aurora_i18n::tr!("physics-group-breasts-sway"),
        3 => aurora_i18n::tr!("physics-group-belly-bounce"),
        4 => aurora_i18n::tr!("physics-group-butt-bounce"),
        5 => aurora_i18n::tr!("physics-group-butt-sway"),
        6 => aurora_i18n::tr!("physics-group-advanced"),
        _ => aurora_i18n::tr!("physics-group-soft-deform"),
    }
}

/// The tabs shown, by index into [`GROUPS`]: the breasts' only on a female
/// avatar (LLPanelEditWearable::showWearable).
pub fn visible_groups(male: bool) -> Vec<usize> {
    (0..GROUPS.len()).filter(|k| !(male && GROUPS[*k].female)).collect()
}

/// Accordion tabs visible in `profile`: `Aurora (Enhanced)` appends
/// [`SOFT_DEFORM_GROUP`], while `Legacy fallback` shows only standard `GROUPS`.
pub fn visible_groups_for(profile: Profile, male: bool) -> Vec<usize> {
    let mut groups = visible_groups(male);
    if profile == Profile::Aurora {
        groups.push(SOFT_DEFORM_GROUP);
    }
    groups
}

/// The sliders of a tab (getSortedParams: the avatar's sex).
pub fn visible_params(group: usize, male: bool) -> Vec<&'static Param> {
    GROUPS
        .get(group)
        .into_iter()
        .flat_map(|g| g.params)
        .filter_map(|id| param_by_id(*id))
        .filter(|p| !(male && p.female))
        .collect()
}

/// Sliders of `group` in `profile`, filtered by avatar sex.
pub fn visible_params_for(profile: Profile, group: usize, male: bool) -> Vec<&'static Param> {
    if group == SOFT_DEFORM_GROUP {
        if profile != Profile::Aurora {
            return Vec::new();
        }
        return AURORA_SOFT_PARAMS.iter().filter(|p| !(male && p.female)).collect();
    }
    visible_params(group, male)
}

pub fn is_physics(it: &InvItem) -> bool {
    it.asset_type == 5 && it.flags & 0xff == u32::from(KIND)
}

/// The physics layer of the current outfit (one at most: not multiwear).
pub fn worn_physics(world: &World) -> Option<Uuid> {
    crate::world::appearance::cof(&world.inventory)
        .into_iter()
        .flat_map(|cof| crate::world::appearance::folder_links(&world.inventory, cof))
        .filter(|l| !l.folder)
        .map(|l| l.target)
        .find(|id| world.inventory.items.get(id).is_some_and(is_physics))
}

/// Our avatar is male, by its shape as currently shown.
pub fn male(world: &World) -> bool {
    let values = world.visual_params(&world.agent_id).unwrap_or(&[]);
    world
        .avatar_lib
        .shape_params
        .weights(values)
        .get(&PARAM_MALE)
        .is_some_and(|w| *w > 0.5)
}

/// Encode `Aurora (Enhanced)` weights (`10000..=10032`, plus optional `30001..=30004`
/// soft-deformation multipliers when customized away from `1.0`) into `66` or `74`
/// lowercase hex digits (`u8` `0..=255` quantization).
pub fn encode_whisper_hex(weights: &HashMap<i32, f32>) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(PHYSICS_SOFT_HEX_LEN);
    for p in &PARAMS {
        let v = weights
            .get(&p.id)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(p.default)
            .clamp(p.min, p.max);
        let norm = ((v - p.min) / (p.max - p.min)).clamp(0.0, 1.0);
        let byte = (norm * 255.0).round() as u8;
        let _ = write!(&mut out, "{byte:02x}");
    }
    let has_custom_soft = AURORA_SOFT_PARAMS.iter().any(|sp| {
        let v = weights
            .get(&sp.id)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(sp.default)
            .clamp(sp.min, sp.max);
        (v - sp.default).abs() > 1e-3
    });
    if has_custom_soft {
        for sp in &AURORA_SOFT_PARAMS {
            let v = weights
                .get(&sp.id)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(sp.default)
                .clamp(sp.min, sp.max);
            let norm = ((v - sp.min) / (sp.max - sp.min)).clamp(0.0, 1.0);
            let byte = (norm * 255.0).round() as u8;
            let _ = write!(&mut out, "{byte:02x}");
        }
    }
    out
}

/// Decode a `66`- or `74`-character hex whisper payload back into `10000..=10032`
/// and `30001..=30004` weights (`66`-hex defaults `30001..=30004` to `1.0`).
pub fn decode_whisper_hex(hex: &str) -> Option<HashMap<i32, f32>> {
    if (hex.len() != PHYSICS_HEX_LEN && hex.len() != PHYSICS_SOFT_HEX_LEN) || !hex.is_ascii() {
        return None;
    }
    let mut out = HashMap::with_capacity(PARAMS.len() + AURORA_SOFT_PARAMS.len());
    for (idx, p) in PARAMS.iter().enumerate() {
        let byte = u8::from_str_radix(&hex[idx * 2..idx * 2 + 2], 16).ok()?;
        let val = p.min + (p.max - p.min) * (f32::from(byte) / 255.0);
        out.insert(p.id, val.clamp(p.min, p.max));
    }
    if hex.len() == PHYSICS_SOFT_HEX_LEN {
        for (k, sp) in AURORA_SOFT_PARAMS.iter().enumerate() {
            let off = PHYSICS_HEX_LEN + k * 2;
            let byte = u8::from_str_radix(&hex[off..off + 2], 16).ok()?;
            let val = if byte == 128 {
                sp.default
            } else {
                sp.min + (sp.max - sp.min) * (f32::from(byte) / 255.0)
            };
            out.insert(sp.id, val.clamp(sp.min, sp.max));
        }
    } else {
        for sp in &AURORA_SOFT_PARAMS {
            out.insert(sp.id, sp.default);
        }
    }
    Some(out)
}

pub fn pairs_to_btree(pairs: &[(i32, f32)]) -> Option<BTreeMap<i32, f32>> {
    if pairs.is_empty() {
        return None;
    }
    let raw: HashMap<i32, f32> = pairs.iter().copied().collect();
    Some(
        PARAMS
            .iter()
            .chain(AURORA_SOFT_PARAMS.iter())
            .map(|p| {
                let v = raw
                    .get(&p.id)
                    .copied()
                    .filter(|v| v.is_finite())
                    .unwrap_or(p.default)
                    .clamp(p.min, p.max);
                (p.id, v)
            })
            .collect(),
    )
}

pub fn btree_to_pairs(map: &BTreeMap<i32, f32>) -> Vec<(i32, f32)> {
    PARAMS
        .iter()
        .chain(AURORA_SOFT_PARAMS.iter())
        .map(|p| {
            let v = map
                .get(&p.id)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(p.default)
                .clamp(p.min, p.max);
            (p.id, v)
        })
        .collect()
}

pub fn btree_to_hashmap(map: &BTreeMap<i32, f32>) -> HashMap<i32, f32> {
    map.iter().map(|(k, v)| (*k, *v)).collect()
}

#[cfg(test)]
pub fn value(draft: &Draft, param: &Param) -> f32 {
    draft
        .edited
        .params
        .get(&param.id)
        .copied()
        .unwrap_or(param.default)
        .clamp(param.min, param.max)
}

#[cfg(test)]
pub fn set(draft: &mut Draft, param: &Param, value: f32) {
    if value.is_finite() {
        draft.edited.params.insert(param.id, value.clamp(param.min, param.max));
    }
}

/// The Legacy physics weights (`10000..=10032`) of a layer: catalogued parameters
/// only, so a stray id in an asset never previews another wearable's parameter.
fn physics_weights(wearable: &Wearable) -> BTreeMap<i32, f32> {
    PARAMS
        .iter()
        .map(|p| {
            let v = wearable
                .params
                .get(&p.id)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(p.default)
                .clamp(p.min, p.max);
            (p.id, v)
        })
        .collect()
}

/// "New physics" waiting for the server: created in `parent` under `name`,
/// then worn and edited (wear_and_edit_cb).
#[derive(Debug, Clone, PartialEq)]
struct Creating {
    parent: Uuid,
    name: String,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// Active profile menu (`Aurora (Enhanced)` vs `Legacy fallback`).
    pub profile: Profile,
    /// The open tab (single expansion accordion), by index into [`GROUPS`].
    pub group: Option<usize>,
    pub draft: Option<Draft>,
    /// Saved local `Aurora (Enhanced)` slider map for `draft.item.id` (`None` when unsplit).
    pub aurora_original: Option<BTreeMap<i32, f32>>,
    /// Live-edited `Aurora (Enhanced)` slider map (`None` until split from `Legacy fallback`).
    pub aurora_edited: Option<BTreeMap<i32, f32>>,
    pub loading: Option<(Uuid, Uuid)>,
    pub message: String,
    pub copy_name: Option<String>,
    pub close_confirmation: bool,
    pub close_after_save: bool,
    creating: Option<Creating>,
    /// A new layer to edit once the outfit wears it
    /// (requestEditingWearable).
    edit_when_worn: Option<Uuid>,
    /// AURORA_DEMO_PHYSICS_EDIT=drag: when the sliders start moving.
    pub(crate) demo_drag: Option<std::time::Instant>,
    /// Import of an appearance XML into the draft.
    pub xml: crate::shape_editor::xml_import::Import,
    /// Export of the draft to an appearance XML.
    pub xml_export: crate::shape_editor::xml_export::Export,
}

fn aurora_weights_from_legacy(wearable: &Wearable) -> BTreeMap<i32, f32> {
    let mut map = physics_weights(wearable);
    for sp in &AURORA_SOFT_PARAMS {
        map.insert(sp.id, sp.default);
    }
    map
}

/// Apply an imported XML `Archetype` (`10000..=10032` + optional `30001..=30004` on Aurora)
/// into `profile` using disjoint fields.
pub fn apply_xml_in(
    archetype: &crate::shape_editor::xml_import::Archetype,
    draft: &mut Draft,
    aurora_original: &Option<BTreeMap<i32, f32>>,
    aurora_edited: &mut Option<BTreeMap<i32, f32>>,
    profile: Profile,
    lad: &crate::scene::shape::ShapeParams,
) -> usize {
    if aurora_edited.is_none() {
        *aurora_edited = Some(aurora_weights_from_legacy(&draft.edited));
    }
    let mut temp: BTreeMap<i32, f32> = match profile {
        Profile::Aurora => aurora_edited.clone().unwrap_or_else(|| aurora_weights_from_legacy(&draft.edited)),
        Profile::Legacy => physics_weights(&draft.edited),
    };
    let mut count = crate::shape_editor::xml_import::apply(archetype, KIND, lad, &mut temp);
    if count > 0 {
        for p in &PARAMS {
            if let Some(&v) = temp.get(&p.id) {
                let clamped = v.clamp(p.min, p.max);
                match profile {
                    Profile::Aurora => {
                        if let Some(aur) = aurora_edited {
                            aur.insert(p.id, clamped);
                        }
                    }
                    Profile::Legacy => {
                        draft.edited.params.insert(p.id, clamped);
                    }
                }
            }
        }
    }
    if profile == Profile::Aurora
        && let Some(aur) = aurora_edited
    {
        for &(id, value) in &archetype.params {
            if let Some(sp) = aurora_soft_param_by_id(id)
                && value.is_finite()
            {
                aur.insert(sp.id, value.clamp(sp.min, sp.max));
                count += 1;
            }
        }
    }
    if aurora_original.is_none()
        && let Some(aur) = aurora_edited
        && PARAMS.iter().all(|p| {
            let leg = draft.edited.params.get(&p.id).copied().unwrap_or(p.default);
            let a = aur.get(&p.id).copied().unwrap_or(leg);
            (leg - a).abs() < 1e-6
        })
        && AURORA_SOFT_PARAMS.iter().all(|sp| {
            let a = aur.get(&sp.id).copied().unwrap_or(sp.default);
            (a - sp.default).abs() < 1e-6
        })
    {
        *aurora_edited = None;
    }
    count
}

impl State {
    /// Set initial profile tab before opening (`Aurora` when viewer runs Enhanced mode).
    pub fn set_default_profile(&mut self, enhanced: bool) {
        if !self.open {
            self.profile = if enhanced { Profile::Aurora } else { Profile::Legacy };
        }
    }

    pub fn aurora_dirty(&self) -> bool {
        self.aurora_edited != self.aurora_original
    }

    pub fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| d.dirty()) || self.aurora_dirty()
    }

    pub fn value_in(&self, profile: Profile, param: &Param) -> f32 {
        let Some(draft) = &self.draft else {
            return param.default;
        };
        let raw = match profile {
            Profile::Aurora => self
                .aurora_edited
                .as_ref()
                .and_then(|m| m.get(&param.id))
                .or_else(|| draft.edited.params.get(&param.id))
                .copied(),
            Profile::Legacy => draft.edited.params.get(&param.id).copied(),
        };
        raw.unwrap_or(param.default).clamp(param.min, param.max)
    }

    fn ensure_aurora_split(&mut self) {
        if self.aurora_edited.is_none()
            && let Some(draft) = &self.draft
        {
            self.aurora_edited = Some(aurora_weights_from_legacy(&draft.edited));
        }
    }

    fn collapse_identical_if_unsplit(&mut self) {
        if self.aurora_original.is_some() {
            return;
        }
        let (Some(draft), Some(aur)) = (&self.draft, &self.aurora_edited) else {
            return;
        };
        let identical = PARAMS.iter().all(|p| {
            let leg = draft.edited.params.get(&p.id).copied().unwrap_or(p.default);
            let a = aur.get(&p.id).copied().unwrap_or(leg);
            (leg - a).abs() < 1e-6
        }) && AURORA_SOFT_PARAMS.iter().all(|sp| {
            let a = aur.get(&sp.id).copied().unwrap_or(sp.default);
            (a - sp.default).abs() < 1e-6
        });
        if identical {
            self.aurora_edited = None;
        }
    }

    /// Edit `param` in `profile`, snapshotting both profiles first so adjusting
    /// `Legacy fallback` preserves `Aurora (Enhanced)` and vice versa.
    pub fn set_in(&mut self, profile: Profile, param: &Param, val: f32) {
        if !val.is_finite() || self.draft.is_none() {
            return;
        }
        self.ensure_aurora_split();
        let clamped = val.clamp(param.min, param.max);
        match profile {
            Profile::Aurora => {
                if let Some(aur) = &mut self.aurora_edited {
                    aur.insert(param.id, clamped);
                }
            }
            Profile::Legacy => {
                if aurora_soft_param_by_id(param.id).is_none()
                    && let Some(draft) = &mut self.draft
                {
                    draft.edited.params.insert(param.id, clamped);
                }
            }
        }
        self.collapse_identical_if_unsplit();
    }

    /// Copy all 33 weights from the opposite profile into `dst` (`Copy from Legacy` / `Copy from Aurora`),
    /// preserving any Aurora-only soft-deformation sliders already set on `Aurora (Enhanced)`.
    pub fn copy_profile(&mut self, dst: Profile) {
        if self.draft.is_none() {
            return;
        }
        self.ensure_aurora_split();
        match dst {
            Profile::Aurora => {
                if let Some(draft) = &self.draft {
                    let mut map = physics_weights(&draft.edited);
                    for sp in &AURORA_SOFT_PARAMS {
                        let cur = self
                            .aurora_edited
                            .as_ref()
                            .and_then(|m| m.get(&sp.id))
                            .copied()
                            .unwrap_or(sp.default)
                            .clamp(sp.min, sp.max);
                        map.insert(sp.id, cur);
                    }
                    self.aurora_edited = Some(map);
                }
            }
            Profile::Legacy => {
                if let (Some(draft), Some(aur)) = (&mut self.draft, &self.aurora_edited) {
                    for p in &PARAMS {
                        let v = aur.get(&p.id).copied().unwrap_or(p.default).clamp(p.min, p.max);
                        draft.edited.params.insert(p.id, v);
                    }
                }
            }
        }
        self.collapse_identical_if_unsplit();
    }

    /// Extract weights for `profile` (`10000..=10032` on `Legacy`, plus `30001..=30004` on `Aurora`).
    pub fn profile_weights(&self, profile: Profile) -> BTreeMap<i32, f32> {
        let mut map: BTreeMap<i32, f32> = PARAMS.iter().map(|p| (p.id, self.value_in(profile, p))).collect();
        if profile == Profile::Aurora {
            for sp in &AURORA_SOFT_PARAMS {
                map.insert(sp.id, self.value_in(Profile::Aurora, sp));
            }
        }
        map
    }

    pub fn open_item(&mut self, world: &mut World, item: Uuid) -> Option<NetCommand> {
        if self.draft.as_ref().is_some_and(|d| d.pending.is_some()) || self.dirty() {
            self.open = true;
            return None;
        }
        self.open = true;
        self.message.clear();
        self.draft = None;
        self.aurora_original = None;
        self.aurora_edited = None;
        self.copy_name = None;
        self.close_confirmation = false;
        self.close_after_save = false;
        self.edit_when_worn = None;
        if self.group.is_none() {
            self.group = visible_groups(male(world)).first().copied();
        }
        world.preview_shape(None);
        let Some(it) = world
            .inventory
            .items
            .get(&item)
            .filter(|it| Some(it.id) == worn_physics(world))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("physics-no-physics").into();
            return None;
        };
        self.loading = Some((it.id, it.asset_id));
        Some(NetCommand::PreviewInventoryItem(it))
    }

    /// Synchronize the active worn physics layer's local `Aurora (Enhanced)` profile
    /// into `world` and return the 66-hex whisper-sync payload to broadcast in-world.
    pub fn sync_worn(&self, world: &mut World, profiles: &BTreeMap<String, Vec<(i32, f32)>>) -> Option<String> {
        if self.open && self.draft.is_some() {
            return world.own_aurora_physics().map(encode_whisper_hex);
        }
        let active = worn_physics(world)
            .and_then(|id| profiles.get(&id.to_string()))
            .and_then(|pairs| pairs_to_btree(pairs))
            .map(|bt| btree_to_hashmap(&bt));
        world.set_own_aurora_physics(active);
        world.own_aurora_physics().map(encode_whisper_hex)
    }

    pub fn loaded(
        &mut self,
        world: &mut World,
        profiles: &BTreeMap<String, Vec<(i32, f32)>>,
        item: Uuid,
        asset: Uuid,
        result: &Result<Vec<u8>, String>,
    ) -> bool {
        if self.loading != Some((item, asset)) {
            return false;
        }
        self.loading = None;
        let Some(info) = world
            .inventory
            .items
            .get(&item)
            .filter(|i| i.asset_id == asset && Some(item) == worn_physics(world))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("physics-changed").into();
            return true;
        };
        match result
            .as_ref()
            .map_err(|e| e.clone())
            .and_then(|bytes| Wearable::parse(bytes).map_err(|_| aurora_i18n::tr!("physics-error").into()))
        {
            Ok(mut original) if original.kind == KIND => {
                for param in &PARAMS {
                    original.params.entry(param.id).or_insert(param.default);
                }
                let saved_local = profiles.get(&item.to_string()).and_then(|pairs| pairs_to_btree(pairs));
                // Cleanly migrate any prototype `20000..=20032` wearable keys into local state
                // and strip them from `original.params` so grid saves stay 100% standard 33-param LLWearable.
                let proto_aurora = PARAMS
                    .iter()
                    .any(|p| original.params.contains_key(&(p.id + LEGACY_PROTO_OFFSET)))
                    .then(|| {
                        let mut map: BTreeMap<i32, f32> = PARAMS
                            .iter()
                            .map(|p| {
                                let v = original
                                    .params
                                    .get(&(p.id + LEGACY_PROTO_OFFSET))
                                    .or_else(|| original.params.get(&p.id))
                                    .copied()
                                    .unwrap_or(p.default)
                                    .clamp(p.min, p.max);
                                (p.id, v)
                            })
                            .collect();
                        for sp in &AURORA_SOFT_PARAMS {
                            map.insert(sp.id, sp.default);
                        }
                        map
                    });
                for p in &PARAMS {
                    original.params.remove(&(p.id + LEGACY_PROTO_OFFSET));
                }
                let loaded_aurora = saved_local.or(proto_aurora);
                if loaded_aurora.is_some() {
                    self.profile = Profile::Aurora;
                }
                self.aurora_original = loaded_aurora.clone();
                self.aurora_edited = loaded_aurora;
                self.draft = Some(Draft {
                    item: info,
                    edited: original.clone(),
                    original,
                    pending: None,
                });
                self.changed(world);
            }
            Ok(_) => self.message = aurora_i18n::tr!("physics-error").into(),
            Err(reason) => self.message = reason,
        }
        true
    }

    /// Show the active profile (`Aurora` or `Legacy`) live on our avatar.
    pub fn changed(&mut self, world: &mut World) {
        if let Some(draft) = &self.draft {
            let values = world
                .avatar_lib
                .shape_params
                .edit_values(world.server_visual_params(), &physics_weights(&draft.edited));
            world.preview_shape(Some(values));
            let aurora_preview: HashMap<i32, f32> = self.profile_weights(Profile::Aurora).into_iter().collect();
            world.set_own_aurora_physics(Some(aurora_preview));
            world.set_physics_editor_mode(Some(match self.profile {
                Profile::Aurora => PhysicsMode::Enhanced,
                Profile::Legacy => PhysicsMode::Legacy,
            }));
        }
    }

    pub fn revert(&mut self, world: &mut World) {
        if let Some(draft) = &mut self.draft {
            draft.edited = draft.original.clone();
        }
        self.aurora_edited = self.aurora_original.clone();
        self.changed(world);
    }

    pub fn close(&mut self, world: &mut World, profiles: &BTreeMap<String, Vec<(i32, f32)>>) {
        self.open = false;
        self.loading = None;
        self.draft = None;
        self.aurora_original = None;
        self.aurora_edited = None;
        self.close_confirmation = false;
        self.copy_name = None;
        self.close_after_save = false;
        self.demo_drag = None;
        world.preview_shape(None);
        world.set_physics_editor_mode(None);
        let active = worn_physics(world)
            .and_then(|id| profiles.get(&id.to_string()))
            .and_then(|pairs| pairs_to_btree(pairs))
            .map(|bt| btree_to_hashmap(&bt));
        world.set_own_aurora_physics(active);
    }

    fn persist_aurora_for(&self, item_id: Uuid, profiles: &mut BTreeMap<String, Vec<(i32, f32)>>) {
        let key = item_id.to_string();
        match &self.aurora_edited {
            Some(aur) => {
                profiles.insert(key, btree_to_pairs(aur));
            }
            None => {
                profiles.remove(&key);
            }
        }
    }

    /// Save when ONLY `Aurora (Enhanced)` changed (`!draft.dirty() && aurora_dirty()`):
    /// persists locally into `profiles` immediately without a server asset upload.
    pub fn save_local_only(&mut self, world: &mut World, profiles: &mut BTreeMap<String, Vec<(i32, f32)>>) -> bool {
        let Some(draft) = &self.draft else {
            return false;
        };
        if draft.pending.is_some() || draft.dirty() || !self.aurora_dirty() {
            return false;
        }
        let item_id = draft.item.id;
        if Some(item_id) != worn_physics(world) {
            self.message = aurora_i18n::tr!("physics-save-denied").into();
            return false;
        }
        self.persist_aurora_for(item_id, profiles);
        self.aurora_original = self.aurora_edited.clone();
        self.message = aurora_i18n::tr!("physics-saved").into();
        self.copy_name = None;
        if self.close_after_save {
            self.close(world, profiles);
        } else {
            self.changed(world);
        }
        true
    }

    pub fn save(&mut self, world: &World, copy_name: Option<String>) -> Option<NetCommand> {
        let draft = self.draft.as_mut()?;
        if draft.pending.is_some() {
            return None;
        }
        let valid = if copy_name.is_some() {
            draft.can_copy(world) && (draft.can_modify(world) || !draft.dirty())
        } else {
            draft.can_modify(world)
        };
        let current = world.inventory.items.get(&draft.item.id)?;
        if !valid || current.asset_id != draft.item.asset_id || Some(current.id) != worn_physics(world) {
            self.message = aurora_i18n::tr!("physics-save-denied").into();
            return None;
        }
        let name = copy_name.as_deref().unwrap_or(&current.name);
        let Ok(data) = draft.edited.encode(name) else {
            self.message = aurora_i18n::tr!("physics-error").into();
            return None;
        };
        let request = Uuid::new_v4();
        draft.pending = Some(request);
        self.message.clear();
        Some(NetCommand::SaveWearable {
            request,
            item: Box::new(current.clone()),
            data,
            copy_name,
        })
    }

    /// The save of `request` is done: the saved (or copied) item, to wear
    /// again so the server bakes the new layer into the appearance.
    pub fn saved(
        &mut self,
        world: &mut World,
        profiles: &mut BTreeMap<String, Vec<(i32, f32)>>,
        request: Uuid,
        result: Result<InvItem, String>,
    ) -> Option<Uuid> {
        let valid_pending = self.draft.as_ref().is_some_and(|d| d.pending == Some(request));
        if !valid_pending {
            return None;
        }
        if let Some(draft) = &mut self.draft {
            draft.pending = None;
        }
        match result {
            Ok(item) => {
                let copied = self.draft.as_ref().is_some_and(|d| item.id != d.item.id);
                let id = item.id;
                self.persist_aurora_for(id, profiles);
                self.aurora_original = self.aurora_edited.clone();
                if let Some(draft) = &mut self.draft {
                    draft.item = item.clone();
                    draft.original = draft.edited.clone();
                }
                world.inventory.add_items(vec![item]);
                self.message = aurora_i18n::tr!("physics-saved").into();
                self.copy_name = None;
                if copied || self.close_after_save {
                    self.close(world, profiles);
                    if let Some(bt) = profiles.get(&id.to_string()).and_then(|p| pairs_to_btree(p)) {
                        world.set_own_aurora_physics(Some(btree_to_hashmap(&bt)));
                    }
                } else {
                    self.changed(world);
                }
                Some(id)
            }
            Err(reason) => {
                self.message = reason;
                self.close_after_save = false;
                None
            }
        }
    }

    /// The editor follows the outfit: it closes when its layer is no longer
    /// the worn one, and a new layer opens once it is worn. Returns the
    /// item to open.
    pub fn update(&mut self, world: &mut World, profiles: &BTreeMap<String, Vec<(i32, f32)>>) -> Option<Uuid> {
        if self.open
            && let Some(draft) = &self.draft
            && draft.pending.is_none()
            && (Some(draft.item.id) != worn_physics(world)
                || world
                    .inventory
                    .items
                    .get(&draft.item.id)
                    .is_none_or(|i| i.asset_id != draft.item.asset_id))
        {
            self.close(world, profiles);
            self.message = aurora_i18n::tr!("physics-changed").into();
            self.open = true;
        }
        let item = self.edit_when_worn?;
        (worn_physics(world) == Some(item)).then(|| {
            self.edit_when_worn = None;
            item
        })
    }

    /// "New physics": where to create it and its name (createWearable with
    /// `wear`: the Clothing folder, LLWearableType's default name).
    pub fn begin_create(&mut self, world: &World) -> Option<(Uuid, String)> {
        if self.creating.is_some() {
            return None;
        }
        let parent = crate::world::appearance::system_folder(&world.inventory, FT_CLOTHING).unwrap_or(world.inventory.root);
        let name = aurora_i18n::tr!("physics-new-name").to_owned();
        self.creating = Some(Creating {
            parent,
            name: name.clone(),
        });
        self.message = aurora_i18n::tr!("physics-creating").into();
        Some((parent, name))
    }

    /// An item the server created: true when it is the new layer, which is
    /// then edited once worn.
    pub fn created(&mut self, item: &InvItem) -> bool {
        let ours = self
            .creating
            .as_ref()
            .is_some_and(|c| is_physics(item) && item.parent == c.parent && item.name == c.name);
        if ours {
            self.creating = None;
            self.message.clear();
            self.edit_once_worn(item.id);
        }
        ours
    }

    /// Open the editor on `item` once the outfit wears it.
    pub fn edit_once_worn(&mut self, item: Uuid) {
        self.edit_when_worn = Some(item);
    }

    /// The creation failed: "New physics" can be chosen again. True when
    /// one was waiting.
    pub fn creation_failed(&mut self) -> bool {
        let waiting = self.creating.take().is_some();
        if waiting {
            self.message.clear();
        }
        waiting
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::scene::{avatar::AvatarLibrary, body_physics};
    use crate::world::appearance::{Action, demo_mutate, plan};
    use std::{collections::HashMap, sync::Arc};

    fn wear(world: &mut World, item: Uuid) {
        let (change, _) = plan(
            &world.inventory,
            Action::WearItem {
                item,
                replace: true,
                point: 0,
            },
            &HashMap::new(),
        )
        .expect("wear plan");
        demo_mutate(&mut world.inventory, world.agent_id, &change).expect("worn");
    }

    /// A demo outfit wearing a new physics layer, its editor loaded.
    pub(crate) fn fixture() -> (World, State, Uuid) {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(42);
        world.inventory.root = Uuid::from_u128(43);
        crate::world::appearance::seed_demo(&mut world.inventory, world.agent_id);
        let profiles = BTreeMap::new();
        let mut state = State::default();
        let (parent, name) = state.begin_create(&world).expect("create");
        let item = InvItem {
            id: Uuid::from_u128(900),
            parent,
            name,
            asset_type: 5,
            inv_type: 18,
            flags: 15,
            owner: world.agent_id,
            creator: world.agent_id,
            base_mask: 0x7fff_ffff,
            owner_mask: 0x7fff_ffff,
            ..Default::default()
        };
        assert!(state.created(&item));
        world.inventory.add_items(vec![item.clone()]);
        assert_eq!(state.update(&mut world, &profiles), None, "not worn yet");
        wear(&mut world, item.id);
        assert_eq!(state.update(&mut world, &profiles), Some(item.id), "worn: edit it");
        assert!(state.open_item(&mut world, item.id).is_some());
        let data = crate::world::inventory::wearable::create(KIND, &item.name, world.agent_id);
        assert!(state.loaded(&mut world, &profiles, item.id, item.asset_id, &data));
        (world, state, item.id)
    }

    fn body_physics_of(world: &World, male: bool) -> Option<body_physics::Params> {
        let lib = &world.avatar_lib;
        let rig = body_physics::PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let weights = lib
            .shape_params
            .effective_weights(world.visual_params(&world.agent_id).unwrap_or(&[]));
        body_physics::Params::from_weights(&rig, &weights, male)
    }

    #[test]
    fn the_catalogue_is_avatar_lads_physics_parameters() {
        let lad = include_bytes!("../assets/character/avatar_lad.xml");
        let root = aurora_llsd::xml::parse(lad).expect("avatar_lad.xml");
        let mut found = Vec::new();
        let mut stack = vec![&root];
        while let Some(e) = stack.pop() {
            if e.name == "param" && e.attr("wearable") == Some("physics") && e.attr("group") == Some("0") {
                let f = |name| e.attr(name).and_then(|v| v.trim().parse::<f32>().ok()).expect("number");
                let id = e.attr("id").and_then(|v| v.trim().parse::<i32>().ok()).expect("id");
                found.push((
                    id,
                    e.attr("edit_group").expect("edit group").to_owned(),
                    e.attr("sex") == Some("female"),
                ));
                assert_eq!(
                    param_by_id(id),
                    Some(&param(
                        id,
                        f("value_min"),
                        f("value_max"),
                        f("value_default"),
                        e.attr("sex") == Some("female")
                    )),
                    "{id}"
                );
            }
            stack.extend(e.elements());
        }
        assert_eq!(found.len(), PARAMS.len());
        let edit_groups = [
            "physics_breasts_updown",
            "physics_breasts_inout",
            "physics_breasts_leftright",
            "physics_belly_updown",
            "physics_butt_updown",
            "physics_butt_leftright",
            "physics_advanced",
        ];
        for (group, name) in GROUPS.iter().zip(edit_groups) {
            let mut ids: Vec<i32> = found.iter().filter(|f| f.1 == name).map(|f| f.0).collect();
            ids.sort_unstable();
            assert_eq!(group.params, ids, "{name}: every parameter, in display order");
        }
        assert!(GROUPS[..3].iter().all(|g| g.female) && GROUPS[3..].iter().all(|g| !g.female));
    }

    #[test]
    fn a_male_avatar_sees_no_breast_tab_nor_breast_parameter() {
        assert_eq!(visible_groups(false), (0..7).collect::<Vec<_>>());
        assert_eq!(visible_groups(true), vec![3, 4, 5, 6]);
        assert_eq!(visible_params(6, false).len(), 9);
        let advanced: Vec<i32> = visible_params(6, true).iter().map(|p| p.id).collect();
        assert_eq!(advanced, vec![10011, 10012, 10013, 10018, 10019, 10020]);
        assert!(visible_params(7, false).is_empty());
        let labels: Vec<_> = visible_params(4, false).iter().map(|p| p.label()).collect();
        assert_eq!(
            labels,
            vec![
                aurora_i18n::tr!("physics-max-effect"),
                aurora_i18n::tr!("physics-spring"),
                aurora_i18n::tr!("physics-gain"),
                aurora_i18n::tr!("physics-damping"),
            ]
        );
    }

    #[test]
    fn a_new_physics_wearable_serializes_its_defaults_and_round_trips_edits() {
        let owner = Uuid::from_u128(5);
        let bytes = crate::world::inventory::wearable::create(KIND, "New Physics", owner).expect("asset");
        let text = String::from_utf8(bytes.clone()).expect("UTF-8");
        assert!(text.starts_with("LLWearable version 22\nNew Physics\n"));
        assert!(text.contains("\ntype 15\nparameters 33\n"));
        assert!(text.ends_with("textures 0\n"), "a physics layer has no texture");
        assert!(text.contains(&format!("creator_id {owner}")));
        let mut wearable = Wearable::parse(&bytes).expect("parse");
        assert_eq!(wearable.kind, KIND);
        for p in &PARAMS {
            assert_eq!(wearable.params.get(&p.id), Some(&p.default), "{}", p.id);
        }
        wearable.params.insert(10003, 2.25);
        let copy = Wearable::parse(&wearable.encode("Bouncy").expect("encode")).expect("round trip");
        assert_eq!(copy.params[&10003], 2.25);
        assert_eq!(copy.params.len(), 33);
        assert_eq!(copy.kind, KIND);
    }

    #[test]
    fn dual_profiles_save_legacy_to_wearable_aurora_locally_and_whisper_hex_round_trips() {
        let (mut world, mut state, item) = fixture();
        let mut profiles = BTreeMap::new();
        let breast = param_by_id(10003).expect("breast bounce max effect");
        let butt = param_by_id(10021).expect("butt bounce max effect");

        // 1. Edit ONLY Aurora (Enhanced) first, and verify local-only save works without uploading!
        state.profile = Profile::Aurora;
        state.set_in(Profile::Aurora, breast, 2.4);
        state.set_in(Profile::Aurora, butt, 2.8);
        state.changed(&mut world);
        assert!(state.aurora_dirty() && !state.draft.as_ref().unwrap().dirty());
        assert_eq!(state.value_in(Profile::Aurora, breast), 2.4);
        assert_eq!(state.value_in(Profile::Legacy, breast), 0.0);
        assert!(state.save_local_only(&mut world, &mut profiles));
        assert!(!state.dirty());
        assert!(profiles.contains_key(&item.to_string()));

        // 2. Now switch to Legacy fallback and edit Legacy sliders independently; save uploads ONLY 33 standard params!
        state.profile = Profile::Legacy;
        state.set_in(Profile::Legacy, breast, 0.6);
        state.set_in(Profile::Legacy, butt, 0.5);
        state.changed(&mut world);
        assert_eq!(world.physics_editor_mode(), Some(PhysicsMode::Legacy));
        assert_eq!(state.value_in(Profile::Legacy, breast), 0.6);
        assert_eq!(
            state.value_in(Profile::Aurora, breast),
            2.4,
            "editing Legacy fallback preserves Aurora Enhanced sliders"
        );

        let Some(NetCommand::SaveWearable {
            request,
            item: saved,
            data,
            ..
        }) = state.save(&world, None)
        else {
            panic!("save command");
        };
        let parsed = Wearable::parse(&data).expect("valid LLWearable");
        assert_eq!(
            parsed.params.len(),
            33,
            "server wearable contains strictly standard 33 Legacy params"
        );
        assert!((parsed.params[&10003] - 0.6).abs() < 1e-6);
        assert!((parsed.params[&10021] - 0.5).abs() < 1e-6);

        let mut done = (*saved).clone();
        done.asset_id = Uuid::from_u128(88);
        assert_eq!(state.saved(&mut world, &mut profiles, request, Ok(done)), Some(item));
        state.close(&mut world, &profiles);
        let hex = state.sync_worn(&mut world, &profiles).expect("66-hex whisper sync payload");
        assert_eq!(hex.len(), PHYSICS_HEX_LEN);

        // 3. Another Aurora viewer receiving `hex` decodes the exact Enhanced weights (`~2.4` and `~2.8`, not `0.6` / `0.5`)!
        let decoded = decode_whisper_hex(&hex).expect("decode whisper hex");
        assert!((decoded[&10003] - 2.4).abs() < 0.02);
        assert!((decoded[&10021] - 2.8).abs() < 0.02);
        assert_eq!(decoded[&30001], 1.0, "66-hex defaults soft deform params to 1.0");
    }

    #[test]
    fn aurora_soft_deformation_sliders_persist_locally_round_trip_whisper_and_xml_without_touching_legacy() {
        let (mut world, mut state, item) = fixture();
        let mut profiles = BTreeMap::new();

        // Aurora shows group 7 (Soft contact deformation); Legacy hides it; male hides Breasts cushion (30001).
        assert_eq!(visible_groups_for(Profile::Aurora, false), (0..8).collect::<Vec<_>>());
        assert_eq!(visible_groups_for(Profile::Legacy, false), (0..7).collect::<Vec<_>>());
        assert_eq!(visible_groups_for(Profile::Aurora, true), vec![3, 4, 5, 6, 7]);
        assert!(visible_params_for(Profile::Legacy, SOFT_DEFORM_GROUP, false).is_empty());
        let fem_soft: Vec<i32> = visible_params_for(Profile::Aurora, SOFT_DEFORM_GROUP, false)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(fem_soft, vec![30001, 30002, 30003, 30004]);
        let male_soft: Vec<i32> = visible_params_for(Profile::Aurora, SOFT_DEFORM_GROUP, true)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(male_soft, vec![30002, 30003, 30004]);

        // Editing ONLY soft-deformation sliders marks Aurora dirty and allows local-only save.
        let breasts_soft = aurora_soft_param_by_id(30001).expect("breasts cushion");
        let butt_soft = aurora_soft_param_by_id(30003).expect("butt cushion");
        let bulge_soft = aurora_soft_param_by_id(30004).expect("rim bulge");
        state.profile = Profile::Aurora;
        state.set_in(Profile::Aurora, breasts_soft, 1.6);
        state.set_in(Profile::Aurora, butt_soft, 1.9);
        state.set_in(Profile::Aurora, bulge_soft, 0.4);
        state.changed(&mut world);
        assert!(state.aurora_dirty() && !state.draft.as_ref().expect("draft").dirty());

        // XML export on Aurora includes `30001..=30004`, while Legacy export stays strictly 33 params.
        let xml_aur = crate::shape_editor::xml_export::document(
            "AuroraPhys",
            KIND,
            &state.profile_weights(Profile::Aurora),
            &world.avatar_lib.shape_params,
        );
        assert!(xml_aur.contains("id=\"30003\""));
        let xml_leg = crate::shape_editor::xml_export::document(
            "LegacyPhys",
            KIND,
            &state.profile_weights(Profile::Legacy),
            &world.avatar_lib.shape_params,
        );
        assert!(!xml_leg.contains("id=\"30003\""));

        assert!(state.save_local_only(&mut world, &mut profiles));
        // Saving the local map is only half the round trip. Startup validates
        // every stored parameter before applying the profile to a worn layer.
        let settings = crate::settings::Settings {
            aurora_physics_profiles: profiles,
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        profiles = serde_json::from_str::<crate::settings::Settings>(&json)
            .unwrap()
            .sanitized()
            .aurora_physics_profiles;
        let saved = &profiles[&item.to_string()];
        for p in AURORA_SOFT_PARAMS {
            assert!(saved.contains(&(p.id, state.value_in(Profile::Aurora, &p))));
        }
        state.set_in(Profile::Aurora, butt_soft, 0.2);
        let parsed_xml = crate::shape_editor::xml_import::parse(xml_aur.as_bytes()).expect("parse Aurora XML");
        let applied = apply_xml_in(
            &parsed_xml,
            state.draft.as_mut().expect("draft"),
            &state.aurora_original,
            &mut state.aurora_edited,
            Profile::Aurora,
            &world.avatar_lib.shape_params,
        );
        assert_eq!(applied, 37);
        assert!((state.value_in(Profile::Aurora, butt_soft) - 1.9).abs() < 0.01);
        assert!(state.save_local_only(&mut world, &mut profiles) || !state.aurora_dirty());
        state.close(&mut world, &profiles);

        // Customized soft-deform weights emit a 74-hex whisper payload accepted by BridgeQuery.
        let hex74 = state.sync_worn(&mut world, &profiles).expect("74-hex whisper payload");
        assert_eq!(hex74.len(), PHYSICS_SOFT_HEX_LEN);
        assert!(aurora_net::bridge::query::Query::PhysicsSync(aurora_net::bridge::query::PhysicsSync::Set(hex74.clone())).valid());
        let decoded = decode_whisper_hex(&hex74).expect("decode 74-hex");
        assert!((decoded[&30001] - 1.6).abs() < 0.02);
        assert!((decoded[&30002] - 1.0).abs() < 1e-5);
        assert!((decoded[&30003] - 1.9).abs() < 0.02);
        assert!((decoded[&30004] - 0.4).abs() < 0.02);
    }

    #[test]
    fn sliders_drive_the_local_body_physics_until_the_editor_closes() {
        let (mut world, mut state, _) = fixture();
        let profiles = BTreeMap::new();
        assert_eq!(body_physics_of(&world, false), None);
        let draft = state.draft.as_mut().expect("draft");
        assert!(!draft.dirty());
        let breast = param_by_id(10003).expect("breast bounce max effect");
        set(draft, breast, 2.0);
        state.changed(&mut world);
        assert!(state.draft.as_ref().expect("draft").dirty());
        let preview = body_physics_of(&world, false).expect("the breasts bounce");
        assert_eq!(body_physics_of(&world, true), None, "breasts only: nothing on a male body");
        set(state.draft.as_mut().expect("draft"), param_by_id(10014).expect("belly"), 1.0);
        state.changed(&mut world);
        assert!(body_physics_of(&world, true).is_some());
        assert_ne!(body_physics_of(&world, false), Some(preview));
        state.revert(&mut world);
        assert_eq!(body_physics_of(&world, false), None, "revert: back to the saved layer");
        set(state.draft.as_mut().expect("draft"), breast, 2.0);
        state.changed(&mut world);
        state.close(&mut world, &profiles);
        assert_eq!(world.visual_params(&world.agent_id).unwrap_or(&[]), world.server_visual_params());
        assert_eq!(body_physics_of(&world, false), None, "closed: the appearance again");
    }

    #[test]
    fn values_are_clamped_and_stray_parameters_are_not_previewed() {
        let (mut world, mut state, _) = fixture();
        let draft = state.draft.as_mut().expect("draft");
        let spring = param_by_id(10004).expect("spring");
        set(draft, spring, 500.0);
        assert_eq!(value(draft, spring), 100.0);
        set(draft, spring, f32::NAN);
        assert_eq!(value(draft, spring), 100.0);
        set(draft, spring, -1.0);
        assert_eq!(value(draft, spring), 0.0);
        draft.edited.params.insert(33, 3.0);
        let before = world.server_visual_params().to_vec();
        state.changed(&mut world);
        let height = world
            .avatar_lib
            .shape_params
            .weights(world.visual_params(&world.agent_id).expect("preview"))[&33];
        assert_eq!(height, world.avatar_lib.shape_params.weights(&before)[&33]);
    }

    #[test]
    fn save_uploads_the_edited_layer_and_save_as_needs_copy() {
        let (mut world, mut state, item) = fixture();
        let mut profiles = BTreeMap::new();
        set(state.draft.as_mut().expect("draft"), param_by_id(10021).expect("butt"), 1.5);
        let Some(NetCommand::SaveWearable {
            request,
            item: saved,
            data,
            copy_name,
        }) = state.save(&world, None)
        else {
            panic!("save command");
        };
        assert!(saved.id == item && copy_name.is_none());
        assert!(is_physics(&saved));
        let asset = Wearable::parse(&data).expect("asset");
        assert_eq!((asset.kind, asset.params[&10021]), (KIND, 1.5));
        assert!(state.save(&world, None).is_none(), "one save at a time");
        let mut done = (*saved).clone();
        done.asset_id = Uuid::from_u128(77);
        assert_eq!(state.saved(&mut world, &mut profiles, request, Ok(done)), Some(item));
        assert!(!state.dirty());
        assert_eq!(state.message, aurora_i18n::tr!("physics-saved"));
        world.inventory.items.get_mut(&item).expect("item").owner_mask = 0x4000;
        state.draft.as_mut().expect("draft").item.asset_id = Uuid::from_u128(77);
        assert!(state.save(&world, Some("Copy".into())).is_none());
        assert_eq!(state.message, aurora_i18n::tr!("physics-save-denied"));
    }

    #[test]
    fn the_editor_closes_when_its_layer_is_taken_off_and_ignores_other_creations() {
        let (mut world, mut state, item) = fixture();
        let profiles = BTreeMap::new();
        let (change, _) = plan(&world.inventory, Action::Remove(item), &HashMap::new()).expect("take off");
        demo_mutate(&mut world.inventory, world.agent_id, &change).expect("removed");
        assert_eq!(state.update(&mut world, &profiles), None);
        assert!(state.draft.is_none() && state.open);
        assert_eq!(state.message, aurora_i18n::tr!("physics-changed"));
        let (parent, name) = state.begin_create(&world).expect("create");
        assert!(state.begin_create(&world).is_none(), "one at a time");
        let mut other = InvItem {
            id: Uuid::from_u128(901),
            parent,
            name: name.clone(),
            asset_type: 5,
            flags: 4,
            ..Default::default()
        };
        assert!(!state.created(&other));
        other.flags = 15;
        other.name = "Elsewhere".into();
        assert!(!state.created(&other));
        state.creation_failed();
        assert!(state.begin_create(&world).is_some());
    }
}

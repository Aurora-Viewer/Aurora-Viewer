// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llmaterialeditor.cpp,
//   newview/llmaterialeditor.h, newview/llpreviewnotecard.cpp,
//   newview/llpreviewnotecard.h, newview/llsettingsvo.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLPreviewNotecard, LLSettingsVOBase and LLMaterialEditor asset decoding.
//! Firestorm indra/newview, originally LGPL 2.1. Presentation stays in French.

/// A notecard or script of the inventory may be changed: copy and modify,
/// or a god from GOD_MAINTENANCE (LLPreviewNotecard::canModify through
/// LLAgent::allowOperation; `actions::with_god`). A god under it reads only.
pub fn can_edit(inv: &super::Inventory, item: uuid::Uuid, god_level: u8) -> bool {
    !super::actions::library(inv, item)
        && inv.items.get(&item).is_some_and(|it| {
            matches!(it.asset_type, 7 | 10)
                && super::actions::held_for(inv, it, god_level) & (super::actions::COPY | super::actions::MODIFY)
                    == super::actions::COPY | super::actions::MODIFY
        })
}

/// The explorer's preview pane may read a notecard's text: the rule of
/// LLPreviewNotecard::loadAsset (indra/newview/llpreviewnotecard.cpp), copy
/// for the agent or any god, the same as its window's (`app::inventory`
/// InvAction::Preview), and RLVa's @viewnote; a link reads its original.
pub fn can_read(inv: &super::Inventory, item: uuid::Uuid, god_level: u8) -> bool {
    inv.can_preview(7)
        && super::actions::original(inv, item)
            .and_then(|id| inv.items.get(&id))
            .is_some_and(|it| it.asset_type == 7 && (god_level > 0 || super::actions::held(inv, it) & super::actions::COPY != 0))
}

pub fn text(kind: i32, data: &[u8]) -> Result<(String, bool), String> {
    if kind == 7 {
        return aurora_net::inventory::notecard::Notecard::decode(data).map(|card| (card.text, true));
    }
    if kind == 56 {
        use crate::world::eep::Settings;
        let settings = Settings::from_asset(data).ok_or(aurora_i18n::tr!("world-inventory-preview-the-settings-are-unreadable"))?;
        return Ok((
            match settings {
                Settings::Sky(s) => aurora_i18n::tr!(
                    "world-inventory-preview-sky-haze-density-cloud-coverage-cloud-scale-star-brightness",
                    value0 = aurora_i18n::number_text(&format!("{:.3}", s.haze_density)),
                    value1 = aurora_i18n::number_text(&format!("{:.3}", s.cloud_shadow)),
                    value2 = aurora_i18n::number_text(&format!("{:.3}", s.cloud_scale)),
                    value3 = aurora_i18n::number_text(&format!("{:.3}", s.star_brightness)),
                    value4 = aurora_i18n::number_text(&format!("{:.3}", s.moon_brightness))
                ),
                Settings::Water(w) => aurora_i18n::tr!(
                    "world-inventory-preview-water-haze-density-refraction-wave-scale-normal-texture",
                    value0 = aurora_i18n::number_text(&format!("{:.3}", w.fog_density)),
                    value1 = aurora_i18n::number_text(&format!("{:.3}", w.fresnel_scale)),
                    value2 = format!("{:?}", w.normal_scale.to_array()),
                    value3 = format!("{}", w.normal_map)
                ),
                Settings::Day(_) => aurora_i18n::tr!("world-inventory-preview-day-cycle-this-cycle-animates-sky-and-water-settings").into(),
            },
            false,
        ));
    }
    if kind == 57 {
        let material = aurora_assets::material::parse_material_asset(data)
            .map_err(|_| aurora_i18n::tr!("world-inventory-preview-the-material-is-unreadable"))?;
        return Ok((
            aurora_i18n::tr!(
                "world-inventory-preview-pbr-material-color-metallic-roughness-double-sided-base-color",
                value0 = format!("{:?}", material.base_color_factor),
                value1 = aurora_i18n::number_text(&format!("{:.3}", material.metallic_factor)),
                value2 = aurora_i18n::number_text(&format!("{:.3}", material.roughness_factor)),
                value3 = (if material.double_sided {
                    aurora_i18n::tr!("common-yes")
                } else {
                    aurora_i18n::tr!("common-no")
                })
                .to_string(),
                value4 = material
                    .base_color_texture
                    .map_or_else(|| aurora_i18n::tr!("common-none-2").into(), |id| id.to_string())
                    .to_string(),
                value5 = material
                    .normal_texture
                    .map_or_else(|| aurora_i18n::tr!("common-none-2").into(), |id| id.to_string())
                    .to_string(),
                value6 = material
                    .metallic_roughness_texture
                    .map_or_else(|| aurora_i18n::tr!("common-none-2").into(), |id| id.to_string())
                    .to_string(),
                value7 = material
                    .emissive_texture
                    .map_or_else(|| aurora_i18n::tr!("common-none-2").into(), |id| id.to_string())
                    .to_string()
            ),
            false,
        ));
    }
    let text = std::str::from_utf8(data).map_err(|_| aurora_i18n::tr!("world-inventory-preview-this-asset-is-not-a-text-document"))?;
    Ok((text.into(), matches!(kind, 7 | 10)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_permissions_require_copy_and_modify_and_exclude_library() {
        let mut inv = super::super::Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, uuid::Uuid::from_u128(2));
        let id = uuid::Uuid::from_u128(8103);
        assert!(can_edit(&inv, id, 0));
        for mask in [super::super::actions::COPY, super::super::actions::MODIFY, 0] {
            inv.items.get_mut(&id).expect("note").owner_mask = mask;
            assert!(!can_edit(&inv, id, 0));
            // a god under GOD_MAINTENANCE reads it only; from it, edits it
            // (LLAgent::allowOperation), as for scripts and object notecards
            assert!(!can_edit(&inv, id, 225));
            assert!(can_edit(&inv, id, super::super::actions::GOD_MAINTENANCE));
        }
        let item = inv.items.get_mut(&id).expect("note");
        item.owner_mask = super::super::actions::COPY | super::super::actions::MODIFY;
        item.parent = inv.lib_root;
        assert!(!can_edit(&inv, id, 0));
        assert!(!can_edit(&inv, id, 255), "the Library stays read only");
    }
    #[test]
    fn the_preview_pane_reads_a_notecard_held_with_copy_or_by_a_god() {
        use super::super::actions::{COPY, MODIFY, TRANSFER};
        let mut inv = super::super::Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, uuid::Uuid::from_u128(2));
        let id = uuid::Uuid::from_u128(8103);
        // a known agent: with none, everything reads as the agent's
        let me = uuid::Uuid::from_u128(76);
        inv.owner = me;
        let other = uuid::Uuid::from_u128(77);
        let set = |inv: &mut super::super::Inventory, owner, group_owned, owner_mask, everyone_mask, library| {
            let it = inv.items.get_mut(&id).expect("note");
            (it.owner, it.group_owned, it.owner_mask, it.everyone_mask) = (owner, group_owned, owner_mask, everyone_mask);
            if library {
                it.parent = inv.lib_root;
            }
        };
        let full = COPY | MODIFY | TRANSFER;
        // (owner, group-owned, owner mask, everyone mask, Library, readable)
        for (owner, group, mask, everyone, library, readable, what) in [
            (me, false, full, 0, false, true, "the agent's, full"),
            (me, false, MODIFY | TRANSFER, 0, false, false, "no copy"),
            (me, false, COPY | MODIFY, 0, false, true, "no transfer"),
            (me, false, COPY | TRANSFER, 0, false, true, "no modify"),
            (other, true, full, 0, false, false, "group-owned, nothing for everyone"),
            (other, true, full, COPY, false, true, "group-owned, copy for everyone"),
            (other, false, full, 0, false, false, "someone else's"),
            (other, false, full, COPY, true, true, "a Library notecard"),
        ] {
            set(&mut inv, owner, group, mask, everyone, library);
            assert_eq!(can_read(&inv, id, 0), readable, "{what}");
            assert!(can_read(&inv, id, 200), "a god reads {what}");
        }
        set(&mut inv, me, false, full, 0, false);
        inv.rlva_preview_mask = 2;
        assert!(!can_read(&inv, id, 255), "@viewnote hides it from everyone");
        inv.rlva_preview_mask = 0;
        inv.items.get_mut(&id).expect("note").asset_type = 0;
        assert!(!can_read(&inv, id, 0), "a texture has no text");
    }
    #[test]
    fn notecard_lengths_are_utf8_bytes_and_invalid_sizes_never_panic() {
        let note = "Linden text version 2\n{\nLLEmbeddedItems version 1\n{\ncount 0\n}\nText length 2\né}\n";
        assert_eq!(text(7, note.as_bytes()).expect("note"), ("é".into(), true));
        assert!(text(7, note.replace("length 2", "length 1").as_bytes()).is_err());
        assert!(text(7, note.replace("length 2", &format!("length {}", usize::MAX)).as_bytes()).is_err());
        assert!(text(7, note.replace("count 0", "count 1").as_bytes()).is_err());
    }
    #[test]
    fn settings_preview_decodes_the_same_notation_header_as_the_environment() {
        let data = b"<?llsd/notation?>\n{'type':'sky'}";
        let (description, editable) = text(56, data).expect("sky");
        assert!(description.starts_with(&format!("{}\n", aurora_i18n::tr!("ui-environment-sky"))));
        assert!(!editable);
    }
}

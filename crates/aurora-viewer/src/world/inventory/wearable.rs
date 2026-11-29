// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/character/avatar_lad.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/llviewerwearable.cpp, newview/llviewerwearable.h,
//   llappearance/llwearable.cpp, llappearance/llwearable.h,
//   llappearance/llwearabletype.cpp, llappearance/llwearabletype.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLWearable::exportStream, LLViewerWearable::{setParamsToDefaults,
//! setTexturesToDefaults} (Firestorm indra/llappearance and newview, LGPL 2.1).

use std::collections::BTreeMap;
use uuid::Uuid;

const TYPES: [&str; 17] = [
    "shape",
    "skin",
    "hair",
    "eyes",
    "shirt",
    "pants",
    "shoes",
    "socks",
    "jacket",
    "gloves",
    "undershirt",
    "underpants",
    "skirt",
    "alpha",
    "tattoo",
    "physics",
    "universal",
];

/// The wearable type named `name` in avatar_lad.xml (LLWearableType).
pub fn kind_of(name: &str) -> Option<u8> {
    TYPES.iter().position(|kind| *kind == name).and_then(|i| u8::try_from(i).ok())
}

/// The avatar_lad.xml name of wearable type `kind` (LLWearableType::getTypeName).
pub fn type_name(kind: u8) -> Option<&'static str> {
    TYPES.get(usize::from(kind)).copied()
}

pub fn default_texture(kind: u8) -> Uuid {
    match kind {
        2 => Uuid::from_u128(0x7ca39b4c_bd19_4699_aff7_f93fd03d3e7b),
        3 => Uuid::from_u128(0x6522e74d_1660_4e7f_b601_6f48c1659a77),
        1 | 14 | 16 => crate::scene::avatar::IMG_DEFAULT_AVATAR,
        _ => aurora_prim::te::BLANK_TEXTURE,
    }
}

pub fn create(kind: u8, name: &str, owner: Uuid) -> Result<Vec<u8>, String> {
    create_with_permissions(
        kind,
        name,
        owner,
        aurora_net::inventory::upload::Permissions {
            next_owner: 0x7fff_ffff,
            group: 0,
            everyone: 0,
        },
    )
}

pub fn create_with_permissions(
    kind: u8,
    name: &str,
    owner: Uuid,
    rights: aurora_net::inventory::upload::Permissions,
) -> Result<Vec<u8>, String> {
    let Some(kind_name) = TYPES.get(kind as usize) else {
        return Err(aurora_i18n::tr!("world-inventory-wearable-unknown-clothing-type").into());
    };
    let data = crate::scene::avatar::AvatarLibrary::file("avatar_lad.xml")
        .ok_or_else(|| aurora_i18n::tr!("world-inventory-wearable-avatar-definitions-are-unavailable").to_owned())?;
    let xml = aurora_llsd::xml::parse(data)
        .map_err(|_| aurora_i18n::tr!("world-inventory-wearable-avatar-definitions-are-unreadable").to_owned())?;
    let mut params = BTreeMap::<i32, f32>::new();
    let mut stack = vec![&xml];
    while let Some(el) = stack.pop() {
        if el.name == "param"
            && el.attr("wearable") == Some(kind_name)
            && matches!(el.attr("group"), None | Some("0") | Some("3"))
            && let Some(id) = el.attr("id").and_then(|s| s.parse().ok())
        {
            params
                .entry(id)
                .or_insert_with(|| el.attr("value_default").and_then(|s| s.parse().ok()).unwrap_or(0.0));
        }
        stack.extend(el.elements());
    }
    let version = xml
        .attr("wearable_definition_version")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(22);
    let mut out = format!(
        "LLWearable version {version}\n{name}\n\npermissions 0\n{{\nbase_mask 7fffffff\nowner_mask 7fffffff\ngroup_mask {:08x}\neveryone_mask {:08x}\nnext_owner_mask {:08x}\ncreator_id {owner}\nowner_id {owner}\nlast_owner_id {owner}\ngroup_id {}\n}}\nsale_info 0\n{{\nsale_type not\nsale_price 10\n}}\ntype {kind}\nparameters {}\n",
        rights.group,
        rights.everyone,
        rights.next_owner,
        Uuid::nil(),
        params.len()
    );
    for (id, value) in params {
        out.push_str(&format!("{id} {value}\n"));
    }
    let indices: &[u8] = match kind {
        0 | 15 => &[],
        1 => &[0, 5, 6],
        2 => &[4],
        3 => &[3],
        4 => &[1],
        5 => &[2],
        6 => &[7],
        7 => &[12],
        8 => &[13, 14],
        9 => &[15],
        10 => &[16],
        11 => &[17],
        12 => &[18],
        13 => &[21, 22, 23, 24, 25],
        14 => &[26, 27, 28],
        16 => &[29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39],
        _ => &[],
    };
    let texture = default_texture(kind);
    out.push_str(&format!("textures {}\n", indices.len()));
    for index in indices {
        out.push_str(&format!("{index} {texture}\n"));
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_create_submenu_type_has_a_valid_default_asset() {
        for kind in 0..17 {
            let bytes = create(kind, aurora_i18n::tr!("ui-appearance-gallery-new-clothing"), Uuid::from_u128(1)).expect("default wearable");
            let text = String::from_utf8(bytes).expect("UTF-8");
            assert!(text.starts_with("LLWearable version 22\n"));
            assert!(text.contains(&format!("\ntype {kind}\n")));
            assert!(text.contains("\nparameters "));
            assert!(text.contains("\ntextures "));
            assert!(text.len() < 64 * 1024);
        }
        assert!(create(17, "Invalide", Uuid::nil()).is_err());
    }

    #[test]
    fn creation_defaults_are_written_into_the_wearable_asset_without_restricting_its_creator() {
        let rights = aurora_net::inventory::upload::Permissions {
            next_owner: 0x8_a000,
            group: 0x8_c000,
            everyone: 0x8000,
        };
        for kind in [0, 4, 15] {
            let bytes = create_with_permissions(kind, "New wearable", Uuid::from_u128(1), rights).unwrap();
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.contains("\nowner_mask 7fffffff\n"));
            assert!(text.contains("\ngroup_mask 0008c000\neveryone_mask 00008000\nnext_owner_mask 0008a000\n"));
            aurora_assets::wearable::Wearable::parse(text.as_bytes()).unwrap();
        }
    }
}

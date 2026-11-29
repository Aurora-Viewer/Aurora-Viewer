// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/character
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar layer masks from indra/newview/character (originally LGPL 2.1).
pub fn file(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "aux_base.tga" => include_bytes!("../../assets/character/bake/aux_base.tga"),
        "blush_alpha.tga" => include_bytes!("../../assets/character/bake/blush_alpha.tga"),
        "body_skingrain.tga" => include_bytes!("../../assets/character/bake/body_skingrain.tga"),
        "bodyfreckles_alpha.tga" => include_bytes!("../../assets/character/bake/bodyfreckles_alpha.tga"),
        "bump_face_wrinkles.tga" => include_bytes!("../../assets/character/bake/bump_face_wrinkles.tga"),
        "bump_head_base.tga" => include_bytes!("../../assets/character/bake/bump_head_base.tga"),
        "bump_lowerbody_base.tga" => include_bytes!("../../assets/character/bake/bump_lowerbody_base.tga"),
        "bump_pants_wrinkles.tga" => include_bytes!("../../assets/character/bake/bump_pants_wrinkles.tga"),
        "bump_shirt_wrinkles.tga" => include_bytes!("../../assets/character/bake/bump_shirt_wrinkles.tga"),
        "bump_upperbody_base.tga" => include_bytes!("../../assets/character/bake/bump_upperbody_base.tga"),
        "eyebrows_alpha.tga" => include_bytes!("../../assets/character/bake/eyebrows_alpha.tga"),
        "eyeliner_alpha.tga" => include_bytes!("../../assets/character/bake/eyeliner_alpha.tga"),
        "eyeshadow_inner_alpha.tga" => include_bytes!("../../assets/character/bake/eyeshadow_inner_alpha.tga"),
        "eyeshadow_outer_alpha.tga" => include_bytes!("../../assets/character/bake/eyeshadow_outer_alpha.tga"),
        "eyewhite.tga" => include_bytes!("../../assets/character/bake/eyewhite.tga"),
        "facehair_chincurtains_alpha.tga" => include_bytes!("../../assets/character/bake/facehair_chincurtains_alpha.tga"),
        "facehair_moustache_alpha.tga" => include_bytes!("../../assets/character/bake/facehair_moustache_alpha.tga"),
        "facehair_sideburns_alpha.tga" => include_bytes!("../../assets/character/bake/facehair_sideburns_alpha.tga"),
        "facehair_soulpatch_alpha.tga" => include_bytes!("../../assets/character/bake/facehair_soulpatch_alpha.tga"),
        "freckles_alpha.tga" => include_bytes!("../../assets/character/bake/freckles_alpha.tga"),
        "glove_length_alpha.tga" => include_bytes!("../../assets/character/bake/glove_length_alpha.tga"),
        "gloves_fingers_alpha.tga" => include_bytes!("../../assets/character/bake/gloves_fingers_alpha.tga"),
        "head_alpha.tga" => include_bytes!("../../assets/character/bake/head_alpha.tga"),
        "head_color.tga" => include_bytes!("../../assets/character/bake/head_color.tga"),
        "head_hair.tga" => include_bytes!("../../assets/character/bake/head_hair.tga"),
        "head_highlights_alpha.tga" => include_bytes!("../../assets/character/bake/head_highlights_alpha.tga"),
        "head_shading_alpha.tga" => include_bytes!("../../assets/character/bake/head_shading_alpha.tga"),
        "head_skingrain.tga" => include_bytes!("../../assets/character/bake/head_skingrain.tga"),
        "jacket_length_lower_alpha.tga" => include_bytes!("../../assets/character/bake/jacket_length_lower_alpha.tga"),
        "jacket_length_upper_alpha.tga" => include_bytes!("../../assets/character/bake/jacket_length_upper_alpha.tga"),
        "jacket_open_lower_alpha.tga" => include_bytes!("../../assets/character/bake/jacket_open_lower_alpha.tga"),
        "jacket_open_upper_alpha.tga" => include_bytes!("../../assets/character/bake/jacket_open_upper_alpha.tga"),
        "lipgloss_alpha.tga" => include_bytes!("../../assets/character/bake/lipgloss_alpha.tga"),
        "lips_mask.tga" => include_bytes!("../../assets/character/bake/lips_mask.tga"),
        "lipstick_alpha.tga" => include_bytes!("../../assets/character/bake/lipstick_alpha.tga"),
        "lowerbody_color.tga" => include_bytes!("../../assets/character/bake/lowerbody_color.tga"),
        "lowerbody_highlights_alpha.tga" => include_bytes!("../../assets/character/bake/lowerbody_highlights_alpha.tga"),
        "lowerbody_shading_alpha.tga" => include_bytes!("../../assets/character/bake/lowerbody_shading_alpha.tga"),
        "nailpolish_alpha.tga" => include_bytes!("../../assets/character/bake/nailpolish_alpha.tga"),
        "pants_length_alpha.tga" => include_bytes!("../../assets/character/bake/pants_length_alpha.tga"),
        "pants_waist_alpha.tga" => include_bytes!("../../assets/character/bake/pants_waist_alpha.tga"),
        "rosyface_alpha.tga" => include_bytes!("../../assets/character/bake/rosyface_alpha.tga"),
        "shirt_bottom_alpha.tga" => include_bytes!("../../assets/character/bake/shirt_bottom_alpha.tga"),
        "shirt_collar_alpha.tga" => include_bytes!("../../assets/character/bake/shirt_collar_alpha.tga"),
        "shirt_collar_back_alpha.tga" => include_bytes!("../../assets/character/bake/shirt_collar_back_alpha.tga"),
        "shirt_sleeve_alpha.tga" => include_bytes!("../../assets/character/bake/shirt_sleeve_alpha.tga"),
        "shoe_height_alpha.tga" => include_bytes!("../../assets/character/bake/shoe_height_alpha.tga"),
        "skirt_length_alpha.tga" => include_bytes!("../../assets/character/bake/skirt_length_alpha.tga"),
        "skirt_slit_back_alpha.tga" => include_bytes!("../../assets/character/bake/skirt_slit_back_alpha.tga"),
        "skirt_slit_front_alpha.tga" => include_bytes!("../../assets/character/bake/skirt_slit_front_alpha.tga"),
        "skirt_slit_left_alpha.tga" => include_bytes!("../../assets/character/bake/skirt_slit_left_alpha.tga"),
        "skirt_slit_right_alpha.tga" => include_bytes!("../../assets/character/bake/skirt_slit_right_alpha.tga"),
        "upperbody_color.tga" => include_bytes!("../../assets/character/bake/upperbody_color.tga"),
        "upperbody_highlights_alpha.tga" => include_bytes!("../../assets/character/bake/upperbody_highlights_alpha.tga"),
        "upperbody_shading_alpha.tga" => include_bytes!("../../assets/character/bake/upperbody_shading_alpha.tga"),
        "upperbodyfreckles_alpha.tga" => include_bytes!("../../assets/character/bake/upperbodyfreckles_alpha.tga"),
        _ => return None,
    })
}

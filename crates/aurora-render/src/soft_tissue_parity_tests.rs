// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Guards single-source Raster (`object.wgsl`) and Ray-Tracing (`rt_common.wgsl`)
//! soft-tissue evaluation via the shared `shaders/soft_tissue.wgsl` module.

const SOFT_TISSUE_WGSL: &str = include_str!("shaders/soft_tissue.wgsl");
const OBJECT_WGSL: &str = include_str!("shaders/object.wgsl");
const RT_COMMON_WGSL: &str = include_str!("shaders/rt_common.wgsl");

fn extract_fn<'a>(src: &'a str, signature_prefix: &str) -> &'a str {
    let start = src
        .find(signature_prefix)
        .unwrap_or_else(|| panic!("missing `{signature_prefix}`"));
    let tail = &src[start..];
    let end = tail
        .find("\n}\n")
        .map(|i| i + 2)
        .unwrap_or(tail.len());
    &tail[..end]
}

#[test]
fn soft_tissue_raster_and_rt_shaders_stay_in_parity() {
    let core_fn = extract_fn(SOFT_TISSUE_WGSL, "fn soft_tissue_skin_core(");

    // 1. Both Raster and RT must delegate to the single shared core (no duplicated implementations).
    assert!(OBJECT_WGSL.contains("soft_tissue_skin_core("), "object.wgsl must delegate to soft_tissue_skin_core");
    assert!(RT_COMMON_WGSL.contains("soft_tissue_skin_core("), "rt_common.wgsl must delegate to soft_tissue_skin_core");
    assert!(!OBJECT_WGSL.contains("fn sft_anatomical_layers"), "object.wgsl must not duplicate sft_anatomical_layers");
    assert!(!RT_COMMON_WGSL.contains("fn sft_rt_anatomical_layers"), "rt_common.wgsl must not duplicate sft_rt_anatomical_layers");
    assert!(!RT_COMMON_WGSL.contains("fn soft_tissue_skin_rt("), "rt_common.wgsl must not duplicate soft_tissue_skin_rt");

    // 2. Shared core reads all packed side-buffer slots from physics_data[] (never palettes[]).
    assert!(!SOFT_TISSUE_WGSL.contains("palettes["), "soft_tissue.wgsl must route joint reads through sft_pal()");
    for slot in [1u32, 2, 8, 9, 10, 11, 20, 21, 22, 23, 24, 26, 27, 30, 31, 32] {
        let needle = format!("st_base + {slot}u");
        assert!(core_fn.contains(&needle), "soft_tissue.wgsl missing `{needle}`");
    }
    assert!(core_fn.contains("sft_extra_base(base, use_prev)"));
    for ext_slot in ["ext_raw + 1u", "ext_base + 2u +", "ext_base + 10u +"] {
        assert!(core_fn.contains(ext_slot), "soft_tissue.wgsl missing Channel-1 `{ext_slot}`");
    }

    // 3. Shared anatomical solidness, per-zone contact unpacking, and indentation ceiling.
    for token in [
        "smoothstep(0.010, 0.088, belly_rel_p.z)",
        "min(c_zr * 0.07, 0.008), min(c_zr * 0.14, 0.016), 2.35",
        "let cstr_pack = u32(max(ct_mat[3].z, 0.0) + 0.5);",
        "let bony_guard = max(rib_t * classic_w, hip_guard);",
        "let cap_vol_scale = clamp(cap_r / max(zr * 0.65, 0.03), 0.16, 1.0);",
        "g_tilt_acc += (-n) * tw;",
        "g_tilt_acc += (-pn) * tw;",
    ] {
        assert!(core_fn.contains(token), "soft_tissue.wgsl missing `{token}`");
    }
}

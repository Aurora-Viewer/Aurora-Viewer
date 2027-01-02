// Copyright (C) 2026 Polyhistor Serpente.
// SPDX-License-Identifier: GPL-3.0-or-later
// Distributed under GPL-3.0-or-later. See NOTICE.md.

//! Guards functional parity between Raster (`object.wgsl`) and Ray-Tracing (`rt_common.wgsl`)
//! soft-tissue shaders so packed palette slots and anatomical constants cannot silently drift.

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
    let obj_fn = extract_fn(OBJECT_WGSL, "fn soft_tissue_skin(");
    let rt_fn = extract_fn(RT_COMMON_WGSL, "fn soft_tissue_skin_rt(");

    // 1. Every packed AVATAR_SOFT_TISSUE matrix slot read by Raster must also be read by RT.
    for slot in [1u32, 2, 4, 8, 9, 10, 11, 20, 21, 22, 23, 24, 26, 27, 30, 31, 32] {
        let needle = format!("st_base + {slot}u");
        assert!(obj_fn.contains(&needle), "object.wgsl missing `{needle}`");
        assert!(rt_fn.contains(&needle), "rt_common.wgsl missing `{needle}`");
    }
    assert!(obj_fn.contains("select(3u, 19u, pi >= 2u)"));
    assert!(rt_fn.contains("select(3u, 19u, pi >= 2u)"));

    // 2. Shared anatomical solidness, per-zone contact unpacking, and indentation ceiling.
    for token in [
        "smoothstep(0.010, 0.088, belly_rel_p.z)",
        "min(c_zr * 0.07, 0.008), min(c_zr * 0.14, 0.016), 2.35",
        "let cstr_pack = u32(max(ct_mat[3].z, 0.0) + 0.5);",
        "let bony_guard = max(rib_t * classic_w, hip_guard);",
        "let cap_vol_scale = clamp(cap_r / max(zr * 0.65, 0.03), 0.16, 1.0);",
        "g_tilt_acc += (-n) * tw;",
        "g_tilt_acc += (-pn) * tw;",
        "let already_along = max(dot(cap_push, push_n), 0.0);",
        "cap_push += push_n * comp.x;",
        "delta += cap_rim * rim_free;",
    ] {
        assert!(obj_fn.contains(token), "object.wgsl missing parity token: `{token}`");
        assert!(rt_fn.contains(token), "rt_common.wgsl missing parity token: `{token}`");
    }

    // 3. Helper functions: iliac-crest bone floor & 2.00 indentation ceiling.
    for token in [
        "min(zr * 0.15, 0.014), min(zr * 0.30, 0.028), 1.65",
        "let eff = pen * min(indent_str, 2.00);",
        "min(r_loc * mix(0.20, 0.36, soft_t), 0.018)",
    ] {
        assert!(OBJECT_WGSL.contains(token), "object.wgsl helper missing: `{token}`");
        assert!(RT_COMMON_WGSL.contains(token), "rt_common.wgsl helper missing: `{token}`");
    }
}
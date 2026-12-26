//! The variant of the scene pass's opaque and masked pipelines a frame draws
//! with (`SCENE_VARIANT`, common.wgsl). The scene shader carries every path
//! any face may take; their branches are uniform, yet compiled in they set
//! the registers every pixel pays for. On Apple GPUs the scene pass ran at
//! 13 % fragment occupancy, latency-bound, and a variant without the paths
//! a frame provably does not take was 5 ms faster at 2400 x 1300 on an
//! M2 Pro (issue #3218). The image is the same: a lean variant is chosen
//! only when none of the paths it leaves out could change a pixel.
//!
//! The rez effect is common (objects rezzing in, the grid over faces whose
//! texture still loads) and costs the lean variant about 1 ms when compiled
//! in: it has lean variants of its own (3, 4), and the lean variants
//! without it (1, 2) draw once nothing rezzes and every texture arrived.
//!
//! Within a lean variant, each face's pipeline is also specialised to its
//! material class (`material_class`: a legacy material, a PBR one, neither),
//! in the blended pass and in the scene pass's CPU lists. The draws keep
//! their order, in runs of one class: a face never changes place, so what
//! covers what (and the order of the blended faces) is unchanged.
//!
//! Metal only (`specialised`): the occupancy problem is Apple's, and on
//! Vulkan most opaque faces go through the GPU-culled bins, which stay
//! generic. Elsewhere the lean pipelines are never made and every frame
//! draws with the full variant, as before.
//!
//! `AURORA_SCENE_VARIANT=full` keeps the full variant and the generic
//! pipelines on Metal too (the lean ones are then not made), for a
//! comparison. `AURORA_SCENE_VARIANT=refuse` makes them, then takes the
//! ones Apple's compiler for M3 and later GPUs failed on before PR #4687's
//! fix as refused (`refused_for_test`): those must draw with the full
//! shader, the other lean pipelines as made.

/// Debug views (`debug_view`, common.wgsl): the low byte of
/// `frame.light_mode.z`.
const DEBUG_VIEW: u32 = 0xff;
/// `LEGACY_NAN_CHECK` of object.wgsl.
const LEGACY_NAN_CHECK: u32 = 0x40_0000;

/// Whether the scene pipelines are specialised on this backend: Metal,
/// unless `AURORA_SCENE_VARIANT=full`. When not, the lean pipelines are not
/// made and `choose` is not asked.
pub(crate) fn specialised(backend: wgpu::Backend) -> bool {
    specialised_with(backend, forced_full())
}

/// `specialised` with `AURORA_SCENE_VARIANT=full` given (`forced_full`).
fn specialised_with(backend: wgpu::Backend, forced_full: bool) -> bool {
    backend_specialised(backend) && !forced_full
}

fn backend_specialised(backend: wgpu::Backend) -> bool {
    backend == wgpu::Backend::Metal
}

/// What decides the variant, as the frame's uniforms hold it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FrameState {
    /// `frame.light_mode.z`.
    pub light_mode: u32,
    /// `is_classic_sky()`: `frame.sky_ll.x > 0.5`.
    pub classic: bool,
    /// The water effects' bits the shaders read (`water_fx.counts.z`).
    pub water_effects: u32,
    /// The rez effect may draw: a record's rez in progress
    /// (`RecordStore::scene_needs`), or the rez grid over faces still
    /// loading (`frame.rez_gradient[1].w`) while some texture still loads
    /// (`TextureTable::loading`; `rez_still_grey`, object.wgsl).
    pub rez: bool,
    /// Some live record has a portal clip (`RecordStore::scene_needs`).
    pub portal_records: bool,
}

/// The value of `SCENE_VARIANT` for a frame: 0 full, 1 lean with the classic
/// sky, 2 lean with a sky with a probe ambiance, 3 and 4 the same with the
/// rez grid.
pub(crate) fn choose(s: FrameState) -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let v = variant(s);
    // the log says when the variant changes, and why
    static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
    static SEEN: AtomicU32 = AtomicU32::new(0);
    let last = LAST.swap(v, Relaxed);
    if last != v {
        let seen = SEEN.fetch_or(1 << v, Relaxed);
        if worth_info(last, v, seen) {
            log::info!("scene variant {v} ({s:?})");
        } else {
            log::debug!("scene variant {v} ({s:?})");
        }
    }
    v
}

/// Whether a change of variant from `last` to `v` goes to the info log:
/// the first time `v` is drawn (`seen`, a bit per variant drawn before), or
/// a change other than the rez effect's alone. In a busy region the rez
/// effect comes and goes as textures arrive, several times a second (the
/// M4 Max tester's log, PR #4687): those changes only pick another of the
/// pipelines already made, and go to the debug log.
fn worth_info(last: u32, v: u32, seen: u32) -> bool {
    // the variant without the rez effect (3 and 4 are 1 and 2 with it)
    let base = |v: u32| if v >= 3 { v - 2 } else { v };
    seen & (1 << v) == 0 || base(last) != base(v)
}

fn variant(s: FrameState) -> u32 {
    if s.light_mode & (DEBUG_VIEW | LEGACY_NAN_CHECK) != 0 || s.water_effects != 0 || s.portal_records {
        return 0;
    }
    // odd: classic sky (`scene_classic`, common.wgsl)
    let sky = if s.classic { 1 } else { 2 };
    if s.rez { sky + 2 } else { sky }
}

/// The material class of a blended face (`MATERIAL_CLASS`, object.wgsl): 0
/// any (the generic pipeline), 1 a legacy material (LLMaterial), 2 a PBR
/// material, 3 neither. A fullbright face or a portal surface takes the
/// generic pipeline. Each
/// class's pipeline leaves out the paths its faces never take, so that the
/// blended pass holds fewer registers; the light is the same.
pub(crate) fn material_class(flags: u32) -> u8 {
    use crate::types::flags;
    if flags & (flags::FULLBRIGHT | flags::PORTAL_EFFECT) != 0 {
        0
    } else if flags & flags::PBR != 0 {
        2
    } else if flags & flags::LEGACY_MAT != 0 {
        1
    } else {
        3
    }
}

/// `material_class` of each blended face, from its draw record (0 for a
/// record not in the store).
pub(crate) fn material_classes(blend: &[crate::types::DrawCmd], records: &crate::arena::RecordStore, out: &mut Vec<u8>) {
    out.clear();
    out.extend(
        blend
            .iter()
            .map(|c| records.get(c.record).map_or(0, |r| material_class(r.flags[0]))),
    );
}

fn variable() -> Option<&'static str> {
    static VALUE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VALUE.get_or_init(|| std::env::var("AURORA_SCENE_VARIANT").ok()).as_deref()
}

fn forced_full() -> bool {
    forced_full_from(variable())
}

/// `AURORA_SCENE_VARIANT=refuse`: whether the pipeline of `label`, made in
/// a checked batch (`pipeline_batch::checked`), is taken as refused, as when
/// the driver's compiler fails on it (`LeanBuild` in renderer.rs).
pub(crate) fn refused_for_test(label: &str) -> bool {
    refuse_from(variable()) && REFUSED_FOR_TEST.contains(&label)
}

/// The pipelines `AURORA_SCENE_VARIANT=refuse` refuses: the classic sky's
/// lean masked ones not specialised to a material class, those Apple's
/// shader compiler for M3 and later GPUs failed on ("Failed to encode")
/// before both kinds of local lights went into one walk (object.wgsl
/// `ll_local_classic_lean`).
const REFUSED_FOR_TEST: [&str; 4] = ["mask lean v1", "mask 2s lean v1", "mask lean v3", "mask 2s lean v3"];

fn refuse_from(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "refuse")
}

/// Whether `AURORA_SCENE_VARIANT`'s value keeps the full variant.
fn forced_full_from(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "full")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_metal_takes_the_specialised_pipelines() {
        assert!(backend_specialised(wgpu::Backend::Metal));
        for other in [
            wgpu::Backend::Vulkan,
            wgpu::Backend::Dx12,
            wgpu::Backend::Gl,
            wgpu::Backend::BrowserWebGpu,
            wgpu::Backend::Noop,
        ] {
            assert!(!backend_specialised(other), "{other:?}");
            assert!(!specialised_with(other, false), "{other:?}");
        }
        assert!(specialised_with(wgpu::Backend::Metal, false));
        // AURORA_SCENE_VARIANT=full keeps Metal on the full shader
        assert!(!specialised_with(wgpu::Backend::Metal, true));
    }

    #[test]
    fn only_full_forces_the_full_variant() {
        assert!(forced_full_from(Some("full")));
        assert!(forced_full_from(Some(" full\n")));
        assert!(!forced_full_from(None));
        assert!(!forced_full_from(Some("")));
        assert!(!forced_full_from(Some("lean")));
        assert!(!forced_full_from(Some("Full")));
        // the refusal test keeps the lean pipelines made, then refuses them
        assert!(!forced_full_from(Some("refuse")));
        assert!(refuse_from(Some("refuse")));
        assert!(!refuse_from(Some("full")));
        assert!(!refuse_from(None));
        // the labels it refuses are those the lean set gives (renderer.rs)
        assert!(REFUSED_FOR_TEST.iter().all(|l| l.contains(" lean v") && !l.contains(" c")));
    }

    #[test]
    fn blended_faces_take_the_pipeline_of_their_material() {
        use crate::types::flags;
        assert_eq!(material_class(flags::ALPHA_BLEND), 3);
        assert_eq!(material_class(flags::LEGACY_MAT | flags::ALPHA_BLEND), 1);
        assert_eq!(material_class(flags::PBR | flags::ALPHA_BLEND), 2);
        // the generic pipeline for the paths no class keeps
        assert_eq!(material_class(flags::PBR | flags::FULLBRIGHT), 0);
        assert_eq!(material_class(flags::FULLBRIGHT), 0);
        assert_eq!(material_class(flags::PORTAL_EFFECT), 0);
    }

    #[test]
    fn a_plain_frame_draws_lean_with_its_sky() {
        let classic = FrameState {
            classic: true,
            ..Default::default()
        };
        assert_eq!(variant(classic), 1);
        assert_eq!(variant(FrameState::default()), 2);
        // other bits of light_mode.z (shadow filter, specular AA...) do not
        // touch the paths a lean variant leaves out
        let other_bits = FrameState {
            light_mode: 0x8000 | 0x400 | 0x2000 | 0x10_0000,
            ..classic
        };
        assert_eq!(variant(other_bits), 1);
    }

    #[test]
    fn the_rez_effect_keeps_a_lean_variant_of_its_own() {
        let rez = FrameState {
            rez: true,
            ..Default::default()
        };
        assert_eq!(variant(rez), 4);
        assert_eq!(variant(FrameState { classic: true, ..rez }), 3);
        // a portal clip still takes the full variant
        assert_eq!(
            variant(FrameState {
                portal_records: true,
                ..rez
            }),
            0
        );
    }

    #[test]
    fn the_rez_effect_coming_and_going_stays_out_of_the_info_log() {
        // the first frame, then each variant the first time
        assert!(worth_info(u32::MAX, 4, 0));
        assert!(worth_info(4, 2, 1 << 4));
        // then the rez effect alone, either way
        let seen = 1 << 4 | 1 << 2;
        assert!(!worth_info(2, 4, seen));
        assert!(!worth_info(4, 2, seen));
        assert!(!worth_info(1, 3, 1 << 1 | 1 << 3));
        // another sky, or the full variant, still logs
        assert!(worth_info(2, 1, seen | 1 << 1));
        assert!(worth_info(4, 3, seen | 1 << 3));
        assert!(worth_info(2, 0, seen | 1));
        assert!(worth_info(0, 4, seen | 1));
    }

    #[test]
    fn each_path_the_lean_variant_leaves_out_takes_the_full_one() {
        for s in [
            FrameState {
                light_mode: 2,
                ..Default::default()
            },
            FrameState {
                light_mode: LEGACY_NAN_CHECK,
                ..Default::default()
            },
            FrameState {
                water_effects: 32,
                ..Default::default()
            },
            FrameState {
                portal_records: true,
                classic: true,
                ..Default::default()
            },
        ] {
            assert_eq!(variant(s), 0, "{s:?}");
        }
    }

    #[test]
    fn the_shader_knows_the_bits_and_the_variants() {
        let object = include_str!("shaders/object.wgsl");
        assert!(object.contains(&format!("const LEGACY_NAN_CHECK: u32 = 0x{LEGACY_NAN_CHECK:x}u;")));
        assert!(object.contains("} else if (scene_classic(classic)) {"));
        assert!(object.contains("    if (scene_rez()) {\n        col = rez_apply("));
        let common = include_str!("shaders/common.wgsl");
        assert!(common.contains("override SCENE_VARIANT: u32 = 0u;"));
        assert!(common.contains("return SCENE_VARIANT == 0u || SCENE_VARIANT >= 3u;"));
        assert!(common.contains("return (SCENE_VARIANT & 1u) == 1u;"));
        assert!(common.contains("let view = frame_light_mode_z() & 0xffu;"));
    }
}

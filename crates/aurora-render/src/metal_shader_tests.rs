//! Metal shader checks that need no GPU: every production WGSL module of the
//! renderer is parsed, validated with the capabilities of a device and
//! written as Metal Shading Language, entry point by entry point, as wgpu's
//! Metal backend does it, so that what only Metal's path refuses (a
//! capability the device lacks, a construct the MSL writer rejects) fails in
//! the CI on any machine.
//!
//! Each module is built for the feature set it is validated against: the
//! builders of the renderer take the device's features (`object_shader_source`
//! drops the early depth test attributes where the device lacks it, the scene
//! takes the dual source and barycentric parts only where the device has
//! them), so the source and the capabilities always come from one set.
//!
//! The modules are listed in [`modules`]; `every_wgsl_file_is_in_a_checked_module`
//! fails when a file of `src/shaders` is in none of them, so a new shader
//! cannot skip the checks.

use crate::shader_paths::ShaderPaths;
use rayon::prelude::*;
use std::collections::BTreeSet;
use wgpu::Features;

/// The MSL version of the other MSL tests (oit_stochastic.rs), wgpu's Metal
/// backend on current macOS.
const MSL_VERSION: (u8, u8) = (2, 4);

/// What the renderer asks of every device, whatever its optional features
/// (main_thread.rs `open_device`): the bindless texture pages and the first
/// instance of indirect draws. Nothing optional is on.
fn bare() -> Features {
    Features::TEXTURE_BINDING_ARRAY
        | Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | Features::INDIRECT_FIRST_INSTANCE
}

/// What wgpu's Metal backend offers that the renderer takes when it is there
/// (`open_device`), on top of the bindless pages. The depth test before the
/// fragment shader (`SHADER_EARLY_DEPTH_TEST`) is never on Metal: the
/// renderer's builders then leave its attributes out of the modules. What
/// Metal offers and the renderer does not take (clip distances,
/// arrays of buffers) is left out too: its device would refuse a shader
/// that needs it.
fn metal() -> Features {
    bare()
        | Features::SUBGROUP
        | Features::PARTIALLY_BOUND_BINDING_ARRAY
        | Features::DUAL_SOURCE_BLENDING
        | Features::PRIMITIVE_INDEX
        | Features::SHADER_BARYCENTRICS
        | Features::DEPTH_CLIP_CONTROL
        | Features::FLOAT32_BLENDABLE
        | Features::TEXTURE_COMPRESSION_BC
}

/// [`metal`] on a device that has ray queries (`rt_shadows::FEATURES`).
fn metal_with_ray_queries() -> Features {
    metal() | crate::rt_shadows::FEATURES
}

/// [`bare`] with the ray queries the traced passes cannot do without.
fn bare_with_ray_queries() -> Features {
    bare() | crate::rt_shadows::FEATURES
}

/// naga's capabilities of a device with `features`, as wgpu derives them.
/// The downlevel flags are wgpu's defaults, which every Metal device meets.
fn capabilities(features: Features) -> naga::valid::Capabilities {
    wgpu_naga_bridge::features_to_naga_capabilities(features, wgpu::DownlevelCapabilities::default().flags)
}

/// One production module: the files it is made of, and how the renderer
/// builds its source for a device with some features.
struct Module {
    name: &'static str,
    /// Files of `src/shaders` this module is made of (for the coverage test:
    /// a part several modules share is named in one of them at least).
    files: &'static [&'static str],
    /// Needs the ray queries of the traced passes: checked on the sets with them.
    ray: bool,
    build: Box<dyn Fn(Features) -> String + Send + Sync>,
}

fn module(name: &'static str, files: &'static [&'static str], build: impl Fn(Features) -> String + Send + Sync + 'static) -> Module {
    Module {
        name,
        files,
        ray: false,
        build: Box::new(build),
    }
}

fn traced(name: &'static str, files: &'static [&'static str], build: impl Fn(Features) -> String + Send + Sync + 'static) -> Module {
    Module {
        ray: true,
        ..module(name, files, build)
    }
}

/// A module that is one file as it is.
macro_rules! plain {
    ($file:literal) => {
        module($file, &[$file], |_| include_str!(concat!("shaders/", $file)).to_owned())
    };
}

/// The impostors' module (renderer.rs `Impostors::shader_source`, private
/// there: the same three parts).
fn impostor_source(features: Features, paths: ShaderPaths) -> String {
    format!(
        "{}\n{}\n{}",
        crate::renderer::common_shader_for(paths),
        paths.apply(&crate::object_shader_source(features)),
        crate::env_shader_source(features)
    )
}

/// The stochastic transparency's module (`oit_stochastic::st_scene_source`,
/// which asks a device): the index route where the device has the triangle
/// index, every path or none.
fn stochastic_source(features: Features, paths: ShaderPaths) -> String {
    use crate::oit_stochastic::{enable_directive_with, st_object_source_with, with_guards};
    let prim = features.contains(Features::PRIMITIVE_INDEX);
    let object = with_guards(
        st_object_source_with(&paths.apply(&crate::object_shader_source(features)), prim),
        true,
    );
    format!(
        "{}{}\n{}\n{}",
        enable_directive_with(prim),
        paths.apply(&crate::common_shader_text()),
        object,
        crate::env_shader_source(features)
    )
}

/// SSR's module (renderer.rs, `make_pipelines`).
fn ssr_source(paths: ShaderPaths) -> String {
    format!(
        "{}\n{}",
        crate::renderer::common_shader_for(paths),
        include_str!("shaders/ssr.wgsl")
    )
}

/// A module of the ray tracer's passes (rt_shadows.rs `source`).
fn rt(parts: &[&str]) -> String {
    crate::rt_shadows::source(parts)
}

/// Every production module of the renderer, with the paths variants that
/// change a source: what a pipeline of the viewer is made from.
fn modules() -> Vec<Module> {
    let all = ShaderPaths::ALL;
    let none = ShaderPaths::NONE;
    let scene_files: &[&str] = &[
        "common.wgsl",
        "shadow_plane.wgsl",
        "softbox_shadow.wgsl",
        "water_spectrum.wgsl",
        "object.wgsl",
        "env.wgsl",
        "debris.wgsl",
        "gift_wrap.wgsl",
        "gift_light.wgsl",
        "selection_wire.wgsl",
    ];
    let far_files_survey: &[&str] = &["common.wgsl", "water_spectrum.wgsl", "object.wgsl", "env.wgsl", "far_survey.wgsl"];
    let far_files_terrain: &[&str] = &["common.wgsl", "water_spectrum.wgsl", "object.wgsl", "env.wgsl", "far_terrain.wgsl"];
    let st_files: &[&str] = &["common.wgsl", "water_spectrum.wgsl", "object.wgsl", "env.wgsl"];

    let mut list = vec![
        // the scene, the impostors and what is made of the same three files
        module("scene, every path", scene_files, move |f| {
            crate::renderer::scene_shader_source(f, all)
        }),
        module("scene, no path", scene_files, move |f| {
            crate::renderer::scene_shader_source(f, none)
        }),
        module("impostors, every path", st_files, move |f| impostor_source(f, all)),
        module("impostors, no path", st_files, move |f| impostor_source(f, none)),
        module("stochastic scene, every path", st_files, move |f| stochastic_source(f, all)),
        module("stochastic scene, no path", st_files, move |f| stochastic_source(f, none)),
        module("far survey", far_files_survey, crate::far_survey::shader_source),
        module("far terrain, every path", far_files_terrain, move |f| {
            crate::far_terrain::shader_source(f, all)
        }),
        module("far terrain, no path", far_files_terrain, move |f| {
            crate::far_terrain::shader_source(f, none)
        }),
        module("ssr, every path", &["common.wgsl", "water_spectrum.wgsl", "ssr.wgsl"], move |_| {
            ssr_source(all)
        }),
        module("ssr, no path", &["common.wgsl", "water_spectrum.wgsl", "ssr.wgsl"], move |_| {
            ssr_source(none)
        }),
        module("fog", &["common.wgsl", "water_spectrum.wgsl", "fog.wgsl"], |_| {
            crate::fog::shader_source()
        }),
        module(
            "debris simulation",
            &["common.wgsl", "water_spectrum.wgsl", "debris_sim.wgsl"],
            |_| format!("{}\n{}", crate::common_shader_source(), include_str!("shaders/debris_sim.wgsl")),
        ),
        // the stochastic transparency's own passes, the water's compute passes
        plain!("oit_stochastic.wgsl"),
        plain!("oit_stochastic_expand.wgsl"),
        module("water simulation", &["water_sim.wgsl"], |_| {
            crate::water_effects::sim_source().into_owned()
        }),
        module("water caustics", &["water_spectrum.wgsl", "water_caustics.wgsl"], |_| {
            crate::water_effects::caustics_source().into_owned()
        }),
        module("water wake", &["water_wake.wgsl"], |_| crate::water_wake::source().into_owned()),
        module("water ocean", &["water_ocean.wgsl"], |features| {
            crate::water_ocean_gpu::ocean_shader_source(
                include_str!("shaders/water_ocean.wgsl").into(),
                features.contains(Features::SUBGROUP),
            )
            .into_owned()
        }),
        plain!("water_ocean_mip.wgsl"),
        plain!("water_shore.wgsl"),
        // the screen-space passes
        module("ssao", &["ssao_kernel.wgsl", "ssao.wgsl"], |_| crate::SSAO_SHADER.to_owned()),
        plain!("gtao.wgsl"),
        plain!("contact_shadows_filter.wgsl"),
        // (its lookup is the shading's: joined to it as the pass does)
        module("soft shadows", &["soft_shadows.wgsl", "shadow_plane.wgsl"], |_| {
            crate::soft_shadows::source().to_owned()
        }),
        plain!("shadow_merge.wgsl"),
        plain!("shadow_occlusion.wgsl"),
        plain!("shadow_occlusion_check.wgsl"),
        plain!("probe_filter.wgsl"),
        plain!("smaa.wgsl"),
        plain!("taa.wgsl"),
        plain!("post.wgsl"),
        plain!("glow.wgsl"),
        plain!("bloom.wgsl"),
        module("depth of field", &["iris.wgsl", "dof.wgsl"], |_| crate::dof::source()),
        module("bokeh", &["iris.wgsl", "bokeh.wgsl"], |_| crate::bokeh::source()),
        plain!("motion_blur.wgsl"),
        plain!("picture_sum.wgsl"),
        plain!("strobe.wgsl"),
        module("light trail", &["iris.wgsl", "light_trail.wgsl"], |_| crate::light_trail::source()),
        module("true lens", &["iris.wgsl", "true_lens.wgsl"], |_| crate::true_lens::source()),
        plain!("motion_debug.wgsl"),
        plain!("motion_history.wgsl"),
        module("exposure", &["exposure.wgsl"], |features| {
            crate::exposure::shader_source(features.contains(Features::SUBGROUP)).into_owned()
        }),
        plain!("local_exposure.wgsl"),
        plain!("histogram.wgsl"),
        plain!("shutter.wgsl"),
        plain!("looks.wgsl"),
        plain!("look_thumbs.wgsl"),
        plain!("cutout.wgsl"),
        plain!("hud_layer.wgsl"),
        plain!("fit_clip.wgsl"),
        plain!("clouds.wgsl"),
        plain!("aurora_map.wgsl"),
        plain!("equirect.wgsl"),
        plain!("panorama.wgsl"),
        // the interface's and the selection's
        plain!("ui_blur.wgsl"),
        plain!("ui_kept.wgsl"),
        plain!("ui_moment.wgsl"),
        plain!("ui_soft.wgsl"),
        module("ui pulse", &["gift_wrap.wgsl", "ui_pulse.wgsl"], |_| {
            crate::ui_pulse::SOURCE.to_owned()
        }),
        plain!("labels.wgsl"),
        plain!("selection.wgsl"),
        plain!("prim_outlines.wgsl"),
        plain!("rlva.wgsl"),
        plain!("rlva_overlay.wgsl"),
        plain!("rlva_resolution.wgsl"),
        // upscalers and frame generation
        plain!("frame_gen.wgsl"),
        plain!("frame_gen_flow.wgsl"),
        plain!("frame_gen_present.wgsl"),
        plain!("dlss_fg_mix.wgsl"),
        plain!("fg_interface.wgsl"),
        plain!("fg_interface_empty.wgsl"),
        plain!("dlss_fg_ui.wgsl"),
        plain!("dlss_guides.wgsl"),
        plain!("dlss_motion.wgsl"),
        // the previews
        plain!("preview.wgsl"),
        plain!("preview_mesh.wgsl"),
        plain!("preview_mips.wgsl"),
        plain!("preview_outline.wgsl"),
        plain!("preview_veil.wgsl"),
        module(
            "preview blend, single sample",
            &["preview.wgsl", "object.wgsl", "preview_blend.wgsl"],
            |_| crate::preview_blend::once_source(1),
        ),
        module(
            "preview blend, multisampled",
            &["preview.wgsl", "object.wgsl", "preview_blend.wgsl"],
            |_| crate::preview_blend::once_source(4),
        ),
        module("preview compose", &["object.wgsl", "preview_compose.wgsl"], |_| {
            crate::preview_blend::compose_source()
        }),
        // culling, the GPU's draw lists
        module("occlusion", &["hiz_test.wgsl", "occlusion.wgsl"], |_| {
            format!(
                "{}\n{}",
                include_str!("shaders/hiz_test.wgsl"),
                include_str!("shaders/occlusion.wgsl")
            )
        }),
        module("cull", &["hiz_test.wgsl", "cull.wgsl"], |_| {
            format!("{}\n{}", include_str!("shaders/hiz_test.wgsl"), include_str!("shaders/cull.wgsl"))
        }),
        plain!("far_terrain_cull.wgsl"),
        // the skinning's matrices, worked out once for every view
        plain!("skin_products.wgsl"),
        plain!("skin_depth.wgsl"),
        module("scene, shared skin depth", &["skin_weights.wgsl"], move |f| {
            let scene = crate::renderer::scene_shader_source(f, all);
            format!("{scene}\n{}", include_str!("shaders/skin_weights.wgsl"))
        }),
        plain!("pick_bounds.wgsl"),
        // contact shadows: Bend's and the variants, and a photo's sample counts
        module("contact shadows, Bend", &["contact_shadows.wgsl"], |_| {
            crate::contact_shadows::variant_source(crate::contact_shadows::Variant::Bend)
        }),
        module("contact shadows, no early out", &["contact_shadows.wgsl"], |_| {
            crate::contact_shadows::variant_source(crate::contact_shadows::Variant::NoEarlyOut)
        }),
        module(
            "contact shadows, no shared memory",
            &["contact_shadows.wgsl", "contact_shadows_no_shared.wgsl"],
            |_| crate::contact_shadows::variant_source(crate::contact_shadows::Variant::NoShared),
        ),
        module("contact shadows, short", &["contact_shadows.wgsl"], |_| {
            crate::contact_shadows::variant_source(crate::contact_shadows::Variant::Short)
        }),
        module("contact shadows, a photo's samples", &["contact_shadows.wgsl"], |_| {
            crate::contact_shadows::photo_source(crate::contact_shadows::Variant::Bend, 120, 8)
        }),
        // the probes' volume
        module("gi update", &["gi_common.wgsl", "gi_update.wgsl"], |_| crate::gi::update_source()),
        // FSR: the shared part and each pass
        module("fsr prepare inputs", &["fsr/common.wgsl", "fsr/prepare_inputs.wgsl"], |_| {
            format!(
                "{}\n{}",
                include_str!("shaders/fsr/common.wgsl"),
                include_str!("shaders/fsr/prepare_inputs.wgsl")
            )
        }),
        module("fsr pyramids", &["fsr/common.wgsl", "fsr/pyramids.wgsl"], |_| {
            format!(
                "{}\n{}",
                include_str!("shaders/fsr/common.wgsl"),
                include_str!("shaders/fsr/pyramids.wgsl")
            )
        }),
        module("fsr reactivity", &["fsr/common.wgsl", "fsr/reactivity.wgsl"], |_| {
            format!(
                "{}\n{}",
                include_str!("shaders/fsr/common.wgsl"),
                include_str!("shaders/fsr/reactivity.wgsl")
            )
        }),
        module("fsr accumulate", &["fsr/common.wgsl", "fsr/accumulate.wgsl"], |_| {
            format!(
                "{}\n{}",
                include_str!("shaders/fsr/common.wgsl"),
                include_str!("shaders/fsr/accumulate.wgsl")
            )
        }),
        // inline modules
        module("depth pick", &[], |_| crate::pick::SHADER.to_owned()),
        // the ray tracer's passes: rt_denoise needs no ray query, the others do
        plain!("rt_denoise.wgsl"),
        plain!("rt_noise.wgsl"),
        plain!("rt_lights_debug.wgsl"),
        traced(
            "rt shadows",
            &["rt_common.wgsl", "rt_view.wgsl", "rt_sun_ray.wgsl", "rt_shadows.wgsl"],
            |_| {
                rt(&[
                    include_str!("shaders/rt_view.wgsl"),
                    include_str!("shaders/rt_sun_ray.wgsl"),
                    include_str!("shaders/rt_shadows.wgsl"),
                ])
            },
        ),
        traced("rt pose", &["rt_common.wgsl", "rt_pose.wgsl"], |_| {
            rt(&[include_str!("shaders/rt_pose.wgsl")])
        }),
        traced(
            "rt lights",
            &[
                "rt_common.wgsl",
                "rt_hit_plan.wgsl",
                "rt_view.wgsl",
                "rt_light.wgsl",
                "rt_history.wgsl",
                "rt_sun_ray.wgsl",
                "ssao_kernel.wgsl",
                "rt_lights.wgsl",
            ],
            |_| crate::rt_shadows::lights_source(false),
        ),
        traced("rt lights, with notes", &["rt_lights.wgsl"], |_| {
            crate::rt_shadows::lights_source(true)
        }),
        traced(
            "rt reflect",
            &[
                "rt_probes.wgsl",
                "rt_snow.wgsl",
                "gi_common.wgsl",
                "gi_sample.wgsl",
                "gi_hit.wgsl",
                "rt_reflect.wgsl",
            ],
            |_| crate::rt_shadows::reflect_source(),
        ),
        traced("rt gi", &["rt_gi.wgsl"], |_| crate::rt_shadows::gi_source(false)),
        traced("rt gi, counted", &["gi_count.wgsl"], |_| crate::rt_shadows::gi_source(true)),
        traced("gi trace", &["gi_trace.wgsl"], |_| crate::rt_gi_probes::trace_source(false)),
        traced("gi trace, counted", &["gi_trace.wgsl", "gi_count.wgsl"], |_| {
            crate::rt_gi_probes::trace_source(true)
        }),
    ];
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    list.push(module("headset grade", &[], |_| crate::vr_mirror::HEADSET_GRADE_SHADER.to_owned()));
    list
}

/// Cuts a long message to its first lines.
fn short(text: &str) -> String {
    const LINES: usize = 24;
    let mut lines = text.lines();
    let mut out: Vec<&str> = lines.by_ref().take(LINES).collect();
    if lines.next().is_some() {
        out.push("...");
    }
    out.join("\n")
}

/// Parses `src` and validates it with `caps`.
fn parse_and_validate(src: &str, caps: naga::valid::Capabilities) -> Result<(naga::Module, naga::valid::ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| format!("parse: {}", short(&e.emit_to_string(src))))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
        .validate(&module)
        .map_err(|e| format!("validation: {}", short(&e.emit_to_string(src))))?;
    Ok((module, info))
}

/// One entry point translated to MSL with the constants of its pipeline.
fn entry_to_msl(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    stage: naga::ShaderStage,
    name: &str,
    lang_version: (u8, u8),
    constants: &naga::back::PipelineConstants,
) -> Result<String, String> {
    let (resolved, resolved_info) = naga::back::pipeline_constants::process_overrides(module, info, Some((stage, name)), constants)
        .map_err(|e| format!("overrides: {e:?}"))?;
    let (msl, _) = naga::back::msl::write_string(
        &resolved,
        &resolved_info,
        &naga::back::msl::Options {
            lang_version,
            ..Default::default()
        },
        &naga::back::msl::PipelineOptions {
            entry_point: Some((stage, name.to_owned())),
            ..Default::default()
        },
    )
    .map_err(|e| format!("MSL: {e:?}"))?;
    Ok(msl)
}

/// The split pair uses a fragment module of its own. Exercise both
/// overrides with the lamp walks and device capabilities of Metal.
pub(crate) fn check_split_pair(specialize: fn(String) -> Option<String>, constants: &[(&str, f64)]) {
    let source = crate::renderer::scene_shader_source(metal(), ShaderPaths::ALL);
    let source = specialize(crate::two_lamp_walks(&source)).expect("split fragment inputs on Metal");
    let caps = capabilities(metal());
    let (mut module, _) = parse_and_validate(&source, caps).unwrap();
    crate::shader_prune::prune(&mut module);
    crate::shader_prune::prune_given(&mut module, constants);
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
        .validate(&module)
        .unwrap();
    let mut values: naga::back::PipelineConstants = constants.iter().map(|&(name, value)| (name.to_owned(), value)).collect();
    values.insert("WATER_CLIP".into(), 1.);
    values.insert("BLEND_EARLY_DISCARD".into(), 1.);
    for part in [1., 2.] {
        values.insert("BLEND_SPLIT".into(), part);
        // (the solid texels write their depth, the fainter ones none)
        values.insert("BLEND_WRITES_DEPTH".into(), 2. - part);
        let msl = entry_to_msl(&module, &info, naga::ShaderStage::Fragment, "fs_blend", MSL_VERSION, &values).unwrap();
        assert!(msl.contains("fs_blend"));
    }
}

/// Validates `src` with `caps`, then writes every entry point as MSL; the
/// entry points written, or what refused.
fn check(src: &str, caps: naga::valid::Capabilities) -> Result<usize, Vec<String>> {
    check_for(src, caps, MSL_VERSION)
}

/// [`check`] with the MSL `lang_version` the entry points are written for.
fn check_for(src: &str, caps: naga::valid::Capabilities, lang_version: (u8, u8)) -> Result<usize, Vec<String>> {
    let (module, info) = parse_and_validate(src, caps).map_err(|e| vec![e])?;
    let entries: Vec<(naga::ShaderStage, String)> = module.entry_points.iter().map(|e| (e.stage, e.name.clone())).collect();
    if entries.is_empty() {
        return Err(vec!["no entry point".to_owned()]);
    }
    let defaults = naga::back::PipelineConstants::default();
    let failures: Vec<String> = entries
        .par_iter()
        .filter_map(
            |(stage, name)| match entry_to_msl(&module, &info, *stage, name, lang_version, &defaults) {
                Ok(msl) if msl.contains(name.as_str()) => None,
                Ok(_) => Some(format!("{stage:?} {name}: MSL without the entry point")),
                Err(e) => Some(format!("{stage:?} {name}: {e}")),
            },
        )
        .collect();
    if failures.is_empty() { Ok(entries.len()) } else { Err(failures) }
}

/// Builds each module (the traced passes if `traced_modules`, the others
/// if not) for `features` and checks it against the capabilities of the
/// same features. Returns the
/// number of modules and entry points checked; panics with every failure.
fn check_all(label: &str, features: Features, traced_modules: bool) -> (usize, usize) {
    let caps = capabilities(features);
    let results: Vec<(&'static str, Result<usize, Vec<String>>)> = modules()
        .into_par_iter()
        .filter(|m| m.ray == traced_modules)
        .map(|m| (m.name, check(&(m.build)(features), caps)))
        .collect();
    let mut modules_checked = 0;
    let mut entries_checked = 0;
    let mut report = String::new();
    for (name, result) in &results {
        match result {
            Ok(entries) => {
                modules_checked += 1;
                entries_checked += entries;
            }
            Err(failures) => {
                report.push_str(&format!("\n[{label}] {name}:\n"));
                for failure in failures {
                    report.push_str(&format!("  {}\n", failure.replace('\n', "\n    ")));
                }
            }
        }
    }
    eprintln!(
        "{label}: {modules_checked} modules, {entries_checked} entry points written as MSL {}.{}",
        MSL_VERSION.0, MSL_VERSION.1
    );
    assert!(
        report.is_empty(),
        "{} of {} modules fail on {label}:{report}",
        results.len() - modules_checked,
        results.len()
    );
    (modules_checked, entries_checked)
}

#[test]
fn production_shaders_pass_on_a_bare_device() {
    let (modules, entries) = check_all("bare", bare(), false);
    assert!(modules > 60 && entries > 150, "{modules} modules, {entries} entry points");
}

#[test]
fn production_shaders_pass_on_metal() {
    let (modules, entries) = check_all("metal", metal(), false);
    assert!(modules > 60 && entries > 150, "{modules} modules, {entries} entry points");
}

/// The scene with one walk of the lamps on a legacy face, and with the two
/// a Mac keeps (`one_lamp_walk`): this set is checked on every system.
#[test]
fn the_scene_passes_on_metal_with_one_walk_of_the_lamps_and_with_two() {
    let scene = crate::renderer::scene_shader_source(metal(), ShaderPaths::ALL);
    let two = crate::two_lamp_walks(&scene);
    let one = two.replace(crate::TWO_LAMP_WALKS, crate::ONE_LAMP_WALK);
    assert!(one != two, "the scene lights its legacy faces with the lamps");
    for source in [one, two] {
        check(&source, capabilities(metal())).unwrap_or_else(|failures| panic!("{}", failures.join("\n")));
    }
}

#[test]
fn traced_shaders_pass_on_a_bare_device_with_ray_queries() {
    let (modules, entries) = check_all("bare with ray queries", bare_with_ray_queries(), true);
    assert!(modules >= 8 && entries >= 8, "{modules} modules, {entries} entry points");
}

#[test]
fn traced_shaders_pass_on_metal_with_ray_queries() {
    let (modules, entries) = check_all("metal with ray queries", metal_with_ray_queries(), true);
    assert!(modules >= 8 && entries >= 8, "{modules} modules, {entries} entry points");
}

/// The modules of the renderer are checked for the device they are built
/// for: the same features give the source and the capabilities, and the
/// Metal set has no early depth test, so nothing of it may remain in a
/// module built for it.
#[test]
fn modules_are_built_for_the_features_they_are_checked_with() {
    assert!(!metal().contains(Features::SHADER_EARLY_DEPTH_TEST));
    assert!(!capabilities(metal()).contains(naga::valid::Capabilities::EARLY_DEPTH_TEST));
    assert!(!capabilities(bare()).contains(naga::valid::Capabilities::EARLY_DEPTH_TEST));
    assert!(!capabilities(bare()).contains(naga::valid::Capabilities::DUAL_SOURCE_BLENDING));
    assert!(
        capabilities(metal()).contains(naga::valid::Capabilities::DUAL_SOURCE_BLENDING | naga::valid::Capabilities::SHADER_BARYCENTRICS)
    );
    assert!(capabilities(metal_with_ray_queries()).contains(naga::valid::Capabilities::RAY_QUERY));
    assert!(!capabilities(metal()).contains(naga::valid::Capabilities::RAY_QUERY));
    let early = crate::blend_exact::EARLY_TEST;
    let source = |features| crate::object_shader_source(features);
    assert!(
        source(early).contains("@early_depth_test"),
        "the attribute is what the Metal set must not carry"
    );
    assert!(!source(metal()).contains("@early_depth_test"));
    assert!(!source(bare()).contains("@early_depth_test"));
    let scene = |features| crate::renderer::scene_shader_source(features, ShaderPaths::ALL);
    assert!(scene(metal()).starts_with("enable dual_source_blending;"));
    assert!(!scene(bare()).contains("fs_blend_both"));
    assert!(scene(metal()).contains("fs_blend_both"));
}

/// Before and after of the capability gate: object.wgsl built for a device
/// with the early depth test (as Vulkan has it) is refused with the
/// capabilities of Metal, and accepted with those of a device that has it.
#[test]
fn an_early_depth_test_is_refused_with_the_capabilities_of_metal() {
    let src = format!(
        "{}\n{}\n{}",
        crate::common_shader(),
        crate::object_shader_source(crate::blend_exact::EARLY_TEST),
        crate::env_shader_source(crate::blend_exact::EARLY_TEST)
    );
    assert!(src.contains("@early_depth_test"));
    let refused = parse_and_validate(&src, capabilities(metal())).expect_err("Metal has no early depth test");
    assert!(refused.contains("validation"), "{refused}");
    assert!(refused.to_lowercase().contains("early"), "{refused}");
    let with_test = metal() | crate::blend_exact::EARLY_TEST;
    parse_and_validate(&src, capabilities(with_test)).expect("the same source with a device that has the early depth test");
}

/// The MSL step is live: a module that WGSL validates with the capabilities
/// of Metal and that only the MSL writer refuses. A fragment shader that
/// reads the triangle index (the stochastic transparency's index route)
/// validates on a device with `PRIMITIVE_INDEX`, and Metal's `primitive_id`
/// exists from MSL 2.3: written for 2.2 the writer refuses it, for the
/// version of the other MSL tests (2.4) it passes.
#[test]
fn a_module_only_the_msl_writer_refuses_is_caught() {
    let src = "
enable primitive_index;
override tint: f32 = 0.5;
@fragment
fn fs(@builtin(primitive_index) triangle: u32) -> @location(0) vec4<f32> {
    return vec4<f32>(f32(triangle & 255u) / 255.0, tint, 0.0, 1.0);
}
";
    let caps = capabilities(metal());
    parse_and_validate(src, caps).expect("the module is valid WGSL on Metal's capabilities");
    assert_eq!(check(src, caps), Ok(1), "MSL 2.4 writes it");
    let refused = check_for(src, caps, (2, 2)).expect_err("MSL 2.2 has no primitive_id");
    assert!(
        refused.iter().any(|f| f.contains("MSL") && f.contains("primitive_id")),
        "{refused:?}"
    );

    // and the overrides step is live: the writer refuses a module whose
    // overrides were not resolved
    let (module, info) = parse_and_validate(src, caps).expect("valid");
    let unresolved = naga::back::msl::write_string(
        &module,
        &info,
        &naga::back::msl::Options {
            lang_version: MSL_VERSION,
            ..Default::default()
        },
        &naga::back::msl::PipelineOptions {
            entry_point: Some((naga::ShaderStage::Fragment, "fs".to_owned())),
            ..Default::default()
        },
    );
    assert!(unresolved.is_err(), "an unresolved override must not reach the MSL writer");
}

/// Every file of `src/shaders` is part of a checked module.
#[test]
fn every_wgsl_file_is_in_a_checked_module() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
    let mut files = BTreeSet::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("the shader folder") {
            let path = entry.expect("a shader file").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "wgsl") {
                let relative = path.strip_prefix(&root).expect("under the shader folder");
                files.insert(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let covered: BTreeSet<String> = modules().iter().flat_map(|m| m.files.iter().map(|f| (*f).to_owned())).collect();
    let missing: Vec<&String> = files.difference(&covered).collect();
    let gone: Vec<&String> = covered.difference(&files).collect();
    assert!(
        missing.is_empty(),
        "shader files in no checked module (add them to modules()): {missing:?}"
    );
    assert!(gone.is_empty(), "modules() names files that do not exist: {gone:?}");
}

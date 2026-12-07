// Far terrain's surveys (far_survey.rs, Aurora's own): a square of land and
// what stands on it, straight from above, without light: the colour and the
// height. Appended to the scene's shaders.

struct SurveyOut {
    @location(0) color: vec4<f32>,
    @location(1) height: f32,
};

// x: how far over the ground (or the sea) this layer is cut (m), y: the
// water's height (m)
@group(3) @binding(0) var<uniform> survey: vec4<f32>;
// the ground's heights, of the same square
@group(3) @binding(1) var survey_ground: texture_2d<f32>;

@fragment
fn fs_survey_terrain(in: TerrainOut) -> SurveyOut {
    // (the colour before the light is left in g_albedo)
    let lit = terrain_color(in);
    var out: SurveyOut;
    // (alpha 0: a texture still loading, `rez_still_grey`)
    let rec = records[in.record];
    let grey = tex_loc.values[4u];
    let loading = tex_loc.values[rec.tex.x] == grey || tex_loc.values[rec.tex.y] == grey
        || tex_loc.values[rec.tex.z] == grey || tex_loc.values[rec.tex.w] == grey;
    out.color = vec4<f32>(select(g_albedo, vec3<f32>(0.0), lit != lit), select(1.0, 0.0, loading));
    out.height = in.world_pos.z;
    return out;
}

@fragment
fn fs_survey_terrain_pbr(in: TerrainPbrOut) -> SurveyOut {
    let dx = dpdx(in.region_pos);
    let dy = dpdy(in.region_pos);
    let blend_dx = dpdx(vec2<f32>(in.comp, in.blend_noise));
    let blend_dy = dpdy(vec2<f32>(in.comp, in.blend_noise));
    let m = terrain_material(in, dx, dy, blend_dx, blend_dy, false, lin_clamp);
    var out: SurveyOut;
    out.color = vec4<f32>(m.color.rgb, 1.0);
    out.height = in.world_pos.z;
    return out;
}

@fragment
fn fs_survey_object(in: VsOut) -> SurveyOut {
    let rec = records[in.record];
    // (seen from above a cut, the inside of a wall is as good as its outside)
    let m = eval_material(in, true);
    let base = max(textureLoad(survey_ground, vec2<i32>(in.clip.xy), 0).x, survey.y);
    var out: SurveyOut;
    let masked = (rec.flags.x & FLAG_ALPHA_MASK) != 0u && m.color.a < rec.params.w;
    if (!masked && in.world_pos.z <= base + survey.x) {
        out.color = vec4<f32>(m.color.rgb, select(1.0, 0.0, rez_still_grey(rec)));
        out.height = in.world_pos.z;
    } else {
        discard;
    }
    return out;
}

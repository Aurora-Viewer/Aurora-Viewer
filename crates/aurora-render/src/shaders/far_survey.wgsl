// Far terrain's surveys (far_survey.rs, Aurora's own): a square of land and
// what stands on it, straight from above, without light: the colour and the
// height. Appended to the scene's shaders.

struct SurveyOut {
    @location(0) color: vec4<f32>,
    @location(1) height: f32,
};

// x: how far over the ground (or the sea) this layer is cut (m), y: the
// water's height (m). A floor of the sky (`Survey::slab`): w over 0, how far
// over the ground the ground's own picture goes (m); x is then the height the
// layer is cut at (m), and z the floor's bottom (m)
@group(3) @binding(0) var<uniform> survey: vec4<f32>;

// The highest a layer shows at a place whose ground, or sea, is at `base`.
fn survey_top(base: f32) -> f32 {
    return select(base + survey.x, survey.x, survey.w > 0.0);
}

// What a layer shows stands over this: a floor of the sky starts at its
// bottom, or where the ground's picture ends if that is higher.
fn survey_floor(base: f32) -> f32 {
    return select(-1.0e9, max(survey.z, base + survey.w), survey.w > 0.0);
}
// the ground's heights, of the same square
@group(3) @binding(1) var survey_ground: texture_2d<f32>;
// the cut's own heights, what stands in it (the see-through pass only)
@group(3) @binding(2) var survey_below: texture_2d<f32>;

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
    // (a blended face, a road's or a decal's, where it is at least half
    // opaque: glass, blended metal and what is see-through stay out, for
    // `fs_survey_see_through`)
    let masked = ((rec.flags.x & FLAG_ALPHA_MASK) != 0u && m.color.a < rec.params.w)
        || ((rec.flags.x & FLAG_ALPHA_BLEND) != 0u && (m.color.a < 0.5 || survey_sheen(rec, m)));
    if (!masked && in.world_pos.z <= survey_top(base) && in.world_pos.z > survey_floor(base)) {
        out.color = vec4<f32>(m.color.rgb, select(1.0, 0.0, rez_still_grey(rec)));
        out.height = in.world_pos.z;
    } else {
        discard;
    }
    return out;
}

// A blended metallic face (a lake's water or glass made with a glTF
// material): in the world it shows mostly what it reflects, the sky above
// it, its base colour only tinting it.
fn survey_sheen(rec: DrawRecord, m: Material) -> bool {
    return (rec.flags.x & FLAG_ALPHA_BLEND) != 0u && m.metallic >= 0.5;
}

// The sky a blended metal face reflects seen from straight above, a fixed
// midday blue (linear), not the sky of the moment: a picture is kept for
// days, and one made at night would keep a black lake.
const SURVEY_SKY: vec3<f32> = vec3<f32>(0.42, 0.72, 1.2);

// A cut's see-through faces (a lake's water, glass): the part of a blended
// face less than half opaque, which `fs_survey_object` leaves out, and
// blended metal however opaque (`survey_sheen`, tinted by the sky it
// reflects), over what stands in the cut. Alpha its opacity, never a whole 1
// (254 at most once stored): 1 is a texture still loading. Under 5 % opaque
// (an invisible prim) stays out. Back faces too, as `fs_survey_object`: a
// cut opens what it goes through (a glass dome cut under its top shows its
// lower half from inside), where the world's blend pass, which only ever
// sees a whole object, leaves a single-sided face's back out.
@fragment
fn fs_survey_see_through(in: VsOut) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let m = eval_material(in, true);
    let pixel = vec2<i32>(in.clip.xy);
    let ground = textureLoad(survey_ground, pixel, 0).x;
    let base = max(ground, survey.y);
    let below = textureLoad(survey_below, pixel, 0).x;
    let grey = rez_still_grey(rec);
    let sheen = survey_sheen(rec, m);
    let faint = m.color.a < 0.05 || (m.color.a >= 0.5 && !sheen);
    if ((rec.flags.x & FLAG_ALPHA_BLEND) == 0u || (faint && !grey)
        || in.world_pos.z > survey_top(base) || in.world_pos.z <= survey_floor(base)
        || in.world_pos.z <= below || in.world_pos.z < ground) {
        discard;
    }
    let rgb = mix(m.color.rgb, m.color.rgb * SURVEY_SKY, select(0.0, m.metallic, sheen));
    return vec4<f32>(rgb, select(min(m.color.a, 1.0) * (254.0 / 255.0), 1.0, grey));
}

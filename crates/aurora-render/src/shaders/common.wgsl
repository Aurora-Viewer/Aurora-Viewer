// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/deferredUtil.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     Copyright (c) 2018 Sascha Willems
//     originally LGPL 2.1 only, with parts under the MIT licence
//   newview/app_settings/shaders/class2/deferred/alphaF.glsl,
//   newview/app_settings/shaders/class1/deferred/aoUtil.glsl,
//   newview/app_settings/shaders/class1/windlight/atmosphericsFuncs.glsl,
//   newview/app_settings/shaders/class1/deferred/cloudsF.glsl,
//   newview/app_settings/shaders/class1/deferred/cloudsV.glsl,
//   newview/app_settings/shaders/class3/deferred/hazeF.glsl,
//   newview/lldrawpoolwaterexclusion.cpp, newview/lldrawpoolwaterexclusion.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llreflectionmapmanager.cpp, newview/llreflectionmapmanager.h,
//   newview/llsettingsvo.cpp, newview/llsettingsvo.h,
//   llinventory/llsettingswater.cpp, llinventory/llsettingswater.h,
//   llmath/llvolume.cpp, llmath/llvolume.h, newview/llvowlsky.cpp,
//   newview/llvowlsky.h,
//   newview/app_settings/shaders/class3/deferred/materialF.glsl,
//   newview/app_settings/shaders/class3/deferred/multiPointLightF.glsl,
//   newview/app_settings/shaders/class2/deferred/pbralphaF.glsl,
//   newview/app_settings/shaders/class1/deferred/pbropaqueF.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowAlphaMaskF.glsl,
//   newview/app_settings/shaders/class1/deferred/shadowUtil.glsl,
//   newview/app_settings/shaders/class1/deferred/skyF.glsl,
//   newview/app_settings/shaders/class1/deferred/skyV.glsl,
//   newview/app_settings/shaders/class3/deferred/softenLightF.glsl,
//   newview/app_settings/shaders/class3/deferred/spotLightF.glsl,
//   newview/app_settings/shaders/class3/environment/waterF.glsl,
//   newview/app_settings/shaders/class1/environment/waterFogF.glsl
//     Copyright (C) 2005-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   boxIntersect in newview/app_settings/shaders/class3/deferred/
//   reflectionProbeF.glsl, from seblagarde.wordpress.com
//     by Sebastien Lagarde (parallax-corrected cubemaps)
//     no licence stated
//   sphereIntersect in the same file, from scratchapixel.com
//     by Scratchapixel (ray-sphere intersection)
//     no licence stated
//   llimagej2coj/llimagej2coj.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// Parts of this shader are taken, through Firestorm's shaders, from Sascha
// Willems' Vulkan glTF reference implementation
// (https://github.com/SaschaWillems/Vulkan-glTF-PBR), MIT License:
//
// Copyright (c) 2018 Sascha Willems
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

// The intersection of spherical caps, the cone specular occlusion and the
// geometric specular anti-aliasing below follow Google's Filament
// (https://github.com/google/filament), rewritten in WGSL.
// Copyright (C) 2018 The Android Open Source Project.
// Licensed under the Apache License, Version 2.0 (the "License"); you may not
// use these parts except in compliance with the License. You may obtain a copy
// of the License at http://www.apache.org/licenses/LICENSE-2.0 (the text is
// also in THIRD-PARTY-LICENSES.md). Unless required by applicable law or agreed
// to in writing, software distributed under the License is distributed on an
// "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express
// or implied. See the License for the specific language governing permissions
// and limitations under the License.

enable wgpu_binding_array;

// Shared declarations for Aurora Viewer shaders.
//
// The atmospheric sky and water fog functions are ports of the Second Life
// viewer shaders (skyV.glsl, cloudsV/F.glsl, waterFogF.glsl), Copyright (C)
// Linden Research, Inc., LGPL 2.1.

const MAX_LIGHTS: u32 = 64u;
const CASCADES: u32 = 3u;
const PI: f32 = 3.14159265359;

struct Light {
    pos_radius: vec4<f32>,   // xyz position, w radius
    color_falloff: vec4<f32>, // rgb linear color * intensity, w falloff
};

// Projector of a light with a texture (types.rs `Projector`).
struct ProjectorLight {
    matrix: mat4x4<f32>,     // world to the projected texture
    origin: vec4<f32>,       // apex of the frustum, w focus
    dir: vec4<f32>,          // direction, w depth of the frustum
    params: vec4<f32>,       // x near distance, y ambiance, z the light's radius (0: no size)
    tex: vec4<u32>,          // x texture slot, y its shadow map plus one (0: none)
};

struct Frame {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // view-projection for positions relative to `eye` (object vertices)
    eye_view_proj: mat4x4<f32>,
    // inverse of the projection by the view's rotation alone: directions
    // from the camera, with no region position to round (sky)
    inv_view_proj_rot: mat4x4<f32>,
    eye: vec4<f32>,             // xyz: at or near the camera
    camera_pos: vec4<f32>,      // xyz, w = time (s)
    sun_dir: vec4<f32>,         // xyz towards the light, w = sun visible (0..1)
    sun_color: vec4<f32>,       // rgb radiance
    sky_zenith: vec4<f32>,      // ambient from above
    sky_horizon: vec4<f32>,     // ambient from the horizon
    ground_color: vec4<f32>,    // ambient from below
    fog: vec4<f32>,             // rgb color, w density
    params: vec4<f32>,          // x exposure, y water height, z shadows enabled, w light count
    cascade_splits: vec4<f32>,  // view-space distances
    screen: vec4<f32>,          // width, height, 1/w, 1/h
    misc: vec4<f32>,            // x ssao, y ssr, z water reflection texture, w reflection pass (2: mirrored)
    clip_plane: vec4<f32>,      // reflection passes: keep dot(n, p) + w >= 0
    cam_right: vec4<f32>,       // camera right axis, w 1 when the distant rain is drawn (env.wgsl `rain_far_drawn`)
    cam_up: vec4<f32>,          // camera up axis, camera-local macro waterline
    water_fog: vec4<f32>,       // linear fog color, w density (kd)
    water_params: vec4<f32>,    // x ks, y fresnel scale, z fresnel offset, w blur multiplier
    water_waves: vec4<f32>,     // wave1 dir xy, wave2 dir xy
    water_normal: vec4<f32>,    // normal scale xyz, w underwater fog density
    water_air_vp: mat4x4<f32>,
    water_air_inv_vp: mat4x4<f32>,
    water_air: vec4<f32>,       // x: exterior capture available, y: water rendering type hidden, z: the water's height past water_void
    water_void: vec4<f32>,      // the connected regions' water (min x, min y, max x, max y), past it water_air.z
    mirror_plane: vec4<f32>,    // n.xyz, d (0 normal = no mirror)
    mirror_box: mat4x4<f32>,    // world -> mirror probe box ([-0.5, 0.5]^3)
    mirror_view_proj: mat4x4<f32>, // the mirror pass's camera (mirror_tex)
    // EEP sky (legacy haze model)
    sky_light: vec4<f32>,       // light norm xyz (z >= -0.1), sun/moon glow factor
    sky_sunlight: vec4<f32>,    // sunlight rgb, cloud shadow
    sky_ambient: vec4<f32>,     // ambient rgb, density multiplier
    sky_blue_horizon: vec4<f32>,// rgb, haze horizon
    sky_blue_density: vec4<f32>,// rgb, haze density
    sky_glow: vec4<f32>,        // glow xyz, max_y
    sky_cloud_color: vec4<f32>, // rgb, cloud scale
    sky_cloud_pd1: vec4<f32>,   // cloud pos/density 1, w cloud variance
    sky_cloud_pd2: vec4<f32>,   // cloud pos/density 2, w hdr scale
    sky_sun: vec4<f32>,         // true sun dir, sun scale
    sky_moon: vec4<f32>,        // moon dir, moon scale
    sky_misc: vec4<f32>,        // dome offset, dome radius, moon brightness, star brightness
    tex_slots: vec4<u32>,       // cloud, sun, moon, water normal map
    sky_ll: vec4<f32>,          // x classic sky (1 = no reflection probe ambiance), y distance multiplier, z 1 = PBR materials' occlusion applied, w 1 = specular occlusion from GTAO's bent normal (in ao_tex.gba)
    sky_obj_light: vec4<f32>,   // rgb sun / moon color lighting objects (mSunDiffuse, max component <= 1), w colored sky ambient
    // (w: `traced_ambient`)
    sky_optics: vec4<f32>,      // x moisture level (rainbow), y droplet radius, z ice level (22Â° halo)
    sky_optics_tex: vec4<u32>,  // x rainbow texture slot, y halo texture slot (0: none)
    // night sky (stars.rs StarFrame): region directions of the catalogue's
    // axes; w: catalogue (-1 none), Milky Way strength, 0
    sky_stars: array<vec4<f32>, 3>,
    sky_star_pass: vec4<f32>,   // this pass's target: width, height, 1/w, 1/h (0: frame.screen)
    studio_aurora: array<vec4<f32>, 4>, // navy/enabled, teal/yaw, violet/time, indigo/white reveal
    anim_clock: vec4<u32>,      // effects clock (rez, portals): x ms (wrapping), y sub-ms fraction (f32 bits); zw the same for texture animations (held while the world is frozen)
    selection_color: vec4<f32>, // selected-face overlay, from the UI palette
    // the poser's hovered part (`fs_part_mask`): bit j of the skeleton's
    // palette joint j, 256 joints in two vectors (word j >> 5)
    part_joints: array<vec4<u32>, 2>,
    // Eight four-bit part classes per word, summed before interpolation.
    part_classes: array<vec4<u32>, 8>,
    rez_gradient: array<vec4<f32>, 3>, // rez effect: the brand gradient (linear rgb), edge to trail; [0].w its look
    cascade_vp: array<mat4x4<f32>, 3>,
    lights: array<Light, 64>,
    // which of `lights` a fragment walks (light_tiles.rs, LightSets)
    // x, y: columns and rows per pixel; with `light_list`, z: how many lights
    // it holds, w: how many of them may light a fragment one by one (0: all),
    // below zero where the rest are left out
    light_grid: vec4<f32>,
    // xyz: camera forward axis (fragment depth); with `light_list`, w: how many
    // of its first lights are the photo mode's (`highlight_most` in object.wgsl)
    light_forward: vec4<f32>,
    light_mode: vec4<u32>,      // x: 1 = the list narrowed by the sets below, 2 = the lights of `light_list` in their place, y: 1 = checked, z: the view shown instead of the image (debug_view: 1 shadows, 2 ambient occlusion), w: how the probes are walked (PROBE_WALK_*)
    // lights that cover each screen column, each screen row and each slice
    // of depth: two sets per element, each its low then its high 32 lights
    light_columns: array<vec4<u32>, 16>,
    light_rows: array<vec4<u32>, 16>,
    light_slices: array<vec4<u32>, 16>,
    // projector of light i, for the lights whose bit is set in
    // `light_projectors` (x: lights 0..31, y: lights 32..63; zw: `metal_and_left`)
    projectors: array<ProjectorLight, 64>,
    light_projectors: vec4<u32>,
    // the share of its shadow light i casts in the traced share, four to an
    // element (lamp_casters.rs); read with LOCAL_TRACED only
    light_casts: array<vec4<f32>, 16>,
    // shadow maps of the projectors within the configured budget: world to the
    // clip space of each, its light (-1: none), and what it leaves unlit
    // of its shadows (1 - fade)
    spot_vp: array<mat4x4<f32>, 16>,
    spot_lights: array<vec4<i32>, 4>,
    spot_fade: array<vec4<f32>, 4>,
    contact: vec4<f32>,         // x: 1 = the contact shadows' mask is read (main view), y: 1 = blended faces opaque to the eye cast it
    features: vec4<u32>,        // x: FEATURE_* bits, in every pass (main view, reflections, probes); y: the rain's shelter map + 1 (0: none); z: FEATURE_FACE_SELECT_SLOT; w: 1 where the volumetric clouds replace the Legacy layer (main view)
    // Motion vectors (main view; zero in the other passes), without the TAA
    // jitter: this frame's view-projection for positions relative to `eye`,
    // the last frame's for the same positions, and this frame's clip space
    // to the last frame's (a point the depth places, where nothing drew).
    motion_vp: mat4x4<f32>,
    motion_prev_vp: mat4x4<f32>,
    motion_reproj: mat4x4<f32>,
    rain: vec4<f32>,            // rain prototype: x how hard it rains (0..1)
    rain_wet: vec4<f32>,        // wetness memory: corner xy, size z (0: none), w the rain that wetted
    rain_wet_step: vec4<f32>,   // last corner xy, z time since (s, < 0: none), w soak of a new place
    rain_look: vec4<f32>,       // x puddles (0/1), y how far the wet ground is drawn (m), z quality (0 low, 1 medium, 2 high), w snow (0/1)
    rain_wind: vec4<f32>,       // xy how far the wind carried the drops (m), zw the wind now (m/s)
    snow_cover: vec4<f32>,      // x how hard it snows, y the snow's depth on a new place, z flags (1 rain melts it, 2 the puddles may freeze, 4 deep snow, 8 lying snow hidden), w the detail texture's slot (0: none)
    snow_trail: vec4<f32>,      // footprints: corner xy, size z (0: none), w how many stamps
    snow_trail_step: vec4<f32>, // xy my avatar (the footprints' and deep snow's centre), zw unused
    snow_stamps: array<vec4<f32>, 16>, // feet set down: x, y, heading (rad), half length (m)
    lightning: vec4<f32>,       // the lightning's glow: xy the way to it, z its height (sine), w how bright
    aurora: vec4<f32>,          // the aurora: x how bright (0: none), y its heading (rad, clockwise from north), z its foot's height (0..1), w colours (0 green, 1 violet, 2 red)
    photo: vec4<f32>,           // the main view of a photo tile: its part of the photo (left, top, width, height); zero otherwise
    tex_lod: vec4<f32>,         // x: the material textures' mip bias (FSR drawing the world smaller than the window, fsr.rs mip_bias); 0 otherwise. y: 1 = the objects fade at the draw distance (object.wgsl edge_gone; main view). zw: this frame's anti-aliasing jitter in pixels, x right and y down (frame_jitter)
    soft: vec4<f32>,            // x: 1 = the soft shadows' mask is read (main view), y: share of the light the sun's shadows let through (1 - intensity), z: projectors' light size in metres (0: the 5-tap filter), main view only; w: skip Ignore Object in the narrowed pick view
    snow_stamp_z: array<vec4<f32>, 4>, // the soles' heights of snow_stamps (m), four to a vec4
    snow_far: vec4<f32>,        // x how far the snow lying is drawn (m), whatever falls (while it snows and while it melts); y the rough snow texture's slot (0: none); zw the corner of deep snow's base map (snow_base)
    curvature: vec4<f32>,       // planet curvature (apply_curvature): xy the main camera (region m), z 1 / 2R (0: flat), w the clouds' share of the ambient (the probes' irradiance capture alone, probes.rs `cloud_ambient`; 0 elsewhere)
    // Aurora Weather's fog (fog.rs frame_terms; weather_fog): [0] x extinction
    // at the ground (1/m), y the height it thins over (m), z the ground level
    // away from the volume (m), w the share left high up; [1] rgb its colour
    // (the light it scatters), w the scattering's lean (Henyey-Greenstein g);
    // [2] x the volume's nearest depth, y its farthest (m), z its slices, w
    // FOG_MODE_*; [3] x 1 / ln(far / near), yzw the camera's axis (depths);
    // [4] the flow grid's corner (xyz, m) and a cell's side (w; 0: none),
    // [5] its cells (main view); [6] the ground map's corner (xy, m) and
    // side (z; 0: none)
    fog_look: array<vec4<f32>, 7>,
    // Aurora Weather's tint (types.rs WeatherTint::uniform): [0] the rain's
    // linear colour and opacity (0..2), [1] the snow's, [2] x the liquid's
    // thickness, y the gust (0 lulls, 1 gusts), z 1 when set (0: no tint);
    // [3] x how fast what falls falls, y how far flakes swing (scales), z
    // how much of what falls the camera sees (`fall_seen`, set with or
    // without a tint)
    weather_tint: array<vec4<f32>, 4>,
    // Aurora Weather's debris pictures (bindless slots, 0 none): [0..2] the
    // leaves', [2..4] the paper's (debris.wgsl)
    debris_pictures: array<vec4<u32>, 4>,
    // The footprints' map's depths (renderer.rs SnowTrail::base_uniform): x
    // the snow fallen they are kept at, y the factor the snow fallen since
    // scales them by (env.wgsl `snow_pressed`, `snow_bank`…); zw unused
    snow_trail_base: vec4<f32>,
    // The map carried over (env.wgsl `fs_snow_trail_carry`): xy the texel
    // offset to the map before, z the factor its depths are scaled by
    snow_trail_carry: vec4<f32>,
    // The sand snakes' wind frame (types.rs WindFrame, RainLook::wind_frame;
    // env.wgsl `sand_snakes`): xy its offset (m), z how far they have run
    // along it (m), w the angle of the wind's steady way (rad)
    wind_frame: vec4<f32>,
    // rt_hit_light.rs sky_air: sun, ambient, combined density (before
    // distance scaling), air and directional light.
    sky_air: array<vec4<f32>, 5>,
};

// How fast what falls falls, and how far flakes swing (1: as before).
fn fall_speed_scale() -> f32 {
    if (frame.weather_tint[2].z < 0.5) { return 1.0; }
    return frame.weather_tint[3].x;
}
fn flutter_scale() -> f32 {
    if (frame.weather_tint[2].z < 0.5) { return 1.0; }
    return frame.weather_tint[3].y;
}

// How much of what falls the camera sees (types.rs `RainLook::fall_seen`):
// 1 near my avatar, 0 far above it or far away.
fn fall_seen() -> f32 {
    return frame.weather_tint[3].z;
}

// The rain's colour and opacity: white and 1 when no tint is set.
fn rain_tint() -> vec4<f32> {
    if (frame.weather_tint[2].z < 0.5) { return vec4<f32>(1.0); }
    return frame.weather_tint[0];
}

// The snow's colour and opacity: white and 1 when no tint is set.
fn snow_tint() -> vec4<f32> {
    if (frame.weather_tint[2].z < 0.5) { return vec4<f32>(1.0); }
    return frame.weather_tint[1];
}

// How thick the rain's liquid is: 0 (clear water) when no tint is set.
fn liquid_thickness() -> f32 {
    return frame.weather_tint[2].x;
}

// Where the wind stands between its lulls (0) and its gusts (1).
fn weather_gust() -> f32 {
    return frame.weather_tint[2].y;
}

// How much sand blows (the debris' sand, 0..1): its drifts and snakes.
fn sand_level() -> f32 {
    return frame.weather_tint[2].w;
}

// Sand's colour (linear), its streaks, drifts and snakes alike.
const SAND_COLOUR: vec3<f32> = vec3<f32>(0.62, 0.49, 0.32);

// frame.features.x: "HDR and Emissive" off, the Legacy Viewer's G-buffer has
// no emissive target (RenderEnableEmissiveBuffer, HAS_EMISSIVE): the PBR
// faces it draws deferred (opaque, alpha-masked, terrain) lose their
// emissive; blended and HUD faces keep it (pbralphaF, pbropaqueF IS_HUD)
const FEATURE_NO_EMISSIVE: u32 = 1u;

// frame.features.x: a temporal anti-aliasing blends the frames (TAA, FSR,
// DLSS): a dither may change from one frame to the next, its history makes
// a fade of it (object.wgsl `lod_fade_clip`)
const FEATURE_TEMPORAL_AA: u32 = 2u;

// frame.features.z: the slot of the face-select pattern's texture (0: the
// procedural stand-in), see FEATURE_FACE_SELECT_SLOT in renderer.rs
const FEATURE_FACE_SELECT_SLOT: u32 = 2u;

fn deferred_emissive_off() -> bool {
    return (frame_features_x() & FEATURE_NO_EMISSIVE) != 0u;
}

// True only in pipeline_fold::diffuse_source, for the two transparent
// fragment entries on dry faces with a colour texture alone. Under a sky
// with probe ambiance they take irradiance, never probe radiance.
const BLEND_DIFFUSE: bool = false;

// ------------------------------------------- the frame's switches, folded
//
// What a frame turns on or off (which shadows, which ambient occlusion, the
// probes' walk, a reflection pass or not...) reaches the shaders as uniforms:
// a pipeline compiled once tests them at every fragment. A driver that folds
// them in by itself shades the same fragments faster (NVIDIA's does, for a
// while, when it chooses to: the two speeds of #5563). pipeline_fold.rs
// compiles the main view's scene pipelines again with the frame's switches as
// constants of their fragment stage: FOLD_FRAME says so, and the accessors
// below then give those constants in the place of the uniform's fields.
// Every other pipeline, and every vertex stage, reads the uniform: the lines
// below are constants here, and the scene's module alone declares them
// `override` (pipeline_fold::overridable).
//
// Only switches are folded, never a value that slides (sky_ll.y, soft.y,
// soft.z): a set of pipelines is compiled per combination of them. The
// scene's shaders read these fields through the accessors only (a test of
// pipeline_fold.rs fails on a direct read).
const FOLD_FRAME: bool = false;
const FOLD_BLEND_POINTS: bool = false;
const FOLD_LIGHT_MODE_W: u32 = 0u;
const FOLD_SKY_LL_X: f32 = 0.0;
const FOLD_SKY_LL_Z: f32 = 0.0;
const FOLD_SKY_LL_W: f32 = 0.0;
const FOLD_CONTACT_X: f32 = 0.0;
const FOLD_CONTACT_Y: f32 = 0.0;
const FOLD_CONTACT_Z: f32 = 0.0;
const FOLD_MISC_X: f32 = 0.0;
const FOLD_MISC_Y: f32 = 0.0;
const FOLD_MISC_Z: f32 = 0.0;
const FOLD_MISC_W: f32 = 0.0;
const FOLD_SOFT_X: f32 = 0.0;
const FOLD_SOFT_W: f32 = 0.0;
const FOLD_WATER_AIR_X: f32 = 0.0;
const FOLD_WATER_AIR_Y: f32 = 0.0;
const FOLD_MORE: u32 = 0u;
const FOLD_LIGHT_MODE_Y: u32 = 0u;
const FOLD_LIGHT_MODE_Z: u32 = 0u;
const FOLD_PARAMS_Z: f32 = 0.0;
const FOLD_FEATURES_X: u32 = 0u;
const FOLD_FEATURES_Y: u32 = 0u;
const FOLD_FOG_MODE: f32 = 0.0;
const FOLD_SKY_OBJ_LIGHT_W: f32 = 0.0;
const FOLD_TEX_LOD_X: f32 = 0.0;
const FOLD_MIRROR_UNSET: u32 = 0u;
const FOLD_PROBES_ENABLED: u32 = 0u;
// No water or snow marked in any of this frame's joint palettes.
const FOLD_AVATAR_NO_WATER: bool = false;
const FOLD_AVATAR_NO_SNOW: bool = false;
// The water's own, in its sets alone (pipeline_fold.rs `WaterSwitches`): the
// eye is over the water, and no rain falls on it. Off, the uniforms are read.
const FOLD_WATER_ABOVE: bool = false;
const FOLD_WATER_DRY: bool = false;
// Whether the pipeline may draw blended faces (true in generic and blended
// folded pipelines; false in folded opaque/masked/terrain pipelines so
// shader_prune drops translucent receiver, layer-direct and CSM fallback paths).
// Keep snow out of the folded solid pipelines. snow_cover_unfogged sets
// screen_share and contact_share to zero so flat snow does not inherit
// ambient occlusion and contact shadows from the ground underneath.
const FOLD_BLEND_SHADE: bool = true;

fn frame_light_mode_w() -> u32 {
    if (FOLD_FRAME) { return FOLD_LIGHT_MODE_W; }
    return frame.light_mode.w;
}

fn frame_sky_ll() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(FOLD_SKY_LL_X, frame.sky_ll.y, FOLD_SKY_LL_Z, FOLD_SKY_LL_W); }
    return frame.sky_ll;
}

fn frame_contact() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(FOLD_CONTACT_X, FOLD_CONTACT_Y, FOLD_CONTACT_Z, frame.contact.w); }
    return frame.contact;
}

fn frame_misc() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(FOLD_MISC_X, FOLD_MISC_Y, FOLD_MISC_Z, FOLD_MISC_W); }
    return frame.misc;
}

fn frame_soft() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(FOLD_SOFT_X, frame.soft.y, frame.soft.z, FOLD_SOFT_W); }
    return frame.soft;
}

// (a frame that draws a photo's tile is not folded: no tile here)
fn frame_photo() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(0.0); }
    return frame.photo;
}

// (a studio/login frame is not folded: studio aurora and white reveal are off here)
fn frame_studio_sky_on() -> bool {
    if (FOLD_FRAME) { return false; }
    return frame.studio_aurora[0].w > 0.0;
}

fn frame_studio_white() -> f32 {
    if (FOLD_FRAME) { return 0.0; }
    return frame.studio_aurora[3].w;
}

fn frame_water_air() -> vec4<f32> {
    if (FOLD_FRAME) { return vec4<f32>(FOLD_WATER_AIR_X, FOLD_WATER_AIR_Y, frame.water_air.z, frame.water_air.w); }
    return frame.water_air;
}

// ----------------------------------- more of the frame's switches, folded
//
// The switches the first folding left as uniforms, in groups (MORE_*): a
// folded pipeline takes the groups of FOLD_MORE as constants and reads the
// others, so that each group can be measured on its own and against the
// first folding alone (AURORA_PIPELINE_FOLD_MORE, pipeline_fold.rs `More`).
// As above, each constant holds the very value the uniform has that frame.
//
// Three switches stay uniforms on purpose. Folded, each made the exact
// blend order's `blend once` slower, and the opaque faces no faster than
// the rest does (RTX 3090, 12 white shells seen from inside, each against
// the first folding alone in one session, pipeline_fold.rs):
// - `light_mode.x`, the light list narrowed to the fragment's sets
//   (`light_walk`): +5 %;
// - `local_traced`'s test of `light_mode.z` (below): with the traced lights
//   off, +9 % with the whole word folded, -6 % with all of it but this test;
// - `water_fx.counts.z`, the water effects in use (`water_fx_on`): +12 %
//   with the effects off.
const MORE_MODES: u32 = 1u;     // light_mode.y, .z
const MORE_SHADOWS: u32 = 2u;   // params.z
const MORE_FEATURES: u32 = 4u;  // features.x, .y
const MORE_FOG: u32 = 8u;       // fog_look[2].w
const MORE_VALUES: u32 = 16u;   // sky_obj_light.w, tex_lod.x
const MORE_MIRROR: u32 = 32u;   // whether mirror_plane holds a mirror
const MORE_PROBES: u32 = 64u;   // probe_set.enabled

fn frame_light_mode_y() -> u32 {
    if ((FOLD_MORE & MORE_MODES) != 0u) { return FOLD_LIGHT_MODE_Y; }
    return frame.light_mode.y;
}

fn frame_light_mode_z() -> u32 {
    if ((FOLD_MORE & MORE_MODES) != 0u) { return FOLD_LIGHT_MODE_Z; }
    return frame.light_mode.z;
}

// `light_mode.z` as the uniform has it, in a folded pipeline too: for
// `local_traced` alone (above).
fn frame_light_mode_z_uniform() -> u32 {
    return frame.light_mode.z;
}

// (the sun's shadows are drawn)
fn frame_params_z() -> f32 {
    if ((FOLD_MORE & MORE_SHADOWS) != 0u) { return FOLD_PARAMS_Z; }
    return frame.params.z;
}

fn frame_features_x() -> u32 {
    if ((FOLD_MORE & MORE_FEATURES) != 0u) { return FOLD_FEATURES_X; }
    return frame.features.x;
}

fn frame_features_y() -> u32 {
    if ((FOLD_MORE & MORE_FEATURES) != 0u) { return FOLD_FEATURES_Y; }
    return frame.features.y;
}

// (Aurora Weather's fog: FOG_MODE_*)
fn frame_fog_mode() -> f32 {
    if ((FOLD_MORE & MORE_FOG) != 0u) { return FOLD_FOG_MODE; }
    return frame.fog_look[2].w;
}

fn frame_sky_obj_light_w() -> f32 {
    if ((FOLD_MORE & MORE_VALUES) != 0u) { return FOLD_SKY_OBJ_LIGHT_W; }
    return frame.sky_obj_light.w;
}

// This frame's anti-aliasing jitter in pixels (x right, y down): where it
// moved the image. What a pixel's centre shows this frame is drawn that far
// from it without the jitter. Zero without a jittered anti-aliasing.
fn frame_jitter() -> vec2<f32> {
    return frame.tex_lod.zw;
}

// (the mip bias: 0 unless FSR draws the world smaller than the window)
fn frame_tex_lod_x() -> f32 {
    if ((FOLD_MORE & MORE_VALUES) != 0u) { return FOLD_TEX_LOD_X; }
    return frame.tex_lod.x;
}

// Whether the frame has no mirror (a zero normal). Folded only for a zero
// or a unit normal, where no rounding of the sum can tell otherwise.
fn frame_mirror_unset() -> bool {
    if ((FOLD_MORE & MORE_MIRROR) != 0u) { return FOLD_MIRROR_UNSET != 0u; }
    return dot(frame.mirror_plane.xyz, frame.mirror_plane.xyz) < 0.5;
}

fn probe_set_enabled() -> u32 {
    if ((FOLD_MORE & MORE_PROBES) != 0u) { return FOLD_PROBES_ENABLED; }
    return probe_set.enabled;
}

// ------------------------------------------------------ planet curvature
//
// Aurora's own, off by default (curvature.rs). Regions are flat, so open
// water runs out to eye level; on a planet of radius R it falls away under
// the camera by the sagitta d^2 / 2R of a horizontal distance d, and from
// 10 m up the sea ends ~11 km out, ~0.1 degrees under eye level, with the
// sky below it. (The exact drop R - sqrt(R^2 - d^2) differs by d^4 / 8R^3:
// about a millimetre at 40 km on the Earth.)
//
// The bend is a projection, not a change of the world: only positions
// going to clip space are lowered (world_clip, eye_clip, motion_clips), and
// world_from_depth raises what the depth gives back by the same amount.
// Lighting, shadows, fog, the waterline tests and every other use of a
// world position stay those of the flat region, as the simulator has it;
// the shadow maps, made in that flat world, need no bend of their own. The
// drop depends on x and y alone, so the inverse is exact.
//
// `c`: xy the main camera (the centre of the bend in every pass:
// reflections, mirrors and probes see the planet the camera stands on),
// z 1 / 2R, 0 for a flat world.
fn curvature_drop(p: vec2<f32>, c: vec4<f32>) -> f32 {
    let d = p - c.xy;
    return dot(d, d) * c.z;
}

fn apply_curvature(p: vec3<f32>, c: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(p.xy, p.z - curvature_drop(p.xy, c));
}

fn remove_curvature(p: vec3<f32>, c: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(p.xy, p.z + curvature_drop(p.xy, c));
}

// A position relative to the frame's eye (object vertices), bent: the
// distance is taken from the eye's offsets, so that no region coordinate
// is rounded on the way.
fn curve_eye(ep: vec4<f32>) -> vec4<f32> {
    let d = ep.xy + (frame.eye.xy - frame.curvature.xy);
    return vec4<f32>(ep.x, ep.y, ep.z - dot(d, d) * frame.curvature.z, ep.w);
}

// Clip position of a region position, on the curved planet.
fn world_clip(p: vec3<f32>) -> vec4<f32> {
    return frame.view_proj * vec4<f32>(apply_curvature(p, frame.curvature), 1.0);
}

struct DrawRecord {
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    emissive: vec4<f32>,      // rgb emissive, a glow
    uv_st: vec4<f32>,         // scale s, scale t, offset s, offset t
    params: vec4<f32>,        // x rotation, y metallic, z roughness, w alpha cutoff
    tex: vec4<u32>,           // base, normal, metallic-roughness, emissive
    flags: vec4<u32>,         // x low 16 flags / high 16 HUD zoom Ã—4096 (0 = 1), y palette base (anchored: anchor matrix), z skin binds, w texture animation mode | size x << 8 | size y << 16
    mat_uv: vec4<f32>,        // normal map: scale s, t, offset s, t
    spec_uv: vec4<f32>,       // legacy specular / PBR metallic-roughness map: scale s, t, offset s, t
    legacy: vec4<f32>,        // x normal rot, y spec / MR rot, z glossiness (PBR: emissive rot), w env intensity
    spec_color: vec4<f32>,    // legacy specular light color (PBR: emissive map scale s, t, offset s, t)
    anim: vec4<u32>,          // texture animation: time origin (ms), start, length, rate (f32 bits)
    anim_xf: vec4<f32>,       // texture animation: texture entry parts it leaves alone (tex_anim.rs)
    rez: vec4<u32>,           // rez effect: x start (anim clock ms), y mode | line's length (ms) << 8 | own look << 20, z bottom, w height (f32 bits)
    portal_clip: vec4<f32>,   // finite opening: center.xyz, diamond-coded entry normal
    identity: vec4<u32>,      // x: stable per-face OIT tie-break (types.rs `oit_tie`); y: prim scene index + 1 for selection outlines (0 is background); z marks (FOLIAGE_MARK); w spare
};

const FLAG_FULLBRIGHT: u32 = 1u;
const FLAG_PORTAL_CLIP: u32 = 16384u;
const FLAG_PORTAL_EFFECT: u32 = 32768u;
const FLAG_WORLD_BLEND_PICK: u32 = 2147483648u; // flags.w, above texture animation
const FLAG_OBJECT_MASK_PICK: u32 = 1073741824u; // flags.w, world/worn objects only
const FLAG_IGNORE_OBJECT_PICK: u32 = 134217728u; // flags.w bit 27, Ignore Object click action
// flags.w bits 24..26: layer rank of a rigged face (types.rs flags, object.wgsl eye_clip)
const LAYER_RANK_SHIFT: u32 = 24u;
const LAYER_RANK_MAX: u32 = 7u;
const LAYER_DEPTH_STEP: f32 = 9.5367431640625e-7; // 2^-20
// How far off its own surface a see-through face is tested, as a share of its
// distance, and the least cosine it is taken to be seen under (object.wgsl
// sheet_lead)
const SHEET_LEAD: f32 = 1.52587890625e-5; // 2^-16
const SHEET_EDGE: f32 = 0.01;
const SHEET_BENT_EDGE: f32 = 0.25; // for normals that may not be the surface's
const FLAG_STUDIO_STAGE: u32 = 536870912u; // flags.w bit 29, local scenery, not the avatar reveal
const FLAG_PICK_IGNORES_ALPHA: u32 = 268435456u; // flags.w bit 28, Alt-focus keeps clear texels (emissive mask mode)
const FOLIAGE_MARK: u32 = 1u; // identity.z bit 0, Aurora Weather's foliage (fs_canopy)
const OWN_NORMALS_MARK: u32 = 524288u; // identity.z bit 19, the normals are the face's surface's (sheet_lead)
const PORTAL_HALF_WIDTH: f32 = 1.0;
const PORTAL_HALF_HEIGHT: f32 = 1.5;
const PORTAL_SURFACE_SCALE: f32 = 1.16;
const FLAG_ALPHA_MASK: u32 = 2u;
const FLAG_ALPHA_BLEND: u32 = 4u;
const FLAG_PBR: u32 = 8u;
const FLAG_HIGHLIGHT: u32 = 16u;
const FLAG_PLANAR: u32 = 32u;
const FLAG_TERRAIN: u32 = 64u;
const FLAG_SKINNED: u32 = 128u;
const FLAG_LEGACY_MAT: u32 = 256u;
const FLAG_EMISSIVE_MASK: u32 = 512u;
const FLAG_TEX_ANIM: u32 = 1024u;
// Added to the x of the prepass's encoded normal (in 0..1, object.wgsl
// depth_normal) where FSR's history cannot follow the surface, a running
// texture animation: FSR's transparency and composition mask
// (fsr/reactivity.wgsl); GTAO's oct_decode takes it off.
const NORMAL_COMPOSITION: f32 = 2.0;
const FLAG_DOUBLE_SIDED: u32 = 2048u;
// placed by the GPU: model relative to the anchor matrix palettes[flags.y]
// (worn objects); skinned: skeleton placed by its own anchor
const FLAG_ANCHORED: u32 = 4096u;
const FLAG_LIP_SYNC: u32 = 8192u;
// a skeleton's own anchor (skeleton space to world), from its first joint
const SKELETON_ANCHOR: u32 = 208u;
// the weights of a skeleton's live morphs, after its anchors (object.wgsl)
const LIVE_MORPH_WEIGHTS: u32 = 256u;
// the block of the snow on an avatar (object.wgsl avatar_snow), its
// regions, and the entries per skeleton (types.rs AVATAR_SNOW,
// AVATAR_SNOW_REGIONS, PALETTE_STRIDE)
const AVATAR_SNOW: u32 = 260u;
const AVATAR_SNOW_REGIONS: u32 = 26u;
// its header written by the viewer with this as its last element (types.rs
// AVATAR_SNOW_MARK): anything else there is no snow
const AVATAR_SNOW_MARK: f32 = -2.0;
// enhanced water on the avatar, the entry after the snow's block (types.rs
// AVATAR_WATER: its water line and its block of wet memory, object.wgsl
// avatar_water), marked as the snow's header
const AVATAR_WATER: u32 = 276u;
const PALETTE_STRIDE: u32 = 277u;

@group(0) @binding(0) var<uniform> frame: Frame;
// atlas of 2x2 tiles, cascade i in tile (i % 2, i / 2)
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var ao_tex: texture_2d<f32>;
@group(0) @binding(4) var lin_clamp: sampler;
// Reads the texels as they are: the sun's shadow map (shadow_plane.wgsl).
@group(0) @binding(48) var point_clamp: sampler;
@group(0) @binding(5) var water_refl_tex: texture_2d<f32>;
@group(0) @binding(6) var mirror_tex: texture_2d<f32>;
@group(0) @binding(7) var scene_tex: texture_2d<f32>;
@group(0) @binding(8) var depth_tex: texture_depth_2d;
// The solid surfaces of the depth the occlusion and the contact shadows
// were made from (renderer.rs, "solid depth"): the prepass and the blended
// texels solid to the eye, without those that are in that depth while
// their opacity still rises (blend_screen_share), which would find
// themselves here. Bound where the blended faces are drawn
// (`on_occlusion_surface`); a dummy elsewhere.
@group(0) @binding(29) var solid_depth: texture_depth_2d;
@group(0) @binding(20) var water_interface: texture_depth_2d;
@group(0) @binding(21) var water_air_color: texture_2d<f32>;
@group(0) @binding(22) var water_air_depth: texture_depth_2d;
// The depth of `water_refl_tex` (env.wgsl `water_mirror`)
@group(0) @binding(47) var water_refl_depth: texture_depth_2d;
@group(0) @binding(23) var water_exclusion_mask: texture_2d<f32>;
// GTAO's screen-space indirect light (gtao.rs), when SCREEN_INDIRECT
@group(0) @binding(14) var il_tex: texture_2d<f32>;
// What the shading reads of the translucent layer before each traced pixel
// (rt_gi.wgsl `sky_layer_store`; `sky_at_layer`). In a reflection pass, how
// open the places the passes are drawn from are (`reflection_open`).
@group(0) @binding(32) var gi_open_tex: texture_2d<f32>;
// What each pixel's reflection sees of the place, at the screen's size
// (rt_gi.wgsl `cs_gi_filter`; `screen_open`).
@group(0) @binding(38) var gi_reflection_open_tex: texture_2d<f32>;

// Reflection probes (probes.rs, reflectionProbeF.glsl).
// The probes of the frame's list at most (probes::MAX_PROBES).
const MAX_PROBES: u32 = 256u;
// A set of probes: bit i of word i / 32 for probe i of the list
// (probes::ProbeSets; the lights' sets hold 64 and are two words).
struct ProbeMask {
    w: array<u32, 8>,
};
struct Probe {
    center_radius: vec4<f32>,
    // x ambiance scale, y radiance scale, z fade in, w kind (0 auto, 1 sphere, -1 box)
    params: vec4<f32>,
    slot: vec4<u32>,
    box_inv: mat4x4<f32>,
};
struct ProbeSet {
    count: u32,
    max_lod: f32,
    enabled: u32,
    _pad: u32,
    // the box probes, which sample_probes_pair looks through first
    boxes: ProbeMask,
    // the probes that cover each screen column, each screen row and each
    // slice of depth of the main view (probes::tiles): one set per element
    tile_grid: vec4<f32>,       // x, y: columns and rows per pixel
    tile_forward: vec4<f32>,    // camera forward axis (fragment depth)
    tile_mode: vec4<u32>,
    tile_columns: array<ProbeMask, 32>,
    tile_rows: array<ProbeMask, 32>,
    tile_slices: array<ProbeMask, 32>,
    probes: array<Probe, MAX_PROBES>,
};
@group(0) @binding(9) var<storage, read> probe_set: ProbeSet;
@group(0) @binding(10) var probe_tex: texture_cube_array<f32>;
@group(0) @binding(11) var probe_sampler: sampler;
@group(0) @binding(12) var probe_irr_tex: texture_cube_array<f32>;
// the sun's contact shadows (contact_shadows.wgsl): 0 lit, 1 in shadow
@group(0) @binding(13) var contact_tex: texture_2d<f32>;
// What the glass leaves of the traced sun's red, green and blue
// (rt_shadows.wgsl `out_glass`; white without ray tracing): `sun_glass`.
@group(0) @binding(31) var sun_glass_tex: texture_2d<f32>;
@group(0) @binding(36) var layer_direct_tex: texture_2d<u32>;
// the sun's soft shadows (soft_shadows.wgsl): per pixel, the light let
// through (10 bits) and the distance of the surface it was made for (an f16)
@group(0) @binding(30) var soft_tex: texture_2d<u32>;
// Aurora Weather's fog volume (fog.rs): per froxel, the light it scattered
// toward the camera up to there (rgb) and what it lets through (a). A 1^3
// texture of (0, 0, 0, 1) in the passes without one.
@group(0) @binding(33) var fog_volume: texture_3d<f32>;
// Its flow grid (fog.rs `Flow`): how open the air is, 0 sealed to 1 open.
@group(0) @binding(34) var fog_flow_air: texture_3d<f32>;
// The ground it lies on (fog_ground.rs): per cell x the terrain or the water,
// y that smoothed (the level it pools on); 1 km around the camera.
@group(0) @binding(35) var fog_land: texture_2d<f32>;

@group(1) @binding(0) var<storage, read> records: array<DrawRecord>;
@group(1) @binding(1) var<storage, read> palettes: array<mat4x4<f32>>;
struct SkinBind {
    inverse_bind: mat4x4<f32>,
    joint: vec4<u32>,
};
@group(1) @binding(2) var<storage, read> skin_binds: array<SkinBind>;
// What the last frame drew with (motion_history.rs): the joint palettes and
// each record's model matrix.
@group(1) @binding(3) var<storage, read> prev_palettes: array<mat4x4<f32>>;
@group(1) @binding(4) var<storage, read> prev_models: array<mat4x4<f32>>;
// The avatars' wet memory (types.rs AVATAR_WET_BLOCKS, AVATAR_WET_JOINTS;
// object.wgsl avatar_wet_memory).
struct AvatarData {
    wet: array<vec4<u32>, 8192>,
    products: array<mat4x4<f32>>,
};
@group(1) @binding(5) var<storage, read> avatar_data: AvatarData;
const AVATAR_WET_JOINTS: u32 = 256u;
// by record, from this frame's culling (cull.wgsl masks): y the face's fade
// at the draw distance (object.wgsl edge_gone)
@group(1) @binding(6) var<storage, read> edge_fades: array<vec2<u32>>;

// Bindless textures pooled in pages (textures.rs): a slot's location packs
// the page (high 16 bits) and its layer (low 16 bits).
@group(2) @binding(0) var tex_pages: binding_array<texture_2d_array<f32>>;
@group(2) @binding(1) var tex_sampler: sampler;
struct TextureLocations {
    page_count: u32,
    values: array<u32>,
}
@group(2) @binding(2) var<storage, read> tex_loc: TextureLocations;

// Stale or corrupt locations fall back to page 0, which always holds the
// reserved textures. `TextureTable::build` binds at least that page.
fn texture_page_index(loc: u32) -> u32 {
    let page = loc >> 16u;
    let last_bound_page = max(tex_loc.page_count, 1u) - 1u;
    return select(page, 0u, page > last_bound_page);
}

// The lights of a frame that has more than the uniform's (light_list.rs),
// those first, for the main view: read where `light_mode.x` is 2.
const LIGHT_LIST_MAX: u32 = 4096u;
const LIGHT_LIST_ALL: u32 = LIGHT_LIST_MAX + 144u;
// 32 lights of the list: bit i for the i-th of them.
struct LightWord {
    columns: array<u32, 32>,
    rows: array<u32, 32>,
    slices: array<u32, 32>,
    projectors: u32,         // which of them are projectors
    projectors_before: u32,  // the projectors of the list before them
    // how far from its place the light of all its point lights stands for
    // them, and in the first word of a group the same for the group's
    whole_from: f32,
    group_from: f32,
};
struct LightList {
    // per slice of depth: the first word with a light of it and the one
    // after the last, then the same for the projectors
    ranges: array<vec4<u32>, 32>,
    // per word: a sphere (centre, radius) that holds all its lights reach
    within: array<vec4<f32>, 128>,
    words: array<LightWord, 128>,
    // per light: the part of its colour that its strongest lamp gives
    // (`strongest_of` in object.wgsl)
    strongest: array<f32, LIGHT_LIST_MAX>,
    // the lights, then for each word one that stands for all its point
    // lights (light_list.rs `whole`), then the same for each group of 8
    lights: array<Light, LIGHT_LIST_ALL>,
    projectors: array<ProjectorLight>,
};
@group(0) @binding(49) var<storage, read> light_list: LightList;

// Local lights of a fragment (light_tiles.rs). In the main view, the lights
// that cover its screen column, its screen row and its slice of depth at
// once (bit i for `frame.lights[i]`); in the others (reflections, probe
// faces, impostor pictures), the whole list.
const LIGHT_TILES: u32 = 32u;
const LIGHT_SLICE_NEAR: f32 = 0.25;
const LIGHT_SLICES_PER_OCTAVE: f32 = 3.0;

// Set `i` of a table that holds two sets per element.
fn light_table_set(pair: vec4<u32>, i: u32) -> vec2<u32> {
    return select(pair.xy, pair.zw, (i & 1u) == 1u);
}

// Column, row and slice of depth of a fragment of the main view, in tables
// of `grid.xy` columns and rows per pixel, for a camera looking along
// `forward`.
fn tile_cell(world_pos: vec3<f32>, frag: vec2<f32>, grid: vec2<f32>, forward: vec3<f32>) -> vec3<u32> {
    let column = min(u32(frag.x * grid.x), LIGHT_TILES - 1u);
    let row = min(u32(frag.y * grid.y), LIGHT_TILES - 1u);
    let depth = dot(world_pos - frame.camera_pos.xyz, forward);
    let octaves = log2(max(depth, LIGHT_SLICE_NEAR) / LIGHT_SLICE_NEAR);
    let slice = min(u32(octaves * LIGHT_SLICES_PER_OCTAVE), LIGHT_TILES - 1u);
    return vec3<u32>(column, row, slice);
}

// The lights of the main view's sets for a column, a row and a slice.
fn cell_set(cell: vec3<u32>) -> vec2<u32> {
    return light_table_set(frame.light_columns[cell.x >> 1u], cell.x)
        & light_table_set(frame.light_rows[cell.y >> 1u], cell.y)
        & light_table_set(frame.light_slices[cell.z >> 1u], cell.z);
}

// The lights of the main view's sets for a fragment.
fn light_set(world_pos: vec3<f32>, frag: vec2<f32>) -> vec2<u32> {
    return cell_set(tile_cell(world_pos, frag, frame.light_grid.xy, frame.light_forward.xyz));
}

// The lights a fragment walks: the point lights left in `held` (bit i for
// `frame.lights[i]`), and its projectors. The two are walked apart, each
// with its own loop, and the point lights' is written out in each lighting
// function: sharing one loop and one `LightAt` with the projectors cost
// 0.09 ms of GPU time a frame with 64 point lights and no projector.
// In `light_list`, a walk starts with the uniform's lights, the first ones of
// the list, as it does without the list; then come the list's other words.
// Reading the first lights from the list too cost 0.6 ms a frame, for one
// light more than the uniform holds. `at` is how many lights have reached
// the fragment (WALK_REACHED), its column, row and slice, the kind of lights
// walked (WALK_PROJECTORS), and whether the walk ends with the first lights
// (WALK_FIRST: a highlight does, `first_lights`), and the half that a
// projector left over (WALK_HALF, `beam_counts`); `bits` the lights left in
// the word it is at; `words` the next word and the end (WALK_END_SHIFT), and
// `spots` those of the projectors' walk. A loop adds one to `at` for each
// light that reaches the fragment, for `next_listed`, which would test its
// distance a second time: 0.6 ms with 256 lamps in the view.
struct LightWalk {
    held: vec2<u32>,
    projectors: vec2<u32>,
    at: u32,
    bits: u32,
    words: u32,
    spots: u32,
};
const WALK_END_SHIFT: u32 = 16u;
const WALK_REACHED: u32 = 0x1fffu;
const WALK_PROJECTORS: u32 = 0x10000000u;
const WALK_FIRST: u32 = 0x20000000u;
const WALK_HALF: u32 = 0x40000000u;

// Whether the lights are those of `light_list`.
fn lights_listed() -> bool {
    return LIGHTS_PATH && frame.light_mode.x == 2u;
}

// Light `i` of those that stand for a word (then for a group) of lamps. The
// lamps beside its place are further away than it is and light a surface at
// a slant, so it is dimmed to that of one a little further off (0.14: two
// thirds of their mean square distance from it, as a part of `near` squared).
// Undimmed it was a tenth too bright at `near`, where the lamps themselves
// take over: an arc on a wall.
fn whole_light(i: u32) -> Light {
    var light = light_list.lights[LIGHT_LIST_MAX + i];
    let near = select(light_list.words[i & 127u].whole_from, light_list.words[(i & 15u) << 3u].group_from, i >= 128u);
    let d = distance(light.pos_radius.xyz, listed_point);
    let far = sqrt(d * d + 0.14 * near * near);
    let part = max(light.pos_radius.w - far, 0.0) / max(light.pos_radius.w - d, 0.001);
    light.color_falloff = vec4<f32>(light.color_falloff.rgb * (part * part * d / max(far, 0.001)), light.color_falloff.w);
    return light;
}

// Light `i` of a walk.
fn frame_light(i: i32) -> Light {
    if (LIGHTS_PATH && lights_listed()) {
        if (u32(i) >= LIGHT_LIST_MAX) {
            return whole_light(u32(i) - LIGHT_LIST_MAX);
        }
        // (the uniform's are the first of the list, and quicker to read)
        if (i < 64) {
            return frame.lights[i];
        }
        return light_list.lights[i];
    }
    return frame.lights[i];
}

// Where `light_list` holds the projector of light `i`, one of its projectors.
fn listed_projector(i: i32) -> u32 {
    let k = u32(i) >> 5u;
    let below = (1u << (u32(i) & 31u)) - 1u;
    return light_list.words[k].projectors_before + countOneBits(light_list.words[k].projectors & below);
}

// The projector of light `i` of a walk.
fn frame_projector(i: i32) -> ProjectorLight {
    if (LIGHTS_PATH && lights_listed()) {
        return light_list.projectors[listed_projector(i)];
    }
    return frame.projectors[i];
}

// Its shadow map's slot plus one, 0 without.
fn frame_projector_map(i: i32) -> u32 {
    if (LIGHTS_PATH && lights_listed()) {
        return light_list.projectors[listed_projector(i)].tex.y;
    }
    return frame.projectors[i].tex.y;
}

// The lights of word `k` that cover a column, a row and a slice at once.
fn listed_word(k: u32, cell: vec3<u32>) -> u32 {
    return light_list.words[k].columns[cell.x] & light_list.words[k].rows[cell.y] & light_list.words[k].slices[cell.z];
}

// The point the walks of `light_list` are for: that of the last `light_walk`.
var<private> listed_point: vec3<f32>;

fn listed_walk(world_pos: vec3<f32>, frag: vec2<f32>) -> LightWalk {
    listed_point = world_pos;
    let cell = tile_cell(world_pos, frag, frame.light_grid.xy, frame.light_forward.xyz);
    let range = light_list.ranges[cell.z];
    let held = cell_set(cell);
    var walk: LightWalk;
    walk.held = held & ~frame.light_projectors.xy;
    walk.projectors = held & frame.light_projectors.xy;
    walk.at = (cell.x << 13u) | (cell.y << 18u) | (cell.z << 23u);
    walk.bits = 0u;
    // (after the two words the uniform's sets are)
    walk.words = max(range.x, 2u) | (range.y << WALK_END_SHIFT);
    walk.spots = max(range.z, 2u) | (range.w << WALK_END_SHIFT);
    return walk;
}

// `next_light` in `light_list`, past the lights the uniform holds. After as many
// lights that reach the fragment as `light_grid.w` says (0: never), the point lights that are left come by whole
// words (`next_whole`): thousands of lamps stacked on one spot then light it
// as they should for little more than 64 cost. The projectors' walk and one
// of WALK_FIRST end there (a projector whose beam goes past the fragment is
// half a light there, `beam_counts`). No more than 64 reach most fragments of a street
// or a hall.
fn next_listed(walk: ptr<function, LightWalk>) -> i32 {
    let at = (*walk).at;
    let most = u32(abs(frame.light_grid.w));
    var bits = (*walk).bits;
    if (most != 0u && (at & WALK_REACHED) >= most) {
        if ((at & (WALK_PROJECTORS | WALK_FIRST)) != 0u || frame.light_grid.w < 0.0) {
            return -1;
        }
        // (a word begun is walked to its end first)
        if (bits == 0u) {
            return next_whole(walk, most);
        }
    }
    var k = (*walk).words & 0xffffu;
    if (bits == 0u) {
        let end = (*walk).words >> WALK_END_SHIFT;
        let cell = (vec3<u32>(at) >> vec3<u32>(13u, 18u, 23u)) & vec3<u32>(31u);
        // (the bits of the point lights, or of the projectors)
        let flip = select(0xffffffffu, 0u, (at & WALK_PROJECTORS) != 0u);
        while (bits == 0u && k < end) {
            bits = listed_word(k, cell) & (light_list.words[k].projectors ^ flip);
            // (none of the 32 reaches it: one test for the ground around a
            // stack, not one for each lamp)
            let within = light_list.within[k];
            if (distance(within.xyz, listed_point) >= within.w) {
                bits = 0u;
            }
            k++;
        }
        (*walk).words = k | (end << WALK_END_SHIFT);
        if (bits == 0u) {
            return -1;
        }
    }
    (*walk).bits = bits & (bits - 1u);
    return i32((k - 1u) * 32u + firstTrailingBit(bits));
}

// `next_listed` for the point lights after the first `most` that reach the
// fragment, at the start of a word: one light for each group of words or
// each word that is left, the light of all its point lights. A word whose
// lamps stand too far apart for that, seen from the fragment, is walked lamp
// by lamp until eight times `most` have reached it, then left out. (A
// function of its own: in the loop above it cost every fragment 0.1 ms.)
fn next_whole(walk: ptr<function, LightWalk>, most: u32) -> i32 {
    let at = (*walk).at;
    let ends = (*walk).words & (0xffffu << WALK_END_SHIFT);
    let cell = (vec3<u32>(at) >> vec3<u32>(13u, 18u, 23u)) & vec3<u32>(31u);
    for (var k = (*walk).words & 0xffffu; k < (ends >> WALK_END_SHIFT); k++) {
        if ((k & 7u) == 0u) {
            let group = LIGHT_LIST_MAX + 128u + (k >> 3u);
            if (distance(light_list.lights[group].pos_radius.xyz, listed_point) >= light_list.words[k].group_from) {
                (*walk).words = (k + 8u) | ends;
                return i32(group);
            }
        }
        let bits = listed_word(k, cell) & ~light_list.words[k].projectors;
        let within = light_list.within[k];
        if (bits == 0u || distance(within.xyz, listed_point) >= within.w) {
            continue;
        }
        let whole = LIGHT_LIST_MAX + k;
        if (distance(light_list.lights[whole].pos_radius.xyz, listed_point) >= light_list.words[k].whole_from) {
            (*walk).words = (k + 1u) | ends;
            return i32(whole);
        }
        if ((at & WALK_REACHED) < 8u * most) {
            (*walk).bits = bits & (bits - 1u);
            (*walk).words = (k + 1u) | ends;
            return i32(k * 32u + firstTrailingBit(bits));
        }
    }
    return -1;
}

// Whether a walk not begun has a light, or may have one: in `light_list`,
// its words are not read.
fn walk_any(walk: LightWalk) -> bool {
    if (LIGHTS_PATH && lights_listed()) {
        return any((walk.held | walk.projectors) != vec2<u32>(0u)) || (walk.words & 0xffffu) < (walk.words >> WALK_END_SHIFT);
    }
    return any((walk.held | walk.projectors) != vec2<u32>(0u));
}

// Bits of the first `n` lights of the frame's list.
fn light_first(n: u32) -> vec2<u32> {
    let part = (1u << (n & 31u)) - 1u;
    let lo = select(part, 0xffffffffu, n >= 32u);
    let hi = select(select(part, 0xffffffffu, n >= 64u), 0u, n <= 32u);
    return vec2<u32>(lo, hi);
}

fn light_walk(world_pos: vec3<f32>, frag: vec2<f32>) -> LightWalk {
    if (LIGHTS_PATH && lights_listed()) {
        return listed_walk(world_pos, frag);
    }
    // the lights of the fragment's sets or, without the sets, the list
    var held = light_first(u32(frame.params.w));
    // (a uniform in a folded pipeline too: folded, `blend once` is slower)
    if (frame.light_mode.x != 0u) {
        held = light_set(world_pos, frag);
    }
    let projectors = select(frame.light_projectors.xy, vec2<u32>(0u), FOLD_BLEND_POINTS);
    var walk: LightWalk;
    walk.held = held & ~projectors;
    walk.projectors = held & projectors;
    return walk;
}

// The walk of the fragment's projectors.
fn projector_walk(walk: LightWalk) -> LightWalk {
    var w: LightWalk;
    if (LIGHTS_PATH && lights_listed()) {
        w.held = walk.projectors;
        w.at = walk.at | WALK_PROJECTORS;
        w.words = walk.spots;
        return w;
    }
    w.held = walk.projectors;
    w.projectors = vec2<u32>(0u);
    return w;
}

// How a projector reaches a point (`LightAt::beam`): not at all, within its
// reach but beside its beam, or with its beam on it.
const BEAM_NONE: u32 = 0u;
const BEAM_PAST: u32 = 1u;
const BEAM_ON: u32 = 2u;

// What a projector adds to `at` of its walk, how many have reached the point:
// 1 with its beam on it, a half with its beam past it. As much for both, and
// 64 that light nothing there would hide the one that does; nothing for those
// past it, and each of 1,024 of them was walked at every pixel (132 ms a frame
// in place of 12 on an RTX 4080). So 128 past it end the walk. All walks
// of projectors count by this, `softbox_prepare` too, so that they end at the
// same one. 0 without `light_list`, which nothing ends early.
fn beam_counts(at: u32, beam: u32) -> u32 {
    if (!LIGHTS_PATH || !lights_listed() || beam == BEAM_NONE) {
        return 0u;
    }
    if (beam == BEAM_ON) {
        return 1u;
    }
    // (the second half: 1 more, and WALK_HALF taken off, 1 - WALK_HALF)
    return select(WALK_HALF, 0xc0000001u, (at & WALK_HALF) != 0u);
}

// `LightAt::beam` of projector `i`, for a walk that does not light with it:
// the tests `projector_at` makes, in the same order.
fn beam_at(i: i32, world_pos: vec3<f32>) -> u32 {
    let lt = frame_light(i);
    let dist = length(lt.pos_radius.xyz - world_pos);
    if (dist >= lt.pos_radius.w) {
        return BEAM_NONE;
    }
    let tc = frame_projector(i).matrix * vec4<f32>(world_pos, 1.0);
    if (tc.z < 0.0 || ll_light_atten(dist / lt.pos_radius.w, lt.color_falloff.w) <= 0.0) {
        return BEAM_NONE;
    }
    let uv = tc.xy / tc.w;
    return select(BEAM_ON, BEAM_PAST, uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0);
}

// The walk with the first lights only, for a loop of highlights: a lamp's is
// clamped (`legacy_local_spec`), so one light for many has the wrong one,
// and a second walk of all the lamps of a stack cost as much as the first.
fn first_lights(walk: ptr<function, LightWalk>) {
    (*walk).at |= WALK_FIRST;
}

// Whether light `i` of a walk of all the lights, counted in its `at` just now, is
// one of those a walk of the first ones takes: for a loop that works a light's
// colour and its highlight out together (`legacy_local`).
fn walk_first(walk: LightWalk, i: i32) -> bool {
    if (LIGHTS_PATH && lights_listed()) {
        let most = u32(abs(frame.light_grid.w));
        return i < 64 || most == 0u || (walk.at & WALK_REACHED) <= most;
    }
    return true;
}

// Next light of the walk, in the order of the frame's list (the lights
// are summed in that order); -1 at its end.
fn next_light(walk: ptr<function, LightWalk>) -> i32 {
    let lo = (*walk).held.x;
    if (lo != 0u) {
        (*walk).held.x = lo & (lo - 1u);
        return i32(firstTrailingBit(lo));
    }
    let hi = (*walk).held.y;
    if (hi != 0u) {
        (*walk).held.y = hi & (hi - 1u);
        return i32(32u + firstTrailingBit(hi));
    }
    if (LIGHTS_PATH && lights_listed()) {
        return next_listed(walk);
    }
    return -1;
}

// AURORA_LIGHT_TILES=check: `col`, or magenta where a light of the frame's
// list reaches the fragment without being in its set. That never happens:
// the image is the one the whole list gives.
fn light_tiles_checked(col: vec3<f32>, world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    if (!DEBUG_PATH || frame_light_mode_y() == 0u) {
        return col;
    }
    if (LIGHTS_PATH && lights_listed()) {
        let cell = tile_cell(world_pos, frag, frame.light_grid.xy, frame.light_forward.xyz);
        let range = light_list.ranges[cell.z];
        for (var i = 0u; i < u32(frame.light_grid.z); i++) {
            let lt = light_list.lights[i];
            let k = i >> 5u;
            let walked = k >= range.x && k < range.y && ((listed_word(k, cell) >> (i & 31u)) & 1u) != 0u;
            if (!walked && distance(lt.pos_radius.xyz, world_pos) < lt.pos_radius.w) {
                return vec3<f32>(1.0, 0.0, 1.0);
            }
        }
        return col;
    }
    let held = light_set(world_pos, frag);
    let count = u32(frame.params.w);
    for (var i = 0u; i < count; i++) {
        let lt = frame.lights[i];
        var bit = held.x >> (i & 31u);
        if (i >= 32u) {
            bit = held.y >> (i & 31u);
        }
        if (distance(lt.pos_radius.xyz, world_pos) < lt.pos_radius.w && (bit & 1u) == 0u) {
            return vec3<f32>(1.0, 0.0, 1.0);
        }
    }
    return col;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn sample_tex(idx: u32, uv: vec2<f32>) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    return textureSampleBias(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, frame_tex_lod_x());
}

// Without the frame's mip bias: the shadow maps have their own size, and
// their pass binds no frame uniform
fn sample_tex_unbiased(idx: u32, uv: vec2<f32>) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    return textureSample(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu);
}

fn sample_tex_level(idx: u32, uv: vec2<f32>, lod: f32) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    return textureSampleLevel(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, lod);
}

// With the pixel's own uv derivatives (`gx`, `gy`), filtered by the
// anisotropic sampler as they say: where the control flow is not uniform.
fn sample_tex_grad(idx: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {
    let loc = tex_loc.values[idx];
    return textureSampleGrad(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, gx, gy);
}

fn in_reflection_pass() -> bool {
    return frame_misc().w > 0.5;
}

/// Reflection passes with a mirrored view: planar ones (water, mirror) and
/// the faces of a probe (probes::face_view).
fn mirrored_pass() -> bool {
    return frame_misc().w > 1.5;
}

// frame.light_mode.z, the capture of a probe that lights its surfaces with
// the probes as LLReflectionMapManager::updateUniforms does: the radiance
// capture with both, the irradiance capture (PROBE_CAPTURE_AMBIANCE too)
// with no irradiance and half the radiance. A closed room then sees its own
// dark surroundings in its captures, not the sky. probes::CaptureLighting.
const PROBE_CAPTURE_LIT: u32 = 0x20000u;
const PROBE_CAPTURE_AMBIANCE: u32 = 0x40000u;
// frame.light_mode.z, any capture of a probe: the sea instead of the sky under
// the rim of the Legacy Viewer's dome (sky_pixel in env.wgsl).
// probes::capture_lighting::DOME.
const PROBE_CAPTURE_DOME: u32 = 0x80000u;

// Probes are sampled in the main view and in the captures of the probes
// themselves (planar reflections and the sky-only default probe see the sky).
fn probes_on() -> bool {
    return PROBE_PATH && probe_set_enabled() != 0u && (!in_reflection_pass() || (frame_light_mode_z() & PROBE_CAPTURE_LIT) != 0u);
}

// What the pass multiplies the probes' irradiance by (refParams.x).
fn probe_pass_ambiance() -> f32 {
    return select(1.0, 0.0, (frame_light_mode_z() & PROBE_CAPTURE_AMBIANCE) != 0u);
}

// What the pass multiplies the probes' radiance by (refParams.y).
fn probe_pass_radiance() -> f32 {
    return select(1.0, 0.5, (frame_light_mode_z() & PROBE_CAPTURE_AMBIANCE) != 0u);
}

fn probe_max_lod() -> f32 {
    return probe_set.max_lod;
}

// frame.light_mode.z, AURORA_PROBE_FACE=exact: the probes found from the
// surface's own position, as before (and as the Legacy Viewer).
const PROBE_FACE_EXACT: u32 = 0x800000u;
// How far along its normal a surface is looked up in the probes (m).
const PROBE_FACE_OFFSET: f32 = 0.01;

// Where a surface at `world_pos`, of normal `n`, finds its probes: 1 cm in
// front of it. A creator sizes a box probe to the inside of a room, its
// faces on those of the walls, the floor and the roof; whether a point of
// such a face is in the box (|lp| <= 1, shouldSampleProbe in
// reflectionProbeF.glsl) then turns on the rounding of its position, pixel
// by pixel, between the box's sharp image of the room and the automatic
// probes'. On a shiny wall it showed as a grain of speckles and streaks,
// as z-fighting does. A point in front of the face is in the box for the
// walls inside it and out of it for a face outside it whose side is on the
// box (the outer face of a box that holds the walls). The Legacy Viewer
// tests the position itself; the offset moves the parallax by 1 cm, which
// does not show (the rounding is about 1 mm at the top of a skybox's
// 4096 m).
fn probe_point(world_pos: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if ((frame_light_mode_z() & PROBE_FACE_EXACT) != 0u) {
        return world_pos;
    }
    return world_pos + n * PROBE_FACE_OFFSET;
}

// reflectionProbeF.glsl sampleProbes (+ shouldSampleProbe, tapRefMap,
// sphereWeight, boxIntersect), in world space: radiance seen along `dir`
// from `pos` at mip `lod`. Probe 0 is the default probe, sampled whenever
// automatic probes are. w = 0 when no probe covers `pos`.
// `frag`: the fragment's pixel, `pos` being where it is in the world (the
// main view finds its probes by screen tile and depth).
fn sample_probes(pos: vec3<f32>, frag: vec2<f32>, dir: vec3<f32>, lod: f32) -> vec4<f32> {
    let radiance = ProbeLookup(dir, lod, false);
    return sample_probes_pair(pos, frag, radiance, radiance, false, true, vec3<f32>(0.0)).a;
}

// sampleReflectionProbesWater: the default probe and manual probes only
// (automatic probes are not sampled for water).
fn sample_probes_water(pos: vec3<f32>, frag: vec2<f32>, dir: vec3<f32>, lod: f32) -> vec4<f32> {
    let radiance = ProbeLookup(dir, lod, false);
    return sample_probes_pair(pos, frag, radiance, radiance, false, false, vec3<f32>(0.0)).a;
}

// How a fragment walks the probes (`frame.light_mode.w`, probes::ProbeWalk):
// the whole list (the views other than the main one), the whole list twice
// per lookup as at first, the probes of its screen tile and depth, or those
// and a check of them.
const PROBE_WALK_LIST: u32 = 0u;
const PROBE_WALK_PER_LOOKUP: u32 = 1u;
const PROBE_WALK_TILES: u32 = 2u;
const PROBE_WALK_CHECK: u32 = 3u;

// Depth under which a position is not one the sets were filled for (they
// hold what is in front of the camera, light_tiles.rs).
const PROBE_TILES_NEAREST: f32 = 0.01;

// The probes of the main view's sets for a fragment (bit i for
// `probe_set.probes[i]`): those that cover its screen column, its screen
// row and its slice of depth at once.
//
// The whole list for a position that is not in front of the camera. There
// are such fragments: under multisampling, a sample at the edge of a
// triangle seen edge-on is shaded where the triangle's plane meets the
// centre of its pixel, which can be behind the camera. The probes that
// cover that point are those the whole list gives.
fn probe_tiles_apply(world_pos: vec3<f32>) -> bool {
    return dot(world_pos - frame.camera_pos.xyz, probe_set.tile_forward.xyz) >= PROBE_TILES_NEAREST;
}

fn probe_tile_cell(world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<u32> {
    return tile_cell(world_pos, frag, probe_set.tile_grid.xy, probe_set.tile_forward.xyz);
}

// Word `k` of a fragment's probes, with k * 32 < count: the first `count` of
// the list and, with `tiles`, those of its sets. The words are read one at a
// time and only the ones the list reaches, with no array of the eight on the
// function's stack: at the default 32 probes a fragment reads one word of
// each table. An integrated GPU's object pass went from 20.0 to 17.1 ms with
// this walk (15.0 ms with the former sets of 64 probes).
fn probe_word(k: u32, count: u32, tiles: bool, cell: vec3<u32>) -> u32 {
    let left = count - k * 32u;
    var held = 0xffffffffu;
    if (left < 32u) {
        held = (1u << left) - 1u;
    }
    if (tiles) {
        held &= probe_set.tile_columns[cell.x].w[k] & probe_set.tile_rows[cell.y].w[k] & probe_set.tile_slices[cell.z].w[k];
    }
    return held;
}

// AURORA_PROBE_WALK=check: whether a probe of the list covers `pos` without
// being in the fragment's sets. That never happens: the image is the one
// the whole list gives.
fn probe_tiles_miss(pos: vec3<f32>, frag: vec2<f32>) -> bool {
    let tiles = probe_tiles_apply(pos);
    let cell = probe_tile_cell(pos, frag);
    let count = min(probe_set.count, MAX_PROBES);
    for (var i = 1u; i < count; i++) {
        if (((probe_word(i >> 5u, count, tiles, cell) >> (i & 31u)) & 1u) != 0u) {
            continue;
        }
        if (probe_set.probes[i].params.w < 0.0) {
            let lp = (probe_set.probes[i].box_inv * vec4<f32>(pos, 1.0)).xyz;
            if (all(abs(lp) <= vec3<f32>(1.0))) {
                return true;
            }
        } else {
            let sphere = probe_set.probes[i].center_radius;
            let delta = pos - sphere.xyz;
            if (dot(delta, delta) <= sphere.w * sphere.w) {
                return true;
            }
        }
    }
    // (the default probe is in every set)
    return count > 0u && (probe_word(0u, count, tiles, cell) & 1u) == 0u;
}

fn sample_probes_ex(pos: vec3<f32>, dir: vec3<f32>, lod: f32, irradiance: bool, amblit: vec3<f32>, water: bool, outside: vec4<f32>) -> vec4<f32> {
    let count = min(probe_set.count, MAX_PROBES);
    // never let automatic probes encroach on box probes
    var sample_automatic = true;
    for (var i = 1u; i < count; i++) {
        let p = probe_set.probes[i];
        if (p.params.w < 0.0) {
            let lp = (p.box_inv * vec4<f32>(pos, 1.0)).xyz;
            if (all(abs(lp) <= vec3<f32>(1.0))) {
                sample_automatic = false;
            }
        }
    }
    var col0 = vec3<f32>(0.0);
    var col1 = vec3<f32>(0.0);
    var lit0 = vec3<f32>(0.0);
    var lit1 = vec3<f32>(0.0);
    var w0 = 0.0;
    var w1 = 0.0;
    var dw1 = 0.0;
    for (var i = 0u; i < count; i++) {
        let p = probe_set.probes[i];
        let kind = p.params.w;
        let manual = kind != 0.0;
        if (!manual && (!sample_automatic || (water && i != 0u))) {
            continue;
        }
        let c = p.center_radius.xyz;
        var v: vec3<f32>;
        var w: f32;
        var dw = 0.0;
        if (kind < 0.0) {
            // box influence volume with parallax correction
            let lp = (p.box_inv * vec4<f32>(pos, 1.0)).xyz;
            if (any(abs(lp) > vec3<f32>(1.0))) {
                continue;
            }
            let ray = (p.box_inv * vec4<f32>(dir, 0.0)).xyz;
            // the irradiance lookup pads the box (boxIntersect scale 3)
            let scale = select(1.0, 3.0, irradiance);
            let first = (vec3<f32>(scale) - lp) / ray;
            let second = (vec3<f32>(-scale) - lp) / ray;
            let far = max(first, second);
            let dist = min(far.x, min(far.y, far.z));
            v = pos + dir * dist - c;
            w = max(1.0 - max(max(abs(lp.x), abs(lp.y)), abs(lp.z)), 0.001);
        } else {
            let r = p.center_radius.w;
            let delta = pos - c;
            if (i != 0u && dot(delta, delta) > r * r) {
                continue;
            }
            if (kind >= 1.0) {
                // sphereIntersect: parallax for manual sphere probes only
                let l = c - pos;
                let tca = dot(l, dir);
                let d2 = dot(l, l) - tca * tca;
                v = pos + dir * (tca + sqrt(max(r * r - d2, 0.0))) - c;
            } else {
                v = dir;
            }
            // sphereWeight
            let r1 = r * 0.5;
            let d = max(length(delta), 0.001);
            let atten = 1.0 - max(d - r1, 0.0) / max(r - r1, 0.001);
            let base = p.params.z / d;
            dw = base * atten * max(r, 1.0) * 4.0;
            w = base * atten;
        }
        var refcol: vec3<f32>;
        if (irradiance) {
            let texel = textureSampleLevel(probe_irr_tex, probe_sampler, v, i32(p.slot.x), 0.0);
            let irr = texel.rgb * p.params.x;
            refcol = mix(amblit, irr, min(p.params.x, 1.0));
            if (larger_bounce()) {
                let lit = irradiance_lit(texel) * p.params.x * min(p.params.x, 1.0) * w;
                if (manual) { lit1 += lit; } else { lit0 += lit; }
            }
        } else {
            refcol = textureSampleLevel(probe_tex, probe_sampler, v, i32(p.slot.x), lod).rgb * p.params.y;
            if (i == 0u) {
                refcol = mix(outside.rgb, refcol, outside.a);
            }
        }
        if (manual) {
            col1 += refcol * w;
            w1 += w;
            dw1 += dw;
        } else {
            col0 += refcol * w;
            w0 += w;
        }
    }
    if (larger_bounce() && irradiance) {
        walk_lit = probe_mix(lit0, lit1, w0, w1, dw1, sample_automatic).rgb;
    }
    // mix automatic and manual probes
    if (sample_automatic && w0 > 0.0) {
        col0 /= w0;
        if (w1 > 0.0) {
            col1 = mix(col0, col1 / w1, min(dw1, 1.0));
            col0 = vec3<f32>(0.0);
        }
    } else if (w1 > 0.0) {
        col1 /= w1;
        col0 = vec3<f32>(0.0);
    }
    return vec4<f32>(col0 + col1, select(0.0, 1.0, w0 + w1 > 0.0));
}

// What a fragment asks of the probes: the radiance along `dir` at mip `lod`,
// or the irradiance along it.
struct ProbeLookup {
    dir: vec3<f32>,
    lod: f32,
    irradiance: bool,
}

struct ProbePair {
    a: vec4<f32>,
    b: vec4<f32>,
    // the part of `a`, an irradiance, that comes from what is lit in the
    // place (the sun's bounce, lamps, glow), the rest being the sky's
    lit: vec3<f32>,
}

// The luminance of a linear colour.
fn grey_of(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// What of a probe's irradiance texel comes from what is lit in the place:
// its alpha holds that part's luminance (probe_filter.wgsl
// `cs_irradiance_capture`; 0 where the capture did not tell them apart).
fn irradiance_lit(texel: vec4<f32>) -> vec3<f32> {
    return texel.rgb * clamp(texel.a / max(grey_of(texel.rgb), 1e-6), 0.0, 1.0);
}

// The lit part of the last `probe_tap` of an irradiance, and of the last
// `sample_probes_ex`.
var<private> tap_lit: vec3<f32> = vec3<f32>(0.0);
var<private> walk_lit: vec3<f32> = vec3<f32>(0.0);

// A probe's contribution to a lookup, along `v` in its cube (tapRefMap,
// tapIrradianceMap); `outside` as `default_probe_outside`'s.
fn probe_tap(i: u32, v: vec3<f32>, lookup: ProbeLookup, amblit: vec3<f32>, outside: vec4<f32>) -> vec3<f32> {
    let slot = i32(probe_set.probes[i].slot.x);
    let scale = probe_set.probes[i].params;
    if (BLEND_DIFFUSE || lookup.irradiance) {
        let texel = textureSampleLevel(probe_irr_tex, probe_sampler, v, slot, 0.0);
        let irr = texel.rgb * scale.x;
        if (larger_bounce()) {
            tap_lit = irradiance_lit(texel) * scale.x * min(scale.x, 1.0);
        }
        return mix(amblit, irr, min(scale.x, 1.0));
    }
    let rad = textureSampleLevel(probe_tex, probe_sampler, v, slot, lookup.lod).rgb * scale.y;
    if (i == 0u) {
        return mix(outside.rgb, rad, outside.a);
    }
    return rad;
}

// What the default probe's reflection becomes at the fragment at `frag`,
// `dist` from the eye: in a the share of it that stays (what the
// fragment's reflection sees of the place, `screen_open`), in rgb what
// takes the rest (the light the faces around bounce there, the traced
// indirect light's). The default probe sees only the sky, the water, the
// terrain and the clouds (LLReflectionMapManager::updateProbeFace), from
// wherever the camera is, so a shiny face in a closed room without a probe
// of its own reflected the world outside it, its sky and its sunlit water,
// and so did a floor under a parked car; they now reflect the light of
// what stands there, blurred (the probes keep no direction finer than a
// face's hemisphere). The reflection's own rays and not the sky's share
// along the normal: out in the open a shiny wall sees half the sky, and
// the whole of it where it is seen along. Aurora's own, with the traced
// indirect light only: the Legacy Viewer's rooms reflect the outside. The
// probes residents place, which see the place, are left as they are;
// (0, 1) without the traced indirect light and in reflection passes.
fn default_probe_outside(frag: vec2<f32>) -> vec4<f32> {
    let open = screen_open(frag);
    if (open >= 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    // (a see-through rigged layer: its own place's, not that of the
    // surface behind it)
    if (screen_gi_weight <= 0.0) {
        return vec4<f32>(fiber_bounce, open);
    }
    return vec4<f32>(mix(fiber_bounce, textureSampleLevel(il_tex, lin_clamp, screen_uv(frag), 0.0).rgb, screen_gi_weight), open);
}

// Where a lookup leaves a box probe, from `lp` inside it (boxIntersect; the
// irradiance lookup pads the box, scale 3).
fn probe_box_exit(box_inv: mat4x4<f32>, lp: vec3<f32>, pos: vec3<f32>, lookup: ProbeLookup) -> vec3<f32> {
    let ray = (box_inv * vec4<f32>(lookup.dir, 0.0)).xyz;
    let scale = select(1.0, 3.0, lookup.irradiance);
    let first = (vec3<f32>(scale) - lp) / ray;
    let second = (vec3<f32>(-scale) - lp) / ray;
    let far = max(first, second);
    return pos + lookup.dir * min(far.x, min(far.y, far.z));
}

// sphereIntersect: where a lookup leaves a manual sphere probe.
fn probe_sphere_exit(c: vec3<f32>, r: f32, pos: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let l = c - pos;
    let tca = dot(l, dir);
    let d2 = dot(l, l) - tca * tca;
    return pos + dir * (tca + sqrt(max(r * r - d2, 0.0)));
}

// Mix of the automatic (`col0`, weight `w0`) and manual probes of a lookup.
fn probe_mix(col0_in: vec3<f32>, col1_in: vec3<f32>, w0: f32, w1: f32, dw1: f32, sample_automatic: bool) -> vec4<f32> {
    var col0 = col0_in;
    var col1 = col1_in;
    if (sample_automatic && w0 > 0.0) {
        col0 /= w0;
        if (w1 > 0.0) {
            col1 = mix(col0, col1 / w1, min(dw1, 1.0));
            col0 = vec3<f32>(0.0);
        }
    } else if (w1 > 0.0) {
        col1 /= w1;
        col0 = vec3<f32>(0.0);
    }
    return vec4<f32>(col0 + col1, select(0.0, 1.0, w0 + w1 > 0.0));
}

// Two lookups of a fragment (`b` only if `want_b`) in one walk of the
// probes: which probes cover the point, and with what weight, depends on
// the point alone. A PBR fragment asks for its ambient and its reflection,
// a legacy one for its glossy and its environment reflection: each used to
// walk the list for itself, twice (the box probes first, to know whether
// the automatic ones may be sampled). The box probes are found through
// their mask (`probe_set.boxes`).
//
// In the main view the walk is that of the probes which cover the
// fragment's screen column, its screen row and its slice of depth at once
// (`probe_word`; `frag` is the fragment's pixel and `pos` where it is in
// the world), in the list's order: a probe left out does not cover `pos`.
// The walk of the list, 32 probes by default, was what the probes cost a
// fragment, far more than the samples of the two or three that cover it.
//
// `automatic`: false for water, which only samples the default probe and
// the manual ones. Same sums, in the same order, as sample_probes_ex, which
// AURORA_PROBE_WALK=0 brings back to compare.
fn sample_probes_pair(pos: vec3<f32>, frag: vec2<f32>, a: ProbeLookup, b: ProbeLookup, second: bool, automatic: bool, amblit: vec3<f32>) -> ProbePair {
    var out: ProbePair;
    out.b = vec4<f32>(0.0);
    let walk = frame_light_mode_w() & 0xffu;
    let want_b = !BLEND_DIFFUSE && second;
    let want_lit = larger_bounce() && a.irradiance;
    var outside = vec4<f32>(0.0);
    if (!BLEND_DIFFUSE) {
        outside = default_probe_outside(frag);
    }
    if (walk == PROBE_WALK_PER_LOOKUP) {
        out.a = sample_probes_ex(pos, a.dir, a.lod, a.irradiance, amblit, !automatic, outside);
        if (want_lit) { out.lit = walk_lit; }
        if (want_b) {
            out.b = sample_probes_ex(pos, b.dir, b.lod, b.irradiance, amblit, !automatic, outside);
        }
        return out;
    }
    if (walk == PROBE_WALK_CHECK && probe_tiles_miss(pos, frag)) {
        out.a = vec4<f32>(4.0, 0.0, 4.0, 1.0);
        out.b = out.a;
        return out;
    }
    // The folded view has just the default sky. It belongs to every
    // tile, has no box or parallax correction and is never excluded.
    // Keep its weight and the divide in probe_mix, even beyond its radius.
    if (FOLD_PROBES_ENABLED == 2u) {
        let sphere = probe_set.probes[0].center_radius;
        let r = sphere.w;
        let r1 = r * 0.5;
        let d = max(length(pos - sphere.xyz), 0.001);
        let atten = 1.0 - max(d - r1, 0.0) / max(r - r1, 0.001);
        let w = (probe_set.probes[0].params.z / d) * atten;
        // Only a positive sum is divided out. A negative weight still
        // multiplies the sample, whose alpha then stays at zero.
        let sum = max(w, 0.0);
        let none = vec3<f32>(0.0);
        let ca = probe_tap(0u, a.dir, a, amblit, outside) * w;
        out.a = probe_mix(ca, none, sum, 0.0, 0.0, true);
        if (want_lit) {
            out.lit = probe_mix(tap_lit * w, none, sum, 0.0, 0.0, true).rgb;
        }
        if (want_b) {
            let cb = probe_tap(0u, b.dir, b, amblit, outside) * w;
            out.b = probe_mix(cb, none, sum, 0.0, 0.0, true);
        }
        return out;
    }
    // The probes of the fragment's sets or, without the sets, the list.
    let count = min(probe_set.count, MAX_PROBES);
    let words = (count + 31u) >> 5u;
    let tiles = walk >= PROBE_WALK_TILES && probe_tiles_apply(pos);
    var cell = vec3<u32>(0u);
    if (tiles) {
        cell = probe_tile_cell(pos, frag);
    }
    // never let automatic probes encroach on box probes
    var sample_automatic = true;
    for (var k = 0u; k < words; k++) {
        var boxes = probe_set.boxes.w[k];
        if (boxes != 0u) {
            boxes &= probe_word(k, count, tiles, cell);
        }
        for (; boxes != 0u; boxes &= boxes - 1u) {
            let n = k * 32u + firstTrailingBit(boxes);
            let lp = (probe_set.probes[n].box_inv * vec4<f32>(pos, 1.0)).xyz;
            if (all(abs(lp) <= vec3<f32>(1.0))) {
                sample_automatic = false;
            }
        }
    }
    var a0 = vec3<f32>(0.0);
    var a1 = vec3<f32>(0.0);
    var b0 = vec3<f32>(0.0);
    var b1 = vec3<f32>(0.0);
    var lit0 = vec3<f32>(0.0);
    var lit1 = vec3<f32>(0.0);
    var w0 = 0.0;
    var w1 = 0.0;
    var dw1 = 0.0;
    for (var k = 0u; k < words; k++) {
        for (var held = probe_word(k, count, tiles, cell); held != 0u; held &= held - 1u) {
            let i = k * 32u + firstTrailingBit(held);
            let kind = probe_set.probes[i].params.w;
            let manual = kind != 0.0;
            if (!manual && (!sample_automatic || (!automatic && i != 0u))) {
                continue;
            }
            let sphere = probe_set.probes[i].center_radius;
            let c = sphere.xyz;
            var va: vec3<f32>;
            var vb: vec3<f32>;
            var w: f32;
            var dw = 0.0;
            if (kind < 0.0) {
                // box influence volume with parallax correction
                let box_inv = probe_set.probes[i].box_inv;
                let lp = (box_inv * vec4<f32>(pos, 1.0)).xyz;
                if (any(abs(lp) > vec3<f32>(1.0))) {
                    continue;
                }
                va = probe_box_exit(box_inv, lp, pos, a) - c;
                if (want_b) {
                    vb = probe_box_exit(box_inv, lp, pos, b) - c;
                }
                w = max(1.0 - max(max(abs(lp.x), abs(lp.y)), abs(lp.z)), 0.001);
            } else {
                let r = sphere.w;
                let delta = pos - c;
                if (i != 0u && dot(delta, delta) > r * r) {
                    continue;
                }
                if (kind >= 1.0) {
                    // parallax for manual sphere probes only
                    va = probe_sphere_exit(c, r, pos, a.dir) - c;
                    vb = probe_sphere_exit(c, r, pos, b.dir) - c;
                } else {
                    va = a.dir;
                    vb = b.dir;
                }
                // sphereWeight
                let r1 = r * 0.5;
                let d = max(length(delta), 0.001);
                let atten = 1.0 - max(d - r1, 0.0) / max(r - r1, 0.001);
                let base = probe_set.probes[i].params.z / d;
                dw = base * atten * max(r, 1.0) * 4.0;
                w = base * atten;
            }
            let ca = probe_tap(i, va, a, amblit, outside) * w;
            // Only an irradiance lookup writes tap_lit. Take its value before b.
            if (want_lit) {
                let la = tap_lit * w;
                if (manual) { lit1 += la; } else { lit0 += la; }
            }
            var cb = vec3<f32>(0.0);
            if (want_b) {
                cb = probe_tap(i, vb, b, amblit, outside) * w;
            }
            if (manual) {
                a1 += ca;
                b1 += cb;
                w1 += w;
                dw1 += dw;
            } else {
                a0 += ca;
                b0 += cb;
                w0 += w;
            }
        }
    }
    out.a = probe_mix(a0, a1, w0, w1, dw1, sample_automatic);
    if (want_lit) {
        out.lit = probe_mix(lit0, lit1, w0, w1, dw1, sample_automatic).rgb;
    }
    if (want_b) {
        out.b = probe_mix(b0, b1, w0, w1, dw1, sample_automatic);
    }
    return out;
}

// The classic PBR reflection takes the probe's full radiance. Only a
// surface outside the probes needs the reflected sky and its occlusion.
fn probe_radiance(pos: vec3<f32>, frag: vec2<f32>, r: vec3<f32>, roughness: f32, n: vec3<f32>) -> vec3<f32> {
    var s = vec4<f32>(0.0);
    if (probes_on()) {
        s = sample_probes(pos, frag, r, clamp(roughness, 0.0, 1.0) * probe_max_lod());
        if (s.w > 0.0 && read_skip()) { return s.rgb; }
    }
    let up = n.z * 0.5 + 0.5;
    let hemi = mix(mix(frame.ground_color.rgb, frame.sky_horizon.rgb, clamp(up * 2.0, 0.0, 1.0)),
                   frame.sky_zenith.rgb, clamp(up * 2.0 - 1.0, 0.0, 1.0));
    let sky = mix(sky_color(vec3<f32>(r.x, r.y, max(r.z, -0.2))), hemi, roughness) * screen_sky(frag);
    return select(sky, s.rgb, s.w > 0.0);
}

// The largest value of the Rgba16Float scene targets (HDR_FORMAT).
const HDR_MAX: f32 = 65504.0;

// `c` written to a scene target as it would be stored, but finite: a
// highlight brighter than the format holds (a sun specular on a smooth
// metal or mirror) stays as bright as it can instead of turning infinite,
// and a NaN counts as black. One such pixel would otherwise reach the TAA
// history and the bloom chain, which spread it over the whole image (#1380).
fn finite_hdr(c: vec3<f32>) -> vec3<f32> {
    return select(clamp(c, vec3<f32>(-HDR_MAX), vec3<f32>(HDR_MAX)), vec3<f32>(0.0), c != c);
}

/// Reflection passes: drop geometry behind the mirror / below the water.
fn reflection_clip(world_pos: vec3<f32>) -> bool {
    return in_reflection_pass() && dot(frame.clip_plane.xyz, world_pos) + frame.clip_plane.w < 0.0;
}

fn screen_uv(frag: vec2<f32>) -> vec2<f32> {
    return frag * frame.screen.zw;
}

/// World position from a reverse-Z depth value at a screen uv.
fn world_from_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let w = frame.inv_view_proj * vec4<f32>(ndc, max(depth, 1e-7), 1.0);
    // the point of the flat region the curved one was drawn from (the sky,
    // at depth 0, stays the far point it was)
    if (depth <= 0.0) {
        return w.xyz / w.w;
    }
    return remove_curvature(w.xyz / w.w, frame.curvature);
}

// From the eye to the point drawn at pixel `frag` with depth `depth`, by the
// view's rotation alone: a skybox's height rounds a region position to a
// quarter of a millimetre. The shading of a polished face and the traced
// reflections that take its reflection out again (ssr.wgsl `fs_ssr_rt`) both
// read their place here, so that what is taken out is what was given.
fn view_ray_to(frag: vec2<f32>, depth: f32) -> vec3<f32> {
    let uv = screen_uv(frag);
    let seen = frame.inv_view_proj_rot * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let bent = seen.xyz / seen.w;
    return bent + vec3<f32>(0.0, 0.0, curvature_drop(frame.camera_pos.xy + bent.xy, frame.curvature));
}

fn scene_depth_at(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth_tex));
    let px = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(depth_tex, px, 0);
}

// ------------------------------------------------------- EEP atmospherics

struct Atmos {
    color: vec3<f32>,          // haze color (sky)
    sunlight: vec3<f32>,       // attenuated sunlight
    tmp_ambient: vec3<f32>,
    haze_glow: f32,
    combined_haze: vec3<f32>,
    below: vec3<f32>,          // haze color below the clouds
    light_atten: vec3<f32>,
    rel_z: f32,                // dome point height relative to the camera (+50)
    light_dot: f32,            // cosine to the light (skyV's vary_LightNormPosDot)
};

/// Point of the sky dome seen in direction `d` (camera-relative), as in
/// LLVOWLSky: a sphere cap of `dome_radius` lowered by `dome_offset`.
fn dome_point(d: vec3<f32>) -> vec3<f32> {
    let r = max(frame.sky_misc.y, 100.0);
    let h = frame.sky_misc.x * r;
    let b = h * d.z;
    let t = -b + sqrt(max(b * b - (h * h - r * r), 0.0));
    return d * t;
}

fn atmos_eval(dir: vec3<f32>, for_clouds: bool) -> Atmos {
    let d = normalize(dir);
    var rel = dome_point(d) + vec3<f32>(0.0, 0.0, 50.0);
    var a: Atmos;
    a.rel_z = rel.z;
    let max_y = frame.sky_glow.w;
    if (rel.z > 0.0) {
        rel *= max_y / rel.z;
    }
    if (rel.z < 0.0) {
        rel *= -32000.0 / rel.z;
    }
    let rel_norm = normalize(rel);
    let rel_len = length(rel);
    let lightnorm = frame.sky_light.xyz;
    let blue_density = frame.sky_blue_density.rgb;
    let haze_density = frame.sky_blue_density.w;
    let blue_horizon = frame.sky_blue_horizon.rgb;
    let haze_horizon = frame.sky_blue_horizon.w;
    let density_multiplier = frame.sky_ambient.w;
    let cloud_shadow = frame.sky_sunlight.w;
    let ambient_color = frame.sky_ambient.rgb;
    let glow = frame.sky_glow.xyz;
    let glow_factor = frame.sky_light.w;

    var sunlight = frame.sky_sunlight.rgb;
    let light_atten = (blue_density + vec3<f32>(haze_density * 0.25)) * (density_multiplier * max_y);
    a.light_atten = light_atten;
    var combined_haze = max(abs(blue_density) + vec3<f32>(abs(haze_density)), vec3<f32>(1e-6));
    let blue_weight = blue_density / combined_haze;
    let haze_weight = haze_density / combined_haze;
    let off_axis = 1.0 / max(1e-6, max(0.0, rel_norm.z) + lightnorm.z);
    sunlight *= exp(-light_atten * off_axis);
    let density_dist = rel_len * density_multiplier;
    combined_haze = exp(-combined_haze * density_dist);

    a.light_dot = dot(rel_norm, lightnorm);
    // The glow's angle is taken from the view direction, not from rel_norm:
    // skyF.glsl / cloudsF.glsl measure it from the dome point raised by 50 m,
    // which on the low dome (about 600-850 m away overhead) puts the hotspot
    // some 3 degrees under the sun or moon. The Legacy Viewer as it renders
    // shows the glow centred on the body (compared on Agni, #2782): a
    // deliberate difference from its source, kept to the glow alone (the
    // haze colour, rainbow and halo still use rel_norm).
    var haze_glow = max(1.0 - dot(d, lightnorm), 0.001);
    haze_glow *= glow.x;
    haze_glow = pow(haze_glow, glow.z);
    if (for_clouds) {
        haze_glow *= glow_factor;
        haze_glow = select(haze_glow + 0.25, 0.0, glow_factor < 1.0);
    } else {
        haze_glow = select(glow_factor * (haze_glow + 0.25), 0.0, glow_factor < 1.0);
    }
    a.haze_glow = haze_glow;

    var color = blue_horizon * blue_weight * (sunlight + ambient_color)
              + (haze_horizon * haze_weight) * (sunlight * haze_glow + ambient_color);
    color *= (vec3<f32>(1.0) - combined_haze);

    let ambient = ambient_color + max(vec3<f32>(0.0), vec3<f32>(1.0) - ambient_color) * cloud_shadow * 0.5;
    a.tmp_ambient = ambient;
    sunlight *= max(0.0, 1.0 - cloud_shadow);
    a.sunlight = sunlight;
    let add_below_cloud = blue_horizon * blue_weight * (sunlight + ambient)
                        + (haze_horizon * haze_weight) * (sunlight * haze_glow + ambient);
    a.below = add_below_cloud;
    combined_haze = sqrt(combined_haze);
    a.combined_haze = combined_haze;
    color += (add_below_cloud - color) * (vec3<f32>(1.0) - sqrt(combined_haze));
    a.color = color;
    return a;
}

fn studio_aurora_wave(
    u: f32,
    h: f32,
    t: f32,
    k: f32,
    base_in: f32,
    height_in: f32,
    speed: f32,
    phase: f32,
    top: vec3<f32>,
    low: vec3<f32>,
) -> vec3<f32> {
    let wave = sin(u * 5.3 + t * speed * 6.0 + phase) * 0.045
             + sin(u * 11.7 - t * speed * 9.0 + phase * 2.0) * 0.018
             + sin(u * 2.1 + t * 0.03 + phase) * 0.03;
    let base = base_in + wave;
    let height = height_in * (0.75 + 0.25 * sin(u * 7.0 + phase + t * 0.1));
    let q = (base - h) / height;
    // Continuous version of the illustration's four vertex rows.
    let upper = 0.55 * clamp((1.0 - q) / 0.65, 0.0, 1.0);
    let lower = mix(1.0, 0.55, clamp(q / 0.35, 0.0, 1.0));
    let below = clamp(1.0 + (base - h) / 0.035, 0.0, 1.0);
    let brightness = select(select(upper, lower, q < 0.35), below, q < 0.0);
    let rays = 0.55 + 0.45 * pow(0.5 + 0.5 * sin(u * 38.0 + t * 0.35 + phase * 3.0), 1.5);
    let ends = pow(max(sin(clamp(u, 0.0, 1.0) * 3.14159265), 0.0), 0.6);
    let breathe = 0.8 + 0.2 * sin(t * 0.25 + phase + u * 3.0);
    let tint = mix(top, low, 0.5 + 0.5 * sin(u * 3.0 + phase + t * 0.05));
    return mix(tint, low, clamp(1.0 - q, 0.0, 1.0))
        * brightness * (0.34 - k * 0.05) * rays * ends * breathe;
}

// The login illustration's four curtain waves (ui/aurora_bg.rs), lifted
// onto sky directions so water and material reflections see the same sky.
// Palette colours and time are supplied only by the local studio frame.
fn studio_sky_color(dir: vec3<f32>) -> vec3<f32> {
    let d = normalize(dir);
    let yaw = frame.studio_aurora[1].w;
    let x = -d.x * cos(yaw) - d.y * sin(yaw);
    let y = d.x * sin(yaw) - d.y * cos(yaw);
    let u = atan2(y, x) / 1.5 + 0.5;
    let h = 0.58 - asin(clamp(d.z, -1.0, 1.0)) * 2.8;
    let t = frame.studio_aurora[2].w;
    let navy = frame.studio_aurora[0].rgb;
    let teal = frame.studio_aurora[1].rgb;
    let violet = frame.studio_aurora[2].rgb;
    let indigo = frame.studio_aurora[3].rgb;
    var c = mix(navy * 0.55, mix(navy, indigo, 0.22), clamp(h, 0.0, 1.0));
    c += studio_aurora_wave(u, h, t, 0.0, 0.30, 0.26, 0.050, 0.0, violet, teal);
    c += studio_aurora_wave(u, h, t, 1.0, 0.38, 0.20, -0.035, 1.7, indigo, violet);
    c += studio_aurora_wave(u, h, t, 2.0, 0.24, 0.16, 0.028, 3.1, teal, indigo);
    c += studio_aurora_wave(u, h, t, 3.0, 0.46, 0.14, -0.020, 4.6, mix(violet, vec3<f32>(1.0), 0.2), teal);
    // Low distant ridgelines, leaving the water and avatar unobstructed.
    for (var k = 0u; k < 2u; k++) {
        let seed = select(0.7, 2.9, k == 1u);
        let n = sin(u * 3.1 + seed) * 0.5 + sin(u * 7.3 + seed * 2.0) * 0.28
              + sin(u * 17.0 + seed * 3.0) * 0.12 + sin(u * 41.0 + seed) * 0.06;
        let ridge = 0.59 - 0.035 * (0.5 + 0.5 * n) + f32(k) * 0.025;
        let shade = select(mix(navy, indigo, 0.16), navy * 0.65, k == 1u);
        c = mix(c, shade, smoothstep(ridge - 0.002, ridge + 0.002, h));
    }
    return srgb_to_linear(c);
}

/// Linear HDR sky radiance for a direction, without clouds (reflections).
fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    if (frame_studio_sky_on()) {
        return studio_sky_color(dir);
    }
    let a = atmos_eval(dir, false);
    let c = clamp(a.color * 2.0, vec3<f32>(0.0), vec3<f32>(5.0));
    return srgb_to_linear(c) * frame.sky_cloud_pd2.w;
}

// The cloud texture at a Second Life texture coordinate. The Second Life
// viewer decodes its textures bottom row first (LLImageJ2COJ::decodeImpl), so
// its v = 0 is the bottom of the image; ours are stored top row first, so v
// is turned over here, as for the rainbow and the projectors. Without it every
// cloud texture lay mirrored north to south over the sky, and a pattern with a
// direction (streaks) seemed to scroll the wrong way on Y (#6068).
fn cloud_noise(uv: vec2<f32>) -> f32 {
    return sample_tex_level(frame.tex_slots.x, vec2<f32>(uv.x, 1.0 - uv.y), 0.0).x;
}

/// Cloud layer over the sky (cloudsV/F.glsl), in the sky's sRGB-like space.
/// Returns rgb and coverage.
fn sky_clouds(dir: vec3<f32>) -> vec4<f32> {
    let cloud_scale = frame.sky_cloud_color.w;
    if (frame.tex_slots.x == 0u || cloud_scale < 0.001) {
        return vec4<f32>(0.0);
    }
    let d = normalize(dir);
    // planar dome texture coordinates (LLVOWLSky::buildStripsBuffer)
    let r = max(frame.sky_misc.y, 100.0);
    let local = (dome_point(d) + vec3<f32>(0.0, 0.0, frame.sky_misc.x * r)) / r;
    var tc0 = vec2<f32>((1.0 - local.x) * 0.5, (1.0 - local.y) * 0.5);
    tc0 = vec2<f32>(-tc0.x, tc0.y);
    tc0 = (tc0 - vec2<f32>(0.5)) / cloud_scale + vec2<f32>(0.5);
    let ln = frame.sky_light.xyz;
    let tc1 = tc0 + vec2<f32>(ln.y * 0.0125, ln.x * 0.0125);
    let tc2 = tc0 * 16.0;
    let tc3 = tc1 * 16.0;

    let a = atmos_eval(d, true);
    let max_y = frame.sky_glow.w;
    var altitude_blend = clamp((a.rel_z + 512.0) / max_y, 0.0, 1.0);
    if (a.rel_z < 0.0) {
        altitude_blend = 0.0;
    }
    // cloud lighting
    let cloud_color = frame.sky_cloud_color.rgb;
    let off_axis = 1.0 / max(1e-6, ln.z * 2.0);
    let sun_c = frame.sky_sunlight.rgb * exp(-a.light_atten * off_axis);
    let col_sun = (sun_c * a.haze_glow) * cloud_color * a.combined_haze;
    let col_amb = a.tmp_ambient * cloud_color * a.combined_haze + a.below * (vec3<f32>(1.0) - a.combined_haze);
    let cloud_shadow = frame.sky_sunlight.w;
    var density = 2.0 * (cloud_shadow - 0.25);

    let pd1 = frame.sky_cloud_pd1.xyz;
    let pd2 = frame.sky_cloud_pd2.xyz;
    let variance = frame.sky_cloud_pd1.w;
    var uv1 = tc0;
    var uv2 = tc1;
    var uv3 = tc2;
    var uv4 = tc3;
    let dist1 = vec2<f32>(cloud_noise(uv1 / 8.0), cloud_noise((uv3 + uv1) / 16.0)) * variance * (1.0 - cloud_scale * 0.25);
    let dist2 = vec2<f32>(cloud_noise((uv1 + uv3) / 4.0), cloud_noise((uv4 + uv2) / 8.0)) * variance * (1.0 - cloud_scale * 0.25);
    uv1 += pd1.xy + dist1 * 0.2;
    uv2 += pd1.xy;
    uv3 += pd2.xy;
    uv4 += pd2.xy;
    let dv = min(1.0, (dist1.x * 2.0 + dist1.y * 2.0 + dist2.x + dist2.y) * 4.0);
    density *= 1.0 - dv * dv;
    var alpha1 = (cloud_noise(uv1) - 0.5) + (cloud_noise(uv3) - 0.5) * pd2.z;
    alpha1 = min(max(alpha1 + density, 0.0) * 10.0 * pd1.z, 1.0);
    alpha1 = 1.0 - alpha1 * alpha1;
    alpha1 = 1.0 - alpha1 * alpha1;
    alpha1 = clamp(alpha1 * altitude_blend, 0.0, 1.0);
    var alpha2 = cloud_noise(uv2) - 0.5;
    alpha2 = min(max(alpha2 + density, 0.0) * 2.5 * pd1.z, 1.0);
    alpha2 = 1.0 - alpha2;
    alpha2 = 1.0 - alpha2 * alpha2;
    var color = col_sun * (1.0 - alpha2) + col_amb;
    color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)) * 2.0;
    return vec4<f32>(color, alpha1);
}

// ------------------------------------------------------------- water fog

// The CPU inverts the shared Gerstner swell once per frame. Add the current
// fine wake directly from its GPU field, without a readback or per-pixel swell.
fn camera_water_level() -> f32 {
    var level = frame.cam_up.w;
    let separation = abs(level-frame.camera_pos.z);
    // Only the waterline needs exact wake height. Fade its tiny fog-boundary
    // adjustment outside that band, avoiding field fetches in the deep view.
    if(separation<0.38 && !in_reflection_pass() && water_fx_on(16u)) {
        let native_level = water_fx_bed(frame.camera_pos.xy).y;
        level += clamp(water_wake_sample(frame.camera_pos.xy,native_level).z,-0.16,0.16)
            *(1.0-smoothstep(0.16,0.38,separation));
    }
    return level;
}

// Over the connected regions the water is the agent region's (params.y);
// past them, with the far terrain, the void water lies at the area's sea
// level (water_air.z, Aurora's own: the same height without it).
fn in_water_area(p: vec2<f32>) -> bool {
    return all(p >= frame.water_void.xy) && all(p <= frame.water_void.zw);
}
fn water_level_over(p: vec2<f32>) -> f32 {
    return select(frame_water_air().z, frame.params.y, in_water_area(p));
}

// A submerged optical interval. Callers with an actual interface hit pass
// that segment directly; only opaque source shading needs an air-plane clip.
fn legacy_water_fog_segment(delta:vec3<f32>,kd:f32,depth:f32)->vec4<f32> {
    if(kd<=0.0 || length(delta)<0.0001){return vec4<f32>(0.0,0.0,0.0,1.0);}
    let view=normalize(delta);
    let es=max(-view.z,0.0001);
    let e0=max(depth,0.0);
    let l=max(length(delta),0.1);
    let ks=frame.water_params.x;
    let t1=-kd*pow(0.98,ks*e0);
    let t2=kd+ks*es;
    let t3=pow(0.98,t2*l)-1.0;
    let lum=pow(clamp(t1/t2*t3,0.0,1.0),1.0/1.7);
    return vec4<f32>(frame.water_fog.rgb*lum,pow(0.98,l*kd));
}

fn legacy_water_fog_view(pos_rel:vec3<f32>,kd:f32)->vec4<f32> {
    let depth=camera_water_level()-frame.camera_pos.z;
    var end=pos_rel;
    if(depth>0.0 && end.z>depth){end*=depth/max(end.z,0.0001);}
    var entry=vec3<f32>(0.0);
    if(depth<0.0 && length(end)>0.0001){
        let view=normalize(end);entry=view*(-depth)/max(-view.z,0.0001);
    }
    return legacy_water_fog_segment(end-entry,kd,max(depth,0.0));
}

struct WaterFog {
    color: vec3<f32>,
    transmission: vec3<f32>,
};

fn water_fog_segment(delta:vec3<f32>,kd:f32,start_depth:f32,end_depth:f32)->WaterFog {
    if(!water_fx_on(256u)) {
        let legacy=legacy_water_fog_segment(delta,kd,start_depth);
        return WaterFog(legacy.rgb,vec3<f32>(legacy.a));
    }
    let path=length(delta);
    if(kd<=0.0 || path<0.0001){return WaterFog(vec3<f32>(0.0),vec3<f32>(1.0));}
    let tint=frame.water_fog.rgb/max(max(frame.water_fog.r,frame.water_fog.g),max(frame.water_fog.b,0.001));
    let sigma=(vec3<f32>(0.14,0.055,0.032)+(vec3<f32>(1.0)-tint)*0.03)*kd;
    let transmission=exp(-sigma*path);
    let luma=vec3<f32>(0.2126,0.7152,0.0722);
    let illumination=clamp(0.08+dot(frame.sky_zenith.rgb,luma)*0.7
        +dot(frame.sun_color.rgb,luma)*max(frame.sun_dir.z,0.0)*0.14,0.04,1.2);
    let mean_depth=(max(start_depth,0.0)+max(end_depth,0.0))*0.5;
    let radiance=frame.water_fog.rgb*(2.5*illumination*exp(-mean_depth*0.035*kd));
    return WaterFog(radiance*(vec3<f32>(1.0)-transmission),transmission);
}

fn water_fog_view(pos_rel:vec3<f32>,kd:f32)->WaterFog {
    if(!water_fx_on(256u)) {
        let legacy=legacy_water_fog_view(pos_rel,kd);
        return WaterFog(legacy.rgb,vec3<f32>(legacy.a));
    }
    let depth=camera_water_level()-frame.camera_pos.z;
    var start=vec3<f32>(0.0);
    var end=pos_rel;
    if(depth>0.0) {
        if(end.z>depth){end*=depth/max(end.z,0.0001);}
    } else {
        if(end.z>=depth){return WaterFog(vec3<f32>(0.0),vec3<f32>(1.0));}
        start=end*clamp(depth/end.z,0.0,1.0);
    }
    // Attenuation follows metres of water, even with the eye a millimetre
    // above/below the surface. An immersed endpoint still has a water path
    // when a wave/mesh approximation classifies the eye just outside it.
    return water_fog_segment(end-start,kd,max(depth-start.z,0.0),max(depth-end.z,0.0));
}

fn camera_underwater() -> bool {
    if (FOLD_WATER_ABOVE) { return false; }
    if(frame_water_air().y > 0.5 || in_reflection_pass()) { return false; }
    let depth = frame.cam_up.w-frame.camera_pos.z;
    // Outside the bounded wake height the side is already known. Ordinary
    // above-water materials need no additional texture fetch for this test.
    if(abs(depth)>0.16 || !water_fx_on(16u)) { return depth>0.0; }
    return frame.camera_pos.z < camera_water_level();
}

// LLDrawPoolWaterExclusion: the nearest front-facing exclusion surface
// hides water only when it is in front of the nearest water interface.
fn water_excluded(world_pos:vec3<f32>) -> bool {
    let clip=world_clip(world_pos);
    if(clip.w<=0.0){return false;}
    let uv=clip.xy/clip.w*vec2<f32>(0.5,-0.5)+vec2<f32>(0.5);
    let size=vec2<i32>(textureDimensions(water_exclusion_mask));
    let pixel=clamp(vec2<i32>(uv*vec2<f32>(size)),vec2<i32>(0),size-vec2<i32>(1));
    return textureLoad(water_exclusion_mask,pixel,0).r<0.5;
}

fn water_scene_light(world_pos:vec3<f32>) -> vec3<f32> {
    if(!water_fx_on(256u)) { return vec3<f32>(1.0); }
    if(!camera_underwater() && water_excluded(world_pos)){return vec3<f32>(1.0);}
    // Attenuate environmental lighting, leaving emissive/fullbright sources
    // to lose their wavelengths along the view path only.
    let depth = max(water_level_over(world_pos.xy)-world_pos.z,0.0);
    return exp(-vec3<f32>(0.06,0.025,0.012)*depth*frame.water_normal.w);
}

// A submerged surface's light `col` with the environment's share dimmed by
// the depth (water_scene_light): the sun, the sky, the ambient and the
// caustics come down from the surface and lose their wavelengths on the
// way. `own` is the share of `col` that shines from where it is, the local
// lights and the emissive: a lamp on a seabed 50 m down lights it in its
// own colour. What the camera's line of sight crosses is the fog's
// (apply_fog), for both. `own` is an estimate on some paths (a legacy
// material's environment mixes it away): never more than `col`, so a pixel
// the depth does not dim keeps `col` exactly.
fn water_scene_lit(col:vec3<f32>,own:vec3<f32>,world_pos:vec3<f32>)->vec3<f32> {
    let kept=clamp(own,vec3<f32>(0.0),max(col,vec3<f32>(0.0)));
    return (col-kept)*water_scene_light(world_pos)+kept;
}

fn apply_air_fog(col:vec3<f32>,world_pos:vec3<f32>)->vec3<f32> {
    if (frame_sky_ll().x < 0.5) {
        // a sky with a reflection probe ambiance: hazeF.glsl, as its surfaces
        // are lit by softenLightF's non-classic branch (env.rs)
        return weather_fog(ll_haze(col, ll_atmos(world_pos - frame.camera_pos.xyz)), world_pos);
    }
    let dist = distance(world_pos, frame.camera_pos.xyz);
    let height_factor = exp(-max(world_pos.z - frame.params.y, 0.0) * 0.004);
    let f = 1.0 - exp(-dist * frame.fog.w * height_factor);
    return weather_fog(mix(col, frame.fog.rgb, clamp(f, 0.0, 1.0)), world_pos);
}

// ------------------------------------------------- Aurora Weather's fog
// Fog that pools low, drifts and scatters the light (fog.rs, fog.wgsl): over
// what the haze left, between the camera and a surface. FOG_MODE_HEIGHT
// works it out here from its height alone; FOG_MODE_VOLUME (the main view)
// reads the froxel volume fog.wgsl lit and integrated, then the height fog
// past the volume's far end. Off, nothing: the image of before.
const FOG_MODE_OFF: u32 = 0u;
const FOG_MODE_HEIGHT: u32 = 1u;
const FOG_MODE_VOLUME: u32 = 2u;

// fog_look[2].w bit: the weather's shelter map is drawn and this view's
// height fog reads it (the main view; the others' shadow atlas may lack it).
const FOG_MODE_SHELTER: u32 = 4u;
// What the fog keeps of its density under cover, and of the sky's light.
// None of its density: a share of it showed in closed rooms under a thick
// fog (8 % of a fog thick enough outside veiled a theater 10 m deep, on the
// grid, 2026-11-22); a room is clear whatever the weather outside.
const FOG_SHELTERED_DENSITY: f32 = 0.0;
const FOG_SHELTERED_SKY: f32 = 0.25;

fn fog_mode() -> u32 {
    if (!WEATHER_PATH) { return FOG_MODE_OFF; }
    return u32(frame_fog_mode()) & 3u;
}

fn fog_shelter_on() -> bool {
    return (u32(frame_fog_mode()) & FOG_MODE_SHELTER) != 0u;
}

// How much a point is under cover (1 under a roof, 0 in the open), from the
// weather's shelter map (env.wgsl `rain_sheltered`, one tap): fog does not
// fill the houses, and the sky does not light it there. 0 where the map is
// not drawn or does not reach.
fn fog_sheltered(p: vec3<f32>) -> f32 {
    if (frame_features_y() == 0u) { return 0.0; }
    let slot = frame_features_y() - 1u;
    let lp = frame.spot_vp[min(slot, 15u)] * vec4<f32>(p, 1.0);
    if (lp.w < 0.5) { return 0.0; }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || ndc.z < 0.0 || ndc.z > 1.0) { return 0.0; }
    // its square in the atlas: projector_shadows.rs `map_origin`, as
    // env.wgsl `rain_shelter_tile`
    let size = f32(textureDimensions(shadow_map).x) * 0.5;
    let half = size * 0.5;
    var tile: vec2<f32>;
    if (slot < 4u) {
        tile = vec2<f32>(size + f32(slot % 2u) * half, size + f32(slot / 2u) * half);
    } else {
        let k = slot - 4u;
        tile = vec2<f32>(f32(k % 4u) * half, size * 2.0 + f32(k / 4u) * half);
    }
    let dims = vec2<f32>(textureDimensions(shadow_map));
    let at = clamp(uv, vec2<f32>(0.5 / half), vec2<f32>(1.0 - 0.5 / half));
    return 1.0 - textureSampleCompareLevel(shadow_map, shadow_sampler, (tile + at * half) / dims, ndc.z - 0.0005);
}

// The sky's light on the fog, from all around: the horizon's. Under a
// classic sky, in the haze's own hue (calcAtmosphericVars' additive, its
// sunlit part with an even glow), at the horizon's brightness: the fog and
// the haze beyond it meet without a change of tint. (The haze's additive at
// its own scale, its sunlit part left out for the volume to shadow, left
// the fog nearly black: that sunlit part is most of the haze's light.)
fn fog_sky_light() -> vec3<f32> {
    let horizon = frame.sky_horizon.rgb;
    if (!is_classic_sky()) { return horizon; }
    let blue_density = frame.sky_blue_density.rgb;
    let haze_density = frame.sky_blue_density.w;
    let combined = max(blue_density + vec3<f32>(haze_density), vec3<f32>(1e-6));
    let amb = frame.sky_ambient.rgb;
    let cloud_shadow = frame.sky_sunlight.w;
    let tmp_ambient = amb + (vec3<f32>(1.0) - amb) * cloud_shadow * 0.5;
    let lit = frame.sky_obj_light.rgb * (1.0 - cloud_shadow) + tmp_ambient;
    let additive = (frame.sky_blue_horizon.rgb * blue_density + vec3<f32>(frame.sky_blue_horizon.w * haze_density)) / combined * lit;
    let hue = srgb_to_linear(clamp(additive, vec3<f32>(0.0), vec3<f32>(10.0)) * 2.0);
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    return hue * (dot(horizon, luma) / max(dot(hue, luma), 1e-4));
}

// Henyey-Greenstein's phase function: the share of light scattered at an
// angle of cosine `c` from where it was going, `g` its lean forward.
fn fog_phase(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * c, 1e-4), 1.5));
}

// What the fog's height leaves of its ground density at `z`, over ground
// level `base` (1 at and below it, toward the high share far above).
fn fog_height_share(z: f32, base: f32) -> f32 {
    let high = frame.fog_look[0].w;
    return high + (1.0 - high) * exp(-max(z - base, 0.0) / max(frame.fog_look[0].y, 0.1));
}

// The fog's optical depth along a straight segment of length `len` from
// height `za` to `zb`, on ground level `base`: the share left high up all
// along, plus the exponential's exact integral above the ground (and its
// full value below it).
fn fog_optical_depth(za: f32, zb: f32, len: f32, base: f32) -> f32 {
    let f = frame.fog_look[0];
    let lo = min(za, zb);
    let hi = max(za, zb);
    let dz = hi - lo;
    var mean_exp: f32;
    if (dz < 1e-3) {
        mean_exp = exp(-max(lo - base, 0.0) / max(f.y, 0.1));
    } else {
        // the share below the ground (full density), then the exponential
        // from where the segment leaves it (none when it never does)
        let below = clamp((base - lo) / dz, 0.0, 1.0);
        let a = max(lo, base);
        let b = max(hi, base);
        let h = max(f.y, 0.1);
        mean_exp = below + h * (exp(-(a - base) / h) - exp(-(b - base) / h)) / dz;
    }
    return f.x * len * (f.w + (1.0 - f.w) * mean_exp);
}

// The sun's light on the fog `rel` metres from the camera, as the surfaces
// there take it: a classic sky's is the Legacy sunlight (ll_sun_linear,
// the radiance of a white face turned to it: pi times that is the
// irradiance the others' sun_color is), the others' sun_color. At night
// both are the moon's, as the surfaces take it (world/env.rs: the light of
// `sun_dir` is the moon's while the sun is down); sun_color was once
// scaled by the sun being up (`sun_dir.w`), which left the fog unlit, and
// with no moon's rays, by night.
fn fog_sun(rel: vec3<f32>) -> vec3<f32> {
    if (is_classic_sky()) {
        return ll_sun_linear(ll_atmos(rel)) * PI;
    }
    return frame.sun_color.rgb;
}

// The light the fog scatters toward the camera, per unit of it, looking
// along `dir`: the sky's (all around; less of it the more `cover`, the share
// of the way under cover) and the sun's, leaning toward it; unshadowed (the
// volume shadows it).
fn fog_light(dir: vec3<f32>, cover: f32) -> vec3<f32> {
    let sun = fog_sun(dir * 100.0) * fog_phase(dot(dir, frame.sun_dir.xyz), frame.fog_look[1].w);
    let sky = fog_sky_light() * mix(1.0, FOG_SHELTERED_SKY, cover);
    return frame.fog_look[1].rgb * max(sky + sun, vec3<f32>(0.0));
}

// The smoothed ground the fog lies on under `xy` (bilinear between the map's
// 4 m cells), or the camera's past the map.
fn fog_ground_at(xy: vec2<f32>) -> f32 {
    let r = frame.fog_look[6];
    if (r.z <= 0.0) { return frame.fog_look[0].z; }
    let uv = (xy - r.xy) / r.z;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return frame.fog_look[0].z; }
    let size = i32(textureDimensions(fog_land).x);
    let pos = clamp(uv * f32(size) - 0.5, vec2<f32>(0.0), vec2<f32>(f32(size - 1)));
    let i = vec2<i32>(floor(pos));
    let j = min(i + vec2<i32>(1), vec2<i32>(size - 1));
    let f = fract(pos);
    let a = textureLoad(fog_land, i, 0).y;
    let b = textureLoad(fog_land, vec2<i32>(j.x, i.y), 0).y;
    let c = textureLoad(fog_land, vec2<i32>(i.x, j.y), 0).y;
    let d = textureLoad(fog_land, j, 0).y;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// `col` seen through the height fog from `start` to `end`, `cover` the share
// of the way under cover (its density thinned there). Each half of the way
// lies on the ground under it (its ends' mean): far off, the fog climbs the
// hills and fills the valleys as the volume does near, and seen from high
// up it does not stop where the volume does.
fn fog_segment(col: vec3<f32>, start: vec3<f32>, end: vec3<f32>, cover: f32) -> vec3<f32> {
    let rel = end - start;
    let len = length(rel);
    if (len < 1e-3) { return col; }
    let mid = (start + end) * 0.5;
    let b0 = fog_ground_at(start.xy);
    let bm = fog_ground_at(mid.xy);
    let b1 = fog_ground_at(end.xy);
    let od = fog_optical_depth(start.z, mid.z, len * 0.5, (b0 + bm) * 0.5)
        + fog_optical_depth(mid.z, end.z, len * 0.5, (bm + b1) * 0.5);
    let depth = od * mix(1.0, FOG_SHELTERED_DENSITY, cover);
    let t = exp(-depth);
    return col * t + fog_light(rel / len, cover) * (1.0 - t);
}

// The share of the way from the camera to `p` under cover, from three taps
// of the shelter map (the camera, the middle, the point): a room keeps its
// fog out, the open seen from it keeps its own. 0 without the map.
fn fog_cover(p: vec3<f32>) -> f32 {
    if (!fog_shelter_on()) { return 0.0; }
    let cam = frame.camera_pos.xyz;
    return (fog_sheltered(cam) + fog_sheltered(mix(cam, p, 0.5)) + fog_sheltered(p)) / 3.0;
}

// Where the volume holds a point: its uvw (w the slice coordinate), and
// whether it is past the volume's far end (w > 1).
fn fog_volume_uvw(world_pos: vec3<f32>) -> vec3<f32> {
    let clip = frame.view_proj * vec4<f32>(world_pos, 1.0);
    let uv = clip.xy / max(clip.w, 1e-4) * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let depth = dot(world_pos - frame.camera_pos.xyz, frame.fog_look[3].yzw);
    let near = frame.fog_look[2].x;
    let w = log(max(depth, near) / near) * frame.fog_look[3].x;
    return vec3<f32>(uv, w);
}

// A premultiplied layer at `world_pos` (rgb times its cover, its cover)
// laid over a scene already seen through the weather's fog: the layer's own
// colour through it, so that the two together are as if fogged at once.
fn weather_fog_layer(c: vec4<f32>, world_pos: vec3<f32>) -> vec4<f32> {
    if (fog_mode() == FOG_MODE_OFF || c.a <= 1e-4) { return c; }
    return vec4<f32>(weather_fog(c.rgb / c.a, world_pos) * c.a, c.a);
}

// How open the air at `p` is (the flow grid, read half a cell up as fog.wgsl
// `fog_open` does); 1 where the grid does not reach.
fn fog_air(p: vec3<f32>) -> f32 {
    let cell = frame.fog_look[4].w;
    if (cell <= 0.0) { return 1.0; }
    let size = frame.fog_look[5].xyz * cell;
    let c = (p + vec3<f32>(0.0, 0.0, cell * 0.5) - frame.fog_look[4].xyz) / size;
    if (any(c <= vec3<f32>(0.0)) || any(c >= vec3<f32>(1.0))) { return 1.0; }
    return textureSampleLevel(fog_flow_air, lin_clamp, c, 0.0).x;
}

// Interleaved gradient noise (Jimenez, "Next Generation Post Processing in
// Call of Duty: Advanced Warfare", SIGGRAPH 2014): a different jitter for
// neighbouring froxels.
fn fog_ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// `col` of a surface at `world_pos` seen through the weather's fog.
fn weather_fog(col_in: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let mode = fog_mode();
    if (mode == FOG_MODE_OFF) { return col_in; }
    // (a surface's colour below zero, as the void sea's far off at night,
    // would come out darker than the fog in front of it)
    let col = max(col_in, vec3<f32>(0.0));
    let cam = frame.camera_pos.xyz;
    if (mode == FOG_MODE_HEIGHT) { return fog_segment(col, cam, world_pos, fog_cover(world_pos)); }
    let uvw = fog_volume_uvw(world_pos);
    let slices = frame.fog_look[2].z;
    // the slice's far side holds what it integrated: a point inside the
    // first slice takes its share of it. Read up to half a slice nearer or
    // farther, by the pixel and the frame (the anti-aliasing averages it):
    // the steps from one slice to the next showed as bands across the
    // ground at a low angle
    let pixel = uvw.xy * frame.screen.xy + vec2<f32>(f32((frame.anim_clock.x / 16u) % 64u) * 5.588238);
    let k = uvw.z * slices + fog_ign(pixel) - 0.5;
    let at = vec3<f32>(clamp(uvw.xy, vec2<f32>(0.0), vec2<f32>(1.0)), clamp((k - 0.5) / slices, 0.5 / slices, 1.0 - 0.5 / slices));
    var v = textureSampleLevel(fog_volume, lin_clamp, at, 0.0);
    if (k < 1.0) { v = mix(vec4<f32>(0.0, 0.0, 0.0, 1.0), v, max(k, 0.0)); }
    if (uvw.z <= 1.0) {
        // a surface seen from sealed air through sealed air (a closed room's
        // walls from inside it) takes none: the volume's froxels, metres
        // deep, reach past the walls and brought the fog outside in
        let air = max(max(fog_air(cam), fog_air(mix(cam, world_pos, 0.5))), fog_air(world_pos));
        return mix(col, col * v.a + v.rgb, smoothstep(0.0, 0.3, air));
    }
    // past its far end: the height fog from there on, behind the volume
    let rel = world_pos - cam;
    let depth = dot(rel, frame.fog_look[3].yzw);
    let edge = cam + rel * (frame.fog_look[2].y / max(depth, 1e-3));
    return fog_segment(col, edge, world_pos, 0.0) * v.a + v.rgb;
}

// Whether a surface takes the water's fog in its own shading (apply_fog):
// everything seen from below the water, and from above what lies under it.
// The Legacy Viewer hazes the opaque scene by its own depth before the
// blended faces under the water (LLPipeline::renderGeomPostDeferred, "do
// water haze just before pre water alpha"; doWaterHaze,
// indra/newview/pipeline.cpp), and those faces fog themselves
// (applySkyAndWaterFog, class2/deferred/alphaF.glsl): each layer by its own
// depth, and the surface adds none (class3/environment/waterF.glsl). Aurora's
// surface used to fog its whole copy of the scene by the first depth under
// it: where a faint blended face lay just under the surface, the bed behind
// it lost its fog, and a sheet crossing the water plane showed its triangles.
fn water_fogs_source(world_pos: vec3<f32>) -> bool {
    if (frame_water_air().y >= 0.5) { return false; }
    if (camera_underwater()) { return true; }
    // (with the wind's waves, under the surface drawn here:
    // water_fx_under_waves_noinline)
    // (a reflection has no water drawn to ask, and what is under the still
    // water is cut away from it: the waves worked out again there, four
    // times a pixel, cost more than the rest of the reflection)
    if (water_fx_on(1u) && !in_reflection_pass()) {
        let drawn = water_drawn_over(world_pos);
        if (drawn >= 0) { return drawn == 1; }
        return water_fx_under_waves_noinline(world_pos);
    }
    // (past the connected regions, the void water's own level: far terrain)
    return world_pos.z < select(frame_water_air().z, camera_water_level(), in_water_area(world_pos.xy));
}

// Density of that fog: the under-water one from below (and for the enhanced
// absorption, which is tuned on it), the plain one from above, as
// LLSettingsVOWater::getModifiedWaterFogDensity(underwater).
fn water_source_density() -> f32 {
    return select(frame.water_fog.w, frame.water_normal.w, camera_underwater() || water_fx_on(256u));
}

fn apply_fog(col: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    return apply_fog_known(col, world_pos, water_fogs_source(world_pos));
}

// `apply_fog` for a caller that has already asked `water_fogs_source` of
// `world_pos` (`in_water`): the test is asked once. With the wind's waves it
// works the sea out at the point, and every call of it is that code again in
// the compiled shader, which the drivers' compilers pay for (an Apple GPU's
// gave up on the impostors' cards, which asked twice).
fn apply_fog_known(col: vec3<f32>, world_pos: vec3<f32>, in_water: bool) -> vec3<f32> {
    if (in_water) {
        if(!camera_underwater() && water_excluded(world_pos)){return apply_air_fog(col,world_pos);}
        let wf=water_fog_view(world_pos-frame.camera_pos.xyz,water_source_density());
        return col*wf.transmission+wf.color;
    }
    return apply_air_fog(col,world_pos);
}

// `apply_fog` for an additive layer (additive particles). What it lands on
// already holds the weather fog's light in front of it: the layer takes the
// fog's transmittance only, not that light again, or every sprite shows as a
// fog-coloured quad in thick fog. `weather_fog` is affine in its colour
// (`col * T + L`), so its light is what it gives a black surface. The haze
// and the water's fog stay as `apply_fog` has them.
// `in_water`: `water_fogs_source` of the point, asked by the caller
// (`apply_fog_known`).
fn apply_fog_additive(col: vec3<f32>, world_pos: vec3<f32>, in_water: bool) -> vec3<f32> {
    let fogged = apply_fog_known(col, world_pos, in_water);
    let weather = !in_water || (!camera_underwater() && water_excluded(world_pos));
    if (!weather || fog_mode() == FOG_MODE_OFF) { return fogged; }
    return max(fogged - weather_fog(vec3<f32>(0.0), world_pos), vec3<f32>(0.0));
}

// ------------------------------------------------------------- shadows

// frame.light_mode.z: the shadow lookup of an object offset along its
// normal-mapped normal, as before (AURORA_SHADOW_FILTER=mapped; object.wgsl
// shadow_normal).
const SHADOW_OFFSET_MAPPED: u32 = 0x200u;
// frame.light_mode.z: il_tex holds GTAO's indirect light of this frame
const SCREEN_INDIRECT: u32 = 0x400u;
// frame.light_mode.w: il_tex's alpha holds the share of the sky's ambient
// the traced probes let through (rt_gi.wgsl `cs_gi_filter`, `screen_sky`);
// the probe walk is in the bits under it
const TRACED_SKY: u32 = 0x100u;
const TRACED_INDIRECT: u32 = 0x200u; // frame.light_mode.w, main view only
const TRACED_BLEND_DEPTH: u32 = 0x400u; // the main view traces at blended receivers
// frame.light_mode.w, main view only: the lighting worked out in full where
// it is known to add nothing, as before (AURORA_LIGHT_SKIP=off, to compare;
// `light_skip`)
const LIGHT_SKIP_OFF: u32 = 0x800u;
// frame.light_mode.w, main view only: the occlusion's depth draws every
// blended face, as before (AURORA_DEPTH_FACE_CULL=off, to compare;
// object.wgsl `depth_contact_none`)
const DEPTH_FACE_CULL_OFF: u32 = 0x1000u;
// frame.light_mode.w, main view only: a face reads the maps it does not
// have and works out the sky's reflection it does not show, as before
// (AURORA_READ_SKIP=off, to compare; `read_skip`)
const READ_SKIP_OFF: u32 = 0x2000u;
// frame.light_mode.w, main view only: a blended layer lying on the surface
// behind it stands in the lighting depth at its own, as it did
// (`AURORA_RT_AB`'s `lying`, rt_shadows.rs `ab_lying_off`; object.wgsl
// `texel_lies`)
const LAYER_LYING_OFF: u32 = 0x8000u;
// frame.light_mode.w, main view only: the reflections' roughness is the
// material's own on a normal map's fine grain too, as it was
// (`AURORA_RT_AB`'s `grain`, rt_shadows.rs `ab_grain_off`; object.wgsl
// `eval_material_base`)
const GRAIN_OWN_OFF: u32 = 0x10000u;
// frame.light_mode.w, main view only: the traced reflections take the
// place of the reflection the shading gives a pixel (ssr.wgsl `fs_ssr_rt`),
// which works it out again from the G-buffer's roughness (object.wgsl
// `env_roughness`)
const TRACED_REFLECTIONS: u32 = 0x4000u;
// with it: the G-buffer holds 16-bit floats, on a device without 16
// normalized bits (renderer.rs `gbuf_format`; object.wgsl `held_normal`)
const GBUF_FLOAT: u32 = 0x40000u;
// the traced bounce and the light the probes hold of it: the larger of the
// two, not their sum (`ambient_with_bounce`, RtTuning::larger_bounce)
const TRACED_LARGER: u32 = 0x20000u;
// No live record needs the portal paths in the main view.
const NO_PORTAL: u32 = 0x200000u;
// frame.light_mode.z: normal maps on a unit, orthogonal tangent frame as the
// Legacy Viewer's per-vertex tangents (AURORA_TANGENTS, perturb_normal)
const TANGENT_UNIT: u32 = 0x800u;
// frame.light_mode.z: normal maps on the tangents of the vertices where
// they have some (object.wgsl vertex_tangent; AURORA_TANGENTS)
const TANGENT_VERTEX: u32 = 0x1000u;
// frame.light_mode.z: the sun's shadow map read as before, every texel
// against the point's own depth less two texels, on casters drawn with the
// slope's bias (AURORA_SHADOW_BIAS=texels; cascade_shadow)
const SHADOW_BIAS_TEXELS: u32 = 0x2000u;
// frame.light_mode.z: blended faces take the screen-space occlusion and
// indirect light of what lies behind them, as before (AURORA_BLEND_AO=old;
// screen_ao)
const BLEND_SCREEN_TERMS: u32 = 0x4000u;
// frame.light_mode.z: the occlusion's depth holds the blended faces opaque
// to the eye (renderer.rs, "occlusion depth"), which then take the
// screen-space terms, as the fainter ones lying on a solid surface do
// (screen_share; AURORA_BLEND_AO)
const BLEND_SCREEN_DEPTH: u32 = 0x10000u;

// frame.light_mode.z: geometric specular anti-aliasing of the objects
// (AURORA_SPECULAR_AA, specular_aa_roughness)
const SPECULAR_AA: u32 = 0x8000u;
// The point lights' share is traced (common.wgsl `local_share`).
const LOCAL_TRACED: u32 = 0x1000000u;
// With it: how many of the frame's first lights hold those the share is of,
// less one, in these bits (lamp_casters.rs `listed`; `light_cast` tells which
// of them, and the others are not shadowed), and whether the projectors' beams take it
// (`projector_at`). The bits above LOCAL_TRACED: those below are flags
// (types.rs `the_flags_of_the_light_mode_word_share_no_bit`).
const TRACED_LIGHTS_SHIFT: u32 = 25u;
const TRACED_LIGHTS_BITS: u32 = 0x3Fu;
const PROJECTORS_TRACED: u32 = 0x80000000u;

// Geometric specular anti-aliasing (Kaplanyan & Hoffman 2016, "Stable
// Geometric Specular Antialiasing with Projected-Space NDF Filtering", in
// the form Filament gives it, normalFiltering): where the shading normal
// turns faster than a pixel, the highlight is widened so it no longer
// shimmers from one frame to the next. The kernel adds to the GGX lobe's
// alphaÂ², capped, so a large smooth surface keeps its highlight. Only the
// change a pixel cannot resolve counts: below SPECULAR_AA_FLOOR (a normal
// turning about 0.06 rad per pixel: an object some 35 pixels across, or a
// normal map's relief seen from afar) nothing changes, so a polished ball
// up close keeps its pinpoint highlights. The
// variance a normal map's coarser mips lose (their averaged normals are
// shorter than 1: Toksvig) joins it; a normal a few percent short at its
// finest level is the map's own quantization and is left out.
const SPECULAR_AA_VARIANCE: f32 = 0.15;
const SPECULAR_AA_THRESHOLD: f32 = 0.2;
const SPECULAR_AA_FLOOR: f32 = 0.001;
const SPECULAR_AA_TOKSVIG_FROM: f32 = 0.985;

// The screen-space variance of the shading normal, read where control flow
// is still uniform (the derivatives need it).
fn normal_variance(n: vec3<f32>) -> f32 {
    let du = dpdx(n);
    let dv = dpdy(n);
    return SPECULAR_AA_VARIANCE * (dot(du, du) + dot(dv, dv));
}

// The variance a normal map sample of length `map_len` stands for.
fn toksvig_variance(map_len: f32) -> f32 {
    let len = clamp(map_len, 1e-3, 1.0);
    return max(SPECULAR_AA_TOKSVIG_FROM - len, 0.0) / len;
}

// How many texels of its normal map a pixel covers along its longer side,
// from which the map's relief counts as a grain the pixel cannot resolve,
// and from which all of it does (object.wgsl `eval_material_base`). Under
// half a texel a pixel the relief is drawn over several pixels: a mirror
// shows it whole.
const GRAIN_TEXELS_FROM: f32 = 0.5;
const GRAIN_TEXELS_ALL: f32 = 1.0;
// The level of the map the grain is read from, above the one whose texels
// are a pixel wide: texels of two pixels, which hold the pixel, what the
// jitter adds around it and its neighbours' share, and whose filtered read
// changes smoothly from a pixel to the next (no dot of mirror in a grained
// face, no dot of grain in a mirror).
const GRAIN_LOD: f32 = 1.0;
// The widest roughness a grain gives the reflections: the one to which the
// glossy rays' share is whole (ssr.wgsl `gloss_share`). A polished face with
// a grain then reflects, blurred, the room its rays meet. Past it the
// probes' image takes over, which is not the room's own: a grained panel
// showed paler than the dark room around it.
const GRAIN_ROUGH_MAX: f32 = 0.45;

// Perceptual roughness widened by the normal's variance.
fn specular_aa_roughness(perceptual: f32, variance: f32) -> f32 {
    let kernel = min(2.0 * max(variance - SPECULAR_AA_FLOOR, 0.0), SPECULAR_AA_THRESHOLD);
    let a = perceptual * perceptual;
    return sqrt(sqrt(clamp(a * a + kernel, 0.0, 1.0)));
}

// The same for a legacy material's glossiness (its Blinn-Phong exponent is
// glossÂ² Ã— 368, ll_light_func): through the GGX alpha of the same lobe
// width, alpha = sqrt(2 / (e + 2)), and back. Without variance the
// glossiness comes back unchanged.
fn specular_aa_gloss(gloss: f32, variance: f32) -> f32 {
    let e = gloss * gloss * 368.0;
    let alpha = sqrt(2.0 / (e + 2.0));
    let p = specular_aa_roughness(sqrt(alpha), variance);
    let a2 = max(p * p, 1e-4);
    let e2 = max(2.0 / (a2 * a2) - 2.0, 0.0);
    return clamp(sqrt(e2 / 368.0), 0.0, 1.0);
}

// The normal of the face the fragment is on, and how flat its surface is
// there (1 flat, 0 round), for its shadow (`cascade_shadow`,
// shadow_plane.wgsl). Zero where the face is not in the shadow map or its
// plane is not known.
var<private> shadow_face: vec3<f32> = vec3<f32>(0.0);
var<private> shadow_flat: f32 = 0.0;
// The mesh's smooth normal there, whatever a normal map does to the shading's:
// known where `shadow_face` is.
var<private> shadow_smooth: vec3<f32> = vec3<f32>(0.0);

// Whether the shadow map read was drawn with the slope's bias: a probe's
// face has its own, and AURORA_SHADOW_BIAS=texels draws the cascades so.
fn shadow_casters_biased() -> bool {
    return (frame_light_mode_z() & SHADOW_BIAS_TEXELS) != 0u
        || (in_reflection_pass() && dot(frame.clip_plane.xyz, frame.clip_plane.xyz) < 0.5);
}

// Sets `shadow_face`, `shadow_flat` and `shadow_smooth` for a fragment drawn at
// `clip` (its builtin position), for the surfaces the shadow map holds: the
// objects and the terrain. Called where control flow is still uniform (the
// derivatives need it). `normal`: the vertices', interpolated.
//
// Over a flat face one over the clip w is linear on the screen, a x + b y + c,
// and w is a row of the view projection: so the face's plane is that row's
// combination of the x, y and w rows, and its normal comes out of three
// numbers of the fragment. Two derivatives of the position would do, but far
// from the region's origin (a skybox) its rounding is as large as a pixel's
// step, and the plane would shake from pixel to pixel.
fn set_shadow_surface(clip: vec4<f32>, world_pos: vec3<f32>, normal: vec3<f32>) {
    set_shadow_surface_for(clip, world_pos, normal, true);
}

fn set_shadow_surface_for(clip: vec4<f32>, world_pos: vec3<f32>, normal: vec3<f32>, needed: bool) {
    if (!SHADOW_PATH || frame_params_z() < 0.5) {
        return;
    }
    // the size of the pass's target (the water's reflection and the mirror
    // have their own)
    let size = select(frame.screen, frame.sky_star_pass, frame.sky_star_pass.x > 0.0);
    let x = dpdx(clip.w);
    let y = dpdy(clip.w);
    // how much the smooth normal turns per metre of surface: nothing over a
    // flat face, whatever the rounding of the position
    let n = normal * inverseSqrt(max(dot(normal, normal), 1e-30));
    let nx = dpdx(n);
    let ny = dpdy(n);
    let px = dpdx(world_pos);
    let py = dpdy(world_pos);
    if (!needed || shadow_casters_biased()) {
        return;
    }
    let gx = x * size.x * 0.5;
    let gy = -y * size.y * 0.5;
    let turn = vec2<f32>(length(nx), length(ny));
    let step = vec2<f32>(length(px), length(py));
    let at = vec2<f32>(clip.x * size.z * 2.0 - 1.0, 1.0 - clip.y * size.w * 2.0);
    let gw = clip.w - gx * at.x - gy * at.y;
    let m = frame.view_proj;
    let f = gx * vec3<f32>(m[0].x, m[1].x, m[2].x) + gy * vec3<f32>(m[0].y, m[1].y, m[2].y) + gw * vec3<f32>(m[0].w, m[1].w, m[2].w);
    let l = dot(f, f);
    if (l > 1e-30) {
        let bend = turn / max(step, vec2<f32>(1e-4));
        shadow_face = f * inverseSqrt(l);
        shadow_flat = plane_flatness(max(bend.x, bend.y));
        shadow_smooth = n;
    }
}

// Shadow of one cascade (1 lit, 0 shadowed); -1 when the point is outside
// its tile, so that a blend never takes light from a cascade that does not
// see the point.
fn cascade_shadow(world_pos: vec3<f32>, n: vec3<f32>, cascade: u32) -> f32 {
    // from the point itself on a flat face, from a little off the surface
    // on a round one
    let bias_n = n * (0.02 + 0.04 * f32(cascade)) * (1.0 - shadow_flat);
    let m = frame.cascade_vp[cascade];
    let lp = m * vec4<f32>(world_pos + bias_n, 1.0);
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z < 0.0 || ndc.z > 1.0) {
        return -1.0;
    }
    // texel of a tile, in tile coordinates
    let texel = 2.0 / f32(textureDimensions(shadow_map).x);
    // half extent of the cascade in metres: orthographic, so the first row
    // of its matrix is the light's right axis divided by it
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let radius = 1.0 / max(length(row_x), 1e-6);
    let span = shadow_span(radius, texel);
    let taps = shadow_taps(span, texel);
    // On a flat face each texel is compared with its plane; on a round one,
    // and where there is no face (the water, the snow, the wind's debris),
    // with the point's own depth, less two texels of the cascade along the
    // light and as much again per texel of slope. The depth range of a
    // cascade is its square plus CASCADE_DEPTH_PAD on each side (about 810 m
    // for the finest), so a fixed 0.0005 of it, as the first versions had,
    // was about 0.4 m: a point only fell in shadow behind a caster more than
    // 0.4 m nearer the sun. The Second Life viewer biases by a fixed 0.004 of
    // a shadow range fitted to the scene (RenderShadowBias, shadowUtil.glsl
    // pcfShadow).
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let slack = select(2.0, 0.0, shadow_casters_biased());
    let plane = shadow_plane(shadow_face, shadow_flat, n, slack, row_x, row_y, row_z, 2.0 * radius * texel);
    return shadow_plane_light(shadow_map, point_clamp, cascade, uv, ndc.z, span, taps, plane);
}

// The motion of a pixel on the screen from its clip positions, this frame's
// and the last frame's: in uv units (y down), what to take from its uv to
// find where the last frame drew it. None for a point that was behind the
// camera.
fn screen_motion(cur: vec4<f32>, prev: vec4<f32>) -> vec2<f32> {
    if (prev.w <= 1e-6 || cur.w <= 1e-6) {
        return vec2<f32>(0.0);
    }
    return (cur.xy / cur.w - prev.xy / prev.w) * vec2<f32>(0.5, -0.5);
}

// The view shown instead of the image (frame.light_mode.z, Preferences â€º
// Debug), or `col`.
// 1 (also AURORA_DEBUG_SHADOWS): the cascade each pixel reads â€” red, green,
// blue from the finest, mixed where two are blended, black beyond the
// shadow distance â€” darkened where the pixel is in shadow. The choice
// mirrors shadow_factor.
// 2: the ambient occlusion of the screen alone, light grey where nothing is
// occluded (and everywhere when the effect is off), whatever the exposure
// of the sky; cubed, the occlusion being too faint to read as it is.
fn debug_view(col: vec3<f32>, world_pos: vec3<f32>, n: vec3<f32>, vertex_depth: f32, frag: vec2<f32>) -> vec3<f32> {
    let view = frame_light_mode_z() & 0xffu;
    if (!DEBUG_PATH || view == 0u) {
        return col;
    }
    if (view == 2u) {
        let ao = screen_ao(frag);
        return vec3<f32>(ao * ao * ao * 0.8 / max(frame.params.x, 1e-3));
    }
    let splits = frame.cascade_splits;
    var own_depth = vertex_depth;
    if (splits.w > 0.5) {
        own_depth = distance(world_pos, frame.camera_pos.xyz);
    }
    var w = vec3<f32>(0.0);
    if (own_depth <= splits.z) {
        var k = 0u;
        if (own_depth > splits.x) { k = 1u; }
        if (own_depth > splits.y) { k = 2u; }
        w[k] = 1.0;
        if (k < 2u) {
            let start = select(0.0, splits.x, k == 1u);
            let end = select(splits.x, splits.y, k == 1u);
            let band = (end - start) * 0.15;
            let t = clamp((own_depth - (end - band)) / max(band, 1e-4), 0.0, 1.0);
            w[k] = 1.0 - t;
            w[k + 1u] = t;
        }
    }
    return w * (0.12 + 0.88 * sun_shadow(world_pos, n, vertex_depth, frag));
}

// How much of the contact shadows' mask the fragment being shaded takes: 1
// on the surface of the depth the mask was made from (the prepass, and the
// blended faces opaque to the eye drawn over it: blend_screen_share), 0 on
// a more transparent blended face, unless it lies on a solid surface: as
// `screen_share`, and for the same reason (the skin under a fading layer
// is in the shadow).
var<private> contact_share: f32 = 1.0;

// How much of the traced sun's glass the fragment takes with its shadow
// (`sun_shadow`): all on the surface the mask was traced for, none on a
// blended layer that only lies on it (`contact_share` from
// `on_occlusion_surface`). The glass in that surface's mask is mostly the
// layer itself: a sea's foam lying on the sand went dark in its own
// shadow (2026-11-22, grid report of beta6). As the Legacy Viewer, whose
// blended face is lit where its own texel casts in the shadow map, the
// sand under it in the shadow. Another pane's tint over the layer is lost
// with it.
var<private> contact_glass: f32 = 1.0;

// A uniform pane inherits the room lighting of the surface behind it. At
// a hole in an otherwise solid texture that surface can be much farther
// away, e.g. the wall behind a head. Apply its mask only where it also
// represents the layer being shaded.
var<private> traced_room_share: f32 = 1.0;
// Screen GI describes one receiver per pixel. Overlapping rigged alpha cards
// instead take their ambient light from the environment probes at the
// fragment, and the traced indirect light of their skeleton's place
// (`read_fiber_place`).
var<private> screen_gi_weight: f32 = 1.0;
// What such a card takes for the share `screen_gi_weight` leaves: what it
// sees of the sky (x) and how open its place is (y), and the light the
// faces around bounce onto it. The whole sky and no bounce without a place
// of its own, as before it had one.
var<private> fiber_sky: vec2<f32> = vec2<f32>(1.0);
var<private> fiber_bounce: vec3<f32>;
var<private> layer_sky: vec2<f32> = vec2<f32>(1.0);
var<private> layer_bounce: vec3<f32>;

var<private> layer_lamps: vec3<f32> = vec3<f32>(1.0);
var<private> layer_sun: vec4<f32> = vec4<f32>(1.0);
var<private> has_layer_direct: bool;
var<private> layer_ao: f32 = 1.0;
// A fiber that misses the foreground guide falls back to the sun's shadow
// maps at its fragment (`layer_confidence`), and to the lamps' shadow of the
// nearest strand in its pixel, then to unshadowed local lighting
// (`layer_lamp_share`).
var<private> fiber_direct: bool;
var<private> layer_confidence: f32;
var<private> layer_lamp_share: f32;

// How far behind the strand the guide holds another one takes its lamps'
// shadow whole, and where it takes none of it (m): a hair's depth. And how
// little it counts beside a texel that is the fragment's own.
const STRAND_REACH: vec2<f32> = vec2<f32>(0.2, 0.4);
const STRAND_LEAST: f32 = 1e-3;

// The guide holds two see-through surfaces a pixel: the nearest one in its
// upper half and, of the rigged ones, the furthest in its lower half
// (rt_lights.wgsl `cs_layer_direct`): the top a hair hangs before, the
// strands against a neck. A fragment takes what was traced on the one it
// is of; one between the two, theirs by how near each is.
fn read_layer_direct(frag: vec2<f32>, dist: f32) {
    let size = vec2<i32>(textureDimensions(layer_direct_tex)) / vec2<i32>(1, 2);
    let at = screen_uv(frag) * vec2<f32>(size) - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    var sun = vec4<f32>(0.0);
    var lamps = vec3<f32>(0.0);
    var weights = 0.0;
    var lamp_weights = 0.0;
    var lamp_share = 0.0;
    var ao = 0.0;
    var ao_weights = 0.0;
    // The legacy AO buffer is spatially filtered. Filter its samples on this
    // receiver too, including near its edge where the next pixel is the floor.
    let border = select(0, 1, !fiber_direct && frame_misc().x > 0.5 && frame_misc().x < 1.5);
    let side = 2 + 2 * border;
    let near = side * side;
    for (var k = 0; k < near + select(0, near, fiber_direct); k++) {
        // (most fragments lie on the nearest surface)
        if (k == near && weights > 0.999) { break; }
        let pos = vec2<i32>(k % side, (k / side) % side) - border;
        let q = clamp(base + pos, vec2<i32>(0), size - 1) + vec2<i32>(0, select(0, size.y, k >= near));
        let packed = textureLoad(layer_direct_tex, q, 0);
        if (packed.x == 0u || ((packed.w & 1u) != 0u) != fiber_direct) { continue; }
        let there = bitcast<f32>(packed.x);
        let on = layer_on_surface(dist, there);
        let offset = abs(vec2<f32>(pos) - f);
        let local = unpack4x8unorm(packed.z);
        let wide = max(vec2<f32>(0.0), 2.0 - offset);
        let aw = wide.x * wide.y * on;
        ao += local.w * aw;
        ao_weights += aw;
        let bilinear = max(vec2<f32>(0.0), 1.0 - offset);
        let w = bilinear.x * bilinear.y * on;
        sun += unpack4x8unorm(packed.y) * w;
        weights += w;
        // (the second bit: `AURORA_RT_AB`'s `strands` taken out)
        var strand = 0.0;
        if (fiber_direct && (packed.w & 2u) == 0u && bilinear.x * bilinear.y > 0.0) {
            let gap = abs(there - dist);
            strand = 1.0 - smoothstep(STRAND_REACH.x, STRAND_REACH.y, gap);
            lamp_share = max(lamp_share, strand);
            strand *= SCREEN_LAYER_REACH / max(gap, SCREEN_LAYER_REACH);
        }
        let lw = bilinear.x * bilinear.y * max(on, STRAND_LEAST * strand);
        lamps += local.rgb * lw;
        lamp_weights += lw;
    }
    layer_lamp_share = max(lamp_share, min(weights, 1.0));
    if (lamp_weights > 0.0) {
        layer_lamps = lamps / lamp_weights;
    }
    if (weights > 1e-5) {
        // Transmission is conditional on the sun ray arriving, as it is
        // for the primary shadow history. Keep the shadow factor separate.
        layer_sun = vec4<f32>(sun.rgb / max(sun.w, 1e-6), sun.w / weights);
        layer_ao = ao / max(ao_weights, 1e-5);
        has_layer_direct = true;
        layer_confidence = min(weights, 1.0);
    }
}

// Bilinear reconstruction on the translucent surface alone. A texel
// can belong to another layer or to no layer at all at a silhouette.
fn sky_at_layer(frag: vec2<f32>, distance_to_eye: f32) -> vec2<f32> {
    // (under the two images, the rows of `read_fiber_place`)
    let size = (vec2<i32>(textureDimensions(gi_open_tex)) - vec2<i32>(0, FIBER_ROWS)) / vec2<i32>(1, 2);
    let at = screen_uv(frag) * vec2<f32>(size) - 0.5;
    let base = vec2<i32>(floor(at));
    let f = fract(at);
    var sum = vec2<f32>(0.0);
    var bounced = vec3<f32>(0.0);
    var weights = 0.0;
    for (var y = 0; y <= 1; y++) {
        for (var x = 0; x <= 1; x++) {
            let q = clamp(base + vec2<i32>(x,y), vec2<i32>(0), size - 1);
            let v = textureLoad(gi_open_tex, q, 0);
            if (v.r > 0.0) {
                let w = select(1.0-f.x, f.x, x == 1) * select(1.0-f.y, f.y, y == 1) *
                    layer_on_surface(distance_to_eye, v.r);
                sum += v.ba * w;
                bounced += textureLoad(gi_open_tex, q + vec2<i32>(0, size.y), 0).rgb * w;
                weights += w;
            }
        }
    }
    layer_bounce = bounced / max(weights, 1e-6);
    return select(vec2<f32>(1.0), sum / max(weights, 1e-6), weights > 1e-5);
}

// The table of `read_fiber_place`: its slots, the slots after its own a
// skeleton may stand in, and its rows (rt_shadows.rs `FIBER_SLOTS`,
// `FIBER_PROBES`, `FIBER_ROWS`).
const FIBER_SLOTS: u32 = 64u;
const FIBER_PROBES: u32 = 4u;
const FIBER_ROWS: i32 = 13;

// The traced indirect light of the place of the skeleton whose palette
// starts at `base`, for a see-through rigged layer of it turned along `n`
// (`fiber_sky`, `fiber_bounce`): what rt_gi.wgsl `fiber_place` read from
// the probes about the skeleton's chest, in the rows under the layers'
// light. A slot's first row names its skeleton; the six after hold the
// light along each axis and its opposite, and the six last how open the
// place is that way, which the three that `n` faces give by the squares
// of its components (an ambient cube). Left as they are for a skeleton
// with no slot (far from the eye among many, or not traced).
fn read_fiber_place(base: u32, n: vec3<f32>) {
    let size = vec2<i32>(textureDimensions(gi_open_tex));
    let top = size.y - FIBER_ROWS;
    if (top <= 0 || size.x < i32(FIBER_SLOTS)) {
        return;
    }
    let first = (base * 0x9E3779B1u) >> 26u;
    for (var k = 0u; k < FIBER_PROBES; k++) {
        let x = i32((first + k) % FIBER_SLOTS);
        let head = textureLoad(gi_open_tex, vec2<i32>(x, top), 0);
        if (head.a <= 0.0) {
            return;
        }
        if (u32(head.r) + (u32(head.g) << 11u) != base) {
            continue;
        }
        let rows = vec3<i32>(1, 2, 3) + select(vec3<i32>(3), vec3<i32>(0), n >= vec3<f32>(0.0));
        let w = n * n / max(dot(n, n), 1e-6);
        let light = textureLoad(gi_open_tex, vec2<i32>(x, top + rows.x), 0) * w.x
            + textureLoad(gi_open_tex, vec2<i32>(x, top + rows.y), 0) * w.y
            + textureLoad(gi_open_tex, vec2<i32>(x, top + rows.z), 0) * w.z;
        let open = textureLoad(gi_open_tex, vec2<i32>(x, top + 6 + rows.x), 0).r * w.x
            + textureLoad(gi_open_tex, vec2<i32>(x, top + 6 + rows.y), 0).r * w.y
            + textureLoad(gi_open_tex, vec2<i32>(x, top + 6 + rows.z), 0).r * w.z;
        fiber_sky = clamp(vec2<f32>(light.a, open), vec2<f32>(0.0), vec2<f32>(1.0));
        fiber_bounce = max(light.rgb, vec3<f32>(0.0));
        return;
    }
}

// What the solid surface in the fragment's pixel sees of the sky (x) and
// what its reflection sees of the place (y), as its own rays say
// (rt_gi.wgsl `gi_sky_pixel`, brought up by `cs_gi_filter`).
fn solid_sky(frag: vec2<f32>) -> vec2<f32> {
    let uv = screen_uv(frag);
    return clamp(vec2<f32>(textureSampleLevel(il_tex, lin_clamp, uv, 0.0).a,
                           textureSampleLevel(gi_reflection_open_tex, lin_clamp, uv, 0.0).r), vec2<f32>(0.0), vec2<f32>(1.0));
}

fn room_mask_share(alpha: f32, mean_alpha: f32, receiver_share: f32) -> f32 {
    let fade = blend_screen_share(mean_alpha) * smoothstep(0.0, 1.0 - SCREEN_SOLID_ALPHA, mean_alpha - alpha);
    return mix(1.0, receiver_share, fade);
}

// A background still supplies 12% of the colour at the ordinary 0.88
// depth cutoff. Keep tracing there until its contribution to the pixel
// is under one alpha code. The foreground has its own lighting receiver.
fn traced_fade_coverage(alpha: f32, mean: f32, variation: f32) -> f32 {
    if (mean < SCREEN_SOLID_ALPHA || variation <= 1.0 / 255.0) { return alpha; }
    let opaque = smoothstep(254.0 / 255.0, 1.0, alpha);
    return min(alpha, mix(SCREEN_BLEND_ALPHA - 0.01, 1.0, opaque));
}

// The sun's contact shadow at a pixel of the main view (contact_shadows.rs):
// what the shadow map is too coarse to show, taken as the darker of the
// two (sun_shadow). 1 elsewhere: other views, blended faces, off.
fn contact_visibility(frag: vec2<f32>) -> f32 {
    if (!SHADOW_PATH || !SCREEN_PATH || frame_contact().x < 0.5 || in_reflection_pass()) {
        return 1.0;
    }
    let p = vec2<i32>(frag);
    let size = vec2<i32>(textureDimensions(contact_tex));
    if (any(p < vec2<i32>(0)) || any(p >= size)) {
        return 1.0;
    }
    return 1.0 - textureLoad(contact_tex, p, 0).r;
}

// The light the contact shadows leave at a pixel of the main view whose
// shadow map lets `light` through: the darker of the two.
//
// Where the caster is further than a contact, or the march's ray passed
// further behind it than its shell, the mask only holds a guess
// (contact_shadows.wgsl `caster_guess`), and the map settles it. The map is
// coarse: under a foot its filter, up to six texels wide, is half open where
// the ground is in full shade, and the shadow began a few centimetres away
// from the foot. Where the ray would have gone through the caster (`.b`) a
// map a fifth dark is in the shade, where it went by behind it (`.a`) a map
// over half dark; and where the map is lit there is no shadow, as beside a
// thin thing.
fn contact_light(light: f32, n: vec3<f32>, frag: vec2<f32>) -> f32 {
    if (!SHADOW_PATH || !SCREEN_PATH || frame_contact().x < 0.5 || in_reflection_pass()) {
        return light;
    }
    let p = vec2<i32>(frag);
    let size = vec2<i32>(textureDimensions(contact_tex));
    if (any(p < vec2<i32>(0)) || any(p >= size)) {
        return light;
    }
    let mask = textureLoad(contact_tex, p, 0);
    let dark = 1.0 - light;
    let guess = max(mask.b * smoothstep(0.02, 0.2, dark), mask.a * smoothstep(0.05, 0.6, dark));
    let shade = max(mask.r, guess);
    return min(light, 1.0 - shade * contact_share * contact_facing(n));
}

// How much of the contact shadow a surface takes where the light grazes it:
// all on a flat one and on a round one that faces the light, less and less
// over the last CONTACT_GRAZE (the sine of the light's height over the
// surface, 14 degrees) before a round one turns from it.
//
// The contact shadows are told face by face: the faces of a mesh turned from
// the light take none (contact_shadows.wgsl `turned_from_light`), the ones
// beside them do. The mesh's smooth normal lights both alike, so the edge of
// a shadow there followed the triangles of a body or of its clothes in steps
// (grid report of 2026-12-27). By the smooth normal it is gone before the
// first face turns. A flat surface (the ground under a low sun) has no such
// faces and keeps all of it.
//
// `n` is the shading's normal: the smooth one is the mesh's as it is stored,
// away from the eye on the inside of a double-sided cape or skirt, whose
// light goes by the side seen (object.wgsl `eval_material_base`).
const CONTACT_GRAZE: f32 = 0.25;

fn contact_facing(n: vec3<f32>) -> f32 {
    if (dot(shadow_smooth, shadow_smooth) < 0.5) {
        return 1.0;
    }
    let height = dot(shadow_smooth * sign(dot(shadow_smooth, n)), frame.sun_dir.xyz);
    return mix(smoothstep(0.0, CONTACT_GRAZE, height), 1.0, shadow_flat);
}

// What arrives of the point lights' and the projectors' red, green and
// blue at a pixel of the main view: the traced lights' tint (rt_lights.wgsl, `.gba` of the traced
// mask). 1 elsewhere: other views, without the traced lights.
fn local_share(frag: vec2<f32>) -> vec3<f32> {
    if (!local_traced(frag)) {
        return vec3<f32>(1.0);
    }
    let p = vec2<i32>(frag);
    let size = vec2<i32>(textureDimensions(contact_tex));
    if (any(p < vec2<i32>(0)) || any(p >= size)) {
        return vec3<f32>(1.0);
    }
    if (!FOLD_BLEND_SHADE) {
        return textureLoad(contact_tex, p, 0).gba;
    }
    if (fiber_direct) {
        // The solid-depth pixel can be the shirt or arm behind a curl. Its
        // lamp visibility stays with that surface even if their depths nearly match.
        return mix(vec3<f32>(1.0), layer_lamps, layer_lamp_share);
    }
    return mix(layer_lamps, textureLoad(contact_tex, p, 0).gba, traced_room_share);
}

// Whether `local_share` is traced at this pixel, the projectors' beams'
// shadows with it (`projector_at`). On every face of the main view, a
// blended one and the snow included: such a face, which the mask was not
// traced for (`contact_share` 0), takes the share of the solid surface
// behind it. Unshadowed, the hair and veils of an avatar in a closed room
// took a lamp outside through the walls. The limit, chosen by the human
// (2026-11-22): a lit veil in front of a wall in a lamp's shadow is
// darkened with the wall. An Aurora difference: the Legacy Viewer shadows
// no point light, on any face.
fn local_traced(frag: vec2<f32>) -> bool {
    // (the uniform in a folded pipeline too: folded, `blend once` is slower)
    return TRACE_PATH && (frame_light_mode_z_uniform() & LOCAL_TRACED) != 0u && !in_reflection_pass();
}

// Whether the shader reads what the ray tracer made: the traced sun's mask
// and glass, the lamps' share, the traced indirect light and sky, the
// blended layers' direct light. `true` here; while the settings trace
// nothing (rt_shadows.rs `traced`) the scene's pipelines are compiled from
// this source with the line below set to `false` (renderer.rs
// `common_shader_for`), as `SOFT_PATH` is. Those reads and the registers
// they hold then leave the shaders: on an integrated GPU the object
// shaders spill fewer registers with ray tracing off. The line is matched
// as it stands.
const TRACE_PATH: bool = true;

// Whether the frame's `light_mode.w` holds one of the traced bits (TRACED_SKY,
// TRACED_INDIRECT, TRACED_BLEND_DEPTH, TRACED_REFLECTIONS): never in a shader
// without the traced path.
fn traced_mode(bits: u32) -> bool {
    return TRACE_PATH && (frame_light_mode_w() & bits) != 0u;
}

// Only the larger-bounce comparison needs to separate the lit part of
// the irradiance. Keep the bit here so folding can resolve it without
// propagating arguments through traced_mode.
fn larger_bounce() -> bool {
    return TRACE_PATH && (frame_light_mode_w() & TRACED_LARGER) != 0u;
}

// How much of its shadow light `i` of the frame casts in the traced share: 0
// for a light the share is not of, less than 1 while its shadow comes or goes
// (lamp_casters.rs). The tracer weighs the light by as much (rt_shadows.rs
// `shadow_casters`), so the two add up to the light's own.
fn light_cast(i: i32) -> f32 {
    // (none past the uniform's lights: a long list's are not traced)
    if (LIGHTS_PATH && i >= 64) { return 0.0; }
    let listed = u32(i) <= ((frame_light_mode_z() >> TRACED_LIGHTS_SHIFT) & TRACED_LIGHTS_BITS);
    return select(0.0, frame.light_casts[i >> 2u][i & 3], listed);
}

// Point light `i` of the frame with its colour times `share` (local_share),
// by as much as the share is of it.
fn shared_light(i: i32, share: vec3<f32>) -> Light {
    var lt = frame_light(i);
    // In this module local_share is always white, so no caster can
    // change the light. Leave its colour alone.
    if (!TRACE_PATH) { return lt; }
    let s = mix(vec3<f32>(1.0), share, light_cast(i));
    lt.color_falloff = vec4<f32>(lt.color_falloff.rgb * s, lt.color_falloff.w);
    return lt;
}

// The colour the glass gives the sunlight at this pixel, which `sun_shadow`
// reads with the traced shadow and the shading multiplies the sun by
// (`shade_pbr`, the classic sky's `ll_classic_sun_ambient`,
// `ll_classic_pbr`, a legacy face's highlights): 1 where the sun is not
// traced or meets no glass.
var<private> sun_glass: vec3<f32> = vec3<f32>(1.0);

// Whether this shader reads the soft shadows: the sun's mask and the
// projectors' filter. `true` here; while the option is off the scene's
// pipelines are compiled from this source with the line below set to `false`
// (renderer.rs `common_shader_for`), so the soft branches and their
// registers are not in the shaders of a frame that never takes them. The
// line is matched as it stands.
const SOFT_PATH: bool = true;

// Whether the shader has the shadow filter of a light with a size
// (softbox_shadow.wgsl). `true` here; while no projector with a size has a
// shadow map the scene's pipelines are compiled with the line below set to
// `false` (shader_paths.rs), as `SOFT_PATH` is, so that a frame without a
// softbox runs none of it. The line is matched as it stands.
const SOFTBOX_PATH: bool = true;

// Whether the shader reads the sun's shadow maps (and, through them, the
// contact shadows and the projectors' shadows, drawn only with them). `true`
// here; while the settings draw no sun shadows (`shadow_resolution` 0: the
// Medium, Low and Potato levels, the level of an integrated GPU) the scene's
// pipelines are compiled with the line below set to `false` (renderer.rs
// `common_shader_for`), as `SOFT_PATH` is: the cascades' filters leave the
// object shaders, and their registers with them. The line is matched as it
// stands.
const SHADOW_PATH: bool = true;

// The other optional features' paths, `true` here; the scene's pipelines
// are compiled with those the frames have not used for a while set to
// `false` (shader_paths.rs, renderer.rs `common_shader_for`). Each is ANDed
// into the runtime test of its feature, so a frame with the feature off
// draws the same with or without it; without it, Apple's compiler no longer
// sizes the registers of every object shader for code the frame never runs
// (spills of 1 to 1.5 KB a thread on an M6). The lines are matched as they
// stand, and so are the tests of every path (`SOFT_PATH`, `TRACE_PATH` and
// `SHADOW_PATH` too): `!X_PATH || `, `X_PATH && ` and one-line
// `if (!X_PATH) { … }`. A path that is on leaves its tests out of the
// source (`ShaderPaths::apply`): naga writes `!true || a` as branches of
// its own, which Apple's M5 compiler crashed on (fs_reflect, #5549).
const SCREEN_PATH: bool = true;   // SSAO / GTAO, contact shadows, screen GI
const PROBE_PATH: bool = true;    // reflection probes
const MIRROR_PATH: bool = true;   // the planar mirror
const WATER_FX_PATH: bool = true; // water effects (caustics, the light under it)
const WEATHER_PATH: bool = true;  // Aurora Weather's fog
const DEBUG_PATH: bool = true;    // debug views, light tile and NaN checks
const LIGHTS_PATH: bool = true;   // more local lights than the uniform's 64

// The sun's soft shadow at a pixel of the main view (soft_shadows.wgsl): the
// light the mask lets through, or -1 where it does not hold for the surface
// being shaded: it was made for the surface of the depth prepass at that
// pixel, so it is read where the two are at the same distance from the
// camera only (a blended face in front of it, an MSAA sample of another
// surface, a reflection or a probe, which have `soft.x == 0`).
fn soft_shadow(world_pos: vec3<f32>, frag: vec2<f32>) -> f32 {
    // (a blended face outside the occlusion depth keeps the filter of before)
    if (!SOFT_PATH || frame_soft().x < 0.5 || screen_share <= 0.0) {
        return -1.0;
    }
    let p = vec2<i32>(frag);
    let size = vec2<i32>(textureDimensions(soft_tex));
    if (any(p < vec2<i32>(0)) || any(p >= size)) {
        return -1.0;
    }
    // the surface's distance as an f16 in the high 16 bits (negative: the
    // sky), the light in the low 10, as soft_shadows.wgsl `store` writes
    let texel = textureLoad(soft_tex, p, 0).x;
    let stored = unpack2x16float(texel >> 16u).x;
    let d = distance(world_pos, frame.camera_pos.xyz);
    if (stored < 0.0 || abs(stored - d) > max(0.01 * d, 0.02)) {
        return -1.0;
    }
    return f32(texel & 1023u) / 1023.0;
}

// The sun's shadow of an opaque surface of the main view: the ray-traced
// mask where the view traces it (rt_shadows.rs; the contact shadows are
// in it), else the shadow map (its soft mask where that holds) and the
// contact shadows where they are on; then the shadow intensity
// (Preferences, or the photo's).
fn sun_shadow(world_pos: vec3<f32>, n: vec3<f32>, vertex_depth: f32, frag: vec2<f32>) -> f32 {
    // (what the path below gives without the shadows: nothing traced, no
    // mask, `shadow_factor` 1)
    if (!SHADOW_PATH) { return 1.0; }
    if (TRACE_PATH && !FOLD_BLEND_SHADE && frame_contact().z > 0.5 && frame_params_z() > 0.5 && !in_reflection_pass()) {
        let p = vec2<i32>(frag);
        let size = vec2<i32>(textureDimensions(sun_glass_tex));
        if (all(p >= vec2<i32>(0)) && all(p < size)) {
            sun_glass = textureLoad(sun_glass_tex, p, 0).rgb;
        }
        let traced = contact_visibility(frag);
        return select(traced, shadow_lift(traced), frame_sky_ll().x < 0.5);
    }
    let has_blend_rt = TRACE_PATH && FOLD_BLEND_SHADE && traced_mode(TRACED_BLEND_DEPTH);
    let use_fiber = has_blend_rt && fiber_direct;
    let use_layer = has_blend_rt && has_layer_direct;
    // the traced mask holds where the surface is the prepass's
    let use_traced = TRACE_PATH && frame_contact().z > 0.5 && frame_params_z() > 0.5
        && (contact_share > 0.0 || use_layer) && !in_reflection_pass();
    var soft_s = -1.0;
    if (!use_fiber && !use_traced) {
        soft_s = soft_shadow(world_pos, frag);
    }
    // Single `shadow_factor` call site across all fallback paths so Metal does
    // not inline multiple copies of the PCF cascade loop in `fs_blend`.
    let need_map = (use_fiber && layer_confidence < 1.0)
        || (!use_fiber && use_traced && !use_layer && contact_share < 1.0)
        || (!use_fiber && !use_traced && soft_s < 0.0);
    var map_s = 1.0;
    if (need_map) {
        map_s = shadow_factor(world_pos, n, vertex_depth);
    }
    if (use_fiber) {
        var visibility = layer_sun.w;
        if (layer_confidence < 1.0) {
            visibility = mix(map_s, visibility, layer_confidence);
        }
        sun_glass = mix(vec3<f32>(1.0), layer_sun.rgb, layer_confidence);
        return select(visibility, shadow_lift(visibility), frame_sky_ll().x < 0.5);
    }
    if (use_traced) {
        let p = vec2<i32>(frag);
        let size = vec2<i32>(textureDimensions(sun_glass_tex));
        if (use_layer) { sun_glass = layer_sun.rgb; }
        if (contact_glass > 0.0 && all(p >= vec2<i32>(0)) && all(p < size)) {
            sun_glass = mix(sun_glass, textureLoad(sun_glass_tex, p, 0).rgb, contact_glass);
        }
        var traced = contact_visibility(frag);
        if (use_layer) {
            traced = mix(layer_sun.w, traced, contact_share);
        } else if (contact_share < 1.0) {
            traced = mix(map_s, traced, contact_share);
        }
        // (as below: a classic sky lifts it in `classic_shadowed`)
        return select(traced, shadow_lift(traced), frame_sky_ll().x < 0.5);
    }
    var s = select(soft_s, map_s, soft_s < 0.0);
    if (frame_params_z() < 0.5) {
        return s;
    }
    if (contact_share > 0.0) {
        s = contact_light(s, n, frag);
    }
    // (a classic sky's sun is min(N.L, shadow), where the lift would hide
    // under N.L: `classic_shadowed` and `ll_classic_pbr` lift it there)
    if (frame_sky_ll().x < 0.5) {
        s = shadow_lift(s);
    }
    return s;
}

// The shadow with the shadow intensity: the share of the light a shadow lets
// through, `frame.soft.y` (1 - intensity, 0 at full intensity: the shadow is
// then returned as it is, to the bit).
fn shadow_lift(s: f32) -> f32 {
    return s + (1.0 - s) * frame_soft().y;
}

// The Legacy `min(N.L, shadow)` of a classic sky's sun, with the shadow
// intensity: what the shadow takes of the sun's light, `nl - min(nl, shadow)`,
// is scaled by the intensity (1 - frame.soft.y), 0 lifts it away.
fn classic_shadowed(nl: f32, shadow: f32) -> f32 {
    let lit = min(nl, shadow);
    return lit + (nl - lit) * frame_soft().y;
}

fn shadow_factor(world_pos: vec3<f32>, n: vec3<f32>, vertex_depth: f32) -> f32 {
    if (!SHADOW_PATH || frame_params_z() < 0.5) {
        return 1.0;
    }
    let splits = frame.cascade_splits;
    // The cascade comes from the pixel's own distance to the camera, as for
    // the terrain and the water (and as Firestorm, which reads each pixel's
    // position: sampleDirectionalShadow, deferred/shadowUtil.glsl). The
    // distance interpolated from the vertices is longer inside a triangle
    // that spans a range of distances: on a large floor, the pixels near
    // the camera read a far cascade, and no caster could be left out of a
    // far cascade for being near (shadow_cull.rs). splits.w == 0 keeps that
    // distance, to compare (AURORA_SHADOW_LEGACY).
    // A planar reflection (the mirror) reads the main view's cascades, fitted
    // around the real camera: the pixel's distance to that camera, its own
    // camera mirrored back through the clip plane, picks the cascade
    var view_depth = vertex_depth;
    let planar = in_reflection_pass() && dot(frame.clip_plane.xyz, frame.clip_plane.xyz) > 0.5;
    if (splits.w > 0.5 || planar) {
        var eye = frame.camera_pos.xyz;
        if (planar) {
            eye -= 2.0 * (dot(frame.clip_plane.xyz, eye) + frame.clip_plane.w) * frame.clip_plane.xyz;
        }
        view_depth = distance(world_pos, eye);
    }
    var cascade = 0u;
    if (view_depth > splits.x) { cascade = 1u; }
    if (view_depth > splits.y) { cascade = 2u; }
    if (view_depth > splits.z) {
        return 1.0;
    }
    // Single `cascade_shadow` call site across cascade sampling, 15% border
    // blend, and planar-reflection fallback so Metal does not inline duplicate
    // PCF loops and inflate per-thread register spills.
    var blend_t = 0.0;
    if (cascade < 2u) {
        let start = select(0.0, splits.x, cascade == 1u);
        let end = select(splits.x, splits.y, cascade == 1u);
        let band = (end - start) * 0.15;
        blend_t = clamp((view_depth - (end - band)) / max(band, 1e-4), 0.0, 1.0);
    }
    var s = -1.0;
    var k = cascade;
    for (var step = 0u; step < 3u; step++) {
        let sample = cascade_shadow(world_pos, n, k);
        if (k == cascade) {
            s = sample;
            if (blend_t > 0.0) {
                k = cascade + 1u;
                continue;
            }
        } else if (blend_t > 0.0 && k == cascade + 1u) {
            if (s < 0.0) {
                s = sample;
            } else if (sample >= 0.0) {
                s = mix(s, sample, blend_t);
            }
            blend_t = 0.0;
        } else {
            s = sample;
        }
        if (!planar || s >= 0.0 || k + 1u >= 3u) {
            break;
        }
        k = k + 1u;
    }
    if (s < 0.0) {
        return 1.0;
    }
    // fade out at the far end of the last cascade
    let fade = clamp((splits.z - view_depth) / (splits.z * 0.1), 0.0, 1.0);
    return mix(1.0, s, fade);
}

// ---------------------------------------------------------------- BRDF

fn d_ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d + 1e-6);
}

fn v_smith(nv: f32, nl: f32, a: f32) -> f32 {
    let k = a * 0.5;
    let gv = nv / (nv * (1.0 - k) + k);
    let gl = nl / (nl * (1.0 - k) + k);
    return gv * gl / max(4.0 * nv * nl, 1e-4);
}

fn f_schlick(f0: vec3<f32>, vh: f32) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
}

// Karis' analytic approximation of the split-sum environment BRDF.
fn env_brdf(f0: vec3<f32>, roughness: f32, nv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

// Occlusion the normal map of the fragment being shaded adds to the
// screen-space one (normal_map_occlusion); none outside the object shader.
var<private> surface_occlusion: f32 = 0.0;

// False while a translucent blended face is shaded: the screen-space
// occlusion and indirect light come from the occlusion's depth, so on such
// a face they are those of what lies behind it, around a closer object a
// dark halo (#556). The Legacy Viewer's alpha pass applies neither
// (materialF.glsl, alphaF.glsl: no adjustIrradiance outside softenLightF).
// A blended face opaque to the eye is in that depth (BLEND_SCREEN_DEPTH)
// and takes them like an opaque one: a head whose halves differ in alpha
// mode no longer shows a line down the middle (#882). 1 on an opaque
// surface, 0 on a translucent face, blend_screen_share between; and on a
// blended face not yet solid, how much it lies on a solid surface
// (`on_occlusion_surface`) where that is more. A soft layer worn on a body
// (a tattoo, a blush, a second skin) fades out over the skin: taking none,
// over a skin that takes them, it lit the skin back up as far as the line
// where it enters that depth and stopped there, a hard edge in every
// crease with the occlusion on.
var<private> screen_share: f32 = 1.0;

// How far a faint blended fragment may be from the surface in the
// occlusion's depth and still take its screen-space terms whole (m), the
// larger of this and a hundredth of its distance from the camera; none from
// twice as far.
const SCREEN_LAYER_REACH: f32 = 0.03;

// How much a fragment `here` from the camera lies on the surface seen
// `there` in its pixel (m): 1 within the reach, falling smoothly to 0 at
// twice it, so that a layer leaving its surface shows no line either. A
// pane in front of a room is far from the wall behind it and takes none of
// the wall's occlusion, as before (#556).
fn layer_on_surface(here: f32, there: f32) -> f32 {
    let reach = max(SCREEN_LAYER_REACH, 0.01 * here);
    return 1.0 - smoothstep(reach, 2.0 * reach, abs(there - here));
}

// `layer_on_surface` of the fragment at `world_pos`, against the solid
// surface in its pixel (`solid_depth`).
fn on_occlusion_surface(frag: vec2<f32>, world_pos: vec3<f32>) -> f32 {
    let uv = screen_uv(frag);
    let size = vec2<i32>(textureDimensions(solid_depth));
    let px = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    let depth = textureLoad(solid_depth, px, 0);
    // (reversed depth: 0 is the sky)
    if (depth <= 0.0) {
        return 0.0;
    }
    // from the camera, by the view's rotation alone: region coordinates
    // lose their millimetres far from the region's origin
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let seen = frame.inv_view_proj_rot * vec4<f32>(ndc, depth, 1.0);
    return layer_on_surface(distance(world_pos, frame.camera_pos.xyz), length(seen.xyz / seen.w));
}

// The opacities from which a blended texel is opaque to the eye, and
// solid (the constants of these names in renderer.rs).
const SCREEN_BLEND_ALPHA: f32 = 0.88;
const SCREEN_SOLID_ALPHA: f32 = 0.95;

// How much of the screen-space terms (ambient occlusion, indirect light,
// contact shadows) a blended fragment of opacity `alpha` takes. They are
// made from a depth that holds a blended texel from an opacity of 0.88
// (SCREEN_BLEND_ALPHA), where the Legacy Viewer's shadows stop treating a
// face as semi-transparent (shadowAlphaMaskF.glsl): none under it, where
// they are those of what lies behind the face, all from 0.95
// (SCREEN_SOLID_ALPHA), and a ramp between. A step drew a ragged line along the texels of
// a glass texture whose opacity crosses it.
fn blend_screen_share(alpha: f32) -> f32 {
    return smoothstep(SCREEN_BLEND_ALPHA, SCREEN_SOLID_ALPHA, alpha);
}

// Only a texture with a coherent solid surface may move the common lighting
// depth. Fade continuously into the regular receiver over the same coverage
// interval as the fragment shader.
fn fiber_guide_coverage(alpha: f32, texture_mean: f32) -> f32 {
    return alpha * blend_screen_share(texture_mean);
}

// The share of the screen-space terms the fragment being shaded takes (see
// screen_share).
fn screen_terms() -> f32 {
    if (!FOLD_BLEND_SHADE || (frame_light_mode_z() & BLEND_SCREEN_TERMS) != 0u) {
        return 1.0;
    }
    return screen_share;
}

fn screen_ao(frag: vec2<f32>) -> f32 {
    let share = screen_terms();
    if (!SCREEN_PATH || frame_misc().x < 0.5 || in_reflection_pass()) {
        return 1.0;
    }
    if (!FOLD_BLEND_SHADE) {
        return max(textureSampleLevel(ao_tex, lin_clamp, screen_uv(frag), 0.0).r - surface_occlusion, 0.0);
    }
    let foreground = select(1.0, max(layer_ao - surface_occlusion, 0.0), traced_mode(TRACED_BLEND_DEPTH) && has_layer_direct && !fiber_direct && frame_misc().x < 1.5);
    if (share <= 0.0) { return foreground; }
    let ao = max(textureSampleLevel(ao_tex, lin_clamp, screen_uv(frag), 0.0).r - surface_occlusion, 0.0);
    return mix(foreground, ao, share);
}

// The light the surfaces around bounce onto the fragment at `frag`
// (irradiance over pi, in the units of the lit colour: a Lambert surface
// of albedo `c` sends back `c` times it), from GTAO's visibility bitmask
// pass; none without it, in reflection passes and on the HUD. It is
// weighted by GTAO's occlusion like the rest of the ambient light: the
// bounce is gathered as if the surfaces it comes from were open, while in
// a crease the light reaching them and coming back is occluded too; left
// as is, it lit the creases and contacts back up and the occlusion seemed
// gone.
fn screen_indirect_plain(frag: vec2<f32>, share: f32) -> vec3<f32> {
    if (share <= 0.0) { return vec3<f32>(0.0); }
    return textureSampleLevel(il_tex, lin_clamp, screen_uv(frag), 0.0).rgb * share * screen_ao(frag);
}

fn screen_indirect(frag: vec2<f32>) -> vec3<f32> {
    let share = screen_terms();
    if (!SCREEN_PATH || (frame_light_mode_z() & SCREEN_INDIRECT) == 0u || in_reflection_pass()) {
        return vec3<f32>(0.0);
    }
    if (!TRACE_PATH || !FOLD_BLEND_SHADE || !traced_mode(TRACED_INDIRECT)) { return screen_indirect_plain(frag, share); }
    let fiber = fiber_bounce * (1.0 - screen_gi_weight);
    if (screen_gi_weight <= 0.0) { return fiber; }
    let foreground = layer_bounce * min(1.0 - traced_room_share, 1.0 - share);
    let ao = screen_ao(frag) * screen_gi_weight;
    if (share <= 0.0) { return foreground * ao + fiber; }
    return (textureSampleLevel(il_tex, lin_clamp, screen_uv(frag), 0.0).rgb * share + foreground) * ao + fiber;
}

// How much of its ambient a face takes from the traced global illumination
// (`screen_sky` of the sky's ambient), the rest the sky's ambient as it is,
// whatever stands over the face: what Preferences do not keep of the sky's
// light (gi.rs `ambient_share`), under every sky alike. None while the sky's
// light is kept whole in closed places (`RtTuning::sky_kept` 1, the
// default): a face then keeps the ambient it has without ray tracing.
// `frame.sky_optics.w` holds it, and 2 more for `traced_bounced` (gi.rs
// `traced_shares`); 1 without the traced indirect light.
fn traced_ambient() -> f32 {
    let w = frame.sky_optics.w;
    return select(w, w - 2.0, w >= 2.0);
}

// How much of the traced indirect light (`screen_indirect`) a face takes:
// all of it under every sky, where that light is of what arrives alone (the
// sun's, the lamps', a glow, the sky's where the probes see it; never the
// ambient `traced_ambient` leaves a face whatever stands over it, gi.rs
// `traced_shares`). Aurora's own over the Second Life viewer's lighting, as
// the screen-space indirect light is. `traced_ambient`'s share where the
// kept ambient bounces too (the diagnosis `AURORA_RT_AB=bounce` taken out).
fn traced_bounced() -> f32 {
    let w = frame.sky_optics.w;
    return select(w, 1.0, w >= 2.0);
}

// The larger of two lights on a face of colour `base`, by the luminance each
// gives it: a red wall sends back nothing of a green light, which must not
// stand for the red one it shows. `p`'s where they are close, without a step
// as one passes the other: by that luminance never under `p`, never over the
// larger, at most a twentieth of `p` under it (gi/tests.rs mirrors it). Its
// hue is the sum's: the larger's own drew an edge on a wall where a grey
// light met a coloured one. A channel of `p` may drop.
fn larger_of(p: vec3<f32>, t: vec3<f32>, base: vec3<f32>) -> vec3<f32> {
    let shown = grey_of(base);
    let sent = select(vec3<f32>(1.0), base / max(shown, 1e-6), shown > 1e-6);
    let lp = grey_of(p * sent);
    let lt = grey_of(t * sent);
    if (lt <= 0.0) { return p; }
    let d = max(lt - lp, 0.0);
    let k = max(0.1 * lp, 1e-6);
    let f = select(d - 0.5 * k, d * d / (2.0 * k), d < k);
    return (p + t) * ((lp + f) / (lp + lt));
}

// A face's ambient `kept`, of which the reflection probes give `lit` from
// what is lit in the place, with the traced bounce of those same lights.
// The probes' captures hold the lamps' and the sun's first bounce already,
// so their sum counted a lamp-lit room twice: the larger of the two stands
// for that light. A face is never darker than without ray tracing, and
// takes the bounce the probes miss. Their sum with "larger bounce" off, and
// with the screen's own indirect light. `base`: the face's diffuse colour,
// which the result is multiplied by. Aurora's own: the Second Life viewer
// has no traced light.
fn ambient_with_bounce(kept: vec3<f32>, lit: vec3<f32>, bounced: vec3<f32>, base: vec3<f32>) -> vec3<f32> {
    if (!larger_bounce()) {
        return kept + bounced;
    }
    return kept - lit + larger_of(lit, bounced, base);
}

// `screen_sky` and `screen_open` in a reflection pass, which has no screen
// of the traced light: how open the place the pass is drawn from is, for
// all its faces (rt_gi.wgsl `gi_points`: texel 0 a probe's capture, 1 the
// mirror). 1 in the passes that do not set TRACED_SKY (the water's
// reflection, the impostors, the HUD) and without the traced probes.
fn reflection_open() -> f32 {
    if (!traced_mode(TRACED_SKY)) {
        return 1.0;
    }
    let last = i32(textureDimensions(gi_open_tex).x) - 1;
    let i = min(select(1, 0, (frame_light_mode_z() & PROBE_CAPTURE_DOME) != 0u), last);
    return clamp(textureLoad(gi_open_tex, vec2<i32>(i, 0), 0).r, 0.0, 1.0);
}

// The share of the sky's ambient that reaches the fragment at `frag`: what
// the traced global illumination's probes see of the sky there (gi.rs; a
// room, the shade of a roof or a tree), 1 without them and in reflection
// passes (the HUD is fullbright). A face the indirect light's depth does
// not hold (a translucent pane, the snow) takes the sky of what lies behind
// it, most often the same room. The light the surfaces around bounce stays the
// traced indirect light's (`screen_indirect`), so that none is counted
// twice. An Aurora difference, with the traced indirect light only: the
// Legacy Viewer's sky ambient reaches every place alike, darkened by its
// screen-space occlusion alone. The ambient takes it by `traced_ambient`.
fn screen_sky(frag: vec2<f32>) -> f32 {
    if (in_reflection_pass()) {
        return reflection_open();
    }
    if (!SCREEN_PATH || !traced_mode(TRACED_SKY) || (frame_light_mode_z() & SCREEN_INDIRECT) == 0u) {
        return 1.0;
    }
    if (screen_gi_weight <= 0.0) { return fiber_sky.x; }
    let sky = clamp(textureSampleLevel(il_tex, lin_clamp, screen_uv(frag), 0.0).a, 0.0, 1.0);
    return mix(fiber_sky.x, mix(layer_sky.x, sky, traced_room_share), screen_gi_weight);
}

// The share of the reflection of the fragment at `frag` that no face of the
// scene stands in the way of (rt_gi.wgsl `open_seen`: rays about the view's
// direction mirrored by the face): 1 out in the open, 0 in a closed room
// and under what stands over the fragment. Brought up from the traced
// pixels with the light and the sky's share (rt_gi.wgsl `cs_gi_filter`:
// those at the pixel's distance weigh most, so a face does not take the
// share of the one behind its outline), and read as `screen_sky` is. A face
// the indirect light's depth does not hold (a blended one) takes the share
// of what lies behind it. 1 without the traced probes; in reflection passes
// `reflection_open`.
fn screen_open(frag: vec2<f32>) -> f32 {
    if (in_reflection_pass()) {
        return reflection_open();
    }
    if (!SCREEN_PATH || !traced_mode(TRACED_SKY) || (frame_light_mode_z() & SCREEN_INDIRECT) == 0u) {
        return 1.0;
    }
    if (screen_gi_weight <= 0.0) { return fiber_sky.y; }
    let openness = clamp(textureSampleLevel(gi_reflection_open_tex, lin_clamp, screen_uv(frag), 0.0).r, 0.0, 1.0);
    return mix(fiber_sky.y, mix(layer_sky.y, openness, traced_room_share), screen_gi_weight);
}

// The solid angle two spherical caps share, divided by 2 pi: caps of
// cosines `cos_a` and `cos_b` whose axes are `cos_d` apart. Oat and Sander,
// "Ambient Aperture Lighting" (2007), with the smooth approximation of the
// partial overlap Filament uses (sphericalCapsIntersection).
fn spherical_caps_intersection(cos_a: f32, cos_b: f32, cos_d: f32) -> f32 {
    let ra = acos(clamp(cos_a, -1.0, 1.0));
    let rb = acos(clamp(cos_b, -1.0, 1.0));
    let d = acos(clamp(cos_d, -1.0, 1.0));
    if (min(ra, rb) <= max(ra, rb) - d) {
        // one cap inside the other
        return 1.0 - max(cos_a, cos_b);
    }
    if (ra + rb <= d) {
        return 0.0;
    }
    let delta = abs(ra - rb);
    let x = 1.0 - clamp((d - delta) / max(ra + rb - delta, 1e-4), 0.0, 1.0);
    return x * x * (3.0 - 2.0 * x) * (1.0 - max(cos_a, cos_b));
}

// How much of a reflection the surface's surroundings let through: the
// visibility cone around the bent normal (its aperture from the visibility,
// cos = sqrt(1 - V)) against the specular cone around the reflected ray
// (from the roughness), as Jimenez et al., "Practical Real-Time Strategies
// for Accurate Indirect Occlusion" (2016), section 6. Below a roughness of
// about 0.3 the occlusion fades out as in Filament (specularAO_Cones): a
// mirror's narrow lobe would otherwise lose every reflection to the
// screen-space visibility's noise.
// Measured against the open hemisphere (visibility 1) around the same bent
// normal: the part of a lobe below the horizon is already the probes' and
// the environment BRDF's business, and counting it here darkened the rims
// of convex shapes, whose grazing reflections nothing hides (Aurora's
// choice; an open surface keeps exactly its reflection). And a reflection
// is never darkened more than the ambient light (the visibility): what
// hides the sky is itself lit, which the cones take for black â€” a polished
// metal turned black in an inside corner, with the bent normal's noise.
// And the lobe is never narrower than about 26 degrees here: a narrow lobe
// swings from open to hidden with the smallest turn of the bent normal,
// which drew soft patches and waves over an inside corner of half-polished
// metal; the bent normal and the cone are too coarse for a finer test.
// And a lobe wholly behind the bent normal's hemisphere is hidden as the
// one about to leave it is, down to the visibility: it was shown whole,
// and the floor under what hovers low over it, whose bent normal leans to
// the camera while the mirrored ray leaves the other way, showed the sky
// in a pale patch with a ragged edge in the middle of the shade.
fn cone_specular_occlusion(bent: vec3<f32>, visibility: f32, r: vec3<f32>, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let cos_v = sqrt(max(1.0 - visibility, 0.0));
    // the lobe's aperture: log2(10) x alpha^2, at least acos 0.9
    let cos_s = min(exp2(-3.321928 * a * a), 0.9);
    let cos_b = dot(bent, r);
    let open = spherical_caps_intersection(0.0, cos_s, cos_b);
    // (a lobe wholly behind the bent normal's hemisphere has no part to
    // measure: none of it is seen, as just before it left)
    var so = 0.0;
    if (open > 1e-6) {
        so = spherical_caps_intersection(cos_v, cos_s, cos_b) / open;
    }
    return mix(1.0, max(clamp(so, 0.0, 1.0), visibility), smoothstep(0.01, 0.09, a));
}

// The specular occlusion of the fragment at `frag` for the reflected ray
// `r` (world) and the perceptual `roughness`, from GTAO's bent normal
// (frame.sky_ll.w), or `otherwise` (what the reflection took before).
fn specular_occlusion(frag: vec2<f32>, r: vec3<f32>, roughness: f32, otherwise: f32) -> f32 {
    if (!SCREEN_PATH || frame_sky_ll().w < 0.5 || frame_misc().x < 1.5 || in_reflection_pass()) {
        return otherwise;
    }
    // GTAO's result: .g the visibility blurred for this, .ba the bent
    // normal's x and y in view space (x right, y up, z in front), facing
    // the camera
    let s = textureSampleLevel(ao_tex, lin_clamp, screen_uv(frag), 0.0);
    var xy = s.ba * 2.0 - vec2<f32>(1.0);
    let l = length(xy);
    if (l > 1.0) {
        xy /= l;
    }
    let b = vec3<f32>(xy, -sqrt(max(1.0 - dot(xy, xy), 0.0)));
    let forward = cross(frame.cam_up.xyz, frame.cam_right.xyz);
    let bent = normalize(frame.cam_right.xyz * b.x + frame.cam_up.xyz * b.y + forward * b.z);
    return cone_specular_occlusion(bent, s.g, r, roughness);
}

/// The planar mirror (SL hero probe) seen along the reflected ray `r` from
/// `world_pos`: .rgb its image, .a how much the surface takes it. Weight as
/// tapHeroProbe (reflectionProbeF.glsl): any surface inside the probe's box,
/// fading over the outer tenth, in front of the mirror plane (from 5 cm
/// behind it) and glossy enough (`gloss` 0.75 to 1), whatever its normal.
/// LL reads a cube map taken from the camera mirrored by the plane along
/// `r`; the planar image is that same view, so `r` is projected through
/// the mirror pass's camera: exact on the plane, and a tilted or normal
/// mapped face looks up the same direction the cube map would.
fn mirror_tap(world_pos: vec3<f32>, r: vec3<f32>, gloss: f32) -> vec4<f32> {
    if (!MIRROR_PATH || frame_mirror_unset() || in_reflection_pass()) {
        return vec4<f32>(0.0);
    }
    let lp = (frame.mirror_box * vec4<f32>(world_pos, 1.0)).xyz;
    let inside = max(1.0 - 2.0 * max(max(abs(lp.x), abs(lp.y)), abs(lp.z)), 0.0);
    let clip = clamp((dot(frame.mirror_plane.xyz, world_pos) + frame.mirror_plane.w) * 9.5 + 0.5, 0.0, 1.0);
    var w = clamp(inside * 10.0 * clip, 0.0, 1.0) * clamp((gloss - 0.75) * 4.0, 0.0, 1.0);
    let c = frame.mirror_view_proj * vec4<f32>(r, 0.0);
    if (w <= 0.0 || c.w <= 1e-5) {
        return vec4<f32>(0.0);
    }
    let ndc = c.xy / c.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    // the image covers the screen's frustum only, where the cube map is
    // whole: rays leaving it fade back to the probes
    let out = max(max(-uv.x, uv.x - 1.0), max(-uv.y, uv.y - 1.0));
    w *= clamp(1.0 - out * 20.0, 0.0, 1.0);
    return vec4<f32>(textureSampleLevel(mirror_tex, lin_clamp, uv, 0.0).rgb, w);
}

// `mat_ao`: the material's own occlusion (ORM red), which pbrIbl applies to
// the image based diffuse and specular alike (deferredUtil.glsl).
// `legacy`: a face without a PBR material, lit as softenLightF's legacy
// branch of a sky with a probe ambiance: the sunlight (frame.sun_color / 3,
// env.rs) times n.l on its albedo, no specular nor reflection of its own
// (legacy_light adds those of its shininess or material)
// The local lights' share of the last shade_pbr (its point lights and
// projectors), for water_scene_lit. Returned aside rather than worked out
// again: a second walk of the lights costs as much as the first.
var<private> shade_pbr_local: vec3<f32> = vec3<f32>(0.0);
// A legacy face can sample gloss alongside irradiance in shade_pbr, saving
// a probe walk. A PBR face needs that second sample for its own radiance,
// even if snow adds a legacy highlight (object.wgsl `legacy_light`).
var<private> legacy_probe_want: u32 = 0u;
var<private> legacy_probe_lod: f32 = 0.0;
var<private> legacy_probe_gloss: vec4<f32> = vec4<f32>(0.0);
var<private> legacy_probe_env: vec4<f32> = vec4<f32>(0.0);

// Whether the lighting leaves out the lookups whose result it would
// multiply by zero: the sun's shadow of a face turned away from the sun,
// the shadow, the occlusion, the probes and the lights of a black one
// (object.wgsl `shade_material`, `shade_pbr`). The image is the same either
// way; a stack of faint blended faces, lit once per layer and per pixel,
// is where the time goes (#5563).
fn light_skip() -> bool {
    return (frame_light_mode_w() & LIGHT_SKIP_OFF) == 0u;
}

// Whether a face leaves out the reads whose result it does not use: the
// normal, specular and emissive maps it does not have, which are the one
// texel of their reserved texture (object.wgsl `eval_material_base`), and
// the sky's reflection where a legacy face has none or a reflection probe
// gives the place's (`shade_pbr`). The image is the same either way; like
// `light_skip`, the time shows where blended faces are stacked (#5563).
fn read_skip() -> bool {
    return (frame_light_mode_w() & READ_SKIP_OFF) == 0u;
}

// The probes' irradiance capture keeps in its alpha the luminance of what
// the sky gives a texel (the dome whole, a face's ambient), which its
// filtering takes from the colour to tell the light of the place apart
// (probe_filter.wgsl `cs_irradiance_capture`).
override CAPTURE_SKY_ALPHA: bool = false;
var<private> capture_sky: vec3<f32> = vec3<f32>(0.0);
// Whether the water's fog lies on the way to the face just shaded, as its
// shading asked `water_fogs_source`: `capture_sky_through` does not ask again.
var<private> shaded_in_water: bool = false;

// The sky's part of a face at `world_pos` as the capture sees it: dimmed by
// the water over it and by what lies on the way, whose own light (the haze's,
// the fog's) is the sky's too. After the shading, before `capture_alpha`.
fn capture_sky_through(world_pos: vec3<f32>) {
    if (CAPTURE_SKY_ALPHA) {
        capture_sky = capture_fog_noinline(capture_sky, world_pos, shaded_in_water);
    }
}

// (`_noinline`: our naga keeps it a call on Metal. The face's own shading has
// the fog's code already, and with a second copy of it Apple's shader compiler
// gave up on the terrain, "Internal compiler error" on an M4: every frame that
// drew the capture with the pipeline it had not made was lost whole.)
fn capture_fog_noinline(sky: vec3<f32>, world_pos: vec3<f32>, in_water: bool) -> vec3<f32> {
    return apply_fog_known(sky * water_scene_light(world_pos), world_pos, in_water);
}

fn capture_alpha(alpha: f32) -> f32 {
    if (CAPTURE_SKY_ALPHA) { return grey_of(capture_sky); }
    return alpha;
}

// (without what the lights below zero take: the surface's own shader adds what
// else it shows, then `darkened`)
fn shade_pbr(base: vec3<f32>, metallic: f32, roughness_in: f32, env_roughness_in: f32, mat_ao: f32, n: vec3<f32>, v: vec3<f32>,
             world_pos: vec3<f32>, shadow: f32, frag: vec2<f32>, legacy_face: bool) -> vec3<f32> {
    let legacy = BLEND_DIFFUSE || legacy_face;
    let roughness = clamp(roughness_in, 0.04, 1.0);
    // the lights' highlights take `roughness_in`, the reflection of the
    // surroundings `env_roughness_in`
    let env_rough = clamp(env_roughness_in, 0.04, 1.0);
    let a = roughness * roughness;
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let diffuse_color = base * (1.0 - metallic);
    let nv = max(dot(n, v), 1e-4);

    var col = vec3<f32>(0.0);
    // sun / moon
    let l = normalize(frame.sun_dir.xyz);
    let nl = max(dot(n, l), 0.0);
    if (legacy) {
        col += diffuse_color * frame.sun_color.rgb * sun_glass * (nl * shadow / 3.0);
    } else if (nl > 0.0) {
        let h = normalize(l + v);
        let nh = max(dot(n, h), 0.0);
        let vh = max(dot(v, h), 0.0);
        let f = f_schlick(f0, vh);
        let spec = d_ggx(nh, a) * v_smith(nv, nl, a) * f;
        let kd = (vec3<f32>(1.0) - f) * diffuse_color / PI;
        col += (kd + spec) * frame.sun_color.rgb * sun_glass * nl * shadow;
    }
    // local lights
    lamps_taken = vec3<f32>(0.0);
    var local = vec3<f32>(0.0);
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    let share = local_share(frag);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = shared_light(i, share);
        let to_l = lt.pos_radius.xyz - world_pos;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist < radius) {
            lights.at += 1u;
            let ll = to_l / max(dist, 1e-4);
            let lnl = max(dot(n, ll), 0.0);
            if (lnl > 0.0) {
                let atten = ll_light_atten(dist / radius, lt.color_falloff.w);
                let h = normalize(ll + v);
                let nh = max(dot(n, h), 0.0);
                let vh = max(dot(v, h), 0.0);
                let f = f_schlick(f0, vh);
                let spec = d_ggx(nh, a) * v_smith(nv, lnl, a) * f;
                let kd = (vec3<f32>(1.0) - f) * diffuse_color / PI;
                local += lamp_given((kd + spec * lamp_glint(lt.color_falloff.rgb)) * lt.color_falloff.rgb * lnl * atten);
            }
        }
    }
    if (!FOLD_BLEND_POINTS) {
        for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
            let at = projector_at(i, world_pos, n, frag);
            spots.at += beam_counts(spots.at, at.beam);
            local += lamp_given(pbr_local_light(at, n, v, f0, a, nv, diffuse_color));
        }
    }
    col += local;
    shade_pbr_local = local;
    // A legacy surface of no diffuse colour stops here (`light_skip`): the
    // sun above, the ambient and the indirect light below are products by
    // that colour, and it has no reflection of its own. Only its local
    // lights' highlights, which do not take the colour, are left. Its
    // occlusion, its probes and its sky are not looked up.
    let black_legacy = legacy && light_skip() && all(diffuse_color == vec3<f32>(0.0));
    if (black_legacy && legacy_probe_want == 0u) {
        return col;
    }
    var ao = 1.0;
    if (!black_legacy) {
        ao = screen_ao(frag);
    }
    // ambient: hemisphere diffuse + sky reflection
    let up = n.z * 0.5 + 0.5;
    let hemi = mix(mix(frame.ground_color.rgb, frame.sky_horizon.rgb, clamp(up * 2.0, 0.0, 1.0)),
                   frame.sky_zenith.rgb, clamp(up * 2.0 - 1.0, 0.0, 1.0));
    var amb = hemi;
    let r = reflect(-v, n);
    // The reflection is worked out where it shows (`read_skip`): a legacy
    // face returns before its own, so neither the sky along `r` nor the
    // reflected ray's occlusion is looked up for it; and the sky along `r`
    // waits for the probes, which give the place's reflection instead
    // wherever a reflection probe reaches.
    let lazy = BLEND_DIFFUSE || read_skip();
    var env = hemi;
    var spec_ao = ao;
    var occl = 0.0;
    if (!(lazy && legacy) && !black_legacy) {
        // with GTAO, the occlusion of the reflected ray instead of the ambient one
        spec_ao = specular_occlusion(frag, r, env_rough, ao);
    }
    if (!lazy && !black_legacy) {
        env = mix(sky_color(vec3<f32>(r.x, r.y, max(r.z, -0.2))), hemi, env_rough);
        occl = (0.35 + 0.65 * shadow) * (1.0 - 0.75 * env_rough) * spec_ao;
    }
    // the sky's reflection, where no reflection probe gives the place's,
    // takes the traced probes' sight of the sky as far as the ambient does
    // (`traced_ambient`): with the sky's light kept, a closed place is never
    // darker than without ray tracing
    var env_of_sky = true;
    var lit = vec3<f32>(0.0);
    let want_legacy_gloss = legacy && (legacy_probe_want & 1u) != 0u;
    let want_legacy_env = legacy && (legacy_probe_want & 2u) != 0u;
    legacy_probe_want = 0u;
    if (probes_on()) {
        // non classic skies: ambient from the probes' irradiance along the
        // normal, each probe mixed with the sky ambient by its ambiance
        // (sampleProbeAmbient), and pbrIbl radiance from the probes (ambient
        // occlusion only), in one walk of the probes. Glossy/env legacy faces
        // reuse this single call site so Metal does not inline a second copy.
        var first_b = ProbeLookup(r, env_rough * probe_max_lod(), false);
        let probe_p = probe_point(world_pos, n);
        if (want_legacy_gloss) {
            first_b = ProbeLookup(r, legacy_probe_lod, false);
        } else if (want_legacy_env) {
            first_b = ProbeLookup(r, 0.0, false);
        }
        let steps = select(1u, 2u, want_legacy_gloss && want_legacy_env);
        for (var step = 0u; step < steps; step++) {
            var la = ProbeLookup(n, 0.0, true);
            var lb = first_b;
            var wb = !legacy || want_legacy_gloss || want_legacy_env;
            if (step == 1u) {
                la = ProbeLookup(r, 0.0, false);
                lb = la;
                wb = false;
            } else if (black_legacy) {
                la = first_b;
                lb = ProbeLookup(r, 0.0, false);
                wb = want_legacy_gloss && want_legacy_env;
            }
            let s = sample_probes_pair(probe_p, frag, la, lb, wb, true, hemi);
            if (black_legacy) {
                if (want_legacy_gloss) {
                    legacy_probe_gloss = s.a;
                    if (want_legacy_env) {
                        legacy_probe_env = s.b;
                    }
                } else if (want_legacy_env) {
                    legacy_probe_env = s.a;
                }
                break;
            }
            if (step == 0u) {
                if (s.a.w > 0.0) {
                    amb = s.a.rgb * probe_pass_ambiance();
                    if (larger_bounce()) { lit = s.lit * probe_pass_ambiance(); }
                }
                if (!legacy && s.b.w > 0.0) {
                    env = s.b.rgb * probe_pass_radiance();
                    occl = spec_ao;
                    env_of_sky = false;
                }
                if (want_legacy_gloss) {
                    legacy_probe_gloss = s.b;
                } else if (want_legacy_env) {
                    legacy_probe_env = s.b;
                }
            } else {
                legacy_probe_env = s.a;
            }
        }
    }
    if (black_legacy) {
        return col;
    }
    // The irradiance capture has no ambient but the clouds' share
    // (calcAtmosphericVarsLinear with an ambient colour of zero:
    // `ambientLighting`, made linear, grey).
    if (frame.curvature.w > 0.0) {
        amb = srgb_to_linear(vec3<f32>(frame.curvature.w * ll_ambient_lighting(n)));
    }
    if (lazy && !legacy && env_of_sky) {
        env = mix(sky_color(vec3<f32>(r.x, r.y, max(r.z, -0.2))), hemi, env_rough);
        occl = (0.35 + 0.65 * shadow) * (1.0 - 0.75 * env_rough) * spec_ao;
    }
    let sky = mix(1.0, screen_sky(frag), traced_ambient());
    if (env_of_sky) {
        occl *= sky;
    }
    let kept = ao * sky;
    capture_sky = diffuse_color * amb * (kept * mat_ao);
    let bounced = screen_indirect(frag) * traced_bounced();
    col += diffuse_color * mat_ao * ambient_with_bounce(amb * kept, lit * kept, bounced, diffuse_color);
    if (legacy) {
        return col;
    }
    let m = mirror_tap(world_pos, r, 1.0 - clamp(env_roughness_in, 0.0, 1.0));
    if (m.a > 0.0) {
        env = mix(env, m.rgb, m.a);
        occl = mix(occl, 1.0, m.a);
    }
    col += env * env_brdf(f0, env_rough, nv) * occl * mat_ao;
    return col;
}

// Normal mapping without precomputed tangents (Mikkelsen 2010 / SchÃ¼ler).
// The cotangent frame is the solution divided by det = dot(dp1, dp2perp).
// SchÃ¼ler drops it because it is positive in GL, where dFdy runs up the
// window; here dpdy runs down the framebuffer, det is negative on every face
// and without its sign both axes come out reversed (bumps lit as dents).
// `uv` is the sampling coordinate of the top-left-origin texture, so the
// derived bitangent points down the image; SL normal maps (materialF.glsl
// getNormal: B = sign * cross(N, T) along +t, GL bottom-left origin) put +Y
// up the image, hence the green channel is negated.
// With the vertices' tangents (`vt`, zero without them, and their
// handedness `vt_sign`), the frame is theirs, smooth across the triangles.
fn perturb_normal(n: vec3<f32>, p: vec3<f32>, uv: vec2<f32>, vt: vec3<f32>, vt_sign: f32, front: bool, map: vec3<f32>) -> vec3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    if (dot(vt, vt) > 1e-12) {
        // (after the derivatives, which need uniform control flow)
        // materialF.glsl / pbropaqueF.glsl getNormal: B = sign * cross(N, T)
        // and T left as interpolated (MikkTSpace's pixel shader), the map
        // read as it is (the tangents follow the volume's own s and t, +t up
        // the image), a back face's normal turned once perturbed
        let f = select(-1.0, 1.0, front);
        let vn = n * f;
        let mv = map * 2.0 - vec3<f32>(1.0);
        let rv = normalize(mv.x * vt + mv.y * (vt_sign * cross(vn, vt)) + mv.z * vn) * f;
        return select(n, rv, dot(rv, rv) > 0.5);
    }
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let invmax = sign(dot(dp1, dp2perp)) * inverseSqrt(max(dot(t, t), dot(b, b)) + 1e-12);
    var tbn = mat3x3<f32>(t * invmax, b * invmax, n);
    if ((frame_light_mode_z() & TANGENT_UNIT) != 0u) {
        // The Legacy Viewer's frame (LLVolumeFace::createTangents, read by
        // materialF.glsl getNormal): T along dP/du made orthogonal to N and of
        // unit length, B = cross(N, T) times the handedness, whatever the
        // stretch of the coordinates. The cotangent frame above keeps the
        // ratio of the two gradients, so the axis along which the texture is
        // denser had its relief divided by that density ratio (a cloth whose
        // UVs are three times denser one way showed a third of its weave).
        let det_uv = duv1.x * duv2.y - duv2.x * duv1.y;
        if (abs(det_uv) > 1e-20) {
            let dpdu = (dp1 * duv2.y - dp2 * duv1.y) / det_uv;
            let dpdv = (dp2 * duv1.x - dp1 * duv2.x) / det_uv;
            let tp = dpdu - n * dot(n, dpdu);
            if (dot(tp, tp) > 1e-20) {
                let tu = normalize(tp);
                let hand = select(-1.0, 1.0, dot(cross(n, tu), dpdv) >= 0.0);
                tbn = mat3x3<f32>(tu, cross(n, tu) * hand, n);
            }
        }
    }
    let m = (map * 2.0 - vec3<f32>(1.0)) * vec3<f32>(1.0, -1.0, 1.0);
    let res = normalize(tbn * m);
    return select(n, res, dot(res, res) > 0.5);
}

// What calcAmbientOcclusion (aoUtil.glsl) hides on a normal-mapped surface.
// Firestorm runs it on the G-buffer normal: where the normal map tilts the
// normal, the taps on the side it leans to stand above its tangent plane
// (by more than LL's 5 cm) and occlude the pixel, so the relief of a normal
// map is darkened wherever it turns away from the surface. Our pass
// (ssao.wgsl) runs before shading, on the depth alone, and misses it; this
// is that part, for a locally flat surface around the pixel. `n` is the
// normal before the normal map, `nm` after it. LL turns its kernel at random
// (noise map) then blurs: each tap is above the plane over a known share of
// the turn, so the mean stands for both.
fn normal_map_occlusion(n: vec3<f32>, nm: vec3<f32>, p: vec3<f32>, view_z: f32) -> f32 {
    // (misc.x 2: GTAO, whose occlusion is not that kernel's)
    if (!SCREEN_PATH || frame_misc().x < 0.5 || frame_misc().x > 1.5 || in_reflection_pass()) {
        return 0.0;
    }
    return normal_map_occlusion_of(n, nm, dpdx(p), dpdy(p), view_z);
}

// `normal_map_occlusion` with the surface's offsets of one pixel right and of
// one pixel down given.
fn normal_map_occlusion_of(n: vec3<f32>, nm: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, view_z: f32) -> f32 {
    // (in the plane of `n`: an interpolated normal is not a tilt)
    let jx = dp1 - n * dot(dp1, n);
    let jy = dp2 - n * dot(dp2, n);
    // height gained above the tilted plane per pixel, in the direction that
    // gains most, and the squared length of that pixel
    let a = dot(jx, nm);
    let b = dot(jy, nm);
    let rise = sqrt(a * a + b * b);
    let scale = min(500.0 / max(view_z, 1e-3), 200.0);
    // The eighth tap is the highest. Keep a little margin at the
    // division boundary where all eight angles are acos(1).
    if (scale * rise < 0.04999) { return 0.0; }
    let dir = (jx * a + jy * b) / rise;
    let dist2 = max(dot(dir, dir), 1e-12);
    let factor = 0.3;
    var hidden = 0.0;
    for (var i = 1; i <= 8; i++) {
        let r = f32(i) * 0.125;
        let px = scale * r * r;
        let above = acos(clamp(0.05 / (px * rise), 0.0, 1.0)) / PI;
        hidden += above * min(1.0 / (px * px * dist2), 1.0 / factor);
    }
    return min(factor * hidden / 8.0, 1.0);
}

// ------------------------------------------------------ screen-space rays

/// March a world-space ray through the depth buffer; returns the hit color
/// from the scene copy and a confidence (0 = miss).
fn ssr_trace(origin: vec3<f32>, dir: vec3<f32>, steps: i32) -> vec4<f32> {
    var t = 0.15;
    var prev_t = 0.0;
    for (var i = 0; i < steps; i++) {
        let p = origin + dir * t;
        let c = world_clip(p);
        if (c.w <= 0.01) {
            break;
        }
        let ndc = c.xyz / c.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
            break;
        }
        let d = scene_depth_at(uv);
        // reverse-Z: the scene is in front of the ray point when its depth is larger
        if (d > ndc.z && d > 0.0) {
            let sp = world_from_depth(uv, d);
            let gap = distance(sp, frame.camera_pos.xyz) - distance(p, frame.camera_pos.xyz);
            if (abs(gap) < max(t - prev_t, 0.25) * 1.5) {
                // refine between the previous and current step
                var lo = prev_t;
                var hi = t;
                var huv = uv;
                for (var k = 0; k < 5; k++) {
                    let mid = (lo + hi) * 0.5;
                    let mp = origin + dir * mid;
                    let mc = world_clip(mp);
                    let mn = mc.xyz / mc.w;
                    let muv = vec2<f32>(mn.x * 0.5 + 0.5, 0.5 - mn.y * 0.5);
                    if (scene_depth_at(muv) > mn.z) {
                        hi = mid;
                        huv = muv;
                    } else {
                        lo = mid;
                    }
                }
                let conf = ssr_edge_fade(huv) * (1.0 - f32(i) / f32(steps));
                let col = textureSampleLevel(scene_tex, lin_clamp, huv, 0.0).rgb;
                return vec4<f32>(col, conf);
            }
        }
        prev_t = t;
        t = t * 1.18 + 0.1;
    }
    return vec4<f32>(0.0);
}

// Pixels of a photo tile's inner edges over which a reflection's hit fades:
// past them the ray finds nothing, the scene beyond is not drawn. Within
// the guard band (at least 128 pixels, `snapshot::TILE_GUARD`), so the
// pixels the tile keeps read their hits whole.
const SSR_TILE_FADE: f32 = 64.0;

// How much of a reflection's hit at `uv` is kept: it fades over the last
// tenth of the image towards its edges. A photo tile fades at the photo's
// edges, as the photo in one pass does, and at its inner edges only over
// `SSR_TILE_FADE`: fading over a tenth of the tile took the reflections
// out along every seam.
fn ssr_edge_fade(uv: vec2<f32>) -> f32 {
    if (frame_photo().z <= 0.0) {
        let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
        return clamp(edge * 10.0, 0.0, 1.0);
    }
    let p = frame_photo().xy + uv * frame_photo().zw;
    let edge = min(min(p.x, 1.0 - p.x), min(p.y, 1.0 - p.y));
    // in this tile's pixels from each side; a side on the photo's edge
    // fades with the photo
    let px = uv * frame.screen.xy;
    let to_end = frame.screen.xy - px;
    var inner = 1.0;
    if (frame_photo().x > 1e-6) {
        inner = min(inner, px.x / SSR_TILE_FADE);
    }
    if (frame_photo().y > 1e-6) {
        inner = min(inner, px.y / SSR_TILE_FADE);
    }
    if (frame_photo().x + frame_photo().z < 1.0 - 1e-6) {
        inner = min(inner, to_end.x / SSR_TILE_FADE);
    }
    if (frame_photo().y + frame_photo().w < 1.0 - 1e-6) {
        inner = min(inner, to_end.y / SSR_TILE_FADE);
    }
    return clamp(edge * 10.0, 0.0, 1.0) * clamp(inner, 0.0, 1.0);
}

// calcLegacyDistanceAttenuation (deferredUtil.glsl): `d` is the distance
// over the light radius, `falloff` the prim light's falloff (0..2).
fn ll_light_atten(d: f32, falloff: f32) -> f32 {
    let f = max(falloff, 0.0);
    let x = 1.0 - clamp((d + f) / (1.0 + f), 0.0, 1.0);
    return x * x * 2.0;
}

// ------------------------------------------------------------ projectors
// A light with a texture lights its frustum only, through the texture:
// spotLightF.glsl and deferredUtil.glsl (clipProjectedLightVars,
// getProjectedLightDiffuseColor, getProjectedLightAmbiance), originally
// LGPL 2.1, Linden Research / Firestorm. Texture coordinates are LL's (t up).

// Index of the last mip of a resident texture.
fn texture_last_level(slot: u32) -> f32 {
    let loc = tex_loc.values[slot];
    return f32(textureNumLevels(tex_pages[texture_page_index(loc)])) - 1.0;
}

// The projected texture at `lod`, linear, kept inside the image (the
// atlas sampler repeats; LL clamps).
fn projector_sample(slot: u32, tc: vec2<f32>, lod: f32) -> vec4<f32> {
    let loc = tex_loc.values[slot];
    let size = vec2<f32>(textureDimensions(tex_pages[texture_page_index(loc)]));
    let half_texel = 0.5 * exp2(ceil(lod)) / size;
    let uv = clamp(vec2<f32>(tc.x, 1.0 - tc.y), half_texel, vec2<f32>(1.0) - half_texel);
    let c = textureSampleLevel(tex_pages[texture_page_index(loc)], tex_sampler, uv, loc & 0xffffu, lod);
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}

// getTexture2DLodDiffuse: the image at `blur` of its mip chain (LL's lod /
// proj_lod), fading out at its edges as it blurs. The fade is LL's
// lod / (proj_lod x 0.5), that is twice `blur`: it does not depend on the
// levels the texture has here (a plain white one has a single level and
// still gets the soft edges of its beam).
fn projector_diffuse(slot: u32, tc: vec2<f32>, blur: f32) -> vec4<f32> {
    var ret = projector_sample(slot, tc, blur * texture_last_level(slot));
    let dist = vec2<f32>(0.5) - abs(tc - vec2<f32>(0.5));
    let edge = 0.25 * min(2.0 * blur, 1.0);
    if (edge > 0.0) {
        ret *= clamp(min(dist.x, dist.y) / edge, 0.0, 1.0);
    }
    return ret;
}

// texture2DLodSpecular: the projector's image seen in a shiny face. LL's
// extra factor counts the levels left under the one read; ours are counted
// as those of an image at least 32 pixels wide.
fn projector_specular(slot: u32, tc: vec2<f32>, blur: f32) -> vec4<f32> {
    let levels = texture_last_level(slot);
    var ret = projector_sample(slot, tc, blur * levels);
    let dist = vec2<f32>(0.5) - abs(tc - vec2<f32>(0.5));
    var d = min(dist.x, dist.y);
    d *= min(1.0, d * max(levels, 5.0) * (1.0 - blur));
    let edge = 0.25 * min(2.0 * blur, 1.0);
    if (edge > 0.0) {
        ret *= clamp(d / edge, 0.0, 1.0);
    }
    return ret;
}

// Where a face that sends the view along `ref_dir` from `world_pos` shows the
// image of projector `i` (spotLightF): the place in the image (0 to 1) of what it
// meets on the plane the projector emits from, and 1; zero if it is beside it.
fn projector_image_at(i: i32, world_pos: vec3<f32>, ref_dir: vec3<f32>) -> vec3<f32> {
    let pj = frame_projector(i);
    let ds = dot(ref_dir, pj.dir.xyz);
    if (ds < 0.0) {
        let plane = pj.origin.xyz + pj.dir.xyz * (pj.params.x + 0.01);
        let hit = world_pos + ref_dir * dot(plane - world_pos, pj.dir.xyz) / ds;
        let stc = pj.matrix * vec4<f32>(hit, 1.0);
        let uv = stc.xy / stc.w;
        if (stc.z > 0.0 && uv.x > 0.0 && uv.x < 1.0 && uv.y > 0.0 && uv.y < 1.0) {
            return vec3<f32>(uv, 1.0);
        }
    }
    return vec3<f32>(0.0);
}

// Points of a disk of radius 1, spread evenly (soft_shadows.wgsl DISK).
const SOFT_DISK: array<vec2<f32>, 32> = array(
    vec2<f32>(0.176776695, 0.000000000), vec2<f32>(-0.176776695, 0.000000000),
    vec2<f32>(-0.225772188, 0.206825818), vec2<f32>(0.225772188, -0.206825818),
    vec2<f32>(0.034558052, -0.393771179), vec2<f32>(-0.034558052, 0.393771179),
    vec2<f32>(0.284571220, 0.371172764), vec2<f32>(-0.284571220, -0.371172764),
    vec2<f32>(-0.522223187, -0.092373929), vec2<f32>(0.522223187, 0.092373929),
    vec2<f32>(0.494695392, -0.314684715), vec2<f32>(-0.494695392, 0.314684715),
    vec2<f32>(-0.165465927, 0.615525001), vec2<f32>(0.165465927, -0.615525001),
    vec2<f32>(-0.315561468, -0.607594404), vec2<f32>(0.315561468, 0.607594404),
    vec2<f32>(0.684642162, 0.250030219), vec2<f32>(-0.684642162, -0.250030219),
    vec2<f32>(-0.712256086, 0.294008958), vec2<f32>(0.712256086, -0.294008958),
    vec2<f32>(0.343354499, -0.733728620), vec2<f32>(-0.343354499, 0.733728620),
    vec2<f32>(0.253730241, 0.808931990), vec2<f32>(-0.253730241, -0.808931990),
    vec2<f32>(-0.764745892, -0.443185876), vec2<f32>(0.764745892, 0.443185876),
    vec2<f32>(0.897133984, -0.197232390), vec2<f32>(-0.897133984, 0.197232390),
    vec2<f32>(-0.547506905, 0.778772232), vec2<f32>(0.547506905, -0.778772232),
    vec2<f32>(-0.126486773, -0.976089697), vec2<f32>(0.126486773, 0.976089697)
);

// Soft shadow of projector map `k` on the point `q` (1 lit, 0 shadowed),
// main view only (frame.soft.z, the light's radius in metres): percentage-
// closer soft shadows with the map of a perspective projector. A search
// of the map around the point finds the casters and their mean distance
// from the projector, the light's size gives the penumbra by similar
// triangles, and a filter of 12 taps of that width takes the light; 1 when
// the search finds no caster.
// `uv`, `receiver`: the point in the map and its depth; `z`: its distance
// along the projector's axis; `origin`, `half`, `dims`, `texel`: the map in
// the atlas, in pixels (projector_shadow).
//
// The stored depth is a + b / z (a, b from the matrix), so a caster's
// distance is b / (stored - a): gaps and penumbrae are in metres, never an
// average of stored depths. The depth of the receiver's plane across the
// map (from two steps along it) keeps a slanted face from shadowing itself
// over the wide filter.
fn projector_soft(k: u32, q: vec3<f32>, n: vec3<f32>, uv: vec2<f32>, receiver: f32, z: f32,
    origin: vec2<f32>, half: f32, dims: vec2<f32>, texel: f32) -> f32 {
    let m = frame.spot_vp[k];
    let row_x = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row_y = vec3<f32>(m[0].y, m[1].y, m[2].y);
    let row_z = vec3<f32>(m[0].z, m[1].z, m[2].z);
    let row_w = vec3<f32>(m[0].w, m[1].w, m[2].w);
    let a = dot(row_z, row_w) / max(dot(row_w, row_w), 1e-12);
    let b = m[3].z - a * m[3].w;
    // map units across one metre at one metre from the apex, each way
    let per_metre = 0.5 * vec2<f32>(length(row_x), length(row_y));
    // the receiver's plane: depth change per map unit, from two steps of 5 cm
    // (unrolled to plain locals: dynamically indexing var arrays spills to
    // thread-private memory on Apple GPUs)
    let tangent = normalize(cross(n, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9)));
    let bitangent = cross(n, tangent);
    let lp0 = m * vec4<f32>(q + tangent * 0.05, 1.0);
    let ndc0 = lp0.xyz / max(lp0.w, 1e-6);
    let step_uv0 = vec2<f32>(ndc0.x * 0.5 + 0.5, 0.5 - ndc0.y * 0.5) - uv;
    let step_z0 = ndc0.z - receiver;
    let lp1 = m * vec4<f32>(q + bitangent * 0.05, 1.0);
    let ndc1 = lp1.xyz / max(lp1.w, 1e-6);
    let step_uv1 = vec2<f32>(ndc1.x * 0.5 + 0.5, 0.5 - ndc1.y * 0.5) - uv;
    let step_z1 = ndc1.z - receiver;
    let det = step_uv0.x * step_uv1.y - step_uv0.y * step_uv1.x;
    var gradient = vec2<f32>(0.0);
    if (abs(det) > 1e-9 * texel) {
        gradient = vec2<f32>(
            step_uv1.y * step_z0 - step_uv0.y * step_z1,
            step_uv0.x * step_z1 - step_uv1.x * step_z0) / det;
    }
    let light = frame_soft().z;
    // the widest half width of the filter at the receiver: 25 light radii,
    // between 25 cm and 1 m (the sun search radius, soft_shadows.rs)
    let cap = clamp(25.0 * light, 0.25, 1.0);
    let search = min(per_metre * cap / z, vec2<f32>(0.1));
    var ratio = 0.0;
    var blockers = 0.0;
    for (var i = 0u; i < 9u; i++) {
        var o = vec2<f32>(0.0);
        if (i > 0u) {
            o = SOFT_DISK[((i - 1u) * 32u) / 8u] * search;
        }
        let local = clamp(uv + o, vec2<f32>(0.5 * texel), vec2<f32>(1.0 - 0.5 * texel));
        let at = vec2<i32>(floor(origin + local * half));
        let stored = textureLoad(shadow_map, at, 0);
        let centre = (vec2<f32>(at) + 0.5 - origin) / half;
        if (stored < 1.0 && stored < receiver + dot(gradient, centre - uv) - 0.0002) {
            let caster = b / (stored - a);
            if (caster > 0.0 && caster < z) {
                ratio += (z - caster) / caster;
                blockers += 1.0;
            }
        }
    }
    // no caster within the search: lit
    if (blockers == 0.0) {
        return 1.0;
    }
    let width = min(light * ratio / blockers, cap);
    let radius = max(per_metre * width / z, vec2<f32>(1.5 * texel));
    var sum = 0.0;
    for (var i = 0u; i < 12u; i++) {
        let local = clamp(uv + SOFT_DISK[(i * 32u) / 12u] * radius, vec2<f32>(0.5 * texel), vec2<f32>(1.0 - 0.5 * texel));
        sum += textureSampleCompareLevel(shadow_map, shadow_sampler, (origin + local * half) / dims,
            receiver + dot(gradient, local - uv) - 0.0002);
    }
    return sum / 12.0;
}

// The pixel of the whole photo under `frag`, a pixel of the pass's target:
// what turns with the pixel then runs on across the tiles of a photo, with no
// seam.
fn photo_pixel(frag: vec2<f32>) -> vec2<f32> {
    let part = frame_photo();
    if (part.z <= 0.0) {
        return frag;
    }
    return frag + round(part.xy / part.zw * frame.screen.xy);
}

// The normal of the receiver's own plane, for a softbox's filter: that of the
// face the fragment is on (`shadow_face`), since the shading normal of a
// normal map would tilt the plane from pixel to pixel and speckle the shadow.
// `shadow_face` points from the camera: turned to the side of `n`, towards
// which the filter lifts the point off the surface. `n` where the face is not
// known.
fn softbox_face(n: vec3<f32>) -> vec3<f32> {
    let along = dot(shadow_face, n);
    if (along == 0.0) {
        return n;
    }
    return shadow_face * sign(along);
}

// The normal of the plane a softbox's filter reads the shadow from: what stands
// over it casts, and the part of the light's disc under it does not count
// (softbox_shadow.wgsl). `toward` goes to the middle of the disc, which has to
// be over that plane: seen from under it, over and under change places, the part
// of the disc that lights the point is left out and the body's own surface casts
// on it, a dark triangle. So the face's plane where the middle is over it. Where
// only the smooth normal still faces it, along the edge of the light on a
// rounded mesh, that normal's: its neighbours have the same one there, and what
// stands over it still casts. (With the face's plane turned over, nothing
// would.) Zero where neither does: no plane, and the whole disc counts. The
// traced shadows go by the same rule (rt_lights.wgsl `disc_rise`).
//
// But the filter lifts the point off the surface, by this vector times
// SOFTBOX_LIFT, and must not lift it past the middle of the disc. Where that is
// less than two lifts over the face's plane, the smooth normal's is taken if it
// is higher over that one, and the lift is half the height at most: the vector
// is then shorter than 1.
fn softbox_plane(n: vec3<f32>, toward: vec3<f32>) -> vec3<f32> {
    var plane = softbox_face(n);
    var height = dot(plane, toward);
    if (height < 2.0 * SOFTBOX_LIFT) {
        let mesh = shadow_smooth * sign(dot(shadow_smooth, n));
        let over = dot(mesh, toward);
        if (over > height) {
            plane = mesh;
            height = over;
        }
    }
    return plane * clamp(height / (2.0 * SOFTBOX_LIFT), 0.0, 1.0);
}

// Where the shadow map `k` of a projector is in the atlas: its corner, and its
// side (texels).
fn projector_square(k: u32) -> vec3<f32> {
    let size = f32(textureDimensions(shadow_map).x) * 0.5;
    let half = size * 0.5;
    if (k < 4u) {
        return vec3<f32>(size + f32(k % 2u) * half, size + f32(k / 2u) * half, half);
    }
    return vec3<f32>(f32((k - 4u) % 4u) * half, 2.0 * size + f32((k - 4u) / 4u) * half, half);
}

// The share of the light of projector `i`, a softbox of radius `light` whose map
// is the `k`th, that reaches a surface of normal `n` (softbox_shadow.wgsl).
// `square`: `projector_square`; `turn`: how far the reads of the map are turned.
fn softbox_share(i: i32, k: u32, world_pos: vec3<f32>, n: vec3<f32>, square: vec3<f32>, light: f32, turn: f32) -> f32 {
    let plane = softbox_plane(n, frame_projector(i).origin.xyz - world_pos);
    return softbox_light(shadow_map, frame.spot_vp[k], world_pos, plane, square.xy, square.z, light, turn);
}

// What the shadow in each map takes of a softbox's light at this fragment: 0,
// nothing, to 1, all of it. (16: projector_shadows.rs MAX_PROJECTOR_SHADOWS)
var<private> softbox_taken: array<f32, 16>;

// Works out `softbox_taken`, before the lights of a fragment: its diffuse light,
// its highlights and a wet avatar's film each ask for the same lamps at the same
// point, and the filter, which reads the map up to 320 times, runs once for all of
// them. It is in the shader once too: with a copy of it in each of those functions,
// keeping what the first had found cost a plain face a fifth more. So every surface
// that takes the projectors' light calls this first, or no softbox casts a shadow
// on it (softbox_share_tests.rs).
//
// `n` is the normal that takes the light. On a face turned from a lamp that light
// is multiplied by zero, and the map is not read. But a shiny face may show the
// lamp's image there: `mirrored` is where it sends the view (zero: it is not shiny).
// And other normals than `n` may take the light: `everywhere`. `frag` is the pixel
// drawn, which turns the reads.
fn softbox_prepare(world_pos: vec3<f32>, n: vec3<f32>, frag: vec2<f32>, mirrored: vec3<f32>, everywhere: bool) {
    if (FOLD_BLEND_POINTS) { return; }
    if (!SHADOW_PATH || frame_params_z() < 0.5 || distance(world_pos, frame.camera_pos.xyz) >= frame.cascade_splits.z) {
        return;
    }
    let traced = local_traced(frag) && (frame_light_mode_z() & PROJECTORS_TRACED) != 0u;
    let turn = fog_ign(photo_pixel(frag));
    var spots = projector_walk(light_walk(world_pos, frag));
    for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
        // (so the walk ends where those of the lighting functions do)
        if (LIGHTS_PATH && lights_listed()) {
            spots.at += beam_counts(spots.at, beam_at(i, world_pos));
        }
        let light = frame_projector(i).params.z;
        let slot = frame_projector_map(i);
        if (light <= 0.0 || slot == 0u || (traced && light_cast(i) >= 1.0)) {
            continue;
        }
        // out of reach, or beside the beam (a little more than it, since the
        // light itself is cut by another matrix)
        let at = frame_light(i).pos_radius;
        let lp = frame.spot_vp[slot - 1u] * vec4<f32>(world_pos, 1.0);
        if (distance(world_pos, at.xyz) >= at.w || lp.w <= 0.0 || max(abs(lp.x), abs(lp.y)) > 1.01 * lp.w) {
            continue;
        }
        let faced = dot(n, frame_projector(i).origin.xyz - world_pos) > 0.0;
        if (!faced && !everywhere && projector_image_at(i, world_pos, mirrored).z == 0.0) {
            continue;
        }
        let share = softbox_share(i, slot - 1u, world_pos, n, projector_square(slot - 1u), light, turn);
        softbox_taken[slot - 1u] = 1.0 - share;
    }
}

// Whether a softbox may cast a shadow in this frame, for the shaders that
// shader_paths.rs does not go over (env.wgsl, far_terrain.wgsl): never in one
// without the filter.
fn softbox_on() -> bool {
    return SOFTBOX_PATH && frame_params_z() > 0.5;
}

// Light left by the shadow map of projector `i` (1: lit, or no map), as
// spotLightF.glsl with sampleSpotShadow / pcfSpotShadow (shadowUtil.glsl):
// the configured budget extends the Legacy Viewer's two-map limit without
// reducing each map's resolution (projector_shadows.rs). These shadows stop
// with the sun's (the last tenth of its shadow distance). A light with a
// size has its own filter, with the soft shadows on or off
// (`softbox_prepare`).
fn projector_shadow(i: i32, world_pos: vec3<f32>, n: vec3<f32>) -> f32 {
    let slot = frame_projector_map(i);
    if (!SHADOW_PATH || frame_params_z() < 0.5 || slot == 0u) {
        return 1.0;
    }
    let k = slot - 1u;
    let far = frame.cascade_splits.z;
    let depth = distance(world_pos, frame.camera_pos.xyz);
    if (depth >= far) {
        return 1.0;
    }
    // RenderSpotShadowOffset: the point is moved 4 cm along its normal
    let lp = frame.spot_vp[k] * vec4<f32>(world_pos + n * 0.04, 1.0);
    if (lp.w <= 0.0) {
        return 1.0;
    }
    let ndc = lp.xyz / lp.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z < 0.0 || ndc.z > 1.0) {
        return 1.0;
    }
    // a map is a quarter of the atlas wide: its texel in map coordinates
    let texel = 4.0 / f32(textureDimensions(shadow_map).x);
    let dims = vec2<f32>(textureDimensions(shadow_map));
    let square = projector_square(k);
    let origin = square.xy;
    let half = square.z;
    var s = -1.0;
    let light = frame_projector(i).params.z;
    if (SOFTBOX_PATH && light > 0.0) {
        s = 1.0 - softbox_taken[k];
    } else if (SOFT_PATH && frame_soft().z > 0.0) {
        s = projector_soft(k, world_pos + n * 0.04, n, uv, ndc.z, lp.w, origin, half, dims, texel);
    }
    if (s < 0.0) {
        var sum = 0.0;
        // pcfSpotShadow's five taps
        let taps = array<vec2<f32>, 5>(
            vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 1.5), vec2<f32>(1.0, -1.5), vec2<f32>(-1.0, 1.5), vec2<f32>(-2.0, -1.5));
        for (var t = 0; t < 5; t++) {
            let at = clamp(uv + taps[t] * texel, vec2<f32>(0.5 * texel), vec2<f32>(1.0 - 0.5 * texel));
            sum += textureSampleCompareLevel(shadow_map, shadow_sampler, (origin + at * half) / dims, ndc.z - 0.0002);
        }
        s = sum * 0.2;
    }
    // the map fades in and out as its projector takes or loses it
    s = clamp(s + frame.spot_fade[k / 4u][k % 4u], 0.0, 1.0);
    return mix(1.0, s, clamp((far - depth) / (far * 0.1), 0.0, 1.0));
}

// What a local light sends to a point.
struct LightAt {
    // distance attenuation; 0: the light does not reach the point
    atten: f32,
    // towards the light (a projector: towards the apex of its frustum)
    l: vec3<f32>,
    // color x intensity, a projector's through its texture
    color: vec3<f32>,
    // a projector's ambiance: its color and its amount
    amb_color: vec3<f32>,
    ambiance: f32,
    projector: bool,
    // a projector's shadow map on the point (already in `color`)
    shadow: f32,
    // how a projector reaches the point, for `beam_counts`
    beam: u32,
};

// Projector `i` of the frame's list on a point of normal `n`, seen at
// pixel `frag`.
fn projector_at(i: i32, world_pos: vec3<f32>, n: vec3<f32>, frag: vec2<f32>) -> LightAt {
    let lt = frame_light(i);
    var at: LightAt;
    at.shadow = 1.0;
    at.atten = 0.0;
    at.l = vec3<f32>(0.0, 0.0, 1.0);
    at.color = vec3<f32>(0.0);
    at.amb_color = vec3<f32>(0.0);
    at.ambiance = 0.0;
    at.projector = true;
    let to_l = lt.pos_radius.xyz - world_pos;
    let dist = length(to_l);
    let radius = lt.pos_radius.w;
    if (dist >= radius) {
        return at;
    }
    let atten = ll_light_atten(dist / radius, lt.color_falloff.w);
    let pj = frame_projector(i);
    // behind the projector's near plane: nothing
    let tc = pj.matrix * vec4<f32>(world_pos, 1.0);
    if (tc.z < 0.0 || atten <= 0.0) {
        return at;
    }
    at.atten = atten;
    if (LIGHTS_PATH && lights_listed()) {
        at.beam = BEAM_PAST;
    }
    at.l = normalize(pj.origin.xyz - world_pos);
    let uv = tc.xy / tc.w;
    if (uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0) {
        // beside the frustum: within reach (a shiny face may still show
        // the projector's image), lit by nothing
        return at;
    }
    if (LIGHTS_PATH && lights_listed()) {
        at.beam = BEAM_ON;
    }
    // the texture blurs with the distance from the light, past the focus
    let slot = pj.tex.x;
    let l_dist = -dot(to_l, pj.dir.xyz);
    let c = projector_diffuse(slot, uv, clamp((l_dist - pj.origin.w) / pj.dir.w, 0.0, 1.0));
    // the beam is shadowed, the ambiance is not (spotLightF): by the traced
    // lights' tint where it is traced (rt_lights.wgsl, which draws the
    // projectors with the point lights), by its shadow map elsewhere, by
    // both while its traced shadow comes or goes (`light_cast`)
    var traced = 0.0;
    if (local_traced(frag) && (frame_light_mode_z() & PROJECTORS_TRACED) != 0u) {
        traced = light_cast(i);
    }
    var beam = vec3<f32>(1.0);
    if (traced < 1.0) {
        at.shadow = projector_shadow(i, world_pos, n);
        beam = vec3<f32>(at.shadow);
    }
    if (traced > 0.0) {
        beam = mix(beam, local_share(frag), traced);
        at.shadow = dot(beam, vec3<f32>(0.2126, 0.7152, 0.0722));
    }
    at.color = lt.color_falloff.rgb * c.rgb * c.a * beam;
    at.ambiance = pj.params.y;
    if (at.ambiance > 0.0) {
        // getTexture2DLodAmbient: the image's mean color (its last level),
        // fading from the middle of the frustum to its corners
        var amb = projector_sample(slot, vec2<f32>(0.5), texture_last_level(slot));
        let off = uv - vec2<f32>(0.5);
        amb *= clamp((0.25 - dot(off, off)) / 0.25, 0.0, 1.0);
        at.amb_color = lt.color_falloff.rgb * amb.rgb * amb.a;
    }
    return at;
}

// How much of a highlight a light of `color` gives: all of it, or none for one
// that takes light away (a studio light below zero, its colour below zero), or
// a polished surface would show a dark one. A light through a picture has a
// colour for each of its own: any of them says it.
fn lamp_glint(color: vec3<f32>) -> f32 {
    return select(1.0, 0.0, min(color.r, min(color.g, color.b)) < 0.0);
}

// What the lights below zero take, of the lights summed last (`lamp_given`).
var<private> lamps_taken: vec3<f32> = vec3<f32>(0.0);

// What one local light adds to the others'. One below zero adds nothing: what
// it takes is counted apart, for `darkened`. Taken here, the same from each
// colour, it left the edge of a shade green on a skin, for the light on a
// surface is seldom grey.
fn lamp_given(light: vec3<f32>) -> vec3<f32> {
    let taken = min(light, vec3<f32>(0.0));
    lamps_taken -= taken;
    return light - taken;
}

// How much of the light `lit` of a surface the lights below zero leave: all but
// their share of all there is, the same of each colour to keep its hue, and
// none at the least.
fn lamps_leave(lit: vec3<f32>) -> f32 {
    let luminance = vec3<f32>(0.2126, 0.7152, 0.0722);
    let taken = dot(lamps_taken, luminance);
    if (!(taken > 0.0)) {
        return 1.0;
    }
    return max(1.0 - taken / max(dot(lit, luminance), 1e-6), 0.0);
}

// What the lights below zero left of the surface darkened last: for the share
// of it that the water's depth leaves alone (`water_scene_lit`), and for the
// reflections laid over it later (`metal_and_left`).
var<private> lamps_left: f32 = 1.0;

// The light `lit` of a surface, its own `glow` in it, without what the lights
// below zero take (`lamps_leave`). The glow stays, all that shows of it (a
// mirrored environment may hide more of it than `glow` says). Once for a
// surface, when all it shows is summed: what it mirrors, the sun's caustics,
// the wet ground's sheen. What was added after stayed as bright in the shade.
fn darkened(lit: vec3<f32>, glow: vec3<f32>) -> vec3<f32> {
    let kept = min(glow, lit);
    lamps_left = lamps_leave(lit - kept);
    // (the sky's part with the rest: the captures take it from the colour)
    capture_sky *= lamps_left;
    return select(kept + (lit - kept) * lamps_left, lit, lamps_left == 1.0);
}

// The G-buffer's fourth channel holds the metallic; and, while a light below
// zero shines (`light_projectors.zw`: the steps of the metallic and of `left` on
// a dimmed surface, 0 otherwise; renderer.rs `gbuf_steps`), what such lights
// leave of the surface, `left`, which the reflections laid over it take too
// (ssr.wgsl). An undimmed surface has the upper half of the channel for its
// metallic; the lower half goes down from there, darker and darker, for what is
// no metal, then for each step of the metallic. So with multisampling, whose
// resolve averages the channel over a pixel's samples, the edge between two
// undimmed surfaces is not dimmed, and the edge of a shade over what is no metal
// is by half: a pure metal, at the far ends, is never dimmed. (Between two
// surfaces partly metal, one of them dimmed, the mean may read as no metal.) So
// a plain 0 is no matte face's: `gbuffer_matte`, and what clears the G-buffer.
fn metal_and_left(metallic: f32, left: f32) -> f32 {
    let steps = frame.light_projectors.zw;
    if (steps.x == 0u) { return metallic; }
    let half = steps.x * steps.y;
    let metal = clamp(metallic, 0.0, 1.0);
    let dark = u32((1.0 - clamp(left, 0.0, 1.0)) * f32(steps.y) + 0.5);
    var code = half + u32(metal * f32(half - 1u) + 0.5);
    if (dark > 0u) {
        code = half - (u32(metal * f32(steps.x - 1u) + 0.5) * steps.y + dark);
    }
    return f32(code) / f32(2u * half - 1u);
}

// x the metallic and y `left`, back from the channel. The passes that have no
// use for `left` read the metallic by `metal_of` (rt_reflect.wgsl,
// dlss_guides.wgsl).
fn metal_left_of(held: f32) -> vec2<f32> {
    let steps = frame.light_projectors.zw;
    if (steps.x == 0u) { return vec2<f32>(held, 1.0); }
    let half = steps.x * steps.y;
    let code = u32(clamp(held, 0.0, 1.0) * f32(2u * half - 1u) + 0.5);
    if (code >= half) { return vec2<f32>(f32(code - half) / f32(half - 1u), 1.0); }
    let under = half - 1u - code;
    return vec2<f32>(f32(under / steps.y) / f32(steps.x - 1u), 1.0 - f32(under % steps.y + 1u) / f32(steps.y));
}

// One local light on a PBR surface (shade_pbr).
fn pbr_local_light(at: LightAt, n: vec3<f32>, v: vec3<f32>, f0: vec3<f32>, a: f32, nv: f32, diffuse_color: vec3<f32>) -> vec3<f32> {
    let lnl = max(dot(n, at.l), 0.0);
    if (at.atten <= 0.0 || lnl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let h = normalize(at.l + v);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let f = f_schlick(f0, vh);
    let spec = d_ggx(nh, a) * v_smith(nv, lnl, a) * f;
    let kd = (vec3<f32>(1.0) - f) * diffuse_color / PI;
    return (kd + spec * lamp_glint(at.color)) * lnl * (at.color * at.atten + projector_ambiance(at, lnl, 0.0));
}

// One local light on a classic surface (multiPointLightF, spotLightF); our
// colors carry the 3.25 PBR factor.
fn ll_diffuse_light(at: LightAt, n: vec3<f32>, base: vec3<f32>) -> vec3<f32> {
    if (at.atten <= 0.0) {
        return vec3<f32>(0.0);
    }
    let nl = dot(n, at.l);
    var local = vec3<f32>(0.0);
    if (nl > 0.0) {
        local = at.color / 3.25 * nl * at.atten * base;
    }
    if (at.projector) {
        // spotLightF: the ambiance lights the faces turned away
        let lit = max(nl, 0.0) * at.atten;
        local += base * projector_ambiance(at, max(nl, 0.0), lit) / 3.25 * max(-nl, 0.0);
    }
    return local;
}

// One local light on a PBR surface under a classic sky (multiPointLightF,
// spotLightF: a projector's ambiance is lit like its beam).
fn ll_pbr_light(at: LightAt, n: vec3<f32>, v: vec3<f32>, f0: vec3<f32>, ra: f32, nv: f32, diffuse_color: vec3<f32>) -> vec3<f32> {
    let lnl = max(dot(n, at.l), 0.0);
    if (at.atten <= 0.0 || lnl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let h = normalize(at.l + v);
    let f = f_schlick(f0, max(dot(v, h), 0.0));
    let spec = d_ggx(max(dot(n, h), 0.0), ra) * v_smith(nv, lnl, ra) * f;
    let diff = (vec3<f32>(1.0) - f) * diffuse_color / PI;
    let intensity = at.atten * at.color + projector_ambiance(at, lnl, 0.0);
    return intensity * clamp(lnl * (diff + spec * lamp_glint(at.color)), vec3<f32>(0.0), vec3<f32>(10.0));
}

// getProjectedLightAmbiance: light a projector adds whatever the angle,
// `nl` clamped to 0..1, `lit` the diffuse amount already given.
fn projector_ambiance(at: LightAt, nl: f32, lit: f32) -> vec3<f32> {
    if (at.ambiance <= 0.0) {
        return vec3<f32>(0.0);
    }
    var amb_da = (nl * 0.5 + 0.5) * at.ambiance + at.ambiance + (nl * nl * 0.5 + 0.5) * at.ambiance;
    amb_da = min(amb_da * at.atten, 1.0 - lit);
    return amb_da * at.amb_color;
}

// ------------------------------------------------- classic skies (Firestorm)
// Skies without reflection probe ambiance ("classic" EEP skies): objects are
// lit and hazed as the Second Life viewer does (atmosphericsFuncs.glsl,
// softenLightF.glsl, deferredUtil.glsl pbrBaseLight, hazeF.glsl) and the
// frame is not tone mapped. Values are in SL's own units (1 = white).

// SL lighting (classic or linear) instead of our HDR model: skies whose
// reflection probe ambiance is 0 or absent.
fn is_classic_sky() -> bool {
    return frame_sky_ll().x > 0.5;
}

// Classic mode proper (no reflection_probe_ambiance key at all).
fn ll_classic_mode() -> bool {
    return frame_sky_ll().x < 1.5;
}

// Sunlight for specular terms (linear).
fn ll_sun_linear(a: LLAtmos) -> vec3<f32> {
    if (ll_classic_mode()) {
        return srgb_to_linear(a.sunlit * 1.35);
    }
    return srgb_to_linear(a.sunlit);
}

fn ll_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let cl = max(c, vec3<f32>(0.0));
    let lo = cl * 12.92;
    let hi = 1.055 * pow(cl, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, cl <= vec3<f32>(0.0031308));
}

struct LLAtmos {
    sunlit: vec3<f32>,   // sRGB-like
    amblit: vec3<f32>,   // sRGB-like, before ambientLighting
    additive: vec3<f32>,
    atten: vec3<f32>,
};

// calcAtmosphericVars: `rel` = point minus camera (world, z up).
fn ll_atmos(rel_in: vec3<f32>) -> LLAtmos {
    return ll_atmos_core(rel_in, vec3<f32>(0.0, 0.0, 1.0), frame.sky_light.xyz, frame.sun_dir.xyz);
}

// calcAtmosphericVars as hazeF.glsl runs it over a surface: the point in
// eye space (rebuilt from the depth), `lightnorm` in world GL axes
// (LLEnvironment::toLightNorm: x north, y up, z east) and `light_dir` in eye
// space. The haze glow's first factor thus mixes eye and world axes: its
// hotspot is not along the sun for rays down to the water, where the
// world-space ll_atmos put a second sun on the sea (the Legacy Viewer shows
// none). `rel_world` = point minus camera (world, z up).
fn ll_atmos_eye(rel_world: vec3<f32>) -> LLAtmos {
    let forward = normalize((frame.inv_view_proj_rot * vec4<f32>(0.0, 0.0, 0.5, 1.0)).xyz);
    let up = normalize(frame.cam_up.xyz - forward * dot(frame.cam_up.xyz, forward));
    let right = cross(forward, up);
    let ln = frame.sky_light.xyz;
    return ll_atmos_core(
        ll_eye_axes(rel_world, right, up, forward),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(ln.y, ln.z, ln.x),
        ll_eye_axes(frame.sun_dir.xyz, right, up, forward),
    );
}

// A world vector in eye axes (x right, y up, z backward).
fn ll_eye_axes(v: vec3<f32>, right: vec3<f32>, up: vec3<f32>, forward: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(v, right), dot(v, up), -dot(v, forward));
}

// The body of calcAtmosphericVars: `rel_in` the point in the frame of
// `up_axis` (the altitude limit and the direction's nudge), `glow_norm` and
// `glow_light` the two vectors of the haze glow.
fn ll_atmos_core(rel_in: vec3<f32>, up_axis: vec3<f32>, glow_norm: vec3<f32>, glow_light: vec3<f32>) -> LLAtmos {
    var rel_pos = rel_in;
    let max_y = frame.sky_air[2].w;
    let rel_up = dot(rel_pos, up_axis);
    if (abs(rel_up) > max_y) {
        rel_pos *= max_y / abs(rel_up);
    }
    let rel_pos_norm = normalize(rel_pos + up_axis * 1e-6);
    let rel_pos_len = length(rel_pos);
    // Preserve the order of the extinction products. At very low
    // density a large forward glow can magnify one ulp of attenuation.
    let combined = frame.sky_air[2].rgb;
    let density_dist = rel_pos_len * frame.sky_ambient.w;
    let atten = exp(-combined * density_dist * frame_sky_ll().y);
    var haze_glow = dot(rel_pos_norm, glow_norm);
    haze_glow *= max(0.0, dot(glow_light, rel_pos_norm));
    haze_glow = max(1.0 - haze_glow, 0.001) * frame.sky_air[4].w;
    haze_glow = clamp(pow(haze_glow, frame.sky_glow.z), -100000.0, 100000.0) + 0.25;
    haze_glow *= frame.sky_light.w;
    let additive = frame.sky_air[3].rgb + frame.sky_air[4].rgb * haze_glow;
    var o: LLAtmos;
    o.sunlit = frame.sky_air[0].rgb;
    o.amblit = frame.sky_air[1].rgb;
    o.additive = min(additive * (vec3<f32>(1.0) - atten), vec3<f32>(10.0));
    o.atten = atten;
    return o;
}

// The experimental colored sky ambient: the first PBR release lit with the
// sky's ambient colour x RenderSkyAmbientScale 0.7, neither softened (pow
// 0.9, x 0.57) nor turned grey in linear mode (atmosphericsFuncs.glsl
// calcAtmosphericVarsLinear, settings.xml, tag
// Second_Life_Release#843866d-DRTVWR-559). It had no classic branch: a
// classic sky keeps its colour either way and only takes the 0.7 curve.
fn colored_sky_ambient() -> bool {
    return frame_sky_obj_light_w() > 0.5;
}

// ambientLighting: a touch of light opposite the sun.
fn ll_ambient_lighting(n: vec3<f32>) -> f32 {
    let a = min(abs(dot(n, frame.sun_dir.xyz)), 1.0) * 0.5;
    return 1.0 - a * a;
}

// hazeF.glsl applied to a lit color.
fn ll_haze(col: vec3<f32>, a: LLAtmos) -> vec3<f32> {
    // Nearby layers usually stay on the linear segment in all channels.
    let glow = a.additive * 2.0;
    if (all(glow <= vec3<f32>(0.04045))) {
        return col * a.atten + (glow / 12.92) * frame.sky_cloud_pd2.w;
    }
    return col * a.atten + srgb_to_linear(glow) * frame.sky_cloud_pd2.w;
}

// adjustIrradiance (SSAO only darkens the ambient): RenderSSAOIrradianceScale
// 0.6, RenderSSAOIrradianceMax 0.18, then ssao_effect_mat from
// RenderSSAOEffect (0.8, 1.0): value x 0.8, saturation x 1, i.e. minus 0.2 x
// the mean of the channels.
fn ll_ssao(irr: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    let ao = screen_ao(frag);
    let occluded = min(irr * 0.6, vec3<f32>(0.18));
    let effect = occluded - vec3<f32>(0.2 * (occluded.r + occluded.g + occluded.b) / 3.0);
    // (and the traced probes' sight of the sky, `screen_sky`, by
    // `traced_ambient`)
    return mix(effect, irr, ao) * mix(1.0, screen_sky(frag), traced_ambient());
}

// softenLightF.glsl final_scale: 1.1 on classic skies, applied to the whole
// sun + sky result of every surface (legacy and PBR, specular, environment
// and emissive included), but not to the local lights, which LL adds in
// another pass (multiPointLightF, its own final_scale 0.9).
fn ll_final_scale() -> f32 {
    return select(1.0, 1.1, ll_classic_mode());
}

// multiPointLightF.glsl final_scale.
fn ll_local_scale() -> f32 {
    return select(1.0, 0.9, ll_classic_mode());
}

// Sun and sky lighting of a classic (Blinn-Phong) surface: softenLightF
// legacy branch before its final_scale. `base` is the linear albedo.
fn ll_classic_sun_ambient(base: vec3<f32>, n: vec3<f32>, shadow: f32, frag: vec2<f32>, a: LLAtmos) -> vec3<f32> {
    let nl_sun = max(dot(n, frame.sun_dir.xyz), 0.0);
    if (ll_classic_mode()) {
        let irr = ll_ssao(a.amblit * ll_ambient_lighting(n), frag);
        var sun = vec3<f32>(0.0);
        if (nl_sun > 0.0) {
            let sunlit = a.sunlit * 1.35 * sun_glass;
            let sun_contrib = vec3<f32>(classic_shadowed(pow(nl_sun, 1.2), shadow));
            sun = ll_linear_to_srgb(sun_contrib) * sunlit * 0.7;
        }
        // GTAO's indirect light (Aurora's own: the Legacy Viewer has none)
        return (srgb_to_linear(irr * 0.9 + sun) + screen_indirect(frag) * traced_bounced()) * base;
    }
    // linear mode: grey sky ambient, linear sunlight, plain lambert
    let amb_lin = srgb_to_linear(a.amblit * ll_ambient_lighting(n));
    let amb_grey = vec3<f32>(dot(amb_lin, vec3<f32>(0.2126, 0.7152, 0.0722)));
    let irr = ll_ssao(select(amb_grey, amb_lin, colored_sky_ambient()), frag);
    return (irr + classic_shadowed(nl_sun, shadow) * srgb_to_linear(a.sunlit) * sun_glass + screen_indirect(frag) * traced_bounced()) * base;
}

// Local lights on a classic surface (multiPointLightF): light color x n.l x
// attenuation x albedo, with its final_scale. A legacy face takes the same
// with its highlights, in one walk (object.wgsl `legacy_local`), but on a Mac
// (lib.rs `one_lamp_walk`).
fn ll_local_diffuse(base: vec3<f32>, n: vec3<f32>, world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    lamps_taken = vec3<f32>(0.0);
    var local = vec3<f32>(0.0);
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    let share = local_share(frag);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = shared_light(i, share);
        let to_l = lt.pos_radius.xyz - world_pos;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist < radius) {
            lights.at += 1u;
            let nl = dot(n, to_l / max(dist, 1e-4));
            if (nl > 0.0) {
                local += lamp_given(lt.color_falloff.rgb / 3.25 * nl * ll_light_atten(dist / radius, lt.color_falloff.w) * base);
            }
        }
    }
    if (!FOLD_BLEND_POINTS) {
        for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
            let at = projector_at(i, world_pos, n, frag);
            spots.at += beam_counts(spots.at, at.beam);
            local += lamp_given(ll_diffuse_light(at, n, base));
        }
    }
    lamps_taken *= ll_local_scale();
    return local * ll_local_scale();
}

// Diffuse lighting of a classic surface without specular or emissive (the
// snow): sun and sky with the final scale, plus the local lights. (As
// `shade_pbr`, for the caller to darken.)
fn ll_classic_diffuse(base: vec3<f32>, n: vec3<f32>, world_pos: vec3<f32>, shadow: f32, frag: vec2<f32>, a: LLAtmos) -> vec3<f32> {
    let local = ll_local_diffuse(base, n, world_pos, frag);
    return ll_classic_sun_ambient(base, n, shadow, frag, a) * ll_final_scale() + local;
}

// calcDiffuseSpecular (deferredUtil.glsl): base x (1 - F0) x (1 - metallic).
fn ll_pbr_diffuse_color(base: vec3<f32>, metallic: f32) -> vec3<f32> {
    return base * 0.96 * (1.0 - metallic);
}

// pbrBaseLight classic mode (deferredUtil.glsl): metallic-roughness surfaces
// recombined like Blinn-Phong ones, plus the image based specular (pbrIbl),
// before softenLightF's final_scale. The local lights are separate
// (ll_classic_pbr_local), as LL adds them in another pass.
fn ll_classic_pbr(base: vec3<f32>, metallic: f32, roughness_in: f32, env_roughness_in: f32, mat_ao: f32, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>, shadow: f32, frag: vec2<f32>, a: LLAtmos) -> vec3<f32> {
    let roughness = clamp(roughness_in, 0.04, 1.0);
    // (as `shade_pbr`'s)
    let env_rough = clamp(env_roughness_in, 0.04, 1.0);
    let ra = roughness * roughness;
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let diffuse_color = ll_pbr_diffuse_color(base, metallic);
    let nv = max(dot(n, v), 1e-4);
    let sunlit = a.sunlit * 1.35;
    let irr = srgb_to_linear(ll_ssao(a.amblit * ll_ambient_lighting(n), frag) * 0.9);
    let l = normalize(frame.sun_dir.xyz);
    let nl = max(dot(n, l), 0.0);
    var final_sun = vec3<f32>(0.0);
    if (nl > 0.0) {
        let h = normalize(l + v);
        let nh = max(dot(n, h), 0.0);
        let vh = max(dot(v, h), 0.0);
        let f = f_schlick(f0, vh);
        let spec = d_ggx(nh, ra) * v_smith(nv, nl, ra) * f;
        let diff = (vec3<f32>(1.0) - f) * diffuse_color / PI;
        let sun_contrib = srgb_to_linear(ll_linear_to_srgb(vec3<f32>(classic_shadowed(pow(nl, 1.2), shadow))) * sunlit * 0.7) * PI;
        final_sun = clamp(sun_contrib * (diff + spec) * sun_glass * shadow_lift(shadow), vec3<f32>(0.0), vec3<f32>(10.0));
    }
    var col = srgb_to_linear(ll_linear_to_srgb(irr * diffuse_color) + ll_linear_to_srgb(final_sun) * 1.1);
    // GTAO's indirect light (Aurora's own: the Legacy Viewer has none)
    col += diffuse_color * screen_indirect(frag) * mat_ao * traced_bounced();
    // pbrBaseLight adds the image based specular (pbrIbl: radiance x
    // (F0 x brdf.x + brdf.y) x ao) on classic skies too. LL samples its
    // reflection probes; without them the radiance is the sky reflection,
    // blurred toward the hemisphere with roughness, or the mirror.
    let r = reflect(-v, n);
    var env = probe_radiance(probe_point(world_pos, n), frag, r, env_rough, n);
    let m = mirror_tap(world_pos, r, 1.0 - clamp(env_roughness_in, 0.0, 1.0));
    env = mix(env, m.rgb, m.a);
    // pbrIbl scales the specular by the material's occlusion only (ORM red);
    // SSAO darkens the irradiance alone (adjustIrradiance). The classic
    // ambient (finalAmbient) does not take that occlusion. GTAO adds its
    // specular occlusion (Aurora's own: the Legacy Viewer has no bent
    // normal), 1 otherwise.
    col += env * env_brdf(f0, env_rough, nv) * mat_ao * specular_occlusion(frag, r, env_rough, 1.0);
    return col;
}

// Local lights on a PBR surface (multiPointLightF -> pbrCalcPointLightOrSpotLight),
// with multiPointLightF's final_scale.
fn ll_classic_pbr_local(base: vec3<f32>, metallic: f32, roughness_in: f32, n: vec3<f32>, v: vec3<f32>, world_pos: vec3<f32>, frag: vec2<f32>) -> vec3<f32> {
    let roughness = clamp(roughness_in, 0.04, 1.0);
    let ra = roughness * roughness;
    let f0 = mix(vec3<f32>(0.04), base, metallic);
    let diffuse_color = ll_pbr_diffuse_color(base, metallic);
    let nv = max(dot(n, v), 1e-4);
    lamps_taken = vec3<f32>(0.0);
    var col = vec3<f32>(0.0);
    var lights = light_walk(world_pos, frag);
    var spots = projector_walk(lights);
    let share = local_share(frag);
    for (var i = next_light(&lights); i >= 0; i = next_light(&lights)) {
        let lt = shared_light(i, share);
        let to_l = lt.pos_radius.xyz - world_pos;
        let dist = length(to_l);
        let radius = lt.pos_radius.w;
        if (dist < radius) {
            lights.at += 1u;
            let ll = to_l / max(dist, 1e-4);
            let lnl = max(dot(n, ll), 0.0);
            if (lnl > 0.0) {
                let h = normalize(ll + v);
                let f = f_schlick(f0, max(dot(v, h), 0.0));
                let spec = d_ggx(max(dot(n, h), 0.0), ra) * v_smith(nv, lnl, ra) * f;
                let diff = (vec3<f32>(1.0) - f) * diffuse_color / PI;
                let intensity = ll_light_atten(dist / radius, lt.color_falloff.w) * lt.color_falloff.rgb;
                col += lamp_given(intensity * clamp(lnl * (diff + spec * lamp_glint(lt.color_falloff.rgb)), vec3<f32>(0.0), vec3<f32>(10.0)));
            }
        }
    }
    if (!FOLD_BLEND_POINTS) {
        for (var i = next_light(&spots); i >= 0; i = next_light(&spots)) {
            let at = projector_at(i, world_pos, n, frag);
            spots.at += beam_counts(spots.at, at.beam);
            col += lamp_given(ll_pbr_light(at, n, v, f0, ra, nv, diffuse_color));
        }
    }
    lamps_taken *= ll_local_scale();
    return col * ll_local_scale();
}

// Local water controls and history. Opaque GTAO depth is never overwritten.
struct WaterFxControls { area: vec4<f32>, previous: vec4<f32>, clock: vec4<f32>, counts: vec4<u32>, sea_area: vec4<f32>, sea: WaterSea, fine: vec4<f32>, wet: vec4<f32>, far: vec4<f32> };
struct WaterFxEvent { position: vec4<f32>, motion: vec4<f32>, params: vec4<f32> };
@group(0) @binding(15) var water_field: texture_2d<f32>;
@group(0) @binding(16) var<storage, read> water_events: array<WaterFxEvent>;
@group(0) @binding(17) var<uniform> water_fx: WaterFxControls;
@group(0) @binding(18) var water_ground: texture_2d<f32>;
@group(0) @binding(19) var water_light: texture_2d<f32>;
// the wind sea's finer maps (water_ocean_gpu.rs): per cascade its
// displacement and slopes, then the foam; `fine` in water_fx says whether
// they hold this frame's sea and their tiles
@group(0) @binding(45) var water_fine: texture_2d_array<f32>;
fn water_fx_on(bit: u32) -> bool { return WATER_FX_PATH && (water_fx.counts.z & bit) != 0u; }
fn water_fx_uv(p: vec2<f32>) -> vec2<f32> { return (p - water_fx.area.xy) / max(water_fx.area.z,1.0); }
fn water_fx_bed(p: vec2<f32>) -> vec2<f32> {
    let uv = water_fx_uv(p);
    // (off the grid, deep water at the level there: past the connected
    // regions, the void water's own, water_level_over)
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { let l = water_level_over(p); return vec2<f32>(l - 20.0, l); }
    let pos = clamp(uv * 64.0 - 0.5,vec2<f32>(0.0),vec2<f32>(63.0));
    let i = vec2<i32>(floor(pos)); let j = min(i + vec2<i32>(1),vec2<i32>(63)); let f = fract(pos);
    return mix(mix(textureLoad(water_ground,i,0).xy,textureLoad(water_ground,vec2<i32>(j.x,i.y),0).xy,f.x),
        mix(textureLoad(water_ground,vec2<i32>(i.x,j.y),0).xy,textureLoad(water_ground,j,0).xy,f.x),f.y);
}
// One texel of the sea grid (water_effects.rs `WaterGround::sea`, 128 a
// side under the 64 bathymetry rows): x the wave depth, y the shelter
// packed (`pack_shelter`: calm in 1/255, clearance in centimetres), z the
// main swell's refraction (its travel's offset from the plane wave, m), w
// its swell reach and chop packed. Decoded before any mix:
// [0] depth, calm, travel, swell reach; [1].x clearance, .y chop.
fn water_fx_sea_texel(c: vec2<i32>) -> array<vec4<f32>,2> {
    let t=textureLoad(water_ground,c+vec2<i32>(0,64),0);
    // the previous grid, all of it, fading out (WaterGround::sea_prev, the
    // sea's shore.x the fade): its refraction offset, swell reach and chop,
    // its depth and its shelter (a prim entering or leaving the shelter
    // calmed or roughened a patch of sea at once, a pop)
    let blend=water_fx.sea.shore.x;
    // (gone once the fade is over, nearly always: not read then)
    if(blend>=1.0){
        let high=floor(t.y/256.0);let exposure=water_fx_exposure(t.w);
        return array<vec4<f32>,2>(vec4<f32>(t.x,(t.y-high*256.0)/255.0,t.z,exposure.x),vec4<f32>(high/100.0,exposure.y,t.z,0.0));
    }
    let old=textureLoad(water_ground,c+vec2<i32>(0,192),0);
    let high=floor(t.y/256.0);
    let old_high=floor(old.w/256.0);
    let calm=mix((old.w-old_high*256.0)/255.0,(t.y-high*256.0)/255.0,blend);
    let clear=mix(old_high/100.0,high/100.0,blend);
    let now=water_fx_exposure(t.w);let was=water_fx_exposure(old.y);
    let exposure=mix(was,now,blend);
    // (the swell's travel of both grids: their waves crossfade, water_fx_sea_at)
    return array<vec4<f32>,2>(vec4<f32>(mix(old.z,t.x,blend),calm,t.z,exposure.x),vec4<f32>(clear,exposure.y,old.x,0.0));
}
// A cell's swell reach and chop (`pack_exposure`: 1/255 each).
fn water_fx_exposure(packed: f32) -> vec2<f32> {
    let high=floor(packed/256.0);
    return vec2<f32>(high/255.0,(packed-high*256.0)/255.0);
}
// The far sea at `p`, round the sea grid (water_effects.rs `FarSea::at`, 128
// cells of 16 m from row 1920: per cell its depth and its packed exposure,
// then the previous one's): depth, swell reach, chop; open sea past it.
fn water_fx_far(p: vec2<f32>) -> vec3<f32> {
    let uv=(p-water_fx.far.xy)/max(water_fx.far.z,1.0);
    let pos=clamp(uv*128.0-0.5,vec2<f32>(0.0),vec2<f32>(127.0));
    let i=vec2<i32>(floor(pos));let j=min(i+vec2<i32>(1),vec2<i32>(127));let f=fract(pos);
    let sea=mix(mix(water_fx_far_texel(i),water_fx_far_texel(vec2<i32>(j.x,i.y)),f.x),
        mix(water_fx_far_texel(vec2<i32>(i.x,j.y)),water_fx_far_texel(j),f.x),f.y);
    return select(sea,vec3<f32>(20.0,1.0,1.0),any(uv<vec2<f32>(0.0)) || any(uv>vec2<f32>(1.0)));
}
fn water_fx_far_texel(c: vec2<i32>) -> vec3<f32> {
    let t=textureLoad(water_ground,c+vec2<i32>(0,1920),0);
    let now=vec3<f32>(t.x,water_fx_exposure(t.y));
    return mix(vec3<f32>(t.z,water_fx_exposure(t.w)),now,clamp(water_fx.far.w,0.0,1.0));
}
struct WaterSeaCell { depth: f32, shelter: vec2<f32>, travel: f32, travel_prev: f32, shadow: f32, chop: f32 };
// The sea grid at `p`, bilinear; outside it, its nearest edge: what stands
// in the water there fades out over 120 m, its depth and exposure turn into
// the far sea's over 32 m (without one, into the open sea's over the 120 m),
// the swell's travel goes on as a plane wave from the edge's
// (`WaterGround::sea_cell`, `FarSea::past_edge`).
fn water_fx_sea_cell(p: vec2<f32>) -> WaterSeaCell {
    let lo=water_fx.sea_area.xy;let extent=max(water_fx.sea_area.z,1.0);
    let inside=clamp(p,lo,lo+vec2<f32>(extent));
    let pos=clamp((inside-lo)/extent*128.0-0.5,vec2<f32>(0.0),vec2<f32>(127.0));
    let i=vec2<i32>(floor(pos));let j=min(i+vec2<i32>(1),vec2<i32>(127));let f=fract(pos);
    let t00=water_fx_sea_texel(i);let t10=water_fx_sea_texel(vec2<i32>(j.x,i.y));
    let t01=water_fx_sea_texel(vec2<i32>(i.x,j.y));let t11=water_fx_sea_texel(j);
    let a=mix(mix(t00[0],t10[0],f.x),mix(t01[0],t11[0],f.x),f.y);
    let b=mix(mix(t00[1],t10[1],f.x),mix(t01[1],t11[1],f.x),f.y);
    let clear=b.x;
    let past=distance(p,inside);
    let out=smoothstep(0.0,120.0,past);
    // (`select`, no `if`: with the far sea read in a branch here, NVIDIA's
    // Linux driver (620.85) hung the card in the blended faces' shaders,
    // which run this in a loop, water_fx_under_waves_noinline)
    let beyond=past>0.0 && water_fx.far.z>0.0;
    let sea=select(vec3<f32>(20.0,1.0,1.0),water_fx_far(p),beyond);
    let to=select(out,smoothstep(0.0,32.0,past),beyond);
    var cell:WaterSeaCell;
    cell.depth=mix(a.x,sea.x,to);
    cell.shelter=mix(vec2<f32>(a.y,clear),vec2<f32>(1.0,6.0),out);
    // the plane wave along the swell now, and the grid's refraction offset,
    // its edge's going on past the grid (faded out there, tens of metres of
    // the swell's delay were squeezed into the fade: a line of short waves
    // all round the grid, some 256 m out)
    let plane=dot(p-lo,water_fx.sea.trains[0].xy);
    cell.travel=plane+a.z;
    cell.travel_prev=plane+b.z;
    cell.shadow=mix(a.w,sea.y,to);
    cell.chop=mix(b.y,sea.z,to);
    return cell;
}
// The swell's ray label at `p` (x: its offset from the open plane across
// its way, m; y: the seam where its two arms cross in an island's lee),
// both grids' mixed by the fade, bilinear (water_effects.rs SEA_LABEL_ROW:
// new, previous, new seam, previous seam); past the grid its edge's label
// going on (the bake brings it back to the open sea's there) and its seam
// fading out. Read once a point, by water_fx_sea_at, for the swell's sets
// (water_sets) and its sway on the seam (water_sea's `slide`).
fn water_fx_sea_label(p: vec2<f32>) -> vec2<f32> {
    let lo=water_fx.sea_area.xy;let extent=max(water_fx.sea_area.z,1.0);
    let inside=clamp(p,lo,lo+vec2<f32>(extent));
    let pos=clamp((inside-lo)/extent*128.0-0.5,vec2<f32>(0.0),vec2<f32>(127.0));
    let i=vec2<i32>(floor(pos));let j=min(i+vec2<i32>(1),vec2<i32>(127));let f=fract(pos);
    let r=vec2<i32>(0,1792);
    let l=mix(mix(textureLoad(water_ground,i+r,0),textureLoad(water_ground,vec2<i32>(j.x,i.y)+r,0),f.x),
        mix(textureLoad(water_ground,vec2<i32>(i.x,j.y)+r,0),textureLoad(water_ground,j+r,0),f.x),f.y);
    let b=clamp(water_fx.sea.shore.x,0.0,1.0);
    let out=smoothstep(0.0,120.0,distance(p,inside));
    return vec2<f32>(mix(l.y,l.x,b),mix(mix(l.w,l.z,b),0.0,out));
}
// The spectrum's wind sea at `p` (water_fft.rs `OceanMaps::sample`): per
// cascade, its maps in the bathymetry texture from row 320 (displacement
// xyz and ∂Dx/∂y, then the slopes and ∂Dx/∂x, ∂Dy/∂y, then the lingering
// foam), bilinear and wrapping over the cascade's tile. Where a pixel spans
// `footprint` m, a cascade's slopes and folds fade before they alias; the
// long chop's foam does not (a smooth field: kept, the whitecaps vanished
// toward the horizon and at grazing angles, where pixels are long).
// (`fine`: the surface's own reading, whose short cascade's slope comes
// from the GPU's finer maps when they are on: water_fx_fine)
// Each cascade is taken by its share where the sea is read as `at`
// (water_ocean_weights): the open sea's two, or the lakes' chop over a
// short fetch (the third cascade, `sea.lake`).
fn water_fx_ocean(p: vec2<f32>, footprint: f32, fine: bool, at: WaterSeaAt) -> WaterOceanAt {
    var o=water_ocean_none();
    if(water_fx.sea.shore.w<=0.0){return o;}
    let shares=water_ocean_weights(at.chop);
    for(var c=0;c<3;c++){
        let w=select(shares.x,shares.y,c==2);
        if(w<=0.0 || (c==2 && water_fx.sea.lake.x<=0.0)){continue;}
        let tile=select(select(water_fx.sea.shore.y,water_fx.sea.shore.z,c==1),water_fx.sea.lake.x,c==2);
        let pos=fract((p-water_fx.sea.home.xy)/tile)*128.0;
        let base=floor(pos);let f=pos-base;
        let i=vec2<i32>(base)%vec2<i32>(128);let j=(i+vec2<i32>(1))%vec2<i32>(128);
        let row=320+c*384;
        let d00=textureLoad(water_ground,vec2<i32>(i.x,row+i.y),0);let d10=textureLoad(water_ground,vec2<i32>(j.x,row+i.y),0);
        let d01=textureLoad(water_ground,vec2<i32>(i.x,row+j.y),0);let d11=textureLoad(water_ground,vec2<i32>(j.x,row+j.y),0);
        let d=mix(mix(d00,d10,f.x),mix(d01,d11,f.x),f.y);
        // (the long chop's shortest waves are 10 m, the ripples' and the
        // lakes' chop's ~2 m on the whole: a pixel past a fraction of them
        // aliases them)
        let k=select(2.5,0.63,c==0);
        let att=(1.0-smoothstep(0.5,2.0,k*footprint))*w;
        o.offset+=d.xyz*w;
        // (not read where they have faded out)
        var s=vec4<f32>(0.0);
        if(att>0.0){
            let s00=textureLoad(water_ground,vec2<i32>(i.x,row+128+i.y),0);let s10=textureLoad(water_ground,vec2<i32>(j.x,row+128+i.y),0);
            let s01=textureLoad(water_ground,vec2<i32>(i.x,row+128+j.y),0);let s11=textureLoad(water_ground,vec2<i32>(j.x,row+128+j.y),0);
            s=mix(mix(s00,s10,f.x),mix(s01,s11,f.x),f.y);
        }
        if(!(fine && c==1 && water_fine_on())){o.slope+=s.xy*att;}
        // The fold the whitecaps are cut from, read as a Catmull-Rom spline
        // where a texel spans more than a pixel (the surface's own reading,
        // `fine`): bilinear, the fold creases at every texel's edge, and
        // cut at the whitecaps' threshold a tight crest's foam took a corner
        // at each crease, the corners sliding along as the crest ran
        // through the fixed texels (the long chop's are 1.5 m, its tight
        // crests a few texels across). The spline goes through the texels'
        // values, so the crests fold as much as the CPU's maps say
        // (water_cap_folds' coverage); further out it is the bilinear one.
        // Only the whitecaps take it (`fold`): the surface's slope is bent
        // through the Jacobian (water_sea), up to four times where a shore
        // wave nearly folds, and with a smooth Jacobian against the
        // bilinear slope the breakers' foam sheets were dimpled in a
        // lattice of the texels.
        let jac=vec3<f32>(s.z,d.w,s.w);
        var even=jac;
        let texel=tile/128.0;
        let near=1.0-smoothstep(texel*0.5,texel*1.5,footprint);
        // (low quality keeps the bilinear one. The spline is read with the
        // foam's, from the foam map, which holds the fold's terms too:
        // water_fft.rs `pack_fold`. Only the long chop leaves any foam,
        // water_fft.rs `linger`: the others' spline is read for their
        // fold alone, and their foam never)
        var spline=vec4<f32>(0.0);
        if(fine && water_fx.counts.w>0u && (c==0 || (near>0.0 && att>0.0))){spline=water_fx_ocean_fold_foam(row+256,i,f);}
        if(fine && near>0.0 && water_fx.counts.w>0u){even=mix(jac,spline.xyz,near);}
        o.jacobian+=jac*att;
        o.fold+=even*att;
        // (the foam is the drawn surface's alone, `fine`: the waves' shape
        // and what floats on it do not read it. Low quality takes it
        // bilinear, 4 reads for 16)
        if(fine && c==0){
            var foam=0.0;
            if(water_fx.counts.w>0u){foam=spline.w;}
            else{
                foam=mix(mix(textureLoad(water_ground,vec2<i32>(i.x,row+256+i.y),0).x,textureLoad(water_ground,vec2<i32>(j.x,row+256+i.y),0).x,f.x),
                    mix(textureLoad(water_ground,vec2<i32>(i.x,row+256+j.y),0).x,textureLoad(water_ground,vec2<i32>(j.x,row+256+j.y),0).x,f.x),f.y);
            }
            o.foam=max(o.foam,foam*w);
        }
    }
    return o;
}
// The spectrum's displacement at `p` as the water's mesh can show it where
// its cells are `cell` m (scene/water.rs `lod_mesh`, env.wgsl
// `water_lod_morph`): per cascade from the copy of its map whose texels
// match the cells (water_fft.rs `displacement_mips`, from row 1600: halved
// up to five times), so the waves shorter than about two cells are averaged
// away instead of read at each vertex. (Read at full detail, a mesh of 2 to
// 16 m cells caught a storm's short waves at its vertices, a new pick each
// frame as they ran: the far sea vibrated, and near crests stood up in
// spikes, 2026-12-11.) The surface's light keeps every wave
// (water_fx_ocean, per pixel).
fn water_fx_ocean_shape(p: vec2<f32>, cell: f32, at: WaterSeaAt) -> vec3<f32> {
    var offset=vec3<f32>(0.0);
    if(water_fx.sea.shore.w<=0.0){return offset;}
    let shares=water_ocean_weights(at.chop);
    for(var c=0;c<3;c++){
        let w=select(shares.x,shares.y,c==2);
        if(w<=0.0 || (c==2 && water_fx.sea.lake.x<=0.0)){continue;}
        let tile=select(select(water_fx.sea.shore.y,water_fx.sea.shore.z,c==1),water_fx.sea.lake.x,c==2);
        // (texels half again the cells: a copy's box and its bilinear
        // reading still let some of the waves near two cells through)
        let wanted=log2(max(1.5*cell*128.0/max(tile,1.0),1.0));
        // (past the smallest copy, four texels a side, the cascade fades
        // to its mean, nothing: kept, its waves aliased on that copy)
        let kept=w*(1.0-smoothstep(5.0,6.0,wanted));
        if(kept<=0.0){continue;}
        let lod=min(wanted,5.0);
        let l0=floor(lod);let t=lod-l0;
        var d=water_fx_ocean_level(p,tile,c,i32(l0));
        if(t>0.0){d=mix(d,water_fx_ocean_level(p,tile,c,min(i32(l0)+1,5)),t);}
        offset+=d*kept;
    }
    return offset;
}
// One cascade's displacement at `p` from its map (`level` 0) or its copy
// halved `level` times (water_fx_ocean_shape), bilinear and wrapping over
// its tile. A copy's texel is the mean of 2^level of the map's, centred on
// their middle: read half a map's texel less half a copy's one further on.
fn water_fx_ocean_level(p: vec2<f32>, tile: f32, c: i32, level: i32) -> vec3<f32> {
    let n=128>>u32(level);
    let pos=fract((p-water_fx.sea.home.xy)/tile)*f32(n)-0.5+0.5/f32(1<<u32(level));
    let base=floor(pos);let f=pos-base;
    let i=(vec2<i32>(base)%vec2<i32>(n)+vec2<i32>(n))%vec2<i32>(n);let j=(i+vec2<i32>(1))%vec2<i32>(n);
    let x0=select(128-2*n,0,level==0);
    let row=select(1600+c*64,320+c*384,level==0);
    let d00=textureLoad(water_ground,vec2<i32>(x0+i.x,row+i.y),0).xyz;let d10=textureLoad(water_ground,vec2<i32>(x0+j.x,row+i.y),0).xyz;
    let d01=textureLoad(water_ground,vec2<i32>(x0+i.x,row+j.y),0).xyz;let d11=textureLoad(water_ground,vec2<i32>(x0+j.x,row+j.y),0).xyz;
    return mix(mix(d00,d10,f.x),mix(d01,d11,f.x),f.y);
}
// The cubic B-spline's weights at `t` (0..1) for the texels at -1, 0, 1
// and 2 from the one under it.
fn water_bspline(t: f32) -> vec4<f32> {
    let it=1.0-t;let t2=t*t;let t3=t2*t;
    return vec4<f32>(it*it*it,3.0*t3-6.0*t2+4.0,-3.0*t3+3.0*t2+3.0*t+1.0,t3)/6.0;
}
// The Catmull-Rom spline's weights at `t` (0..1) for the texels at -1, 0,
// 1 and 2 from the one under it: through every texel's value, smooth in
// its slope across their edges.
fn water_catmull_rom(t: f32) -> vec4<f32> {
    return vec4<f32>(t*(-0.5+t*(1.0-0.5*t)),1.0+t*t*(-2.5+1.5*t),t*(0.5+t*(2.0-1.5*t)),t*t*(-0.5+0.5*t));
}
// A cascade's fold and foam at texel `base` plus `f`, from its foam map
// (`row`), over the 4 x 4 texels round it, wrapping (water_fx_ocean).
// - `xyz`: the displacement Jacobian (∂Dx/∂x, ∂Dx/∂y, ∂Dy/∂y, which the
//   map's `yzw` hold: water_fft.rs `pack_fold`), as a Catmull-Rom spline.
// - `w`: the foam (the map's `x`), as a cubic B-spline. The foam maps are
//   made texel by texel (each keeps the most its crests folded, fading:
//   water_fft.rs `linger`), so a crest passing stamps its trail square by
//   square: read bilinear, and thresholded into the whitecaps' foam, the
//   trail's end showed those squares, sliding as the foam rode on
//   (reported on the grid and in the demo). A B-spline is smooth
//   everywhere: the stamped squares read as rounded patches.
//   (OceanMaps::sample_weighted alike.)
// Both from one map: 16 reads, where the two apart took 48.
fn water_fx_ocean_fold_foam(row: i32, base: vec2<i32>, f: vec2<f32>) -> vec4<f32> {
    let cx=water_catmull_rom(f.x);let cy=water_catmull_rom(f.y);
    let bx=water_bspline(f.x);let by=water_bspline(f.y);
    var fold=vec3<f32>(0.0);var foam=0.0;
    for(var y=0;y<4;y++){
        var fold_line=vec3<f32>(0.0);var foam_line=0.0;
        for(var x=0;x<4;x++){
            let q=(base+vec2<i32>(x-1,y-1)+vec2<i32>(128))%vec2<i32>(128);
            let t=textureLoad(water_ground,vec2<i32>(q.x,row+q.y),0);
            fold_line+=t.yzw*cx[x];
            foam_line+=t.x*bx[x];
        }
        fold+=fold_line*cy[y];
        foam+=foam_line*by[y];
    }
    return vec4<f32>(fold,foam);
}
// One map of a cascade (`row`: its first row) at `q` in tiles, bilinear and
// wrapping.
fn water_fx_ocean_tap(q:vec2<f32>,row:i32)->vec4<f32> {
    let pos=fract(q)*128.0;
    let base=floor(pos);let f=pos-base;
    let i=vec2<i32>(base)%vec2<i32>(128);let j=(i+vec2<i32>(1))%vec2<i32>(128);
    return mix(mix(textureLoad(water_ground,vec2<i32>(i.x,row+i.y),0),textureLoad(water_ground,vec2<i32>(j.x,row+i.y),0),f.x),
        mix(textureLoad(water_ground,vec2<i32>(i.x,row+j.y),0),textureLoad(water_ground,vec2<i32>(j.x,row+j.y),0),f.x),f.y);
}
// Whether the frame's own water surface lies in front of `world_pos`, as
// drawn at its pixel (the nearest water's depth, env.wgsl `fs_water_mask`,
// written before the scene): 1 behind the water, 0 in front of it, -1 not
// known here (a reflection, no water drawn at that pixel, a pixel the
// water is kept out of, off the screen). The surface itself decides, to the
// pixel: by the waves' shape worked out again here (water_fx_under_waves_noinline),
// the shore just above a trough's waterline took the water's fog, dark
// and without the weather's, and the bed just under it the weather's, a
// pale band through the water, at every shore in a high sea (the human,
// 2026-11-29). The water particles hide behind it the same way
// (water_particle_unhidden).
fn water_drawn_over(world_pos: vec3<f32>) -> i32 {
    if (in_reflection_pass()) { return -1; }
    let clip = world_clip(world_pos);
    if (clip.w <= 0.0) { return -1; }
    let uv = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return -1; }
    let size = vec2<i32>(textureDimensions(water_interface));
    let pixel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    let first = textureLoad(water_interface, pixel, 0);
    if (first <= 0.0 || textureLoad(water_exclusion_mask, pixel, 0).r < 0.5) { return -1; }
    // (both as the distance along the view: water_interface_depth's 1/(1+w))
    let water = 1.0 / first - 1.0;
    return select(0, 1, clip.w > water + 0.02);
}

// How far from the camera along the view `d` the frame's own water
// surface lies at screen point `uv` (m), as drawn there (the nearest
// water's depth, env.wgsl `fs_water_mask`); far away where none is drawn,
// it is kept out, or in a reflection. For what is drawn over the whole
// screen and must stop at the water (the distant rain, fs_rain_far).
fn water_drawn_distance(uv: vec2<f32>, d: vec3<f32>) -> f32 {
    if (in_reflection_pass()) { return 1e9; }
    let size = vec2<i32>(textureDimensions(water_interface));
    let pixel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    let first = textureLoad(water_interface, pixel, 0);
    if (first <= 0.0 || textureLoad(water_exclusion_mask, pixel, 0).r < 0.5) { return 1e9; }
    // (its distance along the view: water_interface_depth's 1/(1+w), w the
    // view depth, a metre along `d` some `per` of it)
    let per = world_clip(frame.camera_pos.xyz + d).w;
    return (1.0 / first - 1.0) / max(per, 1e-4);
}

// Whether `world_pos` is under the wind's waves as they are drawn there
// (water_fogs_source), not under the camera's water level: that is the
// waves' height where the camera is, so as it rode a swell up and down,
// everything down to its crest or its trough took the water's fog, and a
// trough left the shore and the rocks above it tinted as if still under
// the water (the human, 2026-11-29). The waves' reach above and below the
// still water decides it away from them; within it, the surface as the
// water's mesh draws it (water_fx_wave at the place the waves moved here
// from, three steps back as the CPU's Sea::surface; the mesh itself,
// water_fx_wave_mesh, leaves out the short waves its cells cannot show,
// within the margin here), and a little under it before it is under the
// water, more the farther off: the mesh is straight between its vertices,
// its cells metres across far off.
// (By water_surface_z, damped in the shallows where the mesh is not, one
// step back, or with no margin, a band or a seam of shore between the two
// kept the water's fog and none of the weather's.)
// (`_noinline`: our naga keeps it a call on Metal. Apple's shader compiler
// crashed on some of the scene's fragments with this code in them.)
fn water_fx_under_waves_noinline(world_pos: vec3<f32>) -> bool {
    let still = water_fx_bed(world_pos.xy).y;
    let reach = max(water_fx.sea.wind.w, 0.05);
    if (world_pos.z >= still + reach) { return false; }
    if (world_pos.z < still - reach) { return true; }
    // (the three steps back, then the wave there: one call written once,
    // which is the waves' code once in the compiled shader, not twice)
    var q = world_pos.xy;
    var wave = vec3<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        wave = water_fx_wave(q, still);
        if (i < 3) { q = world_pos.xy - wave.xy; }
    }
    let margin = 0.05 + 0.004 * distance(world_pos, frame.camera_pos.xyz);
    return world_pos.z < still + wave.z - margin;
}
// Enhanced water's surface height at `p` over the region water at `level`
// (as vs_water draws it, every wave: the waves at the place they moved here
// from, one step back by their sway; flat away from the region's water, as
// particle_water_level). For what is cut at the surface itself.
fn water_surface_z(p:vec2<f32>,level:f32)->f32 {
    if(!water_fx_on(1u)){return level;}
    let bed=water_fx_bed(p);
    let region=(1.0-smoothstep(0.25,0.5,abs(level-bed.y)))*smoothstep(0.08,2.4,level-bed.x);
    if(region<=0.0){return level;}
    let at=water_fx_sea_at(p);
    let q=p-water_sea(p,water_fx.clock.x,water_fx.counts.w,water_fx.sea,at,water_fx_ocean(p,0.0,false,at),0.0).offset.xy;
    let at_q=water_fx_sea_at(q);
    return level+water_sea(q,water_fx.clock.x,water_fx.counts.w,water_fx.sea,at_q,water_fx_ocean(q,0.0,false,at_q),0.0).offset.z*region;
}
// The GPU's finer maps of the wind sea at `p` (water_ocean_gpu.rs: the
// short cascade's waves four times finer than the CPU's, and the finest
// ripples, some 4 cm to 0.43 m), filtered over the pixel's footprint
// (`gx`, `gy`: the world position's screen derivatives) through their mips
// and the material sampler (repeating, anisotropic). Each cascade is read
// through its own horizontal displacement (`chop`, as the surface takes
// the maps here), so the ripples' crests pinch sharp and their troughs
// open wide: the jagged facets that break the sun into glints. `slope`
// both cascades' slopes (the short one's replaces the CPU's, read with it
// in water_fx_ocean), `kept` how much of the finest ripples the pixel
// still resolves, `fold` how much
// the short cascade alone pinches the surface together here (1 - its
// displacement's Jacobian, filtered over the pixel: the crests of the small
// wind waves, steep however small they are, where the sea's whole fold
// takes the long swell with it and seldom shows them).
struct WaterFine { slope: vec2<f32>, kept: f32, fold: f32 };
fn water_fine_on() -> bool { return water_fx.fine.x > 0.5; }
// The short cascade's Jacobian on the GPU's finer maps (∂Dx/∂x, ∂Dx/∂y,
// ∂Dy/∂y: layers 1 and 0) at `uv` in tiles, as a Catmull-Rom spline over the
// 4 x 4 texels of mip 0 round it, wrapping.
fn water_fine_fold(uv:vec2<f32>,size:f32)->vec3<f32> {
    let n=i32(size);
    let pos=fract(uv)*size-0.5;
    let base=vec2<i32>(floor(pos));let f=pos-floor(pos);
    let wx=water_catmull_rom(f.x);let wy=water_catmull_rom(f.y);
    var sum=vec3<f32>(0.0);
    for(var y=0;y<4;y++){
        var line=vec3<f32>(0.0);
        for(var x=0;x<4;x++){
            let q=(base+vec2<i32>(x-1,y-1)+vec2<i32>(n))%vec2<i32>(n);
            let s=textureLoad(water_fine,q,1,0).zw;
            let d=textureLoad(water_fine,q,0,0).w;
            line+=vec3<f32>(s.x,d,s.y)*wx[x];
        }
        sum+=line*wy[y];
    }
    return sum;
}
// (`p` where the water lies before the waves move it: water_pixel's
// `flow`. The short cascade is in the surface's shape already, read there
// as it is; the finest, not in it, through its own displacement.)
// (`open`: the open sea's share where the water is read, water_ocean_weights:
// the short cascade is the open sea's, and over a short fetch gives way to
// the lakes' chop, read with the CPU's maps; the finest ripples, the
// wind's, stay on any water)
fn water_fx_fine(p:vec2<f32>,gx:vec2<f32>,gy:vec2<f32>,chop:f32,open:f32)->WaterFine {
    var o=WaterFine(vec2<f32>(0.0),0.0,0.0);
    if(!water_fine_on()){return o;}
    let short=chop*open;
    for(var c=0;c<2;c++){
        let tile=select(water_fx.fine.y,water_fx.fine.z,c==1);
        let uv=(p-water_fx.sea.home.xy)/tile;let du=gx/tile;let dv=gy/tile;
        var at=uv;
        if(c==1){at=uv-textureSampleGrad(water_fine,tex_sampler,uv,2,du,dv).xy*chop/tile;}
        let s=textureSampleGrad(water_fine,tex_sampler,at,2*c+1,du,dv);
        o.slope+=s.xy*select(short,chop,c==1);
        if(c==0){
            // its Jacobian (∂Dx/∂x, ∂Dy/∂y in the slopes' zw, ∂Dx/∂y in the
            // displacement's w), as water_ocean.wgsl's foam takes it; the
            // finest ripples are capillary and do not break white
            let dxy=textureSampleGrad(water_fine,tex_sampler,at,0,du,dv).w*short;
            o.fold=1.0-((1.0+s.z*short)*(1.0+s.w*short)-dxy*dxy);
            // (as a Catmull-Rom spline where a texel spans more than a
            // pixel, as water_fx_ocean's fold: cut finely into the small
            // crests' lips, the bilinear fold's creases drew their ends
            // square)
            let size=f32(textureDimensions(water_fine).x);
            let near=1.0-smoothstep(0.5,1.5,max(length(du),length(dv))*size);
            if(near>0.0){
                let j=water_fine_fold(uv,size)*short;
                o.fold=mix(o.fold,1.0-((1.0+j.x)*(1.0+j.z)-j.y*j.y),near);
            }
        }
    }
    o.kept=1.0-smoothstep(0.02,0.1,max(length(gx),length(gy)));
    return o;
}
// Where the sea is read at `p` (`WaterGround::sea_point`): the wave depth
// and the swell's travel with their gradients two cells either side, the
// shelter, and the main swell's phase, wave vector and shadow there. What
// every sampler of the sea reads.
// The swell's way and how much shorter it is than in open water, from its
// travel's gradient (water_effects.rs `travel_wave`).
fn water_travel_wave(grad: vec2<f32>, d0: vec2<f32>) -> vec2<f32> {
    let len=length(grad);
    return select(d0,grad/max(len,1e-4)*clamp(len,1.0,6.0),len>0.2);
}
// How much of the swash reaches `p` (0..1), by the real ground round the
// camera (water_fx_bed), `wave` the way the waves come in
// (WaterGround::runup):
// - none on a face steeper than about 45° (a wall, a cliff, a rock: the
//   waves crash on it; a swash climbed a sheer wall as a white line, the
//   human, 2026-11-30);
// - none higher than any swash runs (1.6 m), nor behind a ridge that high
//   between `p` and the water;
// - else by its distance to the real water, stepping 2 m at a time toward
//   the waves for 16 m: whole within 8 m, gone at 16 m. (The grid's smoothed
//   slope led some low ground up an island to the sea, and the swash rose
//   there in pools of its own; a cut at 12 m stopped a long beach's swash
//   at a line, and on flat ground the swash ran over all of it, the human,
//   2026-11-30.)
fn water_fx_runup(p: vec2<f32>, wave: vec2<f32>) -> f32 {
    let own=water_fx_bed(p);
    if(own.x-own.y>1.6){return 0.0;}
    let r=1.5;
    let gx=water_fx_bed(p+vec2<f32>(r,0.0)).x-water_fx_bed(p-vec2<f32>(r,0.0)).x;
    let gy=water_fx_bed(p+vec2<f32>(0.0,r)).x-water_fx_bed(p-vec2<f32>(0.0,r)).x;
    let face=1.0-smoothstep(0.8,1.5,length(vec2<f32>(gx,gy))/(2.0*r));
    var last=own.y-own.x;
    if(face<=0.0 || last>0.05){return face;}
    let seaward=-wave/max(length(wave),1e-4);
    for(var i=1;i<=8;i++){
        let g=water_fx_bed(p+seaward*(2.0*f32(i)));
        let depth=g.y-g.x;
        if(depth< -1.6){return 0.0;}
        if(depth>0.05){
            // (where between the last two steps the water begins)
            let t=clamp((0.05-last)/max(depth-last,1e-4),0.0,1.0);
            return face*(1.0-smoothstep(8.0,16.0,2.0*(f32(i)-1.0+t)));
        }
        last=depth;
    }
    return 0.0;
}
// The sea grid's depth and travel differenced two cells either side,
// bilinear at `pos` in cells (water_effects.rs `sea_diffs`, from row 1472):
// the same as differencing four bilinear reads of the grid two cells round
// the point, inside it from 2 to 125 cells (water_fx_sea_at).
fn water_fx_sea_diffs(pos: vec2<f32>) -> vec4<f32> {
    let i=vec2<i32>(floor(pos));let j=i+vec2<i32>(1);let f=pos-floor(pos);
    let row=1472;
    return mix(mix(textureLoad(water_ground,vec2<i32>(i.x,row+i.y),0),textureLoad(water_ground,vec2<i32>(j.x,row+i.y),0),f.x),
        mix(textureLoad(water_ground,vec2<i32>(i.x,row+j.y),0),textureLoad(water_ground,vec2<i32>(j.x,row+j.y),0),f.x),f.y);
}
fn water_fx_sea_at(p: vec2<f32>) -> WaterSeaAt {
    let c=water_fx_sea_cell(p);
    // (two cells either side: a smoother way for the swell)
    let h=max(water_fx.sea_area.z/64.0,0.25);
    let k0=water_fx.sea.trains[0].z;let d0=water_fx.sea.trains[0].xy;
    var at:WaterSeaAt;
    at.depth=c.depth;
    at.shelter=clamp(c.shelter.x,0.0,1.0);
    at.cap=water_sea_cap(water_fx.sea,c.shelter.y);
    // the depth's slope, and the travel's gradient: the way the swell goes,
    // and how much shorter it is than in open water (1 to 6 times), in both
    // grids of a crossfade
    let blend=water_fx.sea.shore.x;
    var next:vec2<f32>;var prev:vec2<f32>;
    // (the grid's differences, read once, where they are the same: 4 reads
    // for the 16 below, the costliest part of the water on low quality)
    let pos=(p-water_fx.sea_area.xy)/max(water_fx.sea_area.z,1.0)*128.0-0.5;
    if(blend>=1.0 && water_fx.sea_area.z>=16.0 && all(pos>=vec2<f32>(2.0)) && all(pos<vec2<f32>(125.0))){
        let g=water_fx_sea_diffs(pos)/(2.0*h);
        at.slope=g.xy;
        // (the plane wave's own gradient is the swell's way, d0)
        next=water_travel_wave(d0+g.zw,d0)*k0;
        prev=next;
    } else {
        let e=water_fx_sea_cell(p+vec2<f32>(h,0.0));let w=water_fx_sea_cell(p-vec2<f32>(h,0.0));
        let n=water_fx_sea_cell(p+vec2<f32>(0.0,h));let s=water_fx_sea_cell(p-vec2<f32>(0.0,h));
        at.slope=vec2<f32>(e.depth-w.depth,n.depth-s.depth)/(2.0*h);
        next=water_travel_wave(vec2<f32>(e.travel-w.travel,n.travel-s.travel)/(2.0*h),d0)*k0;
        prev=water_travel_wave(vec2<f32>(e.travel_prev-w.travel_prev,n.travel_prev-s.travel_prev)/(2.0*h),d0)*k0;
    }
    at.wave=mix(prev,next,blend);
    if(length(at.wave)<0.5*k0){at.wave=select(prev,next,blend>=0.5);}
    at.phase=k0*(mix(c.travel_prev,c.travel,blend)+dot(water_fx.sea_area.xy-water_fx.sea.frame.xy,d0));
    // a new grid's waves fade in over the old one's (WaterGround::sea_point)
    let cross=water_crossfade(k0*(c.travel-c.travel_prev),blend);
    at.turn=cross.x;at.fade=cross.y;
    at.shadow=c.shadow;
    at.chop=c.chop;
    // where the swell does not reach, the wind sea's own wave, running
    // downwind (water_sea_main)
    at.lake=water_lake_share(c.shadow);
    if(at.lake>0.5){
        let lw=water_lake_wave(water_fx.sea);
        at.wave=lw.xy*lw.z;
        at.phase=lw.z*dot(p-water_fx.sea.frame.xy,lw.xy);
        at.turn=0.0;at.fade=1.0;
    } else {
        // the ray label the swell's sets lie along (none on the wind sea's
        // own wave)
        let label=water_fx_sea_label(p);
        at.along=label.x;at.seam=label.y;
    }
    // the real bed under the fine bathymetry round the camera, the sea
    // grid's depth past it (faded over its last 12 %: the swash once
    // switched on and off at a shore as the camera moved)
    let bed=water_fx_bed(p);
    let uv=water_fx_uv(p);
    let inside=smoothstep(0.0,0.12,min(min(uv.x,uv.y),min(1.0-uv.x,1.0-uv.y)));
    at.bed=mix(c.depth,bed.y-bed.x,inside);
    // the swash runs up a slope only from the sea at its foot: on dry
    // ground a metre over the water with no sea downhill (a bowl in an
    // island, its floor above the water) it ran up from nowhere, the sand
    // wet in waves (the human, 2026-11-30). Downhill past the shoreline,
    // the grid must find water; else the slope is taken as flat (no beach,
    // `water_swash_beach`). Same as WaterGround::sea_point.
    let fall=length(at.slope);
    if(at.bed<0.3 && fall>1e-4){
        let to=clamp(-at.bed/max(fall,0.01),0.0,60.0)+8.0;
        if(water_fx_sea_cell(p+at.slope/fall*to).depth<0.02){at.slope=vec2<f32>(0.0);}
    }
    // and how far up the land: by the grid's slope, no further than a
    // swash runs (8 to 16 m); round the camera by the real ground
    // (water_fx_runup)
    at.runup=1.0-smoothstep(8.0,16.0,max(-at.bed,0.0)/max(fall,1e-4));
    if(inside>0.0 && at.bed<0.9){at.runup=mix(at.runup,water_fx_runup(p,at.wave),inside);}
    // (no surf nor swash on the distant shores: on their cells of 16 m the
    // whole of a breaker's front was one flat white sheet)
    let lo=water_fx.sea_area.xy;
    at.far=smoothstep(0.0,32.0,distance(p,clamp(p,lo,lo+vec2<f32>(max(water_fx.sea_area.z,1.0)))));
    // (none without a far sea: the open sea's)
    at.far*=step(1.0,water_fx.far.z);
    at.runup*=1.0-at.far;
    return at;
}
// Coarse height/velocity/foam above, fine slope/height/foam below. The
// atlas keeps the existing scene bindings and sampler count unchanged.
fn water_atlas_uv(uv:vec2<f32>)->vec2<f32> {
    let pixel=0.5/f32(textureDimensions(water_field).x);
    let clamped=clamp(uv,vec2<f32>(pixel),vec2<f32>(1.0-pixel));
    return clamped*vec2<f32>(1.0,0.5);
}
fn water_wake_sample(p:vec2<f32>,level:f32)->vec4<f32> {
    if(!water_fx_on(16u)){return vec4<f32>(0.0);}
    return water_wake_at(p,level,water_fx_bed(p).y);
}
// The same, for a caller that already read the water's own level at `p`
// (water_fx_bed(p).y).
fn water_wake_at(p:vec2<f32>,level:f32,native_level:f32)->vec4<f32> {
    if(!water_fx_on(16u) || abs(level-native_level)>0.2){return vec4<f32>(0.0);}
    let origin=water_fx.clock.zw;
    let uv=(p-origin)/32.0;
    if(any(uv<vec2<f32>(0.0)) || any(uv>vec2<f32>(1.0))){return vec4<f32>(0.0);}
    let border=min(min(uv.x,uv.y),min(1.0-uv.x,1.0-uv.y));
    return textureSampleLevel(water_field,lin_clamp,water_atlas_uv(uv)+vec2<f32>(0.0,0.5),0.0)*smoothstep(0.0,0.08,border);
}
fn water_fx_sample(p: vec2<f32>) -> vec4<f32> {
    let uv = water_fx_uv(p);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return vec4<f32>(0.0); }
    return textureSampleLevel(water_field,lin_clamp,water_atlas_uv(uv),0.0);
}
// Cubic B-spline reconstruction with four bilinear taps. Foam contours must
// remain smooth when the interaction grid is much coarser than a screen pixel.
fn water_fx_foam(p:vec2<f32>)->f32 {
    let uv=water_fx_uv(p);
    if(any(uv<vec2<f32>(0.0)) || any(uv>vec2<f32>(1.0))){return 0.0;}
    let size=f32(textureDimensions(water_field).x);
    let cell=uv*size-0.5;let base=floor(cell);let f=fract(cell);
    let f2=f*f;let f3=f2*f;
    let w0=(1.0-3.0*f+3.0*f2-f3)/6.0;
    let w1=(4.0-6.0*f2+3.0*f3)/6.0;
    let w2=(1.0+3.0*f+3.0*f2-3.0*f3)/6.0;
    let w3=f3/6.0;let g0=w0+w1;let g1=w2+w3;
    let a=(base-0.5+w1/g0)/size;let b=(base+1.5+w3/g1)/size;
    return mix(mix(textureSampleLevel(water_field,lin_clamp,water_atlas_uv(a),0.0).z,
        textureSampleLevel(water_field,lin_clamp,water_atlas_uv(vec2<f32>(b.x,a.y)),0.0).z,g1.x),
        mix(textureSampleLevel(water_field,lin_clamp,water_atlas_uv(vec2<f32>(a.x,b.y)),0.0).z,
        textureSampleLevel(water_field,lin_clamp,water_atlas_uv(b),0.0).z,g1.x),g1.y);
}
// Long wavelengths are resolved by the shared mesh; micro-waves stay in normals.
// (water_fx_wave_mesh is the same for the mesh, its short waves as its cells
// can show them: what changes here changes there.)
fn water_fx_wave(p: vec2<f32>, level: f32) -> vec3<f32> {
    var offset=vec3<f32>(0.0);
    var held=1.0;
    // The swell's geometry flattens 860 m to 1 km out (430 to 500 m at
    // low quality), by the 3D distance: past it a water patch is one
    // quad (scene/water.rs `draws`, `wave_reach`), and a displaced grid
    // meeting it would leave a wall of water along their edge. The far
    // water keeps the swell in its normals. (Flattened from 280 m, the
    // waves' shape ended at a line on a calm sea.) Nothing of the sea is
    // read past it.
    let top=select(1000.0,500.0,water_fx.counts.w==0u);
    let reach=1.0-smoothstep(0.86*top,top,distance(vec3<f32>(p,level),frame.camera_pos.xyz));
    if(water_fx_on(1u) && reach>0.0) {
        let at=water_fx_sea_at(p);
        offset+=water_sea(p,frame.camera_pos.w,water_fx.counts.w,water_fx.sea,at,water_fx_ocean(p,0.0,false,at),0.0).offset*reach;
        held=at.cap;
    }
    // (the wake's ripples stay under a floor at the water too)
    offset.z+=clamp(water_wake_sample(p+offset.xy,level).z,-0.16,0.16)*held;
    return offset;
}
// water_fx_wave for the water's mesh, whose cells are `cell` m where it
// stands (env.wgsl `water_lod_morph`; 0: at full detail): the spectrum's
// displacement as the cells can show it (water_fx_ocean_shape). The mesh
// alone reads it; what is cut at the surface (water_fx_under_waves,
// water_surface_z) and the CPU's samplers keep the full detail, which
// differs from it only by the short waves its cells cannot show, far from
// the camera.
fn water_fx_wave_mesh(p: vec2<f32>, level: f32, cell: f32) -> vec3<f32> {
    var offset=vec3<f32>(0.0);
    var held=1.0;
    // (flattened past the waves' reach, as water_fx_wave)
    let top=select(1000.0,500.0,water_fx.counts.w==0u);
    let reach=1.0-smoothstep(0.86*top,top,distance(vec3<f32>(p,level),frame.camera_pos.xyz));
    if(water_fx_on(1u) && reach>0.0) {
        let at=water_fx_sea_at(p);
        var ocean=water_fx_ocean(p,0.0,false,at);
        if(cell>0.0){
            ocean.offset=water_fx_ocean_shape(p,cell,at);
            // (the sway's limit, against the surface folding over itself
            // (water_chop_sway), goes by the waves the cells keep: by every
            // short wave's fold, it cut the far smooth sway by another
            // factor each frame as they ran, and the far sea jittered
            // sideways. The mesh reads the Jacobian for the sway alone.)
            // (the shorter tile of the short chop and the lakes' chop)
            let tile=select(water_fx.sea.shore.z,min(water_fx.sea.shore.z,water_fx.sea.lake.x),water_fx.sea.lake.x>0.0);
            let short=log2(max(1.5*cell*128.0/max(tile,1.0),1.0));
            ocean.jacobian*=1.0-smoothstep(0.5,1.5,short);
        }
        offset+=water_sea(p,frame.camera_pos.w,water_fx.counts.w,water_fx.sea,at,ocean,0.0).offset*reach;
        held=at.cap;
    }
    // (the wake's ripples stay under a floor at the water too)
    offset.z+=clamp(water_wake_sample(p+offset.xy,level).z,-0.16,0.16)*held;
    return offset;
}
// `swell` is the caller's: the gradient of water_sea at `p` (shore handled),
// which the surface reads once for its normal, its wake and its foam.
// `ground` the bed under it: (the wind's sea meets the shore itself, in
// water_sea: shoaling, breaking, swash; no fade of its slope here)
fn water_fx_normal(p:vec2<f32>,level:f32,wake:vec2<f32>,swell:vec2<f32>,ground:f32)->vec3<f32> {
    var gradient=vec2<f32>(0.0);
    if(water_fx_on(1u)) {
        gradient=swell;
    }
    if(water_fx_on(16u)) {
        let texel=water_fx.area.z/f32(textureDimensions(water_field).x);
        gradient+=vec2<f32>(water_fx_sample(p+vec2<f32>(texel,0.0)).x-water_fx_sample(p-vec2<f32>(texel,0.0)).x,
            water_fx_sample(p+vec2<f32>(0.0,texel)).x-water_fx_sample(p-vec2<f32>(0.0,texel)).x)/max(2.0*texel,0.01);
    }
    return vec3<f32>(-gradient-wake,0.0);
}
fn water_hash_u32(value:u32)->f32 {
    var h=value;
    h=(h^(h>>16u))*0x7feb352du;
    h=(h^(h>>15u))*0x846ca68bu;
    return f32((h^(h>>16u))>>8u)/16777216.0;
}
fn water_fx_hash(p: vec2<f32>) -> vec2<f32> {
    // Sine/multiply hashes lose their fractional precision at world-space
    // foam frequencies and produce visible repeating blocks and dotted rows.
    let bits=bitcast<vec2<u32>>(p);
    return vec2<f32>(water_hash_u32(bits.x^(bits.y*0x9e3779b9u)),
        water_hash_u32(bits.y^(bits.x*0x85ebca6bu)^0x68bc21ebu));
}
// A global constant avoids Naga re-emitting a local splat when specializing
// masked/blended pipelines. The alpha specialization regression covers this.
const WATER_CAUSTIC_FILTER:vec2<f32>=vec2<f32>(0.4/256.0,0.4/256.0);
// The second reading of the caustics map: turned 37 degrees and 1.618 times
// larger (an irrational ratio), so its 16 m tile never lines up with the
// first one's.
const WATER_CAUSTIC_TURN:mat2x2<f32>=mat2x2<f32>(0.7986355,0.6018150,-0.6018150,0.7986355);
const WATER_CAUSTIC_TILE2:f32=16.0*1.618034;
// The map's focus at `uv` (in tiles) for a point `depth` under the water:
// its three layers (0.75, 2.5 and 7 m, water_caustics.wgsl) mixed by depth.
fn water_caustic_tap(uv:vec2<f32>,depth:f32)->f32 {
    let focus=textureSampleLevel(water_light,lin_clamp,fract(uv),0.0).rgb;
    if(depth>2.5){return mix(focus.g,focus.b,smoothstep(2.5,7.0,depth));}
    return mix(focus.r,focus.g,smoothstep(0.75,2.5,depth));
}
// The first reading's focus `a` broken up by the second one's `b`: the
// lines of one stay where the other is bright too, so the network has no
// period, and the gain keeps their brightness over the threshold of
// water_caustic_light about where it was.
fn water_caustic_combine(a:vec3<f32>,b:f32)->vec3<f32> {
    return mix(a,min(a,vec3<f32>(b))*1.5,0.7);
}
// The light the water focuses on a submerged point, before the sun's shadow.
// A surface that already looked its shadow up multiplies by it (the terrain);
// water_caustics looks it up for the others.
// The map is one 16 m tile of a few sine waves (water_micro): stamped as it
// is, its interference reads as a grid. It is read twice, the second time
// turned and larger (WATER_CAUSTIC_TURN), through a slow warp of the
// lookup, and red and blue a little apart along the sun's refracted ray
// (the water's dispersion, more with the depth).
// They follow the sea above (water_sea.rs `caustic_focus`, `caustic_drift`):
// on glassy water, broad soft light wandering slowly, in patches where a
// breath of wind ripples it; under a breeze, the sharp net, drifting
// downwind; in a gale, a quick, torn, dimmer light that the swell sways.
// Behind a reef or in a short fetch, the water is as calm as it is there.
fn water_caustic_light(pos:vec3<f32>,normal:vec3<f32>)->vec3<f32> {
    if(!water_fx_on(32u) || frame_misc().w>0.5){return vec3<f32>(0.0);}
    if(!camera_underwater() && water_excluded(pos)){return vec3<f32>(0.0);}
    let bed=water_fx_bed(pos.xy);let depth=bed.y-pos.z;
    if(depth<0.03 || depth>18.0 || frame.sky_sun.z<0.05 || frame.sun_dir.w<0.01){return vec3<f32>(0.0);}
    let light=normalize(frame.sun_dir.xyz);
    let ray=refract(-light,vec3<f32>(0.0,0.0,1.0),0.7501875);
    var project=pos.xy-ray.xy*depth/max(-ray.z,0.2);
    let sea=water_fx.sea;
    // how rough the water is above: the wind's, as much as the fetch and
    // what shelters it leave
    var rough=0.0;
    if(water_fx.counts.w>0u){
        let at=water_fx_sea_at(project);
        // (the spectrum's chop left out: the micro waves' map draws the short
        // caustics, and its texture reads would cost every lit pixel underwater)
        project-=water_sea(project,frame.camera_pos.w,water_fx.counts.w,sea,at,water_ocean_none(),0.0).gradient*min(depth,7.0)*0.25;
        rough=clamp(sea.frame.w*clamp(at.chop,0.0,1.0)*clamp(at.shelter,0.0,1.0),0.0,1.0);
    } else {
        // (low quality: the light stays where the swell would sway it, and
        // the sea is read in one cell, not the five and the whole sea a
        // pixel under the water took)
        let cell=water_fx_sea_cell(project);
        rough=clamp(sea.frame.w*clamp(cell.chop,0.0,1.0)*clamp(cell.shelter.x,0.0,1.0),0.0,1.0);
    }
    // the ripples' drift downwind (m), and a slow wander of its own
    let time=frame.camera_pos.w;
    let drift=sea.look.zw+vec2<f32>(time*0.011,-time*0.007);
    // about 11 m across, torn further as the sea roughens
    let warp_at=(project-drift)*0.09;
    project+=(vec2<f32>(water_fx_noise(warp_at),water_fx_noise(warp_at+vec2<f32>(4.7,3.1)+vec2<f32>(-drift.y,drift.x)*0.03))-0.5)*(1.8+3.2*rough);
    let uv=project/16.0;
    let second=water_caustic_tap((WATER_CAUSTIC_TURN*(project-drift*0.35))/WATER_CAUSTIC_TILE2,depth);
    var focus:vec3<f32>;
    if(water_fx.counts.w==0u){focus=vec3<f32>(water_caustic_tap(uv,depth));}
    else{
        // about 9 mm per metre of depth between red and blue, along the
        // sun's direction (less under a high sun)
        let spread=ray.xy/max(length(ray.xy),0.35)*(min(depth,7.0)*0.009/16.0);
        focus=vec3<f32>(water_caustic_tap(uv+spread,depth),
            (water_caustic_tap(uv+WATER_CAUSTIC_FILTER,depth)+water_caustic_tap(uv-WATER_CAUSTIC_FILTER,depth))*0.5,
            water_caustic_tap(uv-spread,depth));
    }
    // a rough sea's light is less focused (whitecaps, bubbles, a torn
    // surface): a lower threshold, a lower gain
    let threshold=0.9-0.08*rough;
    var energy=max(water_caustic_combine(focus,second)-vec3<f32>(threshold),vec3<f32>(0.0))*(0.42*(1.0-0.2*rough));
    // patches some 30 m across drifting downwind, where gusts ripple the
    // water more than beside them: plain on calm water, less in a gale
    let gusty=smoothstep(0.15,0.85,water_fx_noise((project-drift*1.6)*0.034+vec2<f32>(9.2,1.7)));
    energy*=mix(1.0,0.3+1.4*gusty,0.65-0.35*rough);
    let extinction=exp(-depth*(0.13+frame.water_fog.w*0.025));
    return frame.sun_color.rgb*energy*extinction*max(dot(normal,light),0.0)*frame.sun_dir.w*smoothstep(0.03,0.3,depth);
}
fn water_caustics(pos:vec3<f32>,normal:vec3<f32>)->vec3<f32> {
    if (!WATER_FX_PATH) { return vec3<f32>(0.0); }
    let focused=water_caustic_light(pos,normal);
    // no focused light here, or a face turned away from the sun: nothing for
    // the shadow to dim, it is not looked up
    if(max(focused.r,max(focused.g,focused.b))<=0.0){return vec3<f32>(0.0);}
    return focused*shadow_lift(shadow_factor(pos,normal,distance(pos,frame.camera_pos.xyz)));
}

fn water_fx_noise(p: vec2<f32>) -> f32 {
    let i=floor(p);let f=fract(p);let w=f*f*(3.0-2.0*f);
    return mix(mix(water_fx_hash(i).x,water_fx_hash(i+vec2<f32>(1.0,0.0)).x,w.x),
        mix(water_fx_hash(i+vec2<f32>(0.0,1.0)).x,water_fx_hash(i+vec2<f32>(1.0,1.0)).x,w.x),w.y);
}

// The swash's foam (0..1): a flat, marbled lace over the whole swash, as
// a breaking wave leaves it. Dense as the swash rushes up the beach, it
// thins into a net of lines as it drains back, and it rides with the
// water: up the beach with the front, dragged back seaward with it. The
// water's surface and the backwash's sheet on the sand draw the same lace
// at the same place, so as the water sinks under the sand its foam goes on
// pulling back and fades there. `at` the sea read here, `theta` the swash's
// phase (water_swash_shift added), `reach` how high it runs.
// How high up the sand the swash's front stands now at `p` (m over the
// still water), for its foam and its lip: in lobes along the shore, some
// a third further or shorter, slowly changing, as a real swash's edge runs
// (a front the same all along the beach drew a ruled line).
fn water_swash_run(p: vec2<f32>, theta: f32, reach: f32) -> f32 {
    let lobes=water_fx_noise(p*0.09+vec2<f32>(frame.camera_pos.w*0.015,1.7))*0.65
        +water_fx_noise(p*0.23+vec2<f32>(4.1,frame.camera_pos.w*0.03))*0.35;
    return water_swash_rise(theta).x*reach*(0.65+0.7*lobes);
}
fn water_swash_foam(p: vec2<f32>, at: WaterSeaAt, theta: f32, reach: f32) -> f32 {
    let fall=length(at.slope);
    let beach=water_swash_beach(at);
    if(beach<0.01 || reach<0.02){return 0.0;}
    let rise=water_swash_rise(theta).x;
    let s=fract(-theta/6.2831853);
    // how much: the broken wave's own white as it runs up (it carries the
    // foam that came in on the crest: building from nothing, that foam
    // sank at the shoreline, the human, 2026-11-30), thinning to a lace as
    // it drains back out
    let u=clamp((s-0.35)/0.65,0.0,1.0);
    // and where: densest at the front, a messy lace behind it, as a real
    // swash (its white the same over the whole sheet read as a pattern
    // sliding, the human's reference photos, 2026-11-30); the front where
    // the sand stands as high as the water has run (the sand's height
    // here: the real bed's, -bed), past it dry sand
    let below=water_swash_run(p,theta,reach)+at.bed;
    if(below< -0.005){return 0.0;}
    let at_front=exp(-max(below,0.0)/(0.06+0.12*reach));
    // (kept as the water drains, only where it still is, under the falling
    // front: drawn back down the sand with it; fading where it lay, it
    // bubbled away up the beach, the human, 2026-11-30)
    let phase=select(1.0,1.0-0.3*u*u,s>0.35);
    let amount=phase*(0.55+0.45*at_front)*smoothstep(0.03,0.2,reach)*(1.0-smoothstep(-0.005,0.0,-below));
    // where the water carried it: the lace slides seaward as the front
    // falls back, landward as it runs up
    // (along the way the waves come in, the same over a whole beach, at most
    // 6 m: each point slid its own way downhill by its own slope, and on
    // flat or uneven ground the lace tore and warped as it went, the human,
    // 2026-11-30)
    let toward=at.wave/max(length(at.wave),1e-4);
    let slid=min(reach*(1.0-rise)/max(fall,0.08),6.0);
    let q=p+toward*slid;
    // the foam texture's lace, when there is one (water_foam_lace; the
    // footprint from the distance, at about a 1080p view's)
    if(water_foam_textured()){
        let lace=water_foam_lace(q,distance(p,frame.camera_pos.xy)*0.0012+0.002);
        return water_foam_lace_cover(amount,lace)*clamp(amount*1.3,0.0,1.0)*beach;
    }
    // a marbled network: warped noise folded into ridges
    let warp=vec2<f32>(water_fx_noise(q*0.35),water_fx_noise(q*0.35+vec2<f32>(5.2,1.3)))-0.5;
    let r=q+warp*3.0;
    let n=water_fx_noise(r*0.9)*0.65+water_fx_noise(r*2.3+vec2<f32>(3.7,8.1))*0.35;
    let ridge=1.0-abs(n-0.5)*2.0;
    // much foam fills the cells (a sheet with holes), little leaves lines
    let edge=1.0-amount*0.85;
    return smoothstep(edge,edge+0.15,ridge)*clamp(amount*1.3,0.0,1.0)*beach;
}
// The swash's front on the sand (the terrain's): a rim of froth a few
// centimetres high just under where the water's edge meets the sand, `e`
// the sand's height over the still water (m), as the broken wave's own
// white at its leading edge: bright as it runs up, a faint thin line of
// bubbles as it drains back out. Placed by the sand's own height, not the
// sea grid's (on the grid's coarse depth an edge line drew a band along
// every beach, and was left out of the water's foam); torn by the lace.
fn water_swash_rim(p: vec2<f32>, at: WaterSeaAt, theta: f32, reach: f32, e: f32) -> f32 {
    let beach=water_swash_beach(at);
    if(beach<0.01 || reach<0.05){return 0.0;}
    let s=fract(-theta/6.2831853);
    // (the front in its lobes, as the foam's: water_swash_run)
    let run=water_swash_run(p,theta,reach);
    let u=clamp((s-0.35)/0.65,0.0,1.0);
    // (dimming over the top of the uprush, then fading as it drains)
    let turn=smoothstep(0.3,0.4,s);
    // (only once the front is well up the sand: near the still water's
    // line, as each run began and ended, it ruled a line along the beach)
    let strength=(1.0-0.4*turn)*(1.0-0.5*u)*smoothstep(0.15,0.45,run/max(reach,1e-3));
    // (a solid white lip under the front, wider for a bigger swash, thinner
    // draining, its inner side frayed a little: the swash's own foam goes
    // on behind it as a lace, water_swash_foam)
    // (its width across the sand, some 1 to 2 m, thinner draining: by its
    // height alone it was a pixel or two across from a little way off)
    let width=length(at.slope)*(0.8+1.0*reach)*mix(1.0,0.5,turn);
    let fray=water_fx_noise(p*0.9+vec2<f32>(frame.camera_pos.w*0.08,3.1))*0.6+water_fx_noise(p*2.7+vec2<f32>(1.9,frame.camera_pos.w*0.13))*0.4;
    let band=smoothstep(run-width*(0.3+1.4*fray),run-0.15*width,e)*(1.0-smoothstep(run-0.004,run+0.012,e));
    let amount=band*strength*beach;
    if(amount<0.02){return 0.0;}
    return clamp(amount*1.2,0.0,1.0);
}
// Continuous torn coverage and filtered fine grain, without a lattice of holes.
// The pattern at a point (x the torn structure, y the grain) does not depend
// on how much foam there is: the surface works it out once for the foam of
// its field and the foam of its wakes, and only where one of them shows.
fn water_foam_pattern(p:vec2<f32>,footprint:f32)->vec2<f32> {
    let drift=p-vec2<f32>(frame.camera_pos.w*0.09,frame.camera_pos.w*0.035);
    let warp=vec2<f32>(water_fx_noise(drift*1.3),water_fx_noise(drift*1.3+7.4));
    let q=drift+(warp-0.5)*0.7;
    let rotated=vec2<f32>(q.x*0.8-q.y*0.6,q.x*0.6+q.y*0.8);
    let medium=mix(water_fx_noise(rotated*3.7),0.5,smoothstep(0.04,0.18,footprint));
    let fine=mix(water_fx_noise(q*11.3),0.5,smoothstep(0.012,0.07,footprint));
    let structure=water_fx_noise(q*0.9)*0.55+medium*0.3+fine*0.15;
    let grain=mix(0.84,0.5+0.5*water_fx_noise(rotated*38.0),1.0-smoothstep(0.004,0.025,footprint));
    return vec2<f32>(smoothstep(0.28,0.72,structure),grain);
}
fn water_foam_coverage(amount:f32,pattern:vec2<f32>)->f32 {
    if(amount<0.08){return 0.0;}
    return smoothstep(0.08,0.75,amount)*pattern.x*pattern.y;
}
// The foam texture (scene/water_foam.rs: "Foam 003", a lace of sea foam
// and its thickness), when the viewer has it: its bindless slot rides in
// `water_fx.fine.w`.
fn water_foam_textured() -> bool { return water_fx.fine.w > 0.5; }
const WATER_FOAM_TURN:mat2x2<f32>=mat2x2<f32>(0.7986355,0.6018150,-0.6018150,0.7986355);
// The lace at `p` for a pixel spanning `footprint` m: read twice, on tiles
// of 3.1 m and 5.3 m turned 37° against each other (so neither repeats
// where it shows) through a slow warp, drifting with the wind; mipmapped
// by the footprint. x the lace, y its thickness, z how much of it the
// pixel still resolves (past some 20 cm a pixel holds whole cells, and the
// mips' averages are not a lace to cut).
fn water_foam_lace(p:vec2<f32>,footprint:f32)->vec3<f32> {
    let slot=u32(water_fx.fine.w);
    // (`p` where the water lies before the waves move it: the lace rides
    // with it; drifting only slowly downwind, as the surface's water does)
    let drift=p-water_wind_drift(water_fx.sea,0.02,0.004);
    let warp=vec2<f32>(water_fx_noise(drift*0.21),water_fx_noise(drift*0.21+vec2<f32>(5.2,1.3)))-0.5;
    let q=drift+warp*1.4;
    let a=sample_tex_level(slot,q/3.1,log2(max(footprint*1024.0/3.1,1.0)));
    let b=sample_tex_level(slot,(WATER_FOAM_TURN*q)/5.3,log2(max(footprint*1024.0/5.3,1.0)));
    return vec3<f32>(max(a.r,b.r*0.85),max(a.a,b.a*0.85),1.0-smoothstep(0.04,0.25,footprint));
}
// The same on the water's surface, where the pixel's derivatives of `p`
// are known (`gx`, `gy`, m per pixel across and down the screen): each
// tile read through the anisotropic sampler along them. One mip for a
// pixel's mean size kept the lace sharp along the view across a sloping
// sea, where a pixel spans many of its cells: its holes and edges then
// stepped from pixel to pixel, and crawled as the waves moved.
fn water_foam_lace_grad(p:vec2<f32>,gx:vec2<f32>,gy:vec2<f32>)->vec3<f32> {
    let slot=u32(water_fx.fine.w);
    let drift=p-water_wind_drift(water_fx.sea,0.02,0.004);
    let warp=vec2<f32>(water_fx_noise(drift*0.21),water_fx_noise(drift*0.21+vec2<f32>(5.2,1.3)))-0.5;
    let q=drift+warp*1.4;
    let a=sample_tex_grad(slot,q/3.1,gx/3.1,gy/3.1);
    let b=sample_tex_grad(slot,(WATER_FOAM_TURN*q)/5.3,(WATER_FOAM_TURN*gx)/5.3,(WATER_FOAM_TURN*gy)/5.3);
    // (the lace gives way to its average by the pixel's size between its
    // mean and its longest side, as water_foam_lace's caller had it, and
    // once its holes, some 9 to 24 cm across, come down to a few pixels:
    // from 2 cm a pixel, all of it by 7 cm. Cut into holes a pixel or two
    // across, from 4 cm to 25 cm a pixel, it sparkled as a fine speckle
    // that crawled with the waves over every patch of foam a little way off)
    let mean=sqrt(max(length(gx)*length(gy),1e-10));
    let footprint=sqrt(mean*max(length(gx),length(gy)));
    return vec3<f32>(max(a.r,b.r*0.85),max(a.a,b.a*0.85),1.0-smoothstep(0.02,0.07,footprint));
}
// The lace as old foam has it (water_foam_lace_grad's x, y, z), stretched
// three times along the wind on a 2.2 m tile: as foam left behind a crest
// thins it is drawn out downwind into streaks and lines, where fresh foam
// is a round-celled lace. One read, through the anisotropic sampler along
// the pixel's span turned the same way.
fn water_foam_streak_grad(p:vec2<f32>,gx:vec2<f32>,gy:vec2<f32>)->vec3<f32> {
    let slot=u32(water_fx.fine.w);
    let w=water_fx.sea.wind.xy;
    let drift=p-water_wind_drift(water_fx.sea,0.02,0.004);
    let warp=vec2<f32>(water_fx_noise(drift*0.21),water_fx_noise(drift*0.21+vec2<f32>(5.2,1.3)))-0.5;
    // (into the wind's frame: along it a third as fast, so three times as
    // long; the drift taken along it there, water_wind_run, so that a turn
    // of the wind turns them about the origin as before, not about a run
    // of kilometres)
    let a=vec2<f32>(w.x/3.0,-w.y);let b=vec2<f32>(w.y/3.0,w.x);
    let turn=mat2x2<f32>(a,b)*(1.0/2.2);
    // (the place in the wind's frame, turned about the camera: water_wind_frame)
    let f=water_wind_frame(water_fx.sea,p);
    let uv=vec2<f32>(f.x/3.0,f.y)/2.2+turn*(warp*1.4)-vec2<f32>(water_wind_run(water_fx.sea,0.02,0.004)/(3.0*2.2),0.0);
    let s=sample_tex_grad(slot,uv,turn*gx,turn*gy);
    let mean=sqrt(max(length(gx)*length(gy),1e-10));
    let footprint=sqrt(mean*max(length(gx),length(gy)));
    return vec3<f32>(s.r,s.a,1.0-smoothstep(0.02,0.07,footprint));
}
// How much of the lace `amount` of foam shows (0..1): thick foam fills its
// cells, thin foam leaves only its strands, and fades as it thins (foam
// left behind by a crest dissolves as it lingers, water_fft.rs `linger`,
// instead of holding its strands and then vanishing); far off, its
// average. Under it a soft white veil in the foam's own shape, from which
// the lace stands out where the foam is dense (Sea of Thieves blurs its
// foam mask for it: Ang et al., SIGGRAPH 2018); our amount is already a
// smooth field, read here as it is.
fn water_foam_lace_cover(amount:f32,lace:vec3<f32>)->f32 {
    if(amount<0.04){return 0.0;}
    let veil=smoothstep(0.04,0.7,amount)*0.24;
    // (soft edges, and the far average about the near lace's: a harder cut
    // drew paper cut-outs, a fuller average greyed a gale's whole sea)
    let edge=1.0-clamp(amount,0.0,1.0)*0.85;
    let body=smoothstep(edge-0.1,edge+0.24,lace.y*0.7+lace.x*0.4);
    // (faint foam shows as fewer strands, not a fainter sheet: drawn half
    // see-through, the thin foam a turned-up Foam slider brings out behind
    // the crests read as a grey fog)
    let near=body*mix(0.55,1.0,lace.x)*smoothstep(0.04,0.15,amount);
    return max(mix(clamp(amount,0.0,1.0)*0.45,near,lace.z),veil);
}

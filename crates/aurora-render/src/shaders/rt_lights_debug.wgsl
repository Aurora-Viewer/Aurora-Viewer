// `AURORA_RT_LIGHTS_DIAG` (rt_lights_debug.rs): what the traced shadows'
// history did with each pixel this frame, in colours over the image. The
// notes are rt_lights.wgsl `diag_note`'s: x the sun's frames, y its bits
// (`NOTE_*`), z the sun's rays of this frame, w the share's frames.

struct Params {
    // x: the view (`SUN`, `LAMPS`)
    view: vec4<f32>,
};

@group(0) @binding(0) var note_tex: texture_2d<u32>;
@group(0) @binding(1) var<uniform> params: Params;

const SUN: f32 = 1.0;

const NOTE_NEW: u32 = 1u;
const NOTE_SURFACE: u32 = 2u;
const NOTE_SHADOW: u32 = 4u;
const NOTE_BROUGHT: u32 = 32u;

// How much of the image the colours cover.
const COVER: f32 = 0.7;

struct Corner {
    @builtin(position) pos: vec4<f32>,
    // across the output, whatever its size: the notes are of the traced
    // size, the output of the upscaled one
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> Corner {
    let at = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(at.x, 1.0 - at.y));
}

// Yellow for a history of two frames, through to green from `settled` on.
fn age(frames: f32, settled: f32) -> vec3<f32> {
    let t = clamp(log2(max(frames, 1.0)) / log2(settled), 0.0, 1.0);
    return mix(vec3<f32>(1.0, 0.85, 0.0), vec3<f32>(0.0, 0.7, 0.1), t);
}

const RAYS: f32 = 3.0;

// The sun's first ray of the pixel (rt_shadows.rs `RAYS_NOTED`). `part` 0,
// what stopped it: blue an opaque face the traversal took, cyan a masked
// face met from its back, and on a pixel turned from the sun yellow a face
// met from its back, orange one met from its front, magenta a way out
// behind a way in; green a strand. Pale blue where glass dims a ray
// nothing stopped, faint white a tile that counts its glass (solid colours
// there). 1, how far: red within 4 lifts of the pixel, yellow 16 m, green
// 128 m, blue beyond. 2, a colour an object.
fn rays(ray: u32, part: f32) -> vec4<f32> {
    let stop = ray & 7u;
    let turned = (ray & 8u) != 0u;
    let counted = (ray & 512u) != 0u;
    if (stop == 0u) {
        if (part != 0.0) {
            return vec4<f32>(0.0);
        }
        if ((ray & 1024u) != 0u) {
            return vec4<f32>(0.5, 0.7, 1.0, select(COVER, 1.0, counted));
        }
        return vec4<f32>(1.0, 1.0, 1.0, select(0.0, 0.3, counted));
    }
    var colour = vec3<f32>(0.1, 0.3, 1.0);
    // glass that dims: pale blue a pane clear of the surface, pale green one
    // that casts a share by its distance, pink one near but turned from it,
    // purple on a surface the ray goes into; brown a contact shadow alone.
    // (1 and 2 then say how far along the ray the pane is, from 1 m, and
    // whose it is.)
    let glass = (ray & 1024u) != 0u;
    if (part == 1.0) {
        let reach = (ray >> 4u) & 3u;
        colour = vec3<f32>(1.0, 0.0, 0.0);
        if (reach == 1u) { colour = vec3<f32>(1.0, 0.85, 0.0); }
        if (reach == 2u) { colour = vec3<f32>(0.0, 0.7, 0.1); }
        if (reach == 3u) { colour = vec3<f32>(0.1, 0.3, 1.0); }
    } else if (part == 2.0) {
        let object = (ray >> 6u) & 7u;
        colour = vec3<f32>(f32(object & 1u), f32((object >> 1u) & 1u), f32((object >> 2u) & 1u));
        if (object == 0u) { colour = vec3<f32>(1.0, 0.5, 0.0); }
        if (object == 7u) { colour = vec3<f32>(0.5, 0.0, 1.0); }
    } else if (glass) {
        colour = vec3<f32>(0.5, 0.7, 1.0);
        if (stop == 2u) { colour = vec3<f32>(0.6, 1.0, 0.6); }
        if (stop == 3u) { colour = vec3<f32>(1.0, 0.4, 0.7); }
        if (stop == 4u) { colour = vec3<f32>(0.6, 0.2, 1.0); }
    } else if (stop == 7u) {
        colour = vec3<f32>(0.6, 0.35, 0.1);
    } else {
        if (stop == 1u) { colour = select(vec3<f32>(0.0, 0.9, 0.9), vec3<f32>(1.0, 0.85, 0.0), turned); }
        if (stop == 2u) { colour = select(vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(1.0, 0.45, 0.0), turned); }
        if (stop == 4u) { colour = vec3<f32>(1.0, 0.0, 1.0); }
        if (stop == 5u) { colour = vec3<f32>(0.0, 0.7, 0.1); }
    }
    return vec4<f32>(colour, select(COVER, 1.0, counted && part == 0.0));
}

@fragment
fn fs_main(corner: Corner) -> @location(0) vec4<f32> {
    // `AURORA_RT_AB`'s marker (rt_shadows.rs `ab_marker`): a bar at the right
    // edge, green in the alternation's first half, red in its second
    if (params.view.y > 0.0 && corner.uv.x > 0.985 && abs(corner.uv.y - 0.5) < 0.06) {
        return vec4<f32>(select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), params.view.y < 1.5), 1.0);
    }
    if (params.view.x == 0.0) {
        return vec4<f32>(0.0);
    }
    let dims = textureDimensions(note_tex);
    let note = textureLoad(note_tex, vec2<i32>(min(vec2<u32>(corner.uv * vec2<f32>(dims)), dims - 1u)), 0);
    // (the sky: no note)
    if (note.x == 0u) {
        return vec4<f32>(0.0);
    }
    if (params.view.x == RAYS) {
        return rays(note.z | (note.w << 8u), params.view.z);
    }
    var colour: vec3<f32>;
    if (params.view.x != SUN) {
        // the lamps' share: red while it has one frame
        colour = select(age(f32(note.w), 12.0), vec3<f32>(1.0, 0.0, 0.0), note.w <= 1u);
        return vec4<f32>(colour, COVER);
    }
    if ((note.y & NOTE_NEW) != 0u) {
        // no history: one ray
        colour = vec3<f32>(1.0, 0.0, 0.0);
    } else if ((note.y & NOTE_BROUGHT) != 0u) {
        // the history let go for this frame's rays
        colour = vec3<f32>(0.0, 0.9, 1.0);
    } else if ((note.y & NOTE_SHADOW) != 0u) {
        // the shadow of something that moves
        colour = vec3<f32>(1.0, 0.0, 1.0);
    } else if ((note.y & NOTE_SURFACE) != 0u) {
        // a surface that moved on its own: a short history
        colour = vec3<f32>(0.1, 0.25, 1.0);
    } else {
        colour = age(f32(note.x), 32.0);
    }
    // further rays this frame: towards white
    if (note.z > 1u) {
        colour = mix(colour, vec3<f32>(1.0), 0.6);
    }
    return vec4<f32>(colour, COVER);
}

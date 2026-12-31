//! What a crash report says the viewer was doing (crash/watchdog.rs): every
//! two seconds a few numbers already measured for the status bar and the
//! texture budget, and fixed names. A few atomics and one video memory
//! query, nothing measured for it alone. Once the GPU is lost the state
//! stops there ([`KeptState`]). The report also says which GPU effects were
//! on, how long the GPU frames took (the latest, the longest of 10 s and
//! their heaviest pass), the texture uploads, the time since the login and
//! the last region change, what was still loading and the window's state
//! ([`Recent`], [`Timeline`], [`effects`]): what tells a driver reset in a
//! heavy frame, one right after the login and one caused by an effect apart.

use std::collections::VecDeque;

use super::*;

const EVERY: Duration = Duration::from_secs(2);

/// The span the swapchain recreations are counted over.
const SWAPCHAIN_SPAN: Duration = Duration::from_secs(10);

/// Swapchain recreations in the last [`SWAPCHAIN_SPAN`], from the running
/// total read at each note. Frozen at the first note after the GPU was
/// lost: a report then tells whether the window was being resized just
/// before the loss (#1701), not in the seconds the viewer took to close.
#[derive(Debug, Default)]
pub(super) struct SwapchainRecent {
    /// (when, running total), oldest first, over the span.
    samples: VecDeque<(Instant, u64)>,
    frozen: Option<u64>,
}

impl SwapchainRecent {
    fn note(&mut self, now: Instant, total: u64, device_lost: bool) -> u64 {
        if let Some(count) = self.frozen {
            return count;
        }
        while self.samples.len() > 1 && self.samples.get(1).is_some_and(|(at, _)| now.duration_since(*at) >= SWAPCHAIN_SPAN) {
            self.samples.pop_front();
        }
        let count = self.samples.front().map_or(0, |(_, oldest)| total.saturating_sub(*oldest));
        self.samples.push_back((now, total));
        if device_lost {
            self.frozen = Some(count);
        }
        count
    }
}

/// What the frames since the previous note measured, for the report: a
/// compare and a few additions a frame, nothing allocated. The longest GPU
/// frame is kept for [`PEAK_SPAN`] before the loss.
#[derive(Debug, Default)]
pub(super) struct Recent {
    /// The GPU frames that may yet be the longest of the last [`PEAK_SPAN`],
    /// oldest first and strictly
    /// decreasing in time, so the front is the window's peak. A frame drops
    /// every older frame no longer than itself (those could never be the
    /// peak again) and the front leaves once older than the span: amortised
    /// one push and one pop a frame, nothing scanned, at most [`PEAK_CAP`]
    /// kept.
    peaks: VecDeque<Peak>,
    last_ms: Option<f32>,
    last_pass: Option<&'static str>,
    uploads: u32,
    upload_bytes: u64,
    upload_peak_bytes: u64,
    /// The longest the GPU kept the render thread (`stalled_for`).
    stall_ms: u64,
    /// The last frame a photo was being drawn.
    photo_at: Option<Instant>,
    frozen: bool,
    /// What the note at the loss gave, which stays.
    at_loss: Option<Sample>,
}

/// A GPU frame that may yet be the longest of the span.
#[derive(Debug, Clone, Copy)]
struct Peak {
    at: Instant,
    ms: f32,
    pass: Option<&'static str>,
    /// Its ambient occlusion and contact shadows (ms), both inside the
    /// `effects` pass: what the pass's name alone cannot tell apart (#2238).
    ao_contact: Option<(f32, f32)>,
    /// Its ray-traced passes (ms), inside the `effects` pass too; None
    /// while nothing is traced.
    traced: Option<f32>,
}

/// What [`Recent`] gives a note.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Sample {
    gpu_ms: Option<f32>,
    peak: Option<(f32, Option<&'static str>)>,
    peak_ao_contact: Option<(f32, f32)>,
    peak_traced: Option<f32>,
    /// A photo was being drawn in the last [`PEAK_SPAN`].
    photo: bool,
    last_pass: Option<&'static str>,
    uploads: (u32, f32),
    upload_peak_mb: f32,
    stall_ms: u64,
}

/// The pass that took most of a frame's GPU time (`GpuElement::key`).
fn heaviest_pass(elements: &[f32; aurora_render::GpuElement::ALL.len()]) -> Option<&'static str> {
    let (index, ms) = elements.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    (ms > 0.0).then(|| aurora_render::GpuElement::ALL[index].key())
}

const MB: f32 = (1 << 20) as f32;

/// How far back the longest GPU frame looks.
const PEAK_SPAN: Duration = Duration::from_secs(10);

/// The most candidate peaks kept. The queue grows by one only on a frame
/// shorter than the one before, so reaching it takes that many ever
/// shorter frames within the span (1,024 distinct, falling GPU times in
/// 10 s): the noise of real frame times breaks such a run long before. Past
/// it, the newest candidate (the shortest, the one that would be the peak
/// last) gives way to the new frame: the report may then name a frame a
/// little shorter once everything older has expired, never a wrong one.
const PEAK_CAP: usize = 1024;

impl Recent {
    /// One frame: the GPU time the renderer measured last (it arrives a
    /// frame or two late, without waiting on the GPU) and the uploads.
    pub(super) fn frame(&mut self, now: Instant, stats: &aurora_render::RenderStats, uploads: usize, upload_bytes: u64) {
        if self.frozen {
            return;
        }
        if let Some(ms) = stats.gpu_ms {
            let pass = stats.gpu_elements.as_ref().and_then(heaviest_pass);
            self.last_ms = Some(ms);
            self.last_pass = pass;
            // an older frame no longer than this one is never the peak again:
            // of two equal ones the later stays, it outlives the other
            while self.peaks.back().is_some_and(|p| p.ms <= ms) {
                self.peaks.pop_back();
            }
            if self.peaks.len() >= PEAK_CAP {
                self.peaks.pop_back();
            }
            self.peaks.push_back(Peak {
                at: now,
                ms,
                pass,
                ao_contact: stats.gpu_ssao.zip(stats.gpu_contact),
                traced: stats.gpu_traced,
            });
            self.expire(now);
        }
        self.uploads = self.uploads.saturating_add(uploads.min(u32::MAX as usize) as u32);
        self.upload_bytes += upload_bytes;
        self.upload_peak_bytes = self.upload_peak_bytes.max(upload_bytes);
    }

    /// Every frame: whether a photo is being drawn. The main thread waits for
    /// the render thread through a hang, so no note comes between the frame
    /// that hung and the loss: only this tells that a photo was under way.
    pub(super) fn photo(&mut self, now: Instant, drawing: bool) {
        if drawing && !self.frozen {
            self.photo_at = Some(now);
        }
    }

    /// The render thread's stall, asked every frame: past
    /// `aurora_render::STALL_AFTER` only, so a reset that comes sooner (about
    /// 1.1 s on NVIDIA, `HANG_AFTER` in aurora-render) leaves none: the
    /// report's `GPU work at the loss` tells that hang.
    pub(super) fn stall(&mut self, held: Option<Duration>) {
        if !self.frozen
            && let Some(held) = held
        {
            self.stall_ms = self.stall_ms.max(held.as_millis().min(u128::from(u64::MAX)) as u64);
        }
    }

    /// The numbers for a note. A new interval begins after it, except at the
    /// loss: then nothing changes any more, like the swapchain count.
    pub(super) fn note(&mut self, now: Instant, device_lost: bool) -> Sample {
        if let Some(kept) = self.at_loss {
            return kept;
        }
        self.expire(now);
        let peak = self.peaks.front();
        let sample = Sample {
            gpu_ms: self.last_ms,
            peak: peak.map(|p| (p.ms, p.pass)),
            peak_ao_contact: peak.and_then(|p| p.ao_contact),
            peak_traced: peak.and_then(|p| p.traced),
            photo: self.photo_at.is_some_and(|at| now.saturating_duration_since(at) <= PEAK_SPAN),
            last_pass: self.last_pass,
            uploads: (self.uploads, self.upload_bytes as f32 / MB),
            upload_peak_mb: self.upload_peak_bytes as f32 / MB,
            stall_ms: self.stall_ms,
        };
        if device_lost {
            self.frozen = true;
            self.at_loss = Some(sample);
        } else {
            self.uploads = 0;
            self.upload_bytes = 0;
            self.upload_peak_bytes = 0;
        }
        sample
    }

    /// Drops the peaks older than the span; a frame exactly as old still
    /// counts.
    fn expire(&mut self, now: Instant) {
        while self.peaks.front().is_some_and(|p| now.saturating_duration_since(p.at) > PEAK_SPAN) {
            self.peaks.pop_front();
        }
    }
}

/// Where the session stands in time: since the login began, since the world
/// showed and since the agent's region last changed, for a loss soon after
/// the login or a teleport.
#[derive(Debug, Default)]
pub(super) struct Timeline {
    session: Option<Instant>,
    world: Option<Instant>,
    region: Option<Instant>,
    handle: Option<u64>,
}

impl Timeline {
    /// Every frame, a few comparisons.
    /// `login_busy`: the login request is under way on the login screen. The
    /// clock starts with the request and stops only when the screen is idle
    /// again (a failed login), not while the login screen waits for it.
    pub(super) fn frame(&mut self, now: Instant, screen: &Screen, login_busy: bool, region: Option<u64>) {
        match screen {
            Screen::Login if login_busy => {
                self.session.get_or_insert(now);
            }
            Screen::Login => *self = Self::default(),
            Screen::Loading { .. } => {
                self.session.get_or_insert(now);
                self.world = None;
            }
            Screen::World => {
                self.session.get_or_insert(now);
                self.world.get_or_insert(now);
            }
        }
        if region != self.handle {
            self.handle = region;
            self.region = region.map(|_| now);
        }
    }

    fn seconds(since: Option<Instant>, now: Instant) -> Option<u64> {
        since.map(|at| now.saturating_duration_since(at).as_secs())
    }
}

/// The GPU effects and quality switches on, as the report's fixed words
/// (`EFFECT_WORDS` in crash/watchdog.rs): what tells a hang caused by an effect
/// from one that is not. Conditions follow the renderer: the contact and the
/// soft shadows need the shadows, the indirect light needs the GTAO, ray
/// tracing needs the shadows and its reflections SSR (what the settings ask:
/// the graphics card may trace none). `levels` is the shadow quality and the
/// ambient occlusion the world is drawn with ([`Drawn`]).
#[cfg(test)]
pub(super) fn effects(settings: &crate::settings::Settings, levels: (u8, u8), vr: bool) -> String {
    let order = (settings.blend_order, settings.antialiasing);
    effects_drawn(settings, Drawn { levels, order }, vr, None)
}

/// What the world is drawn with where the photo window has choices of its
/// own over Preferences' (`App::photo_choices_drawn`).
#[derive(Clone, Copy)]
pub(super) struct Drawn {
    /// The shadow quality and the ambient occlusion.
    pub(super) levels: (u8, u8),
    /// The order of the transparent surfaces and the anti-aliasing.
    pub(super) order: (u8, u8),
}

/// [`effects`], with what drew in FSR 3.1's place: `aa-dlss` (with FSR's
/// quality, which sets DLSS's render size) or `aa-dlaa` when DLSS drew the
/// last frame, `aa-metalfx` when Apple MetalFX did on a Mac (with FSR's
/// quality too), `aa-fsr` when FSR did (the setting is the same for all,
/// and FSR stands in for a DLSS that failed or is still being made).
pub(super) fn effects_drawn(
    settings: &crate::settings::Settings,
    drawn: Drawn,
    vr: bool,
    dlss: Option<aurora_render::DlssDrawing>,
) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let mut word = |on: bool, text: std::fmt::Arguments| {
        if on {
            if !out.is_empty() {
                out.push(',');
            }
            let _ = out.write_fmt(text);
        }
    };
    let (shadow_quality, ssao) = drawn.levels;
    let (blend_order, antialiasing) = drawn.order;
    let shadows = shadow_quality > 0;
    let ao = ssao > 0;
    word(shadows, format_args!("shadows{shadow_quality}"));
    word(shadows && settings.projector_shadows, format_args!("projector-shadows"));
    word(shadows && settings.contact_shadows, format_args!("contact-shadows"));
    word(shadows && settings.soft_shadows, format_args!("soft-shadows"));
    let traced = shadows && settings.ray_tracing.enabled;
    word(traced, format_args!("ray-tracing"));
    word(traced && settings.ray_tracing.lights, format_args!("rt-lights"));
    word(traced && settings.ray_tracing.indirect, format_args!("rt-indirect"));
    word(
        traced && settings.ssr && settings.ray_tracing.reflections,
        format_args!("rt-reflections"),
    );
    word(ao && settings.ao_method == 0, format_args!("ao-legacy{ssao}"));
    word(ao && settings.ao_method == 1, format_args!("ao-gtao{}", settings.gtao_quality));
    word(settings.ssr, format_args!("ssr"));
    match antialiasing {
        1 => word(true, format_args!("aa-fxaa")),
        2 => word(true, format_args!("aa-msaa2")),
        3 => word(true, format_args!("aa-msaa4")),
        4 => word(true, format_args!("aa-msaa8")),
        5 => word(true, format_args!("aa-taa")),
        6 => word(true, format_args!("aa-smaa")),
        7 => match dlss {
            Some(aurora_render::DlssDrawing::Dlss) => word(true, format_args!("aa-dlss{}", settings.fsr_quality)),
            Some(aurora_render::DlssDrawing::Dlaa) => word(true, format_args!("aa-dlaa")),
            Some(aurora_render::DlssDrawing::Rr) => word(true, format_args!("aa-dlss-rr{}", settings.fsr_quality)),
            Some(aurora_render::DlssDrawing::MetalFx) => word(true, format_args!("aa-metalfx{}", settings.fsr_quality)),
            None => word(true, format_args!("aa-fsr{}", settings.fsr_quality)),
        },
        _ => {}
    }
    // DLSS frame generation presenting two frames for each drawn
    word(aurora_render::dlss_fg_running(), format_args!("dlss-fg"));
    word(blend_order > 0, format_args!("blend-exact{blend_order}"));
    word(settings.bloom, format_args!("bloom"));
    word(settings.planet_curvature, format_args!("curvature"));
    word(crate::far_terrain::wanted(settings).is_some(), format_args!("far-terrain"));
    word(settings.glow, format_args!("glow"));
    word(
        ao && settings.ao_method == 1 && settings.screen_indirect_light,
        format_args!("indirect-light"),
    );
    word(settings.reflection_probes > 0, format_args!("probes{}", settings.reflection_probes));
    word(
        settings.water_reflections > 0,
        format_args!("water-reflections{}", settings.water_reflections),
    );
    word(settings.mirrors > 0, format_args!("mirrors{}", settings.mirrors));
    word(true, format_args!("scale{}", settings.render_scale_percent));
    word(true, format_args!("draw{}", settings.draw_distance.round() as u32));
    word(settings.hdr_emissive, format_args!("hdr"));
    word(vr, format_args!("vr"));
    out
}

/// Every option of Preferences › Graphics as the report's fixed words
/// (`OPTION_WORDS` in crash/watchdog.rs), grouped by the page's sections: a
/// switch's word when it is on, a level or an amount with its number (a
/// fraction in hundredths), an option only while the page lets it be chosen
/// (what sits under a switch while it is on, what another setting greys
/// while it does not). Values as set: the graphics card's own limits are
/// left to [`effects`]. [`effects`]
/// says what the renderer draws; this says what was chosen, every option a
/// report may need to tell a crash apart (#2968: Enhanced water effects,
/// which no report showed). Free text, names and places stay out
/// (the graphics card's name, the saved profiles, the night sky's place,
/// the parcels listed by name),
/// and so do the page's two confirmation flags (the no-transfer settings
/// question, the Deluxe warning already accepted): not graphics.
/// `gpu_cull`: the renderer can build its draw lists on the GPU
/// (`Renderer::gpu_culling`: the device can, `AURORA_CPU_CULL` is unset
/// and the scene fits its tables); `cull-cpu` otherwise. Built with the rest of
/// the note, every two seconds: about 130 words written, nothing measured.
pub(super) fn options(settings: &crate::settings::Settings, gpu_cull: bool) -> String {
    use crate::world::night_sky::{NightSky, StarHour};
    use std::fmt::Write;
    // no `..`: a new option in these groups fails the build until it has
    // its word here and in OPTION_WORDS
    let crate::settings::RayTracingSettings {
        enabled: rt,
        lights: rt_lights,
        indirect: rt_indirect,
        reflections: rt_reflections,
    } = settings.ray_tracing;
    let crate::settings::WaterEffectsSettings {
        enabled: water,
        quality: water_quality,
        waves,
        absorption,
        fresnel,
        wet_ground,
        shore_foam,
        contact_foam,
        crest_foam,
        interactions,
        caustics,
        splashes,
        bubbles,
        wet_avatars,
        wet_beads,
        wet_line,
        wet_drips,
        wet_others,
        // (how dark, how glossy and how quick to dry the wet look is: the
        // same shading at other strengths; the test level is Debug Settings')
        wet_darken: _,
        wet_shine: _,
        wet_drying: _,
        wet_test_level: _,
    } = settings.water_effects;
    let crate::motion_blur::Settings {
        enabled: motion_blur,
        strength: motion_blur_strength,
    } = settings.motion_blur;
    let crate::dof::Settings {
        enabled: dof,
        in_edit,
        show_focus_point,
        focus,
        f_number,
        focal_length,
        reference_fov,
        max_coc,
        transition,
        quality: dof_quality,
    } = &settings.dof;
    let mut out = String::new();
    let mut put = |text: std::fmt::Arguments| {
        if !out.is_empty() {
            out.push(',');
        }
        let _ = out.write_fmt(text);
    };
    let hundredths = |v: f32| (v.max(0.0) * 100.0).round() as u32;
    let whole = |v: f32| v.max(0.0).round() as u32;
    let mut word = |on: bool, word: &str, number: Option<u32>| {
        if on {
            match number {
                Some(n) => put(format_args!("{word}{n}")),
                None => put(format_args!("{word}")),
            }
        }
    };
    let s = settings;
    // Environment
    word(true, "sky-time", Some(u32::from(s.time_of_day)));
    word(true, "sky-fade", Some(hundredths(s.env_manual_transition)));
    // the real sky's rows are greyed under the Legacy one
    let real_sky = s.night_sky == NightSky::Real;
    word(!real_sky, "night-legacy", None);
    word(real_sky && s.night_sky_hour == StarHour::RealTime, "night-clock", None);
    word(real_sky, "night-gain", Some(hundredths(s.night_sky_gain)));
    word(real_sky, "milky-way", Some(hundredths(s.night_sky_milky_way)));
    word(s.colored_sky_ambient, "sky-ambient", None);
    word(s.sun_rays, "sun-rays", None);
    word(s.sun_rays, "sun-rays-strength", Some(hundredths(s.sun_rays_strength)));
    word(s.planet_curvature, "curvature", None);
    word(s.planet_curvature, "planet-km", Some(whole(s.planet_radius_km)));
    word(s.env_persist, "env-persist", None);
    // Ray tracing: the page blocks it without shadows, and its reflections
    // without SSR
    let rt = rt && s.shadow_quality > 0;
    word(rt, "rt", None);
    word(rt, "rt-quality", Some(u32::from(s.rt_quality)));
    word(rt, "rt-sun-soft", Some(hundredths(s.rt_sun_softness)));
    word(rt && rt_lights, "rt-lights", None);
    word(rt && rt_lights, "rt-lamp-soft", Some(hundredths(s.rt_lamp_softness)));
    word(rt && rt_lights, "rt-lamps", Some(u32::from(s.rt_shadow_lamps)));
    word(rt && rt_indirect, "rt-indirect", None);
    word(rt && rt_indirect && s.rt_gi_probes, "rt-gi-probes", None);
    word(
        rt && rt_indirect && s.rt_gi_probes,
        "rt-sky-kept",
        Some(hundredths(s.rt_gi_sky_kept)),
    );
    word(rt && rt_reflections && s.ssr, "rt-reflections", None);
    // Anti-aliasing, graphics card, frames per second, parcels
    // FSR and DLSS (`aa7`) set the world's size in the render scale's place;
    // DLSS's own settings count only under it, as the page greys them under
    // another anti-aliasing
    let upscaler = s.antialiasing == 7;
    let dlss = upscaler && s.dlss;
    let metalfx = upscaler && s.metalfx;
    let fsr = upscaler && !s.dlss && !s.metalfx;
    word(true, "aa", Some(u32::from(s.antialiasing)));
    word(dlss, "dlss", None);
    word(metalfx, "metalfx", None);
    word(metalfx && s.metalfx_reactive, "metalfx-reactive", None);
    word(s.allow_overlays, "overlays", None);
    word(!upscaler && s.render_scale_auto, "scale-auto", None);
    word(!upscaler && !s.render_scale_auto, "scale", Some(s.render_scale_percent));
    word(s.vsync, "vsync", None);
    word(!s.vsync && s.direct_present, "direct-present", None);
    word(s.window_fullscreen, "fullscreen", None);
    word(s.fps_cap, "fps-cap", Some(s.fps_limit));
    word(s.background_fps_cap, "bg-fps-cap", Some(s.background_fps_limit));
    word(s.background_gpu_pause, "bg-gpu-pause", None);
    word(s.gpu_recovery, "gpu-recovery", None);
    word(s.gaming_mode_leave_on_focus, "gaming-leave-focus", None);
    word(true, "parcels", Some(s.parcel_visibility.mode as u32));
    word(s.parcel_visibility.same_owner, "parcels-same-owner", None);
    word(s.parcel_visibility.same_group, "parcels-same-group", None);
    // Quality
    // not on the page, which sets it with each preset level
    word(s.weather.enabled, "weather", Some(s.weather.quality as u32));
    word(true, "draw", Some(whole(s.draw_distance)));
    word(s.draw_distance_stepping, "draw-stepping", None);
    word(true, "lod", Some(hundredths(s.lod_factor)));
    word(true, "tree-lod", Some(hundredths(s.tree_lod_factor)));
    word(true, "particles", Some(s.max_particles));
    word(s.attached_particles, "attached-particles", None);
    word(s.occlusion_culling, "occlusion", None);
    word(s.smooth_lod, "smooth-lod", None);
    word(s.object_fade, "object-fade", None);
    word(s.texture_budget_auto, "tex-auto", None);
    word(!s.texture_budget_auto, "tex-mb", Some(s.texture_budget_mb));
    word(true, "aniso", Some(u32::from(s.anisotropy)));
    word(true, "max-tex", Some(s.max_texture_resolution));
    word(true, "avatars", Some(s.max_avatars));
    word(true, "complexity", Some(s.max_complexity));
    word(true, "attach-area", Some(whole(s.max_attachment_area)));
    word(true, "complexity-notice", Some(s.complexity_notice_seconds));
    word(true, "loading-avatars", Some(u32::from(s.loading_avatars)));
    word(s.avatar_cache, "avatar-cache", None);
    word(true, "complexity-mode", Some(u32::from(s.complexity_mode)));
    word(s.avatar_physics, "avatar-physics", None);
    word(s.avatar_physics, "physics-detail", Some(hundredths(s.avatar_physics_detail)));
    word(s.snapshot.quality, "photo-quality", None);
    word(s.snapshot.quality_off_after_crash, "photo-quality-crash-off", None);
    // Light
    let shadows = s.shadow_quality > 0;
    let ao = s.ssao > 0;
    word(true, "lights", Some(s.local_light_count));
    word(s.others_attached_lights, "others-lights", None);
    word(true, "shadows", Some(u32::from(s.shadow_quality)));
    word(shadows && s.projector_shadows, "projector-shadows", None);
    word(
        shadows && s.projector_shadows,
        "projector-limit",
        Some(u32::from(s.projector_shadow_limit)),
    );
    word(shadows && s.contact_shadows, "contact-shadows", None);
    word(shadows && s.soft_shadows, "soft-shadows", None);
    word(shadows && s.soft_shadows, "shadow-soft", Some(hundredths(s.shadow_softness)));
    word(shadows, "shadow-intensity", Some(hundredths(s.shadow_intensity)));
    word(true, "ssao", Some(u32::from(s.ssao)));
    word(ao, "ao-method", Some(u32::from(s.ao_method)));
    word(ao && s.ao_method == 1, "gtao", Some(u32::from(s.gtao_quality)));
    let indirect = ao && s.ao_method == 1 && s.screen_indirect_light;
    word(indirect, "indirect-light", None);
    word(indirect, "indirect-intensity", Some(hundredths(s.screen_indirect_intensity)));
    // greyed without HDR, as tone mapping and sharpening below
    let hdr = s.hdr_emissive;
    word(hdr, "exposure", Some(hundredths(s.exposure)));
    word(hdr && s.exposure_steady_dark, "exposure-steady", None);
    let local = hdr && s.local_exposure;
    word(local, "local-exposure", Some(hundredths(s.local_exposure_strength)));
    word(s.glow, "glow", None);
    word(s.bloom, "bloom", None);
    word(s.bloom, "bloom-strength", Some(hundredths(s.bloom_strength)));
    // Reflections and water
    word(true, "water-reflections", Some(u32::from(s.water_reflections)));
    word(true, "mirrors", Some(u32::from(s.mirrors)));
    word(s.ssr, "ssr", None);
    word(s.ssr, "normals", Some(u32::from(s.normal_precision)));
    word(true, "probes", Some(u32::from(s.reflection_probes)));
    word(true, "probe-count", Some(s.probe_count));
    word(true, "probe-range", Some(whole(s.probe_range)));
    word(water, "water-fx", None);
    word(water, "water-fx-quality", Some(u32::from(water_quality)));
    for (on, name) in [
        (waves, "water-waves"),
        (absorption, "water-absorption"),
        (fresnel, "water-fresnel"),
        (shore_foam, "water-shore-foam"),
        (wet_ground, "water-wet-ground"),
        (contact_foam, "water-contact-foam"),
        (crest_foam, "water-crest-foam"),
        (interactions, "water-ripples"),
        (caustics, "water-caustics"),
        (splashes, "water-splashes"),
        (bubbles, "water-bubbles"),
    ] {
        word(water && on, name, None);
    }
    word(water && wet_avatars, "wet-avatars", None);
    for (on, name) in [(wet_beads, "wet-beads"), (wet_drips, "wet-drips"), (wet_others, "wet-others")] {
        word(water && wet_avatars && on, name, None);
    }
    // (the water line is its own switch: round what stands in the water
    // too, wet avatars or not)
    word(water && wet_line, "wet-line", None);
    // Image
    word(s.specular_aa, "specular-aa", None);
    word(true, "blend", Some(u32::from(s.blend_order)));
    word(upscaler, "fsr-quality", Some(u32::from(s.fsr_quality)));
    word(dlss, "dlss-model", Some(u32::from(s.dlss_model)));
    word(dlss && s.dlss_rr, "dlss-rr", None);
    word(dlss && s.dlss_rr, "dlss-rr-model", Some(u32::from(s.dlss_rr_model)));
    word(dlss && s.dlss_fg, "dlss-fg", None);
    word(dlss && s.dlss_fg, "dlss-fg-frames", Some(u32::from(s.dlss_fg_frames)));
    word(dlss, "reflex", Some(u32::from(s.dlss_reflex)));
    // FSR's sharpening replaces the one below; its frame generation needs
    // TAA or FSR (`aa5`, `aa7`), is hidden under DLSS and on macOS
    word(fsr, "fsr-sharpness", Some(s.fsr_sharpness));
    let fsr_fg = !dlss && matches!(s.antialiasing, 5 | 7) && !cfg!(target_os = "macos");
    word(fsr_fg && s.fsr_fg, "fsr-fg", None);
    // MetalFX's frame interpolation, on a Mac, with any anti-aliasing
    word(cfg!(target_os = "macos") && s.metalfx_fg, "metalfx-fg", None);
    word(hdr, "hdr", None);
    word(hdr, "tonemapper", Some(u32::from(s.tonemapper)));
    word(hdr, "tonemap-mix", Some(hundredths(s.tonemap_mix)));
    word(hdr && !fsr, "sharpen", Some(hundredths(s.sharpen)));
    // Motion blur, world look, depth of field
    word(motion_blur, "motion-blur", None);
    word(motion_blur, "motion-blur-strength", Some(hundredths(motion_blur_strength)));
    word(s.world_look.on, "world-look", None);
    word(*dof, "dof", None);
    word(*dof && *in_edit, "dof-edit", None);
    word(*dof, "dof-focus", Some(*focus as u32));
    word(*dof && *show_focus_point, "dof-focus-point", None);
    word(*dof, "dof-f", Some(hundredths(*f_number)));
    word(*dof, "dof-focal", Some(whole(*focal_length)));
    word(*dof, "dof-fov", Some(whole(*reference_fov)));
    word(*dof, "dof-coc", Some(whole(*max_coc)));
    word(*dof, "dof-transition", Some(hundredths(*transition)));
    word(*dof, "dof-quality", Some(hundredths(*dof_quality)));
    // not an option: how the draw lists are built
    word(!gpu_cull, "cull-cpu", None);
    out
}

/// Adds the `photo` word of [`Sample::photo`] to a list of [`effects`], once:
/// it reaches the state kept from before a loss as well as a fresh one.
fn add_photo(effects: &mut String) {
    if !effects.split(',').any(|word| word == "photo") {
        if !effects.is_empty() {
            effects.push(',');
        }
        effects.push_str("photo");
    }
}

/// The other viewers on this card and how many of them are in front, as
/// the instances registry (instances.rs) keeps them. None when the registry
/// is not running (demo and timed runs).
fn viewers_on_card(running: bool, peers: &crate::instances::Peers) -> Option<(u32, u32)> {
    running.then(|| {
        let n = |it: usize| u32::try_from(it).unwrap_or(u32::MAX);
        (n(peers.list.len()), n(peers.list.iter().filter(|p| p.active).count()))
    })
}

/// The card's memory in use by every program and by the others (MB), from
/// the counters of gpu_load.rs (Windows) and this viewer's own use.
fn card_memory_mb(all: Option<u64>, own: u64) -> (Option<u64>, Option<u64>) {
    (all.map(|a| a >> 20), all.map(|a| a.saturating_sub(own) >> 20))
}

/// The state a report shows once the GPU is lost. After the loss the viewer
/// only shows its notice and closes: the window loses the focus to the box
/// and drops to the background frame limit (most reports of 0.8.4 and 0.8.5
/// said 15 fps), and the frame time and the video memory describe those
/// seconds, not the frame that lost the GPU. So the last note before the
/// loss stays, noted once more with the swapchain recreations counted up to
/// the loss, and nothing is noted after it.
#[derive(Debug, Default)]
pub(super) struct KeptState {
    last: Option<crate::crash::State>,
    lost: bool,
}

/// What a note counts up to the loss, and so replaces in the last state
/// before it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Live {
    swapchain_10s: u64,
    /// The window's images that timed out, in the last 10 s and since the
    /// start (`aurora_render::present::main_timeouts`).
    image_timeouts: (u64, u64),
    /// The tightest video memory headroom of the last minute (MB, negative
    /// when over budget), taken at the loss itself: a dip between the last
    /// note and the loss is the one the report row is there to show.
    headroom_min_mb: Option<i64>,
    /// The memories of an integrated GPU, at the loss itself too: which
    /// one was full then is what they are there to show.
    split: Option<aurora_render::vram::SplitMemory>,
    sample: Sample,
    /// How the GPU was lost, once it is.
    loss: Option<(&'static str, &'static str, &'static str)>,
    /// The web page plugins running, at the loss itself: one that started
    /// between the last note and the loss is the one that matters.
    web_pages: aurora_media::WebPages,
}

impl Live {
    fn apply(self, state: &mut crate::crash::State) {
        let Sample {
            gpu_ms,
            peak,
            peak_ao_contact,
            peak_traced,
            photo,
            last_pass,
            uploads,
            upload_peak_mb,
            stall_ms,
        } = self.sample;
        state.loss = self.loss;
        state.web_pages = (self.web_pages.running, self.web_pages.newest_s, self.web_pages.oldest_s);
        state.stall_ms = stall_ms;
        state.swapchain_10s = self.swapchain_10s;
        state.image_timeouts = self.image_timeouts;
        if self.headroom_min_mb.is_some() {
            state.vram_headroom_min_mb = self.headroom_min_mb;
        }
        if let Some(split) = self.split {
            let mb = |(used, budget): (u64, u64)| (used >> 20, budget >> 20);
            state.vram_dedicated_mb = split.dedicated.map(mb);
            state.vram_shared_mb = split.shared.map(mb);
            state.vram_left_out_mb = split.left_out.map(mb);
        }
        state.gpu_ms = gpu_ms;
        state.gpu_peak_ms = peak.map(|p| p.0);
        state.gpu_peak_pass = peak.and_then(|p| p.1);
        state.gpu_peak_ao_contact = peak_ao_contact;
        state.gpu_peak_traced = peak_traced;
        if photo {
            add_photo(&mut state.effects);
        }
        state.gpu_last_pass = last_pass;
        state.uploads = uploads;
        state.upload_peak_mb = upload_peak_mb;
    }
}

impl KeptState {
    /// What to note now, if anything: the fresh state while the GPU answers;
    /// at the loss, the last state before it (the fresh one when the GPU was
    /// lost before the first note); after it, nothing.
    fn next(&mut self, lost: bool, live: Live, fresh: impl FnOnce() -> crate::crash::State) -> Option<crate::crash::State> {
        if self.lost {
            return None;
        }
        if lost {
            self.lost = true;
            let mut kept = self.last.take().unwrap_or_else(fresh);
            live.apply(&mut kept);
            self.last = Some(kept.clone());
            return Some(kept);
        }
        let state = fresh();
        self.last = Some(state.clone());
        Some(state)
    }

    /// The loss is noted and the state no longer changes.
    fn done(&self) -> bool {
        self.lost
    }

    /// The state as noted at the loss, or the last one before it when no
    /// frame noted the loss yet.
    pub(super) fn state(&self) -> Option<&crate::crash::State> {
        self.last.as_ref()
    }
}

impl App {
    pub(super) fn crash_state(&mut self, renderer: &aurora_render::Renderer, window: &winit::window::Window) {
        let now = Instant::now();
        if self.crash_kept.done() {
            return;
        }
        self.crash_recent.stall(renderer.stalled_for());
        // the loss is noted at once, the closing may not leave two seconds
        let lost = renderer.device_lost();
        if !lost && self.crash_state_at.is_some_and(|at| now.duration_since(at) < EVERY) {
            return;
        }
        self.crash_state_at = Some(now);
        if !lost {
            self.scene.meshes.count_held();
        }
        let swapchain_10s = self.crash_swapchain.note(now, aurora_render::present::recreations(), lost);
        let live = Live {
            swapchain_10s,
            image_timeouts: aurora_render::present::main_timeouts(),
            // the sampler's cached minimum of the last minute: no GPU call
            headroom_min_mb: renderer.video_memory.tightest_headroom().map(|b| b >> 20),
            split: renderer.video_memory.split(),
            sample: self.crash_recent.note(now, lost),
            loss: if lost { aurora_render::loss_details() } else { None },
            web_pages: aurora_media::WebPages::now(now),
        };
        let mut kept = std::mem::take(&mut self.crash_kept);
        let next = kept.next(lost, live, || self.crash_state_now(renderer, window, now, live));
        self.crash_kept = kept;
        if let Some(state) = next {
            crate::crash::note_state(state);
        }
    }

    fn crash_state_now(
        &self,
        renderer: &aurora_render::Renderer,
        window: &winit::window::Window,
        now: Instant,
        live: Live,
    ) -> crate::crash::State {
        let video = renderer.video_memory.read(&renderer.device);
        let size = window.inner_size();
        let mut state = crate::crash::State {
            screen: match self.screen {
                Screen::Login => "login",
                Screen::Loading { .. } => "loading",
                Screen::World => "world",
            },
            fps: self.perf.fps,
            frame_ms: self.perf.frames.avg,
            window: (size.width, size.height),
            preset: match crate::graphics_presets::Preset::matching(&self.settings) {
                Some(crate::graphics_presets::Preset::Potato) => "potato",
                Some(crate::graphics_presets::Preset::Low) => "low",
                Some(crate::graphics_presets::Preset::Medium) => "medium",
                Some(crate::graphics_presets::Preset::High) => "high",
                Some(crate::graphics_presets::Preset::Deluxe) => "deluxe",
                None => "custom",
            },
            vram_used_mb: video.map(|v| v.usage >> 20),
            vram_budget_mb: video.map(|v| v.budget >> 20),
            vram_headroom_min_mb: renderer.video_memory.tightest_headroom().map(|b| b >> 20),
            texture_pressure: (
                u32::from(self.scene.textures.stats.pressure),
                u32::from(crate::scene::texture_budget::MAX_PRESSURE),
            ),
            objects: self.scene.stats.objects,
            avatars: self.scene.stats.avatars.total,
            regions: self.world.regions.len(),
            ..Default::default()
        };
        state.effects = effects_drawn(
            &self.settings,
            self.photo_choices_drawn(),
            renderer.vr_engaged(),
            renderer.dlss_drawing(),
        );
        state.options = options(&self.settings, renderer.gpu_culling());
        live.apply(&mut state);
        state.window_state = if window.is_minimized().unwrap_or(false) {
            "minimized"
        } else if self.occluded {
            "occluded"
        } else if !self.seen_in_front() {
            "background"
        } else {
            "focused"
        };
        state.session_s = Timeline::seconds(self.crash_timeline.session, now);
        state.world_s = Timeline::seconds(self.crash_timeline.world, now);
        state.region_s = Timeline::seconds(self.crash_timeline.region, now);
        let tex = &self.scene.textures.stats;
        let running = !self.demo && self.capture.is_none() && !self.frame_profile.enabled();
        state.viewers_on_card = viewers_on_card(running, &self.instances.peers());
        (state.card_used_mb, state.card_others_mb) = card_memory_mb(self.scene.textures.card_used(), self.scene.textures.video_usage());
        state.loading = (tex.fetching + tex.decoding, tex.pending_upload, self.scene.stats.geom_pending);
        state.meshes = (self.scene.meshes.held_counted()).map(|held| (held.meshes, held.bytes >> 20, held.unused >> 20));
        state
    }

    /// Every frame, after the render: what the report counts over time.
    pub(super) fn crash_frame(&mut self) {
        let now = Instant::now();
        let tex = &self.scene.textures.stats;
        self.crash_recent
            .frame(now, &self.last_render, tex.uploads_frame, tex.uploaded_bytes_frame);
        self.crash_recent.photo(now, self.snapshots.drawing());
        self.crash_timeline
            .frame(now, &self.screen, self.login_form.busy, self.world.main_region);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn swapchain_recreations_are_counted_over_the_last_ten_seconds() {
        let mut recent = SwapchainRecent::default();
        let t = Instant::now();
        // the first note has nothing to compare with
        assert_eq!(recent.note(t, 3, false), 0);
        // a drag: 20 recreations a second, noted every two seconds
        assert_eq!(recent.note(t + s(2), 43, false), 40);
        assert_eq!(recent.note(t + s(4), 83, false), 80);
        assert_eq!(recent.note(t + s(10), 203, false), 200);
        // past ten seconds the oldest notes drop out
        assert_eq!(recent.note(t + s(12), 243, false), 200);
        // the drag ends: back to nothing within ten seconds
        assert_eq!(recent.note(t + s(14), 250, false), 167);
        assert_eq!(recent.note(t + s(24), 250, false), 0);
    }

    #[test]
    fn the_count_stays_as_it_was_when_the_gpu_was_lost() {
        let mut recent = SwapchainRecent::default();
        let t = Instant::now();
        assert_eq!(recent.note(t, 0, false), 0);
        assert_eq!(recent.note(t + s(2), 30, false), 30);
        // lost: this note still counts what came before the loss
        assert_eq!(recent.note(t + s(4), 70, true), 70);
        // the viewer closing after it does not change the report
        assert_eq!(recent.note(t + s(20), 71, true), 70);
        assert_eq!(recent.note(t + s(30), 71, false), 70);
    }

    /// Images that time out until the GPU is lost: the report has their
    /// count up to the loss, not the last note's.
    #[test]
    fn the_images_that_timed_out_are_counted_up_to_the_loss() {
        let timed_out = |image_timeouts| Live { image_timeouts, ..live(0) };
        let noted = |image_timeouts| crate::crash::State {
            image_timeouts,
            ..state(0.4, 0)
        };
        let mut kept = KeptState::default();
        assert_eq!(kept.next(false, timed_out((4, 31)), || noted((4, 31))), Some(noted((4, 31))));
        assert_eq!(
            kept.next(true, timed_out((5, 33)), || panic!("no fresh state once lost")),
            Some(noted((5, 33)))
        );
    }

    fn live(swapchain_10s: u64) -> Live {
        Live {
            swapchain_10s,
            ..Default::default()
        }
    }

    fn state(fps: f32, swapchain_10s: u64) -> crate::crash::State {
        crate::crash::State {
            screen: "world",
            fps,
            swapchain_10s,
            ..Default::default()
        }
    }

    #[test]
    fn the_report_keeps_the_last_state_before_the_gpu_was_lost() {
        let mut kept = KeptState::default();
        assert_eq!(kept.next(false, live(0), || state(90.0, 0)), Some(state(90.0, 0)));
        assert_eq!(kept.next(false, live(3), || state(85.0, 3)), Some(state(85.0, 3)));
        // lost: the notice takes the focus and the frame rate falls to the
        // background limit; the report keeps the frame before, with the
        // recreations counted up to the loss
        assert_eq!(
            kept.next(true, live(5), || panic!("no fresh state once lost")),
            Some(state(85.0, 5))
        );
        assert!(kept.done());
        // the state at the loss stays readable for the crash report
        assert_eq!(kept.state(), Some(&state(85.0, 5)));
        // the seconds the viewer takes to close change nothing
        assert_eq!(kept.next(true, live(5), || state(15.0, 5)), None);
        assert_eq!(kept.next(false, live(9), || state(15.0, 9)), None);
        assert_eq!(kept.state(), Some(&state(85.0, 5)));
    }

    /// Every switch on and every level at its top, DLSS chosen: one of the
    /// longest lists the options can make.
    fn every_option_on() -> crate::settings::Settings {
        let mut s = crate::settings::Settings {
            time_of_day: 5,
            env_manual_transition: 60.0,
            night_sky: crate::world::night_sky::NightSky::Real,
            night_sky_hour: crate::world::night_sky::StarHour::RealTime,
            night_sky_gain: 4.0,
            night_sky_milky_way: 2.0,
            colored_sky_ambient: true,
            sun_rays: true,
            planet_curvature: true,
            planet_radius_km: 100_000.0,
            env_persist: true,
            ray_tracing: crate::settings::RayTracingSettings {
                enabled: true,
                lights: true,
                indirect: true,
                reflections: true,
            },
            rt_quality: 2,
            rt_sun_softness: 4.0,
            rt_lamp_softness: 4.0,
            rt_shadow_lamps: 64,
            rt_gi_probes: true,
            rt_gi_sky_kept: 1.0,
            antialiasing: 7,
            dlss: true,
            metalfx_reactive: true,
            allow_overlays: true,
            render_scale_auto: true,
            direct_present: true,
            window_fullscreen: true,
            fps_cap: true,
            fps_limit: 360,
            background_fps_cap: true,
            background_fps_limit: 120,
            background_gpu_pause: true,
            gpu_recovery: true,
            gaming_mode_leave_on_focus: true,
            draw_distance: 1024.0,
            draw_distance_stepping: true,
            lod_factor: 4.0,
            max_particles: 8192,
            attached_particles: true,
            occlusion_culling: true,
            object_fade: true,
            texture_budget_auto: false,
            texture_budget_mb: 32_768,
            anisotropy: 16,
            max_avatars: 100,
            max_complexity: 350_000,
            max_attachment_area: 10_000.0,
            complexity_notice_seconds: 60,
            avatar_cache: true,
            avatar_physics: true,
            local_light_count: 64,
            others_attached_lights: true,
            shadow_quality: 4,
            projector_shadows: true,
            projector_shadow_limit: 16,
            contact_shadows: true,
            soft_shadows: true,
            ssao: 2,
            ao_method: 1,
            gtao_quality: 3,
            screen_indirect_light: true,
            screen_indirect_intensity: 4.0,
            exposure: 4.0,
            glow: true,
            bloom: true,
            water_reflections: 4,
            mirrors: 4,
            ssr: true,
            normal_precision: 2,
            reflection_probes: 3,
            probe_count: 256,
            probe_range: 1024.0,
            specular_aa: true,
            blend_order: 5,
            fsr_quality: 4,
            dlss_model: 3,
            dlss_rr: true,
            dlss_rr_model: 3,
            dlss_fg: true,
            dlss_reflex: 2,
            fsr_fg: true,
            metalfx_fg: true,
            hdr_emissive: true,
            tonemapper: 1,
            ..Default::default()
        };
        s.parcel_visibility.mode = crate::world::parcel_visibility::Mode::ExceptListed;
        s.parcel_visibility.same_owner = true;
        s.parcel_visibility.same_group = true;
        s.snapshot.quality = true;
        s.snapshot.quality_off_after_crash = true;
        s.weather.enabled = true;
        s.water_effects = crate::settings::WaterEffectsSettings {
            enabled: true,
            quality: 3,
            waves: true,
            absorption: true,
            fresnel: true,
            wet_ground: true,
            shore_foam: true,
            contact_foam: true,
            crest_foam: true,
            interactions: true,
            caustics: true,
            splashes: true,
            bubbles: true,
            wet_avatars: true,
            wet_darken: 1.0,
            wet_shine: 1.0,
            wet_beads: true,
            wet_line: true,
            wet_drips: true,
            wet_others: true,
            wet_drying: 1,
            wet_test_level: 0.0,
        };
        s.motion_blur.enabled = true;
        s.world_look.on = true;
        s.dof.enabled = true;
        s.dof.show_focus_point = true;
        s.dof.in_edit = true;
        s.dof.f_number = 64.0;
        s.dof.focal_length = 1000.0;
        s
    }

    #[test]
    fn the_graphics_options_are_published_whole_in_fixed_words() {
        use crate::crash::OPTION_WORDS;
        use crate::settings::Settings;
        let has = |list: &str, word: &str| list.split(',').any(|w| w == word);
        let named = |list: &str, word: &str| list.split(',').any(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()) == word);
        let all = every_option_on();
        let longest = options(&all, false);
        // the choices the page keeps apart: DLSS or FSR, an upscaler or the
        // render scale, the real night sky or the Legacy one
        let variants = [
            longest.clone(),
            // FSR draws: its sharpening and frame generation
            options(
                &Settings {
                    dlss: false,
                    ..every_option_on()
                },
                false,
            ),
            // TAA with the render scale chosen by hand, and vsync in
            // direct presentation's place
            options(
                &Settings {
                    antialiasing: 5,
                    dlss: false,
                    render_scale_auto: false,
                    vsync: true,
                    ..every_option_on()
                },
                true,
            ),
            // SMAA, the scale and the texture budget automatic, Legacy sky
            options(
                &Settings {
                    antialiasing: 6,
                    texture_budget_auto: true,
                    night_sky: crate::world::night_sky::NightSky::Legacy,
                    ..every_option_on()
                },
                true,
            ),
            options(&Settings::default(), true),
            // MetalFX on a Mac, in DLSS's place
            options(
                &Settings {
                    dlss: false,
                    metalfx: true,
                    ..every_option_on()
                },
                false,
            ),
        ];
        // the report publishes each: a word it does not know, or a list
        // over its length, would drop the whole row
        for list in &variants {
            assert!(crate::crash::summary_state_value(list).is_some(), "{} chars: {list}", list.len());
        }
        // every word of the list is written by some choice: none is stale
        // (FSR frame generation is never chosen on macOS, MetalFX's only
        // there)
        for word in OPTION_WORDS {
            let skipped = if cfg!(target_os = "macos") { "fsr-fg" } else { "metalfx-fg" };
            if *word == skipped {
                continue;
            }
            assert!(variants.iter().any(|list| named(list, word)), "{word} never written");
        }
        // what the testers of #2968 changed, said as such
        assert!(has(&longest, "water-ripples"), "{longest}");
        assert!(has(&longest, "cull-cpu"), "{longest}");
        assert!(!has(&variants[2], "cull-cpu"), "{}", variants[2]);
        assert!(has(&longest, "direct-present") && !has(&longest, "vsync"), "{longest}");
        assert!(
            has(&variants[2], "vsync") && !has(&variants[2], "direct-present"),
            "{}",
            variants[2]
        );
        // a switch off hides what sits under it
        let water_off = options(
            &Settings {
                water_effects: crate::settings::WaterEffectsSettings {
                    enabled: false,
                    ..all.water_effects
                },
                ..every_option_on()
            },
            true,
        );
        assert!(
            !named(&water_off, "water-fx") && !named(&water_off, "water-caustics"),
            "{water_off}"
        );
        // what another setting greys is left out with it: DLSS under
        // another anti-aliasing, ray tracing without shadows, its
        // reflections and the normals without SSR, the tone mapping without
        // HDR, the real sky's rows under the Legacy one
        let smaa = &variants[3];
        assert!(!named(smaa, "dlss") && !named(smaa, "dlss-model"), "{smaa}");
        assert!(!named(smaa, "night-gain") && has(smaa, "night-legacy"), "{smaa}");
        let no_shadows = options(
            &Settings {
                shadow_quality: 0,
                ..every_option_on()
            },
            true,
        );
        assert!(!no_shadows.split(',').any(|w| w.starts_with("rt")), "{no_shadows}");
        for word in ["projector-shadows", "contact-shadows", "soft-shadows", "shadow-intensity"] {
            assert!(named(&longest, word) && !named(&no_shadows, word), "{word}: {no_shadows}");
        }
        let no_ssr = options(
            &Settings {
                ssr: false,
                ..every_option_on()
            },
            true,
        );
        assert!(
            has(&no_ssr, "rt") && !has(&no_ssr, "rt-reflections") && !named(&no_ssr, "normals"),
            "{no_ssr}"
        );
        let no_hdr = options(
            &Settings {
                hdr_emissive: false,
                ..every_option_on()
            },
            true,
        );
        for word in ["exposure", "tonemapper", "tonemap-mix", "sharpen"] {
            assert!(named(&longest, word) && !named(&no_hdr, word), "{word}: {no_hdr}");
        }
        // FSR's sharpening in the place of the other, not under DLSS
        let metalfx = &variants[5];
        assert!(has(metalfx, "metalfx") && !has(metalfx, "dlss"), "{metalfx}");
        assert!(
            has(metalfx, "metalfx-reactive") && !has(&variants[1], "metalfx-reactive"),
            "{metalfx}"
        );
        assert!(named(metalfx, "sharpen") && !named(metalfx, "fsr-sharpness"), "{metalfx}");
        let fsr = &variants[1];
        assert!(named(fsr, "fsr-sharpness") && !named(fsr, "sharpen"), "{fsr}");
        assert!(!named(&longest, "fsr-sharpness"), "{longest}");
        // an upscaler sets the size in the render scale's place
        for list in [&longest, fsr] {
            assert!(!named(list, "scale") && !named(list, "scale-auto"), "{list}");
        }
        assert!(has(&variants[3], "scale-auto"), "{}", variants[3]);
        // fractions in hundredths, levels as they are
        assert!(has(&longest, "lod400"), "{longest}");
        assert!(has(&longest, "shadows4"), "{longest}");
        let half = options(
            &Settings {
                env_manual_transition: 1.5,
                ..Settings::default()
            },
            true,
        );
        assert!(has(&half, "sky-fade150"), "{half}");
    }

    #[test]
    fn effects_name_what_is_on_and_only_in_fixed_words() {
        let mut settings = crate::settings::Settings {
            shadow_quality: 3,
            contact_shadows: true,
            soft_shadows: true,
            ssao: 2,
            ao_method: 1,
            gtao_quality: 2,
            antialiasing: 6,
            bloom: true,
            screen_indirect_light: true,
            planet_curvature: true,
            far_terrain: true,
            ..Default::default()
        };
        let list = effects(&settings, (settings.shadow_quality, settings.ssao), true);
        for word in [
            "shadows3",
            "contact-shadows",
            "soft-shadows",
            "ao-gtao2",
            "aa-smaa",
            "bloom",
            "curvature",
            "far-terrain",
            "indirect-light",
            "vr",
            "scale",
            "draw",
        ] {
            assert!(list.split(',').any(|w| w.starts_with(word)), "{word} missing in {list}");
        }
        // the photo window's shadows off: the report says what is drawn
        let list = effects(&settings, (0, settings.ssao), false);
        assert!(!list.split(',').any(|w| w.starts_with("shadows")), "{list}");
        // the contact shadows and the indirect light need what they ride on
        settings.shadow_quality = 0;
        settings.ssao = 0;
        let list = effects(&settings, (settings.shadow_quality, settings.ssao), false);
        assert!(
            !list.contains("contact-shadows") && !list.contains("indirect-light") && !list.contains("shadows"),
            "{list}"
        );
        assert!(!list.contains("vr"), "{list}");
    }

    /// Without the photo window: Preferences' own.
    fn drawn_by(settings: &crate::settings::Settings) -> Drawn {
        Drawn {
            levels: (settings.shadow_quality, settings.ssao),
            order: (settings.blend_order, settings.antialiasing),
        }
    }

    /// The photo window's order and the anti-aliasing it brings are named, not
    /// Preferences'.
    #[test]
    fn a_frame_in_the_photos_order_is_named_for_it() {
        let settings = crate::settings::Settings {
            antialiasing: 3,
            blend_order: 0,
            ..Default::default()
        };
        let words = |open: bool| {
            let drawn = Drawn {
                order: crate::snapshot::light::drawn_order(&settings, open),
                ..drawn_by(&settings)
            };
            effects_drawn(&settings, drawn, false, None)
        };
        let has = |list: &str, word: &str| list.split(',').any(|w| w == word);
        let (open, closed) = (words(true), words(false));
        assert!(has(&open, "blend-exact4") && has(&open, "aa-smaa"), "{open}");
        assert!(has(&closed, "aa-msaa4") && !closed.contains("blend-exact"), "{closed}");
    }

    #[test]
    fn a_dlss_frame_is_named_for_what_drew_it() {
        let settings = crate::settings::Settings {
            antialiasing: 7,
            fsr_quality: 2,
            dlss: true,
            ..Default::default()
        };
        let drawn = drawn_by(&settings);
        let words = |dlss| effects_drawn(&settings, drawn, false, dlss);
        let dlss = words(Some(aurora_render::DlssDrawing::Dlss));
        assert!(dlss.split(',').any(|w| w == "aa-dlss2") && !dlss.contains("aa-fsr"), "{dlss}");
        let dlaa = words(Some(aurora_render::DlssDrawing::Dlaa));
        assert!(dlaa.split(',').any(|w| w == "aa-dlaa") && !dlaa.contains("aa-fsr"), "{dlaa}");
        // FSR standing in for DLSS: the setting's word
        assert!(words(None).split(',').any(|w| w == "aa-fsr2"), "{}", words(None));
        // the report keeps both DLSS words, and FSR's
        assert!(crate::crash::summary_state_value(&dlss).is_some(), "{dlss}");
        assert!(crate::crash::summary_state_value(&dlaa).is_some(), "{dlaa}");
        assert!(crate::crash::summary_state_value(&words(None)).is_some(), "{}", words(None));
    }

    #[test]
    fn a_metalfx_frame_is_named_for_it() {
        let settings = crate::settings::Settings {
            antialiasing: 7,
            fsr_quality: 1,
            metalfx: true,
            ..Default::default()
        };
        let drawn = drawn_by(&settings);
        let words = effects_drawn(&settings, drawn, false, Some(aurora_render::DlssDrawing::MetalFx));
        assert!(words.split(',').any(|w| w == "aa-metalfx1") && !words.contains("aa-fsr"), "{words}");
        assert!(crate::crash::summary_state_value(&words).is_some(), "{words}");
    }

    #[test]
    fn a_ray_reconstruction_frame_is_named_for_it() {
        let settings = crate::settings::Settings {
            antialiasing: 7,
            fsr_quality: 3,
            dlss: true,
            ..Default::default()
        };
        let drawn = drawn_by(&settings);
        let rr = effects_drawn(&settings, drawn, false, Some(aurora_render::DlssDrawing::Rr));
        assert!(rr.split(',').any(|w| w == "aa-dlss-rr3"), "{rr}");
        assert!(!rr.contains("aa-fsr") && !rr.split(',').any(|w| w == "aa-dlss3"), "{rr}");
        // the report keeps the word
        assert!(crate::crash::summary_state_value(&rr).is_some(), "{rr}");
    }

    #[test]
    fn what_a_note_publishes_is_accepted_by_the_report() {
        let settings = crate::settings::Settings {
            shadow_quality: 4,
            projector_shadows: true,
            contact_shadows: true,
            ssao: 1,
            ao_method: 0,
            ssr: true,
            glow: true,
            reflection_probes: 3,
            water_reflections: 2,
            mirrors: 1,
            hdr_emissive: true,
            antialiasing: 3,
            ..Default::default()
        };
        let mut list = effects(&settings, (settings.shadow_quality, settings.ssao), true);
        add_photo(&mut list);
        assert!(crate::crash::summary_state_value(&list).is_some(), "{list}");
        for element in aurora_render::GpuElement::ALL {
            assert!(crate::crash::summary_state_value(element.key()).is_some(), "{}", element.key());
        }
        for name in crate::crash::WINDOW_STATES {
            assert!(crate::crash::summary_state_value(name).is_some(), "{name}");
        }
    }

    /// `elements`: every GPU element but the weather's (which these cases
    /// leave at 0), in `GpuElement::ALL`'s order.
    fn stats(gpu_ms: f32, elements: [f32; 7]) -> aurora_render::RenderStats {
        let mut all = [0.0; aurora_render::GpuElement::ALL.len()];
        let mut given = elements.into_iter();
        for (slot, element) in all.iter_mut().zip(aurora_render::GpuElement::ALL) {
            if element != aurora_render::GpuElement::Weather {
                *slot = given.next().unwrap_or(0.0);
            }
        }
        aurora_render::RenderStats {
            gpu_ms: Some(gpu_ms),
            gpu_elements: Some(all),
            ..Default::default()
        }
    }

    #[test]
    fn the_longest_gpu_frame_and_its_heaviest_pass_stay_for_ten_seconds() {
        let mut recent = Recent::default();
        let t = Instant::now();
        recent.frame(t, &stats(8.0, [1.0, 1.0, 1.0, 4.0, 0.0, 1.0, 0.0]), 2, 3 << 20);
        recent.frame(t + s(1), &stats(2400.0, [1.0, 2300.0, 1.0, 4.0, 0.0, 1.0, 0.0]), 1, 1 << 20);
        recent.frame(t + s(1), &stats(9.0, [1.0, 1.0, 1.0, 5.0, 0.0, 1.0, 0.0]), 0, 0);
        recent.stall(Some(Duration::from_millis(2300)));
        let first = recent.note(t + s(2), false);
        assert_eq!(first.peak, Some((2400.0, Some("effects"))));
        assert_eq!(first.gpu_ms, Some(9.0));
        assert_eq!(first.last_pass, Some("objects"));
        assert_eq!(first.uploads.0, 3);
        assert!((first.uploads.1 - 4.0).abs() < 0.01 && (first.upload_peak_mb - 3.0).abs() < 0.01);
        assert_eq!(first.stall_ms, 2300);
        // the next interval counts its own uploads, the peak stays in the 10 s
        recent.frame(t + s(3), &stats(7.0, [0.0; 7]), 1, 1 << 20);
        let second = recent.note(t + s(4), false);
        assert_eq!(second.peak, Some((2400.0, Some("effects"))));
        assert_eq!(second.uploads.0, 1);
        // a loss between notes still sees the slow frame of 10 s before it
        // (it was at 1 s; the loss at 10.9 s)
        let between = recent.note(t + s(10) + Duration::from_millis(900), false);
        assert_eq!(between.peak, Some((2400.0, Some("effects"))));
        // and once it is older than that it is gone
        recent.frame(t + s(12), &stats(5.0, [0.0; 7]), 0, 0);
        assert_eq!(recent.note(t + s(12) + Duration::from_millis(100), false).peak, Some((7.0, None)));
        // once lost, what comes after changes nothing
        let at_loss = recent.note(t + s(13), true);
        recent.frame(t + s(14), &stats(5000.0, [0.0; 7]), 9, 9 << 20);
        assert_eq!(recent.note(t + s(15), true), at_loss);
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_later_smaller_peak_outlives_the_maximum_of_its_interval() {
        let mut recent = Recent::default();
        let t = Instant::now();
        // two slow frames in the first interval: the second is smaller, but
        // it is the one still in the window once the first has expired
        recent.frame(t + ms(100), &stats(1500.0, [1.0, 1400.0, 1.0, 4.0, 0.0, 1.0, 0.0]), 0, 0);
        recent.frame(t + ms(1900), &stats(1200.0, [1.0, 1.0, 1.0, 1100.0, 0.0, 1.0, 0.0]), 0, 0);
        assert_eq!(recent.note(t + s(2), false).peak, Some((1500.0, Some("effects"))));
        for at in [4, 6, 8, 10] {
            recent.frame(t + s(at), &stats(5.0, [0.0; 7]), 0, 0);
            recent.note(t + s(at), false);
        }
        // at 10.2 s the 1500 ms frame is 10.1 s old and gone; the 1200 ms
        // one is 8.3 s old and must still be the peak, with its own pass
        assert_eq!(recent.note(t + s(10) + ms(200), true).peak, Some((1200.0, Some("objects"))));
    }

    #[test]
    fn of_two_equal_peaks_the_later_one_stays_with_its_own_pass() {
        let mut recent = Recent::default();
        let t = Instant::now();
        recent.frame(t, &stats(900.0, [800.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]), 0, 0);
        recent.frame(t + s(3), &stats(900.0, [0.0, 0.0, 0.0, 0.0, 0.0, 800.0, 0.0]), 0, 0);
        assert_eq!(recent.peaks.len(), 1);
        let later_pass = aurora_render::GpuElement::ALL[5].key();
        assert_eq!(recent.note(t + s(4), false).peak, Some((900.0, Some(later_pass))));
        // the first would be gone at 11 s; the later one, which replaced
        // it, is still there
        assert_eq!(recent.note(t + s(11), false).peak, Some((900.0, Some(later_pass))));
        assert_eq!(recent.note(t + s(13) + ms(1), false).peak, None);
    }

    #[test]
    fn a_run_of_ever_shorter_frames_keeps_each_as_a_candidate_up_to_the_cap() {
        let mut recent = Recent::default();
        let t = Instant::now();
        let n = PEAK_CAP + 100;
        for i in 0..n {
            // 5 ms apart: well inside the span, all distinct and falling
            recent.frame(t + ms(5 * i as u64), &stats((n - i) as f32, [0.0; 7]), 0, 0);
        }
        assert_eq!(recent.peaks.len(), PEAK_CAP);
        // the longest frame is still the front, the newest is still the back
        assert_eq!(recent.note(t + s(6), false).peak, Some((n as f32, None)));
        assert_eq!(recent.peaks.back().map(|p| p.ms), Some(1.0));
        // the candidates leave in order as they age out
        let after_first = recent.note(t + ms(5) + PEAK_SPAN, false);
        assert_eq!(after_first.peak, Some(((n - 1) as f32, None)));
        // a longer frame clears the whole run at once
        recent.frame(t + s(7), &stats(5000.0, [0.0; 7]), 0, 0);
        assert_eq!(recent.peaks.len(), 1);
    }

    #[test]
    fn all_peaks_expire_and_a_note_then_has_none() {
        let mut recent = Recent::default();
        let t = Instant::now();
        recent.frame(t, &stats(50.0, [0.0; 7]), 0, 0);
        recent.frame(t + s(1), &stats(40.0, [0.0; 7]), 0, 0);
        recent.frame(t + s(2), &stats(30.0, [0.0; 7]), 0, 0);
        // exactly ten seconds old still counts, a millisecond more does not
        assert_eq!(recent.note(t + s(10), false).peak, Some((50.0, None)));
        assert_eq!(recent.note(t + s(10) + ms(1), false).peak, Some((40.0, None)));
        assert_eq!(recent.note(t + s(12) + ms(1), false).peak, None);
        assert!(recent.peaks.is_empty());
        // the last frame time is not a peak: it stays as it was measured
        assert_eq!(recent.note(t + s(13), false).gpu_ms, Some(30.0));
    }

    #[test]
    fn the_sample_at_the_loss_stays_whatever_the_frames_after_it() {
        let mut recent = Recent::default();
        let t = Instant::now();
        recent.frame(t, &stats(700.0, [0.0, 600.0, 0.0, 0.0, 0.0, 0.0, 0.0]), 2, 2 << 20);
        recent.stall(Some(ms(300)));
        let at_loss = recent.note(t + s(1), true);
        assert_eq!(at_loss.peak, Some((700.0, Some("effects"))));
        // longer frames, more uploads, a longer stall and the peak's own
        // expiry change nothing once lost
        recent.frame(t + s(2), &stats(9000.0, [0.0; 7]), 50, 50 << 20);
        recent.stall(Some(s(3)));
        assert_eq!(recent.note(t + s(3), true), at_loss);
        assert_eq!(recent.note(t + s(30), false), at_loss);
        assert_eq!(recent.note(t + s(40), true), at_loss);
        // the reset after a recovery (gpu_recovery.rs) starts afresh
        recent = Recent::default();
        assert_eq!(recent.note(t + s(41), false), Sample::default());
        recent.frame(t + s(42), &stats(12.0, [0.0; 7]), 0, 0);
        assert_eq!(recent.note(t + s(43), false).peak, Some((12.0, None)));
    }

    #[test]
    fn the_longest_frame_keeps_its_ao_and_contact_shadows_apart_from_its_pass() {
        let mut recent = Recent::default();
        let t = Instant::now();
        let frame = |ms: f32, ao: f32, contact: f32| aurora_render::RenderStats {
            gpu_ssao: Some(ao),
            gpu_contact: Some(contact),
            ..stats(ms, [0.0, ms, 0.0, 0.0, 0.0, 0.0, 0.0])
        };
        recent.frame(t, &frame(900.0, 20.0, 850.0), 0, 0);
        recent.frame(t + s(1), &frame(10.0, 2.0, 1.0), 0, 0);
        let sample = recent.note(t + s(2), false);
        assert_eq!(sample.peak, Some((900.0, Some("effects"))));
        assert_eq!(sample.peak_ao_contact, Some((20.0, 850.0)));
        // the renderer without these marks: no figures, the pass stays
        let mut recent = Recent::default();
        recent.frame(t, &stats(900.0, [0.0, 900.0, 0.0, 0.0, 0.0, 0.0, 0.0]), 0, 0);
        assert_eq!(recent.note(t, false).peak_ao_contact, None);
    }

    #[test]
    fn the_longest_frame_keeps_its_traced_passes_apart_from_its_contact_shadows() {
        let mut recent = Recent::default();
        let t = Instant::now();
        let frame = |ms: f32, traced: Option<f32>| aurora_render::RenderStats {
            gpu_ssao: Some(3.0),
            gpu_contact: Some(0.4),
            gpu_traced: traced,
            ..stats(ms, [0.0, ms, 0.0, 0.0, 0.0, 0.0, 0.0])
        };
        recent.frame(t, &frame(2600.0, Some(2577.0)), 0, 0);
        recent.frame(t + s(1), &frame(10.0, Some(5.0)), 0, 0);
        let sample = recent.note(t + s(2), false);
        assert_eq!(sample.peak_ao_contact, Some((3.0, 0.4)));
        assert_eq!(sample.peak_traced, Some(2577.0));
        // ray tracing off: no traced figure
        let mut recent = Recent::default();
        recent.frame(t, &frame(900.0, None), 0, 0);
        assert_eq!(recent.note(t, false).peak_traced, None);
    }

    #[test]
    fn a_photo_begun_after_the_last_note_is_in_the_state_kept_at_the_loss() {
        let mut recent = Recent::default();
        let mut kept = KeptState::default();
        let t = Instant::now();
        let before = crate::crash::State {
            effects: "shadows3,scale100".to_owned(),
            ..Default::default()
        };
        let live_of = |sample: Sample| Live {
            sample,
            ..Default::default()
        };
        let note = live_of(recent.note(t, false));
        assert_eq!(kept.next(false, note, || before.clone()), Some(before.clone()));
        // the photo's frame hangs: the main thread waits, no note until the loss
        recent.photo(t + ms(500), true);
        let at_loss = recent.note(t + ms(1600), true);
        let state = kept
            .next(true, live_of(at_loss), || panic!("no fresh state once lost"))
            .expect("the state kept");
        assert_eq!(state.effects, "shadows3,scale100,photo");
        // what comes after the loss changes nothing, and the word stays single
        recent.photo(t + s(40), false);
        assert_eq!(recent.note(t + s(40), true), at_loss);
        let mut twice = state.effects.clone();
        add_photo(&mut twice);
        assert_eq!(twice, state.effects);
    }

    #[test]
    fn a_photo_counts_for_ten_seconds_and_not_when_none_was_drawn() {
        let mut recent = Recent::default();
        let t = Instant::now();
        recent.photo(t, false);
        assert!(!recent.note(t, false).photo);
        recent.photo(t + s(1), true);
        recent.photo(t + s(2), false);
        assert!(recent.note(t + s(11), false).photo);
        assert!(!recent.note(t + s(11) + ms(1), false).photo);
        let mut empty = String::new();
        add_photo(&mut empty);
        assert_eq!(empty, "photo");
    }

    #[test]
    fn the_other_viewers_and_the_cards_memory_are_counted_from_the_registry() {
        let peer = |active| crate::instances::Own {
            usage: 1 << 30,
            active,
            luid: 7,
        };
        let peers = crate::instances::Peers {
            list: vec![peer(true), peer(false), peer(false)],
        };
        assert_eq!(viewers_on_card(true, &peers), Some((3, 1)));
        assert_eq!(viewers_on_card(true, &Default::default()), Some((0, 0)));
        // a demo or a timed run does not run the registry: no row
        assert_eq!(viewers_on_card(false, &peers), None);
        // 5 GB in use on the card, 2 GB of it ours
        assert_eq!(card_memory_mb(Some(5 << 30), 2 << 30), (Some(5120), Some(3072)));
        assert_eq!(card_memory_mb(None, 2 << 30), (None, None));
        // what the viewer holds can read past the card's figure for a moment
        assert_eq!(card_memory_mb(Some(1 << 30), 2 << 30), (Some(1024), Some(0)));
    }

    #[test]
    fn the_timeline_counts_from_the_login_the_world_and_the_region() {
        let mut timeline = Timeline::default();
        let t = Instant::now();
        timeline.frame(t, &Screen::Login, false, None);
        assert!(timeline.session.is_none());
        // the request runs on the login screen: the clock starts there
        timeline.frame(t, &Screen::Login, true, None);
        timeline.frame(t + s(1), &Screen::Loading { since: t }, true, Some(7));
        timeline.frame(t + s(5), &Screen::World, false, Some(7));
        timeline.frame(t + s(9), &Screen::World, false, Some(8));
        let now = t + s(10);
        assert_eq!(Timeline::seconds(timeline.session, now), Some(10));
        assert_eq!(Timeline::seconds(timeline.world, now), Some(5));
        assert_eq!(Timeline::seconds(timeline.region, now), Some(1));
        // a failed login: idle again, the clock stops
        timeline.frame(t + s(20), &Screen::Login, false, None);
        assert!(timeline.session.is_none() && timeline.region.is_none());
    }

    #[test]
    fn a_gpu_lost_before_the_first_note_still_gives_a_state() {
        let mut kept = KeptState::default();
        assert_eq!(kept.next(true, live(2), || state(60.0, 0)), Some(state(60.0, 2)));
        assert_eq!(kept.next(true, live(2), || state(15.0, 2)), None);
    }

    #[test]
    fn a_headroom_dip_between_the_last_note_and_the_loss_is_reported() {
        let noted = |headroom| crate::crash::State {
            vram_headroom_min_mb: headroom,
            ..state(85.0, 3)
        };
        let mut kept = KeptState::default();
        let live_with = |swapchain_10s, headroom_min_mb| Live {
            headroom_min_mb,
            ..live(swapchain_10s)
        };
        assert_eq!(
            kept.next(false, live_with(3, Some(120)), || noted(Some(120))),
            Some(noted(Some(120)))
        );
        // the sampler sees the budget overrun after that note, then the loss
        let at_loss = kept.next(true, live_with(5, Some(-40)), || panic!("no fresh state once lost"));
        let expected = crate::crash::State {
            vram_headroom_min_mb: Some(-40),
            ..state(85.0, 5)
        };
        assert_eq!(at_loss, Some(expected));
        // without a reading at the loss, the last noted one stays
        let mut kept = KeptState::default();
        kept.next(false, live_with(3, Some(120)), || noted(Some(120)));
        assert_eq!(
            kept.next(true, live_with(3, None), || panic!("no fresh state once lost")),
            Some(noted(Some(120)))
        );
    }

    /// #6984: the sum hides which memory was full when the GPU was lost.
    #[test]
    fn the_memories_of_an_integrated_gpu_are_those_at_the_loss() {
        const MB: u64 = 1 << 20;
        let live_with = |split| Live { split, ..live(3) };
        let split = |used| aurora_render::vram::SplitMemory {
            dedicated: Some((used * MB, 512 * MB)),
            shared: Some((400 * MB, 7800 * MB)),
            left_out: Some((used / 2 * MB, 243 * MB)),
        };
        let with = |dedicated, shared, left_out| crate::crash::State {
            vram_dedicated_mb: dedicated,
            vram_shared_mb: shared,
            vram_left_out_mb: left_out,
            ..state(85.0, 3)
        };
        let noted = || with(Some((300, 512)), Some((400, 7800)), Some((150, 243)));
        let mut kept = KeptState::default();
        kept.next(false, live_with(Some(split(300))), noted);
        assert_eq!(
            kept.next(true, live_with(Some(split(520))), || panic!("no fresh state once lost")),
            Some(with(Some((520, 512)), Some((400, 7800)), Some((260, 243))))
        );
        // the shared heap not readable at the loss: the full one still is
        let mut kept = KeptState::default();
        kept.next(false, live_with(Some(split(300))), noted);
        let half = aurora_render::vram::SplitMemory {
            shared: None,
            ..split(520)
        };
        assert_eq!(
            kept.next(true, live_with(Some(half)), || panic!("no fresh state once lost")),
            Some(with(Some((520, 512)), None, Some((260, 243))))
        );
        // without a reading at the loss, the last noted one stays
        let mut kept = KeptState::default();
        kept.next(false, live_with(Some(split(300))), noted);
        assert_eq!(
            kept.next(true, live_with(None), || panic!("no fresh state once lost")),
            Some(noted())
        );
    }
}

//! The optional paths of the scene's shaders (common.wgsl `SOFT_PATH`,
//! `TRACE_PATH`, `SHADOW_PATH`…): which of them the scene's pipelines are
//! compiled with.
//!
//! A runtime test that a frame never passes still costs: the compiler sizes
//! the registers of the whole object shader for the code behind it, and
//! every object, terrain and sky fragment spills (1 to 1.5 KB a thread on
//! an M6, where a skybox drew at 85 FPS with every path and 300 without the
//! ones it did not use; on an Intel integrated GPU at Medium, 28.9 fps with
//! the ray tracer's and the sun shadows' paths, 34.8 without). Three paths
//! follow the settings ([`ShaderPaths::SETTINGS`]: the soft shadows, the
//! ray tracer's, the sun's shadows; renderer.rs `paths_of`), the others the
//! frames: they are compiled out once no frame has used them for a while
//! ([`PathUse`]). A start compiles the paths its settings draw with and no
//! others ([`ShaderPaths::at_start`]; with those of an open photo window,
//! for a renderer made again under it, renderer.rs `start_paths`): every
//! path cost a first start four times the work, half of it the sea's, for
//! sets no frame drew with. A path a frame or the settings need again is
//! compiled back at once, on the pipeline worker (renderer.rs
//! `apply_settings`). Until it is there, its feature is not
//! drawn, as a soft shadow waits for its pipelines: each path is ANDed into
//! the runtime test of its feature, so a frame draws the same with or
//! without a path it does not use.
//!
//! A path that is on leaves its tests out of the source
//! ([`ShaderPaths::apply`]): with every path, the shaders are the code from
//! before the paths. A set without some paths that fails to compile is
//! dropped, and every path is kept from then on ([`PathUse::keep_all`]).

use std::time::{Duration, Instant};

/// A set of the optional paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShaderPaths(u16);

impl ShaderPaths {
    pub(crate) const NONE: Self = Self(0);
    /// The sun's shadow maps, with the contact and projector shadows drawn
    /// only with them: the settings draw sun shadows (`shadow_resolution`
    /// above 0).
    pub(crate) const SHADOW: Self = Self(1);
    /// The screen-space ambient occlusion, contact shadows and indirect
    /// light.
    pub(crate) const SCREEN: Self = Self(1 << 1);
    /// What the ray tracer made (the traced shadows, lamps and indirect
    /// light): the settings trace (renderer.rs `traced_path`).
    pub(crate) const TRACED: Self = Self(1 << 2);
    /// The reflection probes.
    pub(crate) const PROBE: Self = Self(1 << 3);
    /// The planar mirror.
    pub(crate) const MIRROR: Self = Self(1 << 4);
    /// The water effects (caustics, the light under the water).
    pub(crate) const WATER_FX: Self = Self(1 << 5);
    /// Aurora Weather's fog.
    pub(crate) const WEATHER: Self = Self(1 << 6);
    /// The debug views, the light tiles' and the NaN checks.
    pub(crate) const DEBUG: Self = Self(1 << 7);
    /// The soft shadows' mask and the projectors' filter (renderer.rs
    /// `soft_path`).
    pub(crate) const SOFT: Self = Self(1 << 8);
    /// The shadow filter of a light with a size (softbox_shadow.wgsl).
    pub(crate) const SOFTBOX: Self = Self(1 << 9);
    /// More local lights than the frame uniform's, or some that stand for
    /// several (light_list.rs `used`).
    pub(crate) const LIGHTS: Self = Self(1 << 10);
    pub(crate) const ALL: Self = Self((1 << 11) - 1);
    /// The paths only the settings decide, never the frames' use.
    pub(crate) const SETTINGS: Self = Self(Self::SOFT.0 | Self::SHADOW.0 | Self::TRACED.0);

    /// Each path, its constant in common.wgsl and its name in the log.
    const PATHS: [(Self, &'static str, &'static str); 11] = [
        (Self::SOFT, "SOFT_PATH", "soft"),
        (Self::SHADOW, "SHADOW_PATH", "shadow"),
        (Self::SCREEN, "SCREEN_PATH", "screen"),
        (Self::TRACED, "TRACE_PATH", "traced"),
        (Self::PROBE, "PROBE_PATH", "probe"),
        (Self::MIRROR, "MIRROR_PATH", "mirror"),
        (Self::WATER_FX, "WATER_FX_PATH", "water_fx"),
        (Self::WEATHER, "WEATHER_PATH", "weather"),
        (Self::DEBUG, "DEBUG_PATH", "debug"),
        (Self::SOFTBOX, "SOFTBOX_PATH", "softbox"),
        (Self::LIGHTS, "LIGHTS_PATH", "lights"),
    ];

    pub(crate) fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Each path alone.
    #[cfg(test)]
    pub(crate) fn each() -> impl Iterator<Item = Self> {
        Self::PATHS.iter().map(|(path, ..)| *path)
    }

    /// `self` without `path`.
    pub(crate) fn without(self, path: Self) -> Self {
        Self(self.0 & !path.0)
    }

    /// With the soft shadows' path.
    pub(crate) fn soft(self) -> bool {
        self.contains(Self::SOFT)
    }

    /// With the ray tracer's path.
    pub(crate) fn traced(self) -> bool {
        self.contains(Self::TRACED)
    }

    /// With the sun shadows' path.
    pub(crate) fn shadows(self) -> bool {
        self.contains(Self::SHADOW)
    }

    /// `self` with `path` when `on`.
    pub(crate) fn with(self, path: Self, on: bool) -> Self {
        if on { self | path } else { self }
    }

    /// `self`, the paths the frames and the settings need, with those kept
    /// ready while the photo window is open (`RenderSettings::photo_paths`):
    /// the mirror's, which the photo quality turns on and which a photo would
    /// otherwise wait for as one comes into the view (#6979).
    pub(crate) fn kept_for_photo(self, open: bool) -> Self {
        self.with(Self::MIRROR, open)
    }

    /// Whether a photo drawn now, with the pipelines of `self`, would differ
    /// from one drawn with the set still compiling: that set is for other
    /// targets (`other_targets`), or `self` lacks a path of `needed` (the
    /// frames' and the settings'). A set that only leaves paths out, or adds
    /// one kept ready ([`Self::kept_for_photo`]) that no frame uses, draws
    /// the same picture: each path is ANDed into its feature's own test.
    pub(crate) fn photo_waits(self, other_targets: bool, needed: Self) -> bool {
        other_targets || !self.contains(needed)
    }

    /// `src` (the common shader, object.wgsl, or a module made of them) as
    /// the pipelines with the paths of `self` take it: a path outside
    /// `self` has its constant set to `false` (a constant line not found
    /// leaves its path compiled in; the tests fail on it), and a path in
    /// `self` leaves its tests out of the source (`!X_PATH || `,
    /// `X_PATH && `, a one-line `if (!X_PATH) { … }`), so that a module
    /// with every path is the code from before the paths. naga writes
    /// `!true || a` as branches of their own (an `if (true)` and a local),
    /// and Apple's compiler on an M5 (macOS 27.2) crashed on the
    /// reflection's fragment shaders written that way, which it took
    /// without them (`XPC_ERROR_CONNECTION_INTERRUPTED`: every frame with a
    /// water reflection refused, black). The constants stay, unused, for a
    /// source given with its tests in (object.wgsl apart).
    pub(crate) fn apply(self, src: &str) -> String {
        let on: Vec<&str> = Self::PATHS
            .iter()
            .filter(|(path, ..)| self.contains(*path))
            .map(|(_, name, _)| *name)
            .collect();
        let early_outs: Vec<String> = on.iter().map(|name| format!("if (!{name}) {{")).collect();
        let mut s = String::with_capacity(src.len());
        for line in src.split_inclusive('\n') {
            let t = line.trim();
            if !(t.ends_with('}') && early_outs.iter().any(|e| t.starts_with(e.as_str()))) {
                s.push_str(line);
            }
        }
        for (path, name, _) in Self::PATHS {
            if self.contains(path) {
                // (after `(` or a space only: a name is never the end of
                // another's)
                for lead in ["(", " "] {
                    s = s
                        .replace(&format!("{lead}!{name} || "), lead)
                        .replace(&format!("{lead}{name} && "), lead);
                }
            } else {
                s = s.replace(&format!("const {name}: bool = true;"), &format!("const {name}: bool = false;"));
            }
        }
        s
    }

    /// The paths a renderer's first pipelines are compiled with, where its
    /// settings draw with `settings`.
    pub(crate) fn at_start(settings: Self) -> Self {
        Self::for_start(settings, cfg!(target_os = "macos"), hold_from_env().unwrap_or(HOLD))
    }

    /// [`Self::at_start`] apart from the system and the environment:
    /// `every`, where a compiler may refuse a set without some paths and
    /// take long to say so (Apple's, on an M5); the frames' use then says
    /// which can go, as everywhere before.
    fn for_start(settings: Self, every: bool, hold: Duration) -> Self {
        if every || hold == Duration::MAX { Self::ALL } else { settings }
    }

    /// The paths' names for the log: "all", "none" or a list.
    pub(crate) fn names(self) -> String {
        match self {
            Self::ALL => "all".to_owned(),
            Self::NONE => "none".to_owned(),
            _ => Self::PATHS
                .iter()
                .filter(|(p, ..)| self.contains(*p))
                .map(|(_, _, n)| *n)
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

impl std::ops::BitOr for ShaderPaths {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for ShaderPaths {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for ShaderPaths {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// How long a path no frame used stays compiled: a feature that comes and
/// goes (a mirror in view, the fog under a roof) does not compile the
/// pipelines again each time, and a feature switched off for a moment in
/// Preferences comes back at once.
const HOLD: Duration = Duration::from_secs(15);

/// `AURORA_SHADER_PATHS`: `all` keeps every path compiled in, those of the
/// settings too (the shaders from before the paths, for a comparison), a
/// number of seconds (1 at least) holds an unused path that long instead of
/// [`HOLD`].
fn hold_from_env() -> Option<Duration> {
    static HOLD_ENV: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *HOLD_ENV.get_or_init(|| {
        let v = std::env::var("AURORA_SHADER_PATHS").ok()?;
        let v = v.trim();
        let hold = if v.eq_ignore_ascii_case("all") {
            Duration::MAX
        } else if let Ok(s) = v.parse::<f32>()
            && s.is_finite()
            && s >= 0.0
        {
            // (a frame's use must outlast the frame)
            Duration::from_secs_f32(s.max(1.0))
        } else {
            log::warn!("AURORA_SHADER_PATHS={v}: neither `all` nor seconds, ignored");
            return None;
        };
        log::info!("AURORA_SHADER_PATHS={v}: unused shader paths kept {hold:?}");
        Some(hold)
    })
}

/// When the frames last used each path. The settings' paths are never
/// noted: they are held from the start only, and kept with the others
/// (`keep_all`).
pub(crate) struct PathUse {
    last: [Option<Instant>; ShaderPaths::PATHS.len()],
    hold: Duration,
}

impl PathUse {
    /// The paths of `start`, those of the first pipelines
    /// ([`ShaderPaths::at_start`]), used `now`: the ones no frame uses go
    /// once the hold is over. `keep_all`: the driver refused a first set
    /// without some paths ([`Self::keep_all`]).
    pub(crate) fn new(start: ShaderPaths, now: Instant, keep_all: bool) -> Self {
        let mut used = Self::started_with(start, now, hold_from_env().unwrap_or(HOLD));
        if keep_all {
            used.keep_all();
        }
        used
    }

    fn started_with(start: ShaderPaths, now: Instant, hold: Duration) -> Self {
        let mut used = Self {
            last: [None; ShaderPaths::PATHS.len()],
            hold,
        };
        used.note(start, now);
        used
    }

    #[cfg(test)]
    fn with_hold(now: Instant, hold: Duration) -> Self {
        Self::started_with(ShaderPaths::ALL, now, hold)
    }

    /// `used` is needed `now`.
    pub(crate) fn note(&mut self, used: ShaderPaths, now: Instant) {
        for (i, (path, ..)) in ShaderPaths::PATHS.iter().enumerate() {
            if used.contains(*path) {
                self.last[i] = Some(now);
            }
        }
    }

    /// Every path from now on, whatever the frames and the settings use: a
    /// set without some of them failed to compile (renderer.rs
    /// `apply_settings`), and another one would most likely fail too.
    pub(crate) fn keep_all(&mut self) {
        self.hold = Duration::MAX;
    }

    /// The paths the frames want `now`: those used within the hold (all of
    /// them once `keep_all`: a set that is [`ShaderPaths::ALL`] is kept
    /// whatever the settings).
    pub(crate) fn wanted(&self, now: Instant) -> ShaderPaths {
        if self.hold == Duration::MAX {
            return ShaderPaths::ALL;
        }
        ShaderPaths::PATHS
            .iter()
            .zip(self.last)
            .filter(|(_, last)| last.is_some_and(|last| now.saturating_duration_since(last) < self.hold))
            .fold(ShaderPaths::NONE, |set, ((path, ..), _)| set | *path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The common shader and object.wgsl as they are in the repository,
    /// their tests in.
    fn sources() -> [String; 2] {
        [
            crate::common_shader_text().into_owned(),
            crate::object_shader_source(wgpu::Features::empty()),
        ]
    }

    /// The names of the paths a source still tests (its constant lines and
    /// the comments aside).
    fn tested(src: &str) -> Vec<&'static str> {
        ShaderPaths::PATHS
            .iter()
            .map(|(_, name, _)| *name)
            .filter(|name| {
                src.lines()
                    .map(|l| l.split("//").next().unwrap_or(""))
                    .any(|code| code.contains(name) && !code.trim_start().starts_with(&format!("const {name}:")))
            })
            .collect()
    }

    #[test]
    fn every_path_has_its_line_in_common_wgsl() {
        let common = crate::common_shader_text();
        for (_, name, _) in ShaderPaths::PATHS {
            let line = format!("const {name}: bool = true;");
            assert_eq!(common.matches(&line).count(), 1, "common.wgsl must hold `{line}` once");
        }
    }

    #[test]
    fn every_path_is_tested_in_a_form_apply_takes_out() {
        let [common, object] = sources();
        let both = format!("{common}\n{object}");
        assert_eq!(tested(&both).len(), ShaderPaths::PATHS.len(), "a path no shader tests");
        // with every path, nothing names one but its constant: the code
        // naga writes is the code from before the paths
        for src in [&common, &object] {
            assert_eq!(tested(&ShaderPaths::ALL.apply(src)), Vec::<&str>::new());
        }
    }

    #[test]
    fn apply_compiles_out_the_missing_paths_only() {
        let [common, object] = sources();
        let lean = ShaderPaths::SHADOW | ShaderPaths::PROBE;
        let s = lean.apply(&common);
        assert!(s.contains("const SHADOW_PATH: bool = true;"));
        assert!(s.contains("const PROBE_PATH: bool = true;"));
        assert!(s.contains("const SCREEN_PATH: bool = false;"));
        assert!(s.contains("const DEBUG_PATH: bool = false;"));
        assert!(!s.contains("if (!SHADOW_PATH)") && !s.contains("PROBE_PATH &&"));
        assert!(s.contains("!SCREEN_PATH || ") && s.contains("if (!WEATHER_PATH)"));
        assert!(lean.apply(&object).contains("SCREEN_PATH && "));
        let none = ShaderPaths::NONE.apply(&common);
        for (_, name, _) in ShaderPaths::PATHS {
            assert!(none.contains(&format!("const {name}: bool = false;")));
        }
        assert_eq!(ShaderPaths::NONE.apply(&object), object);
    }

    #[test]
    fn apply_takes_each_form_out_as_written() {
        let src = "fn f() -> f32 {\n    if (!SHADOW_PATH) { return 1.0; }\n    if (TRACE_PATH && SHADOW_PATH && a) { return 2.0; }\n    if (!TRACE_PATH || !SCREEN_PATH || (b)) { return 3.0; }\n    return select(0.0, 1.0, PROBE_PATH && c);\n}\n";
        let all = ShaderPaths::ALL.apply(src);
        assert_eq!(
            all,
            "fn f() -> f32 {\n    if (a) { return 2.0; }\n    if ((b)) { return 3.0; }\n    return select(0.0, 1.0, c);\n}\n"
        );
        // only the paths that are on
        let shadow = ShaderPaths::SHADOW.apply(src);
        assert!(shadow.contains("if (TRACE_PATH && a)") && shadow.contains("!TRACE_PATH || !SCREEN_PATH || (b)"));
    }

    #[test]
    fn names() {
        assert_eq!(ShaderPaths::ALL.names(), "all");
        assert_eq!(ShaderPaths::NONE.names(), "none");
        assert_eq!((ShaderPaths::SCREEN | ShaderPaths::WEATHER).names(), "screen, weather");
        assert_eq!(ShaderPaths::SETTINGS.names(), "soft, shadow, traced");
    }

    #[test]
    fn a_photo_waits_for_the_softbox_shadows() {
        let drawn = ShaderPaths::SHADOW | ShaderPaths::PROBE;
        assert!(drawn.photo_waits(false, drawn | ShaderPaths::SOFTBOX));
        assert!(!(drawn | ShaderPaths::SOFTBOX).photo_waits(false, drawn | ShaderPaths::SOFTBOX));
    }

    #[test]
    fn a_path_stays_for_the_hold_after_its_last_use() {
        let t0 = Instant::now();
        let hold = Duration::from_secs(10);
        let mut used = PathUse::with_hold(t0, hold);
        assert_eq!(used.wanted(t0), ShaderPaths::ALL);
        used.note(ShaderPaths::SHADOW, t0 + Duration::from_secs(5));
        assert_eq!(used.wanted(t0 + Duration::from_secs(9)), ShaderPaths::ALL);
        assert_eq!(used.wanted(t0 + Duration::from_secs(10)), ShaderPaths::SHADOW);
        assert_eq!(used.wanted(t0 + Duration::from_secs(15)), ShaderPaths::NONE);
        // needed again: at once
        used.note(ShaderPaths::MIRROR, t0 + Duration::from_secs(20));
        assert_eq!(used.wanted(t0 + Duration::from_secs(20)), ShaderPaths::MIRROR);
    }

    #[test]
    fn a_start_with_the_settings_paths_wants_no_other_set() {
        let t0 = Instant::now();
        let start = ShaderPaths::SHADOW | ShaderPaths::PROBE;
        let mut used = PathUse::started_with(start, t0, Duration::from_secs(10));
        // nothing the start left out is asked for until a frame uses it
        assert_eq!(used.wanted(t0), start);
        used.note(ShaderPaths::MIRROR, t0 + Duration::from_secs(1));
        assert_eq!(used.wanted(t0 + Duration::from_secs(1)), start | ShaderPaths::MIRROR);
        assert_eq!(used.wanted(t0 + Duration::from_secs(10)), ShaderPaths::MIRROR);
        // refused by the driver: every path, as a set that failed later
        used.keep_all();
        assert_eq!(used.wanted(t0 + Duration::from_secs(10)), ShaderPaths::ALL);
    }

    #[test]
    fn the_start_takes_every_path_where_asked() {
        let lean = ShaderPaths::SHADOW | ShaderPaths::PROBE;
        assert_eq!(ShaderPaths::for_start(lean, false, HOLD), lean);
        // Apple's compiler refused sets without some paths (M5)
        assert_eq!(ShaderPaths::for_start(lean, true, HOLD), ShaderPaths::ALL);
        // AURORA_SHADER_PATHS=all
        assert_eq!(ShaderPaths::for_start(lean, false, Duration::MAX), ShaderPaths::ALL);
    }

    #[test]
    fn a_failed_set_keeps_every_path_from_then_on() {
        let t0 = Instant::now();
        let mut used = PathUse::with_hold(t0, Duration::from_secs(10));
        used.note(ShaderPaths::SHADOW, t0 + Duration::from_secs(20));
        assert_eq!(used.wanted(t0 + Duration::from_secs(20)), ShaderPaths::SHADOW);
        used.keep_all();
        assert_eq!(used.wanted(t0 + Duration::from_secs(3600)), ShaderPaths::ALL);
    }

    #[test]
    fn a_hold_without_end_keeps_every_path() {
        let t0 = Instant::now();
        let used = PathUse::with_hold(t0, Duration::MAX);
        assert_eq!(used.wanted(t0 + Duration::from_secs(3600)), ShaderPaths::ALL);
    }

    /// The sets of a photo at High (#6979): a mirror came into the view of
    /// the open window, or left it 15 seconds ago.
    #[test]
    fn a_photo_waits_only_for_a_set_that_changes_it() {
        let drawn = ShaderPaths::PROBE | ShaderPaths::SHADOW | ShaderPaths::SCREEN;
        let mirror = drawn | ShaderPaths::MIRROR;
        assert!(!mirror.photo_waits(false, drawn), "a set without the mirror's path alone compiles");
        assert!(
            !drawn.photo_waits(false, drawn),
            "the mirror's path compiles ahead, no mirror in the view"
        );
        assert!(drawn.photo_waits(false, mirror), "a mirror in the view, not drawn yet");
        assert!(drawn.photo_waits(false, drawn | ShaderPaths::SOFT), "a path the settings turn on");
        assert!(mirror.photo_waits(true, drawn), "other samples, or another G-buffer");
    }

    #[test]
    fn the_open_photo_window_keeps_the_mirror_path() {
        let start = Instant::now();
        let used = PathUse::started_with(ShaderPaths::PROBE | ShaderPaths::MIRROR, start, HOLD);
        let later = used.wanted(start + HOLD);
        assert_eq!(later, ShaderPaths::NONE, "no mirror for the whole hold");
        assert_eq!(later.kept_for_photo(true), ShaderPaths::MIRROR);
        assert_eq!(later.kept_for_photo(false), ShaderPaths::NONE, "gone with the window");
    }
}

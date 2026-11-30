//! The teleport arrival effects (Preferences › Just for fun › "Teleport
//! arrival effect", None by default): Aurora's own, drawn on this viewer
//! only. Nothing of them reaches the grid: the simulator has already set
//! our avatar down, an effect only covers its first seconds there, sends
//! nothing and leaves nothing behind (no object, no particle system of the
//! world).
//!
//! This module is what every effect shares; each effect is a script of its
//! own (`drop_pod.rs`) and a drawer of its own (`scene/arrival/`).
//!
//! - A teleport that sets our avatar down (`World::teleport_arrivals`;
//!   login is no teleport) starts the chosen effect. Our avatar is hidden
//!   while the teleport screen covers the world and a moment after
//!   (`LAND_WAIT`, for its object to follow the arrival), then the effect's
//!   script says whether it fits where we stand (`Script::fits`, with the
//!   scene's `Probe`). If not (a roof, flying), or if we already move: the
//!   rez effect's line alone shows our avatar, as without an effect.
//! - The script runs for `Script::length`; our avatar shows at
//!   `Script::reveal_at` by the rez effect's line over it (`scene/rez.rs`,
//!   so never undressed: a look still loading stays its grid), or at once
//!   when we move or sit. The effect finishes on its own.
//! - Ours only: the simulator sends no "arrived by teleport" mark for other
//!   avatars. The radar's coarse locations tell an avatar new to the
//!   region, but not a teleport from a login or a walk across a border; a
//!   mark of our own that other Aurora viewers would read is not allowed
//!   (AGENTS.md, "No data of our own in shared places").
//!
//! The effects are drop-ins: Preferences' list, the setting's value, the
//! test variable and the lifecycle all read `EFFECTS`, and the scene's
//! drawers are `scene::arrival::DRAWERS`. The drop pod is the first one.
//! Adding an effect:
//!
//! 1. a script module here (`my_effect.rs`) implementing `Script`, with its
//!    `Entry` (`id`, label, script) added to `EFFECTS`;
//! 2. its frame, a new variant of `Show`;
//! 3. its drawer in `scene/arrival/` implementing `scene::arrival::Drawer`,
//!    added to `scene::arrival::DRAWERS`;
//! 4. its label's and help's keys in the English, French and Japanese
//!    catalogues.
//!
//! The lifecycle, the hiding, the fallback, the reveal, the shake, the
//! setting, the drop-down and `AURORA_ARRIVAL_EFFECT` need nothing more;
//! the tests check that every entry has a drawer, a label and a help.

pub mod drop_pod;

use glam::Vec3;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::time::{Duration, Instant};

/// One arrival effect, as Preferences lists it.
pub struct Entry {
    /// Its name: the setting's value and `AURORA_ARRIVAL_EFFECT`'s. Never
    /// changed once released (a saved setting names it).
    pub id: &'static str,
    /// Other names `AURORA_ARRIVAL_EFFECT` takes for it.
    pub aliases: &'static [&'static str],
    /// Its name in Preferences' drop-down (`tr!`).
    pub label: fn() -> &'static str,
    /// What it does, under the drop-down while it is chosen (`tr!`).
    pub help: fn() -> &'static str,
    pub script: &'static dyn Script,
}

/// Every effect, in the drop-down's order after None.
pub static EFFECTS: &[Entry] = &[drop_pod::ENTRY];

/// The id of no effect, in the setting and the variable.
const NONE_ID: &str = "none";

/// What our avatar's teleport arrivals look like: no effect, or one of
/// `EFFECTS`. Saved as its `Entry::id`; an id no effect has any more (or
/// from a newer viewer) reads as None.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effect(Option<&'static str>);

impl Effect {
    /// As before: the rez effect's line, if it is on.
    pub const NONE: Effect = Effect(None);

    /// The effect of `EFFECTS` named `id` (or one of its aliases; case,
    /// spaces, dashes and underscores aside), `None` if there is none.
    pub fn named(id: &str) -> Option<Effect> {
        let key = |s: &str| -> String {
            s.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect()
        };
        let wanted = key(id);
        EFFECTS
            .iter()
            .find(|e| key(e.id) == wanted || e.aliases.iter().any(|a| key(a) == wanted))
            .map(|e| Effect(Some(e.id)))
    }

    /// Its entry; `None` for no effect.
    pub fn entry(self) -> Option<&'static Entry> {
        let id = self.0?;
        EFFECTS.iter().find(|e| e.id == id)
    }

    /// Its name, as saved.
    pub fn id(self) -> &'static str {
        self.0.unwrap_or(NONE_ID)
    }

    /// The effect of this launch: `AURORA_ARRIVAL_EFFECT=none|<id>` for a
    /// test (the settings are shared, AGENTS.md section 4), otherwise the
    /// setting.
    pub fn for_launch(setting: Effect) -> Effect {
        static FORCED: std::sync::OnceLock<Option<Effect>> = std::sync::OnceLock::new();
        FORCED
            .get_or_init(|| Effect::parse(std::env::var("AURORA_ARRIVAL_EFFECT").ok().as_deref()))
            .unwrap_or(setting)
    }

    fn parse(value: Option<&str>) -> Option<Effect> {
        let value = value?.trim();
        match value.to_ascii_lowercase().as_str() {
            NONE_ID | "off" | "0" => Some(Effect::NONE),
            "1" => EFFECTS.first().map(|e| Effect(Some(e.id))),
            _ => Effect::named(value),
        }
    }

    /// Its script; `None` for no effect.
    pub fn script(self) -> Option<&'static dyn Script> {
        self.entry().map(|e| e.script)
    }
}

impl Serialize for Effect {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Effect {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = String::deserialize(d)?;
        Ok(Effect::named(&id).unwrap_or(Effect::NONE))
    }
}

/// The longest our avatar waits hidden for a teleport screen to lift
/// before it shows anyway (the effect is then dropped).
pub const MAX_HIDDEN: Duration = Duration::from_secs(20);
/// The shortest wait after the arrival before an effect is placed: our
/// avatar's object and the objects around it follow AgentMovementComplete a
/// moment later (a local teleport has no screen to wait behind).
pub const LAND_WAIT: Duration = Duration::from_millis(300);
/// More than this between our feet and the ground below: flying, falling
/// or standing on what the ground test does not count (an avatar).
pub const MAX_GROUND_GAP: f32 = 0.6;

/// Where our avatar arrived, as the scene sees it (`Scene::arrival_site`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Site {
    /// The ground under our avatar (its feet when there is none in reach).
    pub landing: Vec3,
    /// A horizontal unit direction away from the camera, through the
    /// landing point: what comes "from beyond" crosses the view.
    pub from: Vec3,
    /// Our feet over the ground below them, `None` with no ground in reach.
    pub ground_gap: Option<f32>,
}

impl Site {
    /// Standing on the ground (not flying, falling, nor on an avatar).
    pub fn grounded(&self) -> bool {
        self.ground_gap.is_some_and(|g| g <= MAX_GROUND_GAP)
    }
}

/// What a script may ask the scene, once, when its effect is placed.
pub trait Probe {
    /// Where our avatar stands; `None` while it is not in the world.
    fn site(&self) -> Option<Site>;
    /// Something solid between two points (a roof, a canopy, a branch;
    /// not an avatar nor what one wears).
    fn roofed(&self, from: Vec3, to: Vec3) -> bool;
}

/// One effect: what it needs, how long it lasts and what it shows.
pub trait Script: Sync {
    /// Whether it can play at `site` (the scene answers its questions);
    /// otherwise our avatar shows by the rez line alone.
    fn fits(&self, site: &Site, probe: &dyn Probe) -> bool;
    /// Seconds from its start when our avatar shows.
    fn reveal_at(&self) -> f32;
    /// Seconds it lasts.
    fn length(&self) -> f32;
    /// What it shows `t` s after its start (its drawer reads it).
    fn show(&self, site: &Site, t: f32) -> Show;
    /// The view's offset (right, up), m, `t` s after its start; none by
    /// default, and never with Reduce motion.
    fn shake(&self, _t: f32) -> Option<(f32, f32)> {
        None
    }
}

/// A frame of an effect, for its drawer (`scene::arrival::Arrivals`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Show {
    DropPod(drop_pod::Frame),
}

/// The horizontal direction away from `eye` through `landing` (+X when the
/// eye is right above).
pub fn from_direction(eye: Vec3, landing: Vec3) -> Vec3 {
    let d = landing - eye;
    Vec3::new(d.x, d.y, 0.0).normalize_or(Vec3::X)
}

#[derive(Clone, Copy)]
enum State {
    Idle,
    /// A teleport arrived: our avatar hidden while the screen covers the
    /// world, and a moment after.
    Waiting {
        script: &'static dyn Script,
        since: Instant,
    },
    Running {
        script: &'static dyn Script,
        start: Instant,
        site: Site,
        revealed: bool,
    },
}

/// What a frame of the effect asks for.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Frame {
    /// Our avatar (and what it wears) is not drawn.
    pub hide_own: bool,
    /// Our avatar shows now: its arrival line may run (once).
    pub reveal: bool,
    /// What the effect shows this frame.
    pub show: Option<Show>,
    /// The view's offset (right, up), m.
    pub shake: Option<(f32, f32)>,
}

/// Our arrivals, from the teleport to the effect's end.
pub struct Arrival {
    state: State,
}

impl Default for Arrival {
    fn default() -> Self {
        Arrival { state: State::Idle }
    }
}

impl Arrival {
    /// Nothing under way: the frame has nothing to do for it.
    pub fn idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// A teleport set our avatar down with `effect` chosen. Our avatar
    /// hides until the effect starts; an effect still running from the last
    /// teleport is dropped.
    pub fn teleported(&mut self, effect: Effect, now: Instant) {
        self.state = match effect.script() {
            None => State::Idle,
            Some(script) => State::Waiting { script, since: now },
        };
    }

    /// Everything stops (the setting turned off, the session ended).
    pub fn cancel(&mut self) {
        self.state = State::Idle;
    }

    /// One frame. `covered`: a teleport screen hides the world; `moved`:
    /// our avatar moves or sits by our hand; `probe` is asked when the
    /// effect is placed; `reduce_motion`: no shake.
    pub fn tick(&mut self, now: Instant, covered: bool, moved: bool, reduce_motion: bool, probe: &dyn Probe) -> Frame {
        match self.state {
            State::Idle => Frame::default(),
            State::Waiting { script, since } => {
                let waited = now.duration_since(since);
                if waited < MAX_HIDDEN && (covered || (waited < LAND_WAIT && !moved)) {
                    return Frame {
                        hide_own: true,
                        ..Frame::default()
                    };
                }
                let site = if covered || moved { None } else { probe.site() };
                match site.filter(|s| script.fits(s, probe)) {
                    Some(site) => {
                        self.state = State::Running {
                            script,
                            start: now,
                            site,
                            revealed: false,
                        };
                        self.running(now, moved, reduce_motion)
                    }
                    None => {
                        // no room, or no time: the rez line over our avatar, now
                        self.state = State::Idle;
                        Frame {
                            reveal: true,
                            ..Frame::default()
                        }
                    }
                }
            }
            State::Running { .. } => self.running(now, moved, reduce_motion),
        }
    }

    /// A frame of the effect under way.
    fn running(&mut self, now: Instant, moved: bool, reduce_motion: bool) -> Frame {
        let State::Running {
            script,
            start,
            site,
            ref mut revealed,
        } = self.state
        else {
            return Frame::default();
        };
        let t = now.duration_since(start).as_secs_f32();
        let reveal = !*revealed && (moved || t >= script.reveal_at());
        *revealed |= reveal;
        let hide_own = !*revealed;
        if t >= script.length() {
            self.state = State::Idle;
            return Frame {
                reveal,
                ..Frame::default()
            };
        }
        Frame {
            hide_own,
            reveal,
            show: Some(script.show(&site, t)),
            shake: if reduce_motion { None } else { script.shake(t) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scene for the tests: where we stand, and whether a roof is over it.
    pub(super) struct Scene {
        pub site: Option<Site>,
        pub roof: bool,
    }

    impl Probe for Scene {
        fn site(&self) -> Option<Site> {
            self.site
        }
        fn roofed(&self, _: Vec3, _: Vec3) -> bool {
            self.roof
        }
    }

    pub(super) fn open() -> Scene {
        Scene {
            site: Some(Site {
                landing: Vec3::new(128.0, 128.0, 22.0),
                from: Vec3::X,
                ground_gap: Some(0.05),
            }),
            roof: false,
        }
    }

    /// A scene the frame must not ask (still covered, or running).
    struct Unasked;

    impl Probe for Unasked {
        fn site(&self) -> Option<Site> {
            panic!("the scene is asked only when the effect is placed")
        }
        fn roofed(&self, _: Vec3, _: Vec3) -> bool {
            panic!("the scene is asked only when the effect is placed")
        }
    }

    /// An effect of a second and a half that fits anywhere: the lifecycle
    /// does not depend on the drop pod.
    struct Blink;

    impl Script for Blink {
        fn fits(&self, _: &Site, _: &dyn Probe) -> bool {
            true
        }
        fn reveal_at(&self) -> f32 {
            0.5
        }
        fn length(&self) -> f32 {
            1.5
        }
        fn show(&self, site: &Site, t: f32) -> Show {
            Show::DropPod(drop_pod::frame(site, t))
        }
    }

    fn pod() -> Effect {
        Effect::named(drop_pod::ID).expect("the drop pod is listed")
    }

    fn at(t0: Instant, seconds: f32) -> Instant {
        t0 + Duration::from_secs_f32(seconds)
    }

    fn started(script: &'static dyn Script, t0: Instant) -> Arrival {
        let mut a = Arrival {
            state: State::Waiting { script, since: t0 },
        };
        let f = a.tick(t0 + LAND_WAIT, false, false, false, &open());
        assert!(f.hide_own && f.show.is_some());
        a
    }

    #[test]
    fn the_setting_is_none_by_default_and_the_variable_reads_its_names() {
        let pod = Effect::named(drop_pod::ID).expect("the drop pod is listed");
        assert_eq!(Effect::default(), Effect::NONE);
        assert_eq!(Effect::parse(Some("drop-pod")), Some(pod));
        assert_eq!(Effect::parse(Some(" Pod ")), Some(pod));
        assert_eq!(Effect::parse(Some("DropPod")), Some(pod));
        assert_eq!(Effect::parse(Some("none")), Some(Effect::NONE));
        assert_eq!(Effect::parse(Some("beam")), None);
        assert_eq!(Effect::parse(None), None);
        assert!(Effect::NONE.script().is_none() && pod.script().is_some());
    }

    #[test]
    fn every_effect_has_its_own_name_and_a_label() {
        let mut ids = std::collections::HashSet::new();
        for e in EFFECTS {
            assert!(e.id != NONE_ID && ids.insert(e.id), "{} named twice", e.id);
            assert_eq!(Effect::named(e.id).map(Effect::id), Some(e.id));
            assert!(!(e.label)().is_empty() && !(e.help)().is_empty(), "{} has no label or help", e.id);
        }
    }

    #[test]
    fn the_setting_is_saved_by_name_and_an_unknown_one_reads_as_none() {
        let pod = Effect::named(drop_pod::ID).expect("the drop pod is listed");
        let saved = serde_json::to_string(&pod).expect("an effect is saved");
        assert_eq!(saved, format!("\"{}\"", drop_pod::ID));
        assert_eq!(serde_json::from_str::<Effect>(&saved).ok(), Some(pod));
        assert_eq!(serde_json::from_str::<Effect>("\"none\"").ok(), Some(Effect::NONE));
        assert_eq!(serde_json::from_str::<Effect>("\"gone\"").ok(), Some(Effect::NONE));
    }

    #[test]
    fn the_effect_comes_from_beyond_the_landing_point_as_the_camera_sees_it() {
        let from = from_direction(Vec3::new(0.0, 0.0, 5.0), Vec3::new(4.0, 0.0, 0.0));
        assert!((from - Vec3::X).length() < 1e-5);
        // right above: any direction, a unit one
        assert!((from_direction(Vec3::new(4.0, 0.0, 9.0), Vec3::new(4.0, 0.0, 0.0)).length() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn nothing_happens_without_an_effect() {
        let t0 = Instant::now();
        let mut a = Arrival::default();
        a.teleported(Effect::NONE, t0);
        assert!(a.idle());
        assert_eq!(a.tick(t0, false, false, false, &Unasked), Frame::default());
    }

    #[test]
    fn our_avatar_hides_behind_the_screen_and_shows_at_the_scripts_moment() {
        let t0 = Instant::now();
        let mut a = Arrival::default();
        a.teleported(pod(), t0);
        // the screen still covers the world: hidden, the scene not asked
        let f = a.tick(at(t0, 0.5), true, false, false, &Unasked);
        assert!(f.hide_own && !f.reveal && f.show.is_none());
        // it lifts: the effect starts, our avatar still hidden
        let lift = at(t0, 1.0);
        let f = a.tick(lift, false, false, false, &open());
        assert!(f.hide_own && !f.reveal && f.show.is_some());
        let script = &drop_pod::DropPod;
        // shown at its moment, once
        let f = a.tick(at(lift, script.reveal_at() + 0.01), false, false, false, &Unasked);
        assert!(f.reveal && !f.hide_own);
        let f = a.tick(at(lift, script.reveal_at() + 0.1), false, false, false, &Unasked);
        assert!(!f.reveal && !f.hide_own && f.show.is_some());
        // it ends on its own
        let f = a.tick(at(lift, script.length() + 0.01), false, false, false, &Unasked);
        assert!(f.show.is_none() && a.idle());
    }

    #[test]
    fn the_lifecycle_follows_any_script() {
        let t0 = Instant::now();
        let mut a = started(&Blink, t0);
        let start = t0 + LAND_WAIT;
        assert!(a.tick(at(start, 0.4), false, false, false, &Unasked).hide_own);
        assert!(a.tick(at(start, 0.6), false, false, false, &Unasked).reveal);
        assert!(a.tick(at(start, 1.6), false, false, false, &Unasked).show.is_none());
        assert!(a.idle());
    }

    #[test]
    fn the_shake_follows_the_script_and_never_with_reduce_motion() {
        let t0 = Instant::now();
        let mut a = started(&drop_pod::DropPod, t0);
        let impact = at(t0 + LAND_WAIT, drop_pod::FALL + 0.05);
        assert!(a.tick(impact, false, false, false, &Unasked).shake.is_some());
        assert!(a.tick(impact, false, false, true, &Unasked).shake.is_none());
        let mut a = started(&Blink, t0);
        assert!(
            a.tick(at(t0, 0.5), false, false, false, &Unasked).shake.is_none(),
            "none by default"
        );
    }

    #[test]
    fn moving_shows_our_avatar_at_once_and_the_effect_finishes_alone() {
        let t0 = Instant::now();
        let mut a = started(&drop_pod::DropPod, t0);
        let start = t0 + LAND_WAIT;
        let f = a.tick(at(start, 0.3), false, true, false, &Unasked);
        assert!(f.reveal && !f.hide_own && f.show.is_some());
        let f = a.tick(at(start, 0.4), false, true, false, &Unasked);
        assert!(!f.reveal && !f.hide_own && f.show.is_some());
    }

    #[test]
    fn where_it_does_not_fit_or_while_moving_the_line_alone_shows_our_avatar() {
        let t0 = Instant::now();
        let roofed = Scene { roof: true, ..open() };
        let flying = Scene {
            site: open().site.map(|s| Site {
                ground_gap: Some(5.0),
                ..s
            }),
            roof: false,
        };
        let nowhere = Scene { site: None, roof: false };
        for (scene, moved) in [(&roofed, false), (&flying, false), (&nowhere, false), (&open(), true)] {
            let mut a = Arrival::default();
            a.teleported(pod(), t0);
            let f = a.tick(t0 + LAND_WAIT, false, moved, false, scene);
            assert!(f.reveal && !f.hide_own && f.show.is_none(), "{:?} {moved}", scene.site);
            assert!(a.idle());
        }
    }

    #[test]
    fn a_screen_that_never_lifts_does_not_keep_our_avatar_hidden() {
        let t0 = Instant::now();
        let mut a = Arrival::default();
        a.teleported(pod(), t0);
        assert!(a.tick(at(t0, 5.0), true, false, false, &Unasked).hide_own);
        let f = a.tick(t0 + MAX_HIDDEN, true, false, false, &Unasked);
        assert!(f.reveal && !f.hide_own && a.idle());
    }

    #[test]
    fn a_new_teleport_drops_the_running_effect() {
        let t0 = Instant::now();
        let mut a = started(&drop_pod::DropPod, t0);
        a.teleported(pod(), at(t0, 1.0));
        let f = a.tick(at(t0, 1.1), true, false, false, &Unasked);
        assert!(f.hide_own && f.show.is_none());
    }

    #[test]
    fn a_local_teleport_waits_a_moment_for_our_avatar_to_follow() {
        let t0 = Instant::now();
        let mut a = Arrival::default();
        a.teleported(pod(), t0);
        // no screen, but our avatar's object is not there yet: hidden
        let f = a.tick(at(t0, 0.1), false, false, false, &Unasked);
        assert!(f.hide_own && f.show.is_none());
        let f = a.tick(t0 + LAND_WAIT, false, false, false, &open());
        assert!(f.hide_own && f.show.is_some());
    }
}

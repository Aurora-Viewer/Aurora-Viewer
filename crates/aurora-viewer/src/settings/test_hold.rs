//! The user's own settings while the test variables of a launch hold others.
//!
//! A variable such as `AURORA_SHADOWS=0` writes the live settings, so that
//! everything reading them follows, and is for that launch alone: the file
//! keeps the user's values, whatever asks for the save (`Settings::to_saved`).
//! What the variables changed is found by comparing the settings before and
//! after them, so a new variable needs nothing here.
//!
//! A held value found otherwise at a save was changed by the user since and
//! is theirs from then on. A choice that writes several settings (a graphics
//! level, a saved profile, a reset) may write the very value a variable had
//! set: it goes through [`Settings::choose`], which tells it from one left
//! alone.

use super::Settings;
use crate::graphics_presets::saved::{self, Saved};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Options read as a pair: the switch, the value that counts for one
/// position of it alone, and that position. A value changed by hand while it
/// counts makes the switch the user's too: a render scale of 80 % saved with
/// the user's own "Match the display" would be lost at the next launch.
const LINKED: [(&str, &str, bool); 5] = [
    ("shadows", "shadow_quality", true),
    ("render_scale_auto", "render_scale_percent", false),
    ("texture_budget_auto", "texture_budget_mb", false),
    ("fps_cap", "fps_limit", true),
    ("planet_curvature", "planet_radius_km", true),
];

/// A setting in the document: the keys down to it.
type Path = Vec<String>;

/// What was held, and the document of the settings then.
type Before = (BTreeMap<Path, Held>, Value);

/// The saved graphics profile selected.
const PROFILE: &str = "graphics_saved_active";

/// One setting a variable changed; `None` where the document has none (an
/// entry of a map).
#[derive(Debug, Clone, PartialEq)]
struct Held {
    user: Option<Value>,
    applied: Option<Value>,
}

/// The settings the test variables of this launch hold.
#[derive(Debug, Default)]
pub struct TestHold {
    // (a save has the settings shared, and learns there what the user changed)
    held: Mutex<BTreeMap<Path, Held>>,
    /// The last answer of [`Settings::own_profile`], asked every frame while
    /// Preferences shows it; none once a setting held is let go of.
    profile: Mutex<Option<(ProfileFrom, Saved)>>,
}

/// All that [`Settings::own_profile`] is worked out from, beside what is held.
#[derive(Debug, PartialEq)]
struct ProfileFrom {
    live: Saved,
    // (`live` shows the user's where Autotune holds these two)
    drawn: (f32, u32),
    photo: Option<crate::snapshot::quality::Held>,
    steps: Option<super::draw_stepping::Stepping>,
    tuned: Option<super::autotune::Hold>,
    selected: Option<(String, Saved)>,
}

impl ProfileFrom {
    fn read(s: &Settings) -> Self {
        Self {
            live: Saved::read(s),
            drawn: (s.draw_distance, s.max_avatars),
            photo: s.photo_held.clone(),
            steps: s.draw_stepping,
            tuned: s.autotune_hold,
            selected: saved::selected(s).map(|name| (name.to_owned(), s.graphics_saved[name].clone())),
        }
    }
}

impl Clone for TestHold {
    /// A copy of its own: what is tried on a copy of the settings changes
    /// nothing of theirs.
    fn clone(&self) -> Self {
        Self {
            held: Mutex::new(self.lock().clone()),
            profile: Mutex::default(),
        }
    }
}

/// The settings as a document, without what the viewer holds for a while (a
/// photo's quality, the draw distance steps, Autotune): none of it is a
/// change by hand.
fn document(s: &Settings) -> Option<Value> {
    #[cfg(test)]
    tests::DOCUMENTS.set(tests::DOCUMENTS.get() + 1);
    serde_json::to_value(at_rest(s))
        .map_err(|e| log::warn!("test variables: the settings cannot be read ({e})"))
        .ok()
}

fn at_rest(s: &Settings) -> Cow<'_, Settings> {
    if s.photo_held.is_none() && s.draw_stepping.is_none() && s.autotune_hold.is_none() {
        return Cow::Borrowed(s);
    }
    let mut copy = s.clone();
    copy.end_passing_holds();
    Cow::Owned(copy)
}

fn at<'a>(document: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(document, |value, key| value.get(key))
}

fn put(document: &mut Value, path: &[String], value: Option<Value>) {
    let Some((last, parents)) = path.split_last() else { return };
    let parent = parents.iter().try_fold(document, |value, key| value.get_mut(key));
    let Some(Value::Object(parent)) = parent else { return };
    match value {
        Some(value) => parent.insert(last.clone(), value),
        None => parent.remove(last),
    };
}

/// What differs between the user's document and the one the variables made.
/// A list is one value.
fn differences(user: &Value, applied: &Value, path: &mut Path, out: &mut BTreeMap<Path, Held>) {
    let (Value::Object(user), Value::Object(applied)) = (user, applied) else {
        return;
    };
    for key in user.keys().chain(applied.keys().filter(|key| !user.contains_key(*key))) {
        let (mine, theirs) = (user.get(key), applied.get(key));
        if mine == theirs {
            continue;
        }
        path.push(key.clone());
        if let (Some(mine @ Value::Object(_)), Some(theirs @ Value::Object(_))) = (mine, theirs) {
            differences(mine, theirs, path, out);
        } else {
            let held = Held {
                user: mine.cloned(),
                applied: theirs.cloned(),
            };
            out.insert(path.clone(), held);
        }
        path.pop();
    }
}

/// Lets go of the settings `theirs` says are the user's, and of the switch
/// that goes with them where `live`, the settings as they are, has it in the
/// position they count for.
fn release(held: &mut BTreeMap<Path, Held>, live: &Value, theirs: impl Fn(&Path, &Held) -> bool) {
    let mut gone: Vec<Path> = held
        .iter()
        .filter(|(path, h)| theirs(path, h))
        .map(|(path, _)| path.clone())
        .collect();
    for (switch, value, counts) in LINKED {
        if live.get(switch) == Some(&Value::Bool(counts)) && gone.iter().any(|path| path.as_slice() == [value]) {
            gone.push(vec![switch.to_owned()]);
        }
    }
    for path in gone {
        held.remove(&path);
    }
}

impl TestHold {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<Path, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn last_profile(&self) -> MutexGuard<'_, Option<(ProfileFrom, Saved)>> {
        self.profile.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the variables changed from `user` to `applied`; `None`: nothing.
    fn between(user: &Value, applied: &Value) -> Option<Self> {
        let mut held = BTreeMap::new();
        differences(user, applied, &mut Vec::new(), &mut held);
        for (switch, value, _) in LINKED {
            let path = vec![value.to_owned()];
            if held.contains_key(&vec![switch.to_owned()]) && !held.contains_key(&path) {
                // the user's already, watched for a change by hand
                let (user, applied) = (at(user, &path).cloned(), at(applied, &path).cloned());
                held.insert(path, Held { user, applied });
            }
        }
        (!held.is_empty()).then(|| Self {
            held: Mutex::new(held),
            profile: Mutex::default(),
        })
    }

    /// Marks the profile the variables selected in `s` as theirs, the demo's
    /// (`saved::demo`), and watches each setting where another variable gave
    /// another value than the profile's: also one that is the user's own.
    /// `before`: what was held already and the settings as they were, where
    /// the variables are applied again; what was changed by hand until then
    /// stays the user's.
    fn watch_profile(&self, s: &Settings, user: &Value, applied: &Value, before: Option<&Before>) {
        let Some(name) = saved::selected(s) else { return };
        let theirs = [vec![PROFILE.to_owned()], vec!["graphics_saved".to_owned(), name.to_owned()]];
        let now = |path: &Path| before.is_none_or(|(_, live)| at(live, path) != at(applied, path));
        let held_before = |path: &Path| before.is_some_and(|(held, _)| held.contains_key(path));
        // selected by these variables, or by the ones before
        let new = theirs.iter().any(now) && theirs.iter().any(|path| at(user, path) != at(applied, path));
        if !new && !held_before(&theirs[0]) {
            return;
        }
        let Some(profile) = with_profile(s, name) else { return };
        let mut watched = BTreeMap::new();
        differences(&profile, applied, &mut Vec::new(), &mut watched);
        let mut held = self.lock();
        for path in watched
            .into_keys()
            .filter(|path| new || now(path) || held_before(path))
            .chain([vec![PROFILE.to_owned()]])
        {
            let (user, applied) = (at(user, &path).cloned(), at(applied, &path).cloned());
            held.entry(path).or_insert(Held { user, applied });
        }
    }

    /// Lets go of what the user changed since, `live` being the settings as
    /// they are.
    fn learn(&self, live: &Value) {
        let mut held = self.lock();
        let before = held.len();
        release(&mut held, live, |path, h| at(live, path) != h.applied.as_ref());
        if held.len() != before {
            *self.last_profile() = None;
        }
    }

    /// The user's values put in `live`, the document of the settings as they
    /// are; one the user changed since stays, for good.
    fn give_back(&self, live: &mut Value) {
        self.learn(live);
        for (path, h) in self.lock().iter() {
            put(live, path, h.user.clone());
        }
    }

    /// The setting named by `key` was explicitly chosen in `s`,
    /// before the bounds of `Settings::sanitized` applied to all of
    /// them, which gave `bounded`: a variable's value brought within them
    /// (`AURORA_MAX_AVATARS=300`) is not one the user changed.
    pub(super) fn chosen(&self, key: &str, s: &Settings, bounded: &Settings) {
        let (Some(live), Some(bounded)) = (document(s), document(bounded)) else {
            return;
        };
        self.learn(&live);
        let mut held = self.lock();
        release(&mut held, &live, |path, _| path.iter().map(String::as_str).eq(key.split('.')));
        for (path, h) in held.iter_mut() {
            h.applied = at(&bounded, path).cloned();
        }
        *self.last_profile() = None;
    }

    /// Learn earlier manual edits before applying a selective import.
    /// Unlike a direct edit, importing a value never chooses its linked
    /// switch. Keep watching the value for a later manual edit.
    pub(super) fn imported(&self, keys: &[&str], before: &Settings, after: &Settings) {
        let (Some(before), Some(after)) = (document(before), document(after)) else {
            return;
        };
        self.learn(&before);
        let mut held = self.lock();
        held.retain(|path, h| {
            h.applied = at(&after, path).cloned();
            if !keys.iter().any(|key| path.iter().map(String::as_str).eq(key.split('.'))) {
                return true;
            }
            if LINKED.iter().any(|&(_, value, _)| path.as_slice() == [value]) {
                h.user.clone_from(&h.applied);
                return true;
            }
            false
        });
        *self.last_profile() = None;
    }

    /// The user's values put in `copy`, a copy of the live settings about to
    /// be written.
    pub(super) fn restore(&self, copy: &mut Settings) {
        if let Some(own) = self.own(copy) {
            *copy = own;
        }
    }

    /// `s` with the user's values.
    fn own(&self, s: &Settings) -> Option<Settings> {
        if self.lock().is_empty() {
            return None;
        }
        let mut document = document(s)?;
        self.give_back(&mut document);
        let mut own: Settings = serde_json::from_value(document)
            .map_err(|e| log::warn!("test variables: the user's settings cannot be given back ({e})"))
            .ok()?;
        own.keep_session(s);
        // (given back in the document already)
        (own.photo_held, own.draw_stepping, own.autotune_hold) = (None, None, None);
        own.test_hold = None;
        Some(own)
    }

    /// [`Settings::own_profile`], worked out.
    fn profile(&self, s: &Settings) -> Option<Saved> {
        let mut own = document(s)?;
        self.learn(&own);
        let demos = self.lock().contains_key([PROFILE.to_owned()].as_slice());
        // (before the lock below: it copies the settings, and with them this)
        let demo = match saved::selected(s) {
            Some(name) if demos => Some(with_profile(s, name)?),
            _ => None,
        };
        let held = self.lock();
        for (path, h) in held.iter() {
            let value = demo.as_ref().map_or(h.user.as_ref(), |demo| at(demo, path));
            put(&mut own, path, value.cloned());
        }
        serde_json::from_value(own)
            .map_err(|e| log::warn!("test variables: the user's graphics cannot be given back ({e})"))
            .ok()
            .map(|own| Saved::capture(&own))
    }
}

/// The document of `s` with the values of its saved profile `name`.
fn with_profile(s: &Settings, name: &str) -> Option<Value> {
    let mut s = at_rest(s).into_owned();
    s.graphics_saved.get(name).cloned()?.write(&mut s);
    document(&s)
}

/// Whether this launch was given any variable of the viewer: without one
/// there is nothing to compare.
fn test_launch() -> bool {
    static GIVEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GIVEN.get_or_init(|| std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("AURORA_")))
}

impl Settings {
    /// Runs `overrides`, the test variables' writes, for this launch alone:
    /// the file keeps the user's own values. Nothing more than `overrides`
    /// in a launch without variables.
    pub(crate) fn for_this_launch(&mut self, overrides: impl FnOnce(&mut Settings)) {
        if test_launch() {
            self.hold_over(overrides);
        } else {
            overrides(self);
        }
    }

    /// `for_this_launch`, whatever variables there are.
    pub(crate) fn hold_over(&mut self, overrides: impl FnOnce(&mut Settings)) {
        let mut before = None;
        let user = document(self).map(|mut user| {
            // (asked again, for a new profile's level: what is held already
            // is not the user's)
            if let Some(hold) = &self.test_hold {
                let live = user.clone();
                hold.give_back(&mut user);
                before = Some((hold.lock().clone(), live));
            }
            user
        });
        overrides(self);
        if let (Some(user), Some(applied)) = (user, document(self)) {
            self.test_hold = TestHold::between(&user, &applied);
            if let Some(hold) = &self.test_hold {
                hold.watch_profile(self, &user, &applied, before.as_ref());
            }
        }
    }

    /// Makes a `choice` of the user that writes several settings: each one it
    /// writes is theirs, also where a test variable had set that very value.
    /// Found on a copy with the user's own values, where writing it shows.
    pub(crate) fn choose(&mut self, mut choice: impl FnMut(&mut Settings)) {
        let Some(hold) = self.test_hold.take() else {
            choice(self);
            return;
        };
        let own = hold.own(self).and_then(|mut own| {
            let before = document(&own)?;
            choice(&mut own);
            Some((before, document(&own)?))
        });
        choice(self);
        if let (Some((before, after)), Some(live)) = (own, document(self)) {
            release(&mut hold.lock(), &live, |path, _| at(&before, path) != at(&after, path));
            *hold.last_profile() = None;
        }
        self.test_hold = Some(hold);
    }

    /// The settings with the user's own values, as the file has them, where
    /// the live ones are a test variable's: for what keeps settings somewhere
    /// else than in the file.
    pub(crate) fn own(&self) -> Cow<'_, Settings> {
        if self.test_hold.is_some() {
            Cow::Owned(self.to_saved())
        } else {
            Cow::Borrowed(self)
        }
    }

    /// What Save writes to the graphics profile selected: the live values,
    /// but where a test variable still holds one, the user's own; in a
    /// profile the demo made and selected, the one that profile has. Worked
    /// out again only once something it depends on changed.
    pub(crate) fn own_profile(&self) -> Saved {
        let Some(hold) = &self.test_hold else {
            return Saved::capture(self);
        };
        let from = ProfileFrom::read(self);
        if let Some((last, saved)) = &*hold.last_profile()
            && *last == from
        {
            return saved.clone();
        }
        let saved = hold.profile(self).unwrap_or_else(|| Saved::capture(self));
        *hold.last_profile() = Some((from, saved.clone()));
        saved
    }
}

#[cfg(test)]
#[path = "test_hold/tests.rs"]
mod tests;

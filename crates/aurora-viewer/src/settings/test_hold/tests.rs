use super::*;
use crate::graphics_presets::{Preset, saved};
use serde_json::json;

thread_local! {
    /// How many times the settings were read into a document.
    pub(super) static DOCUMENTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// What the file would hold, read back as at the next launch.
fn next_launch(s: &Settings) -> Settings {
    serde_json::from_value(serde_json::to_value(s.to_saved()).expect("saved")).expect("read back")
}

fn same(a: &Settings, b: &Settings) -> bool {
    document(a) == document(b)
}

/// The user's own settings of these tests.
fn mine() -> Settings {
    Settings {
        antialiasing: 6,
        shadow_quality: 2,
        shadows: true,
        local_light_count: 48,
        render_scale_auto: true,
        render_scale_percent: 100,
        texture_budget_auto: true,
        texture_budget_mb: 1536,
        hdr_emissive: true,
        ..Default::default()
    }
}

/// `AURORA_AA=1 AURORA_SHADOWS=0 AURORA_LOCAL_LIGHTS=4 AURORA_RENDER_SCALE=60
/// AURORA_TEXTURE_BUDGET_MB=512 AURORA_HDR=0`.
fn variables(s: &mut Settings) {
    s.antialiasing = 1;
    s.shadow_quality = 0;
    s.shadows = false;
    s.local_light_count = 4;
    s.render_scale_auto = false;
    s.render_scale_percent = 60;
    s.texture_budget_auto = false;
    s.texture_budget_mb = 512;
    s.hdr_emissive = false;
}

fn launched() -> Settings {
    let mut s = mine();
    s.hold_over(variables);
    s
}

#[test]
fn the_viewer_runs_with_the_variables_and_the_file_keeps_the_users_settings() {
    let s = launched();
    assert_eq!((s.antialiasing, s.shadow_quality, s.shadows, s.local_light_count), (1, 0, false, 4));
    assert_eq!((s.render_scale_auto, s.render_scale_percent, s.texture_budget_mb), (false, 60, 512));
    assert!(same(&next_launch(&s), &mine()));
    // asked again, by whatever saves next
    assert!(same(&next_launch(&s), &mine()));
    assert_eq!(s.antialiasing, 1, "a save leaves the live settings alone");
}

/// Every setting there is, changed by a variable: found without a list.
#[test]
fn a_demo_override_of_the_linkset_stretch_setting_stays_out_of_the_file() {
    let mut s = mine();
    s.hold_over(|s| s.build.stretch_linksets = true);
    assert!(s.build.stretch_linksets, "the demo runs with the setting on");
    assert!(!s.to_saved().build.stretch_linksets, "the file keeps the user's value");
    assert!(!next_launch(&s).build.stretch_linksets);
}

#[test]
fn any_setting_a_variable_changes_is_held() {
    let own = document(&mine()).expect("document");
    let all = own.as_object().expect("an object");
    let mut tried = 0;
    for (key, value) in all {
        let other = match value {
            Value::Bool(on) => json!(!on),
            Value::Number(n) if n.is_u64() => json!(n.as_u64().map_or(1, |n| if n == 0 { 1 } else { n - 1 })),
            Value::Number(n) => json!(n.as_f64().unwrap_or_default() * 0.5 + 0.125),
            _ => continue,
        };
        let mut changed = own.clone();
        changed[key] = other;
        let Ok(changed) = serde_json::from_value::<Settings>(changed) else {
            continue;
        };
        let mut s = mine();
        s.hold_over(|s| *s = changed.clone());
        assert!(same(&next_launch(&s), &mine()), "{key} reached the file");
        tried += 1;
    }
    assert!(tried > 200, "only {tried} settings tried");
}

#[test]
fn nothing_is_held_when_the_variables_change_nothing() {
    let mut s = mine();
    s.hold_over(|s| s.antialiasing = 6);
    assert!(s.test_hold.is_none());
    s.antialiasing = 3;
    assert_eq!(next_launch(&s).antialiasing, 3);
}

#[test]
fn a_change_by_hand_is_saved_and_the_other_values_stay_the_users() {
    let mut s = launched();
    s.local_light_count = 20;
    s.draw_distance = 77.0;
    let file = next_launch(&s);
    assert_eq!((file.local_light_count, file.draw_distance), (20, 77.0));
    assert_eq!((file.antialiasing, file.shadow_quality), (6, 2));
    // then back to the very value of the variable: theirs all the same
    s.local_light_count = 4;
    assert_eq!(next_launch(&s).local_light_count, 4);
}

/// The value behind a switch changed by hand: with the user's own switch the
/// next launch would not use it.
#[test]
fn a_switch_goes_with_the_value_changed_by_hand() {
    let mut s = launched();
    s.render_scale_percent = 80;
    s.texture_budget_mb = 2048;
    let file = next_launch(&s);
    assert_eq!((file.render_scale_auto, file.render_scale_percent), (false, 80));
    assert_eq!((file.texture_budget_auto, file.texture_budget_mb), (false, 2048));
    // the switch alone: the value stays the user's
    let mut s = launched();
    s.texture_budget_auto = true;
    let file = next_launch(&s);
    assert_eq!((file.texture_budget_auto, file.texture_budget_mb), (true, 1536));
    // shadows off for the user, on with the variable, another quality chosen
    let mut s = Settings {
        shadows: false,
        shadow_quality: 0,
        ..mine()
    };
    s.hold_over(|s| (s.shadows, s.shadow_quality) = (true, 3));
    s.shadow_quality = 2;
    let file = next_launch(&s);
    assert_eq!((file.shadows, file.shadow_quality), (true, 2));
    // the variable's value was the user's already: only the switch differs
    let mut s = Settings {
        render_scale_percent: 60,
        ..mine()
    };
    s.hold_over(|s| (s.render_scale_auto, s.render_scale_percent) = (false, 60));
    assert_eq!(next_launch(&s).render_scale_percent, 60);
    s.render_scale_percent = 80;
    let file = next_launch(&s);
    assert_eq!((file.render_scale_auto, file.render_scale_percent), (false, 80));
}

/// A level chosen by hand is saved whole, where it writes a variable's very
/// value too; what it does not write stays the user's.
#[test]
fn a_graphics_level_chosen_by_hand_is_saved_whole() {
    for level in Preset::ALL {
        let mut chosen = mine();
        level.apply(&mut chosen);
        // the variables give what the level writes, and one setting more
        let mut s = mine();
        s.hold_over(|s| {
            level.apply(s);
            s.fps_limit = 30;
        });
        assert!(same(&next_launch(&s), &mine()), "{level:?} from a variable");
        level.apply(&mut s);
        assert_eq!(s.fps_limit, 30);
        assert!(same(&next_launch(&s), &chosen), "{level:?} chosen by hand");
    }
}

#[test]
fn a_saved_profile_chosen_by_hand_is_saved_whole() {
    let mut s = mine();
    let mut low = mine();
    variables(&mut low);
    s.graphics_saved.insert("Mine".into(), saved::Saved::capture(&low));
    let mut chosen = s.clone();
    assert!(saved::select(&mut chosen, "Mine"));
    s.hold_over(variables);
    assert!(saved::select(&mut s, "Mine"));
    assert!(same(&next_launch(&s), &chosen));
}

/// What is kept aside from the settings holds the user's values too.
#[test]
fn a_saved_profile_takes_the_users_own_values() {
    let mut s = mine();
    s.graphics_saved.insert("Mine".into(), saved::Saved::capture(&Settings::default()));
    s.graphics_saved_active = Some("Mine".into());
    s.hold_over(variables);
    s.local_light_count = 20;
    assert!(saved::save_selected(&mut s));
    let mut own = mine();
    own.local_light_count = 20;
    assert!(s.graphics_saved["Mine"] == saved::Saved::capture(&own));
    assert!(next_launch(&s).graphics_saved["Mine"] == saved::Saved::capture(&own));
}

#[test]
fn profiles_a_demo_adds_never_reach_the_file() {
    let mut s = mine();
    s.graphics_saved.insert("Mine".into(), saved::Saved::capture(&s));
    let own = s.clone();
    s.hold_over(saved::demo);
    assert!(s.graphics_saved.len() > 1 && s.graphics_saved_active.is_some());
    assert!(same(&next_launch(&s), &own));
}

/// Debug Settings: one setting set by its name.
#[test]
fn debug_settings_choose_a_setting_by_its_name() {
    use super::super::registry;
    let mut s = launched();
    s.save_blocked = true;
    registry::set(&mut s, "antialiasing", json!(1)).expect("set");
    let file = next_launch(&s);
    assert_eq!(file.antialiasing, 1, "chosen, though the variable had set it");
    assert_eq!(file.local_light_count, 48, "the others stay held");
    assert!(s.save_blocked, "a file that could not be read is still not written over");
    registry::set(&mut s, "texture_budget_mb", json!(512)).expect("set");
    let file = next_launch(&s);
    assert_eq!((file.texture_budget_auto, file.texture_budget_mb), (false, 512));
}

/// The list shows the user's "on" while the variable has the switch off: the
/// value changed there goes with it, not with the variable's.
#[test]
fn debug_settings_never_choose_a_variables_switch() {
    use super::super::registry;
    let mut s = launched();
    registry::set(&mut s, "shadow_quality", json!(3)).expect("set");
    let file = next_launch(&s);
    assert_eq!((file.shadows, file.shadow_quality), (true, 3));
}

/// A variable may give more than the settings' own bounds, which a change in
/// Debug Settings applies to all of them.
#[test]
fn a_variable_past_the_bounds_stays_held_through_debug_settings() {
    let mut s = mine();
    s.hold_over(|s| s.max_avatars = 300);
    super::super::registry::set(&mut s, "antialiasing", json!(3)).expect("set");
    assert!(s.max_avatars < 300);
    let file = next_launch(&s);
    assert_eq!((file.max_avatars, file.antialiasing), (mine().max_avatars, 3));
}

#[test]
fn a_backup_restored_is_saved_and_this_pcs_window_stays_held() {
    let mut other = Settings {
        window_maximized: false,
        ..mine()
    };
    other.antialiasing = 1;
    other.local_light_count = 12;
    let backup = super::super::backup::Backup::new(&other, None);
    let mut s = Settings {
        window_maximized: true,
        ..mine()
    };
    s.hold_over(|s| {
        variables(s);
        s.window_maximized = false;
    });
    assert!(backup.restore_settings(&mut s));
    let file = next_launch(&s);
    // (the first is the variable's value too)
    assert_eq!((file.antialiasing, file.local_light_count, file.shadow_quality), (1, 12, 2));
    assert!(file.window_maximized);
}

/// "Reset" of a page of Preferences, a variable having set the default.
#[test]
fn a_page_reset_by_hand_is_saved() {
    use crate::ui::options::{Page, reset_page_settings};
    let default = Settings::default();
    let own = Settings {
        antialiasing: 3,
        local_light_count: 20,
        ..Default::default()
    };
    let mut s = own.clone();
    s.hold_over(|s| {
        s.antialiasing = default.antialiasing;
        s.local_light_count = 4;
    });
    assert_eq!(next_launch(&s).antialiasing, 3);
    reset_page_settings(Page::Graphics, &mut s);
    let file = next_launch(&s);
    assert_eq!(
        (file.antialiasing, file.local_light_count),
        (default.antialiasing, default.local_light_count)
    );
}

/// A look chosen by hand after a variable gave it.
#[test]
fn a_look_chosen_by_hand_is_saved_whole() {
    use crate::ui::options::{Look, set_look};
    let mut own = mine();
    set_look(&mut own, Look::Aurora);
    let mut s = own.clone();
    s.hold_over(|s| set_look(s, Look::Legacy));
    assert!(same(&next_launch(&s), &own));
    set_look(&mut own, Look::Legacy);
    set_look(&mut s, Look::Legacy);
    assert!(same(&next_launch(&s), &own));
}

/// The list there shows what the file holds, and what it shows can be chosen.
#[test]
fn debug_settings_choose_the_users_own_value() {
    let mut s = launched();
    super::super::registry::set(&mut s, "antialiasing", json!(6)).expect("set");
    assert_eq!((s.antialiasing, next_launch(&s).antialiasing), (6, 6));
}

#[test]
fn a_reset_is_saved_and_what_it_keeps_stays_held() {
    let default = Settings::default();
    let mut s = Settings {
        window_maximized: true,
        ..mine()
    };
    s.hold_over(|s| {
        // one at the default, one not, and one the reset keeps
        s.local_light_count = default.local_light_count;
        s.antialiasing = 1;
        s.window_maximized = false;
    });
    s.reset_keeping_account_holding(None);
    let file = next_launch(&s);
    assert_eq!(file.local_light_count, default.local_light_count);
    assert_eq!(file.antialiasing, default.antialiasing);
    assert!(file.window_maximized && !s.window_maximized);
}

/// A new profile: the level of the graphics card is the user's, the
/// variables apply over it again (`first_graphics_level`).
#[test]
fn a_new_profile_keeps_the_level_of_its_graphics_card() {
    for level in Preset::ALL {
        let mut own = Settings::default();
        level.apply(&mut own);
        let mut s = Settings::default();
        s.hold_over(variables);
        level.apply(&mut s);
        s.hold_over(variables);
        assert_eq!((s.antialiasing, s.local_light_count, s.shadows), (1, 4, false), "{level:?}");
        assert!(same(&next_launch(&s), &own), "{level:?}");
    }
}

/// A GPU recovery keeps the settings in memory: a change made before it is
/// still the user's, the rest still held, on the copies made since too.
#[test]
fn a_copy_holds_the_same_and_lets_go_alone() {
    let s = launched();
    let mut copy = s.clone();
    Preset::Potato.apply(&mut copy);
    copy.antialiasing = 3;
    assert_eq!(next_launch(&copy).antialiasing, 3);
    assert!(same(&next_launch(&s), &mine()), "tried on a copy: nothing chosen");
}

/// The photo quality, the draw distance steps and Autotune hold the live
/// values over a variable's: the file still has the user's.
#[test]
fn the_other_holds_give_back_the_users_values() {
    let mut s = Settings {
        draw_distance: 200.0,
        max_avatars: 30,
        ..mine()
    };
    let own = s.clone();
    s.hold_over(|s| {
        variables(s);
        s.draw_distance = 128.0;
        s.max_avatars = 12;
    });
    let mut stepped = s.clone();
    let (steps, first) = super::super::draw_stepping::start(None, 128.0, std::time::Duration::from_secs(20), std::time::Instant::now());
    stepped.draw_stepping = Some(steps);
    stepped.draw_distance = first;
    assert!(same(&next_launch(&stepped), &own), "draw distance steps");
    choices_leave_the_rest_held(&stepped, &own, "draw distance steps");

    let mut tuned = s.clone();
    tuned.autotune_hold = Some(super::super::autotune::Hold::new(&tuned));
    let mut hold = tuned.autotune_hold.take().expect("held");
    let mut to = hold.user(&tuned);
    (to.draw_distance, to.max_avatars) = (64.0, 5);
    hold.write(&mut tuned, to);
    tuned.autotune_hold = Some(hold);
    assert_ne!(tuned.draw_distance, 128.0);
    assert!(same(&next_launch(&tuned), &own), "Autotune");
    choices_leave_the_rest_held(&tuned, &own, "Autotune");

    let mut photo = s.clone();
    photo.photo_held = Some(crate::snapshot::quality::boost(&mut photo));
    assert_ne!(photo.shadow_quality, 0);
    assert!(same(&next_launch(&photo), &own), "photo quality");
    choices_leave_the_rest_held(&photo, &own, "photo quality");
}

/// While another hold has the settings, a change of one of them, a choice of
/// several and a variable applied again leave the variables' others held.
fn choices_leave_the_rest_held(held: &Settings, own: &Settings, what: &str) {
    let mut expected = own.clone();
    expected.show_people = !own.show_people;
    let mut s = held.clone();
    super::super::registry::set(&mut s, "show_people", json!(expected.show_people)).expect("set");
    assert!(same(&next_launch(&s), &expected), "{what}: Debug Settings");
    let mut s = held.clone();
    s.choose(|s| s.show_people = expected.show_people);
    assert!(same(&next_launch(&s), &expected), "{what}: a choice");
    let mut s = held.clone();
    s.hold_over(|s| s.vsync = !s.vsync);
    assert!(same(&next_launch(&s), own), "{what}: a variable applied again");
}

/// The settings a statement or a function gives a value, from its source.
fn written(source: &str) -> Vec<&str> {
    let mut out: Vec<&str> = source
        .match_indices("settings.")
        .filter_map(|(at, start)| {
            let rest = &source[at + start.len()..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))?;
            rest[end..].trim_start().strip_prefix('=').filter(|after| !after.starts_with('='))?;
            Some(&rest[..end])
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn body<'a>(source: &'a str, name: &str) -> &'a str {
    let source = &source[source.find(name).unwrap_or_else(|| panic!("{name} not found"))..];
    let source = &source[source.find("{\n").expect("its start")..];
    &source[..source.find("\n}").expect("its end")]
}

/// A variable that writes several settings must have them in `LINKED`, or
/// one of them changed by hand is saved without the other.
#[test]
fn the_settings_one_variable_writes_together_are_linked() {
    // settings that stand on their own beside the pair, and the ones never saved
    const ALONE: [&str; 3] = ["draw_distance", "draw_stepping", "soft_shadows"];
    let app = include_str!("../../app.rs").replace("\r\n", "\n");
    let overrides = body(&app, "fn apply_test_overrides(");
    // a statement of the function starts at its own depth
    let mut units: Vec<&str> = Vec::new();
    let mut from = 0;
    for (at, _) in overrides.match_indices("\n    }\n") {
        units.push(&overrides[from..at]);
        from = at;
    }
    assert!(units.len() > 15, "the statements were not found");
    let horizon = include_str!("../../demo_horizon.rs").replace("\r\n", "\n");
    let far_terrain = include_str!("../../demo_far_terrain.rs").replace("\r\n", "\n");
    units.extend([
        body(&app, "fn shadow_overrides("),
        body(&app, "fn apply_test_fps_limit("),
        body(&horizon, "pub fn apply("),
        body(&far_terrain, "pub fn apply("),
    ]);
    let mut pairs = 0;
    for unit in units {
        let names: Vec<&str> = written(unit).into_iter().filter(|name| !ALONE.contains(name)).collect();
        if names.len() < 2 {
            continue;
        }
        let linked = LINKED.iter().any(|(switch, value, _)| {
            let mut pair = [*switch, *value];
            pair.sort_unstable();
            names == pair
        });
        assert!(linked, "{names:?} are written together: add them to LINKED, or to ALONE here");
        pairs += 1;
    }
    assert_eq!(pairs, 6, "the pairs were not all found");
    // each function given the settings there is one of the above, or a choice
    // of several settings (a level, a look, the demo's profiles)
    let known = [
        "set_look(",
        "horizon::apply(settings",
        "far_terrain::apply(settings",
        "saved::demo(settings",
        "level.apply(settings",
        "apply_test_fps_limit(settings",
        "shadow_overrides(",
    ];
    let given = overrides.matches("(settings").count()
        + overrides.matches("(\n        settings").count()
        + overrides.matches("(\n            settings").count();
    assert_eq!(given, known.len(), "a function writing settings is not looked at here");
    for name in known {
        assert!(overrides.contains(name), "{name} not found");
    }
}

/// Without a variable nothing is read, written or compared.
#[test]
fn a_launch_without_variables_only_runs_the_overrides() {
    let mut s = mine();
    if !test_launch() {
        s.for_this_launch(variables);
        assert!(s.test_hold.is_none());
        assert_eq!(next_launch(&s).antialiasing, 1, "as written");
    }
    assert!(matches!(mine().own(), std::borrow::Cow::Borrowed(_)));
}

/// Preferences asks for the profile's mark every frame.
#[test]
fn the_mark_of_a_profile_is_worked_out_again_only_after_a_change() {
    let mut s = mine();
    s.graphics_saved.insert("Mine".into(), saved::Saved::capture(&s));
    s.graphics_saved_active = Some("Mine".into());
    s.hold_over(variables);
    let frames = |s: &Settings| {
        let modified = saved::modified(s);
        let before = DOCUMENTS.get();
        for _ in 0..3 {
            assert_eq!(saved::modified(s), modified);
        }
        assert_eq!(DOCUMENTS.get(), before, "nothing changed since");
        modified
    };
    assert!(!frames(&s));
    s.local_light_count = 20;
    assert!(frames(&s), "changed by hand");
    s.local_light_count = 48;
    assert!(!frames(&s), "and back");
    // the variable's very values, chosen: the live ones stay as they are
    s.local_light_count = 4;
    s.choose(|s| (s.shadows, s.shadow_quality) = (false, 0));
    assert!(frames(&s));
    let mut own = mine();
    (own.shadows, own.shadow_quality, own.local_light_count) = (false, 0, 4);
    assert!(s.own_profile() == saved::Saved::capture(&own));
    assert!(saved::save_selected(&mut s) && !frames(&s), "Save");
    s.graphics_saved.get_mut("Mine").unwrap().quality.antialiasing = 1;
    assert!(frames(&s), "another profile under the name");
}

/// Chosen while the page is open, where nothing drawn with changes.
#[test]
fn the_mark_of_a_profile_follows_a_choice_of_the_variables_very_value() {
    let mut s = mine();
    s.graphics_saved.insert("Mine".into(), saved::Saved::capture(&s));
    s.graphics_saved_active = Some("Mine".into());
    s.hold_over(variables);
    assert!(!saved::modified(&s));
    s.choose(|s| (s.shadows, s.shadow_quality) = (false, 0));
    assert!(saved::modified(&s));
}

/// `AURORA_NOVSYNC` once more after a graphics card recovery, with a change
/// by hand not saved yet.
#[test]
fn a_change_on_a_demos_profile_stays_by_hand_when_the_variables_come_again() {
    let mut s = mine();
    s.hold_over(|s| {
        saved::demo(s);
        (s.shadows, s.shadow_quality) = (false, 0);
    });
    let name = s.graphics_saved_active.clone().expect("the demo's");
    let mut photo = s.graphics_saved[&name].clone();
    s.draw_distance += 32.0;
    photo.quality.draw_distance += 32.0;
    s.hold_over(|s| s.vsync = !s.vsync);
    assert!(saved::modified(&s) && s.own_profile() == photo, "the shadows still the profile's");
    assert!(saved::save_selected(&mut s) && !saved::modified(&s));
    assert!(s.graphics_saved[&name] == photo);
    // a demo's profile the user selects is theirs
    let other = s.graphics_saved.keys().find(|other| **other != name).cloned().expect("another");
    assert!(saved::select(&mut s, &other));
    s.draw_distance += 32.0;
    s.hold_over(|s| s.vsync = !s.vsync);
    assert!(saved::modified(&s) && s.own_profile() == saved::Saved::capture(&s));
}

/// Working it out copies the settings, and with them what is held: never
/// while that is locked.
#[test]
fn the_mark_of_a_demos_profile_never_waits_for_itself() {
    let mut s = mine();
    s.hold_over(saved::demo);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(saved::modified(&s)));
    let modified = rx.recv_timeout(std::time::Duration::from_secs(60));
    assert_eq!(modified, Ok(false), "no answer: locked twice");
}

/// `AURORA_CAPTURE` holds the window before the demo's profile is selected,
/// and `AURORA_NOVSYNC` comes after it: neither changes whose values it has.
#[test]
fn a_demos_profile_keeps_its_values_between_other_variables() {
    let shadows_off = |s: &mut Settings| (s.shadows, s.shadow_quality) = (false, 0);
    let mut own = mine();
    shadows_off(&mut own);
    let mut same_name = own.clone();
    let name = "My photo profile";
    same_name.graphics_saved.insert(name.into(), saved::Saved::capture(&own));
    same_name.graphics_saved_active = Some(name.into());
    for mut s in [own, same_name] {
        s.hold_over(|s| s.window_maximized = !s.window_maximized);
        s.hold_over(|s| {
            saved::demo(s);
            shadows_off(s);
        });
        let mut photo = s.graphics_saved[name].clone();
        assert!(photo.shadows && !saved::modified(&s), "as the demo made it");
        s.draw_distance += 32.0;
        photo.quality.draw_distance += 32.0;
        assert!(saved::modified(&s) && saved::save_selected(&mut s));
        assert!(s.graphics_saved[name] == photo);
        let file = s.to_saved();
        assert!(file.graphics_saved[name] == photo, "the file has the profile Save stored");
        assert!(
            !file.shadows && file.window_maximized == mine().window_maximized,
            "the rest still held"
        );
        s.hold_over(|s| s.vsync = !s.vsync);
        assert!(!saved::modified(&s) && s.own_profile() == photo, "after Save too");
        assert!(s.to_saved().graphics_saved[name] == photo);
    }
}

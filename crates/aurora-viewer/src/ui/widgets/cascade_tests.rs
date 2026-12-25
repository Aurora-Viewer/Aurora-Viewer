// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llui/llfloater.cpp, llui/llfloaterreg.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, later windows of a group
//     opened at the stored size)
//   [Second Life viewer] newview/llviewerfloaterreg.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_profile.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Tests of the stacked windows (`cascade`).

use super::*;
use egui::{Id, Pos2, Rect};

struct Window {
    id: String,
    group: CascadeGroup,
    open: bool,
    /// Closed, and no longer drawn at all (a profile left out of its list).
    gone: bool,
    /// Open, and held off screen by its own rule (`floater_held`).
    held: bool,
    size: Vec2,
    /// The floater's least size and its content's height, when not the
    /// defaults (a line of text).
    least: Option<Vec2>,
    content: f32,
}

#[derive(Default)]
struct Fixture {
    ctx: egui::Context,
    windows: Vec<Window>,
    frame: u64,
    /// "Reset window positions and sizes" pressed in the next frame, in a
    /// window drawn after the others.
    press_reset: bool,
    /// No window's code runs ("UI off", the Director, the photo view).
    interface_off: bool,
}

impl Fixture {
    fn settle(&mut self) {
        self.frames(8);
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame += 1;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0))),
                    time: Some(self.frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    if self.interface_off {
                        floaters_held(ui.ctx());
                        return;
                    }
                    for w in self.windows.iter_mut().filter(|w| !w.gone) {
                        if w.held {
                            floater_held(ui.ctx(), &w.id);
                            continue;
                        }
                        let mut floater = Floater::new(&w.id, &w.id, egui::pos2(100.0, 80.0), w.size)
                            .cascade(w.group)
                            .silent();
                        if let Some(least) = w.least {
                            floater.min_size = least;
                        }
                        let content = w.content;
                        floater.show(ui.ctx(), &crate::theme::Theme::default().palette(), &mut w.open, |ui| {
                            ui.label("Independent document");
                            ui.allocate_space(egui::vec2(10.0, content));
                        });
                    }
                    if std::mem::take(&mut self.press_reset) {
                        reset_windows(ui.ctx());
                    }
                },
            );
            output.textures_delta.clear();
        }
    }

    fn open(&mut self, group: CascadeGroup, size: Vec2) -> usize {
        self.open_with(group, size, None, 0.0)
    }

    fn open_with(&mut self, group: CascadeGroup, size: Vec2, least: Option<Vec2>, content: f32) -> usize {
        let n = self.push(group, size, least, content);
        self.settle();
        n
    }

    fn push(&mut self, group: CascadeGroup, size: Vec2, least: Option<Vec2>, content: f32) -> usize {
        let n = self.windows.len();
        self.windows.push(Window {
            id: format!("cascade_{n}"),
            group,
            open: true,
            gone: false,
            held: false,
            size,
            least,
            content,
        });
        n
    }

    fn rect(&self, n: usize) -> Rect {
        self.ctx
            .memory(|m| m.area_rect(Id::unique(&self.windows[n].id)).expect("visible floater"))
    }

    fn move_to(&mut self, n: usize, pos: Pos2) {
        move_floater(&self.ctx, &self.windows[n].id, pos);
        self.ctx
            .move_to_top(egui::LayerId::new(egui::Order::Middle, Id::unique(&self.windows[n].id)));
        self.settle();
    }
}

fn same(actual: Vec2, expected: Vec2) {
    assert!((actual - expected).length() < 1.0, "{actual:?} != {expected:?}");
}

#[test]
fn cascade_follows_last_created_window_in_its_group_and_keeps_each_size() {
    let mut f = Fixture::default();
    let first = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    let second = f.open(CascadeGroup::Texture, egui::vec2(400.0, 350.0));
    same(f.rect(second).min - f.rect(first).min, Vec2::splat(32.0));
    assert!(f.rect(second).width() > f.rect(first).width() + 90.0);
    // Raising/moving an older instance does not change the registry order.
    f.move_to(first, egui::pos2(420.0, 260.0));
    let older = f.rect(first);
    let last = f.rect(second);
    let third = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    same(f.rect(third).min - last.min, Vec2::splat(32.0));
    assert_eq!(f.rect(first), older);
    assert_eq!(f.rect(second), last);
    f.move_to(third, egui::pos2(300.0, 200.0));
    let fourth = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    same(f.rect(fourth).min - f.rect(third).min, Vec2::splat(32.0));
    // The material group starts from its own default, independent of textures.
    let material = f.open(CascadeGroup::Material, egui::vec2(300.0, 250.0));
    same(f.rect(material).min.to_vec2(), egui::vec2(100.0, 80.0));
}

#[test]
fn cascade_skips_minimized_and_closed_windows_and_preserves_existing_instances() {
    let mut f = Fixture::default();
    let first = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    let second = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    minimize_floater(&f.ctx, &f.windows[second].id);
    f.settle();
    let third = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    same(f.rect(third).min - f.rect(first).min, Vec2::splat(32.0));
    let before = f.rect(third);
    let w = &mut f.windows[third];
    open_floater(&f.ctx, &w.id, &mut w.open);
    f.settle();
    assert_eq!(f.rect(third), before);
    f.windows[third].open = false;
    f.settle();
    let fourth = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
    same(f.rect(fourth).min - f.rect(first).min, Vec2::splat(32.0));
    let w = &mut f.windows[second];
    open_floater(&f.ctx, &w.id, &mut w.open);
    f.settle();
    assert!(!floater_minimized(&f.ctx, &f.windows[second].id));
    same(f.rect(second).min - f.rect(first).min, Vec2::splat(32.0));
}

#[test]
fn cascade_fits_actual_geometry_at_screen_edges_without_periodic_wrap() {
    let mut f = Fixture::default();
    for _ in 0..12 {
        let n = f.open(CascadeGroup::Texture, egui::vec2(300.0, 250.0));
        same(f.rect(n).min.to_vec2(), egui::vec2(100.0, 80.0) + Vec2::splat(n as f32 * 32.0));
    }
    f.move_to(11, egui::pos2(690.0, 540.0));
    let n = f.open(CascadeGroup::Texture, egui::vec2(410.0, 390.0));
    let area = crate::ui::layout::work_area(&f.ctx);
    assert!(
        area.expand(1.0).contains_rect(f.rect(n)),
        "{area:?} does not contain {:?}",
        f.rect(n)
    );
    same(f.rect(n).min.to_vec2(), (area.max - f.rect(n).size()).to_vec2());
}

#[test]
fn cascade_document_groups_remember_primary_geometry_without_size_drift() {
    for group in [
        CascadeGroup::Notecard,
        CascadeGroup::Script,
        CascadeGroup::Animation,
        CascadeGroup::Gesture,
    ] {
        let mut f = Fixture::default();
        let first = f.open(group, egui::vec2(320.0, 260.0));
        place_floater(&f.ctx, &f.windows[first].id, egui::pos2(240.0, 180.0), egui::vec2(380.0, 300.0));
        f.settle();
        let saved = f.rect(first);
        let second = f.open(group, egui::vec2(320.0, 260.0));
        same(f.rect(second).size(), saved.size());
        same(f.rect(second).min - saved.min, Vec2::splat(32.0));
        // A secondary cascaded window must not overwrite the group's saved rect.
        f.move_to(second, egui::pos2(480.0, 360.0));
        f.windows[first].open = false;
        f.windows[second].open = false;
        f.settle();
        for _ in 0..3 {
            let n = f.open(group, egui::vec2(320.0, 260.0));
            same(f.rect(n).size(), saved.size());
            same(f.rect(n).min.to_vec2(), saved.min.to_vec2());
            f.windows[n].open = false;
            f.settle();
        }
    }
}

#[test]
fn a_document_window_reset_alone_takes_its_default_place_and_size() {
    // the title bar's reset of a script or notecard editor moved nothing:
    // its group reopened it at the rect it remembered, its own
    for group in [CascadeGroup::Notecard, CascadeGroup::Script, CascadeGroup::Conversation] {
        let mut f = Fixture::default();
        let n = f.open(group, egui::vec2(320.0, 260.0));
        place_floater(&f.ctx, &f.windows[n].id, egui::pos2(240.0, 180.0), egui::vec2(380.0, 300.0));
        f.settle();
        same(f.rect(n).size(), egui::vec2(380.0, 300.0));
        reset_window(&f.ctx, &f.windows[n].id);
        f.settle();
        same(f.rect(n).min.to_vec2(), egui::vec2(100.0, 80.0));
        same(f.rect(n).size(), egui::vec2(320.0, 260.0));
        // and the group opens its next first window there too
        f.windows[n].open = false;
        f.settle();
        let next = f.open(group, egui::vec2(320.0, 260.0));
        same(f.rect(next).min.to_vec2(), egui::vec2(100.0, 80.0));
    }
}

#[test]
fn cascade_temporarily_hidden_documents_keep_their_positions() {
    let mut f = Fixture::default();
    let first = f.open(CascadeGroup::Script, egui::vec2(320.0, 260.0));
    let second = f.open(CascadeGroup::Script, egui::vec2(320.0, 260.0));
    let before = [f.rect(first), f.rect(second)];
    hide_windows(&f.ctx, true, HideKeep::None);
    f.settle();
    hide_windows(&f.ctx, false, HideKeep::None);
    f.settle();
    assert_eq!([f.rect(first), f.rect(second)], before);
}

/// "UI off", the Director's playback and the full-frame photo view run no
/// window's code: the windows moved before come back where they were, not
/// stacked again, and the next one opened still steps from the last of them.
#[test]
fn cascade_windows_keep_their_positions_while_no_window_code_runs() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Texture] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        let second = f.open(group, size);
        f.move_to(first, egui::pos2(240.0, 180.0));
        f.move_to(second, egui::pos2(500.0, 300.0));
        let before = [f.rect(first), f.rect(second)];
        f.interface_off = true;
        f.settle();
        f.interface_off = false;
        f.settle();
        assert_eq!([f.rect(first), f.rect(second)], before, "{group:?}");
        let next = f.open(group, size);
        same(f.rect(next).min - f.rect(second).min, Vec2::splat(32.0));
    }
}

/// A window closed before no window's code runs, or meanwhile, is not kept
/// with the open ones: it opens again as a new one, at its group's place.
#[test]
fn cascade_forgets_a_window_closed_around_frames_without_window_code() {
    let size = egui::vec2(300.0, 250.0);
    for closed_meanwhile in [false, true] {
        let mut f = Fixture::default();
        // (a texture preview: its group remembers no rect)
        let n = f.open(CascadeGroup::Texture, size);
        f.move_to(n, egui::pos2(420.0, 260.0));
        f.interface_off = closed_meanwhile;
        f.settle();
        f.windows[n].gone = true;
        f.settle();
        f.interface_off = !closed_meanwhile;
        f.settle();
        f.interface_off = false;
        f.windows[n].gone = false;
        f.settle();
        same(f.rect(n).min.to_vec2(), egui::vec2(100.0, 80.0));
    }
}

#[test]
fn cascade_group_profiles_keep_their_step_when_taller_than_the_room() {
    let mut f = Fixture::default();
    let tall = egui::vec2(600.0, 1000.0);
    let profile = CascadeGroup::Profile { classic: false };
    let first = f.open(profile, tall);
    let second = f.open(profile, tall);
    let (a, b) = (f.rect(first), f.rect(second));
    same(b.min - a.min, Vec2::splat(32.0));
    assert!((b.max.y - a.max.y).abs() < 1.0, "smaller by its step, same bottom: {a:?} {b:?}");
    // other groups are still placed back inside, as the Legacy Viewer does
    let texture = f.open(CascadeGroup::Texture, tall);
    let again = f.open(CascadeGroup::Texture, tall);
    assert!((f.rect(again).min.y - f.rect(texture).min.y).abs() < 1.0);
}

#[test]
fn cascade_group_profiles_start_a_new_column_before_getting_too_small() {
    let mut f = Fixture::default();
    let profile = CascadeGroup::Profile { classic: false };
    let opened: Vec<usize> = (0..40).map(|_| f.open(profile, egui::vec2(500.0, 600.0))).collect();
    let first = f.rect(opened[0]);
    let mut wrapped = false;
    let mut at_edge = false;
    for pair in opened.windows(2) {
        let (a, b) = (f.rect(pair[0]), f.rect(pair[1]));
        assert!(b.height() >= first.height() * 0.5 - 1.0, "never under half the first: {b:?}");
        assert!((b.width() - first.width()).abs() < 1.0, "the width is kept: {b:?}");
        assert!(b.right() <= 1000.5 && b.bottom() <= 800.5, "on screen: {b:?}");
        if (b.min.y - first.min.y).abs() < 1.0 {
            wrapped = true;
        } else {
            same(egui::vec2(0.0, b.min.y - a.min.y), egui::vec2(0.0, 32.0));
        }
        if (b.right() - 1000.0).abs() < 1.0 && (a.right() - 1000.0).abs() < 1.0 {
            // at the right edge: down only
            assert!((b.min.x - a.min.x).abs() < 1.0);
            at_edge = true;
        }
    }
    assert!(wrapped, "40 windows on an 800 px screen start a new column");
    assert!(at_edge, "and reach the right edge");
}

/// A group profile's real least size and content (#4964 review: past about
/// 20 windows they piled at one spot instead of starting a new column, the
/// windows never getting as small as half the first one).
#[test]
fn cascade_group_profiles_with_a_real_least_size_start_a_new_column_instead_of_piling() {
    for (least, content) in [(egui::vec2(320.0, 300.0), 420.0), (egui::vec2(400.0, 380.0), 200.0)] {
        let mut f = Fixture::default();
        let profile = CascadeGroup::Profile { classic: false };
        let opened: Vec<usize> = (0..30)
            .map(|_| f.open_with(profile, egui::vec2(500.0, 600.0), Some(least), content))
            .collect();
        let first = f.rect(opened[0]);
        let mut columns = 1;
        for pair in opened.windows(2) {
            let (a, b) = (f.rect(pair[0]), f.rect(pair[1]));
            assert!(b.bottom() <= 800.5, "on screen: {b:?}");
            assert!((b.min - a.min).length() > 1.0, "never on the window before: {a:?} {b:?}");
            if (b.min.y - first.min.y).abs() < 1.0 {
                columns += 1;
            } else {
                // a step down, at most one window put back up as the column
                // learns how small its windows really get
                assert!(b.min.y > a.min.y, "below the window before: {a:?} {b:?}");
            }
        }
        assert!(columns >= 3, "30 windows on an 800 px screen take several columns: {columns}");
    }
}

/// A copy opens its group windows one frame after the other, so the window
/// before has only had its first draw when the next is placed, and a window
/// taller than its room is pushed up on that draw (#4964 review, round 2:
/// from the 14th on, each window anchored on that higher rect, landed at the
/// same spot as the one before and the wrap never came).
#[test]
fn cascade_group_profiles_opened_a_frame_apart_still_wrap_into_columns() {
    for (least, content) in [(egui::vec2(320.0, 300.0), 420.0), (egui::vec2(400.0, 380.0), 200.0)] {
        let mut f = Fixture::default();
        let profile = CascadeGroup::Profile { classic: false };
        let opened: Vec<usize> = (0..30)
            .map(|_| {
                let n = f.push(profile, egui::vec2(500.0, 600.0), Some(least), content);
                f.frames(1);
                n
            })
            .collect();
        f.settle();
        let first = f.rect(opened[0]);
        let mut columns = 1;
        for (i, &n) in opened.iter().enumerate() {
            let b = f.rect(n);
            assert!(b.bottom() <= 800.5, "on screen: {b:?}");
            if i > 0 {
                let a = f.rect(opened[i - 1]);
                assert!((b.min - a.min).length() > 1.0, "{n} lands on the window before: {a:?} {b:?}");
            }
            if i > 0 && (b.min.y - first.min.y).abs() < 1.0 {
                columns += 1;
            }
        }
        assert!(columns >= 3, "30 windows on an 800 px screen take several columns: {columns}");
    }
}

/// A window still opening is anchored where the cascade put it, not where
/// its first draw was shown (#4964 review, round 2: a window taller than its
/// room is pushed up on that draw, and the next one stepped from there).
#[test]
fn cascade_steps_from_where_an_opening_window_was_placed_not_its_first_draw() {
    let ctx = egui::Context::default();
    let work = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let default = Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(500.0, 600.0));
    let profile = CascadeGroup::Profile { classic: false };
    let least = egui::vec2(220.0, 120.0);
    let (a, b) = (Id::unique("a"), Id::unique("b"));
    let placed = super::cascade::prepare(&ctx, a, profile, default, work, least, super::cascade::Reset::No).expect("placed");
    // the first draw shows it 32 px higher than it was placed
    super::cascade::shown(
        &ctx,
        a,
        Rect::from_min_size(placed.pos - egui::vec2(0.0, 32.0), egui::vec2(500.0, 600.0)),
        false,
        false,
    );
    let next = super::cascade::prepare(&ctx, b, profile, default, work, least, super::cascade::Reset::No).expect("placed");
    same(next.pos.to_vec2() - placed.pos.to_vec2(), Vec2::splat(32.0));
}

/// A notice copy opens its ten windows in one frame, before any of them is
/// settled: each is stacked on the one opened just before, whose first draw
/// egui reports before the window is fitted where the cascade put it
/// (#4964 review: from the 15th window on, all landed at one spot).
#[test]
fn cascade_group_profiles_opened_in_one_frame_start_a_new_column_instead_of_piling() {
    let mut f = Fixture::default();
    let profile = CascadeGroup::Profile { classic: false };
    let mut opened = Vec::new();
    for _ in 0..3 {
        for _ in 0..10 {
            opened.push(f.push(profile, egui::vec2(500.0, 600.0), Some(egui::vec2(320.0, 300.0)), 420.0));
        }
        f.settle();
    }
    let first = f.rect(opened[0]);
    let mut columns = 1;
    let mut restarted = false;
    for (i, &n) in opened.iter().enumerate() {
        let b = f.rect(n);
        assert!(b.bottom() <= 800.5 && b.right() <= 1000.5, "on screen: {b:?}");
        if i == 0 {
            continue;
        }
        for &m in &opened[..i] {
            let a = f.rect(m);
            assert!((a.min - b.min).length() > 1.0, "never on an earlier window: {a:?} {b:?}");
        }
        let a = f.rect(opened[i - 1]);
        if (b.min.y - first.min.y).abs() < 1.0 {
            columns += 1;
            if a.right() + 32.0 > 1000.5 {
                // no room to step right: the new column starts at the left edge
                assert!(b.min.x.abs() < 1.0, "back at the left edge: {a:?} {b:?}");
                restarted = true;
            }
        } else {
            assert!(b.min.y > a.min.y, "below the window before: {a:?} {b:?}");
        }
    }
    assert!(columns >= 3, "30 windows on an 800 px screen take several columns: {columns}");
    assert!(restarted, "and a column that reached the right edge restarts at the left");
}

/// A closed Texture preview reopened with the same id opens at the group's
/// place, not at its old AreaState place (Nearby's cold-start fallback must
/// not apply to other groups). `open_floater` forgets the cascade entry, as
/// inventory does when showing the same preview again.
#[test]
fn cascade_reopened_texture_opens_at_group_place_not_old_area() {
    let mut f = Fixture::default();
    let id = "texture_same_id";
    f.windows.push(Window {
        id: id.to_owned(),
        group: CascadeGroup::Texture,
        open: true,
        gone: false,
        held: false,
        size: egui::vec2(300.0, 250.0),
        least: None,
        content: 0.0,
    });
    f.settle();
    let default_min = f.rect(0).min;
    f.move_to(0, egui::pos2(420.0, 260.0));
    let moved = f.rect(0).min;
    assert!((moved - default_min).length() > 40.0, "{moved:?} vs {default_min:?}");
    f.windows[0].open = false;
    f.settle();
    let w = &mut f.windows[0];
    open_floater(&f.ctx, &w.id, &mut w.open);
    f.settle();
    same(f.rect(0).min.to_vec2(), default_min.to_vec2());
}

/// After Reset window positions and sizes, an open cascaded window and
/// detached Nearby return to their default place and size.
#[test]
fn cascade_reset_windows_returns_open_cascaded_and_nearby_to_default() {
    let default_pos = egui::pos2(100.0, 80.0);
    let default_size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Texture, CascadeGroup::Nearby] {
        let mut f = Fixture::default();
        let n = f.open(group, default_size);
        place_floater(&f.ctx, &f.windows[n].id, egui::pos2(420.0, 260.0), egui::vec2(480.0, 360.0));
        f.settle();
        assert!((f.rect(n).min - default_pos).length() > 40.0);
        assert!((f.rect(n).size() - default_size).length() > 40.0);
        reset_windows(&f.ctx);
        f.settle();
        same(f.rect(n).min.to_vec2(), default_pos.to_vec2());
        same(f.rect(n).size(), default_size);
    }
}

/// #6658: a person's profiles stack like the reference viewers' "profile"
/// floaters (LLFloaterReg's cascade of floater_profile.xml): each new one a
/// step down and right from the last one opened, even after the first was
/// moved or one was closed; apart from the group profiles and from the
/// other look, whose sizes differ.
#[test]
fn person_profiles_stack_from_the_last_one_in_their_own_group() {
    let mut f = Fixture::default();
    let person = CascadeGroup::Person { classic: true };
    let first = f.open(person, egui::vec2(300.0, 250.0));
    let second = f.open(person, egui::vec2(300.0, 250.0));
    same(f.rect(second).min - f.rect(first).min, Vec2::splat(32.0));
    // the first one moved: the next steps from the last one opened
    f.move_to(first, egui::pos2(500.0, 300.0));
    let third = f.open(person, egui::vec2(300.0, 250.0));
    same(f.rect(third).min - f.rect(second).min, Vec2::splat(32.0));
    // one closed in the middle: the next still follows the last one
    f.windows[second].open = false;
    f.settle();
    let fourth = f.open(person, egui::vec2(300.0, 250.0));
    same(f.rect(fourth).min - f.rect(third).min, Vec2::splat(32.0));
    // a group profile and the other look start at their own place
    let group = f.open(CascadeGroup::Profile { classic: true }, egui::vec2(300.0, 250.0));
    same(f.rect(group).min.to_vec2(), egui::vec2(100.0, 80.0));
    let aurora = f.open(CascadeGroup::Person { classic: false }, egui::vec2(300.0, 250.0));
    same(f.rect(aurora).min.to_vec2(), egui::vec2(100.0, 80.0));
}

/// A window's own reset while its group's other windows stay open: it opens
/// again as the first of its group, at its default place and size, not a
/// step past a sibling (#6658: a profile reset beside another profile), and
/// from then on the group remembers its rect, not the old first one's.
#[test]
fn a_window_reset_beside_its_siblings_takes_the_first_place() {
    let default_pos = egui::pos2(100.0, 80.0);
    let default_size = egui::vec2(300.0, 250.0);
    for group in [
        CascadeGroup::Person { classic: true },
        CascadeGroup::Person { classic: false },
        CascadeGroup::Notecard,
        CascadeGroup::Texture,
    ] {
        let mut f = Fixture::default();
        let first = f.open(group, default_size);
        let second = f.open(group, default_size);
        place_floater(&f.ctx, &f.windows[second].id, egui::pos2(420.0, 260.0), egui::vec2(380.0, 300.0));
        f.settle();
        let kept = f.rect(first);
        reset_window(&f.ctx, &f.windows[second].id);
        f.settle();
        same(f.rect(second).min.to_vec2(), default_pos.to_vec2());
        same(f.rect(second).size(), default_size);
        assert_eq!(f.rect(first), kept, "{group:?}: the sibling stays where it was");
        // (a texture preview remembers no rect)
        if group == CascadeGroup::Texture {
            continue;
        }
        // the reset one is the group's first now: the old first one, moved
        // once it is gone, is not where the group's next window opens
        f.move_to(second, egui::pos2(240.0, 180.0));
        f.windows[second].open = false;
        f.settle();
        f.move_to(first, egui::pos2(500.0, 300.0));
        f.windows[first].open = false;
        f.settle();
        let next = f.open(group, default_size);
        same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
    }
}

/// "Reset window positions and sizes" with several windows of a group open:
/// the first takes its default place and the others cascade from it again,
/// rather than the first stepping from a sibling not reset yet.
#[test]
fn cascade_reset_windows_stacks_a_group_again_from_its_default() {
    let default_pos = egui::pos2(100.0, 80.0);
    let default_size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Texture] {
        let mut f = Fixture::default();
        let first = f.open(group, default_size);
        let second = f.open(group, default_size);
        place_floater(&f.ctx, &f.windows[first].id, egui::pos2(420.0, 260.0), egui::vec2(380.0, 300.0));
        place_floater(&f.ctx, &f.windows[second].id, egui::pos2(500.0, 120.0), egui::vec2(380.0, 300.0));
        f.settle();
        reset_windows(&f.ctx);
        f.settle();
        same(f.rect(first).min.to_vec2(), default_pos.to_vec2());
        same(f.rect(second).min - f.rect(first).min, Vec2::splat(32.0));
        same(f.rect(first).size(), default_size);
        same(f.rect(second).size(), default_size);
    }
}

/// A window hidden (a profile RLVa hides) while another of its group opens
/// as the first: the group remembers that one's rect alone, not the hidden
/// one's too once it is back (both wrote it at every frame).
#[test]
fn a_hidden_first_window_leaves_the_saved_rect_to_the_next_one() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        for minimized in [false, true] {
            let mut f = Fixture::default();
            let held = f.open(group, size);
            if minimized {
                minimize_floater(&f.ctx, &f.windows[held].id);
            } else {
                f.windows[held].open = false;
            }
            f.settle();
            let writer = f.open(group, size);
            f.move_to(writer, egui::pos2(240.0, 180.0));
            f.windows[held].open = true;
            unminimize_floater(&f.ctx, &f.windows[held].id);
            f.settle();
            f.move_to(held, egui::pos2(500.0, 300.0));
            f.windows[writer].open = false;
            f.settle();
            f.windows[held].open = false;
            f.settle();
            let next = f.open(group, size);
            same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
        }
    }
}

/// A window not open at "Reset window positions and sizes" takes the reset
/// when it opens: like any new window, a step past the group's last one
/// (each of them opened at the default place, on top of the others), and
/// the rect the user gave the group since the reset stays the group's.
#[test]
fn a_window_opened_after_reset_windows_cascades_and_keeps_the_group_rect() {
    let default_size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: true }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let first = f.open(group, default_size);
        // open, then closed before the reset: it takes it late too
        let closed = f.open(group, default_size);
        f.move_to(closed, egui::pos2(600.0, 400.0));
        f.windows[closed].open = false;
        f.settle();
        reset_windows(&f.ctx);
        f.settle();
        let wide = egui::vec2(380.0, 300.0);
        place_floater(&f.ctx, &f.windows[first].id, egui::pos2(240.0, 180.0), wide);
        f.settle();
        let kept = f.rect(first);
        f.windows[closed].open = true;
        f.settle();
        same(f.rect(closed).min - kept.min, Vec2::splat(32.0));
        let new = f.open(group, default_size);
        same(f.rect(new).min - f.rect(closed).min, Vec2::splat(32.0));
        same(f.rect(new).size(), kept.size());
        assert_eq!(f.rect(first), kept, "{group:?}");
        for n in [new, closed, first] {
            f.windows[n].open = false;
            f.settle();
        }
        // never opened before the reset, with nothing else on screen
        let next = f.open(group, default_size);
        same(f.rect(next).min.to_vec2(), kept.min.to_vec2());
        same(f.rect(next).size(), kept.size());
    }
}

/// A window's own reset, taken at the frame a sibling drawn before it opens:
/// it is the first of its group all the same, and the group remembers its
/// rect.
#[test]
fn a_window_reset_as_a_sibling_opens_takes_the_first_place() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let alone = f.open(group, size);
        f.move_to(alone, egui::pos2(420.0, 260.0));
        // a new one, drawn before it (one opened again would keep its place
        // in the registry)
        let new = f.push(group, size, None, 0.0);
        f.windows.swap(alone, new);
        let (sibling, reset) = (alone, new);
        reset_window(&f.ctx, &f.windows[reset].id);
        f.settle();
        same(f.rect(reset).min.to_vec2(), egui::vec2(100.0, 80.0));
        f.move_to(reset, egui::pos2(240.0, 180.0));
        for n in [reset, sibling] {
            f.windows[n].open = false;
            f.settle();
        }
        let next = f.open(group, size);
        same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
    }
}

/// "Reset window positions and sizes" pressed at the very frame a window
/// opens, an older one of its group drawn before it: the older one takes the
/// default place, not a step past where the new one stood before its own
/// reset, and the group remembers it.
#[test]
fn cascade_reset_windows_as_a_window_opens_keeps_a_first_window() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        f.move_to(first, egui::pos2(420.0, 260.0));
        let new = f.push(group, size, None, 0.0);
        f.press_reset = true;
        f.settle();
        same(f.rect(first).min.to_vec2(), egui::vec2(100.0, 80.0));
        same(f.rect(new).min - f.rect(first).min, Vec2::splat(32.0));
        f.move_to(first, egui::pos2(240.0, 180.0));
        for n in [first, new] {
            f.windows[n].open = false;
            f.settle();
        }
        let next = f.open(group, size);
        same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
    }
}

/// A window reset alone and closed before its next frame, then opened again
/// later: it opens as a new one, a step past its sibling, and the group's
/// rect stays the sibling's.
#[test]
fn a_window_closed_before_it_took_its_own_reset_opens_as_a_new_one() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        let closed = f.open(group, size);
        f.move_to(first, egui::pos2(240.0, 180.0));
        reset_window(&f.ctx, &f.windows[closed].id);
        f.windows[closed].gone = true;
        f.settle();
        f.windows[closed].gone = false;
        f.settle();
        same(f.rect(closed).min - f.rect(first).min, Vec2::splat(32.0));
        f.move_to(closed, egui::pos2(500.0, 300.0));
        for n in [closed, first] {
            f.windows[n].gone = true;
            f.settle();
        }
        let next = f.open(group, size);
        same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
    }
}

/// A window its group does not know yet (outside the viewer's since the
/// session started) still takes its own reset, at the frame after the press.
#[test]
fn a_window_its_group_does_not_know_takes_its_own_reset() {
    let size = egui::vec2(300.0, 250.0);
    let group = CascadeGroup::Person { classic: false };
    let mut f = Fixture::default();
    let first = f.open(group, size);
    f.move_to(first, egui::pos2(240.0, 180.0));
    let back = f.push(group, size, None, 0.0);
    reset_window(&f.ctx, &f.windows[back].id);
    f.settle();
    same(f.rect(back).min.to_vec2(), egui::vec2(100.0, 80.0));
}

/// A window outside the viewer's since the session started, which its group
/// does not know, reset while the interface is hidden: it waits for the
/// interface, then comes back inside at its default place. Closed meanwhile,
/// it forgets that reset and opens outside again, as it was left.
#[test]
fn a_window_outside_reset_with_the_interface_hidden_takes_it_afterwards() {
    let size = egui::vec2(300.0, 250.0);
    let group = CascadeGroup::Person { classic: false };
    for closed in [false, true] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        f.move_to(first, egui::pos2(240.0, 180.0));
        let back = f.push(group, size, None, 0.0);
        let id = Id::unique(&f.windows[back].id);
        crate::outside::want(&f.ctx, id, true);
        hide_windows(&f.ctx, true, HideKeep::None);
        f.settle();
        assert!(!cascade::known(&f.ctx, id), "drawn outside only");
        reset_window(&f.ctx, &f.windows[back].id);
        f.settle();
        if closed {
            f.windows[back].gone = true;
            f.settle();
            f.windows[back].gone = false;
        }
        hide_windows(&f.ctx, false, HideKeep::None);
        f.settle();
        assert_eq!(crate::outside::wanted(&f.ctx, id), closed);
        if !closed {
            same(f.rect(back).min.to_vec2(), egui::vec2(100.0, 80.0));
        }
    }
}

/// The same with the interface shown and the window held by its own rule (a
/// profile RLVa hides): its reset waits for the restriction to lift.
#[test]
fn a_window_outside_reset_while_it_is_held_takes_it_afterwards() {
    let size = egui::vec2(300.0, 250.0);
    let group = CascadeGroup::Person { classic: false };
    let mut f = Fixture::default();
    let first = f.open(group, size);
    f.move_to(first, egui::pos2(240.0, 180.0));
    let back = f.push(group, size, None, 0.0);
    let id = Id::unique(&f.windows[back].id);
    crate::outside::want(&f.ctx, id, true);
    f.settle();
    assert!(!cascade::known(&f.ctx, id), "drawn outside only");
    reset_window(&f.ctx, &f.windows[back].id);
    f.windows[back].held = true;
    f.settle();
    assert!(crate::outside::wanted(&f.ctx, id));
    f.windows[back].held = false;
    f.settle();
    assert!(!crate::outside::wanted(&f.ctx, id));
    same(f.rect(back).min.to_vec2(), egui::vec2(100.0, 80.0));
}

/// A window closed before it took its own reset forgets it, even when it is
/// opened again at the next frame, its group still knowing its place: closed
/// by its button, or by its toolbar's while the interface is hidden.
#[test]
fn a_window_closed_and_opened_at_once_forgets_its_own_reset() {
    let size = egui::vec2(300.0, 250.0);
    for interface_hidden in [false, true] {
        let mut f = Fixture::default();
        let first = f.open(CascadeGroup::Notecard, size);
        let closed = f.open(CascadeGroup::Notecard, size);
        f.move_to(first, egui::pos2(240.0, 180.0));
        let place = f.rect(closed);
        if interface_hidden {
            hide_windows(&f.ctx, true, HideKeep::None);
            f.settle();
        }
        reset_window(&f.ctx, &f.windows[closed].id);
        if interface_hidden {
            close_floater(&f.ctx, &f.windows[closed].id);
        } else {
            f.windows[closed].open = false;
        }
        f.frames(1);
        assert!(!f.windows[closed].open);
        f.windows[closed].open = true;
        if interface_hidden {
            hide_windows(&f.ctx, false, HideKeep::None);
        }
        f.settle();
        assert_eq!(f.rect(closed), place, "interface hidden: {interface_hidden}");
    }
}

/// A profile its content keeps taller than its step leaves makes the next
/// one start a new column, but not once it is about to be reset.
#[test]
fn a_window_about_to_be_reset_does_not_start_a_new_column() {
    for reset in [false, true] {
        let mut f = Fixture::default();
        let group = CascadeGroup::Person { classic: false };
        let size = egui::vec2(500.0, 700.0);
        let first = f.open(group, size);
        let tall = f.open_with(group, size, None, 660.0);
        assert!(f.rect(tall).height() > 800.0 - 112.0 + 1.0, "taller than its step leaves");
        let next = f.push(group, size, None, 0.0);
        // drawn before the tall one takes its reset
        f.windows.swap(tall, next);
        let (tall, next) = (next, tall);
        if reset {
            reset_window(&f.ctx, &f.windows[tall].id);
        }
        f.settle();
        let step = f.rect(next).min.y - f.rect(first).min.y;
        let expected = if reset { 32.0 } else { 0.0 };
        assert!((step - expected).abs() < 1.0, "reset {reset}: {step}");
    }
}

/// A window reset alone but hidden before it took that, then "Reset window
/// positions and sizes": back on screen, it takes the newer reset, a step
/// past the group's first window, whose rect stays the group's.
#[test]
fn a_reset_windows_replaces_an_own_reset_not_taken_yet() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        let held = f.open(group, size);
        reset_window(&f.ctx, &f.windows[held].id);
        f.windows[held].held = true;
        f.settle();
        reset_windows(&f.ctx);
        f.settle();
        f.move_to(first, egui::pos2(240.0, 180.0));
        f.windows[held].held = false;
        f.settle();
        same(f.rect(held).min - f.rect(first).min, Vec2::splat(32.0));
        f.move_to(held, egui::pos2(500.0, 300.0));
        for n in [held, first] {
            f.windows[n].open = false;
            f.settle();
        }
        let next = f.open(group, size);
        same(f.rect(next).min.to_vec2(), egui::vec2(240.0, 180.0));
    }
}

/// A window reset alone and closed at the same frame: the group's rect stays
/// its first window's. One that stays open after all (a profile that asks
/// about its unsaved changes) is the group's first from then on.
#[test]
fn a_window_reset_as_it_closes_leaves_the_group_rect() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        for stays in [false, true] {
            let mut f = Fixture::default();
            let first = f.open(group, size);
            let reset = f.open(group, size);
            f.move_to(first, egui::pos2(240.0, 180.0));
            reset_window(&f.ctx, &f.windows[reset].id);
            close_floater(&f.ctx, &f.windows[reset].id);
            f.frames(1);
            assert!(!f.windows[reset].open);
            f.windows[reset].open = stays;
            f.settle();
            let kept = if stays {
                same(f.rect(reset).min.to_vec2(), egui::vec2(100.0, 80.0));
                f.move_to(reset, egui::pos2(500.0, 300.0));
                f.move_to(first, egui::pos2(260.0, 200.0));
                egui::vec2(500.0, 300.0)
            } else {
                egui::vec2(240.0, 180.0)
            };
            for n in [reset, first] {
                f.windows[n].gone = true;
                f.settle();
            }
            let next = f.open(group, size);
            same(f.rect(next).min.to_vec2(), kept);
        }
    }
}

/// A window held off screen that a placement was asked of (`place_floater`),
/// then "Reset window positions and sizes": back on screen, it takes the
/// place and the size asked, not that place with its group's size.
#[test]
fn a_placement_asked_of_a_held_window_stands_whole_through_a_reset() {
    let size = egui::vec2(300.0, 250.0);
    for group in [CascadeGroup::Person { classic: false }, CascadeGroup::Notecard] {
        let mut f = Fixture::default();
        let first = f.open(group, size);
        let held = f.open(group, size);
        f.windows[held].held = true;
        f.settle();
        let asked = Rect::from_min_size(egui::pos2(420.0, 260.0), egui::vec2(360.0, 280.0));
        place_floater(&f.ctx, &f.windows[held].id, asked.min, asked.size());
        reset_windows(&f.ctx);
        f.settle();
        // the group's size since the reset
        place_floater(&f.ctx, &f.windows[first].id, egui::pos2(120.0, 90.0), egui::vec2(420.0, 330.0));
        f.settle();
        f.windows[held].held = false;
        f.settle();
        same(f.rect(held).min.to_vec2(), asked.min.to_vec2());
        same(f.rect(held).size(), asked.size());
    }
}

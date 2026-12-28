use super::super::dock_left;
use super::*;

const GIVEN: Given = Given {
    window: (1600, 900),
    first_person: false,
    first_person_allowed: true,
    camera_held: false,
    sky_held: false,
};

const PLACES: [Destination; 4] = [Destination::Disk, Destination::Inventory, Destination::Profile, Destination::Email];

fn going_to(destination: Destination) -> SnapshotUi {
    let mut panel = SnapshotUi::default();
    panel.destination = destination;
    panel
}

/// Every state the rows depend on: each destination, and 360° on the two
/// that take it.
fn states() -> Vec<(Settings, SnapshotUi)> {
    let mut all = Vec::new();
    for destination in PLACES {
        for pano in [false, true] {
            let mut panel = going_to(destination);
            panel.set_pano(pano);
            all.push((Settings::default(), panel));
        }
    }
    all
}

fn all_rows(s: &Settings, panel: &SnapshotUi, given: &Given) -> Vec<Row> {
    let mut rows = photo_rows(s, panel);
    rows.push(time_row(panel, given));
    rows.extend(viewfinder_rows(s, given));
    rows
}

fn all_tiles(s: &Settings, panel: &SnapshotUi, given: &Given) -> Vec<Tile> {
    let mut tiles = scene_tiles(s, panel, given);
    tiles.push(controls_tile(s));
    tiles
}

fn row_of<'a>(rows: &'a [Row], label: &str) -> &'a Row {
    rows.iter().find(|r| r.label == label).expect(label)
}

#[test]
fn every_choice_can_be_picked_and_then_shows_lit() {
    for n in 0..states().len() {
        let picks: Vec<(&'static str, Pick)> = {
            let (s, panel) = &states()[n];
            all_rows(s, panel, &GIVEN)
                .iter()
                .flat_map(|r| r.choices.iter().filter(|c| c.off.is_none()).map(|c| (r.label, c.pick)))
                .collect()
        };
        for (label, value) in picks {
            let (mut s, mut panel) = states().swap_remove(n);
            let mut out = Vec::new();
            pick(value, &mut s, &mut panel, &GIVEN, &mut out);
            let given = Given {
                first_person: match value {
                    Pick::FirstPerson(first) => first,
                    _ => false,
                },
                ..GIVEN
            };
            let rows = all_rows(&s, &panel, &given);
            let lit: Vec<Pick> = row_of(&rows, label).choices.iter().filter(|c| c.on).map(|c| c.pick).collect();
            assert_eq!(lit, [value], "state {n}, {label}");
        }
    }
}

#[test]
fn the_view_is_asked_only_when_it_changes() {
    let (mut s, mut panel) = states().swap_remove(0);
    for (first, asked) in [(true, 1), (false, 0)] {
        let mut out = Vec::new();
        pick(Pick::FirstPerson(first), &mut s, &mut panel, &GIVEN, &mut out);
        assert_eq!(out.len(), asked);
    }
}

#[test]
fn every_tile_flips_and_flips_back() {
    for n in 0..states().len() {
        let (mut s, mut panel) = states().swap_remove(n);
        let count = all_tiles(&s, &panel, &GIVEN).len();
        assert_eq!(count, 12);
        for i in 0..count {
            let on = |s: &Settings, panel: &SnapshotUi| all_tiles(s, panel, &GIVEN).iter().map(|t| t.on).collect::<Vec<_>>();
            let (before, settings) = (on(&s, &panel), s.clone());
            let t = &all_tiles(&s, &panel, &GIVEN)[i];
            if t.off.is_some() {
                continue;
            }
            let value = t.flip;
            flip(value, &mut s, &mut panel, &mut Vec::new());
            let mut expected = before.clone();
            expected[i] = !expected[i];
            assert_eq!(on(&s, &panel), expected, "{value:?} alone");
            flip(value, &mut s, &mut panel, &mut Vec::new());
            assert_eq!(on(&s, &panel), before);
            assert!(s == settings, "{value:?}");
        }
    }
}

#[test]
fn custom_and_email_show_only_when_chosen() {
    let mut s = Settings::default();
    let mut panel = SnapshotUi::default();
    let count = |s: &Settings, panel: &SnapshotUi, label: &str| row_of(&photo_rows(s, panel), label).choices.len();
    let (size, place) = (tr!("photo-section-resolution"), tr!("photo-section-destination"));
    assert_eq!((count(&s, &panel, size), count(&s, &panel, place)), (6, 3));
    s.resolution = Resolution::Custom;
    assert_eq!(count(&s, &panel, size), 7);
    panel.destination = Destination::Email;
    assert_eq!(count(&s, &panel, place), 4);
}

/// A postcard's size is not the profile's.
#[test]
fn the_side_is_the_destinations_own() {
    for destination in [Destination::Profile, Destination::Email] {
        let mut s = Settings::default();
        let mut panel = going_to(destination);
        let before = (s.profile_size, s.postcard_size);
        let other = ProfileSize::ALL
            .into_iter()
            .find(|v| *v != before.0 && *v != before.1)
            .expect("size");
        pick(Pick::Side(other), &mut s, &mut panel, &GIVEN, &mut Vec::new());
        let expected = if destination == Destination::Email {
            (before.0, other)
        } else {
            (other, before.1)
        };
        assert_eq!((s.profile_size, s.postcard_size), expected);
    }
}

#[test]
fn picking_360_releases_the_frozen_frame() {
    let mut s = Settings::default();
    let mut panel = SnapshotUi::default();
    panel.freeze = true;
    let mut out = Vec::new();
    pick(Pick::Pano, &mut s, &mut panel, &GIVEN, &mut out);
    assert!(panel.pano && !panel.freeze);
    assert!(out.contains(&Out::Panel(Action::Freeze(false))));
    assert!(out.contains(&Out::Panel(Action::Changed)));
    // once more: nothing
    out.clear();
    pick(Pick::Pano, &mut s, &mut panel, &GIVEN, &mut out);
    assert!(panel.pano && out.is_empty());
}

#[test]
fn leaving_360_gives_the_destination_back() {
    let mut s = Settings::default();
    let mut panel = going_to(Destination::Profile);
    pick(Pick::Pano, &mut s, &mut panel, &GIVEN, &mut Vec::new());
    assert_eq!(panel.destination, Destination::Disk);
    let mut out = Vec::new();
    pick(Pick::Format(Aspect::R1x1), &mut s, &mut panel, &GIVEN, &mut out);
    assert_eq!(
        (panel.destination, s.aspect, panel.pano),
        (Destination::Profile, Aspect::R1x1, false)
    );
    assert!(out.contains(&Out::Panel(Action::Changed)));
}

#[test]
fn what_360_does_not_allow_is_greyed() {
    let s = Settings::default();
    let mut panel = SnapshotUi::default();
    assert!(all_tiles(&s, &panel, &GIVEN).iter().all(|t| t.off.is_none()));
    panel.set_pano(true);
    let tiles = all_tiles(&s, &panel, &GIVEN);
    let off: Vec<Flip> = tiles.iter().filter(|t| t.off.is_some()).map(|t| t.flip).collect();
    assert_eq!(off, [Flip::Quality, Flip::Dof, Flip::Huds, Flip::Freeze, Flip::FreezeWorld]);
    let rows = all_rows(&s, &panel, &GIVEN);
    let off: Vec<Pick> = rows
        .iter()
        .flat_map(|r| &r.choices)
        .filter(|c| c.off == Some(tr!("photo-not-in-360")))
        .map(|c| c.pick)
        .collect();
    assert_eq!(off, [Pick::Destination(Destination::Profile)]);
    let file = row_of(&rows, tr!("photo-file-format"));
    assert!(file.choices.is_empty());
    assert_eq!(file.text.as_deref(), Some(tr!("photo-360-format")));
}

#[test]
fn rlva_greys_the_camera_and_the_sky() {
    let (s, panel) = (Settings::default(), SnapshotUi::default());
    let camera = Given {
        camera_held: true,
        ..GIVEN
    };
    let off: Vec<Flip> = all_tiles(&s, &panel, &camera)
        .iter()
        .filter(|t| t.off == Some(tr!("rlva-blocked")))
        .map(|t| t.flip)
        .collect();
    assert_eq!(off, [Flip::FreeCamera]);
    assert!(time_row(&panel, &camera).choices.iter().all(|c| c.off.is_none()));
    let sky = Given { sky_held: true, ..GIVEN };
    assert!(time_row(&panel, &sky).choices.iter().all(|c| c.off == Some(tr!("rlva-blocked"))));
}

#[test]
fn view_is_absent_without_the_first_person_view() {
    let s = Settings::default();
    let has = |given: Given| viewfinder_rows(&s, &given).iter().any(|r| r.label == tr!("photo-vf-view"));
    let refused = Given {
        first_person_allowed: false,
        ..GIVEN
    };
    assert!(has(GIVEN));
    assert!(!has(refused));
    assert!(has(Given {
        first_person: true,
        ..refused
    }));
}

/// The menu drawn: where it is, its texts, and what clicks do.
struct Drawn {
    ctx: egui::Context,
    p: Palette,
    screen: Rect,
    right: f32,
    s: Settings,
    panel: SnapshotUi,
    given: Given,
    texts: Vec<(String, Rect)>,
    /// The texts drawn in the greyed ink.
    dim: Vec<String>,
    /// What was asked since the menu opened.
    out: Vec<Out>,
    /// The faces of the tiles and chips.
    faces: Vec<Rect>,
}

impl Drawn {
    fn new(size: Vec2, columns: usize, text: f32, pano: bool) -> Drawn {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, text);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let mut panel = SnapshotUi::default();
        panel.set_pano(pano);
        let mut drawn = Drawn {
            p: theme.palette(),
            ctx,
            screen,
            right: dock_left(screen, columns),
            s: Settings::default(),
            panel,
            given: GIVEN,
            texts: Vec::new(),
            dim: Vec::new(),
            out: Vec::new(),
            faces: Vec::new(),
        };
        for _ in 0..4 {
            drawn.frame(Vec::new());
        }
        drawn
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(self.screen),
            events,
            ..Default::default()
        };
        let (s, panel, p, given) = (&mut self.s, &mut self.panel, &self.p, &self.given);
        let (screen, right, out) = (self.screen, self.right, &mut self.out);
        let output = crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            show(ui.ctx(), p, screen, right, s, panel, given, "Q / Tab", out);
        }));
        let greyed = |t: &egui::epaint::TextShape| {
            let ink = t.override_text_color.unwrap_or(t.galley.job.sections[0].format.color);
            ink == self.p.muted_dim
        };
        self.dim = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if greyed(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        self.faces = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT && r.rect.height() < 100.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        self.texts = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
                _ => None,
            })
            .collect();
    }

    fn place(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(Id::unique("vf_menu"))).expect("the menu is drawn")
    }

    fn click(&mut self, text: &str) {
        let at = self.texts.iter().find(|(t, _)| t == text).expect(text).1.center();
        self.frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        self.frame(Vec::new());
    }
}

/// At several window and text sizes (French is looked at in the captures).
#[test]
fn the_menu_stays_clear_of_the_dock_and_on_the_screen() {
    for size in [[900.0, 700.0], [1280.0, 640.0], [1280.0, 720.0], [1600.0, 900.0], [1920.0, 1080.0]] {
        for (columns, text) in [(1, 1.0), (2, 1.0), (2, 1.5), (2, 2.0)] {
            for pano in [false, true] {
                let drawn = Drawn::new(Vec2::from(size), columns, text, pano);
                let place = drawn.place();
                let what = format!("{size:?}, {columns} columns of dock, text {text}, 360 {pano}: {place:?}");
                assert!(place.right() <= drawn.right + 0.5, "{what}");
                assert!(place.left() >= 0.0 && place.top() >= 0.0, "{what}");
                assert!(place.bottom() <= drawn.screen.bottom() - UNDER + 0.5, "{what}");
                // (nothing sticks out of its sides)
                for (t, r) in &drawn.texts {
                    assert!(r.left() >= place.left() && r.right() <= place.right(), "{t}: {r:?}; {what}");
                }
            }
        }
    }
}

/// Larger text makes the tiles taller: no label runs over its tile.
#[test]
fn a_tiles_text_stays_in_it() {
    for text in [1.0, 1.5, 2.0] {
        let drawn = Drawn::new(Vec2::new(1280.0, 900.0), 1, text, false);
        let labels = all_tiles(&drawn.s, &drawn.panel, &GIVEN).into_iter().map(|t| t.label);
        for label in labels.chain([tr!("photo-turn-to-camera")]) {
            let (_, rect) = drawn.texts.iter().find(|(t, _)| t == label).expect(label);
            let inside = drawn.faces.iter().any(|f| f.expand(0.5).contains_rect(*rect));
            assert!(inside, "{label} at {text}: {rect:?}");
        }
    }
}

/// What cannot be picked looks it.
#[test]
fn what_is_greyed_is_drawn_greyed() {
    let flat = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, false);
    assert!(flat.dim.is_empty(), "{:?}", flat.dim);
    let mut pano = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, true).dim;
    let mut expected: Vec<String> = [
        tr!("photo-destination-profile"),
        tr!("photo-quality"),
        tr!("photo-section-dof"),
        tr!("photo-huds"),
        tr!("photo-freeze"),
        tr!("photo-freeze-world"),
    ]
    .map(str::to_owned)
    .to_vec();
    pano.sort();
    expected.sort();
    assert_eq!(pano, expected);
}

/// Nothing to scroll where there is room for all of it.
#[test]
fn the_menu_takes_the_height_it_needs() {
    for (size, columns) in [([1600.0, 900.0], 2), ([1920.0, 1080.0], 1)] {
        for pano in [false, true] {
            let drawn = Drawn::new(Vec2::from(size), columns, 1.0, pano);
            let place = drawn.place();
            let lowest = drawn.texts.iter().map(|(_, r)| r.bottom()).fold(0.0, f32::max);
            assert!(lowest <= place.bottom() - MARGIN, "{size:?}, 360 {pano}: {lowest} in {place:?}");
            let last = drawn.texts.iter().any(|(t, _)| t == tr!("common-midnight"));
            assert!(last, "{size:?}, 360 {pano}");
        }
    }
}

#[test]
fn every_choice_is_drawn() {
    for pano in [false, true] {
        let drawn = Drawn::new(Vec2::new(1920.0, 1080.0), 1, 1.0, pano);
        let texts: Vec<&str> = drawn.texts.iter().map(|(t, _)| t.as_str()).collect();
        for r in all_rows(&drawn.s, &drawn.panel, &GIVEN) {
            assert!(texts.contains(&r.label), "{}", r.label);
            for c in &r.choices {
                assert!(texts.contains(&c.label.as_str()), "{}: {}", r.label, c.label);
            }
        }
        for t in all_tiles(&drawn.s, &drawn.panel, &GIVEN) {
            assert!(texts.contains(&t.label), "{}", t.label);
        }
        assert!(texts.contains(&tr!("photo-turn-to-camera")));
    }
}

#[test]
fn opening_the_menu_changes_nothing() {
    let drawn = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, false);
    assert!(drawn.s == Settings::default());
    assert!(drawn.panel.light == SnapshotUi::default().light);
}

/// Enter is still the shutter after a click.
#[test]
fn a_click_leaves_the_keyboard_to_the_shutter() {
    let mut drawn = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, false);
    drawn.click("4:5");
    assert_eq!(drawn.s.aspect, Aspect::R4x5);
    assert_eq!(drawn.ctx.memory(|m| m.focused()), None);
    let huds = drawn.s.huds;
    drawn.click(tr!("photo-huds"));
    assert_ne!(drawn.s.huds, huds);
    assert_eq!(drawn.ctx.memory(|m| m.focused()), None);
}

#[test]
fn a_greyed_tile_takes_no_click() {
    let mut drawn = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, true);
    let before = drawn.s.clone();
    drawn.click(tr!("photo-quality"));
    drawn.click(tr!("photo-destination-profile"));
    assert!(drawn.s == before);
    assert_eq!(drawn.panel.destination, Destination::Disk);
}

#[test]
fn the_groups_stack_in_a_narrow_window() {
    assert_eq!(columns(1272.0, [0.0; 3]), 3);
    assert_eq!(columns(999.0, [0.0; 3]), 1);
    // a value wider than its column
    let room = side_by_side(1077.0)[2];
    assert_eq!(columns(1077.0, [0.0, 0.0, room]), 3);
    assert_eq!(columns(1077.0, [0.0, 0.0, room + 1.0]), 1);
}

/// The longest names of the other languages, as the narrowest column has
/// them: every word stays whole, and no line begins with a space.
#[test]
fn a_tile_never_cuts_a_word() {
    let labels = [
        "Bildausschnitt beibehalten",
        "Schärfentiefe",
        "Зафиксировать кадр",
        "Повернуться к камере",
        "Manter o enquadramento",
        "Controls list",
        "Photo quality",
    ];
    for text in [1.0, 1.25, 1.5, 2.0] {
        for room in [250.0, 334.0, 400.0, 700.0] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, text);
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                let (_, size) = tile_size(ui, &labels, room);
                for label in labels {
                    let galley = face_text(ui, label, size.x, egui::Color32::PLACEHOLDER);
                    let words: Vec<String> = galley
                        .rows
                        .iter()
                        .flat_map(|r| {
                            let line = r.text();
                            assert!(!line.starts_with(' '), "{label} at {text} in {room}: {line:?}");
                            line.split_whitespace().map(str::to_owned).collect::<Vec<_>>()
                        })
                        .collect();
                    let whole: Vec<&str> = label.split_whitespace().collect();
                    assert_eq!(words, whole, "at {text} in {room}");
                    assert!(galley.size().y <= size.y, "{label} at {text} in {room}");
                }
            }));
        }
    }
}

/// The view stops at once where it is frozen, and turns once.
#[test]
fn freeze_frame_and_turn_to_camera_act_at_once() {
    let mut drawn = Drawn::new(Vec2::new(1600.0, 900.0), 1, 1.0, false);
    for on in [true, false] {
        drawn.out.clear();
        drawn.click(tr!("photo-freeze"));
        assert_eq!(drawn.panel.freeze, on);
        assert!(drawn.out.contains(&Out::Panel(Action::Freeze(on))));
    }
    drawn.out.clear();
    drawn.click(tr!("photo-turn-to-camera"));
    assert!(drawn.out.contains(&Out::Panel(Action::TurnToCamera)));
}

/// In a small window the wheel brings the last group in sight.
#[test]
fn the_wheel_reaches_the_last_setting_in_a_small_window() {
    let mut drawn = Drawn::new(Vec2::new(800.0, 520.0), 2, 1.0, false);
    let place = drawn.place();
    let seen = |drawn: &Drawn| {
        let last = drawn.texts.iter().find(|(t, _)| t == tr!("photo-vf-hints"));
        last.is_some_and(|(_, r)| r.bottom() <= place.bottom() - MARGIN)
    };
    assert!(!seen(&drawn));
    for _ in 0..40 {
        drawn.frame(vec![
            egui::Event::PointerMoved(place.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -60.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    assert!(seen(&drawn));
    let hints = drawn.s.viewfinder.hints;
    drawn.click(tr!("photo-vf-hints"));
    assert_ne!(drawn.s.viewfinder.hints, hints);
}

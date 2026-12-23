//! The in-world preview dock at the foot of the settings column, above the
//! footer (human design, 2026-12-04, version C of its mockup): the selected
//! row tried in the world, in this viewer only, before anything is paid. A
//! rigged mesh is tried on, on a prim we wear; a static one goes on the
//! selected object, or on a cube placed for it (its preview anchor); a
//! texture or a material goes on the selected faces (`imports::try_on`).
//! One dock holds the action, what is happening, the look switch and
//! auto-refresh; a teal tile beside it counts the objects that show the
//! preview, with Remove Preview. The 3D preview beside it stays untouched.

use super::*;
use crate::imports::try_on::Way;
use crate::ui::object_stage::tool_lit;
use crate::ui::widgets::{TrackFace, TrackLit, icon_track_inline};

/// The dock and the room around it at the column's foot, over the settings
/// cards, which go on under it (human request, 2026-12-22).
pub(super) const HEIGHT: f32 = 60.0;
/// The dock's own height.
const DOCK: f32 = 42.0;
/// How far above that room the cards start to dissolve.
const FADE: f32 = 24.0;
/// The room left under the last card, for it to scroll clear of both.
pub(super) const CLEAR: f32 = HEIGHT + FADE - 12.0;
/// The steps of that fade, about a point each.
const STEPS: usize = 28;
/// The action's height inside the dock.
const ACTION: f32 = 34.0;
/// One cell of the look switch, its word beside the icon.
const LOOK_CELL: Vec2 = Vec2::new(98.0, 30.0);
/// The same cell with its icon alone, in a narrow column.
const LOOK_ICON: Vec2 = Vec2::new(34.0, 30.0);
/// How long the light takes to sweep across the dock while placing.
const SWEEP: f64 = 1.6;

/// Whether the row has something to try (a mesh, a texture, a material).
pub(super) fn offered(entry: &Entry) -> bool {
    Way::of(entry).is_some()
}

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, imports: &mut Imports, id: Uuid, rect: egui::Rect, actions: &mut Vec<Action>) {
    let shown = imports.shown_on(id);
    let placing = imports.placing(id);
    let context = imports.try_context;
    let Some(entry) = imports.entries.iter_mut().find(|e| e.id == id) else {
        return;
    };
    let Some(way) = Way::of(entry) else { return };
    let ready = entry.source.is_some() && matches!(entry.status, Status::Ready | Status::Done(_));
    let reduced = ui.style().animation_time <= 0.0;
    let now = ui.input(|i| i.time);
    dissolve(ui, p, rect);
    // floating clear of the cards' sides and of their scroll bar
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 20.0, rect.bottom() - 10.0 - DOCK),
        egui::pos2(rect.right() - 38.0, rect.bottom() - 10.0),
    );
    // (what is under it takes no click through it)
    ui.interact(inner, egui::Id::unique(("import_try_dock", id)), egui::Sense::click_and_drag());

    // the live tile: how many objects show it, and Remove Preview
    let live = shown > 0 && !placing;
    let mut dock = inner;
    if live {
        let count = aurora_i18n::tr!("import-try-shown-count", count = shown);
        let font = egui::FontId::proportional(12.5);
        let galley = ui.painter().layout_no_wrap(count.clone(), font, p.teal);
        let width = 12.0 + 8.0 + 8.0 + galley.size().x + 6.0 + 30.0 + 5.0;
        let tile = egui::Rect::from_min_max(egui::pos2(inner.right() - width, inner.top()), inner.max);
        dock.max.x = tile.left() - 6.0;
        float(ui, p, tile, p.teal.gamma_multiply(0.1));
        let dot = egui::pos2(tile.left() + 16.0, tile.center().y);
        pulse(ui, dot, p.teal, now, reduced);
        let text_at = egui::pos2(dot.x + 12.0, tile.center().y - galley.size().y / 2.0);
        ui.painter().galley(text_at, galley, p.teal);
        let button = egui::Rect::from_center_size(egui::pos2(tile.right() - 5.0 - 15.0, tile.center().y), Vec2::splat(30.0));
        // the shared button, in a child that takes no room from the dock
        let mut slot = ui.new_child(egui::UiBuilder::new().id_salt(("import_try_off", id)).max_rect(button));
        let off = crate::ui::widgets::action_button(&mut slot, p, "eye-off", "", crate::ui::widgets::ActionKind::SoftTeal, button.size())
            .on_hover_text(aurora_i18n::tr!("import-try-remove-preview"));
        if off.clicked() {
            actions.push(Action::TakeOff(id));
        }
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique("import_try_count"), count);
            data.insert_temp(egui::Id::unique("import_try_off"), button);
        });
    }

    // the dock on the cards' face (a darker one hid the look switch's
    // track, human check, 2026-12-05), and the light that sweeps across it
    // while placing
    float(ui, p, dock, super::type_cards::card_face(p));
    if placing && !reduced {
        sweep(ui, dock, p.violet_light, now);
    }
    let body = dock.shrink(ROOM);

    // the action, on the left
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("import_try_action", id))
            .max_rect(body)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let size = Vec2::new(0.0, ACTION);
    let action = if placing {
        let escape = crate::keybinds::Binding {
            input: crate::keybinds::Input::key(winit::keyboard::KeyCode::Escape),
            ctrl: false,
            shift: false,
            alt: false,
        };
        let cancel = widgets::action_button_keyed(
            &mut left,
            p,
            "x",
            aurora_i18n::tr!("common-cancel"),
            ActionKind::Flat,
            size,
            true,
            Some(&escape),
        );
        if cancel.clicked() {
            actions.push(Action::CancelAnchor(id));
        }
        cancel.rect
    } else {
        let (icon, label, enabled, action) = match way {
            Way::WearOn => ("shirt-filled", aurora_i18n::tr!("import-try-on"), context.worn, Action::TryOn(id)),
            // one button (human design, 2026-12-04): on the selected
            // object, or on a cube placed with the next click when nothing
            // is selected
            Way::Place if context.object => (
                "click-filled",
                aurora_i18n::tr!("import-try-selection"),
                true,
                Action::PutOnSelection(id),
            ),
            Way::Place => (
                "cube-plus",
                aurora_i18n::tr!("import-try-create-preview"),
                true,
                Action::CreateAnchor(id),
            ),
            Way::Faces => (
                "click-filled",
                aurora_i18n::tr!("import-try-selection"),
                context.faces,
                Action::PutOnSelection(id),
            ),
        };
        // a tint, not the accent: Calculate price is the window's one
        // violet button
        let button = action_button_if(&mut left, p, icon, label, ActionKind::SoftAccent, size, ready && enabled);
        if button.clicked() {
            actions.push(action);
        }
        button.rect
    };

    // the look switch and auto-refresh, on the right
    let mesh = matches!(way, Way::Place | Way::WearOn);
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("import_try_settings", id))
            .max_rect(body)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 4.0;
    // the file shown again each time it is saved (a LiveMesh row follows
    // Blender already)
    if !entry.from_live {
        // a row of the queue has no watch until it is asked for
        let on = entry.local_live && entry.watch.is_some();
        let pressed = tool_lit(&mut right, p, false, "refresh", aurora_i18n::tr!("import-try-refresh"), on);
        #[cfg(test)]
        right
            .ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("import_try_refresh"), right.min_rect()));
        if pressed {
            entry.local_live = !on;
            if entry.local_live {
                // its maps and level files too, as a local preview watches
                // them, as its source reads them now
                if entry.watch.is_none() {
                    // from the stamps of its read, so a save made since
                    // is loaded at the first check
                    entry.watch = Some(crate::imports::local::Watch::new(
                        crate::imports::files::watch_paths(entry),
                        &entry.read_stamp,
                    ));
                } else {
                    crate::imports::files::rewatch(entry, &Vec::new());
                }
            }
        }
    }
    // the file's whole materials, or only what the mesh upload keeps
    // (human request, 2026-12-04); its words go below 540 px of dock
    if mesh {
        let worded = dock.width() >= 540.0;
        let word = |text: &'static str| if worded { text } else { "" };
        let cells = [
            (
                TrackFace::Icon("droplet-half-2-filled"),
                word(aurora_i18n::tr!("import-try-look-upload")),
                aurora_i18n::tr!("import-try-look-upload-tip"),
            ),
            (
                TrackFace::Icon("droplet-filled"),
                word(aurora_i18n::tr!("import-try-look-full")),
                aurora_i18n::tr!("import-try-look-full-tip"),
            ),
        ];
        let cell = if worded { LOOK_CELL } else { LOOK_ICON };
        let chosen = usize::from(entry.full_look);
        if let Some(picked) = icon_track_inline(
            &mut right,
            p,
            &format!("import_try_look_{id}"),
            cell,
            chosen,
            TrackLit::Quiet,
            &cells,
        ) {
            entry.full_look = picked == 1;
        }
    }
    let settings_left = right.min_rect().left().min(body.right());

    // what is happening, between them
    let (status, ink) = if placing {
        (aurora_i18n::tr!("import-try-placing-short").to_owned(), p.ink)
    } else if !ready {
        // the action is off while the row loads, converts or failed: say
        // which, never Ready
        match &entry.status {
            Status::Error(error) => (error.clone(), p.warn),
            Status::Uploading => (aurora_i18n::tr!("import-uploading").to_owned(), p.muted),
            _ if entry.source.is_none() => (aurora_i18n::tr!("import-loading").to_owned(), p.muted),
            _ => (aurora_i18n::tr!("import-preparing").to_owned(), p.muted),
        }
    } else if live {
        (aurora_i18n::tr!("import-try-live").to_owned(), p.muted)
    } else {
        let why = match way {
            Way::WearOn if !context.worn => Some(aurora_i18n::tr!("import-try-worn-needed")),
            Way::Place if !context.object => Some(aurora_i18n::tr!("import-try-object-needed")),
            Way::Faces if !context.faces => Some(aurora_i18n::tr!("import-try-faces-needed")),
            _ => None,
        };
        match why {
            // advice, not a warning: muted like the rest (coherence mockup,
            // board 3); amber stays for problems
            Some(text) => (text.to_owned(), p.muted),
            None => (aurora_i18n::tr!("import-try-ready").to_owned(), p.muted),
        }
    };
    let text_left = action.right() + 10.0;
    widgets::paint_elided(
        ui,
        &status,
        egui::pos2(text_left, body.center().y),
        (settings_left - 8.0 - text_left).max(0.0),
        egui::FontId::proportional(12.0),
        ink,
    );
    if (placing || live) && !reduced {
        ui.ctx().request_repaint();
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_try_status"), status));
}

/// The cards dissolving into the window's own ground toward the column's
/// foot, behind the dock: its glass (the blurred world under the panel's
/// tint) covers them more and more. Not a blur of the cards themselves: half
/// see-through over sharp letters, it put a halo round them (human check,
/// 2026-12-22).
fn dissolve(ui: &egui::Ui, p: &Palette, rect: egui::Rect) {
    let (left, right) = (rect.left(), rect.right() - 14.0);
    let (top, deep) = (rect.top() - FADE, rect.top() + 8.0);
    let pixels = ui.pixels_per_point();
    let line = |n: usize| {
        let y = top + (deep - top) * n as f32 / STEPS as f32;
        (y * pixels).round() / pixels
    };
    let tint = egui::Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), p.panel_alpha);
    for n in 0..STEPS {
        let along = (n + 1) as f32 / STEPS as f32;
        let share = along * along * (3.0 - 2.0 * along);
        let bottom = if n + 1 == STEPS { rect.bottom() } else { line(n + 1) };
        let strip = egui::Rect::from_min_max(egui::pos2(left, line(n)), egui::pos2(right, bottom));
        ui.painter().add(if p.panel_alpha < 255 {
            aurora_render::glass_panel_faded(strip, 0.0, tint.gamma_multiply(share), ground_blur(p.panel_alpha, share))
        } else {
            egui::Shape::rect_filled(strip, 0.0, tint.gamma_multiply(share))
        });
    }
}

/// The blur's opacity under a tint of `alpha` at `share`, for the two to
/// cover what is under them by `share` with the window's own mix of world
/// and tint: more of it would let the world shine through half way.
fn ground_blur(alpha: u8, share: f32) -> f32 {
    let alpha = f32::from(alpha) / 255.0;
    ((1.0 - alpha) * share / (1.0 - alpha * share).max(f32::EPSILON)).min(1.0)
}

/// The room round the buttons inside the dock.
const ROOM: f32 = 4.0;

/// A floating piece of the dock, `fill` over a ground dense enough to read
/// on the cards: lifted by a lighter edge and a deeper shadow than a card's,
/// its corners a little rounder than the buttons inside (human request,
/// 2026-12-22).
fn float(ui: &egui::Ui, p: &Palette, rect: egui::Rect, fill: egui::Color32) {
    let radius = ui.visuals().widgets.inactive.corner_radius + egui::CornerRadius::same((ROOM / 2.0) as u8);
    // (none where the theme has none)
    let shadow = ui.visuals().popup_shadow;
    if shadow != egui::Shadow::NONE {
        let deep = egui::Shadow {
            offset: [0, 6],
            blur: 20,
            color: p.bar.gamma_multiply(0.7),
            ..shadow
        };
        ui.painter().add(deep.as_shape(rect, radius));
    }
    ui.painter().rect_filled(rect, radius, p.raised.to_opaque().gamma_multiply(0.85));
    let edge = egui::Stroke::new(1.0, p.raised.lerp_to_gamma(p.muted, 0.25));
    let edge = crate::ui::widgets::border_stroke(p, edge);
    ui.painter().rect(rect, radius, fill, edge, egui::StrokeKind::Inside);
}

/// The live dot: a ring that grows from it and fades, still under Reduce
/// animations.
pub(super) fn pulse(ui: &egui::Ui, at: egui::Pos2, color: egui::Color32, now: f64, reduced: bool) {
    if !reduced {
        let t = ((now % 1.8) / 1.8) as f32;
        ui.painter()
            .circle_filled(at, 4.0 + 7.0 * t, color.gamma_multiply(0.45 * (1.0 - t)));
    }
    ui.painter().circle_filled(at, 4.0, color);
}

/// A soft band of light crossing `rect` from left to right, again and again.
fn sweep(ui: &egui::Ui, rect: egui::Rect, color: egui::Color32, now: f64) {
    const BAND: f32 = 160.0;
    let t = ((now % SWEEP) / SWEEP) as f32;
    let middle = rect.left() - BAND + (rect.width() + BAND * 2.0) * t;
    let mut mesh = egui::Mesh::default();
    let clear = color.gamma_multiply(0.0);
    let lit = color.gamma_multiply(0.16);
    for (x, c) in [(middle - BAND, clear), (middle, lit), (middle + BAND, clear)] {
        mesh.colored_vertex(egui::pos2(x, rect.top()), c);
        mesh.colored_vertex(egui::pos2(x, rect.bottom()), c);
    }
    for b in [0u32, 2] {
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 1, b + 3, b + 2);
    }
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).add(mesh);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn text_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_rect(s, label)),
            _ => None,
        }
    }

    /// The import window around one row, driven by real clicks (shared with
    /// the LiveMesh card's tests).
    pub(in crate::imports::ui) struct Fixture {
        ctx: egui::Context,
        theme: crate::theme::Theme,
        world: crate::world::World,
        pub(in crate::imports::ui) imports: Imports,
        prefs: Preferences,
        pub(in crate::imports::ui) id: Uuid,
    }

    impl Fixture {
        pub(in crate::imports::ui) fn new() -> Self {
            Self::with(Entry::new(
                "box.dae".into(),
                Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
                Default::default(),
            ))
        }

        pub(in crate::imports::ui) fn with(entry: Entry) -> Self {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let id = entry.id;
            Self {
                ctx,
                theme,
                world: crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load())),
                imports: Imports {
                    open: true,
                    active: Some(id),
                    entries: vec![entry],
                    ..Default::default()
                },
                prefs: Default::default(),
                id,
            }
        }

        pub(in crate::imports::ui) fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Vec<Action>) {
            let mut actions = Vec::new();
            let output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 1000.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    actions = super::super::show(
                        ui.ctx(),
                        &self.theme.palette(),
                        &mut self.imports,
                        &mut self.prefs,
                        &self.world,
                        &Default::default(),
                    );
                },
            );
            (crate::ui::login::test_output(output), actions)
        }

        /// The LiveMesh card's line, as last drawn.
        pub(in crate::imports::ui) fn ctx(&self) -> &egui::Context {
            &self.ctx
        }

        pub(in crate::imports::ui) fn ctx_line(&self) -> String {
            self.ctx
                .data(|data| data.get_temp::<String>(egui::Id::unique("import_live_card")))
                .expect("the LiveMesh card")
        }

        fn status(&mut self) -> String {
            for _ in 0..3 {
                self.frame(Vec::new());
            }
            self.ctx
                .data(|data| data.get_temp::<String>(egui::Id::unique("import_try_status")))
                .expect("the band's line")
        }

        /// Clicks the button that reads `label`; the actions of the release.
        pub(in crate::imports::ui) fn click(&mut self, label: &str) -> Vec<Action> {
            let (output, _) = self.frame(Vec::new());
            let at = output
                .shapes
                .iter()
                .rev()
                .find_map(|s| text_rect(&s.shape, label))
                .unwrap_or_else(|| panic!("missing: {label}"))
                .center();
            let event = |pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                ]
            };
            let (_, mut actions) = self.frame(event(true));
            actions.extend(self.frame(event(false)).1);
            actions
        }

        /// Clicks at `at`; the actions of the press and the release.
        pub(in crate::imports::ui) fn click_at(&mut self, at: egui::Pos2) -> Vec<Action> {
            let event = |pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: Default::default(),
                    },
                ]
            };
            self.frame(Vec::new());
            let (_, mut actions) = self.frame(event(true));
            actions.extend(self.frame(event(false)).1);
            actions
        }
    }

    /// The cards fade by the share asked for, into the window's own ground:
    /// what is left of them, and the world's part, at each step.
    #[test]
    fn the_cards_fade_into_the_windows_own_ground() {
        let alpha = 230u8;
        let tint = f32::from(alpha) / 255.0;
        for share in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
            let blur = ground_blur(alpha, share);
            let left = (1.0 - blur) * (1.0 - tint * share);
            let world = blur * (1.0 - tint * share);
            assert!((left - (1.0 - share)).abs() < 1e-4, "{share}: {left} of the cards left");
            assert!((world - (1.0 - tint) * share).abs() < 1e-4, "{share}: {world} of the world");
        }
    }

    /// The dock's edge is a soft line, and the light border of every island
    /// in high contrast.
    #[test]
    fn the_dock_takes_the_high_contrast_border() {
        for high_contrast in [false, true] {
            let mut p = crate::theme::Theme::default().palette();
            p.high_contrast = high_contrast;
            let ctx = egui::Context::default();
            let output = ctx.run_ui(Default::default(), |ui| {
                let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(80.0, 30.0));
                float(ui, &p, rect, p.panel);
            });
            let edges: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => Some(rect.stroke.color),
                    _ => None,
                })
                .collect();
            crate::ui::login::test_output(output);
            assert_eq!(edges.len(), 1, "one edge");
            assert_eq!(edges[0] == p.muted_dim, high_contrast, "high contrast: {high_contrast}");
        }
    }

    #[test]
    fn the_band_offers_what_the_selection_allows_and_says_what_it_shows() {
        let mut f = Fixture::new();
        let id = f.id;
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-object-needed"), "nothing selected: why");
        let (output, _) = f.frame(Vec::new());
        let labels = |output: &egui::FullOutput, label: &str| output.shapes.iter().any(|s| text_rect(&s.shape, label).is_some());
        assert!(
            !labels(&output, aurora_i18n::tr!("import-try-selection")),
            "one button: the anchor while nothing is selected"
        );
        let anchor = f.click(aurora_i18n::tr!("import-try-create-preview"));
        assert!(
            anchor.iter().any(|a| matches!(a, Action::CreateAnchor(row) if *row == id)),
            "a preview anchor needs no selection"
        );
        // an object selected: the same button puts it on the selection
        f.imports.try_context.object = true;
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-ready"));
        let (output, _) = f.frame(Vec::new());
        assert!(!labels(&output, aurora_i18n::tr!("import-try-create-preview")));
        let put = f.click(aurora_i18n::tr!("import-try-selection"));
        assert!(put.iter().any(|a| matches!(a, Action::PutOnSelection(row) if *row == id)));
        // shown on one object through its twin
        let twin = f.imports.ensure_twin(id).expect("twin");
        f.imports.local_targets.insert(
            Uuid::new_v4(),
            crate::imports::local::Target {
                entry: twin,
                model: 0,
                use_scale: false,
                scene: false,
            },
        );
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-live"));
        let count = f.ctx.data(|data| data.get_temp::<String>(egui::Id::unique("import_try_count")));
        assert_eq!(
            count.as_deref(),
            Some(aurora_i18n::tr!("import-try-shown-count", count = 1).as_str())
        );
        assert_eq!(f.imports.visible_indices().len(), 1, "the twin is not a row of the queue");
        let button = f
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("import_try_off")))
            .expect("Remove Preview in the live tile");
        let off = f.click_at(button.center());
        assert!(off.iter().any(|a| matches!(a, Action::TakeOff(row) if *row == id)));
    }

    #[test]
    fn placing_offers_cancel_and_the_look_switch_picks_the_upload_look() {
        let mut f = Fixture::new();
        let id = f.id;
        let twin = f.imports.ensure_twin(id).expect("twin");
        f.imports.local_rez = Some(crate::imports::local::Rez {
            entry: twin,
            known: Default::default(),
            anchor: Some(crate::imports::local::Anchor::Armed),
            scale: None,
            point: None,
        });
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-placing-short"));
        let cancel = f.click(aurora_i18n::tr!("common-cancel"));
        assert!(cancel.iter().any(|a| matches!(a, Action::CancelAnchor(row) if *row == id)));
        f.imports.local_rez = None;
        assert!(f.imports.entries[0].full_look, "the file's whole materials at first");
        f.click(aurora_i18n::tr!("import-try-look-upload"));
        assert!(!f.imports.entries[0].full_look, "the upload's look");
        f.click(aurora_i18n::tr!("import-try-look-full"));
        assert!(f.imports.entries[0].full_look);
    }

    #[test]
    fn a_rigged_row_is_tried_on_a_worn_prim_only() {
        let mut f = Fixture::new();
        if let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source {
            let skeleton =
                aurora_assets::Skeleton::parse(include_bytes!("../../../assets/character/avatar_skeleton.xml")).expect("skeleton");
            **draft = crate::imports::mesh::Draft::new(
                aurora_assets::import_mesh::collada::parse(crate::imports::demo::tail_dae().as_bytes(), &skeleton).expect("rigged"),
                HashMap::new(),
            );
            draft.options.skin = true;
        }
        let id = f.id;
        f.imports.try_context.object = true;
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-worn-needed"), "an object is not enough");
        assert!(
            !f.click(aurora_i18n::tr!("import-try-on"))
                .iter()
                .any(|a| matches!(a, Action::TryOn(_)))
        );
        f.imports.try_context.worn = true;
        assert_eq!(f.status(), aurora_i18n::tr!("import-try-ready"));
        assert!(
            f.click(aurora_i18n::tr!("import-try-on"))
                .iter()
                .any(|a| matches!(a, Action::TryOn(row) if *row == id))
        );
    }

    /// Refresh turned on for a row of the queue watches its files from the
    /// stamps of their read, not as they are now: a version saved since the
    /// read is loaded at the first check. Asked of the disk, the save would
    /// look like what the row already shows.
    #[test]
    fn refresh_turned_on_watches_from_the_read_not_from_the_disk() {
        let mut f = Fixture::new();
        let read_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        let path = f.imports.entries[0].path.clone();
        f.imports.entries[0].read_stamp = vec![(path.clone(), Some((read_at, 7)))];
        f.frame(Vec::new());
        let button = f
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("import_try_refresh")))
            .expect("Refresh in the dock");
        f.click_at(button.center());
        let entry = &f.imports.entries[0];
        assert!(entry.local_live, "on");
        let watch = entry.watch.as_ref().expect("watched");
        assert_eq!(
            watch.stamp.iter().find(|(watched, _)| *watched == path).map(|(_, value)| *value),
            Some(Some((read_at, 7))),
            "the stamp of the read"
        );
    }
}

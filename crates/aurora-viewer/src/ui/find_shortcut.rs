// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatersearchreplace.cpp, newview/llfloatersearchreplace.h
//     Copyright (c) 2010-2013, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Who gets Ctrl+F. Three features ask for it:
//!
//! - the script editor, for its own find (LLFloaterScriptSearch);
//! - a window with a find bar over a conversation (Conversations, the
//!   history of a conversation), like LLFloaterSearchReplace on a chat
//!   history, or over a notecard's text (`inventory/find.rs`);
//! - "Search", the accelerator of Firestorm's menu (menu_viewer.xml),
//!   a shortcut of the viewer (`keybinds::Action::Search` by default).
//!
//! One rule decides, [`owner`]: an active script editor owns its shortcut
//! across its fields, controls and menus. Otherwise the find window whose
//! field has the keyboard wins; with the keyboard nowhere, the find window
//! under the pointer; else the viewer's shortcut. It is asked from
//! both ends with the same egui state: by a find window while it is drawn
//! ([`take`]), and by the app before it runs the viewer's shortcut bound to
//! these keys ([`window_takes_it`]). `scripts/focus.rs` tracks script
//! activation and dispatches the key after all editor commands have run.
//!
//! Each window of the viewer (its own, and each one outside it,
//! `outside.rs`) has its keyboard, its pointer and its layers: egui keeps
//! the focus per window, and draws a window outside on its own background
//! layer, the same layer id as the world's background in the viewer's
//! window. The rule is asked within one window, with the find windows drawn
//! in it only: a conversation outside never takes Ctrl+F pressed over the
//! world (#6494, #5571: the key then did nothing in the viewer's window).

use egui::{Id, LayerId, ViewportId};

/// Where the keyboard is when Ctrl+F is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyboard {
    /// In no field.
    Nowhere,
    /// In the active script editor, including its controls and popup menus.
    ScriptEditor,
    /// In a field of a window that has a find bar: the layer of that window.
    FindWindow(LayerId),
    /// In any other field (the chat bar, a filter, the search window…).
    Elsewhere,
}

/// What Ctrl+F does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The find of the script editor.
    ScriptEditor,
    /// The find bar of this window.
    FindWindow(LayerId),
    /// The viewer's shortcut on these keys: "Search" by default.
    Search,
}

/// The rule. `pointer` is the window with a find bar under the pointer, if
/// any: it only counts while the keyboard is nowhere, so that a field keeps
/// the shortcuts of its own window wherever the pointer rests.
pub fn owner(keyboard: Keyboard, pointer: Option<LayerId>) -> Owner {
    match (keyboard, pointer) {
        (Keyboard::ScriptEditor, _) => Owner::ScriptEditor,
        (Keyboard::FindWindow(window), _) | (Keyboard::Nowhere, Some(window)) => Owner::FindWindow(window),
        (Keyboard::Nowhere, None) | (Keyboard::Elsewhere, _) => Owner::Search,
    }
}

/// A window with a find bar, as it said on the last frame it was drawn.
#[derive(Clone)]
struct Claim {
    /// The window (egui's viewport) it is drawn in.
    viewport: ViewportId,
    layer: LayerId,
    /// Its fields: the keyboard in one of them is the keyboard in the window.
    fields: Vec<Id>,
    frame: u64,
    /// The rule gave it Ctrl+F on that frame, in its window: what a key
    /// its window outside hands on to the viewer is asked against.
    takes: bool,
}

fn claims_id() -> Id {
    Id::unique("find_shortcut_claims")
}

/// The windows with a find bar drawn on the last frame.
fn claims(ctx: &egui::Context) -> Vec<Claim> {
    // read outside the closure: the context is locked inside it
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let mut claims = ctx.data(|d| d.get_temp::<Vec<Claim>>(claims_id())).unwrap_or_default();
    claims.retain(|claim| claim.frame + 1 >= now);
    claims
}

fn claim(ctx: &egui::Context, layer: LayerId, fields: &[Id]) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let viewport = ctx.viewport_id();
    ctx.data_mut(|d| {
        let claims = d.get_temp_mut_or_default::<Vec<Claim>>(claims_id());
        claims.retain(|claim| (claim.viewport, claim.layer) != (viewport, layer) && claim.frame + 1 >= frame);
        claims.push(Claim {
            viewport,
            layer,
            fields: fields.to_vec(),
            frame,
            takes: false,
        });
    });
}

/// Note whether the rule gave Ctrl+F to the find window of `layer`, in the
/// window of the pass under way.
fn note_takes(ctx: &egui::Context, layer: LayerId, takes: bool) {
    let viewport = ctx.viewport_id();
    ctx.data_mut(|d| {
        let claims = d.get_temp_mut_or_default::<Vec<Claim>>(claims_id());
        if let Some(claim) = claims.iter_mut().find(|claim| (claim.viewport, claim.layer) == (viewport, layer)) {
            claim.takes = takes;
        }
    });
}

/// Who gets Ctrl+F now: the rule on where the keyboard and the pointer are,
/// in the window of the pass under way (the viewer's own between passes),
/// with the find windows drawn in that window only.
pub fn current_owner(ctx: &egui::Context) -> Owner {
    let viewport = ctx.viewport_id();
    let mut claims = claims(ctx);
    claims.retain(|claim| claim.viewport == viewport);
    let keyboard = if super::scripts::editor_focused(ctx) {
        Keyboard::ScriptEditor
    } else {
        match ctx.memory(|m| m.focused()) {
            None => Keyboard::Nowhere,
            Some(field) => match claims.iter().find(|claim| claim.fields.contains(&field)) {
                Some(claim) => Keyboard::FindWindow(claim.layer),
                None => Keyboard::Elsewhere,
            },
        }
    };
    let pointer = ctx
        .pointer_latest_pos()
        .and_then(|pos| ctx.layer_id_at(pos))
        .filter(|layer| claims.iter().any(|claim| claim.layer == *layer));
    owner(keyboard, pointer)
}

/// Ctrl+F was pressed for the find bar of the window this `ui` is in, whose
/// fields are `own`; the key is consumed when taken. To call on each frame
/// the window is drawn: it is also how the window is known to have a find
/// bar.
pub fn take(ui: &egui::Ui, own: &[Id]) -> bool {
    let ctx = ui.ctx();
    claim(ctx, ui.layer_id(), own);
    let takes = current_owner(ctx) == Owner::FindWindow(ui.layer_id());
    note_takes(ctx, ui.layer_id(), takes);
    takes && consume_find(ctx)
}

/// Consume a Ctrl/Cmd+F press, that exact chord: Ctrl+Shift+F is the viewer's
/// Friends shortcut, which egui's logical match (extra Shift ignored) would
/// otherwise take for a find.
pub fn consume_find(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let mut found = false;
        i.events.retain(|event| {
            let hit = matches!(event, egui::Event::Key { key: egui::Key::F, pressed: true, modifiers, .. }
                if modifiers.matches_exact(egui::Modifiers::COMMAND));
            found |= hit;
            !hit
        });
        found
    })
}

/// A window keeps Ctrl+F for its own find: the viewer's shortcut on these
/// keys does not run. `outside`: the key was pressed in that window outside
/// the viewer's, which handed it on (a key none of its fields reads):
/// asked as that window's last pass answered, where its own keyboard and
/// pointer were. `None`: pressed in the viewer's own window.
pub fn window_takes_it(ctx: &egui::Context, outside: Option<ViewportId>) -> bool {
    match outside {
        Some(viewport) if viewport != ViewportId::ROOT => {
            super::scripts::editor_focused(ctx) || claims(ctx).iter().any(|claim| claim.viewport == viewport && claim.takes)
        }
        _ => current_owner(ctx) != Owner::Search,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::elide_tests::Frames;

    fn window(name: &str) -> LayerId {
        LayerId::new(egui::Order::Middle, Id::unique(name))
    }

    #[test]
    fn the_field_with_the_keyboard_then_the_pointer_then_the_viewer() {
        let (conversations, history) = (window("conversations"), window("chat_history"));
        // a focused text field's owner wins, wherever the pointer is
        for pointer in [None, Some(conversations)] {
            assert_eq!(owner(Keyboard::ScriptEditor, pointer), Owner::ScriptEditor);
            assert_eq!(owner(Keyboard::FindWindow(history), pointer), Owner::FindWindow(history));
        }
        assert_eq!(owner(Keyboard::FindWindow(conversations), None), Owner::FindWindow(conversations));
        // the keyboard nowhere: the conversation under the pointer
        assert_eq!(owner(Keyboard::Nowhere, Some(conversations)), Owner::FindWindow(conversations));
        // nothing focused, the pointer elsewhere: "Search"
        assert_eq!(owner(Keyboard::Nowhere, None), Owner::Search);
        // another field (chat bar, inventory filter, the search window's own)
        // leaves the viewer its shortcut, even with the pointer on a conversation
        assert_eq!(owner(Keyboard::Elsewhere, None), Owner::Search);
        assert_eq!(owner(Keyboard::Elsewhere, Some(conversations)), Owner::Search);
    }

    const FIND_FIELD: &str = "find_field";
    const OTHER_FIELD: &str = "other_field";
    const ON_FIND_WINDOW: egui::Pos2 = egui::pos2(150.0, 150.0);
    const ON_OTHER_WINDOW: egui::Pos2 = egui::pos2(750.0, 150.0);
    const ON_WORLD: egui::Pos2 = egui::pos2(450.0, 700.0);

    /// Frames of a window with a find bar beside another window, the
    /// pointer on `pointer` and the keyboard in `keyboard`; then what the
    /// app is told before it runs its shortcut, and whether the find window
    /// takes Ctrl+F on the frame that follows: never both, never neither.
    fn ctrl_f(pointer: egui::Pos2, keyboard: Option<&str>, find_window_shown: bool) -> (bool, bool) {
        let mut frames = Frames::new();
        let mut taken = false;
        let mut frame = |frames: &mut Frames, events: Vec<egui::Event>| {
            let (mut find, mut other) = (String::new(), String::new());
            frames.run(events, |ui| {
                let ctx = ui.ctx().clone();
                if let Some(field) = keyboard {
                    ctx.memory_mut(|m| m.request_focus(Id::unique(field)));
                }
                let area = |name: &str, x: f32| egui::Area::new(Id::unique(name)).fixed_pos(egui::pos2(x, 0.0));
                if find_window_shown {
                    area("find", 0.0).show(&ctx, |ui| {
                        ui.set_min_size(egui::vec2(300.0, 300.0));
                        ui.add(egui::TextEdit::singleline(&mut find).id(Id::unique(FIND_FIELD)));
                        taken = take(ui, &[Id::unique(FIND_FIELD)]);
                    });
                }
                area("other", 600.0).show(&ctx, |ui| {
                    ui.set_min_size(egui::vec2(300.0, 300.0));
                    ui.add(egui::TextEdit::singleline(&mut other).id(Id::unique(OTHER_FIELD)));
                });
            });
        };
        frame(&mut frames, vec![egui::Event::PointerMoved(pointer)]);
        frame(&mut frames, Vec::new());
        // the key arrives between two frames: the app asks first
        let yields = window_takes_it(&frames.ctx, None);
        let key = egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&mut frames, vec![key]);
        (yields, taken)
    }

    /// Ctrl+Shift+F is the viewer's Friends shortcut: a find never takes it.
    #[test]
    fn a_find_takes_only_the_exact_ctrl_f_chord() {
        let press = |modifiers: egui::Modifiers| {
            let mut frames = Frames::new();
            let mut taken = false;
            let key = egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            frames.run(vec![key], |ui| taken = consume_find(ui.ctx()));
            taken
        };
        assert!(press(egui::Modifiers::COMMAND));
        assert!(!press(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT));
        assert!(!press(egui::Modifiers::COMMAND | egui::Modifiers::ALT));
    }

    #[test]
    fn the_app_and_the_find_window_agree_on_each_press() {
        // the keyboard in the find window: its find bar
        assert_eq!(ctrl_f(ON_OTHER_WINDOW, Some(FIND_FIELD), true), (true, true));
        // the keyboard nowhere, the pointer over the find window: its find bar
        assert_eq!(ctrl_f(ON_FIND_WINDOW, None, true), (true, true));
        // the keyboard nowhere, the pointer elsewhere: the viewer's shortcut
        assert_eq!(ctrl_f(ON_OTHER_WINDOW, None, true), (false, false));
        assert_eq!(ctrl_f(ON_WORLD, None, true), (false, false));
        // the keyboard in another field: the viewer's shortcut
        assert_eq!(ctrl_f(ON_FIND_WINDOW, Some(OTHER_FIELD), true), (false, false));
        // no find window on screen: nothing to yield to
        assert_eq!(ctrl_f(ON_FIND_WINDOW, None, false), (false, false));
    }

    /// A window that is no longer drawn stops taking the shortcut.
    #[test]
    fn a_closed_find_window_gives_the_shortcut_back() {
        let mut frames = Frames::new();
        let frame = |frames: &mut Frames, shown: bool| {
            frames.run(vec![egui::Event::PointerMoved(ON_FIND_WINDOW)], |ui| {
                let ctx = ui.ctx().clone();
                if shown {
                    egui::Area::new(Id::unique("find")).fixed_pos(egui::Pos2::ZERO).show(&ctx, |ui| {
                        ui.set_min_size(egui::vec2(300.0, 300.0));
                        take(ui, &[]);
                    });
                }
            });
        };
        frame(&mut frames, true);
        frame(&mut frames, true);
        assert!(window_takes_it(&frames.ctx, None));
        frame(&mut frames, false);
        assert!(!window_takes_it(&frames.ctx, None));
    }

    /// A conversation in a window outside the viewer's (an egui viewport of
    /// its own, drawn on that window's background layer, the layer id of the
    /// world's background in the viewer's window), the keyboard left in its
    /// chat field, then a click on the world (#6494, #5571): Ctrl+F pressed
    /// over the world is the viewer's Search, and the window outside does
    /// not take it. A Ctrl+F its window hands on (the pointer over it, the
    /// keyboard nowhere in it) is its own, not the Search too.
    #[test]
    fn a_find_window_outside_takes_ctrl_f_in_its_own_window_only() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;
        const FIELD: &str = "find_shortcut_outside_field";
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let outside = ViewportId::from_hash_of("find_shortcut_outside");
        let pending: Rc<RefCell<Vec<egui::Event>>> = Rc::default();
        let for_pass = pending.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let egui::ImmediateViewport {
                ids, mut viewport_ui_cb, ..
            } = viewport;
            let info = egui::ViewportInfo {
                parent: Some(ids.parent),
                ..Default::default()
            };
            let input = egui::RawInput {
                viewport_id: ids.this,
                viewports: std::iter::once((ids.this, info)).collect(),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                events: std::mem::take(&mut *for_pass.borrow_mut()),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| viewport_ui_cb(ui));
            out.textures_delta.clear();
        });
        let taken = Rc::new(Cell::new(false));
        let focus_outside = Rc::new(Cell::new(false));
        let frame = |root: Vec<egui::Event>, inside: Vec<egui::Event>| {
            *pending.borrow_mut() = inside;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0))),
                events: root,
                ..Default::default()
            };
            let (taken, focus_outside) = (taken.clone(), focus_outside.clone());
            let mut out = ctx.run_ui(input, |ui| {
                // the world, on the background of the viewer's window
                ui.interact(ui.max_rect(), Id::unique("find_shortcut_world"), egui::Sense::click());
                ui.ctx()
                    .show_viewport_immediate(outside, egui::ViewportBuilder::default(), |ui, _| {
                        let mut text = String::new();
                        ui.add(egui::TextEdit::singleline(&mut text).id(Id::unique(FIELD)));
                        if focus_outside.take() {
                            ui.ctx().memory_mut(|m| m.request_focus(Id::unique(FIELD)));
                        }
                        taken.set(take(ui, &[Id::unique(FIELD)]));
                    });
            });
            out.textures_delta.clear();
        };
        let ctrl_f = || egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        // the keyboard in the window outside, then the pointer over the world
        focus_outside.set(true);
        frame(Vec::new(), vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))]);
        frame(vec![egui::Event::PointerMoved(ON_WORLD)], vec![egui::Event::PointerGone]);
        frame(Vec::new(), Vec::new());
        // the same layer id on both sides: what the rule mixed up
        assert_eq!(ctx.layer_id_at(ON_WORLD), Some(LayerId::background()));
        assert!(!window_takes_it(&ctx, None), "Ctrl+F over the world is the Search");
        frame(vec![ctrl_f()], Vec::new());
        assert!(!taken.get(), "nor does the window outside take it");
        // the keyboard nowhere in the window outside, the pointer over it:
        // a Ctrl+F it hands on is its own, and only its own
        frame(
            Vec::new(),
            vec![egui::Event::PointerButton {
                pos: egui::pos2(390.0, 290.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(
            Vec::new(),
            vec![egui::Event::PointerButton {
                pos: egui::pos2(390.0, 290.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(Vec::new(), vec![egui::Event::PointerMoved(egui::pos2(200.0, 150.0))]);
        frame(Vec::new(), Vec::new());
        assert!(window_takes_it(&ctx, Some(outside)), "handed on by its window");
        assert!(!window_takes_it(&ctx, None), "the viewer's window keeps its own rule");
        frame(Vec::new(), vec![ctrl_f()]);
        assert!(taken.get());
    }
}

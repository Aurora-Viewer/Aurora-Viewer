// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llkeyboardwin32.cpp, llwindow/llkeyboardwin32.h,
//   llui/llmenugl.cpp, llui/llmenugl.h, newview/lltoolbrush.cpp,
//   newview/lltoolbrush.h, newview/lltoolmgr.cpp, newview/lltoolmgr.h,
//   newview/llviewerinput.cpp, newview/llviewerinput.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, build check)
//   newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! One command table for native input ownership and egui build actions.
//! LLViewerInput::scanKey (indra/newview/llviewerinput.cpp) leaves keys
//! handled by menu_viewer.xml accelerators out of held movement controls.

use super::{BuildSettings, BuildTool, Tool, World};
use crate::keybinds::{EditHistory, Input, Mods};
use egui::Key;
use glam::Vec3;
use std::collections::HashSet;
use winit::keyboard::{Key as NativeKey, KeyCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    History(EditHistory),
    ToggleBuild,
    Open(Tool),
    GridOptions,
    Close,
    Delete,
    Duplicate,
    Link,
    Unlink,
    EditLinked,
    Snap,
    SelectionGrid,
    SnapXy,
    /// "Place on surface" on or off.
    Place,
    SelectPart {
        next: bool,
        include: bool,
    },
}

/// Ctrl+1–5 follow the key position when the event carries one. The Legacy
/// Viewer's LLKeyboardWin32 constructor (indra/llwindow/llkeyboardwin32.cpp)
/// maps the number row and numpad by virtual key, and menu_viewer.xml binds
/// Focus through Land to `control|1` through `control|5`. Letters stay on
/// the typed character, so a quote key that is not in the 4 position does
/// not open Create.
pub(super) fn position_key(key: Key, physical: Option<Key>) -> Key {
    match physical {
        Some(digit @ (Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5)) => digit,
        _ => key,
    }
}

impl Shortcut {
    /// `photo`: over the photo mode, whose Escape goes by steps of its own
    /// (`edit_escape`, app/photo_edit.rs): never the tools' Close.
    pub fn from_key(key: Key, mods: Mods, open: bool, photo: bool) -> Option<Self> {
        if let Some(history) = EditHistory::from_key(key, mods) {
            return Some(Self::History(history));
        }
        if mods.alt {
            return None;
        }
        Some(match (key, mods.ctrl, mods.shift) {
            (Key::B, true, false) => Self::ToggleBuild,
            (Key::Num1, true, false) => Self::Open(Tool::Focus),
            (Key::Num2, true, false) => Self::Open(Tool::Grab),
            (Key::Num3, true, false) => Self::Open(Tool::Edit),
            (Key::Num4, true, false) => Self::Open(Tool::Create),
            (Key::Num5, true, false) => Self::Open(Tool::Land),
            (Key::B, true, true) => Self::GridOptions,
            _ if !open => return None,
            (Key::Escape, false, false) if !photo => Self::Close,
            (Key::Delete, false, false) => Self::Delete,
            (Key::D, true, false) => Self::Duplicate,
            (Key::L, true, false) => Self::Link,
            (Key::L, true, true) => Self::Unlink,
            (Key::E, true, true) => Self::EditLinked,
            (Key::G, false, false) => Self::Snap,
            (Key::G, false, true) => Self::SelectionGrid,
            (Key::X, false, true) => Self::SnapXy,
            (Key::P, false, false) => Self::Place,
            (Key::Period, true, include) => Self::SelectPart { next: true, include },
            (Key::Comma, true, include) => Self::SelectPart { next: false, include },
            _ => return None,
        })
    }

    /// Consume the physical hold before movement/gestures see the press.
    /// Text/media still receive their native events; only history remains
    /// reserved when another UI control owns the keyboard.
    pub fn take_native_key(
        key: &NativeKey,
        code: KeyCode,
        mods: Mods,
        open: bool,
        photo: bool,
        build_keyboard: bool,
        down: &mut HashSet<Input>,
    ) -> Option<Self> {
        let key = crate::keybinds::native_shortcut_key(key, code)?;
        let command = if build_keyboard {
            Self::from_key(key, mods, open, photo)?
        } else {
            Self::History(EditHistory::from_key(key, mods)?)
        };
        down.remove(&Input::key(code));
        Some(command)
    }

    /// Whether the build tools run this press (`take_native_key`'s
    /// command). They read it from egui (`shortcuts`): a viewer shortcut
    /// bound to the same chord must not keep it from egui then, as Ctrl+L,
    /// the address bar, kept Link from the build tools.
    pub fn takes_press(key: &NativeKey, code: KeyCode, mods: Mods, open: bool, photo: bool, build_keyboard: bool) -> bool {
        build_keyboard
            && crate::keybinds::native_shortcut_key(key, code).is_some_and(|key| Self::from_key(key, mods, open, photo).is_some())
    }

    /// Build navigation shortcuts (`Ctrl+B`, `Ctrl+1..5`) that still run when
    /// a non-text control inside a Build floater holds keyboard focus.
    pub fn runs_under_build_focus(self) -> bool {
        matches!(self, Self::ToggleBuild | Self::Open(_))
    }

    pub fn take_build_nav_key(
        key: &NativeKey,
        code: KeyCode,
        mods: Mods,
        open: bool,
        photo: bool,
        down: &mut HashSet<Input>,
    ) -> Option<Self> {
        let key = crate::keybinds::native_shortcut_key(key, code)?;
        let command = Self::from_key(key, mods, open, photo).filter(|s| s.runs_under_build_focus())?;
        down.remove(&Input::key(code));
        Some(command)
    }

    pub fn takes_build_nav_press(key: &NativeKey, code: KeyCode, mods: Mods, open: bool, photo: bool) -> bool {
        crate::keybinds::native_shortcut_key(key, code)
            .and_then(|key| Self::from_key(key, mods, open, photo))
            .is_some_and(Self::runs_under_build_focus)
    }

    /// Whether the shortcut keeps its key from the gestures. Menu
    /// accelerators go before gestures, but a disabled menu item lets its
    /// key through (LLViewerWindow::handleKey, LLMenuItemCallGL::
    /// handleAcceleratorKey): Undo / Redo only take Ctrl+Z / Ctrl+Y while
    /// there is an edit to undo, here while the build tools are open.
    pub fn takes_gesture_key(self, open: bool) -> bool {
        open || !matches!(self, Self::History(_))
    }

    /// The build shortcut that keeps a gesture's key (Second Life KEY and
    /// MASK) from playing it in the world: `always`, or only while the
    /// build tools are open. For the gesture editor's warning.
    pub fn for_gesture_key(key: u8, mask: u32, open: bool) -> Option<Self> {
        let name = match key {
            0x86 => "Escape".to_owned(),
            0x88 => "Delete".to_owned(),
            // a press always gives the capital letter (keys::from_event)
            b'a'..=b'z' => return None,
            33..=126 => char::from(key).to_string(),
            _ => return None,
        };
        let mods = Mods {
            ctrl: mask == 1,
            shift: mask == 4,
            alt: false,
        };
        Self::from_key(Key::from_name(&name)?, mods, open, false).filter(|s| s.takes_gesture_key(open))
    }

    pub(super) fn run(self, tool: &mut BuildTool, world: &mut World, settings: &mut BuildSettings) {
        match self {
            Self::History(_) if !tool.open => {}
            Self::History(history) => {
                // LLToolBrushLand has UndoLand only: redo must not reach
                // an object selection left over from another tool.
                if tool.tool == Tool::Land {
                    if history == EditHistory::Undo {
                        let mut commands = Vec::new();
                        tool.land.undo(&mut commands);
                        for command in commands {
                            tool.send(command);
                        }
                    }
                } else {
                    tool.undo(world, history == EditHistory::Redo);
                }
            }
            // LLToolMgr::canEdit: no way into the build window under @edit
            // and @rez (BuildTool::bar_click)
            Self::ToggleBuild => {
                let can_build = world.rlva_can_build();
                tool.bar_click(None, true, can_build, world, settings);
            }
            Self::Open(which) => {
                let can_build = world.rlva_can_build();
                tool.bar_click(Some(which), false, can_build, world, settings);
            }
            Self::GridOptions => tool.ui.grid_options_open = !tool.ui.grid_options_open,
            // Esc first turns "Place on surface" off
            Self::Close if tool.place.active => tool.toggle_place(world),
            Self::Close => tool.close(world, settings),
            Self::Delete => tool.ui.object_delete = tool.request_delete(world),
            Self::Duplicate => tool.duplicate(world, settings, Vec3::new(0.5, 0.5, 0.0), true),
            Self::Link => {
                if tool.can_link(world) {
                    tool.link(world);
                }
            }
            Self::Unlink => tool.unlink(world),
            Self::EditLinked => {
                let on = !settings.edit_linked;
                tool.set_edit_linked(world, settings, on);
            }
            Self::Snap => settings.set_snap_mode(if settings.snap {
                crate::build::SnapMode::Off
            } else {
                crate::build::SnapMode::Grid
            }),
            Self::SelectionGrid => tool.use_selection_for_grid(world, settings),
            Self::SnapXy => tool.snap_xy_to_grid(world, settings),
            // the button only shows with the object snap
            Self::Place if settings.snap_mode() == crate::build::SnapMode::Objects => tool.toggle_place(world),
            Self::Place => {}
            Self::SelectPart { next, include } => tool.select_next_part(world, settings, next, include),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gestures::keys;

    #[test]
    fn in_photo_mode_escape_is_not_the_tools_close() {
        let none = Mods::default();
        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        assert_eq!(Shortcut::from_key(Key::Escape, none, true, false), Some(Shortcut::Close));
        assert_eq!(Shortcut::from_key(Key::Escape, none, true, true), None);
        for (key, mods) in [(Key::B, ctrl), (Key::Delete, none), (Key::Z, ctrl), (Key::Num3, ctrl)] {
            let usual = Shortcut::from_key(key, mods, true, false);
            assert!(usual.is_some());
            assert_eq!(Shortcut::from_key(key, mods, true, true), usual, "{key:?}");
        }
    }

    #[test]
    fn ctrl_d_uses_the_current_rez_group_preference() {
        use aurora_net::{NetCommand, NetEvent, build::BuildCmd};
        use std::sync::Arc;
        use uuid::Uuid;

        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
            world.apply(event);
        }
        for event in crate::demo::demo_reply(&NetCommand::RequestGroups) {
            world.apply(event);
        }
        let land = world.groups.groups[0].id;
        let active = Uuid::from_u128(8800);
        let nil = Uuid::nil();
        let source = world.objects.index_of_uuid(&crate::demo::action_id(99610)).unwrap();
        world.objects.get_mut(source).unwrap().update_flags |= crate::ui::context::flags::OBJECT_COPY;
        let mut tool = BuildTool::default();
        tool.open_build(Tool::Edit);
        let mut settings = BuildSettings::default();
        let shortcut = Shortcut::from_key(
            Key::D,
            Mods {
                ctrl: true,
                ..Default::default()
            },
            true,
            false,
        )
        .unwrap();
        assert_eq!(shortcut, Shortcut::Duplicate);
        for (active, parcel, under_land, expected) in [
            (active, Some(land), true, land),
            (active, Some(land), false, active),
            (active, Some(Uuid::from_u128(8899)), true, active),
            (active, Some(nil), true, active),
            (active, None, true, active),
            (nil, Some(land), true, land),
            (nil, Some(land), false, nil),
            (nil, None, true, nil),
        ] {
            world.apply(NetEvent::ActiveGroup {
                id: active,
                name: "Active group".into(),
                title: "Builder".into(),
            });
            world.parcel = parcel.map(|group_id| {
                Arc::new(aurora_net::ParcelInfo {
                    group_id,
                    ..Default::default()
                })
            });
            settings.rez_under_land_group = under_land;
            tool.click_select(&mut world, &settings, Some(source), false);
            tool.out.clear();
            shortcut.run(&mut tool, &mut world, &mut settings);
            let copies: Vec<_> = tool
                .out
                .iter()
                .filter_map(|command| match command {
                    NetCommand::Build(BuildCmd::Duplicate {
                        group_id,
                        local_ids,
                        offset,
                        flags,
                        ..
                    }) => Some((*group_id, local_ids, *offset, *flags)),
                    _ => None,
                })
                .collect();
            assert_eq!(copies.len(), 1);
            let (group, ids, offset, flags) = copies[0];
            assert_eq!(group, expected);
            assert_eq!(ids, &[99610]);
            assert_eq!(offset, Vec3::new(0.5, 0.5, 0.0));
            assert_eq!(flags, crate::build::FLAGS_CREATE_SELECTED);
            assert!(tool.selection.is_empty(), "the simulator selects the new copy");
        }
    }

    /// Every gesture shortcut the editor offers that a build shortcut keeps,
    /// as the Legacy Viewer's menus keep them (#915): Undo / Redo only while
    /// the build tools are open, Build and its tools always.
    #[test]
    fn the_build_shortcuts_keep_these_gesture_keys() {
        let taken = |open: bool| -> Vec<String> {
            keys::choices()
                .flat_map(|key| [0, 4, 1].map(|mask| (key, mask)))
                .filter(|&(key, mask)| Shortcut::for_gesture_key(key, mask, open).is_some())
                .map(|(key, mask)| keys::shortcut(key, mask))
                .collect()
        };
        let ctrl = |key: &str| format!("{}{key}", keys::shortcut_prefix(1));
        assert_eq!(taken(false), [ctrl("1"), ctrl("2"), ctrl("3"), ctrl("4"), ctrl("5"), ctrl("B")]);
        let mut building = taken(true);
        building.sort();
        let shift = aurora_i18n::tr!("keybinds-shift-2");
        let mut expected: Vec<String> = [
            ctrl(","),
            ctrl("."),
            ctrl("1"),
            ctrl("2"),
            ctrl("3"),
            ctrl("4"),
            ctrl("5"),
            ctrl("B"),
            ctrl("D"),
            ctrl("L"),
            ctrl("Y"),
            ctrl("Z"),
            "G".into(),
            "P".into(),
        ]
        .into_iter()
        .chain([format!("{shift}G"), format!("{shift}X"), keys::label(0x86), keys::label(0x88)])
        .collect();
        expected.sort();
        assert_eq!(building, expected);
    }

    /// The real key path agrees: Ctrl+Z is an editing shortcut in any
    /// layout, but it keeps its key from the gestures only while the build
    /// tools are open; Ctrl+B always opens them.
    #[test]
    fn undo_leaves_its_key_to_the_gestures_while_the_build_tools_are_closed() {
        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        for (letter, code) in [("z", KeyCode::KeyZ), ("z", KeyCode::KeyW), ("y", KeyCode::KeyY)] {
            let key = NativeKey::Character(letter.into());
            let mut down = HashSet::new();
            let shortcut = Shortcut::take_native_key(&key, code, ctrl, false, false, true, &mut down).expect("editing shortcut");
            assert!(matches!(shortcut, Shortcut::History(_)));
            assert!(!shortcut.takes_gesture_key(false), "Ctrl+{letter} with the build tools closed");
            assert!(shortcut.takes_gesture_key(true), "Ctrl+{letter} while building");
        }
        let mut down = HashSet::new();
        let build = Shortcut::take_native_key(
            &NativeKey::Character("b".into()),
            KeyCode::KeyB,
            ctrl,
            false,
            false,
            true,
            &mut down,
        );
        assert_eq!(build, Some(Shortcut::ToggleBuild));
        assert!(Shortcut::ToggleBuild.takes_gesture_key(false));
    }

    /// Ctrl+L is Link while building and the address bar otherwise: the
    /// build tools take the press while they are open, so that the viewer's
    /// binding does not keep it from egui, where they read it (human
    /// report, 2026-11-26).
    #[test]
    fn ctrl_l_links_while_building_and_leaves_the_address_bar_otherwise() {
        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        let l = NativeKey::Character("l".into());
        assert_eq!(
            crate::keybinds::KeyBindings::default().triggered(&Input::key(KeyCode::KeyL), ctrl),
            Some(crate::keybinds::Action::AddressBar)
        );
        assert!(Shortcut::takes_press(&l, KeyCode::KeyL, ctrl, true, false, true));
        assert!(
            !Shortcut::takes_press(&l, KeyCode::KeyL, ctrl, false, false, true),
            "build tools closed"
        );
        assert!(
            !Shortcut::takes_press(&l, KeyCode::KeyL, ctrl, true, false, false),
            "a field has the keyboard"
        );
        let mut down = HashSet::new();
        assert_eq!(
            Shortcut::take_native_key(&l, KeyCode::KeyL, ctrl, true, false, true, &mut down),
            Some(Shortcut::Link)
        );
    }

    /// "Place on surface" goes with the object snap, as its button: P does
    /// nothing under another snap, and leaving the object snap ends it.
    #[test]
    fn place_on_surface_goes_with_the_object_snap() {
        use std::sync::Arc;
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let eye = glam::Vec3::new(132.0, 126.0, 0.0);
        for event in crate::demo::events().into_iter().chain(crate::demo::object_snap::events_at(eye)) {
            world.apply(event);
        }
        // the object snap scene's blue cube, ours and unlinked
        let source = world
            .objects
            .iter()
            .find_map(|(i, o)| (o.key.local_id == 87701).then_some(i))
            .unwrap();
        let mut tool = BuildTool::default();
        tool.open_build(Tool::Edit);
        let mut settings = BuildSettings::default();
        tool.click_select(&mut world, &settings, Some(source), false);
        assert!(tool.can_place(&world));
        for mode in [crate::build::SnapMode::Off, crate::build::SnapMode::Grid] {
            settings.set_snap_mode(mode);
            Shortcut::Place.run(&mut tool, &mut world, &mut settings);
            assert!(!tool.place.active, "{mode:?}");
        }
        settings.set_snap_mode(crate::build::SnapMode::Objects);
        Shortcut::Place.run(&mut tool, &mut world, &mut settings);
        assert!(tool.place.active);
        settings.set_snap_mode(crate::build::SnapMode::Grid);
        tool.update(&mut world, &settings, None, (0.0, 0.0), false, Default::default());
        assert!(!tool.place.active, "the grid snap ends it");
    }

    /// French AZERTY types `'` on the key in the 4 position. The number row
    /// follows that position (LLKeyboardWin32 constructor,
    /// indra/llwindow/llkeyboardwin32.cpp; menu_viewer.xml control|1…5).
    #[test]
    fn azerty_number_row_follows_the_key_position() {
        let quote = NativeKey::Character("'".into());
        for (code, num) in [
            (KeyCode::Digit1, Key::Num1),
            (KeyCode::Digit2, Key::Num2),
            (KeyCode::Digit3, Key::Num3),
            (KeyCode::Digit4, Key::Num4),
            (KeyCode::Digit5, Key::Num5),
            (KeyCode::Numpad4, Key::Num4),
        ] {
            assert_eq!(
                crate::keybinds::native_shortcut_key(&quote, code),
                Some(num),
                "{code:?} follows the key position, not the typed quote"
            );
        }
        assert_eq!(
            crate::keybinds::native_shortcut_key(&NativeKey::Character("4".into()), KeyCode::Digit4),
            Some(Key::Num4),
            "QWERTY Digit4 already is Num4"
        );
        assert_eq!(
            crate::keybinds::native_shortcut_key(&NativeKey::Character("b".into()), KeyCode::KeyB),
            Some(Key::B)
        );
        assert_eq!(
            crate::keybinds::native_shortcut_key(&quote, KeyCode::Quote),
            Some(Key::Quote),
            "a quote key that is not in the 4 position stays Quote"
        );
    }

    /// Ctrl+4 opens Create and leaves the physical hold out of movement.
    /// The gesture path runs only when this returns nothing that keeps the key.
    #[test]
    fn azerty_ctrl_digit4_opens_create_and_drops_the_hold() {
        let ctrl = Mods {
            ctrl: true,
            ..Default::default()
        };
        let quote = NativeKey::Character("'".into());
        let mut down = HashSet::from([Input::key(KeyCode::Digit4)]);
        assert_eq!(
            Shortcut::take_native_key(&quote, KeyCode::Digit4, ctrl, false, false, true, &mut down),
            Some(Shortcut::Open(Tool::Create))
        );
        assert!(!down.contains(&Input::key(KeyCode::Digit4)), "Ctrl+4 must not stay a held move");
        let mut typed = HashSet::from([Input::key(KeyCode::Digit4)]);
        assert_eq!(
            Shortcut::take_native_key(&quote, KeyCode::Digit4, Mods::default(), false, false, true, &mut typed),
            None,
            "Digit4 without Ctrl still types"
        );
        assert!(typed.contains(&Input::key(KeyCode::Digit4)));
        let shifted = Mods {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            Shortcut::take_native_key(&quote, KeyCode::Digit4, shifted, false, false, true, &mut HashSet::new()),
            None,
            "Shift+Digit4 is not a build tool"
        );
    }

    /// The egui dispatcher sees logical Quote and physical Num4 for that key.
    #[test]
    fn azerty_quote_on_digit4_opens_create_in_the_build_frame() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut tool = BuildTool::default();
        let mut settings = BuildSettings::default();
        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key: Key::Quote,
                        physical_key: Some(Key::Num4),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                ],
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                super::super::shortcuts(ui.ctx(), &mut tool, &mut world, &mut settings);
                assert_eq!(tool.tool, Tool::Create);
                assert!(tool.open);
                assert!(!ui.input(|i| i.key_pressed(Key::Quote)), "the typed quote is consumed");
            },
        );
        output.textures_delta.clear();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut tool = BuildTool::default();
        let mut settings = BuildSettings::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Quote,
                    physical_key: Some(Key::Quote),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                super::super::shortcuts(ui.ctx(), &mut tool, &mut world, &mut settings);
            },
        );
        output.textures_delta.clear();
        assert!(!tool.open, "a real quote key does not open Create");
        assert_ne!(tool.tool, Tool::Create);
    }

    #[test]
    fn keyboard_build_flow_opens_create_rezzes_in_front_and_toggles_physical_and_temp() {
        use aurora_net::build::BuildCmd;
        use std::sync::Arc;

        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
            world.apply(event);
        }
        let mut tool = BuildTool::default();
        let mut settings = BuildSettings::default();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };

        let run_shortcuts = |tool: &mut BuildTool, world: &mut World, settings: &mut BuildSettings, events: Vec<egui::Event>| {
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    super::super::shortcuts(ui.ctx(), tool, world, settings);
                },
            );
            let _ = crate::ui::login::test_output(out);
        };

        // 1. Ctrl+4 opens Build directly in Create mode, even with create_opens_main = false.
        settings.create_opens_main = false;
        run_shortcuts(
            &mut tool,
            &mut world,
            &mut settings,
            vec![egui::Event::Key {
                key: Key::Num4,
                physical_key: Some(Key::Num4),
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            }],
        );
        assert!(tool.open, "Ctrl+4 opens Build");
        assert!(
            !tool.main_open,
            "create_opens_main = false leaves inspector closed before placement"
        );
        assert_eq!(tool.tool, Tool::Create, "Ctrl+4 activates Create tool");

        // 2. Activating Create's placement (`place_in_front`, called by the Create button)
        //    rezzes a selected prim ~1.5 m in front of the avatar, opens main_open, and switches to Object tab (5).
        let before_pos = world.agent.position;
        let fwd = world.agent.body_rotation() * Vec3::X;
        let flat_fwd = Vec3::new(fwd.x, fwd.y, 0.0).normalize_or(Vec3::X);
        tool.out.clear();
        assert!(tool.place_in_front(&mut world, &settings), "place_in_front succeeds");
        let added = tool.out.iter().find_map(|cmd| match cmd {
            aurora_net::NetCommand::Build(BuildCmd::Add(prim)) => Some(prim.clone()),
            _ => None,
        });
        let added = added.expect("place_in_front emits BuildCmd::Add");
        assert!(tool.main_open, "successful placement opens inspector when keep_tool is false");
        assert_ne!(
            added.add_flags & crate::build::FLAGS_CREATE_SELECTED,
            0,
            "new prim requests selection"
        );
        assert!(added.bypass_raycast, "keyboard placement bypasses pointer raycast");
        assert_eq!(added.ray_start, added.ray_end, "matches App::rez_platform ObjectAdd contract");
        let off = world.region_offset(added.handle).unwrap_or(Vec3::ZERO);
        let placed = added.ray_end + off;
        let delta = Vec3::new(placed.x - before_pos.x, placed.y - before_pos.y, 0.0);
        assert!((delta.length() - 1.5).abs() < 0.05, "placed ~1.5 m ahead: {delta:?}");
        assert!(delta.normalize().dot(flat_fwd) > 0.99, "placed in front of avatar");
        assert!(
            placed.z >= before_pos.z - 1e-3,
            "never pushed downward below avatar/platform height: placed={placed:?}, agent={before_pos:?}"
        );
        assert_eq!(tool.tab, 5, "switches to Object tab so Tab reaches Physical/Temporary");

        // Select an editable demo object and verify copy_selection = true duplicates instead of adding.
        let idx = world
            .objects
            .index_of_uuid(&crate::demo::action_id(99610))
            .expect("demo editable object");
        let key = {
            let obj = world.objects.get_mut(idx).unwrap();
            obj.parent_id = 0;
            obj.update_flags |= crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_COPY;
            obj.update_flags &= !(crate::build::edits::FLAGS_USE_PHYSICS | crate::build::edits::FLAGS_TEMPORARY_ON_REZ);
            obj.key
        };
        tool.selection = vec![key];
        tool.out.clear();
        settings.copy_selection = true;
        tool.set_tool(Tool::Create);
        assert!(tool.place_in_front(&mut world, &settings));
        assert!(
            tool.out
                .iter()
                .any(|cmd| matches!(cmd, aurora_net::NetCommand::Build(BuildCmd::DuplicateOnRay { .. }))),
            "copy_selection = true emits DuplicateOnRay on keyboard placement"
        );
        settings.copy_selection = false;
        tool.out.clear();

        let key_event = |k: Key| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let run_flags = |tool: &mut BuildTool, world: &mut World, events: Vec<egui::Event>| {
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    super::super::object::show_flags(ui, &p, tool, world);
                },
            );
            let _ = crate::ui::login::test_output(out);
        };

        // Initial layout: checkboxes are [Locked, Physical, Temporary, Phantom].
        run_flags(&mut tool, &mut world, Vec::new());
        // Tab into Locked (or Physical if Locked is disabled) -> press Space on Physical and Temporary.
        let mut saw_physics = false;
        let mut saw_temp = false;
        for _ in 0..5 {
            run_flags(&mut tool, &mut world, vec![key_event(Key::Tab)]);
            run_flags(&mut tool, &mut world, vec![key_event(Key::Space)]);
            for cmd in tool.out.drain(..) {
                if let aurora_net::NetCommand::Build(BuildCmd::SetFlags { physics, temporary, .. }) = cmd {
                    saw_physics |= physics;
                    saw_temp |= temporary;
                }
            }
            if saw_physics && saw_temp {
                break;
            }
        }
        assert!(saw_physics, "keyboard Tab+Space toggles Physical (FLAGS_USE_PHYSICS)");
        assert!(saw_temp, "keyboard Tab+Space toggles Temporary (FLAGS_TEMPORARY_ON_REZ)");
    }

    #[test]
    fn build_nav_shortcuts_run_with_non_text_build_focus_only() {
        use std::sync::Arc;

        let ctrl = Mods {
            ctrl: true,
            shift: false,
            alt: false,
        };
        let none = Mods::default();
        let mut down = HashSet::new();
        assert_eq!(
            Shortcut::take_build_nav_key(&NativeKey::Character("b".into()), KeyCode::KeyB, ctrl, true, false, &mut down),
            Some(Shortcut::ToggleBuild)
        );
        assert_eq!(
            Shortcut::take_build_nav_key(&NativeKey::Character("4".into()), KeyCode::Digit4, ctrl, true, false, &mut down),
            Some(Shortcut::Open(Tool::Create))
        );
        assert!(Shortcut::takes_build_nav_press(
            &NativeKey::Character("b".into()),
            KeyCode::KeyB,
            ctrl,
            true,
            false
        ));
        assert!(Shortcut::takes_build_nav_press(
            &NativeKey::Character("4".into()),
            KeyCode::Digit4,
            ctrl,
            true,
            false
        ));
        for (k, c, m) in [
            (NativeKey::Character("g".into()), KeyCode::KeyG, none),
            (NativeKey::Character("d".into()), KeyCode::KeyD, ctrl),
            (NativeKey::Named(winit::keyboard::NamedKey::Delete), KeyCode::Delete, none),
            (NativeKey::Named(winit::keyboard::NamedKey::Escape), KeyCode::Escape, none),
        ] {
            assert!(!Shortcut::takes_build_nav_press(&k, c, m, true, false));
            assert_eq!(Shortcut::take_build_nav_key(&k, c, m, true, false, &mut down), None);
        }

        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut tool = BuildTool::default();
        let mut settings = BuildSettings::default();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let ctrl_mod = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let btn_in_build = std::cell::Cell::new(egui::Id::NULL);
        let btn_outside = std::cell::Cell::new(egui::Id::NULL);
        let field_in_build = std::cell::Cell::new(egui::Id::NULL);
        let mut text = String::new();
        let mut open = true;
        let mut frame = |tool: &mut BuildTool, world: &mut World, settings: &mut BuildSettings, events: Vec<egui::Event>| {
            let out =
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        focused: true,
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                        ..Default::default()
                    },
                    |ui| {
                        super::super::shortcuts(ui.ctx(), tool, world, settings);
                        crate::ui::widgets::Floater::new(
                            super::super::INSPECTOR_ID,
                            "Build",
                            egui::pos2(20.0, 20.0),
                            egui::vec2(260.0, 180.0),
                        )
                        .show(ui.ctx(), &p, &mut open, |ui| {
                            btn_in_build.set(ui.button("Action").id);
                            field_in_build.set(ui.text_edit_singleline(&mut text).id);
                        });
                        let mut other_open = true;
                        crate::ui::widgets::Floater::new("unrelated_floater", "Other", egui::pos2(320.0, 20.0), egui::vec2(220.0, 120.0))
                            .show(ui.ctx(), &p, &mut other_open, |ui| {
                                btn_outside.set(ui.button("Outside").id);
                            });
                    },
                );
            let _ = crate::ui::login::test_output(out);
        };
        let tap = |key: Key, physical: Option<Key>, modifiers: egui::Modifiers| {
            vec![
                egui::Event::Key {
                    key,
                    physical_key: physical,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
                egui::Event::Key {
                    key,
                    physical_key: physical,
                    pressed: false,
                    repeat: false,
                    modifiers,
                },
            ]
        };

        tool.open = true;
        tool.main_open = true;
        tool.tool = Tool::Edit;
        frame(&mut tool, &mut world, &mut settings, Vec::new());

        // Non-text button in Build: Ctrl+4 switches to Create; non-nav shortcuts (Ctrl+Shift+B) stay blocked.
        ctx.memory_mut(|m| m.request_focus(btn_in_build.get()));
        frame(&mut tool, &mut world, &mut settings, Vec::new());
        assert!(super::super::non_text_focus_in_build(&ctx));
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert!(!tool.ui.grid_options_open);
        frame(&mut tool, &mut world, &mut settings, tap(Key::B, None, ctrl_shift));
        assert!(
            !tool.ui.grid_options_open,
            "Ctrl+Shift+B stays blocked while Build button has focus"
        );
        frame(&mut tool, &mut world, &mut settings, tap(Key::Num4, Some(Key::Num4), ctrl_mod));
        assert_eq!(tool.tool, Tool::Create, "Ctrl+4 switches to Create while Build button has focus");
        assert!(tool.tool_window_open(Tool::Create));

        // Ctrl+B closes Build (and Create, since create_closes_with_main defaults to true).
        frame(&mut tool, &mut world, &mut settings, tap(Key::B, None, ctrl_mod));
        assert!(!tool.open && !tool.main_open, "Ctrl+B closes Build while Build button has focus");

        // Text field inside Build blocks Ctrl+4 and Ctrl+B.
        tool.open = true;
        tool.main_open = true;
        tool.tool = Tool::Edit;
        ctx.memory_mut(|m| m.request_focus(field_in_build.get()));
        frame(&mut tool, &mut world, &mut settings, Vec::new());
        assert!(!super::super::non_text_focus_in_build(&ctx));
        frame(&mut tool, &mut world, &mut settings, tap(Key::Num4, Some(Key::Num4), ctrl_mod));
        assert_eq!(tool.tool, Tool::Edit);

        // Button in an unrelated floater outside Build blocks Ctrl+4 and Ctrl+B.
        ctx.memory_mut(|m| m.request_focus(btn_outside.get()));
        frame(&mut tool, &mut world, &mut settings, Vec::new());
        assert!(!super::super::non_text_focus_in_build(&ctx));
        frame(&mut tool, &mut world, &mut settings, tap(Key::Num4, Some(Key::Num4), ctrl_mod));
        assert_eq!(tool.tool, Tool::Edit);
    }

    #[test]
    fn legacy_user_step_targets_inspector_when_switching_tools() {
        let ctx = egui::Context::default();
        let mut tool = BuildTool {
            open: true,
            tool: Tool::Edit,
            ..Default::default()
        };
        tool.ui.legacy_window = true;
        {
            let _kb = crate::ui::widgets::scope_keyboard_trigger(&ctx);
            super::super::tool_floaters::user_step(&ctx, &mut tool, |t| t.set_tool(Tool::Create));
        }
        assert_eq!(tool.tool, Tool::Create);
        assert_eq!(
            ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(super::super::INSPECTOR_ID).with("auto_focus"))),
            Some(true),
            "Legacy Build targets INSPECTOR_ID on tool switch"
        );
        assert_eq!(
            ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(super::super::tool_floaters::floater_id(Tool::Create)).with("auto_focus"))),
            None,
            "Legacy Build must not target build_tool_create"
        );
    }
}

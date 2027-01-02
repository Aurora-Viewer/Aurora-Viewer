use super::{App, Screen};
use crate::keybinds::{Input, Mods};
use crate::settings::Settings;
use crate::world::rlva::Rlva;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, KeyCode, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

/// Whether a key pressed in the open palette is its Escape, but not
/// the Escape that cancels an input method's composition (winit reports it
/// as `Process`; egui keeps the field's text for it).
pub(super) fn dismisses(code: KeyCode, logical: &Key) -> bool {
    code == KeyCode::Escape && !matches!(logical, Key::Named(NamedKey::Process))
}

/// Whether Escape ends the spinning cat's show (`crate::oiia`): not while
/// the palette is open over it, which closes first and gives the focus back
/// (`command_search_input`); the next Escape stops the show.
pub(super) fn escape_stops_the_cat(escape: bool, playing: bool, palette_open: bool) -> bool {
    escape && playing && !palette_open
}

/// Whether a landmark's place may be shown on the map, `from_search` for one
/// of the palette's. Asked again when its asset and region have arrived: a
/// restriction may have come since. The inventory's own entry goes by
/// `@showworldmap` alone, as `ui::context::can_show_on_map` does.
pub(super) fn may_show_on_map(rlva: &Rlva, from_search: bool) -> bool {
    !rlva.has("showworldmap") && !(from_search && rlva.has("showloc"))
}

/// Settings changed by the controls the palette draws, as `draw_options` has
/// its window change them: the view angle there is the user's own, under the
/// lens the Director or the photo mode holds too, and what RLVa locks of the
/// camera stays.
pub(super) fn edit_as_preferences<R>(settings: &mut Settings, rlva: &mut Rlva, edit: impl FnOnce(&mut Settings) -> R) -> R {
    let lens = settings.lend_own_fov();
    let camera = settings.camera.clone();
    let done = edit(settings);
    rlva.preserve_camera_settings(&mut settings.camera, &camera);
    settings.take_back_lens(lens);
    done
}

impl App {
    pub(super) fn handle_command_search(&mut self, action: crate::ui::command_search::Action) {
        use crate::ui::command_search::Action;
        match action {
            Action::Environment(action) if !self.world.rlva.has("setenv") && !self.world.rlva.has("setsphere") => {
                self.env_actions([action]);
            }
            Action::Setting(row) => {
                self.options_ui.open_row(&row);
                // (to the front too: it may be open behind another window)
                crate::ui::widgets::show_floater(&self.egui_ctx, crate::ui::options::WINDOW, &mut self.panels.settings);
            }
            Action::Preferences(page, tab) => {
                self.options_ui.open(page, tab);
                crate::ui::widgets::show_floater(&self.egui_ctx, crate::ui::options::WINDOW, &mut self.panels.settings);
            }
            Action::Teleport { asset, name } if !self.world.rlva.has("showloc") && self.world.rlva_can_teleport_landmark() => {
                self.places_ui.confirm_search_landmark(asset, name);
            }
            Action::ShowMenus(on) => {
                self.settings.command_search_menus = on;
                self.settings.save();
            }
            Action::Copy { text, shown } => crate::ui::command_search::copy(&self.egui_ctx, text, &shown),
            Action::StartTimer { length, name } => self.command_search.start_timer(&self.egui_ctx, length, name),
            Action::StopTimer(id) => self.command_search.stop_timer(&self.egui_ctx, id),
            // the exit dialog, where Enter then logs out as was chosen
            Action::LogOut => {
                self.request_exit();
                self.exit_prompt.enter_logs_out();
            }
            Action::TeleportHome if self.user_teleport_allowed(&aurora_net::NetCommand::TeleportHome) => {
                self.places_ui.confirm_search_home();
            }
            Action::ShowOnMap(asset) if may_show_on_map(&self.world.rlva, true) => {
                self.world
                    .landmarks
                    .request_action(asset, crate::world::landmarks::Action::SearchShowOnMap, std::time::Instant::now());
            }
            _ => {}
        }
    }

    /// The toolbar's Command Search button (`BarAction::CommandSearch`):
    /// the palette opens where its key would open it. The click that
    /// reached the button closed an open palette already (a click outside
    /// a popup closes it): that click does not open it again.
    pub(super) fn command_search_button(&mut self) {
        if self.command_search.is_open() || self.command_search.closed_on(self.frame_count) {
            return;
        }
        // the click closed the menus open (`command_search_reachable`)
        if self.command_search_reachable_under_menus() {
            self.command_search.toggle(&self.egui_ctx, self.chat_ui.has_focus);
            self.down.clear();
            self.check_temp_run();
            self.egui_ctx.request_repaint();
        }
    }

    pub(super) fn command_search_input(&mut self, code: KeyCode, event: &KeyEvent, mods: Mods) -> bool {
        // drawn with the interface's windows only (`draw_ui`): hidden with
        // them (UI off, the Director's playback, the full-frame photo), it
        // would keep every key, Ctrl+Alt+F1 that brings them back included
        if self.command_search.is_open() && !self.windows_drawn() {
            self.command_search.close();
        }
        let open = self.command_search.is_open();
        if !self.command_search_enabled() && !open {
            return false;
        }
        let input = Input::key(code);
        let pressed = event.state == ElementState::Pressed;
        // a key that types (a plain letter given to the palette or to its
        // toolbar button) stays the open palette's query
        let types = !mods.ctrl && !mods.alt && event.text.as_ref().is_some_and(|t| t.chars().any(|c| !c.is_control()));
        let requested = pressed
            && !event.repeat
            && !(open && types)
            && !self.altgr_text_input(event)
            && self.settings.keybinds.command_search_key(input.clone(), mods);
        // a key given to the toolbar's Command Search button closes the
        // palette it opened, as the palette's own key does
        let button_key = open
            && pressed
            && !event.repeat
            && !types
            && !self.altgr_text_input(event)
            && self
                .toolbar_shortcut(&input, mods)
                .is_some_and(|keys| keys.contains(&crate::ui::toolbar::shortcuts::block_key("command_search")));
        if open || (requested && self.command_search_can_open(code, event, mods)) {
            if requested || button_key {
                self.command_search.toggle(&self.egui_ctx, self.chat_ui.has_focus);
                self.command_search.toggled_by(input);
                self.down.clear();
                self.check_temp_run();
                self.egui_ctx.request_repaint();
            } else {
                self.down.remove(&input);
                if !pressed && let Some(key) = crate::gestures::keys::from_key(code, &event.key_without_modifiers()) {
                    self.gesture_state.manager.release(Some(key));
                }
                // (held down, it takes one step)
                if pressed && !event.repeat && dismisses(code, &event.logical_key) {
                    self.command_search.escape(&self.egui_ctx);
                    self.egui_ctx.request_repaint();
                }
            }
            return true;
        }
        false
    }

    /// Whether `event` is a press of Quick Find's key, or a repeat of one,
    /// that egui must not get: it takes Space and Enter as a click on the
    /// control with the keyboard, whatever the modifiers. Where the palette
    /// cannot open, a question whose button has the keyboard would be
    /// answered (Delete). Its repeats count until the key is let go of, also
    /// once Ctrl and Shift are up. Not the press of a focused inventory list
    /// in `window`, which reads its own shortcut of that key there.
    pub(super) fn keep_quick_find_press(&mut self, window: egui::ViewportId, code: KeyCode, event: &KeyEvent, mods: Mods) -> bool {
        if event.state != ElementState::Pressed {
            return false;
        }
        if self.command_search.toggle_key_repeats(&Input::key(code), event.repeat) {
            return true;
        }
        let keep = clicks_when_given_to_quick_find(&self.settings.keybinds, code, mods)
            && !self.altgr_text_input(event)
            && !crate::ui::inventory::list_in_window_keeps_chord(
                &self.egui_ctx,
                window,
                &Input::key(code),
                (mods.ctrl, mods.shift, mods.alt),
            );
        if keep && !event.repeat {
            self.command_search.toggled_by(Input::key(code));
        }
        keep
    }

    /// A shortcut is being recorded, in the preferences or for a toolbar: it
    /// takes the next press, Quick Find's key too.
    pub(super) fn recording_shortcut(&self) -> bool {
        self.options_ui.capture.is_some() || self.toolbar_ui.shortcut_capturing()
    }

    /// Whether the palette may open over what is on screen now, whatever
    /// the key: asked by `command_search_can_open` and by Windows text
    /// recovery (`ctrl_alt_text_in`), so a key that cannot open the palette
    /// (under a modal, in mouselook) still types its character.
    pub(super) fn command_search_reachable(&self) -> bool {
        self.command_search_reachable_under_menus()
            && !egui::Popup::is_any_open(&self.egui_ctx)
            // the menus opened by hand (right-click menus, the text field's,
            // the mic panel), which egui's own list of popups leaves out
            && !crate::ui::menu::menu_open_recently(&self.egui_ctx)
    }

    /// Whether the palette's key opens or closes it now: elsewhere (the login
    /// screen, under a dialog or a menu) the key still types its character.
    pub(super) fn command_search_here(&self) -> bool {
        (self.command_search.is_open() && self.windows_drawn()) || self.command_search_reachable()
    }

    /// `command_search_reachable` without its open menus: the toolbar's
    /// button, whose click closed them.
    fn command_search_reachable_under_menus(&self) -> bool {
        matches!(self.screen, Screen::World)
            && self.windows_drawn()
            && !self.viewfinder_on()
            && !self.camera.mouselook()
            && !self.cursor_hold.held()
            && !self.web_has_focus()
            && self.media.focus.is_none()
            && self.egui_ctx.memory(|m| m.top_modal_layer().is_none())
            // VR keeps the keys from the desktop interface (`window_event`)
            && !self.gfx.as_ref().is_some_and(|g| g.renderer.vr_engaged())
    }

    /// Command Search is on: its setting, or for this run
    /// `AURORA_DEMO_COMMAND_SEARCH` (`closed` on, `off` off).
    pub(super) fn command_search_enabled(&self) -> bool {
        match self.demo.then(crate::ui::command_search::demo_query).flatten() {
            Some("closed") => true,
            Some("off") => false,
            _ => self.settings.command_search,
        }
    }

    fn command_search_can_open(&self, code: KeyCode, event: &KeyEvent, mods: Mods) -> bool {
        let input = Input::key(code);
        let keys = &self.settings.keybinds;
        // Ctrl+PageUp and the like when Pass through walls has no key of its
        // own (`KeyBindings::pass_wall_triggered`)
        let pass_wall = self
            .settings
            .movements
            .get(&self.world.agent_id)
            .is_some_and(|prefs| prefs.pass_wall)
            && keys.pass_wall_triggered(&input, mods);
        if !self.command_search_reachable()
            // a toolbar shortcut on the same key is the button's (ui/toolbar/shortcuts.rs)
            || self.toolbar_shortcut(&input, mods).is_some()
            // an action the key runs as it is pressed, also through the
            // fallback to a binding without modifiers (Shift+F8 when Search
            // is on F8), and the movement keys' derived shortcuts
            || self.shortcut_on(&input, mods).is_some()
            || pass_wall
            // the focused inventory list keeps its chords (Cmd+Shift+P
            // previews on a Mac, `inventory_list_keeps`)
            || super::inventory_list_keeps(&self.egui_ctx, code, mods, mods.shift, mods.alt, false)
            || (self.egui_ctx.egui_wants_keyboard_input()
                && (!mods.ctrl && !mods.alt || crate::keybinds::text_field_keeps_key(code, Some(&event.logical_key), mods)))
        {
            return false;
        }
        let mask = u32::from(mods.ctrl) | if mods.shift { 4 } else { 0 };
        mods.alt
            || !crate::gestures::keys::from_key(code, &event.key_without_modifiers())
                .is_some_and(|key| self.gesture_state.manager.uses_key(key, mask))
    }
}

/// Whether `code` is Quick Find's key and would also click a control (Space
/// and Enter; without Ctrl or Alt they stay the control's).
fn clicks_when_given_to_quick_find(keys: &crate::keybinds::KeyBindings, code: KeyCode, mods: Mods) -> bool {
    matches!(code, KeyCode::Space | KeyCode::Enter | KeyCode::NumpadEnter)
        && (mods.ctrl || mods.alt)
        && keys.command_search_key(Input::key(code), mods)
}

#[cfg(test)]
mod tests {
    use super::{clicks_when_given_to_quick_find, dismisses, edit_as_preferences, escape_stops_the_cat, may_show_on_map};
    use crate::settings::Settings;
    use winit::keyboard::{Key, KeyCode, NamedKey};

    #[test]
    fn escape_dismisses_but_not_when_it_cancels_a_composition() {
        assert!(dismisses(KeyCode::Escape, &Key::Named(NamedKey::Escape)));
        assert!(!dismisses(KeyCode::Escape, &Key::Named(NamedKey::Process)));
        assert!(!dismisses(KeyCode::KeyP, &Key::Character("p".into())));
    }

    /// Quick Find's key never presses the button that has the keyboard, for
    /// example Delete in a question; any other Space or Enter still does.
    #[test]
    fn the_quick_find_key_is_kept_from_the_focused_button() {
        use crate::keybinds::{Action, Binding, Input, KeyBindings, Mods};
        let mods = |ctrl, shift| Mods {
            ctrl,
            shift,
            ..Mods::default()
        };
        let mut keys = KeyBindings::default();
        let kept = |keys: &KeyBindings, code, mods| clicks_when_given_to_quick_find(keys, code, mods);
        assert!(kept(&keys, KeyCode::Space, mods(true, true)));
        for (code, mods) in [
            (KeyCode::Space, mods(false, false)),
            (KeyCode::Space, mods(false, true)),
            (KeyCode::Space, mods(true, false)),
            (KeyCode::Enter, mods(true, true)),
            (KeyCode::KeyP, mods(true, true)),
        ] {
            assert!(!kept(&keys, code, mods), "{code:?} {mods:?}");
        }
        let give = |keys: &mut KeyBindings, code, mods| keys.set(Action::CommandSearch, 0, Some(Binding::captured(Input::key(code), mods)));
        give(&mut keys, KeyCode::Enter, mods(true, false));
        assert!(kept(&keys, KeyCode::Enter, mods(true, false)));
        assert!(!kept(&keys, KeyCode::Space, mods(true, true)), "no longer its key");
        give(&mut keys, KeyCode::Space, mods(false, false));
        assert!(!kept(&keys, KeyCode::Space, mods(false, false)), "Space alone stays the button's");
    }

    /// A list in the main window keeps egui's focus while another window has
    /// the keyboard: a press there is not the list's.
    #[test]
    fn an_inventory_list_keeps_its_keys_only_in_its_own_window() {
        use crate::ui::inventory::{focus_list_for_test, list_in_window_keeps_chord};
        let ctx = egui::Context::default();
        let keeps = |window| {
            let refresh = crate::keybinds::Input::key(KeyCode::F5);
            list_in_window_keeps_chord(&ctx, window, &refresh, (false, false, false))
        };
        assert!(!keeps(egui::ViewportId::ROOT), "no list has the keyboard");
        focus_list_for_test(&ctx, false);
        assert!(keeps(egui::ViewportId::ROOT));
        assert!(!keeps(egui::ViewportId::from_hash_of("another window")));
    }

    #[test]
    fn escape_closes_the_palette_before_it_stops_the_cat() {
        assert!(escape_stops_the_cat(true, true, false));
        assert!(!escape_stops_the_cat(true, true, true), "the palette over the show closes first");
        assert!(!escape_stops_the_cat(true, false, false));
        assert!(!escape_stops_the_cat(false, true, false));
    }

    #[test]
    fn a_restriction_that_arrives_keeps_a_landmark_off_the_map() {
        use crate::world::rlva_location_tests::showloc_world;
        assert!(!may_show_on_map(&showloc_world().rlva, true));
        assert!(may_show_on_map(&showloc_world().rlva, false), "the inventory's entry, as before");
        let mut world = showloc_world();
        world.rlva_console_input("@showloc=y");
        assert!(may_show_on_map(&world.rlva, true));
        world.rlva_console_input("@showworldmap=n");
        assert!(!may_show_on_map(&world.rlva, true));
        assert!(!may_show_on_map(&world.rlva, false));
    }

    /// The viewing angle changed in the palette while the Director or the
    /// photo mode holds a lens: the lens stays, the user's own angle is the
    /// new one and is what is saved and gone back to.
    #[test]
    fn a_viewing_angle_set_under_a_lens_is_the_users_own() {
        let mut rlva = crate::world::rlva::Rlva::default();
        for (director, photo) in [(Some(1.0), None), (None, Some(1.0)), (Some(1.0), Some(0.3))] {
            let mut settings = Settings {
                director_fov_before: director,
                photo_fov_before: photo,
                ..Settings::default()
            };
            settings.camera.fov = 0.3;
            let shown = edit_as_preferences(&mut settings, &mut rlva, |settings| {
                std::mem::replace(&mut settings.camera.fov, 1.25)
            });
            assert_eq!(shown, 1.0, "the user's own angle is shown");
            assert_eq!(settings.camera.fov, 0.3, "the lens stays");
            assert_eq!(*settings.own_fov(), 1.25);
            assert_eq!(settings.to_saved().camera.fov, 1.25);
        }
        // no lens: the angle itself
        let mut settings = Settings::default();
        edit_as_preferences(&mut settings, &mut rlva, |settings| settings.camera.fov = 1.25);
        assert_eq!(settings.camera.fov, 1.25);
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmoveview.cpp, newview/llmoveview.h, newview/llselectmgr.cpp,
//   newview/llselectmgr.h, newview/llviewermenu.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The floating Stand / Stop flying / Flycam buttons in the app
//! (`ui/stand_fly.rs`, LLPanelStandStopFlying): what a frame shows and what
//! each click does, with the same commands as the menus and the toolbar.

use super::App;
use crate::ui::stand_fly::{self, Action, Buttons};
use aurora_net::{NetCommand, control};

impl App {
    /// The buttons this frame shows.
    pub(super) fn stand_fly_buttons(&self) -> Buttons {
        // greyed Stand: the same RLVa query as the menu's Stand up item and
        // the click guard (RlvActions::canStand)
        let stand_locked = !self
            .world
            .rlva_allows_command(&NetCommand::OneShotControl(control::STAND_UP), uuid::Uuid::nil());
        stand_fly::buttons(&stand_fly::State {
            enabled: self.settings.show_stand_fly_panel,
            stand_locked,
            seated: self.world.agent.is_sitting(),
            flying: self.world.agent.flying,
            flycam: self.joystick.active,
            keyboard_camera: self.settings.keyboard_camera_mode,
            mouselook: self.camera.mouselook(),
            show_in_mouselook: self.settings.camera.show_interface_in_mouselook,
            // HideUIControls (LLViewToggleUI), immersive mode included
            ui_hidden: self.interface.hidden,
        })
    }

    pub(super) fn stand_fly_action(&mut self, action: Action) {
        match action {
            // LLPanelStandStopFlying::onStandButtonClick: nothing when RLVa
            // forbids it (RlvActions::canStand), else
            // LLSelectMgr::deselectAllForStandingUp then
            // AGENT_CONTROL_STAND_UP
            Action::Stand => {
                let stand = NetCommand::OneShotControl(control::STAND_UP);
                if !self.world.rlva_allows_command(&stand, uuid::Uuid::nil()) {
                    return;
                }
                self.build.deselect_all(&self.world);
                // the deselections are only queued: send them before STAND_UP
                // so the seat is deselected first, as in the Legacy Viewer
                self.flush_build();
                self.send(stand);
            }
            // onStopFlyingButtonClick: gAgent.setFlying(false)
            Action::StopFlying => {
                if self.world.agent.flying {
                    self.toggle_fly();
                }
            }
            // View.JoystickFlycam while it is on: off
            Action::Flycam => {
                if self.joystick.active {
                    self.toggle_joystick_flycam();
                }
            }
            Action::KeyboardCamera => self.set_keyboard_camera_mode(false),
        }
    }

    /// AURORA_DEMO_STAND_FLY=ground|object|fly|stand|land|locked|fly-rlva: at frame 240 our
    /// avatar sits on the ground (`ground`, `stand`) or takes off (`fly`,
    /// `land`); at 300 `object` sits on the nearest prim. At 480 `stand`
    /// and `land` press the panel's button. The log gives the buttons shown
    /// at 470 and 560.
    pub(super) fn demo_stand_fly(&mut self) {
        if !self.demo || !matches!(self.frame_count, 240 | 300 | 470 | 480 | 560) {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_STAND_FLY") else {
            return;
        };
        let mode = mode.trim();
        match (self.frame_count, mode) {
            (240, "ground" | "stand" | "locked") if !self.world.agent.is_sitting() => {
                self.send(NetCommand::OneShotControl(control::SIT_ON_GROUND));
            }
            (240, "fly" | "land" | "fly-rlva") if !self.world.agent.flying => self.toggle_fly(),
            (300, "object") => self.demo_sit_on_nearest_prim(),
            // RLVa restrictions arriving once seated / flying
            (300, "locked" | "fly-rlva") => {
                // the global opt-in, for this run only (the demo never saves)
                self.rlva_demo_switch(true);
                self.world.rlva_console_input(if mode == "locked" { "@unsit=n" } else { "@fly=n" });
            }
            (480, "stand") => self.stand_fly_action(Action::Stand),
            (480, "land") => self.stand_fly_action(Action::StopFlying),
            (470 | 560, _) => log::info!(
                "demo stand/fly panel: seated {}, flying {}, RLVa fly {}, unsit {}, buttons {:?}",
                self.world.agent.is_sitting(),
                self.world.agent.flying,
                self.world.rlva.has("fly"),
                self.world.rlva.has("unsit"),
                self.stand_fly_buttons()
            ),
            _ => {}
        }
    }
}

//! The teleport offer in the middle of the view (`ui::teleport_moment`), from
//! the app: when it may show, what its answers do, how the teleport screen
//! takes its picture over, and its demo (AURORA_DEMO_TELEPORT_OFFER).

use super::App;
use crate::theme::Palette;
use crate::ui::teleport_moment::{self, Action, Env, Press, Screen};
use crate::world::notifications::Response;
use aurora_net::{NetCommand, NetEvent};

impl App {
    /// The newest teleport offer, drawn in the middle of the view unless
    /// something else has it (`allowed` false, or an offer of friendship
    /// `taken`). Returns the answer to give to its notification.
    pub(super) fn show_teleport_moment(&mut self, ctx: &egui::Context, p: &Palette, allowed: bool, taken: bool) -> Vec<(u64, Response)> {
        let demo = self.demo && crate::demo::teleport_offer::mode().is_some();
        let wanted = self.moment_offers(self.settings.teleport_moment || demo, demo);
        let motion = !self.settings.reduce_motion;
        self.follow_teleport_moment(motion);
        // an offer that comes while a gift is open stays a toast; one that
        // comes during a teleport waits for its end
        let busy = self.gift_moment.staged();
        let free = !taken && !busy && !self.world.teleporting && self.tp_overlay.is_none();
        let id = self
            .teleport_moment
            .next(&mut self.world.notifications, &wanted, allowed && free, busy);
        let mut offer = id.and_then(|id| teleport_moment::offer(&mut self.world, id));
        if let Some(offer) = &mut offer
            && self.demo
            && crate::demo::teleport_offer::mode().as_deref() == Some("plain")
        {
            offer.picture = None;
        }
        let env = Env {
            pics: &self.avatar_pics,
            images: &self.ui_images,
            motion,
            near: self
                .teleport_moment
                .welcoming()
                .and_then(|who| teleport_moment::distance(&self.world, &who)),
            bell: self.notif_ui.bell,
        };
        let actions = self
            .teleport_moment
            .show(ctx, p, &self.skin.icons, offer.as_ref(), allowed && !taken, &env);
        if self.settings.moment_light {
            let waves = self.teleport_moment.waves();
            self.paint_pulse(ctx, waves);
        }
        let mut answers = Vec::new();
        for action in actions {
            match action {
                Action::Answer(id, response) => answers.push((id, response)),
                Action::Decline(id, name) => answers.extend(self.hold_refusal(ctx, id, name)),
                Action::Profile(who) => self
                    .profile_ui
                    .open_in(&mut self.world, crate::world::names::NameScope::Roster, who),
            }
        }
        answers
    }

    /// Follow the teleport of an offer accepted here, to its welcome.
    fn follow_teleport_moment(&mut self, motion: bool) {
        let screen = match &self.tp_overlay {
            None => Screen::None,
            Some(o) if o.end.is_some() => Screen::Leaves,
            Some(o) if o.fade_in() >= 1.0 => Screen::Covers,
            Some(_) => Screen::Coming,
        };
        let there = self.teleport_moment.travel(self.world.teleporting, self.world.tp_failed, screen);
        if let Some(offer) = there
            && let Some(place) = teleport_moment::arrived_at(&self.world, &offer)
        {
            self.teleport_moment.welcome(offer.from, place, motion);
        }
    }

    /// Ask for the teleport of an accepted offer. Accepted in the middle of
    /// the view, its teleport screen shows from the start, over the picture,
    /// when it leads to another region.
    pub(super) fn accept_teleport_offer(&mut self, notification: u64, command: NetCommand) {
        let departing = self.teleport_moment.departing(notification);
        let (dest, show) = departing.unwrap_or_default();
        if !self.request_user_teleport(command, dest, show) {
            self.teleport_moment.stay();
        }
    }

    /// AURORA_DEMO_TELEPORT_OFFER, frame by frame.
    pub(super) fn demo_teleport_offer(&mut self) {
        use crate::demo::teleport_offer as demo;
        let Some(mode) = demo::mode().filter(|_| self.demo) else {
            return;
        };
        self.teleport_moment.look = mode == "look";
        if let Some((from, offer)) = demo::event(&mode, self.frame_count, self.world.agent_id) {
            // the plaza's resident is on the demo's block list: not for this run
            if let Some(blocked) = self.world.mutes.get(&from).cloned() {
                self.world.mutes.remove(&blocked.id, &blocked.name, 0);
            }
            if let Some(e) = self.world.apply(offer) {
                self.on_app_event(e);
            }
        }
        if self.frame_count >= demo::FIRST_AT && !self.ui_images.contains_key(&crate::demo::TEX_SNAPSHOT) {
            let (size, rgba) = demo::pixels(mode == "wide");
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let texture = self
                .egui_ctx
                .load_texture("demo-teleport-offer", image, egui::TextureOptions::LINEAR);
            self.ui_images.insert(crate::demo::TEX_SNAPSHOT, texture);
        }
        if self.frame_count == demo::ANSWER_AT {
            match mode.as_str() {
                "accept" | "local" | "fail" | "cancel" => self.teleport_moment.press(Press::Accept),
                "later" => self.teleport_moment.press(Press::Later),
                "decline" | "undo" => self.teleport_moment.press(Press::Decline),
                _ => {}
            }
        }
        if mode == "undo" && self.frame_count == demo::ANSWER_AT + 120 {
            self.moment_undo.press = true;
        }
        if mode == "cancel" && self.frame_count == demo::ANSWER_AT + 130 {
            self.cancel_teleport();
        }
    }

    /// The demo's answer to an accepted offer, in the modes that go
    /// somewhere: the steps of a real teleport, landing where we were.
    pub(super) fn demo_teleport_offer_accepted(&mut self) -> bool {
        let Some(mode) = crate::demo::teleport_offer::mode().filter(|_| self.demo) else {
            return false;
        };
        let here = self.world.agent.position;
        match mode.as_str() {
            "accept" | "cancel" => {
                self.demo_tp_start = Some(std::time::Instant::now());
                self.demo_tp_dest = Some(here);
            }
            "local" => {
                self.demo_unseat_on_teleport();
                self.world.apply(NetEvent::TeleportLocal { flying: false });
                if let Some(handle) = self.world.main_region
                    && let Some(e) = self.world.apply(NetEvent::AgentMovementComplete {
                        handle,
                        position: here,
                        look_at: glam::Vec3::X,
                    })
                {
                    self.on_app_event(e);
                }
            }
            _ => return false,
        }
        true
    }
}

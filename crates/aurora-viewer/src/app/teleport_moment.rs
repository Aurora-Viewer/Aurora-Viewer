//! The teleport offer, and the request to join us, in the middle of the view (`ui::teleport_moment`), from
//! the app: when it may show, what its answers do, the welcome after the
//! teleport, and its demo (AURORA_DEMO_TELEPORT_OFFER).

use super::App;
use crate::theme::Palette;
use crate::ui::moment::Turn;
use crate::ui::teleport_moment::{self, Action, Env, Press, Screen, Sighting};
use crate::world::notifications::{Data, Response};
use aurora_net::{NetCommand, NetEvent};

impl App {
    /// The newest teleport offer or request, drawn in the middle of the view unless
    /// something else has it (`allowed` false, or another moment's turn).
    /// Returns the answer to give to its notification.
    pub(super) fn show_teleport_moment(&mut self, ctx: &egui::Context, p: &Palette, allowed: bool) -> Vec<(u64, Response)> {
        let demo = self.demo && crate::demo::teleport_offer::mode().is_some();
        let (offers, requests) = (self.settings.teleport_moment || demo, self.settings.request_moment || demo);
        let wanted = self.moment_offers(demo, |data| match data {
            Data::Lure { .. } => offers,
            Data::TeleportRequest { .. } => requests,
            _ => false,
        });
        let motion = !self.settings.reduce_motion;
        // one that comes during a teleport waits for its end
        let free = self.moment_turns.may(Turn::Teleport) && !self.world.teleporting && self.tp_overlay.is_none();
        let id = self.teleport_moment.next(&mut self.world.notifications, &wanted, allowed && free);
        let mut offer = id.and_then(|id| teleport_moment::offer(&mut self.world, id));
        // (a preview being read stays too, when a real one comes)
        let preview = self.previews.teleports.first().filter(|_| allowed && free);
        if let Some(preview) = preview.filter(|p| offer.is_none() || self.teleport_moment.shows(p.id)) {
            offer = Some(preview.clone());
        }
        if offer.is_some() {
            self.moment_turns.take(Turn::Teleport);
        }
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
        let actions = self.teleport_moment.show(ctx, p, &self.skin.icons, offer.as_ref(), allowed, &env);
        self.previews.drop_if(|id| self.teleport_moment.put_off(id));
        self.look_out_for_invited(motion);
        if self.settings.moment_light {
            let waves = self.teleport_moment.waves();
            self.paint_pulse(ctx, waves);
        }
        let mut answers = Vec::new();
        for action in actions {
            match action {
                // (no invitation has left)
                Action::Answer(id, _) if self.previews.answered(id) => self.teleport_moment.not_invited(),
                Action::Answer(id, response) => answers.push((id, response)),
                Action::Profile(who) => self
                    .profile_ui
                    .open_in(&mut self.world, crate::world::names::NameScope::Roster, who),
            }
        }
        answers
    }

    /// Those we invited after their request: a light when they have come.
    fn look_out_for_invited(&mut self, motion: bool) {
        // (the demo's resident stands in the plaza all along)
        let away = self.demo && self.frame_count < crate::demo::teleport_offer::COMES_AT;
        let (world, scene) = (&self.world, &self.scene);
        let me = crate::ui::context::avatar_position(world, &world.agent_id);
        self.teleport_moment.look_out(world.teleporting, motion, |who| {
            let at = crate::ui::context::avatar_position(world, &who).filter(|_| !away)?;
            Some(Sighting {
                far: at.distance(me?),
                loading: scene.loading_avatars().contains_key(&who),
            })
        });
    }

    /// Whose turn it is in the middle of the view, before they are shown.
    pub(super) fn begin_moments(&mut self, now: f64) {
        self.follow_teleport_moment(!self.settings.reduce_motion);
        let names = self.world.social.avatar_names.hidden_key();
        if self.moment_turns.hides(names, self.world.rlva.has("showloc")) {
            self.teleport_moment.clear();
            self.friend_moment.clear();
            self.gift_moment.clear();
        }
        let staged = [
            (Turn::Teleport, self.teleport_moment.staged()),
            (Turn::Friend, self.friend_moment.staged()),
            (Turn::Gift, self.gift_moment.staged()),
        ];
        self.moment_turns
            .begin(now, staged.into_iter().find_map(|(who, staged)| staged.then_some(who)));
    }

    /// Follow the teleport of an offer accepted here, to its welcome.
    fn follow_teleport_moment(&mut self, motion: bool) {
        let screen = match &self.tp_overlay {
            None => Screen::None,
            Some(o) if o.end.is_some() => Screen::Leaves,
            Some(_) => Screen::Covers,
        };
        let there = self.teleport_moment.travel(self.world.teleporting, self.world.tp_failed, screen);
        if let Some(offer) = there
            && let Some(place) = teleport_moment::arrived_at(&self.world, &offer)
        {
            self.teleport_moment.welcome(offer.from, place, motion);
        }
    }

    /// Ask for the teleport of an accepted offer. Accepted in the middle of
    /// the view, it goes like one from the map: the teleport screen names the
    /// place, and shows from the start when it leads to another region.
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
        let asked = mode.starts_with("request");
        self.teleport_moment.look = matches!(mode.as_str(), "look" | "request-look");
        if let Some((from, offer)) = demo::event(&mode, self.frame_count, self.world.agent_id) {
            // the plaza's resident is on the demo's block list: not for this run
            if let Some(blocked) = self.world.mutes.get(&from).cloned() {
                self.world.mutes.remove(&blocked.id, &blocked.name, 0);
            }
            if let Some(e) = self.world.apply(offer) {
                self.on_app_event(e);
            }
            if mode == "request-look"
                && let Some(handle) = self.world.main_region
            {
                // eleven others around us
                let positions = (0..11u128)
                    .map(|n| {
                        (
                            uuid::Uuid::from_u128(0xC0A5 + n),
                            glam::Vec3::new(40.0 + 9.0 * n as f32, 60.0, 24.0),
                        )
                    })
                    .collect();
                self.world.apply(NetEvent::CoarseLocations { handle, positions });
            }
        }
        if asked && mode != "request-plain" && self.frame_count >= demo::FIRST_AT && !self.avatar_pics.contains_key(&demo::ASKS) {
            let (size, rgba) = demo::pixels(false);
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let face = self
                .egui_ctx
                .load_texture("demo-teleport-asks", image, egui::TextureOptions::LINEAR);
            self.avatar_pics.insert(demo::ASKS, face);
        }
        if !asked && self.frame_count >= demo::FIRST_AT && !self.ui_images.contains_key(&crate::demo::TEX_SNAPSHOT) {
            let (size, rgba) = demo::pixels(mode == "wide");
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let texture = self
                .egui_ctx
                .load_texture("demo-teleport-offer", image, egui::TextureOptions::LINEAR);
            self.ui_images.insert(crate::demo::TEX_SNAPSHOT, texture);
        }
        if self.frame_count == demo::ANSWER_AT {
            match mode.as_str() {
                "accept" | "local" | "fail" | "cancel" | "request-invite" => self.teleport_moment.press(Press::Accept),
                "later" => self.teleport_moment.press(Press::Later),
                "decline" | "request-decline" => self.teleport_moment.press(Press::Decline),
                _ => {}
            }
        }
        if mode == "decline" && self.frame_count == demo::ANSWER_AT + 120 {
            // "Decline this teleport offer?"
            self.teleport_moment.press(Press::Decline);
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

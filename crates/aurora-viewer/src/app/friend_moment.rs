//! The friendship offer in the middle of the view (`ui::friend_moment`), from
//! the app: when it may show, what its answers do, and its demo
//! (AURORA_DEMO_FRIEND_PROMPT).

use super::App;
use crate::theme::Palette;
use crate::ui::friend_moment::{self, Action, Env, Press};
use crate::ui::moment::Turn;
use crate::world::names::NameScope;
use crate::world::notifications::Response;

impl App {
    /// Those who offer friendship, drawn in the middle of the view unless
    /// something else has it. "Show these from" is not for them: they are
    /// not friends yet. Returns the answers to give to their notifications.
    pub(super) fn show_friend_moment(&mut self, ctx: &egui::Context, p: &Palette, allowed: bool) -> Vec<(u64, Response)> {
        let demo = self.demo && crate::demo::friend_prompt::mode().is_some();
        let on = self.settings.friend_request_prompt || demo;
        // a teleport has the view
        let free = self.moment_turns.may(Turn::Friend) && !self.world.teleporting && self.tp_overlay.is_none();
        let ids = self.friend_moment.next(&mut self.world.notifications, on, allowed && free);
        let mut requests = friend_moment::requests(&mut self.world, &ids);
        if allowed && free {
            requests.extend(self.previews.friends.iter().cloned());
        }
        if !requests.is_empty() {
            self.moment_turns.take(Turn::Friend);
        }
        if requests.is_empty() && !self.friend_moment.active() {
            return Vec::new();
        }
        let me = self.world.agent_id;
        let own = self.world.social.display_name_in(NameScope::Roster, &me);
        let env = Env {
            pics: &self.avatar_pics,
            me,
            own: &own,
            motion: !self.settings.reduce_motion,
            bell: self.notif_ui.bell,
        };
        let actions = self.friend_moment.show(ctx, p, &self.skin.icons, &requests, allowed, &env);
        self.previews.drop_if(|id| self.friend_moment.put_off(id));
        self.friend_moment.wanted_pics.insert(me);
        if self.settings.moment_light {
            let waves = self.friend_moment.waves();
            self.paint_pulse(ctx, waves);
        }
        let mut answers = Vec::new();
        for action in actions {
            match action {
                Action::Answer(id, _) if self.previews.answered(id) => {}
                Action::Answer(id, response) => answers.push((id, response)),
                Action::Profile(who) => self.profile_ui.open_in(&mut self.world, NameScope::Roster, who),
            }
        }
        answers
    }

    /// AURORA_DEMO_FRIEND_PROMPT, frame by frame.
    pub(super) fn demo_friend_prompt(&mut self) {
        use crate::demo::friend_prompt as demo;
        let Some(mode) = demo::mode().filter(|_| self.demo) else {
            return;
        };
        self.friend_moment.look = mode == "look";
        // the plaza's resident is on the demo's block list: not for this run
        // (`kept`: before the offers of the last run are shown again)
        if (self.frame_count == demo::FIRST_AT || mode == "kept")
            && let Some(blocked) = self.world.mutes.get(&demo::ORION).cloned()
        {
            self.world.mutes.remove(&blocked.id, &blocked.name, 0);
        }
        if mode == "sent" && self.frame_count == demo::FIRST_AT {
            self.world.friendship_offer_sent(demo::ORION);
        }
        for event in demo::events(&mode, self.frame_count, self.world.agent_id) {
            if let Some(e) = self.world.apply(event) {
                self.on_app_event(e);
            }
        }
        if mode != "plain" && self.frame_count >= demo::FIRST_AT {
            // the same view in other colours for each (their profiles name no
            // picture: ours, made once, are put back when they are dropped)
            for (who, turn) in [(demo::ORION, 0), (demo::NOVA, 1), (demo::TESS, 2), (self.world.agent_id, 1)] {
                if self.avatar_pics.contains_key(&who) {
                    continue;
                }
                let kept = egui::Id::unique(("demo-friend", who));
                if let Some(face) = self.egui_ctx.data(|d| d.get_temp::<egui::TextureHandle>(kept)) {
                    self.avatar_pics.insert(who, face);
                    continue;
                }
                let (size, rgba) = crate::demo::teleport_offer::pixels(false);
                let rgba: Vec<u8> = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|c| [c[turn], c[(turn + 1) % 3], c[(turn + 2) % 3], c[3]])
                    .collect();
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                let name = format!("demo-friend-{who}");
                let face = self.egui_ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
                self.egui_ctx.data_mut(|d| d.insert_temp(kept, face.clone()));
                self.avatar_pics.insert(who, face);
            }
        }
        if mode == "card" && self.frame_count == demo::ANSWER_AT + 90 {
            self.panels.chat = true;
            self.chat_ui.open(demo::ORION);
            crate::ui::widgets::place_floater(&self.egui_ctx, "conversations", egui::pos2(480.0, 420.0), egui::vec2(600.0, 320.0));
        }
        let press = match mode.as_str() {
            "accept" | "next" => Press::Accept,
            "later" | "card" => Press::Later,
            "decline" => Press::Decline,
            _ => return,
        };
        // ("Decline this friend request?", then its answer)
        let again = mode == "decline" && self.frame_count == demo::ANSWER_AT + 120;
        if self.frame_count == demo::ANSWER_AT || again {
            self.friend_moment.press(press);
        }
    }
}

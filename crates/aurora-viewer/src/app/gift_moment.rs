//! The gift in the middle of the view (`ui::gift_moment`), from the app: when
//! it may show, what its answers do, the light it lays on the world, and its
//! demo (AURORA_DEMO_GIFT).

use super::App;
use crate::settings::MomentsFrom;
use crate::theme::Palette;
use crate::ui::gift_moment::{Action, Env, Press, gifts};
use crate::ui::moment::Turn;
use crate::world::notifications::{Data, Response};
use aurora_render::gift_light::GiftLight;
use aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS;
use aurora_render::ui_pulse::Wave;
use aurora_render::{PointLight, SpotShadow};
use glam::Vec3;
use std::collections::HashSet;

/// How far its light reaches (m), and how strong it is at its middle.
const LIGHT_RADIUS: f32 = 11.0;
const LIGHT: f32 = 1.8;

/// The way to the camera from `at`, along the ground.
fn way_to(eye: Vec3, at: Vec3) -> Vec3 {
    (eye - at).with_z(0.0).normalize_or(Vec3::X)
}

impl App {
    /// The gifts waiting for an answer, drawn in the middle of the view
    /// unless something else has it (`allowed` false, or another moment's
    /// turn). Returns the answers to give to the notifications.
    pub(super) fn show_gift_moment(&mut self, ctx: &egui::Context, p: &Palette, allowed: bool) -> Vec<(u64, Response)> {
        let demo = crate::demo::gift::mode().filter(|_| self.demo);
        self.test_gift_light(ctx);
        let on = self.settings.gift_moment || demo.is_some();
        // (one being read stays when a teleport starts; none opens during it)
        let moving = self.world.teleporting || self.tp_overlay.is_some();
        let free = self.moment_turns.may(Turn::Gift) && (!moving || self.gift_moment.staged());
        let taken = self.moment_turns.taken(Turn::Gift);
        let wanted = self.moment_offers(demo.is_some(), |data| on && matches!(data, Data::Inventory { .. }));
        let ids = self.gift_moment.next(&mut self.world.notifications, &wanted, allowed && free);
        if !ids.is_empty() {
            self.moment_turns.take(Turn::Gift);
        }
        for (with, kept) in std::mem::take(&mut self.world.inventory_offers.given) {
            // (an invitation from the middle of the view has sent its own)
            if !kept && self.teleport_moment.sparked(with) {
                continue;
            }
            if !taken && (self.settings.moment_sent || demo.is_some()) {
                self.gift_moment.given(with, kept);
            }
        }
        if ids.is_empty() && !self.gift_moment.active() {
            return Vec::new();
        }
        let shown = gifts(&self.world, &ids);
        let env = Env {
            pics: &self.avatar_pics,
            images: &self.ui_images,
            motion: !self.settings.reduce_motion,
            me: self.world.agent_id,
            colours: self.gift_colours(),
            bell: self.notif_ui.bell,
        };
        let actions = self.gift_moment.show(ctx, p, &self.skin.icons, &shown, allowed, &env);
        let (world, eye) = (&self.world, self.camera.position);
        self.gift_moment.hold_sides(world.agent_id, |who| {
            crate::ui::context::avatar_position(world, &who).map(|at| way_to(eye, at))
        });
        if self.settings.moment_light {
            let waves = self.gift_moment.waves(self.gift_colours());
            self.paint_pulse_on(ctx, self.world.agent_id, waves, true);
            self.paint_gift_light(ctx);
        }
        let mut answers = Vec::new();
        for action in actions {
            match action {
                Action::Answer(id, response) => answers.push((id, response)),
                Action::Show(object) => {
                    self.inventory_ui.show_notified(&self.world.inventory, object);
                    crate::ui::widgets::open_floater(ctx, "inventory", &mut self.panels.inventory);
                }
                Action::Profile(giver) => self
                    .profile_ui
                    .open_in(&mut self.world, crate::world::names::NameScope::Roster, giver),
            }
        }
        answers
    }

    /// What opens in the middle of the view: its moment is `on`, and it is
    /// for who sends it (`every`: a demo).
    pub(super) fn moment_offers(&mut self, every: bool, on: impl Fn(&Data) -> bool) -> HashSet<u64> {
        let from = if every { MomentsFrom::Everyone } else { self.settings.moments_from };
        let me = self.world.agent_id;
        if from == MomentsFrom::Partner {
            // (asked once: who the partner is, is in our own profile)
            self.world.profiles.want(me);
        }
        let partner = self.world.profiles.get(&me).map(|own| own.partner).filter(|id| !id.is_nil());
        self.world
            .notifications
            .list
            .iter()
            .filter(|n| {
                let (Data::Inventory { from: who, .. } | Data::Lure { from: who, .. } | Data::TeleportRequest { from: who, .. }) = &n.data
                else {
                    return false;
                };
                if !on(&n.data) {
                    return false;
                }
                let named = self.world.rlva_can_name(*who);
                from.includes(self.world.social.is_friend(who), partner == Some(*who), named)
            })
            .map(|n| n.id)
            .collect()
    }

    /// The pulses of a moment: each goes down our body, then over the world;
    /// under every window.
    pub(super) fn paint_pulse(&self, ctx: &egui::Context, waves: Vec<Wave>) {
        self.paint_pulse_on(ctx, self.world.agent_id, waves, false);
    }

    /// The same around `who`; `gifts`: with the light that winds around them.
    fn paint_pulse_on(&self, ctx: &egui::Context, who: uuid::Uuid, waves: Vec<Wave>, gifts: bool) {
        let Some(wave) = waves.first().copied() else { return };
        let Some(light) = self.gift_light_on(who, wave.time, wave.colours, wave.strength) else {
            return;
        };
        let pulse = aurora_render::ui_pulse::Pulse {
            feet: light.feet,
            height: light.height,
            strength: 0.62,
            waves,
            wrap: gifts.then(|| [light.side(), light.from.z - light.feet.z]),
            clock: ctx.input(|i| i.time % 3600.0) as f32,
        };
        let painter = ctx.layer_painter(egui::LayerId::background());
        aurora_render::ui_pulse::paint(&painter, ctx.content_rect(), pulse);
    }

    /// The frame's lights with the ones of the moments: past us as the camera
    /// sees us, so that it edges our avatar without washing it out, and at
    /// the resident a spark leaves or reaches. None while local lights are
    /// off or the moment's option is.
    pub(super) fn with_moment_light(
        &self,
        mut lights: Vec<PointLight>,
        mut shadows: [Option<SpotShadow>; MAX_PROJECTOR_SHADOWS],
    ) -> (Vec<PointLight>, [Option<SpotShadow>; MAX_PROJECTOR_SHADOWS]) {
        let plain = self.demo && crate::demo::gift::mode().as_deref() == Some("plain-light");
        if self.settings.local_light_count == 0 {
            return (lights, shadows);
        }
        if plain || !self.settings.moment_light {
            return (lights, shadows);
        }
        for light in self
            .gift_moment
            .world_lights()
            .into_iter()
            .chain(self.teleport_moment.world_lights())
            .chain(self.friend_moment.world_lights())
        {
            let id = light.around.unwrap_or(self.world.agent_id);
            let Some(at) = crate::ui::context::avatar_position(&self.world, &id) else {
                continue;
            };
            let toward = (self.camera.position - at).with_z(0.0).normalize_or_zero();
            let (toward, height, strength) = match light.around {
                // (on our side of them: their front is lit)
                Some(who) if who != self.world.agent_id => (toward * 0.9, 0.5, LIGHT * 0.3),
                Some(_) => (toward * -1.2, 1.0, LIGHT * 0.4),
                None => (toward * -1.2, 1.4, LIGHT),
            };
            // the frame's list is full: its last light, the least of them, goes
            lights.truncate(crate::scene::lights::MAX_LIGHTS - 1);
            for shadow in &mut shadows {
                *shadow = shadow.take_if(|s| (s.light as usize) < lights.len());
            }
            lights.push(PointLight {
                position: at + toward + Vec3::Z * height,
                radius: LIGHT_RADIUS,
                color: Vec3::from_array(light.colour) * light.strength * strength,
                falloff: 0.2,
                projector: None,
                source_radius: 0.0,
                source_id: 0,
            });
        }
        (lights, shadows)
    }

    /// AURORA_TEST_GIFT_LIGHT: F8 plays the light of a gift around us, and
    /// F9 the whole of a gift of ours to the nearest avatar in view.
    /// Drawn on this viewer only: no gift exists and nothing is sent.
    fn test_gift_light(&mut self, ctx: &egui::Context) {
        if !crate::demo::gift::by_key() {
            return;
        }
        let (ours, given, before) = ctx.input(|i| (i.key_pressed(egui::Key::F8), i.key_pressed(egui::Key::F9), i.modifiers.shift));
        if ours || given {
            // TRIAL: with Shift, as it was before the softer one
            self.gift_moment.as_before = before;
        }
        if ours {
            log::info!("test: a gift's light around us");
            self.gift_moment.try_light(ctx.input(|i| i.time));
        }
        if !given {
            return;
        }
        let (eye, forward) = (self.camera.position, self.camera.forward());
        let me = self.world.agent_id;
        let near = self
            .world
            .objects
            .avatars()
            .filter(|(_, o)| o.full_id != me)
            .filter_map(|(_, o)| Some((o.full_id, crate::ui::context::avatar_position(&self.world, &o.full_id)?)))
            .filter(|(_, at)| (*at - eye).normalize_or_zero().dot(forward) > 0.7)
            .min_by(|a, b| a.1.distance(eye).total_cmp(&b.1.distance(eye)));
        log::info!("test: a gift's light to the nearest avatar in view, found: {}", near.is_some());
        if let Some((who, _)) = near {
            self.gift_moment.given(who, false);
        }
    }

    /// The light of the gifts, around us and around who ours reaches, the
    /// latest first.
    pub(super) fn gift_lights(&self) -> Vec<GiftLight> {
        // ("Light nearby objects" is all of it, whoever gives)
        if self.settings.reduce_motion || !self.settings.moment_light {
            return Vec::new();
        }
        let mut lights = Vec::new();
        for wave in self.gift_moment.waves(self.gift_colours()) {
            let colours = wave.colours.map(crate::ui::moment::linear);
            lights.extend(self.gift_light_on(self.world.agent_id, wave.time, colours, wave.strength));
        }
        if let Some((who, time)) = self.gift_moment.reached().filter(|(_, time)| *time >= 0.0) {
            // Aurora's teal and violet (linear)
            lights.extend(self.gift_light_on(
                who,
                time,
                [[0.09, 0.78, 0.72], [0.42, 0.22, 1.0]],
                self.gift_moment.reach_strength(),
            ));
        }
        lights.sort_by(|a, b| a.time.total_cmp(&b.time));
        lights
    }

    fn gift_light_on(&self, who: uuid::Uuid, time: f32, colours: [[f32; 3]; 2], strength: f32) -> Option<GiftLight> {
        let at = crate::ui::context::avatar_position(&self.world, &who)?;
        let (feet, height) = self.stands(&who, at);
        let toward = self.gift_moment.side(&who).unwrap_or_else(|| way_to(self.camera.position, at));
        Some(GiftLight {
            feet,
            height,
            // (the spark lands on their chest, on our side of them)
            from: at + toward * 0.15 + Vec3::Z * 0.35,
            time,
            colours,
            strength: strength.abs(),
        })
    }

    /// Whether the light of a gift takes its picture's colours.
    fn gift_colours(&self) -> bool {
        self.settings.gift_moment_colours && !(self.demo && crate::demo::gift::mode().as_deref() == Some("plain-light"))
    }

    /// What the light of a gift of ours lays on who it reaches, and on the
    /// ground around them.
    fn paint_gift_light(&self, ctx: &egui::Context) {
        let Some((who, time)) = self.gift_moment.reached().filter(|_| !self.settings.reduce_motion) else {
            return;
        };
        let wave = Wave {
            time,
            colours: [[0.37, 0.92, 0.83], [0.58, 0.36, 0.98]],
            strength: self.gift_moment.reach_strength(),
        };
        self.paint_pulse_on(ctx, who, vec![wave], true);
    }

    /// The feet of an avatar whose middle is `at`, and how tall it is.
    fn stands(&self, who: &uuid::Uuid, at: Vec3) -> (Vec3, f32) {
        let up = (self.scene.name_tag_anchor(who, at).z - at.z - 0.15).clamp(0.4, 2.5);
        (at - Vec3::Z * up, up * 2.0)
    }

    /// AURORA_DEMO_GIFT, frame by frame.
    pub(super) fn demo_gift(&mut self) {
        let Some(mode) = crate::demo::gift::mode().filter(|_| self.demo) else {
            return;
        };
        let agent = self.world.agent_id;
        let eye = self.camera.position;
        let forward = self.camera.forward();
        // the nearest resident in front of the camera
        let near = [crate::demo::DEMO_LOUP, crate::demo::DEMO_NOVA, crate::demo::DEMO_TESS]
            .into_iter()
            .filter_map(|id| Some((id, crate::ui::context::avatar_position(&self.world, &id)?)))
            .filter(|(_, at)| (*at - eye).normalize_or_zero().dot(forward) > 0.8)
            .min_by(|a, b| a.1.distance(eye).total_cmp(&b.1.distance(eye)))
            .map(|(id, _)| id);
        if mode == "sent" || mode == "sent-again" {
            // ours: it leaves, then they keep it
            let Some(to) = near else { return };
            let since = self.frame_count.checked_sub(crate::demo::gift::FIRST_AT);
            if since.is_some_and(|n| n == 0 || mode == "sent-again" && n.is_multiple_of(crate::demo::gift::AGAIN)) {
                if let Some(blocked) = self.world.mutes.get(&to).cloned() {
                    self.world.mutes.remove(&blocked.id, &blocked.name, 0);
                }
                self.world
                    .inventory_offer_sent(to, aurora_i18n::tr!("demo-gift-cardigan"), false, false, None);
            } else if mode == "sent"
                && self.frame_count == crate::demo::gift::KEPT_AT
                && let Some(e) = self.world.apply(crate::demo::gift::kept(to, agent))
            {
                self.on_app_event(e);
            }
            return;
        }
        self.gift_moment.look = mode == "look";
        let folder = self.world.inventory.root;
        if let Some((item, offer)) = crate::demo::gift::event(&mode, self.frame_count, agent, folder, near) {
            log::info!("demo gift: \u{ab}{}\u{bb} at frame {}, from {near:?}", item.name, self.frame_count);
            self.world.inventory.add_items(vec![item]);
            // the plaza's resident is on the demo's block list: not for this run
            if let Some(blocked) = near.and_then(|id| self.world.mutes.get(&id).cloned()) {
                self.world.mutes.remove(&blocked.id, &blocked.name, 0);
            }
            if let Some(e) = self.world.apply(offer) {
                self.on_app_event(e);
            }
        }
        if self.frame_count >= crate::demo::gift::FIRST_AT {
            for n in 0..3 {
                let id = crate::demo::gift::picture(n);
                if !self.ui_images.contains_key(&id) {
                    let (side, rgba) = crate::demo::gift::pixels(n);
                    self.gift_moment.note_picture(id, &rgba);
                    let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &rgba);
                    let texture = self
                        .egui_ctx
                        .load_texture(format!("demo-gift-{n}"), image, egui::TextureOptions::LINEAR);
                    self.ui_images.insert(id, texture);
                }
            }
        }
        if self.frame_count == crate::demo::gift::ANSWER_AT {
            match mode.as_str() {
                "accept" => self.gift_moment.press(Press::Accept),
                "later" => self.gift_moment.press(Press::Later),
                "decline" => self.gift_moment.press(Press::Decline),
                "all" => self.gift_moment.press(Press::All),
                _ => {}
            }
        }
        if mode == "decline" && self.frame_count == crate::demo::gift::ANSWER_AT + 120 {
            // "Decline this gift?"
            self.gift_moment.press(Press::Decline);
        }
    }
}

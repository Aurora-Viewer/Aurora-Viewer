//! The gift in the middle of the view (`ui::gift_moment`), from the app: when
//! it may show, what its answers do, the light it lays on the world, and its
//! demo (AURORA_DEMO_GIFT).

use super::App;
use crate::scene::Stance;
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
/// Whether who the wave leaves is in sight, asked again after a tenth of a
/// second, or for someone else, only: the search goes through every object
/// of the region, 0.4 ms with 30,000 of them.
#[derive(Default)]
pub(super) struct Sight(std::cell::Cell<Option<(uuid::Uuid, std::time::Instant, bool)>>);

impl Sight {
    fn ask(&self, who: uuid::Uuid, now: std::time::Instant, see: impl FnOnce() -> bool) -> bool {
        if let Some((.., seen)) = self
            .0
            .get()
            .filter(|(whose, at, _)| *whose == who && now.duration_since(*at) < crate::scene::hover::REFRESH)
        {
            return seen;
        }
        let seen = see();
        self.0.set(Some((who, now, seen)));
        seen
    }
}

fn way_to(eye: Vec3, at: Vec3) -> Vec3 {
    (eye - at).with_z(0.0).normalize_or(Vec3::X)
}

/// `light` at the end of the frame's lights. A full list gives up its last
/// one, the least of them (a list that fits the uniform stays in it), and
/// what is kept by its place goes with it: its shadow, and its part of a
/// merged lamp, which the new light in that place would take for its own.
fn add_light(lights: &mut Vec<PointLight>, shadows: &mut [Option<SpotShadow>], merged: &mut Vec<(u32, f32)>, light: PointLight) {
    use crate::scene::lights::{LIST, MAX_LIGHTS};
    let room = if lights.len() > MAX_LIGHTS { LIST } else { MAX_LIGHTS };
    lights.truncate(room - 1);
    for shadow in shadows {
        *shadow = shadow.take_if(|s| (s.light as usize) < lights.len());
    }
    merged.retain(|&(at, _)| (at as usize) < lights.len());
    lights.push(light);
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
        let mut shown = gifts(&self.world, &ids);
        if allowed && free {
            shown.extend(self.previews.gifts.iter().cloned());
        }
        if !shown.is_empty() {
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
        if shown.is_empty() && !self.gift_moment.active() {
            return Vec::new();
        }
        let env = Env {
            pics: &self.avatar_pics,
            images: &self.ui_images,
            motion: !self.settings.reduce_motion,
            me: self.world.agent_id,
            colours: self.gift_colours(),
            bell: self.notif_ui.bell,
        };
        let actions = self.gift_moment.show(ctx, p, &self.skin.icons, &shown, allowed, &env);
        self.previews.drop_if(|id| self.gift_moment.put_off(id));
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
                Action::Answer(id, _) if self.previews.answered(id) => {}
                Action::Answer(id, response) => answers.push((id, response)),
                Action::Show(object) => {
                    // (a preview's is nothing to look for)
                    if !object.is_nil() {
                        self.inventory_ui.show_notified(&self.world.inventory, object);
                    }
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
        let Some(light) = self.gift_light_on(who, wave.time, wave.colours) else {
            return;
        };
        let pulse = aurora_render::ui_pulse::Pulse {
            feet: light.feet,
            height: light.height,
            strength: 0.62,
            waves,
            wrap: gifts.then(|| (light.side(), light.chest - light.feet)),
            clock: ctx.input(|i| i.time % 3600.0) as f32,
        };
        let painter = ctx.layer_painter(egui::LayerId::background());
        aurora_render::ui_pulse::paint(&painter, ctx.content_rect(), pulse);
    }

    /// The frame's lights with the ones of the moments: past us as the camera
    /// sees us, so that it edges our avatar without washing it out, and at
    /// the resident a spark leaves or reaches. None while local lights are
    /// off, the moment's option is, or "Only studio lights" is on: it would
    /// tint the photo. `merged`: the frame's merged lamps
    /// (`FrameParams::lights_merged`), without those that had to go.
    pub(super) fn with_moment_light(
        &self,
        mut lights: Vec<PointLight>,
        mut shadows: [Option<SpotShadow>; MAX_PROJECTOR_SHADOWS],
        merged: &mut Vec<(u32, f32)>,
    ) -> (Vec<PointLight>, [Option<SpotShadow>; MAX_PROJECTOR_SHADOWS]) {
        let plain = self.demo && crate::demo::gift::mode().as_deref() == Some("plain-light");
        if self.settings.local_light_count == 0 || self.placed_only() {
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
            // (from a little under their chest)
            let Some(at) = self.stands(&id).map(|s| s.chest - Vec3::Z * 0.4) else {
                continue;
            };
            let toward = (self.camera.position - at).with_z(0.0).normalize_or_zero();
            let (toward, height, strength) = match light.around {
                // (on our side of them: their front is lit)
                Some(who) if who != self.world.agent_id => (toward * 0.9, 0.5, LIGHT * 0.3),
                Some(_) => (toward * -1.2, 1.0, LIGHT * 0.4),
                None => (toward * -1.2, 1.4, LIGHT),
            };
            let light = PointLight {
                position: at + toward + Vec3::Z * height,
                radius: LIGHT_RADIUS,
                color: Vec3::from_array(light.colour) * light.strength * strength,
                falloff: 0.2,
                projector: None,
                source_radius: 0.0,
                source_id: 0,
            };
            add_light(&mut lights, &mut shadows, merged, light);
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
        let (ours, given) = ctx.input(|i| (i.key_pressed(egui::Key::F8), i.key_pressed(egui::Key::F9)));
        if ours {
            log::info!("test: a gift's light around us");
            self.gift_moment.try_light(ctx.input(|i| i.time));
        }
        if !given {
            return;
        }
        let near = self.nearest_in_view();
        log::info!("test: a gift's light to the nearest avatar in view, found: {}", near.is_some());
        if let Some(who) = near {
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
            let who = self.world.agent_id;
            lights.extend(self.gift_light_on(who, wave.time, colours).map(|light| (who, light)));
        }
        if let Some((who, time)) = self.gift_moment.reached().filter(|(_, time)| *time >= 0.0) {
            // Aurora's teal and violet (linear)
            let colours = [[0.09, 0.78, 0.72], [0.42, 0.22, 1.0]];
            lights.extend(self.gift_light_on(who, time, colours).map(|light| (who, light)));
        }
        lights.sort_by(|(_, a), (_, b)| a.time.total_cmp(&b.time));
        // (the wave is the latest one's only)
        if let Some((who, light)) = lights.first_mut().filter(|(_, l)| l.time < aurora_render::gift_light::WAVE_LASTS) {
            let up = Vec3::Z * light.height;
            // (the shoulders too: a pole before them hides nobody)
            let side = way_to(self.camera.position, light.chest).cross(Vec3::Z) * light.height * 0.15;
            let body = [
                light.chest,
                light.feet + up * 0.92,
                light.feet + up * 0.25,
                light.chest + side,
                light.chest - side,
            ];
            let now = std::time::Instant::now();
            light.in_sight = self
                .gift_sight
                .ask(*who, now, || self.scene.in_sight(&self.world, self.camera.position, &body, now));
        }
        lights.into_iter().map(|(_, light)| light).collect()
    }

    fn gift_light_on(&self, who: uuid::Uuid, time: f32, colours: [[f32; 3]; 2]) -> Option<GiftLight> {
        let Stance { chest, feet, height } = self.stands(&who)?;
        let toward = self.gift_moment.side(&who).unwrap_or_else(|| way_to(self.camera.position, chest));
        Some(GiftLight {
            feet,
            height,
            chest,
            toward,
            time,
            colours,
            in_sight: true,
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
        };
        self.paint_pulse_on(ctx, who, vec![wave], true);
    }

    /// Where the body of an avatar is: its bones, or what its place says
    /// while it has none. None for one no light may point at.
    fn stands(&self, who: &uuid::Uuid) -> Option<Stance> {
        if !self.world.rlva_may_point_at(*who) {
            return None;
        }
        self.scene.stance(&self.world, who, std::time::Instant::now()).or_else(|| {
            let at = crate::ui::context::avatar_position(&self.world, who)?;
            let up = (self.scene.name_tag_anchor(who, at).z - at.z - 0.15).clamp(0.4, 2.5);
            Some(Stance {
                chest: at + Vec3::Z * 0.56 * up,
                feet: at - Vec3::Z * up,
                height: up * 2.0,
            })
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sight_is_kept_a_tenth_of_a_second() {
        let (sight, start) = (Sight::default(), std::time::Instant::now());
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let (one, other) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        assert!(!sight.ask(one, at(0), || false));
        assert!(!sight.ask(one, at(99), || unreachable!("kept")));
        assert!(sight.ask(one, at(100), || true));
        assert!(sight.ask(one, at(150), || unreachable!("kept")));
        // never another's
        assert!(!sight.ask(other, at(151), || false));
        assert!(sight.ask(one, at(152), || true));
    }

    #[test]
    fn a_moments_light_takes_nothing_of_the_lamp_it_replaces() {
        use crate::scene::lights::{LIST, MAX_LIGHTS};
        let lamp = |x: usize| PointLight {
            position: Vec3::X * x as f32,
            radius: 5.0,
            color: Vec3::ONE,
            falloff: 1.0,
            projector: None,
            source_radius: 0.0,
            source_id: 0,
        };
        let shadow = |light: usize| {
            Some(SpotShadow {
                light: light as u32,
                fade: 1.0,
            })
        };
        for full in [MAX_LIGHTS, LIST] {
            let last = full - 1;
            let mut lights: Vec<_> = (0..full).map(lamp).collect();
            let mut shadows = [shadow(2), shadow(last)];
            let mut merged = vec![(3, 0.5), (last as u32 - 1, 0.25), (last as u32, 0.1)];
            // (several in one frame)
            for gift in [9000, 9001] {
                add_light(&mut lights, &mut shadows, &mut merged, lamp(gift));
                assert_eq!(lights.len(), full);
                assert_eq!(lights[last].position.x, gift as f32);
                assert_eq!(merged, [(3, 0.5), (last as u32 - 1, 0.25)], "{full} lights");
                assert!(shadows[0].is_some() && shadows[1].is_none());
            }
        }
        // room left: nothing goes
        let (mut lights, mut merged) = (vec![lamp(0), lamp(1)], vec![(1, 0.5)]);
        let mut shadows = [shadow(1)];
        add_light(&mut lights, &mut shadows, &mut merged, lamp(9000));
        assert_eq!((lights.len(), merged.len(), shadows[0].is_some()), (3, 1, true));
    }
}

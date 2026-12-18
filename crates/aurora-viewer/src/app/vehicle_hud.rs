//! The vehicle instruments (wolf menu › Vehicles): what they read in the
//! world each frame, and what their buttons do. Aurora's own; the rules are
//! `crate::vehicle_hud`, the drawing `ui/vehicle_hud.rs`.
use super::*;
use crate::scene::Scene;
use crate::vehicle_hud::{self as hud, Action, Mode, Reading};

/// The session's state of the instruments; the choices are in the settings.
#[derive(Default)]
pub(super) struct VehicleHud {
    motion: hud::Motion,
    aboard: hud::Aboard,
    calibration: hud::Calibration,
    laps: hud::Laps,
    top_speed: f32,
    /// `AURORA_DEMO_VEHICLE`'s mode, until the menu chooses another: the
    /// saved choice is left alone.
    demo: Option<crate::demo::vehicle::Demo>,
    demo_read: bool,
    /// `AURORA_DEMO_WEATHER_TILE`'s tile hidden from its menu, for the run.
    demo_weather_hidden: bool,
}

/// The land's height under `p`, once its patch has come.
fn land(world: &World, p: Vec3) -> Option<f32> {
    world.regions.values().find_map(|r| {
        let off = world.region_offset(r.handle)?;
        let (x, y) = (p.x - off.x, p.y - off.y);
        let hm = &r.heightmap;
        if !(x >= 0.0 && y >= 0.0 && x < hm.size_x as f32 && y < hm.size_y as f32) {
            return None;
        }
        let patch = (y as u32 / 16) * hm.patches_x + x as u32 / 16;
        hm.patch_received
            .get(patch as usize)
            .is_some_and(|received| *received)
            .then(|| hm.sample(x, y))
    })
}

/// The root of what the object at `idx` sits on.
fn seat_root(world: &World, idx: usize) -> Option<usize> {
    let mut at = world.objects.parent_of(world.objects.get(idx)?)?;
    // (a linkset is one level deep: the bound is against a loop in bad data)
    for _ in 0..8 {
        match world.objects.get(at).and_then(|o| world.objects.parent_of(o)) {
            Some(parent) => at = parent,
            None => break,
        }
    }
    Some(at)
}

fn physical(o: &crate::world::objects::Object) -> bool {
    o.update_flags & crate::build::edits::FLAGS_USE_PHYSICS != 0
}

/// The vehicles around with someone aboard, ours left out. None under RLVa
/// `@showminimap` and `@shownearby`: the radar says where people are.
fn contacts(world: &World, ours: Option<usize>, velocity: Vec3, now: Instant) -> Vec<hud::Contact> {
    if radar_restricted(world) {
        return Vec::new();
    }
    let me = world.agent.position;
    let roots: std::collections::BTreeSet<usize> = world
        .objects
        .avatars()
        .filter(|(_, o)| o.parent_id != 0 && o.full_id != world.agent_id && !world.is_local_copy(&o.full_id))
        .filter_map(|(idx, _)| seat_root(world, idx))
        .filter(|root| Some(*root) != ours)
        .collect();
    roots
        .into_iter()
        .filter_map(|root| {
            let o = world.objects.get(root)?;
            // someone on a bench is no traffic
            if !physical(o) && o.velocity.length() < hud::UNDERWAY {
                return None;
            }
            let (p, _, _) = Scene::object_transform_unshifted(world, root, now)?;
            let at = p - me;
            (at.is_finite() && o.velocity.is_finite()).then(|| hud::Contact {
                at,
                velocity: o.velocity,
                risk: hud::collision_risk(at, o.velocity, velocity),
            })
        })
        .collect()
}

fn radar_restricted(world: &World) -> bool {
    world.rlva.has("showminimap") || world.rlva.has("shownearby")
}

/// The border ahead; its region's name is hidden under RLVa `@showloc`.
fn crossing(world: &World, velocity: Vec3) -> Option<hud::Crossing> {
    let r = world.main()?;
    let size = glam::Vec2::new(r.heightmap.size_x as f32, r.heightmap.size_y as f32);
    let at = world.agent.position.truncate();
    let v = velocity.truncate();
    let (distance, seconds) = hud::border(at, v, size)?;
    // a metre past the border
    let there = at + v * seconds + v.normalize_or_zero();
    let (ox, oy) = world.main_origin()?;
    let (gx, gy) = (f64::from(ox) + f64::from(there.x), f64::from(oy) + f64::from(there.y));
    let connected = world.regions.values().find(|r| {
        let (x, y) = aurora_net::handle_to_origin(r.handle);
        let (x, y) = (f64::from(x), f64::from(y));
        gx >= x && gy >= y && gx < x + f64::from(r.heightmap.size_x) && gy < y + f64::from(r.heightmap.size_y)
    });
    let known = connected.is_some() || world.map.sim_at_global(gx, gy).is_some();
    let slot = (gx >= 0.0 && gy >= 0.0).then_some(((gx / 256.0) as u32, (gy / 256.0) as u32));
    let name = if world.rlva.has("showloc") {
        String::new()
    } else {
        connected
            .map(|r| r.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| world.map.sim_at_global(gx, gy).map(|(_, s)| s.name.clone()))
            .unwrap_or_default()
    };
    Some(hud::Crossing {
        distance,
        seconds,
        name,
        // only a slot the grid said is empty: one not asked for yet is unknown
        edge: !known && slot.is_some_and(|slot| world.map.null_sims.contains(&slot)),
    })
}

fn waypoint(world: &World, velocity: Vec3) -> Option<hud::Waypoint> {
    let t = world.map.track.as_ref().filter(|t| !t.pending && !t.invalid)?;
    let me = world.agent_global()?;
    let to = (glam::DVec2::new(t.x, t.y) - me.truncate()).as_vec2();
    Some(hud::Waypoint::new(t.label.clone(), to, velocity.truncate()))
}

impl VehicleHud {
    /// What the instruments of `mode` show now.
    fn read(&mut self, world: &World, now: Instant) -> Reading {
        let agent = world.objects.index_of_uuid(&world.agent_id);
        let seat = agent.and_then(|idx| seat_root(world, idx));
        let seat_object = seat.and_then(|idx| world.objects.get(idx));
        // what a physical or keyframed vehicle reports: the simulator's own
        // velocity, which the drawn place only follows with corrections. A
        // zero is none: at rest, or a compressed update, which carries no
        // velocity and is stored as zero (the Second Life viewer keeps the
        // last one, LLViewerObject::processUpdateMessage): the drawn place
        let reported = seat_object.map(|o| o.velocity).filter(|v| *v != Vec3::ZERO);
        if let Some(global) = world.agent_global()
            && let Some(from) = self.motion.advance(now, global, reported)
        {
            self.laps.advance(now, from, global);
        }
        let velocity = self.motion.velocity;
        let ground_speed = velocity.truncate().length();
        let on_physical = seat_object.is_some_and(physical);
        if self.aboard.update(seat_object.map(|o| o.full_id), on_physical, velocity.length()) {
            // another vehicle: another forward, another record
            self.calibration = hud::Calibration::default();
            self.top_speed = 0.0;
        }
        self.top_speed = self.top_speed.max(ground_speed);
        let me = world.agent.position;
        let water = world.main_water_height();
        let ground = |p: Vec3| land(world, p);
        let here = ground(me);
        let wind = world.main().map(|r| {
            // the region's, never the Aurora Weather window's: vehicles sail
            // on what the simulator blows
            let blowing = r.wind.velocity(me, r.heightmap.size_x as f32);
            (hud::Wind::of(blowing), hud::Wind::apparent(blowing, velocity))
        });
        Reading {
            velocity,
            attitude: self.calibration.attitude(body_rotation(world, now)),
            top_speed: self.top_speed,
            wind,
            altitude: me.z - water,
            above_ground: here.map(|g| me.z - g),
            terrain: hud::terrain_ahead(me, velocity, ground),
            bottom: hud::bottom_ahead(me, velocity, water, ground),
            crossing: crossing(world, velocity),
            waypoint: waypoint(world, velocity),
            contacts: contacts(world, seat, velocity, now),
            // (the app's: `vehicle_hud_windows`)
            sea: None,
            wind_trend: None,
        }
    }
}

/// Our body's rotation in the world: through its seat when it has one.
fn body_rotation(world: &World, now: Instant) -> glam::Quat {
    world
        .objects
        .index_of_uuid(&world.agent_id)
        .filter(|idx| world.objects.get(*idx).is_some_and(|o| o.parent_id != 0))
        .and_then(|idx| Scene::object_transform_unshifted(world, idx, now))
        .map(|(_, rotation, _)| rotation)
        .filter(|r| r.is_finite())
        .unwrap_or_else(|| world.agent.body_rotation())
}

impl App {
    /// The mode whose instruments are chosen now.
    pub(super) fn vehicle_mode(&self) -> Option<Mode> {
        self.vehicle_hud.demo.as_ref().map(|d| d.mode).or(self.settings.vehicle_hud.mode)
    }

    /// The choices as the menu ticks them.
    pub(super) fn vehicle_prefs(&self) -> hud::Prefs {
        hud::Prefs {
            mode: self.vehicle_mode(),
            // (the demo's tile ticked while it shows)
            weather: self.weather_tile_shown(),
            ..self.settings.vehicle_hud.clone()
        }
    }

    /// The weather tile is shown: its switch, or the demo's.
    pub(super) fn weather_tile_shown(&self) -> bool {
        self.settings.vehicle_hud.weather || self.weather_tile_demo()
    }

    /// The demo's weather tile is shown (the saved choice left alone).
    fn weather_tile_demo(&self) -> bool {
        self.demo && ui::vehicle_hud::weather_demo_size().is_some() && !self.vehicle_hud.demo_weather_hidden
    }

    /// Boating's Sea instrument is shown (it reads the forecast's wind).
    pub(super) fn sea_instrument_shown(&self) -> bool {
        self.in_world() && self.vehicle_mode() == Some(Mode::Boating) && self.settings.vehicle_hud.shows(Mode::Boating, hud::Widget::Sea)
    }

    /// The weather at a glance (the weather tile's, the top bar's readout).
    pub(super) fn weather_glance(&self, p: &crate::theme::Palette) -> ui::weather_window::Glance {
        ui::weather_window::glance(p, &self.settings.weather, &self.auto_weather)
    }

    /// How much the wind rises within the hour, from the auto weather's
    /// forecast (its gusts, now and an hour on).
    fn wind_trend(&self) -> Option<f32> {
        let points = &self.auto_weather.forecast()?.points;
        let hour = points.iter().position(|pt| pt.unix - points[0].unix >= 3600.0)?;
        Some(points[hour].wind - points[0].wind)
    }

    /// Each frame: the weather tile, and the instruments of the chosen
    /// mode, over the world.
    pub(super) fn vehicle_hud_windows(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if self.demo && !std::mem::replace(&mut self.vehicle_hud.demo_read, true) {
            self.vehicle_hud.demo = crate::demo::vehicle::Demo::from_env();
        }
        if self.in_world() && self.weather_tile_shown() {
            let glance = self.weather_glance(p);
            let size = if self.demo { ui::vehicle_hud::weather_demo_size() } else { None };
            if let Some(action) = ui::vehicle_hud::show_weather(ctx, p, &glance, self.auto_weather.forecast(), size) {
                self.vehicle_hud_action(action);
            }
        }
        let Some(mode) = self.vehicle_mode().filter(|_| self.in_world()) else {
            return;
        };
        let now = Instant::now();
        let mut reading = self.vehicle_hud.read(&self.world, now);
        if let Some(made_up) = self.vehicle_hud.demo.as_ref().and_then(|d| d.reading(now)) {
            reading = made_up;
        } else if self.settings.vehicle_hud.aboard_only && !self.vehicle_hud.aboard.vehicle() {
            return;
        } else {
            // the waves Aurora draws (enhanced water's): none without them
            reading.sea = (self.settings.water_effects.enabled && self.settings.water_effects.waves)
                .then(|| hud::SeaReading::of(&self.scene.lists.water_sea));
            reading.wind_trend = self.wind_trend();
        }
        // the radar of a car lies on the region's picture (none under
        // @showminimap and @showworldmap: region_image)
        let mut ground = Vec::new();
        if mode == Mode::Driving && self.settings.vehicle_hud.shows(mode, hud::Widget::Radar) {
            let me = self.world.agent.position.truncate();
            let handles: Vec<_> = self.world.regions.keys().copied().collect();
            for handle in handles {
                let Some((off, size)) = self.world.region_offset(handle).zip(
                    self.world
                        .regions
                        .get(&handle)
                        .map(|r| glam::Vec2::new(r.heightmap.size_x as f32, r.heightmap.size_y as f32)),
                ) else {
                    continue;
                };
                let from = off.truncate() - me;
                let far = ui::vehicle_hud::range(mode) * 1.5;
                if from.x > far || from.y > far || from.x + size.x < -far || from.y + size.y < -far {
                    continue;
                }
                if let Some(picture) = self.minimap_ui.region_image(ctx, &self.world, &mut self.map_tiles, handle) {
                    ground.push(ui::vehicle_hud::Ground { picture, from, size });
                }
            }
        }
        let view = ui::vehicle_hud::View {
            mode,
            prefs: &self.settings.vehicle_hud,
            reading: &reading,
            laps: &self.vehicle_hud.laps,
            ground: &ground,
            radar_restricted: radar_restricted(&self.world),
            now,
        };
        if let Some(action) = ui::vehicle_hud::show(ctx, p, &view) {
            self.vehicle_hud_action(action);
        }
    }

    pub(super) fn vehicle_hud_action(&mut self, action: Action) {
        let now = Instant::now();
        match action {
            Action::OpenWeather => {
                self.open_aurora_weather();
                return;
            }
            Action::Weather if self.weather_tile_demo() => {
                // the demo's tile: hidden for the run, the saved choice left
                self.vehicle_hud.demo_weather_hidden = true;
                return;
            }
            Action::Fahrenheit => {
                self.settings.weather.auto.fahrenheit = !self.settings.weather.auto.fahrenheit;
                self.settings.save();
                return;
            }
            _ => {}
        }
        let prefs = &mut self.settings.vehicle_hud;
        match action {
            Action::Toggle(mode) => {
                if let Some(demo) = self.vehicle_hud.demo.take() {
                    prefs.mode = Some(demo.mode);
                }
                prefs.toggle(mode);
            }
            Action::Widget(mode, widget) => prefs.flip(mode, widget),
            Action::Speed(mode, unit) => prefs.of_mut(mode).speed = unit,
            Action::Feet => prefs.feet = !prefs.feet,
            Action::Weather => prefs.weather = !prefs.weather,
            Action::OpenWeather | Action::Fahrenheit => return,
            Action::AboardOnly => prefs.aboard_only = !prefs.aboard_only,
            // the session's own: nothing to save
            Action::Calibrate => {
                let body = body_rotation(&self.world, now);
                self.vehicle_hud.calibration = hud::Calibration::new(body, self.vehicle_hud.motion.velocity);
                return;
            }
            Action::LapLine => {
                if let Some(at) = self.world.agent_global() {
                    let heading = if self.vehicle_hud.motion.velocity.truncate().length() > hud::UNDERWAY {
                        hud::bearing(self.vehicle_hud.motion.velocity.truncate())
                    } else {
                        self.vehicle_hud.calibration.attitude(body_rotation(&self.world, now)).heading
                    };
                    self.vehicle_hud.laps.set(now, at, heading);
                }
                return;
            }
            Action::LapClear => {
                self.vehicle_hud.laps.clear();
                return;
            }
            Action::TopSpeedClear => {
                self.vehicle_hud.top_speed = 0.0;
                return;
            }
        }
        self.settings.save();
    }
}

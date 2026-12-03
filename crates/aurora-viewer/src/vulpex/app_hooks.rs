//! Vulpex's part of the frame loop: the Combat state the `App` keeps and the
//! code Aurora's `app.rs` calls at its hooks, one line each. A child of
//! `app` (attached with `#[path]`) so it reaches the `App`'s private fields.
use super::*;
use uuid::Uuid;

/// The `App`'s Vulpex state, one field of the `App` (`self.vulpex`).
pub(super) struct Vulpex {
    /// The bridge's Combat subscription: (worn bridge, on, when asked).
    pub(super) combat_subscription: Option<(uuid::Uuid, bool, Instant)>,
    /// The ping key held down, and where (the ping wheel after `hold_ms`).
    pub(super) tactical_press: Option<crate::combat::ping_ui::Press>,
    /// The last Combat autosave tick.
    pub(super) combat_saved: Instant,
    pub(super) combat_window: ui::combat_window::CombatWindow,
    /// The picture of the annotated map being made on a worker
    /// (vulpex/map_export.rs): its message when it is done.
    pub(super) map_export: Option<std::sync::mpsc::Receiver<String>>,
}

impl Default for Vulpex {
    fn default() -> Self {
        Self {
            combat_subscription: None,
            tactical_press: None,
            combat_saved: Instant::now(),
            combat_window: Default::default(),
            map_export: None,
        }
    }
}

impl App {
    /// "Report a bug" (login screen, top bar, Help menu) while Vulpex has no
    /// bug tracker of its own (D4): the version goes to the clipboard for the
    /// report, and the Vulpex Discord opens when there is one. False when
    /// `links::NEW_ISSUE` is set: Aurora's route then opens it.
    pub(super) fn vulpex_report_bug(&self) -> bool {
        if !crate::links::NEW_ISSUE.is_empty() {
            return false;
        }
        self.copy_version();
        if !crate::links::DISCORD.is_empty() {
            log::info!("bug report: opening the Vulpex Discord");
            self.egui_ctx.open_url(egui::OpenUrl::new_tab(crate::links::DISCORD));
        }
        true
    }

    /// Logout: the journal is written out and the session's Combat state,
    /// the maps that drew it and the bridge's Combat data are cleared.
    pub(super) fn vulpex_logout(&mut self) {
        self.chat_ui.combat.journal.flush(&self.chat_ui.combat.history);
        self.chat_ui.combat = Default::default();
        self.minimap_ui = Default::default();
        self.people_map_ui = Default::default();
        self.bridge_runtime.clear_combat();
        self.settings.maps.tactical.reset_session();
        self.vulpex.tactical_press = None;
    }

    /// The ping wheel is open: the mouse, the wheel and the name tags are its.
    pub(super) fn vulpex_wheel_open(&self) -> bool {
        self.vulpex
            .tactical_press
            .is_some_and(|press| press.wheel(self.settings.maps.tactical.hold_ms))
    }

    /// Mouselook turn rate while zoomed (Combat's zoomed aim sensitivity).
    pub(super) fn vulpex_zoom_look_scale(&self) -> f32 {
        let zoom = if self.settings.combat.enabled {
            self.settings.combat.zoom_sensitivity
        } else {
            0.0
        };
        self.camera.zoom_look_scale(&self.settings.camera, zoom)
    }

    /// The medal pictures to load.
    pub(super) fn vulpex_medal_images(&self) -> Vec<uuid::Uuid> {
        if !(self.settings.combat.medals || self.chat_ui.combat.preview_medal.is_some() || self.panels.combat) {
            return Vec::new();
        }
        self.settings
            .combat
            .medal_textures
            .iter()
            .filter_map(|s| uuid::Uuid::parse_str(s).ok())
            .filter(|id| !id.is_nil())
            .collect()
    }

    /// Start of the frame: what Combat switches off, the region change, the
    /// autosave and the demo scenarios (`AURORA_DEMO_COMBAT`).
    pub(super) fn vulpex_frame_start(&mut self) {
        self.settings.maps.tactical.combat_enabled = self.settings.combat.enabled;
        if !self.settings.combat.enabled {
            self.chat_ui.combat.voices.clear();
            self.chat_ui.combat.medals.clear();
            self.chat_ui.combat.medal_started = None;
            self.chat_ui.combat.voice_after = None;
            self.chat_ui.combat.last_kill = None;
            self.chat_ui.combat.preview_medal = None;
        }
        if !self.settings.maps.tactical.available() {
            self.settings.maps.tactical.stop_tools();
            self.vulpex.tactical_press = None;
        }
        if !self.settings.maps.tactical.pings_enabled {
            self.vulpex.tactical_press = None;
            self.settings.maps.tactical.session.aimed_ping = None;
        }
        if self
            .vulpex
            .tactical_press
            .is_some_and(|press| press.region != self.world.main_region)
        {
            self.vulpex.tactical_press = None;
        }
        // the one region change detection of the frame: the bridge reads the result
        if let Some(region) = self.world.main_region {
            let key = crate::combat::sets::RegionKey {
                grid: self.settings.login_uri(),
                region,
            };
            self.settings.maps.tactical.enter_region(key, &self.world.region_name());
        }
        // Combat autosave: once a second, the working copy goes into its set
        // and the file is written when a Combat setting was marked unsaved
        // (the window close and the logout save on their own).
        if self.vulpex.combat_saved.elapsed() >= Duration::from_secs(1) {
            self.settings.maps.tactical.save_set();
            if std::mem::take(&mut self.settings.maps.tactical.session.unsaved) && !self.demo {
                self.settings.save();
            }
            self.vulpex.combat_saved = Instant::now();
        }
        if self.demo && std::env::var_os("AURORA_DEMO_COMBAT").is_some() {
            self.vulpex_demo();
        }
    }

    /// The `AURORA_DEMO_COMBAT` scenarios (docs/TESTING.md, "Combat 2.0").
    fn vulpex_demo(&mut self) {
        let ping_demo = std::env::var("AURORA_DEMO_COMBAT").is_ok_and(|value| matches!(value.as_str(), "pings" | "ping-wheel"));
        let navigation_demo = ping_demo || std::env::var("AURORA_DEMO_COMBAT").is_ok_and(|value| value == "navigation");
        if self.frame_count == 600 {
            self.world.chat_log.set_grid("demo".into());
            self.world.chat_log.login_named(self.world.agent_id, None);
            self.panels.chat = !navigation_demo;
            self.panels.minimap = true;
            self.panels.people = false;
            let rect = self.egui_ctx.content_rect();
            ui::widgets::place_floater(
                &self.egui_ctx,
                "conversations",
                egui::pos2(16.0, (rect.bottom() - 364.0).max(80.0)),
                egui::vec2(760.0, 300.0),
            );
            let workspace_demo = navigation_demo
                || std::env::var("AURORA_DEMO_COMBAT")
                    .is_ok_and(|value| matches!(value.as_str(), "workspace" | "callouts" | "allies" | "feed" | "feed-cards"));
            self.settings.combat.journal = true;
            self.settings.combat.killmarker = !workspace_demo;
            self.settings.combat.medals = !workspace_demo;
            self.settings.combat.feed = !workspace_demo;
            self.settings.combat.feed_position = crate::combat::Settings::default().feed_position;
            self.settings.maps.tactical.enabled = true;
            if std::env::var("AURORA_DEMO_COMBAT").is_ok_and(|value| value == "allies") {
                // The demo avatars all wear the title "Aurora": that tag allies them,
                // and the nearest one is also ticked by name.
                self.settings.combat.enabled = true;
                self.settings.maps.tactical.tools_enabled = true;
                self.settings.maps.tactical.allies.add_tag("Aurora");
                let nearest = ui::minimap::avatars(&self.world).into_iter().next().map(|(id, ..)| id);
                if let Some(id) = nearest {
                    self.settings.maps.tactical.recipients.insert(id, true);
                }
                self.panels.minimap = true;
            }
            if let Ok(value) = std::env::var("AURORA_DEMO_COMBAT")
                && matches!(value.as_str(), "feed" | "feed-cards")
            {
                // The kill feed in its test mode, with its made-up kills.
                self.settings.combat.enabled = true;
                self.settings.combat.feed = true;
                self.settings.combat.feed_test = true;
                self.settings.combat.feed_position = [0.55, 0.22];
                self.settings.combat.feed_style = if value == "feed" {
                    crate::combat::feed::STYLE_COMPACT
                } else {
                    crate::combat::feed::STYLE_CARDS
                };
            }
            if std::env::var("AURORA_DEMO_COMBAT").is_ok_and(|value| value == "callouts") {
                let (x, y) = ui::minimap::to_global(&self.world, self.world.agent.position);
                self.settings.maps.tactical.markers = crate::combat::tactical::demo_callouts([x, y], self.world.agent.position.z as f64);
                self.settings.maps.tactical.session.editing = true;
            }
            self.settings.maps.tactical.pings_enabled = navigation_demo || !workspace_demo;
            if navigation_demo {
                self.settings.combat.enabled = true;
                self.settings.maps.tactical.tools_enabled = true;
                self.settings.maps.tactical.offscreen_pings = true;
                self.panels.minimap = false;
                self.settings.maps.tactical.session.pings.clear();
                for (n, (dx, dy, kind)) in [(45.0, 0.0, 1), (46.0, 1.0, 3), (-45.0, 0.0, 2), (0.0, 45.0, 0), (0.0, -45.0, 3)]
                    .into_iter()
                    .enumerate()
                {
                    self.settings.maps.tactical.session.pings.push(crate::combat::tactical::Ping::new(
                        crate::combat::tactical::Marker {
                            id: uuid::Uuid::new_v4(),
                            name: crate::combat::tactical::kind_name(kind).into(),
                            position: [
                                self.world.main_origin().map_or(0, |o| o.0) as f64 + self.world.agent.position.x as f64 + dx,
                                self.world.main_origin().map_or(0, |o| o.1) as f64 + self.world.agent.position.y as f64 + dy,
                                self.world.agent.position.z as f64 + 2.0,
                            ],
                            color: self.settings.maps.tactical.colors[kind],
                            ..Default::default()
                        },
                        kind,
                        Instant::now() + Duration::from_millis(n as u64),
                    ));
                }
            }
            let (x, y) = ui::minimap::to_global(&self.world, self.world.agent.position);
            self.settings
                .maps
                .tactical
                .add_marker([x + 12.0, y - 8.0, self.world.agent.position.z as f64]);
            self.settings.maps.tactical.markers[0].radius = 6.0;
            for (shape, start, end) in [
                (
                    crate::combat::tactical::Shape::Square,
                    [x - 22.0, y + 10.0, 30.0],
                    [x - 10.0, y + 22.0, 30.0],
                ),
                (
                    crate::combat::tactical::Shape::Line,
                    [x - 22.0, y - 18.0, 30.0],
                    [x + 20.0, y - 12.0, 30.0],
                ),
            ] {
                if let Some(marker) = crate::combat::tactical::Marker::drawn(shape, start, end, self.settings.maps.tactical.colors[2]) {
                    self.settings.maps.tactical.markers.push(marker);
                }
            }
        }
        if ping_demo && self.frame_count == 620 {
            let cfg = &mut self.settings.maps.tactical;
            cfg.seconds = 30.0;
            cfg.distances = true;
            cfg.share = true;
            cfg.send_enabled = true;
            cfg.ping_audience = 1;
            let alex = uuid::Uuid::from_u128(0xc201);
            let mika = uuid::Uuid::from_u128(0xc202);
            self.world.social.names.insert(alex, "Alex Rivers".into());
            self.world.social.names.insert(mika, "Mika Stone".into());
            cfg.session.pings.clear();
            let forward = self.camera.forward();
            let right = forward.cross(Vec3::Z).normalize_or(Vec3::Y);
            let (ox, oy) = self.world.main_origin().unwrap_or_default();
            for (offset, height, kind, sender) in [(-8.0, 6.0, 1, alex), (8.0, 0.0, 3, mika), (0.0, 0.0, 2, uuid::Uuid::nil())] {
                let point = self.camera.position + forward * 32.0 + right * offset + Vec3::Z * height;
                let mut ping = crate::combat::tactical::Ping::new(
                    crate::combat::tactical::Marker {
                        id: uuid::Uuid::new_v4(),
                        position: [ox as f64 + point.x as f64, oy as f64 + point.y as f64, point.z as f64],
                        name: crate::combat::tactical::kind_name(kind).into(),
                        color: cfg.colors[kind],
                        ..Default::default()
                    },
                    kind,
                    Instant::now(),
                );
                ping.sender = sender;
                if ping.own() {
                    ping.responders.insert(alex);
                    ping.sharing = crate::combat::pings::ShareState::Attempted;
                }
                cfg.session.pings.push(ping);
            }
            if std::env::var("AURORA_DEMO_COMBAT").is_ok_and(|value| value == "ping-wheel") {
                self.vulpex.tactical_press = Some(crate::combat::ping_ui::Press {
                    since: Instant::now() - Duration::from_secs(1),
                    point: cfg.session.pings.last().map(|p| p.marker.position),
                    center: self.egui_ctx.content_rect().center(),
                    target: None,
                    upgrade: None,
                    contact: false,
                    region: self.world.main_region,
                });
            }
        }
        if !navigation_demo && self.frame_count >= 600 && self.frame_count.is_multiple_of(60) {
            let kind = "DEATH";
            let report = serde_json::json!({"event":kind,"owner":self.world.agent_id,"target":crate::demo::DEMO_FRIEND,"damage":25.0,"type":5,"weapon":"Demo weapon"});
            if let Some(event) = crate::combat::wire::official(&report, Some(true), Some("Demo weapon".into())) {
                self.chat_ui
                    .combat
                    .record(event, self.world.agent_id, &self.settings.combat, Instant::now());
            }
            if (self.frame_count - 600).is_multiple_of(240) {
                let (x, y) = ui::minimap::to_global(&self.world, self.world.agent.position);
                self.settings.maps.tactical.session.pings.clear();
                self.settings.maps.tactical.ping(
                    [x + 8.0, y + 5.0, self.world.agent.position.z as f64],
                    ((self.frame_count - 600) / 240) as usize % 4,
                );
            }
        }
    }

    /// The frame's Combat events from the bridge: the kill sound, the
    /// record, the journal and the voices.
    pub(super) fn vulpex_network_events(&mut self) {
        let now = Instant::now();
        let lost = self.bridge_runtime.take_combat_loss();
        self.chat_ui.combat.note_loss(lost);
        if lost > 0 {
            self.world.system_message(aurora_i18n::tr!("combat-loss", count = lost));
        }
        for mut event in self.bridge_runtime.take_combat_events() {
            if !self.settings.combat.active() {
                continue;
            }
            if event.weapon.is_none() {
                event.weapon = event
                    .rezzer
                    .and_then(|id| self.known_object_name(&id))
                    .or_else(|| event.source.and_then(|id| self.known_object_name(&id)));
            }
            let cfg = &self.settings.combat;
            if event.own_kill(self.world.agent_id)
                && cfg.kill_sound
                && let crate::ui::combat_cards::AssetId::Id(id) = crate::ui::combat_cards::asset_id(&cfg.kill_asset)
            {
                self.scene.sounds.play_ui_gain(self.audio_engine.as_ref(), id, cfg.kill_volume);
            }
            self.chat_ui
                .wanted_names
                .extend([event.actor, event.target].into_iter().filter(|id| !id.is_nil()));
            self.chat_ui.combat.record(event, self.world.agent_id, cfg, now);
        }
        if self.settings.combat.journal
            && let Some(folder) = self.world.chat_log.dir()
        {
            self.chat_ui.combat.journal.open(&folder.join("combat"));
        }
        self.chat_ui.combat.journal.poll(&self.chat_ui.combat.history);
        if self.chat_ui.combat.journal.error.is_some() && !self.chat_ui.combat.journal.warned {
            self.chat_ui.combat.journal.warned = true;
            self.world.system_message(aurora_i18n::tr!("combat-journal-error"));
        }
        if let Some((id, gain)) = self.chat_ui.combat.voice(&self.settings.combat, now) {
            self.scene.sounds.play_ui_gain(self.audio_engine.as_ref(), id, gain);
        }
    }

    /// The Combat mode switch (toolbar and Advanced menu).
    pub(super) fn vulpex_toggle_combat_mode(&mut self) {
        self.settings.combat.enabled = !self.settings.combat.enabled;
        self.settings.save();
    }

    /// Before Preferences draw: what the Combat search results need of the world.
    pub(super) fn vulpex_options_before(&mut self, open: bool) {
        if open && (!self.options_ui.query.is_empty() || self.options_ui.modified_view) {
            self.options_ui.tactical_context = crate::combat::tactical::Context::from_world(&self.world, &self.settings.maps.tactical);
        }
    }

    /// After Preferences drew: a medal preview asked for there.
    pub(super) fn vulpex_options_after(&mut self, res: &mut ui::options::OptionsResult) {
        if let Some(slot) = res.combat_preview.take() {
            self.vulpex_preview_award(slot);
        }
    }

    /// A medal's banner and announcement, as a kill would show them.
    fn vulpex_preview_award(&mut self, slot: usize) {
        let Some(&award) = crate::combat::awards::Award::ALL.get(slot) else {
            return;
        };
        self.chat_ui.combat.preview_award(award, Instant::now());
        if let Some(asset) = self.settings.combat.announcement_assets.get(slot)
            && let Ok(id) = uuid::Uuid::parse_str(asset)
            && !id.is_nil()
        {
            self.scene.sounds.play_ui_gain(
                self.audio_engine.as_ref(),
                id,
                self.settings.combat.voice_volume * self.settings.combat.family_volume[award.family().index()],
            );
        }
    }

    /// Combat: no name tags over the crosshair in mouselook nor under the
    /// ping wheel, whose centre says what a release will do.
    pub(super) fn vulpex_avatar_tags(&self, tags: ui::hud::AvatarTags) -> ui::hud::AvatarTags {
        if self.settings.combat.enabled && self.camera.mouselook() || self.vulpex_wheel_open() {
            ui::hud::AvatarTags::Hidden
        } else {
            tags
        }
    }
}

/// The fields of the `App` the world overlay draws from. Built field by field
/// at its hook, because the frame still holds other fields of the `App` there.
pub(super) struct Overlay<'a> {
    pub(super) world: &'a World,
    pub(super) settings: &'a mut crate::settings::Settings,
    pub(super) combat: &'a mut crate::combat::State,
    pub(super) ui_images: &'a std::collections::HashMap<uuid::Uuid, egui::TextureHandle>,
    pub(super) press: Option<crate::combat::ping_ui::Press>,
    pub(super) mouselook: bool,
}

impl Overlay<'_> {
    /// Over the world view: the markers and pings, the kill feed, the
    /// medals, and the ping wheel or the hint of the aimed ping.
    pub(super) fn draw(self, ctx: &egui::Context, p: &Palette, projector: &ui::hud::Projector) {
        let Overlay {
            world,
            settings,
            combat,
            ui_images,
            press,
            mouselook,
        } = self;
        settings.maps.tactical.prune();
        crate::combat::tactical::world_overlay(ctx, p, projector, world, &mut settings.maps.tactical, mouselook);
        let tactical = &settings.maps.tactical;
        let feed_allies = if settings.combat.feed && tactical.available() {
            tactical.allies.resolve(world, &tactical.recipients)
        } else {
            Default::default()
        };
        let [ar, ag, ab, aa] = tactical.allies.color;
        let feed_moved = crate::combat::ui::overlays(
            ctx,
            p,
            world,
            combat,
            &mut settings.combat,
            &feed_allies,
            // The allies' colour the person picked.
            egui::Color32::from_rgba_unmultiplied(ar, ag, ab, aa),
            ui_images,
        );
        if feed_moved {
            settings.maps.tactical.mark_unsaved();
        }
        if let Some(press) = press
            && press.wheel(settings.maps.tactical.hold_ms)
        {
            if let Some(point) = press.point {
                let (ox, oy) = world.main_origin().unwrap_or_default();
                let position = Vec3::new((point[0] - ox as f64) as f32, (point[1] - oy as f64) as f32, point[2] as f32);
                if let Some((at, _)) = projector.project(position) {
                    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ping-preview")));
                    painter.circle_stroke(at, 10.0, egui::Stroke::new(1.5, p.muted));
                }
            }
            crate::combat::ping_ui::wheel(ctx, p, &settings.maps.tactical, press.center, press.point.is_some());
        } else if let Some(id) = settings.maps.tactical.session.aimed_ping {
            let at = if mouselook {
                ctx.content_rect().center()
            } else {
                ctx.input(|i| i.pointer.hover_pos()).unwrap_or(ctx.content_rect().center())
            };
            crate::combat::ping_ui::target_hint(ctx, p, &settings.maps.tactical, id, at);
        }
    }
}

impl App {
    /// The Combat window, its region editor's map, the map export, its
    /// test sound and medal previews.
    pub(super) fn vulpex_windows(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.vulpex.combat_window.editor_open() {
            let images = self.minimap_ui.editor_images(
                ctx,
                &self.world,
                &mut self.map_tiles,
                &self.settings.maps,
                self.settings.maps.tactical.map_view,
            );
            self.vulpex.combat_window.map_images(images);
        }
        self.vulpex.combat_window.set_exporting(self.vulpex.map_export.is_some());
        let result = self
            .vulpex
            .combat_window
            .show(ctx, p, &mut self.settings, &self.world, &self.ui_images, &mut self.panels.combat);
        if result.changed {
            self.settings.maps.tactical.mark_unsaved();
        }
        // The Sharing tab shows who is in the active group.
        if self.panels.combat && self.vulpex.combat_window.tab == 6 {
            self.world.group_data.ensure_members(self.world.groups.active);
        }
        if let Some(job) = self.vulpex.combat_window.take_export() {
            self.export_marker_map(job);
        }
        if let Some((id, volume)) = result.combat_test_sound {
            self.scene.sounds.play_ui_gain(self.audio_engine.as_ref(), id, volume);
        }
        if let Some(slot) = result.combat_preview {
            self.vulpex_preview_award(slot);
        }
    }

    /// `AURORA_DEMO_OPTIONS=combat/…`: a Combat window page or the editor.
    pub(super) fn vulpex_demo_options(&mut self, value: &str) {
        let Some(page) = value.strip_prefix("combat") else {
            return;
        };
        if page == "/editor" {
            self.vulpex.combat_window.open_editor();
        }
        if page == "/editor-layers" {
            self.vulpex.combat_window.show_editor_layers();
        }
        if page == "/editor-map" {
            self.vulpex.combat_window.show_editor_map();
        }
        if page == "/editor-set" {
            self.vulpex.combat_window.show_editor_set();
        }
        self.panels.settings = false;
        self.panels.combat = !page.starts_with("/editor");
        self.vulpex.combat_window.tab = page.strip_prefix('/').and_then(|s| s.parse::<usize>().ok()).unwrap_or(0).min(7);
    }

    /// Escape ends a shape being drawn on the map; true when it took the key.
    pub(super) fn vulpex_escape_cancels_drawing(&mut self, event: &WindowEvent) -> bool {
        if self.settings.maps.tactical.session.draw.is_some()
            && matches!(event, WindowEvent::KeyboardInput { event: ke, .. }
                if ke.state == ElementState::Pressed && ke.physical_key == PhysicalKey::Code(winit::keyboard::KeyCode::Escape))
        {
            self.settings.maps.tactical.session.draw = None;
            self.settings.maps.tactical.session.drawing_start = None;
            return true;
        }
        false
    }

    /// The ping key: its capture in the Combat window, then a tap (ping,
    /// answer, contact) or a hold (the wheel). True when it took the key.
    pub(super) fn vulpex_ping_key(&mut self, code: KeyCode, input: &Input, pressed: bool, repeat: bool, typing: bool, mods: Mods) -> bool {
        if self.settings.maps.tactical.session.capture_key && pressed && !repeat && !Input::is_modifier(code) {
            self.settings.maps.tactical.session.capture_key = false;
            if code != winit::keyboard::KeyCode::Escape {
                self.settings.maps.tactical.key = format!("{code:?}");
                self.settings.maps.tactical.mark_unsaved();
            }
            return true;
        }
        if !(self.in_world()
            && self.settings.maps.tactical.pings_enabled
            && self.settings.maps.tactical.available()
            && *input == Input::Key(self.settings.maps.tactical.key.clone())
            && ((!typing && !mods.ctrl && !mods.alt && !mods.shift && !self.ui_takes_pointer()) || self.vulpex.tactical_press.is_some()))
        {
            return false;
        }
        if pressed && !repeat && self.vulpex.tactical_press.is_none() {
            let point = self.gfx.as_ref().and_then(|g| {
                let pixel = if self.camera.mouselook() {
                    let s = g.window.inner_size();
                    (s.width as f32 * 0.5, s.height as f32 * 0.5)
                } else {
                    self.cursor_pos
                };
                let ray = g.renderer.cursor_ray(pixel.0, pixel.1)?;
                self.scene.tactical_pick(&self.world, ray, self.settings.draw_distance)
            });
            let target = self.settings.maps.tactical.session.aimed_ping;
            let upgrade = self
                .settings
                .maps
                .tactical
                .recent_tap(Instant::now())
                .filter(|id| target.is_none_or(|target| target == *id));
            let contact = point.is_some_and(|(_, contact)| contact);
            let point = point.map(|(point, _)| {
                let (x, y) = ui::minimap::to_global(&self.world, point);
                [x, y, point.z as f64]
            });
            let rect = self.egui_ctx.content_rect();
            let center = if self.camera.mouselook() {
                rect.center()
            } else {
                let cursor = self.egui_ctx.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                // Leave enough room for all four sectors and the footer.
                egui::pos2(
                    cursor.x.clamp(rect.left() + 156.0, (rect.right() - 156.0).max(rect.left() + 156.0)),
                    cursor.y.clamp(rect.top() + 148.0, (rect.bottom() - 218.0).max(rect.top() + 148.0)),
                )
            };
            self.vulpex.tactical_press = Some(crate::combat::ping_ui::Press {
                since: Instant::now(),
                point,
                center,
                target,
                contact,
                upgrade,
                region: self.world.main_region,
            });
        } else if !pressed && let Some(press) = self.vulpex.tactical_press.take() {
            let kind = if press.wheel(self.settings.maps.tactical.hold_ms) {
                crate::combat::tactical::wheel_selection(&self.egui_ctx, press.center)
            } else if press.upgrade.is_some() {
                self.settings
                    .maps
                    .tactical
                    .tap(press.point, press.contact, press.upgrade, Instant::now());
                None
            } else if let Some(id) = press.target {
                self.settings.maps.tactical.respond(id, Instant::now());
                None
            } else {
                self.settings.maps.tactical.tap(press.point, press.contact, None, Instant::now());
                None
            };
            if let Some(kind) = kind
                && let Some(point) = press.point
            {
                self.settings.maps.tactical.ping(point, kind);
            }
            self.mouselook_alt_cursor();
        }
        true
    }

    /// Mouse buttons under the ping wheel: the right button closes it, and
    /// nothing fires, grabs or drags the camera through it. True when taken.
    pub(super) fn vulpex_mouse_button(&mut self, button: MouseButton, state: ElementState) -> bool {
        if state != ElementState::Pressed || !self.vulpex_wheel_open() {
            return false;
        }
        if button == MouseButton::Right {
            self.vulpex.tactical_press = None;
            self.mouselook_alt_cursor();
        }
        true
    }

    /// The bridge's Combat traffic, after Aurora's queries: the group
    /// members the colours, allies and pings need, the tactical pings
    /// and sets sent and received, and the Combat subscription.
    pub(super) fn vulpex_bridge(&mut self, endpoint: &Option<aurora_net::bridge::Endpoint>) {
        for group in self.settings.maps.tactical.group_colors.keys() {
            if self.settings.maps.tactical.dots_enabled {
                self.world.group_data.ensure_members(*group);
            }
        }
        let group = self.world.groups.active;
        if self.settings.maps.tactical.share_group || self.settings.maps.tactical.ping_audience == 2 {
            self.world.group_data.ensure_members(group);
        }
        let allied_group = {
            let t = &self.settings.maps.tactical;
            t.available() && t.allies.enabled && t.allies.active_group && !group.is_nil()
        };
        if allied_group {
            self.world.group_data.ensure_members(group);
        }
        let group_members = if self.settings.maps.tactical.share_group || self.settings.maps.tactical.ping_audience == 2 {
            self.world.group_data.get(&group).filter(|g| g.members_complete)
        } else {
            None
        };
        // Allies (Allies tab): ticked residents, the worn group and allied group titles.
        let ally_ids = {
            let t = &self.settings.maps.tactical;
            if t.available() {
                t.allies.resolve(&self.world, &t.recipients)
            } else {
                Default::default()
            }
        };
        let allies_ready = !allied_group || self.world.group_data.get(&group).is_some_and(|g| g.members_complete);
        {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let cfg = &mut self.settings.maps.tactical;
            // Expiry must also run when the minimap window is closed.
            cfg.prune();
            if !cfg.pings_enabled {
                cfg.session.stop_pings();
            }
            for (sender, payload) in std::mem::take(&mut self.bridge_runtime.vulpex.tactical) {
                if !cfg.available() || !cfg.share || !cfg.receive_enabled || payload.len() > 640 {
                    continue;
                }
                let selected = cfg.recipients.get(&sender) == Some(&true) || group_members.is_some_and(|g| g.members.contains_key(&sender));
                // An ally may send pings (not marker sets, which only the selected can).
                let ally = ally_ids.contains(&sender);
                if !selected
                    && !ally
                    && !cfg
                        .session
                        .pings
                        .iter()
                        .any(|p| p.sender == sender || p.own() && p.recipients.contains(&sender))
                {
                    continue;
                }
                let Ok(bytes) = STANDARD.decode(&payload) else {
                    cfg.session.share_error = true;
                    continue;
                };
                if let Ok(message) = serde_json::from_slice::<crate::combat::pings::Message>(&bytes) {
                    use crate::combat::pings::Action;
                    let participant = match &message.action {
                        Action::Place { .. } => false,
                        Action::Acknowledge { id } => cfg
                            .session
                            .pings
                            .iter()
                            .any(|p| p.own() && p.marker.id == *id && p.recipients.contains(&sender)),
                        Action::Cancel { id } | Action::Contact { id } => {
                            cfg.session.pings.iter().any(|p| p.sender == sender && p.marker.id == *id)
                        }
                    };
                    if selected || ally || participant {
                        cfg.accept_ping(sender, message, Instant::now());
                    }
                } else if !selected {
                    continue;
                } else if let Ok(chunk) = serde_json::from_slice::<crate::combat::transfer::Chunk>(&bytes) {
                    cfg.session.share_error |= cfg.session.inbox.accept(sender, chunk, Instant::now()).is_err();
                } else {
                    cfg.session.share_error = true;
                }
            }
            let outgoing: Vec<_> = if cfg.available()
                && cfg.share
                && cfg.send_enabled
                && endpoint.is_some()
                && (cfg.ping_audience != 2 || group_members.is_some())
                && (cfg.ping_audience != crate::combat::allies::AUDIENCE || allies_ready)
            {
                cfg.session.outgoing.drain(..cfg.session.outgoing.len().min(1)).collect()
            } else {
                if !cfg.available() || !cfg.share || !cfg.send_enabled {
                    cfg.session.stop_sharing();
                }
                Vec::new()
            };
            let mut commands = Vec::new();
            if cfg.available()
                && cfg.share
                && cfg.send_enabled
                && let Some(endpoint) = endpoint.as_ref()
            {
                let mut payloads = Vec::new();
                for (marker, kind) in outgoing {
                    if !cfg.session.pings.iter().any(|p| p.marker.id == marker.id) {
                        continue;
                    }
                    let id = marker.id;
                    let encoded = serde_json::to_vec(&crate::combat::pings::Message::new(crate::combat::pings::Action::Place {
                        id,
                        position: marker.position,
                        kind,
                    }));
                    let Ok(bytes) = encoded else {
                        cfg.session.share_error = true;
                        continue;
                    };
                    if !marker.valid() || bytes.len() > 480 {
                        cfg.session.share_error = true;
                        continue;
                    }
                    payloads.push((bytes, true, Some(id), None));
                }
                // A response/cancel keeps its original recipients even when the
                // player subsequently changes the placement audience.
                if let Some(control) = cfg.session.ping_controls.pop_front()
                    && let Ok(bytes) = serde_json::to_vec(&control.message)
                {
                    payloads.push((bytes, true, None, Some(control.targets)));
                }
                if (!cfg.share_group || group_members.is_some())
                    && cfg
                        .session
                        .last_set_send
                        .is_none_or(|at| at.elapsed() >= Duration::from_millis(100))
                    && let Some(chunk) = cfg.session.set_outgoing.pop_front()
                {
                    cfg.session.last_set_send = Some(Instant::now());
                    payloads.push((chunk.into_bytes(), false, None, None));
                }
                for (bytes, ping, ping_id, explicit_targets) in payloads {
                    if bytes.len() <= 480 {
                        let payload = STANDARD.encode(bytes);
                        let recipients: std::collections::BTreeSet<Uuid> = cfg
                            .recipients
                            .iter()
                            .filter(|(_, on)| **on && (!ping || cfg.ping_audience == 1))
                            .map(|(id, _)| *id)
                            .chain(
                                group_members
                                    .filter(|_| if ping { cfg.ping_audience == 2 } else { cfg.share_group })
                                    .into_iter()
                                    .flat_map(|g| g.members.keys().copied()),
                            )
                            .chain(
                                ally_ids
                                    .iter()
                                    .copied()
                                    .filter(|_| ping && cfg.ping_audience == crate::combat::allies::AUDIENCE),
                            )
                            .filter(|id| *id != self.world.agent_id && !id.is_nil())
                            .collect();
                        let recipients: Vec<_> = explicit_targets.unwrap_or_else(|| recipients.into_iter().collect());
                        let invalid_recipients = recipients.is_empty() || recipients.len() > 512;
                        if let Some(id) = ping_id
                            && let Some(own) = cfg.session.pings.iter_mut().find(|p| p.own() && p.marker.id == id)
                        {
                            own.recipients = if invalid_recipients {
                                Default::default()
                            } else {
                                recipients.iter().copied().collect()
                            };
                            own.sharing = if invalid_recipients {
                                crate::combat::pings::ShareState::Failed
                            } else {
                                crate::combat::pings::ShareState::Attempted
                            };
                        }
                        if invalid_recipients {
                            cfg.session.share_error = true;
                            if !ping {
                                cfg.session.set_outgoing.clear();
                            }
                            continue;
                        }
                        let batch_size = ((700 - payload.len()) / 37).clamp(1, 16);
                        for targets in recipients.chunks(batch_size) {
                            commands.push(NetCommand::BridgeQuery {
                                request: Uuid::new_v4(),
                                endpoint: endpoint.clone(),
                                query: aurora_net::bridge::query::Query::Tactical {
                                    targets: targets.to_vec(),
                                    payload: payload.clone(),
                                },
                            });
                        }
                    }
                }
            }
            if std::mem::take(&mut cfg.session.sound_pending)
                && cfg.ping_sound
                && let crate::ui::combat_cards::AssetId::Id(id) = crate::ui::combat_cards::asset_id(&cfg.sound_asset)
            {
                self.scene.sounds.play_ui_gain(self.audio_engine.as_ref(), id, cfg.sound_volume);
            }
            for command in commands {
                self.send(command);
            }
        }
        for ping in &self.settings.maps.tactical.session.pings {
            if !ping.own() {
                self.world.social.want_name(ping.sender);
            }
            for responder in &ping.responders {
                self.world.social.want_name(*responder);
            }
        }
        if let Some(endpoint) = endpoint.as_ref() {
            let enabled = self.settings.combat.active();
            let now = Instant::now();
            if enabled && self.vulpex.combat_subscription.is_some_and(|(_, was, _)| !was) && self.chat_ui.combat.received > 0 {
                self.chat_ui.combat.awards.invalidate();
            }
            if self.vulpex.combat_subscription.is_none_or(|(epoch, previous, at)| {
                epoch != endpoint.token || previous != enabled || now.duration_since(at).as_secs() >= 10
            }) {
                self.vulpex.combat_subscription = Some((endpoint.token, enabled, now));
                self.send(NetCommand::BridgeQuery {
                    request: Uuid::new_v4(),
                    endpoint: endpoint.clone(),
                    query: aurora_net::bridge::query::Query::Combat(enabled),
                });
            }
        } else {
            self.vulpex.combat_subscription = None;
        }
    }
}

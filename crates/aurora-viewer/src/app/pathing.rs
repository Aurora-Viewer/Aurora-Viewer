//! Walking around obstacles, between the autopilot and the planner
//! (src/pathing): when the walk wants a plan, a snapshot is taken over a few
//! frames, a worker answers it, and the answer goes to the walk that asked,
//! if it still waits for it.

use super::*;
use crate::autopilot::{self, AvatarTarget};
use crate::pathing::{self, Outcome, Request, Snapshot, trail::Leader};
use crate::scene::path_snapshot::PathSnapshot;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// What a snapshot takes of a frame.
const BUDGET: Duration = Duration::from_millis(1);
/// The route is drawn this far, a dot every `DOT_SPACING`.
const DRAWN: f32 = 40.0;
const DOT_SPACING: f32 = 0.75;

struct Answer {
    generation: u64,
    outcome: Outcome,
    took: Duration,
}

/// The thread that plans, one snapshot at a time. It ends with the viewer,
/// or when the sender goes.
struct Worker {
    ask: mpsc::Sender<(Snapshot, Arc<AtomicBool>)>,
    answers: mpsc::Receiver<Answer>,
}

impl Worker {
    fn start() -> std::io::Result<Worker> {
        let (ask, asked) = mpsc::channel::<(Snapshot, Arc<AtomicBool>)>();
        let (answer, answers) = mpsc::channel();
        std::thread::Builder::new().name("aurora-path".into()).spawn(move || {
            for (snapshot, cancel) in asked {
                let started = Instant::now();
                let outcome = pathing::plan(&snapshot, &cancel);
                let sent = answer.send(Answer {
                    generation: snapshot.request.generation,
                    outcome,
                    took: started.elapsed(),
                });
                if sent.is_err() {
                    break;
                }
            }
        })?;
        Ok(Worker { ask, answers })
    }
}

#[derive(Default)]
pub(super) struct Pathing {
    worker: Option<Worker>,
    /// The last plan asked: each has its own number, for the session.
    generation: u64,
    taking: Option<PathSnapshot>,
    /// Stops the plan under way.
    cancel: Option<Arc<AtomicBool>>,
    /// The last snapshot, for the log.
    taken: String,
    demo: DemoWalk,
    /// No thread could be started for the plans: not tried again.
    no_worker: bool,
}

impl Pathing {
    fn cancel(&mut self) {
        self.taking = None;
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// False when no thread is there to answer.
    fn ask(&mut self, taken: PathSnapshot, holding: Duration) -> bool {
        self.taken = format!(
            "snapshot {:.2} ms over {} frames ({:.2} ms at most), {} still loading",
            taken.spent.as_secs_f32() * 1000.0,
            taken.frames,
            taken.longest.as_secs_f32() * 1000.0,
            taken.loading,
        );
        let snapshot = taken.finish();
        self.taken += &format!(
            ", {} objects, {:.2} ms at most to hold their detail",
            snapshot.pieces.len(),
            holding.as_secs_f32() * 1000.0
        );
        if self.worker.is_none() && !self.no_worker {
            pathing::TRACE.store(trace(), Ordering::Relaxed);
            match Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                // (once: each walk goes straight from then on)
                Err(e) => {
                    log::warn!("pathing: no worker ({e}), walks go straight");
                    self.no_worker = true;
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.ask.send((snapshot, cancel)).is_ok())
    }

    /// The next answer. When the thread is gone, a new one starts at the
    /// next plan.
    fn answer(&mut self) -> Result<Option<Answer>, mpsc::TryRecvError> {
        let Some(worker) = &self.worker else {
            return Ok(None);
        };
        match worker.answers.try_recv() {
            Ok(answer) => Ok(Some(answer)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(gone) => {
                log::warn!("pathing: the worker is gone");
                self.worker = None;
                Err(gone)
            }
        }
    }
}

/// AURORA_PATHING_TRACE: each plan in the log, on the grid too.
fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("AURORA_PATHING_TRACE").is_some_and(|v| v == "1"))
}

/// What the leader's steps are this frame. `lift`: half our height, which
/// `target` counts in its landing height.
fn leader_steps(world: &World, id: uuid::Uuid, target: &AvatarTarget, lift: f32) -> Leader {
    let seated = world
        .objects
        .index_of_uuid(&id)
        .and_then(|i| world.objects.get(i))
        .is_none_or(|o| o.parent_id != 0);
    match target.flight.flying {
        _ if seated => Leader::Away,
        Some(true) => Leader::Away,
        Some(false) => Leader::Grounded(target.position.with_z(target.flight.landing_height - lift - 0.05)),
        None => Leader::Airborne,
    }
}

impl App {
    /// "Walk around obstacles", also on for the demo that shows it.
    pub(super) fn walks_around(&self) -> bool {
        self.settings.walk_around_obstacles || (self.demo && crate::demo::pathing::mode().is_some())
    }

    /// A frame of the walk's plans, before its step.
    pub(super) fn update_pathing(&mut self) {
        let lift = self.pelvis_to_foot();
        let position = self.world.agent.position;
        let flying = self.world.agent.flying;
        let on = self.walks_around();
        let Some(ap) = &mut self.autopilot else { return };
        let on = on && !flying && !ap.flying && !ap.wants_flight();
        ap.plan_ways(on, position);
        // (gone 300 m without getting nearer: the straight walk, nothing held)
        if !on || ap.nav.gave_up() {
            self.pathing.cancel();
            self.scene.update_path_detail(&self.world, None);
            return;
        }
        if let Some(id) = ap.subject
            && let Some(target) = autopilot::avatar_target(&self.world, id, lift * 2.0)
        {
            let steps = leader_steps(&self.world, id, &target, lift);
            if ap.leader.is_some() {
                ap.nav.trail.observe(steps);
            }
            // (a Go to keeps the place it set off for)
            if ap.leader.is_some() || ap.nav.level.is_none() {
                match steps {
                    Leader::Grounded(p) => ap.nav.level = Some(p.z + lift),
                    Leader::Airborne if ap.nav.level.is_some() => {}
                    _ => ap.nav.level = Some(target.flight.landing_height),
                }
            }
        }
        let mut rerouted = false;
        loop {
            let a = match self.pathing.answer() {
                Ok(Some(answer)) => answer,
                Ok(None) => break,
                Err(_) => {
                    ap.nav.failed();
                    break;
                }
            };
            let route = matches!(a.outcome, Outcome::Route { .. });
            let told = match &a.outcome {
                Outcome::Route { points, complete } if trace() => format!(
                    "a route of {} points, complete: {complete}, from {:.1} to {:.1}",
                    points.len(),
                    position - Vec3::Z * lift,
                    points.last().copied().unwrap_or_default()
                ),
                Outcome::Route { points, complete } => format!("a route of {} points, complete: {complete}", points.len()),
                other if trace() => format!("{other:?} from {:.1}", position - Vec3::Z * lift),
                other => format!("{other:?}"),
            };
            if ap.planned(a.generation, a.outcome, position, lift) {
                ap.nav.took = a.took;
                rerouted |= route;
                let took = a.took.as_secs_f32() * 1000.0;
                let taken = &self.pathing.taken;
                if self.demo || trace() {
                    log::info!("pathing: {told}; {taken}; worker {took:.1} ms");
                } else {
                    log::debug!("pathing: {told}; {taken}; worker {took:.1} ms");
                }
            }
        }
        let now = Instant::now();
        let goal = ap.floor_goal(lift);
        if ap.nav.due(goal, ap.route_left(position), ap.resting(), now) {
            self.pathing.cancel();
            self.pathing.generation += 1;
            let feet = |p: Vec3| p - Vec3::Z * lift;
            let request = Request {
                generation: self.pathing.generation,
                start: feet(position),
                goal,
                slack: ap.goal_slack(),
                arrive: ap.arrival_distance(),
                height: lift * 2.0,
                keep: if ap.nav.afresh() {
                    Vec::new()
                } else {
                    ap.route().map(feet).collect()
                },
                keep_partly: ap.nav.partly(),
                trail: ap.nav.trail.places().collect(),
                blocked: Vec::new(),
                been: ap.nav.been().to_vec(),
                heading: ap.nav.heading(),
                wide: ap.nav.wide(),
            };
            ap.nav.ask(request.generation, goal, now);
            let request = Request {
                blocked: ap.nav.blocked(),
                ..request
            };
            // (its list this frame, its objects from the next one on)
            self.pathing.taking = Some(self.scene.begin_path_snapshot(&self.world, request));
        } else if let Some(taking) = &mut self.pathing.taking {
            if !ap.nav.awaits(taking.generation()) {
                self.pathing.taking = None;
            } else if self.scene.continue_path_snapshot(&self.world, taking, BUDGET)
                && let Some(taken) = self.pathing.taking.take()
                && !self.pathing.ask(taken, self.scene.path_detail_longest())
            {
                ap.nav.failed();
            }
        }
        // (at rest beside the leader nothing is planned)
        let near = (!ap.resting()).then_some(position);
        self.scene.update_path_detail(&self.world, near);
        if rerouted && self.demo {
            self.demo_judge_route();
        }
    }

    /// The walk is over: its plan and the geometry it held go.
    pub(super) fn end_pathing(&mut self) {
        self.pathing.cancel();
        self.scene.update_path_detail(&self.world, None);
    }

    /// The walk gets no nearer: another way, when there is one to try.
    pub(super) fn reroute_autopilot(&mut self) -> bool {
        let lift = self.pelvis_to_foot();
        let position = self.world.agent.position;
        let rerouted = self.autopilot.as_mut().is_some_and(|ap| ap.reroute(position, lift, Instant::now()));
        if rerouted {
            log::info!(
                "autopilot: stopped by something at {:.1}, looking for another way",
                position - Vec3::Z * lift
            );
        }
        rerouted
    }

    /// What is left of the route, in small dots of the destination's colour,
    /// hidden by what stands in front of them.
    pub(super) fn draw_route(&self, ctx: &egui::Context, p: &crate::theme::Palette, proj: &ui::hud::Projector) {
        let Some(ap) = self.autopilot.as_ref().filter(|ap| !ap.flying) else {
            return;
        };
        let lift = self.pelvis_to_foot();
        let painter = ui::hud::world_painter(ctx);
        let eye = self.camera.position;
        let mut from = self.world.agent.position;
        // (the first dot a step ahead of us)
        let mut next = DOT_SPACING;
        let mut gone = 0.0;
        for to in ap.route() {
            let leg = to - from;
            let far = leg.length();
            while next <= gone + far && next < DRAWN {
                let ground = from + leg * ((next - gone) / far.max(1e-3)) - Vec3::Z * (lift - 0.05);
                next += DOT_SPACING;
                let Some((c, _)) = proj.project(ground) else {
                    continue;
                };
                let away = ground.distance(eye);
                aurora_render::world_label_at(ctx, Some(ground + (eye - ground).normalize_or_zero() * 0.15));
                let fade = 0.8 * (1.0 - next / DRAWN).max(0.3);
                let radius = (30.0 / away.max(1.0)).clamp(1.6, 3.0);
                painter.circle_filled(c, radius + 1.0, p.navy.gamma_multiply(0.5 * fade));
                painter.circle_filled(c, radius, p.teal.gamma_multiply(fade));
            }
            gone += far;
            from = to;
        }
        aurora_render::world_label_at(ctx, None);
    }
}

/// AURORA_DEMO_PATHING under way.
#[derive(Default)]
struct DemoWalk {
    started: Option<Instant>,
    routes: u32,
    planned: f32,
    walked: f32,
    judged: bool,
}

impl App {
    /// The floor of the demo's course, for the offline movement.
    pub(super) fn demo_pathing_floor(&self) -> Option<f32> {
        let (course, _) = crate::demo::pathing::mode()?;
        (self.frame_count >= crate::demo::pathing::BUILD_FRAME)
            .then(|| course.on_floor(self.world.agent.position - Vec3::Z * self.pelvis_to_foot()).z)
    }

    /// AURORA_DEMO_PATHING: build the course, start the walk, lead it, and
    /// judge it.
    pub(super) fn demo_pathing_steps(&mut self) {
        use crate::demo::pathing::{self as demo, Judged};
        let Some((course, follow)) = demo::mode() else {
            return;
        };
        if !matches!(self.screen, Screen::World) || self.frame_count < demo::BUILD_FRAME {
            return;
        }
        let lift = self.pelvis_to_foot();
        let leader = crate::demo::DEMO_LOUP;
        if self.frame_count == demo::BUILD_FRAME {
            if let Some(handle) = self.world.main_region {
                let local_ids = self
                    .world
                    .objects
                    .iter()
                    .filter(|(_, o)| o.key.region == handle && !o.is_avatar())
                    .map(|(_, o)| o.key.local_id)
                    .collect();
                self.world.apply(NetEvent::ObjectsKilled { handle, local_ids });
            }
            self.world.apply(course.events());
            self.world.agent.position = course.start() + Vec3::Z * lift;
            self.world.agent.reset_motion();
            let toward = course.goal() - course.start();
            self.world.agent.yaw = toward.y.atan2(toward.x);
            let (eye, target) = course.view();
            self.camera.set_view(eye, target, &mut self.world.agent, &self.settings.camera);
        }
        let led = self.pathing.demo.started.map_or(0.0, |at| at.elapsed().as_secs_f32() - 1.0);
        if follow {
            let (feet, velocity) = course.leader_at(led);
            self.demo_place_leader(leader, feet, velocity);
        }
        if self.frame_count == demo::START_FRAME {
            self.pathing.demo = DemoWalk {
                started: Some(Instant::now()),
                planned: f32::MAX,
                walked: f32::MAX,
                ..Default::default()
            };
            if follow {
                self.travel_to_avatar(leader, true);
            } else {
                self.walk_to(course.goal(), false);
            }
        }
        let Some(started) = self.pathing.demo.started.filter(|_| !self.pathing.demo.judged) else {
            return;
        };
        let feet = course.on_floor(self.world.agent.position - Vec3::Z * lift);
        let walk = &mut self.pathing.demo;
        let clear = course.clearance(feet, lift * 2.0);
        let seconds = started.elapsed().as_secs_f32();
        if clear < walk.walked && clear < 0.3 {
            // (where a walk came nearest a box, to tell why)
            let left = self.autopilot.as_ref().map(|ap| ap.route().count());
            log::info!("demo pathing: {clear:.2} m from a box at {feet} after {seconds:.1} s, waypoints left {left:?}");
        }
        walk.walked = walk.walked.min(clear);
        let end = if follow { course.leader_at(led).0 } else { course.goal() };
        // (a followed resident has arrived too)
        let still = !follow || course.leader_at(led).1 == Vec3::ZERO && led > 1.0;
        let resting = self.autopilot.as_ref().is_none_or(|ap| ap.leader.is_some() && ap.resting());
        let over = resting && still && seconds > 0.5;
        if !over && seconds < demo::LIMIT {
            return;
        }
        walk.judged = true;
        let near = feet.truncate().distance(end.truncate()) <= 6.0 && (feet.z - end.z).abs() < 0.5;
        let judged = Judged {
            arrived: over && near,
            routes: walk.routes,
            planned: walk.planned,
            walked: walk.walked,
        };
        log::info!(
            "demo pathing: {} {course:?}{} in {seconds:.1} s: {judged:?}",
            if judged.passed() { "PASS" } else { "FAIL" },
            if follow { " follow" } else { "" },
        );
    }

    /// A new route in the demo: how near to a box it passes.
    fn demo_judge_route(&mut self) {
        let (Some((course, _)), Some(ap)) = (crate::demo::pathing::mode(), &self.autopilot) else {
            return;
        };
        let lift = self.pelvis_to_foot();
        let feet = |p: Vec3| p - Vec3::Z * lift;
        let from = course.on_floor(feet(self.world.agent.position));
        let clear = course.way_clearance(from, ap.route().map(feet), lift * 2.0);
        self.pathing.demo.routes += 1;
        self.pathing.demo.planned = self.pathing.demo.planned.min(clear);
        log::info!(
            "demo pathing: route {} passes {clear:.2} m from the nearest box",
            self.pathing.demo.routes
        );
    }

    /// The demo's resident on the course, walking or standing, as the
    /// simulator would tell it.
    fn demo_place_leader(&mut self, id: uuid::Uuid, feet: Vec3, velocity: Vec3) {
        let moving = velocity != Vec3::ZERO;
        let first = self.frame_count == crate::demo::pathing::BUILD_FRAME;
        let Some((key, scale, rotation, was)) = self
            .world
            .objects
            .index_of_uuid(&id)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| (o.key, o.scale, o.rotation, o.velocity))
        else {
            return;
        };
        let changed = first || (was != Vec3::ZERO) != moving;
        // (about ten times a second, as a simulator does)
        if changed || self.frame_count.is_multiple_of(5) {
            let update = aurora_net::objects::TerseUpdate {
                local_id: key.local_id,
                state: 0,
                is_avatar: true,
                foot_plane: Some(Vec3::Z.extend(feet.z)),
                position: feet + Vec3::Z * scale.z * 0.5,
                velocity,
                acceleration: Vec3::ZERO,
                rotation: if moving {
                    glam::Quat::from_rotation_z(velocity.y.atan2(velocity.x))
                } else {
                    rotation
                },
                angular_velocity: Vec3::ZERO,
                texture_entry: None,
            };
            self.world.apply(NetEvent::TerseUpdates {
                handle: key.region,
                updates: vec![update],
            });
        }
        if changed {
            let anim = if moving {
                crate::own_motion::ANIM_WALK
            } else {
                crate::own_motion::ANIM_STAND
            };
            self.world.apply(NetEvent::AvatarAnimations {
                avatar: id,
                anims: vec![(anim, self.frame_count as i32)],
                sources: Vec::new(),
            });
        }
    }
}

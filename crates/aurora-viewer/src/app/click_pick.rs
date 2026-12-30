// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltool.cpp, newview/lltool.h, newview/lltoolfocus.cpp,
//   newview/lltoolfocus.h, newview/lltoolpie.cpp, newview/lltoolpie.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   llwindow/llwindow.cpp, llwindow/llwindow.h, newview/pipeline.cpp,
//   newview/pipeline.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlveffects.cpp, newview/rlveffects.h
//     Copyright (c) 2021, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] newview/lltoolgrab.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Clicks on the world that do not wait for the GPU.
//!
//! A click needs the depth under its pixel: the opaque surface the cursor
//! is on (terrain, prims, avatars and what they wear as the GPU poses
//! them), which only the depth of the frame on screen gives. Reading it at
//! once made the main thread wait for the frame in flight on the render
//! thread, then for everything the GPU had in its queue: 16 to 20 ms
//! without a frame at each click in a region that keeps the GPU busy.
//!
//! The click now asks for that depth and returns
//! (`Renderer::request_pick`): the request leaves with the next frame, the
//! render thread copies the texel of the frame the click was made on, and
//! the answer comes back with a frame result: one or two frames later
//! under a frame cap, three when the GPU is the limit (about the time the
//! click used to wait).
//! The click is then run again from its start with the answer in hand, the
//! cursor and the modifiers as they were when it was made: same ray, same
//! depth, same code as before, a few frames later.
//!
//! As LLViewerWindow::pickAsync (LLToolCamera, the build tools) does with
//! LLWindow::delayInputProcessing ("delay further event processing until
//! we receive results of pick [...] so that handleMouseUp won't be called
//! until the pick triggered in handleMouseDown has been processed",
//! indra/newview/llviewerwindow.cpp, originally LGPL 2.1), what follows a
//! click that waits is held behind it, in order: mouse buttons (the release
//! of that very click first of all) and the mouse motion that drags the
//! camera. Nothing is lost or reordered; the cursor position itself is
//! never held.
//!
//! With the depth, a click asks what the next frame draws under its pixel
//! (`Renderer::request_drawn`): the object of a rigged mesh, which only the
//! GPU poses, a worn mesh, and for a left click a worn prim with an action,
//! are designated from that answer (scene/drawn.rs). Camera picks
//! reject transparent texture holes unless the transparency overlay shows
//! their surface; interactions retain invisible Blend surfaces. The answer
//! comes a frame after the depth.
//!
//! `AURORA_CLICK_PICK=wait` reads the depth as before, waiting;
//! `AURORA_CLICK_PICK=check` does both and logs every click (`click
//! check`): whether the two depths are the same, and whether the click
//! lands on the same point and object. `AURORA_DEMO_CLICKS` clicks at a
//! steady rate, to measure a click's cost in a loaded scene.

use super::*;
use crate::world::objects::ObjKey;
use std::collections::VecDeque;
use uuid::Uuid;

/// A click that needs the depth under the cursor: what to run again when
/// the answer is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Click {
    /// Left press on the world: the build tools first, the click itself if
    /// they do not take it.
    Press,
    /// The build tools alone (demo scripts).
    Build,
    /// The click itself (demo scripts): LLToolPie's left press.
    World,
    /// Right click: the menu of what is under the cursor.
    Menu,
    /// Left press in mouselook that no script took: touch at the crosshair,
    /// or under the cursor Alt freed (app/script_clicks.rs).
    Gun { at_cursor: bool },
}

/// State of the pointer at button-up, before a pending GPU pick can delay it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MouseRelease {
    pub(super) cursor: (f32, f32),
    pub(super) mods: crate::build::Mods,
    pub(super) command: bool,
}

/// What follows a click that waits for its depth, kept in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Held {
    /// Consume the preceding UiTurn without passing its modifiers to the next input.
    Cancelled,
    Button {
        button: MouseButton,
        pressed: bool,
        over_ui: bool,
    },
    /// Mouse motion (camera drags), summed while nothing comes between, and
    /// whether it is a position's (`absolute`, in screen pixels, not counts:
    /// camera::drag_width), summed only with motion of the same kind.
    Motion(f32, f32, bool),
    Click(Click),
    LeftRelease(MouseRelease),
    /// The build tools' own release (demo script).
    BuildRelease(MouseRelease),
    /// A demo script's log line about the click before it.
    Note(DemoNote),
    /// A world press made while a text field had the keyboard: what follows
    /// waits until egui's pass `pass` has ended, then the next item, the
    /// press, runs with this cursor and these modifiers. LLTool::
    /// handleAnyMouseClick (indra/newview/lltool.cpp) takes the keyboard
    /// focus before the tool handles the press, so the field commits its
    /// typed text (onFocusLost) to the selection it was typed for. Here the
    /// field commits in the next interface pass, and the Face tool, a HUD
    /// and the Create tool select on the press itself.
    UiTurn {
        pass: u64,
        cursor: (f32, f32),
        mods: [bool; 3],
    },
}

/// Log lines the demo scripts write right after a click, once it is done.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum DemoNote {
    /// AURORA_DEMO_CAMERA: the camera at this frame of the script.
    Camera(u64),
    /// AURORA_DEMO_ACTIONS: the result of the mode's click.
    Action(String),
    /// AURORA_DEMO_MEDIA_CLICK: the media focus after the click made there
    /// at this frame.
    Media((f32, f32), u64),
    /// AURORA_DEMO_MMO: the mouse mode after the press on the avatar.
    Mmo,
    /// Object view with Build open: retain this selection while focusing.
    ObjectView(Vec<ObjKey>),
}

/// The cursor ray and the depth under the cursor of a click, both of the
/// frame the click was made on.
#[derive(Clone, Debug)]
pub(super) struct Picked {
    pub ray: Option<(Vec3, Vec3)>,
    pub depth: Option<Vec3>,
    /// The faces drawn under the pixel, in the frame after the click:
    /// whose surface it is when the GPU alone poses it (scene/drawn.rs).
    /// Camera clicks use the visible-surface mode of that same pass.
    pub drawn: aurora_render::Drawn,
    pub through_ignored: bool,
    /// A displayed name tag captured at the original press, before waiting
    /// for the depth. Camera/avatar motion cannot move its hit rectangle.
    pub tag: Option<(Uuid, Vec3)>,
    pub particles: Option<std::sync::Arc<[crate::scene::particles::ParticleHit]>>,
}

impl Picked {
    /// The diagnostic synchronous read has no drawn-face identity.
    pub(super) fn depth_only(&self) -> bool {
        pick_mode() == PickMode::Wait
    }

    pub(super) fn visible_point(&self) -> Option<Vec3> {
        match self.drawn.blend.or(self.drawn.opaque) {
            Some(face) => Some(face.point),
            // The old diagnostic read has no drawn-face pass. Otherwise an
            // empty answer means sky, not an older depth's phantom surface.
            None if pick_mode() == PickMode::Wait => self.depth,
            None => None,
        }
    }
}

/// A click whose depth is asked.
struct Pending {
    through_ignored: bool,
    /// The main view's depth is redundant when the drawn faces supply it.
    depth_ticket: Option<u64>,
    drawn_ticket: u64,
    depth_answer: Option<Option<Vec3>>,
    drawn_answer: Option<aurora_render::Drawn>,
    click: Click,
    /// Drain the renderer's tickets but do not replay a superseded press.
    cancelled: bool,
    cursor: (f32, f32),
    /// Alt, Ctrl, Shift.
    mods: [bool; 3],
    ray: Option<(Vec3, Vec3)>,
    particles: Option<std::sync::Arc<[crate::scene::particles::ParticleHit]>>,
    tags: Vec<(Uuid, Vec3)>,
    asked: Instant,
    frame: u64,
    /// AURORA_CLICK_PICK=check: the waiting read made at the click.
    check: Option<Check>,
}

impl Pending {
    fn forget(&self, renderer: &mut aurora_render::Renderer) {
        if let Some(ticket) = self.depth_ticket {
            renderer.forget_pick(ticket);
        }
        renderer.forget_drawn(self.drawn_ticket);
    }
}

/// What the read that waits gave at the time of the click.
struct Check {
    depth: Option<Vec3>,
    target: Target,
    waited: Duration,
}

/// The point and the object (local id) a click lands on.
type Target = (Option<Vec3>, Option<u32>);

/// An answer that never comes (frames no longer drawn) drops its click.
const GIVE_UP: Duration = Duration::from_secs(2);

/// AURORA_CLICK_PICK: how a click reads the depth under the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickMode {
    /// Asked with the next frame, answered a few frames later.
    Deferred,
    /// `wait`: read at once, waiting for the GPU, as before.
    Wait,
    /// `check`: both, compared in the log.
    Check,
}

fn pick_mode_of(var: Option<&str>) -> PickMode {
    match var.map(str::trim) {
        Some("wait") => PickMode::Wait,
        Some("check") => PickMode::Check,
        _ => PickMode::Deferred,
    }
}

fn pick_mode() -> PickMode {
    static MODE: std::sync::OnceLock<PickMode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = pick_mode_of(std::env::var("AURORA_CLICK_PICK").ok().as_deref());
        if mode != PickMode::Deferred {
            log::info!("click pick: {mode:?} (AURORA_CLICK_PICK)");
        }
        mode
    })
}

/// Alt temporarily releasing the gun is not a change of input mode.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PointerMode {
    #[default]
    ThirdPerson,
    Gun,
    Free,
}

/// The clicks that wait for their depth and what is held behind them.
#[derive(Default)]
pub(super) struct ClickWait {
    mode: PointerMode,
    pending: Option<Pending>,
    /// The click being run, and its answer when it is run again.
    running: Option<Click>,
    in_hand: Option<Picked>,
    /// An earlier queued input or resolved pick is being dispatched. Later
    /// UI turns hold new arrivals, not the input already in progress.
    replaying_ordered: bool,
    held: VecDeque<Held>,
    demo: DemoClicks,
}

/// The cursor and the modifiers (Alt, Ctrl, Shift) a held press runs with.
type Restore = ((f32, f32), [bool; 3]);

impl ClickWait {
    /// A free-pointer drag must never become a third-person orbit. Invalidate
    /// both stages of a press, even if the mode changes back before the GPU
    /// answers. Keep releases (scripts, media, build), UI barriers and bindings.
    fn switch_mode(&mut self, mode: PointerMode, right_drag: &mut bool, gesture: &mut RightGesture) -> bool {
        if self.mode == mode {
            return false;
        }
        gesture.cancel(right_drag);
        self.mode = mode;
        if let Some(p) = &mut self.pending
            && matches!(p.click, Click::Press | Click::World | Click::Menu)
        {
            p.cancelled = true;
        }
        for input in &mut self.held {
            if matches!(
                input,
                Held::Button {
                    button: MouseButton::Left | MouseButton::Right,
                    pressed: true,
                    ..
                } | Held::Motion(..)
                    | Held::Click(Click::Press | Click::World | Click::Menu)
            ) {
                *input = Held::Cancelled;
            }
        }
        true
    }

    /// The next held input to run now, with the cursor and modifiers to run
    /// it with when a `UiTurn` just ended before it. None: the queue is
    /// empty, or waits for a depth or for the end of egui's pass.
    fn next_held(&mut self, pass: u64) -> Option<(Held, Option<Restore>)> {
        let mut restore = None;
        loop {
            if self.pending.is_some() {
                return None;
            }
            match self.held.front()? {
                Held::UiTurn { pass: turn, .. } if pass <= *turn => return None,
                Held::UiTurn { cursor, mods, .. } => {
                    restore = Some((*cursor, *mods));
                    self.held.pop_front();
                }
                Held::Cancelled => {
                    restore = None;
                    self.held.pop_front();
                }
                _ => return self.held.pop_front().map(|input| (input, restore)),
            }
        }
    }
}

impl ClickWait {
    /// After a GPU recovery: the lost renderer will never answer the
    /// waiting click's picks (gpu_recovery.rs).
    pub(super) fn forget_pending(&mut self) {
        self.pending = None;
    }

    /// New input waits for depth or an interface pass. During ordered
    /// replay only a real depth request may defer the current input again.
    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some() || (!self.replaying_ordered && self.held.iter().any(|input| matches!(input, Held::UiTurn { .. })))
    }

    fn begin_replay(&mut self) -> bool {
        std::mem::replace(&mut self.replaying_ordered, true)
    }

    fn end_replay(&mut self, previous: bool) {
        self.replaying_ordered = previous;
    }

    /// The click is run again, its depth in hand.
    pub(super) fn replaying(&self) -> bool {
        self.in_hand.is_some()
    }

    /// AURORA_DEMO_CLICKS is making the clicks.
    pub(super) fn scripted(&self) -> bool {
        self.demo.spec().is_some()
    }

    /// AURORA_DEMO_CLICKS=...,clickable: its left clicks act on every
    /// scripted rigged mesh, ours included, whatever the preferences say.
    fn demo_clickable(&self) -> bool {
        self.demo.spec().is_some_and(|spec| spec.clickable)
    }

    pub(super) fn hold(&mut self, input: Held) {
        if let (Held::Motion(dx, dy, absolute), Some(Held::Motion(x, y, last))) = (&input, self.held.back_mut())
            && absolute == last
        {
            *x += dx;
            *y += dy;
        } else {
            self.held.push_back(input);
        }
    }
}

/// `App::interface_under_cursor`. While the camera holds the cursor, no
/// window owns it, as in `ui_takes_pointer` (#1343): the hold sends egui
/// `PointerGone` for that (cursor_hold.rs), and the hover the world shows
/// follows the hidden cursor whatever lies under it.
fn interface_under(ctx: &egui::Context, pos: egui::Pos2, held: bool) -> bool {
    !held && ui::widgets::interface_at(ctx, pos)
}

impl App {
    /// Check at input boundaries as well as on explicit toggles: seats,
    /// reset, teleport and script camera changes do not all use the toggle.
    pub(super) fn sync_pointer_mode(&mut self) {
        let mode = if !self.camera.mouselook() {
            PointerMode::ThirdPerson
        } else if self.free_mouselook_pointer() {
            PointerMode::Free
        } else {
            PointerMode::Gun
        };
        if !self.clicks.switch_mode(mode, &mut self.right_drag, &mut self.right_gesture) {
            return;
        }
        self.cancel_mouse_drag_and_walk();
        if mode == PointerMode::Free {
            self.release_cursor(false);
            self.confine_window_drag_cursor(false);
        }
    }

    fn cancel_mouse_drag_and_walk(&mut self) {
        self.world_mouse_walk_pending = false;
        self.free_mouselook_walk_pending = false;
        self.own_plate_click = None;
        self.double_click.reset();
        self.double_press = false;
        if self.mouse_mode != MouseMode::None {
            self.end_mouse_drag();
        }
    }

    /// The rigged meshes a left click and the hover cursor act on
    /// (scene/drawn.rs): the three preferences, for the plain click only.
    /// With Alt, Ctrl or Shift held the click reaches what it reached
    /// before them; a demo script asks for every kind without touching the
    /// saved settings.
    pub(super) fn rigged_clicks(&self) -> crate::scene::drawn::RiggedClicks {
        use crate::scene::drawn::RiggedClicks;
        if self.clicks.demo_clickable() {
            RiggedClicks::ALL
        } else if self.alt || self.ctrl || self.shift {
            RiggedClicks::MODIFIER_CLICK
        } else {
            self.settings.rigged_clicks()
        }
    }

    pub(super) fn ui_takes_pointer(&self) -> bool {
        if self.cursor_hold.held() {
            // the hidden cursor is the camera's: the crosshair, never a window (#1343)
            return false;
        }
        if self.command_search.is_open() || self.ik_editor.manipulator_owns_pointer() {
            return true;
        }
        ui::widgets::pointer_over_ui(&self.egui_ctx, self.cursor_points())
    }

    /// The window cursor in egui's points.
    fn cursor_points(&self) -> egui::Pos2 {
        let ppp = self.egui_ctx.pixels_per_point();
        egui::pos2(self.cursor_pos.0 / ppp, self.cursor_pos.1 / ppp)
    }

    /// A window lies under the cursor, for what the world shows on hover
    /// (name plates, cursors, media, focus): decided at the cursor itself,
    /// as `ui_takes_pointer` decides a press, not at egui's pointer, which
    /// typing clears until the mouse moves (#6657).
    pub(super) fn interface_under_cursor(&self) -> bool {
        interface_under(&self.egui_ctx, self.cursor_points(), self.cursor_hold.held())
    }

    /// A mouse button of the window, pressed or released: handled now, or
    /// in its turn behind the click that waits for its depth.
    pub(super) fn mouse_input(&mut self, button: MouseButton, pressed: bool, over_ui: bool) {
        self.sync_pointer_mode();
        if self.studio_mouse(button, pressed, over_ui) {
            return;
        }
        // Capture the end of a drag even when its press is waiting for the GPU.
        if button == MouseButton::Left && !pressed {
            self.with_mouse_mods(Self::on_left_release);
        } else if self.clicks.waiting() {
            self.clicks.hold(Held::Button { button, pressed, over_ui });
        } else {
            self.with_mouse_mods(|app| app.mouse_button(button, pressed, over_ui));
        }
    }

    /// Which faces the picks take, from Build's window, tool and Select
    /// invisible objects as they are now. Every frame, and before each button
    /// is handled: Build may have opened, closed or changed tool since the
    /// last frame.
    pub(super) fn refresh_pick_policy(&mut self) {
        // LLToolGrab::handleMouseDown always picks transparent ("scripters
        // rely on this"), whatever Select invisible objects says
        let select_invisible = self.settings.build.select_invisible && !(self.demo && world_click_demo::build_select_invisible_off());
        self.scene.set_pick_transparent(
            self.build.open && select_invisible,
            self.build.open && self.build.tool == crate::build::Tool::Grab,
        );
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool, over_ui: bool) {
        self.refresh_pick_policy();
        match button {
            MouseButton::Right => self.on_right_button(pressed, over_ui),
            MouseButton::Left if pressed && self.mouse_mode == MouseMode::Steer && self.steer_by_right => {
                // MMO-style buttons: while the right button steers, the left
                // one walks forward (a double press runs) and clicks nothing
                self.left_down = true;
                self.walk_tap(0, true);
            }
            MouseButton::Left if pressed => {
                // The free pointer mode clicks as outside mouselook: the
                // pointer is a normal one, so the click's action is what the
                // object offers (touch, sit, pay…), not the grab tool's
                // touch at the crosshair. A script that took the mouselook
                // left button keeps its press and release all the same.
                let mouselook = self.camera.mouselook();
                let free_pointer = mouselook && self.settings.camera.mouselook_free_cursor;
                let script_press = mouselook && self.world.script_controls.left_button_grabbed(true);
                if !over_ui && self.in_world() && mouselook && (!free_pointer || script_press) {
                    self.double_click.reset();
                    self.mouselook_press();
                } else if !over_ui && self.in_world() && (!mouselook || free_pointer) {
                    // the photo viewfinder: the AF point goes where clicked
                    if self.viewfinder_click() {
                        self.double_click.reset();
                        self.double_press = false;
                        return;
                    }
                    if self.toolbox_pick_press() {
                        self.double_click.reset();
                        self.double_press = false;
                        return;
                    }
                    if self.beacon_hover() {
                        self.world.map.clear_track();
                        self.beacon_hit = None;
                        self.double_click.reset();
                        self.double_press = false;
                        return;
                    }
                    // the second press of a double click on the world
                    // (src/autopilot.rs), read by the press it starts
                    self.double_press = self.double_click.press(Instant::now(), self.cursor_pos);
                    self.click(Click::Press);
                } else {
                    self.double_click.reset();
                }
            }
            MouseButton::Left => self.on_left_release(),
            other => {
                if let Some(input) = Input::mouse(other) {
                    // bindable buttons (push-to-talk on the wheel click...)
                    if !pressed || !over_ui {
                        self.on_input(input, pressed);
                    }
                }
            }
        }
    }

    /// A click from the mouse or from a demo script. Behind a click that
    /// still waits for its depth, it waits in turn.
    pub(super) fn click(&mut self, click: Click) {
        self.sync_pointer_mode();
        if self.clicks.waiting() {
            self.clicks.hold(Held::Click(click));
        } else {
            self.run_click(click);
        }
    }

    /// Run a click from its start. When it reaches the depth under the
    /// cursor without having it (`click_pick`), it asks for it and returns:
    /// `resolve_clicks` runs it again with the answer.
    fn run_click(&mut self, click: Click) {
        // the select-traces demo benchmark (demo.rs, build/demo.rs)
        // logs each press run with its counters; a press that waits for
        // the depth runs twice and logs twice, which the log shows
        let traced = std::env::var_os("AURORA_DEMO_SELECT_TRACES").is_some();
        if traced {
            self.scene.take_exact_tests();
        }
        let started = Instant::now();
        self.clicks.running = Some(click);
        match click {
            Click::Press => {
                if !self.build_mouse_down() && !self.clicks.waiting() {
                    self.world_press();
                }
            }
            Click::Build => {
                self.build_mouse_down();
            }
            Click::World => self.world_press(),
            Click::Menu => self.world_menu(),
            Click::Gun { at_cursor } => self.gun_press(at_cursor),
        }
        self.clicks.running = None;
        // what the click costs the main thread, each time it runs: when it
        // asks for the depth, then with the answer
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        let run = if self.clicks.in_hand.is_some() {
            "run with the depth"
        } else if self.clicks.waiting() {
            "asked for the depth"
        } else {
            "run"
        };
        self.note_pick(format_args!("{click:?} {run} in {ms:.2} ms"));
        if traced {
            let counts = self.scene.take_exact_tests();
            log::info!(
                "demo select-traces press ({click:?} {run}): took {ms:.3} ms, triangles {}, hierarchies {}, selected {:?}, drag {}",
                counts[2],
                counts[3],
                self.build.selection.iter().map(|k| k.local_id).collect::<Vec<_>>(),
                self.build.manip.drag.is_some()
            );
        }
    }

    /// The cursor ray and the depth under the cursor for the click being
    /// run. None: just asked from the renderer; the caller returns, and its
    /// click is run again when the answer is there.
    pub(super) fn click_pick(&mut self) -> Option<Picked> {
        if let Some(picked) = self.clicks.in_hand.clone() {
            return self.rlva_filter_pick(picked);
        }
        let (x, y) = self.cursor_pos;
        let g = self.gfx.as_mut()?;
        let ray = g.renderer.cursor_ray(x, y);
        // Capture before waiting for object depth: a moving particle must not
        // have to remain under this pixel for another two or three frames.
        let particles = if !self.settings.world_overlays.hide_particles && matches!(self.clicks.running, None | Some(Click::Menu)) {
            ray.map(|ray| {
                self.scene
                    .particles
                    .pick_all(ray, g.renderer.particle_view(), self.settings.draw_distance)
            })
            .filter(|hits| !hits.is_empty())
            .map(|mut hits| {
                for hit in &mut hits {
                    if let Some(owner) = self
                        .world
                        .objects
                        .index_of_uuid(&hit.source)
                        .and_then(|i| self.world.objects.get(i))
                        .map(|o| o.owner_id)
                        .filter(|id| !id.is_nil())
                    {
                        hit.owner = owner;
                    }
                }
                std::sync::Arc::from(hits)
            })
        } else {
            None
        };
        let mode = pick_mode();
        let Some(click) = self.clicks.running.filter(|_| mode != PickMode::Wait) else {
            let t = Instant::now();
            let depth = g.renderer.pick_world(x, y);
            self.note_pick(format_args!("the read waited {:.2} ms", t.elapsed().as_secs_f32() * 1000.0));
            // (the read that waits knows nothing of the faces drawn: a
            // rigged mesh is not designated, as before)
            let picked = Picked {
                through_ignored: false,
                ray,
                depth,
                drawn: Default::default(),
                tag: super::plate_click::visible_tag(&self.name_tag_candidates(ray), depth, ray),
                particles,
            };
            return self.rlva_filter_pick(picked);
        };
        let check = (mode == PickMode::Check).then(|| {
            let t = Instant::now();
            let depth = g.renderer.pick_world(x, y);
            (depth, t.elapsed())
        });
        self.frame_profile.trace_click();
        // LLToolCamera::handleMouseDown: displayed surfaces, including the
        // transparency overlay. Posed geometry avoids an attachment's bind pose.
        // (Alt in mouselook frees the cursor for the grab tool, not the camera.)
        let camera = (self.alt && !matches!(click, Click::Gun { .. }))
            || self.object_view
            || (self.build.open && self.build.tool == crate::build::Tool::Focus);
        let through_ignored =
            !self.build.open && matches!(click, Click::Press | Click::World) && ray.is_some_and(|r| self.scene.may_pick_ignored(r));
        // The comparison diagnostic still measures the main view's depth.
        let depth_ticket = (!through_ignored || check.is_some()).then(|| g.renderer.request_pick(x, y));
        let mode = match (click == Click::Menu, camera) {
            (false, _) if through_ignored => aurora_render::DrawnMode::WorldPress { camera },
            (true, true) => aurora_render::DrawnMode::Visible,
            (true, false) => aurora_render::DrawnMode::Interaction,
            (false, true) => aurora_render::DrawnMode::LeftVisible,
            (false, false) => aurora_render::DrawnMode::Left,
        };
        self.hover_drawn.cancel(&mut g.renderer);
        let drawn_ticket = g.renderer.request_drawn(x, y, mode);
        let tags = self.name_tag_candidates(ray);
        let check = check.map(|(depth, waited)| Check {
            depth,
            target: self.click_target(click, ray, depth),
            waited,
        });
        self.clicks.pending = Some(Pending {
            through_ignored,
            depth_ticket,
            drawn_ticket,
            depth_answer: None,
            drawn_answer: None,
            click,
            cancelled: false,
            cursor: (x, y),
            mods: [self.alt, self.ctrl, self.shift],
            ray,
            particles,
            tags,
            asked: Instant::now(),
            frame: self.frame_count,
            check,
        });
        None
    }

    // RlvOverlayEffect::blockTouch removes object hits only: transparent
    // holes, HUD attachments and terrain navigation retain normal behavior.
    fn rlva_filter_pick(&self, picked: Picked) -> Option<Picked> {
        if !self.rlva_overlay_blocks() {
            return Some(picked);
        }
        let object = picked
            .drawn
            .blend
            .or(picked.drawn.opaque)
            .and_then(|face| self.scene.record_object(face.record).map(|(idx, _)| idx))
            .or_else(|| {
                if pick_mode() == PickMode::Wait {
                    picked
                        .depth
                        .zip(picked.ray)
                        .and_then(|(point, ray)| self.scene.left_interaction_at_ray(&self.world, point, ray, true))
                } else {
                    None
                }
            });
        let hud = object.map(|idx| self.world.hud_root(idx).is_some());
        match overlay_pick(
            picked.tag.is_some(),
            picked.particles.is_some(),
            hud,
            picked.visible_point().is_some(),
        ) {
            OverlayPick::Keep => Some(picked),
            OverlayPick::Drop => None,
            // the particle stays picked, along the whole ray
            OverlayPick::Particles => Some(Picked {
                depth: None,
                drawn: Default::default(),
                tag: None,
                ..picked
            }),
        }
    }

    /// The click that waited is run again when its depth has come back,
    /// then what was held behind it, until one of those waits in turn.
    /// Once a frame, with the renderer in `self.gfx`.
    pub(super) fn resolve_clicks(&mut self) {
        self.drain_held();
        while let Some(p) = self.clicks.pending.as_mut() {
            let Some(g) = self.gfx.as_mut() else {
                return;
            };
            if let Some(ticket) = p.depth_ticket
                && p.depth_answer.is_none()
            {
                p.depth_answer = g.renderer.take_pick(ticket);
            }
            if p.drawn_answer.is_none() {
                p.drawn_answer = g.renderer.take_drawn(p.drawn_ticket);
            }
            let answer = match p.drawn_answer {
                Some(drawn) if p.depth_ticket.is_none() || p.depth_answer.is_some() => Some((p.depth_answer.flatten(), drawn)),
                _ if p.asked.elapsed() < GIVE_UP => return,
                _ => {
                    log::warn!(
                        "click pick: no answer after {:.1} s, click dropped",
                        p.asked.elapsed().as_secs_f32()
                    );
                    p.forget(&mut g.renderer);
                    None
                }
            };
            let Some(p) = self.clicks.pending.take() else {
                return;
            };
            if let Some((depth, drawn)) = answer
                && !p.cancelled
                && self.in_world()
            {
                let frames = self.frame_count - p.frame;
                let ms = p.asked.elapsed().as_secs_f32() * 1000.0;
                // the click as it was made: its cursor, its modifiers
                let now = (self.cursor_pos, [self.alt, self.ctrl, self.shift]);
                self.cursor_pos = p.cursor;
                [self.alt, self.ctrl, self.shift] = p.mods;
                match &p.check {
                    Some(c) => self.log_click_check(&p, c, depth, frames, ms),
                    None => self.note_pick(format_args!("answered after {frames} frames, {ms:.2} ms")),
                }
                // Use the same opaque surface for the touch, avatar and name
                // tag. A filtered sky hit has no depth at all.
                let depth = if p.through_ignored {
                    drawn.opaque.map(|face| face.point)
                } else {
                    depth
                };
                let tag = super::plate_click::visible_tag(&p.tags, depth, p.ray);
                self.clicks.in_hand = Some(Picked {
                    through_ignored: p.through_ignored,
                    ray: p.ray,
                    depth,
                    drawn,
                    tag,
                    particles: p.particles,
                });
                self.with_ordered_input(|app| app.run_click(p.click));
                self.clicks.in_hand = None;
                (self.cursor_pos, [self.alt, self.ctrl, self.shift]) = now;
            }
            self.drain_held();
        }
    }

    /// A world press made while a text field had the keyboard: taken from
    /// the field at once, run once the interface has drawn a pass (the
    /// field has committed to the selection it was typed for).
    pub(super) fn press_while_typing(&mut self) {
        let turn = Held::UiTurn {
            pass: self.egui_ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT),
            cursor: self.cursor_pos,
            mods: [self.alt, self.ctrl, self.shift],
        };
        self.clicks.hold(turn);
    }

    /// Run what is held, in order, until a click waits for its depth again
    /// or a `UiTurn` waits for the end of the interface's pass.
    fn drain_held(&mut self) {
        loop {
            self.sync_pointer_mode();
            let Some((input, restore)) = self.clicks.next_held(self.egui_ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT)) else {
                break;
            };
            let Some((cursor, mods)) = restore else {
                self.replay(input);
                continue;
            };
            // the press as it was made; what follows it as it comes
            let now = (self.cursor_pos, [self.alt, self.ctrl, self.shift]);
            self.cursor_pos = cursor;
            [self.alt, self.ctrl, self.shift] = mods;
            self.replay(input);
            (self.cursor_pos, [self.alt, self.ctrl, self.shift]) = now;
        }
    }

    /// A later UiTurn cannot overtake an input already dequeued or a pick
    /// whose answer is in hand. Keep actual GPU waits active, including a
    /// new depth request made by the handler; restore an outer replay scope.
    fn with_ordered_input(&mut self, run: impl FnOnce(&mut Self)) {
        let previous = self.clicks.begin_replay();
        run(self);
        self.clicks.end_replay(previous);
    }

    fn replay(&mut self, input: Held) {
        self.with_ordered_input(|app| app.replay_input(input));
    }

    fn replay_input(&mut self, input: Held) {
        match input {
            Held::Button { button, pressed, over_ui } => {
                self.with_mouse_mods(|app| app.mouse_button(button, pressed, over_ui));
            }
            Held::Motion(dx, dy, absolute) => self.camera_mouse_delta(dx, dy, absolute),
            Held::Click(click) => self.run_click(click),
            Held::LeftRelease(release) => self.apply_left_release(release),
            Held::BuildRelease(release) => self.finish_build_release(release),
            Held::Note(note) => self.demo_note(note),
            Held::UiTurn { .. } | Held::Cancelled => {}
        }
    }

    /// The object a click designates from the faces drawn under its pixel
    /// (scene/drawn.rs); None when the search on the CPU speaks for it.
    /// `found`: the point that search settled on; `on_face`: the object
    /// whose face it took there, which bounds the faces drawn even at the
    /// depth's own point (a far face taken where it is drawn,
    /// `Scene::drawn_at`), and no nearer than where the ray meets it
    /// (`Scene::found_bound`).
    pub(super) fn designate(
        &mut self,
        gesture: crate::scene::drawn::Gesture,
        picked: &Picked,
        found: Option<Vec3>,
        on_face: Option<usize>,
    ) -> Option<crate::scene::drawn::DrawnObject> {
        let bound = match (on_face, picked.ray, found) {
            (Some(idx), Some(ray), Some(p)) => {
                Some(
                    self.scene
                        .found_bound(&self.world, idx, ray, p, gesture == crate::scene::drawn::Gesture::Build),
                )
            }
            _ => found,
        };
        let shown = self.scene.designated(
            &self.world,
            gesture,
            &picked.drawn,
            picked.ray,
            bound,
            picked.depth.filter(|_| on_face.is_none()),
            self.build.open,
        );
        if self.clicks.scripted()
            || self.demo && (std::env::var_os("AURORA_DEMO_ACTIONS").is_some() || std::env::var_os("AURORA_DEMO_WORLD_CLICKS").is_some())
        {
            // AURORA_DEMO_CLICKS: what the click designates, against two
            // things the CPU knows by itself: the object the click was
            // aimed at (`rigged`), and the posed bounds of the object
            // designated, which must hold the point read from the GPU
            let local = |idx: usize| self.world.objects.get(idx).map(|o| o.key.local_id);
            if self.demo {
                let clicker = self.world.objects.index_of_uuid(&crate::demo::action_id(975));
                if let (Some(idx), Some(ray), Some(body)) = (clicker, picked.ray, picked.drawn.opaque)
                    && let Some(surface) = self.scene.left_touch_surface(&self.world, idx, ray)
                    && let Some(offset) = self.world.objects.get(idx).and_then(|o| self.world.region_offset(o.key.region))
                {
                    log::info!(
                        "demo attachment clearance: body={:?}, gap={:.6}m",
                        self.scene.record_object(body.record).and_then(|(i, _)| local(i)),
                        (surface.position + offset - body.point).dot(ray.1)
                    );
                }
            }
            let got = shown.and_then(|d| local(d.idx));
            let raw = |f: Option<aurora_render::DrawnFace>| f.and_then(|f| self.scene.record_object(f.record)).and_then(|(i, _)| local(i));
            // a left click passes through the rigged mesh it was aimed at
            // unless the preferences (or `clickable`) give it the click
            let through = |expected: u32| {
                gesture == crate::scene::drawn::Gesture::Touch
                    && [picked.drawn.blend, picked.drawn.opaque]
                        .into_iter()
                        .flatten()
                        .filter_map(|f| self.scene.record_object(f.record))
                        .any(|(i, _)| local(i) == Some(expected) && self.scene.touch_passes_through(&self.world, i))
            };
            let aimed = match self.clicks.demo.expected.take() {
                Some(expected) if got == Some(expected) => format!("aimed at {expected}: OK"),
                Some(expected) if through(expected) => format!("aimed at {expected}: PASSED THROUGH"),
                Some(expected) => format!("aimed at {expected}: MISSED"),
                None => "not aimed".to_string(),
            };
            let bounds = shown.and_then(|d| {
                let g = self.scene.gpu.get(d.idx)?;
                let off = d.hit.point.distance(g.center);
                Some(format!(
                    "{} its posed bounds ({off:.2} m from the centre, radius {:.2})",
                    if off <= g.radius * 1.05 + 0.05 { "inside" } else { "OUTSIDE" },
                    g.radius
                ))
            });
            log::info!(
                "demo drawn pick: {gesture:?} {aimed}; designated {got:?}, face {:?}, blended {:?}, {}; drawn: opaque {:?}, blend {:?}",
                shown.and_then(|d| d.face),
                shown.map(|d| d.blend),
                bounds.unwrap_or_else(|| "nothing to bound".into()),
                raw(picked.drawn.opaque),
                raw(picked.drawn.blend),
            );
        }
        shown
    }

    /// The clicks that wait and what is held behind them are given up: the
    /// window lost the focus, the viewer leaves, a teleport starts.
    pub(super) fn drop_clicks(&mut self) {
        if self.free_mouselook_pointer() || self.clicks.mode == PointerMode::Free {
            self.right_gesture.cancel(&mut self.right_drag);
            self.cancel_mouse_drag_and_walk();
        }
        if let Some(p) = self.clicks.pending.take()
            && let Some(g) = self.gfx.as_mut()
        {
            p.forget(&mut g.renderer);
        }
        // a queued build release discarded here never completes, so a
        // slots restore tied to it (picking.rs) would wait for ever:
        // end the pause now instead
        self.scene.restore_pick_slots_now_if_pending();
        self.clicks.held.clear();
        self.build.drop_press();
        // nor does a click on our own plate run its action
        self.own_plate_click = None;
    }

    /// How many releases already wait behind the current click: the
    /// demo script's slots restore (app.rs) is tied to the release
    /// queued after them, not to the next one to complete. Every held
    /// release counts, build or left: both complete through
    /// `finish_build_release`, so each one consumes a skip.
    pub(super) fn queued_releases(&self) -> u32 {
        self.clicks
            .held
            .iter()
            .filter(|held| matches!(held, Held::BuildRelease(_) | Held::LeftRelease(_)))
            .count() as u32
    }

    /// The build tools' release of a demo script, behind its press.
    pub(super) fn build_release(&mut self) {
        let release = self.mouse_release();
        if self.clicks.waiting() {
            self.clicks.hold(Held::BuildRelease(release));
        } else {
            self.finish_build_release(release);
        }
    }

    /// A demo script's log line about the click it just made: written once
    /// that click is done.
    pub(super) fn demo_note(&mut self, note: DemoNote) {
        if self.clicks.waiting() {
            self.clicks.hold(Held::Note(note));
            return;
        }
        match note {
            DemoNote::ObjectView(selection) => {
                let unchanged = self.build.selection == selection;
                let focused = self.mouse_mode == MouseMode::FocusOrbit;
                let pass = self.object_view && self.build.open && unchanged && focused;
                log::info!(
                    "demo object view: {}; build={}, selection_unchanged={}, selected={}, mouse={:?}, focus={:?}",
                    if pass { "PASS" } else { "FAIL" },
                    self.build.open,
                    unchanged,
                    self.build.selection.len(),
                    self.mouse_mode,
                    self.camera.focus_point(),
                );
            }
            DemoNote::Camera(frame) => log::info!(
                "demo camera f{frame}: {} (mouse {:?}, agent yaw {:.2}, right orbit={}, menu={}, down={}, cursor held={}, alt free={}, typing={}, look-at {})",
                self.camera.describe(),
                self.mouse_mode,
                self.world.agent.yaw,
                self.right_gesture.orbit,
                self.context_menu.is_some(),
                self.input.down,
                self.cursor_hold.held(),
                self.alt_cursor.free(),
                // the keys go to a field instead of moving the avatar
                self.egui_ctx.egui_wants_keyboard_input(),
                self.world.look_at.own.target.describe(self.camera.forward())
            ),
            DemoNote::Action(mode) => log::info!(
                "demo action click: {mode}; dialog={}, seated={}, contents={}, parcel_playing={}, parcel_paused={}, selected={:?}, focus={:?}, focus_object={:?}, media_url={}",
                self.interactions.dialog.is_some(),
                self.world.agent.is_sitting(),
                self.interactions
                    .contents
                    .as_ref()
                    .and_then(|c| c.result.as_ref())
                    .and_then(|r| r.as_ref().ok())
                    .map_or(0, Vec::len),
                self.media.parcel_playing(),
                self.media.find(&crate::media::MediaKey::Parcel).is_some_and(|m| m.paused),
                self.build.selection,
                self.camera.focus_point(),
                self.camera
                    .focus_object_id()
                    .and_then(|id| self.world.objects.index_of_uuid(&id))
                    .and_then(|idx| self.world.objects.get(idx))
                    .map(|o| o.key.local_id),
                self.interactions.media_url.is_some(),
            ),
            DemoNote::Media(pos, frame) => log::info!("demo media click at {pos:?} (frame {frame}): focus {:?}", self.media.focus),
            DemoNote::Mmo => log::info!(
                "demo mmo: mode {:?}, pos {:?}, walks={}, pending={}, consumed={}, menu={}",
                self.mouse_mode,
                self.world.agent.position,
                self.mouse_walks(),
                self.world_mouse_walk_pending,
                self.right_gesture.walked,
                self.context_menu.is_some()
            ),
        }
    }

    /// One line per click in a profiled or scripted session (the profile's
    /// `between` step holds what a click costs the main thread).
    fn note_pick(&self, what: std::fmt::Arguments) {
        if self.frame_profile.enabled() || self.clicks.scripted() {
            log::info!("click pick: {what}");
        } else {
            log::debug!("click pick: {what}");
        }
    }

    /// The point and the object a click with this ray and depth lands on:
    /// the first search of each kind of click (the build tools' pick, the
    /// action point then the surface under it), for AURORA_CLICK_PICK=check.
    fn click_target(&self, click: Click, ray: Option<(Vec3, Vec3)>, depth: Option<Vec3>) -> Target {
        let now = Instant::now();
        let build = self.build.open;
        let tools = build && !self.alt && !self.object_view && matches!(click, Click::Press | Click::Build);
        let selection_pick = if click == Click::Menu {
            Scene::selection_pick
        } else {
            Scene::left_selection_pick
        };
        let (point, idx) =
            if click == Click::Menu || tools && matches!(self.build.tool, crate::build::Tool::Edit | crate::build::Tool::Grab) {
                selection_pick(
                    &self.scene,
                    &self.world,
                    ray,
                    depth,
                    build,
                    self.settings.build.select_probes,
                    self.settings.draw_distance,
                )
            } else if tools {
                (depth, depth.and_then(|p| self.scene.pick_at(&self.world, p, now)))
            } else {
                let point = self.scene.action_point(&self.world, ray, depth, build, self.settings.draw_distance);
                let idx = if self.alt || self.object_view {
                    point.and_then(|p| self.scene.interaction_at(&self.world, p, now, build))
                } else {
                    point
                        .zip(ray)
                        .and_then(|(p, r)| self.scene.left_interaction_at_ray(&self.world, p, r, true))
                };
                (point, idx)
            };
        (point, idx.and_then(|i| self.world.objects.get(i)).map(|o| o.key.local_id))
    }

    /// AURORA_CLICK_PICK=check: the answer against the read that waited.
    /// The two depths are the same texel of the same frame: any difference
    /// is a defect. The click itself is run a few frames later than before:
    /// its target differs only if what is under the cursor changed meanwhile.
    fn log_click_check(&self, p: &Pending, c: &Check, depth: Option<Vec3>, frames: u64, ms: f32) {
        let target = self.click_target(p.click, p.ray, depth);
        let same_depth = depth == c.depth;
        let same_target = target == c.target;
        let line = format!(
            "click check: {:?} at ({:.0}, {:.0}): depth {}, target {} ({:?}, object {:?}); the read that waits took {:.2} ms, the answer came after {frames} frames, {ms:.2} ms",
            p.click,
            p.cursor.0,
            p.cursor.1,
            if same_depth { "identical" } else { "DIFFERENT" },
            if same_target { "identical" } else { "DIFFERENT" },
            target.0,
            target.1,
            c.waited.as_secs_f32() * 1000.0,
        );
        if same_depth && same_target {
            log::info!("{line}");
        } else {
            log::warn!(
                "{line}; waiting read: depth {:?}, target {:?}, object {:?}; answer: depth {depth:?}",
                c.depth,
                c.target.0,
                c.target.1
            );
        }
    }

    /// AURORA_DEMO_CLICKS: the scripted clicks of this frame.
    pub(super) fn demo_click_steps(&mut self) {
        let Some(spec) = self.clicks.demo.spec() else {
            return;
        };
        if self.frame_count < 600 || !matches!(self.screen, Screen::World) || self.tp_overlay.is_some() {
            return;
        }
        // the same way in as the buttons of the window
        let button = if spec.kind == DemoKind::Menu {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        let now = Instant::now();
        if self.clicks.demo.up.is_some_and(|at| now >= at) {
            self.clicks.demo.up = None;
            self.mouse_input(button, false, false);
            self.alt = false;
        }
        if self.clicks.demo.next.is_some_and(|at| now < at) || self.clicks.demo.up.is_some() {
            return;
        }
        // the click before must be over, its release included
        if self.clicks.waiting() || self.left_down || self.right_drag || self.mouse_mode != MouseMode::None {
            log::warn!(
                "demo clicks: the click before is not over (waiting {}, left button {}, right drag {}, mouse {:?})",
                self.clicks.waiting(),
                self.left_down,
                self.right_drag,
                self.mouse_mode
            );
        }
        // (a late click does not bring a burst of them)
        let due = self.clicks.demo.next.filter(|at| *at + spec.period > now).unwrap_or(now);
        self.clicks.demo.next = Some(due + spec.period);
        let size = self.gfx.as_ref().map_or((1280, 720), |g| g.renderer.size());
        let (w, h) = (size.0 as f32, size.1 as f32);
        self.cursor_pos = match spec.at {
            DemoAt::Pixel(x, y) => (x, y),
            DemoAt::Default => (w * 0.25, h * 0.85),
            DemoAt::Sweep => {
                self.clicks.demo.count += 1;
                let (u, v) = sweep_point(self.clicks.demo.count);
                ((w * (0.04 + 0.92 * u)).floor(), (h * (0.1 + 0.85 * v)).floor())
            }
            DemoAt::Rigged => {
                self.clicks.demo.count += 1;
                let Some((local, at)) = self.demo_rigged_target(self.clicks.demo.count, (w, h)) else {
                    return;
                };
                self.clicks.demo.expected = Some(local);
                at
            }
        };
        match spec.kind {
            DemoKind::Left => {}
            DemoKind::Alt => self.alt = true,
            // (the menu of the click before)
            DemoKind::Menu => self.context_menu = None,
            DemoKind::Build | DemoKind::Focus | DemoKind::ObjectView => {
                let tool = if spec.kind == DemoKind::Focus {
                    crate::build::Tool::Focus
                } else {
                    crate::build::Tool::Edit
                };
                if !self.build.open || self.build.tool != tool {
                    self.build.open_build(tool);
                }
            }
        }
        let selection = (spec.kind == DemoKind::ObjectView).then(|| {
            self.object_view = true;
            // set with Build already open: not a change of tool
            self.object_view_build = super::controls::build_state(&self.build);
            self.panels.camera_controls = true;
            self.build.selection.clone()
        });
        self.mouse_input(button, true, false);
        if let Some(selection) = selection {
            // Wait behind the real GPU pick and before the button's release.
            self.demo_note(DemoNote::ObjectView(selection));
        }
        // (a short human click)
        self.clicks.demo.up = Some(now + Duration::from_millis(60).min(spec.period / 2));
    }
}

impl App {
    /// AURORA_DEMO_CLICKS=...,rigged: the `n`th click aims at a rigged mesh
    /// on screen, in turn: its local id and the pixel of the middle of its
    /// posed bounds. The first call completes the fixture: a rigged mesh on
    /// our own avatar, and every rigged mesh scripted for touch, so a left
    /// click shows what it reaches.
    fn demo_rigged_target(&mut self, n: u32, (w, h): (f32, f32)) -> Option<(u32, (f32, f32))> {
        if !std::mem::replace(&mut self.clicks.demo.fixture, true) {
            let me = self.world.objects.index_of_uuid(&self.world.agent_id);
            if let Some(wearer) = me.and_then(|i| self.world.objects.get(i)).map(|o| o.key.local_id) {
                for ev in crate::demo::own_rigged_events(wearer) {
                    self.world.apply(ev);
                }
            }
            return None;
        }
        let mut targets: Vec<(u32, usize, (f32, f32))> = self
            .scene
            .gpu
            .iter()
            .enumerate()
            .filter(|(_, g)| g.rigged && !g.is_avatar && !g.hud && !g.faces.is_empty() && g.radius > 0.0)
            .filter_map(|(idx, g)| {
                let at = self.build.cam.project_px(g.center)?;
                let inside = at.0 > w * 0.03 && at.0 < w * 0.97 && at.1 > h * 0.08 && at.1 < h * 0.95;
                inside.then_some((self.world.objects.get(idx)?.key.local_id, idx, at))
            })
            .collect();
        targets.sort_unstable_by_key(|t| t.0);
        let (local, idx, at) = *targets.get(n as usize % targets.len().max(1))?;
        // (HANDLE_TOUCH: the simulator sets it on a scripted object)
        if let Some(o) = self.world.objects.get_mut(idx) {
            o.update_flags |= ui::context::flags::HANDLE_TOUCH;
        }
        Some((local, (at.0.floor(), at.1.floor())))
    }
}

/// AURORA_DEMO_CLICKS="<ms>[,x,y|sweep|rigged][,clickable][,left|alt|menu|build|focus|object-view]": a
/// click on the world every `ms` milliseconds (250 if it is not a number)
/// once the world shows, held 60 ms: at pixel (x, y) of the window (a
/// quarter of the width, near the bottom, by default), or with `sweep` at a
/// new place of the window each time, or with `rigged` at the rigged meshes
/// on screen in turn (`demo drawn pick` in the log says what each click
/// designated). `clickable`: the left clicks act on scripted rigged meshes,
/// as with the three "Left click on rigged objects" preferences on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DemoSpec {
    period: Duration,
    at: DemoAt,
    kind: DemoKind,
    clickable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DemoAt {
    Default,
    Pixel(f32, f32),
    Sweep,
    Rigged,
}

/// Place of the `n`th click of a sweep, in [0, 1)²: a low-discrepancy
/// sequence (golden-ratio steps), so a few hundred clicks cover the window.
fn sweep_point(n: u32) -> (f32, f32) {
    let n = n as f32;
    ((n * 0.754_877_7).fract(), (n * 0.569_840_3).fract())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DemoKind {
    Left,
    Alt,
    Menu,
    Build,
    Focus,
    ObjectView,
}

fn demo_spec(var: &str) -> DemoSpec {
    let parts: Vec<&str> = var.split(',').map(str::trim).collect();
    let numbers: Vec<f32> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
    let kind = match parts.last().copied() {
        Some("alt") => DemoKind::Alt,
        Some("menu") => DemoKind::Menu,
        Some("build") => DemoKind::Build,
        Some("focus") => DemoKind::Focus,
        Some("object-view") => DemoKind::ObjectView,
        _ => DemoKind::Left,
    };
    let at = match numbers[..] {
        _ if parts.contains(&"sweep") => DemoAt::Sweep,
        _ if parts.contains(&"rigged") => DemoAt::Rigged,
        [x, y, ..] => DemoAt::Pixel(x, y),
        _ => DemoAt::Default,
    };
    let ms = parts.first().and_then(|p| p.parse::<u64>().ok()).unwrap_or(250);
    DemoSpec {
        period: Duration::from_millis(ms.clamp(20, 60_000)),
        at,
        kind,
        clickable: parts.contains(&"clickable"),
    }
}

#[derive(Default)]
struct DemoClicks {
    /// When the next click is due, and when the button of the last goes up.
    next: Option<Instant>,
    up: Option<Instant>,
    /// Clicks of a sweep so far.
    count: u32,
    /// `rigged`: the fixture is complete, and the object the click in
    /// flight was aimed at (local id).
    fixture: bool,
    expected: Option<u32>,
}

impl DemoClicks {
    fn spec(&self) -> Option<DemoSpec> {
        static SPEC: std::sync::OnceLock<Option<DemoSpec>> = std::sync::OnceLock::new();
        *SPEC.get_or_init(|| std::env::var("AURORA_DEMO_CLICKS").ok().map(|v| demo_spec(&v)))
    }
}

/// What a click keeps under an overlay that blocks the touch.
#[derive(Debug, PartialEq)]
enum OverlayPick {
    Keep,
    Drop,
    /// The particles only: the world hit goes.
    Particles,
}

/// LLPickInfo::fetchResults (indra/newview/llviewerwindow.cpp) under an
/// overlay that blocks the touch: whatever the ray hit that is not a HUD
/// attachment is dropped, the ground included (the land is a surface patch
/// object there) and an avatar's name tag (LLPipeline::lineSegmentIntersectInWorld
/// returns the avatar for it). The particle pick is kept: it then runs along
/// the whole ray. `hud` is None when no object was hit, `surface` whether
/// something was (the ground, the water).
fn overlay_pick(tag: bool, particles: bool, hud: Option<bool>, surface: bool) -> OverlayPick {
    if hud == Some(true) && !tag {
        return OverlayPick::Keep;
    }
    match (tag || hud.is_some() || surface, particles) {
        (false, _) => OverlayPick::Keep,
        (true, true) => OverlayPick::Particles,
        (true, false) => OverlayPick::Drop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hover sites ask `interface_under_cursor`: a window under the
    /// cursor is the interface's, after typing too (#6657), but never while
    /// the camera holds the hidden cursor (#1343), which is the world's.
    #[test]
    fn the_cursor_the_camera_holds_is_never_over_a_window() {
        let ctx = egui::Context::default();
        let window = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(200.0, 150.0));
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    // the hold's own PointerGone (cursor_hold.rs)
                    events: vec![egui::Event::PointerGone],
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    egui::Area::new(egui::Id::unique("held_cursor_window"))
                        .order(egui::Order::Middle)
                        .fixed_pos(window.min)
                        .show(&ctx, |ui| {
                            ui.allocate_exact_size(window.size(), egui::Sense::click());
                        });
                    ui::widgets::record_root_room(ui);
                },
            );
            output.textures_delta.clear();
        }
        let over = window.center();
        assert!(interface_under(&ctx, over, false), "a resting cursor over the window");
        assert!(!interface_under(&ctx, over, true), "the camera's hidden cursor");
        assert!(!interface_under(&ctx, egui::pos2(600.0, 500.0), false), "bare world");
    }

    fn pending_pick() -> Pending {
        Pending {
            through_ignored: false,
            depth_ticket: Some(1),
            drawn_ticket: 2,
            depth_answer: None,
            drawn_answer: None,
            click: Click::Press,
            cancelled: false,
            cursor: (0.0, 0.0),
            mods: [false; 3],
            ray: None,
            particles: None,
            tags: Vec::new(),
            asked: Instant::now(),
            frame: 0,
            check: None,
        }
    }

    #[test]
    fn free_pointer_active_right_drag_cannot_orbit_on_the_next_motion_after_exit() {
        let mut clicks = ClickWait {
            mode: PointerMode::Free,
            ..Default::default()
        };
        let mut down = true;
        let mut gesture = RightGesture::default();
        assert!(gesture.motion(32.0, 0.0, 1.0));
        assert!(!clicks.switch_mode(PointerMode::Free, &mut down, &mut gesture));
        assert!(down && gesture.orbit);
        assert!(clicks.switch_mode(PointerMode::ThirdPerson, &mut down, &mut gesture));
        assert!(!down && !gesture.orbit);
        assert!(!gesture.orbit_motion(down, 32.0, 0.0, 1.0), "no cursor hold from the old press");
        down = true;
        assert!(!gesture.orbit_motion(down, 1.0, 0.0, 1.0), "a new press starts below threshold");
        assert!(gesture.orbit_motion(down, 32.0, 0.0, 1.0), "a fresh orbit is still possible");
    }

    #[test]
    fn changing_pointer_mode_cancels_picks_and_queued_drags_but_keeps_releases() {
        use PointerMode::{Free, Gun, ThirdPerson};
        for (from, to) in [
            (Free, ThirdPerson),
            (ThirdPerson, Free),
            (ThirdPerson, Gun),
            (Free, Gun),
            (Gun, Free),
        ] {
            let mut w = ClickWait {
                mode: from,
                pending: Some(pending_pick()),
                ..Default::default()
            };
            let right = |pressed| Held::Button {
                button: MouseButton::Right,
                pressed,
                over_ui: false,
            };
            w.hold(right(true));
            w.hold(Held::Motion(24.0, 0.0, false));
            w.hold(right(false));
            w.hold(ui_turn());
            w.hold(press());
            w.hold(release());
            let mut down = false;
            let mut gesture = RightGesture::default();
            assert!(!w.switch_mode(from, &mut down, &mut gesture));
            assert!(!w.pending.as_ref().expect("pending pick").cancelled);
            assert!(w.switch_mode(to, &mut down, &mut gesture));
            assert!(w.switch_mode(from, &mut down, &mut gesture));
            assert!(w.pending.take().expect("pending pick").cancelled);
            w.hold(press());
            assert_eq!(w.next_held(7), Some((right(false), None)));
            assert_eq!(w.next_held(7), None, "the UI barrier still applies");
            assert_eq!(w.next_held(8), Some((release(), None)));
            assert_eq!(w.next_held(8), Some((press(), None)), "a fresh press still works");
            assert_eq!(w.next_held(8), None);
        }
    }

    fn press() -> Held {
        Held::Button {
            button: MouseButton::Left,
            pressed: true,
            over_ui: false,
        }
    }

    fn release() -> Held {
        Held::LeftRelease(MouseRelease {
            cursor: (30.0, 45.0),
            mods: crate::build::Mods {
                ctrl: true,
                ..Default::default()
            },
            command: false,
        })
    }

    fn ui_turn() -> Held {
        Held::UiTurn {
            pass: 7,
            cursor: (10.0, 20.0),
            mods: [false, false, true],
        }
    }

    /// The release/motion/press consumers check waiting again after an
    /// input leaves the queue. Exercise that reentry, not just next_held.
    #[derive(Default)]
    struct ReplayHarness {
        clicks: ClickWait,
        seen: Vec<(Held, Option<Restore>)>,
        request_depth: bool,
    }

    impl ReplayHarness {
        fn drain(&mut self, pass: u64) {
            while let Some((input, restore)) = self.clicks.next_held(pass) {
                let previous = self.clicks.begin_replay();
                // on_left_release / camera_mouse_delta / click: a genuine
                // depth wait requeues the input; a later UI turn must not.
                if self.clicks.waiting() {
                    self.clicks.hold(input);
                } else {
                    if self.request_depth && matches!(&input, Held::Button { pressed: true, .. }) {
                        self.clicks.pending = Some(pending_pick());
                    }
                    self.seen.push((input, restore));
                }
                self.clicks.end_replay(previous);
            }
        }

        fn resolved_press(&mut self) {
            let previous = self.clicks.begin_replay();
            // run_click(Press), with no build tool consuming the press.
            if !self.clicks.waiting() {
                self.seen.push((Held::Click(Click::Press), None));
            }
            self.clicks.end_replay(previous);
        }
    }

    #[test]
    fn an_older_release_finishes_before_a_later_ui_turn() {
        for pass in [7, 8] {
            let mut h = ReplayHarness::default();
            h.clicks.hold(release());
            h.clicks.hold(ui_turn());
            h.clicks.hold(press());
            h.drain(pass);
            assert_eq!(h.seen.first(), Some(&(release(), None)));
            if pass == 7 {
                assert_eq!(h.seen.len(), 1, "only the newer press waits for the UI");
                assert!(h.clicks.waiting(), "new arrivals still wait behind the turn");
                h.drain(8);
            }
            assert_eq!(h.seen, [(release(), None), (press(), Some(((10.0, 20.0), [false, false, true])))]);
            assert!(!h.clicks.waiting());
        }
    }

    #[test]
    fn older_motion_and_release_stay_before_the_new_press() {
        let mut h = ReplayHarness::default();
        h.clicks.hold(Held::Motion(5.0, -2.0, false));
        h.clicks.hold(release());
        h.clicks.hold(ui_turn());
        h.clicks.hold(press());
        h.drain(8);
        assert_eq!(
            h.seen,
            [
                (Held::Motion(5.0, -2.0, false), None),
                (release(), None),
                (press(), Some(((10.0, 20.0), [false, false, true])))
            ]
        );
    }

    #[test]
    fn a_resolved_press_runs_before_a_later_ui_turn() {
        let mut h = ReplayHarness::default();
        h.clicks.pending = Some(pending_pick());
        h.clicks.hold(ui_turn());
        h.clicks.hold(press());
        h.clicks.pending.take().expect("the old pick resolved");
        h.resolved_press();
        assert_eq!(h.seen, [(Held::Click(Click::Press), None)]);
        assert!(h.clicks.waiting(), "the newer press still waits for the UI");
        h.drain(7);
        assert_eq!(h.seen.len(), 1);
        h.drain(8);
        assert_eq!(h.seen.len(), 2);
        assert_eq!(h.seen[1].0, press());
    }

    #[test]
    fn ordered_replay_keeps_real_depth_waits_and_restores_outer_scope() {
        let mut w = ClickWait::default();
        w.hold(ui_turn());
        w.hold(press());
        let outer = w.begin_replay();
        assert!(!w.waiting(), "later turns do not block the current input");
        let inner = w.begin_replay();
        w.end_replay(inner);
        assert!(!w.waiting(), "an inner replay keeps the outer scope");
        w.pending = Some(pending_pick());
        assert!(w.waiting(), "GPU depth still blocks during replay");
        assert_eq!(w.next_held(8), None);
        w.forget_pending();
        assert!(!w.waiting(), "GPU recovery keeps the current replay scope");
        w.end_replay(outer);
        assert!(w.waiting(), "new arrivals are held again outside replay");
        assert_eq!(w.next_held(7), None);
    }

    #[test]
    fn a_replayed_press_can_start_a_depth_wait_without_releasing_later_input() {
        let mut h = ReplayHarness {
            request_depth: true,
            ..Default::default()
        };
        h.clicks.hold(press());
        h.clicks.hold(ui_turn());
        h.clicks.hold(press());
        h.drain(7);
        assert_eq!(h.seen, [(press(), None)]);
        assert!(h.clicks.pending.is_some());
        h.drain(8);
        assert_eq!(h.seen.len(), 1, "the new GPU request keeps later input queued");
        h.clicks.forget_pending();
        h.request_depth = false;
        h.drain(7);
        assert_eq!(h.seen.len(), 1, "the later UI turn still owns its barrier");
        h.drain(8);
        assert_eq!(h.seen.len(), 2);
        assert!(!h.clicks.waiting());
    }

    #[test]
    fn the_waiting_read_is_only_used_when_asked_for() {
        assert_eq!(pick_mode_of(None), PickMode::Deferred);
        assert_eq!(pick_mode_of(Some("1")), PickMode::Deferred);
        assert_eq!(pick_mode_of(Some(" wait ")), PickMode::Wait);
        assert_eq!(pick_mode_of(Some("check")), PickMode::Check);
    }

    /// A press made while typing waits behind its `UiTurn` for one whole
    /// interface pass (the field commits to the old selection in it), also
    /// behind a click that waits for its depth, and runs with its own
    /// cursor and modifiers. What was held before the turn runs as it was;
    /// what follows the press keeps its order.
    #[test]
    fn a_press_while_typing_waits_for_one_interface_pass() {
        let button = |pressed| Held::Button {
            button: MouseButton::Left,
            pressed,
            over_ui: false,
        };
        let turn = |pass| Held::UiTurn {
            pass,
            cursor: (10.0, 20.0),
            mods: [false, false, true],
        };
        let restore = Some(((10.0, 20.0), [false, false, true]));
        let mut w = ClickWait::default();
        // left behind by a GPU recovery (forget_pending keeps `held`)
        w.hold(release());
        w.hold(turn(7));
        w.hold(button(true));
        w.hold(button(false));
        assert!(w.waiting(), "the press and what follows are held");
        assert_eq!(w.next_held(7), Some((release(), None)), "held before the turn: as it was");
        assert_eq!(w.next_held(7), None, "no pass has ended since the press");
        assert!(w.waiting());
        assert_eq!(w.next_held(8), Some((button(true), restore)));
        assert_eq!(w.next_held(8), Some((button(false), None)));
        assert_eq!(w.next_held(8), None);
        assert!(!w.waiting());

        // behind a click that waits for its depth: the depth, then the pass
        w.pending = Some(pending_pick());
        w.hold(turn(3));
        w.hold(button(true));
        assert_eq!(w.next_held(9), None, "the depth first");
        // a GPU recovery forgets the depth, not the turn
        w.forget_pending();
        assert!(w.waiting());
        assert_eq!(w.next_held(3), None, "then the end of the pass");
        assert_eq!(w.next_held(4), Some((button(true), restore)));
        assert!(!w.waiting());
    }

    #[test]
    fn what_follows_a_waiting_click_keeps_its_order() {
        let mut w = ClickWait::default();
        assert!(!w.waiting());
        w.hold(Held::Motion(1.0, 2.0, false));
        w.hold(Held::Motion(3.0, -1.0, false));
        w.hold(release());
        w.hold(Held::Motion(1.0, 1.0, false));
        w.hold(Held::Click(Click::Menu));
        // motion is summed only while nothing comes between: a drag held
        // before the release must not move the camera after it
        assert_eq!(
            w.held,
            [
                Held::Motion(4.0, 1.0, false),
                release(),
                Held::Motion(1.0, 1.0, false),
                Held::Click(Click::Menu)
            ]
        );
    }

    /// A tablet's pixels and a mouse's counts turn the camera by different
    /// widths (camera::drag_width): held behind a click, they stay apart.
    #[test]
    fn held_motion_is_summed_only_with_motion_of_the_same_device_kind() {
        let mut w = ClickWait::default();
        w.hold(Held::Motion(96.0, 0.0, true));
        w.hold(Held::Motion(4.0, 1.0, true));
        w.hold(Held::Motion(96.0, 0.0, false));
        w.hold(Held::Motion(2.0, 0.0, false));
        w.hold(Held::Motion(1.0, 0.0, true));
        assert_eq!(
            w.held,
            [
                Held::Motion(100.0, 1.0, true),
                Held::Motion(98.0, 0.0, false),
                Held::Motion(1.0, 0.0, true)
            ]
        );
    }

    #[test]
    fn demo_clicks_read_their_period_pixel_and_kind() {
        let d = demo_spec("1");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(20), DemoAt::Default, DemoKind::Left)
        );
        let d = demo_spec("yes");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(250), DemoAt::Default, DemoKind::Left)
        );
        let d = demo_spec("500, 320, 600");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(500), DemoAt::Pixel(320.0, 600.0), DemoKind::Left)
        );
        let d = demo_spec("200,alt");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(200), DemoAt::Default, DemoKind::Alt)
        );
        let d = demo_spec("300,640,360,menu");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(300), DemoAt::Pixel(640.0, 360.0), DemoKind::Menu)
        );
        let d = demo_spec("100,sweep,build");
        assert_eq!(
            (d.period, d.at, d.kind),
            (Duration::from_millis(100), DemoAt::Sweep, DemoKind::Build)
        );
        assert_eq!(demo_spec("250,focus").kind, DemoKind::Focus);
        assert_eq!(demo_spec("250,object-view").kind, DemoKind::ObjectView);
        let d = demo_spec("300,rigged,menu");
        assert_eq!((d.at, d.kind, d.clickable), (DemoAt::Rigged, DemoKind::Menu, false));
        let d = demo_spec("300,rigged,clickable,left");
        assert_eq!((d.at, d.kind, d.clickable), (DemoAt::Rigged, DemoKind::Left, true));
        // a sweep stays in the window and does not repeat itself soon
        let places: Vec<(f32, f32)> = (1..200).map(sweep_point).collect();
        assert!(places.iter().all(|(u, v)| (0.0..1.0).contains(u) && (0.0..1.0).contains(v)));
        let cells: std::collections::HashSet<(u32, u32)> = places.iter().map(|(u, v)| ((u * 8.0) as u32, (v * 8.0) as u32)).collect();
        assert!(cells.len() > 56, "{} of 64 cells", cells.len());
    }

    /// LLPickInfo::fetchResults: under a blocking overlay a HUD is still
    /// touched; objects and the ground are not; a click on the sky hit
    /// nothing to drop.
    #[test]
    fn rlva_overlay_drops_ground_and_world_picks_but_not_huds() {
        assert_eq!(overlay_pick(false, false, Some(true), true), OverlayPick::Keep, "a HUD");
        assert_eq!(overlay_pick(false, false, Some(false), true), OverlayPick::Drop, "an object");
        assert_eq!(overlay_pick(false, false, None, true), OverlayPick::Drop, "the ground");
        assert_eq!(overlay_pick(false, false, None, false), OverlayPick::Keep, "the sky");
        assert_eq!(overlay_pick(true, false, None, false), OverlayPick::Drop, "a name tag");
    }

    /// The particle pick of LLPickInfo::fetchResults is not under the
    /// overlay's test: a particle in front of an object stays picked.
    #[test]
    fn rlva_overlay_keeps_the_particle_pick() {
        assert_eq!(
            overlay_pick(false, true, Some(false), true),
            OverlayPick::Particles,
            "before an object"
        );
        assert_eq!(overlay_pick(false, true, None, true), OverlayPick::Particles, "before the ground");
        assert_eq!(overlay_pick(true, true, None, false), OverlayPick::Particles, "before a name tag");
        assert_eq!(overlay_pick(false, true, None, false), OverlayPick::Keep, "against the sky");
        assert_eq!(overlay_pick(false, true, Some(true), true), OverlayPick::Keep, "on a HUD");
    }
}

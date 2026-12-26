//! The layers egui keeps from one frame to the next (#6602, #5746). egui
//! 0.37 records a layer, an area's place and size, for every tooltip and
//! popup it ever shows, named after the widget it belongs to, and never
//! forgets one. Saved with the layout (`ui_layout.ron`), they piled up
//! session after session: about 38,000 in a tester's 8.1 MB layout. egui
//! walks the whole list several times a frame (`Areas::set_state` looks for
//! each area shown in it, `layer_id_at` reads every layer under the pointer,
//! `Areas::end_pass` sorts it, `GraphicLayers::drain` reads it once per
//! order), and so did `bar_scale` twice a scope. A bench of egui alone, 30
//! areas shown: 0.25 ms a frame with no stale layer, 1.7 ms with 40,000;
//! with the bars at another scale than the windows, 0.28 and 53 ms.
//!
//! What is kept: the layers under the popups (`Order::Background` and
//! `Order::Middle`: the panels, the bars' areas, the windows), the windows
//! Aurora places whatever their order (`Windows::placed`, `parked`), and
//! whatever was shown in the last frame. A tooltip or popup not shown loses
//! its place and size, which egui measures again the next time it opens,
//! unseen for one frame, as at its first opening.
//!
//! The saved layout is pruned as it is restored; the session's, each time
//! egui has made `SLACK` more layers than the last pruning kept, so the
//! layout saved holds at most that many stale ones. egui has no call to
//! forget a layer: the list goes through a copy of its fields (`Mirror`) and
//! back, which drops the size of the areas not shown, as a restart does
//! (egui never saves it): a window closed is measured again when it opens,
//! and what places a window beside a closed one reads Aurora's own record
//! of it (`layout::placed_rect`).
//! `AURORA_UI_LAYERS=all` keeps them all, as before; `AURORA_DEMO_UI_LAYERS`
//! gives the demo's layout stale layers to prune (docs/TESTING.md).

use egui::emath::TSTransform;
use egui::{AreaState, Id, LayerId, Order, ViewportId};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::LazyLock;
use std::time::Instant;

/// How many layers the session may gather above what the last pruning kept
/// before it prunes again: about what makes egui's walks show (0.03 ms a
/// frame at 1,000 stale layers in the bench). Each pruning copies the list
/// twice, so it should not come often either.
const SLACK: usize = 1024;

/// `AURORA_UI_LAYERS=all`: every layer egui made is kept and walked, as
/// before (to compare).
pub(crate) fn keep_all() -> bool {
    static ALL: LazyLock<bool> = LazyLock::new(|| std::env::var("AURORA_UI_LAYERS").is_ok_and(|v| v.trim() == "all"));
    *ALL
}

/// `AURORA_DEMO_UI_LAYERS=<n>`, in the demo only: the layout restored holds
/// `n` stale tooltip and popup layers more, like one used for months.
fn demo_layers() -> usize {
    static N: LazyLock<usize> = LazyLock::new(|| {
        if std::env::var_os("AURORA_DEMO").is_none() {
            return 0;
        }
        std::env::var("AURORA_DEMO_UI_LAYERS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    });
    *N
}

/// Whether the demo's stale layers were asked for: the layout is then never
/// saved, so that they do not reach the demo layout every viewer of the PC
/// shares.
pub(super) fn saves_off() -> bool {
    demo_layers() > 0
}

/// egui 0.37's `Areas`, field by field as it serializes it (memory/mod.rs).
/// An egui that adds a field makes the copy refuse the list
/// (`deny_unknown_fields`): nothing is pruned then, and the test
/// `the_copy_holds_every_field_of_egui_areas` fails.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Mirror {
    areas: HashMap<Id, AreaState>,
    visible_areas_last_frame: HashSet<LayerId>,
    visible_areas_current_frame: HashSet<LayerId>,
    order: Vec<LayerId>,
    order_map: HashMap<LayerId, usize>,
    wants_to_be_on_top: HashSet<LayerId>,
    sublayers: HashMap<LayerId, HashSet<LayerId>>,
}

/// Whether `layer` stays: see the module.
fn kept(layer: LayerId, shown: &HashSet<LayerId>, windows: &BTreeSet<u64>) -> bool {
    !matches!(layer.order, Order::Foreground | Order::Tooltip) || shown.contains(&layer) || windows.contains(&layer.id.value())
}

impl Mirror {
    /// Forgets the layers that do not stay; how many it forgot.
    fn prune(&mut self, windows: &BTreeSet<u64>) -> usize {
        let shown: HashSet<LayerId> = self
            .visible_areas_last_frame
            .union(&self.visible_areas_current_frame)
            .copied()
            .collect();
        let before = self.order.len();
        self.order.retain(|layer| kept(*layer, &shown, windows));
        let left: HashSet<LayerId> = self.order.iter().copied().collect();
        // a state is kept by id alone: it stays with any layer of that id
        let ids: HashSet<Id> = left.iter().map(|layer| layer.id).collect();
        self.areas.retain(|id, _| ids.contains(id));
        // the indices left are still in order; egui counts them again at the
        // end of the next frame
        self.order_map.retain(|layer, _| left.contains(layer));
        self.visible_areas_last_frame.retain(|layer| left.contains(layer));
        self.visible_areas_current_frame.retain(|layer| left.contains(layer));
        self.wants_to_be_on_top.retain(|layer| left.contains(layer));
        self.sublayers.retain(|parent, children| {
            children.retain(|child| left.contains(child));
            left.contains(parent) && !children.is_empty()
        });
        before - self.order.len()
    }

    /// `n` layers no longer shown, as the hovered widgets leave them: two
    /// tooltips for one popup.
    fn add_stale(&mut self, n: usize) {
        for i in 0..n {
            let order = if i % 3 == 0 { Order::Foreground } else { Order::Tooltip };
            let layer = LayerId::new(order, Id::unique("demo_stale_layer").with(i));
            let state = AreaState {
                pivot_pos: Some(egui::pos2(20.0 + (i % 640) as f32, 40.0 + (i % 360) as f32)),
                pivot: egui::Align2::LEFT_TOP,
                size: Some(egui::vec2(160.0, 24.0)),
                interactable: order == Order::Foreground,
                last_became_visible_at: None,
            };
            self.areas.insert(layer.id, state);
            self.order.push(layer);
        }
    }
}

/// The layers of egui's memory as it serializes them: the layer transforms
/// and each viewport's `Areas`. The rest (`options`, `data`) is skipped.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Layers {
    to_global: HashMap<LayerId, TSTransform>,
    areas: HashMap<ViewportId, Mirror>,
}

impl Layers {
    fn count(&self) -> usize {
        self.areas.values().map(|areas| areas.order.len()).sum()
    }

    fn prune(&mut self, windows: &BTreeSet<u64>) -> usize {
        let forgotten: usize = self.areas.values_mut().map(|areas| areas.prune(windows)).sum();
        let left: HashSet<LayerId> = self.areas.values().flat_map(|areas| areas.order.iter().copied()).collect();
        prune_transforms(&mut self.to_global, |layer| left.contains(layer));
        forgotten
    }
}

/// The transforms of the layers left that change something: `bar_scale`
/// gives the layers it no longer scales the identity, which egui keeps.
fn prune_transforms<S: BuildHasher>(to_global: &mut HashMap<LayerId, TSTransform, S>, left: impl Fn(&LayerId) -> bool) {
    to_global.retain(|layer, transform| *transform != TSTransform::IDENTITY && left(layer));
}

/// The windows Aurora places, by `Id::value`.
fn window_ids(windows: &super::Windows) -> BTreeSet<u64> {
    windows.placed.keys().chain(&windows.parked).copied().collect()
}

/// The saved layout `saved`, restored as `memory`, without the layers that
/// do not stay (and with the demo's stale ones first, if asked).
pub(super) fn restored(mut memory: egui::Memory, saved: &str) -> egui::Memory {
    let stale = demo_layers();
    if keep_all() && stale == 0 {
        return memory;
    }
    let started = Instant::now();
    let mut layers = match ron::from_str::<Layers>(saved) {
        Ok(layers) => layers,
        Err(e) => {
            log::warn!("ui layout: layers not pruned: {e}");
            return memory;
        }
    };
    if stale > 0 {
        layers.areas.entry(ViewportId::ROOT).or_default().add_stale(stale);
        log::info!("ui layout: {stale} stale layers added for the demo (AURORA_DEMO_UI_LAYERS)");
    }
    let count = layers.count();
    let forgotten = if keep_all() {
        0
    } else {
        let windows = memory
            .data
            .get_persisted::<super::Windows>(super::windows_id())
            .map_or_else(BTreeSet::new, |windows| window_ids(&windows));
        layers.prune(&windows)
    };
    if forgotten == 0 && stale == 0 {
        return memory;
    }
    let rebuilt = ron::to_string(&layers)
        .map_err(|e| e.to_string())
        .and_then(|text| ron::from_str::<egui::Memory>(&text).map_err(|e| e.to_string()));
    match rebuilt {
        Ok(mut pruned) => {
            pruned.options = memory.options;
            pruned.data = memory.data;
            log::info!(
                "ui layout: {forgotten} of {count} layers forgotten (tooltips and popups not shown) in {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
            pruned
        }
        Err(e) => {
            log::warn!("ui layout: layers not pruned: {e}");
            memory
        }
    }
}

/// The session's pruning, after each pass, captures included
/// (`Autosave::prune_layers`).
#[derive(Debug, Default)]
pub(super) struct Pruner {
    /// The layers the last pruning kept.
    kept: usize,
}

impl Pruner {
    pub(super) fn after_pass(&mut self, ctx: &egui::Context) {
        if keep_all() {
            return;
        }
        let count = ctx.memory(|m| m.layer_ids().len());
        if count <= self.kept + SLACK {
            return;
        }
        let started = Instant::now();
        let windows = super::windows(ctx, |w| window_ids(w));
        // after the pass: nothing is shown in the frame yet, the layers of
        // the frame that ended are the visible ones of the last frame. egui
        // does not serialize an area's size: the copy loses it, and an area
        // shown without one is measured again, unseen for a frame. The areas
        // shown keep their whole state; those not shown are measured when
        // they show again, as after a start.
        let shown: Vec<(LayerId, AreaState)> = ctx
            .memory(|m| m.areas().visible_layer_ids())
            .into_iter()
            .filter_map(|layer| AreaState::load(ctx, layer.id).map(|state| (layer, state)))
            .collect();
        let pruned = ctx.memory_mut(|m| -> Result<(usize, usize), String> {
            let text = ron::to_string(m.areas()).map_err(|e| e.to_string())?;
            let mut areas: Mirror = ron::from_str(&text).map_err(|e| e.to_string())?;
            let forgotten = areas.prune(&windows);
            let text = ron::to_string(&areas).map_err(|e| e.to_string())?;
            replace(m.areas_mut(), &text)?;
            // `set_state` counts them shown in the next frame too: one that
            // closed in the frame that ended is found under the pointer one
            // frame more, once a pruning
            for (layer, state) in &shown {
                m.areas_mut().set_state(*layer, *state);
            }
            let left: HashSet<LayerId> = areas.order.iter().copied().collect();
            // the other viewports' layers stay until the next start
            prune_transforms(&mut m.to_global, |layer| {
                left.contains(layer) || !matches!(layer.order, Order::Foreground | Order::Tooltip)
            });
            Ok((forgotten, areas.order.len()))
        });
        match pruned {
            Ok((forgotten, left)) => {
                self.kept = left;
                log::info!(
                    "ui layers: {forgotten} tooltips and popups not shown forgotten, {left} kept, in {:.1} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            Err(e) => {
                // not again before as many more
                self.kept = count;
                log::warn!("ui layers not pruned: {e}");
            }
        }
    }
}

/// egui does not name its `Areas` (its module is private): the type is
/// taken from the place it goes to.
fn replace<T: serde::de::DeserializeOwned>(slot: &mut T, text: &str) -> Result<(), String> {
    *slot = ron::from_str(text).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, RawInput, Rect, pos2, vec2};

    fn input() -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
            ..Default::default()
        }
    }

    fn pass(ctx: &Context, ui: impl FnMut(&mut egui::Ui)) {
        crate::ui::login::test_output(ctx.run_ui(input(), ui));
    }

    fn tip(i: u64) -> LayerId {
        LayerId::new(Order::Tooltip, Id::unique("tip").with(i))
    }

    fn state() -> AreaState {
        AreaState {
            pivot_pos: Some(pos2(5.0, 5.0)),
            pivot: egui::Align2::LEFT_TOP,
            size: Some(vec2(10.0, 10.0)),
            interactable: true,
            last_became_visible_at: None,
        }
    }

    /// Every field egui writes for its `Areas` is one of the copy's: a new
    /// one after an egui update would be lost by the pruning.
    #[test]
    fn the_copy_holds_every_field_of_egui_areas() {
        let ctx = Context::default();
        let window = LayerId::new(Order::Middle, Id::unique("window"));
        let child = LayerId::new(Order::Middle, Id::unique("child"));
        pass(&ctx, |_| {});
        let mut text = String::new();
        // in the pass: the sublayers and the layers brought to the top are
        // the frame's, emptied at its end
        pass(&ctx, |ui| {
            ui.ctx().memory_mut(|m| {
                m.areas_mut().set_state(window, state());
                m.areas_mut().set_state(child, state());
                m.areas_mut().set_sublayer(window, child);
                m.areas_mut().move_to_top(window);
            });
            text = ui.ctx().memory(|m| ron::to_string(m.areas())).expect("serialize");
        });
        let copy: Mirror = ron::from_str(&text).expect("the copy reads every field");
        assert!(copy.order.contains(&window) && copy.order.contains(&child));
        assert!(copy.sublayers.get(&window).is_some_and(|children| children.contains(&child)));
        assert!(copy.wants_to_be_on_top.contains(&window));
        assert!(!copy.visible_areas_last_frame.is_empty() && !copy.visible_areas_current_frame.is_empty());
        assert!(!copy.order_map.is_empty());
        let back = ron::to_string(&copy).expect("serialize the copy");
        ctx.memory_mut(|m| replace(m.areas_mut(), &back)).expect("egui reads the copy");
        // egui never serializes an area's size: the place alone comes back
        assert_eq!(
            ctx.memory(|m| m.area_rect(window.id)).map(|rect| rect.min),
            Some(state().rect().min)
        );
        assert_eq!(ctx.memory(|m| m.areas().parent_layer(child)), Some(window));
    }

    #[test]
    fn tooltips_and_popups_not_shown_go_the_rest_stays() {
        let shown = tip(1);
        let hidden = tip(2);
        let popup = LayerId::new(Order::Foreground, Id::unique("popup"));
        let floater = LayerId::new(Order::Foreground, Id::unique("block window"));
        let window = LayerId::new(Order::Middle, Id::unique("window"));
        let panel = LayerId::new(Order::Background, Id::unique("panel"));
        let mut areas = Mirror::default();
        for layer in [panel, window, floater, popup, hidden, shown] {
            areas.areas.insert(layer.id, state());
            areas.order_map.insert(layer, areas.order.len());
            areas.order.push(layer);
        }
        areas.visible_areas_last_frame.insert(shown);
        areas.wants_to_be_on_top.insert(popup);
        areas.sublayers.insert(floater, HashSet::from([popup]));
        let windows = BTreeSet::from([floater.id.value()]);
        assert_eq!(areas.prune(&windows), 2);
        assert_eq!(areas.order, vec![panel, window, floater, shown], "the order of what stays is kept");
        assert!(!areas.areas.contains_key(&popup.id) && !areas.areas.contains_key(&hidden.id));
        assert!(areas.order_map.keys().all(|layer| areas.order.contains(layer)));
        assert!(areas.wants_to_be_on_top.is_empty());
        assert!(areas.sublayers.is_empty(), "a parent left with no child goes");
        assert!(areas.visible_areas_last_frame.contains(&shown));
    }

    #[test]
    fn identity_transforms_and_those_of_forgotten_layers_go() {
        let scaled = LayerId::new(Order::Background, Id::unique("bars"));
        let reset = LayerId::new(Order::Background, Id::unique("bars reset"));
        let gone = tip(3);
        let mut to_global = HashMap::from([
            (scaled, TSTransform::from_scaling(1.25)),
            (reset, TSTransform::IDENTITY),
            (gone, TSTransform::from_scaling(1.25)),
        ]);
        prune_transforms(&mut to_global, |layer| *layer != gone);
        assert_eq!(to_global.keys().copied().collect::<Vec<_>>(), vec![scaled]);
    }

    /// A layout saved with thousands of stale layers comes back with the
    /// windows where they were and its widgets' data, without them.
    #[test]
    fn a_saved_layout_is_restored_without_its_stale_layers() {
        let ctx = Context::default();
        let window = egui::Id::unique("restored window");
        pass(&ctx, |ui| {
            egui::Window::new("w")
                .id(window)
                .default_pos(pos2(300.0, 200.0))
                .show(ui.ctx(), |ui| ui.label("x"));
            ui.ctx().data_mut(|d| d.insert_persisted(Id::unique("kept data"), 7_u32));
            ui.ctx().memory_mut(|m| {
                for i in 0..3000 {
                    m.areas_mut().set_state(tip(i), state());
                }
            });
        });
        // the tooltips of that frame are no longer shown two frames later
        pass(&ctx, |_| {});
        pass(&ctx, |ui| {
            egui::Window::new("w").id(window).show(ui.ctx(), |ui| ui.label("x"));
        });
        let place = ctx.memory(|m| m.area_rect(window)).expect("shown").min;
        let saved = ron::to_string(&ctx.memory(|m| m.clone())).expect("serialize");
        let memory: egui::Memory = ron::from_str(&saved).expect("deserialize");
        let mut memory = restored(memory, &saved);
        assert!(memory.layer_ids().len() < 10, "{} layers left", memory.layer_ids().len());
        // egui saves a window's place, never its size
        assert_eq!(memory.area_rect(window).map(|rect| rect.min), Some(place));
        assert_eq!(memory.data.get_persisted::<u32>(Id::unique("kept data")), Some(7));
    }

    /// The session prunes once egui has made `SLACK` layers more than it
    /// kept, and only the ones not shown.
    #[test]
    fn the_session_prunes_past_its_slack() {
        let ctx = Context::default();
        let mut pruner = Pruner::default();
        let bar = Id::unique("a bar shown every frame");
        let count = || ctx.memory(|m| m.layer_ids().len());
        let frame = |tips: std::ops::Range<usize>| {
            pass(&ctx, |ui| {
                egui::Area::new(bar)
                    .fixed_pos(pos2(10.0, 10.0))
                    .show(ui.ctx(), |ui| ui.label("bar"));
                ui.ctx().memory_mut(|m| {
                    for i in tips.clone() {
                        m.areas_mut().set_state(tip(i as u64), state());
                    }
                });
            });
        };
        // egui's own (the root's background) and the bar
        frame(0..0);
        frame(0..0);
        let base = count();
        let size = AreaState::load(&ctx, bar).and_then(|state| state.size).expect("measured");
        frame(0..SLACK - base);
        pruner.after_pass(&ctx);
        assert_eq!(count(), SLACK, "not past its slack yet");
        frame(SLACK - base..SLACK - base + 10);
        pruner.after_pass(&ctx);
        assert_eq!(count(), base + 10, "the ten shown in the last frame stay");
        assert_eq!(pruner.kept, base + 10);
        assert_eq!(
            AreaState::load(&ctx, bar).and_then(|state| state.size),
            Some(size),
            "the bar keeps its size"
        );
        // the next frames run as before, the bar drawn at once (no sizing pass)
        frame(0..0);
        frame(0..0);
        assert_eq!(count(), base + 10);
        assert_eq!(AreaState::load(&ctx, bar).and_then(|state| state.size), Some(size));
    }

    /// A window closed loses its size to the session's pruning, as at a
    /// restart: egui measures it again when it opens, and Aurora's record of
    /// where it stood stays for what is placed beside it.
    #[test]
    fn a_closed_window_keeps_its_record_through_a_pruning() {
        let ctx = Context::default();
        let id = Id::unique("a closed window");
        let rect = state().rect();
        pass(&ctx, |ui| {
            ui.ctx()
                .memory_mut(|m| m.areas_mut().set_state(LayerId::new(Order::Middle, id), state()));
        });
        super::super::windows(&ctx, |w| {
            w.placed.insert(
                id.value(),
                super::super::Placed {
                    rect,
                    screen: rect,
                    room: None,
                    anchor: None,
                    on_screen: true,
                },
            );
        });
        // closed: not shown for two frames
        pass(&ctx, |_| {});
        pass(&ctx, |_| {});
        pass(&ctx, |ui| {
            ui.ctx().memory_mut(|m| {
                for i in 0..SLACK as u64 + 10 {
                    m.areas_mut().set_state(tip(i), state());
                }
            });
        });
        Pruner::default().after_pass(&ctx);
        let after = AreaState::load(&ctx, id).expect("a window stays");
        assert_eq!((after.pivot_pos, after.size), (state().pivot_pos, None));
        assert_eq!(super::super::placed_rect(&ctx, id), Some(rect));
    }
}

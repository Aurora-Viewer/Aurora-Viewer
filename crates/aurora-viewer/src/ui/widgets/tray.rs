//! The dock's window tray: the windows open this session that no toolbar
//! button toggles. A floater records itself here each frame it is drawn
//! (`Floater::show_dyn`), and the dock draws one chicklet per orphan (see
//! `orphans`). A minimized orphan draws no floating title bar only while
//! its chicklet is reachable: the dock publishes the reachable orphans'
//! ids each frame (`publish`), and a floater in the set returns without
//! drawing. No room for one chicklet, and the bar shows again. This is
//! Aurora's own addition: the reference viewers leave a minimized
//! floater's title bar where it stands.

use egui::emath::TSTransform;
use egui::{Context, Id, LayerId, Pos2, Rect, Vec2, ViewportId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// One open window, as the tray needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The floater's id.
    pub id: String,
    /// Its title this frame (a script editor's carries the dirty `*`).
    pub title: String,
    /// Reduced to its title bar.
    pub minimized: bool,
    /// Has a compact body when minimized: kept out of the tray in both
    /// states, because the compact body is the point of minimizing it
    /// (and a tray-only minimized window would drop out of Restore all).
    pub compact: bool,
    /// No title bar at all (the mini AO strip): kept out, as there is
    /// nothing to minimize and no bar to replace.
    pub headless: bool,
    /// The window's own close cross: the tray's Close entry follows it.
    pub closable: bool,
    /// Something new waits inside.
    pub attention: bool,
    /// A badge the window asked for (a script editor's unsaved changes).
    pub badge: bool,
    /// The window's lifetime: a new value each time its floater id opens
    /// again, so a preview captured from an earlier window never serves a
    /// later one that has the same id.
    pub(crate) instance: u64,
}

impl Entry {
    /// The icon the window's function has in the toolbar and the menus.
    pub fn icon(&self) -> &'static str {
        super::workspace::window_icon(&self.id)
    }

    /// The window's kind, for grouping the tray: several script editors or
    /// notecards share one chicklet. A window whose icon is the generic
    /// fallback keeps a kind of its own, so unknown windows never group.
    pub fn kind(&self) -> &str {
        if self.id.starts_with("script_editor_") {
            "script_editor"
        } else if self.icon() == "layout-grid-filled" {
            &self.id
        } else {
            self.icon()
        }
    }
}

/// The tray's chicklets in order: a window of a kind already shown joins
/// that kind's group, and a new kind opens a group where it first stands.
/// A group of one is an ordinary chicklet.
pub fn grouped<'a>(entries: Vec<&'a Entry>) -> Vec<Vec<&'a Entry>> {
    let mut groups: Vec<Vec<&'a Entry>> = Vec::new();
    for entry in entries {
        if let Some(group) = groups.iter_mut().find(|group| group[0].kind() == entry.kind()) {
            group.push(entry);
        } else {
            groups.push(vec![entry]);
        }
    }
    groups
}

/// Minimize every expanded window `entries` (the tray's Minimize all), each
/// through its own window instance.
pub fn minimize_all(ctx: &Context, entries: &[&Entry]) {
    for entry in entries {
        if !entry.minimized {
            super::minimize_floater_of(ctx, &entry.id, entry.instance);
        }
    }
}

/// Restore every minimized window `entries` (the tray's Restore all), each
/// through its own window instance.
pub fn restore_all(ctx: &Context, entries: &[&Entry]) {
    for entry in entries {
        if entry.minimized {
            super::expand_floater_of(ctx, &entry.id, entry.instance);
        }
    }
}

/// The windows recorded this frame and the frame before, shared so a
/// reader clones two pointers, never the lists. `known` holds every
/// floater layer id recorded this session, for `front_floater`.
/// One open window's lifetime: its instance and the frame it was last
/// seen (drawn, or kept while the interface is hidden).
#[derive(Debug, Clone, Copy)]
struct Lifetime {
    instance: u64,
    frame: u64,
}

#[derive(Debug, Default, Clone)]
struct Snapshot {
    frame: u64,
    current: Arc<Vec<Entry>>,
    previous: Arc<Vec<Entry>>,
    known: Arc<HashSet<Id>>,
    next_instance: u64,
    /// Open windows by floater layer id, separate from the frame lists so
    /// hiding the interface (no recording) never ends a window's lifetime.
    open: Arc<HashMap<Id, Lifetime>>,
}

/// The orphan ids the dock published, and the frame it published them in:
/// a set older than one frame (the island bars gave way to the full-width
/// bar, which publishes nothing) no longer suppresses any title bar.
#[derive(Debug, Default, Clone)]
struct Published {
    frame: u64,
    ids: HashSet<Id>,
    /// The previews preference as the dock published it with the ids: the
    /// capture in `Floater::show_dyn` serves only while it stands, and
    /// off drops the whole cache at once.
    previews: bool,
}

fn frame_of(ctx: &Context) -> u64 {
    ctx.cumulative_frame_nr_for(ViewportId::ROOT)
}

/// Note one open window (called by `Floater::show_dyn` for the windows
/// drawn inside the viewer's own window; a window outside has the
/// system's task bar and never reaches the tray).
pub fn record(ctx: &Context, mut entry: Entry) -> u64 {
    // only the root viewport records: a floater drawn in an outside
    // (torn-off) viewport has the system's task bar and never the tray
    if ctx.viewport_id() != ViewportId::ROOT {
        return 0;
    }
    let frame = frame_of(ctx);
    let layer = Id::unique(entry.id.as_str());
    ctx.data_mut(|d| {
        let mut snap = d.remove_temp::<Snapshot>(Id::unique("window_tray_snapshot")).unwrap_or_default();
        let mut rolled = false;
        if snap.frame != frame {
            rolled = true;
            // the frame before this one completed with no floaters (the
            // last window closed): its list is empty, not the one before
            snap.previous = if snap.frame + 1 < frame {
                Arc::new(Vec::new())
            } else {
                std::mem::take(&mut snap.current)
            };
            snap.current = Arc::new(Vec::new());
            snap.frame = frame;
            // expired lifetimes leave: only windows seen this frame or the
            // frame before stay, so closed or abandoned ones do not pile up
            Arc::make_mut(&mut snap.open).retain(|_, life| life.frame + 1 >= frame);
        }
        // an open window keeps its instance from the frame before (or the
        // frame in progress); a closed or long-gone one starts a new one,
        // so its id opening again never wears the earlier window's preview
        let instance = snap
            .open
            .get(&layer)
            .filter(|life| life.frame + 1 >= frame)
            .map(|life| life.instance);
        let instance = match instance {
            Some(instance) => instance,
            None => {
                snap.next_instance += 1;
                snap.next_instance
            }
        };
        entry.instance = instance;
        Arc::make_mut(&mut snap.open).insert(layer, Lifetime { instance, frame });
        Arc::make_mut(&mut snap.known).insert(layer);
        let current = Arc::make_mut(&mut snap.current);
        match current.iter_mut().find(|e| e.id == entry.id) {
            Some(old) => *old = entry,
            None => current.push(entry),
        }
        if rolled {
            // closed windows leave `known` once neither the frame before
            // nor this one recorded them, so long sessions stay bounded
            let live: HashSet<Id> = snap
                .current
                .iter()
                .chain(snap.previous.iter())
                .map(|e| Id::unique(e.id.as_str()))
                .collect();
            Arc::make_mut(&mut snap.known).retain(|id| live.contains(id));
        }
        d.insert_temp(Id::unique("window_tray_snapshot"), snap);
        instance
    })
}

/// The open window instances by floater layer id, for pruning previews:
/// only lifetimes seen this frame or the frame before, so a snapshot that
/// stopped advancing (the last window closed) keeps no preview cached.
fn live_instances(snap: &Snapshot, frame: u64) -> HashMap<Id, u64> {
    snap.open
        .iter()
        .filter(|(_, life)| life.frame + 1 >= frame)
        .map(|(id, life)| (*id, life.instance))
        .collect()
}

/// Keep an open window's instance while the interface is hidden and the
/// window is not drawn: hiding is not closing, and its preview must still
/// match when the interface comes back.
pub fn keep_open(ctx: &Context, id: &str) {
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    let frame = frame_of(ctx);
    let layer = Id::unique(id);
    let snap_id = Id::unique("window_tray_snapshot");
    ctx.data_mut(|d| {
        let Some(mut snap) = d.remove_temp::<Snapshot>(snap_id) else {
            return;
        };
        if let Some(life) = Arc::make_mut(&mut snap.open).get_mut(&layer) {
            life.frame = frame;
        }
        d.insert_temp(snap_id, snap);
    });
}

/// Keep every open window's instance while the interface is not drawn
/// (the interface off, the Director's track, the full-frame photo view):
/// those modes draw no floaters, and hiding them is not closing.
pub fn keep_all_open(ctx: &Context) {
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    let frame = frame_of(ctx);
    let snap_id = Id::unique("window_tray_snapshot");
    ctx.data_mut(|d| {
        let Some(mut snap) = d.remove_temp::<Snapshot>(snap_id) else {
            return;
        };
        if snap.frame == frame {
            // a hidden mode that drew its own floaters this frame (photo
            // mode): those are not the dock's list, restore the list from
            // the frame before so the first resumed frame shows it
            snap.current = snap.previous.clone();
        } else {
            // frames with no floaters drawn still complete: advance the
            // snapshot so the last recorded list stays the current one on
            // the first frame the interface returns (no empty frame gap);
            // previous is left alone, it may hold the dock's full list
            snap.frame = frame;
        }
        for life in Arc::make_mut(&mut snap.open).values_mut() {
            life.frame = frame;
        }
        d.insert_temp(snap_id, snap);
    });
}

/// Forget a closed window: it leaves the tray and its lifetime, so the
/// same id opening again is a new instance with no old thumbnail.
pub fn closed(ctx: &Context, id: &str) {
    if ctx.viewport_id() != ViewportId::ROOT {
        return;
    }
    forget_place(ctx, id);
    let layer = Id::unique(id);
    let snap_id = Id::unique("window_tray_snapshot");
    let seen = ctx.data(|d| {
        d.get_temp::<Snapshot>(snap_id).is_some_and(|snap| {
            snap.open.contains_key(&layer)
                || snap.current.iter().any(|e| Id::unique(e.id.as_str()) == layer)
                || snap.previous.iter().any(|e| Id::unique(e.id.as_str()) == layer)
        })
    });
    if !seen {
        return;
    }
    ctx.data_mut(|d| {
        let Some(mut snap) = d.remove_temp::<Snapshot>(snap_id) else {
            return;
        };
        Arc::make_mut(&mut snap.open).remove(&layer);
        Arc::make_mut(&mut snap.current).retain(|e| Id::unique(e.id.as_str()) != layer);
        Arc::make_mut(&mut snap.previous).retain(|e| Id::unique(e.id.as_str()) != layer);
        d.insert_temp(snap_id, snap);
    });
}

/// A window's open instance, while its lifetime is still live.
pub fn instance_of(ctx: &Context, id: &str) -> Option<u64> {
    let frame = frame_of(ctx);
    let layer = Id::unique(id);
    let snap = ctx.data(|d| d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")))?;
    snap.open
        .get(&layer)
        .filter(|life| life.frame + 1 >= frame)
        .map(|life| life.instance)
}

/// The windows open as of the last completed frame, in draw order: the
/// list of the frame before this one, or empty when that frame completed
/// with no floaters at all (the dock is drawn before the windows, so the
/// frame in progress is never the one it reads).
pub fn entries(ctx: &Context) -> Arc<Vec<Entry>> {
    let frame = frame_of(ctx);
    let snap = ctx.data(|d| d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")));
    match snap {
        Some(snap) if snap.frame >= frame => snap.previous,
        Some(snap) if snap.frame + 1 == frame => snap.current,
        _ => Arc::new(Vec::new()),
    }
}

/// The frontmost floater: the last visible floater layer in the stacking
/// order. Layers that are not floaters (the islands, the tray itself,
/// popups and menus) never count, so a menu over the front window does
/// not dethrone it. One determination for the chicklet highlight, the
/// chicklet click, and nothing else.
pub fn front_floater(ctx: &Context) -> Option<String> {
    let snap = ctx.data(|d| d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")))?;
    let layer = ctx.memory(|m| {
        m.layer_ids()
            .filter(|layer| layer.order != egui::Order::Background && snap.known.contains(&layer.id) && m.areas().is_visible(layer))
            .last()
            .map(|layer| layer.id)
    })?;
    snap.current
        .iter()
        .chain(snap.previous.iter())
        .find(|e| Id::unique(e.id.as_str()) == layer)
        .map(|e| e.id.clone())
}

/// Toolbar controls reported by the current interface pass. A previous
/// frame's controls only influence tray placement, never suppression.
#[derive(Clone, Default)]
struct ToolbarRoutes {
    frame: u64,
    buttons: ToolbarButtons,
    previews: bool,
    current: Arc<HashSet<(Id, u64)>>,
    previous: Arc<HashSet<(Id, u64)>>,
    anchors: Arc<HashMap<Id, (Rect, bool)>>,
    members: Arc<HashMap<Id, Vec<(Id, u64)>>>,
    hovered: Option<ToolbarHover>,
}

#[derive(Clone, Copy)]
pub(crate) struct ToolbarHover {
    pub button: Id,
    pub window: Id,
    pub instance: u64,
}

impl Default for ToolbarHover {
    fn default() -> Self {
        Self {
            button: Id::NULL,
            window: Id::NULL,
            instance: 0,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct ToolbarButtons {
    snapshot: Arc<Vec<Entry>>,
    by_command: Arc<HashMap<&'static str, Vec<usize>>>,
    pub minimize: bool,
}

impl ToolbarButtons {
    pub fn entries_for(&self, command: &str) -> Vec<&Entry> {
        self.by_command
            .get(bar_command(command))
            .map_or_else(Vec::new, |indices| indices.iter().map(|&index| &self.snapshot[index]).collect())
    }
}

fn toolbar_routes_id() -> Id {
    Id::unique("window_toolbar_routes")
}

pub fn begin_toolbar(ctx: &Context, agent: uuid::Uuid, minimize: bool, previews: bool) {
    let frame = frame_of(ctx);
    let snapshot = if minimize || previews { entries(ctx) } else { Arc::default() };
    let own_profiles = (!agent.is_nil()).then(|| crate::ui::profile::window_ids(agent));
    let mut by_command = HashMap::<_, Vec<_>>::new();
    // a compact-capable window registers its button too (restore and
    // preview); only the tray chicklet excludes it, in both states
    for (index, entry) in snapshot.iter().enumerate().filter(|(_, entry)| !entry.headless) {
        for command in commands_for(&entry.id) {
            by_command.entry(command).or_default().push(index);
        }
        if own_profiles.as_ref().is_some_and(|ids| ids.contains(&entry.id)) {
            for (command, _, target) in crate::ui::bars::WINDOW_COMMANDS {
                if matches!(target, crate::ui::bars::WindowCommandTarget::OwnProfile) {
                    by_command.entry(*command).or_default().push(index);
                }
            }
        }
    }
    let buttons = ToolbarButtons {
        snapshot,
        by_command: Arc::new(by_command),
        minimize,
    };
    ctx.data_mut(|d| {
        let previous = d
            .get_temp::<ToolbarRoutes>(toolbar_routes_id())
            .and_then(|old| {
                if old.frame == frame {
                    Some(old.previous)
                } else if old.frame + 1 == frame && old.buttons.minimize {
                    Some(old.current)
                } else {
                    None
                }
            })
            .unwrap_or_default();
        d.insert_temp(
            toolbar_routes_id(),
            ToolbarRoutes {
                frame,
                buttons,
                previews,
                previous,
                current: Arc::default(),
                anchors: Arc::default(),
                members: Arc::default(),
                hovered: None,
            },
        );
    });
}

fn toolbar_routes(ctx: &Context) -> Option<ToolbarRoutes> {
    let frame = frame_of(ctx);
    ctx.data(|d| d.get_temp::<ToolbarRoutes>(toolbar_routes_id()))
        .filter(|routes| routes.frame == frame)
}

pub fn toolbar_buttons(ctx: &Context) -> Option<ToolbarButtons> {
    let routes = toolbar_routes(ctx)?;
    (!routes.buttons.by_command.is_empty()).then_some(routes.buttons)
}

fn entry_key(entry: &Entry) -> (Id, u64) {
    (Id::unique(entry.id.as_str()), entry.instance)
}

/// Claimed windows with no visible toolbar control can use the tray.
/// Bars drawn later in the pass contribute to the next tray layout.
pub fn tray_candidates<'a>(ctx: &Context, snapshot: &'a [Entry], commands: &HashSet<&str>, agent: uuid::Uuid) -> Vec<&'a Entry> {
    let Some(routes) = toolbar_routes(ctx).filter(|routes| routes.buttons.minimize) else {
        return orphans(snapshot, commands, agent);
    };
    let mut eligible: Vec<_> = snapshot
        .iter()
        .filter(|entry| {
            !entry.compact && !entry.headless && !routes.current.contains(&entry_key(entry)) && !routes.previous.contains(&entry_key(entry))
        })
        .collect();
    eligible.sort_by_key(|entry| entry.instance);
    eligible
}

pub fn register_toolbar(ctx: &Context, button: Id, rect: Rect, entries: &[&Entry], hovered: Option<&Entry>, vertical: bool) {
    let frame = frame_of(ctx);
    ctx.data_mut(|d| {
        if let Some(mut routes) = d.remove_temp::<ToolbarRoutes>(toolbar_routes_id()) {
            if routes.frame == frame {
                Arc::make_mut(&mut routes.current).extend(entries.iter().map(|entry| entry_key(entry)));
                if routes.previews {
                    Arc::make_mut(&mut routes.anchors).insert(button, (rect, vertical));
                    Arc::make_mut(&mut routes.members).insert(button, entries.iter().map(|entry| entry_key(entry)).collect());
                    if let Some(entry) = hovered {
                        let (window, instance) = entry_key(entry);
                        routes.hovered = Some(ToolbarHover { button, window, instance });
                    }
                }
            }
            d.insert_temp(toolbar_routes_id(), routes);
        }
    });
}

pub fn toolbar_members(ctx: &Context, button: Id) -> Vec<(Id, u64)> {
    toolbar_routes(ctx)
        .and_then(|routes| routes.members.get(&button).cloned())
        .unwrap_or_default()
}

pub fn toolbar_hover(ctx: &Context) -> Option<ToolbarHover> {
    toolbar_routes(ctx).and_then(|routes| routes.hovered)
}

/// The button's rect and whether its bar stands vertically (its preview
/// then opens beside it, towards the middle of the screen).
pub fn toolbar_anchor(ctx: &Context, button: Id) -> Option<(Rect, bool)> {
    toolbar_routes(ctx)?.anchors.get(&button).copied()
}

fn toolbar_previews(ctx: &Context) -> bool {
    toolbar_routes(ctx).is_some_and(|routes| routes.previews)
}

fn toolbar_captures(ctx: &Context, key: (Id, u64)) -> bool {
    toolbar_routes(ctx).is_some_and(|routes| routes.previews && routes.current.contains(&key))
}

/// Publish the orphans whose floating title bar the tray replaces: only
/// the reachable ones, so a window with no chicklet keeps its bar. With
/// `previews` off the thumbnail cache drops with the same frame.
pub fn publish(ctx: &Context, ids: HashSet<Id>, previews: bool) {
    let frame = frame_of(ctx);
    let keep_previews = previews || toolbar_previews(ctx);
    ctx.data_mut(|d| {
        if !keep_previews {
            d.remove_temp::<Arc<Cache>>(Id::unique("window_tray_cache"));
        } else if let Some(snap) = d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot"))
            && let Some(mut arc) = d.remove_temp::<Arc<Cache>>(Id::unique("window_tray_cache"))
        {
            // closed windows leave the cache on publish too, not only on
            // the next capture of some other floater; a reopened id is a
            // new instance, so its old thumbnail leaves as well
            let live = live_instances(&snap, frame);
            let cache = Arc::make_mut(&mut arc);
            cache.map.retain(|key, _| live.get(&key.0) == Some(&key.1));
            cache.order.retain(|key| live.get(&key.0) == Some(&key.1));
            d.insert_temp(Id::unique("window_tray_cache"), arc);
        }
        d.insert_temp(Id::unique("window_tray_published"), Published { frame, ids, previews });
    });
}

/// Suppress title bars only when the tray drew reachable controls.
pub fn publish_shown(ctx: &Context, entries: &[&Entry], painted: bool, previews: bool) {
    let ids = if painted {
        entries.iter().map(|entry| Id::unique(entry.id.as_str())).collect()
    } else {
        HashSet::new()
    };
    publish(ctx, ids, previews);
}

/// The set the dock last published, while it is still this frame's or
/// the frame before's.
fn published(ctx: &Context) -> Option<Published> {
    let frame = frame_of(ctx);
    ctx.data(|d| d.get_temp::<Published>(Id::unique("window_tray_published")))
        .filter(|p| p.frame + 1 >= frame)
}

/// Are hover previews on, as last published by the dock (or the classic
/// bars, which publish off)?
pub fn previews_enabled(ctx: &Context) -> bool {
    toolbar_previews(ctx) || published(ctx).is_some_and(|p| p.previews)
}

/// Is floater `id` in the set the dock published this frame or the last?
pub fn suppressed(ctx: &Context, id: &str) -> bool {
    let window = Id::unique(id);
    if toolbar_routes(ctx).is_some_and(|routes| {
        routes.buttons.minimize && instance_of(ctx, id).is_some_and(|instance| routes.current.contains(&(window, instance)))
    }) {
        return true;
    }
    let live_bars = toolbar_routes(ctx).is_some();
    published(ctx).is_some_and(|p| (!live_bars || p.frame == frame_of(ctx)) && p.ids.contains(&window))
}

/// One window's last visible frame: the shapes its floater layer drew,
/// exactly as drawn (its own visibility and asset permissions applied),
/// and the rect it filled. Replayed reduced in the preview card.
pub struct Cached {
    pub shapes: Arc<Vec<egui::epaint::ClippedShape>>,
    pub rect: Rect,
}

#[derive(Default, Clone)]
struct Cache {
    map: HashMap<(Id, u64), Arc<Cached>>,
    order: VecDeque<(Id, u64)>,
}

/// Thumbnails kept at most, shapes in one at most, and shapes in all of
/// them at most: a floater with more than the per-window cap keeps its
/// previous thumbnail (or none, and the tooltip stands in). When the whole
/// cache passes its budget the oldest thumbnails leave first, so many open
/// windows never keep an unbounded copy of their frames.
const MAX_PREVIEWS: usize = 32;
const MAX_SHAPES: usize = 8000;
const MAX_TOTAL_SHAPES: usize = 24_000;

/// Bounds nested shapes and mesh geometry as well as top-level shape count.
pub(crate) fn shape_cost(shape: &egui::epaint::Shape) -> usize {
    match shape {
        egui::epaint::Shape::Vec(children) => children.iter().fold(1usize, |total, child| total.saturating_add(shape_cost(child))),
        egui::epaint::Shape::Mesh(mesh) => 1usize.saturating_add(mesh.vertices.len()).saturating_add(mesh.indices.len()),
        _ => 1,
    }
}

pub(crate) fn preview_cost(shapes: &[egui::epaint::ClippedShape]) -> usize {
    shapes
        .iter()
        .fold(0usize, |total, shape| total.saturating_add(shape_cost(&shape.shape)))
}

/// Keep `cache` under `max_previews` entries and `max_shapes` shapes in
/// all of them, dropping the oldest thumbnails first and never the one
/// just stored (`keep`).
fn trim_cache(cache: &mut Cache, keep: &(Id, u64), max_previews: usize, max_shapes: usize) {
    let mut total: usize = cache.map.values().map(|cached| preview_cost(&cached.shapes)).sum();
    while (cache.order.len() > max_previews || total > max_shapes) && cache.order.len() > 1 {
        let old = cache.order.pop_front().expect("over the cap");
        if old == *keep {
            cache.order.push_back(old);
            continue;
        }
        if !cache.order.contains(&old)
            && let Some(dropped) = cache.map.remove(&old)
        {
            total = total.saturating_sub(preview_cost(&dropped.shapes));
        }
    }
}

/// Store floater `id`'s just-drawn layer shapes as its thumbnail. Called
/// from `Floater::show_dyn` while the window is drawn expanded, so the
/// capture costs the hover nothing later. Only published orphans are
/// captured (a claimed window has its dock button and never a preview),
/// and shapes unchanged since the last capture keep the stored copy:
/// compared in place, never cloned twice. Recapture runs at most every
/// sixth frame per window, staggered by id, so many editors never all
/// capture in the same frame: a hover thumbnail does not need every
/// frame. Windows that closed drop out with the next capture of any
/// floater.
pub fn capture(ctx: &Context, id: Id, instance: u64, layer: LayerId, rect: Rect) {
    let reachable =
        toolbar_captures(ctx, (id, instance)) || published(ctx).is_some_and(|published| published.previews && published.ids.contains(&id));
    if !reachable {
        return;
    }
    let frame = frame_of(ctx);
    let key = (id, instance);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hasher);
    if !(frame + hasher.finish()).is_multiple_of(6) {
        return;
    }
    let painter = ctx.layer_painter(layer);
    let mut count = 0usize;
    let mut cost = 0usize;
    painter.for_each_shape(|shape| {
        count += 1;
        cost = cost.saturating_add(shape_cost(&shape.shape));
    });
    if count == 0 || cost > MAX_SHAPES {
        return;
    }
    let prior = ctx
        .data(|d| d.get_temp::<Arc<Cache>>(Id::unique("window_tray_cache")))
        .and_then(|cache| cache.map.get(&key).cloned());
    if let Some(prior) = prior
        && prior.rect == rect
        && prior.shapes.len() == count
    {
        let mut index = 0usize;
        let mut same = true;
        painter.for_each_shape(|cs| {
            if same {
                same = prior.shapes.get(index) == Some(cs);
                index += 1;
            }
        });
        if same && index == count {
            return;
        }
    }
    let mut shapes = Vec::with_capacity(count);
    painter.for_each_shape(|cs| shapes.push(cs.clone()));
    let cached = Arc::new(Cached {
        shapes: Arc::new(shapes),
        rect,
    });
    ctx.data_mut(|d| {
        let mut arc = d
            .remove_temp::<Arc<Cache>>(Id::unique("window_tray_cache"))
            .unwrap_or_else(|| Arc::new(Cache::default()));
        let cache = Arc::make_mut(&mut arc);
        // closed windows and superseded instances leave: only the
        // recorded instances stay
        if let Some(snap) = d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")) {
            let live = live_instances(&snap, frame);
            cache.map.retain(|key, _| live.get(&key.0) == Some(&key.1));
            cache.order.retain(|key| live.get(&key.0) == Some(&key.1));
        }
        if !cache.map.contains_key(&key) {
            cache.order.push_back(key);
        }
        cache.map.insert(key, cached);
        trim_cache(cache, &key, MAX_PREVIEWS, MAX_TOTAL_SHAPES);
        d.insert_temp(Id::unique("window_tray_cache"), arc);
    });
}

/// The cached thumbnail for floater `id` at `instance`, if that window
/// instance was captured expanded.
pub fn preview(ctx: &Context, id: &str, instance: u64) -> Option<Arc<Cached>> {
    let cache = ctx.data(|d| d.get_temp::<Arc<Cache>>(Id::unique("window_tray_cache")))?;
    cache.map.get(&(Id::unique(id), instance)).cloned()
}

/// The chicklet under the pointer and since when, for the hover delay.
#[derive(Clone)]
struct Hover {
    id: Id,
    since: f64,
}

impl Default for Hover {
    fn default() -> Self {
        // `Id` has no default; this one matches no chicklet.
        Hover {
            id: Id::unique("window_tray_hover_none"),
            since: 0.0,
        }
    }
}

/// How long a hover has to rest before its preview: about 400 ms.
const HOVER_DELAY: f64 = 0.4;

/// Note the hovered chicklet (`None` clears) and say whether it has
/// rested long enough for its preview.
pub fn hover_aged(ctx: &Context, hovered: Option<Id>) -> bool {
    hover_aged_at(ctx, Id::unique("window_tray_hover"), hovered)
}

pub fn hover_aged_at(ctx: &Context, timer: Id, hovered: Option<Id>) -> bool {
    let now = ctx.input(|i| i.time);
    match hovered {
        None => {
            ctx.data_mut(|d| {
                d.remove_temp::<Hover>(timer);
            });
            false
        }
        Some(id) => {
            let state = ctx.data(|d| d.get_temp::<Hover>(timer));
            match state {
                Some(state) if state.id == id => now - state.since >= HOVER_DELAY,
                _ => {
                    ctx.data_mut(|d| {
                        d.insert_temp(timer, Hover { id, since: now });
                    });
                    false
                }
            }
        }
    }
}

/// Where a preview card stands for chicklet `anchor` over a window of
/// `win` on `screen`: the card above the chicklet, inside the screen,
/// its thumbnail the window reduced to fit, and the transform that
/// carries the window's shapes onto the thumbnail.
pub struct Layout {
    pub card: Rect,
    pub thumb: Rect,
    pub transform: TSTransform,
}

/// Which side of its anchor a preview card stands on: above it (the
/// bottom and top bars), or beside it, towards the middle of the screen
/// (a side bar's column: `Left` for the right bar, `Right` for the left).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewSide {
    Above,
    Left,
    Right,
}

#[cfg(test)]
pub fn preview_layout(anchor: Rect, win: Rect, screen: Rect) -> Layout {
    preview_layout_side(anchor, win, screen, PreviewSide::Above)
}

fn preview_card_w(screen: Rect) -> f32 {
    const CARD_W: f32 = 232.0;
    const PAD: f32 = 8.0;
    // the card itself narrows on a narrow screen, never spilling past it
    CARD_W.min((screen.width() - PAD * 2.0).max(8.0))
}

/// A card of `card_w` × `card_h` beside/above `anchor` on `side`, inside
/// `screen`: above flips below when the top edge has no room, a side
/// card aligns its top with the anchor and clamps inside the screen.
fn preview_card_rect(anchor: Rect, card_w: f32, card_h: f32, screen: Rect, side: PreviewSide) -> Rect {
    const PAD: f32 = 8.0;
    let max_left = (screen.right() - card_w - PAD).max(screen.left() + PAD);
    let max_top = (screen.bottom() - card_h - PAD).max(screen.top() + PAD);
    let (left, top) = match side {
        PreviewSide::Above => {
            let left = (anchor.center().x - card_w / 2.0).clamp(screen.left() + PAD, max_left);
            let mut top = anchor.top() - card_h - 10.0;
            if top < screen.top() + PAD {
                top = (anchor.bottom() + 10.0).min(max_top).max(screen.top() + PAD);
            }
            (left, top)
        }
        PreviewSide::Left => (
            (anchor.left() - 10.0 - card_w).clamp(screen.left() + PAD, max_left),
            anchor.top().clamp(screen.top() + PAD, max_top),
        ),
        PreviewSide::Right => (
            (anchor.right() + 10.0).clamp(screen.left() + PAD, max_left),
            anchor.top().clamp(screen.top() + PAD, max_top),
        ),
    };
    Rect::from_min_size(Pos2::new(left, top), Vec2::new(card_w, card_h))
}

pub fn preview_layout_side(anchor: Rect, win: Rect, screen: Rect, side: PreviewSide) -> Layout {
    const TITLE_H: f32 = 24.0;
    const PAD: f32 = 8.0;
    const MAX_THUMB_H: f32 = 150.0;
    let card_w = preview_card_w(screen);
    let avail_w = (card_w - PAD * 2.0).max(8.0);
    let scale = (avail_w / win.width().max(1.0)).min(MAX_THUMB_H / win.height().max(1.0));
    let thumb_size = Vec2::new(win.width() * scale, win.height() * scale);
    let card_h = TITLE_H + thumb_size.y + PAD * 2.0 + 4.0;
    let card = preview_card_rect(anchor, card_w, card_h, screen, side);
    let thumb = Rect::from_min_size(
        Pos2::new(card.left() + (card_w - thumb_size.x) / 2.0, card.top() + TITLE_H + 4.0),
        thumb_size,
    );
    let transform = TSTransform::new(thumb.min.to_vec2() - win.min.to_vec2() * scale, scale);
    Layout { card, thumb, transform }
}

/// One card holding every member's preview (`wins`): each member's
/// `Layout.card` is its section of the shared card, stacked top-down.
/// Thumbnails shrink together when the stack would pass the screen.
pub fn previews_layout(anchor: Rect, wins: &[Rect], screen: Rect, side: PreviewSide) -> (Rect, Vec<Layout>) {
    const TITLE_H: f32 = 24.0;
    const PAD: f32 = 8.0;
    const MAX_THUMB_H: f32 = 150.0;
    const SECTION_GAP: f32 = 6.0;
    let card_w = preview_card_w(screen);
    let avail_w = (card_w - PAD * 2.0).max(8.0);
    let mut scales: Vec<f32> = wins
        .iter()
        .map(|win| (avail_w / win.width().max(1.0)).min(MAX_THUMB_H / win.height().max(1.0)))
        .collect();
    let thumbs_h = |scales: &[f32]| -> f32 { wins.iter().zip(scales).map(|(win, s)| win.height() * s).sum() };
    let sections_h = |scales: &[f32]| -> f32 { thumbs_h(scales) + TITLE_H * wins.len() as f32 + 4.0 * wins.len() as f32 };
    let max_card_h = (screen.height() - PAD * 2.0).max(32.0);
    let needed = sections_h(&scales) + PAD * 2.0 + SECTION_GAP * wins.len().saturating_sub(1) as f32;
    if needed > max_card_h && !wins.is_empty() {
        let avail_thumbs =
            (max_card_h - PAD * 2.0 - SECTION_GAP * wins.len().saturating_sub(1) as f32 - (TITLE_H + 4.0) * wins.len() as f32).max(0.0);
        let total = thumbs_h(&scales).max(1.0);
        let factor = (avail_thumbs / total).min(1.0);
        for scale in &mut scales {
            *scale *= factor;
        }
    }
    let card_h = sections_h(&scales) + PAD * 2.0 + SECTION_GAP * wins.len().saturating_sub(1) as f32;
    let card = preview_card_rect(anchor, card_w, card_h, screen, side);
    let mut layouts = Vec::with_capacity(wins.len());
    let mut y = card.top() + PAD;
    for (win, &scale) in wins.iter().zip(&scales) {
        let thumb_size = Vec2::new(win.width() * scale, win.height() * scale);
        let section_h = TITLE_H + thumb_size.y + 4.0;
        let section = Rect::from_min_size(Pos2::new(card.left(), y), Vec2::new(card_w, section_h));
        let thumb = Rect::from_min_size(
            Pos2::new(card.left() + (card_w - thumb_size.x) / 2.0, y + TITLE_H + 4.0),
            thumb_size,
        );
        let transform = TSTransform::new(thumb.min.to_vec2() - win.min.to_vec2() * scale, scale);
        layouts.push(Layout {
            card: section,
            thumb,
            transform,
        });
        y += section_h + SECTION_GAP;
    }
    (card, layouts)
}

/// `title` shortened with a trailing ellipsis so it fits `max_w` under
/// `measure`: a long window title must not run under the preview card's
/// state label at its right end.
pub fn elided(title: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(title) <= max_w {
        return title.to_owned();
    }
    let mut out = String::new();
    for ch in title.chars() {
        let mut next = out.clone();
        next.push(ch);
        next.push('…');
        if measure(&next) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

/// What waits in the overflow slot, if anything does: an unsaved script
/// (dirty) outranks an arrived flash, as on the chicklets themselves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Dirty,
    Attention,
}

pub fn overflow_mark(entries: &[&Entry]) -> Option<Mark> {
    if entries.iter().any(|entry| entry.badge) {
        Some(Mark::Dirty)
    } else if entries.iter().any(|entry| entry.attention) {
        Some(Mark::Attention)
    } else {
        None
    }
}

/// Clicking a chicklet (the task-bar rule): a minimized window expands,
/// the frontmost window minimizes into the tray, and a covered one comes
/// to the front. `toggle_floater` cannot serve: it closes a shown window.
/// A click for one window instance is dropped once that id belongs to
/// another (a replacement window must not take the old one's action).
pub fn click(ctx: &Context, id: &str, instance: u64) {
    if instance_of(ctx, id) != Some(instance) {
        return;
    }
    if super::floater_minimized(ctx, id) {
        super::expand_floater(ctx, id);
    } else if front_floater(ctx).as_deref() == Some(id) {
        super::minimize_floater(ctx, id);
    } else {
        super::bring_floater_front(ctx, id);
    }
}

/// The toolbar commands that toggle a floater directly, from the match in
/// `bars::run_command`: a layout's several ids stand together (the classic
/// and Aurora About Land, both texture-library presentations), and aliases
/// share a window (Friends and People both open People). Keep in step with
/// `run_command`; `bars::tray_tables_match_the_dispatch` runs every command
/// here and fails when the dispatch and this table part ways, and
/// `bars::every_expanding_command_is_listed_in_the_tray_tables` sweeps the
/// other way, so a new arm that expands a window no table lists fails too.
pub const COMMANDS: &[(&str, &[&str])] = &[
    ("conversations", &["conversations"]),
    ("people", &["people"]),
    ("friends", &["people"]),
    ("radar", &["people"]),
    ("block_list", &["people"]),
    ("contact_sets", &["people"]),
    ("inventory", &["inventory"]),
    ("inventory_dual", &["inventory"]),
    ("texture_library", &["texture_library_vertical", "texture_library_horizontal"]),
    ("gestures", &["gestures"]),
    ("appearance", &["appearance"]),
    ("ao", &["ao"]),
    ("worldmap", &["worldmap"]),
    ("regiontracker", &["region_tracker"]),
    ("places", &["places"]),
    ("search", &["search"]),
    ("areasearch", &["area_search"]),
    ("soundexplorer", &["sound_explorer"]),
    ("assetblacklist", &["asset_blacklist"]),
    ("group_titles", &["group_titles"]),
    ("wearable_favorites", &["wearable_favorites"]),
    ("gridstatus", &["grid_status"]),
    ("webbrowser", &["web_browser"]),
    ("avatar", &["avatar_welcome_pack"]),
    ("destinations", &["destinations"]),
    ("voice", &["voice_controls"]),
    ("pose_stand", &["pose_stand"]),
    ("omnifilter", &["omnifilter"]),
    ("conversation_log", &["conversation_log"]),
    ("performance", &["perf"]),
    ("statistics", &["perf"]),
    ("beacons", &["beacons"]),
    ("phototools", &["phototools"]),
    ("quickprefs", &["quickprefs"]),
    ("director", &["director"]),
    ("second_camera", &["second_camera"]),
    ("settings_debug", &["debug_settings"]),
    ("preferences", &["preferences"]),
    ("aboutland", &["about_land", "about_land_aurora"]),
    ("regioninfo", &["region_estate", "region_estate_classic"]),
    ("myenvironments", &["environment_selector"]),
    ("money_tracker", &["money_tracker", "money_tracker_legacy"]),
    ("experiences", &["experiences"]),
    ("avatar_align", &["avatar_align", "avatar_align_mini"]),
];

/// Every command that targets floater `id`, direct or dispatched.
pub fn commands_for(id: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = COMMANDS
        .iter()
        .filter(|(_, ids)| ids.contains(&id))
        .map(|(command, _)| *command)
        .collect();
    out.extend(
        crate::ui::bars::WINDOW_COMMANDS
            .iter()
            .filter_map(|(command, _, target)| match target {
                crate::ui::bars::WindowCommandTarget::Fixed(ids) if ids.contains(&id) => Some(*command),
                _ => None,
            }),
    );
    out
}

/// The command as the bars' catalogue knows it: a menu row's alias maps to
/// the toolbar command it stands for (`catalogue_view::alias`).
pub fn bar_command(command: &str) -> &str {
    crate::ui::toolbar::catalogue_view::alias(command).unwrap_or(command)
}

/// Every command the bars configure, through `bar_command`: the buttons of
/// the four bars, the contents of the drawers placed on them, and the
/// contents of configured floating blocks.
pub fn bar_commands<'a>(settings: &'a crate::ui::toolbar::ToolbarSettings, layout: &'a crate::ui::skin::Layout) -> HashSet<&'a str> {
    let mut commands = HashSet::new();
    for bar in crate::ui::toolbar::Bar::ALL {
        for button in settings.bar(bar, layout) {
            commands.insert(bar_command(&button.command));
            if let Some(drawer) = settings.drawers.get(&button.command) {
                commands.extend(drawer.buttons.iter().map(|button| bar_command(&button.command)));
            }
        }
    }
    for drawer in settings.drawers.values().filter(|drawer| drawer.floating.is_some()) {
        commands.extend(drawer.buttons.iter().map(|button| bar_command(&button.command)));
    }
    commands
}

/// Does any bar's button toggle floater `id`? `claimed` holds the commands
/// configured in the bars, through `bar_command`.
pub fn claimed(id: &str, claimed: &HashSet<&str>) -> bool {
    commands_for(id).iter().any(|command| claimed.contains(command))
}

/// The entries with no button of their own: a compact window keeps its
/// body, a headless surface has no bar to replace, and a claimed window
/// belongs to its button. Borrowed from `entries`, never cloned.
pub fn orphans<'a>(entries: &'a [Entry], in_bars: &HashSet<&str>, agent: uuid::Uuid) -> Vec<&'a Entry> {
    let own_profiles = (!agent.is_nil()
        && crate::ui::bars::WINDOW_COMMANDS
            .iter()
            .any(|(command, _, target)| matches!(target, crate::ui::bars::WindowCommandTarget::OwnProfile) && in_bars.contains(command)))
    .then(|| crate::ui::profile::window_ids(agent));
    let mut out: Vec<&Entry> = entries
        .iter()
        .filter(|e| !e.compact && !e.headless && !claimed(&e.id, in_bars) && !own_profiles.as_ref().is_some_and(|ids| ids.contains(&e.id)))
        .collect();
    // oldest open window first: the instance number rises with each open
    // lifetime, not with the draw order of the frame
    out.sort_by_key(|e| e.instance);
    out
}

/// The user's tray order (window ids), saved with the UI layout.
fn saved_order(ctx: &Context) -> Vec<String> {
    ctx.data_mut(|d| d.get_persisted::<Vec<String>>(Id::unique("window_tray_order")))
        .unwrap_or_default()
}

fn save_order(ctx: &Context, order: Vec<String>) {
    ctx.data_mut(|d| d.insert_persisted(Id::unique("window_tray_order"), order));
}

/// The orphans in the saved order; a window with no saved place yet follows
/// the placed ones in open-time order (oldest first). Without a drag this
/// is the open-time order alone.
pub fn ordered<'a>(ctx: &Context, mut entries: Vec<&'a Entry>) -> Vec<&'a Entry> {
    let saved = saved_order(ctx);
    let place = |id: &str| saved.iter().position(|saved| saved == id).unwrap_or(usize::MAX);
    entries.sort_by_key(|e| (place(&e.id), e.instance));
    entries
}

/// Move window `id` to slot `to` among `entries` (the tray's order this
/// frame) and remember that order with the UI layout.
pub fn reorder(ctx: &Context, entries: &[&Entry], id: &str, to: usize) {
    let mut order: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    let Some(from) = order.iter().position(|entry| entry == id) else {
        return;
    };
    let to = to.min(order.len().saturating_sub(1));
    if from == to {
        return;
    }
    let moved = order.remove(from);
    order.insert(to, moved);
    // windows absent from the tray (a compact-minimized one, a torn-off
    // window) keep their saved place: merge the reordered entries into the
    // saved slots they hold, leaving the other slots where they stand
    let present: HashSet<&str> = order.iter().map(String::as_str).collect();
    let mut next = order.iter();
    let mut merged: Vec<String> = Vec::with_capacity(order.len().max(saved_order(ctx).len()));
    for saved in saved_order(ctx) {
        if present.contains(saved.as_str()) {
            if let Some(id) = next.next() {
                merged.push(id.clone());
            }
        } else {
            merged.push(saved);
        }
    }
    merged.extend(next.cloned());
    save_order(ctx, merged);
}

/// Forget `id`'s saved place when its window closes, so the same window
/// opening again takes its place by open time.
fn forget_place(ctx: &Context, id: &str) {
    ctx.data_mut(|d| {
        if let Some(mut order) = d.get_persisted::<Vec<String>>(Id::unique("window_tray_order"))
            && order.iter().any(|entry| entry == id)
        {
            order.retain(|entry| entry != id);
            d.insert_persisted(Id::unique("window_tray_order"), order);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> Entry {
        Entry {
            id: id.into(),
            title: id.into(),
            minimized: false,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance: 0,
        }
    }

    fn run_frame(ctx: &egui::Context) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
    }

    /// Snapshots of `known` after a frame ends, for the pruning tests.
    fn known(ctx: &egui::Context) -> HashSet<Id> {
        ctx.data(|d| d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")))
            .map(|snap| snap.known.iter().copied().collect())
            .unwrap_or_default()
    }

    #[test]
    fn windows_of_one_kind_share_a_group_in_first_seen_order() {
        let a = entry("script_one");
        let b = entry("notecard_one");
        let c = entry("script_two");
        let d = entry("notecard_two");
        let groups = grouped(vec![&a, &b, &c, &d]);
        let ids: Vec<Vec<&str>> = groups
            .iter()
            .map(|group| group.iter().map(|entry| entry.id.as_str()).collect())
            .collect();
        assert_eq!(ids, vec![vec!["script_one", "script_two"], vec!["notecard_one", "notecard_two"]]);
    }

    #[test]
    fn minimize_all_and_restore_all_skip_replaced_window_instances() {
        let ctx = egui::Context::default();
        let mut one = entry("script_one");
        let mut two = entry("script_two");
        for _ in 0..2 {
            run_frame(&ctx);
        }
        record(&ctx, one.clone());
        record(&ctx, two.clone());
        run_frame(&ctx);
        one.instance = instance_of(&ctx, "script_one").expect("recorded");
        two.instance = instance_of(&ctx, "script_two").expect("recorded");
        minimize_all(&ctx, &[&one, &two]);
        assert!(super::super::floater_minimized(&ctx, "script_one"));
        assert!(super::super::floater_minimized(&ctx, "script_two"));
        one.minimized = true;
        two.minimized = true;
        let entries: Vec<&Entry> = vec![&one, &two];
        restore_all(&ctx, &entries);
        assert!(super::super::floater_expand_pending(&ctx, "script_one"));
        assert!(super::super::floater_expand_pending(&ctx, "script_two"));
        // an old window's instance never touches the window that took its id
        one.instance += 100;
        let stale: Vec<&Entry> = vec![&one];
        super::super::expand_floater(&ctx, "script_two");
        restore_all(&ctx, &stale);
        assert!(super::super::floater_expand_pending(&ctx, "script_one"));
    }

    #[test]
    fn an_outside_viewport_floater_never_records() {
        let ctx = egui::Context::default();
        let outside = ViewportId(Id::unique("outside"));
        let mut output = ctx.run_ui(
            egui::RawInput {
                viewport_id: outside,
                viewports: [
                    (ViewportId::ROOT, egui::ViewportInfo::default()),
                    (outside, egui::ViewportInfo::default()),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            },
            |ui| {
                record(ui.ctx(), entry("one"));
            },
        );
        output.textures_delta.clear();
        run_frame(&ctx);
        assert!(entries(&ctx).is_empty(), "nothing recorded from outside the root viewport");
        assert!(!known(&ctx).contains(&Id::unique("one")));
        // the root viewport records as before
        record(&ctx, entry("one"));
        run_frame(&ctx);
        assert_eq!(entries(&ctx).len(), 1);
    }

    #[test]
    fn known_shrinks_once_a_window_has_been_gone_a_frame() {
        let ctx = egui::Context::default();
        record(&ctx, entry("one"));
        record(&ctx, entry("two"));
        run_frame(&ctx);
        assert!(known(&ctx).contains(&Id::unique("two")));
        // "two" closes: frames pass recording only "one", and once "two"
        // is in neither the frame before nor the current one, `known`
        // drops it (the snapshot's own one-frame grace, as `entries`)
        run_frame(&ctx);
        run_frame(&ctx);
        record(&ctx, entry("one"));
        assert!(!known(&ctx).contains(&Id::unique("two")), "gone from both frames, pruned");
        assert!(known(&ctx).contains(&Id::unique("one")));
    }

    #[test]
    fn a_script_window_is_an_orphan_and_a_claimed_one_is_not() {
        let claimed: HashSet<&str> = ["inventory"].into_iter().collect();
        let entries = vec![
            entry("script_editor_00000000-0000-0000-0000-000000000000_8102"),
            entry("inventory"),
            entry("people"),
        ];
        let orphans = orphans(&entries, &claimed, uuid::Uuid::nil());
        let got: Vec<&str> = orphans.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(got, ["script_editor_00000000-0000-0000-0000-000000000000_8102", "people"]);
    }

    /// The tray lists windows by when they opened, oldest first, not in
    /// the frame's draw order.
    /// A dragged order overrides open time and is kept with the layout;
    /// a window not placed yet follows the placed ones, oldest first, and a
    /// closed window loses its place.
    #[test]
    fn the_saved_tray_order_overrides_open_time_until_a_window_closes() {
        let ctx = egui::Context::default();
        let mut a = entry("a");
        a.instance = 1;
        let mut b = entry("b");
        b.instance = 2;
        let mut c = entry("c");
        c.instance = 3;
        let open = || vec![&a, &b, &c];
        assert_eq!(
            ordered(&ctx, open()).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"],
            "open-time order is the default"
        );
        reorder(&ctx, &open(), "c", 0);
        assert_eq!(
            ordered(&ctx, open()).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b"],
            "the dragged window takes the first slot"
        );
        // an absent window keeps its saved slot while other entries move
        save_order(&ctx, vec!["a".into(), "absent".into(), "b".into(), "c".into()]);
        reorder(&ctx, &open(), "c", 0);
        assert_eq!(saved_order(&ctx), ["c", "absent", "a", "b"]);
        // put the plain order back for the checks below
        save_order(&ctx, vec!["c".into(), "a".into(), "b".into()]);
        // a new window, never placed, follows the placed ones
        let mut d = entry("d");
        d.instance = 4;
        let with_d = vec![&a, &b, &c, &d];
        assert_eq!(
            ordered(&ctx, with_d).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b", "d"]
        );
        // closing a window drops its place
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("c"));
            closed(ui.ctx(), "c");
        });
        out.textures_delta.clear();
        assert_eq!(
            ordered(&ctx, open()).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"],
            "a closed window returns to open-time order when reopened"
        );
    }

    /// The whole preview cache stays under its shape budget: the oldest
    /// thumbnails leave first and the one just stored is never dropped.
    #[test]
    fn preview_geometry_cost_counts_nested_shapes_and_meshes() {
        let mut mesh = egui::epaint::Mesh::default();
        mesh.vertices.resize(100, egui::epaint::Vertex::default());
        mesh.indices.resize(300, 0);
        let shape = egui::epaint::Shape::Vec(vec![egui::epaint::Shape::mesh(mesh)]);
        assert_eq!(shape_cost(&shape), 402);
    }

    #[test]
    fn the_preview_cache_stays_under_its_shape_budget() {
        let shape = || egui::epaint::ClippedShape {
            clip_rect: Rect::NOTHING,
            shape: egui::Shape::Noop,
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        };
        let cached = |n: usize| {
            Arc::new(Cached {
                shapes: Arc::new((0..n).map(|_| shape()).collect()),
                rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(10.0)),
            })
        };
        let key = |n: u64| (Id::unique(format!("w{n}")), n);
        let mut cache = Cache::default();
        for n in 1..=4u64 {
            cache.order.push_back(key(n));
            cache.map.insert(key(n), cached(1000));
        }
        let keep = key(4);
        trim_cache(&mut cache, &keep, 32, 2500);
        assert!(cache.map.contains_key(&keep), "the newest thumbnail stays");
        assert!(!cache.map.contains_key(&key(1)), "the oldest thumbnail left");
        let total: usize = cache.map.values().map(|c| c.shapes.len()).sum();
        assert!(total <= 2500, "total shapes under budget: {total}");
        // a single thumbnail over the budget is kept: never drop what was just stored
        let mut one = Cache::default();
        one.order.push_back(keep);
        one.map.insert(keep, cached(1000));
        trim_cache(&mut one, &keep, 32, 100);
        assert!(one.map.contains_key(&keep));
    }

    #[test]
    fn orphans_are_ordered_by_open_time() {
        let mut first = entry("profile-1");
        first.instance = 1;
        let mut second = entry("notecard-2");
        second.instance = 2;
        let mut third = entry("im-3");
        third.instance = 3;
        let entries = vec![third, second, first];
        let got: Vec<&str> = orphans(&entries, &HashSet::new(), uuid::Uuid::nil())
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(got, ["profile-1", "notecard-2", "im-3"]);
    }

    #[test]
    fn a_compact_or_headless_window_stays_out_of_the_tray() {
        let mut compact = entry("perf");
        compact.compact = true;
        let mut headless = entry("ao_mini");
        headless.headless = true;
        assert!(orphans(&[compact, headless], &HashSet::new(), uuid::Uuid::nil()).is_empty());
    }

    #[test]
    fn aliases_and_layouts_share_their_windows_command() {
        assert_eq!(commands_for("people"), ["people", "friends", "radar", "block_list", "contact_sets"]);
        assert_eq!(commands_for("perf"), ["performance", "statistics"]);
        assert_eq!(commands_for("about_land_aurora"), ["aboutland"]);
        assert_eq!(commands_for("texture_library_horizontal"), ["texture_library"]);
        assert_eq!(commands_for("money_tracker_legacy"), ["money_tracker"]);
        assert!(commands_for("script_inventory").is_empty());
        // claimed through any one of the commands that target it
        let friends: HashSet<&str> = ["friends"].into_iter().collect();
        assert!(claimed("people", &friends));
        let graphics: HashSet<&str> = ["graphics_preferences"].into_iter().collect();
        assert!(claimed("preferences", &graphics));
        let market: HashSet<&str> = ["marketplacelistings"].into_iter().collect();
        assert!(claimed("marketplace_listings", &market));
    }

    /// The dispatched buttons whose windows the app opens from the
    /// returned action claim their windows too, poser first (both of its
    /// layouts), or a configured button would duplicate its window on
    /// the tray.
    #[test]
    fn closing_a_torn_off_window_forgets_its_place_even_after_its_lifetime_expired() {
        let ctx = egui::Context::default();
        save_order(&ctx, vec!["torn".into(), "other".into()]);
        run_frame(&ctx);
        // time passes with other windows recording: "torn" never recorded
        for _ in 0..3 {
            record(&ctx, entry("other"));
            run_frame(&ctx);
        }
        closed(&ctx, "torn");
        assert_eq!(saved_order(&ctx), ["other"]);
    }

    #[test]
    fn dispatched_windows_are_claimed_by_their_commands() {
        for (command, id) in [
            ("poser", "poser"),
            ("poser", "poser-compact"),
            ("buy_currency", "buy_currency"),
            ("blender_live", "blender_live"),
            ("import_advanced", "asset_imports_v8"),
            ("import_settings", "asset_imports_v8"),
            ("movement_enhancer", "ao"),
            ("ik_edit", "ik-edit"),
            ("ik_edit", "animation-editor"),
        ] {
            assert!(commands_for(id).contains(&command), "{id} should be claimed by {command}");
            let named: HashSet<&str> = [command].into_iter().collect();
            assert!(claimed(id, &named), "{id} claimed with {command} configured");
            assert!(
                orphans(&[entry(id)], &named, uuid::Uuid::nil()).is_empty(),
                "{id} stays out of the tray"
            );
        }
    }

    #[test]
    fn a_menu_row_alias_claims_the_window_its_command_toggles() {
        let commands: HashSet<&str> = [bar_command("menu:common-contents/common-inventory")].into_iter().collect();
        assert!(claimed("inventory", &commands));
        assert!(orphans(&[entry("inventory")], &commands, uuid::Uuid::nil()).is_empty());
    }

    #[test]
    fn drawer_and_floating_block_buttons_claim_their_windows() {
        use crate::ui::skin::{Layout, ToolButton};
        use crate::ui::toolbar::{ToolbarSettings, drawers};
        let button = |command: &str| ToolButton {
            icon: String::new(),
            command: command.into(),
            tooltip: String::new(),
        };
        let mut settings = ToolbarSettings {
            buttons: Some(Vec::new()),
            ..ToolbarSettings::default()
        };
        let drawer = "drawer:test";
        settings.buttons = Some(vec![button(drawer)]);
        settings.drawers.insert(
            drawer.into(),
            drawers::Drawer {
                buttons: vec![button("inventory")],
                ..drawers::Drawer::default()
            },
        );
        let floating = "drawer:floating";
        settings.drawers.insert(
            floating.into(),
            drawers::Drawer {
                buttons: vec![button("people")],
                floating: Some(drawers::Floating::default()),
                ..drawers::Drawer::default()
            },
        );
        let layout = Layout::default();
        let claimed = bar_commands(&settings, &layout);
        assert!(claimed.contains("inventory"), "a placed drawer's button claims its window");
        assert!(claimed.contains("people"), "a floating block's button claims its window");
        let entries = vec![entry("inventory"), entry("people"), entry("script_inventory")];
        let orphans = orphans(&entries, &claimed, uuid::Uuid::nil());
        let got: Vec<&str> = orphans.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(got, ["script_inventory"]);
    }

    #[test]
    fn toolbar_routes_only_suppress_for_a_live_control_and_window_instance() {
        let ctx = Context::default();
        let agent = uuid::Uuid::from_u128(1);
        let own = format!("profile-card-{agent}");
        let other = format!("profile-card-{}", uuid::Uuid::from_u128(2));
        record(&ctx, entry(&own));
        record(&ctx, entry(&other));
        run_frame(&ctx);
        begin_toolbar(&ctx, agent, true, true);
        let buttons = toolbar_buttons(&ctx).unwrap();
        let targets = buttons.entries_for("picks");
        assert_eq!(targets.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), [own.as_str()]);
        register_toolbar(&ctx, Id::unique("picks_button"), Rect::ZERO, &targets, None, false);
        assert!(suppressed(&ctx, &own));
        assert!(!suppressed(&ctx, &other));
        closed(&ctx, &own);
        record(&ctx, entry(&own));
        assert!(!suppressed(&ctx, &own), "the old button cannot suppress a replacement instance");
        run_frame(&ctx);
        begin_toolbar(&ctx, agent, false, true);
        let buttons = toolbar_buttons(&ctx).unwrap();
        register_toolbar(
            &ctx,
            Id::unique("picks_button"),
            Rect::ZERO,
            &buttons.entries_for("picks"),
            None,
            false,
        );
        assert!(!suppressed(&ctx, &own), "previews work independently of toolbar minimization");
    }

    #[test]
    fn profile_and_picks_only_claim_the_signed_in_residents_profiles() {
        let agent = uuid::Uuid::from_u128(1);
        let other = uuid::Uuid::from_u128(2);
        let entries = [
            entry(&format!("profile-{agent}")),
            entry(&format!("profile-card-{agent}")),
            entry(&format!("profile-{other}")),
            entry(&format!("profile-card-{other}")),
            entry(&format!("profile-photo-{agent}")),
        ];
        for command in ["profile", "picks"] {
            let commands = HashSet::from([command]);
            assert_eq!(orphans(&entries, &commands, agent), entries[2..].iter().collect::<Vec<_>>());
            assert_eq!(orphans(&entries, &commands, uuid::Uuid::nil()).len(), entries.len());
        }
        assert_eq!(orphans(&entries, &HashSet::new(), agent).len(), entries.len());
    }

    #[test]
    fn the_snapshot_keeps_the_last_completed_frame_and_forgets_a_gap() {
        let ctx = egui::Context::default();
        record(&ctx, entry("one"));
        assert!(entries(&ctx).is_empty(), "the frame in progress is not the dock's yet");
        run_frame(&ctx);
        let done = entries(&ctx);
        let got: Vec<&str> = done.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(got, ["one"], "the completed frame, before the new frame's windows");
        run_frame(&ctx);
        assert!(entries(&ctx).is_empty(), "a frame with no floaters: the last window closed");
        record(&ctx, entry("two"));
        assert!(entries(&ctx).is_empty(), "the gap frame stays empty behind the new records");
        run_frame(&ctx);
        let done = entries(&ctx);
        let got: Vec<&str> = done.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(got, ["two"]);
    }

    #[test]
    fn a_preview_card_stays_on_screen_at_the_right_edge() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let win = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        // the rightmost chicklet: the card above it, kept inside
        let anchor = Rect::from_min_size(Pos2::new(760.0, 550.0), Vec2::new(34.0, 34.0));
        let layout = preview_layout(anchor, win, screen);
        assert!(layout.card.right() <= screen.right() - 8.0, "{:?}", layout.card);
        assert!(layout.card.left() >= screen.left() + 8.0);
        assert_eq!(layout.card.bottom(), anchor.top() - 10.0);
        // the height cap binds first (150 of 300), so the width follows at 200
        assert!((layout.thumb.width() - 200.0).abs() < 0.5, "{}", layout.thumb.width());
        // the transform carries the window's corners onto the thumbnail's
        let ts = layout.transform;
        assert_eq!(ts * win.min, layout.thumb.min);
        assert!((ts * win.max).x - layout.thumb.max.x < 0.5);
        // a tall window is bound by the thumbnail's height instead
        let tall = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 1000.0));
        let layout = preview_layout(anchor, tall, screen);
        assert!((layout.thumb.height() - 150.0).abs() < 0.5, "{}", layout.thumb.height());
        assert!(layout.thumb.width() < 216.0);
    }

    #[test]
    fn a_preview_card_narrows_to_a_narrow_screen_and_long_titles_elide() {
        // a screen narrower than the card: the card itself shrinks inside
        let screen = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(180.0, 400.0));
        let win = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        let anchor = Rect::from_min_size(Pos2::new(246.0, 400.0), Vec2::new(34.0, 34.0));
        let layout = preview_layout(anchor, win, screen);
        assert!(layout.card.left() >= screen.left(), "{:?}", layout.card);
        assert!(layout.card.right() <= screen.right(), "{:?}", layout.card);
        assert!(layout.thumb.width() <= layout.card.width() - 16.0 + 0.5, "{:?}", layout.thumb);
        assert!(layout.card.width() < 232.0, "narrowed from the full card width");

        // ten points a character: four letters and the ellipsis fit in 55
        let measure = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(elided("short", 55.0, measure), "short");
        assert_eq!(elided("abcdefghij", 55.0, measure), "abcd…");
        assert_eq!(elided("", 55.0, measure), "");
    }

    /// A side bar's preview stands beside its column, towards the middle
    /// of the screen, not over the top of its chicklet.
    #[test]
    fn a_side_preview_stands_beside_its_column() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let win = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
        // right bar: the card to the chicklet's left, tops aligned
        let anchor = Rect::from_min_size(Pos2::new(758.0, 200.0), Vec2::new(34.0, 34.0));
        let layout = preview_layout_side(anchor, win, screen, PreviewSide::Left);
        assert_eq!(layout.card.right(), anchor.left() - 10.0);
        assert_eq!(layout.card.top(), anchor.top());
        // left bar: the card to the chicklet's right
        let anchor = Rect::from_min_size(Pos2::new(8.0, 200.0), Vec2::new(34.0, 34.0));
        let layout = preview_layout_side(anchor, win, screen, PreviewSide::Right);
        assert_eq!(layout.card.left(), anchor.right() + 10.0);
        assert_eq!(layout.card.top(), anchor.top());
        // a side card near the bottom clamps inside the screen
        let anchor = Rect::from_min_size(Pos2::new(758.0, 560.0), Vec2::new(34.0, 34.0));
        let layout = preview_layout_side(anchor, win, screen, PreviewSide::Left);
        assert!(layout.card.bottom() <= screen.bottom() - 8.0, "{:?}", layout.card);
    }

    /// A combined chicklet's card stacks every member's preview inside
    /// one card on the screen, shrinking the thumbnails to fit.
    #[test]
    fn previews_layout_stacks_every_member_on_screen() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 900.0));
        let wins: Vec<Rect> = (0..3)
            .map(|i| Rect::from_min_size(Pos2::new(100.0 + 50.0 * i as f32, 100.0), Vec2::new(400.0, 300.0)))
            .collect();
        let anchor = Rect::from_min_size(Pos2::new(400.0, 820.0), Vec2::new(34.0, 34.0));
        let (card, layouts) = previews_layout(anchor, &wins, screen, PreviewSide::Above);
        assert_eq!(layouts.len(), 3);
        assert!(screen.contains_rect(card), "{card:?}");
        assert_eq!(card.bottom(), anchor.top() - 10.0);
        // sections stack inside the card, no overlap
        for pair in layouts.windows(2) {
            assert!(pair[1].card.top() >= pair[0].card.bottom());
        }
        for (layout, win) in layouts.iter().zip(&wins) {
            assert!(card.contains_rect(layout.thumb), "{:?} in {:?}", layout.thumb, card);
            assert_eq!(layout.transform * win.min, layout.thumb.min);
        }
        // many members: thumbnails shrink so the card still fits
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let anchor = Rect::from_min_size(Pos2::new(400.0, 550.0), Vec2::new(34.0, 34.0));
        let many: Vec<Rect> = (0..12).map(|_| Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).collect();
        let (card, layouts) = previews_layout(anchor, &many, screen, PreviewSide::Above);
        assert!(card.height() <= screen.height() - 16.0 + 0.5, "{card:?}");
        assert_eq!(layouts.len(), 12);
        assert!(layouts.iter().all(|layout| card.contains_rect(layout.thumb)));
    }

    #[test]
    fn the_overflow_mark_prefers_dirty_over_attention() {
        let mut dirty = entry("dirty");
        dirty.badge = true;
        let mut flash = entry("flash");
        flash.attention = true;
        let plain = entry("plain");
        assert_eq!(overflow_mark(&[&plain]), None);
        assert_eq!(overflow_mark(&[&plain, &flash]), Some(Mark::Attention));
        assert_eq!(overflow_mark(&[&flash, &dirty]), Some(Mark::Dirty));
    }

    #[test]
    fn a_fresh_publish_suppresses_and_a_stale_one_does_not() {
        let ctx = egui::Context::default();
        assert!(!suppressed(&ctx, "one"));
        publish(&ctx, [Id::unique("one")].into_iter().collect(), true);
        assert!(suppressed(&ctx, "one"));
        assert!(!suppressed(&ctx, "two"));
        assert!(previews_enabled(&ctx));
        publish(&ctx, HashSet::new(), false);
        assert!(!suppressed(&ctx, "one"), "an empty publish lifts every bar at once");
        assert!(!previews_enabled(&ctx));
    }

    /// Capture serves only published orphans, keeps the stored copy while
    /// a window's shapes stand unchanged, and drops with previews off.
    #[test]
    fn capture_keeps_only_published_orphans_and_skips_unchanged_shapes() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let frame = |published_one: bool, capture_id: &str, shifted: bool| {
            let mut instance = 0;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))),
                    ..Default::default()
                },
                |ui| {
                    instance = record(ui.ctx(), entry(capture_id));
                    let ids: HashSet<Id> = if published_one {
                        [Id::unique("one")].into_iter().collect()
                    } else {
                        HashSet::new()
                    };
                    publish(ui.ctx(), ids, true);
                    let layer = LayerId::new(egui::Order::Middle, Id::unique(capture_id));
                    let painter = ui.ctx().layer_painter(layer);
                    let center = if shifted { Pos2::new(60.0, 40.0) } else { Pos2::new(50.0, 40.0) };
                    painter.circle_filled(center, 10.0, egui::Color32::WHITE);
                    capture(ui.ctx(), Id::unique(capture_id), instance, layer, rect);
                },
            );
            out.textures_delta.clear();
            instance
        };
        // capture runs at most every sixth frame, so run until one lands
        let mut one = 0;
        for _ in 0..8 {
            one = frame(true, "one", false);
            if preview(&ctx, "one", one).is_some() {
                break;
            }
        }
        let first = preview(&ctx, "one", one).expect("a published orphan is captured");
        // the same shapes again: the stored copy stands (no second clone)
        for _ in 0..8 {
            one = frame(true, "one", false);
        }
        let again = preview(&ctx, "one", one).expect("still captured");
        assert!(Arc::ptr_eq(&first, &again), "unchanged shapes keep the stored thumbnail");
        // changed shapes recapture, on the next due frame at the latest
        for _ in 0..8 {
            one = frame(true, "one", true);
            if preview(&ctx, "one", one).is_some_and(|now| !Arc::ptr_eq(&first, &now)) {
                break;
            }
        }
        let changed = preview(&ctx, "one", one).expect("recaptured");
        assert!(!Arc::ptr_eq(&first, &changed), "changed shapes replace the thumbnail");
        // an unpublished window is never captured, previews on or not
        let two = frame(false, "two", false);
        assert!(preview(&ctx, "two", two).is_none(), "only published orphans are captured");
        // previews off drops the whole cache
        publish(&ctx, HashSet::new(), false);
        assert!(preview(&ctx, "one", one).is_none(), "previews off drops cached thumbnails");
    }

    /// A thumbnail belongs to the window instance that produced it: when a
    /// floater id closes and later opens again (perhaps minimized, so it
    /// never captures), the earlier window's content is never shown.
    #[test]
    fn a_preview_never_serves_a_later_window_with_the_same_id() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let mut old = 0;
        for _ in 0..8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                old = record(ui.ctx(), entry("one"));
                publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
                let layer = LayerId::new(egui::Order::Middle, Id::unique("one"));
                ui.ctx()
                    .layer_painter(layer)
                    .circle_filled(Pos2::new(50.0, 40.0), 10.0, egui::Color32::WHITE);
                capture(ui.ctx(), Id::unique("one"), old, layer, rect);
            });
            out.textures_delta.clear();
            if preview(&ctx, "one", old).is_some() {
                break;
            }
        }
        assert!(preview(&ctx, "one", old).is_some(), "the first window is captured");
        // a frame with no floaters: the window closed
        run_frame(&ctx);
        let mut new = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            new = record(ui.ctx(), entry("one"));
            publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
        });
        out.textures_delta.clear();
        assert_ne!(new, old, "reopening the id starts a new instance");
        assert!(
            preview(&ctx, "one", new).is_none(),
            "the old thumbnail does not serve the new window"
        );
        assert!(preview(&ctx, "one", old).is_none(), "the old instance's thumbnail is pruned");
    }

    /// Closing a window and reopening the same id the next frame starts a
    /// new instance, so the closed window's thumbnail never serves it.
    #[test]
    fn closing_a_window_and_reopening_it_next_frame_starts_a_new_instance() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let mut first = 0;
        for _ in 0..8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                first = record(ui.ctx(), entry("one"));
                publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
                let layer = LayerId::new(egui::Order::Middle, Id::unique("one"));
                ui.ctx()
                    .layer_painter(layer)
                    .circle_filled(Pos2::new(50.0, 40.0), 10.0, egui::Color32::WHITE);
                capture(ui.ctx(), Id::unique("one"), first, layer, rect);
            });
            out.textures_delta.clear();
            if preview(&ctx, "one", first).is_some() {
                break;
            }
        }
        assert!(preview(&ctx, "one", first).is_some(), "the first window is captured");
        // the window closes after it was recorded this frame
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("one"));
            closed(ui.ctx(), "one");
        });
        out.textures_delta.clear();
        // the same id opens again the next frame, minimized so it never captures
        let mut second = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut reopened = entry("one");
            reopened.minimized = true;
            second = record(ui.ctx(), reopened);
            publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
        });
        out.textures_delta.clear();
        assert_ne!(second, first, "reopening the id the next frame starts a new instance");
        assert!(
            preview(&ctx, "one", second).is_none(),
            "the closed window's thumbnail never serves the new one"
        );
        assert!(preview(&ctx, "one", first).is_none(), "the closed window's thumbnail is pruned");
    }

    /// Hiding the interface skips recording, but not closing: the window
    /// keeps its instance and its thumbnail when the interface comes back.
    #[test]
    fn hiding_the_interface_keeps_a_window_instance_and_preview() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let mut instance = 0;
        for _ in 0..8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                instance = record(ui.ctx(), entry("one"));
                publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
                let layer = LayerId::new(egui::Order::Middle, Id::unique("one"));
                ui.ctx()
                    .layer_painter(layer)
                    .circle_filled(Pos2::new(50.0, 40.0), 10.0, egui::Color32::WHITE);
                capture(ui.ctx(), Id::unique("one"), instance, layer, rect);
            });
            out.textures_delta.clear();
            if preview(&ctx, "one", instance).is_some() {
                break;
            }
        }
        assert!(preview(&ctx, "one", instance).is_some(), "the window is captured");
        // the interface is hidden for a few frames: only keep_open runs
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                keep_open(ui.ctx(), "one");
            });
            out.textures_delta.clear();
        }
        // the interface is back: the same window records again
        let mut again = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            again = record(ui.ctx(), entry("one"));
            publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
        });
        out.textures_delta.clear();
        assert_eq!(again, instance, "a hidden window keeps its instance");
        assert!(preview(&ctx, "one", instance).is_some(), "a hidden window keeps its thumbnail");
    }

    /// A snapshot that stopped advancing (the last floater closed without
    /// a close call) keeps no preview cached when the dock publishes.
    #[test]
    fn an_expired_snapshot_keeps_no_preview_cached() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let mut instance = 0;
        for _ in 0..8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                instance = record(ui.ctx(), entry("one"));
                publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
                let layer = LayerId::new(egui::Order::Middle, Id::unique("one"));
                ui.ctx()
                    .layer_painter(layer)
                    .circle_filled(Pos2::new(50.0, 40.0), 10.0, egui::Color32::WHITE);
                capture(ui.ctx(), Id::unique("one"), instance, layer, rect);
            });
            out.textures_delta.clear();
            if preview(&ctx, "one", instance).is_some() {
                break;
            }
        }
        assert!(preview(&ctx, "one", instance).is_some(), "the window is captured");
        // no floater records for several frames: the snapshot goes stale
        run_frame(&ctx);
        run_frame(&ctx);
        run_frame(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            publish(ui.ctx(), HashSet::new(), true);
        });
        out.textures_delta.clear();
        assert!(
            preview(&ctx, "one", instance).is_none(),
            "an expired snapshot keeps no preview cached"
        );
    }

    /// A lifetime not seen for two frames is pruned on rollover, so
    /// abandoned entries do not pile up in the open map.
    #[test]
    fn expired_lifetimes_are_pruned_on_rollover() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("one"));
        });
        out.textures_delta.clear();
        run_frame(&ctx);
        run_frame(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("two"));
            let snap = ui
                .ctx()
                .data(|d| d.get_temp::<Snapshot>(Id::unique("window_tray_snapshot")))
                .expect("snapshot kept");
            assert!(!snap.open.contains_key(&Id::unique("one")), "the expired lifetime is pruned");
            assert!(snap.open.contains_key(&Id::unique("two")));
        });
        out.textures_delta.clear();
    }

    /// While the interface is not drawn (interface off, photo view), every
    /// open window keeps its instance and thumbnail.
    #[test]
    fn holding_open_windows_keeps_instances_without_drawing() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
        let mut instance = 0;
        for _ in 0..8 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                instance = record(ui.ctx(), entry("one"));
                publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
                let layer = LayerId::new(egui::Order::Middle, Id::unique("one"));
                ui.ctx()
                    .layer_painter(layer)
                    .circle_filled(Pos2::new(50.0, 40.0), 10.0, egui::Color32::WHITE);
                capture(ui.ctx(), Id::unique("one"), instance, layer, rect);
            });
            out.textures_delta.clear();
            if preview(&ctx, "one", instance).is_some() {
                break;
            }
        }
        assert!(preview(&ctx, "one", instance).is_some(), "the window is captured");
        for _ in 0..4 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                keep_all_open(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let mut again = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let listed = entries(ui.ctx());
            assert_eq!(
                listed.len(),
                1,
                "the last recorded window is still the dock's on the first resumed frame"
            );
            assert_eq!(listed[0].id, "one");
            again = record(ui.ctx(), entry("one"));
            publish(ui.ctx(), [Id::unique("one")].into_iter().collect(), true);
        });
        out.textures_delta.clear();
        assert_eq!(again, instance, "a window not drawn keeps its instance");
        assert!(preview(&ctx, "one", instance).is_some(), "a window not drawn keeps its thumbnail");
    }

    /// A photo-mode frame records only its own floaters; holding open
    /// after it must not replace the dock's list with those.
    #[test]
    fn holding_open_windows_after_a_photo_frame_keeps_the_dock_list() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("one"));
        });
        out.textures_delta.clear();
        // photo mode: only the photo floater records, then keep_all_open
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            record(ui.ctx(), entry("photo"));
            keep_all_open(ui.ctx());
        });
        out.textures_delta.clear();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                keep_all_open(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let listed = entries(ui.ctx());
            assert!(
                listed.iter().any(|e| e.id == "one"),
                "the orphan stays in the dock's list after a held photo frame"
            );
            assert!(
                !listed.iter().any(|e| e.id == "photo"),
                "the photo-mode floater is not the dock's list"
            );
        });
        out.textures_delta.clear();
    }

    /// A tray expand or minimize for one window instance never reaches a
    /// replacement that later uses the same id.
    #[test]
    fn tray_actions_of_one_instance_do_not_reach_a_replacement() {
        let ctx = egui::Context::default();
        let mut old = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            old = record(ui.ctx(), entry("one"));
            closed(ui.ctx(), "one");
        });
        out.textures_delta.clear();
        let mut new = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            new = record(ui.ctx(), entry("one"));
            assert_ne!(new, old);
            crate::ui::widgets::minimize_floater(ui.ctx(), "one");
            crate::ui::widgets::bring_floater_front_of(ui.ctx(), "one", old);
            crate::ui::widgets::minimize_floater_of(ui.ctx(), "one", old);
            assert!(
                !crate::ui::widgets::floater_expand_asked(ui.ctx(), "one"),
                "the replacement does not expand for the old window"
            );
            assert!(
                crate::ui::widgets::floater_minimized(ui.ctx(), "one"),
                "the replacement does not minimize for the old window"
            );
            crate::ui::widgets::bring_floater_front_of(ui.ctx(), "one", new);
            assert!(
                crate::ui::widgets::floater_expand_asked(ui.ctx(), "one"),
                "the current instance answers its own action"
            );
        });
        out.textures_delta.clear();
    }

    /// A close asked of one window instance never reaches a replacement
    /// that later uses the same id.
    #[test]
    fn a_close_asked_of_one_instance_does_not_reach_a_replacement() {
        let ctx = egui::Context::default();
        let mut old = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            old = record(ui.ctx(), entry("one"));
            crate::ui::widgets::close_floater_of(ui.ctx(), "one", old);
            closed(ui.ctx(), "one");
        });
        out.textures_delta.clear();
        let mut new = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            new = record(ui.ctx(), entry("one"));
            assert_ne!(new, old);
            assert!(
                !crate::ui::widgets::close_asked(ui.ctx(), "one"),
                "the replacement does not answer the old window's close"
            );
        });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::widgets::close_floater_of(ui.ctx(), "one", new);
            assert!(
                crate::ui::widgets::close_asked(ui.ctx(), "one"),
                "the current instance answers its own close"
            );
        });
        out.textures_delta.clear();
    }
}

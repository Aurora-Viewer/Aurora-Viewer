//! Live profile viewer (Dev Toolbox P8): the profile timeline's
//! retained slices drawn as they are measured — main laps and parts,
//! render phases, GPU spans, steps, and aggregated totals on their
//! lanes, laid with the exporter's own queued layout
//! (`profile_trace::Recorder::live_trace`).
//!
//! The viewport has three independent ideas the old Live toggle
//! folded into one: the shown **span** (zoom changes only this),
//! whether the view **follows** the newest slices (pinned to the
//! snapshot's end), and the **source** (the live ring or a loaded
//! file). Zooming while following stays following at the new span;
//! panning detaches and freezes the snapshot, and the footer's
//! Jump-to-latest button (or Fit/Home) reattaches; the footer's
//! Pause button (or Space) pauses where it stands. Clicking a slice
//! selects it (its line stays in the footer); double-clicking zooms
//! to its frame. While following, the window refetches a trailing
//! snapshot at most four times a second, focused or not, and only
//! when the recording's cheap version moved: the samples are
//! cloned here and laid on a worker
//! thread, so an idle recording pays a counter read and the frame
//! thread never lays slices it would throw away. The plot's slices
//! are painted as one mesh per lane, not thousands of filled rects,
//! and the meshes, labels, and picking rects are cached between
//! draws until the snapshot, view, or size moves — because this
//! viewer is drawn inside the very `u_perf` segment it measures,
//! keeping its own cost down keeps the numbers honest. The window
//! normally runs in its own process instead — this same exe
//! re-execed with `--profile-viewer-serve`, its own OS window, egui
//! context and GPU surface (the crash-recovery window's CPU
//! painter as fallback) — fed by
//! the frame thread over a pipe (a snapshot per fetch, laid by a
//! worker thread there), so opening it charges the frame loop only
//! the sample clone of each fetch. (A thread in this process
//! cannot host it: winit allows one event loop per process, and
//! the viewer owns it.) macOS (windows belong to the main thread
//! there) and capture runs keep the in-viewer floater.
//! Rows grow or shrink to fill the plot height, and a slice narrower
//! than a pixel still draws one pixel wide, so no packed row reads
//! as missing. The sidebar (collapsible) lists the viewer's own
//! saved traces in the logs' profiles folder (dropping a trace file
//! on the window opens it too) and loads one on a background thread,
//! so a large file never stalls a frame. The shown window exports
//! as SVG from the footer. The aggregated flame graph mode is a
//! later step on the same layout.

use crate::frame_profile::{FrameProfile, Lap, Part};
use crate::profile_trace::{LaidEvent, LiveData, LiveTrace, LiveVersion};
use crate::theme::{Palette, Theme};
use crate::ui::widgets::{ActionKind, Floater};
use egui::{Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, pos2, vec2};
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::fmt;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

pub const WINDOW: &str = "profile-viewer";

/// Lanes shown, in order: (trace track id, lane label as named in the
/// trace file).
const LANES: [(u32, &str); 5] = [
    (1, "main"),
    (2, "aurora-render"),
    (3, "GPU"),
    (4, "main steps"),
    (18, "aggregated totals"),
];
/// Row height limits when the packed rows are sized to the plot's
/// available height: rows shrink to fit a short window (so the last
/// lane is never clipped away) and grow into a tall one.
const ROW_H_MIN: f32 = 7.0;
const ROW_H_MAX: f32 = 32.0;
const LANE_GAP: f32 = 7.0;
const LABEL_W: f32 = 118.0;
const AXIS_H: f32 = 18.0;
/// The span shown when the window opens (µs).
const DEFAULT_SPAN_US: u64 = 2_000_000;
/// The widest span a following view may reach (µs): the recording
/// ring's own retention, beyond which there is nothing to show.
const MAX_SPAN_US: u64 = 20_000_000;
/// Refetch pace while live, focused or not: a snapshot paints the
/// ring's laid slices, which nobody rebuilds every frame — and
/// the timeline is often watched at a glance from the corner of
/// the eye while the window is unfocused, so it never drops to a
/// slower pace for that (the version check keeps an idle
/// recording at a counter read either way).
const REFRESH: Duration = Duration::from_millis(250);
/// The sidebar column's width (AO's board has the same fixed bar).
const SIDEBAR_W: f32 = 208.0;

fn lane_index(lane: u32) -> Option<usize> {
    LANES.iter().position(|&(id, _)| id == lane)
}

/// Assign each slice a row within its lane by interval partitioning:
/// in start order (stable, so a parent still precedes the parts
/// nested in it at the same start), a slice takes the first row
/// whose last slice ended at or before its start (its frame strip,
/// laps, parts, and nested parts stack exactly like the trace lanes
/// they come from). Returns the row per event and the row count per
/// lane, in [`LANES`] order.
fn pack_rows(events: &[LaidEvent], cancelled: Option<&AtomicBool>) -> Result<(Vec<usize>, [usize; LANES.len()]), String> {
    let mut rows = vec![0usize; events.len()];
    let mut lane_rows = [0usize; LANES.len()];
    let mut occupied = BinaryHeap::<Reverse<(u64, usize)>>::new();
    let mut free = BinaryHeap::<Reverse<usize>>::new();
    // the sort keys made once: a key closure recomputed the lane
    // lookup on every comparison of the sort
    let mut order: Vec<(u8, u64, usize)> = events
        .iter()
        .enumerate()
        .map(|(i, ev)| (lane_index(ev.lane).map_or(u8::MAX, |lane| lane as u8), ev.start_us, i))
        .collect();
    order.sort_unstable();
    let mut previous_lane = usize::MAX;
    for (offset, (lane, start, i)) in order.into_iter().enumerate() {
        if offset % 4096 == 0 {
            check_load_cancelled(cancelled)?;
        }
        let lane = usize::from(lane);
        let dur = events[i].dur_us;
        if lane >= LANES.len() || dur == 0 {
            continue;
        }
        if previous_lane != lane {
            previous_lane = lane;
            occupied.clear();
            free.clear();
        }
        while let Some(&Reverse((end, row))) = occupied.peek() {
            if end > start {
                break;
            }
            occupied.pop();
            free.push(Reverse(row));
        }
        let row = free.pop().map_or_else(
            || {
                let row = lane_rows[lane];
                lane_rows[lane] += 1;
                row
            },
            |Reverse(row)| row,
        );
        occupied.push(Reverse((start + dur, row)));
        rows[i] = row;
    }
    Ok((rows, lane_rows))
}

/// Smallest span a zoom may reach (µs).
const MIN_SPAN_US: u64 = 5_000;

/// The row height that fills `avail_h` with `rows_total` packed rows
/// (plus the axis and the lane gaps), clamped to
/// [`ROW_H_MIN`]..[`ROW_H_MAX`].
fn row_height(avail_h: f32, rows_total: usize) -> f32 {
    let gaps = LANE_GAP * (LANES.len() - 1) as f32;
    ((avail_h - AXIS_H - gaps) / rows_total.max(1) as f32).clamp(ROW_H_MIN, ROW_H_MAX)
}

/// Zoom `view` by `factor` around `center` (above 1 closes in),
/// clamped to `bounds` and to [`MIN_SPAN_US`].
fn zoom_range(view: (u64, u64), center: u64, factor: f64, bounds: (u64, u64)) -> (u64, u64) {
    let span = (view.1 - view.0).max(1) as f64;
    let bounds_span = (bounds.1 - bounds.0).max(1);
    let new_span = ((span / factor.max(0.01)) as u64).clamp(MIN_SPAN_US.min(bounds_span), bounds_span);
    let frac = (center.saturating_sub(view.0) as f64 / span).clamp(0.0, 1.0);
    let start = center as i64 - (frac * new_span as f64) as i64;
    let start = start.clamp(bounds.0 as i64, (bounds.1 - new_span) as i64);
    (start as u64, start as u64 + new_span)
}

/// A following view's span zoomed by `factor` (above 1 closes in),
/// clamped to [`MIN_SPAN_US`]..[`MAX_SPAN_US`]. Zooming a following
/// view touches only its span — the end stays pinned to the newest
/// slice, which is what keeps zoom from detaching Live.
fn zoom_span(span_us: u64, factor: f64) -> u64 {
    ((span_us as f64 / factor.max(0.01)) as u64).clamp(MIN_SPAN_US, MAX_SPAN_US)
}

/// How much the ring is laid per fetch while following: the shown
/// span, but at least the default span. Zooming in below that
/// therefore keeps the surrounding seconds in the snapshot — the
/// scrollbar has its context and panning has somewhere to go,
/// immediately, without a refetch per zoom step — while zooming
/// out past it fetches exactly what is shown.
fn fetch_span(span_us: u64) -> u64 {
    span_us.clamp(DEFAULT_SPAN_US, MAX_SPAN_US)
}

/// Shift `view` by `delta_us` (signed), clamped inside `bounds`
/// without changing its span — unless the view is wider than the
/// bounds themselves (a paused view at the fetch span can be a
/// frame wider than the fetched main range, whose first frame
/// starts just inside the window), in which case the whole bounds
/// range is the view. Clamping the start range directly panicked
/// there (`min > max`) on the first drag after pausing.
fn pan_range(view: (u64, u64), delta_us: i64, bounds: (u64, u64)) -> (u64, u64) {
    let span = (view.1 - view.0).min(bounds.1.saturating_sub(bounds.0));
    let start = (view.0 as i64)
        .saturating_add(delta_us)
        .clamp(bounds.0 as i64, (bounds.1 - span) as i64);
    (start as u64, start as u64 + span)
}

/// Tick step (µs) for a span: the smallest round step (1, 2, or 5
/// times a power of ten) giving at most six ticks across it.
fn tick_step(span_us: u64) -> u64 {
    // 1/2/5 × 10^n from 10 ms up, without a ceiling: a span the
    // loader accepted can be far wider than any table, and the
    // tick loop must stay short however wide the view is
    let mut decade = 10_000u64;
    loop {
        for mult in [1u64, 2, 5] {
            let step = decade.saturating_mul(mult);
            if span_us / step.max(1) <= 6 {
                return step;
            }
        }
        decade = decade.saturating_mul(10);
        if decade == u64::MAX {
            return u64::MAX;
        }
    }
}

fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)))
}

/// The slice's colour: its lane's family, varied by name within the
/// deeper rows so neighbouring parts read apart.
fn slice_color(p: &Palette, ev: &LaidEvent, row: usize) -> Color32 {
    let h = name_hash(&ev.name);
    match ev.lane {
        1 if ev.name == "frame" => p.muted,
        1 if row == 0 => p.violet,
        1 => [p.violet_light, p.violet_pale, p.indigo_light][(h % 3) as usize],
        2 if row == 0 => p.teal,
        2 => [p.success, p.teal][(h % 2) as usize],
        3 => [p.rose, p.amber][(h % 2) as usize],
        4 => p.muted,
        18 => p.amber,
        _ => p.muted,
    }
}

/// A hash of the palette colours slice painting can use, for the
/// plot cache key: a skin change must rebuild the cached meshes.
fn palette_hash(p: &Palette) -> u64 {
    let mut h = 0u64;
    for c in [
        p.muted,
        p.violet,
        p.violet_light,
        p.violet_pale,
        p.indigo_light,
        p.teal,
        p.success,
        p.rose,
        p.amber,
        p.bar,
    ] {
        for b in c.to_array() {
            h = h.wrapping_mul(31).wrapping_add(u64::from(b));
        }
    }
    h
}

/// A span as the status line labels it (`2.00 s`, `250.000 ms`).
fn span_text(span_us: u64) -> String {
    if span_us >= 1_000_000 {
        format!("{} s", aurora_i18n::number_text(&format!("{:.2}", span_us as f64 / 1_000_000.0)))
    } else {
        format!("{} ms", ms_text(span_us))
    }
}

/// The base colour a lane's label chip carries: the family its
/// slices paint in (see `slice_color`), so the gutter teaches the
/// colour code at a glance.
fn lane_chip_color(p: &Palette, lane: u32) -> Color32 {
    match lane {
        1 => p.violet,
        2 => p.teal,
        3 => p.rose,
        4 => p.muted,
        18 => p.amber,
        _ => p.muted,
    }
}

/// Whether a slice's recorded `frame` is a main frame sequence:
/// true on the main lane and on the packed steps and aggregated
/// totals lanes, which carry their frame's sequence too. The
/// render and GPU lanes carry packet indices instead.
fn carries_frame_id(lane: u32) -> bool {
    matches!(lane, 1 | 4 | 18)
}

/// The frame strip `ev` belongs to: where its recorded frame id
/// is a main sequence, the strip with that id; on the packet
/// lanes, the main strip covering its start (a strip that ended
/// before the slice starts does not cover it, however near).
fn frame_strip<'a>(cache: &'a Cache, ev: &LaidEvent) -> Option<&'a LaidEvent> {
    let lane = lane_index(1)?;
    let list = &cache.by_lane[lane];
    if carries_frame_id(ev.lane) {
        return list
            .iter()
            .map(|&i| &cache.events[i])
            .find(|e| e.name == "frame" && e.frame == ev.frame);
    }
    let before = list.partition_point(|&i| cache.events[i].start_us <= ev.start_us);
    list[..before]
        .iter()
        .rev()
        .map(|&i| &cache.events[i])
        .find(|f| f.name == "frame" && ev.start_us < f.start_us.saturating_add(f.dur_us))
}

/// The frame id `ev` steps from: its own where it carries a main
/// sequence, its covering strip's elsewhere (see
/// [`frame_strip`]); `None` when no strip covers it, where
/// stepping by a packet index would be nonsense.
fn frame_id_of(cache: &Cache, ev: &LaidEvent) -> Option<u64> {
    if carries_frame_id(ev.lane) {
        Some(ev.frame)
    } else {
        frame_strip(cache, ev).map(|f| f.frame)
    }
}

/// The range framing `ev`'s frame (its frame strip ±2 ms, or the
/// slice padded when the cache holds no strip for it): what a
/// double-click and frame stepping zoom to.
fn frame_view(cache: &Cache, ev: &LaidEvent) -> (u64, u64) {
    match frame_strip(cache, ev) {
        Some(f) => (
            f.start_us.saturating_sub(2_000),
            f.start_us.saturating_add(f.dur_us).saturating_add(2_000),
        ),
        None => {
            let pad = ev.dur_us.max(50_000);
            (
                ev.start_us.saturating_sub(pad),
                ev.start_us.saturating_add(ev.dur_us).saturating_add(pad),
            )
        }
    }
}

/// The frame-strip event of the frame before (`dir < 0`) or after
/// (`dir > 0`) `current`, in the cache's main lane (start-sorted):
/// frame stepping's target, or `None` at either end.
fn step_frame(cache: &Cache, current: u64, dir: i32) -> Option<usize> {
    let list = &cache.by_lane[lane_index(1)?];
    let strips: Vec<usize> = list.iter().copied().filter(|&i| cache.events[i].name == "frame").collect();
    if dir < 0 {
        strips.iter().rev().copied().find(|&i| cache.events[i].frame < current)
    } else {
        strips.iter().copied().find(|&i| cache.events[i].frame > current)
    }
}

/// Events whose name contains `needle` (case-insensitive), in start
/// order: the search's match list over the whole snapshot.
fn find_matches(cache: &Cache, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let needle = needle.to_lowercase();
    let mut found: Vec<(u64, usize)> = cache
        .events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.name.to_lowercase().contains(&needle))
        .map(|(i, e)| (e.start_us, i))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, i)| i).collect()
}

/// The resource-monitor module a lap's time belongs to, for the
/// pie chart: the same grouping its subsystems table attributes
/// (`monitor::model::main_steps`), at parent level.
fn lap_parent_row(lap: Lap) -> crate::ui::monitor::model::RowId {
    use crate::ui::monitor::model::RowId;
    match lap {
        Lap::Between | Lap::Start | Lap::Tail => RowId::Other,
        Lap::Events => RowId::World,
        Lap::Social => RowId::Services,
        Lap::AgentCamera | Lap::Poses | Lap::Complexity => RowId::Avatars,
        Lap::Results | Lap::Sync | Lap::Extras | Lap::Lists | Lap::Params | Lap::Hover => RowId::Scene,
        Lap::Media => RowId::Media,
        Lap::Stream => RowId::Textures,
        Lap::UiPrep | Lap::Ui | Lap::Actions => RowId::Interface,
        Lap::Render | Lap::Limiter => RowId::Render,
    }
}

/// Lap durations in `view` (main-lane lap events overlapping it),
/// grouped by [`lap_parent_row`] and sorted largest first: the pie
/// chart's slices, as (module, total µs in view).
fn pie_totals(cache: &Cache, view: (u64, u64)) -> Vec<(crate::ui::monitor::model::RowId, u64)> {
    use crate::ui::monitor::model::RowId;
    let mut totals: std::collections::HashMap<RowId, u64> = std::collections::HashMap::new();
    let Some(lane) = lane_index(1) else {
        return Vec::new();
    };
    for &i in &cache.by_lane[lane] {
        let ev = &cache.events[i];
        if cache.rows[i] != 1 || ev.dur_us == 0 {
            continue;
        }
        // only the part of the lap inside the view counts: a lap
        // straddling an edge contributes its overlap, not its whole
        let lo = ev.start_us.max(view.0);
        let hi = ev.start_us.saturating_add(ev.dur_us).min(view.1);
        if hi <= lo {
            continue;
        }
        let Some(lap) = Lap::ALL.iter().copied().find(|lap| lap.key() == &*ev.name) else {
            continue;
        };
        *totals.entry(lap_parent_row(lap)).or_default() += hi - lo;
    }
    let mut slices: Vec<(RowId, u64)> = totals.into_iter().collect();
    slices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| (a.0 as usize).cmp(&(b.0 as usize))));
    slices
}

/// Cap pie slices at eight rows: everything past the top seven
/// merges into `Other` (joining an `Other` already in the top
/// seven when there is one), so the legend stays a short list.
fn capped_pie_slices(mut slices: Vec<(crate::ui::monitor::model::RowId, u64)>) -> Vec<(crate::ui::monitor::model::RowId, u64)> {
    use crate::ui::monitor::model::RowId;
    if slices.len() > 8 {
        // seven groups retained, so the appended `Other` still
        // fits the eight-row cap (an `Other` already retained
        // folds the rest into itself below)
        let rest: u64 = slices[7..].iter().map(|s| s.1).sum();
        slices.truncate(7);
        match slices.iter().position(|(row, _)| *row == RowId::Other) {
            Some(pos) => slices[pos].1 += rest,
            None => slices.push((RowId::Other, rest)),
        }
    }
    slices
}

/// Frame-strip durations in `view` (ms, in start order) with their
/// frame numbers: the pie panel's frame-time graph series.
fn frame_series(cache: &Cache, view: (u64, u64)) -> (Vec<f64>, Vec<u64>) {
    let mut values = Vec::new();
    let mut frames = Vec::new();
    let Some(lane) = lane_index(1) else {
        return (values, frames);
    };
    for &i in &cache.by_lane[lane] {
        let ev = &cache.events[i];
        if ev.name == "frame" && ev.dur_us > 0 && ev.start_us + ev.dur_us > view.0 && ev.start_us < view.1 {
            values.push(ev.dur_us as f64 / 1000.0);
            frames.push(ev.frame);
        }
    }
    (values, frames)
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn svg_hex(color: Color32) -> String {
    let [r, g, b, _] = color.to_array();
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The shown window as a standalone SVG: the field, axis ticks and
/// labels, lane labels, and one rect per shown slice with a
/// `<title>` naming it (hover in a browser shows the same detail
/// the viewer's tooltip does). `height` and the lane heights follow
/// the draw's own layout from `row_h`.
fn build_svg(
    cache: &Cache,
    view: (u64, u64),
    p: &Palette,
    width: f32,
    row_h: f32,
    lanes_visible: [bool; LANES.len()],
    absolute: bool,
) -> String {
    let span = (view.1 - view.0).max(1);
    let x0 = LABEL_W;
    let x1 = (width - 8.0).max(x0 + 1.0);
    let plot_w = x1 - x0;
    let x_at = |t: u64| x0 + ((t.saturating_sub(view.0) as f64 / span as f64) * plot_w as f64) as f32;
    let band_h = |lane: usize| {
        if lanes_visible[lane] {
            cache.lane_rows[lane].max(1) as f32 * row_h + LANE_GAP
        } else {
            16.0
        }
    };
    let height: f32 = AXIS_H + LANES.iter().enumerate().map(|(i, _)| band_h(i)).sum::<f32>() - LANE_GAP;
    let mut svg = String::new();
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\">\n"
    ));
    svg.push_str(&format!(
        "<rect x=\"0\" y=\"0\" width=\"{width:.0}\" height=\"{height:.0}\" fill=\"{}\"/>\n",
        svg_hex(p.field)
    ));
    let step = tick_step(span);
    let mut tick = if absolute { view.0.div_ceil(step) * step } else { view.0 };
    while tick <= view.1 {
        let x = x_at(tick);
        svg.push_str(&format!(
            "<line x1=\"{x:.1}\" y1=\"{AXIS_H}\" x2=\"{x:.1}\" y2=\"{height:.0}\" stroke=\"{}\" stroke-opacity=\"0.35\"/>\n",
            svg_hex(p.muted_dim)
        ));
        let label = if absolute {
            if span >= 1_000_000 {
                format!("{:.1}", tick as f64 / 1_000_000.0)
            } else {
                format!("{:.0}", tick as f64 / 1000.0)
            }
        } else if span >= 1_000_000 {
            let secs = (tick - view.0) as f64 / 1_000_000.0;
            if secs.fract() == 0.0 {
                format!("{secs:.0}")
            } else {
                format!("{secs:.1}")
            }
        } else {
            format!("{:.0}", (tick - view.0) as f64 / 1000.0)
        };
        svg.push_str(&format!(
            "<text x=\"{x:.1}\" y=\"11\" font-family=\"sans-serif\" font-size=\"9\" fill=\"{}\" text-anchor=\"middle\">{label}</text>\n",
            svg_hex(p.muted)
        ));
        match tick.checked_add(step) {
            Some(next) => tick = next,
            None => break,
        }
    }
    let mut band_y = AXIS_H;
    for (lane_i, &(_, lane_label)) in LANES.iter().enumerate() {
        if lanes_visible[lane_i] {
            svg.push_str(&format!(
                "<text x=\"8\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"10\" fill=\"{}\">{lane_label}</text>\n",
                band_y + row_h / 2.0 + 3.5,
                svg_hex(p.muted)
            ));
            for &i in cache.by_lane[lane_i].iter().filter(|&&i| {
                let ev = &cache.events[i];
                ev.dur_us > 0 && ev.start_us + ev.dur_us > view.0 && ev.start_us < view.1
            }) {
                let ev = &cache.events[i];
                let sx = x_at(ev.start_us).max(x0);
                let ex = x_at(ev.start_us + ev.dur_us).min(x1).max((sx + 1.0).min(x1));
                if ex - sx < 0.5 {
                    continue;
                }
                let y = band_y + cache.rows[i] as f32 * row_h + 1.0;
                let h = (row_h - 2.0).max(1.0);
                svg.push_str(&format!(
                    "<rect x=\"{sx:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{h:.1}\" fill=\"{}\"><title>{} · {} ms</title></rect>\n",
                    ex - sx,
                    svg_hex(slice_color(p, ev, cache.rows[i])),
                    xml_escape(&ev.name),
                    ms_text(ev.dur_us)
                ));
            }
        }
        band_y += band_h(lane_i);
    }
    svg.push_str("</svg>\n");
    svg
}

/// A saved trace loaded from disk: its shown slices (the lanes in
/// [`LANES`]; counters, instants, and compile lanes are skipped).
struct LoadedTrace {
    events: Vec<LaidEvent>,
    first_us: u64,
    last_us: u64,
}

const MAX_TRACE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TRACE_SLICES: usize = 1_500_000;

fn check_load_cancelled(cancelled: Option<&AtomicBool>) -> Result<(), String> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err("trace load cancelled".to_owned());
    }
    Ok(())
}

/// Limit the decoded stream, including skipped events and metadata.
struct TraceInput<'a, R> {
    reader: R,
    remaining: u64,
    cancelled: &'a AtomicBool,
}

impl<R: Read> Read for TraceInput<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("trace load cancelled"));
        }
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            if self.reader.read(&mut buffer[..1])? == 0 {
                return Ok(0);
            }
            return Err(std::io::Error::other(aurora_i18n::tr!("profile-viewer-load-limit")));
        }
        let max = buffer.len().min(self.remaining as usize);
        let read = self.reader.read(&mut buffer[..max])?;
        self.remaining -= read as u64;
        Ok(read)
    }
}

fn us_at(v: &serde_json::Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64))
}

/// One `X` event of a trace file as a slice, or `None` for an event
/// the viewer does not draw (metadata, counters, other lanes).
fn laid_from_json(ev: &serde_json::Value) -> Result<Option<LaidEvent>, String> {
    let Some(ph) = ev.get("ph").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    if ph != "X" {
        return Ok(None);
    }
    let Some(lane) = ev.get("tid").and_then(|v| v.as_u64()).and_then(|v| u32::try_from(v).ok()) else {
        return Ok(None);
    };
    if lane_index(lane).is_none() {
        return Ok(None);
    }
    let Some(start_us) = ev.get("ts").and_then(us_at) else {
        return Ok(None);
    };
    let Some(dur_us) = ev.get("dur").and_then(us_at) else {
        return Ok(None);
    };
    if dur_us == 0 {
        return Ok(None);
    }
    // the time domain the viewer's signed range arithmetic can
    // hold (pans cast times to i64): an out-of-range event fails
    // the load rather than silently vanishing from the view
    let end_us = start_us
        .checked_add(dur_us)
        .ok_or_else(|| "a trace event time is out of range".to_owned())?;
    if end_us > (i64::MAX as u64) / 2 {
        return Err("a trace event time is out of range".to_owned());
    }
    let Some(name) = ev.get("name").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let args = ev.get("args");
    Ok(Some(LaidEvent {
        name: name.to_owned().into(),
        lane,
        start_us,
        dur_us,
        frame: args.and_then(|a| a.get("frame")).and_then(us_at).unwrap_or(0),
        args: String::new(),
        off_cpu_ms: args.and_then(|a| a.get("off_cpu_ms")).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
    }))
}

/// The `traceEvents` array, streamed element by element so a long
/// recording never holds its whole JSON tree in memory.
struct TraceEvents(Vec<LaidEvent>);

impl<'de> Deserialize<'de> for TraceEvents {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EventsVisitor;
        impl<'de> Visitor<'de> for EventsVisitor {
            type Value = TraceEvents;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a traceEvents array")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TraceEvents, A::Error> {
                let mut events = Vec::new();
                while let Some(ev) = seq.next_element::<serde_json::Value>()? {
                    match laid_from_json(&ev) {
                        Ok(Some(laid)) => {
                            if events.len() == MAX_TRACE_SLICES {
                                return Err(<A::Error as serde::de::Error>::custom(aurora_i18n::tr!(
                                    "profile-viewer-load-limit"
                                )));
                            }
                            events.push(laid);
                        }
                        Ok(None) => {}
                        Err(message) => return Err(<A::Error as serde::de::Error>::custom(message)),
                    }
                }
                Ok(TraceEvents(events))
            }
        }
        deserializer.deserialize_seq(EventsVisitor)
    }
}

/// A whole Chrome trace object: its `traceEvents` slices, every
/// other key (the header) skipped.
struct ParsedTrace(Vec<LaidEvent>);

impl<'de> Deserialize<'de> for ParsedTrace {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TraceVisitor;
        impl<'de> Visitor<'de> for TraceVisitor {
            type Value = ParsedTrace;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a Chrome trace object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ParsedTrace, A::Error> {
                let mut events = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if key == "traceEvents" {
                        events = map.next_value::<TraceEvents>()?.0;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(ParsedTrace(events))
            }
        }
        deserializer.deserialize_map(TraceVisitor)
    }
}

fn parse_trace<R: Read>(reader: R) -> Result<LoadedTrace, String> {
    let parsed: ParsedTrace = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
    let events = parsed.0;
    let first_us = events.iter().map(|e| e.start_us).min().unwrap_or(0);
    let last_us = events.iter().map(|e| e.start_us + e.dur_us).max().unwrap_or(0);
    Ok(LoadedTrace { events, first_us, last_us })
}

fn load_trace_file(path: &Path, cancelled: &AtomicBool) -> Result<Cache, String> {
    check_load_cancelled(Some(cancelled))?;
    let path_error = |e: std::io::Error| format!("{}: {e}", path.display());
    let regular_file = |metadata: std::fs::Metadata| {
        metadata
            .is_file()
            .then_some(())
            .ok_or_else(|| aurora_i18n::tr!("profile-viewer-load-not-file").to_owned())
    };
    regular_file(std::fs::metadata(path).map_err(path_error)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A path can be replaced with a pipe after the metadata check.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(path_error)?;
    regular_file(file.metadata().map_err(path_error)?)?;
    let reader: Box<dyn Read> = if path.extension().is_some_and(|ext| ext == "gz") {
        Box::new(flate2::read::MultiGzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let loaded = parse_trace(BufReader::new(TraceInput {
        reader,
        remaining: MAX_TRACE_BYTES,
        cancelled,
    }))?;
    Cache::build(None, loaded.first_us, loaded.last_us, loaded.events, Some(cancelled))
}

/// One snapshot (live fetch or loaded file) with its packed rows
/// and its slices indexed per lane in start order, so a zoomed view
/// of a long recording touches only the slices it shows.
struct Cache {
    epoch: Option<Instant>,
    first_us: u64,
    /// First main-lane slice start: the fetched window's own start,
    /// where `first_us` can sit earlier on the render lanes'
    /// lookback. The scrollbar spans this range, so it appears
    /// exactly when the view is zoomed in past what was fetched —
    /// never merely because a lookback slice starts earlier.
    main_first_us: u64,
    last_us: u64,
    events: Vec<LaidEvent>,
    rows: Vec<usize>,
    lane_rows: [usize; LANES.len()],
    by_lane: [Vec<usize>; LANES.len()],
    /// Per lane, the running maximum slice end in start order:
    /// prefix[i] is the furthest any slice up to i reaches, so the
    /// first slice overlapping a view start is a binary search
    /// away however far back a long hitch began (no bounded
    /// lookback scan that can miss it).
    lane_end_prefix: [Vec<u64>; LANES.len()],
}

impl Cache {
    fn build(
        epoch: Option<Instant>,
        first_us: u64,
        last_us: u64,
        events: Vec<LaidEvent>,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Cache, String> {
        check_load_cancelled(cancelled)?;
        let (rows, lane_rows) = pack_rows(&events, cancelled)?;
        let mut by_lane: [Vec<usize>; LANES.len()] = Default::default();
        let mut main_first_us = u64::MAX;
        for (i, ev) in events.iter().enumerate() {
            if i % 4096 == 0 {
                check_load_cancelled(cancelled)?;
            }
            if ev.lane == 1 {
                main_first_us = main_first_us.min(ev.start_us);
            }
            if let Some(lane) = lane_index(ev.lane) {
                by_lane[lane].push(i);
            }
        }
        if main_first_us == u64::MAX {
            main_first_us = first_us;
        }
        for list in &mut by_lane {
            check_load_cancelled(cancelled)?;
            list.sort_by_key(|&i| (events[i].start_us, i));
        }
        let mut lane_end_prefix: [Vec<u64>; LANES.len()] = Default::default();
        for (lane, list) in by_lane.iter().enumerate() {
            check_load_cancelled(cancelled)?;
            let mut furthest = 0u64;
            lane_end_prefix[lane] = list
                .iter()
                .map(|&i| {
                    furthest = furthest.max(events[i].start_us.saturating_add(events[i].dur_us));
                    furthest
                })
                .collect();
        }
        Ok(Cache {
            epoch,
            first_us,
            main_first_us,
            last_us,
            events,
            rows,
            lane_rows,
            by_lane,
            lane_end_prefix,
        })
    }

    fn absorb(live: LiveTrace) -> Cache {
        Cache::build(Some(live.epoch), live.first_us, live.last_us, live.events, None).expect("building a live cache cannot be cancelled")
    }
}

/// One saved trace in the sidebar list. `short` and `size_text` are
/// made once at refresh: the list repaints every frame the window is
/// open, and formatting them per row per frame was its own overhead.
#[derive(PartialEq, Eq)]
struct FileEntry {
    path: PathBuf,
    name: String,
    short: String,
    size_text: String,
}

/// A trace load running on its own thread, reporting through here.
struct Loading {
    name: String,
    path: PathBuf,
    /// The prepared cache (packed and indexed on the load worker,
    /// so applying it here never stalls the frame loop).
    rx: mpsc::Receiver<Result<Cache, String>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// What the cached plot painting was made for: the snapshot
/// generation, the shown range, the plot's size and row height,
/// and a hash of the palette the slice colours came from. A draw
/// whose key still matches replays the cached meshes, labels, and
/// picking rects instead of walking every visible slice again.
#[derive(PartialEq)]
struct PlotKey {
    generation: u64,
    view_start: u64,
    view_end: u64,
    width: u32,
    height: u32,
    /// The plot rect's origin (f32 bits): moving the floater
    /// without resizing it must not replay meshes, labels, and
    /// hit rects painted at the old screen position.
    origin_x: u32,
    origin_y: u32,
    row_h: u32,
    palette: u64,
    /// The frame the current fonts were installed in: a paused view
    /// receiving a font change rebuilds its label galleys instead of
    /// replaying the old font's.
    font: u64,
    lanes_mask: u8,
}

/// A save dialog polling toward its answer: the pending future,
/// the SVG it will write, and where to report the outcome. Held
/// in the viewer state (not in a per-draw source), so the floater's
/// dialog survives into the draws that poll it.
type PendingDialog = (
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>,
    String,
    mpsc::Sender<ExportOutcome>,
);

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportOutcome {
    Saved(String),
    Failed(String),
    Cancelled,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct RecordingStatus {
    on: bool,
    epoch: Option<Instant>,
}

/// The viewer's state between frames.
pub struct ProfileViewerUi {
    recording: RecordingStatus,
    recording_error: Option<String>,
    /// Follow the newest slices: the shown range ends at the
    /// snapshot's newest slice and its span is `span_us`. Off (after
    /// a pan, a frame zoom, or a loaded file) the shown range is the
    /// frozen `view` and the snapshot behind it is not refetched.
    follow: bool,
    /// The following view's span (µs); zooming while following
    /// changes only this. A detached view's span is its `view`'s.
    span_us: u64,
    /// Frozen or zoomed range (µs since the recording's epoch).
    view: Option<(u64, u64)>,
    cache: Option<Cache>,
    last_fetch: Option<Instant>,
    /// The recording version the cached snapshot was laid from: a
    /// refetch whose version still matches lays nothing.
    last_version: Option<LiveVersion>,
    /// The span the cached snapshot was fetched at: zooming the
    /// span refetches at once instead of waiting out the refresh.
    last_fetch_span: Option<u64>,
    /// Picking scratch: the rects the last plot build painted, kept
    /// so the allocation is reused between builds instead of made
    /// per frame.
    hits: Vec<(Rect, usize)>,
    /// Bumped every time the cached snapshot is replaced (a laid
    /// fetch applied, a file loaded): part of the plot cache key.
    cache_gen: u64,
    /// The plot painting made for `plot_key`: one mesh per lane and
    /// the wide slices' labels, replayed verbatim by later draws
    /// until the key moves. Rebuilding them walked every visible
    /// slice (and laid out every label) on every frame.
    plot_key: Option<PlotKey>,
    plot_meshes: Vec<egui::Mesh>,
    plot_labels: Vec<(std::sync::Arc<egui::Galley>, f32, f32, Color32)>,
    /// The layout worker: cloned samples in, laid caches out. The
    /// worker is spawned on the first fetch and lives as long as
    /// the state (the app's); `lay_failed` latches if it ever stops
    /// answering, and fetching falls back to laying inline.
    lay_tx: Option<mpsc::Sender<(LiveVersion, u64, crate::profile_trace::LiveData)>>,
    lay_rx: Option<mpsc::Receiver<(LiveVersion, u64, Cache)>>,
    lay_pending: Option<(LiveVersion, u64)>,
    lay_failed: bool,
    /// Lanes drawn, by [`LANES`] order; a hidden lane keeps only its
    /// (dimmed) label line so it can be shown again.
    lanes_visible: [bool; LANES.len()],
    /// Playing a paused view forward toward the tail at real-time
    /// pace (see the body's advance): fetching runs while playing,
    /// but the view is not pinned until it arrives.
    playing: bool,
    play_last: Option<Instant>,
    /// Axis marks labelled from the recording's epoch instead of
    /// relative to the view's start.
    axis_absolute: bool,
    /// Slice search: the overlay is open, its text, the matches
    /// (event indices in start order) refreshed when the text or
    /// snapshot moves, and the current match's place in them.
    search_open: bool,
    search_text: String,
    search_matches: Vec<usize>,
    search_pos: Option<usize>,
    search_gen: u64,
    search_dirty: bool,
    search_focus_req: bool,
    /// A sidebar trace awaiting delete confirmation.
    confirm_delete: Option<PathBuf>,
    /// The frame-time-by-module pie panel overlaid on the plot.
    pie_open: bool,
    /// Frame strips in the last build's view, for the status line
    /// (the cached build's count, valid on replay frames too).
    shown_frames: usize,
    /// Frame-strip start x positions from the last build, for the
    /// frame boundary lines painted over the replayed meshes.
    plot_frame_xs: Vec<f32>,
    /// The plot rect and row height of the last draw, for the SVG
    /// export (the footer has no geometry of its own).
    plot_size: (f32, f32),
    plot_row_h: f32,
    /// The minimap's cached mesh and what it was built for
    /// (snapshot generation, palette, strip size and origin: a moved
    /// floater replays at the new position, like the plot).
    minimap_key: Option<(u64, u64, u32, u32, u32, u32)>,
    minimap_mesh: Option<egui::Mesh>,
    /// Whether the saved-profiles sidebar takes its column; folded,
    /// the plot gets the whole width.
    sidebar_open: bool,
    /// Slice under the pointer or last clicked, for the status line.
    picked: Option<usize>,
    /// Saved traces listed in the sidebar, refreshed at most every
    /// two seconds while the window is open, on a background scan.
    files: Vec<FileEntry>,
    files_at: Option<Instant>,
    /// The sidebar list's filter text (the resource monitor's
    /// table filter, copied): rows whose name contains it.
    files_filter: String,
    /// An SVG export waiting for the dialog or background writer.
    export_rx: Option<mpsc::Receiver<ExportOutcome>>,
    /// The floater's save dialog, polling toward its answer across
    /// draws (see [`poll_export_dialog`]).
    export_dialog: Option<PendingDialog>,
    /// The last SVG export outcome, for the window's feedback.
    export_outcome: Option<ExportOutcome>,
    /// A sidebar scan in flight: raw (path, name, size) rows the
    /// scan thread reports; the row texts are made here on arrival.
    files_rx: Option<mpsc::Receiver<Vec<(PathBuf, String, u64)>>>,
    /// A trace file loading on its background thread.
    loading: Option<Loading>,
    next_load: Option<PathBuf>,
    load_error: Option<String>,
    /// The loaded file being shown, when the cache is not the live
    /// ring (Live then resumes the ring). Its path is its identity
    /// (a dropped file can share a sidebar trace's name); the name
    /// is only for the status line.
    loaded_name: Option<String>,
    loaded_path: Option<PathBuf>,
}

impl Default for ProfileViewerUi {
    fn default() -> Self {
        ProfileViewerUi {
            recording: RecordingStatus::default(),
            recording_error: None,
            follow: true,
            span_us: DEFAULT_SPAN_US,
            view: None,
            cache: None,
            last_fetch: None,
            last_version: None,
            last_fetch_span: None,
            hits: Vec::new(),
            cache_gen: 0,
            plot_key: None,
            plot_meshes: Vec::new(),
            plot_labels: Vec::new(),
            lay_tx: None,
            lay_rx: None,
            lay_pending: None,
            lay_failed: false,
            lanes_visible: [true; LANES.len()],
            playing: false,
            play_last: None,
            axis_absolute: false,
            search_open: false,
            search_text: String::new(),
            search_matches: Vec::new(),
            search_pos: None,
            search_gen: 0,
            search_dirty: false,
            search_focus_req: false,
            confirm_delete: None,
            pie_open: true,
            shown_frames: 0,
            plot_frame_xs: Vec::new(),
            plot_size: (800.0, 300.0),
            plot_row_h: 15.0,
            minimap_key: None,
            minimap_mesh: None,
            sidebar_open: true,
            picked: None,
            files: Vec::new(),
            files_at: None,
            files_filter: String::new(),
            export_rx: None,
            export_dialog: None,
            export_outcome: None,
            files_rx: None,
            loading: None,
            next_load: None,
            load_error: None,
            loaded_name: None,
            loaded_path: None,
        }
    }
}

/// One fetch's worth of the recording, in whichever form the
/// source hands it over: raw samples to lay on the viewer's own lay
/// worker (the frame thread's clone), or slices already laid by
/// the frame thread's lay worker (the hosted window's snapshot,
/// laid there and sent over).
enum Snapshot {
    Data(LiveData),
    Laid(LiveTrace),
}

/// Where the viewer's body gets its recording: the real
/// [`FrameProfile`] in the in-viewer floater, or the viewer process
/// over a pipe when the window runs on its own (see
/// [`ProfileHost`]). Every fetch decision stays in the body either
/// way; only the source changes.
trait ProfileSource {
    fn recording(&self) -> RecordingStatus;
    fn live_version(&mut self) -> Option<LiveVersion>;
    /// The newest `span_us` of the recording with the version it
    /// was taken at, or `None` while nothing is recording.
    fn snapshot(&mut self, span_us: u64) -> Option<(LiveVersion, Snapshot)>;
    /// The viewer's own `u_perf` average (ms), for the status detail.
    fn ui_perf_ms(&self) -> Option<f32>;
    /// A snapshot fetch is in flight (the hosted window's fetches
    /// run on a thread so the window never blocks on one): the
    /// body keeps repainting at refresh pace until it lands.
    fn poll_fetch(&mut self) -> bool {
        false
    }
    /// Turn recording on, or off by saving it (as Dev Toolbox P7
    /// off does; a refused dump keeps the recording on to retry).
    fn set_trace(&mut self, on: bool) -> Result<(), String>;
    /// Export the built SVG: ask where to save it (a native dialog,
    /// on whichever thread may show one) and write it off the
    /// drawing path, reporting its outcome through `done`. The
    /// floater's async dialog future goes in `slot`, polled across
    /// draws by [`poll_export_dialog`]; the hosted window's dialog
    /// runs in the viewer process and leaves the slot alone.
    fn export_svg(&mut self, svg: String, suggested: String, done: mpsc::Sender<ExportOutcome>, slot: &mut Option<PendingDialog>);
}

/// The in-viewer floater's source: the frame thread's own recording.
struct LocalSource<'a> {
    profile: &'a mut FrameProfile,
}

impl ProfileSource for LocalSource<'_> {
    fn recording(&self) -> RecordingStatus {
        RecordingStatus {
            on: self.profile.trace_on(),
            epoch: self.profile.live_version().map(|version| version.0),
        }
    }

    fn live_version(&mut self) -> Option<LiveVersion> {
        self.profile.live_version()
    }

    fn snapshot(&mut self, span_us: u64) -> Option<(LiveVersion, Snapshot)> {
        let version = self.profile.live_version()?;
        let data = self.profile.live_data(span_us)?;
        Some((version, Snapshot::Data(data)))
    }

    fn ui_perf_ms(&self) -> Option<f32> {
        self.profile.averages().map(|a| a.part(Part::UiPerf))
    }

    fn set_trace(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.profile.start_trace_preserving_capture()
        } else {
            self.profile.stop_trace_saving().map(|_| ())
        }
    }

    fn export_svg(&mut self, svg: String, suggested: String, done: mpsc::Sender<ExportOutcome>, slot: &mut Option<PendingDialog>) {
        // the platform-appropriate async dialog: rfd's sync
        // save_file dispatches to the main thread and runs modal
        // there on macOS (and blocks its thread elsewhere), so
        // the floater polls this future across draws instead
        let future = rfd::AsyncFileDialog::new()
            .set_title(aurora_i18n::tr!("profile-viewer-export-svg"))
            .set_file_name(suggested)
            .add_filter("SVG", &["svg"])
            .save_file();
        *slot = Some((Box::pin(future), svg, done));
    }
}

/// Publish the complete SVG before reporting a save.
fn write_svg(path: &Path, svg: &str) -> ExportOutcome {
    match crate::atomic_file::write(path, svg.as_bytes()) {
        Ok(()) => ExportOutcome::Saved(
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        ),
        Err(e) => {
            log::warn!("profile viewer: exporting SVG to {} failed: {e}", path.display());
            ExportOutcome::Failed(e.to_string())
        }
    }
}

/// Poll the floater's save dialog toward its answer (once per
/// draw): still pending reports `true` so the body keeps
/// repainting at a poll pace until the user answers or cancels.
fn poll_export_dialog(slot: &mut Option<PendingDialog>) -> bool {
    let Some((mut future, svg, done)) = slot.take() else {
        return false;
    };
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    match future.as_mut().poll(&mut cx) {
        std::task::Poll::Pending => {
            *slot = Some((future, svg, done));
            true
        }
        std::task::Poll::Ready(None) => {
            let _ = done.send(ExportOutcome::Cancelled);
            false
        }
        std::task::Poll::Ready(Some(handle)) => {
            let path = handle.path().to_path_buf();
            std::thread::spawn(move || {
                let _ = done.send(write_svg(&path, &svg));
            });
            false
        }
    }
}

/// Ask where to save a hosted export and write it on the caller's worker thread.
fn write_svg_with_dialog(svg: String, suggested: String) -> ExportOutcome {
    let Some(path) = rfd::FileDialog::new()
        .set_title(aurora_i18n::tr!("profile-viewer-export-svg"))
        .set_file_name(suggested)
        .add_filter("SVG", &["svg"])
        .save_file()
    else {
        return ExportOutcome::Cancelled;
    };
    write_svg(&path, &svg)
}

/// A recording switch just flipped: a new recording's coordinates
/// replace the old view, unless a loaded file is being shown (its
/// coordinates stay until Live resumes the ring).
fn reset_for_recording(state: &mut ProfileViewerUi) {
    if state.loaded_name.is_some() {
        return;
    }
    state.cache = None;
    state.last_fetch = None;
    state.last_version = None;
    state.last_fetch_span = None;
    state.lay_pending = None;
    state.view = None;
    state.picked = None;
    state.follow = true;
    state.playing = false;
    state.play_last = None;
}

/// Observe P7 changes as well as changes made from the viewer itself.
fn sync_recording(state: &mut ProfileViewerUi, recording: RecordingStatus) {
    if state.recording != recording {
        state.recording = recording;
        state.recording_error = None;
        reset_for_recording(state);
    }
}

/// The live profile viewer window. Recording is the title-bar
/// switch, as the AO window's is (P7's own switch, in the title bar
/// like AO's), and the body is flush columns like AO's board.
pub fn show(ctx: &egui::Context, p: &Palette, state: &mut ProfileViewerUi, profile: &mut FrameProfile, open: &mut bool) {
    let work = super::layout::work_area(ctx);
    let size = vec2(1040.0, 420.0);
    let mut recording = profile.trace_on();
    let mut floater = Floater::new(WINDOW, aurora_i18n::tr!("dev-toolbox-p8"), work.center() - size / 2.0, size)
        .title_switch(aurora_i18n::tr!("dev-toolbox-p7"), &mut recording)
        .help(aurora_i18n::tr!("profile-viewer-help-pan-space"));
    floater.min_size = vec2(760.0, 260.0);
    floater.flush_body().show(ctx, p, open, |ui| {
        let mut source = LocalSource { profile: &mut *profile };
        body(ui, p, state, &mut source);
    });
    if recording != profile.trace_on() {
        state.recording_error = LocalSource { profile }.set_trace(recording).err();
        ctx.request_repaint();
    }
}

/// Start loading a trace file on its own thread; the result
/// arrives through the state's channel and is applied by
/// [`poll_load`], so the frame loop never reads the file.
fn start_load(state: &mut ProfileViewerUi, path: PathBuf) {
    state.load_error = None;
    if let Some(active) = &state.loading {
        active.cancelled.store(true, Ordering::Relaxed);
        state.next_load = Some(path);
        return;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let (tx, rx) = mpsc::channel();
    let load_path = path.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = Arc::clone(&cancelled);
    match std::thread::Builder::new().name("aurora-profile-load".into()).spawn(move || {
        let _ = tx.send(load_trace_file(&path, &worker_cancelled));
    }) {
        Ok(_) => {
            state.loading = Some(Loading {
                name,
                path: load_path,
                rx,
                cancelled,
            })
        }
        Err(error) => state.load_error = Some(aurora_i18n::tr!("profile-viewer-load-failed", error = error.to_string())),
    }
}

/// Apply a finished load, if any: the file becomes the view, fitted
/// whole and frozen, until Live resumes the ring. Applying wakes
/// the window: a paused view schedules no repaint of its own, so
/// a finished load would otherwise wait for the next input.
fn poll_load(state: &mut ProfileViewerUi, ctx: &egui::Context) {
    let Some(pending) = state.loading.take() else {
        return;
    };
    let result = pending.rx.try_recv();
    if matches!(result, Err(mpsc::TryRecvError::Empty)) {
        state.loading = Some(pending);
        return;
    }
    if let Some(path) = state.next_load.take() {
        drop(result);
        start_load(state, path);
        return;
    }
    match result {
        Ok(Ok(cache)) if cache.events.is_empty() => {
            state.load_error = Some(aurora_i18n::tr!("profile-viewer-load-empty").to_owned());
        }
        Ok(Ok(cache)) => {
            state.view = Some((cache.first_us, cache.last_us));
            state.picked = None;
            state.follow = false;
            // Space returns to the live ring from a saved trace
            // (the help says so): a playback left running from the
            // ring must not swallow that first press
            state.playing = false;
            state.loaded_name = Some(pending.name.clone());
            state.loaded_path = Some(pending.path.clone());
            state.cache = Some(cache);
            state.cache_gen += 1;
            ctx.request_repaint();
        }
        Ok(Err(e)) => {
            // wrapped once, here: the sidebar shows the stored
            // text as it stands (as the empty-trace and delete
            // errors already are whole localized sentences)
            state.load_error = Some(aurora_i18n::tr!("profile-viewer-load-failed", error = e.as_str()));
        }
        Err(_) => {
            state.load_error = Some(aurora_i18n::tr!("profile-viewer-load-stopped").to_owned());
        }
    }
}

/// Refresh the sidebar list: poll a finished scan if one is back,
/// else start a new one on its own thread at most every two
/// seconds. The scan itself (directory read plus a metadata call
/// per trace) runs off the frame thread; the row texts are made
/// here, once per refresh, from the raw rows it reports.
fn refresh_files(state: &mut ProfileViewerUi) -> bool {
    let mut changed = false;
    if let Some(rx) = state.files_rx.as_ref() {
        match rx.try_recv() {
            Ok(rows) => {
                state.files_rx = None;
                let mut files: Vec<FileEntry> = rows
                    .into_iter()
                    .map(|(path, name, size)| {
                        let stripped = name.strip_prefix("aurora-trace-").unwrap_or(&name);
                        let short = stripped
                            .strip_suffix(".json.gz")
                            .or_else(|| stripped.strip_suffix(".json"))
                            .unwrap_or(stripped)
                            .to_owned();
                        FileEntry {
                            path,
                            name,
                            short,
                            size_text: size_text(size),
                        }
                    })
                    .collect();
                files.sort_by(|a, b| b.name.cmp(&a.name));
                if state.files != files {
                    state.files = files;
                    changed = true;
                }
            }
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                state.files_rx = None;
            }
        }
    }
    if state.files_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
        return changed;
    }
    state.files_at = Some(Instant::now());
    let (tx, rx) = mpsc::channel::<Vec<(PathBuf, String, u64)>>();
    let spawned = std::thread::Builder::new().name("aurora-profile-files".into()).spawn(move || {
        let dir = crate::frame_profile::traces_dir();
        let mut rows = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                if !name.starts_with("aurora-trace-") || !(name.ends_with(".json") || name.ends_with(".json.gz")) {
                    continue;
                }
                let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
                rows.push((ent.path(), name, size));
            }
        }
        let _ = tx.send(rows);
    });
    match spawned {
        Ok(_) => state.files_rx = Some(rx),
        Err(_) => state.files_rx = None,
    }
    changed
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{} MB", aurora_i18n::number_text(&format!("{:.1}", bytes as f64 / 1_000_000.0)))
    } else if bytes >= 1_000 {
        format!("{} KB", aurora_i18n::number_text(&format!("{:.1}", bytes as f64 / 1_000.0)))
    } else {
        format!("{bytes} B")
    }
}

/// The saved-traces sidebar: the viewer's own timestamped traces,
/// newest first; picking one loads it in the background. Hiding the
/// sidebar is the footer toggle's job alone (it is visible in both
/// states) — this header carries no second button for it.
fn sidebar(ui: &mut egui::Ui, p: &Palette, state: &mut ProfileViewerUi) {
    ui.vertical(|ui| {
        // the monitor's section heading, copied: title, then the
        // count as its muted subtitle
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(aurora_i18n::tr!("profile-viewer-files"))
                    .size(12.0)
                    .strong()
                    .color(p.ink),
            );
            if !state.files.is_empty() {
                ui.add_space(4.0);
                let count = aurora_i18n::number(state.files.len() as f64, 0);
                ui.label(RichText::new(count).size(11.0).color(p.muted_dim));
            }
        });
        // the monitor's table filter, copied: only while there is
        // a list to filter
        if !state.files.is_empty() {
            crate::ui::widgets::search_text_edit(ui, p, &mut state.files_filter, |edit| edit.desired_width(168.0));
            ui.add_space(2.0);
        }
        if let Some(load) = &state.loading {
            ui.label(
                RichText::new(format!("{} {}", aurora_i18n::tr!("profile-viewer-loading"), load.name))
                    .size(11.0)
                    .color(p.muted),
            );
        }
        if let Some(e) = &state.load_error {
            ui.label(RichText::new(e.as_str()).size(11.0).color(p.rose));
        }
        let mut clicked: Option<PathBuf> = None;
        let mut pending_delete: Option<PathBuf> = None;
        // the list fills the column (the drop hint keeps its line at
        // the bottom, only while the list is empty); rows outside
        // the viewport allocate their height but paint nothing —
        // laying out their text every frame was the sidebar's whole
        // cost on a long list
        let reserve = if state.files.is_empty() {
            24.0
        } else if state.files_filter.is_empty() {
            4.0
        } else {
            18.0
        };
        let list_h = (ui.available_height() - reserve).max(80.0);
        let needle = state.files_filter.to_lowercase();
        let matched = state
            .files
            .iter()
            .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
            .count();
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("profile-viewer-files")
            .max_width(186.0)
            .max_height(list_h)
            .show_viewport(ui, |ui, viewport| {
                // `viewport` is in the scroll content's coordinates,
                // so a row's place in it is its index times its
                // height, not its screen rect (as the board's
                // virtual rows measure it)
                for (idx, entry) in state
                    .files
                    .iter()
                    .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
                    .enumerate()
                {
                    // a painted row, as the AO sidebar's rows: the
                    // hover (or current) wash, the name elided to
                    // its room, the size at the right in muted ink
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), egui::Sense::click());
                    if resp.clicked() {
                        clicked = Some(entry.path.clone());
                    }
                    let row_top = idx as f32 * 26.0;
                    if row_top + 26.0 <= viewport.top() || row_top >= viewport.bottom() {
                        continue;
                    }
                    let current = state.loaded_path.as_ref() == Some(&entry.path);
                    if current {
                        ui.painter()
                            .rect_filled(rect, ui.visuals().window_corner_radius, p.violet_light.gamma_multiply(0.35));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
                    }
                    let size_galley =
                        ui.painter()
                            .layout_no_wrap(entry.size_text.clone(), FontId::proportional(10.0), Color32::PLACEHOLDER);
                    let size_w = size_galley.size().x;
                    // the size steps left on hover, where the row's
                    // delete button takes the right edge
                    let size_end = if resp.hovered() { rect.right() - 30.0 } else { rect.right() - 8.0 };
                    crate::ui::widgets::paint_row_text(ui.painter(), size_galley, size_end - size_w, rect.center().y, p.muted);
                    let room = (rect.width() - size_w - 24.0).max(20.0);
                    crate::ui::widgets::paint_elided(
                        ui,
                        &entry.short,
                        pos2(rect.left() + 8.0, rect.center().y),
                        room,
                        FontId::proportional(10.0),
                        p.ink,
                    );
                    if resp.hovered() {
                        resp.on_hover_text(format!("{}\n{}", entry.path.display(), entry.size_text));
                        // delete this trace, confirmed in a modal
                        // below: the trash takes the row's right edge
                        // on hover, over the size it just shifted
                        let trect = Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(20.0, 20.0));
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(trect)
                                .layout(egui::Layout::right_to_left(egui::Align::Center)),
                        );
                        if crate::ui::widgets::icon_button(
                            &mut child,
                            p,
                            "trash-filled",
                            aurora_i18n::tr!("profile-viewer-delete-title"),
                            true,
                        ) {
                            pending_delete = Some(entry.path.clone());
                        }
                    }
                }
            });
        if let Some(path) = pending_delete {
            state.confirm_delete = Some(path);
        }
        if let Some(path) = clicked {
            start_load(state, path);
        }
        if state.files.is_empty() {
            ui.label(RichText::new(aurora_i18n::tr!("profile-viewer-drop")).size(10.0).color(p.muted));
        } else if matched == 0 {
            ui.label(
                RichText::new(aurora_i18n::tr!("profile-viewer-files-none"))
                    .size(10.0)
                    .color(p.muted),
            );
        }
    });
    if let Some(path) = state.confirm_delete.clone() {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let mut done = false;
        let mut confirmed = false;
        let response = crate::ui::widgets::Modal::new(egui::Id::unique("profile-viewer-delete")).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("profile-viewer-delete-title"))
                    .size(17.0)
                    .color(p.ink),
            );
            ui.add_space(8.0);
            ui.label(aurora_i18n::tr!("profile-viewer-delete-confirm", name = name.as_str()));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let size = vec2(0.0, 26.0);
                if crate::ui::widgets::action_button(ui, p, "trash-filled", aurora_i18n::tr!("common-delete"), ActionKind::Danger, size)
                    .clicked()
                {
                    confirmed = true;
                    done = true;
                }
                if crate::ui::widgets::action_button(ui, p, "", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    done = true;
                }
            });
        });
        if confirmed {
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    if state.loaded_path.as_ref() == Some(&path) {
                        jump_to_latest(state);
                    }
                    state.files_at = None;
                    state.files_rx = None;
                }
                Err(e) => {
                    let message = e.to_string();
                    state.load_error = Some(aurora_i18n::tr!("profile-viewer-delete-failed", error = message.as_str()));
                }
            }
        }
        if done || response.should_close() {
            state.confirm_delete = None;
        }
    }
}

/// Zoom by a step around the shown centre. A following view changes
/// only its span and keeps following — zoom is not a reason to stop
/// Live; a detached or loaded view zooms its frozen range around
/// the centre. The caller (the footer) must have the cache back in
/// the state: the draw takes it out, and a zoom with no cache would
/// do nothing.
fn zoom_step(state: &mut ProfileViewerUi, factor: f64) {
    if state.follow && state.loaded_name.is_none() {
        state.span_us = zoom_span(state.span_us, factor);
        return;
    }
    let Some(cache) = state.cache.as_ref() else {
        return;
    };
    let bounds = if state.loaded_name.is_some() {
        (cache.first_us, cache.last_us)
    } else {
        (cache.main_first_us, cache.last_us)
    };
    let view = view_range(state, cache);
    let center = view.0 + (view.1 - view.0) / 2;
    state.view = Some(zoom_range(view, center, factor, bounds));
}

/// Fit everything there is to show: the whole loaded file, or the
/// whole retained ring at the widest span, following again.
fn fit_view(state: &mut ProfileViewerUi) {
    state.playing = false;
    if state.loaded_name.is_some() {
        if let Some(cache) = state.cache.as_ref() {
            state.view = Some((cache.first_us, cache.last_us));
        }
        state.follow = false;
    } else {
        state.follow = true;
        state.view = None;
        state.span_us = MAX_SPAN_US;
    }
}

/// Pause following where it stands (the footer's Pause button and
/// the Space key): the shown range becomes a frozen `view` and the
/// snapshot behind it stops refetching, until Jump-to-latest. The
/// caller (the footer) must have the cache back in the state, as
/// `zoom_step` does.
fn pause_view(state: &mut ProfileViewerUi) {
    if state.playing {
        state.playing = false;
        return;
    }
    if state.follow && state.loaded_name.is_none() {
        if let Some(cache) = state.cache.as_ref() {
            state.view = Some(view_range(state, cache));
        }
        state.follow = false;
    }
}

/// Reattach to the newest slices at the current span (the footer's
/// Jump-to-latest, and the End key), discarding a loaded file. The
/// cached snapshot is dropped so the next fetch follows at once.
fn jump_to_latest(state: &mut ProfileViewerUi) {
    state.playing = false;
    state.loaded_name = None;
    state.loaded_path = None;
    state.cache = None;
    state.last_fetch = None;
    state.last_version = None;
    state.last_fetch_span = None;
    state.view = None;
    state.picked = None;
    state.follow = true;
    state.span_us = state.span_us.clamp(MIN_SPAN_US, MAX_SPAN_US);
}

/// Play a paused view forward toward the tail (the footer's Play
/// button and the Space key): the body's advance walks `view`
/// forward at real-time pace while fetching resumes behind it,
/// until it arrives and following takes over at the played span.
/// The caller (the footer) must have the cache back in the state.
fn play_view(state: &mut ProfileViewerUi) {
    if state.loaded_name.is_some() || state.follow {
        return;
    }
    if let Some(cache) = state.cache.as_ref() {
        let view = view_range(state, cache);
        state.span_us = (view.1 - view.0).clamp(MIN_SPAN_US, MAX_SPAN_US);
    }
    state.playing = true;
    state.play_last = Some(Instant::now());
}

/// Refresh the search matches if the text or snapshot moved.
fn refresh_search(state: &mut ProfileViewerUi, cache: &Cache) {
    if state.search_dirty || state.search_gen != state.cache_gen {
        state.search_matches = find_matches(cache, &state.search_text);
        state.search_gen = state.cache_gen;
        state.search_dirty = false;
        if state.search_pos.is_some_and(|pos| pos >= state.search_matches.len()) {
            state.search_pos = None;
        }
    }
}

/// Jump to the next (`dir > 0`) or previous match, framing its
/// frame and detaching, as a double-click would.
fn search_jump(state: &mut ProfileViewerUi, cache: &Cache, dir: i32) {
    refresh_search(state, cache);
    let len = state.search_matches.len();
    if len == 0 {
        return;
    }
    let pos = match (state.search_pos, dir < 0) {
        (None, false) => 0,
        (None, true) => len - 1,
        (Some(pos), false) => (pos + 1) % len,
        (Some(pos), true) => (pos + len - 1) % len,
    };
    state.search_pos = Some(pos);
    let idx = state.search_matches[pos];
    state.picked = Some(idx);
    state.view = Some(frame_view(cache, &cache.events[idx]));
    state.follow = false;
    state.playing = false;
}

/// One flush column of the window, as the AO window lays its board:
/// a child ui clipped to its rect, inset by the margin.
fn column(ui: &mut egui::Ui, salt: &str, rect: Rect, margin: egui::Margin, body: impl FnOnce(&mut egui::Ui)) {
    let inner = rect - margin;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    body(&mut child);
}

/// Export the shown window as SVG: build it here (the cache is
/// back in the state for the footer), then hand it to the source,
/// which asks where to save it and writes it off the drawing path,
/// reporting the outcome back to the window.
fn export_svg(state: &mut ProfileViewerUi, p: &Palette, source: &mut dyn ProfileSource) {
    let Some(cache) = state.cache.as_ref() else {
        return;
    };
    let view = view_range(state, cache);
    let svg = build_svg(
        cache,
        view,
        p,
        state.plot_size.0,
        state.plot_row_h,
        state.lanes_visible,
        state.axis_absolute,
    );
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (tx, rx) = mpsc::channel();
    state.export_rx = Some(rx);
    state.export_outcome = None;
    source.export_svg(svg, format!("aurora-profile-{secs}.svg"), tx, &mut state.export_dialog);
}

/// The footer, as Area Search's: the sidebar and axis toggles,
/// status dot and count (or the picked slice's line) at the left,
/// the transport at the right — Pause/Play, Jump-to-latest (Back
/// to live for a loaded file), search, export, fit, zoom out, the
/// span slider, and zoom in. This row is the window's only
/// transport: there is no toolbar above the plot any more.
fn footer_row(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut ProfileViewerUi,
    source: &mut dyn ProfileSource,
    status: &str,
    detail: &str,
    picked_line: Option<&str>,
    shown_span: &str,
) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let size = vec2(0.0, 26.0);
            // inserted right-to-left, so this order reads left to
            // right as: pause/play, jump, search, export, fit,
            // zoom out, span slider, zoom in
            let following_ring = state.follow && state.loaded_name.is_none();
            if crate::ui::widgets::action_button_if(
                ui,
                p,
                "zoom-in-filled",
                "",
                ActionKind::Flat,
                size,
                !(following_ring && state.span_us <= MIN_SPAN_US),
            )
            .on_hover_text(aurora_i18n::tr!("profile-viewer-zoom-in"))
            .clicked()
            {
                zoom_step(state, 2.0);
            }
            // the span slider: dragging it sets the span directly
            // (log scale), following or detached alike
            let cur_span = if following_ring {
                state.span_us
            } else if let Some(cache) = state.cache.as_ref() {
                let view = view_range(state, cache);
                view.1 - view.0
            } else {
                state.span_us
            };
            let mut span_f = cur_span as f64;
            ui.spacing_mut().slider_width = 90.0;
            let slider = egui::Slider::new(&mut span_f, (MIN_SPAN_US as f64)..=(MAX_SPAN_US as f64))
                .logarithmic(true)
                .show_value(false);
            if ui.add(slider).on_hover_text(shown_span.to_owned()).changed() {
                let target = (span_f as u64).clamp(MIN_SPAN_US, MAX_SPAN_US);
                if following_ring {
                    state.span_us = target;
                } else if let Some(cache) = state.cache.as_ref() {
                    let view = view_range(state, cache);
                    let bounds = if state.loaded_name.is_some() {
                        (cache.first_us, cache.last_us)
                    } else {
                        (cache.main_first_us, cache.last_us)
                    };
                    let center = view.0 + (view.1 - view.0) / 2;
                    let factor = (view.1 - view.0).max(1) as f64 / target.max(1) as f64;
                    state.view = Some(zoom_range(view, center, factor, bounds));
                    state.playing = false;
                }
            }
            if crate::ui::widgets::action_button_if(
                ui,
                p,
                "zoom-out-filled",
                "",
                ActionKind::Flat,
                size,
                !(following_ring && state.span_us >= MAX_SPAN_US),
            )
            .on_hover_text(aurora_i18n::tr!("profile-viewer-zoom-out"))
            .clicked()
            {
                zoom_step(state, 0.5);
            }
            if crate::ui::widgets::action_button(ui, p, "maximize", "", ActionKind::Flat, size)
                .on_hover_text(aurora_i18n::tr!("profile-viewer-fit"))
                .clicked()
            {
                fit_view(state);
            }
            if crate::ui::widgets::action_button_if(
                ui,
                p,
                "file-download-filled",
                "",
                ActionKind::Flat,
                size,
                state.cache.is_some() && state.export_rx.is_none(),
            )
            .on_hover_text(aurora_i18n::tr!("profile-viewer-export-svg"))
            .clicked()
            {
                export_svg(state, p, source);
            }
            if crate::ui::widgets::action_button(ui, p, "search-filled", "", ActionKind::Flat, size)
                .on_hover_text(aurora_i18n::tr!("profile-viewer-search"))
                .clicked()
            {
                state.search_open = !state.search_open;
                if state.search_open {
                    state.search_focus_req = true;
                    state.search_dirty = true;
                }
            }
            let pie_kind = if state.pie_open { ActionKind::Primary } else { ActionKind::Flat };
            if crate::ui::widgets::action_button(ui, p, "chart-pie-filled", "", pie_kind, size)
                .on_hover_text(aurora_i18n::tr!("profile-viewer-pie"))
                .clicked()
            {
                state.pie_open = !state.pie_open;
            }
            if !state.follow {
                // detached from the ring, or showing a loaded file:
                // either way the way back is the newest slices
                let (label, tip) = if state.loaded_name.is_some() {
                    (
                        aurora_i18n::tr!("profile-viewer-back-to-live"),
                        aurora_i18n::tr!("profile-viewer-back-to-live-tip"),
                    )
                } else {
                    (
                        aurora_i18n::tr!("profile-viewer-jump-latest"),
                        aurora_i18n::tr!("profile-viewer-jump-latest-tip"),
                    )
                };
                if crate::ui::widgets::action_button(ui, p, "player-skip-forward-filled", label, ActionKind::Flat, size)
                    .on_hover_text(tip)
                    .clicked()
                {
                    jump_to_latest(state);
                }
            }
            if !state.follow && !state.playing && state.loaded_name.is_none() {
                let label = aurora_i18n::tr!("profile-viewer-play");
                if crate::ui::widgets::action_button(ui, p, "player-play-filled", label, ActionKind::Flat, size)
                    .on_hover_text(aurora_i18n::tr!("profile-viewer-play-tip"))
                    .clicked()
                {
                    play_view(state);
                }
            }
            if (state.follow || state.playing) && state.loaded_name.is_none() {
                let label = aurora_i18n::tr!("profile-viewer-pause");
                if crate::ui::widgets::action_button(ui, p, "player-pause-filled", label, ActionKind::Flat, size)
                    .on_hover_text(aurora_i18n::tr!("profile-viewer-pause-tip"))
                    .clicked()
                {
                    pause_view(state);
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (icon, tip) = if state.sidebar_open {
                    (
                        "layout-sidebar-left-collapse-filled",
                        aurora_i18n::tr!("profile-viewer-sidebar-hide"),
                    )
                } else {
                    ("layout-sidebar-left-expand-filled", aurora_i18n::tr!("profile-viewer-sidebar-show"))
                };
                if crate::ui::widgets::icon_button(ui, p, icon, tip, true) {
                    state.sidebar_open = !state.sidebar_open;
                }
                if crate::ui::widgets::icon_toggle(
                    ui,
                    p,
                    "clock-filled",
                    aurora_i18n::tr!("profile-viewer-axis-toggle"),
                    state.axis_absolute,
                ) {
                    state.axis_absolute = !state.axis_absolute;
                }
                let dot = if state.loaded_name.is_some() || (state.follow && !state.playing) {
                    if state.loaded_name.is_some() { p.violet } else { p.success }
                } else if state.playing {
                    p.success
                } else {
                    p.muted
                };
                crate::ui::widgets::status_dot(ui, dot);
                // the picked slice keeps its line here until another
                // is picked; the counts return when nothing is picked
                let text = match picked_line {
                    Some(line) => RichText::new(line).size(11.5).color(p.ink),
                    None => RichText::new(status).size(11.5).color(p.muted),
                };
                if ui.available_width() > 40.0 {
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(detail.to_owned());
                }
            });
        });
    });
}

/// Apply a snapshot laid on the spot (inline in the floater when
/// its lay worker is down, or by the viewer process for the hosted
/// window): a fresh recording's epoch replaces the old view, as
/// [`poll_lay`] does for a worker result.
fn apply_live(state: &mut ProfileViewerUi, version: LiveVersion, span: u64, live: LiveTrace) {
    let fresh_epoch = state.cache.as_ref().is_none_or(|c| c.epoch != Some(live.epoch));
    if fresh_epoch {
        state.view = None;
        state.follow = true;
        state.playing = false;
    }
    state.cache = Some(Cache::absorb(live));
    state.picked = None;
    state.last_version = Some(version);
    state.last_fetch_span = Some(span);
    state.cache_gen += 1;
}

/// Start the layout worker if it is not up: it clones nothing, it
/// only lays what it is sent and builds the plot cache (packing
/// and indexing included), so neither the laying nor the cache
/// build runs on the frame thread. Returns false once the worker
/// has failed, leaving the inline fetch as the path.
fn ensure_lay_worker(state: &mut ProfileViewerUi) -> bool {
    if state.lay_failed {
        return false;
    }
    if state.lay_tx.is_some() {
        return true;
    }
    let (data_tx, data_rx) = mpsc::channel::<(LiveVersion, u64, crate::profile_trace::LiveData)>();
    let (res_tx, res_rx) = mpsc::channel::<(LiveVersion, u64, Cache)>();
    match std::thread::Builder::new().name("aurora-profile-lay".into()).spawn(move || {
        while let Ok((version, span, data)) = data_rx.recv() {
            let cache = Cache::absorb(data.lay());
            if res_tx.send((version, span, cache)).is_err() {
                break;
            }
        }
    }) {
        Ok(_handle) => {
            state.lay_tx = Some(data_tx);
            state.lay_rx = Some(res_rx);
            true
        }
        Err(_) => {
            state.lay_failed = true;
            false
        }
    }
}

/// Apply a finished layout if one is waiting and still wanted (the
/// same version and fetch span that were sent, still following the
/// ring). A result that arrives stale — zoomed away from, detached,
/// or superseded by a loaded file — is dropped. Returns whether a
/// cache was applied.
fn poll_lay(state: &mut ProfileViewerUi) -> bool {
    let Some(rx) = state.lay_rx.as_ref() else {
        return false;
    };
    match rx.try_recv() {
        Ok((version, span, cache)) => {
            if state.lay_pending != Some((version, span)) {
                return false;
            }
            state.lay_pending = None;
            if !(state.follow || state.playing) || state.loaded_name.is_some() {
                return false;
            }
            let fresh_epoch = state.cache.as_ref().is_none_or(|c| c.epoch != cache.epoch);
            if fresh_epoch {
                state.view = None;
                state.follow = true;
                state.playing = false;
            }
            state.cache = Some(cache);
            state.picked = None;
            state.last_version = Some(version);
            state.last_fetch_span = Some(span);
            state.cache_gen += 1;
            true
        }
        Err(mpsc::TryRecvError::Empty) => false,
        Err(mpsc::TryRecvError::Disconnected) => {
            state.lay_failed = true;
            state.lay_tx = None;
            state.lay_rx = None;
            state.lay_pending = None;
            false
        }
    }
}

/// A note centred in the column (the resource monitor's measuring
/// state, copied): recording off and waiting-for-frames read as
/// states of the whole page, not a label stuck at its top.
fn centered_note(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space((ui.available_height() / 2.0 - 8.0).max(0.0));
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).size(12.0).color(p.muted));
    });
}

fn body(ui: &mut egui::Ui, p: &Palette, state: &mut ProfileViewerUi, source: &mut dyn ProfileSource) {
    sync_recording(state, source.recording());
    if let Some(error) = &state.recording_error {
        ui.colored_label(p.rose, aurora_i18n::tr!("dev-toolbox-p7-failed", error = error.as_str()));
    }
    poll_load(state, ui.ctx());
    // the floater's save dialog polls across draws (its future
    // lives in the state, not in the per-draw source): while it
    // stands, keep repainting at a poll pace to reach its answer
    if poll_export_dialog(&mut state.export_dialog) {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    // a load or scan finishing between draws must wake the
    // window itself: while either is pending, keep repainting at
    // a poll pace (a paused window schedules nothing otherwise)
    if state.loading.is_some() || state.files_rx.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    if let Some(rx) = state.export_rx.as_ref() {
        match rx.try_recv() {
            Ok(outcome) => {
                state.export_outcome = Some(outcome);
                state.export_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(Duration::from_millis(100)),
            Err(mpsc::TryRecvError::Disconnected) => {
                state.export_rx = None;
            }
        }
    }
    if let Some(ExportOutcome::Failed(error)) = &state.export_outcome {
        ui.colored_label(p.rose, aurora_i18n::tr!("profile-viewer-export-failed", error = error.as_str()));
    }
    if state.sidebar_open && refresh_files(state) {
        ui.ctx().request_repaint();
    }
    // a trace file dropped on the window loads like a sidebar pick
    let dropped = ui
        .ctx()
        .input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))
        .filter(|p| p.to_string_lossy().ends_with(".json") || p.to_string_lossy().ends_with(".json.gz"));
    if let Some(path) = dropped {
        start_load(state, path);
    }
    // one fetch pace, focused or not (see REFRESH): an unfocused
    // timeline is still watched at a glance
    let interval = REFRESH;
    // flush columns like the AO board: the darker sidebar bar, then
    // the page holding the plot and its footer transport. There is
    // no toolbar row above the plot: recording is the title-bar
    // switch, and following, span, and zoom all live in the footer.
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, egui::Sense::hover());
    let side_w = if state.sidebar_open { SIDEBAR_W } else { 0.0 };
    let side = Rect::from_min_size(full.min, vec2(side_w, full.height()));
    let main = Rect::from_min_max(pos2(side.right(), full.top()), full.max);
    if side_w > 0.0 {
        ui.painter().rect_filled(side, CornerRadius::ZERO, p.bar);
        column(ui, "profile_viewer_sidebar", side, egui::Margin::symmetric(10, 12), |ui| {
            sidebar(ui, p, state);
        });
    }
    // no top margin: the plot's top edge lines up with the sidebar
    // bar's (both flush under the title bar, as the AO columns are),
    // instead of sitting a margin below it
    column(
        ui,
        "profile_viewer_main",
        main,
        egui::Margin {
            left: 14,
            right: 14,
            top: 0,
            bottom: 12,
        },
        |ui| {
            if !state.recording.on && state.loaded_name.is_none() {
                // the footer still draws (as on the empty-snapshot
                // path below): with the sidebar folded it holds
                // the only toggle that brings it back, and a
                // recording-off note must not strand the user
                let (mut above, footer) = crate::ui::widgets::above_footer(ui);
                centered_note(&mut above, p, aurora_i18n::tr!("profile-viewer-off"));
                let off = aurora_i18n::tr!("profile-viewer-off").to_owned();
                let shown = span_text(0);
                footer.show(ui, |ui| footer_row(ui, p, state, source, &off, &off, None, &shown));
                return;
            }
            // Fetch while following, four times a second focused
            // or not, and only when the recording moved (or the
            // fetch span changed): the
            // version check is a counter read, the samples are
            // cloned here, and the laying itself runs on the worker
            // — none of it (beyond the cheap clone) is charged to
            // the u_perf segment this window draws in. A detached
            // view keeps its snapshot untouched (a loaded file is
            // never refetched).
            let mut fetched = poll_lay(state);
            if (state.follow || state.playing) && state.loaded_name.is_none() {
                let version = source.live_version();
                let wanted = fetch_span(state.span_us);
                let span_changed = state.last_fetch_span != Some(wanted);
                let due = state.lay_pending.is_none()
                    && (state.cache.is_none() || span_changed || state.last_fetch.is_none_or(|t| t.elapsed() >= interval));
                if due {
                    state.last_fetch = Some(Instant::now());
                    let unchanged = state.cache.is_some() && !span_changed && version.is_some() && version == state.last_version;
                    if !unchanged && let Some((snap_version, snap)) = source.snapshot(wanted) {
                        match snap {
                            Snapshot::Data(data) if !state.lay_failed && ensure_lay_worker(state) => {
                                match state.lay_tx.as_ref() {
                                    Some(tx) if tx.send((snap_version, wanted, data)).is_ok() => {
                                        state.lay_pending = Some((snap_version, wanted));
                                    }
                                    _ => {
                                        // the worker died sending: latch
                                        // it down and lay the next fetch
                                        // inline (see poll_lay)
                                        state.lay_failed = true;
                                        state.lay_tx = None;
                                        state.lay_rx = None;
                                        state.lay_pending = None;
                                    }
                                }
                            }
                            Snapshot::Data(data) => {
                                // no lay worker (it failed to start or
                                // stopped answering): lay inline rather
                                // than show nothing
                                apply_live(state, snap_version, wanted, data.lay());
                                fetched = true;
                            }
                            Snapshot::Laid(live) => {
                                apply_live(state, snap_version, wanted, live);
                                fetched = true;
                            }
                        }
                    }
                }
                // Only a fetch that brought new slices (or one in
                // flight whose result is worth polling for) schedules
                // the next repaint: an unchanged recording must not
                // keep the whole viewer repainting on its own.
                if fetched {
                    ui.ctx().request_repaint_after(interval);
                } else if state.lay_pending.is_some() || source.poll_fetch() {
                    ui.ctx().request_repaint_after(REFRESH);
                }
                if state.playing {
                    // playing walks the view every frame, not at
                    // the fetch pace
                    ui.ctx().request_repaint();
                }
            }
            // a playing view advances at real-time pace toward the
            // newest slices (fetching behind it, above), then
            // following takes over on arrival
            if state.playing && !state.follow && state.loaded_name.is_none() {
                let arrived = if let Some(cache) = state.cache.as_ref() {
                    let now = Instant::now();
                    let dt = state.play_last.map(|t| now.duration_since(t)).unwrap_or_default();
                    let bounds = (cache.main_first_us, cache.last_us);
                    let cur = state.view.unwrap_or(bounds);
                    let adv = dt.as_micros().min(250_000) as i64;
                    let next = pan_range(cur, adv, bounds);
                    state.view = Some(next);
                    next.1 >= bounds.1
                } else {
                    false
                };
                state.play_last = Some(Instant::now());
                if arrived {
                    state.follow = true;
                    state.playing = false;
                    state.view = None;
                }
            }
            // taken out for the draw, so the draw may also change the view
            if state.cache.as_ref().is_none_or(|cache| cache.events.is_empty()) {
                // the footer still draws (Back to live must stay
                // reachable): an empty snapshot is a state, not a
                // dead end with no way back to the ring
                let (mut above, footer) = crate::ui::widgets::above_footer(ui);
                centered_note(&mut above, p, aurora_i18n::tr!("profile-viewer-waiting"));
                let waiting = aurora_i18n::tr!("profile-viewer-waiting").to_owned();
                let shown = span_text(0);
                footer.show(ui, |ui| footer_row(ui, p, state, source, &waiting, &waiting, None, &shown));
                return;
            }
            let cache = state.cache.take().expect("checked above");
            let (mut above, footer) = crate::ui::widgets::above_footer(ui);
            let (status, mut detail, picked_line, shown_span) = draw(&mut above, p, state, &cache);
            // back in the state before the footer draws, so its zoom and
            // fit buttons act on the snapshot they were drawn under
            state.cache = Some(cache);
            // the resource monitor's status-bar honesty, copied: what
            // this segment costs per frame (its own u_perf average),
            // and the last export's file, in the status detail
            if let Some(cost_ms) = source.ui_perf_ms() {
                let cost = crate::ui::monitor::fmt::ms(f64::from(cost_ms));
                detail.push('\n');
                detail.push_str(&aurora_i18n::tr!("profile-viewer-status-cost", cost = cost.as_str()));
            }
            if let Some(ExportOutcome::Saved(file)) = &state.export_outcome {
                detail.push('\n');
                detail.push_str(&aurora_i18n::tr!("profile-viewer-exported", file = file.as_str()));
            }
            footer.show(ui, |ui| {
                footer_row(ui, p, state, source, &status, &detail, picked_line.as_deref(), &shown_span)
            });
        },
    );
}

fn view_range(state: &ProfileViewerUi, cache: &Cache) -> (u64, u64) {
    let range = if state.follow && state.loaded_name.is_none() {
        (cache.last_us.saturating_sub(state.span_us), cache.last_us)
    } else {
        state.view.unwrap_or((cache.first_us, cache.last_us))
    };
    let span = range.1.saturating_sub(range.0).max(MIN_SPAN_US);
    if state.follow && state.loaded_name.is_none() {
        // the end stays pinned to the live edge even when the
        // recording is shorter than the minimum span
        (range.1.saturating_sub(span), range.1)
    } else {
        (range.0, range.0.saturating_add(span))
    }
}

/// The labelled ms of a slice (locale decimal).
fn ms_text(us: u64) -> String {
    aurora_i18n::number_text(&format!("{:.3}", us as f64 / 1000.0))
}

/// Draw the plot and minimap; returns the footer's status text,
/// its tooltip detail (status, loaded file, and picked slice), the
/// picked slice's own line for the footer, and the shown span. When
/// the minimum layout (rows at [`ROW_H_MIN`], the minimap and the pie
/// card) cannot fit the window height, the column scrolls instead of
/// clipping the lower panels away.
fn draw(ui: &mut egui::Ui, p: &Palette, state: &mut ProfileViewerUi, cache: &Cache) -> (String, String, Option<String>, String) {
    let spacing = ui.spacing().item_spacing.y;
    let lanes_min: f32 = LANES
        .iter()
        .enumerate()
        .map(|(i, _)| {
            if state.lanes_visible[i] {
                cache.lane_rows[i].max(1) as f32 * ROW_H_MIN + LANE_GAP
            } else {
                16.0
            }
        })
        .sum();
    let plot_min = AXIS_H + lanes_min - LANE_GAP;
    let minimap_min = 22.0 + spacing;
    // the pie card's real height for the slices and graph in view: the
    // legend grows with the slice count, so the scroll area must start
    // before the card can clip
    let (view_start, view_end) = view_range(state, cache);
    let pie_slices = if state.pie_open {
        capped_pie_slices(pie_totals(cache, (view_start, view_end)))
    } else {
        Vec::new()
    };
    let pie_frames = if state.pie_open {
        frame_series(cache, (view_start, view_end))
    } else {
        (Vec::new(), Vec::new())
    };
    let pie_card_h = if state.pie_open {
        pie_card_height(pie_slices.len(), pie_frames.0.len() >= 2)
    } else {
        0.0
    };
    let pie_min = if state.pie_open { pie_card_h + spacing } else { 0.0 };
    let available = ui.available_height();
    if plot_min + minimap_min + pie_min > available {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("profile-viewer-overflow")
            .max_height(available)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                draw_column(ui, p, state, cache, (view_start, view_end), &pie_slices, &pie_frames, pie_card_h)
            })
            .inner
    } else {
        draw_column(ui, p, state, cache, (view_start, view_end), &pie_slices, &pie_frames, pie_card_h)
    }
}

/// Height of the pie card for its slice count and whether the frame graph
/// shows: the donut, the legend's rows, or the graph, whichever is tallest.
fn pie_card_height(slices: usize, graph: bool) -> f32 {
    let content = 92.0f32.max(slices as f32 * 18.0).max(if graph { 62.0 } else { 0.0 });
    16.0 + 20.0 + content
}

#[allow(clippy::too_many_arguments)]
fn draw_column(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut ProfileViewerUi,
    cache: &Cache,
    (view_start, view_end): (u64, u64),
    pie_slices: &[(crate::ui::monitor::model::RowId, u64)],
    pie_frames: &(Vec<f64>, Vec<u64>),
    pie_card_h: f32,
) -> (String, String, Option<String>, String) {
    let span = (view_end - view_start).max(1);
    // rows sized to the height the plot actually has (the minimap
    // takes its share below, always, so nothing pops in or out):
    // taller windows show taller rows, shorter ones shrink rows
    // instead of clipping the last lane away under the footer.
    // Pan and zoom clamp to the fetched main range (`bounds`); a
    // loaded file navigates over its whole file range instead (its
    // first slice can sit on a render lane the main range excludes)
    let bounds = if state.loaded_name.is_some() {
        (cache.first_us, cache.last_us)
    } else {
        (cache.main_first_us, cache.last_us)
    };
    let minimap_h = 22.0 + ui.spacing().item_spacing.y;
    // the pie card's slices and height were worked out before the rows
    // are sized: open, it sits below the minimap in the layout (not over
    // the plot), and the plot rows shrink to fit it
    let pie_reserve = if state.pie_open {
        pie_card_h + ui.spacing().item_spacing.y
    } else {
        0.0
    };
    let rows_total: usize = LANES
        .iter()
        .enumerate()
        .filter(|(i, _)| state.lanes_visible[*i])
        .map(|(i, _)| cache.lane_rows[i].max(1))
        .sum();
    let row_h = row_height(ui.available_height() - minimap_h - pie_reserve, rows_total);
    // band heights as an array, not a closure over the state: the
    // lane toggle mutates `lanes_visible` mid-draw, and a closure
    // borrowing it would forbid exactly that
    let mut band_hs = [0.0f32; LANES.len()];
    for (i, _) in LANES.iter().enumerate() {
        band_hs[i] = if state.lanes_visible[i] {
            cache.lane_rows[i].max(1) as f32 * row_h + LANE_GAP
        } else {
            16.0
        };
    }
    let plot_h = AXIS_H + band_hs.iter().sum::<f32>() - LANE_GAP;
    let width = ui.available_width().max(200.0);
    state.plot_size = (width, plot_h);
    state.plot_row_h = row_h;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, plot_h), Sense::click_and_drag());
    if resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, ui.visuals().window_corner_radius, p.field);
    // the resource monitor's card border (draw::card), so the plot
    // reads as a surface set into the page like its cards do
    painter.rect_stroke(
        rect,
        ui.visuals().window_corner_radius,
        crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.raised)),
        egui::StrokeKind::Inside,
    );
    let x0 = rect.left() + LABEL_W;
    let x1 = rect.right() - 8.0;
    let plot_w = (x1 - x0).max(1.0);
    let x_at = |t: u64| x0 + ((t.saturating_sub(view_start) as f64 / span as f64) * plot_w as f64) as f32;
    let t_at = |x: f32| view_start + ((x - x0) as f64 / plot_w as f64 * span as f64).clamp(0.0, span as f64) as u64;
    // time grid and its marks: relative to the view's start (the
    // first mark carries the unit instead of a second "0"), or
    // absolute from the recording's epoch when toggled — then the
    // ticks anchor to whole steps and the first carries the unit
    let step = tick_step(span);
    let tick_font = FontId::proportional(9.0);
    let in_seconds = span >= 1_000_000;
    let fmt_tick = |value_us: u64| {
        if in_seconds {
            let secs = value_us as f64 / 1_000_000.0;
            if secs.fract() == 0.0 {
                format!("{secs:.0}")
            } else {
                format!("{secs:.1}")
            }
        } else {
            format!("{:.0}", value_us as f64 / 1000.0)
        }
    };
    let mut tick = if state.axis_absolute {
        view_start.div_ceil(step) * step
    } else {
        view_start
    };
    let mut first_tick = true;
    while tick <= view_end {
        let x = x_at(tick);
        painter.line_segment(
            [pos2(x, rect.top() + AXIS_H), pos2(x, rect.bottom())],
            egui::Stroke::new(1.0, p.muted_dim.gamma_multiply(0.35)),
        );
        let label = if state.axis_absolute {
            let unit = if in_seconds { "s" } else { "ms" };
            if first_tick {
                format!("{}{unit}", fmt_tick(tick))
            } else {
                fmt_tick(tick)
            }
        } else if tick == view_start {
            if in_seconds { "s" } else { "ms" }.to_owned()
        } else {
            fmt_tick(tick - view_start)
        };
        painter.text(pos2(x, rect.top() + 2.0), Align2::CENTER_TOP, label, tick_font.clone(), p.muted);
        first_tick = false;
        match tick.checked_add(step) {
            Some(next) => tick = next,
            None => break,
        }
    }
    let lane_font = FontId::proportional(10.0);
    // lane labels are painted every frame, outside the cached
    // build below: they were part of that build, so replay frames
    // (most of them) skipped them and the left-hand text vanished
    // between rebuilds. Each carries its family's colour chip,
    // and double-clicking a label hides or shows its lane (the
    // dimmed label stays so it can be brought back).
    let mut lane_toggled = false;
    {
        let mut label_y = rect.top() + AXIS_H;
        for (lane_i, &(lane_id, lane_label)) in LANES.iter().enumerate() {
            let visible = state.lanes_visible[lane_i];
            let bh = band_hs[lane_i];
            let cy = if visible { label_y + row_h / 2.0 } else { label_y + bh / 2.0 };
            let chip = Rect::from_min_size(pos2(rect.left() + 8.0, cy - 4.0), vec2(8.0, 8.0));
            let chip_color = if visible {
                lane_chip_color(p, lane_id)
            } else {
                p.muted_dim.gamma_multiply(0.5)
            };
            painter.rect_filled(chip, ui.visuals().window_corner_radius, chip_color);
            painter.text(
                pos2(rect.left() + 24.0, cy),
                Align2::LEFT_CENTER,
                lane_label,
                lane_font.clone(),
                if visible { p.muted } else { p.muted_dim },
            );
            let gutter = Rect::from_min_size(pos2(rect.left(), label_y), vec2(LABEL_W, bh));
            let gresp = ui.interact(gutter, ui.scope_id().with(("profile-lane", lane_i)), Sense::click());
            if gresp.double_clicked() {
                state.lanes_visible[lane_i] = !visible;
                lane_toggled = true;
            }
            if gresp.hovered() {
                gresp.on_hover_text(aurora_i18n::tr!("profile-viewer-lane-toggle"));
            }
            label_y += bh;
        }
    }
    let key = PlotKey {
        generation: state.cache_gen,
        view_start,
        view_end,
        width: rect.width().to_bits(),
        height: rect.height().to_bits(),
        origin_x: rect.min.x.to_bits(),
        origin_y: rect.min.y.to_bits(),
        row_h: row_h.to_bits(),
        palette: palette_hash(p),
        font: crate::ui::fonts::installed_at(ui.ctx()).unwrap_or(0),
        lanes_mask: LANES
            .iter()
            .enumerate()
            .fold(0u8, |mask, (i, _)| if state.lanes_visible[i] { mask | (1 << i) } else { mask }),
    };
    if state.plot_key.as_ref() == Some(&key) {
        // the same snapshot, view, and size as last build: replay
        // the cached meshes (and the labels below) instead of
        // walking every visible slice again — at 2 s that walk,
        // with its per-slice colour hash and label layouts, was
        // most of what an open profiler cost per frame
        for mesh in &state.plot_meshes {
            painter.add(mesh.clone());
        }
    } else {
        state.hits.clear();
        state.plot_meshes.clear();
        state.plot_labels.clear();
        state.plot_frame_xs.clear();
        let mut frames_in_view = 0usize;
        let mut band_y = rect.top() + AXIS_H;
        for (lane_i, _) in LANES.iter().enumerate() {
            let h = band_hs[lane_i];
            if !state.lanes_visible[lane_i] {
                band_y += h;
                continue;
            }
            // only this lane's slices in (or overlapping into) the view:
            // binary search to the view's end, and back to the first
            // slice whose prefix-maximum end reaches the view start —
            // however far back a long hitch began, it reaches here
            let list = &cache.by_lane[lane_i];
            let hi = list.partition_point(|&i| cache.events[i].start_us < view_end);
            let lo = cache.lane_end_prefix[lane_i][..hi].partition_point(|&furthest| furthest <= view_start);
            // the lane's slices as one mesh, not a filled rect each: a
            // zoomed-out view holds tens of thousands of slices, and
            // this window's own painting is charged to the u_perf
            // segment it measures, so one shape per lane (labels are
            // laid over it afterwards) is the difference between the
            // profiler noticing itself and not
            let mut mesh = egui::Mesh::default();
            for &i in &list[lo..hi] {
                let ev = &cache.events[i];
                if ev.dur_us == 0 {
                    continue;
                }
                let ev_end = ev.start_us + ev.dur_us;
                if ev_end <= view_start || ev.start_us >= view_end {
                    continue;
                }
                if lane_i == 0 && ev.name == "frame" {
                    frames_in_view += 1;
                    if ev.start_us > view_start {
                        state.plot_frame_xs.push(x_at(ev.start_us));
                    }
                }
                let sx = x_at(ev.start_us).max(x0);
                // a slice narrower than a pixel still draws one pixel
                // wide: at a zoomed-out view its whole row would
                // otherwise read as missing
                let ex = x_at(ev_end).min(x1).max((sx + 1.0).min(x1));
                if ex - sx < 0.5 {
                    continue;
                }
                let y = band_y + cache.rows[i] as f32 * row_h + 1.0;
                let r = Rect::from_min_max(pos2(sx, y), pos2(ex, y + (row_h - 2.0).max(1.0)));
                let color = slice_color(p, ev, cache.rows[i]);
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(r.left_top(), color);
                mesh.colored_vertex(r.right_top(), color);
                mesh.colored_vertex(r.right_bottom(), color);
                mesh.colored_vertex(r.left_bottom(), color);
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
                state.hits.push((r, i));
                if ex - sx >= 52.0 {
                    let lx = sx + 3.0;
                    let cy = y + (row_h - 2.0).max(1.0) / 2.0;
                    let galley = painter.layout_no_wrap(ev.name.to_string(), FontId::proportional(9.0), Color32::PLACEHOLDER);
                    if galley.size().x + 6.0 <= ex - sx {
                        state.plot_labels.push((galley, lx, cy, p.bar));
                    }
                }
            }
            if !mesh.vertices.is_empty() {
                painter.add(mesh.clone());
                state.plot_meshes.push(mesh);
            }
            band_y += h;
        }
        state.shown_frames = frames_in_view;
        state.plot_key = Some(key);
    }
    // frame boundary lines over the slices (stronger than the time
    // grid, which is arbitrary): where each frame in view begins
    for x in &state.plot_frame_xs {
        painter.line_segment(
            [pos2(*x, rect.top() + AXIS_H), pos2(*x, rect.bottom())],
            egui::Stroke::new(1.0, p.muted_dim.gamma_multiply(0.55)),
        );
    }
    for (galley, lx, cy, color) in &state.plot_labels {
        crate::ui::widgets::paint_row_text(&painter, galley.clone(), *lx, *cy, *color);
    }
    // the live edge: a following view's right side is where the
    // recording is now, marked so the stream reads at a glance
    if state.follow && state.loaded_name.is_none() {
        painter.line_segment(
            [pos2(x1 - 1.0, rect.top() + AXIS_H), pos2(x1 - 1.0, rect.bottom())],
            egui::Stroke::new(2.0, p.violet),
        );
    }
    // search: matches outlined over the plot, and the field itself
    // overlaid at its top centre while open. `search_typing` (the
    // field has the keyboard) is what keeps plot shortcuts out of
    // the query text.
    let mut search_typing = false;
    if state.search_open {
        refresh_search(state, cache);
        let mut tops = [0.0f32; LANES.len()];
        let mut ty = rect.top() + AXIS_H;
        for (i, _) in LANES.iter().enumerate() {
            tops[i] = ty;
            ty += band_hs[i];
        }
        let lo = state.search_matches.partition_point(|&i| cache.events[i].start_us < view_start);
        let hi = state.search_matches.partition_point(|&i| cache.events[i].start_us < view_end);
        for &i in &state.search_matches[lo..hi.min(lo + 200)] {
            let ev = &cache.events[i];
            let Some(lane) = lane_index(ev.lane) else {
                continue;
            };
            if !state.lanes_visible[lane] {
                continue;
            }
            let sx = x_at(ev.start_us).max(x0);
            let ex = x_at(ev.start_us + ev.dur_us).min(x1).max((sx + 1.0).min(x1));
            let y = tops[lane] + cache.rows[i] as f32 * row_h + 1.0;
            let r = Rect::from_min_max(pos2(sx, y), pos2(ex, y + (row_h - 2.0).max(1.0)));
            painter.rect_stroke(
                r,
                ui.visuals().window_corner_radius,
                egui::Stroke::new(1.5, p.violet_light),
                egui::StrokeKind::Inside,
            );
        }
        let ow = 360.0;
        let orect = Rect::from_min_size(pos2(rect.center().x - ow / 2.0, rect.top() + 6.0), vec2(ow, 30.0));
        painter.rect_filled(orect, crate::ui::widgets::inner_radius(ui.visuals()), p.panel);
        painter.rect_stroke(
            orect,
            crate::ui::widgets::inner_radius(ui.visuals()),
            egui::Stroke::new(1.0, p.muted_dim),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(orect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 2.0;
        let resp = crate::ui::widgets::search_text_edit(&mut child, p, &mut state.search_text, |edit| {
            edit.desired_width(150.0).hint_text(aurora_i18n::tr!("profile-viewer-search"))
        });
        if state.search_focus_req {
            resp.request_focus();
            state.search_focus_req = false;
        }
        search_typing = resp.has_focus();
        if resp.changed() {
            state.search_dirty = true;
            state.search_pos = None;
        }
        if resp.lost_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
            search_jump(state, cache, 1);
        }
        if crate::ui::widgets::icon_button(&mut child, p, "chevron-down", aurora_i18n::tr!("profile-viewer-search-next"), true) {
            search_jump(state, cache, 1);
        }
        if crate::ui::widgets::icon_button(&mut child, p, "chevron-up", aurora_i18n::tr!("profile-viewer-search-prev"), true) {
            search_jump(state, cache, -1);
        }
        let count = aurora_i18n::number(state.search_matches.len() as f64, 0);
        child.label(
            RichText::new(aurora_i18n::tr!("profile-viewer-search-count", count = count.as_str()))
                .size(11.0)
                .color(p.muted),
        );
        if crate::ui::widgets::icon_button(&mut child, p, "x-filled", aurora_i18n::tr!("common-close"), true) {
            state.search_open = false;
        }
    }
    // hover pick (the last drawn slice wins: parts over laps);
    // dragging pans the timeline, clicking selects, double-clicking
    // zooms to the slice's frame
    let pointer = ui.ctx().input(|i| i.pointer.interact_pos()).or_else(|| resp.hover_pos());
    // nearest slice to the pointer, with a few pixels of tolerance
    // so one-pixel slices at a zoomed-out view can still be picked
    // (the last drawn wins ties: parts over laps). A slice under
    // the pointer (dx 0) cannot be beaten, so the scan stops there
    // instead of walking every remaining slice.
    let hovered = pointer.and_then(|pos| {
        let mut best: Option<(f32, usize)> = None;
        for &(r, i) in state.hits.iter().rev() {
            if pos.y < r.top() - 2.0 || pos.y > r.bottom() + 2.0 {
                continue;
            }
            let dx = if pos.x < r.left() {
                r.left() - pos.x
            } else if pos.x > r.right() {
                pos.x - r.right()
            } else {
                0.0
            };
            if dx <= 6.0 && best.is_none_or(|(bd, _)| dx < bd) {
                best = Some((dx, i));
                if dx == 0.0 {
                    break;
                }
            }
        }
        best.map(|(_, i)| i)
    });
    // Dragging the plot pans the timeline, following the pointer:
    // each frame's movement shifts the view by that much time and
    // detaches it from the newest slices (a click without a drag
    // only selects, below).
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        let dt = (dx as f64 / plot_w as f64 * span as f64) as i64;
        if dt != 0 {
            state.view = Some(pan_range((view_start, view_end), -dt, bounds));
            state.follow = false;
            state.playing = false;
        }
    }
    // Zooming (Ctrl+wheel, +/−) changes the span and never detaches
    // a following view; panning (wheel, arrows) detaches it; Space
    // pauses or resumes following. Keys act while the pointer is
    // over the plot. Home and 0 fit everything; End jumps back to
    // the newest slices.
    if resp.hovered() {
        if state.search_open && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            state.search_open = false;
        } else if ui.ctx().input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::F)) {
            state.search_open = true;
            state.search_focus_req = true;
            state.search_dirty = true;
        }
        let current = (view_start, view_end);
        let following_ring = state.follow && state.loaded_name.is_none();
        let (scroll, zoom) = ui.ctx().input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
        if zoom != 1.0 {
            if following_ring {
                state.span_us = zoom_span(span, zoom as f64);
            } else if let Some(pos) = pointer {
                state.view = Some(zoom_range(current, t_at(pos.x), zoom as f64, bounds));
            }
        } else if scroll != egui::Vec2::ZERO {
            let amount = scroll.x + scroll.y;
            let delta = (amount as f64 * span as f64 * 0.001) as i64;
            state.view = Some(pan_range(current, delta, bounds));
            state.follow = false;
            state.playing = false;
        }
        let center = view_start + span / 2;
        // while the search field holds the keyboard, its keys are
        // text, not plot shortcuts
        if !search_typing
            && ui
                .ctx()
                .input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
        {
            if following_ring {
                state.span_us = zoom_span(span, 2.0);
            } else {
                state.view = Some(zoom_range(current, center, 2.0, bounds));
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::Minus)) {
            if following_ring {
                state.span_us = zoom_span(span, 0.5);
            } else {
                state.view = Some(zoom_range(current, center, 0.5, bounds));
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::Space)) {
            if following_ring {
                state.view = Some(current);
                state.follow = false;
            } else if state.playing {
                state.playing = false;
            } else if state.loaded_name.is_some() {
                jump_to_latest(state);
            } else {
                state.span_us = span.clamp(MIN_SPAN_US, MAX_SPAN_US);
                state.playing = true;
                state.play_last = Some(Instant::now());
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::OpenBracket)) {
            let target = state
                .picked
                .and_then(|i| cache.events.get(i))
                .and_then(|ev| frame_id_of(cache, ev))
                .and_then(|id| step_frame(cache, id, -1));
            if let Some(idx) = target {
                state.picked = Some(idx);
                state.view = Some(frame_view(cache, &cache.events[idx]));
                state.follow = false;
                state.playing = false;
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::CloseBracket)) {
            let target = state
                .picked
                .and_then(|i| cache.events.get(i))
                .and_then(|ev| frame_id_of(cache, ev))
                .and_then(|id| step_frame(cache, id, 1));
            if let Some(idx) = target {
                state.picked = Some(idx);
                state.view = Some(frame_view(cache, &cache.events[idx]));
                state.follow = false;
                state.playing = false;
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            state.view = Some(pan_range(current, -(span as i64 / 10), bounds));
            state.follow = false;
            state.playing = false;
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            state.view = Some(pan_range(current, span as i64 / 10, bounds));
            state.follow = false;
            state.playing = false;
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::Home) || i.key_pressed(egui::Key::Num0)) {
            state.playing = false;
            if state.loaded_name.is_some() {
                state.view = Some(bounds);
                state.follow = false;
            } else {
                state.follow = true;
                state.view = None;
                state.span_us = MAX_SPAN_US;
            }
        } else if !search_typing && ui.ctx().input(|i| i.key_pressed(egui::Key::End)) {
            state.playing = false;
            if state.loaded_name.is_some() {
                state.view = Some(pan_range(current, i64::MAX / 4, bounds));
                state.follow = false;
            } else {
                state.follow = true;
                state.view = None;
            }
        }
    }
    if let Some(i) = hovered {
        state.picked = Some(i);
        let ev = &cache.events[i];
        // a click only selects (above); double-clicking a slice
        // zooms to its frame and detaches from the newest slices
        if resp.double_clicked() {
            state.view = Some(frame_view(cache, ev));
            state.follow = false;
            state.playing = false;
        }
        // tooltip beside the pointer, kept inside the plot
        let frame_number = aurora_i18n::number(ev.frame as f64, 0);
        let mut lines = vec![
            ev.name.to_string(),
            format!("{} ms", ms_text(ev.dur_us)),
            aurora_i18n::tr!("profile-viewer-frame", frame = frame_number.as_str()),
        ];
        if ev.off_cpu_ms > 0.0 {
            let off = aurora_i18n::number_text(&format!("{:.3}", ev.off_cpu_ms));
            lines.push(aurora_i18n::tr!("profile-viewer-selected-offcpu", ms = off.as_str()));
        }
        let tip_font = FontId::proportional(10.0);
        let galleys: Vec<_> = lines
            .iter()
            .map(|l| painter.layout_no_wrap(l.clone(), tip_font.clone(), Color32::PLACEHOLDER))
            .collect();
        let bw = galleys.iter().map(|g| g.size().x).fold(0.0f32, f32::max) + 12.0;
        let bh = galleys.len() as f32 * 13.0 + 10.0;
        if let Some(pos) = pointer {
            let bx = pos.x + 14.0;
            let by = if pos.y + 16.0 + bh > rect.bottom() {
                (pos.y - bh - 8.0).max(rect.top())
            } else {
                pos.y + 16.0
            };
            let bx = bx.min(rect.right() - bw - 4.0).max(rect.left() + 4.0);
            let b = Rect::from_min_size(pos2(bx, by), vec2(bw, bh));
            painter.rect_filled(b, crate::ui::widgets::inner_radius(ui.visuals()), p.panel);
            for (j, g) in galleys.into_iter().enumerate() {
                let pos = pos2(bx + 6.0, by + 5.0 + j as f32 * 13.0);
                painter.galley(pos, g, p.ink);
            }
        }
    } else if resp.double_clicked() && !lane_toggled {
        // double-clicking empty plot fits everything, like Fit/Home
        // (a gutter double-click toggled a lane instead, above)
        state.playing = false;
        if state.loaded_name.is_some() {
            state.view = Some((cache.first_us, cache.last_us));
            state.follow = false;
        } else {
            state.follow = true;
            state.view = None;
            state.span_us = MAX_SPAN_US;
        }
    }
    // Minimap overview: the aggregated lane over the whole fetched
    // main range, with the view as a thumb over it — always there
    // (its height is reserved above), so it never pops in. Its
    // mesh is cached per snapshot generation and strip size, like
    // the plot's. Clicking or dragging it centres the view there.
    {
        let (mrect, mresp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
        let mpainter = ui.painter_at(mrect);
        mpainter.rect_filled(mrect, ui.visuals().window_corner_radius, p.field);
        // the same card border as the plot above and the pie card
        // below it, so the three read as one stack of cards
        mpainter.rect_stroke(
            mrect,
            ui.visuals().window_corner_radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.raised)),
            egui::StrokeKind::Inside,
        );
        let sx0 = mrect.left() + LABEL_W;
        let sx1 = mrect.right() - 8.0;
        let sw = (sx1 - sx0).max(1.0);
        let full_span = bounds.1.saturating_sub(bounds.0).max(1);
        let map_at = |t: u64| sx0 + ((t.saturating_sub(bounds.0) as f64 / full_span as f64) * sw as f64) as f32;
        let mkey = (
            state.cache_gen,
            palette_hash(p),
            width.to_bits(),
            mrect.height().to_bits(),
            mrect.min.x.to_bits(),
            mrect.min.y.to_bits(),
        );
        if state.minimap_key != Some(mkey) {
            let mut mesh = egui::Mesh::default();
            if let Some(lane) = lane_index(18) {
                for &i in &cache.by_lane[lane] {
                    let ev = &cache.events[i];
                    if ev.dur_us == 0 || ev.start_us + ev.dur_us <= bounds.0 || ev.start_us >= bounds.1 {
                        continue;
                    }
                    let sx = map_at(ev.start_us).max(sx0);
                    let ex = map_at(ev.start_us + ev.dur_us).min(sx1).max((sx + 1.0).min(sx1));
                    if ex - sx < 0.5 {
                        continue;
                    }
                    let r = Rect::from_min_max(pos2(sx, mrect.top() + 6.0), pos2(ex, mrect.bottom() - 6.0));
                    let color = slice_color(p, ev, cache.rows[i]);
                    let base = mesh.vertices.len() as u32;
                    mesh.colored_vertex(r.left_top(), color);
                    mesh.colored_vertex(r.right_top(), color);
                    mesh.colored_vertex(r.right_bottom(), color);
                    mesh.colored_vertex(r.left_bottom(), color);
                    mesh.add_triangle(base, base + 1, base + 2);
                    mesh.add_triangle(base, base + 2, base + 3);
                }
            }
            state.minimap_mesh = Some(mesh);
            state.minimap_key = Some(mkey);
        }
        if let Some(mesh) = &state.minimap_mesh {
            mpainter.add(mesh.clone());
        }
        if let Some(&(_, lane_label)) = LANES.iter().find(|&&(id, _)| id == 18) {
            mpainter.text(
                pos2(mrect.left() + 8.0, mrect.center().y),
                Align2::LEFT_CENTER,
                lane_label,
                FontId::proportional(9.0),
                p.muted,
            );
        }
        let thumb = Rect::from_min_max(
            pos2(map_at(view_start), mrect.top() + 3.0),
            pos2(map_at(view_end), mrect.bottom() - 3.0),
        );
        mpainter.rect_stroke(
            thumb,
            crate::ui::widgets::inner_radius(ui.visuals()),
            egui::Stroke::new(1.5, p.violet_light),
            egui::StrokeKind::Inside,
        );
        if mresp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if full_span > span
            && (mresp.clicked() || mresp.dragged())
            && let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos())
        {
            let center = bounds.0 + ((pos.x - sx0) as f64 / sw as f64 * full_span as f64).clamp(0.0, full_span as f64) as u64;
            let cur_center = (view_start + view_end) / 2;
            state.view = Some(pan_range((view_start, view_end), center as i64 - cur_center as i64, bounds));
            state.follow = false;
            state.playing = false;
        }
    }
    // the frame-time pie as a card below the minimap, in the
    // layout rather than over the plot: donut, legend, and the
    // monitor's graph for frame times, from the slices and series
    // worked out above
    if state.pie_open {
        use crate::ui::monitor::model::RowId;
        let (crect, _) = ui.allocate_exact_size(vec2(width, pie_card_h), Sense::hover());
        let cpainter = ui.painter_at(crect);
        cpainter.rect_filled(crect, ui.visuals().window_corner_radius, p.bar);
        cpainter.rect_stroke(
            crect,
            ui.visuals().window_corner_radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::new(1.0, p.raised)),
            egui::StrokeKind::Inside,
        );
        let total: u64 = pie_slices.iter().map(|s| s.1).sum();
        let colors = crate::ui::monitor::draw::part_colors(p);
        let color_of = |idx: usize, row: RowId| {
            if row == RowId::Other {
                p.muted_dim
            } else {
                colors[idx % colors.len()]
            }
        };
        let inner = crect - egui::Margin::symmetric(10, 8);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(crect.intersect(ui.clip_rect()));
        // no close button of its own: the footer's lit pie toggle
        // is the one control for this card, in both states
        child.label(
            RichText::new(aurora_i18n::tr!("profile-viewer-pie"))
                .size(13.0)
                .strong()
                .color(p.ink),
        );
        child.horizontal(|ui| {
            if total > 0 {
                let (drect, _) = ui.allocate_exact_size(vec2(108.0, 92.0), Sense::hover());
                let dpainter = ui.painter_at(drect);
                let center = drect.center();
                let mut mesh = egui::Mesh::default();
                let mut angle = -std::f32::consts::FRAC_PI_2;
                for (idx, (row, us)) in pie_slices.iter().enumerate() {
                    let frac = *us as f32 / total as f32;
                    let sweep = frac * std::f32::consts::TAU;
                    let steps = ((frac * 64.0).ceil() as i32).max(2);
                    let color = color_of(idx, *row);
                    for s in 0..steps {
                        let a0 = angle + sweep * s as f32 / steps as f32;
                        let a1 = angle + sweep * (s + 1) as f32 / steps as f32;
                        let base = mesh.vertices.len() as u32;
                        mesh.colored_vertex(center + vec2(a0.cos() * 42.0, a0.sin() * 42.0), color);
                        mesh.colored_vertex(center + vec2(a1.cos() * 42.0, a1.sin() * 42.0), color);
                        mesh.colored_vertex(center + vec2(a1.cos() * 27.0, a1.sin() * 27.0), color);
                        mesh.colored_vertex(center + vec2(a0.cos() * 27.0, a0.sin() * 27.0), color);
                        mesh.add_triangle(base, base + 1, base + 2);
                        mesh.add_triangle(base, base + 2, base + 3);
                    }
                    angle += sweep;
                }
                dpainter.add(mesh);
            }
            ui.vertical(|ui| {
                ui.set_width(190.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for (idx, (row, us)) in pie_slices.iter().enumerate() {
                    // an allocated row painted absolutely, as the
                    // sidebar's rows are: a flowing label here
                    // wrapped long module names over the next row
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                    let chip = Rect::from_min_size(pos2(rect.left(), rect.center().y - 4.0), vec2(8.0, 8.0));
                    ui.painter()
                        .rect_filled(chip, ui.visuals().window_corner_radius, color_of(idx, *row));
                    let pct = aurora_i18n::number((*us as f64 / total as f64) * 100.0, 0);
                    let value = format!("{} · {pct}%", crate::ui::monitor::fmt::ms(*us as f64 / 1000.0));
                    let galley = ui.painter().layout_no_wrap(value, FontId::proportional(11.0), Color32::PLACEHOLDER);
                    let gw = galley.size().x;
                    crate::ui::widgets::paint_row_text(ui.painter(), galley, rect.right() - gw, rect.center().y, p.muted);
                    let room = (rect.width() - gw - 24.0).max(30.0);
                    crate::ui::widgets::paint_elided(
                        ui,
                        crate::ui::monitor::subsystems::row_name(*row),
                        pos2(rect.left() + 14.0, rect.center().y),
                        room,
                        FontId::proportional(11.0),
                        p.ink,
                    );
                }
            });
            if pie_frames.0.len() >= 2 {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("profile-viewer-pie-graph"))
                            .size(11.0)
                            .color(p.muted),
                    );
                    let max = pie_frames.0.iter().copied().fold(0.0f64, f64::max);
                    let hover = |i: usize| {
                        format!(
                            "{}: {}",
                            aurora_i18n::number(pie_frames.1[i] as f64, 0),
                            crate::ui::monitor::fmt::ms(pie_frames.0[i])
                        )
                    };
                    let gw = ui.available_width();
                    crate::ui::monitor::draw::graph(
                        ui,
                        p,
                        vec2(gw, 44.0),
                        &[crate::ui::monitor::draw::Line {
                            values: &pie_frames.0,
                            color: p.violet_light,
                            fill: true,
                        }],
                        crate::ui::monitor::draw::nice_max(max * 1.1),
                        pie_frames.0.len(),
                        Some(&hover),
                    );
                });
            }
        });
    }
    // status for the footer: frames and slices actually in view
    // (counted at build time, replayed from the cache), with the
    // loaded file and the picked slice as its detail
    let shown = span_text(span);
    let frames = aurora_i18n::number(state.shown_frames as f64, 0);
    let slices = aurora_i18n::number(state.hits.len() as f64, 0);
    // the state word leads the status: the loaded file's short name
    // with its whole duration, Live while following, Playing while
    // playing forward, Paused once detached — the words the old
    // toggle row carried, now where the dot already speaks
    let state_word: String = if let Some(name) = &state.loaded_name {
        let stripped = name.strip_prefix("aurora-trace-").unwrap_or(name.as_str());
        let short = stripped
            .strip_suffix(".json.gz")
            .or_else(|| stripped.strip_suffix(".json"))
            .unwrap_or(stripped);
        format!("{} · {}", short, span_text(cache.last_us.saturating_sub(cache.first_us)))
    } else if state.follow {
        aurora_i18n::tr!("profile-viewer-live").to_owned()
    } else if state.playing {
        aurora_i18n::tr!("profile-viewer-playing").to_owned()
    } else {
        aurora_i18n::tr!("profile-viewer-paused").to_owned()
    };
    let status = format!(
        "{} · {}",
        state_word,
        aurora_i18n::tr!(
            "profile-viewer-status",
            frames = frames.as_str(),
            shown = shown.as_str(),
            events = slices.as_str()
        )
    );
    let mut detail = status.clone();
    if let Some(name) = &state.loaded_name {
        detail.push('\n');
        detail.push_str(name);
    }
    let picked_line = state.picked.and_then(|i| cache.events.get(i)).map(|i| {
        let ms = ms_text(i.dur_us);
        let frame = aurora_i18n::number(i.frame as f64, 0);
        let line = aurora_i18n::tr!(
            "profile-viewer-selected",
            name = i.name.clone(),
            ms = ms.as_str(),
            frame = frame.as_str()
        );
        if i.off_cpu_ms > 0.0 {
            let off = aurora_i18n::number_text(&format!("{:.3}", i.off_cpu_ms));
            format!(
                "{} · {}",
                line,
                aurora_i18n::tr!("profile-viewer-selected-offcpu", ms = off.as_str())
            )
        } else {
            line
        }
    });
    if let Some(line) = &picked_line {
        detail.push('\n');
        detail.push_str(line);
    }
    (status, detail, picked_line, shown)
}

/// Whether the window may run in its own process: everywhere but
/// macOS (whose windows belong to the main thread), and never under
/// `AURORA_CAPTURE` (screenshots keep the floater they know) or
/// `AURORA_PROFILE_VIEWER_INLINE=1` (the floater, for debugging the
/// hosted path against it).
pub fn external_enabled() -> bool {
    // `AURORA_PROFILE_VIEWER_INLINE=0` (or `false`) really means
    // not inline: only a truthy value forces the floater
    let inline_forced = std::env::var("AURORA_PROFILE_VIEWER_INLINE").is_ok_and(|v| {
        let v = v.trim().to_ascii_lowercase();
        !v.is_empty() && v != "0" && v != "false"
    });
    !cfg!(target_os = "macos") && std::env::var_os("AURORA_CAPTURE").is_none() && !inline_forced
}

/// This exe in its hosted-window role (`--profile-viewer-serve`),
/// dispatched from `main` before anything else starts: the window
/// thread of the crash-recovery window, but sustained, talking to
/// the viewer over its stdin and stdout.
pub fn serve_mode() -> bool {
    crate::cli::get().profile_viewer_serve
}

use serde::Serialize;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// One pipe end, line-buffered JSON both ways.
type PipeWriter = Arc<Mutex<BufWriter<Box<dyn Write + Send>>>>;

fn write_line<T: Serialize>(writer: &PipeWriter, msg: &T) -> std::io::Result<()> {
    let result = (|| {
        let line = serde_json::to_string(msg)?;
        let mut lock = writer
            .lock()
            .map_err(|_| std::io::Error::other("profile window pipe lock poisoned"))?;
        lock.write_all(line.as_bytes())?;
        lock.write_all(b"\n")?;
        lock.flush()
    })();
    if let Err(e) = &result {
        log::warn!("profile viewer: could not send a window message ({e})");
    }
    result
}

/// One laid slice on the wire.
#[derive(serde::Serialize, serde::Deserialize)]
struct WireEvent {
    name: String,
    lane: u32,
    start_us: u64,
    dur_us: u64,
    frame: u64,
    args: String,
    off_cpu_ms: f32,
}

/// One laid snapshot on the wire.
#[derive(serde::Serialize, serde::Deserialize)]
struct WireTrace {
    first_us: u64,
    last_us: u64,
    events: Vec<WireEvent>,
}

fn wire_trace(live: &LiveTrace) -> WireTrace {
    WireTrace {
        first_us: live.first_us,
        last_us: live.last_us,
        events: live
            .events
            .iter()
            .map(|e| WireEvent {
                name: e.name.to_string(),
                lane: e.lane,
                start_us: e.start_us,
                dur_us: e.dur_us,
                frame: e.frame,
                args: e.args.clone(),
                off_cpu_ms: e.off_cpu_ms,
            })
            .collect(),
    }
}

/// The palette on the wire (its colours as RGBA bytes): the child
/// process has none of the viewer's accessibility globals set, so
/// the resolved palette itself travels, not just the theme.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy)]
struct WirePalette {
    violet: [u8; 4],
    indigo: [u8; 4],
    teal: [u8; 4],
    navy: [u8; 4],
    panel: [u8; 4],
    bar: [u8; 4],
    field: [u8; 4],
    raised: [u8; 4],
    violet_light: [u8; 4],
    violet_pale: [u8; 4],
    ink: [u8; 4],
    muted: [u8; 4],
    muted_dim: [u8; 4],
    amber: [u8; 4],
    rose: [u8; 4],
    danger: [u8; 4],
    success: [u8; 4],
    warn: [u8; 4],
    danger_dim: [u8; 4],
    indigo_light: [u8; 4],
    axis_z: [u8; 4],
    marks_violet: [u8; 4],
    marks_violet_light: [u8; 4],
    marks_violet_pale: [u8; 4],
    marks_indigo_light: [u8; 4],
    marks_navy: [u8; 4],
    on_accent: [u8; 4],
    panel_alpha: u8,
    high_contrast: bool,
}

/// One wire colour back to a palette colour.
fn wire_color(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

impl WirePalette {
    fn from_palette(p: &Palette) -> Self {
        Self {
            violet: p.violet.to_array(),
            indigo: p.indigo.to_array(),
            teal: p.teal.to_array(),
            navy: p.navy.to_array(),
            panel: p.panel.to_array(),
            bar: p.bar.to_array(),
            field: p.field.to_array(),
            raised: p.raised.to_array(),
            violet_light: p.violet_light.to_array(),
            violet_pale: p.violet_pale.to_array(),
            ink: p.ink.to_array(),
            muted: p.muted.to_array(),
            muted_dim: p.muted_dim.to_array(),
            amber: p.amber.to_array(),
            rose: p.rose.to_array(),
            danger: p.danger.to_array(),
            success: p.success.to_array(),
            warn: p.warn.to_array(),
            danger_dim: p.danger_dim.to_array(),
            indigo_light: p.indigo_light.to_array(),
            axis_z: p.axis_z.to_array(),
            marks_violet: p.marks.violet.to_array(),
            marks_violet_light: p.marks.violet_light.to_array(),
            marks_violet_pale: p.marks.violet_pale.to_array(),
            marks_indigo_light: p.marks.indigo_light.to_array(),
            marks_navy: p.marks.navy.to_array(),
            on_accent: p.on_accent.to_array(),
            panel_alpha: p.panel_alpha,
            high_contrast: p.high_contrast,
        }
    }

    fn to_palette(self) -> Palette {
        Palette {
            violet: wire_color(self.violet),
            indigo: wire_color(self.indigo),
            teal: wire_color(self.teal),
            navy: wire_color(self.navy),
            panel: wire_color(self.panel),
            bar: wire_color(self.bar),
            field: wire_color(self.field),
            raised: wire_color(self.raised),
            violet_light: wire_color(self.violet_light),
            violet_pale: wire_color(self.violet_pale),
            ink: wire_color(self.ink),
            muted: wire_color(self.muted),
            muted_dim: wire_color(self.muted_dim),
            amber: wire_color(self.amber),
            rose: wire_color(self.rose),
            danger: wire_color(self.danger),
            success: wire_color(self.success),
            warn: wire_color(self.warn),
            danger_dim: wire_color(self.danger_dim),
            indigo_light: wire_color(self.indigo_light),
            axis_z: wire_color(self.axis_z),
            marks: crate::theme::Marks {
                violet: wire_color(self.marks_violet),
                violet_light: wire_color(self.marks_violet_light),
                violet_pale: wire_color(self.marks_violet_pale),
                indigo_light: wire_color(self.marks_indigo_light),
                navy: wire_color(self.marks_navy),
            },
            on_accent: wire_color(self.on_accent),
            panel_alpha: self.panel_alpha,
            high_contrast: self.high_contrast,
        }
    }
}

/// The frame thread's current look, sent when it changes.
#[derive(serde::Serialize, serde::Deserialize)]
struct ThemeConfigWire {
    theme: Theme,
    palette: WirePalette,
    font: String,
    font_scale: f32,
    /// The viewer's current interface language, which the window
    /// process selects for itself (it has no settings of its own).
    language: String,
    icons_dir: Option<PathBuf>,
}

/// Window process to viewer process, one JSON object per line.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireFromChild {
    /// A fetch: `kind` is "version" (the cheap check) or "data"
    /// (a laid snapshot of `span` µs). Answered by `FetchReply`
    /// with the same `id`.
    Fetch {
        id: u64,
        kind: String,
        span: u64,
    },
    SetRecording {
        on: bool,
        expected_id: Option<u64>,
    },
    /// The window closed (its X, or its loop ending): the panel
    /// toggle comes back down.
    Closed,
    /// The window failed to open or draw: not a close — the
    /// viewer falls back to its in-viewer floater instead.
    Failed,
    /// An SVG to save: the dialog belongs in the viewer process,
    /// so it asks there and writes the file there. The id ties
    /// the completion to this export (exports can settle out of
    /// order on their own threads).
    Export {
        id: u64,
        svg: String,
        suggested: String,
    },
}

/// Viewer process to window process, one JSON object per line.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireFromParent {
    Theme {
        config: Box<ThemeConfigWire>,
    },
    /// Raise the window (P8 pressed while it is already open).
    Focus,
    /// The recording's version and on/off state changed: pushed
    /// by the viewer whenever they move, so the window's cached
    /// state follows — including while its display is paused or
    /// showing a saved trace, when it asks for no snapshot.
    VersionUpdate {
        version_key: Option<String>,
        epoch_key: Option<String>,
        recording_id: Option<u64>,
        ui_perf_ms: Option<f32>,
    },
    RecordingError {
        error: String,
    },
    /// Close the window (its panel was toggled off).
    Close,
    /// The outcome for export `id`, including cancellation and write errors.
    ExportDone {
        id: u64,
        outcome: ExportOutcome,
    },
    FetchReply {
        id: u64,
        /// The snapshot's identity, for the child's version
        /// comparisons (`LiveVersion`'s debug form; its `Instant`
        /// does not travel, and does not need to).
        version_key: Option<String>,
        /// The recording epoch's identity, kept apart from the
        /// snapshot version: a new snapshot of the same recording
        /// must not read as a new recording (its epoch is stable
        /// per recording, its version changes per snapshot).
        epoch_key: Option<String>,
        trace: Option<WireTrace>,
        trace_on: bool,
        ui_perf_ms: Option<f32>,
    },
}

/// What the reader thread parsed off the pipe, for the frame
/// thread: a fetch (`data_span` none for the version check).
enum ToMain {
    Fetch { id: u64, data_span: Option<u64> },
    SetRecording { on: bool, expected_id: Option<u64> },
    Closed,
    Failed,
    Export { id: u64, svg: String, suggested: String },
}

fn wire_to_main(msg: WireFromChild) -> ToMain {
    match msg {
        WireFromChild::Fetch { id, kind, span } => ToMain::Fetch {
            id,
            data_span: (kind == "data").then_some(span),
        },
        WireFromChild::SetRecording { on, expected_id } => ToMain::SetRecording { on, expected_id },
        WireFromChild::Closed => ToMain::Closed,
        WireFromChild::Failed => ToMain::Failed,
        WireFromChild::Export { id, svg, suggested } => ToMain::Export { id, svg, suggested },
    }
}

/// One snapshot for the viewer process's lay thread: cloned
/// samples in, a laid reply over the pipe out.
struct LayJob {
    id: u64,
    version_key: Option<String>,
    epoch_key: Option<String>,
    data: LiveData,
    trace_on: bool,
    ui_perf_ms: Option<f32>,
}

/// The identity of a recording version on the wire.
fn version_key(version: Option<LiveVersion>) -> Option<String> {
    version.map(|v| format!("{v:?}"))
}

/// The identity of a recording epoch on the wire.
fn epoch_key(version: Option<LiveVersion>) -> Option<String> {
    version.map(|v| format!("{:?}", v.0))
}

/// The child's [`ProfileSource`]: fetches are round-trips over
/// the pipe to the viewer process, which owns the recording. The
/// body already paces them (the version check, then the snapshot
/// only when due). A snapshot fetch — laying on the viewer side
/// plus the transfer of thousands of slices — runs on its own
/// short-lived thread and lands in `ready_fetch` for the next
/// due snapshot, so the window thread never blocks on input
/// behind one; the cheap version checks stay synchronous (a
/// reply the viewer's next frame). A fetch the viewer does not
/// answer within a second falls back to the last known state.
struct RemoteSource {
    writer: PipeWriter,
    rx: mpsc::Receiver<WireFromParent>,
    /// Fetch replies land here (the reader thread routes them
    /// apart from theme and control messages); `None` only while
    /// a snapshot fetch thread holds it.
    fetch_rx: Option<mpsc::Receiver<WireFromParent>>,
    /// A snapshot fetch in flight on its own thread.
    pending_fetch: Option<PendingFetch>,
    /// A completed snapshot fetch waiting for the body to ask.
    ready_fetch: Option<(u64, u64, FetchReplyData)>,
    /// Messages that arrived while a fetch was waiting, applied
    /// by the window between frames.
    stash: VecDeque<WireFromParent>,
    next_id: u64,
    trace_on: bool,
    recording_id: Option<u64>,
    ui_perf_ms: Option<f32>,
    version: Option<LiveVersion>,
    version_base: Instant,
    recording_epoch: Option<Instant>,
    epoch_sequence: u64,
    /// The recording epoch confirmed by the viewer's status
    /// pushes (see `apply_status_update`), kept apart from the
    /// epoch sampled when a snapshot was requested: a delayed
    /// reply from a superseded recording is dropped against this
    /// instead of bringing the old timeline back. `status_known`
    /// is false only until the first push lands.
    current_epoch_key: Option<String>,
    status_known: bool,
    /// Exports awaiting their outcome, by id (they can settle
    /// out of order on the viewer's own threads).
    pending_exports: VecDeque<(u64, mpsc::Sender<ExportOutcome>)>,
    next_export_id: u64,
}

struct FetchReplyData {
    answered: bool,
    version_key: Option<String>,
    epoch_key: Option<String>,
    trace: Option<WireTrace>,
    trace_on: bool,
    ui_perf_ms: Option<f32>,
}

/// A snapshot fetch in flight: its thread sends the reply (with
/// the fetch receiver handed back) when it lands.
struct PendingFetch {
    id: u64,
    span: u64,
    result: mpsc::Receiver<(mpsc::Receiver<WireFromParent>, FetchReplyData)>,
}

impl RemoteSource {
    /// The local stand-in for a wire version key: a hash of the
    /// key (FNV-1a), so the same key always maps to the same
    /// synthetic version with no bookkeeping to bound — equality
    /// is all the body asks of a version.
    fn synthetic_version(&self, key: &str) -> LiveVersion {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in key.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        (self.version_base, h, 0, 0, 0)
    }

    fn send(&self, msg: &WireFromChild) {
        let _ = write_line(&self.writer, msg);
    }

    /// Start a snapshot fetch on its own thread: the thread
    /// writes the request, waits for its reply on the fetch
    /// channel it holds, and hands both back through the result
    /// channel for `poll_pending` to land. The window thread
    /// never blocks on it.
    fn spawn_fetch(&mut self, span: u64) {
        let Some(fetch_rx) = self.fetch_rx.take() else {
            return;
        };
        let id = self.next_id;
        self.next_id += 1;
        let (result_tx, result_rx) = mpsc::channel();
        let writer = self.writer.clone();
        let spawned = std::thread::Builder::new().name("aurora-profile-fetch".into()).spawn(move || {
            let started = Instant::now();
            let _ = write_line(
                &writer,
                &WireFromChild::Fetch {
                    id,
                    kind: "data".to_owned(),
                    span,
                },
            );
            let lease = fetch_rx;
            let mut found = FetchReplyData {
                answered: false,
                version_key: None,
                epoch_key: None,
                trace: None,
                trace_on: false,
                ui_perf_ms: None,
            };
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match lease.recv_timeout(remaining) {
                    Ok(WireFromParent::FetchReply {
                        id: rid,
                        version_key,
                        epoch_key,
                        trace,
                        trace_on,
                        ui_perf_ms,
                    }) if rid == id => {
                        found = FetchReplyData {
                            answered: true,
                            version_key,
                            epoch_key,
                            trace,
                            trace_on,
                            ui_perf_ms,
                        };
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let took = started.elapsed();
            if took.as_millis() > 50 {
                log::warn!("profile viewer: a snapshot fetch took {} ms", took.as_millis());
            }
            let _ = result_tx.send((lease, found));
        });
        match spawned {
            Ok(_) => {
                self.pending_fetch = Some(PendingFetch {
                    id,
                    span,
                    result: result_rx,
                });
            }
            Err(e) => {
                // the receiver went with the unspawned thread:
                // fetches stay quiet (the window still opens)
                log::warn!("profile viewer: a fetch did not start ({e})");
            }
        }
    }

    /// Land a pushed status update in the cached state: the
    /// viewer sends one whenever its recording version or on/off
    /// state moves, so the cache follows even while this window
    /// asks for no snapshot (paused, or showing a saved trace).
    fn apply_status_update(&mut self, version_key: Option<String>, epoch_key: Option<String>, trace_on: bool, ui_perf_ms: Option<f32>) {
        self.trace_on = trace_on;
        self.ui_perf_ms = ui_perf_ms;
        if epoch_key != self.current_epoch_key {
            self.recording_epoch = epoch_key.as_ref().map(|_| {
                self.epoch_sequence += 1;
                self.version_base + Duration::from_millis(self.epoch_sequence)
            });
            self.current_epoch_key = epoch_key;
        }
        self.status_known = true;
        self.version = version_key.as_deref().map(|key| self.synthetic_version(key));
    }

    /// Land a finished snapshot fetch in `ready_fetch`, if one is.
    fn poll_pending(&mut self) {
        let Some(pending) = self.pending_fetch.as_ref() else {
            return;
        };
        match pending.result.try_recv() {
            Ok((fetch_rx, reply)) => {
                let pending = self.pending_fetch.take().expect("checked above");
                self.fetch_rx = Some(fetch_rx);
                self.ready_fetch = Some((pending.id, pending.span, reply));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                // the fetch thread died; its receiver is lost with
                // it, and snapshots stay quiet from here
                self.pending_fetch = None;
                log::warn!("profile viewer: a snapshot fetch stopped answering");
            }
        }
    }

    /// Turn a landed reply into the body's snapshot (updating the
    /// cached recording state on the way).
    fn apply_reply(&mut self, reply: FetchReplyData) -> Option<(LiveVersion, Snapshot)> {
        if !reply.answered {
            return None;
        }
        // a reply sampled before a restart must not bring the old
        // recording back over the confirmed one: once a status
        // push has named the current epoch, only that epoch's
        // snapshots land. Confirmed status (recording on, ui cost)
        // is the pushes' alone from here — this reply's sampled
        // copies never roll it back; they only bootstrap the
        // state before the first push lands. The reply's version
        // below still rides with its slices, as the body's
        // snapshot bookkeeping expects.
        if self.status_known && reply.epoch_key != self.current_epoch_key {
            return None;
        }
        if !self.status_known {
            self.apply_status_update(reply.version_key.clone(), reply.epoch_key, reply.trace_on, reply.ui_perf_ms);
        }
        let key = reply.version_key?;
        let version = self.synthetic_version(&key);
        let wire = reply.trace?;
        // the recording's own epoch, stable across its snapshots
        // (see `synthetic_epoch`): only a genuinely new recording
        // replaces the view in apply_live
        let epoch = self.recording_epoch.unwrap_or(version.0);
        let live = LiveTrace {
            epoch,
            first_us: wire.first_us,
            last_us: wire.last_us,
            events: wire
                .events
                .into_iter()
                .map(|e| LaidEvent {
                    name: e.name.into(),
                    lane: e.lane,
                    start_us: e.start_us,
                    dur_us: e.dur_us,
                    frame: e.frame,
                    args: e.args,
                    off_cpu_ms: e.off_cpu_ms,
                })
                .collect(),
        };
        Some((version, Snapshot::Laid(live)))
    }

    /// Everything the viewer sent that is not a fetch reply,
    /// oldest first (the stash from fetch waits, then the queue).
    fn drain_msgs(&mut self) -> Vec<WireFromParent> {
        self.poll_pending();
        let mut out: Vec<WireFromParent> = self.stash.drain(..).collect();
        while let Ok(msg) = self.rx.try_recv() {
            if !matches!(msg, WireFromParent::FetchReply { .. }) {
                out.push(msg);
            }
        }
        out
    }

    /// The first theme, waited for before the window is built: the
    /// host sends it as soon as it spawns this process, and the
    /// fonts and icons are loaded from it.
    fn wait_theme(&mut self) -> Option<ThemeConfigWire> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.rx.recv_timeout(remaining) {
                Ok(WireFromParent::Theme { config }) => return Some(*config),
                Ok(WireFromParent::FetchReply { .. }) => {}
                Ok(msg) => self.stash.push_back(msg),
                Err(_) => return None,
            }
        }
    }

    /// Forward a hosted export's outcome to the requesting window.
    fn forward_export(&mut self, id: u64, outcome: ExportOutcome) {
        let Some(pos) = self.pending_exports.iter().position(|(pending, _)| *pending == id) else {
            return;
        };
        let (_, done) = self.pending_exports.remove(pos).expect("position checked above");
        let _ = done.send(outcome);
    }
}

impl ProfileSource for RemoteSource {
    fn recording(&self) -> RecordingStatus {
        // the cached state, maintained by the viewer's pushed
        // status updates (see `apply_status_update`): never a
        // request of its own, so it also stays current while the
        // display is paused or showing a saved trace
        RecordingStatus {
            on: self.trace_on,
            epoch: self.recording_epoch,
        }
    }

    fn live_version(&mut self) -> Option<LiveVersion> {
        self.version
    }

    fn snapshot(&mut self, span_us: u64) -> Option<(LiveVersion, Snapshot)> {
        self.poll_pending();
        if let Some((_, reply_span, reply)) = self.ready_fetch.take()
            && reply_span == span_us
        {
            return self.apply_reply(reply);
        }
        // a fetch is already in flight (or its reply was laid for
        // a span the view has moved away from): the body asks
        // again at its next due fetch, meanwhile input stays live
        if self.pending_fetch.is_some() {
            return None;
        }
        self.spawn_fetch(span_us);
        None
    }

    fn poll_fetch(&mut self) -> bool {
        self.poll_pending();
        self.pending_fetch.is_some() || self.ready_fetch.is_some()
    }

    fn ui_perf_ms(&self) -> Option<f32> {
        self.ui_perf_ms
    }

    fn set_trace(&mut self, on: bool) -> Result<(), String> {
        self.send(&WireFromChild::SetRecording {
            on,
            expected_id: self.recording_id,
        });
        Ok(())
    }

    fn export_svg(&mut self, svg: String, suggested: String, done: mpsc::Sender<ExportOutcome>, _slot: &mut Option<PendingDialog>) {
        // the dialog runs in the viewer process (see the host's
        // export arm); the slot is the floater's alone
        let id = self.next_export_id;
        self.next_export_id += 1;
        match write_line(&self.writer, &WireFromChild::Export { id, svg, suggested }) {
            Ok(()) => self.pending_exports.push_back((id, done)),
            Err(e) => {
                let _ = done.send(ExportOutcome::Failed(e.to_string()));
            }
        }
    }
}

/// A hash of every palette colour and the font choice: when it
/// moves, the window gets a fresh theme.
fn theme_config_key(palette: &Palette, font: &str, font_scale: f32, language: &str, icons_dir: Option<&Path>) -> u64 {
    let mut h = palette_hash(palette);
    for c in [
        palette.indigo,
        palette.navy,
        palette.panel,
        palette.bar,
        palette.field,
        palette.raised,
        palette.ink,
        palette.muted,
        palette.muted_dim,
        palette.amber,
        palette.rose,
        palette.danger,
        palette.success,
        palette.warn,
        palette.danger_dim,
        palette.on_accent,
        palette.axis_z,
        palette.marks.violet,
        palette.marks.violet_light,
        palette.marks.violet_pale,
        palette.marks.indigo_light,
        palette.marks.navy,
    ] {
        for b in c.to_array() {
            h = h.wrapping_mul(31).wrapping_add(u64::from(b));
        }
    }
    h = h.wrapping_mul(31).wrapping_add(u64::from(palette.panel_alpha));
    h = h.wrapping_mul(31).wrapping_add(u64::from(palette.high_contrast));
    for b in font.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    for b in language.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    h = h.wrapping_mul(31).wrapping_add(u64::from(font_scale.to_bits()));
    if let Some(dir) = icons_dir {
        for b in dir.to_string_lossy().bytes() {
            h = h.wrapping_mul(31).wrapping_add(u64::from(b));
        }
    }
    h
}

/// The viewer process's side of the hosted window: spawns the
/// window process (`--profile-viewer-serve`, this same exe),
/// feeds it the recording's fetches and the current theme, and
/// takes its recording flips and exports. Serviced once per
/// frame while the panel is open (see `App`). A window that dies
/// unexpectedly latches `failed` and the floater takes over.
#[derive(Default)]
pub struct ProfileHost {
    child: Option<Child>,
    /// The pipe's writer queue: a dedicated thread owns the pipe
    /// itself, so no write ever blocks this (frame) thread behind
    /// a slow child or a snapshot flush in progress.
    writer: Option<mpsc::SyncSender<WireFromParent>>,
    to_main_rx: Option<mpsc::Receiver<ToMain>>,
    reader: Option<std::thread::JoinHandle<()>>,
    lay_tx: Option<mpsc::Sender<LayJob>>,
    failed: bool,
    sent_key: u64,
    /// The last status pushed to the window (version key, epoch
    /// key, recording on): a change is pushed again, so the
    /// window's cached state follows even while it asks for no
    /// snapshot (paused, or showing a saved trace).
    last_status: Option<(Option<LiveVersion>, Option<u64>, Instant)>,
    recording_error: Option<String>,
}

impl Drop for ProfileHost {
    fn drop(&mut self) {
        // the viewer going away takes its window process with it
        // (the child's own pipe EOF closes it too; this is the belt
        // to that braces, and it never waits on the child)
        self.stop_if_running();
    }
}

/// Reap a child that setup failed on, where it stands: it has
/// only just started, so killing it and waiting does not linger.
fn reap_now(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Reap a child on a background thread, giving a polite Close its
/// moment (to save the window geometry) before killing and
/// waiting — no husk of a process is left behind, and nothing
/// waits on the frame thread. If the reaper thread itself cannot
/// start, the kill-and-wait happens here instead (prompt after a
/// kill) rather than dropping the handle unwaited.
fn reap_soon(child: Child) {
    let shared = Arc::new(Mutex::new(child));
    let in_thread = shared.clone();
    let spawned = std::thread::Builder::new().name("aurora-profile-reap".into()).spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let mut guard = in_thread.lock().unwrap_or_else(|e| e.into_inner());
            match guard.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    drop(guard);
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = guard.kill();
                    let _ = guard.wait();
                    break;
                }
            }
        }
    });
    if spawned.is_err() {
        let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.kill();
        let _ = guard.wait();
    }
}

/// Only change the recorder the hosted window saw when the operator clicked.
fn apply_recording_request(profile: &mut FrameProfile, on: bool, expected_id: Option<u64>) -> Result<(), String> {
    if profile.recording_id() != expected_id {
        return Err(aurora_i18n::tr!("profile-viewer-recording-changed").to_owned());
    }
    LocalSource { profile }.set_trace(on)
}

impl ProfileHost {
    fn cleanup_running(&mut self) {
        // dropping the lay sender ends the lay thread; the child
        // is reaped on its own thread (giving a polite Close its
        // moment to save the window geometry, then killing and
        // waiting so no husk of a process is left behind), and
        // the reader thread ends at the pipe's EOF
        self.lay_tx = None;
        if let Some(child) = self.child.take() {
            reap_soon(child);
        }
        self.writer = None;
        self.to_main_rx = None;
        self.reader = None;
        self.sent_key = 0;
        self.last_status = None;
        self.recording_error = None;
    }

    /// Close the window if it is running (its panel was toggled
    /// off): the child is asked to close, then killed if it
    /// lingers — never waited on, on the frame thread.
    pub fn stop_if_running(&mut self) {
        if self.child.is_some() {
            if let Some(writer) = &self.writer {
                let _ = writer.try_send(WireFromParent::Close);
            }
            self.cleanup_running();
        }
    }

    /// Raise the window (P8 pressed while it is already open).
    pub fn focus(&mut self) {
        if let Some(writer) = &self.writer {
            let _ = writer.try_send(WireFromParent::Focus);
        }
    }

    fn spawn(&mut self) -> bool {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                log::warn!("profile viewer: its window process was not found ({e}); using the in-viewer window");
                self.failed = true;
                return false;
            }
        };
        let mut cmd = Command::new(exe);
        cmd.arg("--profile-viewer-serve");
        if let Some(title) = &crate::cli::get().title {
            cmd.arg("--title").arg(title);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                log::warn!("profile viewer: its window did not start ({e}); using the in-viewer window");
                self.failed = true;
                return false;
            }
        };
        let (Some(child_stdin), Some(child_stdout)) = (child.stdin.take(), child.stdout.take()) else {
            reap_now(child);
            self.failed = true;
            return false;
        };
        // the pipe's only writer: every send (frame thread, lay
        // thread, export forwarder) queues here, and this thread
        // alone writes and flushes — a slow child stalls it, never
        // the frame thread behind a snapshot flush. Bounded, so a
        // dead child cannot accumulate snapshots in memory.
        let (writer_tx, writer_rx) = mpsc::sync_channel::<WireFromParent>(64);
        let writer_thread = std::thread::Builder::new().name("aurora-profile-writer".into()).spawn(move || {
            let mut out = BufWriter::new(Box::new(child_stdin) as Box<dyn Write + Send>);
            while let Ok(msg) = writer_rx.recv() {
                let Ok(line) = serde_json::to_string(&msg) else {
                    continue;
                };
                if out.write_all(line.as_bytes()).is_err() || out.write_all(b"\n").is_err() || out.flush().is_err() {
                    break;
                }
            }
        });
        let (to_main_tx, to_main_rx) = mpsc::channel::<ToMain>();
        let reader_tx = to_main_tx.clone();
        let reader = std::thread::Builder::new().name("aurora-profile-wire".into()).spawn(move || {
            let mut lines = BufReader::new(child_stdout).lines();
            while let Some(Ok(line)) = lines.next() {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<WireFromChild>(&line) {
                    Ok(msg) => {
                        if reader_tx.send(wire_to_main(msg)).is_err() {
                            break;
                        }
                    }
                    Err(e) => log::warn!("profile viewer: ignoring an unreadable window line ({e})"),
                }
            }
        });
        let (lay_tx, lay_rx) = mpsc::channel::<LayJob>();
        let lay_writer = writer_tx.clone();
        let lay = std::thread::Builder::new().name("aurora-profile-lay-host".into()).spawn(move || {
            while let Ok(job) = lay_rx.recv() {
                let trace = job.data.lay();
                let _ = lay_writer.send(WireFromParent::FetchReply {
                    id: job.id,
                    version_key: job.version_key,
                    epoch_key: job.epoch_key,
                    trace: Some(wire_trace(&trace)),
                    trace_on: job.trace_on,
                    ui_perf_ms: job.ui_perf_ms,
                });
            }
        });
        match (reader, lay, writer_thread) {
            (Ok(reader), Ok(_lay), Ok(_writer_thread)) => {
                self.child = Some(child);
                self.writer = Some(writer_tx);
                self.to_main_rx = Some(to_main_rx);
                self.reader = Some(reader);
                self.lay_tx = Some(lay_tx);
                self.sent_key = 0;
                true
            }
            _ => {
                log::warn!("profile viewer: its window threads did not start; using the in-viewer window");
                reap_now(child);
                self.failed = true;
                false
            }
        }
    }

    /// Service the window for one frame. Returns true when the
    /// hosted window owns the panel this frame (draw no floater).
    pub fn service(
        &mut self,
        theme: &Theme,
        palette: &Palette,
        font: &str,
        font_scale: f32,
        icons_dir: Option<&Path>,
        profile: &mut FrameProfile,
        open: &mut bool,
    ) -> bool {
        if self.failed {
            return false;
        }
        if self.child.is_none() && !self.spawn() {
            return false;
        }
        let key = theme_config_key(palette, font, font_scale, aurora_i18n::language(), icons_dir);
        if key != self.sent_key
            && let Some(writer) = &self.writer
        {
            // try_send: a full queue (a child that stopped
            // reading) retries next frame instead of stalling
            // this thread; sent_key only advances on a queued send
            if writer
                .try_send(WireFromParent::Theme {
                    config: Box::new(ThemeConfigWire {
                        theme: theme.clone(),
                        palette: WirePalette::from_palette(palette),
                        font: font.to_owned(),
                        font_scale,
                        language: aurora_i18n::language().to_owned(),
                        icons_dir: icons_dir.map(Path::to_path_buf),
                    }),
                })
                .is_ok()
            {
                self.sent_key = key;
            }
        }
        // drain everything the window sent, answering a fetch with
        // a clone made here (the one frame-thread cost that stays,
        // and only at the body's own fetch pace; the laying runs
        // on this host's lay thread)
        while let Some(to_main_rx) = self.to_main_rx.as_ref() {
            let message = match to_main_rx.try_recv() {
                Ok(message) => message,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            match message {
                ToMain::Fetch { id, data_span } => {
                    let state = (profile.trace_on(), profile.averages().map(|a| a.part(Part::UiPerf)));
                    let version_now = profile.live_version();
                    let reply_version = version_key(version_now);
                    let reply_epoch = epoch_key(version_now);
                    match data_span {
                        None => {
                            if let Some(writer) = &self.writer {
                                let _ = writer.try_send(WireFromParent::FetchReply {
                                    id,
                                    version_key: reply_version,
                                    epoch_key: reply_epoch,
                                    trace: None,
                                    trace_on: state.0,
                                    ui_perf_ms: state.1,
                                });
                            }
                        }
                        Some(span) => match profile.live_data(span) {
                            Some(data) => {
                                let job = LayJob {
                                    id,
                                    version_key: reply_version.clone(),
                                    epoch_key: reply_epoch.clone(),
                                    data,
                                    trace_on: state.0,
                                    ui_perf_ms: state.1,
                                };
                                let sent = self.lay_tx.as_ref().is_some_and(|tx| tx.send(job).is_ok());
                                if !sent {
                                    log::warn!("profile viewer: its lay thread stopped; snapshots will wait");
                                    self.lay_tx = None;
                                    if let Some(writer) = &self.writer {
                                        let _ = writer.try_send(WireFromParent::FetchReply {
                                            id,
                                            version_key: reply_version,
                                            epoch_key: reply_epoch,
                                            trace: None,
                                            trace_on: state.0,
                                            ui_perf_ms: state.1,
                                        });
                                    }
                                }
                            }
                            None => {
                                if let Some(writer) = &self.writer {
                                    let _ = writer.try_send(WireFromParent::FetchReply {
                                        id,
                                        version_key: reply_version,
                                        epoch_key: reply_epoch,
                                        trace: None,
                                        trace_on: state.0,
                                        ui_perf_ms: state.1,
                                    });
                                }
                            }
                        },
                    }
                }
                ToMain::SetRecording { on, expected_id } => {
                    self.recording_error = apply_recording_request(profile, on, expected_id).err();
                }
                ToMain::Export { id, svg, suggested } => {
                    // the dialog and its write run on their own
                    // thread, never on this frame thread: a save
                    // dialog standing open must not freeze the
                    // viewer behind it. The outcome it reports
                    // is forwarded over the pipe for the window's
                    // status detail.
                    if let Some(writer) = self.writer.clone() {
                        std::thread::spawn(move || {
                            let outcome = write_svg_with_dialog(svg, suggested);
                            let _ = writer.send(WireFromParent::ExportDone { id, outcome });
                        });
                    }
                }
                ToMain::Closed => {
                    *open = false;
                    self.cleanup_running();
                    return true;
                }
                ToMain::Failed => {
                    // not a close: latch the fallback and let the
                    // floater draw this frame (the panel stays open)
                    self.cleanup_running();
                    self.failed = true;
                    return false;
                }
            }
        }
        if self.reader.as_ref().is_some_and(|t| t.is_finished()) {
            log::warn!("profile viewer: its window ended; using the in-viewer window from here on");
            self.cleanup_running();
            self.failed = true;
            return false;
        }
        if let Some(writer) = &self.writer {
            let version = profile.live_version();
            let recording_id = profile.recording_id();
            let now = Instant::now();
            // Send recording transitions immediately. A newer sample only
            // needs advertising at the same pace as snapshot fetches.
            let due = self.last_status.is_none_or(|(last, last_id, sent)| {
                recording_id != last_id || version.map(|v| v.0) != last.map(|v| v.0) || (version != last && now - sent >= REFRESH)
            });
            if due
                && writer
                    .try_send(WireFromParent::VersionUpdate {
                        version_key: version_key(version),
                        epoch_key: epoch_key(version),
                        recording_id,
                        ui_perf_ms: profile.averages().map(|a| a.part(Part::UiPerf)),
                    })
                    .is_ok()
            {
                self.last_status = Some((version, recording_id, now));
            }
            if let Some(error) = &self.recording_error
                && writer.try_send(WireFromParent::RecordingError { error: error.clone() }).is_ok()
            {
                self.recording_error = None;
            }
        }
        true
    }
}

/// Where the hosted window's size and place rest between opens.
fn window_geometry_path() -> PathBuf {
    crate::settings::config_dir().join("profile-viewer-window.txt")
}

fn saved_geometry() -> Option<(u32, u32, i32, i32)> {
    let text = std::fs::read_to_string(window_geometry_path()).ok()?;
    let mut parts = text.split_whitespace().filter_map(|p| p.parse::<i64>().ok());
    let (w, h, x, y) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((w as u32, h as u32, x as i32, y as i32))
}

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle},
    window::{Window, WindowId},
};

/// The hosted window's GPU surface: its own adapter and device in
/// its own process, painting through egui-wgpu. The CPU painter
/// (the crash-recovery window's) stays as the fallback for when
/// no surface opens — and it is far too slow at this window's
/// size and scale to be the usual path (200 ms and more a frame
/// at 1.5x, measured).
struct GpuPaint {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: egui_wgpu::Renderer,
    config: wgpu::SurfaceConfiguration,
}

impl GpuPaint {
    fn new(window: Arc<Window>, width: u32, height: u32) -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        // SAFETY: `window` is held by the app for the surface's
        // whole life: the gpu field drops before it (in `exiting`
        // and in declaration order), and the surface is never used
        // after that.
        let surface = unsafe {
            let target = wgpu::SurfaceTargetUnsafe::from_display_and_window(&*window, &*window).ok()?;
            instance.create_surface_unsafe(target).ok()?
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes.first().copied()?
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            color_space: Default::default(),
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let renderer = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
        log::info!("profile viewer window: painting on the GPU");
        Some(Self {
            surface,
            device,
            queue,
            renderer,
            config,
        })
    }

    fn reconfigure(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.device, &self.config);
    }
}

/// The hosted window's app, in its own process: the
/// crash-recovery window's shape (own winit loop, own egui
/// context), drawing this module's body under a header that
/// stands in for the floater's title bar.
struct ProfileWindowApp {
    context: egui::Context,
    state: ProfileViewerUi,
    source: RemoteSource,
    // held for its textures' lifetime; widgets resolve through the
    // thread-local set it installed, never through this field
    _icons: crate::ui::icons::Icons,
    /// The icons directory the loaded set came from, so a skin
    /// change reloads it instead of keeping the first skin's icons.
    icons_dir: Option<PathBuf>,
    palette: Palette,
    applied_font: String,
    fonts_ready: bool,
    painter: crate::crash::software::Painter,
    /// The GPU surface, when one opened (the usual path); declared
    /// before `window` so it drops first, as it was made from it.
    gpu: Option<GpuPaint>,
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>>,
    window: Option<Arc<Window>>,
    input: Option<egui_winit::State>,
    last_frame: Instant,
    next_repaint: Option<Instant>,
    frames: u32,
    closed_sent: bool,
    /// The close was deliberate (the window's X, or the viewer's
    /// Close order): an unannounced loop exit instead reports
    /// `Failed`, so the viewer falls back to its floater.
    deliberate_close: bool,
}

impl ProfileWindowApp {
    fn send_closed(&mut self) {
        if !self.closed_sent {
            self.closed_sent = true;
            self.source.send(&WireFromChild::Closed);
        }
    }

    /// A failure to open or draw, as opposed to a deliberate
    /// close: the viewer falls back to its floater for it.
    fn send_failed(&mut self) {
        if !self.closed_sent {
            self.closed_sent = true;
            self.source.send(&WireFromChild::Failed);
        }
    }

    fn apply_config(&mut self, cfg: ThemeConfigWire) {
        self.palette = cfg.palette.to_palette();
        if cfg.language != aurora_i18n::language() {
            aurora_i18n::select("default", Some(&cfg.language));
        }
        cfg.theme.apply(&self.context, cfg.font_scale);
        if cfg.font != self.applied_font {
            self.applied_font = cfg.font;
            self.fonts_ready = crate::ui::fonts::apply(&self.context, &self.applied_font);
        }
        if cfg.icons_dir != self.icons_dir {
            self.icons_dir = cfg.icons_dir.clone();
            let icons = crate::ui::icons::Icons::load_local(&self.context, cfg.icons_dir.as_deref());
            icons.install_local();
            self._icons = icons;
        }
    }

    /// Drain the viewer's messages. Returns true when the window
    /// should exit (its panel was toggled off).
    fn poll_host(&mut self) -> bool {
        let mut exit = false;
        let mut recording_error = None;
        // Keep the sidebar current while the plot is frozen. Polling the
        // scan does not need a draw unless the file list actually changed.
        let mut repaint = self.state.sidebar_open && refresh_files(&mut self.state);
        let previous_recording = self.source.recording();
        let previous_version = self.source.live_version();
        for message in self.source.drain_msgs() {
            match message {
                WireFromParent::Theme { config } => {
                    self.apply_config(*config);
                    repaint = true;
                }
                WireFromParent::VersionUpdate {
                    version_key,
                    epoch_key,
                    recording_id,
                    ui_perf_ms,
                } => {
                    self.source.recording_id = recording_id;
                    self.source
                        .apply_status_update(version_key, epoch_key, recording_id.is_some(), ui_perf_ms);
                }
                WireFromParent::Focus => {
                    if let Some(window) = &self.window {
                        window.focus_window();
                    }
                }
                WireFromParent::Close => {
                    self.deliberate_close = true;
                    exit = true;
                }
                WireFromParent::ExportDone { id, outcome } => {
                    self.source.forward_export(id, outcome);
                    repaint = true;
                }
                WireFromParent::RecordingError { error } => {
                    recording_error = Some(error);
                    repaint = true;
                }
                WireFromParent::FetchReply { .. } => {}
            }
        }
        let recording = self.source.recording();
        if previous_recording != recording {
            sync_recording(&mut self.state, recording);
            repaint = true;
        }
        if recording_error.is_some() {
            self.state.recording_error = recording_error;
        }
        if self.state.loaded_name.is_none() && (self.state.follow || self.state.playing) && previous_version != self.source.live_version() {
            repaint = true;
        }
        if repaint {
            self.next_repaint = Some(Instant::now());
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        exit
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(10, 8)))
            .show(ui, |ui| {
                // a stand-in for the floater's title bar: the title
                // at the left, and at the right the recording
                // switch with the pan help — the same words and the
                // same switch, in the window's own bar. The switch
                // sits at the right end (not beside the title, where
                // "Profile viewer  Profile timeline" read as one
                // title).
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(aurora_i18n::tr!("dev-toolbox-p8")).size(14.0).strong().color(p.ink));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        crate::ui::widgets::icon_button(
                            ui,
                            &p,
                            "help-circle-filled",
                            aurora_i18n::tr!("profile-viewer-help-pan-space"),
                            true,
                        );
                        let mut recording = self.source.recording().on;
                        if crate::ui::widgets::switch_labeled(ui, &p, &mut recording, aurora_i18n::tr!("dev-toolbox-p7")).changed() {
                            self.state.recording_error = self.source.set_trace(recording).err();
                        }
                    });
                });
                body(ui, &p, &mut self.state, &mut self.source);
            });
    }

    /// Paint one frame on the GPU surface: the panel colour as the
    /// clear, egui-wgpu over it (the main renderer's own pattern,
    /// without its scene passes). Returns whether a frame was
    /// presented: a lost or outdated surface image reconfigures
    /// and skips the frame (the caller redraws at once), but the
    /// frame's texture changes are applied either way — applied
    /// only on the presented path, a skipped frame would lose the
    /// font atlas update its caller then consumes.
    fn render_gpu(
        &mut self,
        size: winit::dpi::PhysicalSize<u32>,
        primitives: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
        textures_delta: &egui::TexturesDelta,
    ) -> anyhow::Result<bool> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(false);
        };
        if gpu.config.width != size.width || gpu.config.height != size.height {
            gpu.reconfigure(size.width, size.height);
        }
        // the frame's texture changes (the font atlas, the icons)
        // belong to the renderer before its buffers upload — and
        // before the surface image is acquired, so a skipped
        // presentation still keeps them (see above)
        for (id, deltas) in &textures_delta.set {
            for delta in deltas {
                gpu.renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gpu.reconfigure(size.width, size.height);
                for id in &textures_delta.free {
                    gpu.renderer.free_texture(id);
                }
                return Ok(false);
            }
            _ => {
                for id in &textures_delta.free {
                    gpu.renderer.free_texture(id);
                }
                return Ok(false);
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("profile viewer ui"),
        });
        let sd = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point,
        };
        gpu.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, primitives, &sd);
        {
            let [r, g, b, _] = self.palette.panel.to_array();
            let channel = |v: u8| f64::from(v) / 255.0;
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("profile viewer background"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: channel(r),
                            g: channel(g),
                            b: channel(b),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            gpu.renderer.render(&mut pass.forget_lifetime(), primitives, &sd);
        }
        gpu.queue.submit(Some(encoder.finish()));
        gpu.queue.present(frame);
        for id in &textures_delta.free {
            gpu.renderer.free_texture(id);
        }
        Ok(true)
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        use std::num::NonZeroU32;
        if self.poll_host() {
            event_loop.exit();
            return Ok(());
        }
        if !self.fonts_ready {
            self.fonts_ready = crate::ui::fonts::apply(&self.context, &self.applied_font);
        }
        let window = self
            .window
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing profile window"))?
            .clone();
        let size = window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        let raw = self
            .input
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("missing profile input"))?
            .take_egui_input(&window);
        let context = self.context.clone();
        let frame_start = Instant::now();
        let mut output = context.run_ui(raw, |ui| self.content(ui));
        self.input
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("missing profile input"))?
            .handle_platform_output_with_event_loop(&window, event_loop, output.platform_output);
        let ui_ms = frame_start.elapsed().as_millis();
        let primitives = context.tessellate(output.shapes, output.pixels_per_point);
        let tess_ms = frame_start.elapsed().as_millis();
        let painted: anyhow::Result<()> = if self.gpu.is_some() {
            match self.render_gpu(size, &primitives, output.pixels_per_point, &output.textures_delta) {
                Ok(presented) => {
                    if !presented {
                        // the surface was reconfigured under a skipped
                        // frame: redraw at once, so recovery does not
                        // depend on the next input event
                        window.request_redraw();
                    }
                    self.frames += 1;
                    Ok(())
                }
                Err(e) => Err(e),
            }
        } else {
            // an error here (surface, buffer, capture or present) must
            // still leave through the `clear` below, before its `?`
            (|| -> anyhow::Result<()> {
                let surface = self.surface.as_mut().ok_or_else(|| anyhow::anyhow!("missing profile surface"))?;
                surface.resize(width, height).map_err(|e| anyhow::anyhow!("{e}"))?;
                let mut buffer = surface.buffer_mut().map_err(|e| anyhow::anyhow!("{e}"))?;
                self.painter.paint(
                    &mut buffer,
                    [size.width as usize, size.height as usize],
                    &primitives,
                    &output.textures_delta,
                    output.pixels_per_point,
                    self.palette.panel,
                );
                self.frames += 1;
                // `AURORA_PROFILE_WINDOW_CAPTURE=<file.png>`: a screenshot
                // of this window alone, for the hosted path's own checks
                // (the in-viewer capture keeps the floater's). The frame
                // it lands on is `AURORA_PROFILE_WINDOW_CAPTURE_FRAMES`
                // (default 3), later ones letting a snapshot fetch land.
                // A capture forces this CPU path (see `resumed`).
                let capture_frame: u32 = std::env::var("AURORA_PROFILE_WINDOW_CAPTURE_FRAMES")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(3)
                    .max(1);
                if self.frames == capture_frame
                    && let Some(path) = std::env::var_os("AURORA_PROFILE_WINDOW_CAPTURE")
                {
                    let rgba: Vec<_> = buffer
                        .iter()
                        .flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, 255])
                        .collect();
                    image::save_buffer(path, &rgba, size.width, size.height, image::ColorType::Rgba8)?;
                    log::info!("profile viewer window captured");
                    if std::env::var_os("AURORA_PROFILE_WINDOW_CAPTURE_EXIT").is_some() {
                        // a capture-and-exit is the test asking us to
                        // leave, not a failure: report it as a close
                        self.deliberate_close = true;
                        event_loop.exit();
                    }
                }
                buffer.present().map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok(())
            })()
        };
        // both painters borrowed the delta (applied above, frees
        // included on every path): clear it in place, or dropping
        // the output with a nonempty delta asserts in debug
        // epaint builds when the font atlas first installs (and an
        // assignment would drop the old, nonempty delta first). Done
        // before `painted` is checked, so an error path clears it too.
        output.textures_delta.clear();
        painted?;
        // name a frame that felt slow, so lag reports arrive with
        // numbers instead of impressions
        let total_ms = frame_start.elapsed().as_millis();
        if total_ms > 30 {
            log::warn!(
                "profile viewer window frame: ui {} ms, tessellate {} ms, paint {} ms ({}x{} at {:.2}x{})",
                ui_ms,
                tess_ms - ui_ms,
                total_ms - tess_ms,
                size.width,
                size.height,
                output.pixels_per_point,
                if self.gpu.is_some() { ", GPU" } else { ", CPU painter" }
            );
        }
        self.last_frame = Instant::now();
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|o| o.repaint_delay)
            .unwrap_or(Duration::MAX);
        self.next_repaint = if self.frames < 3 {
            Some(self.last_frame)
        } else {
            self.last_frame.checked_add(delay)
        };
        Ok(())
    }
}

impl ApplicationHandler for ProfileWindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let setup = || -> anyhow::Result<_> {
            let title = match &crate::cli::get().title {
                Some(title) => format!("{} — {title}", aurora_i18n::tr!("dev-toolbox-p8")),
                None => aurora_i18n::tr!("dev-toolbox-p8").to_owned(),
            };
            let mut attrs = crate::cli::with_desktop_id(Window::default_attributes())
                .with_title(title)
                .with_min_inner_size(winit::dpi::LogicalSize::new(760.0, 260.0));
            attrs = match saved_geometry() {
                Some((w, h, x, y)) => attrs
                    .with_inner_size(winit::dpi::PhysicalSize::new(w, h))
                    .with_position(winit::dpi::PhysicalPosition::new(x, y)),
                None => attrs.with_inner_size(winit::dpi::LogicalSize::new(1040.0, 420.0)),
            };
            let window = Arc::new(event_loop.create_window(attrs)?);
            // the GPU surface where one opens; a capture forces the
            // CPU painter, whose buffer a screenshot can read back
            let capture_forces_cpu = std::env::var_os("AURORA_PROFILE_WINDOW_CAPTURE").is_some();
            let size = window.inner_size();
            let gpu = if capture_forces_cpu {
                None
            } else {
                GpuPaint::new(window.clone(), size.width, size.height)
            };
            let surface = match &gpu {
                Some(_) => None,
                None => {
                    if !capture_forces_cpu {
                        log::warn!("profile viewer window: no GPU surface opened, painting on the CPU");
                    }
                    let display = softbuffer::Context::new(event_loop.owned_display_handle()).map_err(|e| anyhow::anyhow!("{e}"))?;
                    Some(softbuffer::Surface::new(&display, window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?)
                }
            };
            let input = egui_winit::State::new(
                self.context.clone(),
                egui::ViewportId::ROOT,
                &window,
                Some(window.scale_factor() as f32),
                None,
                None,
            );
            Ok((window, gpu, surface, input))
        };
        match setup() {
            Ok((window, gpu, surface, input)) => {
                window.request_redraw();
                self.window = Some(window);
                self.gpu = gpu;
                self.surface = surface;
                self.input = Some(input);
            }
            Err(error) => {
                log::warn!("profile viewer: its window did not open ({error})");
                self.send_failed();
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            self.deliberate_close = true;
            self.send_closed();
            event_loop.exit();
            return;
        }
        if let (Some(input), Some(window)) = (&mut self.input, &self.window) {
            let response = input.on_window_event(window, &event);
            if response.repaint {
                self.next_repaint = Some(Instant::now());
            }
        }
        if matches!(event, WindowEvent::RedrawRequested)
            && let Err(error) = self.render(event_loop)
        {
            log::warn!("profile viewer: its window stopped ({error})");
            self.send_failed();
            event_loop.exit();
        }
    }

    /// As the crash-recovery window does: the input state, surface
    /// and window go while the event loop still lives (Wayland
    /// destroys the clipboard's objects on a closed connection).
    /// The size and place rest for the next open.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            let size = window.inner_size();
            let pos = window.outer_position().unwrap_or_default();
            let path = window_geometry_path();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&path, format!("{} {} {} {}\n", size.width, size.height, pos.x, pos.y));
        }
        self.gpu = None;
        self.input = None;
        self.surface = None;
        self.window = None;
        // an exit nobody asked for (a failed loop, say) reports
        // Failed, not Closed: the viewer falls back to its floater
        // instead of taking the panel down with the window
        if self.deliberate_close {
            self.send_closed();
        } else {
            self.send_failed();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.poll_host() {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        if self.next_repaint.is_some_and(|next| next <= now) {
            self.next_repaint = None;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        // wake at the next repaint, and at least ten times a second
        // to poll the viewer's messages (an idle window with no
        // repaint scheduled still wakes at that poll tick, never
        // immediately: WaitUntil(now) would spin this thread)
        let poll_at = now + Duration::from_millis(100);
        let wake = self.next_repaint.map_or(poll_at, |next| next.min(poll_at)).max(now);
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}

/// The hosted window process: reads the viewer's lines on a
/// thread, draws on this one, and answers over stdout. Dispatched
/// from `main` on `--profile-viewer-serve`, before the crash
/// watcher, the logs and the renderer — none of which a window
/// that only draws profiles needs.
pub fn run_child() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Stderr)
        .format_timestamp_secs()
        .try_init();
    let (tx, rx) = mpsc::channel::<WireFromParent>();
    let (fetch_tx, fetch_rx) = mpsc::channel::<WireFromParent>();
    std::thread::spawn(move || {
        let mut lines = BufReader::new(std::io::stdin()).lines();
        while let Some(Ok(line)) = lines.next() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(msg) = serde_json::from_str::<WireFromParent>(&line) {
                // fetch replies go to the fetch channel (a fetch
                // thread may hold its receiver); everything else
                // to the window's own queue
                let is_reply = matches!(msg, WireFromParent::FetchReply { .. });
                let sent = if is_reply { fetch_tx.send(msg) } else { tx.send(msg) };
                if sent.is_err() && !is_reply {
                    break;
                }
            }
        }
        // the viewer's end of the pipe closed (it exited or was
        // killed): close the window rather than orphan it
        let _ = tx.send(WireFromParent::Close);
    });
    let writer: PipeWriter = Arc::new(Mutex::new(BufWriter::new(Box::new(std::io::stdout()) as Box<dyn Write + Send>)));
    let mut source = RemoteSource {
        writer,
        rx,
        fetch_rx: Some(fetch_rx),
        pending_fetch: None,
        ready_fetch: None,
        stash: VecDeque::new(),
        next_id: 0,
        trace_on: false,
        recording_id: None,
        ui_perf_ms: None,
        version: None,
        version_base: Instant::now(),
        recording_epoch: None,
        epoch_sequence: 0,
        current_epoch_key: None,
        status_known: false,
        pending_exports: VecDeque::new(),
        next_export_id: 0,
    };
    let Some(cfg) = source.wait_theme() else {
        log::warn!("profile viewer: no theme arrived for its window; staying closed");
        source.send(&WireFromChild::Failed);
        return;
    };
    let context = egui::Context::default();
    // Drawn on events and repaints only: the system font scan's few
    // milliseconds are waited for here, as the crash window waits.
    crate::ui::fonts::fallback::wait();
    cfg.theme.apply(&context, cfg.font_scale);
    let fonts_ready = crate::ui::fonts::apply(&context, &cfg.font);
    let icons = crate::ui::icons::Icons::load_local(&context, cfg.icons_dir.as_deref());
    icons.install_local();
    if cfg.language != aurora_i18n::language() {
        aurora_i18n::select("default", Some(&cfg.language));
    }
    let event_loop = match EventLoop::builder().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            log::warn!("profile viewer: its window's event loop did not start ({error})");
            source.send(&WireFromChild::Failed);
            return;
        }
    };
    let mut app = ProfileWindowApp {
        context,
        state: ProfileViewerUi::default(),
        source,
        _icons: icons,
        icons_dir: cfg.icons_dir.clone(),
        palette: cfg.palette.to_palette(),
        applied_font: cfg.font,
        fonts_ready,
        painter: Default::default(),
        gpu: None,
        surface: None,
        window: None,
        input: None,
        last_frame: Instant::now(),
        next_repaint: Some(Instant::now()),
        frames: 0,
        deliberate_close: false,
        closed_sent: false,
    };
    if let Err(error) = event_loop.run_app(&mut app) {
        log::warn!("profile viewer: its window ended ({error})");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn ev(name: &'static str, lane: u32, start_us: u64, dur_us: u64) -> LaidEvent {
        LaidEvent {
            name: name.into(),
            lane,
            start_us,
            dur_us,
            frame: 1,
            args: "{}".to_owned(),
            off_cpu_ms: 0.0,
        }
    }

    #[test]
    fn overlapping_slices_stack_and_sequential_slices_share_a_row() {
        // a frame strip, its lap, a part inside the lap, and a part
        // nested in that part: each level overlaps the one above it,
        // so each takes the next row; the next frame's strip, laid
        // after them, reuses the first row.
        let events = vec![
            ev("frame", 1, 0, 7_000),
            ev("ui", 1, 2_000, 5_000),
            ev("u_bars", 1, 2_000, 3_000),
            ev("u_bars_detail", 1, 2_000, 1_000),
            ev("frame", 1, 10_000, 4_000),
            ev("ui", 1, 11_000, 2_000),
        ];
        let (rows, lane_rows) = pack_rows(&events, None).unwrap();
        assert_eq!(rows, vec![0, 1, 2, 3, 0, 1]);
        assert_eq!(lane_rows[0], 4);
    }

    #[test]
    fn lanes_pack_independently_and_unknown_lanes_stay_on_row_zero() {
        let events = vec![
            ev("ui", 1, 0, 5_000),
            ev("finish", 2, 0, 5_000),
            ev("shadow", 3, 0, 5_000),
            ev("step", 4, 0, 5_000),
            ev("bake", 18, 0, 9_000),
            ev("finish_wait", 2, 3_000, 2_000),
            ev("compile", 7, 0, 5_000),
        ];
        let (rows, lane_rows) = pack_rows(&events, None).unwrap();
        assert_eq!(rows, vec![0, 0, 0, 0, 0, 1, 0]);
        assert_eq!(lane_rows, [1, 2, 1, 1, 1]);
    }

    #[test]
    fn a_slice_ending_exactly_at_the_next_start_shares_its_row() {
        let events = vec![ev("events", 1, 0, 2_000), ev("ui", 1, 2_000, 5_000), ev("zero", 1, 2_000, 0)];
        let (rows, lane_rows) = pack_rows(&events, None).unwrap();
        assert_eq!(rows, vec![0, 0, 0]);
        assert_eq!(lane_rows[0], 1);
    }

    #[test]
    fn tick_steps_give_at_most_six_marks() {
        for span in [50_000u64, 500_000, 2_000_000, 20_000_000, 120_000_000] {
            let step = tick_step(span);
            assert!(span / step <= 6, "span {span} step {step}");
            assert_eq!(step % 10_000, 0);
        }
        assert_eq!(tick_step(2_000_000), 500_000);
    }

    #[test]
    fn zoom_and_pan_ranges_clamp_to_the_recording() {
        let bounds = (0u64, 100_000u64);
        // zooming in on the centre halves the span around it
        assert_eq!(zoom_range((40_000, 60_000), 50_000, 2.0, bounds), (45_000, 55_000));
        // zooming out past the whole recording fits it exactly
        assert_eq!(zoom_range((40_000, 60_000), 50_000, 0.1, bounds), (0, 100_000));
        // zooming in stops at the smallest span
        let z = zoom_range((49_000, 51_000), 50_000, 100.0, bounds);
        assert_eq!(z.1 - z.0, MIN_SPAN_US);
        // panning clamps at both ends without changing the span
        assert_eq!(pan_range((40_000, 60_000), 80_000, bounds), (80_000, 100_000));
        assert_eq!(pan_range((40_000, 60_000), -80_000, bounds), (0, 20_000));
        assert_eq!(pan_range((40_000, 60_000), i64::MAX / 4, bounds), (80_000, 100_000));
        // a view wider than the bounds (the paused-at-fetch-span
        // case that panicked a drag) pans to the whole bounds
        // instead of clamping a start range whose min exceeds its max
        assert_eq!(pan_range((40_000, 60_000), 10_000, (45_000, 55_000)), (45_000, 55_000));
        assert_eq!(pan_range((40_000, 60_000), -10_000, (45_000, 55_000)), (45_000, 55_000));
        // a following view's span zoom keeps following: zooming in
        // and out changes only the span, clamped at both ends
        assert_eq!(zoom_span(2_000_000, 2.0), 1_000_000);
        assert_eq!(zoom_span(2_000_000, 0.5), 4_000_000);
        assert_eq!(zoom_span(MIN_SPAN_US, 100.0), MIN_SPAN_US);
        assert_eq!(zoom_span(MAX_SPAN_US, 0.1), MAX_SPAN_US);
        // the fetch keeps at least the default span around a
        // zoomed-in following view, and never lays past the ring
        assert_eq!(fetch_span(500_000), DEFAULT_SPAN_US);
        assert_eq!(fetch_span(5_000_000), 5_000_000);
        assert_eq!(fetch_span(60_000_000), MAX_SPAN_US);
    }

    #[test]
    fn cache_main_first_ignores_the_render_lookback() {
        // a render slice before the first main slice must not widen
        // the scrollbar's range (that is what summoned it at the
        // default span, lookback reading as context)
        let events = vec![ev("lists", 2, 0, 1_000), ev("frame", 1, 5_000, 1_000), ev("ui", 1, 6_000, 500)];
        let cache = Cache::build(None, 0, 10_000, events, None).unwrap();
        assert_eq!(cache.first_us, 0);
        assert_eq!(cache.main_first_us, 5_000);
        // with no main slice at all, the cache start stands in
        let cache = Cache::build(None, 2_000, 3_000, vec![ev("lists", 2, 2_000, 1_000)], None).unwrap();
        assert_eq!(cache.main_first_us, 2_000);
    }

    #[test]
    fn row_height_fills_the_plot_and_clamps() {
        let gaps = LANE_GAP * (LANES.len() - 1) as f32;
        // exactly the nominal height when the plot has room for it
        assert_eq!(row_height(AXIS_H + gaps + 15.0 * 10.0, 10), 15.0);
        // a tall window grows rows, but only to the cap
        assert_eq!(row_height(10_000.0, 10), ROW_H_MAX);
        assert_eq!(row_height(AXIS_H + gaps + 20.0 * 10.0, 10), 20.0);
        // a short window shrinks rows to the floor instead of
        // clipping the last lane away
        assert_eq!(row_height(AXIS_H + gaps + 3.0 * 10.0, 10), ROW_H_MIN);
        // zero rows never divides by zero
        assert_eq!(row_height(AXIS_H + gaps + 15.0, 0), 15.0);
    }

    #[test]
    fn the_pie_card_height_grows_with_its_legend() {
        assert_eq!(pie_card_height(0, false), 16.0 + 20.0 + 92.0);
        assert_eq!(pie_card_height(8, false), 16.0 + 20.0 + 144.0);
        assert_eq!(pie_card_height(2, true), 16.0 + 20.0 + 92.0);
    }

    #[test]
    fn pie_totals_group_laps_by_module() {
        use crate::ui::monitor::model::RowId;
        assert_eq!(lap_parent_row(Lap::Ui), RowId::Interface);
        assert_eq!(lap_parent_row(Lap::Render), RowId::Render);
        assert_eq!(lap_parent_row(Lap::Stream), RowId::Textures);
        assert_eq!(lap_parent_row(Lap::Sync), RowId::Scene);
        let mut f = ev("frame", 1, 0, 10_000);
        f.frame = 1;
        let mut ui_lap = ev("ui", 1, 1_000, 3_000);
        ui_lap.frame = 1;
        let mut sync_lap = ev("sync", 1, 5_000, 2_000);
        sync_lap.frame = 1;
        let mut part = ev("u_perf", 1, 1_500, 500);
        part.frame = 1;
        let cache = Cache::build(None, 0, 10_000, vec![f, ui_lap, sync_lap, part], None).unwrap();
        // laps only (the u_perf part at row 2+ is not a lap), grouped
        // by module, largest first
        assert_eq!(
            pie_totals(&cache, (0, 10_000)),
            vec![(RowId::Interface, 3_000), (RowId::Scene, 2_000)]
        );
        assert!(pie_totals(&cache, (20_000, 30_000)).is_empty());
        let (values, frames) = frame_series(&cache, (0, 10_000));
        assert_eq!(frames, vec![1]);
        assert_eq!(values, vec![10.0]);
        // capping merges everything past seven rows into Other,
        // which takes the eighth slot itself
        let many: Vec<(RowId, u64)> = (0..10u64).map(|i| (RowId::Render, i + 1)).collect();
        let capped = capped_pie_slices(many);
        assert_eq!(capped.len(), 8);
        assert_eq!(capped[7], (RowId::Other, 8 + 9 + 10));
    }

    #[test]
    fn search_and_frame_stepping_walk_the_cache() {
        let mut a = ev("frame", 1, 0, 1_000);
        a.frame = 1;
        let mut b = ev("u_perf", 1, 100, 900);
        b.frame = 1;
        let mut c = ev("frame", 1, 2_000, 1_000);
        c.frame = 2;
        let mut d = ev("U_Bars", 1, 2_100, 100);
        d.frame = 2;
        let cache = Cache::build(None, 0, 3_000, vec![a, b, c, d], None).unwrap();
        // case-insensitive, in start order
        assert_eq!(find_matches(&cache, "u_"), vec![1, 3]);
        assert!(find_matches(&cache, "").is_empty());
        assert!(find_matches(&cache, "nope").is_empty());
        // stepping goes frame strip to frame strip
        assert_eq!(step_frame(&cache, 1, 1), Some(2));
        assert_eq!(step_frame(&cache, 2, -1), Some(0));
        assert_eq!(step_frame(&cache, 2, 1), None);
        // the frame view frames the strip with its padding
        assert_eq!(frame_view(&cache, &cache.events[1]), (0, 3_000));
    }

    #[test]
    fn svg_export_carries_the_shown_slices_escaped() {
        let mut f = ev("frame", 1, 0, 1_000);
        f.frame = 7;
        let mut u = ev("a<b>&\"c\"", 1, 100, 500);
        u.off_cpu_ms = 0.0;
        let cache = Cache::build(None, 0, 2_000, vec![f, u], None).unwrap();
        let p = crate::high_contrast::palette();
        let svg = build_svg(&cache, (0, 2_000), &p, 400.0, 15.0, [true; LANES.len()], false);
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.contains("<rect"), "{svg}");
        assert!(svg.contains("a&lt;b&gt;&amp;&quot;c&quot;"), "{svg}");
        assert!(svg.contains("main"), "{svg}");
        assert_eq!(xml_escape("<&>\""), "&lt;&amp;&gt;&quot;");
        assert_eq!(svg_hex(Color32::from_rgb(0x12, 0x34, 0x56)), "#123456");
    }

    #[test]
    fn svg_export_replaces_a_file_and_reports_a_refused_destination() {
        let dir = std::env::temp_dir().join(format!("aurora-profile-svg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("capture.svg");
        std::fs::write(&path, "previous export").unwrap();
        assert_eq!(write_svg(&path, "<svg/>"), ExportOutcome::Saved("capture.svg".into()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<svg/>");

        let occupied = dir.join("occupied.svg");
        std::fs::create_dir(&occupied).unwrap();
        let existing = occupied.join("keep.svg");
        std::fs::write(&existing, "keep me").unwrap();
        assert!(matches!(write_svg(&occupied, "<svg/>"), ExportOutcome::Failed(error) if !error.is_empty()));
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep me");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "temporary export cleaned up");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_trace_parses_its_shown_slices() {
        let json = r#"{"traceEvents":[
            {"name":"main","cat":"__metadata","ph":"M","ts":0,"pid":0,"tid":1,"args":{"name":"main"}},
            {"name":"frame","cat":"main","ph":"X","ts":1000,"dur":7000,"tid":1,"args":{"frame":3}},
            {"name":"ui","cat":"main","ph":"X","ts":3000,"dur":2000,"tid":1,"args":{"frame":3,"off_cpu_ms":0.5}},
            {"name":"lists","cat":"render","ph":"X","ts":9000,"dur":1500,"tid":2,"args":{"frame":7}},
            {"name":"shadow","cat":"gpu","ph":"X","ts":11000,"dur":500,"tid":3,"args":{"frame":7}},
            {"name":"workers","cat":"workers","ph":"C","ts":1000,"tid":20,"args":{"data":{}}},
            {"name":"compile","cat":"compile","ph":"X","ts":2000,"dur":9000,"tid":5,"args":{"frame":1}}
        ],"profileFrames":1}"#;
        let loaded = parse_trace(std::io::Cursor::new(json)).expect("parses");
        assert_eq!(loaded.events.len(), 4);
        assert_eq!(loaded.first_us, 1_000);
        assert_eq!(loaded.last_us, 11_500);
        let ui = loaded.events.iter().find(|e| e.name == "ui").expect("kept");
        assert_eq!((ui.start_us, ui.dur_us, ui.frame), (3_000, 2_000, 3));
        assert_eq!(ui.off_cpu_ms, 0.5);
        assert!(loaded.events.iter().all(|e| lane_index(e.lane).is_some()));
    }

    #[test]
    fn import_limits_apply_to_decoded_gzip_and_cancelled_reads() {
        let json = br#"{"traceEvents":[]} "#;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(json).unwrap();
        let compressed = encoder.finish().unwrap();
        let cancelled = AtomicBool::new(false);
        let parse = |remaining| {
            parse_trace(BufReader::new(TraceInput {
                reader: flate2::read::MultiGzDecoder::new(compressed.as_slice()),
                remaining,
                cancelled: &cancelled,
            }))
        };
        assert!(parse(json.len() as u64).is_ok());
        assert!(parse(json.len() as u64 - 1).is_err());
        cancelled.store(true, Ordering::Relaxed);
        assert!(parse(json.len() as u64).is_err());
    }

    #[test]
    fn trace_import_rejects_a_non_regular_path() {
        let error = load_trace_file(&std::env::temp_dir(), &AtomicBool::new(false))
            .err()
            .expect("a directory cannot be imported");
        assert_eq!(error, aurora_i18n::tr!("profile-viewer-load-not-file"));
    }

    #[test]
    fn stale_hosted_stop_cannot_stop_the_successor_recording() {
        let mut profile = FrameProfile::new(false);
        profile.set_trace(true);
        let first = profile.recording_id();
        assert!(first.is_some());
        profile.set_trace(false);
        profile.set_trace(true);
        let second = profile.recording_id();
        assert!(second.is_some());
        assert_ne!(first, second);
        assert!(apply_recording_request(&mut profile, false, first).is_err());
        assert_eq!(profile.recording_id(), second);
        profile.set_trace(false);
    }

    #[test]
    fn another_trace_selection_cancels_the_worker_and_keeps_only_the_latest_path() {
        let (_result, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut state = ProfileViewerUi {
            loading: Some(Loading {
                name: "first.json".into(),
                path: "first.json".into(),
                rx,
                cancelled: Arc::clone(&cancelled),
            }),
            ..Default::default()
        };
        start_load(&mut state, "second.json".into());
        start_load(&mut state, "third.json".into());
        assert!(cancelled.load(Ordering::Relaxed));
        assert_eq!(state.loading.unwrap().path, Path::new("first.json"));
        assert_eq!(state.next_load.as_deref(), Some(Path::new("third.json")));
    }

    #[test]
    fn restarting_recording_reattaches_a_paused_plot_but_preserves_a_saved_trace() {
        let epoch = Instant::now();
        let mut state = ProfileViewerUi::default();
        let first = RecordingStatus {
            on: true,
            epoch: Some(epoch),
        };
        let next = RecordingStatus {
            on: true,
            epoch: Some(epoch + Duration::from_secs(1)),
        };
        sync_recording(&mut state, first);
        state.follow = false;
        state.view = Some((5, 10));
        sync_recording(&mut state, first);
        assert!(!state.follow);
        sync_recording(&mut state, RecordingStatus::default());
        sync_recording(&mut state, next);
        assert!(state.follow);
        assert!(state.view.is_none());

        state.loaded_name = Some("saved.json".into());
        state.follow = false;
        state.view = Some((20, 40));
        sync_recording(&mut state, RecordingStatus::default());
        assert_eq!(state.loaded_name.as_deref(), Some("saved.json"));
        assert_eq!(state.view, Some((20, 40)));
        assert!(!state.follow);
    }

    #[test]
    fn theme_key_moves_with_the_palette_and_the_font() {
        let theme = crate::theme::Theme::default();
        let palette = theme.palette();
        let base = theme_config_key(&palette, "Inter", 1.0, "en", None);
        // unchanged inputs, same key (no resend every frame)
        assert_eq!(base, theme_config_key(&palette, "Inter", 1.0, "en", None));
        // a colour outside the slice palette's subset still moves it
        let mut other = palette;
        other.panel = Color32::from_rgb(1, 2, 3);
        assert_ne!(base, theme_config_key(&other, "Inter", 1.0, "en", None));
        assert_ne!(base, theme_config_key(&palette, "Other", 1.0, "en", None));
        assert_ne!(base, theme_config_key(&palette, "Inter", 1.25, "en", None));
        assert_ne!(base, theme_config_key(&palette, "Inter", 1.0, "fr", None));
    }

    #[test]
    fn a_cut_off_viewer_answers_from_its_last_state() {
        // the viewer gone (its pipe closed): fetches answer from
        // the cached state at once, never blocking the window on a
        // reply that cannot come
        let (tx, rx) = mpsc::channel::<WireFromParent>();
        drop(tx);
        let (fetch_tx, fetch_rx) = mpsc::channel::<WireFromParent>();
        drop(fetch_tx);
        let writer: PipeWriter = Arc::new(Mutex::new(BufWriter::new(Box::new(std::io::sink()) as Box<dyn Write + Send>)));
        let mut source = RemoteSource {
            writer,
            rx,
            fetch_rx: Some(fetch_rx),
            pending_fetch: None,
            ready_fetch: None,
            stash: VecDeque::new(),
            next_id: 0,
            trace_on: true,
            recording_id: None,
            ui_perf_ms: Some(0.5),
            version: None,
            version_base: Instant::now(),
            recording_epoch: None,
            epoch_sequence: 0,
            current_epoch_key: None,
            status_known: false,
            pending_exports: VecDeque::new(),
            next_export_id: 0,
        };
        assert!(source.recording().on);
        assert_eq!(source.live_version(), None);
        assert!(source.snapshot(1_000_000).is_none());
        assert_eq!(source.ui_perf_ms(), Some(0.5));
        // an export waits for its reply, then reports the file name
        let (done_tx, done_rx) = mpsc::channel();
        source.export_svg("<svg/>".to_owned(), "x.svg".to_owned(), done_tx, &mut None);
        assert_eq!(source.pending_exports.len(), 1);
        let first_id = source.pending_exports[0].0;
        source.forward_export(first_id, ExportOutcome::Saved("done.svg".into()));
        assert_eq!(done_rx.try_recv(), Ok(ExportOutcome::Saved("done.svg".into())));
        // cancellation and write failure reach their own request channels
        let (done_tx, cancelled_rx) = mpsc::channel();
        source.export_svg("<svg/>".to_owned(), "x.svg".to_owned(), done_tx, &mut None);
        let second_id = source.pending_exports[0].0;
        assert_ne!(second_id, first_id);
        let (done_tx, failed_rx) = mpsc::channel();
        source.export_svg("<svg/>".to_owned(), "y.svg".to_owned(), done_tx, &mut None);
        let third_id = source.pending_exports[1].0;
        source.forward_export(third_id, ExportOutcome::Failed("disk full".into()));
        source.forward_export(second_id, ExportOutcome::Cancelled);
        assert_eq!(cancelled_rx.try_recv(), Ok(ExportOutcome::Cancelled));
        assert_eq!(failed_rx.try_recv(), Ok(ExportOutcome::Failed("disk full".into())));
        assert!(source.pending_exports.is_empty());
        // synthetic versions: the same key, the same version; a new
        // key, a new version
        let a = source.synthetic_version("one");
        assert_eq!(a, source.synthetic_version("one"));
        assert_ne!(a, source.synthetic_version("two"));
        // a snapshot from a superseded recording is dropped: the
        // status push confirmed a newer epoch, and the delayed
        // reply sampled the old one — and its sampled status does
        // not roll the confirmed state back
        source.apply_status_update(Some("v2".into()), Some("epoch-b".into()), true, Some(1.5));
        let stale = FetchReplyData {
            answered: true,
            version_key: Some("v1".into()),
            epoch_key: Some("epoch-a".into()),
            trace: None,
            trace_on: false,
            ui_perf_ms: Some(9.9),
        };
        assert!(source.apply_reply(stale).is_none());
        assert!(source.recording().on);
        assert_eq!(source.ui_perf_ms(), Some(1.5));
        let advertised = source.live_version();
        let (snapshot_version, _) = source
            .apply_reply(FetchReplyData {
                answered: true,
                version_key: Some("v1".into()),
                epoch_key: Some("epoch-b".into()),
                trace: Some(WireTrace {
                    first_us: 0,
                    last_us: 5_000,
                    events: Vec::new(),
                }),
                trace_on: true,
                ui_perf_ms: Some(1.0),
            })
            .expect("an earlier snapshot of this recording is usable");
        assert_ne!(Some(snapshot_version), advertised);
        assert_eq!(source.live_version(), advertised);
    }
}

// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llui/lltoolbar.cpp, llui/lltoolbar.h
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/panel_toolbar_view.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The widths of a toolbar's buttons, after LLToolBar::updateLayoutAsNeeded
//! (indra/llui/lltoolbar.cpp, originally LGPL 2.1) and Firestorm's layout
//! styles: each button its own width, all the width of the widest, or the
//! buttons sharing the whole bar. Unlike Firestorm, a toolbar keeps one row
//! (or column): when its buttons do not fit, their labels are cut with "…"
//! and they narrow (the human's decision of 2026-10-15).

use crate::ui::toolbar::{Align, ButtonMode, Sizing, Style};

/// Room before and after a label.
pub const LABEL_PAD: f32 = 8.0;
/// Between an icon and its label.
pub const ICON_GAP: f32 = 5.0;
pub const LABEL_FONT: f32 = 12.0;
/// The widest button with a label (floater_toybox.xml
/// `button_icon_and_text.button_width.max`).
pub const MAX_LABELLED: f32 = 172.0;

/// A button's own width: `square` with its icon only; with a label, the
/// label's `text` width, its icon and their margins (`extra`: the Speak
/// button's arrow), never under `square` nor over `MAX_LABELLED`.
pub fn natural(mode: ButtonMode, square: f32, icon: f32, text: f32, extra: f32) -> f32 {
    let wanted = match mode {
        ButtonMode::IconsOnly => return square,
        ButtonMode::IconsWithText => LABEL_PAD * 2.0 + icon + ICON_GAP + text + extra,
        ButtonMode::TextOnly => LABEL_PAD * 2.0 + text + extra,
    };
    wanted.ceil().clamp(square, MAX_LABELLED.max(square))
}

/// The buttons' widths in a row of `room` with `gap` between them: their
/// own (`Auto`), the widest one's for all when they have labels (`Fixed`;
/// icons keep their square), or theirs with the rest of the room shared
/// equally (`Fill`). Too long, labelled buttons are held under one common
/// width, the widest first, so that the longest labels are cut and the
/// short ones stay whole, down to `min`.
pub fn fit(natural: &[f32], sizing: Sizing, labelled: bool, room: f32, gap: f32, min: f32) -> Vec<f32> {
    let n = natural.len();
    if n == 0 {
        return Vec::new();
    }
    let gaps = gap * (n - 1) as f32;
    let widest = natural.iter().copied().fold(0.0, f32::max);
    let mut widths: Vec<f32> = match sizing {
        Sizing::Fixed if labelled => vec![widest; n],
        Sizing::Fill => {
            let share = ((room - gaps - natural.iter().sum::<f32>()) / n as f32).max(0.0).floor();
            natural.iter().map(|w| w + share).collect()
        }
        _ => natural.to_vec(),
    };
    let total = widths.iter().sum::<f32>() + gaps;
    if total > room && labelled {
        // the common width that fills the room: the narrower buttons keep
        // theirs, the others share what is left
        let mut sorted = widths.clone();
        sorted.sort_by(f32::total_cmp);
        let mut left = room - gaps;
        let mut cap = min;
        for (i, w) in sorted.iter().enumerate() {
            let rest = (n - i) as f32;
            if w * rest > left {
                cap = (left / rest).floor();
                break;
            }
            left -= w;
        }
        let cap = cap.max(min);
        for w in &mut widths {
            *w = w.min(cap);
        }
    }
    widths
}

/// Fixed gaps and live blocks keep their intrinsic sizes. Elastic gaps take
/// surplus before Fill expands ordinary buttons.
#[allow(clippy::too_many_arguments)]
pub fn toolbar(
    ctx: &egui::Context,
    buttons: &[crate::ui::skin::ToolButton],
    natural: &[f32],
    sizing: Sizing,
    labelled: bool,
    room: f32,
    gap: f32,
    min: f32,
) -> Vec<f32> {
    let fixed: Vec<_> = buttons
        .iter()
        .map(|button| crate::ui::toolbar::structure::fixed_width(&button.command))
        .collect();
    let stretch = crate::ui::toolbar::structure::stretch(ctx, buttons);
    let groups = block_styles(ctx, buttons, sizing, labelled);
    let mut sizes = fit_blocks(natural, &fixed, &groups, &stretch, room, gap, min);
    crate::ui::toolbar::structure::distribute(&mut sizes, &stretch, room, gap);
    sizes
}

pub(super) struct BlockSizing {
    range: std::ops::Range<usize>,
    sizing: Sizing,
    align: Option<Align>,
    pub(super) labelled: bool,
}

#[cfg(test)]
pub(super) fn test_block(range: std::ops::Range<usize>, align: Option<Align>) -> BlockSizing {
    BlockSizing {
        range,
        sizing: Sizing::Auto,
        align,
        labelled: false,
    }
}

pub(super) fn block_styles(
    ctx: &egui::Context,
    buttons: &[crate::ui::skin::ToolButton],
    sizing: Sizing,
    labelled: bool,
) -> Vec<BlockSizing> {
    use crate::ui::toolbar::{ToolbarUi, appearance, structure};
    let settings = ToolbarUi::layout_configuration(ctx).unwrap_or_else(|| appearance::settings(ctx));
    let mut groups = Vec::new();
    let mut start = 0;
    for end in 0..=buttons.len() {
        if end != buttons.len() && !structure::is_separator(&buttons[end].command) {
            continue;
        }
        if let Some(first) = buttons[start..end].iter().find(|button| !structure::is_divider(&button.command)) {
            let style = settings.block_styles.get(&first.command).copied().unwrap_or_default();
            // A single labelled override keeps its own width; it must not
            // equalize neighbouring icons in an otherwise icon-only block.
            let labelled = style.mode.map_or(labelled, |mode| mode != ButtonMode::IconsOnly);
            groups.push(BlockSizing {
                range: start..end,
                sizing: style.sizing.unwrap_or(sizing),
                align: style.align,
                labelled,
            });
        }
        start = end + 1;
    }
    groups
}

pub(super) fn has_alignment(ctx: &egui::Context, buttons: &[crate::ui::skin::ToolButton]) -> bool {
    use crate::ui::toolbar::{ToolbarUi, appearance};
    let settings = ToolbarUi::layout_configuration(ctx).unwrap_or_else(|| appearance::settings(ctx));
    buttons.iter().any(|button| {
        settings.drawer_of(&button.command).is_none()
            && settings
                .block_styles
                .get(&button.command)
                .is_some_and(|style| style.align.is_some())
    })
}

pub(super) fn alignment(
    ctx: &egui::Context,
    buttons: &[crate::ui::skin::ToolButton],
    sizes: &mut [f32],
    room: f32,
    gap: f32,
    base: Style,
) -> Option<f32> {
    if !has_alignment(ctx, buttons) {
        return None;
    }
    align_blocks(
        sizes,
        &block_styles(ctx, buttons, base.sizing, base.mode != ButtonMode::IconsOnly),
        room,
        gap,
        base.align,
    )
}

/// True when a block asks for its own alignment (so `align_blocks` places the
/// dock, not the screen-centred branch).
pub(super) fn any_aligned(groups: &[BlockSizing]) -> bool {
    groups.iter().any(|group| group.align.is_some())
}

/// User-requested extension of LLToolBar::updateLayoutAsNeeded: anchor each
/// block along the bar, keeping canonical order and minimum inter-block gaps.
/// Extra room belongs to existing gap slots, so drag/drop and its preview use
/// exactly the same rectangles as the rendered blocks.
pub(super) fn align_blocks(sizes: &mut [f32], groups: &[BlockSizing], room: f32, gap: f32, base: Align) -> Option<f32> {
    if !any_aligned(groups) {
        return None;
    }
    let mut offsets = Vec::with_capacity(sizes.len() + 1);
    offsets.push(0.0);
    for size in sizes.iter() {
        offsets.push(offsets.last().copied().unwrap_or_default() + size + gap);
    }
    let extent = (offsets.last().copied().unwrap_or_default() - gap).max(0.0);
    if extent >= room {
        return Some(0.0);
    }
    let mut starts = vec![0.0; groups.len()];
    let mut first = 0;
    while first < groups.len() {
        let align = groups[first].align.unwrap_or(base);
        let mut end = first + 1;
        while end < groups.len() && groups[end].align.unwrap_or(base) == align {
            end += 1;
        }
        let from = if first == 0 { 0.0 } else { offsets[groups[first].range.start] };
        let to = if end == groups.len() {
            extent
        } else {
            offsets[groups[end - 1].range.end] - gap
        };
        let lead = place(align, 0.0, room, to - from);
        for index in first..end {
            starts[index] = lead + offsets[groups[index].range.start] - from;
        }
        first = end;
    }
    for index in 1..groups.len() {
        let minimum = offsets[groups[index].range.start] - offsets[groups[index - 1].range.start];
        starts[index] = starts[index].max(starts[index - 1] + minimum);
    }
    let last = groups.len() - 1;
    starts[last] = starts[last].min(room - (extent - offsets[groups[last].range.start]));
    for index in (0..last).rev() {
        let minimum = offsets[groups[index + 1].range.start] - offsets[groups[index].range.start];
        starts[index] = starts[index].min(starts[index + 1] - minimum);
    }
    for index in 1..groups.len() {
        let separator = groups[index - 1].range.end;
        let minimum = offsets[groups[index].range.start] - offsets[groups[index - 1].range.start];
        sizes[separator] += (starts[index] - starts[index - 1] - minimum).max(0.0);
    }
    Some((starts[0] - offsets[groups[0].range.start]).max(0.0))
}

/// Equal widths and Fill are local to a block. Only Fill blocks share surplus;
/// fixed native controls and elastic inter-block gaps keep their existing rules.
pub(super) fn fit_blocks(
    natural: &[f32],
    fixed: &[bool],
    groups: &[BlockSizing],
    stretch: &[bool],
    room: f32,
    gap: f32,
    min: f32,
) -> Vec<f32> {
    let mut sizes = natural.to_vec();
    let mut fill = vec![false; natural.len()];
    for group in groups {
        let sizing = if group.sizing == Sizing::Fixed {
            Sizing::Fixed
        } else {
            Sizing::Auto
        };
        let widths = fit_fixed(
            &natural[group.range.clone()],
            &fixed[group.range.clone()],
            sizing,
            group.labelled,
            f32::INFINITY,
            gap,
            min,
        );
        sizes[group.range.clone()].copy_from_slice(&widths);
        if group.sizing == Sizing::Fill {
            for index in group.range.clone() {
                fill[index] = !fixed[index];
            }
        }
    }
    let count = fill.iter().filter(|flag| **flag).count();
    if count > 0 && !stretch.iter().any(|flag| *flag) {
        let surplus = (room - sizes.iter().sum::<f32>() - gap * sizes.len().saturating_sub(1) as f32).max(0.0);
        let share = (surplus / count as f32).floor();
        for (size, fill) in sizes.iter_mut().zip(fill) {
            if fill {
                *size += share;
            }
        }
    }
    fit_fixed(
        &sizes,
        fixed,
        Sizing::Auto,
        groups.iter().any(|group| group.labelled),
        room,
        gap,
        min,
    )
}

pub(super) fn block_widths(buttons: &[crate::ui::skin::ToolButton], natural: &[f32], min: f32, groups: &[BlockSizing]) -> Vec<f32> {
    let mut widths = vec![min; buttons.len()];
    let mut start = 0;
    for end in 0..=buttons.len() {
        if end != buttons.len() && !crate::ui::toolbar::structure::is_separator(&buttons[end].command) {
            continue;
        }
        let width = natural[start..end].iter().copied().fold(min, f32::max);
        widths[start..end].fill(width);
        start = end + 1;
    }
    for group in groups.iter().filter(|group| group.sizing == Sizing::Auto) {
        for index in group.range.clone() {
            if !crate::ui::toolbar::structure::is_divider(&buttons[index].command) {
                widths[index] = natural[index].max(min);
            }
        }
    }
    widths
}

pub fn fit_fixed(natural: &[f32], fixed: &[bool], sizing: Sizing, labelled: bool, room: f32, gap: f32, min: f32) -> Vec<f32> {
    let fixed_at = |i: usize| fixed.get(i).copied().unwrap_or(false);
    let variable: Vec<_> = natural
        .iter()
        .enumerate()
        .filter(|(i, _)| !fixed_at(*i))
        .map(|(_, width)| *width)
        .collect();
    let reserved: f32 = natural
        .iter()
        .enumerate()
        .filter(|(i, _)| fixed_at(*i))
        .map(|(_, width)| width)
        .sum();
    let extra_gaps = natural.len().saturating_sub(1).saturating_sub(variable.len().saturating_sub(1)) as f32 * gap;
    let mut widths = fit(&variable, sizing, labelled, room - reserved - extra_gaps, gap, min).into_iter();
    natural
        .iter()
        .enumerate()
        .map(|(i, width)| if fixed_at(i) { *width } else { widths.next().unwrap_or(*width) })
        .collect()
}

/// Where a row `width` wide starts in `[start, end]`, by its alignment
/// (never before `start`).
pub fn place(align: crate::ui::toolbar::Align, start: f32, end: f32, width: f32) -> f32 {
    use crate::ui::toolbar::Align;
    let x = match align {
        Align::Start => start,
        Align::Center => start + ((end - start - width) / 2.0).round(),
        Align::End => end - width,
    };
    x.max(start)
}

/// Grows `natural[index]` toward `want`, by no more than the room left once
/// every entry has its natural width: the navigation block takes what the
/// place's name needs before stretch spaces share the rest, which kept it at
/// its minimum and cut the parcel's name (#5338). Never shrinks it.
pub(super) fn grow_within(natural: &mut [f32], index: usize, want: f32, room: f32, gap: f32) {
    let Some(&current) = natural.get(index) else { return };
    let used = natural.iter().sum::<f32>() + gap * natural.len().saturating_sub(1) as f32;
    let spare = (room - used).max(0.0);
    natural[index] = current + (want - current).clamp(0.0, spare);
}

/// The navigation block of `buttons` grown toward the place island's
/// natural width within `room`, when the bar has a stretch space
/// (`grow_within`, #5338). Any bar can hold the navigation block: the top
/// bar's two paths, the bottom islands and the classic bottom bar call it
/// alike. A bar without a stretch space is left as it was.
pub(super) fn grow_navigation(ctx: &egui::Context, buttons: &[crate::ui::skin::ToolButton], natural: &mut [f32], room: f32, gap: f32) {
    if let Some(index) = navigation_to_grow(buttons, natural, &crate::ui::toolbar::structure::stretch(ctx, buttons)) {
        grow_within(natural, index, super::chrome::place_natural(ctx), room, gap);
    }
}

/// The index of the navigation block to grow: shown (`natural` above 0) on a
/// bar with a stretch space.
fn navigation_to_grow(buttons: &[crate::ui::skin::ToolButton], natural: &[f32], stretch: &[bool]) -> Option<usize> {
    let index = buttons.iter().position(|button| button.command == "bar_navigation")?;
    (natural.get(index).is_some_and(|width| *width > 0.0) && stretch.iter().any(|stretch| *stretch)).then_some(index)
}

/// The full-width bottom bar with the chat a block of its row (#3552): the
/// row's widths and lead, laid out by `layout` in `room`. The conversations'
/// thumbnails (`want` wide) take room from the row after the chat's block
/// only when that leaves the chat where it is and the narrower row still
/// fits: the row is laid out again narrower, and the separator that ends
/// the chat's block (`sep`; None: the chat ends the row) widens by what
/// they take. That is first only what the room after the chat (`after`,
/// `gap_after` of a row) lacks, when the row then really shows them there;
/// else the whole strip with its padding. Else the row is laid out as
/// without them and they keep to
/// the room it leaves (`spare_beside_chat`): the chat never moves with the
/// count of conversations, as Firestorm's nearby chat bar keeps its place
/// beside its chiclets (`chat_bar_layout_panel`, auto_resize false,
/// indra/newview/skins/default/xui/en/panel_toolbar_view.xml). None when
/// the narrower row is refused.
#[allow(clippy::too_many_arguments)]
fn narrow_beside_chat(
    layout: impl Fn(f32) -> (Vec<f32>, f32),
    room: f32,
    gap: f32,
    pad: f32,
    chat: usize,
    sep: Option<usize>,
    want: f32,
    after: f32,
    gap_after: impl Fn(&[f32], f32) -> f32,
) -> Option<(Vec<f32>, f32)> {
    let (widths, lead) = layout(room);
    if want <= 0.0 || chat >= widths.len() {
        return None;
    }
    let end = sep.unwrap_or(widths.len()).min(widths.len());
    let chat_x = |widths: &[f32], lead: f32| lead + widths[..chat].iter().sum::<f32>() + gap * chat as f32;
    let narrowed = |extra: f32| {
        let (mut narrow, narrow_lead) = layout(room - extra);
        if narrow.len() != widths.len() {
            return None;
        }
        let kept = (chat_x(&widths, lead) - chat_x(&narrow, narrow_lead)).abs() < 0.5
            && widths[chat..end].iter().zip(&narrow[chat..end]).all(|(a, b)| (a - b).abs() < 0.5);
        // buttons clamp to their least width: a narrow row that no longer
        // fits its room would run past the bar's end
        let fits = narrow_lead + narrow.iter().sum::<f32>() + gap * narrow.len().saturating_sub(1) as f32 <= room - extra + 0.5;
        if !kept || !fits {
            return None;
        }
        if let Some(sep) = sep.filter(|sep| *sep < narrow.len()) {
            narrow[sep] += extra;
        }
        Some((narrow, narrow_lead))
    };
    // (half a point to spare: the strip's squares are counted rounding down)
    narrowed((want - after).max(0.0) + 0.5)
        .filter(|(row, row_lead)| gap_after(row, *row_lead) >= want)
        .or_else(|| narrowed(want + gap + pad * 2.0))
}

/// Where the chat's block stands in the classic bottom bar's `buttons` (its
/// index, then the separator that ends it), for the thumbnails to stand beside
/// it (#3552). Only with "Scroll the thumbnails with arrows" on (`keep_put`,
/// #4026): off, none, and the thumbnails stand before the row.
pub(super) fn chat_in_row(buttons: &[crate::ui::skin::ToolButton], keep_put: bool) -> Option<(usize, Option<usize>)> {
    let at = buttons
        .iter()
        .position(|button| button.command == "bar_chat")
        .filter(|_| keep_put)?;
    let sep = buttons[at..]
        .iter()
        .position(|button| crate::ui::toolbar::structure::is_separator(&button.command))
        .map(|sep| at + sep);
    Some((at, sep))
}

/// The full-width bottom bar with the chat a block of its row and the
/// conversations' thumbnails beside it (#3552): the row's widths and lead.
/// `strip` is the thumbnails' width within a room's width (0 for none),
/// `lone` whether that is a lone "+N", `most` the widest room they could
/// want, `gaps` which buttons are separators. The row stays as it is when
/// the room it already leaves after the chat's block (up to the next button
/// that is not a separator) shows them: all of them, or more than a lone
/// "+N"; a block aligned after the chat then never shifts with the count of
/// conversations. Else the row gives up the widest strip it can
/// (`narrow_beside_chat`, down to a lone "+N"): many conversations shorten
/// to "+N" in the bar rather than leave it.
#[allow(clippy::too_many_arguments)]
pub(super) fn row_with_thumbnails(
    layout: impl Fn(f32) -> (Vec<f32>, f32),
    room: f32,
    gap: f32,
    pad: f32,
    chat: usize,
    sep: Option<usize>,
    gaps: &[bool],
    strip: impl Fn(f32) -> f32,
    lone: impl Fn(f32) -> bool,
    most: f32,
) -> (Vec<f32>, f32) {
    let (widths, lead) = layout(room);
    let full = strip(most).max(0.0);
    if full <= 0.0 || chat >= widths.len() {
        return (widths, lead);
    }
    // the room a row leaves the strip after the chat's block
    let gap_after = |widths: &[f32], lead: f32| {
        match sep.filter(|sep| *sep < widths.len()) {
            // the separators that follow the chat's block, side by side
            Some(sep) => {
                let last = (sep..widths.len())
                    .take_while(|index| gaps.get(*index).copied().unwrap_or(false))
                    .last()
                    .unwrap_or(sep);
                widths[sep..=last].iter().sum::<f32>() + gap * (last - sep) as f32 - pad * 2.0
            }
            // the chat ends the row: up to the bar's end
            None => room - (lead + widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32) - pad - gap,
        }
        .max(0.0)
    };
    let after = gap_after(&widths, lead);
    let there = strip(after).max(0.0);
    if there >= full || (there > 0.0 && !lone(after)) {
        return (widths, lead);
    }
    let taken = |r: f32| {
        let want = strip(r);
        if want > there {
            narrow_beside_chat(&layout, room, gap, pad, chat, sep, want, after, gap_after)
        } else {
            None
        }
    };
    if let Some(row) = taken(most) {
        return row;
    }
    // the widest room whose strip the row still makes room for: a strip no
    // wider than the one already there asks for more room, not less
    let (mut fits, mut over) = (0.0_f32, most);
    for _ in 0..12 {
        let mid = (fits + over) / 2.0;
        if strip(mid) <= there || taken(mid).is_some() {
            fits = mid;
        } else {
            over = mid;
        }
    }
    taken(fits).unwrap_or((widths, lead))
}

/// Of the rooms beside a chat block (`(from, to)`, in order of preference),
/// where the thumbnails stand (#3552): the first where they show more than
/// a lone "+N" (`width`: their width within a room's width, 0 for none;
/// `lone`: that width would be a lone "+N"), so a narrow gap never takes
/// them while a wider room stays empty, as `centred_gap_width` does for the
/// centred dock (#4026); else the widest, the first on a tie. Returns where
/// that room starts and the strip's width.
pub(super) fn room_beside_chat(
    rooms: impl IntoIterator<Item = (f32, f32)>,
    width: impl Fn(f32) -> f32,
    lone: impl Fn(f32) -> bool,
) -> Option<(f32, f32)> {
    let rooms: Vec<(f32, f32, f32)> = rooms
        .into_iter()
        .map(|(from, to)| {
            let room = (to - from).max(0.0);
            (from, room, width(room).max(0.0))
        })
        .collect();
    rooms
        .iter()
        .find(|(_, room, strip)| *strip > 0.0 && !lone(*room))
        .map(|(from, _, strip)| (*from, *strip))
        .or_else(|| {
            rooms.iter().fold(None, |best, (from, _, strip)| match best {
                Some((_, widest)) if widest >= *strip => best,
                _ if *strip > 0.0 => Some((*from, *strip)),
                _ => best,
            })
        })
}

/// The room a row leaves the thumbnails beside its chat block (#3552), from
/// its buttons' x `spans` as drawn (`gaps`: the separators), in order of
/// preference: after the chat's block (to the next block, or the row's
/// `end`), before the row (from its `start`), after the row. Each `(from,
/// to)` keeps `gap` and the islands' `pad` from the blocks beside it.
#[allow(clippy::too_many_arguments)]
pub(super) fn spare_beside_chat(
    spans: &[(f32, f32)],
    gaps: &[bool],
    start: f32,
    end: f32,
    chat: usize,
    sep: Option<usize>,
    gap: f32,
    pad: f32,
) -> [(f32, f32); 3] {
    let shown = |index: usize| !gaps.get(index).copied().unwrap_or(false) && spans[index].1 > spans[index].0;
    let block_end = sep.unwrap_or(spans.len()).min(spans.len());
    let chat_right = (chat..block_end)
        .filter(|index| shown(*index))
        .map(|index| spans[index].1)
        .fold(spans.get(chat).map_or(start, |span| span.1), f32::max);
    let next = (block_end..spans.len()).find(|index| shown(*index)).map(|index| spans[index].0);
    let first = (0..spans.len()).find(|index| shown(*index)).map_or(end, |index| spans[index].0);
    let last = (0..spans.len())
        .filter(|index| shown(*index))
        .map(|index| spans[index].1)
        .fold(chat_right, f32::max);
    // (a row that overflows its bar can put a room past its end: each room
    // keeps within the bar, so an unseen one is empty and never chosen)
    let within = |(from, to): (f32, f32)| (from.max(start), to.min(end));
    [
        within((chat_right + pad + gap, next.map_or(end, |next| next - pad - gap))),
        within((start, first - pad - gap)),
        within((last + pad + gap, end)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5338: the navigation block grows to the place's natural width when
    /// the bar has room, by the room alone when it lacks, and never shrinks.
    #[test]
    fn the_navigation_block_grows_to_its_natural_width_within_the_room() {
        let mut widths = [100.0, 40.0, 30.0];
        grow_within(&mut widths, 0, 260.0, 1000.0, 2.0);
        assert_eq!(widths[0], 260.0);
        let mut widths = [100.0, 40.0, 30.0];
        // 174 used with the gaps: 26 left
        grow_within(&mut widths, 0, 260.0, 200.0, 2.0);
        assert_eq!(widths[0], 126.0);
        let mut widths = [100.0, 40.0, 30.0];
        grow_within(&mut widths, 0, 80.0, 1000.0, 2.0);
        assert_eq!(widths[0], 100.0, "never smaller than before");
        grow_within(&mut widths, 9, 80.0, 1000.0, 2.0);
    }

    /// #5338 on any bar: the navigation block is grown only when it is
    /// shown and its bar has a stretch space, wherever the bar is.
    #[test]
    fn the_navigation_block_is_grown_only_beside_a_stretch_space() {
        let button = |command: &str| crate::ui::skin::ToolButton {
            icon: String::new(),
            command: command.to_owned(),
            tooltip: String::new(),
        };
        let buttons = [button("bar_navigation"), button("bar_spacer"), button("inventory")];
        assert_eq!(navigation_to_grow(&buttons, &[120.0, 0.0, 32.0], &[false, true, false]), Some(0));
        assert_eq!(
            navigation_to_grow(&buttons, &[120.0, 0.0, 32.0], &[false; 3]),
            None,
            "no stretch space: as it was"
        );
        assert_eq!(
            navigation_to_grow(&buttons, &[0.0, 0.0, 32.0], &[false, true, false]),
            None,
            "address hidden"
        );
        assert_eq!(
            navigation_to_grow(&buttons[1..], &[0.0, 32.0], &[true, false]),
            None,
            "no navigation block"
        );
    }

    /// A row of `widths` laid out from `lead`: its spans, as `toolbar_row`
    /// draws them.
    fn spans(widths: &[f32], lead: f32, gap: f32) -> Vec<(f32, f32)> {
        let mut x = lead;
        widths
            .iter()
            .map(|width| {
                let span = (x, x + width);
                x += width + gap;
                span
            })
            .collect()
    }

    /// #3552: a row that overflows its bar (buttons clamped to their least
    /// width) leaves no room past the bar's end: the rooms keep within it,
    /// so the thumbnails go where they are seen, or to the top right.
    #[test]
    fn thumbnails_never_take_room_past_the_bar_end() {
        let (gap, pad, room) = (4.0, 4.0, 600.0);
        // a chat of 380 between two wide separators, a button after them:
        // the row runs to 380 + 512 + 75 + 34 + gaps, past the bar's 600
        let drawn = spans(&[380.0, 512.0, 34.0, 75.0, 34.0], 0.0, gap);
        let gaps = [false, true, false, true, false];
        let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
        for (from, to) in spare {
            assert!(from >= 0.0 && to <= room, "{spare:?}");
        }
        let width = |room: f32| if room >= 26.0 { 26.0 } else { 0.0 };
        let chosen = room_beside_chat(spare, width, |_| false);
        assert!(chosen.is_none_or(|(from, strip)| from + strip <= room), "{chosen:?}");
    }

    /// #3552: the thumbnails keep to the first room beside the chat where
    /// they show more than a lone "+N", even when a later room would show
    /// more; a lone "+N" stands only where nothing else fits.
    #[test]
    fn thumbnails_skip_a_room_that_shows_only_a_lone_plus_n() {
        // five conversations, squares of 26: a lone "+N" under 52, two
        // squares in 52, all five in 130
        let width = |room: f32| match room {
            r if r >= 130.0 => 130.0,
            r if r >= 52.0 => 52.0,
            r if r >= 26.0 => 26.0,
            _ => 0.0,
        };
        let lone = |room: f32| (26.0..52.0).contains(&room);
        let room = |rooms: [(f32, f32); 2]| room_beside_chat(rooms, width, lone);
        assert_eq!(
            room([(0.0, 30.0), (100.0, 300.0)]),
            Some((100.0, 130.0)),
            "a lone +N in the gap: the wider room"
        );
        assert_eq!(
            room([(0.0, 60.0), (100.0, 300.0)]),
            Some((0.0, 52.0)),
            "faces in the gap: they stay by the chat"
        );
        assert_eq!(
            room([(0.0, 10.0), (50.0, 80.0)]),
            Some((50.0, 26.0)),
            "a lone +N where nothing else fits"
        );
        assert_eq!(room([(0.0, 10.0), (50.0, 40.0)]), None);
    }

    /// #3552, the full-width bottom bar: a chat block first, then a
    /// separator and buttons that fill the rest. The thumbnails stand after
    /// the chat's block and the buttons after them shrink; the chat keeps
    /// its place and width whatever their count.
    #[test]
    fn thumbnails_in_a_full_bar_stand_after_the_chat_block_without_moving_it() {
        let (gap, pad, room) = (4.0, 4.0, 1200.0);
        // chat block (fixed 380), separator (fixed 12), 6 buttons sharing
        // the rest (Fill)
        let layout = |room: f32| {
            let rest = ((room - 380.0 - 12.0 - gap * 7.0) / 6.0).max(22.0);
            let mut widths = vec![380.0, 12.0];
            widths.extend(std::iter::repeat_n(rest, 6));
            (widths, 0.0)
        };
        let gaps = [false, true, false, false, false, false, false, false];
        let (none, none_lead) = layout(room);
        for want in [26.0, 120.0, 400.0] {
            let (widths, lead) = row_for(layout, room, 0, Some(1), &gaps, want);
            assert_eq!(lead, none_lead);
            assert_eq!(widths[0], none[0]);
            let drawn = spans(&widths, lead, gap);
            let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
            assert_eq!(spare[0].0, 380.0 + pad + gap);
            assert!(spare[0].1 - spare[0].0 >= want, "{want}: {spare:?}");
            // the buttons after it gave the room
            assert!(widths[2] < none[2]);
        }
    }

    /// #3552: a narrower row whose buttons, clamped to their least width,
    /// would run past the bar's end is refused: the row stays whole and the
    /// thumbnails keep to the room it leaves.
    #[test]
    fn thumbnails_never_push_the_row_past_the_bar_end() {
        let (gap, room) = (4.0, 600.0);
        let layout = |room: f32| {
            let rest = ((room - 380.0 - 12.0 - gap * 7.0) / 6.0).max(22.0);
            let mut widths = vec![380.0, 12.0];
            widths.extend(std::iter::repeat_n(rest, 6));
            (widths, 0.0)
        };
        let gaps = [false, true, false, false, false, false, false, false];
        let full = layout(room);
        assert_eq!(row_for(layout, room, 0, Some(1), &gaps, 200.0), full);
        // with room enough the narrower row is taken
        let (widths, _) = row_for(layout, room, 0, Some(1), &gaps, 26.0);
        assert!(widths[2] < full.0[2]);
    }

    /// A strip `want` wide, shown whole or not at all, never a lone "+N".
    fn whole(want: f32) -> (impl Fn(f32) -> f32 + Copy, impl Fn(f32) -> bool + Copy) {
        (move |room: f32| if room + 0.5 >= want { want } else { 0.0 }, |_: f32| false)
    }

    /// The row `bottom_bar` lays out for a strip `want` wide (gap and pad 4).
    fn row_for(
        layout: impl Fn(f32) -> (Vec<f32>, f32),
        room: f32,
        chat: usize,
        sep: Option<usize>,
        gaps: &[bool],
        want: f32,
    ) -> (Vec<f32>, f32) {
        let (strip, lone) = whole(want);
        row_with_thumbnails(layout, room, 4.0, 4.0, chat, sep, gaps, strip, lone, want.max(1.0))
    }

    /// `count` conversations as 28 px squares within a room, a lone "+N"
    /// when only one fits.
    fn squares(count: f32) -> (impl Fn(f32) -> f32 + Copy, impl Fn(f32) -> bool + Copy) {
        let strip = move |room: f32| (room / 28.0).floor().clamp(0.0, count) * 28.0;
        (strip, move |room: f32| strip(room) == 28.0)
    }

    /// #3552: more conversations than the full row can give room for: the
    /// strip shortens to what the row can give and stays in the bar,
    /// instead of leaving it for the top right.
    #[test]
    fn many_thumbnails_shorten_to_stay_in_a_full_bar() {
        let (gap, pad, room) = (4.0, 4.0, 1200.0);
        let layout = |room: f32| {
            let rest = ((room - 380.0 - 12.0 - gap * 7.0) / 6.0).max(22.0);
            let mut widths = vec![380.0, 12.0];
            widths.extend(std::iter::repeat_n(rest, 6));
            (widths, 0.0)
        };
        let gaps = [false, true, false, false, false, false, false, false];
        let (strip, lone) = squares(24.0);
        // all of them do not fit: taken whole, the row refuses
        assert_eq!(
            narrow_beside_chat(layout, room, gap, pad, 0, Some(1), strip(1100.0), 0.0, |_: &[f32], _: f32| 0.0),
            None
        );
        let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &gaps, strip, lone, 1100.0);
        assert_eq!((widths[0], lead), (380.0, 0.0));
        assert!(widths.iter().sum::<f32>() + gap * 7.0 <= room + 0.5, "{widths:?}");
        let drawn = spans(&widths, lead, gap);
        let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
        // at least 22 of the 24 squares, the rest in "+N"
        assert!(strip(spare[0].1 - spare[0].0) >= 22.0 * 28.0, "{spare:?}");
    }

    /// #3552: a gap after the chat that holds only a lone "+N" is widened for
    /// the squares the row can give, even when a room the search looks at on
    /// its way holds no more than that "+N" (rooms 172, 86, then 43 here).
    #[test]
    fn a_lone_plus_n_in_the_gap_widens_to_the_squares_that_fit() {
        let (gap, pad, room) = (4.0, 4.0, 572.0);
        let layout = |room: f32| {
            let rest = ((room - 340.0 - gap * 7.0) / 6.0).max(22.0);
            let mut widths = vec![300.0, 40.0];
            widths.extend(std::iter::repeat_n(rest, 6));
            (widths, 0.0)
        };
        let gaps = [false, true, false, false, false, false, false, false];
        // 22 px squares 4 px apart, as `Thumbnails::bar_width`
        let strip = |room: f32| ((room + 4.0) / 26.0).floor().clamp(0.0, 24.0) * 26.0 - 4.0;
        let strip = move |room: f32| strip(room).max(0.0);
        let lone = move |room: f32| strip(room) == 22.0;
        // the gap of the row as it is: one square, "+N"
        assert!(lone(40.0 - pad * 2.0));
        let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &gaps, strip, lone, 345.0);
        assert_eq!((widths[0], lead), (300.0, 0.0));
        let drawn = spans(&widths, lead, gap);
        assert!(drawn[7].1 <= room + 0.5, "{widths:?}");
        let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
        // four squares: the row gives up only what the gap lacks for them
        assert_eq!(strip(spare[0].1 - spare[0].0), 100.0, "{spare:?}");
        // a bar with no room for the whole strip beside the gap: the gap's
        // own width counts, and three squares still show
        let room = 550.0;
        let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &gaps, strip, lone, 345.0);
        assert_eq!((widths[0], lead), (300.0, 0.0));
        let drawn = spans(&widths, lead, gap);
        assert!(drawn[7].1 <= room + 0.5, "{widths:?}");
        let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
        assert_eq!(strip(spare[0].1 - spare[0].0), 74.0, "{spare:?}");
        // tighter still: two squares, where a search that only asked for
        // strips the row makes room for would settle on the lone "+N"
        let room = 530.0;
        let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &gaps, strip, lone, 345.0);
        assert_eq!((widths[0], lead), (300.0, 0.0));
        let drawn = spans(&widths, lead, gap);
        assert!(drawn[7].1 <= room + 0.5, "{widths:?}");
        let spare = spare_beside_chat(&drawn, &gaps, 0.0, room, 0, Some(1), gap, pad);
        assert_eq!(strip(spare[0].1 - spare[0].0), 48.0, "{spare:?}");
    }

    /// #3552, #4026: the classic bar treats its chat block as one only with
    /// the option that keeps the bar put.
    #[test]
    fn the_classic_bar_keeps_the_chat_block_put_only_with_the_option() {
        let button = |command: &str| crate::ui::skin::ToolButton {
            icon: String::new(),
            command: command.into(),
            tooltip: String::new(),
        };
        let row = [button("map"), button("bar_chat"), button("map")];
        assert_eq!(chat_in_row(&row, true), Some((1, None)));
        assert_eq!(chat_in_row(&row, false), None);
    }

    /// #3552: a gap after the chat that already shows the thumbnails keeps
    /// the row as it is: a block centred after the chat never shifts with
    /// the count of conversations.
    #[test]
    fn thumbnails_in_the_gap_after_the_chat_never_shift_a_centred_block() {
        let (gap, pad, room) = (4.0, 4.0, 1200.0);
        let layout = |room: f32| {
            let centred = ((room - 100.0) / 2.0).round();
            (vec![380.0, (centred - 380.0 - gap * 2.0).max(12.0), 100.0], 0.0)
        };
        let gaps = [false, true, false];
        for count in [3.0, 24.0] {
            let (strip, lone) = squares(count);
            let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &gaps, strip, lone, 1100.0);
            assert_eq!((widths.clone(), lead), layout(room), "{count}");
            assert_eq!(spans(&widths, lead, gap)[2].0, 550.0);
        }
    }

    /// #3552: two separators side by side after the chat (a default gap and
    /// a stretched one, both kept by `structure::Display`): the room up to
    /// the next block counts, and the row stays as it is.
    #[test]
    fn thumbnails_take_the_stretched_gap_after_a_default_one() {
        let (gap, pad, room) = (4.0, 4.0, 1200.0);
        let layout = |_: f32| (vec![380.0, 12.0, 300.0, 34.0], 0.0);
        let (strip, lone) = squares(24.0);
        let (widths, lead) = row_with_thumbnails(layout, room, gap, pad, 0, Some(1), &[false, true, true, false], strip, lone, 1100.0);
        assert_eq!((widths, lead), layout(room));
        let drawn = spans(&layout(room).0, 0.0, gap);
        let spare = spare_beside_chat(&drawn, &[false, true, true, false], 0.0, room, 0, Some(1), gap, pad);
        assert!(strip(spare[0].1 - spare[0].0) >= 10.0 * 28.0, "{spare:?}");
    }

    /// #3552: when taking room from the row would move the chat (a Fill
    /// block before it, or a row centred as a whole), the row stays as it
    /// is without thumbnails; they keep to the room it leaves, or none.
    #[test]
    fn thumbnails_never_take_room_that_moves_the_chat_block() {
        let (gap, pad, room) = (4.0, 4.0, 1200.0);
        // a button before the chat that fills: the chat would move left
        let fill_before = |room: f32| {
            let first = (room - 380.0 - 12.0 - 34.0 - gap * 3.0).max(22.0);
            (vec![first, 380.0, 12.0, 34.0], 0.0)
        };
        let (none, lead) = fill_before(room);
        let (widths, kept) = row_for(fill_before, room, 1, Some(2), &[false, false, true, false], 200.0);
        assert_eq!((widths.clone(), kept), (none, lead));
        let drawn = spans(&widths, kept, gap);
        let spare = spare_beside_chat(&drawn, &[false, false, true, false], 0.0, room, 1, Some(2), gap, pad);
        assert!(spare.iter().all(|(from, to)| to - from < 22.0), "{spare:?}");
        // a row centred as a whole, the chat last: the room before and after it
        let centred = |room: f32| {
            let widths = vec![34.0, 12.0, 380.0];
            let used = widths.iter().sum::<f32>() + gap * 2.0;
            (widths, place(Align::Center, 0.0, room, used))
        };
        let (none, lead) = centred(room);
        let (widths, kept) = row_for(centred, room, 2, None, &[false, true, false], 200.0);
        assert_eq!((widths.clone(), kept), (none, lead));
        let drawn = spans(&widths, kept, gap);
        let spare = spare_beside_chat(&drawn, &[false, true, false], 0.0, room, 2, None, gap, pad);
        // after the chat, the row's last block, to the bar's end
        assert_eq!(spare[0], (drawn[2].1 + pad + gap, room));
        assert_eq!(spare[1], (0.0, drawn[0].0 - pad - gap));
        // a strip wider than the room after it: a narrower row would fit,
        // but centred further left, so it is refused
        assert_eq!(row_for(centred, room, 2, None, &[false, true, false], 500.0), centred(room));
        // start-aligned with the chat last: the row keeps its place and the
        // thumbnails stand right after the chat
        let start = |room: f32| {
            let _ = room;
            (vec![34.0, 12.0, 380.0], 0.0)
        };
        let (widths, kept) = row_for(start, room, 2, None, &[false, true, false], 200.0);
        assert_eq!((widths.clone(), kept), (vec![34.0, 12.0, 380.0], 0.0));
        let drawn = spans(&widths, kept, gap);
        let spare = spare_beside_chat(&drawn, &[false, true, false], 0.0, room, 2, None, gap, pad);
        assert_eq!(spare[0].0, drawn[2].1 + pad + gap);
    }

    #[test]
    fn independent_block_anchors_expand_only_the_inter_block_slots() {
        let groups = [Align::Start, Align::Center, Align::End]
            .into_iter()
            .enumerate()
            .map(|(index, align)| BlockSizing {
                range: index * 2..index * 2 + 1,
                sizing: Sizing::Auto,
                align: Some(align),
                labelled: false,
            })
            .collect::<Vec<_>>();
        let mut sizes = [40.0, 12.0, 60.0, 12.0, 50.0];
        let lead = align_blocks(&mut sizes, &groups, 600.0, 2.0, Align::Center).expect("explicit anchors");
        assert_eq!(lead, 0.0);
        assert_eq!([sizes[0], sizes[2], sizes[4]], [40.0, 60.0, 50.0]);
        assert_eq!(sizes[0] + sizes[1] + 4.0 + sizes[2] / 2.0, 300.0);
        assert_eq!(sizes.iter().sum::<f32>() + 8.0, 600.0);
        let mut cramped = [40.0, 12.0, 60.0, 12.0, 50.0];
        assert_eq!(align_blocks(&mut cramped, &groups, 180.0, 2.0, Align::Center), Some(0.0));
        assert_eq!(cramped, [40.0, 12.0, 60.0, 12.0, 50.0]);
    }

    #[test]
    fn conflicting_anchors_keep_order_minimum_gaps_and_outer_separators() {
        for first in [Align::Start, Align::Center, Align::End] {
            for last in [Align::Start, Align::Center, Align::End] {
                let groups = [first, last]
                    .into_iter()
                    .enumerate()
                    .map(|(index, align)| BlockSizing {
                        range: index * 2 + 1..index * 2 + 2,
                        sizing: Sizing::Auto,
                        align: Some(align),
                        labelled: false,
                    })
                    .collect::<Vec<_>>();
                let mut sizes = [12.0, 40.0, 12.0, 50.0, 12.0];
                let lead = align_blocks(&mut sizes, &groups, 500.0, 2.0, Align::Center).expect("anchors");
                assert!(lead >= 0.0 && lead + sizes.iter().sum::<f32>() + 8.0 <= 500.01);
                assert_eq!([sizes[0], sizes[1], sizes[3], sizes[4]], [12.0, 40.0, 50.0, 12.0]);
                assert!(sizes[2] >= 12.0);
            }
        }
        let mut sizes = [40.0, 12.0, 50.0];
        assert_eq!(align_blocks(&mut sizes, &[], 500.0, 2.0, Align::End), None);
        assert_eq!(sizes, [40.0, 12.0, 50.0]);
    }

    #[test]
    fn block_sizing_changes_only_its_members_and_respects_elastic_gaps() {
        let natural = [40.0, 80.0, 12.0, 30.0, 70.0];
        let fixed = [false, false, true, false, false];
        let mut groups = [
            BlockSizing {
                range: 0..2,
                sizing: Sizing::Auto,
                align: None,
                labelled: true,
            },
            BlockSizing {
                range: 3..5,
                sizing: Sizing::Fixed,
                align: None,
                labelled: true,
            },
        ];
        let auto = fit_blocks(&natural, &fixed, &groups, &[], 600.0, 2.0, 24.0);
        assert_eq!(auto, [40.0, 80.0, 12.0, 70.0, 70.0]);
        groups[0].sizing = Sizing::Fixed;
        assert_eq!(
            fit_blocks(&natural, &fixed, &groups, &[], 600.0, 2.0, 24.0),
            [80.0, 80.0, 12.0, 70.0, 70.0]
        );
        groups[0].sizing = Sizing::Fill;
        let fill = fit_blocks(&natural, &fixed, &groups, &[], 600.0, 2.0, 24.0);
        assert_eq!(fill, [200.0, 240.0, 12.0, 70.0, 70.0]);
        assert_eq!(
            fit_blocks(&natural, &fixed, &groups, &[false, false, true, false, false], 600.0, 2.0, 24.0),
            auto
        );
        let button = |command: &str| crate::ui::skin::ToolButton {
            command: command.into(),
            icon: "box-filled".into(),
            tooltip: String::new(),
        };
        let buttons = [
            button("inventory"),
            button("people"),
            crate::ui::toolbar::structure::separator("scope"),
            button("worldmap"),
            button("build"),
        ];
        assert_eq!(
            block_widths(&buttons, &[40.0, 80.0, 12.0, 24.0, 24.0], 24.0, &groups),
            [80.0, 80.0, 24.0, 24.0, 24.0]
        );
        groups[0].sizing = Sizing::Auto;
        assert_eq!(
            block_widths(&buttons, &[40.0, 80.0, 12.0, 24.0, 24.0], 24.0, &groups),
            [40.0, 80.0, 24.0, 24.0, 24.0]
        );
    }

    #[test]
    fn separators_and_live_blocks_keep_intrinsic_sizes_in_every_mode() {
        for sizing in [Sizing::Auto, Sizing::Fixed, Sizing::Fill] {
            let widths = fit_fixed(
                &[40.0, 12.0, 220.0, 80.0],
                &[false, true, true, false],
                sizing,
                true,
                600.0,
                2.0,
                28.0,
            );
            assert_eq!(widths[1..3], [12.0, 220.0]);
            assert!(widths.iter().sum::<f32>() + 6.0 <= 600.0);
        }
        let crowded = fit_fixed(
            &[40.0, 12.0, 220.0, 80.0],
            &[false, true, true, false],
            Sizing::Fill,
            true,
            100.0,
            2.0,
            28.0,
        );
        assert_eq!(crowded, [28.0, 12.0, 220.0, 28.0]);
    }

    #[test]
    fn icons_keep_their_square_and_labels_their_text() {
        assert_eq!(natural(ButtonMode::IconsOnly, 34.0, 18.0, 80.0, 0.0), 34.0);
        assert_eq!(
            natural(ButtonMode::IconsWithText, 34.0, 18.0, 50.0, 0.0),
            8.0 + 18.0 + 5.0 + 50.0 + 8.0
        );
        assert_eq!(natural(ButtonMode::TextOnly, 34.0, 18.0, 50.0, 0.0), 66.0);
        assert_eq!(natural(ButtonMode::TextOnly, 34.0, 18.0, 5.0, 0.0), 34.0, "never under the square");
        assert_eq!(natural(ButtonMode::IconsWithText, 34.0, 18.0, 500.0, 0.0), MAX_LABELLED);
    }

    #[test]
    fn layout_styles_share_the_room_like_firestorm() {
        let own = [40.0, 60.0, 80.0];
        assert_eq!(fit(&own, Sizing::Auto, true, 1000.0, 2.0, 24.0), own);
        assert_eq!(fit(&own, Sizing::Fixed, true, 1000.0, 2.0, 24.0), [80.0; 3]);
        assert_eq!(
            fit(&[34.0, 44.0], Sizing::Fixed, false, 1000.0, 2.0, 24.0),
            [34.0, 44.0],
            "icons keep their size"
        );
        let filled = fit(&own, Sizing::Fill, true, 304.0, 2.0, 24.0);
        assert_eq!(filled, [80.0, 100.0, 120.0]);
        assert!(filled.iter().sum::<f32>() + 4.0 <= 304.0);
    }

    #[test]
    fn a_row_too_long_cuts_its_labels_and_keeps_one_row() {
        let own = [120.0; 10];
        let w = fit(&own, Sizing::Auto, true, 600.0, 2.0, 24.0);
        assert!(w.iter().sum::<f32>() + 18.0 <= 600.0, "{w:?}");
        assert!(w.iter().all(|x| *x >= 24.0));
        // down to the least width, then over the room
        let w = fit(&own, Sizing::Auto, true, 100.0, 2.0, 24.0);
        assert!(w.iter().all(|x| *x == 24.0));
        // the long labels are cut first, the short ones stay whole
        let w = fit(&[50.0, 150.0, 150.0], Sizing::Auto, true, 254.0, 2.0, 24.0);
        assert_eq!(w, [50.0, 100.0, 100.0]);
    }

    #[test]
    fn alignment_places_the_row() {
        use crate::ui::toolbar::Align;
        assert_eq!(place(Align::Start, 100.0, 500.0, 100.0), 100.0);
        assert_eq!(place(Align::Center, 100.0, 500.0, 100.0), 250.0);
        assert_eq!(place(Align::End, 100.0, 500.0, 100.0), 400.0);
        assert_eq!(place(Align::End, 100.0, 150.0, 100.0), 100.0);
    }
}

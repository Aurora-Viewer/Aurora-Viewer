//! Preferences › Just for fun (Aurora's own page, #1112 and #1114): little
//! things to play with, all off by default. The name plates wobble like a
//! jelly under the pointer (`ui/nameplate/fidget.rs`), and a click combo
//! counts the clicks on each plate (`ui/nameplate/combo.rs`). A sample
//! plate under them tries both as they are set. The Aurora Pay window can
//! pay with a contactless terminal (`ui/pay/terminal.rs`): it was on by
//! default under Preferences › Aurora, and came here, off by default (the
//! human's choice, 2026-12-09). The retro style (`crate::retro`) draws the
//! 3D view like an old console: it is here and not under Graphics because it
//! is a toy, not a way to a better or a faster picture (the human's choice,
//! 2026-12-24).

use super::super::cx::{Cx, Nothing, field};

pub fn page(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-fun-plates"), |cx| {
        if cx.s.classic_name_tags {
            cx.note(tr!("ui-options-fun-classic-tags"));
        }
        if cx.s.reduce_motion {
            cx.note(tr!("ui-options-fun-reduced-motion"));
        }
        cx.toggle(
            tr!("ui-options-fun-jiggle"),
            tr!("ui-options-fun-jiggle-help"),
            &field!(plates_jiggle),
        );
        cx.toggle(
            tr!("ui-options-fun-click-combo"),
            tr!("ui-options-fun-click-combo-help"),
            &field!(plates_click_combo),
        );
        cx.link_as("fun.try_it")
            .wide()
            .row(tr!("ui-options-fun-try"), tr!("ui-options-fun-try-help"), &Nothing, |ui, s| {
                crate::ui::nameplate::playground::show(ui, &p, s.plates_jiggle, s.plates_click_combo, s.reduce_motion);
                false
            });
    });
    cx.group(tr!("ui-options-aurora-pay-window"), |cx| {
        if cx.s.classic_pay_window {
            cx.note(tr!("ui-options-fun-classic-pay"));
        }
        cx.toggle(
            tr!("ui-options-aurora-pay-contactless"),
            tr!("ui-options-aurora-pay-contactless-help"),
            &field!(pay_contactless),
        );
    });
    retro(cx);
}

/// The retro style (`crate::retro`): Aurora's own, off by default.
fn retro(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-retro"), |cx| {
        cx.keywords("pixel pixelated pixelate console low resolution 90s 16-bit vertex snapping jitter affine")
            .toggle(tr!("ui-options-retro-on"), tr!("ui-options-retro-on-help"), &field!(retro.on));
        let off = !cx.s.retro.on;
        cx.subs(off, |cx| {
            cx.slider(
                tr!("ui-options-retro-lines"),
                tr!("ui-options-retro-lines-help"),
                &field!(retro.lines),
                crate::retro::LINES,
                "",
            );
            let levels = crate::retro::LEVELS.map(|l| (l, l.to_string()));
            let levels: Vec<(u32, &str)> = levels.iter().map(|(l, name)| (*l, name.as_str())).collect();
            cx.combo(
                tr!("ui-options-retro-levels"),
                tr!("ui-options-retro-levels-help"),
                &field!(retro.levels),
                &levels,
            );
            cx.toggle(
                tr!("ui-options-retro-dither"),
                tr!("ui-options-retro-dither-help"),
                &field!(retro.dither),
            );
            cx.slider_step(
                tr!("ui-options-retro-wobble"),
                tr!("ui-options-retro-wobble-help"),
                &field!(retro.wobble),
                crate::retro::WOBBLE,
                0.5,
                " px",
            );
            cx.slider(
                tr!("ui-options-retro-warp"),
                tr!("ui-options-retro-warp-help"),
                &field!(retro.warp),
                0..=100,
                " %",
            );
        });
    });
}

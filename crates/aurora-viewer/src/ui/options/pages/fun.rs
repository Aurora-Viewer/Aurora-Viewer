//! Preferences › Just for fun (Aurora's own page, #1112 and #1114): little
//! things to play with, all off by default. The name plates wobble like a
//! jelly under the pointer (`ui/nameplate/fidget.rs`), and a click combo
//! counts the clicks on each plate (`ui/nameplate/combo.rs`). A sample
//! plate under them tries both as they are set. The Aurora Pay window can
//! pay with a contactless terminal (`ui/pay/terminal.rs`): it was on by
//! default under Preferences › Aurora, and came here, off by default (the
//! human's choice, 2026-12-09). Our teleport arrivals can come in a drop pod
//! (`crate::arrival`).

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
    cx.group(tr!("ui-options-fun-arrival"), |cx| {
        use crate::arrival::Effect;
        if cx.s.arrival_effect != Effect::None && cx.s.reduce_motion {
            cx.note(tr!("ui-options-fun-arrival-reduced-motion"));
        }
        cx.combo(
            tr!("ui-options-fun-arrival-effect"),
            tr!("ui-options-fun-arrival-effect-help"),
            &field!(arrival_effect),
            &[
                (Effect::None, tr!("ui-options-fun-arrival-none")),
                (Effect::DropPod, tr!("ui-options-fun-arrival-drop-pod")),
            ],
        );
    });
}

//! Preferences › Accessibility (Aurora's own page; the Legacy Viewer has
//! no colour blindness option): the high contrast palette
//! (`crate::high_contrast`, #906), disable glass (`crate::disable_glass`),
//! the colour vision the interface adapts to (`crate::colorblind`, #418)
//! with a preview of the status dots, the scroll bars (`crate::scroll_bars`),
//! the reduced motion, and the settings
//! of other pages that help to see, read and hear, gathered here
//! (`Cx::borrow`: their own rows, so the same settings).

use super::super::Page;
use super::super::cx::{Cx, Nothing, field};
use crate::colorblind::Deficiency;
use crate::ui::presence::{self, Status};
use egui::{RichText, Sense, Vec2};

pub fn page(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-vision"), |cx| {
        cx.borrow(Page::Layout, 0, &["ui_scale", "bar_scale"]);
        cx.borrow(Page::Appearance, 0, &["font_scale", "font"]);
        cx.borrow(Page::Chat, 0, &["chat_font_scale"]);
        cx.toggle(
            tr!("ui-options-high-contrast"),
            tr!("ui-options-high-contrast-help"),
            &field!(high_contrast),
        );
        cx.toggle(
            tr!("ui-options-disable-glass"),
            tr!("ui-options-disable-glass-help"),
            &field!(disable_glass),
        );
        cx.borrow(Page::Avatars, 0, &["name_tag_distance"]);
    });
    cx.group(tr!("ui-options-scrolling"), |cx| {
        use crate::scroll_bars::Width;
        cx.choice(
            tr!("ui-options-scroll-bar-width"),
            tr!("ui-options-scroll-bar-width-help"),
            &field!(scroll_bars.width),
            &[
                (Width::Standard, tr!("ui-options-scroll-bar-standard"), false),
                (Width::Wide, tr!("ui-options-scroll-bar-wide"), false),
                (Width::ExtraWide, tr!("ui-options-scroll-bar-extra-wide"), false),
            ],
        );
        cx.toggle(
            tr!("ui-options-scroll-bar-visible"),
            tr!("ui-options-scroll-bar-visible-help"),
            &field!(scroll_bars.high_visibility),
        );
        cx.toggle(
            tr!("ui-options-scroll-bar-arrows"),
            tr!("ui-options-scroll-bar-arrows-help"),
            &field!(scroll_bars.arrow_buttons),
        );
        cx.toggle(
            tr!("ui-options-scroll-fine-drag"),
            tr!("ui-options-scroll-fine-drag-help"),
            &field!(scroll_bars.fine_drag),
        );
        cx.toggle(
            tr!("ui-options-scroll-track-pages"),
            tr!("ui-options-scroll-track-pages-help"),
            &field!(scroll_bars.track_click_pages),
        );
        cx.toggle(
            tr!("ui-options-scroll-autoscroll"),
            tr!("ui-options-scroll-autoscroll-help"),
            &field!(scroll_bars.middle_click_autoscroll),
        );
    });
    cx.group(tr!("ui-options-interface-colors"), |cx| {
        if crate::high_contrast::current() {
            cx.note(tr!("ui-options-interface-colors-high-contrast"));
        }
        cx.borrow(
            Page::Appearance,
            2,
            &[
                "interface_colors.accent",
                "interface_colors.surface",
                "interface_colors.text",
                "interface_colors.teal",
            ],
        );
    });
    cx.group(tr!("ui-options-color-blindness"), |cx| {
        cx.note(tr!("ui-options-color-blindness-help"));
        let choices: Vec<(Deficiency, &str)> = Deficiency::ALL.iter().map(|d| (*d, d.label())).collect();
        let help = Deficiency::ALL
            .iter()
            .map(|d| format!("{} — {}", d.label(), d.help()))
            .collect::<Vec<_>>()
            .join("\n");
        cx.combo(tr!("ui-options-color-vision"), &help, &field!(color_blindness), &choices);
        let off = cx.s.color_blindness == Deficiency::Off;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-color-blindness-strength"),
                tr!("ui-options-color-blindness-strength-help"),
                &field!(color_blindness_strength),
                |ui, s| {
                    let mut percent = (s.color_blindness_strength * 100.0).round();
                    let changed = super::super::slider_whole(ui, &mut percent, 0.0..=100.0, "%");
                    if changed {
                        s.color_blindness_strength = (percent / 100.0).clamp(0.0, 1.0);
                    }
                    changed
                },
            );
        });
        cx.link_as("accessibility.color_blindness_preview").wide().at_once().row(
            tr!("ui-options-color-blindness-preview"),
            tr!("ui-options-color-blindness-preview-help"),
            &Nothing,
            |ui, _| {
                preview(ui, &p);
                false
            },
        );
    });
    cx.group(tr!("ui-options-reading"), |cx| {
        cx.borrow(Page::Chat, 0, &["chat_toast_seconds"]);
        cx.borrow(Page::Chat, 1, &["im_toast_seconds"]);
        // what the pointer is over, told in words: the world's tips and
        // their delay, the inventory's tips and pictures
        cx.borrow(Page::Layout, 1, &["hover_tips.enabled", "hover_tips.delay"]);
        cx.borrow(
            Page::Inventory,
            0,
            &["inventory.show_hover_tooltips", "inventory.thumbnail_tooltips"],
        );
    });
    cx.group(tr!("ui-options-screen-reader"), |cx| {
        use crate::settings::ScreenReader;
        cx.choice(
            tr!("ui-options-screen-reader-tree"),
            tr!("ui-options-screen-reader-tree-help"),
            &field!(screen_reader),
            &[
                (ScreenReader::Automatic, tr!("screen-reader-automatic"), false),
                (ScreenReader::Always, tr!("screen-reader-always"), false),
                (ScreenReader::Never, tr!("screen-reader-never"), false),
            ],
        );
    });
    cx.group(tr!("ui-options-previews"), |cx| {
        cx.toggle(
            tr!("ui-options-preview-camera-buttons"),
            tr!("ui-options-preview-camera-buttons-help"),
            &field!(preview_camera_buttons),
        );
    });
    cx.group(tr!("ui-options-motion"), |cx| {
        cx.toggle(
            tr!("ui-options-reduce-motion"),
            tr!("ui-options-reduce-motion-help"),
            &field!(reduce_motion),
        );
        cx.borrow(Page::Chat, 0, &["flash_unread_conversations"]);
        cx.borrow(Page::Graphics, 4, &["dof.enabled"]);
    });
    cx.group(tr!("ui-options-hearing"), |cx| {
        cx.borrow(Page::Sound, 0, &["audio.perceptual_volume"]);
        cx.borrow(Page::Sound, 1, &["audio.ui_sounds"]);
        cx.borrow(Page::Sound, 2, &["audio.voice_visualizer"]);
        cx.borrow(Page::Chat, 0, &["link_previews.subtitles"]);
    });
    cx.group(tr!("ui-options-pointer"), |cx| {
        cx.greyed(cx.s.pointer.look == crate::cursors::PointerLook::System);
        cx.slider(
            tr!("ui-options-pointer-size"),
            tr!("ui-options-pointer-size-help"),
            &field!(pointer.size),
            16..=64,
            " px",
        );
        cx.greyed(false);
        cx.combo(
            tr!("ui-options-pointer-look"),
            tr!("ui-options-pointer-look-help"),
            &field!(pointer.look),
            &[
                (crate::cursors::PointerLook::Original, tr!("ui-options-pointer-original")),
                (crate::cursors::PointerLook::Arrow, tr!("ui-options-pointer-arrow")),
                (crate::cursors::PointerLook::Crosshair, tr!("ui-options-pointer-crosshair")),
                (crate::cursors::PointerLook::Ring, tr!("ui-options-pointer-ring")),
                (crate::cursors::PointerLook::System, tr!("ui-options-pointer-system")),
            ],
        );
    });
    cx.group(tr!("ui-options-touch-cursor"), |cx| {
        cx.slider(
            tr!("ui-options-touch-size"),
            tr!("ui-options-touch-size-help"),
            &field!(pointer.touch_size),
            16..=64,
            " px",
        );
        cx.combo(
            tr!("ui-options-touch-look"),
            tr!("ui-options-touch-look-help"),
            &field!(pointer.touch_look),
            &[
                (crate::cursors::TouchLook::Finger, tr!("ui-options-touch-finger")),
                (crate::cursors::TouchLook::Click, tr!("ui-options-touch-click")),
                (crate::cursors::TouchLook::Move, tr!("ui-options-touch-move")),
                (crate::cursors::TouchLook::NormalPointer, tr!("ui-options-touch-pointer")),
            ],
        );
    });
}

/// The four status dots as the lists draw them, each with its name.
fn preview(ui: &mut egui::Ui, p: &crate::theme::Palette) {
    ui.spacing_mut().item_spacing.x = 4.0;
    for status in [Status::Online, Status::Away, Status::Busy, Status::Offline] {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
        presence::paint_mark(ui.painter(), rect.center(), 5.0, status.shape(), status.color(p), p.panel);
        ui.label(RichText::new(status.label()).size(12.0).color(p.ink));
        ui.add_space(8.0);
    }
}

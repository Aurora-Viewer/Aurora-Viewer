//! Headset controls and per-eye resolution preferences.
use super::super::cx::{Cx, field, fields};
use aurora_i18n::tr;

pub fn page(cx: &mut Cx) {
    let p = cx.p;
    cx.group(tr!("vr-preferences-title"), |cx| {
        cx.row(
            tr!("vr-mouse-look"),
            tr!("vr-discomfort"),
            &field!(camera.vr.mouse_look),
            |ui, s| {
                let changed = crate::ui::widgets::switch(ui, &p, &mut s.camera.vr.mouse_look).changed();
                crate::ui::widgets::glyph(ui, "alert-triangle-filled", p.amber, 13.0);
                ui.interact(ui.min_rect(), ui.scope_id().with("discomfort"), egui::Sense::hover())
                    .on_hover_text(tr!("vr-discomfort"));
                changed
            },
        );
        cx.row(
            "Show avatar body in first person",
            "Render your torso, arms, hands, legs, and clothing in VR first person while hiding your head and facial attachments.",
            &field!(camera.vr.show_body),
            |ui, s| crate::ui::widgets::switch(ui, &p, &mut s.camera.vr.show_body).changed(),
        );
        cx.row(
            "Track headset and controllers",
            "Drive your avatar head, neck, arms, and hands from your VR headset and controllers, and share head gaze and pointing with nearby players.",
            &field!(camera.vr.track_avatar),
            |ui, s| crate::ui::widgets::switch(ui, &p, &mut s.camera.vr.track_avatar).changed(),
        );
        cx.row(
            "Comfort snap turning",
            "Turn in crisp fixed increments with the right thumbstick instead of continuous rotation. Reduces motion discomfort and prevents turning jitter on lower-spec machines.",
            &field!(camera.vr.snap_turn),
            |ui, s| crate::ui::widgets::switch(ui, &p, &mut s.camera.vr.snap_turn).changed(),
        );
        cx.row(
            "Snap turn angle",
            "Angle turned per right-thumbstick flick when comfort snap turning is enabled.",
            &field!(camera.vr.snap_turn_angle),
            |ui, s| {
                let mut changed = false;
                let current = s.camera.vr.snap_turn_angle;
                egui::ComboBox::from_id_salt(ui.scope_id().with("vr-snap-turn-angle"))
                    .selected_text(format!("{current}°"))
                    .show_ui(ui, |ui| {
                        for angle in [15u16, 30, 45, 60, 90] {
                            changed |= ui
                                .selectable_value(&mut s.camera.vr.snap_turn_angle, angle, format!("{angle}°"))
                                .changed();
                        }
                    });
                changed
            },
        );
        cx.slider(tr!("vr-gamma"), tr!("vr-gamma-help"), &field!(camera.vr.gamma), 0.5..=2.5, "");
        cx.slider(
            tr!("vr-vibrancy"),
            tr!("vr-vibrancy-help"),
            &field!(camera.vr.vibrancy),
            0.0..=2.0,
            "",
        );
        cx.row_with(
            tr!("vr-resolution"),
            tr!("vr-resolution-help"),
            &fields!(camera.vr.resolution, camera.vr.resolution_custom),
            |ui, s, st, _| {
                let mut changed = false;
                let mut preset = match (s.camera.vr.resolution, s.camera.vr.resolution_custom) {
                    (None, _) => None,
                    (Some([n, m]), false) if n == m && [2160, 2560, 3072].contains(&n) => Some(n),
                    _ => Some(0),
                };
                let label = |choice| match choice {
                    None => st.vr_default_resolution.map_or_else(
                        || tr!("vr-resolution-unavailable").to_owned(),
                        |[width, height]| format!("{width} × {height}"),
                    ),
                    Some(0) => tr!("vr-custom").to_owned(),
                    Some(n) => format!("{n} × {n}"),
                };
                egui::ComboBox::from_id_salt(ui.scope_id().with("vr-resolution"))
                    .selected_text(label(preset))
                    .show_ui(ui, |ui| {
                        for choice in [None, Some(2160), Some(2560), Some(3072), Some(0)] {
                            if ui.selectable_value(&mut preset, choice, label(choice)).changed() {
                                s.camera.vr.resolution_custom = choice == Some(0);
                                s.camera.vr.resolution = choice.map(|n| {
                                    if n == 0 {
                                        s.camera.vr.resolution.or(st.vr_default_resolution).unwrap_or([2160, 2160])
                                    } else {
                                        [n, n]
                                    }
                                });
                                changed = true;
                            }
                        }
                    });
                if preset == Some(0)
                    && let Some(size) = &mut s.camera.vr.resolution
                {
                    for dimension in size {
                        changed |= ui.add(egui::DragValue::new(dimension).range(256..=8192)).changed();
                    }
                }
                changed
            },
        );
    });
    cx.group("VR Sync Room", |cx| {
        use crate::camera::VrSyncMode;
        cx.row(
            "Sync mode",
            "Host a direct UDP/TCP room inside Aurora or join a friend's room (UDP with automatic TCP fallback) to share full head and both-hand VR tracking between Aurora users.",
            &field!(camera.vr.sync_mode),
            |ui, s| {
                let mut changed = false;
                let label = |m: VrSyncMode| match m {
                    VrSyncMode::Off => "Off",
                    VrSyncMode::Host => "Host Room",
                    VrSyncMode::Join => "Join Room",
                };
                egui::ComboBox::from_id_salt(ui.scope_id().with("vr-sync-mode"))
                    .selected_text(label(s.camera.vr.sync_mode))
                    .show_ui(ui, |ui| {
                        for mode in [VrSyncMode::Off, VrSyncMode::Host, VrSyncMode::Join] {
                            changed |= ui.selectable_value(&mut s.camera.vr.sync_mode, mode, label(mode)).changed();
                        }
                    });
                changed
            },
        );
        cx.row(
            "Port (UDP / TCP)",
            "Port used when hosting or joining a room (default: 25565; uses UDP with automatic TCP fallback).",
            &field!(camera.vr.sync_port),
            |ui, s| ui.add(egui::DragValue::new(&mut s.camera.vr.sync_port).range(1..=65535)).changed(),
        );
        cx.row(
            "Host address",
            "Friend's IP address or hostname when joining a hosted room (optional :port overrides Port).",
            &field!(camera.vr.sync_host),
            |ui, s| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.camera.vr.sync_host)
                        .desired_width(220.0)
                        .hint_text("192.168.1.50 or host:25565"),
                )
                .changed()
            },
        );
        cx.row(
            "Room code",
            "Optional shared code so only players with the same code see each other's tracked poses.",
            &field!(camera.vr.sync_room),
            |ui, s| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.camera.vr.sync_room)
                        .desired_width(220.0)
                        .hint_text("Optional shared room code"),
                )
                .changed()
            },
        );
        cx.row_with(
            "Status",
            "Current VR Sync Room connection state.",
            &super::super::cx::Nothing,
            |ui, _s, st, _| {
                let text = if st.vr_sync_status.is_empty() {
                    "Off"
                } else {
                    st.vr_sync_status.as_str()
                };
                ui.label(egui::RichText::new(text).color(p.muted));
                false
            },
        );
    });
    cx.track(&field!(camera.vr));
}

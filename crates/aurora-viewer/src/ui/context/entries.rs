// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsfloateraddtocontactset.cpp,
//     newview/fsfloateraddtocontactset.h,
//     newview/fsfloatercontactsetconfiguration.cpp,
//     newview/fspanelcontactsets.cpp
//     (C) 2013 Cinder Roxley @ Second Life
//     Boost Software License 1.0
//   [Firestorm] newview/fsradarmenu.cpp, newview/fsradarmenu.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/lggcontactsets.cpp
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   [Firestorm] newview/llagent.cpp, newview/llagent.h,
//     newview/llavataractions.cpp, newview/llavataractions.h,
//     newview/llviewermenu.cpp, newview/llvoavatar.cpp, newview/llvoavatar.h,
//     newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, own attachments with RLVa) and
//     Ansariel Hiller (FS:Ansariel, derender of an object and of an avatar)
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/skins/default/xui/en/menu_attachment_other.xml,
//     newview/skins/default/xui/en/menu_attachment_self.xml,
//     newview/skins/default/xui/en/menu_avatar_other.xml,
//     newview/skins/default/xui/en/menu_avatar_self.xml,
//     newview/skins/default/xui/en/menu_fs_radar.xml,
//     newview/skins/default/xui/en/menu_inspect_avatar_gear.xml,
//     newview/skins/default/xui/en/menu_land.xml,
//     newview/skins/default/xui/en/menu_object.xml,
//     newview/skins/default/xui/en/menu_pie_avatar_self.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Shared world menu entries and permissions, following Legacy Viewer menu_*.xml.

use super::{CtxAction, Facts, Target};
use crate::build::script_queue::QueueKind;
use crate::report_abuse::ReportTarget;
use crate::world::objects::ObjKey;
use aurora_net::scripts::CompileTarget;
use glam::Vec3;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Entry {
    pub icon: &'static str,
    pub label: String,
    pub enabled: bool,
    pub checked: Option<bool>,
    pub kind: Kind,
}

impl Entry {
    /// Checkable settings are applied live; keep their menu and submenu open
    /// for another change (human preference over the Legacy default).
    pub(super) fn keeps_open(&self) -> bool {
        self.checked.is_some() || matches!(self.kind, Kind::Action(CtxAction::CustomizeMenu(_)))
    }
}

#[derive(Clone)]
pub(super) enum Kind {
    Action(CtxAction),
    Submenu(Vec<Entry>),
    Unavailable,
    Inactive,
    Separator,
    Info,
}

#[derive(Default)]
struct Builder(Vec<Entry>);

impl Builder {
    fn item(&mut self, icon: &'static str, label: &str, action: CtxAction) {
        self.item_if(icon, label, true, action);
    }

    fn item_if(&mut self, icon: &'static str, label: &str, enabled: bool, action: CtxAction) {
        self.0.push(Entry {
            icon,
            label: label.into(),
            enabled,
            checked: None,
            kind: Kind::Action(action),
        });
    }

    fn check(&mut self, icon: &'static str, label: &str, checked: bool, enabled: bool, action: CtxAction) {
        self.item_if(icon, label, enabled, action);
        if let Some(entry) = self.0.last_mut() {
            entry.checked = Some(checked);
        }
    }

    fn todo(&mut self, icon: &'static str, label: &str) {
        self.0.push(Entry {
            icon,
            label: label.into(),
            enabled: false,
            checked: None,
            kind: Kind::Unavailable,
        });
    }

    fn disabled(&mut self, icon: &'static str, label: &str) {
        self.0.push(Entry {
            icon,
            label: label.into(),
            enabled: false,
            checked: None,
            kind: Kind::Inactive,
        });
    }

    fn separator(&mut self) {
        self.0.push(Entry {
            icon: "",
            label: String::new(),
            enabled: false,
            checked: None,
            kind: Kind::Separator,
        });
    }

    fn info(&mut self, icon: &'static str, label: &str) {
        self.0.push(Entry {
            icon,
            label: label.into(),
            enabled: false,
            checked: None,
            kind: Kind::Info,
        });
    }

    fn submenu(&mut self, icon: &'static str, label: &str, enabled: bool, body: impl FnOnce(&mut Builder)) {
        let mut children = Builder::default();
        body(&mut children);
        self.0.push(Entry {
            icon,
            label: label.into(),
            enabled,
            checked: None,
            kind: Kind::Submenu(children.0),
        });
    }
}

pub(super) fn world_menu(target: &Target, f: &Facts, point: Vec3) -> Vec<Entry> {
    let mut entries = Builder::default();
    if f.particle_only {
        particles_submenu(&mut entries, f);
        return entries.0;
    }
    if f.object.local_preview {
        if let Target::Object { key, full_id, .. } = target {
            preview_menu(&mut entries, f, *key, *full_id, point, false);
            return entries.0;
        }
        if let Target::Attachment { key } = target {
            preview_menu(&mut entries, f, *key, f.object.id, point, true);
            return entries.0;
        }
    }
    match target {
        Target::Object { key, full_id, offset } => object_menu(&mut entries, f, *key, *full_id, *offset, point),
        Target::Attachment { key } => attachment_self_menu(&mut entries, f, *key),
        Target::Avatar { id, own: true, .. } => self_menu(&mut entries, f, *id),
        Target::Avatar {
            id,
            attachment: Some(attachment),
            ..
        } => attachment_other_menu(&mut entries, f, *id, *attachment, point),
        Target::Avatar { id, .. } => avatar_menu(&mut entries, f, *id, point),
        Target::Ground => land_menu(&mut entries, f, point),
    }
    if matches!(target, Target::Avatar { own: true, .. }) {
        particles_submenu(&mut entries, f);
    }
    entries.0
}

/// Local linksets keep the normal Edit / Edit linked / Inspect interaction.
/// Inventory, scripts and simulator operations have no local counterpart.
fn preview_menu(ui: &mut Builder, f: &Facts, key: ObjKey, id: Uuid, point: Vec3, worn: bool) {
    ui.item("pencil-filled", aurora_i18n::tr!("common-edit"), CtxAction::Edit(id));
    ui.check(
        "cube-3d-sphere",
        aurora_i18n::tr!("ui-context-edit-linked-parts"),
        f.edit_linked,
        true,
        CtxAction::EditLinkedParts(!f.edit_linked),
    );
    ui.item("zoom-scan-filled", aurora_i18n::tr!("ui-context-inspect-2"), CtxAction::Inspect(id));
    if f.object.local_hud_scale.is_none() {
        ui.item("zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), CtxAction::Zoom(point, None));
    }
    if worn {
        ui.item("paperclip", aurora_i18n::tr!("common-detach"), CtxAction::Detach(key));
        ui.item("package", aurora_i18n::tr!("blender-object-drop"), CtxAction::Drop(key));
    } else {
        put_on_submenu(ui, f, id);
        ui.item("trash-filled", aurora_i18n::tr!("common-delete"), CtxAction::Delete(id));
    }
}

#[cfg(test)]
pub(super) fn draw_list(ui: &mut egui::Ui, p: &crate::theme::Palette, entries: &[Entry]) {
    use super::menu;
    for entry in entries {
        match &entry.kind {
            Kind::Action(action) => {
                let clicked = match entry.checked {
                    Some(checked) if entry.enabled => {
                        let mut on = checked;
                        menu::toggle(ui, p, entry.icon, &entry.label, &mut on)
                    }
                    Some(checked) => menu::check(ui, p, entry.icon, &entry.label, checked, entry.enabled),
                    None => menu::item_if(ui, p, entry.icon, &entry.label, entry.enabled),
                };
                if clicked {
                    super::request(ui.ctx(), action.clone());
                }
            }
            Kind::Submenu(children) => menu::submenu(ui, p, entry.icon, &entry.label, entry.enabled, |ui| draw_list(ui, p, children)),
            Kind::Unavailable => menu::todo(ui, p, entry.icon, &entry.label),
            Kind::Inactive => {
                menu::item_if(ui, p, entry.icon, &entry.label, false);
            }
            Kind::Separator => menu::separator(ui, p),
            Kind::Info => menu::info(ui, p, entry.icon, &entry.label),
        }
    }
}

/// menu_object.xml
#[allow(clippy::too_many_arguments)]
fn object_menu(ui: &mut Builder, f: &Facts, key: ObjKey, id: Uuid, offset: Vec3, point: Vec3) {
    let o = &f.object;
    ui.item_if("click-filled", touch_label(o), o.touch, CtxAction::Touch(key));
    ui.item_if("pencil-filled", aurora_i18n::tr!("common-edit"), f.object.edit, CtxAction::Edit(id));
    ui.item_if(
        "paint-filled",
        aurora_i18n::tr!("ui-context-edit-pbr-material"),
        f.object.edit,
        CtxAction::EditPbr(f.object.id),
    );
    // Object.Build: the Create tool (LLToolCompCreate), like the land menu
    ui.item_if("box", aurora_i18n::tr!("common-build"), !f.build_blocked, CtxAction::Build);
    ui.item_if("package", aurora_i18n::tr!("common-open"), o.open, CtxAction::Open(id));
    ui.separator();
    // enable_object_sit: the object's sit text when it has one
    let sit = if o.sit_name.is_empty() {
        aurora_i18n::tr!("ui-context-sit-here")
    } else {
        &o.sit_name
    };
    // greyed too when RLVa would refuse them (RlvActions::canSit / canStand)
    ui.item_if(
        "armchair",
        sit,
        o.sit && !f.object_sit_blocked,
        CtxAction::Sit { target: id, offset },
    );
    ui.separator();
    ui.item_if(
        "man-filled",
        aurora_i18n::tr!("common-stand-up"),
        o.stand && !f.stand_blocked,
        CtxAction::StandUp,
    );
    ui.separator();
    ui.submenu("box", aurora_i18n::tr!("common-object"), true, |ui| {
        ui.item(
            "info-circle-filled",
            aurora_i18n::tr!("common-profile"),
            CtxAction::ObjectProfile(id),
        );
        ui.item("zoom-scan-filled", aurora_i18n::tr!("ui-context-inspect-2"), CtxAction::Inspect(id));
        ui.item("code", aurora_i18n::tr!("ui-context-script-information"), CtxAction::ScriptInfo(id));
        ui.item("box", aurora_i18n::tr!("ui-context-object-information"), CtxAction::ObjectInfo(id));
        ui.separator();
        // two objects or more: a right click on a selected one keeps them;
        // one alone has nothing to link to
        ui.item_if(
            "link",
            aurora_i18n::tr!("ui-context-link"),
            o.roots > 1 && o.link,
            CtxAction::Link(id),
        );
        ui.item_if("unlink", aurora_i18n::tr!("ui-context-unlink"), o.unlink, CtxAction::Unlink(id));
        ui.check(
            "cube-3d-sphere",
            aurora_i18n::tr!("ui-context-edit-linked-parts"),
            f.edit_linked,
            true,
            CtxAction::EditLinkedParts(!f.edit_linked),
        );
        // Not in the Legacy Viewer's object menu (only Build › Object):
        // added under Edit linked parts, which greys it, for quicker reach.
        ui.item_if(
            "package-import",
            aurora_i18n::tr!("ui-bars-save-to-object-contents"),
            o.save_to_contents,
            CtxAction::SaveToObjectContents,
        );
        ui.separator();
        script_entries(ui, o, id);
    });
    // Not on the Legacy Viewer's object menu: its closest model is the
    // attachment's "Show original" (handle_object_show_original,
    // menu_attachment_self.xml), which keeps its icon and label here and is
    // greyed out the same way under @showinv (enable_object_show_original,
    // llviewermenu.cpp). Shown once the properties have named the object.
    if o.owned && !o.local_preview && !o.name.trim().is_empty() {
        ui.item_if(
            "briefcase-filled",
            aurora_i18n::tr!("ui-context-show-in-inventory"),
            !o.inventory_hidden,
            CtxAction::FindInInventory(id),
        );
    }
    ui.item("zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), CtxAction::Zoom(point, None));
    ui.item(
        "list-details-filled",
        aurora_i18n::tr!("ui-context-show-in-region-objects"),
        CtxAction::Pathfinding { id, characters: false },
    );
    ui.item(
        "walk",
        aurora_i18n::tr!("ui-context-show-in-characters"),
        CtxAction::Pathfinding { id, characters: true },
    );
    ui.separator();
    put_on_submenu(ui, f, id);
    ui.submenu("alert-triangle-filled", aurora_i18n::tr!("ui-context-disturbance"), true, |ui| {
        // Object.ReportAbuse: showFromObject on the object
        ui.item(
            "flag-filled",
            aurora_i18n::tr!("common-report"),
            CtxAction::ReportAbuse(ReportTarget::Object(id)),
        );
        ui.check(
            "ban",
            aurora_i18n::tr!("common-block"),
            o.blocked,
            true,
            CtxAction::ToggleBlockObject { id, name: o.name.clone() },
        );
        ui.separator();
        derender_items(ui, id, aurora_i18n::tr!("ui-context-derender"), true);
        particles_submenu(ui, f);
    });
    ui.separator();
    ui.item(
        "refresh",
        aurora_i18n::tr!("ui-context-refresh-textures"),
        CtxAction::RefreshTextures(id),
    );
    // Object.EnableReturn: any object that is not worn
    ui.item("arrow-back-up", aurora_i18n::tr!("ui-context-return"), CtxAction::Return(id));
    if o.roots > 1 {
        take_multiple_submenu(ui, o, id);
    } else {
        ui.item_if("hand-grab", aurora_i18n::tr!("ui-context-take"), o.take, CtxAction::Take(id));
        ui.item_if(
            "copy-filled",
            aurora_i18n::tr!("ui-context-take-copy"),
            o.take_copy,
            CtxAction::TakeCopy(id),
        );
    }
    ui.item_if("coin-filled", aurora_i18n::tr!("common-pay"), o.pay, CtxAction::Pay(id));
    ui.item_if("shopping-cart-filled", aurora_i18n::tr!("common-buy"), o.buy, CtxAction::Buy(id));
    save_as_submenu(ui, id);
    ui.separator();
    ui.item_if("trash-filled", aurora_i18n::tr!("common-delete"), o.delete, CtxAction::Delete(id));
    ui.separator();
    // Avatar.ResetSkeleton, shown for an animated object (its skeleton)
    if let Some(skeleton) = o.animesh {
        ui.item(
            "bone-filled",
            aurora_i18n::tr!("ui-context-reset-skeleton"),
            CtxAction::ResetSkeleton {
                avatar: skeleton,
                animations: false,
            },
        );
    }
}

/// "Touch", or the object's touch text (enable_object_touch).
fn touch_label(o: &super::ObjectFacts) -> &str {
    if o.touch_name.is_empty() {
        aurora_i18n::tr!("ui-context-touch")
    } else {
        &o.touch_name
    }
}

/// Contextual particle controls: direct entries for the clicked emitter,
/// named child groups for every other emitter intersected by the same click.
fn particles_submenu(ui: &mut Builder, f: &Facts) {
    if f.particle_sources.is_empty() {
        return;
    }
    ui.submenu("sparkles-filled", aurora_i18n::tr!("scene-particles-menu"), true, |ui| {
        for source in f.particle_sources.iter().filter(|s| s.clicked) {
            particle_filter_items(ui, source);
        }
        if f.particle_sources.iter().any(|s| s.clicked) && f.particle_sources.iter().any(|s| !s.clicked) {
            ui.separator();
        }
        for source in f.particle_sources.iter().filter(|s| !s.clicked) {
            ui.submenu("box", &source.name, true, |ui| particle_filter_items(ui, source));
        }
    });
}

fn particle_filter_items(ui: &mut Builder, source: &super::ParticleMenuSource) {
    for (id, owner, checked, label) in [
        (
            source.object,
            false,
            source.object_blocked,
            aurora_i18n::tr!("scene-particles-block-object"),
        ),
        (
            source.owner,
            true,
            source.owner_blocked,
            aurora_i18n::tr!("scene-particles-block-owner"),
        ),
    ] {
        ui.check(
            "sparkles-filled",
            label,
            checked,
            !id.is_nil(),
            CtxAction::SetParticleBlock {
                id,
                owner,
                blocked: !checked,
            },
        );
    }
}

/// "Put on" (menu_object.xml Put On): Wear, Add, and the attachment points
/// by body part (LLVOAvatarSelf::buildMenus: groups 1 to 8 in submenus by
/// pie slice, 9 the HUD), all enabled by object_is_wearable.
fn put_on_submenu(ui: &mut Builder, f: &Facts, id: Uuid) {
    let wear = f.object.wear;
    let on = |c: &super::AttachChoice| wear && !f.wear_blocked_points.contains(&c.id);
    ui.submenu("shirt-filled", aurora_i18n::tr!("ui-context-wear"), true, |ui| {
        ui.item_if(
            "shirt-filled",
            aurora_i18n::tr!("common-wear"),
            wear && !f.wear_default_blocked,
            CtxAction::Wear { id, point: 0, add: false },
        );
        ui.item_if(
            "circle-plus-filled",
            aurora_i18n::tr!("common-add"),
            wear && !f.wear_default_blocked,
            CtxAction::Wear { id, point: 0, add: true },
        );
        let point = |c: &super::AttachChoice| CtxAction::Wear {
            id,
            point: c.id,
            add: true,
        };
        ui.submenu("paperclip", aurora_i18n::tr!("common-attach-to"), true, |ui| {
            for (group, label) in [
                (1, aurora_i18n::tr!("ui-context-body-right-arm")),
                (2, aurora_i18n::tr!("ui-context-body-head")),
                (3, aurora_i18n::tr!("ui-context-body-left-arm")),
                (5, aurora_i18n::tr!("ui-context-body-left-leg")),
                (6, aurora_i18n::tr!("ui-context-body-torso")),
                (7, aurora_i18n::tr!("ui-context-body-right-leg")),
                (8, aurora_i18n::tr!("ui-context-body-enhanced-skeleton")),
            ] {
                ui.submenu("man-filled", label, true, |ui| {
                    for c in f.attach_points.iter().filter(|c| c.group == group) {
                        ui.item_if("man-filled", &c.label, on(c), point(c));
                    }
                });
            }
        });
        ui.submenu("device-desktop-filled", aurora_i18n::tr!("common-attach-to-hud"), true, |ui| {
            for c in f.attach_points.iter().filter(|c| c.group == 9) {
                ui.item_if("device-desktop-filled", &c.label, on(c), point(c));
            }
        });
    });
}

/// "Take multiple" (Object.VisibleTakeMultiple: two roots or more): as
/// one item or one per root, taken or copied.
fn take_multiple_submenu(ui: &mut Builder, o: &super::ObjectFacts, id: Uuid) {
    ui.submenu("hand-grab", aurora_i18n::tr!("ui-context-take-multiple"), true, |ui| {
        ui.item_if(
            "hand-grab",
            aurora_i18n::tr!("ui-context-take-combined"),
            o.take,
            CtxAction::Take(id),
        );
        ui.item_if(
            "copy-filled",
            aurora_i18n::tr!("ui-context-take-copy-combined"),
            o.take_copy,
            CtxAction::TakeCopy(id),
        );
        ui.item_if(
            "hand-grab",
            aurora_i18n::tr!("ui-context-take-separate"),
            o.take,
            CtxAction::TakeSeparate { id, copy: false },
        );
        ui.item_if(
            "copy-filled",
            aurora_i18n::tr!("ui-context-take-copy-separate"),
            o.take_copy,
            CtxAction::TakeSeparate { id, copy: true },
        );
    });
}

/// Tools.SelectedScriptAction on the object's selection: reset, run, stop
/// and remove, then Recompile scripts with its four targets. The object
/// menu shows them in place; the attachment menu in its Scripts submenu.
fn script_entries(ui: &mut Builder, o: &super::ObjectFacts, id: Uuid) {
    // Tools.SelectedScriptAction (EditableSelected)
    for (icon, label, action) in [
        ("refresh", aurora_i18n::tr!("ui-context-reset-scripts"), QueueKind::Reset),
        ("player-play-filled", aurora_i18n::tr!("ui-context-run-scripts"), QueueKind::Run),
        ("player-stop-filled", aurora_i18n::tr!("ui-context-stop-scripts"), QueueKind::Stop),
        ("trash-filled", aurora_i18n::tr!("ui-context-remove-scripts"), QueueKind::Delete),
    ] {
        ui.item_if(icon, label, o.scripts, CtxAction::Scripts { id, action });
    }
    // Tools.SelectedScriptAction "compile …" (menu_viewer.xml, Build ›
    // Scripts): the four targets, enabled as EditableSelectedMono,
    // EditableSelected and EditableSelectedLua
    ui.submenu(
        "file-code-filled",
        aurora_i18n::tr!("ui-context-recompile-scripts"),
        o.scripts,
        |ui| {
            for (label, target, enabled) in [
                (aurora_i18n::tr!("ui-context-recompile-mono"), CompileTarget::Mono, o.mono),
                (aurora_i18n::tr!("ui-context-recompile-lsl2"), CompileTarget::Lsl2, o.scripts),
                (aurora_i18n::tr!("ui-context-recompile-lsl-luau"), CompileTarget::LslLuau, o.lua),
                (aurora_i18n::tr!("ui-context-recompile-lua"), CompileTarget::Luau, o.lua),
            ] {
                let action = QueueKind::Compile(target);
                ui.item_if("file-code-filled", label, enabled, CtxAction::Scripts { id, action });
            }
        },
    );
}

/// menu_attachment_self.xml
fn attachment_self_menu(ui: &mut Builder, f: &Facts, key: ObjKey) {
    if let Some(scale) = f.object.local_hud_scale {
        ui.check(
            "lock-filled",
            aurora_i18n::tr!("hud-move-locked"),
            f.object.hud_move_locked,
            true,
            CtxAction::SetHudMoveLock(key, !f.object.hud_move_locked),
        );
        ui.info(
            "zoom-filled",
            &aurora_i18n::tr!("hud-local-scale", percent = format!("{:.0}", scale * 100.0)),
        );
        ui.item("restore", aurora_i18n::tr!("hud-local-scale-reset"), CtxAction::ResetHudScale(key));
        ui.item_if(
            "backspace-filled",
            aurora_i18n::tr!("hud-local-scale-forget"),
            f.object.saved_hud_scale,
            CtxAction::ForgetHudScale(key),
        );
        ui.separator();
    }
    ui.item_if("click-filled", touch_label(&f.object), f.object.touch, CtxAction::Touch(key));
    ui.item_if(
        "briefcase-filled",
        aurora_i18n::tr!("ui-context-show-in-inventory"),
        f.object.attachment_item.is_some() && !f.show_original_blocked,
        CtxAction::AttachmentInventory(f.object.attachment_item.unwrap_or_default()),
    );
    // Object.SetFavorite Add / Remove, the one that applies
    if let (Some(item), Some(favorite)) = (f.object.attachment_item, f.object.favorite) {
        let (icon, label) = if favorite {
            ("star-filled", aurora_i18n::tr!("common-remove-from-favorites"))
        } else {
            ("star", aurora_i18n::tr!("common-add-to-favorites"))
        };
        ui.item(icon, label, CtxAction::AttachmentFavorite(item));
    }
    ui.item_if(
        "pencil-filled",
        aurora_i18n::tr!("common-edit"),
        f.object.edit,
        CtxAction::EditAttachment(key),
    );
    ui.item_if(
        "paint-filled",
        aurora_i18n::tr!("ui-context-edit-pbr-material"),
        f.object.edit,
        CtxAction::EditPbr(f.object.id),
    );
    ui.item_if(
        "paperclip",
        aurora_i18n::tr!("common-detach"),
        f.object.detach,
        CtxAction::Detach(key),
    );
    // An Aurora addition, in no Legacy menu: the confirmation that Delete
    // of a worn item asks in Inventory ("DeleteWornItems"), offered on the
    // worn object. It re-checks body parts, RLVa and the Trash move before
    // anything comes off.
    ui.item_if(
        "trash-x-filled",
        aurora_i18n::tr!("ui-inventory-dialogs-detach-and-delete"),
        f.object.detach && f.object.attachment_item.is_some_and(|item| !item.is_nil()),
        CtxAction::DetachDelete(key),
    );
    save_as_submenu(ui, f.object.id);
    ui.separator();
    sit_stand(ui, f);
    appearance_submenu(ui, f);
    take_off_submenu(ui, f);
    ui.separator();
    // Self.ToggleSitStand, greyed when RLVa would refuse the half that applies
    let toggle_blocked = if f.seated { f.stand_blocked } else { f.ground_sit_blocked };
    ui.item_if(
        "armchair",
        aurora_i18n::tr!("ui-context-sit-stand"),
        !toggle_blocked,
        CtxAction::SitStand,
    );
    // enable_fly_land: flying already, or not sitting (LLAgent::enableFlying)
    ui.item_if(
        "plane-departure-filled",
        aurora_i18n::tr!("extra-fly-land-8"),
        f.flying || (!f.seated && !f.fly_blocked),
        CtxAction::ToggleFly,
    );
    ui.item(
        "player-stop-filled",
        aurora_i18n::tr!("ui-context-stop-animations"),
        CtxAction::StopAnimations,
    );
    ui.separator();
    community_submenu(ui, f.me);
    ui.item_if(
        "info-circle-filled",
        aurora_i18n::tr!("ui-context-object-profile"),
        !f.object.id.is_nil(),
        CtxAction::ObjectProfile(f.object.id),
    );
    ui.item_if(
        "zoom-scan-filled",
        aurora_i18n::tr!("ui-context-inspect-2"),
        !f.object.id.is_nil(),
        CtxAction::Inspect(f.object.id),
    );
    ui.item_if(
        "code",
        aurora_i18n::tr!("ui-context-script-information"),
        !f.object.id.is_nil(),
        CtxAction::ScriptInfo(f.object.id),
    );
    ui.item_if(
        "box",
        aurora_i18n::tr!("ui-context-object-information"),
        !f.object.id.is_nil(),
        CtxAction::ObjectInfo(f.object.id),
    );
    // Not in menu_attachment_self.xml: Firestorm runs these on a worn object
    // from Build › Scripts once it is selected for editing (menu_viewer.xml,
    // Tools.SelectedScriptAction). Offered here with the same enable rules
    // (EditableSelected, …Mono, …Lua, worked out for the attachment), in one
    // submenu to keep the menu short.
    ui.submenu(
        "file-code-filled",
        aurora_i18n::tr!("common-scripts"),
        f.object.scripts && !f.object.id.is_nil(),
        |ui| script_entries(ui, &f.object, f.object.id),
    );
    ui.submenu("alert-triangle-filled", aurora_i18n::tr!("ui-context-disturbance"), true, |ui| {
        // Object.EnableDerender of menu_attachment_self.xml: never while
        // RLVa is on (enable_derender_object, FIRE-10082)
        derender_items(
            ui,
            f.object.id,
            aurora_i18n::tr!("ui-context-derender-temporarily"),
            !f.object.id.is_nil() && !f.rlva_enabled,
        );
        particles_submenu(ui, f);
    });
    ui.item(
        "photo-filled",
        aurora_i18n::tr!("ui-context-show-textures"),
        CtxAction::ShowAvatarTextures(f.me),
    );
    ui.item_if(
        "refresh",
        aurora_i18n::tr!("ui-context-refresh-textures"),
        !f.object.id.is_nil(),
        CtxAction::RefreshTextures(f.object.id),
    );
    ui.separator();
    // Attachment.Drop: on the ground, where we may build
    ui.item_if(
        "arrow-bar-to-down",
        aurora_i18n::tr!("ui-context-drop"),
        f.object.drop,
        CtxAction::Drop(key),
    );
}

fn avatar_navigation(ui: &mut Builder, f: &Facts, id: Uuid) {
    ui.item_if(
        "walk",
        aurora_i18n::tr!("ui-context-go-to-avatar"),
        f.avatar_travel,
        CtxAction::GoToAvatar(id),
    );
    let (label, action) = if f.following {
        (aurora_i18n::tr!("ui-context-stop-following"), CtxAction::StopFollowing)
    } else {
        (aurora_i18n::tr!("common-follow"), CtxAction::FollowAvatar(id))
    };
    ui.item_if("current-location-filled", label, f.avatar_travel || f.following, action);
}

fn sound_block_items(ui: &mut Builder, f: &Facts, owner: Uuid) {
    for (flag, label) in [
        (1, aurora_i18n::tr!("ui-context-block-worn-sounds")),
        (2, aurora_i18n::tr!("ui-context-block-rezzed-sounds")),
        (4, aurora_i18n::tr!("ui-context-block-gesture-sounds")),
    ] {
        let on = f.sound_blocks & flag != 0;
        ui.check(
            "volume-off",
            label,
            on,
            true,
            CtxAction::SetOwnerSoundBlock { owner, flag, blocked: !on },
        );
    }
}

/// Legacy menu_avatar_other.xml / menu_attachment_other.xml actions, grouped
/// deliberately for Aurora (human request and #1135). Keep frequent social
/// actions direct and technical/safety actions out of their click path.
///
/// `@shownames` (issue #3547): the Legacy Viewer greys View profile, Add
/// friend, Add to set, IM, Give calling card, Call and Invite to group with
/// `RLV.CanShowName` (menu_avatar_other.xml; the handlers LLAvatarSendIM,
/// LLAvatarAddFriend, LLAvatarAddContact, LLAvatarInviteToGroup, ShowAgentProfile
/// and enable_avatar_call, indra/newview/llviewermenu.cpp, test it again).
/// Offer teleport is not an entry of those menus there: Aurora adds it, so it
/// follows the same rule (stricter than the Legacy Viewer, which offers a
/// teleport from an open IM, closed by the same restriction, or from the
/// People menus, which Aurora keeps as they are).
fn avatar_social_items(ui: &mut Builder, f: &Facts, id: Uuid) {
    let named = !f.name_hidden;
    ui.item_if(
        "user-filled",
        aurora_i18n::tr!("common-view-profile"),
        named,
        CtxAction::Profile(id),
    );
    avatar_navigation(ui, f, id);
    ui.item_if(
        "user-plus",
        aurora_i18n::tr!("common-become-friends"),
        !f.friend && named,
        CtxAction::AddFriend(id),
    );
    contact_set_entries(ui, f, id);
    // RLVa @startim: greyed instead of refused after the click
    // (LLAvatarActions::startIM / startCall refuse both).
    ui.item_if(
        "message-circle-filled",
        aurora_i18n::tr!("ui-context-send-im"),
        !f.im_blocked && named,
        CtxAction::Im(id),
    );
    // Avatar.GiveCard (RLV.CanShowName). Its handler (LLAvatarGiveCard)
    // does nothing while `@shownames` is set, for an exception too: greyed
    // here, where the Legacy Viewer leaves an entry that does nothing.
    ui.item_if(
        "id-filled",
        aurora_i18n::tr!("ui-context-give-my-calling-card"),
        named && !f.names_hidden,
        CtxAction::GiveCallingCard(id),
    );
    // Avatar.EnableCall: enable_avatar_call tests canShowName first
    ui.item_if(
        "phone-filled",
        aurora_i18n::tr!("common-voice-call"),
        f.voice && !f.im_blocked && named,
        CtxAction::Call(id),
    );
    // Avatar.InviteToGroup (RLV.CanShowName)
    ui.item_if(
        "users-plus",
        aurora_i18n::tr!("ui-context-invite-to-group"),
        named,
        CtxAction::InviteToGroup(id),
    );
    ui.item_if(
        "send-filled",
        aurora_i18n::tr!("common-offer-teleport"),
        named,
        CtxAction::OfferTeleport(id),
    );
}

fn avatar_menu(ui: &mut Builder, f: &Facts, id: Uuid, point: Vec3) {
    avatar_social_items(ui, f, id);
    avatar_groups(ui, f, id, None, point);
}

fn attachment_other_menu(ui: &mut Builder, f: &Facts, id: Uuid, attachment: Uuid, point: Vec3) {
    avatar_social_items(ui, f, id);
    avatar_groups(ui, f, id, Some(attachment), point);
}

fn avatar_groups(ui: &mut Builder, f: &Facts, id: Uuid, attachment: Option<Uuid>, point: Vec3) {
    ui.separator();
    ui.item(
        "eye-filled",
        aurora_i18n::tr!("common-look-toward-avatar"),
        CtxAction::LookAtAvatar(id),
    );
    ui.item(
        "zoom-in-filled",
        aurora_i18n::tr!("common-zoom-2"),
        CtxAction::Zoom(point, Some(id)),
    );
    ui.item_if(
        "coin-filled",
        aurora_i18n::tr!("common-pay"),
        !f.pay_blocked,
        CtxAction::PayResident(id),
    );
    ui.separator();
    if let Some(object) = attachment {
        ui.submenu("box", aurora_i18n::tr!("ui-context-clicked-object"), true, |ui| {
            ui.item(
                "info-circle-filled",
                aurora_i18n::tr!("ui-context-object-profile"),
                CtxAction::ObjectProfile(object),
            );
            ui.item(
                "zoom-scan-filled",
                aurora_i18n::tr!("ui-context-inspect-2"),
                CtxAction::Inspect(object),
            );
            ui.item(
                "code",
                aurora_i18n::tr!("ui-context-script-information"),
                CtxAction::ScriptInfo(object),
            );
            ui.item(
                "box",
                aurora_i18n::tr!("ui-context-object-information"),
                CtxAction::ObjectInfo(object),
            );
            ui.separator();
            ui.item(
                "refresh",
                aurora_i18n::tr!("ui-context-refresh-textures"),
                CtxAction::RefreshTextures(object),
            );
            save_as_submenu(ui, object);
        });
    }
    avatar_moderation(ui, f, id);
    avatar_admin(ui, f, id);
    let display = f
        .complexity
        .map(|(c, silhouette)| {
            aurora_i18n::tr!(
                "ui-context-complexity",
                value0 = crate::ui::hud::group_digits(c).to_string(),
                value1 = (if silhouette { " (silhouette)" } else { "" }).to_string()
            )
            .to_string()
        })
        .unwrap_or_else(|| aurora_i18n::tr!("ui-context-display-options").into());
    ui.submenu("gauge-filled", &display, true, |ui| {
        for (mode, icon, label) in super::render_choices() {
            ui.check(icon, label, f.render == mode, true, CtxAction::SetRender(id, mode));
        }
        ui.separator();
        ui.item(
            "photo-filled",
            aurora_i18n::tr!("ui-context-show-textures"),
            CtxAction::ShowAvatarTextures(id),
        );
        ui.item(
            "refresh",
            aurora_i18n::tr!("ui-context-refresh-textures"),
            CtxAction::RefreshAvatarTextures(id),
        );
    });
    ui.submenu(
        "info-circle-filled",
        aurora_i18n::tr!("ui-context-information-options"),
        true,
        |ui| {
            ui.item_if(
                "zoom-scan-filled",
                aurora_i18n::tr!("ui-context-inspect-avatar"),
                f.worn,
                CtxAction::InspectAvatar(id),
            );
            ui.item("code", aurora_i18n::tr!("ui-context-script-information"), CtxAction::ScriptInfo(id));
        },
    );
    reload_avatar_item(ui, id);
    ui.submenu("restore", aurora_i18n::tr!("ui-context-reset-options"), true, |ui| {
        reset_skeleton_items(ui, id);
        ui.item(
            "restore",
            aurora_i18n::tr!("ui-context-reset-mesh-lod-2"),
            CtxAction::ResetMeshLod(id),
        );
    });
    ui.submenu("alert-triangle-filled", aurora_i18n::tr!("ui-context-disturbance"), true, |ui| {
        ui.item(
            "flag-filled",
            aurora_i18n::tr!("common-report"),
            CtxAction::ReportAbuse(ReportTarget::Object(id)),
        );
        // Avatar.Mute: greyed while `@shownames` hides the resident, whose
        // real name the block list would show (enable_object_mute, and
        // LLObjectMute returns before blocking or unblocking,
        // indra/newview/llviewermenu.cpp).
        ui.check(
            "ban",
            aurora_i18n::tr!("common-block"),
            f.blocked,
            !f.name_hidden,
            CtxAction::ToggleBlock(id),
        );
        // Their voice only, the mute of People › Block voice and of the voice
        // row's microphone (LLAvatarActions::toggleMuteVoice and
        // isVoiceMuted, indra/newview/llavataractions.cpp). Greyed for a
        // Linden (canBlock) and, like Ignore, while `@shownames` hides the
        // resident.
        ui.check(
            "microphone-off",
            aurora_i18n::tr!("ui-people-block-voice"),
            f.voice_muted,
            !f.name_hidden && !f.voice_mute_refused,
            CtxAction::ToggleVoiceMute(id),
        );
        ui.separator();
        match attachment {
            // A click on the avatar itself: Firestorm's menu_avatar_other.xml
            // (Object.Derender, derenderObject on the selection's root, the
            // avatar here; indra/newview/llviewermenu.cpp).
            None => derender_items(ui, id, aurora_i18n::tr!("ui-context-derender-temporarily"), true),
            Some(object) => {
                // The wearer of the clicked object: an Aurora addition.
                // Firestorm's menu_attachment_other.xml only derenders the
                // clicked attachment and Alchemy offers no derender there,
                // so on a mesh avatar, where nearly every click lands on
                // something worn, the resident could only be derendered
                // piece by piece, or from the radar (Avatar.Derender of
                // menu_fs_radar.xml, LLAvatarActions::derender,
                // indra/newview/llavataractions.cpp). One submenu deeper
                // than on a bare avatar, and named: a slip must not derender
                // a whole resident where only the clicked piece was meant.
                ui.submenu("user-filled", aurora_i18n::tr!("ui-context-wearer"), true, |ui| {
                    derender_items(ui, id, aurora_i18n::tr!("ui-context-derender-temporarily"), true);
                });
                // Firestorm's rows on a clicked attachment: that object
                // alone, not its wearer (menu_attachment_other.xml,
                // Object.Derender, derenderObject).
                ui.submenu("box", aurora_i18n::tr!("ui-context-clicked-object"), true, |ui| {
                    derender_items(ui, object, aurora_i18n::tr!("ui-context-derender-temporarily"), true);
                });
            }
        }
        ui.check(
            "sparkles-filled",
            aurora_i18n::tr!("common-block-particles"),
            f.particles_blocked,
            true,
            CtxAction::ToggleOwnerParticleFilter(id),
        );
        sound_block_items(ui, f, id);
        particles_submenu(ui, f);
    });
}

/// Admin, while the region keeps our god level: GodKickUser anywhere on the
/// grid (the Legacy Viewer's Kick, and Freeze / Unfreeze at a distance of
/// menu_inspect_avatar_gear.xml and the profile).
fn avatar_admin(ui: &mut Builder, f: &Facts, id: Uuid) {
    use aurora_net::god::{KICK_DEFAULT, KICK_FREEZE, KICK_UNFREEZE};
    if !f.god || id == f.me {
        return;
    }
    ui.submenu("crown-filled", aurora_i18n::tr!("admin-menu"), true, |ui| {
        ui.item("logout", aurora_i18n::tr!("admin-kick-menu"), CtxAction::GodKick(id, KICK_DEFAULT));
        ui.item(
            "snowflake",
            aurora_i18n::tr!("admin-freeze-menu"),
            CtxAction::GodKick(id, KICK_FREEZE),
        );
        ui.item(
            "sun-filled",
            aurora_i18n::tr!("admin-unfreeze-menu"),
            CtxAction::GodKick(id, KICK_UNFREEZE),
        );
    });
}

/// Visible only with the corresponding land/nearby-voice moderation rights.
fn avatar_moderation(ui: &mut Builder, f: &Facts, id: Uuid) {
    let voice = f.voice_volume.and_then(|v| v.moderated);
    if !f.moderation.allowed && !f.moderation.estate && voice.is_none() {
        return;
    }
    ui.submenu("shield-filled", aurora_i18n::tr!("ui-context-moderation-options"), true, |ui| {
        moderation_items(ui, f, id);
        if let Some(muted) = voice {
            ui.check(
                "microphone-off",
                aurora_i18n::tr!("ui-context-voice-mute-for-everyone"),
                muted,
                true,
                CtxAction::ModerateVoice(Some(id), !muted),
            );
            ui.item(
                "microphone-off",
                aurora_i18n::tr!("ui-context-voice-mute-everyone"),
                CtxAction::ModerateVoice(None, true),
            );
            ui.item(
                "microphone-filled",
                aurora_i18n::tr!("ui-context-voice-unmute-everyone"),
                CtxAction::ModerateVoice(None, false),
            );
        }
    });
}

/// Avatar.Freeze / Avatar.Eject, visible only with rights on the avatar's
/// land, then the estate's Avatar.TeleportHome / Avatar.Kick /
/// Avatar.EstateBan, visible to its owner and managers
/// (menu_fs_radar.xml's entries, the estate's from the mildest to the
/// strongest: sent home, out of the estate, kept out).
fn moderation_items(ui: &mut Builder, f: &Facts, id: Uuid) {
    if f.moderation.allowed {
        ui.item("snowflake", aurora_i18n::tr!("ui-context-freeze"), CtxAction::Freeze(id));
        ui.item("player-eject-filled", aurora_i18n::tr!("ui-context-eject"), CtxAction::Eject(id));
    }
    if f.moderation.estate {
        if f.moderation.allowed {
            ui.separator();
        }
        ui.item(
            "home-filled",
            aurora_i18n::tr!("ui-context-estate-teleport-home"),
            CtxAction::EstateTeleportHome(id),
        );
        ui.item("door-exit", aurora_i18n::tr!("ui-context-estate-kick"), CtxAction::EstateKick(id));
        ui.item("ban", aurora_i18n::tr!("ui-context-estate-ban"), CtxAction::EstateBan(id));
    }
}

/// Object.Derender / Object.DerenderPermanent (derenderObject on the
/// selection's root: the linkset, the worn object or the avatar), enabled
/// like the Legacy Viewer's (Object.EnableDerender: always without RLVa).
fn derender_items(ui: &mut Builder, id: Uuid, temporary: &str, enabled: bool) {
    ui.item_if("eye-off", temporary, enabled, CtxAction::Derender { id, permanent: false });
    ui.item_if(
        "eye-closed",
        aurora_i18n::tr!("ui-context-derender-blacklist"),
        enabled,
        CtxAction::Derender { id, permanent: true },
    );
}

/// "Save as" (Export Menu) on the prim `id`: Collada, OBJ and glTF open the
/// export window, which shows what the rights let through
/// (Object.EnableExport only asks for a selection). Backup waits for its
/// own task.
fn save_as_submenu(ui: &mut Builder, id: Uuid) {
    use crate::build::export::Format;
    ui.submenu("device-floppy-filled", aurora_i18n::tr!("common-save-as"), true, |ui| {
        ui.todo("device-floppy-filled", aurora_i18n::tr!("ui-context-save-backup"));
        ui.item(
            "box",
            aurora_i18n::tr!("ui-context-save-collada"),
            CtxAction::SaveAs(id, Format::Collada),
        );
        ui.item("box", aurora_i18n::tr!("ui-context-save-obj"), CtxAction::SaveAs(id, Format::Obj));
        ui.item("box", aurora_i18n::tr!("ui-context-save-gltf"), CtxAction::SaveAs(id, Format::Gltf));
    });
}

/// menu_avatar_self.xml
fn self_menu(ui: &mut Builder, f: &Facts, id: Uuid) {
    sit_stand(ui, f);
    take_off_submenu(ui, f);
    appearance_submenu(ui, f);
    reload_avatar_item(ui, id);
    community_submenu(ui, id);
    // not in Firestorm's menu: kept from Aurora's (fly is in menu_attachment_self.xml)
    ui.item_if(
        if f.flying {
            "plane-arrival-filled"
        } else {
            "plane-departure-filled"
        },
        if f.flying {
            aurora_i18n::tr!("ui-context-land")
        } else {
            aurora_i18n::tr!("common-fly")
        },
        // as the worn objects' entry: landing is never refused
        f.flying || !f.fly_blocked,
        CtxAction::ToggleFly,
    );
    ui.item("camera-filled", aurora_i18n::tr!("ui-context-reset-camera"), CtxAction::ResetCamera);
    ui.item("code", aurora_i18n::tr!("ui-context-script-information"), CtxAction::ScriptInfo(id));
    ui.item(
        "photo-filled",
        aurora_i18n::tr!("ui-context-show-textures"),
        CtxAction::ShowAvatarTextures(id),
    );
    ui.item(
        "refresh",
        aurora_i18n::tr!("ui-context-refresh-textures"),
        CtxAction::RefreshAvatarTextures(id),
    );
}

/// "Sit" (on the ground, Self.SitDown) and "Stand up"; greyed too when RLVa
/// would refuse them (enable_sitdown_self / enable_standup_self).
fn sit_stand(ui: &mut Builder, f: &Facts) {
    ui.item_if(
        "armchair",
        aurora_i18n::tr!("status-sit"),
        !f.seated && !f.ground_sit_blocked,
        CtxAction::SitGround,
    );
    ui.item_if(
        "man-filled",
        aurora_i18n::tr!("common-stand-up"),
        f.seated && !f.stand_blocked,
        CtxAction::StandUp,
    );
}

fn take_off_submenu(ui: &mut Builder, f: &Facts) {
    ui.submenu("shirt-filled", aurora_i18n::tr!("common-remove"), true, |ui| {
        ui.submenu(
            "shirt-filled",
            aurora_i18n::tr!("common-clothing"),
            !f.removable_clothing.is_empty(),
            |ui| {
                for kind in 4u8..=16 {
                    if let Some(label) = crate::world::appearance::wearables().get(usize::from(kind)) {
                        ui.item_if(
                            "shirt-filled",
                            label,
                            f.removable_clothing.contains(&kind),
                            CtxAction::TakeOffClothing(kind),
                        );
                    }
                }
            },
        );
        for (hud, icon, label) in [
            (true, "device-desktop-filled", aurora_i18n::tr!("scene-menu-huds")),
            (false, "paperclip", aurora_i18n::tr!("common-detach")),
        ] {
            let points: Vec<_> = f.attach_points.iter().filter(|p| (p.group == 9) == hud).collect();
            ui.submenu(icon, label, points.iter().any(|p| f.removable_points.contains(&p.id)), |ui| {
                for point in &points {
                    ui.item_if(
                        icon,
                        &point.label,
                        f.removable_points.contains(&point.id),
                        CtxAction::DetachAt(point.id),
                    );
                }
            });
        }
        ui.item_if(
            "circle-x-filled",
            aurora_i18n::tr!("ui-context-detach-all"),
            !f.removable_points.is_empty(),
            CtxAction::DetachAll,
        );
    });
}

fn appearance_submenu(ui: &mut Builder, f: &Facts) {
    // LLEditEnableCustomizeAvatar (llviewermenu.cpp): the outfit entries
    // are greyed while RLVa keeps the avatar seated (RlvActions::canStand)
    let customize = !(f.seated && f.stand_blocked);
    ui.submenu("man-filled", aurora_i18n::tr!("common-appearance"), true, |ui| {
        ui.item_if(
            "shirt-filled",
            aurora_i18n::tr!("common-current-outfit"),
            customize,
            CtxAction::OpenAppearance { tab: 2, editing: false },
        );
        ui.item_if(
            "hanger-2-filled",
            aurora_i18n::tr!("ui-context-change-outfit"),
            customize,
            CtxAction::OpenAppearance { tab: 0, editing: false },
        );
        ui.item_if(
            "man-filled",
            aurora_i18n::tr!("ui-context-edit-shape"),
            f.worn_shape.is_some(),
            CtxAction::EditWorn(f.worn_shape.unwrap_or_default()),
        );
        // The whole avatar, in the place of the shape-only "Export shape
        // XML" it replaces (human choice, 2026-11-25): a shape creator took
        // that one for the whole appearance, and the whole file holds the
        // shape too; the shape editor's Export XML button still writes the
        // shape alone. The Legacy Viewer's "Dump XML" of this menu
        // (LLVOAvatar::dumpArchetypeXML, menu_pie_avatar_self.xml) shows
        // only with the DebugAvatarAppearanceMessage setting; Aurora always
        // shows its entry.
        ui.item_if(
            "file-export",
            aurora_i18n::tr!("appearance-xml-export-mine"),
            f.appearance_xml_export,
            CtxAction::ExportAppearanceXml,
        );
        ui.item_if(
            "pencil-filled",
            aurora_i18n::tr!("ui-context-edit-outfit"),
            customize,
            CtxAction::OpenAppearance { tab: 2, editing: true },
        );
        ui.item_if(
            "arrows-vertical",
            aurora_i18n::tr!("ui-context-hover-height"),
            f.hover_height,
            CtxAction::HoverHeight,
        );
        ui.separator();
        reset_skeleton_items(ui, f.me);
        ui.item(
            "restore",
            aurora_i18n::tr!("ui-context-reset-mesh-lod"),
            CtxAction::ResetMeshLod(f.me),
        );
        // Avatar › Avatar Health › "Force Appearance Update (Rebake)" in
        // Firestorm's menu bar, next to the resets here (Ctrl+Alt+R)
        ui.item("reload", aurora_i18n::tr!("ui-context-rebake"), CtxAction::Rebake);
    });
}

/// "Add to contact set" (Avatar.AddToContactSet): the sets of
/// FSFloaterAddToContactSet's list in a submenu, then its "+"
/// (AddNewContactSet), as `contact_set_submenu` of the lists
/// (fsfloateraddtocontactset.cpp, originally under the Boost Software
/// License: see NOTICE.md).
fn contact_set_entries(ui: &mut Builder, f: &Facts, id: Uuid) {
    // Avatar.AddToContactSet: RLV.CanShowName. Its handler
    // (FSAddToContactSet) opens nothing while `@shownames` is set, for an
    // exception too: greyed here.
    ui.submenu(
        "users-group",
        aurora_i18n::tr!("ui-context-add-to-contact-set"),
        !f.name_hidden && !f.names_hidden,
        |ui| {
            if f.contact_sets.is_empty() {
                ui.disabled("users-group", aurora_i18n::tr!("ui-contacts-no-contact-sets"));
            }
            for set in &f.contact_sets {
                let add = crate::ui::contacts::SetEdit::Add {
                    set: set.clone(),
                    ids: vec![id],
                };
                ui.item("users-group", set, CtxAction::ContactSet(add));
            }
            ui.separator();
            ui.item(
                "plus",
                aurora_i18n::tr!("ui-context-new-contact-set"),
                CtxAction::NewContactSet(vec![id]),
            );
        },
    );
}

/// "Reload avatar" (`app/avatar_reload.rs`), ours or another's: not in the
/// Legacy Viewer's menus, which spread its steps over several entries.
fn reload_avatar_item(ui: &mut Builder, avatar: Uuid) {
    ui.item(
        "refresh-dot",
        aurora_i18n::tr!("ui-context-reload-avatar"),
        CtxAction::ReloadAvatar(avatar),
    );
}

/// Avatar.ResetSkeleton / Avatar.ResetSkeletonAndAnimations: enabled for
/// any avatar (LLAvatarEnableResetSkeleton), ours included.
fn reset_skeleton_items(ui: &mut Builder, avatar: Uuid) {
    ui.item(
        "bone-filled",
        aurora_i18n::tr!("ui-context-reset-skeleton"),
        CtxAction::ResetSkeleton { avatar, animations: false },
    );
    ui.item(
        "run",
        aurora_i18n::tr!("ui-context-reset-skeleton-and-animations"),
        CtxAction::ResetSkeleton { avatar, animations: true },
    );
}

fn community_submenu(ui: &mut Builder, me: Uuid) {
    ui.submenu("users-group", aurora_i18n::tr!("ui-context-community"), true, |ui| {
        ui.item("users", aurora_i18n::tr!("common-friends"), CtxAction::OpenPeople(1));
        ui.item("users-group", aurora_i18n::tr!("common-groups"), CtxAction::OpenPeople(2));
        ui.item("user-filled", aurora_i18n::tr!("common-profile"), CtxAction::Profile(me));
        ui.item("id-filled", aurora_i18n::tr!("ui-context-display-name"), CtxAction::DisplayName);
    });
}

/// menu_land.xml
fn land_menu(ui: &mut Builder, f: &Facts, point: Vec3) {
    ui.item(
        "info-circle-filled",
        aurora_i18n::tr!("common-about-land"),
        CtxAction::AboutLand(point),
    );
    // LLLandSit::handleEvent / near_sit_down_point.
    ui.item_if(
        "armchair",
        aurora_i18n::tr!("ui-context-sit-here"),
        !f.seated && !f.flying && !f.ground_sit_blocked,
        CtxAction::SitAt(point),
    );
    if f.seated {
        ui.item_if(
            "man-filled",
            aurora_i18n::tr!("common-stand-up"),
            !f.stand_blocked,
            CtxAction::StandUp,
        );
    }
    ui.item("zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), CtxAction::Zoom(point, None));
    ui.separator();
    // Firestorm greys it out when the parcel is not for sale to us; the
    // menu does not know the parcel before it is selected, so the window
    // says why instead (and a notice for a pass)
    ui.item(
        "shopping-cart-filled",
        aurora_i18n::tr!("ui-context-buy-this-land"),
        CtxAction::BuyLand(point),
    );
    ui.item(
        "ticket-filled",
        aurora_i18n::tr!("ui-context-buy-access"),
        CtxAction::BuyPass(point),
    );
    ui.separator();
    ui.item_if("box", aurora_i18n::tr!("common-build"), !f.build_blocked, CtxAction::Build);
    ui.item("mountain-filled", aurora_i18n::tr!("ui-context-edit-land"), CtxAction::EditTerrain);
    ui.check(
        "border-all",
        aurora_i18n::tr!("common-show-boundaries"),
        f.property_lines,
        true,
        CtxAction::SetPropertyLines(!f.property_lines),
    );
    ui.separator();
    particles_submenu(ui, f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_pay_menu_entry_is_disabled_under_rlva_pay() {
        let id = Uuid::from_u128(77);
        let target = Target::Avatar {
            id,
            own: false,
            attachment: None,
        };
        let mut facts = Facts {
            pay_blocked: true,
            ..Default::default()
        };
        facts.voice = false;
        let entries = rows(world_menu(&target, &facts, Vec3::ZERO));
        let pay = entries
            .iter()
            .find(|entry| entry.label == aurora_i18n::tr!("common-pay"))
            .expect("Pay entry");
        assert!(!pay.enabled);
    }

    #[test]
    fn object_edit_entry_follows_edit_permission() {
        for can_edit in [false, true] {
            let mut facts = Facts::default();
            facts.object.edit = can_edit;

            let entries = world_menu(&object_target(), &facts, Vec3::ZERO);
            let edit = entries
                .iter()
                .find(|entry| matches!(&entry.kind, Kind::Action(CtxAction::Edit(_))))
                .expect("object Edit menu entry");

            assert_eq!(edit.enabled, can_edit);
        }
    }

    fn particle_source(object: u128, owner: u128, name: &str, clicked: bool) -> super::super::ParticleMenuSource {
        super::super::ParticleMenuSource {
            object: Uuid::from_u128(object),
            owner: Uuid::from_u128(owner),
            name: name.into(),
            clicked,
            object_blocked: false,
            owner_blocked: false,
        }
    }

    #[test]
    fn particles_show_primary_controls_and_distinct_named_intersected_emitters() {
        for target in [
            object_target(),
            Target::Ground,
            Target::Attachment {
                key: ObjKey { region: 1, local_id: 42 },
            },
            Target::Avatar {
                id: Uuid::from_u128(4),
                own: false,
                attachment: None,
            },
        ] {
            let mut facts = Facts {
                particle_sources: vec![
                    particle_source(1, 10, "Clicked emitter", true),
                    particle_source(2, 20, "Smoke", false),
                    particle_source(3, 30, "Sparkles", false),
                ],
                ..Default::default()
            };
            facts.particle_sources[1].object_blocked = true;
            facts.particle_sources[2].owner_blocked = true;
            let entries = rows(world_menu(&target, &facts, Vec3::ZERO));
            assert!(
                !entries
                    .iter()
                    .any(|e| e.label == aurora_i18n::tr!("ui-context-ignore-particle-owner"))
            );
            let menu = entries
                .iter()
                .find(|e| e.label == aurora_i18n::tr!("scene-particles-menu"))
                .expect("Particles");
            let Kind::Submenu(children) = &menu.kind else { panic!("submenu") };
            assert!(
                matches!(children[0].kind, Kind::Action(CtxAction::SetParticleBlock { id, owner: false, blocked: true }) if id == Uuid::from_u128(1))
            );
            assert!(
                matches!(children[1].kind, Kind::Action(CtxAction::SetParticleBlock { id, owner: true, blocked: true }) if id == Uuid::from_u128(10))
            );
            for (name, object, owner) in [("Smoke", 2, 20), ("Sparkles", 3, 30)] {
                let entry = children.iter().find(|e| e.label == name).expect("named emitter");
                let Kind::Submenu(actions) = &entry.kind else {
                    panic!("source submenu")
                };
                assert_eq!(actions.len(), 2);
                assert!(
                    matches!(actions[0].kind, Kind::Action(CtxAction::SetParticleBlock { id, owner: false, .. }) if id == Uuid::from_u128(object))
                );
                assert!(
                    matches!(actions[1].kind, Kind::Action(CtxAction::SetParticleBlock { id, owner: true, .. }) if id == Uuid::from_u128(owner))
                );
                assert_eq!(actions[0].checked, Some(object == 2));
                assert_eq!(actions[1].checked, Some(object == 3));
            }
        }
        assert!(
            !rows(world_menu(&object_target(), &Facts::default(), Vec3::ZERO))
                .iter()
                .any(|e| e.label == aurora_i18n::tr!("scene-particles-menu"))
        );
    }

    #[test]
    fn save_back_to_object_contents_follows_edit_linked_parts_in_the_object_submenu() {
        for enabled in [false, true] {
            let mut facts = Facts::default();
            facts.object.id = ID;
            facts.object.save_to_contents = enabled;
            let menu = world_menu(&object_target(), &facts, Vec3::ZERO);
            let object = menu
                .into_iter()
                .find(|e| e.label == aurora_i18n::tr!("common-object"))
                .expect("Object submenu");
            let Kind::Submenu(children) = object.kind else { panic!("submenu") };
            let at = children
                .iter()
                .position(|e| matches!(e.kind, Kind::Action(CtxAction::EditLinkedParts(_))))
                .expect("Edit linked parts");
            let save = &children[at + 1];
            assert!(matches!(save.kind, Kind::Action(CtxAction::SaveToObjectContents)));
            assert_eq!(save.label, aurora_i18n::tr!("ui-bars-save-to-object-contents"));
            assert_eq!(save.enabled, enabled);
        }
    }

    #[test]
    fn particles_over_sky_show_only_the_particle_menu() {
        let facts = Facts {
            particle_sources: vec![particle_source(1, 10, "Smoke", false)],
            particle_only: true,
            ..Default::default()
        };
        let entries = world_menu(&Target::Ground, &facts, Vec3::ZERO);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].label, aurora_i18n::tr!("scene-particles-menu"));
    }

    #[test]
    fn derender_is_grouped_in_disturbance_and_keeps_the_clicked_target() {
        let avatar = Uuid::from_u128(7);
        let object = Uuid::from_u128(8);
        let key = ObjKey { region: 1, local_id: 42 };
        let mut facts = Facts::default();
        facts.object.id = object;
        for target in [
            Target::Object {
                key,
                full_id: object,
                offset: Vec3::ZERO,
            },
            Target::Attachment { key },
            Target::Avatar {
                id: avatar,
                own: false,
                attachment: None,
            },
            Target::Avatar {
                id: avatar,
                own: false,
                attachment: Some(object),
            },
        ] {
            let menu = world_menu(&target, &facts, Vec3::ZERO);
            assert!(!menu.iter().any(|e| matches!(e.kind, Kind::Action(CtxAction::Derender { .. }))));
            let disturbance = menu
                .into_iter()
                .find(|e| e.label == aurora_i18n::tr!("ui-context-disturbance"))
                .expect("disturbance");
            let Kind::Submenu(children) = disturbance.kind else {
                panic!("submenu")
            };
            let derenders = |entries: &[Entry]| -> Vec<(Uuid, bool)> {
                entries
                    .iter()
                    .filter_map(|e| match e.kind {
                        Kind::Action(CtxAction::Derender { id, permanent }) => Some((id, permanent)),
                        _ => None,
                    })
                    .collect()
            };
            // the two submenus of a resident's worn object, in the group's
            // order: (label, the two rows' target)
            let submenus: Vec<(&str, Vec<(Uuid, bool)>)> = children
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Submenu(rows) if !derenders(rows).is_empty() => {
                        assert_eq!(rows.len(), 2, "{}", e.label);
                        Some((e.label.as_str(), derenders(rows)))
                    }
                    _ => None,
                })
                .collect();
            if matches!(target, Target::Avatar { attachment: Some(_), .. }) {
                // no row of the group itself: a slip must derender neither
                // the resident nor the object. "Avatar" is the wearer,
                // "Clicked object" that object alone.
                assert_eq!(derenders(&children), [], "{target:?}");
                let (wearer, clicked) = (aurora_i18n::tr!("ui-context-wearer"), aurora_i18n::tr!("ui-context-clicked-object"));
                assert_eq!(
                    submenus,
                    [
                        (wearer, vec![(avatar, false), (avatar, true)]),
                        (clicked, vec![(object, false), (object, true)]),
                    ]
                );
            } else {
                // the group's own rows: the avatar or the object clicked
                let direct = if matches!(target, Target::Avatar { .. }) { avatar } else { object };
                assert_eq!(derenders(&children), [(direct, false), (direct, true)], "{target:?}");
                assert!(submenus.is_empty(), "{target:?}");
            }
        }
    }

    /// The customisable menu names a row by its parent and its action
    /// (ui/context/customize.rs): the wearer's rows and the clicked
    /// object's, both `Derender`, sit under different submenus, each with
    /// its own icon, so a customised menu tells the four apart.
    #[test]
    fn wearer_and_clicked_object_derender_rows_keep_distinct_menu_ids() {
        use super::super::customize::Catalog;
        let (avatar, object) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let ids = |attachment: Option<Uuid>| -> Vec<(String, String)> {
            let target = Target::Avatar {
                id: avatar,
                own: false,
                attachment,
            };
            let catalog = Catalog::new(&world_menu(&target, &Facts::default(), Vec3::ZERO));
            let derender = [
                aurora_i18n::tr!("ui-context-derender-temporarily"),
                aurora_i18n::tr!("ui-context-derender-blacklist"),
            ];
            catalog
                .entries
                .iter()
                .filter(|e| derender.iter().any(|label| e.label == *label))
                .map(|e| (e.id.clone(), e.label.clone()))
                .collect()
        };
        let bare = ids(None);
        let worn = ids(Some(object));
        assert_eq!(bare.len(), 2);
        assert_eq!(worn.len(), 4);
        let unique: std::collections::BTreeSet<&String> = worn.iter().map(|(id, _)| id).collect();
        assert_eq!(unique.len(), 4, "{worn:?}");
        // one submenu deeper than the bare avatar's rows
        for row in &bare {
            assert!(!worn.contains(row), "{row:?} in {worn:?}");
        }
    }

    #[test]
    fn reload_avatar_is_offered_on_ourselves_and_on_others() {
        let id = Uuid::from_u128(7);
        for own in [true, false] {
            for attachment in [None, Some(ID)] {
                let target = Target::Avatar { id, own, attachment };
                let entries = world_menu(&target, &Facts::default(), Vec3::ZERO);
                assert!(
                    entries
                        .iter()
                        .any(|e| matches!(e.kind, Kind::Action(CtxAction::ReloadAvatar(a)) if a == id)),
                    "a top-level row, own {own}, attachment {attachment:?}"
                );
            }
        }
    }

    #[test]
    fn the_estate_entries_follow_the_estate_right_alone() {
        let id = Uuid::from_u128(7);
        let target = Target::Avatar {
            id,
            own: false,
            attachment: None,
        };
        for (land, estate) in [(false, true), (true, true), (true, false)] {
            let mut facts = Facts::default();
            facts.moderation.allowed = land;
            facts.moderation.estate = estate;
            let group = world_menu(&target, &facts, Vec3::ZERO)
                .into_iter()
                .find(|e| e.label == aurora_i18n::tr!("ui-context-moderation-options"));
            let actions = rows(group.into_iter().collect());
            let has = |want: fn(&CtxAction) -> bool| actions.iter().any(|e| matches!(&e.kind, Kind::Action(a) if want(a)));
            assert_eq!(has(|a| matches!(a, CtxAction::Freeze(_))), land);
            assert_eq!(has(|a| matches!(a, CtxAction::EstateKick(_))), estate);
            assert_eq!(has(|a| matches!(a, CtxAction::EstateTeleportHome(_))), estate);
            assert_eq!(has(|a| matches!(a, CtxAction::EstateBan(_))), estate);
        }
    }

    #[test]
    fn a_god_kicks_freezes_and_unfreezes_others_from_the_admin_group() {
        use aurora_net::god::{KICK_DEFAULT, KICK_FREEZE, KICK_UNFREEZE};
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(7));
        let admin = |id: Uuid, god: bool| {
            let facts = Facts {
                me,
                god,
                ..Facts::default()
            };
            let target = Target::Avatar {
                id,
                own: id == me,
                attachment: None,
            };
            world_menu(&target, &facts, Vec3::ZERO)
                .into_iter()
                .find(|e| e.label == aurora_i18n::tr!("admin-menu"))
        };
        assert!(admin(other, false).is_none());
        assert!(admin(me, true).is_none(), "not on ourselves");
        let flags: Vec<u32> = rows(admin(other, true).into_iter().collect())
            .iter()
            .filter_map(|e| match e.kind {
                Kind::Action(CtxAction::GodKick(who, flags)) if who == other => Some(flags),
                _ => None,
            })
            .collect();
        assert_eq!(flags, [KICK_DEFAULT, KICK_FREEZE, KICK_UNFREEZE]);
    }

    #[test]
    fn avatar_moderation_group_tracks_land_and_voice_rights_independently() {
        let id = Uuid::from_u128(7);
        let target = Target::Avatar {
            id,
            own: false,
            attachment: None,
        };
        for land in [false, true] {
            for voice in [None, Some(false), Some(true)] {
                let mut facts = Facts::default();
                facts.moderation.allowed = land;
                facts.voice_volume = Some(crate::ui::menu::VoiceVolume {
                    volume: 0.5,
                    muted: false,
                    can_mute: true,
                    moderated: voice,
                });
                let menu = world_menu(&target, &facts, Vec3::ZERO);
                let group = menu
                    .into_iter()
                    .find(|e| e.label == aurora_i18n::tr!("ui-context-moderation-options"));
                assert_eq!(group.is_some(), land || voice.is_some());
                let actions = rows(group.into_iter().collect());
                assert_eq!(
                    actions
                        .iter()
                        .any(|e| matches!(e.kind, Kind::Action(CtxAction::Freeze(who)) if who == id)),
                    land
                );
                assert_eq!(
                    actions
                        .iter()
                        .any(|e| matches!(e.kind, Kind::Action(CtxAction::Eject(who)) if who == id)),
                    land
                );
                let commands: Vec<_> = actions
                    .iter()
                    .filter_map(|e| {
                        if let Kind::Action(CtxAction::ModerateVoice(who, muted)) = e.kind {
                            Some((who, muted))
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(
                    commands,
                    voice
                        .map(|muted| vec![(Some(id), !muted), (None, true), (None, false)])
                        .unwrap_or_default()
                );
            }
        }
    }

    #[test]
    fn avatar_navigation_addresses_the_wearer_and_keeps_stop_available() {
        let id = Uuid::from_u128(7);
        for attachment in [None, Some(Uuid::from_u128(8))] {
            let target = Target::Avatar {
                id,
                own: false,
                attachment,
            };
            let mut facts = Facts {
                avatar_travel: true,
                ..Default::default()
            };
            let entries = world_menu(&target, &facts, Vec3::ZERO);
            assert!(
                entries
                    .iter()
                    .any(|e| e.enabled && matches!(e.kind, Kind::Action(CtxAction::GoToAvatar(who)) if who == id))
            );
            assert!(
                entries
                    .iter()
                    .any(|e| e.enabled && matches!(e.kind, Kind::Action(CtxAction::FollowAvatar(who)) if who == id))
            );
            facts.avatar_travel = false;
            facts.following = true;
            let entries = world_menu(&target, &facts, Vec3::ZERO);
            assert!(
                entries
                    .iter()
                    .any(|e| e.enabled && matches!(e.kind, Kind::Action(CtxAction::StopFollowing)))
            );
            assert!(
                entries
                    .iter()
                    .any(|e| !e.enabled && matches!(e.kind, Kind::Action(CtxAction::GoToAvatar(_))))
            );
        }
    }

    #[test]
    fn hud_move_lock_menu_is_checked_reversible_and_available_without_modify_permission() {
        let key = ObjKey { region: 1, local_id: 2 };
        let mut facts = Facts::default();
        facts.object.local_hud_scale = Some(1.0);
        for locked in [false, true] {
            facts.object.hud_move_locked = locked;
            let entries = world_menu(&Target::Attachment { key }, &facts, Vec3::ZERO);
            let entry = entries
                .iter()
                .find(|entry| matches!(entry.kind, Kind::Action(CtxAction::SetHudMoveLock(..))))
                .unwrap();
            assert!(entry.enabled);
            assert_eq!(entry.checked, Some(locked));
            assert!(matches!(entry.kind, Kind::Action(CtxAction::SetHudMoveLock(k, value)) if k == key && value != locked));
        }
        facts.object.local_hud_scale = None;
        assert!(
            !world_menu(&Target::Attachment { key }, &facts, Vec3::ZERO)
                .iter()
                .any(|entry| matches!(entry.kind, Kind::Action(CtxAction::SetHudMoveLock(..))))
        );
    }

    /// Labels of a menu, `-` for a separator, `>` after a submenu.
    fn labels(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match &e.kind {
                Kind::Separator => "-".to_string(),
                Kind::Submenu(_) => format!("{}>", e.label),
                _ => e.label.clone(),
            })
            .collect()
    }

    fn tr(keys: &[&'static str]) -> Vec<String> {
        keys.iter()
            .map(|k| match *k {
                "-" => "-".to_string(),
                k if k.ends_with('>') => format!("{}>", aurora_i18n::text(k.trim_end_matches('>'))),
                k => aurora_i18n::text(k).to_string(),
            })
            .collect()
    }

    #[test]
    fn avatar_and_attachment_menus_group_technical_actions_below_social_actions() {
        for attachment in [None, Some(Uuid::from_u128(8))] {
            let target = Target::Avatar {
                id: Uuid::from_u128(7),
                own: false,
                attachment,
            };
            let f = Facts::default();
            let mut expected = tr(&[
                "common-view-profile",
                "ui-context-go-to-avatar",
                "common-follow",
                "common-become-friends",
                "ui-context-add-to-contact-set>",
                "ui-context-send-im",
                "ui-context-give-my-calling-card",
                "common-voice-call",
                "ui-context-invite-to-group",
                "common-offer-teleport",
                "-",
                "common-look-toward-avatar",
                "common-zoom-2",
                "common-pay",
                "-",
            ]);
            if attachment.is_some() {
                expected.extend(tr(&["ui-context-clicked-object>"]));
            }
            expected.extend(tr(&[
                "ui-context-display-options>",
                "ui-context-information-options>",
                "ui-context-reload-avatar",
                "ui-context-reset-options>",
                "ui-context-disturbance>",
            ]));
            assert_eq!(labels(&world_menu(&target, &f, Vec3::ZERO)), expected);
            let all = rows(world_menu(&target, &f, Vec3::ZERO));
            assert!(
                all.iter()
                    .any(|e| matches!(e.kind, Kind::Action(CtxAction::Zoom(_, Some(id))) if id == Uuid::from_u128(7))),
                "zoom follows the wearer from either avatar menu"
            );
            for mode in [0, 1, 2] {
                assert!(
                    all.iter()
                        .any(|e| matches!(e.kind, Kind::Action(CtxAction::SetRender(_, m)) if m == mode))
                );
            }
        }
    }

    #[test]
    fn inspect_and_derender_act_on_the_avatar_or_on_the_worn_object() {
        let find = |entries: Vec<Entry>, key: &'static str, permanent: bool| {
            rows(entries)
                .into_iter()
                .find(|e| {
                    e.label == aurora_i18n::text(key)
                        && match &e.kind {
                            Kind::Action(CtxAction::Derender { permanent: p, .. }) => *p == permanent,
                            _ => true,
                        }
                })
                .expect("entry")
        };
        let (avatar, worn) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let on_avatar = Target::Avatar {
            id: avatar,
            own: false,
            attachment: None,
        };
        // "Inspect" lists what the avatar wears: greyed when it wears nothing in view
        let inspect = |f: &Facts| find(world_menu(&on_avatar, f, Vec3::ZERO), "ui-context-inspect-avatar", false);
        assert!(!inspect(&Facts::default()).enabled);
        let wearing = Facts {
            worn: true,
            ..Facts::default()
        };
        assert!(matches!(inspect(&wearing).kind, Kind::Action(CtxAction::InspectAvatar(id)) if id == avatar));
        // the two derender entries, always enabled (Object.Derender)
        for (key, permanent) in [("ui-context-derender-temporarily", false), ("ui-context-derender-blacklist", true)] {
            let e = find(world_menu(&on_avatar, &wearing, Vec3::ZERO), key, permanent);
            assert!(e.enabled);
            assert!(matches!(e.kind, Kind::Action(CtxAction::Derender { id, permanent: p }) if id == avatar && p == permanent));
            // on a worn object: the wearer under "Avatar", always enabled,
            // and under "Clicked object" that object alone
            let on_worn = Target::Avatar {
                id: avatar,
                own: false,
                attachment: Some(worn),
            };
            let targets: Vec<(Uuid, bool)> = rows(world_menu(&on_worn, &wearing, Vec3::ZERO))
                .into_iter()
                .filter(|e| e.label == aurora_i18n::text(key))
                .filter_map(|e| match e.kind {
                    Kind::Action(CtxAction::Derender { id, permanent: p }) if p == permanent => Some((id, e.enabled)),
                    _ => None,
                })
                .collect();
            assert_eq!(targets.len(), 2);
            assert!(targets.contains(&(avatar, true)));
            assert!(targets.contains(&(worn, true)));
        }
        // our own worn object: greyed until its prim is known
        let key = ObjKey { region: 1, local_id: 3 };
        let ours = find(
            world_menu(&Target::Attachment { key }, &Facts::default(), Vec3::ZERO),
            "ui-context-derender-temporarily",
            false,
        );
        assert!(!ours.enabled);
    }

    #[test]
    fn worn_shape_edit_is_available_from_our_avatar_and_attachment_menus() {
        let item = Uuid::from_u128(42);
        let facts = Facts {
            worn_shape: Some(item),
            ..Default::default()
        };
        for target in [
            Target::Avatar {
                id: facts.me,
                own: true,
                attachment: None,
            },
            Target::Attachment {
                key: ObjKey { region: 1, local_id: 2 },
            },
        ] {
            let find = |facts: &Facts| {
                world_menu(&target, facts, Vec3::ZERO)
                    .into_iter()
                    .find_map(|entry| {
                        let Kind::Submenu(entries) = entry.kind else { return None };
                        entries
                            .into_iter()
                            .find(|entry| entry.label == aurora_i18n::tr!("ui-context-edit-shape"))
                    })
                    .expect("shape action")
            };
            let entry = find(&facts);
            assert!(entry.enabled);
            assert!(matches!(entry.kind, Kind::Action(CtxAction::EditWorn(id)) if id == item));
            assert!(!find(&Facts::default()).enabled);
        }
    }

    #[test]
    fn our_whole_appearance_exports_to_xml_after_edit_shape_and_only_from_our_menu() {
        let mine = aurora_i18n::tr!("appearance-xml-export-mine");
        let submenu = |own: bool, facts: &Facts| {
            let target = Target::Avatar {
                id: Uuid::nil(),
                own,
                attachment: None,
            };
            world_menu(&target, facts, Vec3::ZERO)
                .into_iter()
                .filter_map(|entry| match entry.kind {
                    Kind::Submenu(entries) => Some(entries),
                    _ => None,
                })
                .find(|entries| entries.iter().any(|entry| entry.label == mine))
        };
        let ready = Facts {
            worn_shape: Some(Uuid::from_u128(43)),
            appearance_xml_export: true,
            ..Default::default()
        };
        let entries = submenu(true, &ready).expect("our Appearance submenu");
        let at = entries
            .iter()
            .position(|entry| entry.label == mine)
            .expect("whole appearance export");
        assert!(
            matches!(entries[at - 1].kind, Kind::Action(CtxAction::EditWorn(_))),
            "right after Edit shape, in the place of the shape-only export"
        );
        assert!(entries[at].enabled);
        assert!(matches!(entries[at].kind, Kind::Action(CtxAction::ExportAppearanceXml)));
        let entries = submenu(true, &Facts::default()).expect("our Appearance submenu");
        let entry = entries.iter().find(|entry| entry.label == mine).expect("whole appearance export");
        assert!(!entry.enabled, "appearance not ready, or an export or outfit change runs");
        assert!(submenu(false, &ready).is_none(), "never on another avatar");
    }

    #[test]
    fn our_attachment_keeps_legacy_actions_with_derender_grouped_in_disturbance() {
        // menu_attachment_self.xml, without the entries it hides
        let key = ObjKey { region: 1, local_id: 42 };
        let f = Facts::default();
        let got = labels(&world_menu(&Target::Attachment { key }, &f, Vec3::ZERO));
        let expected = tr(&[
            "ui-context-touch",
            "ui-context-show-in-inventory",
            "common-edit",
            "ui-context-edit-pbr-material",
            "common-detach",
            // ours: Detach and Delete, in no Legacy menu
            "ui-inventory-dialogs-detach-and-delete",
            "common-save-as>",
            "-",
            "status-sit",
            "common-stand-up",
            "common-appearance>",
            "common-remove>",
            "-",
            "ui-context-sit-stand",
            "extra-fly-land-8",
            "ui-context-stop-animations",
            "-",
            "ui-context-community>",
            "ui-context-object-profile",
            "ui-context-inspect-2",
            "ui-context-script-information",
            "ui-context-object-information",
            // ours: the script actions of Build › Scripts
            "common-scripts>",
            "ui-context-disturbance>",
            "ui-context-show-textures",
            "ui-context-refresh-textures",
            "-",
            "ui-context-drop",
        ]);
        assert_eq!(got, expected);
        // sitting: "Fly / Land" is greyed (enable_fly_land)
        let fly = |f: &Facts| {
            world_menu(&Target::Attachment { key }, f, Vec3::ZERO)
                .into_iter()
                .find(|e| e.label == aurora_i18n::tr!("extra-fly-land-8"))
                .is_some_and(|e| e.enabled)
        };
        assert!(fly(&f));
        assert!(!fly(&Facts {
            seated: true,
            ..Facts::default()
        }));
    }

    const ID: Uuid = Uuid::from_u128(9);

    fn object_target() -> Target {
        Target::Object {
            key: ObjKey { region: 1, local_id: 42 },
            full_id: ID,
            offset: Vec3::ZERO,
        }
    }

    /// Every row of a menu with its submenus, depth first.
    pub(super) fn rows(entries: Vec<Entry>) -> Vec<Entry> {
        let mut out = Vec::new();
        for e in entries {
            if let Kind::Submenu(children) = &e.kind {
                out.extend(rows(children.clone()));
            }
            out.push(e);
        }
        out
    }

    fn row(entries: Vec<Entry>, key: &'static str) -> Entry {
        let label = aurora_i18n::text(key);
        rows(entries)
            .into_iter()
            .find(|e| e.label == label)
            .unwrap_or_else(|| panic!("{key} missing"))
    }

    /// "Show in inventory" of a rezzed object: on the menu of what the agent
    /// owns itself (never a group-deeded or someone else's object, nor a
    /// local mesh), greyed out under @showinv, with the attachment's icon.
    #[test]
    fn show_in_inventory_of_a_rezzed_object_follows_ownership_and_showinv() {
        let (me, group, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let find = |f: &Facts| {
            rows(world_menu(&object_target(), f, Vec3::ZERO))
                .into_iter()
                .find(|e| matches!(e.kind, Kind::Action(CtxAction::FindInInventory(_))))
        };
        let mut f = Facts::default();
        f.object.name = "Chair".into();
        // owned: shown and enabled, with the attachment's icon and label
        f.object.owned = crate::ui::context::owns_rezzed(me, me);
        let entry = find(&f).expect("owned object has the entry");
        assert!(entry.enabled);
        assert_eq!(entry.icon, "briefcase-filled");
        assert_eq!(entry.label, aurora_i18n::text("ui-context-show-in-inventory"));
        assert!(matches!(entry.kind, Kind::Action(CtxAction::FindInInventory(id)) if id == ID));
        // @showinv greys it out
        f.object.inventory_hidden = true;
        assert!(!find(&f).expect("still listed under @showinv").enabled);
        f.object.inventory_hidden = false;
        // group owned (OwnerID is the group) and someone else's: not listed
        for owner in [group, other, Uuid::nil()] {
            f.object.owned = crate::ui::context::owns_rezzed(owner, me);
            assert!(find(&f).is_none(), "owner {owner} must not offer it");
        }
        // a nil agent (not logged in) owns nothing
        assert!(!crate::ui::context::owns_rezzed(Uuid::nil(), Uuid::nil()));
        // no name yet (properties not arrived), or a local mesh: not listed
        f.object.owned = true;
        f.object.name = " ".into();
        assert!(find(&f).is_none());
        f.object.name = "Chair".into();
        f.object.local_preview = true;
        assert!(find(&f).is_none());
    }

    #[test]
    fn the_object_menu_has_no_unavailable_row_left_but_the_big_windows() {
        let f = Facts::default();
        let left: Vec<String> = rows(world_menu(&object_target(), &f, Vec3::ZERO))
            .into_iter()
            .filter(|e| matches!(e.kind, Kind::Unavailable))
            .map(|e| e.label)
            .collect();
        // The backup exporter is a separate subsystem. Script info is
        // available through the Aurora bridge.
        let expected = tr(&["ui-context-save-backup"]);
        let mut left_sorted = left.clone();
        left_sorted.sort();
        let mut expected_sorted = expected;
        expected_sorted.sort();
        assert_eq!(left_sorted, expected_sorted, "{left:?}");
    }

    #[test]
    fn save_as_opens_the_collada_obj_and_gltf_export_of_the_prim() {
        use crate::build::export::Format;
        let f = Facts::default();
        let menu = || world_menu(&object_target(), &f, Vec3::ZERO);
        let collada = row(menu(), "ui-context-save-collada");
        assert!(collada.enabled && matches!(collada.kind, Kind::Action(CtxAction::SaveAs(id, Format::Collada)) if id == ID));
        let obj = row(menu(), "ui-context-save-obj");
        assert!(obj.enabled && matches!(obj.kind, Kind::Action(CtxAction::SaveAs(id, Format::Obj)) if id == ID));
        let gltf = row(menu(), "ui-context-save-gltf");
        assert!(gltf.enabled && matches!(gltf.kind, Kind::Action(CtxAction::SaveAs(id, Format::Gltf)) if id == ID));
    }

    #[test]
    fn our_attachment_offers_the_script_actions_in_a_submenu() {
        // Firestorm reaches them from Build › Scripts with the worn object
        // selected; the same facts enable them here
        let key = ObjKey { region: 1, local_id: 42 };
        let menu = |f: &Facts| world_menu(&Target::Attachment { key }, f, Vec3::ZERO);
        let mut f = Facts::default();
        f.object.id = ID;
        // no prim we may modify (or RLVa keeps it): the submenu is greyed
        assert!(!row(menu(&f), "common-scripts").enabled);
        f.object.scripts = true;
        assert!(row(menu(&f), "common-scripts").enabled);
        let reset = row(menu(&f), "ui-context-reset-scripts");
        assert!(reset.enabled);
        assert!(matches!(reset.kind, Kind::Action(CtxAction::Scripts { id, action: QueueKind::Reset }) if id == ID));
        // Mono only with UpdateScriptTask, as on a rezzed object
        assert!(!row(menu(&f), "ui-context-recompile-mono").enabled);
        f.object.mono = true;
        let mono = row(menu(&f), "ui-context-recompile-mono");
        assert!(mono.enabled);
        assert!(matches!(
            mono.kind,
            Kind::Action(CtxAction::Scripts { id, action: QueueKind::Compile(CompileTarget::Mono) }) if id == ID
        ));
    }

    #[test]
    fn return_scripts_and_put_on_follow_the_object_facts() {
        let mut f = Facts::default();
        let menu = |f: &Facts| world_menu(&object_target(), f, Vec3::ZERO);
        // Return: any object that is not worn
        let ret = row(menu(&f), "ui-context-return");
        assert!(ret.enabled && matches!(ret.kind, Kind::Action(CtxAction::Return(id)) if id == ID));
        // the script actions need a prim we may modify
        assert!(!row(menu(&f), "ui-context-reset-scripts").enabled);
        f.object.scripts = true;
        for (key, kind) in [
            ("ui-context-reset-scripts", QueueKind::Reset),
            ("ui-context-run-scripts", QueueKind::Run),
            ("ui-context-stop-scripts", QueueKind::Stop),
            ("ui-context-remove-scripts", QueueKind::Delete),
        ] {
            let r = row(menu(&f), key);
            assert!(r.enabled);
            assert!(matches!(r.kind, Kind::Action(CtxAction::Scripts { id, action }) if id == ID && action == kind));
        }
        // Recompile: LSL2 with the other script actions, Mono with
        // UpdateScriptTask (EditableSelectedMono), the Lua targets on a
        // region that runs SLua (EditableSelectedLua)
        let recompile = |f: &Facts, key| row(menu(f), key);
        assert!(recompile(&f, "ui-context-recompile-lsl2").enabled);
        for key in [
            "ui-context-recompile-mono",
            "ui-context-recompile-lsl-luau",
            "ui-context-recompile-lua",
        ] {
            assert!(!recompile(&f, key).enabled, "{key}");
        }
        (f.object.mono, f.object.lua) = (true, true);
        for (key, target) in [
            ("ui-context-recompile-mono", CompileTarget::Mono),
            ("ui-context-recompile-lsl2", CompileTarget::Lsl2),
            ("ui-context-recompile-lsl-luau", CompileTarget::LslLuau),
            ("ui-context-recompile-lua", CompileTarget::Luau),
        ] {
            let r = recompile(&f, key);
            assert!(r.enabled, "{key}");
            assert!(
                matches!(r.kind, Kind::Action(CtxAction::Scripts { action: QueueKind::Compile(t), .. }) if t == target),
                "{key}"
            );
        }
        // Put on: Wear replaces on its own point, Add and the points add
        f.attach_points = vec![
            crate::ui::context::AttachChoice {
                id: 6,
                label: "Right Hand".into(),
                group: 1,
                pie_slice: 3,
            },
            crate::ui::context::AttachChoice {
                id: 33,
                label: "Top".into(),
                group: 9,
                pie_slice: 0,
            },
        ];
        assert!(!row(menu(&f), "common-wear").enabled);
        f.object.wear = true;
        assert!(matches!(
            row(menu(&f), "common-wear").kind,
            Kind::Action(CtxAction::Wear { point: 0, add: false, .. })
        ));
        assert!(matches!(
            row(menu(&f), "common-add").kind,
            Kind::Action(CtxAction::Wear { point: 0, add: true, .. })
        ));
        let entries = rows(menu(&f));
        let hand = entries.iter().find(|e| e.label == "Right Hand").expect("body point");
        assert!(hand.enabled && matches!(hand.kind, Kind::Action(CtxAction::Wear { point: 6, add: true, .. })));
        let top = entries.iter().find(|e| e.label == "Top").expect("HUD point");
        assert!(matches!(top.kind, Kind::Action(CtxAction::Wear { point: 33, add: true, .. })));
        // the body point sits in its body part submenu
        let Kind::Submenu(arm) = row(menu(&f), "ui-context-body-right-arm").kind else {
            panic!("not a submenu");
        };
        assert_eq!(arm.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Right Hand"]);
    }

    #[test]
    fn a_kept_selection_links_and_takes_multiple() {
        let mut f = Facts::default();
        f.object.take = true;
        f.object.take_copy = true;
        let menu = |f: &Facts| world_menu(&object_target(), f, Vec3::ZERO);
        // one object: Take / Take copy, nothing to link
        assert!(!row(menu(&f), "ui-context-link").enabled);
        assert!(matches!(row(menu(&f), "ui-context-take").kind, Kind::Action(CtxAction::Take(_))));
        f.object.roots = 3;
        f.object.link = true;
        let link = row(menu(&f), "ui-context-link");
        assert!(link.enabled && matches!(link.kind, Kind::Action(CtxAction::Link(id)) if id == ID));
        let labels = labels(&menu(&f));
        assert!(labels.contains(&format!("{}>", aurora_i18n::text("ui-context-take-multiple"))));
        assert!(!labels.contains(&aurora_i18n::text("ui-context-take").to_string()));
        assert!(matches!(
            row(menu(&f), "ui-context-take-separate").kind,
            Kind::Action(CtxAction::TakeSeparate { copy: false, .. })
        ));
        assert!(matches!(
            row(menu(&f), "ui-context-take-copy-separate").kind,
            Kind::Action(CtxAction::TakeSeparate { copy: true, .. })
        ));
    }

    #[test]
    fn touch_and_sit_say_the_objects_own_texts() {
        let mut f = Facts::default();
        f.object.touch = true;
        f.object.touch_name = "Ring the bell".into();
        f.object.sit_name = "Lie down".into();
        let entries = world_menu(&object_target(), &f, Vec3::ZERO);
        assert!(
            entries
                .iter()
                .any(|e| e.label == "Ring the bell" && matches!(e.kind, Kind::Action(CtxAction::Touch(ObjKey { region: 1, local_id: 42 }))))
        );
        assert!(
            entries
                .iter()
                .any(|e| e.label == "Lie down" && matches!(e.kind, Kind::Action(CtxAction::Sit { .. })))
        );
    }

    #[test]
    fn particle_menus_preserve_animesh_skeleton_actions() {
        let mut f = Facts::default();
        f.object.animesh = Some(ID);
        f.particle_sources.push(particle_source(1, 10, "Emitter", true));
        let entries = world_menu(&object_target(), &f, Vec3::ZERO);
        assert!(
            matches!(row(entries, "ui-context-reset-skeleton").kind, Kind::Action(CtxAction::ResetSkeleton { avatar, animations: false }) if avatar == ID)
        );
    }

    #[test]
    fn our_attachment_drops_and_toggles_its_favorite() {
        let key = ObjKey { region: 1, local_id: 42 };
        let item = Uuid::from_u128(5);
        let mut f = Facts::default();
        let menu = |f: &Facts| world_menu(&Target::Attachment { key }, f, Vec3::ZERO);
        assert!(!row(menu(&f), "ui-context-drop").enabled);
        f.object.drop = true;
        let drop = row(menu(&f), "ui-context-drop");
        assert!(drop.enabled && matches!(drop.kind, Kind::Action(CtxAction::Drop(k)) if k == key));
        // enable_detach: greyed while an RLVa remove lock holds it
        assert!(!row(menu(&f), "common-detach").enabled);
        f.object.detach = true;
        assert!(row(menu(&f), "common-detach").enabled);
        // the favorite row, once the item is known: the one that applies
        f.object.attachment_item = Some(item);
        f.object.favorite = Some(false);
        let add = row(menu(&f), "common-add-to-favorites");
        assert!(matches!(add.kind, Kind::Action(CtxAction::AttachmentFavorite(i)) if i == item));
        f.object.favorite = Some(true);
        let entries = menu(&f);
        assert!(!labels(&entries).contains(&aurora_i18n::text("common-add-to-favorites").to_string()));
        row(entries, "common-remove-from-favorites");
    }

    /// `@shownames` (issue #3547): every entry that names or addresses the
    /// resident is greyed, in the avatar's menu and in the menu of what they
    /// wear (menu_avatar_other.xml, menu_attachment_other.xml:
    /// `RLV.CanShowName`), and nothing else changes.
    #[test]
    fn a_hidden_name_greys_the_social_entries_of_the_residents_menus() {
        let id = Uuid::from_u128(7);
        let find = |entries: Vec<Entry>, key: &'static str| {
            rows(entries)
                .into_iter()
                .find(|e| e.label == aurora_i18n::text(key))
                .unwrap_or_else(|| panic!("{key} missing"))
        };
        let social = [
            "common-view-profile",
            "common-become-friends",
            "ui-context-add-to-contact-set",
            "ui-context-send-im",
            "ui-context-give-my-calling-card",
            "common-voice-call",
            "ui-context-invite-to-group",
            "common-offer-teleport",
        ];
        for attachment in [None, Some(Uuid::from_u128(8))] {
            let target = Target::Avatar {
                id,
                own: false,
                attachment,
            };
            let open = Facts {
                voice: true,
                contact_sets: vec!["Family".into()],
                ..Facts::default()
            };
            let hidden = Facts {
                name_hidden: true,
                ..open.clone()
            };
            for key in social {
                assert!(
                    find(world_menu(&target, &open, Vec3::ZERO), key).enabled,
                    "{key} is enabled while names are shown"
                );
                assert!(
                    !find(world_menu(&target, &hidden, Vec3::ZERO), key).enabled,
                    "{key} is greyed while the name is hidden"
                );
            }
            // what does not name them stays: look at, zoom, report
            for key in ["common-look-toward-avatar", "common-zoom-2", "common-report"] {
                assert!(find(world_menu(&target, &hidden, Vec3::ZERO), key).enabled, "{key}");
            }
            // blocking would file their real name in the block list
            // (enable_object_mute, LLObjectMute)
            assert!(find(world_menu(&target, &open, Vec3::ZERO), "common-block").enabled);
            assert!(!find(world_menu(&target, &hidden, Vec3::ZERO), "common-block").enabled);
            // @startim and @shownames each grey IM and Call on their own
            let startim = Facts {
                im_blocked: true,
                ..open.clone()
            };
            for key in ["ui-context-send-im", "common-voice-call"] {
                assert!(!find(world_menu(&target, &startim, Vec3::ZERO), key).enabled, "{key}");
            }
            // a friend is never offered "Add friend"
            let friend = Facts {
                friend: true,
                ..open.clone()
            };
            assert!(!find(world_menu(&target, &friend, Vec3::ZERO), "common-become-friends").enabled);
        }
    }

    /// Disturbance › Block voice, on the avatar and on what they wear: the
    /// voice mute alone (LLAvatarActions::toggleMuteVoice), checked while it
    /// is set, greyed for a Linden (canBlock) and while `@shownames` hides
    /// the resident, as Ignore is.
    #[test]
    fn the_disturbance_menu_blocks_a_residents_voice_alone() {
        let id = Uuid::from_u128(7);
        let block_voice = |target: &Target, f: &Facts| row(world_menu(target, f, Vec3::ZERO), "ui-people-block-voice");
        for attachment in [None, Some(Uuid::from_u128(8))] {
            let target = Target::Avatar {
                id,
                own: false,
                attachment,
            };
            let heard = block_voice(&target, &Facts::default());
            assert!(heard.enabled);
            assert_eq!(heard.checked, Some(false));
            assert!(matches!(heard.kind, Kind::Action(CtxAction::ToggleVoiceMute(who)) if who == id));
            let muted = Facts {
                voice_muted: true,
                ..Facts::default()
            };
            let entry = block_voice(&target, &muted);
            assert!(entry.enabled);
            assert_eq!(entry.checked, Some(true));
            // a full block is another row: muting the voice leaves Block unchecked
            assert_eq!(row(world_menu(&target, &muted, Vec3::ZERO), "common-block").checked, Some(false));
            let linden = Facts {
                voice_mute_refused: true,
                ..Facts::default()
            };
            assert!(!block_voice(&target, &linden).enabled);
            let hidden = Facts {
                name_hidden: true,
                ..Facts::default()
            };
            assert!(!block_voice(&target, &hidden).enabled);
        }
    }

    #[test]
    fn our_attachment_offers_detach_and_delete_once_detach_and_its_item_allow_it() {
        let key = ObjKey { region: 1, local_id: 42 };
        let mut f = Facts::default();
        let menu = |f: &Facts| world_menu(&Target::Attachment { key }, f, Vec3::ZERO);
        let label = "ui-inventory-dialogs-detach-and-delete";
        assert!(!row(menu(&f), label).enabled);
        // detach allowed but no inventory item to delete: still greyed
        f.object.detach = true;
        assert!(!row(menu(&f), label).enabled);
        f.object.attachment_item = Some(Uuid::from_u128(5));
        let entry = row(menu(&f), label);
        assert!(entry.enabled && matches!(entry.kind, Kind::Action(CtxAction::DetachDelete(k)) if k == key));
        // an RLVa remove lock greys it with Detach
        f.object.detach = false;
        assert!(!row(menu(&f), label).enabled);
    }

    #[test]
    fn a_residents_menus_invite_add_to_contact_sets_and_block_particles() {
        let id = Uuid::from_u128(7);
        let find = |entries: Vec<Entry>, key: &'static str| {
            rows(entries)
                .into_iter()
                .find(|e| e.label == aurora_i18n::text(key))
                .unwrap_or_else(|| panic!("{key} missing"))
        };
        for attachment in [None, Some(Uuid::from_u128(8))] {
            let target = Target::Avatar {
                id,
                own: false,
                attachment,
            };
            let f = Facts {
                contact_sets: vec!["Family".into(), "Work".into()],
                ..Facts::default()
            };
            // "Invite to group": enabled, the group picker for them
            let invite = find(world_menu(&target, &f, Vec3::ZERO), "ui-context-invite-to-group");
            assert!(invite.enabled);
            assert!(matches!(invite.kind, Kind::Action(CtxAction::InviteToGroup(i)) if i == id));
            // "Give calling card": enabled, OfferCallingCard to them
            let card = find(world_menu(&target, &f, Vec3::ZERO), "ui-context-give-my-calling-card");
            assert!(card.enabled);
            assert!(matches!(card.kind, Kind::Action(CtxAction::GiveCallingCard(i)) if i == id));
            // "Add to contact set": each set, then a new one
            let sets = find(world_menu(&target, &f, Vec3::ZERO), "ui-context-add-to-contact-set");
            let Kind::Submenu(rows) = sets.kind else {
                panic!("not a submenu");
            };
            let labels: Vec<&str> = rows.iter().map(|e| e.label.as_str()).collect();
            assert_eq!(labels, ["Family", "Work", "", aurora_i18n::tr!("ui-context-new-contact-set")]);
            assert!(matches!(
                &rows[1].kind,
                Kind::Action(CtxAction::ContactSet(crate::ui::contacts::SetEdit::Add { set, ids })) if set == "Work" && ids == &[id]
            ));
            assert!(matches!(&rows[3].kind, Kind::Action(CtxAction::NewContactSet(ids)) if ids == &[id]));
            // no set yet: a greyed line, and still "New contact set…"
            let none = find(world_menu(&target, &Facts::default(), Vec3::ZERO), "ui-context-add-to-contact-set");
            let Kind::Submenu(rows) = none.kind else {
                panic!("not a submenu");
            };
            assert!(!rows[0].enabled);
            assert!(matches!(
                rows.last().map(|e| &e.kind),
                Some(Kind::Action(CtxAction::NewContactSet(_)))
            ));
        }
        // "Block particles" of the avatar's menu: checked while their
        // particles are blocked
        let target = Target::Avatar {
            id,
            own: false,
            attachment: None,
        };
        for blocked in [false, true] {
            let f = Facts {
                particles_blocked: blocked,
                ..Facts::default()
            };
            let row = find(world_menu(&target, &f, Vec3::ZERO), "common-block-particles");
            assert!(row.enabled);
            assert_eq!(row.checked, Some(blocked));
            assert!(matches!(row.kind, Kind::Action(CtxAction::ToggleOwnerParticleFilter(i)) if i == id));
        }
    }
}

#[cfg(test)]
mod bridge_query_tests {
    use super::*;
    #[test]
    fn local_linksets_use_native_edit_linked_inspect_and_attachment_actions() {
        let id = Uuid::from_u128(101);
        let key = ObjKey {
            region: crate::world::objects::PREVIEW_REGION,
            local_id: 1,
        };
        let mut facts = Facts::default();
        facts.object.local_preview = true;
        facts.object.id = id;
        facts.object.wear = true;
        let world = world_menu(
            &Target::Object {
                key,
                full_id: id,
                offset: Vec3::ZERO,
            },
            &facts,
            Vec3::ZERO,
        );
        assert!(
            world
                .iter()
                .any(|e| e.enabled && matches!(e.kind,Kind::Action(CtxAction::Edit(who)) if who==id))
        );
        let toggle = world
            .iter()
            .find(|e| matches!(e.kind, Kind::Action(CtxAction::EditLinkedParts(true))))
            .expect("explicit part editing");
        assert_eq!(toggle.checked, Some(false));
        assert!(
            world
                .iter()
                .any(|e| matches!(e.kind,Kind::Action(CtxAction::Inspect(who)) if who==id))
        );
        assert!(
            world
                .iter()
                .any(|e| matches!(e.kind,Kind::Action(CtxAction::Delete(who)) if who==id))
        );
        assert!(!world.iter().any(|e| matches!(
            e.kind,
            Kind::Action(CtxAction::Sit { .. } | CtxAction::Take(_) | CtxAction::Pay(_) | CtxAction::Return(_))
        )));
        facts.edit_linked = true;
        let worn = world_menu(&Target::Attachment { key }, &facts, Vec3::ZERO);
        assert!(worn.iter().any(|e| matches!(e.kind,Kind::Action(CtxAction::Detach(k)) if k==key)));
        assert!(worn.iter().any(|e| matches!(e.kind,Kind::Action(CtxAction::Drop(k)) if k==key)));
        assert!(
            worn.iter()
                .any(|e| e.checked == Some(true) && matches!(e.kind, Kind::Action(CtxAction::EditLinkedParts(false))))
        );
    }

    #[test]
    fn object_submenu_dispatches_separate_script_and_extended_information_for_the_selected_object() {
        let object = Uuid::from_u128(101);
        let target = Target::Object {
            key: ObjKey { region: 1, local_id: 10 },
            full_id: object,
            offset: Vec3::ZERO,
        };
        let entries = world_menu(&target, &Facts::default(), Vec3::ZERO);
        let entry = entries
            .iter()
            .find(|e| e.label == aurora_i18n::tr!("common-object"))
            .expect("object submenu");
        let Kind::Submenu(children) = &entry.kind else { panic!("submenu") };
        let index = children
            .iter()
            .position(|e| e.label == aurora_i18n::tr!("ui-context-script-information"))
            .expect("script info");
        let info = &children[index];
        assert!(info.enabled);
        assert!(matches!(&info.kind, Kind::Action(CtxAction::ScriptInfo(id)) if *id == object));
        let extended = &children[index + 1];
        assert!(extended.enabled);
        assert_eq!(extended.label, aurora_i18n::tr!("ui-context-object-information"));
        assert!(matches!(&extended.kind, Kind::Action(CtxAction::ObjectInfo(id)) if *id == object));
    }

    #[test]
    fn attachment_information_uses_the_worn_object_and_follows_script_information() {
        let object = Uuid::from_u128(102);
        for target in [
            Target::Attachment {
                key: ObjKey { region: 1, local_id: 10 },
            },
            Target::Avatar {
                id: Uuid::from_u128(7),
                own: false,
                attachment: Some(object),
            },
        ] {
            let facts = Facts {
                object: super::super::ObjectFacts {
                    id: object,
                    ..Default::default()
                },
                ..Facts::default()
            };
            let entries = super::tests::rows(world_menu(&target, &facts, Vec3::ZERO));
            let index = entries
                .iter()
                .position(|e| matches!(e.kind, Kind::Action(CtxAction::ScriptInfo(id)) if id == object))
                .expect("script info");
            let extended = &entries[index + 1];
            assert!(extended.enabled);
            assert!(matches!(&extended.kind, Kind::Action(CtxAction::ObjectInfo(id)) if *id == object));
        }
    }
}

#[cfg(test)]
mod rlva_sit_tests {
    use super::*;

    /// Every action row of a menu, submenus included.
    fn actions(entries: Vec<Entry>) -> Vec<Entry> {
        entries
            .into_iter()
            .flat_map(|e| match e.kind {
                Kind::Submenu(inner) => actions(inner),
                _ => vec![e],
            })
            .collect()
    }

    fn enabled(entries: Vec<Entry>, label: &str) -> bool {
        actions(entries)
            .into_iter()
            .find(|e| e.label == label)
            .unwrap_or_else(|| panic!("no {label} row"))
            .enabled
    }

    #[test]
    fn rlva_greys_the_sit_and_stand_entries_it_would_refuse() {
        let me = Uuid::from_u128(1);
        let own = Target::Avatar {
            id: me,
            own: true,
            attachment: None,
        };
        let sit = aurora_i18n::tr!("status-sit");
        let stand = aurora_i18n::tr!("common-stand-up");
        let toggle = aurora_i18n::tr!("ui-context-sit-stand");
        // the Sit / stand toggle is on our attachments' menu
        let worn = Target::Attachment {
            key: ObjKey { region: 1, local_id: 2 },
        };
        // standing: @sit greys Sit and the toggle
        let mut f = Facts { me, ..Facts::default() };
        assert!(enabled(world_menu(&own, &f, Vec3::ZERO), sit));
        f.ground_sit_blocked = true;
        assert!(!enabled(world_menu(&own, &f, Vec3::ZERO), sit));
        assert!(!enabled(world_menu(&worn, &f, Vec3::ZERO), toggle));
        // seated: @unsit greys Stand up and the toggle, @sit no longer matters
        f.seated = true;
        assert!(enabled(world_menu(&own, &f, Vec3::ZERO), stand));
        assert!(enabled(world_menu(&worn, &f, Vec3::ZERO), toggle));
        f.stand_blocked = true;
        assert!(!enabled(world_menu(&own, &f, Vec3::ZERO), stand));
        assert!(!enabled(world_menu(&worn, &f, Vec3::ZERO), toggle));
        // the land menu: Sit here and Stand up
        let land = Target::Ground;
        assert!(!enabled(world_menu(&land, &f, Vec3::ZERO), stand));
        f.seated = false;
        assert!(!enabled(world_menu(&land, &f, Vec3::ZERO), aurora_i18n::tr!("ui-context-sit-here")));
        f.ground_sit_blocked = false;
        assert!(enabled(world_menu(&land, &f, Vec3::ZERO), aurora_i18n::tr!("ui-context-sit-here")));
    }

    #[test]
    fn rlva_greys_derender_on_our_own_attachments() {
        let worn = Target::Attachment {
            key: ObjKey { region: 1, local_id: 2 },
        };
        let temporary = aurora_i18n::tr!("ui-context-derender-temporarily");
        let blacklist = aurora_i18n::tr!("ui-context-derender-blacklist");
        let mut f = Facts {
            me: Uuid::from_u128(1),
            ..Facts::default()
        };
        f.object.id = Uuid::from_u128(2);
        assert!(enabled(world_menu(&worn, &f, Vec3::ZERO), temporary));
        assert!(enabled(world_menu(&worn, &f, Vec3::ZERO), blacklist));
        f.rlva_enabled = true;
        assert!(!enabled(world_menu(&worn, &f, Vec3::ZERO), temporary));
        assert!(!enabled(world_menu(&worn, &f, Vec3::ZERO), blacklist));
    }
}

#[cfg(test)]
mod rlva_fly_tests {
    use super::*;

    /// Whether the row acting as `ToggleFly` is enabled, submenus included.
    fn fly_enabled(entries: Vec<Entry>) -> bool {
        fn find(entries: Vec<Entry>) -> Option<bool> {
            entries.into_iter().find_map(|e| match e.kind {
                Kind::Submenu(inner) => find(inner),
                Kind::Action(CtxAction::ToggleFly) => Some(e.enabled),
                _ => None,
            })
        }
        find(entries).expect("a Fly row")
    }

    #[test]
    fn fly_is_greyed_where_no_takeoff_is_allowed_and_landing_never_is() {
        let me = Uuid::from_u128(1);
        let own = Target::Avatar {
            id: me,
            own: true,
            attachment: None,
        };
        let worn = Target::Attachment {
            key: ObjKey { region: 1, local_id: 2 },
        };
        let mut f = Facts { me, ..Facts::default() };
        for target in [&own, &worn] {
            assert!(fly_enabled(world_menu(target, &f, Vec3::ZERO)));
        }
        // @fly, or a land without flight
        f.fly_blocked = true;
        for target in [&own, &worn] {
            assert!(!fly_enabled(world_menu(target, &f, Vec3::ZERO)));
        }
        // already in the air (the restriction came after the takeoff, and
        // the facts no longer call it blocked): Land stays
        f.flying = true;
        for target in [&own, &worn] {
            assert!(fly_enabled(world_menu(target, &f, Vec3::ZERO)));
        }
    }
}

#[cfg(test)]
mod rlva_showinv_tests {
    use super::*;

    /// enable_object_show_original (indra/newview/llviewermenu.cpp):
    /// "Show in inventory" of our attachment is greyed under @showinv.
    #[test]
    fn show_in_inventory_is_greyed_under_showinv() {
        let key = ObjKey { region: 1, local_id: 42 };
        let mut f = Facts::default();
        f.object.attachment_item = Some(Uuid::from_u128(5));
        let menu = |f: &Facts| world_menu(&Target::Attachment { key }, f, Vec3::ZERO);
        let row = |entries: Vec<Entry>| {
            fn find(entries: Vec<Entry>) -> Option<bool> {
                entries.into_iter().find_map(|e| match e.kind {
                    Kind::Submenu(inner) => find(inner),
                    Kind::Action(CtxAction::AttachmentInventory(_)) => Some(e.enabled),
                    _ => None,
                })
            }
            find(entries).expect("a Show in inventory row")
        };
        assert!(row(menu(&f)));
        f.show_original_blocked = true;
        assert!(!row(menu(&f)));
    }
}

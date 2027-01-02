// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fslslpreproc.cpp
//     Copyright (c) 2010, Modular Systems
//     3-clause BSD
//   newview/llagent.cpp, newview/llagent.h,
//   newview/llpanelobjectinventory.cpp, newview/llpreviewscript.cpp,
//   newview/llpreviewscript.h, newview/roles_constants.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, script view and save checks)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Script editor actions, permission checks and offline simulated assets.

use super::*;
use crate::ui::scripts::Action;
use crate::world::inventory::actions as rules;
use aurora_net::build::{BuildCmd, perm};
use aurora_net::scripts::{DEFAULT_SOURCE, ScriptSaved, ScriptTarget};
use uuid::Uuid;

/// GP_OBJECT_MANIPULATE (roles_constants.h).
const GP_OBJECT_MANIPULATE: u64 = 1 << 38;

const SYNTAX_DEMO_SOURCE: &str = r#"// LSL: types, variables, functions and events
integer count = 0;
float delay = 1.5;
string greet(key resident) {
    return "Bonjour, " + llKey2Name(resident);
}
default {
    state_entry() { llSetTimerEvent(delay); }
    touch_start(integer total) {
        count += 1;
        llSay(PUBLIC_CHANNEL, greet(llDetectedKey(0)));
    }
    timer() {
        if (count > 0)
            llSetColor(<0.5, 1.0, 0.25>, ALL_SIDES);
    }
}
"#;

const LIVE_DIAGNOSTICS_DEMO_SOURCE: &str = r#"// Edit the call to clear the local warning.
default
{
    state_entry()
    {
        llSay(PUBLIC_CHANNEL);
    }
}
"#;

const COLORS_DEMO_SOURCE: &str = r#"vector red = <1.0, 0.0, 0.0>;
vector blue = <0, .25, 1>;
list colors = [<.8, .2, .6>, <0, 1, .5>];
vector position = <128, 64, 20>;
rotation orientation = <0, 0, 0, 1>;
string example = "<1, 0, 0>";
// <0, 1, 0> is a comment
default
{
    state_entry()
    {
        llSetColor(<0.2, 0.8, 1.0>, ALL_SIDES);
    }
}
"#;

const SLUA_DEMO_SOURCE: &str = r#"--[[ SLua: comments, strings and library calls ]]
local count = 0
local delay = 1.5

local function greet(resident: string): string
    return `Hello, {ll.Key2Name(resident)}!`
end

LLEvents:on("touch_start", function(events)
    count += 1
    ll.Say(PUBLIC_CHANNEL, greet(events[1]:getKey()))
    ll.SetText(string.format("%d touches", count), vector(1, 1, 1), 1.0)
end)
"#;

/// A script long enough that the minimap compresses hundreds of lines.
/// `AURORA_DEMO_SCRIPTS=tabs`: an inventory script and two object
/// scripts sharing the one tabbed editor window (the inventory tab is
/// left dirty at frame 320).
const TABS_INV_SOURCE: &str = r#"// Inventory script
integer touches = 0;

default
{
    touch_start(integer total)
    {
        touches += total;
        llSay(PUBLIC_CHANNEL, "inventory touches: " + (string)touches);
    }
}
"#;

const TABS_OBJECT_SOURCE: &str = r#"// Object script (first object)
default
{
    state_entry()
    {
        llSetText("first object's script", <1.0, 1.0, 1.0>, 1.0);
    }
}
"#;

/// `AURORA_DEMO_SCRIPTS=lua-tabs`: the torus script in SLua, with
/// named top-level functions for the caret path to climb.
const LUA_TABS_SOURCE: &str = r#"-- A Lua (SLua) object script, tabbed beside LSL ones
local touches = 0

local function greet(resident: string): string
    return `Hello, {ll.Key2Name(resident)}!`
end

local function on_touch(events)
    touches += 1
    ll.Say(PUBLIC_CHANNEL, greet(events[1]:getKey()))
    ll.SetText(string.format("%d touches", touches), vector(1, 1, 1), 1.0)
end

LLEvents:on("touch_start", on_touch)
"#;

const TABS_SECOND_SOURCE: &str = r#"// Object script (second object)
default
{
    state_entry()
    {
        llSetText("second object's script", <1.0, 1.0, 1.0>, 1.0);
    }

    touch_start(integer total)
    {
        llSay(PUBLIC_CHANNEL, "opened from a different object");
    }
}
"#;

fn long_script_source() -> String {
    let mut source = String::from("integer counter = 0;\n\ndefault {\n    state_entry() {\n        llSetTimerEvent(1.0);\n    }\n");
    for step in 0..80 {
        source.push_str(&format!(
            "    timer_{step}(integer value_{step}) {{\n        integer local_{step} = value_{step} * 2;\n        if (local_{step} > 0) llSay(PUBLIC_CHANNEL, \"step {step}: \" + (string)local_{step});\n        llSetTimerEvent(0.5);\n    }}\n"
        ));
    }
    source.push_str("}\n");
    source
}

/// A script of roughly half a megabyte, for the editor latency
/// measurement (`AURORA_DEMO_SCRIPTS=large`, with `large-no-aids` and
/// `large-no-wrap` shapes; see `AURORA_EDITOR_TIMING` in
/// docs/TESTING.md).
fn large_script_source() -> String {
    let mut source = String::from(
        "integer counter = 0;\n\ndefault {\n    state_entry() {\n        llSetTimerEvent(1.0);\n        llSay(0, \"large demo script\");\n    }\n",
    );
    for step in 0..1500 {
        source.push_str(&format!(
            "    step_{step}(integer value_{step}) {{\n        integer local_{step} = value_{step} * {step};\n        string label_{step} = \"step {step}\";\n        if (local_{step} > 0 && label_{step} != \"\") {{\n            counter += local_{step};\n            llSay(PUBLIC_CHANNEL, label_{step} + \": \" + (string)counter);\n        }}\n        llSetTimerEvent(0.5);\n    }}\n"
        ));
    }
    source.push_str("}\n");
    source
}

const COMPLETION_DEMO_SOURCE: &str = r#"integer count = 0;
string greet(string who) { return "Bonjour, " + who; }

default {
    state_entry() {
        count = 0;
        llSay(PUBLIC_CHANNEL, greet("Avatar"));
        llSay(0, (string)count);
        f
    }
    touch_start(integer total) {
        count += total;
        llSay(PUBLIC_CHANNEL, "count=" + (string)count);
    }
}
"#;

const WORD_WRAP_DEMO_SOURCE: &str = r#"// A long comment stays readable when the editor is resized: each continuation belongs to the same source line, and saving or copying keeps the original text exactly as written.
string message = "This long string wraps visually inside the script editor without inserting any newline into the script or changing the string sent to nearby chat.";
default
{
    state_entry()
    {
        llSay(PUBLIC_CHANNEL, message);
    }
}
"#;

/// `AURORA_DEMO_SCRIPTS=lua`: a Lua (SLua) source, item subtype SST_LUA.
const LUA_DEMO_SOURCE: &str = r#"-- A Lua script: saved for the Luau VM, never as LSL
local function greet(name: string)
    ll.Say(0, "Hello, " .. name .. "!")
end

greet("Avatar")
"#;

fn personal_script(agent: Uuid, owner: Uuid, creator: Uuid) -> bool {
    !agent.is_nil() && owner == agent && creator == agent
}

fn history_demo() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("AURORA_DEMO_SCRIPTS").is_ok_and(|mode| mode == "history"))
}

/// Whether a script may enter the local history: personally owned and
/// authored (see [`ScriptInfo::history_owned`]), not hidden by RLVa, and
/// saveable in its object.
fn history_eligible(info: &ScriptInfo, view_blocked: bool, can_save: bool) -> bool {
    info.history_owned && !view_blocked && can_save
}

/// The capture for an acknowledged save when recording applies: the scope
/// to record under and the revision limit. The caller supplies the RLVa
/// answers read from the world.
fn history_capture(
    recording: bool,
    scope: Option<crate::ui::scripts::HistoryScope>,
    info: Option<&ScriptInfo>,
    view_blocked: bool,
    can_save: bool,
    limit: usize,
) -> Option<(crate::ui::scripts::HistoryScope, usize)> {
    if !recording {
        return None;
    }
    let info = info?;
    let scope = scope?;
    history_eligible(info, view_blocked, can_save).then_some((scope, limit))
}

struct ScriptInfo {
    name: String,
    /// The container the script lives in: its object's name, or its
    /// inventory folder's, for the editor breadcrumb's first step.
    container: String,
    /// That inventory folder (nil for an object script): the folder
    /// crumb opens it.
    folder: Uuid,
    handle: u64,
    owner: Uuid,
    asset: Uuid,
    can_read: bool,
    can_edit: bool,
    history_owned: bool,
    /// The item's flags: its low byte is the script language.
    flags: u32,
}

/// Read and edit rights: copy and modify, or copy alone for the library
/// (read only). Any god reads any script (LLPreviewLSL::loadAsset,
/// LLLiveLSLEditor::loadAsset: isGodlike() first); editing goes through
/// LLAgent::allowOperation, so only from GOD_MAINTENANCE ([`rules::with_god`]).
fn permissions(mask: u32, library: bool, god_level: u8) -> (bool, bool) {
    let mask = rules::with_god(mask, god_level);
    let copy = mask & perm::COPY != 0;
    let modify = mask & perm::MODIFY != 0;
    (god_level > 0 || copy && (modify || library), copy && modify && !library)
}

/// Read and edit rights on a script inside an object: as [`permissions`]
/// for a resident; any god reads and edits it, whatever its level
/// (LLLiveLSLEditor::loadAsset loads it for isGodlike(), and onLoadComplete
/// turns editing on without asking LLAgent::allowOperation again). Only an
/// inventory script keeps GOD_MAINTENANCE for editing (LLPreviewLSL).
fn task_permissions(mask: u32, god_level: u8) -> (bool, bool) {
    if god_level > 0 { (true, true) } else { permissions(mask, false, 0) }
}

/// What an `#include` may take of an inventory script, from least to most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum IncludeUse {
    /// Its source cannot be read (copy and modify, as for opening it).
    Unreadable,
    /// Readable, but without transfer and made by someone else: its source
    /// would end in a script that can be given away.
    NoTransfer,
    /// Its source, without its asset id.
    Source,
    /// Its source, and its asset id in `__ASSETID__` (full permission).
    SourceAndAsset,
}

/// Script includes follow item rights: the source of an included script
/// needs the rights to read it (`permissions`) and transfer, unless the
/// agent made it, since it is copied into the saved script; its asset id
/// only goes into `__ASSETID__` for a full permission script. The Legacy
/// Viewer includes any script it finds by name and always writes its asset
/// id (fslslpreproc.cpp, found_include_directive, opened_include_file).
fn include_use(mask: u32, library: bool, creator: Uuid, agent: Uuid) -> IncludeUse {
    let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
    if !permissions(mask, library, 0).0 {
        IncludeUse::Unreadable
    } else if mask & full == full {
        IncludeUse::SourceAndAsset
    } else if mask & perm::TRANSFER != 0 || !creator.is_nil() && creator == agent {
        IncludeUse::Source
    } else {
        IncludeUse::NoTransfer
    }
}

impl App {
    pub(super) fn retry_script_running_confirmation(&mut self, target: ScriptTarget, running: bool) {
        let editor_retry = self.script_editors.take_running_confirmation_retry(target, running);
        let contents_retry = self.build.take_running_confirmation_retry(target.object, target.item, running);
        if (editor_retry || contents_retry)
            && let Some(handle) = self
                .world
                .objects
                .index_of_uuid(&target.object)
                .and_then(|index| self.world.objects.get(index))
                .map(|object| object.key.region)
        {
            self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                handle,
                object_id: target.object,
                item_id: target.item,
            }));
        }
    }

    pub(super) fn demo_script_input(&mut self, raw: &mut egui::RawInput) {
        if !self.demo {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_SCRIPTS") else { return };
        // Resting on the strip would also settle the source's hover docs
        // popover over the capture, so the demo pointer toggles on and
        // off it every other frame: settled on neither, faded on even ones.
        if mode == "error-hover"
            && self.frame_count > 340
            && let Some(pos) = self.script_editors.demo_strip_point()
        {
            let pos = if self.frame_count.is_multiple_of(2) {
                pos
            } else {
                pos - egui::vec2(0.0, 30.0)
            };
            raw.events.push(egui::Event::PointerMoved(pos));
        }
        if matches!(mode.as_str(), "insert-filter" | "insert-empty" | "insert-docs" | "hover-docs") {
            raw.events
                .extend(self.script_editors.demo_insertion_events(&self.egui_ctx, self.frame_count, &mode));
        }
        if matches!(mode.as_str(), "folding" | "object-folding") {
            raw.events.extend(self.script_editors.demo_folding_events(self.frame_count));
        }
        if self.frame_count == 321
            && matches!(
                mode.as_str(),
                "comment-lines" | "comment-block" | "multiline-indent" | "multiline-outdent"
            )
        {
            let (key, modifiers) = match mode.as_str() {
                "comment-lines" => (egui::Key::K, egui::Modifiers::COMMAND),
                "comment-block" => (egui::Key::K, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT),
                "multiline-outdent" => (egui::Key::Tab, egui::Modifiers::SHIFT),
                _ => (egui::Key::Tab, egui::Modifiers::NONE),
            };
            raw.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
        if matches!(mode.as_str(), "color-picker" | "color-accept" | "color-cancel") {
            raw.events.extend(self.script_editors.demo_color_events(self.frame_count, &mode));
        }
        if matches!(mode.as_str(), "close-brace" | "object-close-brace") {
            if matches!(self.frame_count, 321 | 323) {
                raw.events.push(egui::Event::Text("}".into()));
            }
            if self.frame_count == 322 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        if self.frame_count == 323 && matches!(mode.as_str(), "tabstops" | "object-tabstops") {
            for key in [egui::Key::Backspace, egui::Key::Tab] {
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            raw.events.push(egui::Event::Text("// tab stops".into()));
            raw.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        if matches!(self.frame_count, 322 | 324) && mode == "aids" {
            self.script_editors.demo_aids_caret(&self.egui_ctx);
        }
        if matches!(self.frame_count, 400 | 402) && mode == "live-diagnostics" {
            self.script_editors.demo_live_caret(&self.egui_ctx);
        }
        if matches!(self.frame_count, 400 | 402) && mode == "lua-tabs" {
            self.script_editors.demo_lua_caret(&self.egui_ctx);
        }
        if self.frame_count == 321 && mode == "completion" {
            raw.events.push(egui::Event::Text("y".into()));
        }
        if self.frame_count == 321 && mode == "snippet" {
            raw.events.push(egui::Event::Text("o".into()));
        }
        if self.frame_count == 324 && mode == "snippet" {
            raw.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        // The latency measurement shapes type into the large script:
        // a two-letter word typed and erased in cycle at the caret
        // (the document start), so every frame in the window
        // re-lexes, re-layouts and re-indexes the whole text as a
        // keystroke does, and the completion list opens on the
        // second letter as it does for a person typing.
        if matches!(mode.as_str(), "large" | "large-no-aids" | "large-no-wrap") && (400..520).contains(&self.frame_count) {
            match self.frame_count % 4 {
                0 => raw.events.push(egui::Event::Text("x".into())),
                1 => raw.events.push(egui::Event::Text("y".into())),
                _ => {
                    raw.events.push(egui::Event::Key {
                        key: egui::Key::Backspace,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
        }
        if self.frame_count == 321 && matches!(mode.as_str(), "indent" | "object-indent") {
            raw.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            raw.events.push(egui::Event::Text("// indentation".into()));
        }
    }

    pub(super) fn demo_script_steps(&mut self) {
        let Ok(mode) = std::env::var("AURORA_DEMO_SCRIPTS") else { return };
        if mode == "history" {
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(8102),
            };
            match self.frame_count {
                320 => {
                    if let Some(action) =
                        self.script_editors
                            .demo_edit(target, DEFAULT_SOURCE.replace("Hello, Avatar!", "First saved revision"), true)
                    {
                        self.apply_script_action(action);
                    }
                }
                350 => {
                    if let Some(action) = self.script_editors.demo_edit(
                        target,
                        DEFAULT_SOURCE.replace("llSay(0, \"Hello, Avatar!\");", "AURORA_DEMO_SYNTAX_ERROR"),
                        true,
                    ) {
                        self.apply_script_action(action);
                    }
                }
                390 => {
                    self.script_editors
                        .demo_edit(target, DEFAULT_SOURCE.replace("Hello, Avatar!", "The current edit"), false);
                    self.apply_script_action(Action::LocalHistory(target));
                }
                _ => {}
            }
        }
        let syntax_demo = matches!(
            mode.as_str(),
            "syntax"
                | "object-syntax"
                | "syntax-readonly"
                | "workbench"
                | "object-workbench"
                | "insert-filter"
                | "insert-empty"
                | "search"
                | "search-left"
                | "search-inline"
                | "search-overlay"
                | "search-outside"
                | "preferences"
                | "help"
                | "colors"
                | "color-picker"
                | "color-accept"
                | "color-cancel"
                | "comment-lines"
                | "comment-block"
                | "multiline-indent"
                | "multiline-outdent"
                | "folding"
                | "object-folding"
                | "word-wrap"
                | "no-word-wrap"
                | "word-wrap-preferences"
                | "completion"
                | "live-diagnostics"
                | "snippet"
                | "aids"
                | "long"
                | "large"
                | "large-no-aids"
                | "large-no-wrap"
                | "slua"
        );
        if self.frame_count == 280 {
            self.panels.perf = false;
            if matches!(mode.as_str(), "word-wrap" | "no-word-wrap" | "word-wrap-preferences") {
                self.settings.script_editor.word_wrap = mode != "no-word-wrap";
            }
            if mode == "large-no-wrap" {
                self.settings.script_editor.word_wrap = false;
            }
            if mode == "large-no-aids" {
                // The latency comparison shape: every reading aid off,
                // word wrap left as the user's setting has it. Demo
                // settings only (the demo profile's own settings).
                let s = &mut self.settings.script_editor;
                s.completion_popup = false;
                s.highlight_word = false;
                s.highlight_current_line = false;
                s.param_pills = false;
                s.minimap = false;
                s.indent_guides = false;
                s.change_bars = false;
            }
            if matches!(mode.as_str(), "colors" | "color-picker" | "color-accept" | "color-cancel") {
                self.world.notifications.list.clear();
            }
            if !matches!(
                mode.as_str(),
                "object"
                    | "object-readonly"
                    | "object-error"
                    | "object-save"
                    | "object-syntax"
                    | "object-indent"
                    | "object-tabstops"
                    | "object-close-brace"
                    | "object-folding"
                    | "experience"
                    | "experience-save"
                    | "object-workbench"
                    | "object-preprocessor"
                    | "object-running"
                    | "tabs"
                    | "tabs-overflow"
                    | "tabs-detach"
                    | "split"
                    | "lua-tabs"
            ) {
                crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
                let item = Uuid::from_u128(8102);
                if mode == "history"
                    && let Some(it) = self.world.inventory.items.get_mut(&item)
                {
                    it.creator = self.world.agent_id;
                }
                if mode == "slua" {
                    // SST_LUA in the item's flags, on a region that runs SLua
                    if let Some(it) = self.world.inventory.items.get_mut(&item) {
                        it.flags |= 1;
                    }
                    if let Some(region) = self.world.main_region.and_then(|h| self.world.regions.get_mut(&h)) {
                        region.lua_scripts = true;
                    }
                }
                if mode == "readonly"
                    && let Some(it) = self.world.inventory.items.get_mut(&item)
                {
                    it.owner_mask &= !perm::MODIFY;
                }
                if mode == "syntax-readonly"
                    && let Some(mut it) = self.world.inventory.items.get(&item).cloned()
                {
                    // Copy-only library source uses the real read-only permission path.
                    it.parent = self.world.inventory.lib_root;
                    it.owner = self.world.inventory.lib_owner;
                    it.owner_mask &= !perm::MODIFY;
                    // (what the agent holds on a Library item: rules::agent_mask)
                    it.everyone_mask = it.owner_mask;
                    self.world.inventory.add_items(vec![it]);
                }
                self.panels.inventory = true;
                self.inventory_ui.show_original(&self.world.inventory, item);
                let target = ScriptTarget { object: Uuid::nil(), item };
                if mode == "lua"
                    && let Some(it) = self.world.inventory.items.get_mut(&item)
                {
                    it.flags = (it.flags & !0xff) | 1;
                    self.demo_script_sources.insert(target, LUA_DEMO_SOURCE.into());
                }
                if syntax_demo {
                    if matches!(
                        mode.as_str(),
                        "large" | "large-no-aids" | "large-no-wrap" | "live-diagnostics" | "optimizations"
                    ) {
                        self.script_editors.demo_wide_window(&self.egui_ctx);
                    }
                    let source: String = if mode == "live-diagnostics" {
                        LIVE_DIAGNOSTICS_DEMO_SOURCE.to_owned()
                    } else if matches!(mode.as_str(), "colors" | "color-picker" | "color-accept" | "color-cancel") {
                        COLORS_DEMO_SOURCE.to_owned()
                    } else if matches!(mode.as_str(), "word-wrap" | "no-word-wrap" | "word-wrap-preferences") {
                        WORD_WRAP_DEMO_SOURCE.to_owned()
                    } else if matches!(mode.as_str(), "completion" | "snippet" | "aids") {
                        COMPLETION_DEMO_SOURCE.to_owned()
                    } else if matches!(mode.as_str(), "large" | "large-no-aids" | "large-no-wrap") {
                        large_script_source()
                    } else if mode == "long" {
                        long_script_source()
                    } else if mode == "slua" {
                        SLUA_DEMO_SOURCE.to_owned()
                    } else {
                        SYNTAX_DEMO_SOURCE.to_owned()
                    };
                    self.demo_script_sources.insert(target, source);
                }
                self.open_script(target);
            }
            if matches!(
                mode.as_str(),
                "object"
                    | "object-readonly"
                    | "object-error"
                    | "object-save"
                    | "object-syntax"
                    | "object-indent"
                    | "object-tabstops"
                    | "object-close-brace"
                    | "object-folding"
                    | "experience"
                    | "experience-save"
                    | "both"
                    | "object-workbench"
                    | "object-preprocessor"
                    | "object-running"
            ) {
                let idx = self
                    .world
                    .objects
                    .iter()
                    // The plaza torus; DemoSim supplies its editable properties.
                    .find(|(_, o)| o.key.local_id == 117 && Some(o.key.region) == self.world.main_region)
                    .map(|(i, _)| i);
                if let Some(idx) = idx {
                    self.build.click_select(&mut self.world, &self.settings.build, Some(idx), false);
                    self.build.open_build(crate::build::Tool::Edit);
                    self.build.tab = 4;
                    self.build.request_contents(&self.world, idx, true);
                    self.flush_build();
                    if let Some(object) = self.world.objects.get(idx).map(|o| o.full_id)
                        && let Some(item) = self
                            .build
                            .contents
                            .objects
                            .get(&object)
                            .and_then(|inv| inv.items.iter().find(|i| i.asset_type == 10))
                            .map(|it| it.item_id)
                    {
                        let target = ScriptTarget { object, item };
                        if mode == "object-readonly"
                            && let Some(inv) = self.build.contents.objects.get_mut(&object)
                            && let Some(script) = inv.items.iter_mut().find(|it| it.item_id == item)
                        {
                            script.owner_mask &= !perm::MODIFY;
                        }
                        if syntax_demo {
                            self.demo_script_sources.insert(target, SYNTAX_DEMO_SOURCE.into());
                        }
                        if mode == "object-running" {
                            // A running reply from the simulator: the pause
                            // icon and the bar's green running dot.
                            self.script_editors.running(target, true, None);
                        }
                        self.open_script(target);
                    }
                }
            }
            if matches!(mode.as_str(), "console" | "live-diagnostics") {
                // The console demo is about the editor: keep the
                // inventory that opened it from covering it.
                self.panels.inventory = false;
            }
            if mode == "live-diagnostics" {
                // Open on Problems so the demo shows the local warning.
                self.script_editors.show_problems();
            }
            if matches!(mode.as_str(), "tabs" | "tabs-overflow" | "tabs-detach" | "split" | "lua-tabs") {
                // An inventory script, then a script of the plaza torus
                // and of another object: all three take tabs in the one
                // editor window, the last opened on show. The overflow
                // mode opens six more objects' scripts, past the bar.
                crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
                let inv = ScriptTarget {
                    object: Uuid::nil(),
                    item: Uuid::from_u128(8102),
                };
                self.demo_script_sources.insert(inv, TABS_INV_SOURCE.into());
                self.open_script(inv);
                let torus = self
                    .world
                    .objects
                    .iter()
                    .find(|(_, o)| o.key.local_id == 117 && Some(o.key.region) == self.world.main_region)
                    .map(|(i, _)| i);
                let other = self
                    .world
                    .objects
                    .iter()
                    .filter(|(_, o)| o.key.local_id != 117 && Some(o.key.region) == self.world.main_region)
                    .min_by_key(|(_, o)| o.key.local_id)
                    .map(|(i, _)| i);
                let mut picks: Vec<(Option<usize>, &str)> = vec![
                    (torus, if mode == "lua-tabs" { LUA_TABS_SOURCE } else { TABS_OBJECT_SOURCE }),
                    (other, TABS_SECOND_SOURCE),
                ];
                if mode == "tabs-overflow" {
                    let taken: Vec<usize> = picks.iter().filter_map(|(i, _)| *i).collect();
                    let mut extra: Vec<(u32, usize)> = self
                        .world
                        .objects
                        .iter()
                        .filter(|(i, o)| !taken.contains(i) && Some(o.key.region) == self.world.main_region)
                        .map(|(i, o)| (o.key.local_id, i))
                        .collect();
                    extra.sort();
                    for (_, idx) in extra.into_iter().take(6) {
                        picks.push((Some(idx), TABS_OBJECT_SOURCE));
                    }
                }
                for (idx, source) in picks {
                    let Some(idx) = idx else { continue };
                    self.build.click_select(&mut self.world, &self.settings.build, Some(idx), false);
                    self.build.open_build(crate::build::Tool::Edit);
                    self.build.tab = 4;
                    self.build.request_contents(&self.world, idx, true);
                    self.flush_build();
                    if let Some(object) = self.world.objects.get(idx).map(|o| o.full_id)
                        && let Some(item) = self
                            .build
                            .contents
                            .objects
                            .get(&object)
                            .and_then(|inv| inv.items.iter().find(|i| i.asset_type == 10))
                            .map(|it| it.item_id)
                    {
                        let target = ScriptTarget { object, item };
                        if mode == "lua-tabs" && source == LUA_TABS_SOURCE {
                            if let Some(it) = self
                                .build
                                .contents
                                .objects
                                .get_mut(&object)
                                .and_then(|inv| inv.items.iter_mut().find(|i| i.item_id == item))
                            {
                                it.flags |= 1;
                            }
                            if let Some(region) = self.world.main_region.and_then(|h| self.world.regions.get_mut(&h)) {
                                region.lua_scripts = true;
                            }
                        }
                        self.demo_script_sources.insert(target, source.into());
                        self.open_script(target);
                    }
                }
            }
        }
        if self.frame_count == 320 && matches!(mode.as_str(), "tabs" | "tabs-overflow" | "tabs-detach" | "split" | "lua-tabs") {
            // The inventory tab is left with an unsaved draft (its dot).
            let inv = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(8102),
            };
            self.script_editors
                .demo_edit(inv, format!("{TABS_INV_SOURCE}// unsaved draft\n"), false);
            if matches!(mode.as_str(), "split" | "lua-tabs") {
                // The first two tabs side by side in the one window
                // (the Lua tab on the right for lua-tabs).
                self.script_editors.demo_split(&self.egui_ctx);
            }
            if mode == "tabs-detach"
                && let Some(target) = self.script_editors.documents.get(1).map(|e| e.target)
            {
                // The middle tab (the torus script) in a window of
                // its own, beside the window holding the rest.
                self.script_editors.detach_tab(&self.egui_ctx, target, None);
            }
        }
        if self.frame_count == 320
            && matches!(
                mode.as_str(),
                "comment-lines" | "comment-block" | "multiline-indent" | "multiline-outdent"
            )
        {
            self.script_editors.demo_selection(&self.egui_ctx, mode == "multiline-outdent");
        }
        if self.frame_count == 300
            && matches!(
                mode.as_str(),
                "preprocessor" | "processed" | "object-preprocessor" | "optimizations"
            )
        {
            crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
            if let Some(mut include) = self.world.inventory.items.get(&Uuid::from_u128(8102)).cloned() {
                include.id = Uuid::from_u128(8103);
                include.name = "library.lsl".into();
                let target = ScriptTarget {
                    object: Uuid::nil(),
                    item: include.id,
                };
                self.world.inventory.add_items(vec![include]);
                self.demo_script_sources.insert(
                    target,
                    "#pragma once\ngreet(integer channel) { llSay(channel, \"Bonjour, Aurora !\"); }".into(),
                );
            }
        }
        if self.frame_count == 320
            && matches!(
                mode.as_str(),
                "search"
                    | "search-left"
                    | "search-inline"
                    | "search-overlay"
                    | "search-outside"
                    | "preferences"
                    | "word-wrap-preferences"
                    | "completion"
                    | "snippet"
                    | "aids"
                    | "help"
                    | "preprocessor"
                    | "processed"
                    | "object-preprocessor"
                    | "preprocessor-error"
                    | "optimizations"
                    | "optimizations-preferences"
                    | "console"
            )
            && let Some(target) = self.script_editors.documents.first().map(|e| e.target)
        {
            self.script_editors
                .demo_tools(target, &self.egui_ctx, &mode, &mut self.settings.script_editor);
        }
        if self.frame_count == 430 && matches!(mode.as_str(), "processed" | "optimizations") {
            self.script_editors.demo_processed(&self.egui_ctx);
        }
        if self.frame_count == 320
            && matches!(
                mode.as_str(),
                "indent"
                    | "object-indent"
                    | "tabstops"
                    | "object-tabstops"
                    | "experience"
                    | "experience-save"
                    | "close-brace"
                    | "object-close-brace"
            )
            && let Some(target) = self.script_editors.documents.first().map(|e| e.target)
        {
            if matches!(mode.as_str(), "close-brace" | "object-close-brace") {
                self.script_editors
                    .demo_close_brace(target, &self.egui_ctx, mode == "object-close-brace");
            } else if matches!(mode.as_str(), "tabstops" | "object-tabstops") {
                self.script_editors.demo_tabstops(target, &self.egui_ctx);
            } else if matches!(mode.as_str(), "indent" | "object-indent") {
                self.script_editors.demo_indent(target, &self.egui_ctx, mode == "object-indent");
            } else if let Some(action) = self.script_editors.demo_experience(target, Uuid::from_u128(9001)) {
                self.apply_script_action(action);
            }
        }
        if self.frame_count == 320 && mode == "lua" {
            let target = ScriptTarget {
                object: Uuid::nil(),
                item: Uuid::from_u128(8102),
            };
            if let Some(action) = self
                .script_editors
                .demo_edit(target, LUA_DEMO_SOURCE.replace("Avatar", "Aurora"), true)
            {
                self.apply_script_action(action);
            }
        }
        // save-status edits after the world shows, so the save button's
        // spinner can be caught on screen; the others save through the
        // loading overlay.
        if (self.frame_count == 320 && matches!(mode.as_str(), "error" | "error-hover" | "object-error" | "save" | "object-save"))
            || (self.frame_count == 800 && mode == "save-status")
        {
            let target = if matches!(mode.as_str(), "object-error" | "object-save") {
                let Some(target) = self
                    .script_editors
                    .documents
                    .iter()
                    .find(|e| !e.target.object.is_nil())
                    .map(|e| e.target)
                else {
                    return;
                };
                target
            } else {
                ScriptTarget {
                    object: Uuid::nil(),
                    item: Uuid::from_u128(8102),
                }
            };
            let source = if matches!(mode.as_str(), "error" | "error-hover" | "object-error") {
                DEFAULT_SOURCE.replace("llSay(0, \"Hello, Avatar!\");", "AURORA_DEMO_SYNTAX_ERROR")
            } else {
                DEFAULT_SOURCE.replace("Hello, Avatar!", "Bonjour, Aurora !")
            };
            if let Some(action) = self.script_editors.demo_edit(target, source, true) {
                self.apply_script_action(action);
            }
        }
        if self.frame_count == 360
            && matches!(
                mode.as_str(),
                "save" | "object-save" | "experience-save" | "preprocessor" | "processed" | "object-preprocessor" | "optimizations"
            )
        {
            let Some(target) = self.script_editors.documents.first().map(|e| e.target) else {
                return;
            };
            if self.script_editors.demo_close_clean(target) {
                // A listing may redact the asset UUID after a successful save.
                // Reopening must still load the saved source via the item.
                if target.object.is_nil() {
                    if let Some(item) = self.world.inventory.items.get_mut(&target.item) {
                        item.asset_id = Uuid::nil();
                    }
                } else if let Some(inv) = self.build.contents.objects.get_mut(&target.object)
                    && let Some(item) = inv.items.iter_mut().find(|i| i.item_id == target.item)
                {
                    item.asset_id = Uuid::nil();
                }
                self.open_script(target);
                log::info!("demo scripts: reopened saved source with a hidden asset UUID");
            }
        }
    }

    fn script_info(&self, target: ScriptTarget) -> Option<ScriptInfo> {
        Self::script_info_in(&self.world, &self.build, target)
    }

    fn script_info_in(world: &crate::world::World, build: &crate::build::BuildTool, target: ScriptTarget) -> Option<ScriptInfo> {
        if target.object.is_nil() {
            let inv = &world.inventory;
            let it = inv.items.get(&target.item).filter(|it| it.asset_type == 10)?;
            let library = !inv.lib_root.is_nil() && crate::world::inventory::actions::under(inv, it.id, inv.lib_root);
            let (can_read, can_edit) = permissions(rules::held(inv, it), library, world.god_level);
            Some(ScriptInfo {
                name: it.name.clone(),
                container: inv.folders.get(&it.parent).map_or_else(String::new, |f| f.info.name.clone()),
                folder: it.parent,
                handle: world.main_region.unwrap_or_default(),
                owner: it.owner,
                asset: it.asset_id,
                can_read,
                can_edit,
                history_owned: !it.group_owned
                    && personal_script(world.agent_id, it.owner, it.creator)
                    && permissions(rules::held(inv, it), library, 0).1,
                flags: it.flags,
            })
        } else {
            let idx = world.objects.index_of_uuid(&target.object)?;
            let object = world.objects.get(idx)?;
            let it = build
                .contents
                .objects
                .get(&target.object)?
                .items
                .iter()
                .find(|it| it.item_id == target.item && it.asset_type == 10)?;
            let group = world.groups.group(&it.group_id).filter(|_| !it.group_id.is_nil());
            let mask = rules::task_script_mask(
                it,
                world.agent_id,
                group.is_some(),
                group.is_some_and(|g| g.powers & GP_OBJECT_MANIPULATE != 0),
            );
            let modify = !task_script_refused(build, world, target.object);
            let (can_read, can_edit) = task_permissions(mask, world.god_level);
            Some(ScriptInfo {
                name: it.name.clone(),
                container: build.props.get(&target.object).map_or_else(String::new, |p| p.name.clone()),
                folder: Uuid::nil(),
                handle: object.key.region,
                owner: it.owner_id,
                asset: it.asset_id,
                can_read: can_read && modify,
                can_edit: can_edit && modify,
                history_owned: !it.group_owned
                    && personal_script(world.agent_id, it.owner_id, it.creator_id)
                    && modify
                    && task_permissions(mask, 0).1,
                flags: it.flags,
            })
        }
    }

    pub(super) fn open_script(&mut self, target: ScriptTarget) {
        self.open_script_from(target, None);
    }

    pub(super) fn open_script_from(&mut self, target: ScriptTarget, owner: Option<egui::Id>) {
        if self.world.rlva.has("viewscript") {
            self.rlva_view_blocked(10);
            return;
        }
        // LLTaskLSLBridge::openItem (llpanelobjectinventory.cpp): the scripts
        // of an attachment that cannot be taken off stay closed.
        if self
            .world
            .objects
            .index_of_uuid(&target.object)
            .is_some_and(|i| self.world.rlva_locked_attachment(i))
        {
            self.rlva_view_blocked(10);
            return;
        }
        if task_script_refused(&self.build, &self.world, target.object) {
            self.world.system_notice(
                aurora_i18n::tr!("script-object-no-modify"),
                crate::world::notice_topics::Topic::Items,
            );
            return;
        }
        let Some(info) = self.script_info(target) else { return };
        let container = info.container.clone();
        let folder = info.folder;
        let request = self
            .script_editors
            .open(target, info.name, info.can_read, info.can_edit, info.flags);
        if let Some(editor) = self.script_editors.documents.iter_mut().find(|e| e.target == target) {
            editor.inventory_owner = owner;
            editor.container = container;
            editor.container_folder = folder;
        }
        if let Some(request) = request {
            // an SLua script, or one that may become one: its keywords are
            // read while the source loads, not on the frame that draws it
            if aurora_net::scripts::is_slua_item(info.flags) || self.world.main().is_some_and(|r| r.lua_scripts) {
                crate::lsl_keywords::warm_lua();
            }
            self.send(NetCommand::LoadScript {
                request,
                target,
                handle: info.handle,
                owner: info.owner,
                asset: info.asset,
            });
            if let Some(action) = self.script_editors.load_experiences(target) {
                self.apply_script_action(action);
            }
            if !target.object.is_nil() {
                self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                    handle: info.handle,
                    object_id: target.object,
                    item_id: target.item,
                }));
            }
        }
    }

    pub(super) fn script_history_scope(&self) -> Option<crate::ui::scripts::HistoryScope> {
        if !self.in_world() || self.world.agent_id.is_nil() || (self.demo && !history_demo()) {
            return None;
        }
        let grid = if self.demo {
            "demo".into()
        } else {
            crate::world::social_history::grid_key(&self.settings.grid, &self.settings.custom_login_uri)
        };
        Some(crate::ui::scripts::HistoryScope::new(self.world.agent_id, grid, self.demo))
    }

    fn script_history_allowed(&self, target: ScriptTarget, info: &ScriptInfo) -> bool {
        history_eligible(
            info,
            self.world.rlva.has("viewscript"),
            self.world.rlva_can_save_script(target.object),
        )
    }

    pub(super) fn show_scripts(&mut self, ctx: &egui::Context, p: &Palette) {
        let scope = self.script_history_scope();
        let available = scope.is_some();
        self.script_editors.set_history_scope(scope.clone());
        self.script_editors.agent = self.world.agent_id;
        self.script_editors.agent_name = self.world.social.name_of(&self.world.agent_id);
        // shortcut: the agent's region, not the object's (have_lua_enabled); fine
        // until objects in a neighbour region are edited across a SLua border
        self.script_editors.lua_scripts = self.world.main().is_some_and(|r| r.lua_scripts);
        let rights: Vec<_> = self
            .script_editors
            .documents
            .iter()
            .map(|e| (e.target, self.script_info(e.target)))
            .collect();
        for (target, info) in rights {
            let history = available && info.as_ref().is_some_and(|info| self.script_history_allowed(target, info));
            if let Some(e) = self.script_editors.documents.iter_mut().find(|e| e.target == target) {
                e.can_read = info.as_ref().is_some_and(|i| i.can_read);
                e.can_edit = info.as_ref().is_some_and(|i| i.can_edit);
                e.can_reset = info.is_some() && !target.object.is_nil();
                e.history_allowed = history && scope.as_ref().is_some_and(|s| e.history_baseline_is(s));
                if let Some(info) = info {
                    e.name = info.name;
                    // The breadcrumb's container follows a rename of
                    // the object or folder while the script is open,
                    // and a move to another folder with it.
                    e.container = info.container;
                    e.container_folder = info.folder;
                }
            }
        }
        // What scripts said since the last frame joins the editors'
        // output console before they draw (the login screen feeds
        // the same buffer the same way).
        self.script_editors.console_from(&self.world.script_debug.console);
        for action in self
            .script_editors
            .show(ctx, p, &mut self.settings.script_editor, &mut self.settings.build.color_picker)
        {
            self.apply_script_action(action);
        }
        let write_failed = self
            .script_editors
            .show_history(ctx, p, &self.settings.script_editor, self.demo && history_demo());
        if self.script_editors.take_history_key_notice() {
            // No system wallet: say so once per session, with the
            // reason, instead of the generic warning at every save.
            self.world.system_notice(
                aurora_i18n::tr!("script-history-no-wallet"),
                crate::world::notice_topics::Topic::Warning,
            );
        } else if write_failed {
            self.world.system_notice(
                aurora_i18n::tr!("script-history-write-failed"),
                crate::world::notice_topics::Topic::Warning,
            );
        }
        // the copies of the unsaved scripts (ui/scripts/backup.rs)
        self.sync_script_backup_dir();
        self.script_editors.back_up();
        self.script_editors.show_debug(ctx, p, &mut self.world.script_debug);
    }

    pub(super) fn apply_script_action(&mut self, action: Action) {
        match action {
            Action::Debug => self.script_editors.open_debug(),
            Action::SelectObject(object) => {
                // The breadcrumb container's click: select the object
                // and open it in the Edit tool, contents showing —
                // only once the selection actually took (Replace or
                // an RLVa-kept object refuses it, leaving the
                // previous selection in Edit).
                if let Some(idx) = self.world.objects.index_of_uuid(&object)
                    && self.build.click_select(&mut self.world, &self.settings.build, Some(idx), false)
                {
                    self.build.open_build(crate::build::Tool::Edit);
                    self.build.tab = 4;
                    self.build.request_contents(&self.world, idx, true);
                    self.flush_build();
                }
            }
            Action::OpenFolder(folder) => {
                // The breadcrumb folder crumb's click: show the
                // folder in the inventory, selected and expanded.
                if self.world.inventory.folders.contains_key(&folder) {
                    self.inventory_ui.show_folder(&self.world.inventory, folder);
                    crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                }
            }
            Action::LocalHistory(target) => {
                if self
                    .script_info(target)
                    .as_ref()
                    .is_some_and(|info| self.script_history_allowed(target, info))
                    && let Some(scope) = self.script_history_scope()
                {
                    self.script_editors.set_history_scope(Some(scope));
                    self.script_editors.open_history(&self.egui_ctx, target);
                }
            }
            Action::Rename { target, name } => {
                // Permissions are rechecked when the UI action is executed.
                if self.script_info(target).is_some_and(|info| info.can_edit) {
                    if target.object.is_nil() {
                        let inv = &self.world.inventory;
                        if rules::renameable(inv, target.item)
                            && let Ok(change) = rules::patch(inv, target.item, aurora_llsd::llsd_map! { "name" => name })
                        {
                            self.edit_inventory(change, false, Uuid::nil());
                        }
                    } else if let Some(idx) = self.world.objects.index_of_uuid(&target.object) {
                        self.build.rename_item(&self.world, idx, target.item, &name);
                    }
                }
            }
            Action::Include { request, name } => {
                // of the scripts of that name, the one the include may use
                // most (FSLSLPreprocessor::findInventoryByName takes the
                // first one); read on a user action (a save or a preview)
                let inv = &self.world.inventory;
                let found = inv
                    .items
                    .values()
                    .filter(|item| item.asset_type == 10 && item.name == name)
                    .map(|item| {
                        let library = !inv.lib_root.is_nil() && crate::world::inventory::actions::under(inv, item.id, inv.lib_root);
                        (
                            item.id,
                            include_use(
                                crate::world::inventory::actions::held(inv, item),
                                library,
                                item.creator,
                                self.world.agent_id,
                            ),
                        )
                    })
                    .max_by_key(|(_, use_)| *use_);
                let target = found.filter(|(_, use_)| *use_ >= IncludeUse::Source).map(|(item, use_)| {
                    let target = ScriptTarget { object: Uuid::nil(), item };
                    (target, use_)
                });
                let info = target.and_then(|(target, use_)| {
                    self.script_info(target)
                        .filter(|info| info.can_read)
                        .map(|info| (target, use_, info))
                });
                if let Some((target, use_, info)) = info {
                    // __ASSETID__: the asset only of a full permission script
                    let asset = if use_ == IncludeUse::SourceAndAsset {
                        info.asset
                    } else {
                        Uuid::nil()
                    };
                    self.script_editors.include_asset(request, asset);
                    self.send(NetCommand::LoadScript {
                        request,
                        target,
                        handle: info.handle,
                        owner: info.owner,
                        asset: info.asset,
                    });
                } else {
                    let reason = if found.is_some_and(|(_, use_)| use_ == IncludeUse::NoTransfer) {
                        aurora_i18n::tr!("script-preproc-include-no-transfer", name = name)
                    } else {
                        aurora_i18n::tr!("script-preproc-include-missing", name = name)
                    };
                    self.script_editors.loaded(
                        request,
                        ScriptTarget {
                            object: Uuid::nil(),
                            item: Uuid::nil(),
                        },
                        Err(reason),
                    );
                }
            }
            Action::SettingsChanged => {
                if !self.demo {
                    self.settings.save();
                }
            }
            Action::Paste(field) => self.text_menu.paste_into(&self.egui_ctx, field),
            Action::Save {
                request,
                target,
                options,
                source,
            } => {
                // LLLiveLSLEditor::saveIfNeeded: a locked attachment's script
                // is not saved, and the editor keeps its text
                if !self.world.rlva_can_save_script(target.object) {
                    let blocked = aurora_i18n::tr!("rlva-blocked");
                    self.script_editors.saved(request, target, &Err(blocked.into()));
                    self.world.system_notice(blocked, crate::world::notice_topics::Topic::Warning);
                    return;
                }
                let Some(info) = self.script_info(target).filter(|i| i.can_edit) else {
                    self.script_editors
                        .saved(request, target, &Err(aurora_i18n::tr!("script-no-permission").into()));
                    return;
                };
                self.send(NetCommand::SaveScript {
                    request,
                    target,
                    handle: info.handle,
                    options,
                    source,
                });
            }
            Action::Experiences { request, target } => {
                if let Some(info) = self.script_info(target).filter(|i| i.can_read) {
                    self.send(NetCommand::LoadScriptExperiences {
                        request,
                        target,
                        handle: info.handle,
                    });
                }
            }
            Action::Reload { request, target } => {
                if let Some(action) = self.script_editors.load_experiences(target) {
                    self.apply_script_action(action);
                }
                let Some(info) = self.script_info(target).filter(|i| i.can_read) else {
                    self.script_editors
                        .loaded(request, target, Err(aurora_i18n::tr!("script-no-permission").into()));
                    return;
                };
                self.script_editors.begin_load_clear_epoch(target);
                self.send(NetCommand::LoadScript {
                    request,
                    target,
                    handle: info.handle,
                    owner: info.owner,
                    asset: info.asset,
                });
            }
            Action::Running { target, running } => {
                self.script_editors.request_running(target, running);
                if let Some(info) = self.script_info(target).filter(|i| i.can_edit) {
                    self.send(NetCommand::Build(BuildCmd::SetScriptRunning {
                        handle: info.handle,
                        object_id: target.object,
                        item_id: target.item,
                        running,
                    }));
                    self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                        handle: info.handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                }
            }
            Action::Reset(target) => {
                if let Some(info) = self.script_info(target).filter(|_| !target.object.is_nil()) {
                    self.send(NetCommand::Build(BuildCmd::ScriptReset {
                        handle: info.handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                    self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                        handle: info.handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                }
            }
            Action::QueryRunning(target) => {
                if let Some(info) = self.script_info(target).filter(|i| i.can_read) {
                    self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                        handle: info.handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                }
            }
        }
    }

    /// AURORA_DEMO_EDITOR_SYNC=1|<port>: the sync turned on for the run,
    /// the demo script sent to the external editor, and a local editor
    /// (aurora_editor_sync::demo_client) that proves itself, follows it and
    /// gets the result of a save with an error. Everything stays on
    /// 127.0.0.1.
    pub(super) fn demo_editor_sync_steps(&mut self) {
        use aurora_editor_sync::demo_client::Seen;
        if !self.demo {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_EDITOR_SYNC") else {
            return;
        };
        let target = ScriptTarget {
            object: Uuid::nil(),
            item: Uuid::from_u128(8102),
        };
        if self.frame_count == 280 {
            self.panels.perf = false;
            // for the run: the demo never saves the settings
            self.settings.script_editor.websocket_sync = true;
            if let Ok(port) = mode.parse::<u16>()
                && port >= 1024
            {
                self.settings.script_editor.websocket_port = port;
            }
            crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
            self.open_script(target);
        }
        if self.frame_count == 300 {
            self.script_editors.demo_external(target);
        }
        if self.frame_count > 300
            && self.editor_sync.demo.is_none()
            && let Some(port) = self.editor_sync.port()
        {
            self.editor_sync.demo = Some(aurora_editor_sync::demo_client::spawn(self.net.runtime(), port));
        }
        let seen: Vec<Seen> = self.editor_sync.demo.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for seen in seen {
            log::info!("demo editor sync: {seen:?}");
            let title = match seen {
                Seen::Followed { success: true, .. } => {
                    // a save with an error: its result goes to the editor
                    let source = DEFAULT_SOURCE.replace("llSay(0, \"Hello, Avatar!\");", "AURORA_DEMO_SYNTAX_ERROR");
                    if let Some(action) = self.script_editors.demo_edit(target, source, true) {
                        self.apply_script_action(action);
                    }
                    aurora_i18n::tr!("script-sync-demo-followed").to_owned()
                }
                Seen::Compiled {
                    diagnostics, first_row, ..
                } => aurora_i18n::tr!(
                    "script-sync-demo-compiled",
                    count = diagnostics as i64,
                    row = first_row.unwrap_or(0)
                ),
                _ => continue,
            };
            self.world.notifications.push(
                crate::world::notifications::Kind::Info,
                title,
                "",
                crate::world::notifications::Data::None,
            );
        }
    }

    /// Once a frame: the external script editor sync (editor_sync.rs).
    pub(super) fn update_editor_sync(&mut self) {
        let compiled = self.script_editors.take_compiled();
        let settings = &self.settings.script_editor;
        let in_world = self.in_world() && !self.world.agent_id.is_nil();
        let agent_name = self
            .world
            .login
            .as_ref()
            .map(|l| crate::editor_sync::agent_name(&l.first_name, &l.last_name))
            .unwrap_or_else(|| self.world.social.name_of(&self.world.agent_id));
        let frame = crate::editor_sync::Frame {
            enabled: settings.websocket_sync,
            port: settings.websocket_port,
            forward_debug: settings.websocket_forward_debug,
            logged_in: in_world,
            scripts: self.script_editors.synced().collect(),
            compiled,
            hello: aurora_editor_sync::Hello {
                viewer_name: "Aurora Viewer".into(),
                viewer_version: aurora_version::version().to_owned(),
                agent_id: self.world.agent_id,
                agent_name,
                syntax_id: crate::lsl_keywords::current_id().unwrap_or_default(),
                commands: false,
            },
            now: std::time::Instant::now(),
        };
        let objects = &self.world.objects;
        let root = |prim: Uuid| {
            let idx = objects.index_of_uuid(&prim)?;
            objects.get(objects.linkset_root(idx)).map(|o| o.full_id)
        };
        let tips = self
            .editor_sync
            .update(self.net.runtime(), frame, &mut self.world.editor_sync_chat, root);
        self.world.editor_sync_chat.on = self.editor_sync.wants_chat(settings.websocket_forward_debug);
        for tip in tips {
            // ExternalEditorServerStarted / Failed / Stopped
            let title = match tip {
                crate::editor_sync::Tip::Started(port) => aurora_i18n::tr!("script-sync-started", port = port.to_string()),
                crate::editor_sync::Tip::Failed(port) => aurora_i18n::tr!("script-sync-failed", port = port.to_string()),
                crate::editor_sync::Tip::Stopped => aurora_i18n::tr!("script-sync-stopped").into(),
            };
            self.world.notifications.push(
                crate::world::notifications::Kind::Info,
                title,
                "",
                crate::world::notifications::Data::None,
            );
        }
    }

    pub(super) fn script_saved(&mut self, request: Uuid, target: ScriptTarget, result: Result<ScriptSaved, String>) {
        let recording = self.settings.script_editor.local_history || self.demo && history_demo();
        let capture = if result.is_ok() && recording {
            let info = self.script_info(target);
            history_capture(
                recording,
                self.script_history_scope(),
                info.as_ref(),
                self.world.rlva.has("viewscript"),
                self.world.rlva_can_save_script(target.object),
                usize::from(self.settings.script_editor.local_history_limit),
            )
            .map(|(scope, limit)| (&self.egui_ctx, scope, limit))
        } else {
            None
        };
        if !self.script_editors.saved_with_history(request, target, &result, capture) {
            return;
        }
        if let Some(running) = self.script_editors.take_running_correction(target) {
            if let Some(info) = self.script_info(target).filter(|info| info.can_edit) {
                self.send(NetCommand::Build(BuildCmd::SetScriptRunning {
                    handle: info.handle,
                    object_id: target.object,
                    item_id: target.item,
                    running,
                }));
            } else {
                self.script_editors.running_unavailable(target, running);
            }
        }
        if let Ok(saved) = result {
            if target.object.is_nil() {
                if let Some(mut item) = self.world.inventory.items.get(&target.item).cloned() {
                    item.asset_id = saved.asset;
                    self.world.inventory.add_items(vec![item]);
                }
                if !self.demo {
                    self.send(NetCommand::FetchItems {
                        items: vec![target.item],
                        owner: self.world.agent_id,
                    });
                }
            } else {
                if let Some(inv) = self.build.contents.objects.get_mut(&target.object)
                    && let Some(item) = inv.items.iter_mut().find(|it| it.item_id == target.item)
                {
                    item.asset_id = saved.asset;
                }
                if let Some(idx) = self.world.objects.index_of_uuid(&target.object) {
                    self.build.request_contents(&self.world, idx, true);
                    let handle = self.world.objects.get(idx).map(|o| o.key.region).unwrap_or_default();
                    self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                        handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                    self.flush_build();
                }
            }
        }
    }

    pub(super) fn demo_script_command(&mut self, cmd: &NetCommand) -> bool {
        match cmd {
            NetCommand::LoadScriptExperiences { request, target, .. } => {
                use aurora_net::scripts::experiences::{ScriptExperience, ScriptExperiences};
                let selected = self.demo_script_experiences.get(target).copied().unwrap_or_default();
                self.on_app_event(NetEvent::ScriptExperiences {
                    request: *request,
                    target: *target,
                    result: ScriptExperiences {
                        associated: Ok(selected),
                        available: Ok(vec![ScriptExperience {
                            id: Uuid::from_u128(9001),
                            name: aurora_i18n::tr!("script-experience-demo").into(),
                            selectable: true,
                        }]),
                    },
                });
            }
            NetCommand::LoadScript { request, target, .. } => {
                let source = self
                    .demo_script_sources
                    .get(target)
                    .cloned()
                    .unwrap_or_else(|| DEFAULT_SOURCE.into());
                self.on_app_event(NetEvent::ScriptLoaded {
                    request: *request,
                    target: *target,
                    result: Ok(source),
                });
            }
            NetCommand::SaveScript {
                request,
                target,
                source,
                options,
                ..
            } => {
                // A named marker simulates a server diagnostic in demo mode;
                // this is deliberately not a local LSL compiler.
                let compiled = !source.contains("AURORA_DEMO_SYNTAX_ERROR");
                log::info!("demo scripts: saved {} for target {}", target.item, options.compile.name());
                let asset = Uuid::new_v4();
                self.demo_script_sources.insert(*target, source.clone());
                self.demo_script_experiences.insert(*target, options.experience);
                self.build_demo
                    .save_script(*target, asset, compiled && options.running, options.compile);
                let result = Ok(ScriptSaved {
                    asset,
                    compiled,
                    checked: true,
                    errors: if compiled {
                        vec![]
                    } else {
                        vec!["(5, 9) : ERROR : Syntax error".into()]
                    },
                });
                self.on_app_event(NetEvent::ScriptSaved {
                    request: *request,
                    target: *target,
                    result,
                });
            }
            _ => return false,
        }
        true
    }
}

/// LLTaskLSLBridge::openItem: a script in an object opens only when the
/// object may be modified. Checked once per open, on the root's flags.
fn task_script_refused(build: &crate::build::BuildTool, world: &crate::world::World, object: Uuid) -> bool {
    !object.is_nil()
        && world
            .objects
            .index_of_uuid(&object)
            .is_some_and(|idx| !build.can_modify(world, idx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_requires_both_personal_ownership_and_authorship() {
        let agent = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        assert!(personal_script(agent, agent, agent));
        assert!(!personal_script(agent, other, agent));
        assert!(!personal_script(agent, agent, other));
        assert!(!personal_script(Uuid::nil(), Uuid::nil(), Uuid::nil()));
    }

    fn history_info(history_owned: bool) -> ScriptInfo {
        ScriptInfo {
            name: "Test".into(),
            container: String::new(),
            folder: Uuid::nil(),
            handle: 0,
            owner: Uuid::from_u128(1),
            asset: Uuid::from_u128(2),
            can_read: true,
            can_edit: true,
            history_owned,
            flags: 0,
        }
    }

    #[test]
    fn history_capture_allows_eligible_inventory_and_prim_scripts() {
        use crate::ui::scripts::HistoryScope;

        let scope = HistoryScope::new(Uuid::from_u128(1), "demo".into(), true);
        // Inventory and prim scripts decide on the same ScriptInfo fields:
        // script_info derives history_owned for both shapes.
        let info = history_info(true);
        assert_eq!(
            history_capture(true, Some(scope.clone()), Some(&info), false, true, 50),
            Some((scope.clone(), 50))
        );
        assert!(history_eligible(&info, false, true));
        assert_eq!(
            history_capture(true, Some(scope), Some(&info), false, true, 7).map(|(_, limit)| limit),
            Some(7)
        );
    }

    #[test]
    fn history_capture_refuses_recording_off_and_revoked_permission() {
        use crate::ui::scripts::HistoryScope;

        let scope = HistoryScope::new(Uuid::from_u128(1), "demo".into(), true);
        let info = history_info(true);
        assert!(
            history_capture(false, Some(scope.clone()), Some(&info), false, true, 50).is_none(),
            "recording off"
        );
        assert!(
            history_capture(true, Some(scope.clone()), Some(&history_info(false)), false, true, 50).is_none(),
            "not personally owned and authored"
        );
        assert!(
            history_capture(true, Some(scope.clone()), Some(&info), true, true, 50).is_none(),
            "viewscript blocked"
        );
        assert!(
            history_capture(true, Some(scope.clone()), Some(&info), false, false, 50).is_none(),
            "cannot save"
        );
        assert!(history_capture(true, None, Some(&info), false, true, 50).is_none(), "no scope");
        assert!(
            history_capture(true, Some(scope), None, false, true, 50).is_none(),
            "no such script"
        );
    }

    /// `history_owned` through the real derivation for inventory scripts:
    /// only a personally owned and created script this account may modify
    /// qualifies (the creators' permissions test shapes).
    #[test]
    fn history_owned_for_inventory_scripts() {
        use aurora_net::inventory::InvItem;

        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
        let item = |id: u128, parent: Uuid, owner: Uuid, creator: Uuid, owner_mask: u32, everyone_mask: u32, group_owned: bool| InvItem {
            id: Uuid::from_u128(id),
            parent,
            name: "Test".into(),
            asset_type: 10,
            owner,
            creator,
            owner_mask,
            everyone_mask,
            group_owned,
            ..Default::default()
        };
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = me;
        crate::world::inventory::demo::seed(&mut world.inventory, me);
        world.inventory.owner = me;
        let lib_folder = world.inventory.lib_root;
        let mut add = |it: InvItem| {
            world.inventory.items.insert(it.id, it);
        };
        add(item(91, Uuid::nil(), me, me, full, 0, false));
        add(item(92, Uuid::nil(), me, me, full, 0, true));
        add(item(93, Uuid::nil(), other, other, full, full, false));
        add(item(94, lib_folder, me, me, full, 0, false));
        add(item(95, Uuid::nil(), me, me, perm::COPY | perm::TRANSFER, 0, false));
        add(item(96, Uuid::nil(), me, me, perm::MODIFY | perm::TRANSFER, 0, false));
        add(item(97, Uuid::nil(), me, me, perm::COPY | perm::MODIFY, 0, false));
        let build = crate::build::BuildTool::default();
        let owned = |id: u128| {
            App::script_info_in(
                &world,
                &build,
                ScriptTarget {
                    object: Uuid::nil(),
                    item: Uuid::from_u128(id),
                },
            )
            .map(|info| info.history_owned)
        };
        assert_eq!(owned(91), Some(true), "own full-permission script");
        assert_eq!(owned(92), Some(false), "group-owned");
        assert_eq!(owned(93), Some(false), "someone else's, even if editable through everyone");
        assert_eq!(owned(94), Some(false), "Library item");
        assert_eq!(owned(95), Some(false), "no modify");
        assert_eq!(owned(96), Some(false), "no copy");
        assert_eq!(owned(97), Some(true), "no transfer: local sealed recording needs no transfer right");
    }

    /// The same derivation for a script inside a prim, through
    /// `script_info` itself.
    #[test]
    fn history_owned_for_prim_scripts() {
        use aurora_net::build::TaskItem;

        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(118)).unwrap();
        let object_id = world.objects.get(idx).unwrap().full_id;
        // Only the items' own rights should decide: make the root modifiable.
        let root = crate::build::root_of(&world, idx);
        world.objects.get_mut_untracked(root).unwrap().update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
        let (me, other) = (Uuid::from_u128(7), Uuid::from_u128(8));
        world.agent_id = me;
        let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
        let task_item = |id: u128, creator: Uuid, owner_id: Uuid, group_owned: bool, mask: u32| TaskItem {
            item_id: Uuid::from_u128(id),
            creator_id: creator,
            owner_id,
            group_owned,
            base_mask: mask,
            owner_mask: mask,
            group_mask: mask,
            everyone_mask: mask,
            next_owner_mask: mask,
            asset_type: 10,
            name: "Test".into(),
            ..Default::default()
        };
        let mut build = crate::build::BuildTool::default();
        let mut contents = crate::build::contents::TaskInventory::default();
        contents.items = vec![
            task_item(201, me, me, false, full),
            task_item(202, me, me, true, full),
            task_item(203, other, me, false, full),
            task_item(204, me, me, false, perm::COPY | perm::TRANSFER),
            task_item(205, me, other, false, full),
            task_item(206, me, me, false, perm::MODIFY | perm::TRANSFER),
        ];
        build.contents.objects.insert(object_id, contents);
        let owned = |id: u128| {
            App::script_info_in(
                &world,
                &build,
                ScriptTarget {
                    object: object_id,
                    item: Uuid::from_u128(id),
                },
            )
            .map(|info| info.history_owned)
        };
        assert_eq!(owned(201), Some(true), "own full-permission prim script");
        assert_eq!(owned(202), Some(false), "group-owned");
        assert_eq!(owned(203), Some(false), "created by someone else");
        assert_eq!(owned(204), Some(false), "no modify");
        assert_eq!(owned(205), Some(false), "someone else's prim script, created by me");
        assert_eq!(owned(206), Some(false), "no copy");
        // A prim that may not be modified records nothing, even for
        // one's own script inside it.
        world.objects.get_mut_untracked(root).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
        assert_eq!(
            App::script_info_in(
                &world,
                &build,
                ScriptTarget {
                    object: object_id,
                    item: Uuid::from_u128(201),
                },
            )
            .map(|info| info.history_owned),
            Some(false),
            "the prim may not be modified"
        );
    }

    #[test]
    fn script_source_requires_copy_and_modify_except_read_only_library() {
        assert_eq!(permissions(perm::COPY | perm::MODIFY, false, 0), (true, true));
        assert_eq!(permissions(perm::COPY, false, 0), (false, false));
        assert_eq!(permissions(perm::MODIFY, false, 0), (false, false));
        assert_eq!(permissions(perm::COPY, true, 0), (true, false));
        assert_eq!(permissions(perm::COPY | perm::MODIFY, true, 0), (true, false));
        // any god reads any script; only from GOD_MAINTENANCE does it edit
        // one without modify (LLAgent::allowOperation), OpenSim's 200 to 249 not
        for level in [1, 200, 225, rules::GOD_MAINTENANCE - 1] {
            assert_eq!(permissions(0, false, level), (true, false), "level {level}");
            assert_eq!(permissions(perm::COPY | perm::MODIFY, false, level), (true, true), "level {level}");
        }
        assert_eq!(permissions(0, false, rules::GOD_MAINTENANCE), (true, true));
        assert_eq!(
            permissions(0, true, rules::GOD_MAINTENANCE),
            (true, false),
            "the library stays read only"
        );
        // a script inside an object: any god reads and edits it
        // (LLLiveLSLEditor), a resident needs copy and modify
        for level in [1, 200, 225, rules::GOD_MAINTENANCE] {
            assert_eq!(task_permissions(0, level), (true, true), "level {level}");
        }
        assert_eq!(task_permissions(perm::COPY, 0), (false, false));
        assert_eq!(task_permissions(perm::COPY | perm::MODIFY, 0), (true, true));
    }

    /// A copy of the unsaved text (ui/scripts/backup.rs) is kept only for a
    /// script its editor may edit: the editing right of [`permissions`],
    /// read from the agent's mask (rules::agent_mask).
    #[test]
    fn an_unsaved_script_is_copied_only_when_it_may_be_edited() {
        use aurora_net::inventory::InvItem;
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
        let item = |owner: Uuid, owner_mask: u32, everyone_mask: u32, group_owned: bool| InvItem {
            owner,
            owner_mask,
            everyone_mask,
            group_owned,
            asset_type: 10,
            ..Default::default()
        };
        let copied = |it: &InvItem, library: bool| permissions(rules::agent_mask(it, me), library, 0).1;
        assert!(copied(&item(me, full, 0, false), false), "full permissions");
        assert!(
            copied(&item(me, perm::COPY | perm::MODIFY, 0, false), false),
            "no transfer, as the Legacy Viewer"
        );
        assert!(!copied(&item(me, perm::MODIFY | perm::TRANSFER, 0, false), false), "no copy");
        assert!(!copied(&item(me, perm::COPY | perm::TRANSFER, 0, false), false), "no modify");
        assert!(!copied(&item(other, full, 0, false), false), "someone else's, nothing for everyone");
        assert!(copied(&item(other, 0, full, false), false), "someone else's, editable by everyone");
        assert!(!copied(&item(me, full, 0, true), false), "group-owned: the everyone mask");
        assert!(!copied(&item(other, 0, full, false), true), "a Library script is read only");
        // in an object: copy and modify, as for opening it
        assert!(task_permissions(perm::COPY | perm::MODIFY, 0).1);
        assert!(!task_permissions(perm::COPY, 0).1 && !task_permissions(perm::MODIFY, 0).1);
    }

    /// The editor sync (editor_sync.rs) offers a script to an outside
    /// editor only when it was sent to the external editor while it may be
    /// edited: `Synced::can_edit` is the editing right of [`permissions`]
    /// (LLScriptEdCore's external editor button, enabled with the editor),
    /// the agent's mask from rules::agent_mask, as the export itself.
    #[test]
    fn a_script_is_offered_to_the_editor_sync_only_when_it_may_be_edited() {
        use aurora_net::inventory::InvItem;
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
        let item = |owner: Uuid, owner_mask: u32, everyone_mask: u32, group_owned: bool| InvItem {
            owner,
            owner_mask,
            everyone_mask,
            group_owned,
            asset_type: 10,
            ..Default::default()
        };
        let offered = |it: &InvItem, library: bool| permissions(rules::agent_mask(it, me), library, 0).1;
        assert!(offered(&item(me, full, 0, false), false), "the owner's, full permissions");
        assert!(!offered(&item(me, full, 0, true), false), "group-owned, nothing for everyone");
        assert!(!offered(&item(other, full, 0, false), false), "someone else's");
        assert!(!offered(&item(other, 0, full, false), true), "a Library script");
        assert!(!offered(&item(me, perm::MODIFY | perm::TRANSFER, 0, false), false), "no copy");
        assert!(
            offered(&item(me, perm::COPY | perm::MODIFY, 0, false), false),
            "no transfer, as the Legacy Viewer"
        );
        assert!(!offered(&item(me, perm::COPY | perm::TRANSFER, 0, false), false), "no modify");
        // in an object, as for opening it: copy and modify
        assert!(task_permissions(full, 0).1);
        assert!(!task_permissions(perm::COPY | perm::TRANSFER, 0).1, "no modify");
        assert!(!task_permissions(perm::MODIFY | perm::TRANSFER, 0).1, "no copy");
    }

    #[test]
    fn a_task_script_opens_only_in_a_modifiable_object() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(ev);
        }
        let object = crate::demo::action_id(970);
        let idx = world.objects.index_of_uuid(&object).expect("demo action object");
        world.objects.get_mut(idx).expect("object").parent_id = 0;
        let build = crate::build::BuildTool::default();
        world.objects.get_mut(idx).expect("object").update_flags = crate::ui::context::flags::OBJECT_MODIFY;
        assert!(!task_script_refused(&build, &world, object));
        world.objects.get_mut(idx).expect("object").update_flags = 0;
        assert!(task_script_refused(&build, &world, object));
        // an agent inventory script has no object
        assert!(!task_script_refused(&build, &world, Uuid::nil()));
    }

    #[test]
    fn script_includes_follow_item_rights() {
        let (me, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let full = perm::COPY | perm::MODIFY | perm::TRANSFER;
        assert_eq!(include_use(full, false, other, me), IncludeUse::SourceAndAsset);
        // without transfer: refused, unless the agent made it (no asset id)
        let no_trans = perm::COPY | perm::MODIFY;
        assert_eq!(include_use(no_trans, false, other, me), IncludeUse::NoTransfer);
        assert_eq!(include_use(no_trans, false, Uuid::nil(), Uuid::nil()), IncludeUse::NoTransfer);
        assert_eq!(include_use(no_trans, false, me, me), IncludeUse::Source);
        // still copy and modify to read it, even for its creator
        assert_eq!(include_use(perm::COPY | perm::TRANSFER, false, me, me), IncludeUse::Unreadable);
        assert_eq!(include_use(perm::MODIFY | perm::TRANSFER, false, me, me), IncludeUse::Unreadable);
        // a library script: readable with copy, its asset id only when full
        assert_eq!(include_use(perm::COPY | perm::TRANSFER, true, other, me), IncludeUse::Source);
        assert_eq!(include_use(perm::COPY, true, other, me), IncludeUse::NoTransfer);
        // the most usable of several scripts of that name wins
        assert!(IncludeUse::SourceAndAsset > IncludeUse::Source && IncludeUse::Source > IncludeUse::NoTransfer);
        assert!(IncludeUse::NoTransfer > IncludeUse::Unreadable);
    }
}

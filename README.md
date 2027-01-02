<div align="center">

<a href="https://auroraviewer.com"><img src="docs/readme/hero.webp" alt="Aurora Viewer. Rediscover Second Life." width="838"></a>

<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/releases/latest"><img src="https://img.shields.io/github/v/release/Aurora-Viewer/Aurora-Viewer?label=Stable&amp;labelColor=1B1E26&amp;color=8B5CF6&amp;style=flat-square" alt="Latest stable version" height="20"></a>
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/releases"><img src="https://img.shields.io/github/v/release/Aurora-Viewer/Aurora-Viewer?include_prereleases&amp;filter=*-beta*&amp;label=Beta&amp;labelColor=1B1E26&amp;color=5EEAD4&amp;style=flat-square" alt="Latest beta version" height="20"></a>
<a href="LICENSE"><img src="https://img.shields.io/github/license/Aurora-Viewer/Aurora-Viewer?label=License&amp;labelColor=1B1E26&amp;color=4F46E5&amp;style=flat-square" alt="License: GPLv3" height="20"></a>
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Aurora-Viewer/Aurora-Viewer/ci.yml?branch=main&amp;label=CI&amp;labelColor=1B1E26&amp;style=flat-square" alt="CI of the main branch" height="20"></a>
<a href="https://auroraviewer.com/download/"><img src="docs/readme/badge-platforms.svg" alt="Windows, Linux and macOS (experimental)" title="Windows 10 / 11, Linux (x86-64), macOS on Apple Silicon (experimental)" height="20"></a>

<a href="https://auroraviewer.com/download/"><img src="docs/readme/button-download.svg" alt="Download" height="40"></a>&nbsp;
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/DLSS#the-dlss-compilerupdater"><img src="docs/readme/button-download-dlss.svg" alt="Download (DLSS)" title="NVIDIA DLSS: a script builds your own viewer, on Windows or Linux" height="40"></a>&nbsp;
<a href="https://auroraviewer.com"><img src="docs/readme/button-website.svg" alt="Website" height="40"></a>&nbsp;
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki"><img src="docs/readme/button-wiki.svg" alt="Wiki" height="40"></a>&nbsp;
<a href="https://discord.gg/TK4nbMGmKt"><img src="docs/readme/button-discord.svg" alt="Discord" height="40"></a>

**A free, open-source viewer for Second Life, written in Rust.**<br>
Smooth in busy places, modern to look at, and it works the way you already know.

<a href="https://auroraviewer.com/features/#photo"><img src="docs/readme/card-photo.webp" alt="A camera in your hands: autofocus on faces, real depth of field, live filters." width="414"></a>
<a href="https://auroraviewer.com/news/2026-12-18-aurora-0-9-15/"><img src="docs/readme/card-world.webp" alt="A living world: northern lights, deep snow, a sea that follows the wind." width="414"></a><br>
<a href="https://auroraviewer.com/features/#yours"><img src="docs/readme/card-interface.webp" alt="An interface made for today. Prefer the one you know? One click brings it back." width="414"></a>
<a href="https://auroraviewer.com/features/#create"><img src="docs/readme/card-create.webp" alt="Create before you upload: your Blender or Maya mesh, live, with nothing uploaded." width="414"></a>

<br>

<p>
  <a href="https://auroraviewer.com/features/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-features-dark.svg"><img src="docs/readme/link-features-light.svg" alt="All the features: everything Aurora does" width="274"></picture></a>
  <a href="https://auroraviewer.com/news/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-news-dark.svg"><img src="docs/readme/link-news-light.svg" alt="What's new: latest release and news" width="274"></picture></a>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/Build-from-source"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-build-dark.svg"><img src="docs/readme/link-build-light.svg" alt="Build it yourself: Rust, on any system" width="274"></picture></a><br>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-bug-dark.svg"><img src="docs/readme/link-bug-light.svg" alt="Report a bug: tell us what went wrong" width="274"></picture></a>
  <a href="https://feedback.aurora-viewer.org"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-idea-dark.svg"><img src="docs/readme/link-idea-light.svg" alt="Suggest an idea, and vote for others" width="274"></picture></a>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/Contributing"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-contribute-dark.svg"><img src="docs/readme/link-contribute-light.svg" alt="Contribute: code, translate, test" width="274"></picture></a>
</p>

Enable **Free camera** to move the camera with the movement keys while your
avatar stays put. Hold the right mouse button to look, use Shift to move
faster or Ctrl to move slower, and press Escape to return. The **Controls**
window provides camera and movement pads, saved camera positions and free
camera controls. A classic Legacy photo layout is available in
Preferences › Aurora.

### Gestures

Open the gesture manager with **Ctrl+G** to activate, play or edit gestures.
Gestures can combine animations, sounds, chat messages and waits, with chat
triggers and keyboard shortcuts. Active triggers complete inline in local
chat; activation is also available from the inventory's right-click menu.

### Notecards

Notecards show images, landmarks and other embedded items with their icon and
name in the text. Drag an item from the inventory to insert it; a left click
opens it directly, and the right click offers Open or Copy to inventory. Save
(Ctrl+S) keeps their permissions. The demo scenarios are described in
[the testing guide](docs/TESTING.md#interface).

### Script editor

The editor offers `Ctrl+K` (or `Ctrl+/`) for line comments, `Ctrl+Shift+K`
for block comments, and Tab / Shift+Tab to indent or outdent the selected
lines. The arrows in the margin fold the blocks between braces; the Edit menu
offers Collapse all / Expand all.

### Buttons and menus

Right-click a toolbar and choose the final **Customize interface** action to open the
command catalogue. Drag a command or a submenu from the Aurora menu to the top,
bottom, left or right bar. Drag along a bar to reorder buttons, between bars to
move them, or away from destinations to remove them. The floating preview shows
a trash badge before release; dropping outside the viewer cancels. Empty bars show drop zones
throughout interface editing. Drag inside the Aurora menu to reorder entries or move them into
another submenu; a group cannot be moved inside itself.

Choose **Customize interface** from the Aurora menu, or add its toolbar button,
to enter the visual editing mode. The four bars remain
translucent and outlined, including empty destinations. Glass groups are called
blocks; drag their compact dotted handle to move every control together. The
adjacent settings gear changes only that block. Both controls face inward and
stay centered together. Clicking any control selects it for
editing, including the native status and audio blocks. The inspector and common
right-click menu can split a block before/after a control or merge neighboring
blocks. **Done**, or closing the catalogue, restores normal button actions.

While dragging, the button appears in the provisional toolbar layout, at its
eventual position and with the destination block's icon/label mode. Prospective separator space
is visible directly between glass blocks. Move away to see the button as a
small floating glass panel. Touching a block adds it there; dropping nearby with
space creates a separate block. Hovering saves nothing. Returning an isolated
block to the same place changes nothing; a detached block move reuses its
existing separator boundary and size instead of accumulating gaps.

Pause briefly over the centre of a button, then release when its folder badge
appears to create a drawer. Both ends of the button remain insertion zones;
a quick crossing or release reorders it instead. You can also use **Fold block into
drawer** on an existing block. Move its button to any bar. **Drawer settings**,
available from its right-click menu or selection inspector, shows its name,
toggle display and icon before the default display of its contents (icons, labels
or both). Click its icon button to open the picker beside the window; it flips
to the left near the right screen edge. Individual button overrides retain priority. Drop a button or a whole
block onto the drawer icon to append it, even when the drawer is closed. The
icon highlights before release; hovering does not open it or save changes.
Clicking the drawer
opens/closes an anchored panel that fits its contents. Icon rows align with the
toggle and retain its block height; scrolling appears only
when the contents exceed the available viewport. While editing, drag commands into the open drawer, reorder
them there, or drag them back to a bar. **Fold group into drawer** converts a
group in place. Right-click its button and choose **Unfold as a block** to restore
its contents as a separate block, preserving order and the drawer's content default.
Drawer buttons support the same icon/presentation overrides as other buttons.
Custom drawers have one level; ordinary native submenus remain available inside.
The panel stays open while using its controls and closes with its button or
Escape. Contents, names and placements survive restart; opening is temporary.

The entire top row is one toolbar. Navigation/SLURL, availability status, balance,
clock, latency, FPS, network traffic, media, music, volume, notifications and
conversation icons can each move independently to the bottom or sides.
Existing account/system blocks split in place, keeping the saved edge and order.
The top row starts at the left by default. Each block's gear offers its own
left/center/right alignment (top/center/bottom on a side bar), independently of
its neighbours and the bar default. Anchors use available space while preserving
block order and minimum gaps; explicit Fill sizing and elastic gaps still apply.
The alignment follows the block through moves, folding and unfolding, and restart.
A hollow catalogue tile can be dragged to move its existing toolbar entry.
Drag **Separator** above the button search, or choose **Add separator** from
a bar's context menu, to add a line inside a block: vertical in a horizontal bar
and horizontal on the sides. It can be moved or removed like a button.
**Block spacing** adds the existing gap between glass blocks. Open the editor to
reveal all gaps, including empty blocks.
Right-click a gap and open **Block spacing settings** to set its size or
enable **Fill available space**. Size becomes the minimum when stretching;
multiple elastic separators share the space left by the controls. The same
setting controls width in horizontal bars and height on the sides, follows the
separator when moved, and is saved independently for each instance.
The catalogue starts with **Main**, a compact selection of everyday buttons.
**Advanced** contains specialist controls and detailed menu entries. Search finds
commands in both sections. Conversation icons form a column on the left or right
and a row at the top or bottom, keeping unread counters and the overflow menu.
The catalogue groups commands by category, with a category filter and a search
across labels. Known menu/toolbar aliases appear once. Drag the window's edges to
resize it; the grid reflows. Block settings are available from each block's gear.

Reset to defaults keeps the integrated navigation/address field, groups the right-hand
information together, places media, music and volume in their own block, and
keeps notifications alone in the rightmost block.
The nearby-chat input is a movable entry: edit the interface to drag its field
or whole block to any edge or into a drawer. It participates in the bottom toolbar's
ordinary layout even when it is the first block;
input, drafts, keyboard focus and the width handle follow it.
Reset to defaults places its block at the left; explicit saved alignments stay in effect.

The **Presets** section above the catalogue offers four complete arrangements, saved layouts bundled with the viewer (`crates/aurora-viewer/assets/toolbar/`):

- **Aurora**: separate chat and conversation blocks and grouped tools at the bottom; at the top, the Interfaces block with Preferences and the quick import bar after Bug report, then navigation, status, audio and notifications.
- **Aurora OldSchool**: the traditional bottom toolbar, the build tools and Places on the left, and the six localized text menus after the Aurora, Bug report and Interfaces blocks.
- **Aurora Photographer**: Aurora's bars with the capture tools on the left (snapshot, photo roll, 360° capture, immersive mode, Director, second camera) and Phototools, quick preferences, environments and personal lighting at the top.
- **Legacy**: the traditional arrangement and the existing global Legacy look, with the Interfaces block right of Bug report.

**Save to a notecard…** asks for a name and creates a native inventory notecard in `#Aurora/Aurora Interfaces`, creating missing folders before uploading. The Interface layouts list reads this inventory folder automatically alongside the built-in presets; selecting a card restores it through the same guarded loader. It uses indented technical JSON containing the four bars, blocks, drawers, menu placements, separators and button appearances. **Load from a notecard…** browses your inventory and restores a validated configuration after you select a copyable notecard. The required `base` field restores Aurora or Legacy bars along with their layout; loading succeeds without a confirmation message. Other window styles, graphics preferences and window positions stay in effect. Cards use schema version 2; older cards are not supported. A download never replaces a layout or base you changed or locked while it was loading.

Choosing a preset replaces the current toolbar arrangement, even locked: the new
one stays locked. Selecting a button no longer inserts actions into this window;
use its context menu or its block's gear. Split before/after creates block gaps.

Every toolbar control uses **Customize interface** as its final context-menu entry,
including native status/audio controls and Report a bug. It selects the clicked
control. Normal menus retain the control's actions and individual properties.
Outside customization mode, choose Icon only, Label only, Icon and label, or Default
directly in the context menu. **Change icon**, with a fixed small glyph, opens the icon picker beside
the menu, flipping left when needed. The display choices, Change icon and
**Customize interface** share the final group. A separator follows the four display
choices; another separates any preceding button-specific actions. Default inherits
the containing block or drawer. In customization mode, **Button appearance**
stays immediately above **Customize interface**. A second right click without
moving the pointer closes a toolbar context menu, even when it covers its button.
The microphone keeps its native on/off glyph: presentation modes remain editable,
but its icon cannot be customized.
Live native
readouts retain their content during editing; their functional gestures are intercepted.
Click a gap between blocks in editing mode to open its individual size/stretch settings.
Block/bar layout operations are grouped in customization mode. Split native controls
show their own properties: clock settings on the clock, graphics presets on FPS,
and status choices on status. Cross-field visibility switches stay in Preferences.
Right-click the bug
button for **Copy viewer version**, or the notification bell for **Do not disturb**.

Each bar has its own alignment and defaults. A block's context menu or settings
gear changes only that block's icon/label mode and Auto/Fixed/Fill sizing. Fixed
equalizes its own buttons; Fill uses remaining space after elastic separators.
Drag the handle to move a block.
Right-click a
button or menu entry and choose **Button appearance** to override just that
command: icon, label, both, or the containing block/drawer/menu default. Individual
button overrides retain priority. The menu entry and its toolbar copy have independent overrides. The searchable
icon grid picks another bundled or skin icon; **Reset icon to default** clears that override.
The **Report a bug** button offers version copying from its context menu;
customize its appearance from the catalogue.

The **SLurl address bar** button opens its own field beside the button, towards
the inside of the viewport. Reclicking closes it. Opening refreshes and selects
the current SLURL for copying or entering a destination, independently of the
integrated navigation field. **Ctrl+L** opens integrated navigation; this shortcut is configurable. Location
privacy restrictions still apply.

Buttons, menu order, presentation and lock are shared by all accounts in the same
local profile. Lock prevents moving or removing commands and changing individual
button overrides. The catalogue restores
defaults or clears the bars. Existing per-account layouts are adopted from the
first account used after the update. Preferences › Aurora offers glass islands
and the classic bar layout, including where favourites appear.

### Inventory

Aurora's inventory opens as the usual tree. Drag its edge, or use the widen
button in its title bar, to get the explorer: the folders move to a column,
then a details pane, filter chips and a status bar appear. The **CMT** button
chooses which rights each row shows: yours, the next owner's, both or none.
Preferences › Aurora › Inventory brings back the Legacy window.

The inventory's right-click menu offers "Move to…" for a folder, an item or a
multiple selection. Type a name in the window's filter, choose the
destination folder then confirm with Move.

### Group spam filter

A group message that links to a region (a SLURL, a map or teleport link)
is treated as spam while the filter is on for its group: it is hidden in
the group's chat and notifies nothing (no sound, toast, flash or unread
count), and it does not open a closed group chat. Turning the filter off
shows the hidden messages again. Preferences › Chat › Groups and blocking ›
Group spam filter switches it for every group (off by default); the **⋯**
menu of a group chat switches it for that group alone.

### Reporting a bug during the alpha

The bug icon in the top bar, the Help menu, the login screen and the "Send a
crash report" button after a crash open the project's
[GitHub issue forms](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose)
in your browser; a GitHub account is needed. Choose the bug report template
and describe what you were doing and what happened. After a crash, "Copy
trace" and "Open report folder" in the same window give the technical
details: the full trace may contain personal paths, review it before sharing.
The bar button can be hidden in Preferences › Interface.

Ideas and feature requests go to the
[feedback board](https://feedback.aurora-viewer.org), where everyone can vote
for them.

### Where your files are

Logs are in `%LOCALAPPDATA%\Aurora\AuroraViewer\data\logs\`; each
viewer writes its own (`aurora-<pid>.log`), so several viewers open at once
do not overwrite each other's.

Conversation history (plain text, one file per conversation) is in
`%APPDATA%\Aurora\AuroraViewer\config\accounts\<account id>\chat_logs\<grid>\`;
Preferences › Chat shows the folder, turns logging off and erases it. These
files never leave the machine and are never attached to a bug report.

### Removing Aurora

Preferences › Language and updates › "Remove Aurora from this computer"
(or `aurora-viewer --uninstall`, see [Command line](#command-line)) removes
what Aurora registered outside its own folders: the `secondlife://`,
`hop://` and `x-grid-location-info://` link handler when it opens this
Aurora (another viewer's stays), the Windows notification identity, the
cache key and saved logins of the system's credential store, and Aurora's
Blender add-on. It then lists Aurora's own folders that remain (settings,
cache, logs, media plugins…), each with an "Open folder" button: quit
Aurora, then delete them and the viewer. Folders of yours that Aurora saves
files in (one you chose for the chat history, your photos and films) are
named apart: they may hold other files, or be another viewer's folder, so
never delete them without looking inside.

## Under the hood

**What it is**

- A Second Life viewer written in Rust; it is not a fork of an existing
  viewer's codebase, but many parts are Rust ports of the Second Life viewer
  and the Legacy Viewer, credited file by file in [NOTICE.md](NOTICE.md).
- It speaks the same protocol as the Legacy Viewer (same messages, capabilities,
  request rates and defaults), so the servers see a well-behaved, familiar
  client.
- Open source (GPLv3), with credit to the Linden / Firestorm code
  it ports logic from (see [NOTICE.md](NOTICE.md)).

**Rendering engine**

- Vulkan (through wgpu) instead of OpenGL.
- The GPU does the heavy lifting: it decides what is visible (culling in
  compute shaders) and builds its own draw lists.
- Bindless textures and multi-draw-indirect let thousands of objects be
  drawn in a handful of calls.
- A dedicated render thread draws frame N while the main thread already
  prepares frame N+1.
- Texture and mesh decoding runs on background threads and writes straight
  into GPU staging memory, so arriving in a busy region doesn't freeze the
  picture.
- Textures are kept BC7-compressed in video memory when that leaves them
  visually intact (each one is checked), about half the texture memory
  overall.
- The JPEG 2000 decoder and the BC7 encoder are Aurora's own, in Rust. The
  disk keeps what the decoder read of each texture, which it takes up again
  several times faster than the file.
- Same look as the Legacy Viewer: PBR and legacy materials, EEP sky, shadows,
  reflection probes, mirrors, water, glow and particles, checked side by
  side on the main grid.
- Then modern screen-space techniques on top: GTAO ambient occlusion
  (XeGTAO) with bent-normal specular occlusion, contact shadows, specular
  anti-aliasing, coverage-preserving mips for cut-out textures and
  per-vertex MikkTSpace tangents.

## Build

Requirements: Windows 10/11, [Rust](https://rustup.rs) (rustup installs by
itself the version that `rust-toolchain.toml` names), a GPU with Vulkan
support. On Linux,
see [Installing on Linux](docs/LINUX.md#building-from-source); on macOS,
[Installing on macOS](docs/MACOS.md#building-from-source).

**Development environment:** create a folder for the project, clone this
repository into it, then double-click **`aurora-tools.cmd`**:

```bat
git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
```

The tools check the environment and offer to **repair** it: they install
whatever is missing (GitHub CLI, the Visual Studio C++ tools, Rust), clone
the reference viewers' sources (the Second Life viewer, Firestorm and
Alchemy) next to the repository, and download the Rust
toolchain and the crates. On Linux, `aurora-tools.sh` is the same tool (see
[Installing on Linux](docs/LINUX.md#development-environment)). Then, driven by
the keyboard: release /
dev / debug viewers, demo, agents' tasks, disk, logs, live pull requests with
Windows notifications, releases (see
[HUMANS.md](HUMANS.md)).

Without Git yet, this command (in a command prompt, in the project folder)
installs everything, Git included:

```bat
powershell -NoProfile -ExecutionPolicy Bypass -Command "$f = Join-Path $env:TEMP 'aurora-setup.ps1'; irm https://raw.githubusercontent.com/Aurora-Viewer/Aurora-Viewer/main/scripts/setup.ps1 -OutFile $f; & $f"
```

Or by hand, to build the viewer only:

```powershell
git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
cd aurora-viewer
cargo build --release -p aurora-viewer
./target/release/aurora-viewer.exe
```

Run the same checks as the CI with `./scripts/check.ps1` (rustfmt, clippy
with warnings as errors, tests). Day-to-day development uses the default
profile (`cargo run -p aurora-viewer`): it behaves like the release build
without its slower full optimization of Aurora's own crates.
`./scripts/build-release.ps1` builds GitHub's latest `main` with `--release`
into `..\RELEASE\`.

Every build carries the emoji font (Noto Color Emoji, 10.7 MB) inside the
exe, so the exe works from any folder.

### macOS

Apple Silicon Macs draw through Metal (`aurora_render::BACKENDS`), Windows
and Linux through Vulkan; MoltenVK is not used. Building, the application
bundle and its signing: [Installing on macOS](docs/MACOS.md). The macOS
workflow (`.github/workflows/macos.yml`) checks every pull request with
clippy on a Mac, and the merge queue runs the tests and draws a demo frame on
an Apple GPU.

Preferences › Graphics › Smoothness offers a 50–100% **3D render scale**.
At lower scales, the world is reconstructed and sharpened in one AMD CAS spatial
upscaler (Sharpness 0, or HDR off, keeps a Catmull-Rom reconstruction); controls, HUDs and world labels retain the window's native resolution.
Saved photos render at their requested resolution. Its **Match the display**
switch follows the display's logical resolution instead (50% on a 2× display,
67% on 1.5×), as the Legacy Viewer draws a Retina Mac's world: on by default
on macOS, where a new profile also starts from the Legacy Viewer's Mac
Mid-High values; elsewhere it is off and the default remains 100%.
With AMD FSR 3.1 as the anti-aliasing, FSR's own mode (Native AA, Quality,
Balanced, Performance, Ultra performance) takes the render scale's place.
Bindless texture pages use the adapter's binding-array limit rather than its
ordinary sampled-texture limit, avoiding the former 79-page ceiling on Metal.

### Versions

The **Git tag is the reference for the viewer's version**: `v0.2.0` gives
`0.2.0` everywhere (title, interface, logs and network clients). Between two
tags, `0.2.0+7.gabcdef123` gives the number of commits and the short
identifier. The version of the crates in `Cargo.toml` is not the viewer's
number. A source archive without Git can be built with
`AURORA_VERSION_TAG=v0.2.0`; otherwise it identifies itself as
`0.0.0+0.gunknown`. The Release workflow checks the version announced by the
exe before publishing; the local build also writes it to `version.txt`.

### Command line

| Argument | Effect |
|---|---|
| `--title <text>` | Names the window "Aurora Viewer <version> - <text> (Dev)" and its log file |
| `--fps-limit <fps>` | Caps this instance at 1–500 fps without changing saved preferences |
| `--vr-mode=first-person\|avatar\|flycam` | Starting camera mode when used with `--vr` |
| `--vr` | Enters VR once the world shows, with a headset connected (Windows and Linux) |
| `--language <code>` | Forces the language of this instance (`en`, `fr`, `ja`, or another language added to the catalogues), without changing the saved choice |
| `--grid <name>` | Selects the login grid: `agni`, `aditi`, a saved grid name/nickname or a login URI (`--loginuri <uri>` too) |
| `--login <first> <last>` | Logs in with this account as soon as the login screen opens, with the password remembered for it (never a password on the command line) |
| `--packaged` | A package manager installs Aurora's updates, as `AURORA_PACKAGED=1` (`docs/LINUX.md`, *Updates*); the link entry Aurora registers passes it, before the link |
| `<slurl>`, `--url <slurl>` | Starts at this place, or hands it to the viewer already running; must come last |
| `-h`, `--help` | Shows the help |
| `-V`, `--version` | Prints the built version then exits, with no window, log or network |
| `--uninstall` | Removes what Aurora registered on this computer, prints it and the folders left, then exits, with no window |
| `--safe` | Starts on the safe graphics (the Potato level); your graphics settings are kept aside and the login screen offers them back |

- `--title`: adds a custom title and names the log file
  `aurora-<text>.log` (`aurora-demo-<text>.log` in demo mode).
  After login, the main window shows the build profile next to the version,
  then the custom title and the authenticated account. Returning to the login
  screen removes the account name.
- `--fps-limit`: applies an extra limit to this process, including captures
  and online sessions; a lower user preference remains effective.
- `--safe`: for graphics that leave the window black or close the viewer at
  every start, which reinstalling does not reset (the settings stay in the
  profile folder). On Windows, open the Start menu's Run (Win+R) and type the
  path of `aurora-viewer.exe` followed by ` --safe`. The Second Life viewer,
  Firestorm and Alchemy list a `--safe` argument too, which no longer does
  anything there.
- `--vr`: what the VR button's "Restart in VR" passes when the headset was
  connected after the viewer started (VR is set up at startup).
- `--language`: also accepts `--language=fr`. An unavailable language falls
  back to English; the argument is meant for demos and screenshots.
- `<slurl>`: `secondlife://Region/x/y/z`, `hop://grid:port/Region/x/y/z`,
  `x-grid-location-info://grid:port/region/Region/x/y/z`, a `maps.secondlife.com` link or a
  `secondlife:///app/…` command (`-url` as the system's link handler passes
  it). Nothing after it is read, so a link from a web page cannot add other
  options. Before login the place is the start location of the next login
  (the saved choice stays); in the world it opens the place's details; a
  command runs once in the world. When a viewer already runs, the link goes
  to it and the new process stops. On Windows, the last focused matching
  window receives it: a browser launch without `--title` reaches any online
  Aurora window, including a titled test window; an explicit `--title` or
  offline demo stays isolated. Linux matches the demo mode and `--title`.
  Preferences › Language and updates › "Open SLURL and Hypergrid links in
  Aurora" registers all three schemes for the current user (the registry on
  Windows, a desktop entry and `mimeapps.list` on Linux, see
  [docs/LINUX.md](docs/LINUX.md#second-life-links)). Manage saved grids from
  the login grid menu or Preferences › Network and cache › Manage grids.
- `--uninstall`: what Preferences › Language and updates › "Remove Aurora
  from this computer" does, without its confirmation (see
  [Removing Aurora](#removing-aurora)); it prints each part with its result,
  then the folders to delete and those of yours it saves files in, and exits
  with code 1 when a part could not be removed. On Windows, run it as `aurora-viewer.exe --uninstall | more` so
  the terminal waits for its text. With `AURORA_DEMO=1` it is a dry run that
  removes nothing.
- `--login`: the account follows the usual "remember" choices; a single
  user name is written `<name> Resident`. `--grid` alone selects the grid of
  a new account's form. Aurora takes no password on the command line, where
  the process list, the shell history and launcher logs would show it: it
  logs in with the password remembered for the account on that grid, and
  without one it stops on the account, waiting for the password to be typed.
  A third value after the name (the Firestorm form) is ignored with a
  warning.

### Demo mode and test switches

The offline **demo mode** simulates a server locally (a plaza, avatars,
objects, chat, notifications…): no connection, no account. It keeps its own
settings and cache (`…\config\demo`, `…\cache\demo`).

```powershell
$env:AURORA_DEMO = "1"
cargo run -p aurora-viewer
```

| Variable | Effect |
|---|---|
| `AURORA_DEMO=1` | Offline demo mode |
| `AURORA_DEMO_<NAME>=…` | A demo scenario: a window, a stress scene, a camera script… |
| `AURORA_DEMO_PIE=1` / `0` | Forces the pie menu / the list menu in the demo, without changing the preference; combine with `AURORA_DEMO_RCLICK` |
| `AURORA_CAPTURE=<file.png>` | Saves a capture of a frame |
| `AURORA_PROFILE=1` | Writes one profiling line per second to the log |

The compact build inspector also accepts `AURORA_DEMO_BUILD_TAB=transform|shape`;
`object` remains an alias for the transformation section. Window redesign
scenarios use the existing inventory, appearance, land, profile, environment
and preferences switches listed in [docs/TESTING.md](docs/TESTING.md).

Local and editing HUD zoom scenarios (`AURORA_DEMO_HUDS=scale|scale-copy|scale-touch|scale-reset|scale-forget|scale-ctrl|scale-key|scale-secondary|media-scale|edit-scroll`)
are described in [the testing guide](docs/TESTING.md#huds).

The script editor demos (`AURORA_DEMO_SCRIPTS`): `close-brace` /
`object-close-brace` check the outdent of closing braces; `colors`,
`color-picker`, `color-accept` and `color-cancel` show the RGB vectors and
the shared colour picker; `comment-lines`, `comment-block`,
`multiline-indent`, `multiline-outdent`, `folding` and `object-folding` check
the comment, indent and folding actions offline.

The full list of switches (demo scenarios, captures, forced settings,
diagnostics) and how to read the profiling output are in
[docs/TESTING.md](docs/TESTING.md).

## Contributing

This repository is worked on by humans together with AI agents, each agent on
its own task in its own git worktree:

- [AGENTS.md](AGENTS.md) — rules for AI agents (testing, safety, PRs, reviews)
- [HUMANS.md](HUMANS.md) — how the repository works for humans
- [ARCHITECTURE.md](ARCHITECTURE.md) — scope, crates and file layout
- [docs/TASKS_ARCHIVE.md](docs/TASKS_ARCHIVE.md) — tasks archived at
  releases before 2026-12-18; everything else, open or finished, is in the
  AV plan (AGENTS.md section 6)
- [docs/BRANDING.md](docs/BRANDING.md) — palette, logos, icons and UI rules
- [docs/TESTING.md](docs/TESTING.md) — test switches (demo scenarios,
  captures, diagnostics) and profiling
- [docs/IK_EDIT.md](docs/IK_EDIT.md) — frozen-pose skeleton editor

Pull requests follow the [pull request template](.github/pull_request_template.md),
whose How to test section gives the testers their steps. A check lists what
a description is missing, and maintainers review a PR
once its description and its CI are complete. An outside contributor's PR
still incomplete 3 days later is closed, and can be reopened once it is
complete. Each outside contributor has up to 10 pull requests in review at
a time; the others wait in a queue and come back to review on their own,
oldest first.

Aurora follows three reference viewers, whose sources are expected next to the
repository (AGENTS.md, section 2): the network protocol and the rendering follow
the Default release of the Second Life viewer (`../secondlife-viewer`, from
[secondlife/viewer](https://github.com/secondlife/viewer)); the features follow
the better of Firestorm (`../phoenix-firestorm`, from
[FirestormViewer/phoenix-firestorm](https://github.com/FirestormViewer/phoenix-firestorm))
and the newest release of Alchemy (`../alchemy-viewer`, from
[AlchemyViewer/Alchemy](https://github.com/AlchemyViewer/Alchemy)).

Questions and ideas are welcome on [Discord](https://discord.gg/TK4nbMGmKt).

## AI use

Aurora is made by people: developers, QA testers who test each version on
the grid, a project manager, a community manager and moderators. Some
contributors use AI coding assistants to help write code, and we say so
openly.

- **No AI in the viewer you download**: no AI feature, no AI model, nothing
  sent to an AI service.
- **AI never sees your password**: the AI tools run only on the developers'
  computers while they write code. Your password goes from your computer to
  the grid you log in to (Linden Lab, for Second Life), and nowhere else.
- **[AGENTS.md](AGENTS.md) is not part of the viewer**: it holds the
  guidelines for contributors who use AI, so that those tools follow strict
  rules. Its first rule forbids them to connect to Second Life or to handle
  any user name or password.
- **No AI-generated art**: images, sounds, icons and design are made by
  people.
- **Every change is tested by a person** before it is merged, then by QA
  testers on the grid.

Questions and answers, and the details:
[AI use policy](https://aurora-viewer.org/ai-policy/).

## Security

Found a vulnerability? Please report it privately, not in a public issue:
[SECURITY.md](SECURITY.md) explains how, and what happens next.

## Privacy

The Aurora team runs no server: the viewer talks to Linden Lab, and to other
services only for the features you use. The
[privacy policy](https://aurora-viewer.org/privacy/) lists what is sent, to
whom, and what stays on your computer; it is also linked from Preferences ›
Privacy. Questions about it: [contact@aurora-viewer.org](mailto:contact@aurora-viewer.org).

## License

Copyright © 2026 the Aurora Viewer contributors.
<br>

**Free software, under the [GPLv3](LICENSE).** A new codebase, not a fork: the parts ported from the Second Life viewer, Firestorm and Alchemy are credited file by file in [NOTICE.md](NOTICE.md).

[Attributions](https://auroraviewer.com/attributions/) · [Privacy](https://auroraviewer.com/privacy/) · [Security](SECURITY.md) · [Code signing policy](https://auroraviewer.com/code-signing/) · [AI use policy](https://auroraviewer.com/ai-policy/) · [Name and logo](TRADEMARKS.md)

<sub>Early development (0.x). This software is not provided or supported by Linden Lab, the makers of Second Life.<br>Second Life® is a trademark of Linden Research, Inc. © 2026 the Aurora Viewer contributors.</sub>

</div>

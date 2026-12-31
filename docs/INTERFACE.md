# Interface and toolbars

Everything in Aurora can be moved, and every redesigned window keeps its
Legacy layout one click away, in **Preferences › Aurora**.

<img width="1116" height="717" alt="The Aurora page of Preferences, with an Aurora or Legacy choice for each redesigned window" src="screenshots/preferences.webp" />

## Buttons and menus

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

In the integrated navigation field, enter at least three characters of a
place name. On the main grid, Aurora first asks whether online suggestions
are allowed. **Allow** sends the manually typed text and selected maturity/access
scope to the Linden Lab Second Life Places search service as you type, using
the existing search session (authenticated when the session cookie is available).
**Don't Allow** keeps local suggestions
and manual navigation available without these online requests. The choice
is saved and can be changed in Preferences > Privacy > **Online place
suggestions while typing**. Turning it off cancels pending requests and
clears online results and their short-lived cache.

The [Aurora privacy policy](https://auroraviewer.com/privacy/) describes
search data sent to Linden Lab or the selected grid. Maintainers should review
the published policy for explicit coverage of incremental typed suggestions
and the existing authenticated search session; this feature does not amend it.

With permission, up to three Places results appear above matching inventory
landmarks. The server's first result may be replaced by a name beginning with
the query and with higher known traffic; a separate exact or close match
remains visible. After an empty response, or with online suggestions disabled,
similar landmark and history names may appear locally. No name from a
landmark or history is automatically sent as a corrected search query.
Choose an online result explicitly unless its exact name and destination region
both match the input; approximate local suggestions also require explicit choice.
Enter can accept a matching local landmark or teleport-history row. If no row
is accepted, Enter submits the typed region or SLURL. Other location pickers
and the separate Search window retain their original behaviour.

Buttons, menu order, presentation and lock are shared by all accounts in the same
local profile. Lock prevents moving or removing commands and changing individual
button overrides. The catalogue restores
defaults or clears the bars. Existing per-account layouts are adopted from the
first account used after the update. Preferences › Aurora offers glass islands
and the classic bar layout, including where favourites appear.

## Inventory

Aurora's inventory opens as the usual tree. Drag its edge, or use the widen
button in its title bar, to get the explorer: the folders move to a column,
then a details pane, filter chips and a status bar appear. The **CMT** button
chooses which rights each row shows: yours, the next owner's, both or none.
Preferences › Aurora › Inventory brings back the Legacy window.

The inventory's right-click menu offers "Move to…" for a folder, an item or a
multiple selection. Type a name in the window's filter, choose the
destination folder then confirm with Move.

<img src="screenshots/inventory.webp" alt="The inventory widened into an explorer, with folders, item rights and a detail pane" />

## Notecards

Notecards show images, landmarks and other embedded items with their icon and
name in the text. Drag an item from the inventory to insert it; a left click
opens it directly, and the right click offers Open or Copy to inventory. Save
(Ctrl+S) keeps their permissions. The demo scenarios are described in
[the testing guide](TESTING.md#interface).

## Script editor

The editor offers `Ctrl+K` (or `Ctrl+/`) for line comments, `Ctrl+Shift+K`
for block comments, and Tab / Shift+Tab to indent or outdent the selected
lines. The arrows in the margin fold the blocks between braces; the Edit menu
offers Collapse all / Expand all.

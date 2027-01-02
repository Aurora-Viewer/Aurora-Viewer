# Aurora Viewer architecture

`ui/toolbar/native_context.rs` scopes native toolbar widgets while their context
menus render. The shared menu popup appends one final Customize interface entry
inside that scope; ordinary world/window menus do not acquire it. A queued target
opens the editor and selects the native control without rewriting its layout.
Normal menus retain actions and individual properties; block/bar layout operations
are exposed in customization mode. Bug-version copying and notification DND are
explicit context actions, sharing the same final customization entry.
Appearance and customization rows share one footer group; preceding
control-specific content introduces a separator above that group.
Normal context menus expose per-button presentation directly and anchor the
shared icon picker beside the menu. Its protected rectangle keeps the menu tree
open while the picker is used. Customization mode retains the appearance floater.
Normal button choices are Icon only, Label only, Icon and label, then Default;
a separator follows these four rows before a normal Change icon row with a fixed
glyph. It opens the same protected adjacent picker without closing the menu.
Toolbar footer markers identify owned context popups; a second stationary right
click dismisses their stack and suppresses reopening during the same input frame.
Native readouts retain their live widget rendering during customization: a fully
opaque disabled preview suppresses functional gestures, and an enabled edit
target owns selection, dragging and context options on the same rectangle.
Their independent favorites surface inherits that disabled preview state; volume
and graphics hover panels do not open from read-only native previews.
The nearby-media panel is drawn after all movable controls. Its anchor resets
each frame; only the live media control registers it, and customization suppresses
its hover panel. It uses the shared viewport placement rule at any bar edge.
`ui/toolbar/commands.rs` records explicitly identified main-menu entries with live
checks and availability; selection dispatches one enabled entry through its original
menu handler. Layout overrides preserve semantic IDs across locales and new commands.
`ui/toolbar/appearance.rs` owns per-button presentation and the virtualized Tabler
icon picker; menu entries have overrides independent of their toolbar copies. `ui/bars/top.rs` shares the toolbar renderer and drag payload with the
bottom and side bars. Global toolbar preferences also hold main-menu order and the
reversible SLURL address-bar visibility.
`ui/bar_scale.rs` gives the bars a scale of their own beside the windows' (egui's
zoom): the bars' code runs in scopes whose layers egui scales by the ratio of the two,
their text laid out again at the size shown so it stays sharp, the popups they open
grown from their widget; code inside a scope reads the screen and the pointer in the
bars' own points (`bar_scale::screen`, `pointer`, `layer_at`).
`ui/bars/chat_bar.rs` makes the nearby-chat input a native toolbar command. A one-time
migration materializes the implicit field using the active skin. Every placement,
including the first bottom block, shares chrome slots, bar geometry and the original
input/send/focus path. Canonical drop rectangles and the editing region contain
the field directly; edit interception uses the same selection cell and whole-block
controls as other native entries. No position-dependent external chat island remains.
`ui/toolbar/catalogue_view.rs` groups the editor's commands by purpose and merges
explicit aliases of menu and toolbar actions while preserving saved command IDs.
Its resizable editor reflows the tile grid and filters categories independently
of the search text.
The initial catalogue contains curated everyday commands; specialist tools and
native menu details are in Advanced. Search spans both levels without changing
the selected level or any saved placements.
`ui/toolbar/edit_mode.rs` owns the editing bounds, session header, selection highlight and
split/merge rules. Opening the catalogue exposes all four destinations and
replaces native actions with shared selection/drag/context controls for the
whole editing session, extending LLToolBarView::draw's drag-only destinations.
`ui/toolbar/surface_drop.rs` reserves the central 40% of the bar axis for creating
a drawer after a stationary 350 ms hover. Reordering remains available along both
ends and on quick centre drops; release cannot arm a grouping preview unseen.
Canonical pre-drag targets take precedence over moving preview geometry; their
full faces and adjacent gaps keep the same insertion rank throughout the wait,
even if the provisional block shrinks or recentres. Existing
drawer icons remain immediate, full-face drop targets for every source.
`ui/toolbar/drop_preview.rs` collects canonical root geometry and resolves one
nearby destination after the editor/drawers/menus. The same commit transaction
derives a transient layout with stable virtual separator IDs. `Display` renders
that layout while mapping control rectangles back to the canonical command list;
drawer contents use a separate display scope. Native metrics follow the proposed
placement. The button and separator space therefore appear at their final layout
positions, without an outcome tooltip or a settings write. A detached floating
glass group follows the pointer away from destinations. Singleton same-place
drops are no-ops, while detached whole-group moves reuse a boundary run and its
size instead of adding redundant separators. Only release commits the layout.
`ui/toolbar/blocks.rs` overlays editing grips on complete blocks and moves their
members through that same commit path, preserving internal order and settings.
Icon-only block controls face inward: below top blocks, right of left blocks,
and the opposite edges for bottom/right blocks. A dotted drag area is paired with
a settings gear immediately beside it (below it for vertical blocks). Both stay
button-sized and form a compact pair centered on their block. Hover or an open settings menu
highlights the whole block. The gear opens block-scoped presentation, sizing, alignment, split, merge, drawer,
divider and removal actions through the guarded transaction. Interface-customization
context menus share one final Customize interface row with consistent target selection.
Block defaults persist independently of bar defaults and individual button
appearances. The shared commit path reconciles membership after moves, splits and
merges; drawer unfolding creates a separate block with its content default.
`ui/bars/sizing.rs` applies optional block anchors on every edge and style. Blocks
with the same anchor form a run; runs use free space while retaining canonical
order, intrinsic control sizes and minimum gaps. Surplus extends existing gap
slots, so the renderer, edit handles and provisional drop layout agree. The
legacy bar-wide alignment remains the fallback for blocks without an override.
Editing bands use translucent guides independent of compact glass block bounds.
The catalogue does not insert an action panel when selection changes; context
menus and block gears remain the editing controls. `ui/toolbar/presets.rs` owns
the five named layouts and their typed import bindings. The editor queues a
preset; the app applies layout and the existing Preferences Aurora/Legacy look
setter together after drawing, then marks settings changed for renderer/UI refresh.
Locked layouts refuse presets. Aurora, OldSchool and Builder clone validated
bundled profiles from assets/toolbar/, parsed once with LazyLock through the
shared interface codec. Authored order, icons, spacing, dividers and block styles
are preserved; built-in captions stay localized and generated local IDs become
deterministic. OldSchool retains six native text menus after separate Aurora,
Bug report and Customize interface blocks. Builder keeps its authored import
block and gaps, with Save back to object contents after an internal divider.
That button uses the identified native Build-menu action, including live
selection availability and validation again on dispatch. Legacy retains its traditional code-generated arrangement.
Photographer clones Aurora’s complete bottom presentation and customization
block, then adds graphics/environment controls at the top and camera tools
not already placed at the left. Snapshot/camera controls therefore keep their
Aurora bottom positions; photo roll and immersive mode stay on the left.
Typed import commands open the import window on their type's category and stay in Advanced.
`ui/toolbar/notice.rs` is the modular interface's one-time notice: whether a profile's
bars come from before the interfaces (no interface chosen, not a built-in one; a new
profile is settled by `Settings::migrate_toolbar`), its modal, and the bars its offer of
the Aurora interface replaces, kept in `Settings::toolbar_previous` for the editor's
"Previous interface". `app/interface_notice.rs` shows it once in the world, never in
the demo outside `AURORA_DEMO_TOOLBAR=notice`.

`ui/toolbar/saved.rs` is the PC's list of saved interfaces, one for all its accounts
(`interfaces.json` beside settings.json). An entry holds the same versioned document a
notecard does; a change is applied to the file as it is on the disk, never written from
this viewer's copy (two viewers on two accounts), and the list is read again when the
file changed. `reconcile` brings an account's selected interface in step with the list:
one another account deleted leaves the bars as a custom interface, and one another
account saved over (`Entry::revision` against `Selection::revision`) replaces the bars
at the next login, unless this account has unsaved changes. `settings/interface_account.rs`
keeps each account's bars, their base, its selected interface and its "Previous
interface" in `interface.json` of its folder, read at login and written with every
settings save; settings.json keeps the bars last used, which an account with no file
starts from.
`ui/toolbar/selection.rs` persists the selected built-in or saved interface identity
and its confirmed portable snapshot separately from toolbar exports. The editor caches
normalized presentation, highlights that identity and reports unsaved edits until a
save; reverting restores the clean state. `notecards/save_picker.rs` presents
one Save selector with an editable name and the saved interfaces for replacement.
The selected-interface header and Save/Delete actions stay above the preset section. Save is present only for an unsaved interface; a clean personal interface retains Delete. The actions and conditional unsaved status share the selected-interface row, reserving their widths and eliding long names; the status follows the displayed name immediately. The customization heading has no separate Finish button: the normal floater close path ends editing. The draggable divider sits beside Main/Advanced, outside search filtering.
`notecards/removal.rs` asks before the selected saved interface leaves the PC's list; no
inventory notecard is touched, and the displayed layout stays as a custom unsaved
interface.

Saved interfaces use ui/toolbar/profile.rs for the bounded versioned layout document (indented technical JSON, schema version 2 with a required Aurora/Legacy bar base), ui/toolbar/notecards.rs for the editor's list, its Save and Delete and the two notecard transfers ("Import from notecard" through the COPY-aware picker, "Export to notecard" to #Aurora/Aurora Interfaces), and app/toolbar_notecards.rs for the app's side: the account's interface at login, a saved interface loaded by a click, the native inventory callbacks. `ui/toolbar/notecards/library.rs` resolves the #Aurora/Aurora Interfaces path from fetched parents and lists its notecards for an export, which replaces the notecard of the interface's name only when the shared COPY/MODIFY rule allows it. `notecards/migration.rs` reads an account's notecards of that folder into the list once, at its first login with the list: an interface keeps its notecard's id, so what named it still does, and a failed download leaves the account to be read again. An export snapshots its name/content before loading or creating folders; dependent uploads wait for a matching mutation acknowledgement, including remapped folder IDs. The editor bounds and scrolls its preset area on short windows so command controls and a catalogue row remain reachable. The snapshot materializes source-skin bar defaults and restores classic_bars from its explicit base, leaving other preferences and window geometry unchanged. Loading a saved interface is local and silent; unsupported older schemas are rejected. An import adds only a fully validated, matching download with unchanged rights to the list, and never changes the bars; an export's success requires its matching upload acknowledgement.
Default composition anchors newly added nearby chat at the start of its block.
The microphone always draws its live-state glyph and exposes display modes only.
Legacy side destinations use panels even while empty, so a provisional block
does not switch layout backends during hover or on release.
Dragging a placed control or block away from accepted destinations shows its
glass preview with a removal badge and commits removal only on release inside
the viewport. Catalogue/menu copies and releases outside the viewport cancel.
`ui/bars/location_popup.rs` owns the SLURL button's inward-facing popup and its
separate editing/focus state. It shares navigation parsing, suggestions and
privacy guards without changing integrated navigation placement or visibility.
`ui/toolbar/drawers.rs` anchors collapsible glass panels to toolbar buttons.
`ui/toolbar/floating.rs` draws the floating blocks, drawers of their own on
the screen that the quick import bar is one of.
`ui/toolbar/block_window.rs` is the one "Edit block…" window of every block,
drawer, floating or fixed: the same fields whatever its type, read from and
applied to where that type keeps them (a fixed block's name, icon, closing,
orientation and hiding live in `block_profiles` until it becomes a drawer).
`ui/toolbar/shortcuts.rs` holds the keyboard shortcuts of toolbar buttons,
drawers and blocks: the keys refused at capture, the target of a press, and the
click it gives the drawn button (or the menu's way when it is not drawn).
`ui/toolbar/items.rs` makes buttons of inventory items (a landmark, an environment), named in one of
two ways (`items::offer`). An item held with full permissions has the command `item:<kind>:<asset id>`,
which stands on its own in every account. Any other has `item:<kind>:at-<tag>` and names no asset:
`ui/toolbar/items/place.rs` keeps the folders and the name of the entry dropped
(`ToolbarSettings::item_places`, the tag made of them), each account looks for an entry of that name at
that place in its own inventory (`place::find`, asked once per change of the inventory by
`ToolbarUi::seek_items`), and the bars dim the button of an item that is not there
(`items::unavailable`). The module also keeps the item's name as it was dropped beside the button's
(`ToolbarSettings::item_names`, the name an emptied "Edit button…" field returns to), what RLVa locks
published for the bars (`items::Locks`), and the inventory drag handed to the bars' own drop
path as a button of their catalogue (`ToolbarUi::carried` / `released_on`) once the pointer has left the
window it started in; the bars' claim of that drop makes the world's drop handlers yield
(`items::claims`). `app/toolbar_items.rs` feeds it before the bars are drawn and runs the click
(`BarAction::InventoryItem`, by the button's command): the landmark's teleport, the environment applied
to the agent, with the item the account has at the button's place when it names one.
`ui/toolbar/history.rs` is the interface editor's Undo and Redo: a snapshot of
the toolbar settings and the floating blocks' places, 100 steps each way, kept
while the viewer runs and dropped when the interface changed with the editor
closed (a floating block dragged and an interface loaded then included, even
when it leaves the same bars). A change becomes a step on the first settled
frame that changes nothing, so the next frame's composition (top bar, chat and
import controls) belongs to it. A floating block that moves is a step only
while a pointer pressed on it is down or released that frame; one moved by the
window (a resize, a clamp, the interface's scale) is followed, not recorded,
and carried into the older steps that had it at its old place, so no undo puts
it back. An interface loaded while editing (`ToolbarUi::interface_loaded`) also
records the preferences it wrote (`Load`): its undo puts back each of them that
still has the loaded value, and the selected interface, and its redo writes
again only what the undo put back (`Load::take_back`); a load that wrote only
bars is still undone as one. The notice's offer and the editor's "Previous
interface" (`notice`) are such loads: their undo also puts back the bars kept
for that button. A change still under way when an interface is loaded (a name
being typed), or when a pointer is pressed with no other button held, on a
frame that changes nothing (a field such as the editor's search keeps the
keyboard through a drag), is sealed as a step first. The chat thumbnails' slot
follows the Conversations button except on the frame such an undo restores the
bars; the slot it sets is recorded with the button's edit as a load's
(`ToolbarUi::edit_wrote`, never on the frame of an undo or redo), so that
edit's undo puts back the choice the thumbnails had. The lock, the migration
flags and the shown blocks change outside editing too, so a restored step keeps
their current values, except a block the live layout no longer has, or whose
shortcut it lost, which comes back as the step had it; a block the restored
layout gives no shortcut shows. Ctrl+Z is left to a window with its own history
(Build and its tool windows, the poser) in front of the editor or focused in
its own native window, and to a web page, a media face or the Director holding
the keyboard, wherever its window stands (a click on any window laid over the
Director, the editor's foreground windows included, does not give it the
keyboard; a click in a menu itself changes nothing; while a window popped
out with the system's focus, whose keys the viewer's handling also hears,
the keyboard follows that focus, the Director's own popped-out window having
it, and back in the viewer's window the last click there decides; a native key
is judged by the window it came from); while the editor is open no gesture
plays on it. The editor popped out into its own native window takes its keys
there only (`ToolbarUi::outside_key`; `ToolbarUi::keeps_outside_key` keeps
them from the timeline, Director and Build behind it, by the window each press
came from), not while a dialog waits in the viewer's window. A step taken by a
key takes every other undo or redo pressed in the same frame, so none reaches
Build behind. An undo or redo that leaves the selected interface as it was
leaves a save waiting for its reply acknowledged.
One-level drawer contents persist in the toolbar settings, reuse the same native
handlers and drag payload, and can move between drawers and all four bars.
`ui/toolbar/surface_drop.rs` freezes idle button-face geometry throughout a drag,
restores the canonical layout before drawing an accepted face, and resolves it
before root insertion or removal. Drawer faces append; ordinary root button faces
create a drawer whose content mode inherits the target's effective display.
A typed release snapshot prevents unrelated drop handlers from consuming toolbar
cargo. All sources share lock, uniqueness and no-nesting guards; hover never saves.
The shared commit transaction removes a previously populated drawer when its last
control leaves, while new empty placeholders remain available to fill.
Each drawer persists its own default content mode (icons and text for older
settings); explicit per-command appearances override it. Its right-click menu
opens a unified editor for name, toggle display and icon, then content defaults, or interface
editing. The icon button opens a shared picker beside the editor, flipping left near the screen edge.
Expanded panels show contents alone and align their icon row with the toggle's block height.
Their current effective child modes determine
their size: icon-only side drawers unfold as horizontal rows; one visible label
restores a column, and top/bottom icon drawers remain narrow columns. Native
conversation strips, divider geometry, insertion and scrolling follow the same
orientation. Scrolling starts only beyond viewport capacity. Only their open state is transient.
Folding/unfolding preserves group order;
the shared commit path enforces lock, uniqueness and cycle protection.
Live conversation placement includes the drawer identity and child index;
moving the icons into a drawer does not disable their display preference.
`ui/toolbar/structure.rs` owns uniquely identified gap separators, visible-group
layout, internal dividers and the one-time migration of the complete top row.
Dividers draw across the toolbar's cross axis without splitting its glass or
becoming elastic gaps. `ui/bars/chrome.rs`
measures live navigation, availability status, balance, clock, latency, FPS,
traffic, media, music, volume, notification and conversation blocks,
then renders them in toolbar slots on any edge using the original widget handlers
and layer. Glass surfaces split at gaps; hidden blocks leave no empty groups.
Separator instances own a persisted minimum size and optional elasticity.
Horizontal and vertical layouts allocate surplus to elastic gaps before button
Fill or navigation expansion; multiple elastic gaps share it. Explicit outer
gaps remain visible, while untouched decorative gaps retain their compacting
rules. The separator dialog uses the shared appearance-editor selection and
commit/lock guards, and dock springs preserve conversation-thumbnail space.
The old account/system aggregates expand in place on any edge once, preserving
separators and explicit existing placements. The split controls share the native
account/readout/audio widgets, including their click handlers and hover panels.
Conversation blocks derive their orientation from their saved edge. Side bars
reserve a narrow column and its full height; thumbnails share the same unread
ordering, overflow menu, interactions and clipping as horizontal rows.

`imports::ImageSizeLimit` separates a draft's Default/1024/2048 choice from
the shared persisted image limit beside Import. Effective options feed previews,
quotes, deduplication and encoding; changing the general limit updates inherited
drafts and invalidates affected previews and mesh quotes. Local restoration,
reload and staging retain explicit overrides. `import_texture` accepts large
local source images and reduces them during preparation, retaining source pixels
for later limit changes. Material map file requests use a token per slot so a
changed limit preserves files still loading without accepting an older selection.
Network JPEG2000 decoding keeps its own budgets.

`imports/mesh.rs` exposes Automatic through the retained `LodSource::Legacy` /
`process::Method::Legacy` chain, and Reliable. Retired serialized generation
choices alias to Legacy. Scene budgets reserve `process::minimum_lod_triangles`
for every model before sharing the remainder; defaults and the UI use the same
occupied-material floor. `aurora-assets/src/import_mesh/process/material_floor.rs`
restores a representative triangle from a lost material slot after simplification
(the full source face when an error limit is active).
At Automatic's explicit minimum it runs the Legacy passes per material and keeps
one noncollapsed representative triangle where the source has one, preserving
that material's vertex attributes. Error-threshold generation does not force the
minimum, and empty source slots stay empty. Fast remains internal to collision
reduction; the former Auto and Precise algorithms are removed.

`imports/file_picker.rs` owns pending native selections and their import-window
identity. Closing that window cancels and retires the request without discarding
existing drafts; request ids reject late replies. Native dialogs run on dedicated
threads with panic-safe completion. On Windows, `file_picker/windows.rs` installs
a thread timer for the modal loop and posts WM_CLOSE only to native dialogs on
that picker thread. `file_picker/macos.rs` retains a modeless NSOpenPanel and
dispatches its cancellation to AppKit's main thread. `file_picker/linux/portal.rs`
subscribes before OpenFile, retains the returned Request handle and calls Close
without waiting for a Response signal on cancellation; its non-modal dialog
keeps Aurora reachable. `file_picker/linux/zenity.rs` retains and reaps the exact
fallback child when the portal is unavailable. No backend cancels another
request's selector. File decoding stays off the frame thread.

`imports/ui/studio.rs` owns the queue column's drag edge: 220 to 440 points,
below half way a 64-point rail of thumbnails. The width is stored in the
shared persisted UI layout; fitting a smaller window only clamps the displayed
width. Double-click restores the automatic width.

`import_gltf::Document` shares material and mesh file acceptance: no aggregate
byte, material-count or buffer-count cap; each external resource follows
TinyGLTF's `i32::MAX` byte limit. `imports/files.rs::load_paths` is the ordinary
worker admission path, with no file, draft-count or decoded-pixel quota.
Folder loading, staging local previews and restoring them follow the same
acceptance. `imports/stored.rs` bounds what the queue keeps, never what it
accepts: past 1 GB of decoded images between its rows, a texture or a loose
material lets go of its original pixels as it is loaded (`Source::Stored`,
`LocalImage::stored`), and each preview, upload step or twin decodes them again
on its worker, one preview at a time. The hash of the pixels, taken by the
worker that loaded them, tells whether they are still the row's; the files'
times (`read_stamp`) only tell which file to name, and which to look at. Before
the first asset of an upload is sent `Imports::files_checked` looks at the
files its steps will read on a worker, so that a changed one is found while
nothing is paid for. A link put in a scanned folder since the scan counts as a
changed file, since the scan leaves links out. A changed file, found there or
by the preview of the row or of its twin, fails the row
(`Imports::unreadable`), and the queue has no price until the row is loaded
again or left out; one that another program holds only fails that preview or
that upload. A new batch is loaded within what the queue leaves of the limit.
Local previews, glTF materials and meshes keep theirs. Resource-size errors
report measured and allowed bytes; filesystem reads check external sizes before
allocating and again after reading.

`aurora-assets/src/import_mesh/process/adaptive.rs` simplifies default collision
hulls by adding their worst-approximated point until the extra distance error
is within 0.25% of the hull diagonal. Support-plane extremes remain, instance
scales tighten the bound, and 16-bit upload quantization has its own allowance.
`imports::mesh` uses Lowest first for automatic collision;
explicit collision sources and convex decomposition retain their existing path.

`Inventory::retrying_folders` owns background cooldowns. The walker checks each
target before retrying it. Open views retry after ten seconds through
`Inventory::request_shown`, honoring cooldown ownership and folder limits.
An explicit folder open can issue an interactive read during cooldown;
the walker reconciles that result before resuming. Bulk demand requests only
unknown folders. The watchdog and subtree splitting from #4094 still handle
unanswered or incomplete reads, while cooldown-owned folders stay with
their pending retry.

`session/inventory_reads.rs` coalesces ordinary and attachment AIS reads by
owner and item within a session and admits up to 16 at once, separately
from background folder reads. An attachment consumer promotes a queued
ordinary read. Each single-item HTTP attempt has a 180-second deadline.
The queue handles retry pacing with per-key 2/10/60-second cooldowns.
On 429 or 503 the item's capability also pauses new single-item starts
for the server's Retry-After (up to 60 seconds, at least 2 seconds).
Only newly discovered records in a version-checked folder snapshot acknowledge
redundant ordinary reads. A background reply that arrives after its read has
been retired cannot apply snapshots or cancel item reads. Shared successes
use attachment parent repair once and release both claims. Pending AIS reads pause during seed changes
and resume on the new capability; stale replies cannot classify originals.
`CheckInventoryOffer` uses a separate fresh server read and private reply.

Outfit restoration keeps still-linked originals pending past the initial
metadata grace period. Accepted late metadata resumes attachment restoration.
Explicit detaches, confirmed absence and authoritative outfit changes cancel
pending intent. Late attachments have independent retry windows; after the
initial restore, passive pending checks run at most once per second. A
deliberate wear may omit an exhausted original when the background walk is
idle. #4094's bounded ten-minute reread rounds still run; exhausted reads
never mark an original as missing or unlink it from the saved outfit.
The restorer requests due rereads for still-linked originals even when
Appearance is closed. An entirely unreadable outfit cannot replace the
worn outfit through the partial-wear fallback.

`ui/chat/select/document.rs` scopes the transcript's rich-text selection to
group notice bodies, in group profiles and notification cards. It retains
selection for the Copy menu without replacing clickable links or emoji.

Static local mesh assemblies are baked by `imports/local/scene.rs` on the
import worker, preserving every instance transform and face slot across LODs.
Their render-only asset uses `import_mesh::encode::local_asset` (45 faces);
upload encoding keeps its eight-face limit. `RenderState::local_fit` holds
the common normalization dimensions; `Object::visual_scale` and
`visual_scale_at` fit them uniformly to the anchor's damped dimensions.
The ordinary scene geometry, culling, selection and picking paths consume
that same visual scale. The registry saves the whole-scene choice separately
from individual-model mode; older bindings retain their previous behavior.
`imports/try_on.rs` lets a row of the import queue be tried in the world
through those local previews: the row gets a hidden local copy (its twin,
`Entry::twin_of`) that `sync_twins` refreshes from the row each frame and
removes with it; `imports/ui/try_band.rs` draws the band under the preview
(Try it on, Place in the world, On my selection, Take it off) from the
selection the app reports in `Imports::try_context`. `imports/ui/animation_controls.rs` holds the animation preview's controls: the preview model menu (our own avatar by default), the player and Preview in-world, drawn over the preview column's stage, or in a Preview card of the settings while the column is hidden. Our own avatar is shown on Inspect's stage, posed by a second client-only copy of our avatar (`world/ao_preview.rs`, `CopySlot::Import`, kept by `app/ao_preview.rs`) that plays the animation at the player's clock.

Experience generic-message documents accept standard spaced, case-insensitive
LLSD codec headers. Full pushed environments retain receipt order independently
for day, sky and water, so late asset responses cannot restore an older scene
or erase newer independent halves. Clearing an unrelated experience leaves
the active transition intact. `demo_experience` supplies the offline `scenes`
sequence for two controller changes and return to shared lighting (#1805).

Inventory Delete carries a `DeleteRequest` with its originating window and
selection through the Marketplace guard. `app/inventory.rs` binds that intent
to the mutation's request before sending it, including synchronous demo replies.
Only its successful result enables selection advancement; queued reliable moves
also wait for the inventory model to observe the requested Trash moves, excluding
roots already at their destination. `ui/inventory/delete.rs` reconciles against
the rebuilt displayed order before drawing rows, preserves a changed selection or view, skips deleted
subtrees and uses keyboard navigation's existing visibility/scrolling path.
Both confirmation settings and all four inventory layouts share this path.

The optional dual-panel layout (`InventoryPreferences::dual_panel`) draws a
second `InventoryUi`, the app's `dual_inventory_ui` with the id `DUAL_PANE`, to
the right of the main one in the same window. The panes share the inventory
model, permission checks, mutation lock and clipboard; the right pane's actions
come wrapped in `InvAction::Panel`, and `App::inventory_pane` sends their
messages, documents, deletions and created items back to it. Its documents
join the main state's windows, so they stay when the layout is turned off. The
right pane is skipped while the window is closed, unless one of its dialogs is
open. In Aurora's style, a word typed in a pane is searched in the folder it
shows, not in the whole inventory (`search_root`).

Search and filter inputs use `ui/widgets/pills.rs::search_text_edit` or the
shared `search_field`/`clearable_search_box` wrappers. The in-field clear
action reserves text padding, preserves editor ids, marks the response
changed and returns focus to the editor. Bare custom fields provide their
existing margins through `search_text_edit_with_margin`; callers retain
their own filtering, debounce and explicit search-submission behavior.
An empty transition emits a window/popup-scoped reveal for the current and
following frame. List owners retain their selected ids, reopen the selected
ancestors and use `reveal_search_selection` for ordinary rows or
`search_scroll_to_row`/`search_scroll_to_column` before virtual layout. The
short lifetime accommodates projections prepared before the search bar and
leaves subsequent manual scrolling and keyboard focus alone. Forced section
reveals skip their fold animation so the scroll target has its full height.

Land-tool Join eligibility and command validation live in `build/land.rs`, shared
by the parcel panel in both editor layouts and the confirmation callback. A drag
uses `SnapSelection=false`; area equality and an aggregate reply's owner do not
identify a whole parcel or grant join rights. The tool waits for its current
rectangle's reply, checks single-region bounds and requires `PARCEL_RESULT_MULTIPLE`
before confirmation and sending. The simulator checks ownership/group/estate
rights, following LLPanelLandInfo and LLViewerParcelMgr::startJoinLand.

Nonrigged alpha faces use the projected depth and world-AABB bias of
`LLDrawable::updateDistance` and `LLFace::CompareDistanceGreater` (#2575),
rather than one radial object distance. `scene/picking.rs::PickFace` caches
each face's local bounds on the geometry worker. `scene/blend_order.rs::FaceDepth`
factors the current GPU record placement and its animated anchor once per visible
object, leaving two dot products per face in the parallel list build. Rigged and
HUD passes remain separate; glow and the under-water list follow the same face
order. Portal and ban-line sort points use the same view-depth metric.
`scene/hud.rs::build_huds` reuses `FaceDepth` with the HUD camera's +X axis,
reading the actual record model once per nonrigged blended object through a
read-only model callback. It keeps opaque/masked faces and hit testing apart;
object/face/index ties stay deterministic. Missing geometry/model data and rigged
HUDs retain the object-centre fallback.
`AURORA_ALPHA_FACE_SORT=0` retains the former world and HUD ordering for controlled
comparisons.
`demo_alpha_sort.rs` loads the original three-face unrigged DAE and PNGs in
`crates/aurora-viewer/assets/demo/alpha-sort/`, also supplied for grid testing. Its
`hud`, `hud-back` and `hud-zoom` modes exercise the same layered mesh in screen space.

`ui/inventory/clipboard.rs` owns the cut feedback shared by the two inventory
layouts and folder windows. It caches the cut roots and checks only visible
rows' ancestors, following `LLFolderViewItem::isFadeItem`. Native clipboard
output, the Windows change counter, focus return and Escape invalidate the
cut; a successful move consumes it, while a refused move retains it. Faded
rows keep their normal interactions.

`Theme::apply` configures IME composition visuals for all text fields: no
selection fill, a strong active-segment underline and thinner inactive
underlines, using the resolved palette. egui retains composition, cursor,
commit and cancellation state; the native input bridge is unchanged (#2608).

Object contents item menus share `ui/object_actions::task_copy_request` and
`app/contents_copy.rs` with the Open window's full-copy button. The editor
queues one `build::ui::Request::CopyContents` for its selection; both editor
layouts and the Open item menu create one folder named after the object,
retain the shared no-copy move warning and observe actual item arrivals.
Only selected items are copied; drag and drop keeps its explicit destination.
This menu command is Aurora's addition to LLFloaterOpenObject's folder copy.
Deleting from an object's contents, in the editor or the Open window, asks first
through `build/ui/contents_delete.rs` (Firestorm's DeleteItems question, the
shared `inventory.confirm_delete` setting); the app draws that question each
frame, so the Open window has it without the editor.

`aurora-media/src/file_picker.rs` handles CEF's blocking file requests with the
same `rfd` native picker as the viewer, on a worker. The plugin host polls its
per-instance reply channel without blocking frames; single/multiple selections
return an LLSD `file_list`, cancellation returns an empty array, and closing a
browser discards its pending result. `process.rs` suspends the heartbeat timeout
during a blocking request and restarts it on the response, following
`LLPluginProcessParent`. Unsupported save/download requests cancel explicitly.

`ui/inventory.rs::TabFilters` keeps each window's finder state per tab, including
advanced searches and the temporary filters of Find links / Find similar.
Both layouts use `set_tab` to swap that state. `InventoryPreferences` retains
the existing `filter_defaults` for the main tab and independent defaults for
Received, Recent, Worn and Favorites; the finder saves only its active tab.

World texture/material drops use `Scene::resource_drop_face_at_ray` for one
consistent object/face hit, including zero-alpha and transparent texel surfaces,
with HUD ownership, sidedness, distance and terrain occlusion retained. The
drag's transient face mask joins the regular selection before scene sync and
draw-list construction; the UI pass clears it on refusal, release or departure.
While a resource stays over an accepted face, the ordinary 700 ms selection
flash repeats through its render uniform without changing face records.
The shared resource picker reveals the current resource's source and scrolls
its virtual list to the selected row on opening or following a new face (#2362).

`ui/widgets/local_texture.rs` shares local asset/image identity and the Local previews eye badge across texture controls. Swatches keep their original click and drag response; the mark is painted inside their lower-right corner, including pending images.

`ui/texture_library/material_editor.rs` accepts local textures in all four map
pickers, using the shared local texture store and revisioned preview cache.
Like LLMaterialEditor::getEncodedAsset / finishInventoryUpload, Save and Save As
retain local map IDs in the material asset without uploading their pixels.
The persistent local registry restores the same IDs, so saved materials applied
to objects resolve the local images too. Local slot arrivals/removal reuse
TextureStreamer's reslotted queue to rebuild affected material users; pixel-only
reloads retain their GPU slots. Removing a file also retires picker snapshots.

`world/objects/local_appearance.rs` combines local surface, normal, specular, PBR map and projector bindings per face. The render state, appearance registry and removal path retain every channel independently; scene records read these bindings without changing simulator texture entries or material overrides.

`world/objects/local_duplicates.rs` retains local face/channel bindings while
ObjectDuplicate or ObjectDuplicateOnRay is in flight. New server prims are
matched by placement and unchanged server appearance, with children matched
under the new root even when they arrive first. The imports registry receives
the copied bindings through the same persistence/removal path as the picker.
The local-appearance warning uses live face bindings; stored applications for
absent objects remain available for restoration without keeping the banner open.

`ui/texture_picker/pipette.rs` routes a transient world sample to the picker session that armed it, independently of its opening window. `app/texture_picker.rs` samples the nearest volume face through the shared scene pipette ray query; inventory copy permissions, material assets and reversible previews remain owned by the picker.

`ui/resource_drop.rs` resolves inventory and resource-inspector cargo for editable
texture/material previews, including links, snapshots and blank materials. It
owns hover feedback and consumes accepted/refused releases. `TexturePicker`
can defer a thumbnail's drop until the same UI pass has inventory access, then
uses the caller's ordinary choice path without opening a dialog. World texture
drops follow the object's local Blinn-Phong preview while preserving PBR data;
Alt retains explicit material removal.

`scene/avatar.rs::AttachPoint` retains the parent bone for IK and the
point's own rig joint/rest matrix for placement. `anchors::attach_frame`
reads the latter's pose, so animation keys on an attachment point move
rigid worn linksets as well as meshes skinned to that point (#1694).
CPU transforms and GPU anchors share this frame; missing poses use the
existing bone/rest fallback, and HUD points stay in screen space.

`world/shape_tween.rs` glides another avatar's visual parameters to a new
appearance over 0.65 s (the Legacy Viewer's appearance animation, its
bouncy curve), for the avatars within 32 m of the agent: `World::visual_params`
returns the values of the moment and `appearance_generation` moves at each
step, so the scene rebuilds the skeleton and the morphs as for any new
appearance. `demo_shape_morph.rs` (`AURORA_DEMO_SHAPE_MORPH`) changes the
Wolf's and the crowd's shapes.

On each change of proportions, `Scene::skeleton_of` verifies the members
of the attachment trees and the skin signature. Only the winning joint
positions, accumulated scale locks and pelvis adjustment are independent
of those proportions. `scene/joint_overrides.rs` keeps these results until
the signature changes, a mesh header or skin is replaced, or the periodic
verification expires. Each step still computes the shape, physics, height
and seated offset from the current visual parameters.

`scene/complexity.rs` computes the rendering cost of each attachment and
its linked prims on frame workers. Each attachment gets its own texture
set seeded in the original order. The frame thread adds up the costs and
scaled areas in attachment order, then applies visibility rules. The
triangle cache distinguishes exact local shape parameters, including
small edits that open a hole within a single quantization step.

`world/objects.rs` keeps a scripted object's accumulated angular rotation
separate from the simulator's base angle. Repeated full and terse reports
with that same angle preserve its spin, including a nonphysical speed change,
as `LLViewerObject::processUpdateMessage` / `applyAngularVelocity` do.
New base angles, stopping and physical speed changes reset it; changing the
parent with the same base angle retains the turn, as in the Legacy Viewer.
Motion corrections fade towards the base angle with that retained turn
applied, rather than fading the turn away.
Full and terse reports carry separate receipt and application times into
the object store. Receipt time anchors motion extrapolation; application
time starts position, rotation and scale damping from the current visual
pose. Time in the event queue therefore cannot consume a scripted transition.
Volume corrections retain a drawable transform across reports, including a
change from zero velocity to physical motion. Each frame follows
`LLDrawable::updateXform`: a 0.06 s half-life, normalized quaternion interpolation,
and one post-step stopping test for position, rotation and scale, relative to
camera distance. `Scene::drawable_damping_view` supplies the preceding view's
spatial visibility, independent of face transparency or draw-record count;
selection prevents a new correction but does not cancel an existing one.
`world/object_motion_trace.rs` optionally records short captures of volume
reports, damping decisions and final render-record gaps, controlled by a local
request file. It tracks at most 64 slots for 20 seconds and excludes object
names, UUIDs, absolute positions and network payloads.

`world/appearance_xml.rs` snapshots only the agent’s current visual parameters
and joint palette for the Second Life viewer's `linden_genepool` XML export,
whatever the rights on the worn items, as that viewer does.
The Appearance gear menu shares the scoped file-job lifecycle in
`ui/appearance/json.rs`: native dialogs, XML encoding and atomic file writes
run off the frame thread. Account changes discard stale completion notices.
Texture UUIDs remain null; the root is avatar-local rather than a world location.

The inventory Favorites view in `ui/inventory/view.rs` lists starred items
and folders directly by default, without ancestor
folders or the inventory root. `favorites_show_parent_folders` restores the
original hierarchy when enabled. Paths inside starred folders remain intact;
nested stars are not promoted a second time. The shared `TreeState` hides the
inventory root only for the flat Favorites view, in both window layouts.

Inventory Favorites membership in `ui/inventory/view.rs` and its shortcut
count in `ui/inventory/aurora.rs` read each record's own favorite flag,
following `LLInventoryFavoritesItemsPanel::findAndInitRootContent`
(`indra/newview/llinventorypanel.cpp`). Outfit links do not become separate
Favorites entries just because their original is a favorite (#2289).
Explicitly favorited folders still expose their whole subtree, including
links. Link stars and menu actions retain the original-resolving
`world/inventory/actions.rs::is_favorite` / `set_favorites` behavior.

`aurora-prim::params::VolumeParams::constrain` preserves the path-ratio
limits of `LLVolumeParams::setRatio` (indra/llmath/llvolume.cpp): spheres
and alternate paths accept 0..2; ordinary circular non-sphere paths use
the narrower hole-size limits. Raw updates and shape edits therefore keep
the same geometry as `volume::ll_constrain`. `demo_tortured_prims.rs`
compares a hollow reversed sphere with the former clamped oval and ordinary
sphere/torus controls, without grid assets (#2138).

Mask fragment shaders (`aurora-render/src/shaders/object.wgsl`) evaluate
material derivatives and alpha coverage before derivative-free lighting,
discarding rejected pixels and zero MSAA coverage without changing cutoff
or coverage values. `alpha_mask_tests.rs` compares production Mask functions
with the former order on the GPU, including colour, gbuffer and per-sample
depth coverage. `aurora-viewer/src/demo_alpha_mask_ab.rs` supplies static
layered Mask/Blend prims and procedural textures for offline comparisons.

`world/outfit_backup.rs` defines versioned, pretty-printed JSON outfit recipes:
inventory item UUIDs, clothing link descriptions (layer order), item types and
attachment points, without assets or permissions. `ui/appearance/json.rs` shares
native cross-platform file dialogs with the other exports and runs bounded reads,
parsing and atomic writes on a worker. Import checks missing originals through
the existing inventory reader, reports unavailable items/attachments and asks
for an editable name and explicit partial-import consent. The ordinary
`appearance::Action::ImportJson` creates a new saved outfit and updates the COF
through acknowledged inventory mutations, retaining required current body parts
when absent and the existing attachment limits and RLVa command guards.

`aurora-render/src/vram.rs` samples the driver's memory budget on the
`aurora-vram` worker every 250 ms. Frame, photo and diagnostic paths only
copy the last complete reading; neither reads nor shutdown wait for a stuck
driver query. The one-minute budget floor remains on the sampling worker.
It also keeps an integrated GPU's heaps apart, with those in neither the
budget nor the usage, for the crash report only.
On integrated Vulkan GPUs, distinct device-local and host-visible shared
heaps are counted once each; texture pages may retry in a shared heap after
local allocation runs out, and texture pressure keeps the pages under half
of the shared heap budget. Discrete adapters keep their device-local budget.
GPU-culling growth validates all replacement buffers before installing them,
respects the complete storage binding and dispatch limits, and retains its
working allocation with backoff after failure. Scenes beyond those limits
select the existing CPU draw lists before list construction.

For the first depth draw, `aurora-render/src/skin_slots.rs` groups vertices
of a large imported face by their exact joint indices and weights. The
import job keeps a local index and one representative per group within a
shared 2 MiB budget. A face needs at least 16 vertices per group on
average and at most 2,048 groups. Removing a mesh invalidates its table
even if the next allocation reuses the same offsets.

On supported NVIDIA Vulkan devices, `depth_choice.rs` uses the existing
asynchronous GPU timings to compare ordinary and shared skinning in two
pairs of blocks when the depth pass is expensive. During the comparison
a triangle counter travels with each frame's timestamps. The choice
requires actual shared draws, a consistent depth saving and a shorter
total GPU time. A different workload or a substantial camera change
can trigger another comparison. `skin_depth.rs` and
`shaders/skin_depth.wgsl` split the first depth commands into ordered
runs. For a selected face, `shaders/skin_weights.wgsl` reads each
representative with the regular vertex format and evaluates its transform
using this frame's joint palette. The matrices reuse indirect storage
after the shadow passes, outside commands still needed by rain and fog.
Draws that need normals or motion and views with separate weather bins
use the ordinary pipelines. Memory pressure releases the optional GPU
table.

A reflection-probe capture lights its surfaces from the other probes and has
one sun shadow map of its own, centred on the probe (`probes::shadow_matrix`),
and a list of local lights of its own, the nearest to the probe, chosen at the
first face and held for the cube (`Scene::probe_lights`): neither follows the
camera;
under the rim of the dome the sky gives way to a mirror of it, for the sea.
The views of a capture are mirrored (`probes::face_view`), so captures count
as mirrored passes (`misc.w` 2).

`shaders/cull.wgsl::write_args` validates indexed-indirect ranges against the
bound u16 index buffer and zeros invalid draws; `cs_classify` counts each
such face once per frame (left out of the triangle statistics), and the log
names a new maximum only. CPU-built indirect lists get the same bound when they are pushed
(`gpu_cull::bound_cpu_draw`); wgpu's `VALIDATION_INDIRECT_CALL` stays off (it
does not cover the GPU-culled `multi_draw_indexed_indirect_count`). The scene
texture table stores its bound page count in the header of the existing storage
location buffer. `common.wgsl::texture_page_index` uses that count to send an
out-of-range page to page 0, keeping the layer: the face samples a bound texture
(whatever sits at that layer of page 0), never a stale descriptor; it is not a
dedicated fallback texture.
Reflection-probe capture mips use separate compute passes before the final
radiance/irradiance pass. This avoids invalid Vulkan image layouts in wgpu
30 when a mip written by one dispatch is sampled by later dispatches.
Particle uploads grow through `gpu_alloc::grow_upload_buffer`: replacement
allocations are checked and bounded by device limits, and failures retain
the working buffer with backoff. Uploads and draw counts use its actual
capacity while excess particles wait for a successful growth.
World-label vertex and index uploads use the same helper. A failed growth
omits that frame's labels while retaining valid buffers; a later frame that
fits can draw immediately, including during the retry delay.
Mirrored culling tables use the same whole-binding limit. Draw records and
previous models grow as a validated pair, capped to their storage binding
capacity, with smaller retries and retained buffers on failure. Geometry
preallocation rounds and caps its wishes before applying the memory
allowance, so rounding cannot bypass that allowance.
The existing crashing-layer exclusions also disable Bandicam's implicit
64-bit Vulkan layer using its manifest's `VK_LAYER_bandicam_helper_DEBUG_1`
variable (#2080); its 32-bit disabling variable does not affect that DLL.

`ui/remote_object.rs` shows object information with a fixed localized title,
the object name as content, and separate object/owner block actions. Its
`remote_object/tests.rs` exercises the distinct targets and the self/unknown
owner cases. `world/blocking.rs::object_owner_block` resolves canonical
resident or group names and enforces owner-block eligibility for both UI
and dispatch, including self/Linden protection and existing complete blocks.

`world/partial_blocks.rs` (an Aurora addition) sees a resident's partial
blocks kept on this PC as one with the block list: their particles
(`particle_filters`) and their worn, rezzed or gesture sounds (the asset
blacklist's sound categories in `derender`). `World::follow_local_blocks`
mirrors both into `World::particle_owners` every frame, and makes the list
of those residents again only when a filter or the blacklist changed. A
part counts as blocked when the block list or a local block covers it: the
avatar menu's ticks read that, People › Blocked lists the residents who
have local blocks only (`World::blocked_entries`) with a pill for each
part. Such a row is not on the block list: it carries the RLVa stand-in
while `@shownames` hides its resident, a block list entry is made from it
only under the resident's own name once the name cache has it
(`list_name_of_local`), and its Unblock takes nothing from the list
(`unblock_row`).
`app/partial_blocks.rs` switches a part from either place: off removes the
local block and the block list's part; the list's one sounds part switched
off for one kind leaves the two other kinds to local blocks (`sound_off`),
comes back once the three are blocked again (`World::sounds_back_on_list`),
and is refused, with a message, for a resident the asset blacklist holds as
derendered (it could keep no kind of theirs). A gesture's emitter is the
resident: `World::sound_blocked` reads the sounds part of their entry alone
for it, where the reference viewers silence it for any part.

Nearby chat keeps its coordinate frame through the network event queue:
`aurora-net::ChatMessage::region` is the sending simulator circuit's handle
at receipt, and `position` is region-local (`ChatFromSimulator` in
`message_template.msg`). `world::World::region_at_offset` uses that origin
for object-chat inspector locations, including unloaded neighbouring objects
and messages processed after a region crossing. An unknown origin has no
location; it never falls back to the agent's current region. The resolved
location still passes the arrival-time RLVa privacy check before retention.

`aurora-net::text_validation` defines the character policies ported from
`LLTextValidate` (indra/llui/lltextvalidate.cpp). Viewer mutation guards share
those policies through `text_validation.rs`. `ui/widgets/restricted_text.rs`
rejects unsupported insertions atomically, including paste and committed IME
input, preserves selected text and provides immediate localized feedback.
Restricted numeric widgets filter input only while their own editor has focus;
expression-enabled construction controls keep their input language. Existing
grid text remains readable; unrestricted prose and local paths keep Unicode.
Mutation guards allow retained server characters while checking newly added
input. Generated upload/destination labels are cleaned separately from local
paths; the shared structural inventory-name helper also serves RLVa paths and
does not impose an ASCII policy. Rollback text is copied lazily on mutation;
undo history is copied only for input needing rollback in the owning field.

Avatar gait playback resolves standard walk/run signals to the modern male or
female assets selected by LLVOAvatar::remapMotionID with its default settings
(#1720, related #1770). `scene/default_motions.rs::walk_run_asset` changes only the
asset lookup in `Controller::sync_avatar`; AO state, network signals, clocks and
diagnostics keep their original UUIDs. Shape sex comes directly from transmitted
visual parameter 80, without expanding the full shape every frame. An active
gait swaps variants after a shape change without restarting; pending variants
retain the last modern clip. Control-avatar playback uses the requested asset.
The four unmodified native clips are embedded from `assets/animations/locomotion/`
and registered at scene startup, following the reference static asset cache;
they do not depend on asset-server availability or the disposable disk cache.

The mesh Physics tab keeps its level-of-detail selector and triangle-retention
slider on one row, without numbered steps. Optional source-file/preset actions
occupy a following row so they do not displace those primary controls.
Analyze sits at the right of the five VHACD inputs with a common caption height
and room for its busy state. Resolution exposes the Legacy quality presets from
200,000 to 2,000,000 voxels, retaining the 400,000 default and describing the
current budget in hover text. Existing custom values remain unchanged until an
explicit preset choice.

Texture decoding tries the bounded TGA decoder when memory signature detection
finds no format: TGA has no reliable magic bytes. Texture imports and material
maps share this path and its existing pixel/allocation limits; recognised formats
retain their own decoder and errors.

`imports/ui/zoom.rs` shows a material map large, from the material card's
map tiles; the model itself has the window's full-height preview column.
Closing the import window or pressing Escape clears the loupe and its
material-map GPU handle.

Mesh fee preparation retains invalid collision geometry for the import footer's
live diagnosis and explicit convex-hull conversion. The action invalidates the
quote, opens the collision preview and uses the existing asynchronous analysis;
it never edits visual LODs or drops triangles. Fee requests wait for a valid
prepared collision shape, with the protocol's degeneracy threshold unchanged.
The collision UI exposes VHACD's five analysis parameters; hull vertex limits
apply during analysis, without a separate post-analysis simplification stage.
The Analyze button uses the preview queue's pending/debounce state while hull
preparation is missing; a shared busy action face shows its spinner and status
without another clickable analysis request. Cached view-only redraws stay idle.

Embedded profile, Search and Marketplace pages share `App::web_has_focus`
and `focused_web` for native keyboard forwarding and the movement, gesture,
history and AltGr guards. Native Tab navigation stays with the browser instead
of focusing an egui widget. Marketplace releases its browser focus when closed
or minimized, following `LLMediaCtrl` keyboard ownership (#1725, #1968).

`world/inventory/system.rs` indexes system-folder lookups for inventory and
Appearance by inventory generation and root identity. Root-listed duplicates
retain their smallest UUID; incomplete listings retain the previous fallback.
All folder types, including absent ones, share one rebuild instead of repeatedly
walking a large inventory root while drawing visible rows (#1963).
`world/inventory/common_folders.rs` creates, once per login, the system
folders a new account's root lacks (Trash, Favorites, Calling Cards, My
Outfits, Current Outfit, Landmarks, Settings, Materials, Received Items), like
LLInventoryModel::createCommonSystemCategories: one change per folder, sent by
the application once the root is listed, the cache read and the region's
capabilities in (#5057).
`ui/appearance/perf_tests.rs` provides an ignored offline benchmark for the three
Appearance tabs with thousands of outfits or 200,000 ordinary inventory items.

`world/inventory/actions.rs` owns effective inventory permissions. `held_for`
adds a server-granted god level through the shared `with_god` exception;
`asset_uuid_shown_to` uses the same exception for protected UUIDs. Task
script/notecard group rights stay in shared helpers, with notecard editing
also gated by the containing object. Texture export still asks for the
ordinary full permissions, independently of UUID visibility.

`world/inventory/undo.rs` is the inventory's undo / redo history, one per
session for every inventory window: `App::submit_inventory_edit` records the
user's change (a draft of its step), `App::inventory_result` keeps it once
the server accepts it (`Inventory::changed`), and an undo is planned through
the same `actions` rules and sent back through `submit_inventory_edit`.
`world/inventory/trash_origins.rs` notes the folder each Trash entry came
from, in a per-account file written by its own thread, for "Restore to
<folder>".

`world/inventory/asset_ids.rs` is the asset id display rule shared by the Dev
Toolbox texts (`scene/describe.rs`, `scene/animesh_report.rs`,
`scene/sculpt_watch.rs`), the Sound and Animation Explorers, the Asset
blacklist, the item image window and the build tools' material tooltip: the
rule of `actions::asset_uuid_shown`, with the full-permission assets indexed
once per inventory generation, plus built-in ids, local textures and demo mode.
Other ids are written `hidden-<tag>` (a per-launch keyed hash), which
`dev_toolbox/legend.rs` shortens like a UUID.

AO account settings retain the last animation link/group UUID per state or track
folder (`ao::Account::animations`). `ao/runtime.rs` restores cursor positions by
identity and reports changed selections; `app/ao.rs` saves them through the existing
background settings writer after playback changes and AO UI choices. Inventory
ordering, cycle options, and the source animations remain independent.

Blended material batches retain their sorted order and per-face sidedness in
`DrawLists::blend_double_sided` and `blend_under_double_sided`, including
frame-packet reuse. The renderer splits consecutive runs at sidedness changes
and glow boundaries. Single-sided colour, rigged alpha depth and contact-depth
runs use hardware back-face culling;
only glTF `DOUBLE_SIDED` runs select their unculled pipeline twins. Fragment
checks remain a safety net, with the existing back-face normal inversion.
This follows `LLDrawPoolAlpha::renderAlpha` (#1727, PR #1814).
`RecordStore` classifies each tint and diffuse slot when writing the draw
record. The packet carries those bounds for the rigged prefix in
`DrawLists::blend_coverage`. The half-covered and nearly opaque passes
can shorten the ends of each run when even a fully opaque texel would
fail its test. An interior gap of at least 16,384 triangles can split
a draw. Smaller gaps stay in the same indirect call. Split and Layers
can also omit the fringe colour of a face at or above 50 % tint opacity
with a fixed full-alpha texel. Streaming slots stay eligible for fringes,
even while sharing a reserved texel. An incomplete set of reserved texels
at startup or a failed transfer of a fixed texel disables that shortcut
across all views using the table. Fringe depth,
unsplit colour and glow retain their original ranges and order.
`AURORA_DEMO_PBR_EMISSIVE=sided` isolates both
sides of single- and double-sided transparent faces.
`aurora-render/src/blend_tests.rs` rasterizes both windings through the production
colour and depth fragment cuts, with unclipped, above-water and below-water
specializations, to keep sidedness and water clipping consistent.
`aurora-render/src/light_skip_tests.rs` runs the production lighting functions
with and without the lookups the lighting leaves out where their result is
multiplied by zero (`light_skip` in `common.wgsl`: a legacy face without shine
turned away from the sun, or black): both must give the same light, and with a
normal, a shadow or a colour that is not a finite number the shortcuts must add
no such value. The same file holds the reads a face leaves out because it does
not use their result (`read_skip`): the sky's reflection and the reflected
ray's occlusion in `shade_pbr`, counted with and without the shortcut, and the
normal, specular and emissive maps a face does not have (`eval_material_base`
in `object.wgsl`), checked against the reserved textures' texels; and the one
walk of the lamps a legacy face takes its colour and its highlights from
(`legacy_local` in `object.wgsl`), compared with a walk for each.

Texture imports and material maps share the PNG channel normalization in
`aurora-assets/src/import_texture.rs`: expand luminance to RGB, retain alpha
and reduce 16-bit samples to their high byte, following
`LLPngWrapper::normalizeImage` (#1527). Preview and upload use those same pixels.

World Blend left picking (#1574) uses an exact alpha > 32 bit plane in
`scene/textures.rs::PickMask`, prepared on decode workers. Its legacy 2x2 plane still serves the
existing HUD and inventory rules. `scene/picking.rs::FacePick` carries the
left-button policy through actions and build selection, excluding worn
objects. GPU left/camera pick variants apply the same legacy alpha threshold to
`WORLD_BLEND_PICK` records, including animesh; right-button pipelines stay
separate. The default Blend mode retains this rule when binary texture
pixels are rendered as an automatic mask. Unknown textures remain pickable
until decoded. Classic avatar picks retain the legacy 10 cm attachment
priority behind the displayed body surface, including seated poses; worn
mesh bodies keep their existing 25 cm bounded search. Unrelated world
geometry and HUDs cannot claim this avatar override.
A left click and the hover cursor also follow LLToolPie::handleMouseDown's two
picks (`Scene::visible_action_point`, `interaction_at_ray_mode`): the
transparent pick (alpha ignored, invisible faces included) wins when it is an
attachment or has a touch script or click action of its own, and a prim whose
click action is None does not count; otherwise a visible actionable object
behind it, such as a scripted piece behind an invisible or clear prim, takes
the click and the cursor.

Faces omitted for zero TE alpha or classified as Hidden remain left-click
surfaces, including panels using the built-in transparent texture (#2269).
The ordinary ray search and the large-face hierarchy share `left_face_mask`:
explicitly invisible faces bypass the texture-hole mask, so the accepted face
also supplies valid touch UVs. The exact texture
threshold still filters inactive Blend faces. Scripted Mask surfaces enter the
CPU interaction search and the GPU transparent answer, while its visible opaque
answer retains the posed attachment behind a cutout. System avatar alpha layers
keep their displayed cutouts; HUD and camera pick policies remain separate.
Priority comparisons reuse the full-ray CPU candidates of the click or
hover query, excluding rigged geometry while retaining its GPU-hover request.
A plain left click and the hover cursor pass through rigged attachments, as
LLToolPie::handleMouseDown does for every rigged mesh (`pick_rigged = false`):
`scene/drawn.rs::RiggedClicks`, the three "Left click on rigged objects"
preferences (animesh on, the attachments we wear and those of other avatars
off), says which scripted rigged meshes keep the click instead; with Alt,
Ctrl or Shift held the click reaches what it reached before them
(`App::rigged_clicks`). The right click and the build tools read the drawn
faces whatever they say.
Every pick mode shares the large-face hierarchies and alpha tests;
the diagnostic reference still walks every object's triangles independently.
CPU interactions (touch, hover, menus, media, selection and placement), including
the large-mesh hover hierarchy, also reject back-facing triangles,
matching the GPU; explicitly double-sided PBR materials and their overrides
retain both sides. A transparent cube's invisible exit face cannot reclaim
a click that passed through its entry texture.
`FacePick::Geometry` preserves two-sided collision and foot-support queries.

Chat volume formatting (#1323) is shared by the Conversations renderers and
nearby-chat cards/lines: `ui/chat.rs::message_emphasis` and `message_color`,
with `ui/fonts.rs::TextEmphasis` carried through emoji runs, links and search
highlights. `ChatKind::volume` includes object messages. `ui/chat/volume_tests.rs`
checks the painted text across all renderers.

`imports/ui/launcher.rs` keeps the quick import bar's window id and Esc;
the bar itself is a floating block of the toolbars.
One shared Aurora glass overlay groups flat native action buttons and a drag
grip; the visible inspector or Permissions receives the accent state.
Preferences > Inventory persists `imports.icon_bar` (off by default) for
the shared Import shortcut/menu entry point. `imports/quick.rs` runs the
toolbar's quick imports (textures, materials, sounds): the files picked go up
without the list through `start_confirmed`, scoped to them alone
(`Imports::with_only`), after one price or 1024 / 2048 question drawn by
`imports/ui.rs`; anything that cannot go up as it is opens the import window on its type.
`imports/windows.rs` holds the typed ways in (upload_image, upload_sound,
upload_anim, the toolbar's typed buttons): each opens the one import window on
its type's category, over the shared drafts and asynchronous workers.
The queue's switch edits the same saved preference
and shows or hides the strip immediately. The Inventory preferences put this
choice after Received items; the strip's Folder icon opens the import window
and immediately requests the native directory picker. Confirmation is inline, in
the window's footer.

`world/inventory.rs::Inventory::apply` reconciles accepted folder readbacks
with the item records used by inventory views. Obsolete item/folder links are
removed once per response batch, including records no longer in the child lists;
older snapshots, originals and links in other folders are preserved (#1515).
Outfit demos use this same reconciliation instead of removing links themselves.
`world/inventory/items.rs` holds those records behind `Items`, which indexes
the links by parent on every write: a readback looks only at its folder's own
links, not at every record (#1963). It indexes the environments too, for
Quick Find. Reads go through `Deref` to the map; a
record lent out by `get_mut` is indexed again before the next lookup.

`imports/folders.rs` owns editable relative destinations for bulk uploads.
`folders/roots.rs` applies the optional source wrapper in mirror, type and flat
layouts. Include source folder defaults on and is persisted with import settings;
per-source names stay with the current queue. Wrapper edits retain manual inner
paths and invalidate affected mesh offers. Loose files have no automatic source wrapper.
`ui/source_root.rs` draws the checkbox and name editor in the "In your inventory"
card, above the mirror / type / flat arrangement. Loose files instead offer
Create folder and a name updated as typed. `SourceRoots::loose` wraps only drafts without a disk source
folder, preserves inner edits, and uses the same confirmed folder creation and
acknowledged UUIDs. Empty or invalid names block uploads without retaining an old
destination behind the displayed text; choosing default folders
ignores this grouping. The confirmation's shared-texture note is separate from
the price and appears only when selected material dependencies reuse an upload
key (including a previously acknowledged upload).
`imports/stage.rs` snapshots a local preview into a fresh upload draft,
retaining decoded sources and user edits without disk reads or image rescans.
It preserves local identities/attachments, isolates mesh job controls and fee
state, resolves local texture UUIDs into upload dependencies and applies the
shared destination policy without duplicating shared source pixels. A local preview row's "Add to the upload" moves it into the queue (its world
preview stays as the row's twin); paid transfers still require ordinary fee
calculation and confirmation.
`files/folder.rs` scans supported files on the import worker, retaining the selected
source directory and its nested paths without following reparse points.
`files/texture_names.rs` names a glTF material's maps from their image files and
types, and their uploads after the material.
`files/lods.rs` shares configured companion names with the mesh loader and orders
parents before prospective children; `files/folder.rs` suppresses only companions
that were successfully decoded and attached, retaining orphan/error rows.
`automatic.rs` starts acknowledged folder creation only after confirmation,
refreshes mesh fee offers against actual destinations and enforces the approved
per-mesh and total budgets before queueing paid transfers.
The "In your inventory" card of `imports/ui/studio.rs` shows the selected row's
folder as a path bar (a new folder there is only planned, made when it goes up),
its description and the next owner's rights. The queue keeps insertion order,
grouped by where the files came from. Confirmed uploads use
the existing inventory mutations one acknowledged parent at a time; server UUID
remapping, cancellation and partial failures retain confirmed progress. Initial
mesh fee queries may use the permitted root before confirmation; paid transfers
require acknowledged destinations and fresh offers. Custom routing sends
material/mesh dependencies to their parent's folder. Per-type destinations
remain the default until the shared Use default folders choice is unchecked.

`world/inventory_offers.rs::receive_inventory_offer` registers received-item
filing and applies the saved `Settings::auto_accept_inventory` preference
(off by default). Automatic answers use `World::respond_notification` before
creating a conversation card or raising attention, preserving native reply
destinations, filing, notification history and optional ShowInInventory.
Mute/flood filtering still runs first; give-to-RLVa offers retain consent.
The independent `auto_accept_inventory_chat` and `auto_accept_inventory_notify`
preferences default on, following the reference viewer. Accepted offers emit
a local Items system notice and/or an informational inventory notification;
either feedback path plays InventoryOffer once. Both off stays silent.
Shared resident/object application links retain inspection and privacy filtering.

Session layout uses Settings::nearby_chat_window for nearby-chat docking/visibility
and show_camera_controls / show_movement_controls for the Controls windows.
ChatUi::from_settings restores only nearby chat at startup and after logout; IMs,
drafts and focus stay session-local. Stable floater ids reuse ui_layout.ron for
geometry and minimized state; restoration does not raise a minimized window.
Contact sets import uses `world/contact_sets/importing.rs` to validate the
Legacy Viewer's complete LLSD account file and individual exports, then merge
membership without overwriting local appearance or aliases. It reconstructs
non-friend retention for individual exports and atomically saves the complete
merge before changing live state. `ui/contacts/importing.rs` shares the native
file picker and background XML reader between People and Conversations;
completion is scoped to the originating account.

`graphics_presets/saved.rs` holds named rendering quality snapshots (#1218),
persisted as an explicit allowlist in `Settings::graphics_saved`. Selection is
stored separately in `graphics_saved_active`: identical snapshots remain distinct,
and editing retains the selected name. The editor in `ui/options/saved_graphics.rs`
updates that profile with Save, asks for a name with Save as, marks unsaved changes,
and confirms duplicate names and deletion from each dropdown row's bin.
Graphics keeps parcel-isolation controls in its Parcels tab after Smoothness,
split into filtering options, the filter's scope list and always-visible parcels.
`ui/bars/graphics.rs` shares the built-in/custom choices and the independent FPS
cap switch between the FPS hover card (both bar layouts) and the system menu.

`imports/animation_model.rs` loads local rigged DAE/glTF/GLB preview models
on the import worker pool. A revisioned selection shares geometry and its
imported rest skeleton across all queued animations, including later additions.
Cancellation, failures and late results preserve the current model, even if
the originating row was removed. Each independent animation clock
uses that rest skeleton, and the existing preview GPU skins Bento joints.
Worker-computed bone-chain reach frames rotating tails/wings around the pelvis
without per-frame geometry scans or a rest-bounds crop.
Choosing Standard restores the dummy avatar. Preview models never enter the
upload queue or change animation bytes, metadata, inventory or world appearance.
`Preferences::animation_models` remembers model identifiers, names and local
paths across sessions. `animation_model_last` restores the last successfully
loaded choice by default; Standard clears it for the whole queue.
Selecting a saved entry loads it once on the worker pool;
the queue retains the selected model and caches other models weakly. Each saved
model has a removal icon at the right of its list row, so it can be removed
without selecting it first. The list stays open for further removals. Removing a reference
resets dependent previews and never deletes its file.
Only local source models are offered. Preferences ignore references to the
retired inventory snapshot format; its rez, capture and cleanup workflow is
removed.

`inventory/orphans.rs` in aurora-net implements the startup `findLostItems`
read: agent-only AIS `/orphans`, or a legacy null-folder request with items
enabled and folders disabled. It validates identities/owners, keeps links and
folder metadata, and distinguishes empty successful replies from failures.
`world/inventory/background.rs` includes this once-per-login read in its bounded
pool, even with a warm cache; obsolete replies are ignored and failures can
retry after a region capability change. `world/inventory/lost.rs` follows
`buildParentChildMap`: dangling cached items and ordinary folders go to Lost And
Found, protected folders return to the root, and library roots stay untouched.
The return sentinel is translated locally; genuine repairs use reliable parent
moves. Missing destination folders defer filing until their actual metadata
arrives. `AURORA_DEMO_INVENTORY=lost` exercises this startup path offline.

Interactive outfit changes defer new unworn object links in their COF write
(`world/appearance.rs::defer_attachment_links`), retaining explicit rez requests
and saved-outfit contents. Simulator-arrived objects use the registration below;
an Animesh refused at the account limit leaves no link to retry at login (#1623).
`sync_with_attachments` protects requested objects that arrive during COF readback
from the intermediate detach list and preserves explicit attachment points/modes.

`world/attachment_inventory.rs` fetches missing inventory records for ordinary
attachments independently of open floaters, with bounded retries. Once login
restoration and interactive outfit changes finish, it adds missing Current Outfit
links through AIS, without replacing the outfit or reattaching anything. A
simulator-confirmed detach during link creation removes the late link after
confirmation; failed readback reloads the COF before retrying. Transient avatar
absence during teleport preserves links. Temporary attachments are excluded.
`world/temp_attachments.rs` supplies inventory-only attachment IDs and points
for outfit preparation, planning, restoration and COF synchronization. Temporary
task IDs never become missing inventory records or outfit detach requests;
the complete worn lists remain available for attachment counts, explicit
temporary detaches and RLVa locks. Unresolved ordinary items still require
their inventory metadata before an outfit rewrite.
Manual removal recovers our worn roots through `ObjectDetach` when an item or
the COF remains unavailable, following `LLSelectMgr::sendDetach`. Healthy outfit
mutations retain their existing path. Recovery preserves RLVa point/source locks
and refuses unknown folder or scripted nostrip decisions until metadata arrives.

`world/inventory/parents.rs` distinguishes normal creation from AIS orphan
recovery. Following `processUpdateCreateInventoryItem` / `updateItem`, a newly
script-attached original retains its known folder or uses the Objects system
folder when its parent is null. `FetchAttachmentItems` / `AttachmentInventoryItems`
preserve that creation context through HTTP delays, detachment and teleport.
Attaching only adds a COF link; it does not move an original with a valid parent.
Generic AIS orphan reads keep their separate Lost And Found handling. Original
identities and permissions remain intact. Bounded reliable parent moves precede
COF registration, and pending assignments survive older folder/metadata reads
until confirmed readback. Existing RLVa inventory move rules apply.

Binding-array texture pages are limited independently of ordinary frame texture
bindings. `RenderSettings::render_scale_percent` reuses the separate world-target
path in `rlva/resolution.rs`; the RLVa resolution divisor takes precedence,
following the reference RenderResolutionMultiplier behavior. The user
scale uses CAS reconstruction and the Sharpness setting in one pass before
native-resolution labels, HUDs and egui (Catmull-Rom when no CAS applies:
Sharpness 0, HDR off). The reduced post pass leaves CAS off;
RLVa-only scaling retains its nearest-pixel behavior. Target changes
invalidate depth/occlusion history, and snapshots bypass the user's scale.

`scene/anim.rs` restarts active resident and control-avatar motions from one shared
instant for Ctrl+S, World and the resync toolbar command. Receipt signals,
simulator state and independent import previews are preserved. Native key dispatch leaves Save
to active script/document editors; inventory editors mark their focused field.

`app/audio_mute.rs` retains the native minimized state while the renderer
temporarily owns the window. Native resize events and the event loop apply
the transient master mute immediately to the audio mixer, parcel/prim media,
chat video previews and microphone transmission. Saved volumes, channel mutes
and the microphone toggle are preserved when the window is restored.

`ui/inventory/hover.rs` resolves photo and metadata pictures for the inventory's
shared item/folder responses. Each window finishes its hovered response against
the asynchronous UI image cache; only an actually displayed tooltip requests
its image. Links, outfit pictures and RLVa texture restrictions share the same
resolver in the Aurora and Legacy layouts.
`app/inventory_hover.rs` owns a separate 32-image LRU cache (at most 8 MiB
of 256-pixel RGBA images), expiring after 30 seconds without use. Streamer
interest ends when an image is complete or its hover is abandoned; cache
eviction drops the egui handle. Profile/editor interests survive those
releases, and obsolete worker replies cannot recreate released copies.

`app/ui_image_cache.rs` bounds the other interface images: the profile pictures
and `ui_images` that came from the streamer. A window keeps its texture only
while it asks for it (5 seconds later `want_ui_image`'s interest lapses, the
copy staying in egui). Copies neither asked for nor drawn for 30 seconds go,
oldest first, past 96 MiB (24 MiB under memory pressure), and are made again
when a window asks. What is drawn is read from the frame's shapes, since many
windows only ask for what they lack. Images that cannot be read again (local
imports, the demo's own) are never noted there.
`app/ui_refine.rs` follows the handles of those images (both a picture's and
the same asset's `ui_images` one) while one is coarser than its UI size, or
while that size is not known yet: each finer copy replaces the egui texture's
pixels in place. Past 300 s without a finer copy, an image still used (as the
cache above counts it) is retried every 30 s; one no longer used is let go.

`aurora-net/src/session.rs` keeps the last confirmed agent parcel. Selected,
hovered and build-tool property replies refresh its live metadata only when
the simulator and local parcel id match; its bitmap, bounds and notification
sequence remain those of the agent parcel. The same `AgentParcel` event feeds
voice, sound isolation, movement, permission indicators, music and media.
Identical refreshes retain the shared snapshot and leave live caches intact.
Environment versions trigger the existing parcel environment request; no-data
and obsolete agent notifications cannot restore stale permissions.
`ParcelVoiceInfo` updates spatial voice permission and estate/parcel channel
selection from server notifications without reading private-call credentials.
Its voice-only event preserves local music/media overrides and other properties.
It is scoped to the current circuit and parcel; an early notification is kept
only until initial agent-parcel properties arrive and is cleared on region change.

Chat message menus retain the selected transcript text alongside their target
(`ui/chat/line_menu.rs`), so Copy agrees with the keyboard through message arrival
and eviction. Web hyperlinks (`ui/chat.rs::web_link`, #6231) use the shared context menu independently of preview cards: Open follows the existing URL trust policy, Copy uses `web_target`, and `line_menu::inline` retains the transcript's reading pause and row highlight. `ui/chat/input.rs` shares a wrapping paragraph editor across
conversation panes and nearby-chat bars. Native paste/undo preserves line breaks;
The New line shortcut (Shift+Enter and Ctrl+Shift+Enter by default) inserts one
before completion or sending handles Enter, in every conversation. The chat
fields' shortcuts (new line, shout, whisper, ((OOC)), sent-message history,
conversation cycling) are rebindable actions of `keybinds.rs` (`is_chat`): the
app publishes them each frame and `ui/chat/shortcuts.rs` matches the fields' own
key events against them, while the world's dispatch ignores them. Whisper is
unbound by default, and Shout too (the volume menu shouts); the Whisper key in IMs and sessions is consumed, preserving the
draft and focus.
The editor grows to four visible rows, then scrolls (`input::Limits`; the
Aurora workspace's box, `compose.rs`, to thirty within the pane's room, its
buttons at the top and its scroll bar along the box's right edge). Its measured bounded height
reserves space in the transcript or bar without growing the containing window.
`ui/chat/channel.rs` shares the nearby-chat channel selector across all
conversation layouts and both local chat bars. Its channel (`ChatUi::chat_channel`)
stays outside the draft, like the Legacy spinner; `channel::resolve` applies it
when the text, OOC-wrapped first, has no `/n`.

The night sky (`aurora-render/src/stars.rs`, `sky_stars` in `shaders/env.wgsl`)
draws the 8,795 naked-eye stars of `assets/stars/stars.bin` (Tycho-2,
BSD-2-Clause, its brightest completed from Hipparcos) or the Legacy Viewer's 1,000 random stars (LLVOWLSky::initStars).
Both catalogues are sorted once, at startup, into the cells of a cube map, each
star repeated in the cells its point reaches, in one storage buffer (frame
binding 24); a sky pixel reads the stars of its own cell only and draws each
as a Gaussian: the real stars about a pixel wide at any field of view, the
Legacy Viewer's at their size in the sky (quads of 16 to 36 m on its 15 km
dome), so they grow when the camera zooms in, as there. The Milky Way is the map `assets/stars/milky_way.bin` (the
fainter Tycho-2 stars on a galactic longitude and latitude grid), a `R32Uint`
texture of its own (binding 25) read texel by texel in the same function: the faint stars' glow, and
their grain as faint points on a lattice fixed in the sky, and `sky_full` adds both under the clouds, so water and probes
see them too. `world/night_sky.rs` gives the frame the rotation from the
catalogue to the region: the real sky seen from the latitude chosen (a city
or a custom one, Paris by default), its hour from the region's
sun and its season from today's date, or the Legacy rotation about the vertical
(Preferences › Graphics › Environment, "Night sky", with "Sky seen from" and
"Star brightness", the place also in Personal Lighting).

`scene/terrain_surface.rs` streams and detects each region's four ground
assets, retaining classic texture composition or four shared PBR material
records. Classic and PBR terrain have their own shaders, pipelines and draw
lists (`terrain`, `terrain_pbr`, `terrain_mask`), shadows included
(`fs_shadow_terrain`). `shaders/env.wgsl` mixes their linear colour, ORM, normal and emissive
maps with triplanar projection and the Legacy Viewer's 8 m default repeats.
Terrain maps request the reference 2048 px decode priority. Asset UVs convert
the decoder's top-down rows to GL coordinates, including their gradients.
`world/terrain.rs` uses the reference default diagonal normal stencil and
accumulates tangents from indexed triangles. The existing eight-byte parallel
vertex stream stores both directions as octahedral snorm16 pairs; composition
and blend noise retain float precision in the main vertex UV fields. Four
material tangent transforms run before interpolation. The terrain shader keeps
the reference ORM roughness without additional normal-variance widening.
Height/noise transitions sample the reference 256-square two-dimensional alpha
ramp, retained in a reserved bindless texture slot with its linear mip chain.
Surface edits update records without rebuilding the heightmap meshes. Region
origin shifts also retain these meshes: chunk bounds stay region-local, with
the current region offset applied to visibility, shadows and reflections.
New geometry prioritizes the agent region and then the camera’s nearest chunks.
`world/terrain.rs::SurfaceState` keeps local previews, applied cover awaiting
the next handshake, and the region's ModifyRegion transforms separate.
The network requests those transforms on arrival, even with Region / Estate
closed. `ui/region/surface.rs` connects asynchronous GPU swatches, live picker
choices and cover-only cancellation to that state; only Apply sends changes.
`terrain_tests.rs` verifies the production material mixer, texture transforms,
triplanar normals and matching camera/shadow alpha masks with GPU samples.
Masked terrain participates in both sun and projector alpha shadow passes;
opaque terrain retains the depth-only fast path. `world/terrain_paint.rs`
implements the Legacy Viewer's experimental local paintmap bake and reset:
workers interpolate the terrain mesh's composition and blend noise, encode linear RGB weights
and stage a 2048-pixel mip chain (1024 for a card with little memory). Per-region GPU
records reference the clamped map without changing geometry. Frozen CPU weights
survive scene recreation; the staging memory is given back after each upload.
These local maps never enter estate messages.
The shadow pass owns its clamp sampler alongside the light parameters;
GPU mask tests use the production resource constructors and omit the scene's
sampler to verify that shadows have no dependency on the scene frame group.

`scene/physics_shapes.rs` connects the build inspector's saved physics eye to
selected collision geometry. Mesh header ranges include `physics_mesh` and
`physics_convex`; the mesh streamer fetches these only while inspecting.
`aurora-assets/src/mesh_physics.rs` decodes quantized base/decomposition hulls.
Rayon prepares parametric prims, convex hulls and collision triangles once per
shape/scale/type; dedicated GPU draw lists add translucent surfaces and edges
without changing visual LODs, world depth, picking, shadows or reflections.
None, flexible prims, HUDs and unknown simulator shape types are excluded.
Traditional sculpt physics remains undisplayed, as in the reference editor.

`world/bridge.rs` inspects an existing attachment before writing scripts.
Bridge 1.40 normalizes its copied library container at controller initialization:
a solid 1 cm box, default plywood mapping, white tint, zero alpha on all faces
and an empty description. Version checks upgrade the same inventory object;
attachment initialization reapplies the shape and surface after reattachment.
The `Verify` phase requires matching controller, query and IK replies from the
selected worn root, current region, folder and protocol version. A current
bridge resumes directly, including after a normal reattachment at login.
Missing scripts, an old version, failed bounded verification or explicit Repair
enter the existing update path. `save_pending` is set only after a confirmed
script compilation and is retained across interrupted updates until the save
delay has completed. An incomplete upload retains its update intent across
circuit changes. A changed HTTP-in URL never makes an unchanged bridge need saving.

Scene context menus adapt their live catalogue to the inventory arrangement
resolver/editor (`ui/context/customize.rs`). Seven independent profiles in
`Settings::world_context_menus` cover land, objects, self, other avatars, own
attachments, other attachments and HUDs. Explicit command keys omit picked
identities and coordinates; the current catalogue supplies all commands and
permissions on each frame. Lists and radial pagination use the same saved
placements. The radial editor opens the shared list editor, with the same
groups, filters, icon bars, hidden shelf, undo/redo and protected lock control.
The scene voice header sits outside that catalogue and the scrollable body,
so customization cannot move/hide it. Avatar technical actions use separate
display, information, reset, moderation and disturbance groups (#1135).
Clicked attachments keep object and wearer targets explicit; derender actions
belong to disturbance for objects, attachments, HUDs and other avatars.
Checkable scene commands use live check marks and retain the popup/submenu
hierarchy (including radial paths); ordinary commands explicitly close it.
The shared editor gives scene submenus outside-click dismissal instead of
closing on every selection. `context/toggle_tests.rs` exercises actual render
choices, sound/particle/block toggles, custom nested groups and dismissal.
Particle context clicks capture `scene/particles.rs::ParticleHit` before the
asynchronous object-depth read (`app/click_pick.rs`). Particle geometry follows
the rendered billboard, velocity-aligned quad or ribbon; cached source owners
survive emitter removal. `app/context_menu.rs` checks the captured hit against
foreground depth and can open a particle-only menu against the sky. Touch and
particle metadata use the original click ray, not the camera after readback.
Clicks retain an Arc-backed list of up to 128 distinct emitting linksets.
Context facts combine those with the clicked emitter and current object names:
Particles exposes object/owner filters and named children for other emitters.
`world/particle_filters.rs`, stored in `Settings::particle_filters`, keeps both
rule sets independent of mutes, derender and sound blocking. The particle
simulation applies them without affecting avatars or other communication;
Avatar > Disturbance > Block particles controls that same owner rule.
`App::new` returns a boxed application: the event loop retains a pointer rather
than another full application value on Windows' startup stack.
Scene reset clears only the current profile. `context/notecards.rs` validates
bounded versioned snapshots of all seven scene profiles, reuses the inventory's
COPY-aware picker and native transfers, and applies only correlated successful
imports, relocked. Inventory and scene documents have separate formats.
`context/object_profile.rs` renders the shared `build/ui/general.rs` editor
directly, with a private heap-allocated BuildTool holding only the requested
root and its drafts, keeping App small enough for the Windows startup stack. Native properties update both editors; outgoing changes use the existing
build commands and the normal permission/RLVa checks. The profile holds a live
simulator selection until closed; unrelated deselections preserve that root,
and closing releases it unless the build tools still select it. Group selection
and deed confirmation reuse `build/ui/floaters.rs` with separate widget IDs.
`context/object_profile_tests.rs` exercises actual pointer/keyboard editing,
sale and permission messages, target changes, HUD roots and selection lifetime.
Group names use the existing cached GroupNames request and pathfinding attributes
come from object flags. `context/pathfinding.rs`
shows searchable, virtualized RegionObjects / CharacterProperties lists from
`aurora-net/src/pathfinding.rs`, with correlated asynchronous requests scoped to
the clicked object's region; this reader does not edit navmesh or terrain.
`scene/mesh_inspection.rs` briefly requests the highest LOD for an avatar's worn
meshes, bounds failed streaming to five seconds and restores the inspector's
manual LOD without changing object or account preferences.
`context/avatar_textures.rs`
inspects live avatar bakes through the existing asynchronous UI image stream,
retaining masked identifiers and read-only thumbnails.
Land sitting uses the ordinary autopilot with a 0.7 m arrival callback;
interrupted/failed approaches never sit. Outfit category removal resolves the
confirmed COF and current attachment points and uses the existing appearance
policy, preserving body parts and RLVa removal restrictions.

The application constructor returns its runtime state on the heap, avoiding
large return-value temporaries on the Windows startup stack as editors grow.

`ui/inventory/single_folder.rs` is the window of "Open in a new window": the
whole inventory in the Legacy Viewer's single folder mode on one folder (its
`browse`), drawn by the explorer in the Aurora style and by its own Back,
Forward and Up row over a flat list in the Legacy style.
`ui/inventory.rs::bring_forward_shown` keeps one "Show in a new window" tree
and one single folder window per folder.

`ui/inventory/context_catalog/extra.rs` adds inventory commands to the shared
customization catalogue without changing existing identities or placements.
Folder UUID copying starts in the recoverable hidden area. Native document,
contact, appearance, environment, texture export and Marketplace paths execute
the commands after the menu returns; Marketplace menus share their eligibility
and dispatch with `ui/marketplace_listings/commands.rs`.

The shape and layer editors share `ui/shape.rs::appearance_controls`: independent
persistent Camera (`Settings::appearance_camera_movement`) and A-Pose
(`customize_animation`) switches, also exposed in Avatars > Animations.
`app/shape_editor.rs::sync_appearance_camera` owns camera capture/release;
disabling drops the saved return view and stops an active appearance turn
at its displayed framing without blocking manual camera controls.

`wearable_editor.rs`, `wearable_editor/catalog.rs`, `ui/wearable.rs` and
`app/wearable_editor.rs` edit the remaining body parts and system clothing.
They retain complete wearable assets, texture slots and tint parameters,
validate permissions and stale replies, share the appearance preview and
save acknowledgement path, and preserve other clothing layers when replacing
the saved item. The existing shape and physics editors remain separate.
Wearable percentage sliders round only on user edits and invalidate the preview
only when a stored weight changes; idle painting must not dirty fractional
parameters or continually restart the self-bake debounce.
`wearable_editor/bake.rs` compiles avatar layer definitions and composites
skin, clothing, tints and visibility masks on background workers.
`wearable_editor/preview.rs` loads relevant worn assets in bounded batches,
requests only the affected regions' source images, debounces edits,
uploads through the renderer's staging pool and publishes a complete local
generation. Resident image levels, including those of a texture that only has
its record in the disk cache, appear
without waiting for discard zero and rebake as finer levels arrive. Unrelated
wearables cannot block the edited region. It pins the server bakes for cancellation and releases retired
GPU slots. `wearable_editor/masks.rs` embeds the original character masks;
preview textures never enter the inventory or replace server appearance.
Local imports share their worker-prepared RGBA images with `PreviewSource`.
`local_bakes.rs` uses the same compositor for our own bakes on a region that
does not bake (OpenSim: `UploadBakedTexture` without `UpdateAvatarAppearance`):
it watches the Current Outfit folder, asks the region for the bakes it keeps
(AgentCachedTexture), composes and encodes the others on the scene's workers
once the finest picture of each of their textures is there (two minutes at
most at each attempt), uploads them and sends AgentSetAppearance;
`aurora-net/src/local_bakes.rs` holds the protocol (cache keys, the message,
the two-step upload).
Closing a wearable's texture picker retains the applied choice in its draft;
explicit Cancel restores the slot. Closing the editor retains the unsaved
Save/Discard/Cancel confirmation, including when its picker was still open.
Wearable texture pickers accept local textures for private previews; pixel
revisions trigger a new bake after a watched file reload. Removing a local
texture restores the edited slots. Shape editing uses the same compositor for
regions with local maps on worn layers. A local layer draft resumes after
closing Shape, and shape hints sample a small mip of each published bake.
The wearable picker snapshots its target slot, previews each selection and
restores that snapshot only on explicit Cancel; OK or close keeps the preview. The build
and wearable editors share `build/ui/common.rs::swatch`, including bordered,
crossed empty slots and consistent loading/transparent-image states.
`aurora-assets/src/wearable.rs` preserves original texture text when unchanged
and preserves metadata and future sections when textures are edited.

Mesh import acceptance follows `LLDAELoader` / `LLGLTFLoader`: file size and
retained mesh drafts have no additional fixed byte budget. Allocations and
source bounds are checked; mesh LLSD section sizes retain their signed 32-bit
wire limits. `import_mesh/gltf_skin.rs` caches complete node rest transforms,
adapts bind matrices and missing skeletal intermediates to the SL skeleton,
and applies the reference two-shoulder XY orientation detection. Rigged DAE
bind frames remain authored; object-axis conversion is separate.
Scenes retain source material symbols for authored LOD reordering and missing
`NoGeometry` surfaces, and glTF node identities allow independent authored LODs
for nodes sharing source geometry. Source palettes use 16-bit joint indices before glTF
usage pruning; encoded weights retain the protocol's one-byte joint indices.
The import defaults expose the generated-model allowance (768, divided across
source meshes) and mesh transfer timeout (600 seconds). Geometry and timeout
are frozen in the same quoted request. Quote confirmation time starts on receipt,
independently of a long fee transfer. Texture payloads follow used instances.
Flat axes retain the reference unit normalization scale; worker-cached actual
normalized extents keep preview dimensions and scene-span checks accurate.
After supported-joint filtering, unweighted source vertices inherit nearby
valid influences in normalized space before model splitting. High and lower
LODs consequently share the reference weight fallback in previews and uploads.
`imports/mesh/preview.rs` owns an independent standard-standing animation
controller per import. The shared animation streamer loads the reference
asset; normal and enlarged canvases receive only updated joint palettes.
Imported-position preview and joint-marker visibility are independent.
Markers use the same animated pose, are deduplicated, and retain the reference
1 mm radius (16 mm selected). Offline mesh demos seed the existing synthetic idle.

Ready chat media replace raw URL text through `ui/chat/previews.rs` in every
conversation style, while the stored message stays intact for history, search
and copying. Preview hover actions expose Copy link and Open in browser with
the original URL in their tooltips; image copying remains independent. Pending,
hidden, blurred, unavailable and disabled previews retain their text links.

Inventory landmark destination actions use the shared context-menu catalogue.
Saved orders gain unseen destination entries beside About without moving edited entries.
`world/landmarks.rs` retains at most one Copy SLurl and one Show on map request
while their asset and region handle resolve. Copy also requests map metadata for
the destination's real region name and origin. `app.rs` consumes each result
once, copying through egui or restoring and centering the world map; failed or
timed-out lookups report a translated inventory message.

`ui/chat/docking.rs` shares title-bar drop detection between detached conversations
and Contacts. The expanded Conversations window publishes its current-pass target;
only a primary title drag released there uses the existing reattachment path.
Detached entries leave both chat lists. Closing a detached nearby chat or Contacts
only puts its window away, still detached (Firestorm's `ChatHistoryTornOff` and
`ContactsTornOff`): `NearbyChatWindow::Hidden` and `ContactsSettings::window_closed`
keep that across sessions, and only attaching docks it.

First-person avatar visibility follows `LLAgent::needsRenderAvatar/Head` and
`LLVOAvatarSelf::updateAttachmentVisibility`: `CameraSettings::show_avatar_in_mouselook`
defaults off. System head faces and `avatar_lad.xml` attachment-point visibility
are classified once, independently of their material or skinning. Mouselook and
the own-avatar slot travel in the existing culling frame; GPU and CPU main lists
hide those faces without rebuilding records or disturbing the enabled body's
shadow/reflection geometry. HUDs and other avatars keep their ordinary visibility.
Camera visibility uses the completed mouselook transition, keeping the head
visible throughout the incoming approach (Legacy Viewer `cameraMouselook`).
The over-the-shoulder view (`Camera::shoulder_view`, mouselook's input with the
camera behind the avatar) is not first person: it keeps the avatar shown.

Seated first-person camera updates run after `Scene::update_poses`, sharing the
current animated eye positions used by look-at (`Scene::eyes_offset`). The camera
transforms that offset through the avatar and seat, applying shape and optional
hover once. Position constraints move the eye and focus together so mouse pitch
remains independent of terrain clamping. Seated first-person AgentUpdate controls
use that same displayed camera frame while retaining movement, script and RLVa
flags. Ground sitting uses the same deferred pose update and the Legacy Viewer
parentless eye-height rule. The ordinary standing view is retained by default.
The optional `CameraSettings::mouselook_follow_eyes` preference (off) instead
follows the complete animated eye midpoint in every posture, including rendered
hover; it moves only the camera position, preserving mouse-controlled world-space
aim.

Third-person body-part tracking (`CameraSettings::third_person_follow_joint`)
moves the camera and focus together by the selected joint's animated translation,
preserving the user's camera framing and pan. The translation is measured from
the avatar's own shaped rest pose (`Scene::joint_offset`), so shape and mesh
joint offsets never move the shot; a focus picked on land, water or another
object stops the tracking. The Preferences intensity control
scales that translation from 0% to 500%; 100% is the default and the unscaled
behavior.

`world/parcel_env.rs` follows the agent's parcel for the environments saved per
parcel: it knows the parcel by its region's UUID (RegionHandshake) and its local
id (ParcelProperties), as the Legacy Viewer's media autoplay does
(LLViewerParcelMediaAutoPlay), and asks the server nothing. A save also keeps the
parcel's area and bounding box and is not put on once they differ (a join or a
division gives a local id out again). It tells `EnvSelector` to set the local
environment aside and bring it back (`hold_parcel`, `settle_parcel`). The saves
hold asset ids, so they live in the account's `parcel_environments-<grid>.json`
(`Saves`, written off the frame thread like `favorites.rs`; in memory in the
demo), never in the shared settings nor in a settings backup; Preferences lists
them from `OptionsUi::parcel_environments`, names only. The session's
`local_environment_data.bin` keeps the set-aside environment, never a parcel's.
`demo_parcel_env.rs` is its demo.

`world/parcel_visibility.rs` owns saved parcel-isolation modes, region UUID/local
parcel identities and exact bitmap membership. Independent same-owner and
same-group options walk adjoining cells, including connected region borders.
Group matching resolves the assigned group on resident-owned land and the owner
UUID on deeded land, on both the current parcel and candidates. Explicit always-visible
parcels override isolation without broadening automatic discovery. They resolve
connected regions by UUID and read current bounds with `BuildCmd::ParcelRequestById`
(`ParcelPropertiesRequestByID`, as in `LLViewerParcelMgr::selectCollisionParcel`).
Both request types share bounded independent sequences from 1,000,000; replies never
enter About Land, Build selections or the agent parcel. Mask changes invalidate
scene records once; ordinary object movement uses the existing sync scheduler.
Discovery builds a separate decision and publishes it only after all its bounded
requests settle and included regions have confirmed identities, retaining the
last completed display while arrival data lags.
Always-visible masks stay in a session-local cache keyed by region UUID/local ID;
ordinary crossings reuse them immediately. Parcel overlays mark only that region's
cached exceptions for background revalidation. Cached bounds remain visible until
fresh bounds replace the complete decision; disconnected/replaced regions, changed
dimensions, removed exceptions and logout retire the corresponding cache data.
Hidden linksets release their draw records and visual asset references before
geometry preparation. Lights, particles, world labels and beacons share the
visibility rule. `demo_parcel_visibility.rs` supplies four offline parcels.

`world/sound_parcels.rs` applies the current parcel's bitmap/`SOUND_LOCAL` flag
and the source region's `ParcelOverlay` sound flag to world audio, independently
of camera position, visual parcel isolation and About Land's selection. Attached
sounds use the wearer's position; the ridden vehicle keeps the Legacy Viewer's
parcel exception while retaining sound-radius checks. `scene/sounds.rs` suspends
and resumes isolated loops and drops blocked one-shots, including pending and
already playing triggers. `App` also rejects isolated `SoundTrigger` events
before asset requests. UI sounds, local previews, music, voice and wind stay on
their own paths. `demo_sound_parcels.rs` supplies offline boundary scenarios.

`scene/sounds/history.rs` records actual world playback with stable voice IDs,
owner/source identity and global positions, retaining up to 256 rows. UI sounds
and independent local previews never enter the log. `ui/sound_explorer.rs` owns
the virtualized table, filters, frozen snapshot and multiple selection;
`app/sound_explorer.rs` resolves privacy-aware names and applies preview, stop,
camera and blacklist actions. Sound entries in `world/derender.rs` reuse the
account's Legacy asset-blacklist XML (AT_SOUND and worn/rezzed/gesture flags)
without derendering their owners. The blacklist projects each owner's flags
into separate rows keyed by UUID and category, and removes only the selected
bits in one atomic save. Removing the final category removes the stored entry;
object/resident entries still restore their hidden objects as before.
The avatar/attachment Disturbance submenu controls the three owner sound
categories with independent ON/OFF actions, sharing the local persisted mask
with Sound Explorer. Sound filtering does not use the Bridge.
The blacklist shows each unmasked UUID in a fixed-width column, searches by
name or UUID, and copies unique selected keys from the row menu. Its Blocked
shortcut opens the separate People mute list; Ignore never derenders an object
or adds a sound asset to the blacklist.

`world/animation_log.rs` records the newest 100 motions that a source started
on our avatar, from the AvatarAnimation source blocks (our own motions only
while the window is open). `ui/animation_explorer.rs` owns the Animation
explorer's table and stand-in avatar canvas; `app/animation_explorer.rs`
names the sources, poses the stand-in on its own motion controller (the
default body built by `imports::preview::dummy_avatar` on a worker) and
applies stop, stop-and-revoke and blacklist. Animation entries of
`world/derender.rs` (AT_ANIMATION) drop the motion from every avatar's
signals and ask the simulator to stop it on ours.

`world/portals.rs` owns this viewer's own walk-through portals: our portal
and the returns of our journeys, immutable for their two minutes, each with
its crossing gate. Nothing is sent to the region or read from it, and no
bridge is needed: portals were once announced to other Aurora viewers over
region chat, taken out under Second Life's shared experience policy
(AGENTS.md, "No data of our own in shared places"). Opening our portal needs
the right to build where it stands (`world/land.rs::agent_can_build`,
allowAgentBuild); an unknown parcel refuses and is asked for
(`app/land_rights.rs`). A return needs no land right: nothing is placed in
the world. Crossing is a voluntary plane crossing after a 1 m clearance:
standing inside, involuntary motion, position jumps and the arrival of a
teleport never trigger. Traversal uses the movement controls already
filtered by `update_move_input`; nearby-chat focus can pass movement arrows
and does not independently veto them. `app/portals.rs` then uses the
ordinary user location teleport boundary, retaining RLVa and simulator
destination access checks.
`scene/portals.rs` shares one GPU quad with an analytic Aurora surface,
depth-tested and sorted with world transparency/glow. Theme violet, indigo,
teal and navy drive its flowing depth, fine rim and soft corona; the GPU
animation clock runs it, with a static reduced-motion variant. No texture or
particle uploads; unchanged portal records are not rewritten. `ui/portals.rs` provides
World > Portals and depth-occluded destination labels with the remaining
lifetime. This is an Aurora feature; ordinary teleport behavior follows
LLAgent::teleportViaLocation and teleportRequest (`indra/newview/llagent.cpp`).
Photo isolation hides portal surfaces and their world labels while preserving
the portals, clearance guards and the posed body cut; choosing subjects or
leaving photo mode restores live surfaces.
`app/portals.rs::Journey` carries a single, expiring return intent across the ordinary teleport boundary. Only AgentMovementComplete opens the return; failure, logout, expiry and a different arrival region discard it. Portals request arrival facing away from the return aperture four metres behind the avatar, so held forward movement cannot bounce the traveler back. The return derives a paired UUID from the source (reversing twice restores it) and keeps its expiry; within one region, the portal crossed is itself the way back.

`ui/places.rs` routes Legacy Landmarks folder creation from the toolbar to the
Landmarks root and from the gear or context menu to the selected folder or
landmark's parent (the link's own parent for linked landmarks). It reuses
`places/aurora.rs`'s name dialog and `world/inventory/actions.rs::create_folder`;
both Places layouts use the shared restricted name field (printable ASCII
without pipes). The captured parent and the typed name are checked again
before the Legacy inventory mutation; the parent must allow a child within
the Landmarks tree's existing row-depth limit. A refused name retains the
dialog's draft. `app/inventory.rs` keeps its shared mutation lock, undo history
and server reconciliation, while Places owns the completion feedback for the
matching request. A rejection is shown in Places and Nearby Chat; the Legacy
notice clears on switching to the Aurora look. A successful creation in
Landmarks clears its filter, expands the new folder's ancestors and reveals
its server-assigned row without changing Inventory's selection.

`ui/places/drag.rs` shares landmark/history cargo and a floating icon/thumbnail preview
between all Favorites access modes and both Places layouts. Favorite reordering
consumes only releases inside its visible list; scene releases reuse the inventory
portal path.
History drags snapshot the exact arrival, including visits without a landmark;
the map resolves their region asynchronously without inventory creation or asset
requests. Only Favorites rows reserve a reorder grip. Landmarks and History retain
their ordinary row layout while accepting drags. Pending history drops keep the
same timeout, teleport and session guards as landmark drops.
Search Places and Land rows, including All's places, share this cargo in both
layouts without a reorder grip. Their parcel UUID survives query/selection
changes; a missing arrival uses one ordinary ParcelInfoRequest on drop, then
freezes ParcelInfoReply's coordinates before the asynchronous region-map lookup.
`app/portals/landmark.rs` resolves inventory landmark drops asynchronously through
the ordinary landmark and map caches, including variable regions. A scene drop
opens our portal at the selected support, with a shared overlay hint.
Inventory items are never consumed;
Ctrl insertion retains its existing behavior. Pending drops expire and cancel on
region/session change, teleport or item replacement. `app/portals/demo.rs` drives
actual world-drop input and a walk through our portal for offline coverage.
Successful landmark scene drops release inventory keyboard focus, including its
short-lived list-focus restoration, while keeping inventory windows open.

Remote `TeleportFinished` events carry the simulator's flight flag. The ordinary
arrival path applies both flying and grounded states with the explicit fly-after-
teleport preference. Only the current agent circuit may update our avatar's
animations; late packets from a previous region cannot restore stale flight.

`scene/portals/clipping.rs` assigns a stable entry side from the posed
body and worn-object bounds, independently of locomotion or teleport gates.
Every system-body, skinned-mesh and rigid world-attachment face receives the
same finite elliptical opening. Fragment clipping uses world positions after deformation;
stationary roots, moving limbs, large attachments and animated attachment
points are included; fragments beyond the plane but outside the oval remain
visible, including its rectangular corners. The decorative corona never
enlarges the cut. Active subjects stay fully animated instead of using an
impostor. Color, alpha, depth/Hi-Z/contact shadows, picking, glow and reflection
passes agree, including GTAO mesh-normal and blended-contact depth. Its opaque
normal pass uses a clipped variant only during an intersection; the ordinary
compact normal vertex path is retained otherwise. MSAA depth uses the same cut.
Opaque depth and shadow fast paths remain unchanged when no
cut is active. The existing one-vector draw-record field holds the center and
a compact horizontal entry direction, with no record-stride growth. CPU picking
uses the same opening; `aurora-render/src/portal_tests.rs` renders the production
fragment cut against rotated/transformed samples. HUDs and unrelated geometry
are excluded.

Bridge 1.35 repairs the query script's posing-consent key checks: LSL permits
key validity in a condition but does not define unary `!` for a key. An integer
helper preserves rejection of malformed and null UUIDs in both HTTP requests
and incoming consent messages. The shared handshake version forces existing
attachments to compile the corrected query source through the usual factory.

`ui/follow.rs` provides the compact controller opened by avatar Follow;
`app/follow.rs` applies live distance changes and opt-in blocked-follow recovery
through the ordinary teleport/RLVa path. Saved `autopilot::FollowSettings` default
to 2 m and stopping on an obstacle. Recovery waits for arrival and precise target
geometry, expires after 30 seconds, and cancels on failure, manual movement,
Stop, closing the controller, or Escape once the camera is back on the
avatar (a recentring Escape leaves it running). A recovered pilot requires at least
one metre of actual travel before another automatic recovery can be requested.

`ui/inspect/` draws Inspect, a board of tiles: `mod.rs` the window and its
rows, `wide.rs` the tiles (the objects in 3D, items, complexity or land
impact, Made by, Worn on / Owned by, figures, prims) and what one narrows in
the others, `model.rs` the prims gathered into objects (body areas, badge
tiers, shares), `details.rs` the Legacy prim table of the grown Prims tile,
`people.rs` the complexity among the people here. `app/inspect.rs` selects
the prims, builds their rows and answers the window's actions (profiles, Look
at). `ui/board.rs` is the board Inspect and Area Search share: packing on
four, two or one columns, a tile that grows, rows with one Tab stop, virtual
lists, table headings.

`object_stage/` is their 3D view: `mod.rs` keeps one model per window up to
date (refused under RLVa's `second_camera_blocked`), `build.rs` takes the
objects from the caches on the main thread and makes the model on a worker
(every prim owns its bones, so moving and isolating are a new palette; what is worn
follows its wearer's joints, and what is pointed at is found in
the bones' own space, without skinning), `layout.rs` where the objects stand, `own.rs`
what has a skeleton of its own: an animesh, and the parts of the avatar's own body that show. `ui/object_stage.rs` draws it with
`aurora_render::preview::paint_stage` and its controls. `View::studio` lights it
(`preview.wgsl`: analytic lamps that a rough surface blurs, a key light with a
shadow map, a floor, Khronos PBR Neutral tone mapping), `Highlight` outlines
parts (`preview_outline.wgsl`), `preview_blend.rs` sorts a studio's see-through faces pixel by pixel with the
lists and shader functions of the world's exact order (`blend_exact.rs`),
`preview_mips.rs` makes the smaller sizes of every preview's textures. It asks nothing of the
network and shows no asset id.

`ui/area_search.rs` and `ui/area_search/table.rs` draw the native Area Search
window and cache its filtered, sorted, virtualized object rows.
`ui/area_search/model.rs` counts what the window shows once per result list
(distance bars and bands, owners, kinds, what is for sale, ranks) and names the
filters that are on. `chart.rs` is the distance chart with its two handles,
`sheet.rs` the filters (three-state kinds, click action, permissions, price,
scope, the six fields), `list.rs` the lists (bands, owners, for sale, the whole
table with the name kept in view, the card of the selected object), `wide.rs`
the window's board of tiles (its only view). All edits apply immediately. Save as default
persists the filter options, the "Search in one field" texts with their
regex switch, and the list's sort column and direction; never the quick
search text (#6095). Compiled regex filters survive
live snapshots; one matching-limit failure cancels the rest of that batch,
with diagnostics in the footer.
`settings/area_search.rs` owns typed defaults and Legacy-compatible
`openfloater/area_search` link encoding/decoding, routed by `slapp.rs`.
Aurora retains its broader physical/temporary defaults, live text search,
precise inclusive distance ranges, parallel filtering and multiple selection.
`ui/area_search/selection.rs` keeps its multiple row selection, which the
right-click menu acts on through the object menus' actions. `app/area_search.rs`
prepares live rezzed-object snapshots in parallel, resolves distinct owners,
creators, last owners and groups, and reads full metadata using bounded select/deselect
packets while preserving Build and Inspect selections. Metadata has a separate
live-object cache, independent of the build tool's small cache. Land impact has
its own live-object cache, supplied by GetObjectCost batches of at most 64 ids,
at most 192 outstanding, with timeout-bounded retries. Unknown costs remain unknown.
Attachments are opt-in; ancestry distinguishes attachment roots from child prims,
and distances use their bone-anchored scene transforms. Exclusions run before requests. Recent query
provenance survives window closure through the network timeout, so delayed and duplicate
full replies do not fill Build's cache. Build still receives metadata it already
uses, selected/inspected prims and unrelated replies; other consumers see every reply.
Closing the window stops requests; region changes reset the list. The parcel bitmap uses the same
`landmarks::in_parcel` rule as other parcel features. This lists received objects,
including optional neighboring regions and linked prims, rather than promising
a server-wide parcel inventory. Reference: `FSAreaSearch::findObjects`,
`isSearchableObject`, `matchObject`, `processRequestQueue`, `requestObjectProperties`
(`indra/newview/fsareasearch.cpp`).

`blender_live/` implements LiveMesh: the opt-in loopback Blender transport, bounded v1 rest-mesh
snapshots and UI. `blender_live/token.rs` draws the key each start of the preview
writes to the user's data folder, which the add-on must send before it is greeted. Both matching Blender package layouts are bundled by
`blender_live/addon.rs` and exported to ZIP on a worker, using the shared atomic
file writer: a native extension for 4.2+ or a classic add-on for 2.93–4.1.
`installer.rs` discovers bounded application directories, PATH and Windows
application registrations, with a remembered manual executable picker. Opening
LiveMesh does not start discovery; only Search for Blender requests it.
Install in Blender chooses one executable, checks it and installs the bundled
plug-in directly, with worker-driven status steps and an explicit completion
message. It upserts only that executable's report and preserves other rows.
Discovery and installation run on workers, with at most two
read-only Blender probes at a time. The bundled `blender/install_bridge.py` asks
each executable for its actual version/profile and uses Blender's native offline package
operators. Installation backs up Aurora's prior package and preferences, verifies
every bundled file plus activation, restores files on failure, and saves only
the changed Aurora enable state. An OS file lock serializes writes to a profile;
newer plug-ins are never downgraded. Each background process loads its native
preferences normally, disables scene script auto-execution and never saves a
scene. Avoiding explicit preference reload works around a Blender 4.2 crash
while preserving unrelated add-ons/settings. Manually
selected executables are stored in `blender-installations.json` under Aurora's
configuration directory. Existing Blender windows are never restarted or closed.
A dedicated thread validates, normalizes and encodes the latest snapshot;
`app/blender_live.rs` maintains private objects in `world::objects::PREVIEW_REGION`.
Rigged sources remain render-only attachments under our avatar. Static sources
use ordinary normalized mesh geometry, with stable source/batch UUIDs and one
editable local linkset per independent Blender source. Negotiated `object-links`
retains distinct parented static sources with one root and metre-based offsets;
`blender_live/links.rs` owns hierarchy placement, reparenting, family bounds and
parent resolution. Nested Blender parenting is flattened to a single mesh root.
Every static draw prim is a direct child of one root, including material
batches. The source tree and object/prim counts reflect that hierarchy. Native
object context menus and the shared Edit linked mode govern selection; local
menu actions resolve before simulator/inventory handlers. `blender_live/objects.rs` owns their
session placement, scale multipliers, world-origin rebasing, body/HUD attachment
and derez state. Local tool commands are consumed before network/demo dispatch;
right-click uses the native object menu with local actions. These objects
have no simulator identity or touch action. Arrival cleanup excludes these private roots from stale
simulator attachments. Normal GPU skinning supplies animations and avatar shape;
existing draw objects retain their geometry while replacement meshes load.
`scene/blender_live.rs` resolves local rez/drop support through the shared
triangle picker (including elevated floors), and retires obsolete assets as soon as their geometry has
no references or pending jobs. `blender/aurora_live/` is the shared Blender 2.93+
implementation, with main-thread rest capture, a separate socket worker and a
single latest-snapshot mailbox. `tracking.py` stores scene-owned synchronization
groups independently of Blender parents: multi-add chooses the active static
root, transient row selection supports click/Ctrl/Cmd/Shift in display order,
and Make root reassigns a complete family. Group uses only selected entries;
Ungroup expands a selected root to its entire family, otherwise detaching only
selected children. Removing a root from the list promotes a member. Stable
source IDs anchor range selection across reordering without retaining deleted
objects. Group IDs, root flags and explicit
independence survive save/load and Undo/Redo; their signature schedules updates
even when RNA callbacks are not replayed. `exporter.static_roots` resolves both
explicit groups and inherited parenting into the existing flat `object-links`
format. Per-scene automatic/manual settings gate dirty
captures at a seconds-based interval, including membership changes; an explicit
refresh captures immediately or waits for the handshake. Initial connections
always capture. Comparing prepared content suppresses identical automatic
revisions, including idle texture-paint ticks, while sharing payload buffers
with the worker. `docs/BLENDER_LIVE.md` describes setup and
wire limits; `blender/tests/` exercises real Blender capture and transport.
`maya/aurora_live_maya/` is the Maya 2022+ client of the same protocol: `convert.py`
holds its pure rules (Y-up centimetres to SL metres, skin binds, weight ranking,
corner packing, colour tables; `maya/tests/test_convert.py` runs them without
Maya), `capture.py` reads meshes and skinClusters through OpenMaya,
`materials.py` reads shaders and file textures, `lods.py` prepares the Import / LOD bundle (existing or `polyReduce` levels), `shape.py` builds the skeleton and reference body of a shape transfer (its checks in `shape_rules.py`, with the bundled `avatar_skeleton.xml`), `build.py` holds the undoable skeleton/skinned-mesh/weight builders, `rigs.py` finds SL rigs, `rig.py` creates a rig and its display layers (rules in `rig_rules.py`), `weights.py` the weight tools, `controls.py` IK, Root/COG and look-at controls, `mayastar.py` and `shape_apply.py` apply a shape (through MayaStar, or by moving joints and rest geometry; `bindinfo.py` records the shape's bind), `session.py` tracks changes
with dirty-plug callbacks and a Qt timer, `ui.py` is its window. It ships with
the Blender plug-in's `client.py` (no Blender import) and a drag-and-drop
`install.mel`; `blender_live/addon.rs` bundles it for Setup › Maya.
For packed peers, capture reads RNA weights once, ranks/normalizes the strongest
four in NumPy and creates detached immutable geometry buffers directly, avoiding
per-corner dictionaries and a second Python packing loop. Legacy export/LOD
callers keep the ordinary representation. Editing gestures get a 150 ms quiet
gap before automatic capture; manual refresh bypasses it and animation playback
cannot starve updates. Packed capture reads the base rest mesh directly when
there are no shape keys or enabled modifiers other than Armature; other cases retain
evaluated-clone capture. Material-only updates reuse the cached geometry buffers
and refresh materials/images; geometry, membership and export-setting changes
invalidate that cache. Status changes redraw only the View3D sidebar region,
without waking every viewport at each timer tick. The socket sender sleeps until
new work or its existing two-second heartbeat instead of polling at 10 Hz.
Live capture isolates source failures, rolls back their image budgets and removes
dangling parent links before sending the remaining valid sources. Strict export
callers still fail atomically. Per-entry transient errors open a dialog from a
warning button, with wrapped details and a copy action. The timer boundary retains the callback after
unexpected exceptions; material polling failures cannot block geometry capture.
Negotiated `compressed-snapshots` uses a `ZLIB` prefix and lossless zlib on the
socket workers. Wire frames remain bounded to 64 MiB, decoded JSON to 256 MiB;
decompression rejects incomplete/checksum-invalid streams and trailing data.
`geometry.rs` decodes negotiated `packed-geometry` surfaces: base64 little-endian
52-byte corner records (position/normal/UV f32, four u8 joints, four f32 weights)
and u32 indices. They retain the same values as JSON's f32 conversion, with no
geometry simplification, and pass the ordinary limits and content validation.
If a source still exceeds the peer budget, the client sends the valid subset,
remaps used images, removes dangling links and reports source-ID errors back to
Blender's rows. Latest revision matching discards stale transport diagnostics.
Optional negotiated source UUIDs keep Aurora's per-object visibility/removal
stable across renames and render-batch splitting. Prepared sources share immutable
import scenes and decoded pixels. Negotiated `import-lods` requests identify a
source and a transient request UUID; `blender/aurora_live/lods.py` resolves its
per-entry settings and prepares existing or disposable reduced rest meshes.
`blender_live/import.rs` validates the four-level reply on the transport worker,
unifies bind/material layouts, and pads missing surfaces with NoGeometry.
`imports/live.rs` turns those scenes into a mesh row with all four File LODs
already assigned. The app reports the streamed objects each frame
(`app/blender_live.rs`, `follow_live_rows`); the window lists those without a
row and asks Blender, one request at a time, for an added object or for a
followed row whose object changed and has been still for `live::QUIET`. The
new levels replace the row's own (`live::follow`), keeping its settings, unless
it is held: quote pending, price confirmation open, or uploading.
Preparation never requests a quote or upload; the normal review, quote and
confirmed upload workflow follows. Preview-only
elbow/knee flexion inspects skinning without altering the uploaded mesh.
Hidden/removed sources keep receiving edits, with no simulator traffic.
The LiveMesh floater (`blender_live/ui.rs`, a compact window of the Inspect
family: `board::surface_shape` cards, `widgets::count_tabs_marked`) has a
summary card (the program the plug-in named in its features control,
`Status::program`, parsed and bounded by `Program::parse`; the revision, the
counts, Enable preview or Stop) above three tabs, retained across reopening
with separate scroll positions, one file each under `blender_live/ui/`.
Objects (`ui/objects.rs`) holds the search and its View sheet
(`ui::ListView`: sort, filter, Hide all / Show all), then one row per source
(linksets fold to their prims; each row's time comes from a per-source digest
made on the transport thread,
`PreparedSource::digest`; its live thumbnail, `blender_live/thumbnail.rs`, is
an unskinned `aurora_render::preview::Model` capped at 20,000 triangles and
128-pixel textures, built on the job pool once the digest has settled, and
shown larger in Quick look, with a sweep while `Thumbnails::updating`; a
rigged part is skinned as a change from the skeleton's rest, so Quick look
bends it with `thumbnail::bent_pose` without rebuilding it). A row opens in
place (`Live::quick_look`): its Quick look, a static object's placement (a
Derez, Detach, Drop or Attach keeps the previous placements of the root and
its prims in `objects::Undo`, for the Undo toast under the summary card), its
figures and Import, which hands the object to the mesh importer
(`Live::upload_requested`). Avatar (`ui/avatar.rs`) the elbow and knee bend
(`scene::anim::PreviewBend`, applied to our avatar's local pose after the
animations, drawn only), the Fit lab (`blender_live/fit_lab.rs`: which
mannequins and what they play; `world/mannequins.rs` makes them like the
animation editor's mirror, client-only copies of our avatar and what it
wears under ids of their own, each with its own visual parameters, our
shape with a `Body`'s sliders changed, so the scene gives each its own
skeleton, morphs and pose while the worn meshes' geometry and skin binds
stay shared; a worn object whose signature changes is copied again, one
taken off goes; its range of motion, `world/fit_poses.rs`, builds the pose clips (eight held, one in turn) and a
lowest-priority pelvis anchor as local animations; its clipping map,
`aurora_render::fit_clip` with `shaders/fit_clip.wgsl`, takes the
garments' faces and the other skinned faces of those avatars as two CPU
lists like the poser part's, draws the garment's outer faces (both sides of a double-sided material) to a depth of
its own and the visible body to a mask after post, and composites where
the garment lies within reach behind the body) and the shape transfer; Setup
(`ui/setup.rs`) Get started, the installation, progress, completion, the Maya
plug-in, the manual ZIP export and the folded Connection (port, Remove
meshes).
Each source row requests its own fresh LOD bundle;
visibility and bulk removal remain independent of import selection.
Setup lists detected Blender versions and installed plug-in versions, with a
per-installation Install/Update/Enable/Reinstall action. Manual ZIP export remains
available in a collapsed section.
`shape.rs` / `app/blender_shape.rs` authorize an explicit worn-shape transfer
against the resolved COF target's current owner and Modify bit. Asset/item/rights
are rechecked after download and worker preparation; other avatars and unknown
rights fail closed. The worker deforms the bundled system body and all 159 joints
from the shape asset alone. No attachment geometry or textures enter the payload.
Negotiated `shape-transfer` controls carry one bounded reference over loopback;
Blender confirms only after its main-thread undoable operator creates a new
collection, or `shape-apply` applies it to the active selected SL armature.
Creation waits for Object Mode; application accepts Object/Pose Mode and restores
the latter after its rest update. Pending operations expire outside those modes.
`shape_transfer.py` validates data before mutation; creation preserves existing
work and the live list. Shape-specific inverse binds cancel the transferred
rest scale/offsets when sending meshes back, preventing double shape deformation.
`shape_apply.py` stages generic rest/mesh/key changes on disposable datablocks,
preserves pose controls and weights, and delegates Avastar rigs to their enabled
slider updater. Connection is independent of mesh selection or list contents.
`compat.py` maps renamed Principled sockets and uses bone collections in 4.0+
or named pose groups and armature layers in 2.93–3.x. The mesh exporter reads
corner normals in 4.1+ and calculates split loop normals in older versions.
`blender/aurora_live/starter.py` creates the full Bento/Fitted Mesh armature
from the same packaged `avatar_skeleton.xml`, and optionally an editable
quad T-shirt with normalized weights, UVs and an Armature modifier.
New rigs default to Blender -Y forward, matching Avastar. The default AUTO
coordinate mode derives each armature's horizontal left axis from canonical
rest-joint pairs (including aliases), converting vertices, normals and bind
heads together to SL +X. It ignores current pose and object placement, supports
mixed +X/-Y rigs in one snapshot and needs no vendor-specific metadata. Partial
Aurora rigs retain an orientation hint; otherwise ambiguous partial rigs keep
the previous native fallback. Explicit native/-Y overrides keep their original
serialized enum numbers, and existing rest data/scenes are never rotated.
`weights.py` solves automatic heat weights on disposable rest-pose copies,
validates all selected objects, then publishes normalized four-bone weights
without changing the source armature or non-bone groups. `materials.py`
captures connected Principled PBR inputs, UV maps and bounded embedded images;
node signatures and texture-paint ticks supplement dependency-graph updates.
`rigging.py` manages SL/Bento part visibility across collections/layers and
optional independent hand/foot IK target/pole controls, preserving SL rest
bones. Pose selection and visibility use `PoseBone` in Blender 5 and `Bone`
in older APIs; Edit Mode visibility stays on `EditBone`. In Blender 5,
`Bone.hide` affects Edit Mode only, so pose display must not read that flag.
Default poles use the avatar's geometric facing: behind elbows and ahead of
each knee, at joint height, with separate arm/leg distances. Near-straight
SL leg splay does not define the pole direction; deliberately bent FK limbs
retain their bend plane. Switching and explicit pole repositioning seed an
analytic two-bone triangle in that plane using shortest-arc rotations, then
calibrate the native solver's X/Z pole angle from the seeded bend. This avoids
sideways knees during vertical foot lifts and stabilizes straight arms. Neutral
SL leg splay moves slightly into the pole plane without changing rest bones
or ankle targets. A separate corrective action recalibrates active legacy
knees with targets/poles fixed. Existing files are never recalibrated or
repositioned automatically, preserving authored control poses and keys.
`handles.py` builds cached, unlinked custom-shape meshes with continuous edge
outlines for IK hands, feet, elbows and knees: rounded frames/platforms and
simple diamond/circle poles, without decorative cages or 3D lettering.
Hand frames use the wrist's local XY palm plane and local Y finger direction;
their cache revision migrates earlier vertical frames without rotating bones.
Feet use the SL foot direction transformed back to bone space, keeping their
rest soles horizontal. Teal/coral side
colors use pose-bone color overrides in 4.0+ and separate pose groups earlier.
A per-object size property updates only widgets. Registration/load migration
fills missing or older Aurora shapes while retaining authored custom widgets;
explicit refresh replaces those too. The timer and load hook are removed on
unregister. No widget operation modifies solver state or deformation/export.
The ordinary Back group contains only the classic pelvis/torso/chest and
resets the four folded Bento spine joints to hidden on both show and hide.
Head/neck is separate. A collapsed Advanced bones section exposes the four
spine joints; ALL/DEFORM and the legacy BODY operator remain available.
Classification follows canonical aliases. This changes no rest matrices,
parents, deform flags, animation, weights or export membership.
`posing.py` adds optional non-deforming Root/COG and independent classic/Bento
eye targets. A pose-space Child Of inverse preserves the original pelvis
pose and SL parent/rest hierarchy. Root parents only Aurora helper bones;
IK targets and eye targets follow it in either creation order. COG movement
leaves active IK targets anchored relative to Root. Eye Damped Track constraints
start disabled and bake the visible eye matrices when disabled again. Canonical
aliases, shared armature copies and selection/mode restoration are supported;
foreign constraints and reserved-name conflicts fail before mutation. Unlinked
custom-shape datablocks never enter the scene or live capture. All helper
poses remain local to Blender and never enter the live deform palette.
`skinning.py` evaluates unposed donor copies and transfers world-space surface
or nearest-vertex weights, or cleans existing weights; all targets are
validated before publishing four normalized deform influences. `tools_ui.py`
owns the rig/IK/skinning operators and translated sidebar sections. The Aurora
parent panel selects Live / Skeleton / Controls / Weights through a transient
WindowManager enum; the panel draws only the selected category, avoiding stale
child-panel polling when a category changes. Connection settings and starter
creation are collapsed by default, also with transient UI state. Non-deform
controls never enter the live joint palette; Blender poses stay local.
`tracking.py` owns the scene's persistent synchronization list, native UIList,
add-selection and remove operators. Enabled object pointers drive capture and
dependency watching; membership polling detects Undo/Redo and scene switches.
Disconnecting stops the worker while leaving entries and pause flags intact.
`blender_live/appearance.rs` validates image dimensions, bytes and PBR fields,
builds mips and stages uploads on the socket worker. `blender_live/staging.rs`
holds the pool it stages in and the last snapshot's images: one GPU device's,
replaced together at a GPU recovery. Image UUIDs derive from
pixel content. Preview geometry owns material/image references: retirement
waits for the last geometry reference before freeing materials and GPU slots.

Water exclusion faces use the viewer-local `WATER_EXCLUSION_TEXTURE` alpha-ramp
UUID. `scene/textures.rs` resolves it without a network request; visually hidden
faces retain a dedicated GPU culling bin (and a CPU fallback list). Before scene
colour, the renderer draws water in white and front-facing exclusion surfaces in
black into an R8 mask with independent nearest-interface depth. This follows
`LLDrawPoolWaterExclusion::render`: water in front wins, exclusions in front hide
surface shading and above-water fog. Ordinary objects, shadows, reflection
captures and underwater fog retain their own depth and visibility. Attachments
and rigged meshes do not generate exclusions, as in the Legacy Viewer.

`world/beacons.rs` keeps the saved source filters and property-lines switch,
and the session's ownership and particle visibility switches.
`scene/world_overlays.rs` collects object beacons in parallel and retains only
their changed invisible-face records. `ui/beacons.rs` draws the long axes and
depth-tested short guides through the shared world-label GPU pass. Parcel
ownership and boundaries reuse the terrain geometry and one small cached
ParcelOverlay texture per region (`fs_land_overlay`); terrain updates and
origin changes therefore use the same geometry and transforms as the ground.
`ui/owned_land.rs` uses the existing PlacesQuery/PlacesReply path with a null
query UUID and DFQ_AGENT_OWNED, separate from group holdings and totals.

Object particles sample the containing region's `WindGrid` at each live
particle's render-space position through `scene/particles.rs` and
`aurora_prim::particles::ParticleSource::update_with_wind`. Only `LL_PART_WIND_MASK`
particles pay for the lookup. Region offsets, neighboring grids and particles
outliving their emitter share this path. Outside the known regions the main
region supplies wind, as in the Legacy Viewer; without a main grid it is zero.
The grid owns Legacy interpolation/scaling, and the simulator retains the
Legacy velocity relaxation before target and acceleration updates.
Build > Edit particles keeps its parameters, greying rules and LSL output in
`build/particle_editor.rs`, its window in `build/ui/particles.rs` and the
opening, target picker, Copy and Inject flow in `app/particle_editor.rs`.
The preview is a local source of `ParticleManager::set_preview`, keyed beside
the prim's own source (`Source::emitter` gives the place it follows), which is
hidden meanwhile. Inject creates the script item in #Aurora, uploads it with
UpdateScriptAgent and puts it into the prim with RezScript.
`ik_edit/poser.rs` adds Build > Poser over the same shaped Bento skeleton
as the IK editor. `poser/overlay.rs` owns joint selection and manipulation,
sharing skeleton geometry and transform gizmos. It bypasses IK Edit's
goals and poles.
`poser/kinematics.rs` uses the numerical chain solver for positional edits
and world pins, retaining every shaped parent offset. Unreachable targets
yield at the chain's reach. Imports retarget non-root translations through
the same solver; only an unparented root may translate freely.
Per-subject immutable pose snapshots
override the final animation palette with local rotations, positions, scales
and optional world locks; owned animesh use their actual skeleton model.
Posed subjects bypass automatic grounding/body physics and remain fully
updated when ordinary avatars would use impostors. Eligibility is checked
every frame. Closing releases poses by default, with an explicit keep option.
`poser/{data,controls,bones,ui}.rs` implement history, paired joint groups,
presets, symmetry, numeric controls, trackball, library and settings.
`poser/compact.rs` is the default compact window (the same state as the full
one in `ui.rs`) and the pure rules of the markers on hover and of a click on
another posed avatar.
`poser/trackball.rs` projects joint axes and rotates in the rendered camera
frame, including camera roll. `poser/scale_gizmo.rs` edits local scale channels
with axis/uniform handles and one undo checkpoint per drag. `poser/together.rs`
holds the joints added with Shift + click and gives them the selected joint's
change (rotation, move, scale ratio). Poser visibility
uses the active Body/Face/Hands/Misc/Physics group for markers, shafts and hits;
changing tabs replaces selection before drawing the scene overlay.
`poser/{document,storage,bvh}.rs` keep identity-free, shape-relative pose
documents, bounded file I/O and BVH export on the background pool. Native
animation preparation reuses the existing document/codec and human-controlled
import preview. `poser/storage.rs` returns the successful save path to the UI;
the refreshed library selects that entry and reports its full path, and native
file pickers start in the account-local poses directory (#3169).
`poser/legacy_pose.rs` reads the Legacy Viewer's (and Alchemy's) `.xml` pose
files into those documents, from Open a file or a whole folder converted into
the library; the animation ids such a file records are not kept. Poser does not
start IK-project autosaves or object imports.
The poser's part under Ctrl is drawn and picked from the subject's meshes:
`poser/world_hints.rs` turns the part into a 256-bit palette joint mask
(collision volumes, attachment points and the inner spine follow their bone;
the face takes the head, a hand its wrist) that the frame uniform carries
(`FrameParams::part_joints`); `scene/mod.rs` lists the subject's skinned faces
(`part_faces`, visited with the GPU lists too); `vs_part_mask` grades each
vertex's weight share on those joints into a two-channel mask drawn with the
scene's depth test, composited by `selection::Overlay::new_part` (a fading
tint on the subject, a halo on the outer outline only). While Ctrl hovers the
subject, `aurora-render/src/part_pick.rs` reads the visible part under the
cursor a frame or two later (`FramePacket` request, `FrameResult::part_pick`,
`Renderer::take_part_pick`). `FrameParams::part_classes` packs four bits per
palette joint; `vs_part_pick` sums each part's weights at the vertex and the
fragment chooses among their interpolated shares, independently of triangle
index order. The poser offers the nearest projected bone within that part;
the bones decide until a pick arrives or for an animesh. Both part passes
honor material sidedness and resolve nearest coverage in a private copy of
post depth, including unrigged blended accessories, without modifying scene
depth. FSR's display depth supports that copy too. Readback slots carry
monotonic sequence numbers so a reused slot cannot deliver an older answer
over a newer one. `renderer::part_tests` exercises the production shaders
and shared pipeline states on the GPU; `part_pick` also tests slot reuse.
`world/poser_consent.rs` owns the region-scoped consent we ask (request,
accept, refuse, stop, cancel), nonces, timeouts and cooldowns, and the texts
of the dialog. `app/poser.rs` drives the transport and the ended notice. The
dialog itself is shown by our bridge (`world/bridge/query.lsl`, through the
private HTTPS query service): a standard `llDialog` to the resident, answered
with its buttons or `stop` in nearby chat, whatever viewer they use. No
message goes to another viewer (AGENTS.md, "No data of our own in shared
places").
See [the local trial and validation](docs/POSER.md).

Native links share `ui/chat/action_marker.rs`: a parsed action chooses its
Tabler icon before the unchanged destination text. Wrapping text
and console/bubble LayoutJobs share that prefix; the marker is part of the
link's hit area while transcript selection keeps the original message text.
The reserved glyph uses the surrounding text's metrics, preserving the
sentence baseline and line height. Unknown commands use a localized readable
fallback; their actual URI stays available through the copy-link menu.

RLVa is an explicit opt-in (`Settings::rlva_enabled`, false by
default), exposed in Preferences > RLVa with the session's active
restrictions. `world/rlva.rs` owns parsing, object-scoped rules, strict
exceptions, protocol replies and garbage collection. The shared exception
checker requires secure issuers by default and all issuers under permissive=n;
non-strict behaviours keep permissive exceptions. Channel exclusions reuse
that checker and require the native general restriction. Its `policy.rs` checks
the common action boundary; `inventory.rs` resolves #RLV paths and validates
COF deltas, attachment/layer locks and scripted nostrip. `camera.rs` supplies
temporary camera settings and exclusive ownership. An empty `@setcam_textures`
(and its synonym `@camtextures`) substitutes `IMG_DEFAULT`
(`aurora_prim::te::IMG_DEFAULT`), which is bound as the built-in 0x7f grey
(`textures::MISSING`) and never fetched, as the Legacy Viewer paints that id
locally (`LLViewerTextureManager::init`). Avatars and attachments keep their
textures. An explicit texture id is still fetched. `modifiers.rs` builds what
the RLVa tools list: behaviours, exceptions and the global modifiers (`ui/rlva.rs`
draws them). `events.rs` handles
permission/teleport consent, command notifications and stand returns.
Script attachment permission requires an actual addable point. Auto-accept
uses simulator ownership flags and distinguishes worn objects without relying
on inventory availability. A removal-locked worn HUD keeps ordinary HUD
visibility enabled and disables wireframe, including temporary HUDs.
`editing.rs` checks linksets and material/media writes. `environment.rs`
keeps scripted sky, water and day cycles separate from saved local choices.
`sitting.rs` records actors only at accepted native sends, observes confirmed
seat transitions and retains the previous parent for stand notifications.
A forced ground sit leaves an object seat first, then rechecks the action
after standing; disabling or a stand-return teleport cancels the delayed sit.
`wardrobe.rs` compares complete COF clothing/bodypart snapshots only when
inventory generation changes. It skips the initial baseline and incomplete
fetches, then emits all wearable removals before additions.
`groups.rs` resolves forced group/role changes through native membership and
role data, retains the actor across asynchronous replies and applies the
reference's 60-second throttle and single early change for the lock owner.
Simulator-triggered group changes restore only the last permitted group;
the internal restoration actor cannot activate an arbitrary group.
`privacy.rs` provides display-only identity/location projections, keeping
canonical cache records, transcript file identities and region coordinates
intact. Its text filter replaces each place and name in turn, between word
boundaries, as RlvUtil::filterLocation and filterNames do;
`privacy/anonyms.rs` holds the Legacy Viewer's lists of stand-ins, English
followed by the interface language's own. Name exceptions,
limited avatar menus, location writes, application links and teleport offers
are checked at both their native UI paths and the common action boundary.
`land_gate.rs` holds the `@showloc` rule of About Land and Region / Estate
(own parcel, group parcel with a return power, region owner or estate
manager) and `LandGate`, the open-time check the frame loop steps for each
of the two windows.
The current teleport-history label follows location privacy without losing
its navigation coordinates; persisted arrivals omit a hidden current place.
`effects.rs` owns per-object sphere/overlay modifiers, tween targets and
overlay linkset arbitration. `aurora-render/src/rlva.rs` runs at most six
depth-aware sphere effects after glow, tonemapping, antialiasing and scene
selection, with two reusable composed-scene targets; separable blur
uses distinct per-pass uniforms. No effect means no targets or GPU passes.
`rlva/overlay.rs` composes bindless overlay textures after world labels and
before HUD attachments, including photos without an interface. The native
texture streamer also supplies a compact CPU alpha mask for object clicks;
terrain navigation, HUDs and transparent holes remain usable.
`watchdog.rs` tracks attachment items across object replacement, restores a
locked lost inventory item after SaveAssetIntoInventory (15-second fallback,
30-second retries), and rolls back a wear whose actual point is locked. It
checks the locks of what is worn once a frame, and after a message of commands
only when something came on or went off: a scripted wardrobe sends hundreds of
messages at once (#7458). The walks of #RLV (`inventory.rs`, `SharedCache`)
are kept until the inventory changes, whatever locks come and go.
Replacement adds first, then removes only unlocked predecessors, preserving
locked COF links. Its internal actor authorizes only the exact pending item
and point or rejected predecessor. `temporary.rs` applies point/source locks
to attachments with no inventory record; `aurora-net/src/attachment_detach.rs`
addresses ObjectDetach to their simulator. Disabling clears all recovery work.
`debug.rs` validates allowlisted writes and other issuers' setdebug locks.
The render-resolution divisor resizes the actual 3D targets, including
depth, occlusion, TAA/SMAA, DoF and post processing. `rlva/resolution.rs`
upscales their composed result before world labels, overlays, HUDs and UI;
depth picks map physical window pixels to the scene's actual dimensions.
HUD selection keeps a separate full-resolution mask. The ordinary path
allocates no reduced-scene target and runs no upscale pass.
Script replies use `NetCommand::ChatReply` and `aurora-net/src/chat_reply.rs`:
one reliable shout, including an empty response, UTF-8 truncated to the
protocol's 1023-byte limit. They bypass user chat splitting and redirection.
The simulator's llOpenFloater ("URLFloater" GenericMessage) is read by
`aurora-net/src/url_floater.rs` into `NetEvent::UrlFloater`; the app opens it
like any other web link (`open_web_link`: refused schemes, link question,
browser choice), never with more trust.
`app/rlva.rs` dispatches
forced actions through the native application handlers. Camera constraints
also cover the free camera; HUD text and avatar tags are filtered at drawing.
Disabling clears rules, queued commands and temporary camera values. No
restriction is saved to settings or restored for a later account.
Forced outfit transactions retain their issuer through the asynchronous COF
reply and attachment sync. A later query waits until the preceding outfit
transaction finishes. Inventory moves/copies compare lock sources, and
renaming or removing a parent cannot invalidate explicit folder locks.
`app/teleport_lookup.rs` retains the issuer, destination and orientation of
named teleports behind a single request ticket. Map resolution only returns
that ticket; the app sends the resolved teleport through the common guard.
Superseded replies are ignored. Maturity deferrals also retain the issuer;
disabling cancels delayed script teleports while preserving user requests.
`rlva/teleport.rs` normalizes scripted destinations after named lookup and
before the action guard. Current large regions retain their local coordinates;
remote destinations use the native 256-metre tile. The no-angle look field
uses local position plus X; explicit headings remain unit vectors.
`rlva/naming.rs` handles balanced attachment-name blocks and legacy folder
syntax. `rlva/numeric.rs` reads every number and key of a command as the
Legacy Viewer does (`std::stoi`, `std::stof`, LLStringUtil::convertTo*,
`sscanf` vectors, LLUUID::set and parseUUID); the places that compute with a
value keep their own guards against `inf` and `nan`. `rlva/dictionary.rs` is
the Legacy behaviour dictionary in registration order, which @getcommand
lists. `rlva/startup.rs` keeps the settings RLVa reads once when it starts
(at the login) and retains the commands received before the login completes.
`rlva/switch.rs` holds whether RLVa runs in this start of the viewer, apart
from its saved switch: it starts with a login, and once it runs a change
applies at the next start.
`collection.rs` is shared by forced wear and worn-inventory queries:
it folds point folders and single-level folder links, includes gestures,
honors shared-wear and prefix preferences, and reports missing targets for
asynchronous fetching. Query counts use one ancestry walk per collected item.
Path queries preserve original COF order, return one path for getpath and all
paths for getpathnew, and fold only one parent. Folder-lock link traversal
remains separate. `relative.rs` waits at most thirty seconds for a missing
controller attachment, without blocking other issuers; issuer cleanup or disable cancels
the callback and resumed wear rechecks the ordinary action policy.
`preferences.rs` persists user choices separately from session restrictions.
`rlva/im_queries.rs` handles online version/stop/list/exception requests after
mute/friends-only checks and before IM receive restrictions. Listing uses the
native notification consent path, with an explicit remembered preference.
`aurora-net/im_reply.rs` encodes bounded busy/normal responses independently
of user IM locks; disabling drops pending responses and permission questions.
`rlva/communication.rs` implements native IM substitution and busy replies,
offline/staff exemptions, conference participant send checks and the existing
session exemption for startim. Resident, group and conference creation share
that predicate before changing sessions or calls. Initial group invitations
check the group UUID; conference invitations censor the initiating sender.
Existing multi-agent session traffic follows the separate native receive path.
Teleport text obeys receive/location privacy; forced acceptance overrides
status rejection while preserving lock checks and do-not-disturb replies.
`rlva/legacy_strings.rs` holds the texts RLVa sends to the other party (busy
replies, @stopim and @list answers, hidden teleport text) word for word from
the Legacy Viewer's rlva_strings.xml, per interface language with English
for a missing key, since the other side's scripts may compare them.
`rlva/rename.rs` observes confirmed new attachment arrivals in legacy shared-wear
mode. It appends a point name or creates/reuses a folded point folder, waits
for metadata confirmation, bounds retries and preserves later manual renames.
Disabling cancels its work; already-sent inventory replies still update the
ordinary inventory model without restarting the naming workflow.
`rlva/interaction.rs` answers whether an object may be interacted with at a
hovered point (@interact, @fartouch). The world's cursor, hover tips and
one-click actions ask it, with the touch, sit and buy rules of the send
boundary (`app/object_actions.rs`, `hover_tips.rs`), so that the interface
does not offer what the boundary would refuse.
`rlva/wear_locks.rs` snapshots what the locks leave of wearing (add, replace)
and taking off, by item, point, layer and folder, for the inventory menus
and buttons (`Facts::rlva`), which see the inventory but not the world; its
per-folder lock sets are cached while the lock inputs stay equal.
`rlva/force_wear.rs` gathers the force commands one object sends in a row
(`@detachall:a=force,@attachallover:b=force`) into one `appearance::Action::Force`,
a single COF update, merged like RlvForceWear (a wear cancels a pending removal
of the item, a replacing wear drops the pending wears of its slot). The RLVa
queue also waits (up to 10 s) while a requested detach is still on the avatar,
since the COF write is acknowledged before the objects leave.
`rlva/last_points.rs` remembers, per account (`rlva_attach_points.json`,
written by one background writer once changes settle and on logout or quit),
the point each object was last seen attached to while RLVa is on: an
inventory item often carries no saved point, and Wear needs one to know
which lock it meets.
`rlva/offers.rs` keeps native acceptance separate from shared-gift filing.
UDP and HTTP inventory deliveries retain their transaction after applying
their folder headers. Only the matching accepted gift may create its path,
move and rename; every step waits for confirmed inventory metadata. Its
internal actor authorizes exactly the pending mutation. Disabling cancels
filing and restores ordinary filing for unanswered notifications.
`controllers.rs` resolves ExperienceEvent attachments through the shared
experience cache and AttachmentResources. It applies temporary-controller,
maturity and blocked-experience preferences, clears late-identified issuers
and checks child prims at the common action boundary. Unresolved names expire
after five minutes; resolved blocks last until detach or global disable.
The network's `session/experience_events.rs` handles native UDP/HTTP generic
messages, retaining the experience invoice and attachment name.
The OwnerSay source gate separately uses the packet's attachment state and
AttachItemID marker for temporary attachments of any origin, even without
inventory or experience metadata. With the option off these remain ordinary
OwnerSay chat; existing restrictions are not retroactively removed.

`chat.rs` follows native OOC/ellipsis choices and exempts directed object chat
and owned worn attachments. Redirection uses one bounded protocol reply by
default, with optional word-boundary splitting. Hidden received messages stop
before chat history and bubbles. `version.rs` retains immediate handshakes,
including legacy/new strings, protocol 3.4.3 and implementation 2.4.2, with
creator/name-based 2.9.28 compatibility. Name regexes compile once per edit
and use bounded fancy-regex evaluation for native lookarounds/backreferences.
`login.rs` persists only UUID-scoped next-login flags. Ordered, coalesced atomic
writes run on its own worker; shutdown flushes the final snapshot. Demo mode
uses in-memory state. Global disable clears these flags as well as all locks.
Native teleport entry points preflight the common RLVa action guard before
starting progress UI or demo transitions, including chat shortcuts, history,
landmarks, map actions and invitation acceptance. History cancels a rejected
pending move without changing its cursor. Network sends still recheck policy.
Named lookup and maturity callbacks also preflight delayed user teleports;
late refusals enter the ordinary failure path to release progress/history.
`diagnostics.rs` owns bounded session feedback and the console issuer. Only
explicit console input can enable channel-zero local replies, and closing
cleans that issuer alone. `ui/rlva.rs` uses the shared native Floater for
restrictions, locks, live visual modifiers and console output. Received-command
logging is opt-in. Typing permission gates animation, chat and AgentUpdate;
strict attachment replacement is checked before COF edits and again by the
watchdog once the actual point is known. Experimental command discovery and
acceptance share one catalogue; already-active restrictions remain removable.
[RLVa validation status](docs/RLVA.md) lists the implemented families and the
human grid checks required before publication.

`world/rlva/boundary.rs` is the RLVa send boundary: `World::rlva_send_boundary`
reduces an outgoing command to what the restrictions leave of it and says
whether it leaves, is dropped or is refused, and `rlva_note_sent` records what
RLVa remembers of a command that left. `App::send_from` calls both for every
command, whoever asks.

`world/rlva_selftest.rs` is the RLVa self-test, the Dev Toolbox tool T1 of
development builds (`available`: any build profile but `release`). The human
starts it, logged in, from the tool then its confirmation dialog
(`Runner::request`, `Runner::confirm`); the only other start is
`AURORA_DEMO_RLVA=selftest` in demo mode. The runner is owned by `App` beside
the bridge and stepped each frame (`app/rlva_selftest.rs`). It sends nothing
itself: it queues `Out`s that the application passes to the same `send` path
as the interface, so that the real boundary is what is tested, and it reads
the boundary's answer (`Runner::boundary`), RLVa's replies (`Runner::reply`)
and the world. `rlva_selftest/factory.rs` prepares the test's inventory
(`#RLV/~AuroraSelfTest`, copies of the Library object, one link) and its
worn relays, found again by exact name, place and owner before anything is
created, never renamed, moved or deleted; the Library search, the attach
request and the script calls are shared with the bridge
(`world/bridge/factory.rs`). The relay script `world/bridge/selftest_relay.lsl`
repeats with `llOwnerSay` what its owner says on a private negative channel
(`bridge::private_channel`); without a script engine (demo mode, unit tests)
the same text is delivered as the owner-say of the worn test object.
`rlva_selftest/guard.rs` is the one gate of what a case or the cleanup may
send: commands that name the test's own items or, in phase 2, the prims the
run rezzed itself and still owns; what changes an object passes only as a
probe that the boundary refuses. `rlva_selftest/cases.rs` holds the phase 1 cases
(rules checked at the boundary, replies, wear round trips),
`rlva_selftest/cases_chat.rs` the phase 1 chat and IM cases (volumes,
redirection, emote cuts, typing, hidden teleport requests, strict @*from),
`rlva_selftest/cases_world.rs` the in-world ones of phase 2 (rez, edit,
touch, sit, fly on its own prims), chosen apart in the dialog. Whatever ends
a run (failure, timeout, Stop, RLVa switched off, a teleport, a logout), the
cleanup releases the restrictions, stands up, lands, removes the run's prims
and takes its objects off, from the world's state alone.
`rlva_selftest/report.rs` is the report (one `PASS` / `FAIL` / `SKIPPED` /
`KNOWN` line per case, no id in it), shown by `ui/rlva_selftest.rs` and logged
with the prefix `rlva-selftest:`. `rlva_selftest/sim.rs` answers the test's
commands offline with the demo's own building blocks.

Explicit profile openings restore their destination through the shared floater
expansion, following `LLFloater::openFloater`: avatar profiles (both layouts),
groups, Places/standalone place details, experiences, payments, abuse reports
and Marketplace. URI commands use the same inventory/search/map openings for
all text sources. `ui/uri_restore_tests.rs` renders real destination windows
to check reopening and intentional minimization between requests.

Notification identity names carry typed avatar/group/experience/object targets in
`world/notifications.rs`, retained by `world/notification_history.rs` across sessions.
`ui/notifications/text.rs` styles and hit-tests their exact text spans with the
chat's glyph-range geometry, dispatching the existing native profile/SLapp actions.
Cards, presence toasts, friendship prompts and history share those links; clicking
a name leaves the notification's answer pending. Place links retain their existing
chat renderer and region badges.

Attachment frames follow `LLViewerJointAttachment` and `LLXformMatrix`: a bone scales its attachment joint's local offset, while rigid object sizes and linked child offsets retain their own scales. `scene/avatar.rs::AttachPoint::frame` shares that rule between CPU/GPU anchors and automatic hover; appearance hints use the same absolute bone frame. `scene/joint_overrides.rs` selects joint positions and nonzero pelvis fixups by greatest mesh asset UUID, independently of object arrival/traversal order. Scale locks from every qualifying mesh remain independent of the winning position. The pelvis is converted from root-relative Legacy coordinates to Aurora's feet-origin skeleton, without canceling its local translation in the root height correction. Animation position tracks still set absolute local positions, including the pelvis. Ground control avatars receive their own pelvis fixup; worn control avatars cannot deform the wearer.

`scene/draw_limits.rs` holds the Legacy Viewer's drawing limits. An animesh's position and scale fixups (LLControlAvatar::getNewConstraintFixups) are worked out at each frame from its animated box (`anim_box.rs`) into `World::animesh_fixups` and applied by `anchors::skeleton_model`, so the rigged draws, the culling and the GPU picking follow them. An attachment root's offset is clamped to 3.5 m where its transform is composed (`Scene::object_transform`, `anchors::anchored_or_moving`); the object keeps the offset the simulator sent.

Rigged mesh compatibility uses `scene/anim.rs::Rig::skin_joint` to resolve
skin names and aliases, falling back to the pelvis for unknown names as
`LLSkinningUtil::initJointNums` does. World skin bindings, appearance hints
and automatic foot measurements share that rule and preserve each mesh's
inverse bind matrix. Vertex joint indices are bounded to the mesh palette
before remapping, following `LLSkinningUtil::getPerVertexSkinMatrix`.

## Scope

`world/pointat.rs` owns selection/grab hints (ViewerEffect type 15), with
the Legacy Viewer priorities and offset throttle. `build::pointing_target`
retains the picked point in the selected prim's frame and excludes worn
objects. `app/pointing.rs` updates selection look-at and point-at, honoring
Privacy's `lookat.private_point_at`. Remote hints share object-removal cleanup
with look-at. `scene/anim/pointing.rs` supplies the editing arm's IK and
additive gun targeting torso through the ordinary animation priority blender;
it runs inside the existing parallel pose workers. Neither motion sends
AgentAnimation requests. `demo_pointing.rs` exercises local/remote hints,
release, privacy and gun aim offline.

`world/beams.rs` owns the selection and give beams (ViewerEffect type 7,
LLHUDEffectBeam): the beams received, dropped with their source or target
and faded out after their duration, our tractor beam sent every 0.25 s
toward the point-at position (idleUpdateTractorBeam) and the one-second
beams of gives and drops (`App::fire_beam` in `app/pointing.rs`, called by
`app/inventory.rs` and `app/inventory_drag.rs`), and the `beams::Settings`
of Preferences › Build and › Aurora. `ui/beams.rs` draws them on the world
layer, hidden by the scene: Aurora's thread from the left wrist to the
side of the target, or the Legacy Viewer's particles. `demo_beams.rs` is
`AURORA_DEMO_BEAMS`.

`world/anti_spam.rs` owns session-local counters and source/category blocks,
following NACLAntiSpamQueue::checkEntry and the incoming message handlers in
`indra/newview/NACLantispam.cpp`, `llimprocessing.cpp` and `llviewermessage.cpp`.
It filters chat text, prompts and offers before notification/attention work and sounds
before asset requests or playback. PreloadSound events retain object and owner
UUIDs (`aurora-net::SoundPreload`). Newline floods follow the Legacy Viewer's
LF threshold and shared IM block, including owner aggregation for nearby chat.
Scripted inventory offers identify their owner; the own-object option includes
those sent by our avatar's objects. Settings persist; blocks do not. Preferences
› Protections (`ui/options/pages/protections.rs`) resets counters or unblocks one source.
Its Cx rows participate in preference search, modified settings and page reset.
`demo_anti_spam.rs` supplies synthetic floods through the production event path.

The construction floater defaults to the compact Aurora presentation (350 by 820
initial size), with ordinary saved geometry. `BuildSettings::legacy_window`,
exposed in Preferences > Aurora and its bulk look choices, selects
`build/ui/legacy.rs`: the `LLFloaterTools` reference geometry (360 by 780 initial
size), including the compact tool/options block, linked-part/link/grid row,
selection counters, five tabs and bottom collapse strip. Its scoped UI tag keeps
native spinners compact without changing Aurora or standalone object profiles.
General places sale before ownership permissions. Object keeps flags and vertical
XYZ blocks with C/P/p buttons on the left and shape/mesh data on the right.
Features exposes flexible and physics columns above light/projector and probe
controls. `build/ui/legacy_texture.rs` follows `FSPanelFace` and
`panel_fs_tools_texture.xml`: three visible PBR/Blinn-Phong/Media tabs, vertical
classic maps or the PBR map/tint grid on the left, inline parameters on the right,
then channel tabs above the Scale/Offset/Rotation columns. `build/ui/texture_drop.rs` takes an inventory texture or material dropped on any slot of either layout (LLTextureCtrl::handleDragAndDrop with FSPanelFace's filters) and applies it like the picker. The shared compact tab
strip preserves the theme at inspector density. Face repeats, sync, planar
alignment and mapping form the footer. UV writers, permission checks, pickers and
simulator commands stay shared with Aurora.
Contents keeps its three-column action strip. The fixed Legacy controls remain
independent of the customized Aurora arrangement. Aurora's five editing sections share a full-width
folding transform area and an editable footer; `build/ui/second_tab.rs` shows a
second section beside the active one in a window widened for two.
The Aurora main window is the Edit tool's: Camera, Move, Create and Land each
have a window of their own (`build/ui/tool_floaters.rs`), opened and closed
from the rail, their toolbar buttons, menu entries and Ctrl+1, 2, 4, 5;
`build/tool_windows.rs` holds which ones are shown, the tool in use (the
window last opened or pressed) and the lit buttons, for both styles.
While a world tool holds the mouse (a handle dragged, a click or a drag
selection with move, rotate or stretch, Grab, Land, a camera drag), these
windows step aside for as long as the button is held and come back as they
were (`build/ui/held.rs`, LLViewerWindow::updateLayout), through
`widgets::hide_this_frame`.
`build/face_buttons.rs` holds the face buttons, Invert / All and the face step
shared by the arrows and the Ctrl+, / Ctrl+. keys. `build/layout.rs` owns the saved
item order/destinations and the versioned, validated notecard profile, excluding
object properties/transforms. `build/ui/layout.rs` renders the same controls in
the footer or the bottom-aligned side settings. Organization captures whole rows,
toolbars and navigation icons without changing option values; a temporary hidden
storage accepts removed items. `build/ui/notecards.rs` routes profile downloads
and acknowledgements. Explicit exports create a real inventory notecard through the matching
CreateInventoryItem callback and UpdateNotecardAgentInventory; malformed profiles
never partially apply. Ruler controls are shared with the native settings path.
Selection, permission checks, drafts and simulator commands remain in the existing
panels. `build/ui/common.rs` applies the monitor's local 12/11/13-point hierarchy
while retaining theme fonts and global scaling.

Aurora Viewer is a complete Second Life viewer written in Rust: login,
UDP and HTTP networking, world (objects, terrain, avatars, environment),
modern rendering (wgpu on Vulkan, on Metal on macOS), sound, voice, media and interface (egui).

**Reference behaviour: Firestorm.** Every feature reproduces what Firestorm
does (and the Linden Lab viewer it derives from): same network messages,
same rules, same defaults, unless an explicit choice is noted in the AV plan.
The interface, for its part, is Aurora's own (see
[docs/BRANDING.md](docs/BRANDING.md)). Firestorm is the reference for the
result, not for the implementation: the rendering must be the same or
better, but the engine is designed for Vulkan and the modern GPU, without
taking over the techniques inherited from OpenGL (see
[AGENTS.md](AGENTS.md#2-reference-viewers-the-second-life-viewer-firestorm-and-alchemy)).

Grid management and Hypergrid navigation are implemented in `grids.rs` and
`ui/grids.rs` (#659). The saved catalogue contains discovery/login services,
gatekeepers and grid web pages; explicit `get_grid_info` requests run on the
network runtime with bounded responses. The grid editor uses the shared
login-glass modal; its open/pending state also gates the account carousel's
raw wheel, key and drag handling. `slurl::Location` keeps a link's grid
until the app resolves it into the current simulator's `gatekeeper:region`
map-name request. Built-in SL grids reject Hypergrid destinations. OpenSim
grid validation is still pending; this does not imply full OpenSim parity.

**Platforms.** Windows and Linux (x64) draw through Vulkan, macOS (Apple
Silicon) through Metal: `aurora_render::BACKENDS` picks the API, and the
few places that reach under wgpu are per API. On Metal, the memory budget
and the size of the device come from the `MTLDevice` (`vram.rs`,
`detect_vram_mb` in `main_thread.rs`), texture pages stay with wgpu's
allocator (`dedicated_none.rs` in place of `dedicated.rs`), the geometry
arena grows by copies (`geometry_memory_none.rs` in place of
`geometry_memory.rs`), the startup
window is shown before the first frame (a hidden `CAMetalLayer` gives no
drawable), and the hybrid-GPU hints of `adapter_choice.rs` are not given.
Apple's Metal compiler crashed on a scene shader that Vulkan accepted:
`shade_material` (object.wgsl) computes the water caustics once for both
lighting branches, and the macOS workflow (`.github/workflows/macos.yml`)
draws a demo frame on an Apple GPU in the merge queue so that a shader
change cannot break it unseen.

The build mesh inspector (`build/ui/mesh.rs`) reads the actual cached LOD
geometry through `scene/mesh_inspection.rs`. It retains only the inspected
mesh's four asynchronous geometry requests and a transient per-object LOD
override shared by full sync, parallel planning and LOD checks. Neither the
inspection choice nor the informational distances are simulator properties.
Override changes set the local render invalidation as well as the dirty queue:
the frame scheduler discards dirty entries whose render state is unchanged.

## File tree

The background of the update and exit dialogs is blurred by
`aurora-render/src/ui_blur.rs` and `shaders/ui_blur.wgsl`: an egui marker
separates the background layers from the dialog. The scene and these layers
are rendered into a texture, blurred horizontally then vertically on the
GPU. The dialog stays sharp. When size, scale and format agree,
`ui_glass.rs` shares the source and intermediate blur textures with the dialog.
Labels use the output before windows overwrite it. A generated frame
that can read the labels again keeps a separate label output. A window
resize or a fallback to drawing the interface alone releases unused
backdrops. Preferences › Accessibility › Disable glass skips this pass.

```
aurora-viewer/                  git repository (GitHub: Aurora-Viewer/Aurora-Viewer)
├─ Cargo.toml                   workspace: version, edition, licence, common lints
├─ rust-toolchain.toml          the Rust version, the same on every PC and in the CI (rustup installs it; Dependabot proposes the next stable release)
├─ rustfmt.toml                 formatting (140-character lines)
├─ .coderabbit.yaml             CodeRabbit's review of each PR: the AGENTS.md rules the tests cannot see, no approval of its own, no commit
├─ README.md                    one short page: banner, badges, links; its texts are the guides of docs/
├─ AGENTS.md                    rules for AI agents (Claude, Codex…)
├─ CLAUDE.md                    points to AGENTS.md
├─ HUMANS.md                    guide for humans: PRs, merge, build
├─ ARCHITECTURE.md              this file
├─ LICENSE, NOTICE.md           GPLv3, copyright notice, third-party licences, authors of the ported code
├─ THIRD-PARTY-LICENSES.md     the Rust crates built in, their licences and notices (generated by `scripts/third-party-licenses.ps1`)
├─ TRADEMARKS.md                use of the name and logo by modified versions, official downloads
├─ aurora-tools.cmd             development tools (double-click): scripts/tools
├─ aurora-tools.sh              the same tools on Linux, with PowerShell 7
├─ .signpath/                   SignPath's artifact configuration for the signed Windows exe (docs/UPDATES.md, "Code signing")
├─ assets/
│  ├─ branding/                 logos (colour, white, black, violet, teal, on navy), SVG + PNG, aurora.ico
│  ├─ hrtf/                     head-related filters of the 3D sound for headphones (MIT KEMAR; `scripts/generate-hrtf.py`, built into the exe)
│  ├─ models/                   the spinning cat (easter egg) and a GLB the import tests load
│  ├─ stars/                    night sky stars and Milky Way map (Tycho-2, BSD-2-Clause; `scripts/generate-star-catalog.py`)
│  ├─ tabler-icons/             full Tabler library (SVG: outline, filled)
│  └─ emoji/                    Noto Color Emoji font and its licence (built into the exe)
├─ crates/                      the code (see below)
├─ docs/                        BRANDING.md, TESTING.md (`AURORA_*` test options, profiling), the user guides (FIRST_STEPS.md, FEATURES.md, INTERFACE.md…; WIKI_HOME.md, the home of the wiki, lists them), their screenshots (`screenshots/`), the README's pictures, badge and buttons (`readme/`)
├─ fuzz/                        fuzzing of the readers of untrusted data (its own workspace, outside the build): targets (`src/lib.rs`), stable runner `fuzz-local` (`src/main.rs`), libFuzzer binaries (`fuzz_targets/`), run nightly by `.github/workflows/fuzz.yml`
├─ news/                        news of the login screen, written by hand: fr.md, en.md (read on `main` by the viewer, and compiled into it)
├─ packaging/licenses/         cargo-about configuration and template of THIRD-PARTY-LICENSES.md
├─ packaging/linux/            desktop entry of the Linux archive (`aurora-viewer.desktop`; its icon is the colour logo of `assets/branding/`)
├─ packaging/macos/            `Info.plist` of `Aurora Viewer.app` (its texts translated in `*.lproj/InfoPlist.strings`) and the entitlements of its hardened runtime; `scripts/package-macos.ps1` builds the bundle, the release signs it
├─ packaging/media-plugins/    patches of Dullahan (Windows, Linux) and of the web page plugin (Windows) that the "Media plugins" workflow applies when it builds the media plugins pack
├─ scripts/                     tools for agents and humans (PowerShell)
│  ├─ automation-window-border.ps1 dashed yellow outline of the automated-test windows (Windows)
│  ├─ compare-demo-frames.py    two demo frames that must look the same, compared cell by cell (Python, standard library only); run by `.github/workflows/macos.yml` on the frames of the two ways to light the solid faces
│  ├─ compile-cost.py           LLVM IR of the viewer crate per function, file and crate, and the copies of generic functions; compares two runs (Python, tested by `test-compile-cost.py`, docs/TESTING.md "Compile cost")
│  ├─ ffmpeg-pack.sh            the Director's ffmpeg pack (bash): its pinned sources, build per system, check, archive and corresponding source; run by `.github/workflows/ffmpeg-pack.yml`
│  ├─ qa.ps1                    the QA routine: the same offline scenes drawn by two versions of the viewer (published ones, or a local build), each checked, and a report with their pictures side by side (rules in `tools/qa.ps1`, tested by `test-qa.ps1`; HUMANS.md, "The QA routine")
│  ├─ review-claim.ps1          review claims: a maintainer claims someone else's PR before reviewing it and releases it once the review hands it on, re-reviews held for their previous reviewer (rules in `tools/review-claim.ps1`, tested by `test-review-claim.ps1`)
│  ├─ review-queue.ps1          the maintainers' review queue: others' PRs to review next, in order, without those claimed or held for someone else, and what waits on you (`-Pending`) (rules in `tools/review-queue.ps1` over those of `tools/review-claim.ps1`, tested by `test-review-queue.ps1`)
│  ├─ review-threads.ps1        CodeRabbit's review threads on a PR (advisory, nothing waits on them): lists the open ones, shows one, replies in one it started (rules in `tools/review-threads.ps1`, tested by `test-review-threads.ps1`)
│  ├─ texture-trace.py          sums up what `AURORA_TEXTURE_TRACE` wrote: how long the textures wait at each step from the network to the screen, several runs side by side (Python, docs/TESTING.md)
│  └─ tools/                    aurora-tools: menu, interface (ui), checks and repair (checks), actions, live PRs (prs), releases, reset (reset), Claude Code permissions (claude), review claim rules (review-claim), review queue rules (review-queue), CodeRabbit thread rules (review-threads), QA routine rules (qa)
├─ .claude/                     Claude Code settings shared by every contributor's agents: `settings.json` runs `hooks/shell-rules.sh` before each shell command of an agent, which refuses the ones AGENTS.md forbids (section 5, "Tools"; tested by `scripts/test-agent-hook.ps1`); `skills/` holds the routines the agents load by name (`review-claim`: the claim and release around a review; `review-queue`: what to review next; `automated-check`: the first-pass checklist of a PR, which calls the founders on a doubt; `qa`: the QA routine, two versions compared on the offline scenes)
└─ .github/                     CI and wiki publication (workflows/, actions/), release and nightly betas, PR template, Dependabot
```

Next to the repository (outside git), in the project folder installed by the
one-line command (`scripts/setup.ps1`, then the tools):

```
<project folder>\               for example C:\Aurora-Viewer
├─ aurora-viewer\               the repository
├─ secondlife-viewer\           Second Life viewer sources at its Default release (read-only): protocol and rendering reference
├─ phoenix-firestorm\           official Firestorm sources (read-only): features reference
├─ alchemy-viewer\              official Alchemy sources (read-only): features reference
├─ QA\                          versions downloaded by the QA routine and its results (scripts/qa.ps1)
├─ RELEASE\                     --release build of the latest main (scripts/build-release.ps1)
├─ .cargo\                      Cargo configuration of the repository and of every task, written by the scripts: the build gate (`aurora-build-gate-*`, its `build-slots\`) and the compiler cache
├─ .sccache\                    compiler cache shared by the tasks (sccache)
└─ work\                        one git worktree per agent task
```

## The crates

| Crate | Role |
|---|---|
| `aurora-viewer` | The application: window loop (winit), world state, scene, egui interface, agent, camera, offline demo |
| `aurora-updater` | Stable GitHub releases (and the nightly betas on the Beta channel, `feed::Channel`) and maintenance thresholds; the list kept with its ETag, asked again with `If-None-Match` (a 304 does not count against GitHub's limit); cancellable download, SHA-256 and bounded ZIP and tar.gz extraction; `signature.rs`: the release keys (`RELEASE_KEYS`) and the Ed25519 check of each release's signed `.sha256` and update policy, without which `feed::Source::check` never offers a release (one made by hand on GitHub is skipped for the genuine one below it; docs/UPDATES.md, "Signed updates"); the package of the system (Windows ZIP, Linux tar.gz); a helper on Windows and Linux, transactional replacement and rollback until the new version has presented a frame; a sandbox's folder or one this account cannot write is refused (`Failure::Protected`) before any download. `user_data.rs` backs up/restores the cache and `settings.json` if the policy requires it. `media_pack.rs` installs the media plugins pack of its system (release `media-plugins-<n>`, size and SHA-256 pinned in the viewer per system; Unix permission bits kept, never setuid) in the user's data folder, with the same download and extraction. `ffmpeg_pack.rs` does the same for the Director's ffmpeg (release `ffmpeg-<version>`; `PACK` empty until the project publishes one, and nothing offered while it is). Isolated HTTP and file tests. |
| `aurora-version` | Common source of the compiled version: Git tag, provenance of builds between tags, HTTP User-Agent and SL login version with four numeric components. Its `build.rs` passes the version to the viewer's `build.rs` (`links`), for the version block of the exe; `build_support.rs` holds the tested pure resolution. `git_watch.rs` lists the Git files the script declares to Cargo: what can move the version of this checkout (its `HEAD`, HEAD's reflog, `refs/tags`), and nothing the Git commands of another worktree write, since Cargo rebuilds every crate that uses the version once the script has run again. |
| `aurora-i18n` | Language shared by the viewer and the network messages: Fluent catalogues `locales/*.ftl`, OS detection, saved choice, English fallback, variables, plurals and decimals. `build.rs` discovers the languages automatically; simple labels and arrays of labels are cached per language. See `docs/TRANSLATING.md`. |
| `aurora-net` | `connectivity.rs` derives a per-viewer interruption hint from silence across all simulator circuits. It defers background fetches, failed event polls, voice retries and bridge watchdogs while protocol traffic continues. Asset retries wait in the dispatcher queue and share the ordinary adaptive limit. Login (XML-RPC), UDP circuits (a reliable packet is resent after at least 1 s and five times the Legacy Viewer's averaged ping, fixed at each send, three times; `circuit.rs`), capabilities (a URL with no scheme gets the one libcurl would guess, `curl_url.rs`), event queue, HTTP download of assets (`fetch.rs`; `fetch_pace.rs`: how many requests are under way at once, from 24 up to 192 while the link keeps up, the bakes' service at 24; `fetch_hosts.rs`: on a grid other than Second Life, as many at most as the Second Life viewer has connections, 18 to one host and 34 in all, the unused ones closed after 5 s; the user's own number, `AssetConnections::Custom`, replaces both on every grid; the mode can change while downloads run); runs on its own tokio runtime. `probe.rs` (AURORA_PROFILE): counters by UDP message type, by kind of object update and by kind of HTTP request and asset host, off behind one flag. `transition.rs` (AURORA_PROFILE): the timeline of a teleport or a region crossing, one log line when it ends, and the `region link` lines of the neighbour circuits. `agent_update.rs`: when an AgentUpdate leaves (a change of the control flags at once and confirmed, the rest past the Legacy Viewer's thresholds at 125 a second at most, one a second to stay alive) and the draw distance it asks for (`FarStep`: the controls' draw distance, half of it on arrival, then growing to it); the viewer hands the session what must leave before its next tick (`NetClient::set_controls`). `packet_loss.rs`: bounded pending sequence ranges, confirmed lost only after sixteen smoothed round trips (5 s at most), shared by the throttle, viewer statistics and displayed loss percentage. `throttle.rs`: the bandwidth asked from the simulator, port of LLViewerThrottle (the setting shared between the seven channels, lowered while packets are lost or the viewer falls behind). `viewer_stats.rs`: Linden Lab's viewer statistics, port of send_viewer_stats (the report posted to the region's `ViewerStats` capability at arrival, every 5 minutes and at logout; the viewer's part comes from `app/viewer_stats.rs` through `NetClient::set_viewer_stats`). `render_info.rs`, `session/render_info_net.rs`: the avatar render info, port of LLAvatarRenderInfoAccountant (every region with the `AvatarRenderInfo` capability told every 60 s, 2 s more per avatar, the complexity of the avatars we see there and which are silhouettes, and asked every 15 s how many viewers around draw us as one; the viewer hands the avatars through `NetClient::set_seen_avatars` from `app/render_info.rs`, the answers come back as `NetEvent::AvatarRenderInfo` for `world/complexity_notice.rs`). `objcache.rs`, `session/object_cache.rs`: per-region object cache (the viewer side of ObjectUpdateCached) and its files kept off the session loop: read by a blocking task before RegionHandshakeReply leaves, written from snapshots by one writer. `session/object_actions.rs`: touch / grab / release and object inventory (capability or memory-bounded UDP transfer); `task_inventory.rs`: LLSD parsing and legacy file; `experience.rs`: experiences' details (GetExperienceInfo), the agent's permission for each (ExperiencePreferences) and the experiences a group owns (GroupExperiences); `land.rs`, `session_land.rs`: parcel messages ("About Land", RemoteParcelRequest of any place); `estate.rs`, `session/estate.rs`: the Region / Estate window's RegionInfo, EstateOwnerMessage `getinfo` with its invoice, EstateAccess / RegionExperiences / RegionSchedule / ExtEnvironment and SimStats, and its "Apply" (DispatchRegionInfo or `setregioninfo`, EstateChangeInfo or `estatechangeinfo`, `setregionterrain` / `texturedetail` / `textureheights` / `texturecommit`, the terrain's bake), and the estate lists' `estateaccessdelta` with the `setaccess` answer that asks them again; `open_region.rs`: the region settings of Aurora-Sim based grids (the event queue's OpenRegionInfo over the Legacy Viewer's OpenSim defaults, and the body of the DispatchOpenRegionSettings capability), for the Region / Estate window's "Region settings" (`ui/region/opensim.rs`); `group_money.rs`: a group's parcels (PlacesQuery / PlacesReply, also through the event queue), our land contribution (SetGroupContribution) and its accounts by week (GroupAccountSummary / Details / Transactions); `teleport_access.rs`: a TeleportFailed refused for the destination's content rating (AlertInfo `TeleportEntryAccessBlocked` / `RegionTPAccessBlocked` and its `_region_access`, both paths); `teleport_failed.rs`: what any other TeleportFailed says, read as process_teleport_failed reads it (the AlertInfo's code and REGION_NAME, else the reason, and whether the simulator sent it); `home.rs`, `user_info.rs`, `session/account.rs`: Set Home to Here (HomeLocation capability or SetStartLocationRequest, the simulator's home alerts) and the account's directory settings (UserInfo capability or UserInfoRequest / UserInfoReply / UpdateUserInfo); `message_split.rs`: the parts a chat line or an IM over 1023 bytes leaves as, cut at the last space (nearby chat, one-to-one and group IMs); `offer_hosts.rs`: the circuit each inventory offer (a resident's, an object's, a group notice's) came in on, under its transaction id, so `SendImDialog` sends its answer back to that simulator, a neighbour's included (LLOfferInfo::mHost, #3347); `trans.rs`: the transaction types of the money messages (lltransactiontypes.h), shared by the money tracker, the payment notices and a group's accounts; `circuit_socket.rs`: the circuits' UDP socket, direct or through the SOCKS 5 relay (each datagram wrapped, only the relay's datagrams read); `session/proxy.rs`: the UDP association opened before the login, whose failure stops it with the Legacy Viewer's message; `sim_tls.rs`: the TLS checks of every client of the simulator side (capabilities, assets, bridge, release notes): Linden Lab's CA for any name, a public authority only for the host's own name (or another Linden name on a Linden host), each host's rule logged once; `test_http.rs` (tests only): how the loopback HTTP servers of the tests end a connection without losing their reply to a reset (#1422); `http_body.rs`: the bounded read of every XML, LLSD and XML-RPC reply of a grid (login, capabilities, event queue, inventory), which stops at a limit chosen for the reply (4 to 64 MiB, the decoded size counted) instead of keeping whatever a server sends. `image_udp.rs`: UDP `RequestImage` for a baked texture when the grid has no appearance service, reassembled from `ImageData` / `ImagePacket` (#2860) |
| `aurora-proxy` | The proxy rule every outgoing connection follows (Preferences › Network and cache › Proxy, port of LLProxy): installed once at startup (`install`, `rule`); `http_client` is the one builder of every reqwest client of the workspace (SOCKS 5 with the names resolved by the proxy, HTTP proxy, or the environment's proxies; loopback always direct; settings that cannot be used block every request instead of letting it go direct). `socks5.rs`: the bounded, sans-IO SOCKS 5 handshake (RFC 1928/1929); `udp.rs`: the UDP association and the datagram header of the circuits' relay; `connect.rs`: a raw TCP connection through the proxy (the radio). `tests/no_bypass.rs` fails when production code builds an HTTP client or opens a socket around the rule (`// proxy-guard:` marks a reviewed exception) |
| `aurora-child` | Starts every program the viewer runs (`spawn`, `status`, `output` on a standard `Command`). On Linux through one thread with an open-file table of its own (`starter.rs`), made by `main` before the graphics card is opened: a program started directly gets a copy of the card's file, and closing that copy waits without a limit while an AMD card stays busy. Elsewhere, and when that thread is refused or has not taken the command in time, on the calling thread; a command it has taken is waited for. `tests/no_bypass.rs` fails when production code starts a program around it (`// child-guard:` marks a reviewed exception); it reads the text of our own crates, so it does not see what `rfd` and `egui-winit` start, nor a file that never names the standard library's `Command` |
| `aurora-editor-sync` | The external script editor sync: the WebSocket server on 127.0.0.1 that an outside editor speaking the Legacy Viewer's protocol (JSON-RPC 2.0, the sl-vscode-plugin's) connects to, port of LLScriptEditorWSServer. `server.rs`: accept, HTTP upgrade, challenge handshake, sessions on the network runtime, the viewer's methods handed over as events; `upgrade.rs`: the upgrade's checks (no browser `Origin` or `Sec-Fetch-*`, a loopback `Host` and our port); `challenge.rs`: the challenge file, created new and readable by its owner only; `limits.rs`: the bounds the Legacy Viewer has not (message size, clients, rate, idle and half-open time, outgoing queue); `rpc.rs`: JSON-RPC decoding and envelopes; `subscriptions.rs`: which scripts an editor follows, by the MD5 id of the exported file's name; `diagnostics.rs`: a save's compiler lines as `script.compiled`; `runtime.rs`: a followed script's run-time errors and debug lines gathered as `runtime.*` events; `demo_client.rs`: the demo's local editor. Fuzzed by the `editor` target of `fuzz/`. |
| `aurora-msg` | SL's UDP message system: packets, zerocoding, typed messages generated from `message_template.msg` (build.rs) |
| `aurora-llsd` | The LLSD type and its XML / binary / notation formats |
| `aurora-prim` | Prim model: volume parameters, faces, extended parameters, geometry generation (port of `llvolume`), Linden trees and grass (`tree.rs`, `grass.rs`: species tables and meshes) and the lattice noise they share with the terrain (`noise.rs`) |
| `aurora-assets` | Asset decoders: JPEG2000 (`j2k.rs`: Aurora's own codec, which takes every file of Part 1 of the standard; `j2k/shown.rs` one picture at once for a window, a bump or a bake, with the background workers that are free; `j2k/encode.rs` the encoder of uploads and thumbnails; `resize.rs` the resize of an upload by what it holds), mesh, animations, materials, `.llm` avatar meshes, skeleton; `sealed.rs`: the file format of the disk cache store (AES-256-GCM, or ChaCha20-Poly1305 where the processor has no instructions for AES, in 64 KiB chunks, a key per file derived from the installation key; the file names, an HMAC of the asset id under a key derived from it too) |
| `aurora-j2k` | Aurora's own JPEG 2000 codec, on the standard library alone: every file of Part 1 of the standard to RGBA8 with its mips and its BC7 blocks, by all the background workers together (`workshop.rs`), and the encoder of uploads and thumbnails (`encode.rs`). See "The texture codec" below |
| `aurora-bc7` | BC7 blocks for textures, on the standard library alone: the encoder (`encode.rs`: the way through; `first_look.rs`, `one_line.rs`, `one_colour.rs`: nine blocks in ten; `opaque.rs`, `with_alpha.rs`, `foretell/`, `forms/`, `fit.rs`: the others), the rule that keeps a texture in RGBA8 when blocks would harm it (`rule.rs`, applied to the exact error of each block as it is made), and a reader of any blocks (`decode.rs`). A level can be encoded by bands of rows, on several threads (`level.rs`), and several levels in one call (`parts.rs`). The kernels are written once (`wide.rs`) and compiled for AVX2, SSE4.1, SSE2, NEON and plain loops (`processor.rs`), with the same bytes on all of them |
| `aurora-texture-pack` | The disk cache of the textures, and that of the meshes, on the standard library alone: a few large sealed files with their index in memory (`writer.rs`: the one thread that changes them; `table.rs`: what is there; `found.rs`: the reads; `disk/`: past the system's cache on a fast drive, on Windows) |
| `aurora-render` | wgpu rendering engine (Vulkan; Metal on macOS): the volumetric clouds' noise textures are data (`clouds_noise.rs`: CPU port of the shader's generators, the file `assets/clouds/cloud_noise.bin` with its reader, rebuilt by `cargo run -p aurora-render --example generate_cloud_noise`; the shader's generators remain as the fallback); bindless textures grouped into pages (texture arrays), sub-allocated geometry, multi-draw-indirect, shadows, reflections, post-processing; ray tracing through wgpu's ray queries (`rt_shadows.rs`, `shaders/rt_*.wgsl`; `RenderSettings::ray_tracing`: the sun's, the moon's and the lamps' shadows on by default where the card traces, the indirect light and the reflections experimental; the TLAS instance flags of the organisation's wgpu fork for one-sided, double-sided and mirrored faces, checked on each backend by the ignored GPU test of `rt_flags_tests.rs`; the levels a full video memory refuses left out of the top levels and the builds, made again after a wait, and every level made again after a submit wgpu rejected for one never built, `rt_levels.rs`; bottom levels held through their last use and released on GPU completion within a shared frame budget (`rt_retirement.rs`; all at once where the video memory refused the frame's targets, `Backend::let_targets_go`), even across a switch to raster or a renderer remake; the lamps' quality tiers `LampQuality`, and which lamps cast when a tier or the slider allows fewer than there are, each fading in and out (`lamp_casters.rs`, `AURORA_LAMP_FADE`); the device is opened with `EXPERIMENTAL_RAY_QUERY` from the start where the card has it, `GpuInfo::ray_tracing` says whether the card can trace, the ray tracer is made on a worker thread when the setting turns it on, `RtBuild` in `renderer.rs`, and only the window's renderer traces: the second camera's keeps the shadow maps and the screen-space effects): a bottom level per face geometry of the arena, the still faces (the small ones merged by 16 m cell) in a top level built again only when their set changes, the moving ones in a top level built each frame, the skeletons' faces posed in compute (`rt_pose.wgsl`) into bottom levels of their own; one ray per pixel of the depth prepass towards the sun (`rt_shadows.wgsl`, its mask in the contact shadows' place), the point lights' shadows by one ray a pixel to a light drawn in proportion to its light, its visibility reused by the pixels around (`rt_lights.wgsl`), one bounce of indirect light at half resolution in the screen-space indirect light's place, its hits resampled over the frames and the pixels around by ReSTIR GI (`rt_gi.wgsl`; its reads of the probes counted by `AURORA_RT_GI_DIAG=count`, `rt_gi_counts.rs`, `shaders/gi_count.wgsl`), its history let go where a lamp or the sky's light changed (`rt_light_changes.rs`), mirror reflections, and glossy ones for the satin surfaces (rays spread by the roughness at half resolution, kept over the frames and denoised), in the place of the probes' reflection in SSR's pass (`rt_reflect.wgsl`, `ssr.wgsl` `fs_ssr_rt`), what their rays meet off the screen lit by the reflection probes (`rt_probes.wgsl`) and, as the indirect light's hits, by the sky's own lighting model as the view's pixels are (`rt_hit_light.rs`, `rt_light.wgsl` `hit_diffuse`, `sky_along`, `rt_hit_plan.wgsl` for the sun and lamp rays shared with `rt_gi.wgsl`), the weather's lying snow on what both meet, read from its memory where the ray lands (`shaders/rt_snow.wgsl`, in pipelines of their own compiled the first frame with snow, `rt_hit_light.rs` `SnowPipeline`), and a variance-guided à-trous denoiser (`rt_denoise.wgsl`), with a measure of what speckle they leave, light by light, for a launch (`rt_noise.rs`, `AURORA_RT_NOISE`), a view of what the traced shadows' history did with each pixel (`rt_lights_debug.rs`, `AURORA_RT_LIGHTS_DIAG`) and a diagnosis that takes the latest changes to these passes out and back in one launch (`rt_shadows.rs` `ab`, `AURORA_RT_AB`); `Backend::follow_ray_tracing` makes and drops the ray tracer as the setting changes; adjustable projector shadow atlas (`projector_shadows.rs`: up to 16 maps, half-cascade resolution preserved as the atlas grows); texture animations (`tex_anim.rs`: CPU reference and parameters of the records, evaluated by the vertex shaders); GPU-driven draw lists (`gpu_cull.rs`, `shaders/cull.wgsl`: 30 bins including 16 projector shadow slots, face and object tables maintained by the scene, culling and compaction in compute for each view, drawing through `multi_draw_indexed_indirect_count`); local lights sorted by screen tile and by depth (`light_tiles.rs`: for each column, row and depth slice of the main view, the set of lights that cover it, computed every frame on the render thread; a fragment only walks the lights common to the three, `light_walk` in `shaders/common.wgsl`, instead of the 64 of the list; a frame with more hands the main view up to 4096 in a storage buffer, with the same sets in blocks of 32 lights, `light_list.rs`, read by a shader path compiled only while frames have that many; the reflection probes of a fragment are found the same way, in sets of their own, `probes::tiles` and `probe_tiles`); two-phase Hi-Z occlusion (`occlusion.rs`, `shaders/occlusion.wgsl`, shared test `shaders/hiz_test.wgsl`); order-independent transparency by depth-based stochastic transparency (`oit_stochastic.rs`, `shaders/oit_stochastic.wgsl`, the `fs_st_*` passes of `shaders/object.wgsl`; Enderton et al., I3D 2010, section 3.4: the total alpha of every sample, each blended fragment covering a stratified random subset of its samples into a copy of the opaque depth (its coverage written through `sample_mask` by `spirv_fix.rs`, one invocation per sample when that module or its pipelines cannot be made), the accumulation of the fragments at or in front of it (the glowing faces' glow too, `fs_st_glow`), the composite per sample with the alpha correction, the glow added to the scene alpha; the two stochastic passes at their own sample count, the most the device takes up to 8, their depth started from the opaque depth spread over those samples (`shaders/oit_stochastic_expand.wgsl`); the masks seeded by the pixel, the face's identity (`types::oit_tie`, `DrawRecord::identity`) and the triangle, the number of masks per fragment dithered by a 64 x 64 blue-noise tile (`oit_stochastic_tile.bin`, appended to the masks buffer, with a golden-ratio step per frame; its generator is a test); every anti-aliasing mode: the total alpha and the composite at the scene's samples (per sample with MSAA, per pixel without), the scene's SMAA, FXAA, TAA or FSR running after it (under FSR at the render size, before the upscale); a compute step that lists the 8 x 8 tiles with a blended face from the total alpha (`cs_tiles`), the depth spread, the resolve, the composite and the quads that draw them running on those through indirect arguments; the resolve in three compute steps (`cs_resolve`: the samples averaged, the alpha correction and the colour's standard error from the spread of the samples' colours; `cs_temporal`: the blend with the previous frame's colour, reprojected, as much as that error asks for, none where one layer covers the pixel, the previous colour left out where its total alpha is another's or the camera slid the layers past one another, off under TAA, `temporal_weight`; `cs_smooth`: the grain left averaged with the neighbours whose colour is within it, drawn and not kept); the "Stochastic" choice of `Settings::blend_order`; made the first frame the method is on, its shaders a module of their own, its pipelines made on a worker thread while the frames keep the sorted order (`StBuild` in `renderer.rs`), its targets freed with the method, a photo or a snapshot); ambient occlusion, the Legacy Viewer's (`shaders/ssao.wgsl`) or GTAO after Intel's XeGTAO (`gtao.rs`, `shaders/gtao.wgsl`: depth levels, horizon search, accumulation over the frames (reprojected history with depth rejection) and edge-aware blur in compute, at half resolution in low quality or for a scene of 1.8 MP and more (a 1080p screen, maximised too, and anything larger), then taken back to the scene's size by a depth-aware upsample (`upsample`), its result where the Legacy one goes, with its bent normal for the specular occlusion; optionally the visibility bitmask with one bounce of the previous frame's lit colour, the screen-space indirect light, `main_bitmask`); the traced global illumination's probe volume (`gi.rs`, `shaders/gi_common.wgsl`, `shaders/gi_update.wgsl`, `shaders/gi_sample.wgsl`, its rays in the frame `rt_gi_probes.rs`, `shaders/gi_trace.wgsl`, read at the traced indirect light's hits for their ambient `shaders/gi_hit.wgsl`: DDGI after Majercik et al., three grids of probes around the camera scrolling as a clipmap, the rays of a budget of probes a frame folded into octahedral irradiance and distance tiles with a hysteresis, read by the shading through eight probes with a Chebyshev visibility test; the CPU twin of every shader function beside it; the rays traced on the shared ray-tracing module's levels, each hit taking the volume's own light for its ambient so that the light bounces again at each update; fixed rays per update that move the probes out of the walls and away from the faces, `relocate`, after the 2021 paper); screen motion vectors (the depth prepass writes each pixel's motion since the last frame beside GTAO's normals, or into TAA's own target when GTAO has none, which TAA's history follows (`shaders/taa.wgsl`), from the last frame's model matrices and joint palettes that `motion_history.rs` and `shaders/motion_history.wgsl` keep on the GPU; `motion_debug.rs`, `shaders/motion_debug.wgsl` show them, `AURORA_DEBUG_MOTION`); AMD FSR 3.1, the anti-aliasing that can draw the world smaller than the window (`fsr.rs`, `shaders/fsr/`: the FidelityFX SDK's upscaler passes ported to full-screen fragment passes, with TAA's inputs, a reactive mask generated from the scene before and after the blended faces and RCAS; the passes after it run at the window's size on a depth upsampled from the render's, `display_depth`); FSR frame generation, experimental, beside DLSS's (`frame_gen.rs`, `shaders/frame_gen.wgsl`, `shaders/frame_gen_flow.wgsl`: AMD's frame interpolation and optical flow of the same SDK in compute, fed with the scene before the interface, the depth and the motion vectors; `frame_gen_present.rs`, `shaders/frame_gen_present.wgsl`: the frame drawn offscreen, the generated one composed with its interface, both presented by a pacing thread, on Vulkan on a second queue of the device that copies into wgpu's swapchain images, its frames shown and drawn read by the interface's counters (`fsr_fg_rates`); `fg_labels.rs`: the world labels drawn again on the generated frame, moved to its moment by the camera (`label_depth.rs` `render_moved`), from a copy of the window after the labels that tells them from the HUD attachments and windows, for this present pass and DLSS's mix on Linux; `fg_interface.rs`, `shaders/fg_interface.wgsl`: each generated frame laid under the HUD attachments and windows with their own transparency, which the alpha of the window's image keeps, and the window being dragged drawn again at that frame's moment, for the same two; `RenderSettings::fsr_fg`, and the test modes of `AURORA_FG_PROTO` that write frames to files); Apple MetalFX's frame interpolation in AMD's place on macOS 26 and later, experimental, with any anti-aliasing (`metalfx_fg.rs`: `MTLFXFrameInterpolator` fed with the same scenes, a depth that ends at the draw distance and the prepass's motion, in a command buffer of its own after the frame's; none of its frames shown for three frames after a cut; the pacing thread presents on a second Metal command queue that draws the frames into the layer's own drawables, `frame_gen_present.rs` `raw`; `RenderSettings::metalfx_fg`); NVIDIA DLSS super resolution in FSR's place, behind the `dlss` cargo feature, off by default, and its Ray Reconstruction from the scene pass's G-buffer and a base colour target (`RenderSettings::rr_guides`, `shaders/dlss_guides.wgsl`) with that surface's depth and motion copied before the blended faces are drawn into them (`RrInputs` in `renderer.rs`) (`dlss.rs`, `shaders/dlss_motion.wgsl`: through NVIDIA Streamline's public interface, loaded at run time from files the user installs with `scripts/dlss-setup.sh` (sl-ngx, built against NVIDIA's DLSS SDK) or `scripts/dlss-setup.ps1` (NVIDIA's signed Streamline, the instance made through `sl.interposer.dll`), nothing of NVIDIA's linked or shipped; the Vulkan instance and device opened with the extensions Streamline asks for, FSR's render size, jitter and inputs (the HDR scene, its depth, the prepass motion turned into DLSS's convention by one full-screen pass) handed to it through wgpu-hal, the scene's alpha carried to the display size by a pass after it; without the files or the feature FSR draws, `DlssSupport`; docs/DLSS.md); Apple MetalFX's temporal upscaler in FSR's place on macOS (`metalfx.rs`: a framework of macOS itself, through objc2-metal-fx; DLSS's inputs pass reused (`shaders/dlss_motion.wgsl`), FSR's generated reactive mask, experimental and off by default (`RenderSettings::metalfx_reactive`, macOS 14.4 and later, `Fsr::encode_reactive`), the scaler made on a worker thread (`Maker`, FSR drawing until it is there) and encoded into a command buffer of its own opened through wgpu-hal's Metal backend, submitted right after its inputs; `MetalFxSupport`); DLSS frame generation, experimental: on Windows Streamline's own DLSS-G at the window's present, loaded at its start when the setting is on (`dlss.rs`: Reflex and PCL markers, the window's image before the interface tagged as hudless and the interface alone as Streamline's UI colour and alpha, with its interface recomposition, `dlss_fg.rs` `Interface`, `shaders/dlss_fg_ui.wgsl`), `fg_count.rs` for both: how many frames are made for one drawn, the user's choice up to what the card, its video memory and the frame rate the screen or the limit allows; on Linux through sl-ngx (`dlss_fg.rs`: the window's frame drawn aside in RGBA, its interface-less copy, NGX's frame generated from that copy, laid under the real frame's interface (`shaders/dlss_fg_mix.wgsl`, `fg_interface.rs`), shown by sl-ngx's presenter, which takes a window surface no swapchain of wgpu's uses and presents the frames from a thread and queue of its own with Reflex (`dlss.rs` `Presenter`, a ring of three in `dlss_fg.rs`; paused around every wait for the whole device, `pause_presenter`), or, where it cannot run, presented before it under Fifo by the viewer itself; `dlss_fg_running` for the viewer's frame cap, `dlss_fg_status` for what Preferences says under the switch; an sl-ngx of another commit than the viewer's built in the background at the start, `dlss.rs` `update`); contact shadows of the sun after Bend Studio's screen space shadows (`contact_shadows.rs`, `shaders/contact_shadows.wgsl`: wavefronts of 64 pixels along rays towards the light's point on screen, from a copy of the depth prepass into which the blended faces opaque enough and the impostor cards are drawn, the mask softened over each surface by `shaders/contact_shadows_filter.wgsl`, the darker of them and the shadow map taken by the shading); volumetric clouds, an Aurora choice beside the Legacy Viewer's flat cloud layer (`clouds.rs`, `shaders/clouds.wgsl`: a sky-attached layer at real cloud heights above the camera, shaped by the sky's cloud parameters through a weather map drawn by `fs_cloud_weather` (env.wgsl, which holds the cloud texture) only when they change, a Perlin-Worley noise made in slices over the first frames, a compute raymarch of the sky pixels at half resolution, a quarter of them a frame, rebuilt with a reprojected history, and a full-screen blend after the sky in scene pass A; a photo or a tile of one is traced once in full, with no history (`trace_still`); nothing runs with the setting off); the northern lights' sky map (`aurora_map.rs`, `shaders/aurora_map.wgsl`: Aurora Weather's curtains seen from above by azimuth and log distance, then every direction of the upper sky walked up the layer along its own column, in compute before the clouds while they show, half the rows a frame, at a size that does not follow the screen's; env.wgsl `aurora_sky` samples it, frame binding 37); soft sun shadows (experimental; `soft_shadows.rs`, `shaders/soft_shadows.wgsl`: percentage-closer soft shadows computed once per pixel of the depth prepass in compute, a search of the shadow map by gathers for the casters' mean distance, the penumbra from the sun's size, rotated taps and a bilateral blur into an R32Uint mask that `soft_shadow` in `shaders/common.wgsl` reads where the surface is the prepass's, the filter of before elsewhere; nothing created or drawn while off; the projectors' maps get the same search in the shading, `projector_soft`), geometric specular anti-aliasing of the objects' highlights (`specular_aa_roughness` in `shaders/common.wgsl`, its math mirrored and tested in `specular_aa.rs`); the scene's pipelines compiled without the optional shading paths the settings turn off (the soft and sun shadows, the ray tracer's: `SOFT_PATH`, `SHADOW_PATH`, `TRACE_PATH`) or no frame used for a while (the screen-space effects, the probes, the mirror, the water effects, the fog, the debug views) (`shader_paths.rs`: constants of `shaders/common.wgsl` ANDed into their features' runtime tests, set to `false` in the source of `renderer.rs` `common_shader_for`, and the tests of the paths that are on taken out of it; a path a frame or a setting needs again compiled back on the pipeline worker), so that the object shaders' registers are not sized for code a frame never runs; the Director's shutter for its offline render (`shutter.rs`, `shaders/shutter.wgsl`: a film frame drawn as sub-frames over the time the shutter stays open, added up in linear light into a 16-bit float sum, the last writing the average into its picture before the read back, `FilmRequest::shutter`); Aurora's motion blur (`motion_blur.rs`, `shaders/motion_blur.wgsl`: after the anti-aliasing and the depth of field, before the glow, the bloom and the tone mapping, a tile map of the longest motion and its neighbourhood, then a gather along it weighed by depth and by how far each sample's own streak reaches; each pixel's motion from the prepass's target, its own while neither GTAO nor TAA keeps one, the camera's through the depth elsewhere; nothing made while off, nor on photos and offline films); Aurora's bloom beside the Legacy glow (`bloom.rs`, `shaders/bloom.wgsl`: levels of the light over a threshold, extracted in `shaders/post.wgsl`, downsampled and added back up, spread by the post pass); the sun and moon rays, an experimental Aurora choice (`sun_shafts.rs`, the `fs_shafts_*` passes of `shaders/post.wgsl`: screen-space light shafts after Mitchell, GPU Gems 3 ch. 13, a half-resolution mask of the sky near the light blurred toward its place on the image in 3 passes of 8 taps spread evenly in the logarithm of their offset, added before the bloom; nothing made while off); the photo's looks (`looks.rs`, `shaders/looks.wgsl`: stacked layers, each drawn over the image the layers before left at its own intensity, the comparison line and the coverage from the scene before the first; the Legacy Viewer's photo filters, read from their unchanged files in `looks/legacy/` by `looks/parse.rs`, and Aurora's looks of `looks/aurora/` in the same form with operations of their own (grain, lens, toning, creative gathers, three that read the scene's depth from the frame's focus distance, and a 3D table read by `looks/cube.rs`), run after the tone mapping and SMAA on the 8-bit gamma-encoded image as LLImageFilter does on the snapshot, in passes split at each 3 x 3 convolution, the histogram curves from a compute count and look-up tables without a read back; in the photo's own pixels, so that the live view of a larger photo, its tiles and its supersampling show the same; `looks/tests.rs` holds a literal CPU port of LLImageFilter that the GPU's output of the 30 filters is compared with; the filters catalogue's pictures in `look_thumbs.rs`, `shaders/look_thumbs.wgsl`: a small still of the photo's part of the frame with its depth, taken from the looks' input now and then, each look drawn on it one a frame by a `Looks` of its own into a picture the interface paints as a placeholder that the render thread swaps for its texture); cut-out photos (`cutout.rs`, `shaders/cutout.wgsl`: no sky, terrain or water, the scene's alpha holding what shows through each sample once the opaque faces are drawn, multiplied by the blended faces, then turned into the coverage by the post pass, carried by SMAA and the depth of field and kept by the snapshot's read back); the automatic exposure of skies that are not classic (`exposure.rs`, `shaders/exposure.wgsl`: one compute workgroup averages the luminance of the middle of the scene and eases the exposure towards its target, copied into the post pass's uniforms without a read back); the local exposure (`local_exposure.rs`, `shaders/local_exposure.wgsl`: a grid of tiles by steps of brightness, the frame's eased level and a wide blur, from which `local_gain` of `shaders/post.wgsl` gives the dark parts back what the automatic exposure took from them and holds back the bright ones; a photo's tiles share the measure of the whole photo); shadows drawn, in each cascade, with only the objects whose shadow can fall on what the view reads there (`shadow_cull.rs`: volume of the pixels that read the cascade, stretched towards the light, tested by the GPU culling and the CPU lists; opaque faces without a fragment shader), and an opaque object drawn in one cascade only, the next cascade taking that part of its map from the finer one (`shadow_merge.rs`, `shaders/shadow_merge.wgsl`), the objects that others hide from the light left out of every cascade, in two phases as the view's occlusion (`shadow_occlusion.rs`, `shaders/shadow_occlusion.wgsl`), a flat surface comparing each texel of the map with its own plane there, so that a shadow starts where its caster does (`shaders/shadow_plane.wgsl`, for the scene and the soft shadows); streaming uploads with no copy on the main thread (`upload.rs`: mapped staging memory that the background tasks write into, GPU copies recorded in an encoder submitted at the head of the frame); textures compressed to BC7 when they support it without damage (`bc7.rs`: crate `aurora-bc7`; pages are in RGBA8 or in BC7 depending on the format of the chain, `TexelFormat`); nothing that grows or is freed all at once within a frame (`arena.rs`: geometry ranges allocated best-fit through an index of sizes, draw records kept in blocks and GPU buffer grown by a GPU copy; `textures.rs`: shrinking a texture by copying its levels to a smaller layer, grey substitute shared by the pending textures, emptied pages destroyed a few per frame by a separate thread); allocations that can fail when video memory is full (`gpu_alloc.rs`: a growth that the driver cannot make keeps the buffer it had and is tried smaller or later, never installed invalid; repeated wgpu errors written once with a count; `rt_aside.rs`: ray tracing put aside when its render targets are what has no room, and when it is tried again); texture pages in video memory of their own (`dedicated.rs`, Vulkan only: one Vulkan allocation per page, made with ash and handed to wgpu, so that a destroyed page gives its memory back to the driver at once instead of leaving room in a block of wgpu's allocator); presentation mode of the swapchain (`present.rs`: a single rule at the creation of the surface and at every toggle of vertical sync, mode forced by `AURORA_PRESENT_MODE`; every surface configuration goes through `present::configure`, which counts the swapchain recreations for the crash reports; `present_gate.rs`: on a Wayland compositor without `wp_fifo_manager_v1`, where Mesa waits for each Fifo present's frame callback with no time limit and a hidden window gets none (#6975), the window's Fifo presents wait at most 50 ms for a frame callback of the viewer's own (its `PresentGate` trait, implemented by the viewer's `present_gate.rs`), keep the image drawn when it does not come, and skip the next frames after waiting for the card's earlier work until it does); the compute passes' shader modules (`compute_modules.rs`: on Metal a module whose entry points are all compute ones is made without the counter wgpu writes into every loop, which Apple's compiler pays for at each pass of each loop; made through its `ComputeModules` trait, with a test that reads every loop of the crate's shaders and refuses one that is not seen to end; `AURORA_SHADER_LOOPS=bounded` keeps the counters, to compare); Aurora's own pipeline cache on disk (`pipeline_cache.rs`: a Vulkan `VkPipelineCache` through wgpu's `PipelineCache`, one file per GPU in `<cache>/pipelines/`, its header naming the driver and the build that wrote it with a checksum of the data, saved by a thread of its own once the start's pipelines are made and at exit; every render and compute pipeline goes through its `CachedPipelines` trait, which a test checks; `AURORA_PIPELINE_CACHE=0` turns it off; a file beside it, `<wgpu key>.sets`, names the sets of pipelines a change of the settings compiled and that the cache's data holds, `set_known` and `set_made`, so that `RenderStats::shader_work` tells the interface whether the driver compiles a set or loads it); the scene's pipelines compiled together (`pipeline_batch.rs`: `Backend::make_pipelines` describes them into a batch, run on up to 12 worker threads, each slot then taken by its field; the workers report their error scopes to the making thread's `gpu_alloc::scoped_apart`, `gpu_alloc::on_worker`); the frame's switches folded into the main view's scene pipelines (`pipeline_fold.rs`: scene pass A's sky, terrain, opaque and masked faces and the exact blend order's `blend once` compiled again on worker threads with the switches of the frame's uniforms (`FOLD_*` and the `frame_*()` accessors of `shaders/common.wgsl`, constants everywhere but in the scene's module) as constants of their fragment stage alone, `make_pipeline_folded`; the frame's other switches in groups, `more` and `AURORA_PIPELINE_FOLD_MORE`, but the three measured to slow `blend once` down when folded; a set per combination of switches once it has held 15 frames, the last 6 kept, drawn only on frames with exactly its switches, the generic pipelines meanwhile and in every other view; the water's surface in sets of its own, `Folder::frame_water`, with two switches more, the eye over the water and no rain on it, `WaterSwitches`; `AURORA_PIPELINE_FOLD=off|alt`); the scene's, the impostors', the stochastic scene's and the screen-space reflections' modules given to the device without the code their compiled-out paths leave dead (`shader_prune.rs`: `create_shader_module` reads the WGSL with naga, follows the constants through the operators, the vectors' components, the local variables naga makes for `&&` and `||` and the functions that return one value, replaces each `if` whose condition is then known by the branch taken and each call of such a function by its value, and hands the module as `ShaderSource::Naga`; no floating point arithmetic is done in the shader's place; naga's own compaction for each pipeline's entry point then drops the functions and the bindings nothing reads; the plain WGSL when nothing is dead, when the pruned module is not valid, or with `AURORA_SHADER_PRUNE=off`; and each folded set of pipeline_fold.rs draws its fragment stages from a module of its own, the scene's without the code the set's switches turn off (`folded_module`: `prune_given` follows the set's pipeline constants as known values, the constants stay in the module for the pipelines to set, the vertex stages on the generic module; `AURORA_SHADER_PRUNE=paths|alt` for the sets made from the generic module, always or five seconds in ten, `alt:all` for those sets against the generic pipelines of the plain shaders, `AURORA_ALT_SECONDS` for the length of a half); naga's `sample_mask` built-in on Vulkan (`spirv_fix.rs`: naga 30.0.2 writes it as a scalar where Vulkan wants an array of 32-bit integers, VUID-SampleMask-SampleMask-04359; the shaders that use it go through `SampleMaskShaders::create_shader_module`, which writes the SPIR-V with wgpu-hal's options, retypes the variable as an array of one with its loads and stores through an access chain, and hands the words to `create_shader_module_passthrough`, `PASSTHROUGH_SHADERS`; other backends and a device without the feature take the plain `create_shader_module`; `try_create_shader_module_mapped` instead gives nothing on a Vulkan device it cannot fix, for a caller with another route; the module retires itself when naga writes the array, with an info line); development builds' shader reload (`shader_reload.rs`: Dev Toolbox T2 or `AURORA_SHADER_RELOAD=1|watch` read the scene and water WGSL from the source checkout again; `Backend::poll_shader_reload` has naga validate every module and compiles the scene's, the impostors' and the water's pipelines on a worker thread for the samples, SSR and soft shadows in use, swapped in at a later frame or refused with the old ones kept; `water_effects::WaterShaders` keep the water's textures and state; `water_shader_source` in `lib.rs` reads the files through it); the start's progress (`start_progress.rs`: the renderer's phase and the pipelines made against the last start's count, in atomics any thread reads; and the viewer's watch on the VR step, `on_vr_step`, told when the card starts and ends opening through the VR runtime); two halves, see "Threads and data ownership": `main_thread.rs` (the `Renderer` as seen by the scene: its stores, the closing of the frame), `writes.rs` (log of the frame's GPU writes), `write_staging.rs` (its buffer writes replayed through a staging buffer of the viewer's own, or through the queue when none is ready or they do not fit; its texture writes only through buffers of its own, never wgpu's: a refused one cut in pieces, then the write not made and its texture's slot handed back, `Renderer::take_lost_textures`, showing the loading placeholder meanwhile where the write gave it a new layer, `TextureTable::lost_in_frame`), `packet.rs` (frame packet and result), `ui_frame.rs` (egui shapes handed to the render thread, which tessellates them like `egui::Context::tessellate`), `ui_kept.rs` (meshes of the interface kept on the GPU between frames, drawn inside egui-wgpu's pass from buffers of their own: the objects of the mini-maps; `shaders/ui_kept.wgsl`), `ui_textures.rs` (egui's textures sent through egui-wgpu inside error scopes: one video memory refused is a transparent texel until it is made again after a wait, with what egui wrote into it meanwhile, so its invalid bind group cannot void every frame after it, #5550), `thread_cpu.rs` (CPU time of a thread, for the profile), `device_lost.rs` (the device lost for good: set by the device-lost callback, no wait on the GPU and no frame built after it; the loss on record, `loss_details`, is the running renderer's, each start beginning a generation of its own, and a replaced renderer's device lost late counts only in `ever_lost`; every wait goes through `poll_guarded`, which takes wgpu's panic for a loss found during the wait as the loss; the demo's simulated loss and real hang, `AURORA_DEMO_GPU_LOST`, `AURORA_DEMO_GPU_HANG`; `submit_frame`: what streamed in goes in a submit of its own before the frame, because wgpu refuses a submit whole and the scene never sends again what went with it, #7157), `gpu_validation.rs` (`AURORA_GPU_VALIDATION` on the Vulkan instances made outside wgpu-hal, the VR runtime's in `xr_device.rs` (not one made through Streamline for Windows DLSS, whose messenger crashes on the layer's messages): the same Khronos layer and checks as wgpu-hal's, its messages logged as wgpu-hal logs them, made without when refused), `gpu_diagnostics/` (the driver's own report of a loss, `VK_EXT_device_fault`: asked for on each way the device opens, `open_device`, `dlss.rs`, `frame_gen_present.rs`, `xr_device.rs`, where the driver offers it, `AURORA_GPU_DEVICE_FAULT=0` to open without; read once after the first loss of the process on a thread of its own, after a fence never submitted confirms that Vulkan lost the device; `model.rs` the public part, fixed words and bounded counts written as numbers to `gpu-fault.txt` and rebuilt by the crash report; a later loss's markers to `gpu-fault-later.txt` (`LaterLoss`), both kept for the next days' reports by `crash/gpu_pass_kept.rs` where the session ends without one; the addresses and driver texts to `gpu-device-fault-private.txt`, never read into the report; with `VK_AMD_buffer_marker`, once a GPU loss that Vulkan confirmed has turned the markers on (`after_loss.rs`: for the rest of the session and, through `crash/gpu_lost_lately.rs`, the starts of the next seven days; not while the PC has less than 4 GB of physical memory free or, on Windows, less than 4 GB left under its commit limit; off again, for the session and the next starts, once a device recording by itself is lost and its markers named a pass, or a second such loss named none, until the next confirmed loss on a device not recording by itself, and until the viewer ends where Vulkan did not lose that device; `AURORA_GPU_MARKERS=1` or `=0` decides instead), the pass the GPU stopped in as the markers infer it (the first of the frame not finished; later passes can overlap it, and a frame that ended reads the same as the next one lost before its first marker): a marker after each of the window frame's 21 passes (`model.rs` `PASSES`, at the renderer's timer marks, `GPU_PASS_ENDS`), each in an encoder of its own that splits the frame's (wgpu refuses raw and wgpu commands in one encoder; `recorder.rs` `FrameMarkers`, `renderer.rs` `FrameCommands`), one word a pass in host memory, device-coherent where offered, holding the newest frame that finished it, read after a confirmed loss (`model.rs` `pass_at_loss`); off, the frame is recorded as before; nothing on Metal; ported from #2649), `render_thread.rs` (render thread, rendezvous handoff of the packets), `setup_work.rs` (the render thread's setup time, a library's one-time start such as DLSS's after a driver update, left out of the stall that the "not responding" notice counts, `Renderer::stalled_outside_setup`, at most `SETUP_CAP`; the crash records count the whole hold and name the setup in it, `Renderer::stall_setup`), `renderer.rs` (`Backend`: surface, pipelines, targets, passes), `helpers.rs` (helper threads of `finish`), `readback.rs` (GPU read-backs decoded by copy, with no alignment assumed on the driver's mapping; read-back sizes rounded to 8 bytes, checked by a test) |
| `aurora-audio` | Audio output: mixer with the SL volume channels, music streams, world sounds, wind noise; HTTPS radio uses rustls with platform certificate verification (`http.rs`), including intermediate-chain completion on Windows/macOS (#1628); `tls.rs` turns a failed certificate (expired, self-signed, another name…) into a `CertificateIssue` carried by `StreamStatus::Playing`, so the station plays and the viewer warns in red, the handshake signatures still checked. `playlist.rs` resolves bounded PLS/M3U documents and the playlist exported by an AzuraCast public player before decoding, with discovered links and their redirects restricted to the same HTTP(S) origin. Stream failures are typed (`StreamError`: web page, playlist, HTTP status, TLS, connection, address, audio format, interruption), and a retry keeps the last error until audio returns (#2582). `device_thread.rs` marks the threads of the sound devices' callbacks, which the viewer's allocator never makes sleep. Only the crate's own threads wait for the audio system, which can leave a request unanswered for more than a minute: `AudioEngine::start` hands the engine over once its output plays (`EngineStart::poll`), `MicCapture` is there at once and its capture thread opens the microphone, and looks for a missing one every second; `trouble.rs` plays such an audio system for the demo and the tests (`AURORA_DEMO_AUDIO_SYSTEM`). |
| `aurora-voice` | SL voice over WebRTC (receiving and sending). `transport.rs` delegates to the Tokio runtime and counts wrapped UDP sockets and STUN Binding writes. Only local routing errors defer checks on that socket and destination. The ICE budget of a slow server is unchanged. The offer goes to the region at once and our addresses follow its answer, like the reference viewers (`OfferOrder` in `session.rs`); an attempt that never reaches the voice server, or a second one in a row whose addresses the region refuses, is followed by one with the addresses in the offer (not after an outage of our own link), the two orders alternating until one connects, and a region without `VoiceSignalingRequest` always gets the second. Each session has a thread and a runtime of its own, which end with it; its HTTP requests (provisioning, ICE candidates, logout) go through `VoiceHttp`, which runs those of the capabilities' client on the network runtime: a connection opened from a runtime that ends fails under the request that reuses it, an event queue poll for one. A spatial connection is told whether it is to the agent's own region (`VoiceSession::set_primary`: the join message again, moderator mutes from a neighbour's server for its own participants only); the viewer's `voice.rs` keeps one primary connection with the microphone and, on the region-wide channel, the neighbouring regions' channels within 100 m, listen-only, promoting one at a crossing. `link_stats.rs`: one `voice stats:` log line every 5 s during a call (what waits in the receive and send queues, the arrival lag, the RTCP jitter and loss of both streams), to tell a delay built in the viewer from one on the network or the server. `ice_report.rs`: the warning logged when a connection does not come up or drops (ICE state and whether DTLS connected, kinds of local addresses offered, the selected address pair if any, a verdict), never a local address. `receive_gain.rs`: the viewer's own gain on the received voice, for a private call, where the server ignores the per-resident volume |
| `aurora-media` | Host of the SLPlugin media plugin (CEF, for the web and for video and sound: `player.rs`, a page of our own with one `<video>`, driven by scripts and answering in its title), taken from Aurora's media plugins pack or from a folder chosen in the preferences; pixels in Win32 or POSIX shared memory. On macOS the plugin lives in `SLPlugin.app/Contents/Frameworks` (`PluginPaths::bundle_in`: the pack's `llplugin/`, a folder, or Firestorm's application), is a `.dylib` file, and SLPlugin runs in that folder; the CEF plugin there sets no volume, so the player's page sets its own; the viewer's `media/keys.rs` sends CEF the Cocoa key data of the Legacy Viewer's window, and `Modifiers::command` carries the Command key. On Linux, `stream_volume.rs` sets a web page's volume on the sound server, which the Linux CEF plugin does not do. `cef_profile.rs` gives each web page plugin a cache folder of its own (`<viewer pid>-<n>/`, locked while it may run) and removes it once its process has ended, instead of leaving its profile to the start-up purge |
| `aurora-build-gate` | Development tool, not a part of the viewer: the compiler wrapper the scripts give Cargo (`rustc-wrapper` of `<project folder>\.cargo\config.toml`, written by `Sync-BuildCache` of `scripts/common.ps1`). Every compile of the viewer crate waits there for one of `AURORA_BUILD_SLOTS` build slots (a locked file of `.cargo\build-slots\`, freed by the system when the process ends), whatever the Cargo command; the other crates go straight through, and the compiler is handed over to sccache when it is installed. One file and the standard library only: the scripts build it with `rustc` alone, before Cargo can run. |

Dependencies between crates (simplified):

```
aurora-viewer ──► aurora-net ──► aurora-msg, aurora-llsd
      │      └──► aurora-render ──► (wgpu)
      ├──► aurora-prim, aurora-texture-pack
      ├──► aurora-assets ──► aurora-j2k ──► aurora-bc7 (the viewer uses aurora-j2k too, and aurora-render aurora-bc7)
      ├──► aurora-audio, aurora-voice, aurora-media
      ├──► aurora-editor-sync
      ├──► aurora-child (also used by aurora-media, aurora-render, aurora-updater)
      └──► aurora-proxy (also used by aurora-net, aurora-audio, aurora-updater)
```

### The texture codec

`aurora-j2k` decodes every file of Part 1 of the JPEG 2000 standard, and
encodes those that the viewer sends. `aurora-bc7` makes the blocks that the
graphics card reads as they are. Both choose their functions by what the
processor has (`processor.rs`): up to AVX2 on a PC, NEON on a Mac, with plain
Rust where there is nothing better. They give the same bytes with all of them.

The code for NEON calls its instructions by their real names, which come from
one file for both crates (`aurora-bc7/src/neon.rs`). On a Mac they are those of
the processor. In a test on any other computer they are plain Rust
(`neon/simulated.rs`): the code for Macs then runs in every suite, as that of
one more kind of processor. A test that exists on ARM alone holds each of them
to the real one.

The textures of the grid look alike: one tile, blocks of 64 x 64, five
levels. They take the fast way. `codestream.rs` reads the headers of any file,
and `file.rs` the packets of the sizes that are wanted. A block is one long
chain of decisions, each of which waits for the one before: `lanes.rs` decodes
sixteen or thirty-two of them side by side on one thread, `single.rs` one after
the other when there are few. `bands.rs` goes from their samples to the pixels
and the mips, in strips that stay in the processor's cache. A file that is cut,
as most of them are when a smaller size is enough, gives all that its bytes
hold. Any other file of the standard goes through `general.rs`, and so does one
whose bytes are damaged: it gives what they still say, or an error, within
bounds of time and memory that do not depend on what the file announces.

All the background workers share one `workshop.rs`. The viewer gives it textures
in the order in which they are wanted (`scene/texture_arrival.rs`), and gets each
one back with its mips, its BC7 blocks, and what the disk cache keeps of it
(`record.rs`, `samples.rs`). The blocks of a large texture are shared out among
all those who are free; a small one stays with one worker, who decodes many of
them together. The memory comes straight from the system, and goes back to it
(`memory.rs`).

`early.rs` says at which size to show a texture that is still coming: the first
bytes of most files hold the whole picture, blurred.

### The BC7 blocks

`aurora-bc7` turns the levels of a texture into blocks of sixteen bytes
for sixteen texels, or says that it has to stay RGBA8. The first look at
64 blocks at once writes the easy ones: a single colour, or a line from
dark to light that the sums prove good enough. The others take one line
through their colours, with its exact error; those that the rule would
find off wait in queues until 64 of them are there, and only the forms
that their sums foretell to be good are tried. The rule is the one that
the viewer always had: of the blocks looked at in a level, one in a
hundred may have a texel more than 16 off in a channel, and an alpha of 0
or 255 never moves. It costs nothing, since the errors are known, and a
texture that fails is given up at once, the smallest levels being the
first to be made. A block depends on its sixteen texels alone: not on the
processor, nor on the threads, nor on the bands that the workers of the
textures hand over (`Level::band`). `decode_level` gives the texels of a
level back to the foliage classifier, and to the far terrain on a card that
reads no BC7.

### The texture pack

`aurora-texture-pack` is the disk cache of the textures: records of up to 32
parts in a few large sealed files, the segments, whose index stays in
memory. The frame asks for all its new textures at once, without a system
call, and gets their sizes; a worker then reads from a file that is open
already.

A record is what the decoder read in the file of a texture, its samples
before the inverse transform, in a form of our own that it reads back
several times faster than the file (3.6 times at full size, 16 at 1/8;
`workshop::Record` of `aurora-j2k`), to the bit. It has a part for each
size, the smallest first: a texture seen from afar reads the first ones.
The transform, the mips and BC7 are done again at each return. The BC7
levels would be read faster still, but take five to six times the room:
the limit of the cache then holds as many times fewer textures. A
texture that the memory lowered on the GPU comes back from its record
too. And when the camera comes closer to one, so that its file has to be
read for a larger size, the blocks that the record has whole are not
read a second time (`Shop::earlier`, for the two largest sizes: nothing
is gained for the others).

A record of the full size does for the file. When the bytes received give a
finer size than the record, they are kept there too, under a key of their
own (`texture_pack::keep_file`); those that give no more are not
(`Has::stands_for`). No texture has a file to itself any more. Those that
earlier versions wrote (`.j2c`, `.part`) are still read, and leave first
when room is needed.

The bytes of the meshes are in a second pack, in a folder of its own
(`pack-mesh`), so that the many textures never push them out. A mesh comes
in pieces, its start and then the blocks that are drawn, and each time what
the pack does not have yet becomes a record of its own
(`scene/mesh_pack.rs`): the index says from memory which bytes it has, so
nothing is read again to add to a mesh. A place seen before asks for
thousands of meshes, small ones for the most part, where opening the file
took longer than reading it. A file that an earlier version wrote (`.mesh`)
is read once more: its bytes go into the pack, which removes the file once
it has them on the disk. The levels of detail that the viewer makes are
there too, a record each under the name that their file would have (`made`,
`keep_made`), and the tangents of the levels, a record each under a name of
all that they were made from (`named`, `keep_named`).

The limit of the cache is shared out while the viewer runs (`Shares`, in
`cache_pack.rs`): a fifth of it at most is for the meshes, a tenth at least
for what still has files, and the textures take what the others leave. In a
small cache each of the two keeps 128 MB, or a quarter of the limit when
even that is less. The files of meshes that an earlier version left count
with the pack that takes them in: what it has not taken of its fifth is
theirs, and they wait there for the next visit instead of making room for
new textures.

The bytes received leave the memory once nothing is to be made of them and
the pack has what they are worth: at once when the texture is shown whole,
half a minute later when it is held in part
(`TextureStreamer::let_files_go`). A finer size is then asked for from
where the kept bytes end, that is from the first one when the record alone was
worth keeping (`Has::stands_for`). What needs the whole file has it fetched
again: an export as JPEG 2000 files, for as long as it asks
(`TextureStreamer::want_original`); the save of an object, to read in the
file itself that a texture is our own upload (`ExportOriginals`); and a
window, a bake or a bump map that finds nothing of the texture on the disk
(`Missing`), which then looks again since the revisions of its source have
changed. An export of pictures looks again every second, for a minute at most.

A disk may stop answering, for seconds: a worker gives up a read of the pack
after one, the next reads fail at once but for a try now and then, and the
textures come from the network meanwhile, but for the first two seconds, when
those that the pack has wait for it. Their records stay where they are, and the
bytes received stay in memory.

In the crate, one thread for each pack (`writer.rs`; `aurora-texcache`,
`aurora-meshpack`) does all the writing. It writes many records in one go
once the disk is quiet, removes
the oldest segment when the budget is passed, copies to the front what is
still read there, and takes in what other viewers wrote in the same folder:
one viewer at a time writes in a segment. The files whose place records have
taken go last, once nothing presses: with an antivirus, to open a file or to
find that there is none takes a millisecond, and seconds while other programs
have every processor. What comes meanwhile waits in memory
(`cache_pack.rs`, `waiting`). Beyond that a raw mesh waits on the thread that
writes it, and goes to a file of its own when ten seconds were not enough; a
level goes to its file at once (`mesh_pack.rs`, `save` and `keep_made`). The line
that the log has at the quit counts what was refused, and why. A chunk is sealed
with its place, its texture and its length, and an index entry is written
after the bytes it tells of: after a crash, on a full disk or a damaged
one, a record comes back right or not at all. The viewer gives the
sealing (`cache_pack.rs`: the cipher of `sealed.rs`, a key for each run of a viewer in
a segment), and is told when the thread has read the index (`Options::started`); the
pack sees to the priority of that thread itself (`priority.rs`). The format
of the files is in the documentation of `index.rs`. The offline demo has
packs of its own, in other folders and under another key: it reads nothing
of what a grid session keeps, whatever store it is given.

### Experimental VR render output

`stereo_view.rs` holds runtime-independent camera anchoring and asymmetric
infinite reverse-Z eye projection math. `xr_device.rs` is the Linux/Windows experimental
Vulkan-enable2 bootstrap for the viewer's full graphics feature set. Linux and
Windows try it at startup, only when VR is wanted from the start (`--vr`, or
Preferences › Camera › VR › "Set up VR at startup", off until the first "Restart
in VR": some runtimes crash the start on PCs that never use VR, #2309), and fall
back to ordinary desktop device creation when loader/runtime discovery is
unavailable. The OpenXR crate dynamically loads the
platform loader (`libopenxr_loader.so.1` or `openxr_loader.dll`); no runtime is
bundled. Explicit offline demo scenarios fail on unavailable initialization so
that a successful desktop fallback cannot be mistaken for an XR test.

Native macOS VR uses `xr_metal.rs`, selected as the `xr_device` module on macOS,
with the existing Metal wgpu backend. Its private `openxr::Graphics` adapter wraps
`XR_KHR_metal_enable`: runtime Metal-device identity, the exact wgpu command queue,
Metal pixel formats and retained `MTLTexture` imports. `xr_frame.rs` shares the
session/frame/eye lifecycle across Vulkan and Metal. The queue is retained through
session teardown. Loader/runtime failure leaves desktop startup available.
Candidate Mac runtimes, source evidence and unverified gates are in `docs/VR.md`;
no macOS headset result is claimed.

The Linux/Windows `aurora-render` example `xr_spike` exercises OpenXR-created Vulkan
instance/device import into wgpu and runtime-owned eye swapchain import. It
renders a synthetic stereo scene and recreates the XR session without replacing
the graphics device. Windows runtime/headset validation is pending;
`docs/VR.md` provides cross-platform setup and validation status; Windows
uses the existing CI after removal of the redundant dedicated workflow. Viewer integration uses `xr_frame.rs`
for session state, predicted poses, swapchain acquisition and projection-layer
submission on the render thread. `Backend` holds two independently initialized
eye backends through owning pointers; they share scene GPU buffers, textures and
the frame's uploads while owning their depth, visibility, exposure and temporal
resources. Eye backends retain the desktop surface through shared ownership but
never acquire or configure it. Runtime images are returned to attachment layout
before release. `vr_mirror.rs` samples an already rendered left-eye image into the desktop
surface at up to 30 FPS, preserving aspect ratio and returning the runtime image
to attachment layout before release. Bind groups are cached per eye image; no
CPU readback or third world-rendering pass is used. When a headset colour
setting is active, the eyes render into ungraded textures. The mirror samples
those textures and a fullscreen pass applies gamma and vibrancy to the
headset output. The optional grade textures are released at identity. Runtime
swapchains prefer sRGB. Display-encoded staging bytes can be copied to an sRGB
twin; UNORM-only runtime images receive a GPU conversion to linear colour before
submission. Preferences group the VR fields inside the camera settings while
retaining their existing flat serialized names. Desktop presentation is
restored when VR ends.

VR keeps physical VIEW-space tracking direct and separates it from the artificial
rig and the avatar movement body. `vr_control` returns a coherent predicted head
sample and runtime focus without blocking the render worker. Samples carry their
reference/origin identity so a recenter or region change cannot become a stale
body-follow command. Gamepad mappings reuse the desktop movement pipeline with
artificial pitch/roll suppressed. Walking uses projected gaze; Flycam travel uses
full physical gaze and steering pivots at the current tracked head.

`camera/vr.rs` owns the pure room-scale follow/framing logic. First-person body
following uses head-projected displacement with separate start/stop radii,
normal walking controls and manual-input priority. Only accepted body-follow
displacement is counter-translated out of the rig, so catch-up cannot drag the
head or create runaway feedback. Physical tracking is never smoothed.

Avatar mode reuses the native gamepad orbit, pan, focus and camera animation
paths. The VR layer retains horizontal user-driven orbit while suppressing
artificial pitch/roll, adds positional automatic centering without rotating
its view, and holds zoom height through settling. D-pad target selection uses
the native travel timing with preserved view heading rather than a target-front
turn. Native focus height and explicit vertical pan are retained; the VR layer
does not replace travel with a separate slow framing controller.

The toolbar VR popup selects the entry mode. `ui/options/pages/vr.rs` owns optional horizontal mouse look and
per-eye resolution settings. Resolution is passed to `xr_frame::Session::new`
and bounded by runtime and device limits at creation.

`Renderer::render_to_texture` hands a caller-owned output texture through
`FramePacket` to the rendering thread. The backend validates its size, format,
layer count, sample count and required usages before encoding the existing world
passes. The usual `render` method retains desktop swapchain acquisition. External
output is not presented and has no egui frame; the caller remains responsible for
its draw lists and GPU synchronization. Independent eyes must have independent
persistent rendering histories; this API does not make one renderer safe to
alternate between eyes. `vr_control.rs` holds atomic start/stop requests and observable state, keeping
session ownership on the render worker. The toolbar toggles requests and native
Escape handling takes priority over UI; the desktop camera is restored afterward.
The initial anchor preserves camera position and horizontal heading while removing
desktop pitch/roll. Only headset yaw is recentered: entry pitch/roll remain
gravity-aligned so a headset resting tilted cannot introduce a persistent horizon
offset when worn. Late runtime attachment and production disconnect recovery
remain in progress.

## `aurora-viewer` in detail

`app/command_search.rs` owns the rebindable world shortcut of Quick Find, which
the code and the settings call `command_search`, enabled by default. It
yields to every other owner of the key as it is pressed (viewer bindings,
their fallback without modifiers, Pass through walls' derived shortcut,
toolbar shortcuts, gestures and the focused inventory list's chords), never
opens while the interface is hidden and closes when it is hidden, and keeps
palette keystrokes out of movement and chat. The toolbar's `command_search`
button, right after Search on the default bar and in the built-in interfaces,
opens it without a keyboard. `ui/command_search.rs` opens it as a popup
and answers with a bar action or one of its own. With nothing typed it is its
field alone: the shared main menus, and above them what is used often, show
once the field's toggle asks for them (`Settings::command_search_menus`). The landmarks and environments of those menus are as
many as the user made, so `ui/menu/long_list.rs` draws them: the rows in sight
only, which look and act as the menus' own.
`ui/command_search/list.rs` is the field, the ranked list and the keyboard: the
selected row is kept by what it is (`RowKey`: where it lives, its name and what
it stands for, a setting's key or a landmark's asset), so a list that changes
under the same query never lets Enter run another row, not even a namesake: a
lit row that goes lights nothing. An Enter typed with the query's last key runs
the row that query selects.
`ui/command_search/help.rs` draws the help in place of the rows, asked for by the
`?` of the field or by `?` typed alone. Its words to try are one table
(`EXAMPLES`), and `list_tests/help.rs` types each to check the row it brings: a
new kind of word is a line in both. A word chosen goes into the field only; the
press that chose it, held down or doubled, does nothing to the row it brings
(`List::just_tried`).
`ui/command_search/entries.rs` lists everything but the settings; the menus list
their own entries (`ui/toolbar/commands.rs`, `scope`) and run the one chosen, so a
command keeps its rules and its handler.
Landmarks and environments are listed again only when they change, by a thread
of their own when there are more than 200. What they are listed from does not
wait on the size of the inventory (see below). The rows that fit
are matched when the query or a list changes, not on every frame, and only those
in sight are written. The list ends after 9 of its rows (`list::MOST_ROWS`), as
high as the 16 rows a long sub-menu shows at most.
`ui/command_search/rank.rs` says how an entry fits what is typed: the whole name,
the whole of another name of it, the start of its name, its words, the start of
another name, inside its name, where it lives, its help or choices, and when next
to nothing fits, a few letters in order. The search of the Aurora menu
(`ui/menu.rs`, `searchable`) asks it too which of its entries is the closest:
that one is drawn above the others, which keep the menus' order, and is the
one lit; the letters are tried there, with one letter off, once nothing is
found as typed. The other names
are words of the catalogues (`ui/search_words.rs`: `menu-keywords-<command key>`,
`prefs-keywords-<label key>`, `page-keywords-<label key>`), looked up in the
interface's language and in English; a row found by one says which.
`ui/command_search/order.rs` says
which of the rows that fit comes first: a whole name, then a whole other name
("version" is About Aurora Viewer before Skipped version), then the names with the
words at the start of one of theirs (settings, pages and commands before
landmarks and environments, and these before the rows of a long series,
`Cx::series`: keys, buttons, sounds of events, colors of names), then the rest.
One word that is the whole name of a row of a series does not put it first. In
each of these groups what is used often comes first; of what is used alike and
fits alike, the commands right in a menu and the pages of Preferences, and last
the few commands that change the avatar, its home or the interface at once
(`Entry::acts`). A switch found by its help or its place alone is listed but not
lit (`list.rs`, `lights_first`), so that Enter does not flip it unseen. A slider,
a list, a field or a color found so is lit: Enter only goes into it, which the
kind of control drawn says (`Slot::goes_in`, `ui/widgets/drawn.rs`).
A row that is only a button is declared with `Cx::press` (`ui/options/cx.rs`):
the palette presses it at once when it only opens something (`opens`), and
asks in the row first otherwise (`asks`), also when nothing is said of it. What
edits no saved setting and is not marked at all leads to its page.
Log Out comes after everything else until its whole name is typed (`entries.rs`,
`leaves`); it and Teleport home ask first when chosen there
(`ui/command_search.rs`, `ask_first`), not in the wolf menu. Set home to here,
which has no window of its own to ask in, asks in its row there (`Entry::asks`).
`ui/command_search/calc.rs` answers what reads as math with its result, a row
in front of the ranked ones (`List::answers`) that is never counted as used:
the grammar is the chat command's (`cmdline/calc.rs`), which computes in `f32`
for the chat and Build and in `f64` here. `ui/command_search/timer.rs` reads
`t 5m tea` and lists the timers that run, in the same way; they are kept with the
palette, open or not, and in no file. `app/timers.rs` asks for the ones that ended
once a frame, whatever is on screen, and tells them: the notice, the sound
(`UiSound::TimerEnded`) and the system's notification (`app/attention.rs`).
`ui/command_search/usage.rs` counts what is chosen (at most 64 short ids, a use
fading by half in two weeks, never what was typed) in
`command_search_usage.json` in the account's folder (a landmark or an environment
by a one-way hash, never its asset id: `entries.rs`, `kept_key`), loaded at its
login, for the order of the rows (`order.rs`) and the few shown above the menus;
Preferences › Shortcuts › Windows switches it off, or empties that account's.
The settings are the rows of Preferences themselves: the thread that builds its
link table keeps each row's name, help, choices and place
(`ui/options.rs`, `palette_index`), and `palette_rows` runs a page with only the
rows asked for drawn, each control in the room the palette gives it
(`ui/options/cx.rs`, `Slot`), so its limits, its locks and what it changes are
its page's. `Cx::row` controls all work there; a `row_with` control says so with
`Cx::anywhere`, and the others open Preferences on their row.
The popup also enumerates Preferences pages and tabs (the toolbar's own
commands are rows of the wolf menu since #5313, so it adds none of them),
sky, water and day-cycle presets, and saved destinations. `world/landmarks.rs` caches those destinations by
inventory generation and lists a landmark once per folder that holds it, so
a Favorite that links to a landmark of Landmarks is found by either path; it
reads 500 a frame and keeps the last whole list meanwhile. The app routes map and
teleport selections through the existing landmark flows.
Sky, water and day-cycle results come from an index of the inventory
(`Items::environments`), by name (`SettingsCatalog::by_name`): the Environment
selector's own list needs the whole inventory sorted, which the palette's
first frame would wait for. They reuse the selector's inventory scan. Selection
dispatches its existing local environment action with the current environment
restrictions.

Inventory local-file thumbnails prepare whole-image square scaling
(LLViewerTextureList::convertToUploadFile with force_square), proportional fit
with transparent margins, and a movable crop on bounded background jobs in
`app/inventory_thumbnail.rs`. The crop retains the full source with a short
edge of at most 256 px, bounded to 4 MiB even for a thin 4096 px strip.
`ui/inventory/thumbnail/choices.rs` pans the square viewport by UV coordinates,
clamped to the image bounds, with no resampling or texture replacement per drag
frame. Releasing a drag keeps the modal open; an explicit preview click submits
the selected source rectangle for background cropping and JPEG2000 encoding.
The shared modal supports both inventory items and folders. Only the chosen
pixels enter the existing
InventoryThumbnailUpload/AIS path; cancellation retains the previous thumbnail.
Scene snapshot framing and existing inventory texture assignment are unchanged.
The Image editor accepts one inventory texture through `ui/resource_drop.rs`,
using the picker's copy/transfer and size rules. `app/inventory_thumbnail.rs`
keeps a private, session-scoped copy of a non-exportable thumbnail selected
from editable inventory metadata, distinct from an externally supplied UUID.
Thumbnail Copy clears the ordinary inventory clipboard in both panes and
their windows. The Copy button caches display eligibility, but activation
checks current rights.
The frame captures the native clipboard baseline while it owns the graphics
state; repeated pastes validate the existing image without requiring a separate
texture item. The shared asset-id rule still gates all system clipboard output.

Thumbnail mutations confirm the expected asset UUID through complete AIS parent
snapshots, preserving sibling metadata; legacy folder listings can omit it.
Propagation delays and transient read failures get bounded read-only retries,
without repeating the upload or PATCH. The image editor stays in its loading
state until that verification finishes, then retains success or the actual error.
The same result in each inventory footer expires after five seconds.

The Appearance gallery keeps whole-image previews by default. Its options menu
can enable saved `Settings::appearance_fill_previews`: `ui/appearance.rs` crops
centred UVs to fill the existing frame without stretching the image, changing
the gallery layout or adding texture work. The `gallery-fit` / `gallery-fill`
offline scenarios supply local cards with three aspect ratios.

`World::can_locate_avatar` and `locate_avatar` share nearby positions and
received map rights across contact, conversation and profile actions.
Map/contact teleport commands keep their 256-metre tile representation while
resolving targets and matching friend-arrival intents. Before preflight and
local/remote progress selection, `World::normalize_map_teleport` converts a
destination inside the current region to its actual handle and full local XY,
using each axis's known region size. The native position-based look field moves
to the same frame. Remote destinations retain tile addressing, following
`LLAgent::teleportViaLocation` (`indra/newview/llagent.cpp`); map discovery and
friend-arrival behavior are unchanged.
Remote friends use the existing `world/worldmap.rs` TrackAgent/FindAgent
tracking; an explicit remote teleport consumes one matching reply within a
lookup interval, then uses the ordinary map teleport/RLVa path. Before
dispatch, `take_map_commands` cancels tracking and queued teleports if the
friend went offline, revoked map rights or ended the friendship. Camera zoom
and nearby navigation still require local geometry/positions. This extends
the Legacy Viewer's nearby-only radar Teleport To to authorized remote friends.
FindAgent has no altitude: use the target's matching local position when
available, otherwise ground level (0 m), never the observer's altitude.
Coarse updates refine the followed friend's position at their 4 m height
resolution. Both map layouts identify unavailable altitude and allow an
explicit teleport height; a height-only edit in the full-frame map survives
tracking replies but is cleared for another friend or a direct Teleport To.
`world/friend_rights.rs` keeps one GrantUserRights in flight per friend:
the app's send path holds a newer choice until the server's ChangeUserRights
answers the one sent, an answer that is not the latest no longer overwrites
the choice shown, a timeout covers a lost answer (a grant with no answer at
all is sent once more), and a logout sends the choices still waiting
(`App::send_waiting_rights`). `world/status.rs` keeps the rights Invisible
gives back in `invisible.xml` until the server confirms them, and the next
login sends again those the buddy list still shows hidden.
`world/friend_join.rs` scopes a two-stage join to accepted map/contact
teleports with unknown height. After the expected region arrival, new target
object/terse or usable coarse reports drive one ordinary local teleport;
cached positions and unknown coarse heights (0/1,020 m) cannot trigger it.
Loaded positions use the navigation resolver, including seated parent chains.
The intent expires after 90 seconds before arrival or 30 seconds waiting for
position, and cancels on movement, Stop/Escape, another teleport, permission
loss, map selection/height edits or failure. Lures, explicit Z and local
teleports never arm this continuation; both legs pass normal RLVa preflight.
The local hop does not wait for flight signals: animation packets may only
arrive once we are beside the target. Native hover/flight motions request
takeoff; unknown signals remain unknown and height alone does not. Known
region/parcel/RLVa restrictions prevent takeoff but never cancel the local
jump. Missing policy packets do not delay it either. After teleport preflight,
the application arms flight without taking off. Friend teleports with an
already known height arm the same observation for their direct arrival;
Contacts preserves the friend identity when tracking that position. The
applied arrival in the expected region allows the application to enable flight
and send FLY controls, without requiring a separate TeleportLocal message.
A local reply's flying flag also waits for the position while this intent is
active. Policy is rechecked at arrival.
An early standing or unknown animation does not consume the observation:
for up to five seconds after arrival, new target animation and landing-parcel
packets can still enable flight. A parcel bitmap must cover the landing point
before its allow/deny policy is used. Failure, another teleport, manual
movement/flight changes, Stop, map edits, loss of rights or timeout discard
the intent.
When an AO hides the native motion, fresh target physics can establish a
hover after 300 ms: finite contact data, negligible vertical velocity/
acceleration and no support at the avatar's feet. The navigation resolver
compares terrain and the reported plane with foot height: a nonzero plane
far below the avatar is compatible with flight. Sitting, ground motions,
jumping/falling, missing/invalid contact data or old objects veto this fallback.
Existing flight survives the local reply. This does not change Fly After
Teleport or the flags of later teleports/invitations.

`scene/hand_ik.rs` holds the analytic two-segment solver shared by the IK
chains, the Poser and foot grounding: a configurable bone-local contact point
follows the actual joint scale, and an omitted orientation preserves the
animated local articulation of the end joint.

`scene/ik.rs` applies IK Edit's temporary goals to the own avatar's pose:
analytic two-segment chains reuse that solver, longer ancestor paths use
bounded CCD, and explicit direct mode (`Mode::Direct`) converts a target into
the bone's local transform. `order()` solves a goal whose chain starts below
another goal's joint after it. Its frozen editor snapshot and corrections
never feed back into the controller's animation pose; the frozen base is
captured before any IK. `scene/ik/body.rs` reconciles extended limbs that
share body joints with numerical contact tolerances, avoiding a visible
millimetre reach threshold that can snap almost-straight arms. A small
secondary pose objective regularizes redundant body rotations in both the
damped update and candidate scoring; partial influences keep their single
local-transform blend. Fully influenced oriented parent goals protect their
frames from later child chains; position-only and partial parents keep their
freedom. Three-joint non-limb chains keep their animated bend plane,
transported with the goal direction; finger goals never inherit an
avatar-space elbow pole. `scene/ik/multiple.rs` combines same-bone goals by
weight after their dependencies have resolved, with one capped joint
influence.

`ik_edit.rs` draws the own avatar's rendered skeleton, edits temporary goals
and offers the Pose, Animations and Display tabs with a shared Options footer.
The shared Build menu toggles the editor; exiting resumes the existing
animation pause clock. Nothing it edits leaves the viewer. See
[IK_EDIT.md](docs/IK_EDIT.md).
`ik_edit/gizmo.rs` provides local-only bone axis/plane translation and ring
rotation in world or bone axes, reusing the build tools' geometry and drawing.
Pointer ownership checks window layers before starting a drag; rotation never
writes a simulator transform.
`ik_edit/rig_controls.rs` maps the four shoulder/hip chains to hand/ankle
effectors and elbow/knee pole controls, and mirrors paired edits through
their canonical rest frames. `ik_edit/enable.rs` turns a joint's goal on and
off and owns the four limb switches, which keep their chain roots across
activation changes.
`ik_edit/visibility.rs` classifies canonical Bento names into independent
visual sets; its mask affects skeleton lines, handles, poles, highlights,
gizmos and the picker list without removing any skeletal constraints.
The initial Human preset excludes extended spines/appendages and ancillary
groin joints.
`ik_edit/animations.rs` manages inventory-backed authoring layers and independent
30 Hz frame controls. Assets use the ordinary background `AnimStreamer`.
`scene/ik/animations.rs` samples native tracks at fixed times, honoring native
per-joint priority and upper-row precedence among equals. It works on a copy
of the frozen base before IK. Optional live-input suppression uses the shaped
rest positions supplied by the controller, compensating the live pelvis
offset without changing animation signals, controller state or the pause clock.
The rig keeps one canonical skeleton name per joint index for authoring;
animation and skin binding still accept the original alias map.

`ui/fonts.rs` retains unscaled font definitions and installs the combined skin
and Preferences text scale on every face. egui's shaped advances and row
metrics therefore scale explicit `RichText`, painter fonts, semi-bold,
monospace and system fallbacks as well as standard text styles. Reinstalling
fonts or changing size starts from the unscaled definitions. Startup restores
saved window state before the theme and fonts so the scale survives reopening.
Inline emoji images follow the same scale; menus and name plates allow scaled
row heights.

`ui/floating_text.rs` shares llSetText layout between world objects and HUD
attachments. It anchors the last type baseline using LLHUDText's padding
and hud_render_text's draw offset, rather than a galley's bottom. Cached
unscaled font metrics supply ascent/descent advances and remove UI optical
centering. Rows wrap and center individually using their complete widths,
including leading and trailing whitespace used by scripts for alignment
(#6233); HUD edit zoom changes their
positions while glyph size stays independent. Absolute row origins are snapped
once to physical pixels before being expressed relative to the galley origin;
cached glyph meshes retain their raster size and grid alignment, with at most
half a pixel of baseline quantization and no accumulated spacing error.
`demo_floating_text.rs` supplies
three separately coloured HUD prims, independent baseline guides and a
multiline world fixture (`AURORA_DEMO_FLOATING_TEXT`).

Preferences measures its page header before allocating the remaining scroll
viewport. The categories have their own bounded viewport above the fixed
reset button, so larger fonts and shorter windows cannot drive height growth.

`ui/hud.rs::NameTagVisibility` shares self/friend/other visibility and the
Legacy Viewer temporary clock between classic tags and Aurora plates. A
continuous visible interval ends with a one-second fade; leaving the view
prunes the clock so returning starts again. Filtering precedes both painting
and hit rectangles; object floating text keeps its independent lifetime.

The chat bubbles above the heads (#673, off by default): `world/bubble_chat.rs`
keeps what each resident said lately (from `World::on_chat`, whatever the
setting) and ages it; `ui/chat_bubbles.rs` lays a resident's lines out and
paints them under its tag, classic or plate. `ui/hud.rs` lets a resident with
a bubble past the name tags' own visibility rules and raises its tag by the
bubble's height; under plates the bubble is painted from `Plates::paint`'s
callback, right after its plate, so nearer plates still cover it.

Preferences › Aurora › Animations selects the playback clock for both avatars
and animesh. Legacy is the persisted default, including older settings files:
activate at asset loading and suspend playback during editing, following
LLMotionController::updateLoadingMotions and pauseAllMotions. The opt-in
Synchronized clock uses the first locally known simulator signal as its origin
(`world::PlayingAnimation`), independent of asset loading and first visibility.
In this mode, `scene/anim.rs` freezes only the displayed pose during editing;
receipt origins remain unchanged, so releasing the selection rejoins the current phase. Changed
signals and late assets cannot move the held edit pose. Late assets join the
elapsed phase and expired one-shots report completion once. Animesh
linkset merging preserves the receipt clocks of the contributing signals.
This intentionally improves on activation at asset arrival in
LLMotionController::updateLoadingMotions;
it cannot recover a simulator start that the viewer never received.
Switching to synchronized playback rejoins the receipt phase immediately;
switching back preserves the current phase and uses Legacy timing for future
starts and edit pauses. Import preview seeking overrides either preference.

The same section's disabled-by-default `Settings::ground_avatar_feet` controls
terrain adaptation in `scene/anim/grounding.rs`, applied to the final blended
pose without feeding corrections back into the source animation. Additive
procedural rotations are included in the source pose before placement;
the held blend state and live expression/hand weights retain their own updates.
The previous
placement solver was replaced at the human's request. The new implementation
separates authored foot clearance, terrain elevation and world-space body
elevation, following independently implemented concepts from
[ozz-animation Foot IK](https://guillaumeblanc.github.io/ozz-animation/samples/foot_ik/)
and [Daniel Holden's foot IK](https://www.theorangeduck.com/page/inverse-kinematics-foot-locking).
`Settings::ground_feet_max_height` is a saved 0–1 m slider beside that switch,
defaulting to 0.4 m. It bounds each foot's vertical terrain offset relative
to animation and the accompanying body offset, including retained smoothing
state when reduced live. Support traces cover the full one-metre range.
`Settings::ground_feet_while_moving` is off by default: walk/run/crouch-walk
signals, physical motion and the drawn stopping glide release placement through
its existing fade. Current input and the AO's movement state cover our avatar
before a velocity update; turning in place retains support. Enabling the
setting keeps placement active during grounded movement.
An owned native Movelock ground sit with its verified standing AO actually
masking the sit is treated as standing. Only that context supersedes stale
airborne signals or velocity; manual ground sits, chairs and flight remain
excluded. The application supplies this context anew with every AO update.
For large corrections, the body constraint keeps an upright source hip above
its planted ankle so that the knee hinge cannot turn backward.

`scene/foot_scope.rs` applies `Settings::ground_feet_max_avatars`, a saved
0-100 budget defaulting to five other avatars. It reuses the main render
frustum and a bounded nearest list measured from our avatar. Own placement
is outside the budget; zero means self only. Remote calibration follows the
same selection, and deselection uses the existing source-pose release without
legacy fallback. Disabled/zero-height placement skips selection work.
`AURORA_FOOT_IK_SCOPE=all|visible10` only overrides offline demos for historical
A/B reproduction; a normal viewer always uses the saved limit.
Selection and pose evaluation share the same world clock, including the
held instant used while a photograph is drawn in tiles.

Acquisition after an uncorrected or releasing pose starts from the visible
correction over the current animation, captured before a new sole reference
rebuilds the solver. Its first filter step has zero elapsed time. Terrain tilt
and existing penetration ease over half a second; the permitted initial
penetration decreases by elapsed time rather than a per-frame fraction.
Ordinary acquired collision remains immediate. Pausing shifts the entry
clock with the other placement clocks.

Four shaped sole probes use the existing neutral shoe calibration.
When an absolute pelvis track replaces a mesh rest translation, placement
shifts its neutral clearance and body reference by the same origin change.
Sole depth stays in the shaped rest frame; authored pelvis motion is retained.
This prevents an already grounded pose from acquiring a crouch.
The local avatar's sole geometry is measured whenever automatic height or
Aurora foot placement needs it. Each other posed avatar has its own neutral
shoe measurement, outfit signature and result channel in `RemoteSoles`.
Remote inspections rotate through at most four avatars per frame, no more
than once per 200 ms per avatar; decoding and vertex work stay on the job
pool. Departed/unposed avatars, disabled placement and scene cleanup retire
their caches. Animesh is excluded. Remote measurements never change hover
settings and do not depend on our account's automatic-height capability.
The last accepted sole height is retained per avatar for pose placement while
a changed outfit settles or its replacement measurement is pending or fails.
This rendering reference is separate from the current calibration: automatic
hover changes still require a successful result for the current signature,
and stale jobs cannot replace either reference. Disabling calibration clears
the retained reference; it cannot be reused by another avatar.
With automatic height disabled, calibration
updates only the cached sole reference; it never previews or commits hover
height. Toggling automatic height preserves that reference while foot
placement remains enabled, so manual height and movement scope cannot make
the shoes sink when placement resumes.

Source clearance with hysteresis distinguishes contact and flight, measured before
the render-space translation to retain submillimetre precision. Contact targets
follow the support; a flying foot retains the source arc from its departure
elevation, transitioning toward the landing elevation during descent. Collision
only raises flight targets. A critically damped terrain-offset filter eases
changes toward lower support without delaying the current source clearance;
absolute elevation absorbs collider-root steps. A final upward projection
prevents penetration during that transition. There are no horizontal anchors: authored lateral
trajectories remain unchanged. Support tilt preserves authored heel/toe roll.

A single height filter follows absolute world elevation, absorbing physical
root-height changes before they reach the rendered body. Without any known
support, source body motion passes through unchanged. Cold initial placement
starts at the valid support height. The common support
height raises a body compressed over two higher supports; both contact-leg
reach intervals bound its displacement within the configured height. Down-step anticipation acts
on body elevation using the whole future footprint, limited to stair-size
drops (25 cm); a ledge must not provoke a crouch before support is lost.
Analytic two-bone IK uses
the knee's rig-defined local Y hinge and retains the source lateral knee offset
in metres while changing forward flexion. Segment lengths and authored bends
survive small contact corrections; precise rotation arcs retain submillimetre
adjustments without a near-parallel identity dead zone. Near-straight joints
cannot amplify their inward taper. Priority 5/6 legs or pelvis, control avatars, seating, flight and import
previews keep control. A held pose (world freeze, selected attachment) keeps
the control its last running frame gave. Editing pauses the placement clock;
teleports and shape changes reset it. Foot/body elevation and support normals settle over about
500 ms; disabling fades only this pass's pose deltas in 500 ms;
enabling seeds terrain offsets and body height from the uncorrected pose or
the visible fade pose, including after a completed fade, instead of jumping
to the full correction.

`scene/grounding.rs` performs short solid-geometry/terrain traces on the parallel
pose workers, with region-corrected simulator contact as a streaming fallback.
When anchors outnumber half the pick index, the first trace builds an ordered
list of possible supports (`scene/hover.rs`, `SupportRays`). The pose workers
share it for that batch only. Current object flags confirm exclusions so
moving platforms and newly detached objects can still support a foot.
The traces hit the highest detail level of the objects under grounded avatars,
which `scene/foot_support.rs` keeps referenced from the main thread: the drawn
level follows the camera and must not move the feet (#1281).
`demo_grounding.rs` authors walking/recovery from explicit source foot paths,
independently of terrain adaptation, and seeds position once before leaving
normal controls free. Slope, steps, elevated supports, lift, movement and disabled
comparisons expose contacts and transitions; frontal views show both knees.

`scene/anim/ground_sit.rs` rests custom ground sits (whose baked pelvis
height floats or sinks) on the ground. It serves "Dynamic ground sit"
(`Settings::ground_sit_height`, Preferences › Avatars › Animations › Ground
sit, off by default, with or without Aurora feet; ours and the other avatars
of the shared budget, `scene::grounding::ground_sit_frame`) and our automatic
ground hover (`world::hover_height::SeatedHeight::automatic`, which takes each
solve's change into the on-ground height sent to the region). A solve casts
once per contact group (seat, knees, feet; a lying torso and head) below its
lowest moment over the animation's loop, holds those ground planes, and
solves again only for something new (at most once a second). Each frame,
pose math only, the body rests on its first contact against the held planes,
outstretched legs swing at the hip up or down (capped) to follow a slope,
and legs under a raised seat carry the body; a squat on its soles is handed
to foot placement when it is on. Hands, a raised knee and a lying back are
experimental fits (`Settings::ground_sit_experimental_limbs`), and every limb
fit fades out unless the pose is upright or lying on its back.
`demo_ground_sit.rs` (`AURORA_DEMO_GROUND_SIT`) stages such sits offline.

Object and attachment menus offer Object information immediately after Script
information, without a preference. `world/bridge/services.rs` correlates these
separate requests and formats the extended `llGetObjectDetails` report in nearby
chat, retaining the clicked prim's UUID and the basic script summary.
`aurora-net/src/bridge/query.rs` validates the bounded typed response; bridge
protocol 1.21 adds this read-only query without changing movement commands.

`ui/land/mod.rs` rechecks the selected parcel and current identity rights at
every name commit, including focus loss, page changes and window close.
`ui/land/name_tests.rs` covers those commits in both layouts, including
ownership, group-power and lease-status changes while an edit is pending, and
People's resident picker, from its button to the lists sent.

`ui/land/scripts/table.rs` caches the script-resource rows by the world's
resource revision, sorts numeric columns by their values and filters object
or owner names. Late avatar/group name replies refresh the search and owner
ordering. Each tab keeps its own search and sort; only visible rows are laid
out, and filtered-out objects leave the action selection.

`ui/widgets.rs` gives the shared floaters and mini-map a click-and-drag
background response: egui's click tolerance delays movement while the pointer
can still be clicking, with child controls retaining priority. Deliberate
movement keeps egui's existing drag, constraints and saved positions.
`ui/widgets/movement_tests.rs` exercises pointer jitter, button activation and
complete drags on expanded, fixed, inspector, minimized and bare windows at
three interface scales.

Notecard previews show item descriptions above all three views. Description edits
use inventory metadata mutations or `UpdateTaskInventory` for object contents,
independently of the content draft and its asset upload. Modify permissions
apply even when the content itself cannot be read or edited.

`ui/inventory/markdown.rs` provides each inventory/object notecard's Classic,
Markdown and split Edit views. Classic retains Firestorm's plain proportional
text with embedded inventory. CommonMark is parsed once per source change on
the worker pool and displayed as a selectable, read-only rich text editor.
Edit places the raw source on the left and its live Markdown preview on the
right, with independent scroll areas and a common save footer.
`InventoryPreferences::notecard_view` persists the last explicit tab choice
for inventory and object notes. New document windows inherit it on first
display; existing windows retain their own mode and draft. Old settings
without the preference start in Classic.
`ui/inventory/markdown/formatting.rs` adds the Edit toolbar and syntax help;
formatting transforms the source selection, preserves Unicode and embedded
markers, and records one native undo step per action. The latest
ready preview remains visible while a changed draft is being parsed;
the existing embedded-item renderer keeps attachment actions in every view.
All modes share the original source draft and permission-aware save lifecycle
in `ui/inventory/document.rs`; formatted text never enters the asset encoder.
`ui/inventory/find.rs` is the notecard's find and replace bar (Ctrl+F, the
Search button): the Legacy search / replace floater drawn at the top of the
window. It reuses the script editor's matching and undo step
(`ui/scripts/editing.rs`), hands its matches to the embedded-item editor,
which paints them over the text on the visible rows only, and keeps
embedded-item markers out of every search and replacement.
`ui/inventory/markdown/code.rs` maps fenced LSL tokens back to the exact source
and formatted preview. The document worker uses the script editor's lexer;
drawing resolves the same current skin/custom script colors. Edit reuses
`ui/scripts/indent.rs` and its selection commands, with LSL scopes for comment
shortcuts, automatic indentation and brace matching. Tab stops and multiline
Tab/Shift+Tab work throughout the source; pasted text remains untouched.
Code-block backgrounds use character ranges from the parser and the shaped
text rows: one full-width surface per block, below native text/selection,
including wrapped and empty rows. Inline code retains its glyph highlight.

`ui/texture_library.rs` owns the compact lateral grid and bottom shelf, their
shared folder/search/type state and inventory management shortcut.

`ui/inventory/bulk_permissions.rs` pins selected items/folders, incrementally loads
real descendants and submits permission-only AIS mutations through the normal
inventory operation/progress path. Library, protected, foreign-owned items and
links are excluded. Its controls and type filters are shared with
`build/ui/contents_permissions.rs`.

`ui/inventory/folder_colors.rs` keeps the user's folder icon colors in the
inventory preferences, keyed by folder id and never sent to the grid. On by
default (off hides the menu entry and the tints). A folder's menu holds the
colors in a sub-menu, an entry of the menu layout with content of its own
(`menu_layout::Kind::Panel`, drawn by the caller of
`context_customize::show_with`); its "Custom color…" opens the palette window,
which shares the swatches and the subfolders switch (`Picker`: it acts at
once, and gives back the colors it covered until the menu or the window
closes). The plain tree,
Aurora's rows, sidebar and details card, Move to, the Share list and the
thumbnail picker tint the folder's icon.

`creation_permissions.rs` stores independent creation defaults and resolves them
before asynchronous uploads, including new scripts in object contents. The
inventory's New menu opens `ui/inventory/default_permissions.rs`, which edits
these defaults and the existing import preferences. The import window's Upload
defaults page keeps its rights table and payment setting; both edit the same
saved values.
Creation callbacks in `aurora-net/session/asset_imports.rs` apply group/everyone
masks only to the matching newly created owned item, via UpdateInventoryItem.

`ui/inventory/view.rs` also publishes the main inventory's saved sort into
the UI context each frame. Texture/material trees inherit that sort directly;
independent inventory selectors share an immutable order projection, cached by
inventory roots/generation, sort and language. They reuse the inventory's
comparator and descendant-based folder dates, including support-folder pins
and Library placement. Environment catalogues accept item ranks rather than
owning a separate ordering policy. Local previews use natural name order.
`ui/texture_library/windows.rs` owns independent, resizable texture/material
windows keyed by inventory item. `texture_view.rs` handles fitted, ratio-constrained
or native-pixel images and worker decoding/export. Profile photos share its image
canvas and controls, with a worker-decoded preview for the selected Second life or
First life asset, independently of the small UI thumbnail. `material_editor.rs` owns isolated
PBR drafts, map pickers and save state with the importer's map-row presentation and sphere/cube/Aurora
geometry. Its bounded scroll viewport and measured footer keep wrapped settings
from expanding the floater. PBR preview workers also prepare the four map thumbnails
from their cached sources, so an already resident scene map needs no new GPU upload;
shape and factor changes reuse unchanged map pixels and thumbnails.
`material_variants.rs` draws the editor's Variants card: the family of a material
(its original and the materials linked to it), its selector with small material balls,
new, duplicate, rename and delete. The links stay on this PC, in a file of the account
(`world/inventory/material_variants.rs`, `material_variants.json`), never in the items. It also holds the
library's single variant creation (copy, then asset save when it differs), so closing
the editor does not stop it. A window keeps the floater of the item it first opened
while the selector, a new variant or Save As moves it to another item.
Inventory and library opens share these windows
and the same bounded model cache; reopening an item raises/restores its window
without resetting its camera. Each window survives closing either source panel,
and closes independently. Texture and material windows each persist their own
last manually resized size in library preferences; only new windows inherit it.
Shared floater resize completion events exclude placement, minimization and
screen fitting, and settings save once on release. Unsaved inventory documents
keep their editor/draft.
`ui/widgets/cascade.rs` ports Firestorm's inventory floater registry placement:
same-type instances follow creation order, skipping hidden/minimized anchors,
with a human-requested 32 px right/down offset (twice Firestorm's default) and fitting to the work area. Raising an existing
item preserves its geometry. Inventory and object script editors share one window (below);
textures and materials use separate groups and retain their size preferences.
Notecard, script, animation, sound and gesture groups remember their primary
window's geometry. `ui/inventory/document.rs` creates independent document states
inside the inventory's auxiliary window list (nil root, no tree); they retain
their own drafts, save acknowledgements and close confirmations, and opening
the same item raises/restores it. Resource, notecard and script integration
tests exercise the shared placement with their actual floaters.
`ui/texture_library/catalogue.rs` caches the `#Aurora/Aurora Library` subtree
by inventory generation. Textures, materials, objects, animations, sounds,
notecards, landmarks and scripts are classified by actual asset type, in any
real descendant folder. Links and the bridge's sibling data are excluded.
The eight English default folder names are conventions. Missing defaults are
created only after fetching the parent listing; old library folders move under
the unified root without changing item IDs. A checked type menu combines types
with OR, then folder/search/favorites/recent with AND. Non-surface cards open existing native
players, document editors or landmark profiles.
`previews.rs` assembles bounded, revisioned PBR models on workers
and draws them with the importer's shared GPU preview. `app/texture_library.rs`
routes inventory mutations, library clicks on selected edit faces and
permission-aware world face drops through the
existing build and task-inventory operations. Object cards use inventory thumbnails,
falling back to distinct single/coalesced-object icons, and share the inventory
rez drag path (`app/inventory_drag.rs`), including permission checks and no-copy consumption.
Inventory rows, pickers, properties, embedded items, Marketplace and task contents
share a flags-aware icon selector for single/coalesced objects.
`Settings::texture_library`
persists presentation, favorites and 32 deduplicated recent resources per avatar.
Recent use is recorded for application, rez, contents insertion, document opening,
playback and landmark teleport, rather than texture/material preview or selection. Ctrl+Space and the
customizable toolbar command toggle the current floater. `demo_texture_library.rs`
provides actual synthetic inventory folders, tileable textures and PBR materials offline.
Inventory texture previews retain the real item as drag cargo, sharing that
world-drop path with inventory rows and library swatches. A dedicated handle
in each material preview supplies the same cargo without consuming the
3D scene's orbit gesture.

`ui/inventory/permissions.rs` renders the current owner's C/M/T suffix and,
when the owning window's switch is on, appends the next owner's C/M/T after
an arrow. Inventory/folder windows and build Contents keep independent session
flags. Link rows resolve both masks from the original item; unavailable masks
remain unknown. The shared visibility control never changes permissions.

`ui/inventory/rows.rs` lists the plain inventory tree (Inventory tab and
folder windows) as flat rows, rebuilt only when the inventory, the sort or an
open folder changes, and lays out only the rows in sight; it keeps each
window's open folders (the main window's with the UI layout). Searches,
filters and the other tabs use the flattened result tree of
`ui/inventory/view.rs`, drawn the same way. Aurora's toolbar exposes Collapse
all / Expand all above a separate quick/advanced search row. In the explorer,
these commands affect the folder sidebar; in filtered views they affect only
the result tree. Bulk folding walks every known descendant within the window's
scope, including closed branches, and expansion uses the ordinary lazy fetches.
Unlike LLPanelMainInventory::onCollapseButtonClicked, Aurora retains the query
when collapsing results, so the chosen search remains usable.

`ui/inventory/smart.rs` is the advanced search's rule model (All/Any groups of
negatable rules on any item fact) and its matcher: each rule compiles once per
change to a linear-time `regex` pattern, creator names resolve to a UUID set,
and `view.rs` calls it from the same parallel search pass in place of the
quick-search checks. `ui/inventory/smart_builder.rs` edits the rules in the
Filters floater, `ui/inventory/aurora/smart_bar.rs` shows them as chips in the
Aurora toolbar, and `ui/inventory/smart_store.rs` keeps the account's saved
smart searches, shared by every inventory window and written off the frame
thread. Until the first save to `inventory-smart-searches-v2.json`, it reads
the legacy `inventory-smart-searches.json`. The files are separate so an
older viewer's save cannot discard significant spaces in newer Name rules.
Converted quoted Name rules use quick search's whole-word comparison on the
generated label, including significant spaces; manual Is rules still use
their existing bare-name pattern. The view cache tracks worn tags for
converted rules too.

`ui/inventory/key_order.rs` gives a focused inventory list its keys one at a
time, as Firestorm handles each key in turn (`LLViewerWindow::handleKey`):
when keys come in one frame, the events after the first key (its repeats,
presses with no release between, a held copy, cut or paste's, a run of typed
text, and an Alt key's own text stay with it) wait for the next pass of the
window the list is in, the viewer's or one outside, so a key after Enter acts
in the folder Enter went into and Tab moves the keyboard before or after Enter
as it came. Under a dialog over a window outside (`outside.rs`), what was
held goes to the dialog's next pass whole, nothing cut.

`ui/inventory/keyboard.rs` handles Up/Down and Shift+Up/Down on the focused
inventory list, following `LLFolderView::handleKeyHere`. It uses the current
cached displayed order in both layouts, searches and folder windows; Shift
grows or shrinks sibling selections, skipping open folders' descendants.
Navigation runs before viewport layout so virtualized rows remain in sight.
Its shared clipboard focus survives a discarded sizing pass for one frame,
without reclaiming another field, an outside click, Tab, Escape or a modal.

`ui/inventory/aurora/sidebar.rs` follows the explorer's folder without moving
already visible rows; offscreen folders scroll only to the nearest edge,
with the virtual row pitch matching the actual layout.

`ui/inventory/drag.rs` snapshots the full Ctrl/Shift selection at drag start
and moves it through `world/inventory/actions.rs::move_selection`. A separate
batch payload prevents single-item world, attachment and editor targets from
silently taking only the first item; existing single-item/folder cargo stays
compatible. Rows claim drops before the enclosing inventory surface, including
invalid targets. Validation is cached by cargo, destination, inventory generation
and protection/worn state, then repeated on release. `drag_navigation.rs`
toggles folders after a one-second hover, once per visit, independently of drop
validity. It scrolls the actual inventory viewport (including virtualized search
results) near its top/bottom edges and outside it vertically, with elapsed-time
acceleration and ownership of the last entered inventory window; the scroll stops outside that window, under another one, and upward above its search row (`search_top`). `tab_held_over` opens a tab the cargo rests on (LLTabContainer::handleDragAndDrop), for the inventory's tabs and the build window's. The final drag cursor and selection-count
badge are drawn after all windows. `drag_tests.rs` drives actual Ctrl-selection
and pointer events; `drag_navigation_tests.rs` covers hover latching, scrolling,
hidden sources, filtered lists, window ownership and cancellation.
`drag_demo.rs` provides offline move/hover/rejection/scroll/fold scenarios.

`ui/toolbar.rs` owns the four edge toolbars, drawer membership, context menus
and drag/drop commits; a command has at most one placement across all containers.
`toolbar/catalogue.rs` lists the Legacy Viewer's toybox commands and Aurora's
own, with whether Aurora runs them; `toolbar/editor.rs` is the resizable
"Customize interface" catalogue and interface editing window. `Settings::toolbar`
stores the root button lists, drawer contents, styles and lock, shared by all accounts at the
human's request; a style left unset follows the default of the look in use.
The first account entering the world after the update supplies its former
per-account layout; an existing shared layout always wins. Legacy layouts
survive pre-login saves until migration. Without an override the skin's live
bottom layout remains authoritative. Edits save only on release or an
explicit action, and an empty override stays empty. The empty Aurora dock
is drawn during an unlocked drag or the entire visual editing session, extending
LLToolBarView::draw; nearby chat retains its independent island (#1631).
`ui/bars/side.rs` draws
the left and right toolbars (glass islands with the islands, full-height
panels with Legacy bars) and the windows' room beside them;
`ui/bars/sizing.rs` lays out a toolbar's buttons by mode and layout style on
one row, cutting labels before buttons narrow.
`ui/balance_gains.rs` shows the balance's changes, for both bar styles: rows
under the number (L$ received in green, spent in red, each with its own
switch), which leave one at a time, then its count-up; it asks for frames
only while something moves, and the time is an argument, so the tests need
no clock.

`world/bridge.rs` owns the Aurora attachment factory and confirmed position-lock state. It creates `#Aurora/Aurora Bridge` under the inventory root, migrates the first version's existing object/strokes into that subfolder, copies the library rock only when needed, attaches it at Center 2, installs the bundled `world/bridge/bridge.lsl` in Mono, and saves the modified object by detach/reattach. Compilation first waits for a hello from the running script; the detach then waits five seconds after the attachment disappears, as FSLSLBridgeReAttachTimer does. No inventory asset UUID change is required; the simulator does not guarantee such a receipt. Missing startup replies query the actual script-running state and start a stopped script once. A ready bridge whose requests get no HTTP reply is watched too: after 10 s the viewer queries the script-running state, and a stopped script (a run-time error such as Stack-Heap Collision) or 90 s of silence reinstalls it through the Repair path, at most three times in ten minutes. The bridge object holds two scripts: the movement controller `bridge.lsl` and `query.lsl`, which serves the read-only radar heights and script/object information with its own HTTP-in URL and token, announced by `<auroraBridgeQuery>` in answer to the same discovery probe. Mono gives each script 64 KB and the controller has little to spare, so a query can no longer halt Movelock; the controller's status reports its lowest free memory for the log. Older bridges get only the missing script. The query service is reinstalled only when the simulator reports it stopped, never by silence alone, and reaching the reinstall limit for it leaves the controller working. A region change keeps an installed bridge: the scripts only renew their HTTP-in URLs, so the viewer waits for the new hello in Handshake (probe and running check) and reinstalls only after 30 s without one. Only a hello that renewed a live endpoint is replayed across a region change, never the one that made the bridge ready in the old region. A controller 404 (the scripts never answer 404 themselves, except query.lsl's "unavailable" for a missing object) means a dead URL and triggers the same wait instead of an error. Discovery uses owner-filtered, object-addressed requests on a negative channel, transported through ScriptDialogReply as in the Legacy Viewer. LSL replies only to a bounded viewer probe, avoiding unsolicited announcement loops; private startup/permission/URL status and localized timeout stages remain separate. The stable object/script name `#Aurora Bridge v1.0` permits in-place upgrades; the handshake version is 1.21. Copy callbacks, task inventory and compilation acknowledgements gate every transition. Script initialization is idempotent across repeated state_entry/attach calls; on_rez clears startup flags without resetting the script, preserving the queued attach event; readiness requires both the URL and the actual TAKE_CONTROLS grant, avoiding stale permission events. A handshake is accepted only from the exact worn object in the current region, with the expected folder/version and a valid simulator HTTPS URL. The URL allowlist includes current secondlife.io simulators as well as the legacy domains, and an optional trailing slash on the base capability. Bridge HTTPS uses the same public/Linden CA trust and simulator-hostname policy as the capability client, with certificate-chain verification and no redirects. Response rejection reasons (format/version/folder/endpoint/token) remain separate from script-startup and permission status; diagnostic logs never contain private payloads. Endpoint credentials are transient and redacted. `aurora-net/src/bridge.rs` correlates authenticated background requests. Motion updates coalesce; urgent release/lock changes supersede delayed requests with a higher sequence. Movelock activation is latched in LSL until explicitly disabled; it has no viewer keepalive or lease. The anchor then costs nothing, as Firestorm's movelockMe: the sled target is set at acquisition and re-asserted only inside a bounded settle window, then persists, including across simulator URL renewal, and no timer runs while it holds. A short settle tick reports the confirmed hold to the viewer after each acquisition, then stops; a timer runs only while a motion mode motors (20 Hz for run and passage, 10 Hz for the others), while an unpaired bridge waits for its viewer, or while a URL retry is due. Only LSL control events release/reanchor it; viewer motion hints, physical drift and network replies do not decide the hold. A sit or stand is the one state the script cannot observe without polling, so the viewer's command carries the transition and the script re-reads AGENT_SITTING (v1.45). The toolbar, menu, switch and indicator follow the saved user selection; provisioning/errors remain separate diagnostics. Region/sitting/movement changes do not change that selection; legacy automatic region-off settings are ignored. Movelock always passes native movement through. Simulator control events release the scripted hold immediately and capture a new anchor on release; neither keyboard masks nor the obsolete hard-lock preference can block movement. No dedicated Movelock toggle sound is emitted. Sitting pauses; region changes release the anchor. Explicit inventory/outfit detachment releases Movelock and pauses bridge recovery for the current session, including across regions, until the user enables Movelock, wears the bridge or chooses Repair; the factory save is exempt. Unexpected attachment loss still uses normal recovery. `Settings::bridge`, `app/bridge.rs` and `ui/movelock.rs` provide per-avatar settings, Ctrl+Alt+P, toolbar/menu and status. The offline demo exercises lifecycle only, without running simulator physics.

`movement.rs` owns waterline hysteresis, surface/diving states, motor settings and steep-obstacle exit rules. `app/movement.rs` samples Linden water/terrain and reachable obstacle clearance at most five times a second. Native swim up/down flags are held back until the matching swimming mode is acknowledged, then delivered to the script control capture so a voluntary dive can release Movelock without an HTTP input relay. Fast-up stays suppressed. Capture forwarding expires one second after the acknowledged command was sent, before the script motor watchdog; delayed replies and control-status chat cannot extend it. Short exit climbs do not permit vertical forwarding. The script keeps capture armed while Movelock holds and suspends only its motion motor, preventing two motors from adding acceleration. Motor scheduling is adapted from the maintainer-supplied legacy movement scripts: the viewer sends mode, speed and avatar height; LSL derives normalized direction from current simulator controls and camera rotation (llGetCameraRot with PERMISSION_TRACK_CAMERA requested together with TAKE_CONTROLS), as the supplied controller does. Run/swim/ordinary flight retain only horizontal camera heading; mouselook flight also retains camera pitch. Missing tracking permission falls back to owner rotation without blocking Movelock readiness. A near-vertical camera falls back to avatar heading for horizontal steering; native shore/passage probes use the same policy. The ordinary AgentUpdate camera axes already feed the simulator; no HTTP orientation relay or camera-control permission is needed. Run/flight keep native controls. Running stops MoveToTarget and uses a bounded horizontal continuous-force regulator: llSetForce with llGetMassMKS, the continuous-force mechanism and avatar force scale used in the Legacy Viewer bridge control() for flight assist. Protocol 1.12 restores this authority after the v1.11 legacy-mass substitution also reduced the force cap and slew by 100. The current script controls/camera/velocity drive it locally; no delayed viewer thrust vectors are used. A proportional term plus bounded compensation for native braking maintains the requested speed, preserving that compensation at the target to avoid a repeated speed sawtooth. Stalls and sharp turns reset compensation, and faster forward motion unwinds it; no reverse braking force is applied. The run controller ramps the target up by at most 4 m/s per second and upward thrust by 20 MKS mass-normalized units per second, caps that request at 400 units and requests a 50 ms timer while running. The delivered-force limit bounds integral growth; lower targets, overspeed and release can cut thrust immediately. A distinct ramping state avoids reporting the final target as reached during acceleration. These are controller bounds, not a claim about actual Havok acceleration. Native collisions and gravity remain in charge; there is no altitude target or look-ahead ray veto. Key release, vertical controls, airborne/marked vertical motion and Movelock clear the persistent force before tick throttling; mode switch, sitting, watchdog, region change, detach and release clear it too. The feedback introduced in protocol 1.10 appends bounded motor mode/run state, measured horizontal speed/target in cm/s and a cumulative thrust count to private acknowledgements. The native options show recent actual script feedback separately from user activation; it expires conservatively after two seconds without a matched HTTP acknowledgement. Protocol 1.12 additionally reports bounded requested force per MKS mass, the gradual target and a cumulative controller-reset count; the options expose requested thrust as a percentage of its limit and report saturation separately. Normal releases, sharp turns and safety stops all count as resets; none changes user activation. These fields diagnose authority/reset problems and do not measure physical acceleration. No credentials or identifiers enter that feedback. Flight retains short MoveToTarget goals with a 0.2-second timescale and one idle hover anchor. Swimming captures native translation, does not enable native flight, bounds/decays entry inertia, keeps a height-aware surface target or an anchored underwater depth, and caps targets below water. Probes/steering are throttled; zero-length idle corrections keep their anchor without a ray. A 1.5-second watchdog releases stale enhanced movement; Movelock itself remains autonomous. Motor payloads carry settings and one-shot passage ids, never movement hints for Movelock. A stalled, settled surface swimmer can climb briefly (350 ms, at most 2.5 m/s), then restores its previous flight state; underwater walls and tall obstructions do not cause automatic exits. Running, flying and swimming have independent persisted switches, all off initially, with no global activation. The toolbar active state is their logical OR even when the options are closed or bridge provisioning is pending. Migration consumes the old global flag: globally disabled accounts keep all features off, while enabled accounts retain individual choices. Running uses a factor from x1 to x5, default x1: native running receives no target at x1 and walking is unchanged. Higher factors multiply the documented 5.13 m/s level-terrain run speed, never measured velocity, and a faster forward speed unwinds the run compensation without a reverse braking force. Legacy default run speeds become x1; custom boosts migrate to bounded factors. Measured simulator speed remains visible. A surface flotation offset from -0.50 to +0.50 m (1 cm steps, default zero) adjusts the surface target, dive hysteresis and underwater ceiling. Disabling swimming immediately cancels any exit pulse, stops swim animations and releases the swim motor. Mode 1 carries its run factor in parameter 0; modes 3/6 carry the flotation offset in parameter 2, while mode 4 retains its bounded climb speed. Flight uses a factor from x1 to x5, default x1, against native directional speeds (16 m/s, 22.87 m/s downward). Former 10/25 m/s defaults become x1; custom boosts migrate to bounded factors. `movement/strokes.rs` preloads six maintainer-contributed QAvimator BVHs from `assets/animations/swimming/` on a worker, strips root translations and closes loops. These clips remain available for explicit local/offline previews; normal swimming requires the selected AO inventory assets, and their private preview IDs never enter network animation commands. The former bundled-pack uploader and automatic discovery/seeding are removed. Swimming uses explicit per-set AO inventory links and native `AgentAnimation` so other viewers see the selected assets; no private bundled fallback is broadcast. `movement/run.rs` supplies a bounded enhanced-run pose guard using the avatar contact plane (including elevated platforms), raw airborne/jump signals, vertical velocity and recent support: at most 250 ms / 0.35 m of contact loss, with immediate release for deliberate jumps, marked falls, suspension, sitting, flight or disabled enhancement. `ao/runtime.rs` selects the configured Running state with a continuous signal during that grace and preserves transient landing completion. Without an available Aurora AO running clip, it owns/broadcasts the standard run through AgentAnimation, reasserting on a new fall signal or a missing owned animation at a bounded rate handing it back to ordinary running without flicker and clearing stock-run ownership on release so later native runs are never hidden as stale echoes. The authoritative raw signals and unrelated foreign animations remain intact; scripted third-party AO replacements can still outrank the stock fallback. No LSL animation override or extra permission is installed. Swimming defaults to 5 m/s; migration updates only the previous 2 m/s default and preserves custom speeds. Ctrl plus the configured jump key (PageUp or E by default) passes only through an object the agent owns or may modify (its root's update flags), or where the agent may build both where it stands and where it would come out (`movement/passage.rs::rights`, `world/land.rs::agent_can_build`); unknown data refuses and the parcel is asked for, so a later press can pass. It uses conservative avatar-sized bounds to select a free target beyond a nearby obstacle, then submits a physical passage displacement of at most 8 m. There is no teleport or client position overwrite. The viewer allows 1.5 s for delivery/completion; the LSL pulse stops at its target or after 1.2 s. A per-passage action id prevents repeated POSTs from advancing/restarting a completed goal. Sitting, suspension and Movelock cancel/prevent a pulse. It skips the normal boost ray, as the supplied cross-wall option did; impassable simulator collisions can still stop it.


`scene/auto_hover.rs` estimates ground contact after body attachments change. It snapshots the shaped rest skeleton and attachment geometry, decodes high-LOD meshes and blends only vertices selected by nonzero foot weights on the background pool. On dense rigged faces it visits each indexed vertex once in first-use order with up to 64 KiB of temporary marks per face. HUDs without avatar foot skin are excluded; stale estimates are discarded after further outfit changes. The Hover Height floater exposes the saved automatic option (off by default; existing saved choices are preserved), using the existing per-account height persistence and AgentPreferences write queue.
`demo_auto_hover.rs` supplies rigid foot linksets and a rigged shoe asset for the `AURORA_DEMO_HOVER_HEIGHT=auto-*` scenarios.
The scene compares a lightweight signature every frame; it does not continuously decode or scan vertices. Body-attachment/asset changes and the shaped rest skeleton invalidate the cached estimate after 200 ms of settling. Flight, seating, ordinary motion, animation, streamed physical size and contact-plane changes do not. Calibration waits for a known mesh's geometry and declared skin metadata, retaining the last height for unavailable assets. The hover floater separates manual, automatic and common controls through shared Aurora dividers; automatic Lower/Reset/Raise changes only the saved offset, keeps auto active and immediately applies the cached estimate.
`AURORA_TEST_NEUTRAL_POSE=1` adds a process-only Hover Height diagnostic, initially off so test launches keep normal animations. When enabled manually, `Scene::update_poses` still evaluates live motions but replaces only our rendered palette with auto hover's shaped neutral skeleton. Attachment anchors use that same palette; switching off restores the current animated pose without changing server signals.
Avatar full/terse updates retain the simulator foot plane in `world/objects.rs` for movement. Automatic hover does not read it: the human-requested calibration uses the anatomical standing reference in an empty world, independent of any terrain, platform, world position, contact availability or movement state. The saved `auto_hover_offset` is added to each raw estimate before the final hover limits; its slider reuses the cached estimate for live previews and commits the height/settings on release. The floater shows height controls, automatic adjustment, its fixed offset and camera preference, with the optional neutral-pose test switch.
Calibration reconstructs the standing physical box in an empty world. Its SL height is `clamp(shape_body_height + shape_hover, 1.1, 2.45) + 0.2`: the shape body height precedes mesh overrides, and the extra 0.2 m is the standing physical bounding-box padding documented by [llGetAgentSize](https://wiki.secondlife.com/wiki/LlGetAgentSize). OpenSim uses the shape body height without SL hover/padding, matching the Legacy Viewer's AgentSetAppearance branch. `AvatarSkeleton` retains shape body height/hover and `neutral_root_height`, the actual neutral pelvis minus the standing rendered root correction (`hover + pelvis_fixup - height/2 + pelvis_to_foot`). Subtracting the physical half-height gives the box bottom in neutral skeleton space. This reference follows arbitrary mesh pelvis translations just like the measured vertices; it never reads seated/standing streamed size, contact or the current animated palette.
Foot-influenced rigged vertices count at every attachment point; the regression iterates all points declared by the library, including HUD points. An ordinary HUD without avatar foot skin cannot invalidate calibration. Rigid geometry counts under the knee/ankle/foot chains, including lower-leg attachment offsets and linked children. If no rigged foot geometry replaces the system feet, their morphed and skinned lower-body vertices also enter the minimum. The raw hover is physical-box bottom minus the lowest selected neutral vertex. Numeric `auto hover standing model`, `auto hover estimate`, `auto hover rigid surface` and `auto hover height` logs expose the box, root reference, lowest point, rigid size/transform, raw result, offset and bounded height without identifiers. Decoding, system morphing, skinning and vertex scans remain background jobs. A rigged surface whose lowest foot-weighted point is above the knee of its own limb (`leg_limb`, hind limbs included) is skipped and does not drop the system feet; over a hidden system lower body (read from the worn bake, never the editor's preview), a rigid lower-leg piece counts only if it reaches its own limb's ankle, and with no sole left the estimate keeps the last published height (`AutoHover::published`). Our own estimate is held while `World::outfit_restoring()`: measured for foot placement but not published until `OutfitRestore::attachments_worn`, then published once; 90 s to start, 300 s once started; `Scene::forget_login` resets it at logout.

`settings/hover_height.rs` binds automatic hover ON/OFF, its offset, camera
following and foot grounding options to the logged-in avatar UUID in
`Settings::hover_height_accounts`. Login restores the account before world
updates; every settings save snapshots the active account. Former shared
options migrate once to the first account, including across pre-login saves;
other new accounts use defaults. Reset keeps other accounts' options.
Standing and both sitting heights remain in each account's `hover_height.json`.
The account's Hover Height window remains accessible while region support is
unavailable, so its automatic and camera options are still editable. Manual
height editing follows the region's feature; only server writes additionally
wait for AgentPreferences, as in LLFloaterHoverHeight::updateEditEnabled and
LLVOAvatarSelf::sendHoverHeight. This is a
deliberate UI difference from the Legacy Viewer's disabled menu entry.
A height is written once the region has confirmed the arrival
(AgentMovementComplete), and only when it differs from the last one a region
accepted, as LLVOAvatarSelf::setHoverOffset: a region change with an unchanged
height sends nothing, the simulator hands it to the next region.
`aurora-net/src/caps.rs::simulator_features` retries failed, timed-out or
malformed feature GETs with bounded backoff, following
LLViewerRegionImpl::requestSimulatorFeatureCoro's 30-attempt limit. Each
simulator owns its request task and aborts it on seed replacement or logout.

`ui/hover_height.rs` exposes the avatar's -3..3 m hover adjustment and the
account's camera preference. `world/hover_height.rs` owns local preview, the
committed value, ordered background persistence in the account's
`hover_height.json`, and one outstanding server write at a time. The app
resends after region changes only when SimulatorFeatures and AgentPreferences
allow it. `NetCommand::SetHoverHeight` posts one finite `hover_height` real;
its correlated result supports retry without letting an old reply overwrite
a newer edit. The skeleton caches only the shape offset; scene transforms
add the current hover height independently of pose updates. Camera roots
start from the unshifted object position and add hover only when enabled,
avoiding a one-frame mismatch and floating-point cancellation while dragging.
`app/hover_height.rs` drives the lifecycle and the offline scenario.
`world/flying_at_exit.rs` keeps, in the account's `flying_at_exit.json`,
whether the last session ended flying; the app writes it at logout and sets
the agent flying from it at login.

Avatar name tag height is evaluated with each avatar's skeleton in
`scene/anim.rs`: shape and mesh joint offsets, plus the upper translation
envelope of each animation track (cached by `BoundAnim` when loaded).
The neutral upright height ignores animated rotations and sample-to-sample
bobbing. `Scene::name_tag_anchor` keeps it above the root with 0.2 m clearance;
both drawing (`ui/hud.rs`) and click depth (`App::pick_name_tag`) use that anchor.
This deliberately differs from Firestorm's posed-head tracking, at the
human's request (#261). An animation change may change the height envelope.

Gesture playback preloads use the shared fetcher's highest urgent rank, including re-ranking an already queued sound or animation; no extra connections are created. A cache miss is distinct from a failed load. Each playback waits for its preload batch once, then its timers and simulator-animation tracking continue independently of later retries or sound eviction (#2931).

Gestures: `aurora-assets/src/gesture.rs` reads/writes the bounded Legacy Viewer v2 newline format. `gestures.rs` owns active definitions and a nonblocking playback state machine; `gestures/keys.rs` and `windows.rs` map SL key/mask and Windows virtual-key values and `builtins.rs` lists the Legacy Viewer's 69 stock animations. `gestures/voice_level.rs` cuts our voice level into the Second Life viewer's three gesticulation steps; `app/gestures.rs` plays the `/voicelevel1..3` trigger when the step changes (#3476). `app/gestures.rs` correlates loads/saves, restores login/COF gestures, preloads motion/sound assets and routes effects to the existing avatar/audio/chat systems. `ui/gestures.rs` and `ui/gestures/editor.rs` provide the Ctrl+G manager and independent draft editors through shared Aurora floaters. `ui/chat/completion.rs` selects inline trigger suffixes in both local-chat inputs, using the active manager's case-insensitive exact/common-prefix matching; `ui/chat/suggest.rs` lists the matching triggers under it (`Manager::matching`). Inventory links resolve to original items; activation labels are mirrored in `World::active_gestures`. Per-account enable/filter preferences live in settings; active gestures persist through the server. `aurora-net/src/session/gestures.rs` loads and parses on network/workers and sends the Legacy Viewer activation/sound messages; uploads use UpdateGestureAgentInventory and inventory read-back.

`shape_editor/` owns the worn shape draft. `catalog.rs` lists the 82 tweakable
shape controls from the shipped `avatar_lad.xml`, including edit groups, order,
sex filters, ranges and hint cameras; its test checks the catalogue against the
XML. `aurora-assets/wearable.rs` parses the bounded LLWearable format and retains
permissions, sale, textures and unknown sections when parameters are changed.
`ui/shape.rs` uses Aurora's Floater, tabs, surfaces and modals, with visible-row
virtualisation and a bottom-anchored Save As / Cancel / Save footer. The footer
measures pending/status labels before the list receives the remaining height,
so asynchronous saves and wrapped errors never enlarge the floater. `app/shape_editor.rs`
opens it from Appearance, the self-avatar/attachment menu or the worn shape's
inventory menu, restores the camera
on closing and provides `AURORA_DEMO_SHAPE`.
`shape_editor/xml_import.rs` reads an appearance XML (`linden_genepool` 1.0) on
a worker after its native dialog and sets the weights the edited wearable carries
(`ShapeParams::wearable_range`) in the shape, physics or layer draft; the three
editors share its Import button through `ui/shape.rs::name_row`.
`shape_editor/xml_export.rs` writes the draft back to that format (every
parameter of the wearable's type, `ShapeParams::wearable_params`, no id) after
the native save dialog, on a worker; its Export button, next to Import, needs
modify rights (`actions::appearance_xml_export_allowed`). Our avatar's
right-click Appearance › Export my appearance XML… runs the whole-avatar
export of the Appearance window's gear menu (`world::appearance_xml`).
`shape_editor/camera.rs` frames the posed skeleton by category (whole body,
head, torso or legs), using the existing camera transition.

The draft overrides only our avatar's visual parameter view in `World`; incoming
appearances stay authoritative underneath and Cancel restores the newest one.
`shape_editor/preview.rs` shares compressed texture/mesh sources and the frozen
local pose, decodes textures and mesh geometry on workers, applies the
shape and joint overrides independently for visible minimum/maximum hints, then
uses the ordinary `aurora-render/preview.rs` GPU pass without a readback. At most
one snapshot and one hint batch are pending; stale replies are discarded and
offscreen hint models are released. BOM visibility shares the world's system-part
mask, with all bake slots mapped for the mesh faces. Static meshes follow their
attachment joint and local parent chain. Content signatures exclude animation
cycles and sort attachment identities; active snapshot/model keys remain separate
from pending ones, so refreshes replace ready images without a loading flash.
Decoded geometry is shared across texture updates; temporarily missing source
bytes retain the same asset's ready geometry/pixels.
Texture sources include progressive JPEG2000, the record of the disk cache
alone and procedural demo pixels, with small decodes on workers and no frame-thread disk access.
Reserved blank/transparent textures carry the world's exact one-pixel values
without requiring a cached asset. Progressive JPEG2000 hints respect the level
already decoded by the streamer. The preview pass draws opaque/masked parts
before blended layers, whose pipeline does not write depth over the skin.
`shape_editor/material.rs` resolves texture entries, legacy normal/alpha settings,
PBR materials and face overrides, with BOM redirection and per-map UV transforms.
Dragging updates the live avatar immediately; hints coalesce after release and
180 ms without edits, and obsolete workers stop before the next comparison.
Each slider's own endpoints ignore its current value. Immutable rigged vertices
and indices are shared across models; the render preview cache also shares their
GPU buffers and textures, releasing unused assets through weak owners.
`shape_editor/demo.rs` builds rigged/static mesh-head fixtures on workers
through the ordinary asset codec, including PBR and continuous-slider scenarios.
The category row consumes discrete wheel events once per frame and accumulates
trackpad deltas. Hint visibility and height units are saved
in Settings. The main scene continues to use its normal shape/morph streaming.

`aurora-net/session/wearable_save.rs` checks shape ownership and Modify/Copy,
uploads the wearable through the existing AssetUpload/Xfer path with its inventory
asset type (bodypart 13 or clothing 5), preserves item
permissions for Save As through CopyInventoryItem, patches only the transaction
`hash_id` through AIS and reads the resulting asset back before acknowledging
success. Non-modifiable shapes can be copied only unchanged. Requests and replies
are scoped by request/item/asset identities; failed saves retain the draft. A
confirmed save uses the existing outfit/COF path to request server appearance.
The same path saves a physics layer (clothing, wearable type 15).

`physics_editor.rs` owns the worn physics layer's draft: the 33 tweakable
physics parameters of `avatar_lad.xml` in the seven tabs of the Legacy Viewer's
panel (breasts bounce / cleavage / sway, belly bounce, butt bounce / sway,
advanced), hidden by sex as there, checked against the XML by a test. Its
weights are previewed through the same `World` visual-parameter view as the
shape draft, so `scene/body_physics.rs` bounces the body with them at once.
"New physics" (outfit gallery) creates a default layer in the Clothing folder,
wears it and opens the editor once the outfit wears it. `ui/physics.rs` is
its floater (single-expansion accordion, 0–100 sliders, the shape editor's
footer and dialogs); `app/physics_editor.rs` opens it from the worn layer's
menus, keeps one appearance editor open at a time and provides
`AURORA_DEMO_PHYSICS_EDIT`.

Account login: `login_accounts.rs` keeps the per-grid catalogue, each account's start location, remember preferences and last-place image reference without secrets, and merges changes under an OS file lock. `login_favorites.rs` keeps each remembered account's favourite landmarks (item, name, region, position) and its "Show my favorite landmarks at login" choice in `stored_favorites.json`, written by its own thread under an OS file lock; `app/login_favorites.rs` compares the session's Favorites folder with it once a second and at the end of the session, asking the landmarks and the map only for favourites not stored yet, and the login screen's start menus list the selected account's favourites after Last, Home and Region (a choice serves one login, never saved). `credentials.rs` stores password hashes and MFA authorizations in separate OS credential entries per grid/user; MFA expires after 30 days and is saved only when requested. The SOCKS 5 proxy's user name and password have their own entry ("Aurora Viewer Proxy", the Legacy Viewer's "SOCKS5" credential), read once at startup by `proxy.rs`, which installs the rule of `aurora-proxy` before the first connection (the crash helper too); Preferences › Network and cache › Proxy is `ui/options/pages/proxy.rs`. `atomic_file.rs` publishes complete files through a unique temporary per write; the user's files (`write`) are flushed to the disk before the rename, so a hard reset of the PC leaves the old or the new file, never an empty one (#1809). `save_retry.rs` keeps a save whose write was refused (a file held by another program, a folder that refuses writes, a full disk): the change stays owed, is tried again after 5 s then twice as long each time up to 300 s, and once more when the viewer closes; it gives the files written by a thread of their own a `Retrying` worker or the `write_latest` loop, and the files written by the frame or a caller `OwedFiles`, whose owed bytes a read sees until they reach the disk. The account catalogue keeps its refused edits and replays them, in order, on the latest file under its lock. `login_wait.rs` keeps, per account, the last session this PC saw (its id, its last sign of life every 15 s, written off the frame thread, its end) in `last_sessions.json`, under an OS file lock: a login to an account whose session ended a moment ago, or was never seen ending (a crash), waits on the login screen with a countdown before it is sent (#956), and the login server is told of a session that did not end cleanly (`last_exec_event`, `last_exec_session_id`, as the Legacy Viewer's exec marker); a "presence" refusal is tried again after a minute. `app/relogin.rs` drives it from the login screen and the session's events. `app/login_cancel.rs` is the Cancel of a login under way (#5035): the ✕ beside the login progress stops the wait for the proxy and the login server through `NetClient::cancel_login` (`aurora-net/src/login_cancel.rs`: the app and the network side number the logins in the same order, a cancel covers the logins sent before it, and the session's waits select on its `Notify`), an answer that crosses it is logged out at once, and the form stays busy until the network side says the session is over. `app/login_start.rs` turns the start place into the login's `uri:` start: a SLURL given from outside, or the region field read with `slurl::parse` like the Legacy Viewer's location combo (a pasted SLURL, `Region/x/y/z` or a bare name). `machine_id.rs` computes the login's `mac` and `id0` once at startup, on its own thread, the way the official viewer does (llHashedUniqueID / LLMachineID: the folded motherboard UUID or Windows serial read through WMI, else the network adapter; generateSerialNumber: the C: volume serial, or the longest /dev/disk/by-uuid name on Linux; on macOS the platform serial number read through IOKit, folded for `mac` and hashed for `id0`, else the first Ethernet address), and only their md5 hashes leave it. The login sky is `ui/aurora_bg.rs`; `ui/aurora_bg/snow.rs` makes it snow in December (three depths of flakes around its ridgelines, a frosting on the crests, blurred through the cards' glass), every flake a pure function of its index and the time, off with Reduce animations. `ui/login/carousel.rs` presents account cards with their own grid/start selectors, keyboard selection and the separate Add button. `ui/login/cover.rs` draws a card's cover: the last place's picture (the card's gradient before a first visit) from edge to edge, cropped without stretching and faded into the glass by its vertices, with the profile picture, the name and the place standing on it, as much room above them as below. `ui/login/credentials_form.rs` shares the full first-account/Add form and the compact password/MFA prompt for existing profiles; registration happens after successful login. `ui/login/manager.rs` provides searchable portrait rows, saved account ordering and account-scoped credential removal, with confirmation keyed by identity. `ui/login/manager_drag.rs` tracks row gestures, insertion targets, a floating identity preview, Escape cancellation and edge scrolling; order changes happen once on release. Reordering moves identities in the latest lock-protected catalogue without replacing profile metadata or touching credentials. Login dialogs use `widgets::Modal::login_surface`: the existing GPU modal backdrop blurs the sky and lower account cards, with the login cards’ lighter tint inside the theme’s frame. Ordinary world modals retain their scene-glass markers; opaque skins skip the login blur. The floating drag preview shares `aurora_bg::frosted_pane` with login cards. `ui/login/derez.rs` prepares fragments on a background worker and batches them by GPU texture. `login_places.rs` resizes scene captures off the frame thread, publishes unique images atomically and loads bounded thumbnails; metadata updates only the matching grid/user/agent. Portraits and scene images (at most 512 pixels wide) live in each account's own folder. Place capture piggybacks on the existing scene capture at logout/quit, without interface overlays or a recurring readback.

`ui/login/layout.rs` caps central cards at three and large-window growth at 22%, reserving neighbour previews and the right information column. `ui/login/chrome.rs` shares between the account and legacy login screens the news beside the cards (`news_feed` of `ui/login.rs`: a light list on the sky, its "All news" opening the news dialog), that dialog, and the footer: the community links on the left; the version, its update state, Check for updates and Quit on the right, on one row when there is room, the version above the buttons otherwise; it also draws the top left column of warning cards (`driver_notice::column`): `ui/login/safe_graphics_notice.rs`, the safe graphics offered after the GPU stopped answering and the way back from them (`app/safe_graphics.rs`), `ui/login/photo_quality_notice.rs`, the photo quality switched off after a session crashed with it on (`App::photo_quality_at_start` in `app/snapshot.rs`, the `photo-quality-crash` mark of `crash/mod.rs`), `ui/login/vr_start_notice.rs`, a start without VR after the last one ended while the VR runtime opened the graphics card (`app/vr_start.rs`, the `vr-start-crash` mark of `crash/mod.rs`), `ui/login/software_notice.rs`, first, when a software renderer draws in place of a graphics card (`aurora_render::adapter_choice::software`; its words also go under Preferences › Graphics › Graphics card), then `ui/login/driver_notice.rs`, the out of date graphics driver card (`gpu_driver.rs` decides, `app/driver_check.rs` runs the check when the renderer starts and logs it).

`ui/login/motion.rs` owns card/side dragging, circular browsing and a short velocity-projected snap. A click-and-drag response below the card children waits for egui's movement threshold, preserving simple click-to-connect and text-field drag selection. The carousel renders clipped neighbouring cards while moving; pointer deltas are consumed once across egui sizing passes. Above three profiles, browsing highlights the nearest central card and updates the selected identity only after settling; saved credentials and per-account metadata remain intact. Keyboard/button/wheel navigation centres the selected card immediately, using an odd number of full cards. Three or fewer profiles keep a fixed row and retain their positions when selected. Discrete wheel events across the whole browse rectangle are consumed once before vertical scrolling; hover animates the shared surface border and glow without changing geometry or cursors. Drag releases cannot initiate login, and child selectors/buttons retain pointer priority.

When accounts exceed the central capacity, neighbours remain visible at reduced opacity. `ui/login/fade.rs` reuses their tessellated meshes, clips triangles at the fade boundaries using the same UV-preserving geometry as derez, and lets the GPU interpolate transparency into the sky. Central cards keep their original shapes without extra tessellation. Motion projects release velocity over 0.14 seconds, coasts up to two additional card strides and settles more gradually.

The derez transition emits one login request after 0.1 seconds while centering the chosen card in 0.62 seconds and finishing fragments by 0.7 seconds. Its action-area snapshot anchors live server progress, preserving the Aurora background until authentication returns. Fragment preparation never delays the connection request. Login success/failure clears this presentation before region loading or a credential challenge; first/Add forms display the same progress helper and disable editing while pending.

`ui/scripts/live_diagnostics.rs` runs conservative local LSL checks on a
per-document worker, separate from server compiler diagnostics; its built-in
signatures come from the region-aware catalogue. Directives defer checks to
the compiler. The Problems tab lists findings and jumps to their source;
the editor underlines affected lines.

`ui/scripts/indent.rs` handles the tab stops for Tab and Backspace
(four columns in the shared editors, the script editor's own tab-size
setting in scripts) and keeps the indentation on Enter in both editors, with
egui's native cursor and undo history. `ui/scripts/graphemes.rs` makes the
cursor of both editors move and delete by whole characters (an emoji with
its selectors and joiners), like Alchemy's LLTextEditor, without holding
any key, in a text shown read-only too. Pasting stays exact.
`ui/scripts/completion.rs` holds the script editor's completion list (the
catalogue in use, the names that hold at the caret, the script's own words
and the snippets), snippet fills, and the pure helpers behind its reading
aids (indent levels, changed lines, zoom steps); the same scans also back
the hover popover's own-name declarations and go-to-definition. `view.rs`
paints the popup and the aids and owns the status bar's zoom, wrap and
minimap controls. `ui/scripts/experiences.rs` tracks the
association and the choices available in object scripts;
`aurora-net/src/scripts/experiences.rs` loads GetMetadata /
GetCreatorExperiences / GetExperienceInfo in the background. The chosen
association is part of the document and of the saved snapshot: saving no
longer needs to read the metadata again.

Typing `}` aligns its indentation with the matching `{`, outside strings,
comments and directives. `ui/scripts/colors.rs` shows swatches next to
numeric vectors between 0 and 1 inclusive, detected and cached by
`syntax.rs`. The shared colour picker keeps a window identifier of its own
for each document and shares the palette preferences with building. The
preview is local, Cancel restores the original bytes and OK forms a single
action in the native history. Typing in the source and saving wait for the
colour picker to close; an external change closes the session without
overwriting the new text.

`ui/scripts/editing.rs` groups the transformations on the selected lines and
the comment toggles, with a single Undo / Redo step and the direction of the
selection preserved. Keyboard commands that arrive after native typing or a
native cursor move wait for the cursor actually computed by egui.
`ui/scripts/folding.rs` tracks the pairs of braces outside comments /
strings, remaps the folds after edits and reduces to zero the height of the
hidden lines in the layout. The text and its indices stay complete; the copy,
save, compile and undo actions use no projection. Navigating / searching to a
hidden character reopens its block.

`ui/scripts/syntax.rs` colours the LSL source of both editors, also when
read-only. The catalogue of native names (secondlife/lsl-definitions) is
embedded in `assets/lsl/keywords.json` (signatures and help, from the
viewers' former in-tree `keywords_lsl_default.xml`, in
`assets/lsl/reference.json`);
`lsl_keywords.rs` holds the catalogue in use, the embedded one or the one the
agent's region names (SimulatorFeatures' LSLSyntaxId, followed by
`world/lsl_syntax.rs`, fetched and cached by `aurora-net/src/lsl_syntax.rs`).
An SLua script (compile target Lua) is lexed with Lua's rules and the SLua
catalogue, `assets/slua/keywords_lua_default.xml` from secondlife/lsl-definitions,
parsed once by `lsl_keywords::lua`.
The lexical analysis and the formats stay cached per document as long as the
source, the theme, the font and that catalogue do not change; the
source sent to the simulator keeps its bytes exactly when the preprocessor is
disabled. `ui/scripts/arg_pills.rs` finds each call's arguments (in code
tokens only, LSL `<...>` literals counting as one argument) and resolves
their names from the catalogue signatures or the script's own declarations;
`view.rs` reserves each pill's room as leading space in the layout job being
built and paints the pills into it, so the text itself never changes.

`editor_sync.rs` (tests in `editor_sync/tests.rs`) is the viewer's side of
the external script editor sync (`aurora-editor-sync`): the server started
with the first script sent to the external editor while Preferences ›
"Enable WebSocket sync" is on, stopped at logout, at quit and when it goes
off; the scripts an editor may follow (sent to the external editor while
they may be edited, `ui::scripts::Editors::synced`), their saves' results
(`Editors::take_compiled`), the objects' Debug and OwnerSay lines for the
run-time events (`ChatTap`, filled by the world's chat) and the keyword
files of `language.syntax*`, read on the runtime's blocking threads.
`app/scripts.rs` gives it each frame what the world knows
(`update_editor_sync`). The exported file is
`<temp>/AuroraScripts-<uuid>/sl_script_<name>_<script id>.<lsl|luau>`
(`ui/scripts/files.rs`): one private folder per run, the name the editors
read the script's id from.

`ui/scripts/view.rs` composes the menus, the toolbar and the line gutter.
Its strip over the top of the source carries the editor's status word
(progress, done or failed), any standing condition (too large, read-only,
running state unknown) and the diagnostics themselves (collapsed to the
first, with a show-all action opening a bounded scrolling list in the
height the panel has left inside the source frame; clicking a located one
lands the caret on its line), on the shared opaque overlay surface:
painted over the laid-out source, it never moves the editor's layout, scroll
or caret, and putting it away hides it until the next word or condition.
`editing.rs` shares the native cursor and history
between the commands and typing; `dialogs.rs` carries search/replace, the
preferences and the keyword help.
Object-script reset availability follows the live object/item, independently
of source permissions and running-state replies, as in LLLiveLSLEditor::onReset.
`app/scripts.rs` rechecks that target before sending ScriptReset and querying
its running state; the shared command path retains RLVa restrictions.
`Editors` owns one search/replace panel shared by all scripts, following
`LLFloaterSearchReplace::show`. Opening search rebinds its editor, retaining
the query, replacement and options. It is drawn once after all editors have
handled commands. The compact floating panel tries the owner's right side,
then its left (reversed by the saved left-side preference), within the work
area; minimizing or closing its owner hides it. If neither side fits, its
top follows the measured body start, preserving the title controls, and a
dependent sublayer keeps it directly above its owner. Unrelated windows can
still cover both. A second saved preference embeds the same controls in the
header's right column when the measured toolbar and search both fit. Its
two compact rows share the normal menu/toolbar height, without a close
button; the text Find / Replace / Replace all buttons share the second row,
while status feedback truncates beside the options with full hover text.
The width accounts for translated option labels. The
header reserves a child UI; the shared panel renders it after all commands,
preserving field IDs, focus and options across changes of width or owner.
Script floaters opt into the shared partial-outside policy even with edge
stops enabled: dragging can cross the sides/bottom while retaining the
standard reachable title grip. Other floaters keep the global edge policy.
Opening an editor focuses character zero once its source is ready; only the
latest explicit opening may take focus after an asynchronous load.
`ui/scripts/focus.rs` tracks activation from clicks anywhere in the editor,
its search and its popup menus, independently of text-field focus. Ctrl+F
is dispatched once after editor commands and uses that active document;
clicking another window or the world releases it. `ui/find_shortcut.rs`
uses the same activation before allowing the viewer's global Search action.
An explicit search focus request selects the whole query in either layout;
ordinary frames, layout transitions and Enter keep the query's current caret.
`settings.rs` keeps the editor's colours and options in the common settings.
`ui/scripts/backup.rs` copies the text of an editable script with unsaved
changes at most every ten seconds, on a thread of its own, into the
account's `script-backups` folder, sealed with the cache key; the copy goes
when its editor saves or closes, and stays when the connection is lost.
`ui/scripts/recovery.rs` lists those copies at the next login, and
`app/script_recovery.rs` recreates the chosen ones in Lost and Found
(`NetCommand::CreateScriptItem`: CreateInventoryItem, then UpdateScriptAgent).
`ui/scripts/history.rs` shows the editor's Revisions. It captures the
pending source when a save is acknowledged and restores a revision through
the editor's undo history. The storage worker keeps bounded sealed records
under the account's `script-history` folder using a persistent OS-vault key
and a file lock for concurrent viewers. Records are scoped to the account,
grid and item, so they follow a script when its attachment is taken off
and worn again under a new prim id. The active account must own, have created
and still be able to edit the script. Crash recovery keeps unsaved drafts.
`reference.rs` exposes the signatures and descriptions of the viewers'
former in-tree `keywords_lsl_default.xml`, embedded in
`assets/lsl/reference.json`.
`files.rs` carries out the dialogs, the imports/exports and the watching of
an external editor in the background, with no shell and no silent overwrite
of a concurrent change. `world/script_debug.rs` filters the output of owned
scripts after the blocks and the bridge; `ui/scripts/debug.rs` displays it
all together or per object.

`ui/scripts/preprocessor/` prepares the save on a separate thread: lexing,
C macros and conditional expressions, includes of scripts from the
inventory, optional local includes, LSL transformations of extended lists
and `switch`, then the optimization passes of
`preprocessor/passes.rs` on the lowered standard LSL, each behind its own
switch in the script preferences (`settings.rs`: inlining of single-use
void helpers, constant-global substitution, pure-builtin and constant
expression folding with dead-branch removal, local constant propagation
and dead locals, removal of default initializers and redundant casts,
integer `++`/`--` rewriting, removal of unused functions/variables,
name shortening, in that order; the unused-code pass is the long-standing
`lsl::optimize`). The passes rewrite spans of the generated text only and
skip whatever they cannot prove safe, so line markers and the wrapped
original source survive. The include requests
and their replies go through the editor's actions; no network or file wait
blocks a frame. The original source is wrapped with Firestorm's markers and
decoded on opening, while the simulator compiles the preprocessed result.
The two views use separate cursors: viewing the result replaces neither the
source nor its undo history.
`preprocessor/clock.rs` produces the date and time macros: local clock of
Windows, with a system call limited to the SYSTEMTIME structure; UTC for the
other platforms.

Scripts use a shared editor (`ui/scripts.rs`, actions in `app/scripts.rs`) for inventory items and the contents of a prim. With the "Single window mode" preference on (the status bar's far-left toggle, or Script Preferences; on by default), all open scripts take document tabs in the one editor window (identity: object plus item), under the toolbar: only the selected document renders, keeping its draft, caret, selection, scroll and Source/Preprocessed view, while loads, saves, preprocessing and file jobs keep running for the tabs behind it and land on their own document. Tabs drag to reorder (the carried tab floats under the pointer, a line marks its place) and carry a Close / Close others / Close all menu. Reopening a script shows its tab without reloading it or moving its caret; a tab closes through the same Save / Discard / Cancel prompt, its neighbour takes its place, and the window's close cross runs through the unsaved tabs one at a time (Cancel stops it). Under the source, an output console (the status bar's terminal toggle) collects what scripts say to their owner and their run-time errors — kept by the world store whether or not the Script debug window routes them — beside the editor's own words: compile errors naming their source lines (clicking a line shows its script there), save outcomes and failures. Its top edge drags its height (kept in the settings); its header filters the lines and scopes them to the shown script's object or to every object, and copies or clears the shown lines. With the preference off, each script keeps its own window as before. Each document keeps its source, its saved version and its pending requests. `aurora-net/src/session/scripts.rs` loads the sources with `TransferRequest` and the inventory's permission context, including when the asset UUID is hidden: the simulator resolves the source from the item and its owner / object. A null asset UUID does not mean a new script and does not trigger the local template. `aurora-net/src/scripts.rs` saves and compiles through `UpdateScriptAgent` / `UpdateScriptTask`, with separate returns for the saved asset and the compile diagnostics. No transfer blocks the frame loop.

| Folder / file | Contents |
|---|---|
| `imports/`, `app/imports.rs` | Per-file import drafts removed after acknowledged uploads (discarded on a worker), local previews and unfinished drafts kept; preview, selection of the material maps, texture / animation / LOD / physics parameters; sequential upload queue with deduplicated material dependencies, mesh quote frozen before confirmation and processing of the files on the workers. `local.rs` watches the local textures, materials and meshes and prepares their GPU resources; meshes, textures and materials target the selection or a support prim through visual overlays kept in `world/objects.rs`, without changing the server data. The textures use the scene's staging pool, or a main-thread write of one 2048² chain a frame at most when the pool cannot take the chain (`local::Texels`); the render loop installs and frees their GPU slots explicitly, and prepares an import again when video memory lost its write (`app/lost_textures.rs`). The local picker recognises the three types, including glTF/GLB documents according to their content. `ui/local_status.rs` exposes applied texture/material counts, a direct face-coverage highlight toggle and confirmed account/grid-wide appearance removal, retaining the library and mesh previews. `persistence.rs` saves the references/settings and the applications per account/grid in the private profile; read back on a worker, atomic writes batched and flushed on close, missing sources kept. Texture/material face bindings have absolute seven-day deadlines renewed only on application, with backward-compatible migration and expiry during restoration and live sessions; the library and mesh bindings remain intact. Returned parked objects reinstall appearances from current bindings rather than stale render copies. Connection, missing quote, unknown price and account-specific mesh permission denial have distinct statuses. `ui/studio.rs` is the one import window (queue, settings, preview column, footer); its "In your inventory" card holds the name, the folder path bar, the description and the next owner's rights; `ui/material_panel.rs` keeps the 3D canvas and gesture hints stable while loading, beside four distinct PBR cards in a 2 × 2 grid without scrolling, with left-aligned titles and names, right-aligned actions and common parameter rows; `ui/mesh_panel/cards.rs` lays out the mesh's cards and `ui/mesh_panel/panels.rs` supplies the Avatar joint/override controls and actual Journal diagnostics inside its Advanced fold; `ui/zoom.rs` enlarges a material map, prepared on a worker at native resolution (2,048 pixels per side maximum, one large GPU cache at a time); `permissions.rs` stores per-type next-owner defaults with migration from the legacy shared preferences, frozen into each confirmed upload step; `ui/permission_panel.rs` is the Upload defaults page: Modify / Copy / Transfer for the five importable types, then the options common to every type; `animation.rs` keeps an independent clock; `preview.rs` also prepares the imported hand poses, expressions and joint positions |
| `aurora-assets/src/import_*` | Pure validation and conversion: dimensions / alpha / JPEG2000, WAV to Vorbis, BVH to animation, RGB / ORM PBR maps, shared glTF / GLB resources, Collada / glTF geometry, LOD through meshoptimizer, spatial transfer of the weights, convex hulls and serialisation of the mesh into compressed LLSD sections. `import_mesh/vhacd.rs` and `native/vhacd/` wrap V-HACD 4.1: bounded allocations, contained exceptions, atomic cancellation / progress; each model runs on a Rust worker |
| `aurora-mesh/src/inflate.rs`, `inflate/` | Rust DEFLATE decoder for mesh sections. Short blocks use a single symbol chain. Large blocks can decode eight interleaved portions, reconciling token boundaries before copying their output. The zlib history, expansion limit and Adler-32 apply to the entire section. |
| `aurora-mesh/src/llsd.rs`, `header.rs`, `lod.rs`, `skin.rs`, `unpack.rs`, `weights.rs` | Read the binary document once and borrow its streams. Preserve material slots, skin matrices, quantization domains and the LLSD parsing budget. Small original levels reuse one face of attribute storage. |
| `aurora-mesh/src/build.rs`, `vertex.rs`, `vertices/`, `skin_records/`, `tangents/`, `order/` | Base vertices, welded tangent seams, skinning records and triangle permutations. `cpu.rs` selects supported kernels at runtime. Both the scene and renderer use the same GPU layouts. |
| `aurora-assets/src/mesh.rs`, `mesh/zlib.rs`, `mesh/inflate.rs` | Apply viewer limits and diagnostics. Four slots share up to 10 MiB of expanded levels by weak reply reference and byte range. Variants can parse the same validated bytes concurrently. Skin buffers have a separate 2 MiB budget. |
| `aurora-assets/src/mesh_lod.rs` | Aurora's simplifier: lighter levels of detail of a mesh, a chain of them in one run (`simplify`). Quadric error metrics (Garland and Heckbert) with Hoppe's quadrics for the texture coordinates and for the normals (`Shading`, per vertex: a fine relief keeps its light, `LodOptions::normal_weight`; with `LodOptions::normal_detail` the normals are first averaged over the width a level shows as a few pixels, `smoothed_normals`, and the level draws them: a relief finer than that holds no triangle), in passes of independent collapses onto existing vertices (no attribute is blended: skin weights, texture coordinates and, without a width of detail, normals are those of a source vertex); seams and material borders are costs, open borders of faces are welded across their 16-bit grids, the two sides of a double-sided shell follow each other; bounded on hostile input. The error of a level is a fraction of the mesh's largest dimension. `lod_bench` compares algorithms including meshoptimizer. `lod_bench --lighten` measures the viewer's dense mesh path on decoded faces, including levels kept as uploaded |
| `aurora-assets/src/mesh_lod/deviation.rs` | How far a level of detail stands from the high level of its mesh (`deviation`): the mean distance between the two surfaces, the larger of the two ways, as a fraction of the mesh's largest dimension (the unit of the simplifier's error). Points spread over each surface by area, exact point-triangle distances through a grid of the triangles, bounds against hostile meshes. `measure` gives that distance and the slide of the texture (`Deviation::texture`): how far, along the surface, what the level draws at a point stands from where the same face of the high level has it |
| `aurora-assets/src/mesh_lod/repair.rs` | Which levels of a mesh are replaced by generated ones: `plan` suspects a level nearly empty (`Rebuild`, from the high level) or as heavy as the high level (`Lighten`, from its own triangles) from the sizes of the blocks in the header; `rebuild` and `lighten` make the level and confirm the fault on the decoded triangles; every generated level averages its normals over 10 times its error (`RELIEF`). Any other lower level is `Check`: `reshape` compares it with the high level (`deviation::measure`) and makes it again when its shape is wrong, whatever its triangles, or when its shape is right and its texture stands elsewhere on it (`Fault`) (a shape that resists the simplifier is drawn whole when light, and keeps its level when nothing closer can be made). A dense high level (1,536 triangles) is `Lighten` too, for the version drawn while the object does not fill the screen. `lighten` gathers the final faces only if at least a quarter of the triangles were removed. The Second Life viewer draws every level as uploaded |
| `aurora-net/src/inventory/{upload,mesh_upload}.rs`, `session/asset_imports.rs` | Two-step import protocol, confirmed expected cost kept whatever price the server announces with the uploader, final paid cost from the upload receipt, read-back of the created item; materials created then saved through their dedicated capability. The mesh transfer URLs stay private to the session, tied to a local token consumed only once and expiring after five minutes |
| `aurora-render/src/preview.rs`, `shaders/preview.wgsl` | 3D previews in the windows: PBR rendering and skinning on the GPU thread, off-screen targets linked directly to egui, deduplication of the shared maps, no GPU readback and no wait on the GPU in the interface loop. Shared orbit, screen-space pan, zoom and camera reset; material previews use Sphere / Cube and four worker-prepared thumbnails |
| `aurora-render/src/panorama.rs`, `shaders/panorama.wgsl`, `ui/panorama.rs` | The panorama viewer (360° snapshots, the inventory's 2:1 textures): a paint-callback region of `preview::Cache` drawn by the render thread into a target of its own, the image with a mip chain of 2x2 blits (gamma space, on purpose), `textureSampleGrad` with gradients from the view direction so that the longitude wrap leaves no seam, redrawn only when the view or the image changes, images and targets let go when no longer drawn; `ui/panorama.rs` is its controls (`PanoView`: drag, wheel zoom 30°-100°, double-click reset, auto-rotate, keys while focused, enlarge) |
| `build/ui/shape_preview.rs`, `aurora-render/src/preview_mesh.rs`, `shaders/preview_mesh.wgsl` | Create thumbnails from the actual volume parameters and placement rotations, with shared studio shading and readable framing in both layouts. Cached GPU MSAA and supersampling box-filter premultiplied coverage at physical display resolution (64 samples for small tiles, bounded sampling for larger HiDPI tiles). Same-sized tiles share transient render targets; only final images remain cached until their source/size changes or the palette closes. No CPU readback or GPU wait in the frame loop. |
| `build/new_defaults.rs`, `ui/options/pages/build.rs` | What a prim made with the Create tool starts as (FSCommon::applyDefaultBuildPreferences): colour, transparency, glow, full bright, shininess, physical, temporary and phantom, given when it arrives ours with full rights; Preferences › Build lists them with the size and material in its New objects tab, with the Create tool's options. Its Selection and editing tab holds the Build window's construction settings (selection filters, editing, the distance limits, the ruler, the clicks) and its Scripts tab the script editor's settings, with the script rows of Chat and Confirmations borrowed: the same settings as those windows |
| `weather/mod.rs`, `weather/sea.rs`, `ui/environment.rs`, `ui/environment/sea.rs`, `ui/weather_window.rs`, `scene/rain_sound.rs`, `scene/thunder.rs`, `scene/snow_detail.rs`, `scene/snow_trail.rs`, `scene/avatar_snow.rs`, `scene/rain_ground.rs`, `scene/shelter_hold.rs`, `weather/fog.rs`, `weather/presets.rs` (the user's saved presets), `weather/tint.rs`, `weather/debris.rs`, `weather/pillars.rs`, `scene/light_pillars.rs`, `scene/fog_ground.rs`, `aurora-render/src/fog.rs`, `aurora-render/src/projector_shadows.rs` (`shelter_slot`) | Aurora Weather: the settings and the gusting wind, the colour of the rain and snow and the presets, the light pillars over the lamps at night, the fog and the ground it pools on, the Aurora Weather window (its Weather and Sea pages), the rain's sound, thunder and lightning, the snow's detail texture, footprints, snow on avatars, the terrain under the puddles, what a move of its own keeps out of the shelter map for a while (a script's steps), and the shelter map's place in the shadow atlas (the first map past the projectors'); the drawing itself is in `shaders/env.wgsl` (see "Aurora Weather" below) |
| `scene/surface_area.rs` | Large surface protection (RenderVolumeSAProtection): prims and sculpts measured on their swept grid (`VolumeMesh::grid_area`, kept per geometry), those past their threshold added from the smallest each frame, the rest not drawn past the total; the object's drawing goes and comes back through `Scene::stop_drawing` and the sync planner |
| `build/deep_perms.rs`, `build/deep_perms_demo.rs`, `build/deep_perms_tests.rs` | "Include objects inside objects" of the Content permissions window (an Aurora addition: the Legacy Viewer's bulk permissions never recurse): eligibility (rez-from-contents rule and modify, 5 levels), checks before the first rez (build right, parcel room, RLVa), then per object item, deepest first, a stage job confirmed by the simulator: rez above its holder, arrival and FromTaskID, scripts stopped, contents changes read back before object masks, masks confirmed, scripts restored, fresh source inventory baseline, save back (added or replaced in place), returned task item masks updated and read back in its container, original removed, copy deleted; recovery deletes a copy whose original is intact and stops on a refused or lost rez. Unconfirmed post-save item permissions stop the job with all working copies kept. Demo chest of nested boxes (`AURORA_DEMO_DEEP_PERMS`) |
| `build/replace.rs`, `build/replace/`, `build/ui/replace.rs` | Guided replacement of a linked part: locked target, selection of the replacement, options and progress; steps confirmed by the server, copy of the contents through the resident's inventory, script states preserved, recovery of the initial configuration and offline simulator |
| `ui/inventory/plays.rs` | The animations the previews play, each on its own (LLPreviewAnim) |
| `ui/inventory/document.rs`, `aurora-net/src/inventory/notecard.rs` | Editing cycle of the documents: draft and save correlated with the window, closing after confirmation, refusal that keeps the text; import of v1 / v2 notecards, v2 export with a bounded UTF-8 length and the permissions of the attachments still referenced preserved |
| `ui/inventory/aurora.rs`, `ui/inventory/aurora/` | Aurora's inventory window (`Settings::classic_inventory` off, Preferences › Aurora › Inventory): one window that widens. `aurora.rs` picks the layout from the body width (narrow below 700 px: icon tabs, search row, the tree, the selection's card; medium: a column of shortcuts and folders, an explorer of one folder with type, permissions and date columns, the card; wide from 1020 px: breadcrumb, Ctrl+F field, filter chips, details pane, status bar), counts the shortcuts per inventory generation and runs the explorer on its own `PlainTree` (folders never open in place, a double-click or held cargo goes in); `rows.rs` draws the 28 px rows (pills, star, rights, columns, Add / Take off and More on hover; body parts and physics retain Wear) over the shared `item_response` / `folder_response`; `gallery.rs` the explorer's gallery and combination views (`ExplorerPreferences::view`: list, every entry as a tile, or the pictured entries' tiles above the list of the others with a bar between them; `rows::Tiles` orders the folder's `PlainTree` for them and the list draws from `PlainTree::list_start`), laying out the tiles in sight only, asking for their pictures through `wanted_images`, arrows across and down the grid, Ctrl+wheel for the tiles' side; `rights.rs` the C/M/T letters and the CMT menu (`InventoryPreferences::rights`: mine, next owner, both, none); `sidebar.rs` the shortcuts and the folders-only tree; `columns.rs` the saved sidebar/column splitters, the details' column list (`ExplorerPreferences::columns`: order, switches, widths), their responsive geometry, the dividers that push the columns and fit them (`ColumnFit`), and the columns' menu; `filter.rs` the Ctrl+Alt+F bar that filters the folder shown (`PlainTree::set_filter`); `ui/inventory/groups.rs` the Details list's Group by (type, date, creator), which `PlainTree::set_group` lists under collapsible headers; `InventoryPreferences::view_in` the view of a folder (one for all, or each folder's with `view_per_folder`); `toolbar.rs` the bars, the Sort and New menus, the chips; a folder window is the same window under `InventoryUi::scope` (no tabs, its folder as the root of the lists, the column and the breadcrumb); `details.rs` the card and the pane (main action of the double-click, Give, next owner switches patched like the properties); `history.rs` the explorer's Back / Forward / Up (the places it has been, read from where it is each frame, and their keys and buttons); `breadcrumb.rs` the path above the list (chevrons of subfolders, drops, a path typed with completions); `marquee.rs` the rubber band (rows remembered in the content's coordinates as they are drawn); `tabs.rs` the explorer's tabs (the tab shown lives in the pane's own fields, the others hold their place, history and selection until a switch swaps them); in the dual-panel layout each pane is an explorer at any width (the split view, `InventoryUi::split`: below the medium width without the column) |
| `ui/inventory/embedded.rs` | Items embedded in notecards: icon and name in the text, preview / opening and copy to the inventory, drop at the pointer position; one character per item to preserve selection, deletion and undo |
| `aurora-net/src/session/inventory_preview.rs` | Reading of the notecards and scripts protected by the simulator's inventory transfer (identifiers of the agent, the session, the owner, the object, the item and the asset); bounded reassembly of out-of-order packets, correlation with the simulator and expiry |
| `aurora-net/src/session/inventory_udp.rs`, `inventory/operations.rs` (`udp_edits`) | Inventory changes on grids without AIS (OpenSim), as the Legacy Viewer's `[UDP-Msg]` paths: folders, renames, links, removals, purges and outfits over the circuit, each UDP update carrying the whole record the viewer holds (`operations::Known`); a new folder awaited in its parent through the fetch service before anything goes in it |
| `app/task_notecards.rs`, `aurora-net/src/session/task_notecard.rs` | Notecards in the contents of objects: double-click / Open, shared editor with a state specific to the object and to the item; rights of the object and of the notecard, asset transfer authorised by the inventory, save through UpdateNotecardTaskInventory, read-back and draft kept on refusal |
| `main.rs`, `app.rs`, `app/` | Startup, event loop, one frame of the viewer, interface actions; chat bar commands (`app/chat_commands.rs`), right-click menus (`app/context_menu.rs`: opening, rights on the object, chosen actions), "Freeze" and "Eject" of a resident on our land, their question and `AURORA_DEMO_LAND_MODERATION` (`app/land_moderation.rs`), the land test of placing a portal and passing through an object, with the parcel asked for when unknown (`app/land_rights.rs`), a group chat moderator's eject or ban, asked then sent, and `AURORA_DEMO_CONV_MODERATE`'s steps (`app/group_chat_moderation.rs`), Advanced › Request / Leave Admin Status, the Advanced › Admin entries and `AURORA_DEMO_GOD` (`app/admin_status.rs`; the request, GrantGodlikePowers and the admin packets of `aurora-net/src/god.rs` in `aurora-net/src/session/god.rs`, the selection's in `build/admin.rs`, the level in `World::god_level`, its crown in `ui/parcel_icons.rs`), the left button's clicks for scripts (`app/script_clicks.rs`: mouselook bits when a script took the button, touch at the crosshair otherwise, LBUTTON bits for a press nothing takes; the counts of `aurora-net/src/script_controls.rs`), clicks on the world without waiting for the GPU (`app/click_pick.rs`: the depth under the click is requested from the renderer, the click is handled when the reply arrives with the cursor and the keys it had, and what follows it — release, other buttons, mouse movement that moves the camera — waits behind it in order; check `AURORA_CLICK_PICK`, demo clicks `AURORA_DEMO_CLICKS`), HUD move gesture with a configurable key (Ctrl by default) and left click, and offline scenario (`app/hud_drag.rs`), the system cursor hidden and locked by mouselook and the camera drags, and where it comes back (`app/cursor_hold.rs`), the cursor kept in the viewer's window while a window is dragged by its title bar (`app/window_drag_cursor.rs`), the pointer hidden until the mouse moves while a text field takes typing (`app/typing_pointer.rs`), AltGr counted as Ctrl + Alt for shortcut capture, keyboard shortcuts while preserving text/web/media characters and the mouse's camera gestures (`app/alt_graph.rs`), a macOS Command-click on the world read as a right click (`app/command_click.rs`), the name plate under the pointer (expanded on hover) and its independent plain, Shift and Ctrl left-click actions (`app/plate_click.rs`), "Reset skeleton (and animations)" of an avatar and "Stop animations" of ours, with the ResetSkeleton ViewerEffect sent and followed (`app/reset_skeleton.rs`), Me › Avatar health's "Undeform avatar" and "Refresh attachments", and the customise animation while our appearance is edited (`app/avatar_health.rs`), "Reload avatar" of the right-click menus, every refresh of an avatar at once, and `AURORA_DEMO_RELOAD_AVATAR` (`app/avatar_reload.rs`), "Derender" of the menus, the Asset blacklist window and `AURORA_DEMO_DERENDER` (`app/derender.rs`), the Dev Toolbox's tools — toggles, copies, live views, windows — and "Send a diagnostic" (header, system configuration, hidden names; Copy, Save as .txt, Log) (`app/dev_toolbox.rs`), its "Debug to log / clipboard" (J1, J2), which ask the names of the worn items they detail, then hand it the lines of `scene/describe.rs` (`app/describe.rs`, `AURORA_DEMO_DESCRIBE`), the double click on the ground (walk, run or teleport there) and the walk frame after frame (`app/double_click.rs`), the stock stand variants a standing avatar without an AO asks for every 8 to 20 s (`app/stand_fidget.rs`, `AURORA_DEMO_FIDGET`), the avatar turned to face what a click or a right click selects while the camera is off it (`app/selection_turn.rs`, `AURORA_DEMO_TURN_SELECT`), the photo window's "Look at camera" (a look-at kept on the camera), "Others look at camera" (the avatars that allowed posing, drawn so on our viewer only) and "Turn to camera" (`app/photo_gaze.rs`, `AURORA_DEMO_PHOTO_GAZE`), the object menus' entries that take more than one message — Return, Drop, Put on after a walk to the object, the script actions on a selection, Block particle owner, our attachments' favorites, Link and Take multiple on a kept selection, Touch with the right click's surface (`app/object_menu.rs`; `AURORA_DEMO_OBJECT_MENU` in `app/object_menu_demo.rs`, its objects in `demo_object_menu.rs`), Object › Save as › Collada / OBJ / glTF: the window's refresh as properties, shapes and texture comments arrive, the file dialog, the file written on a worker, the textures beside it (inside it for glTF, fetched first) and `AURORA_DEMO_OBJECT_EXPORT` (`app/object_export.rs`, its lamp in `demo_object_export.rs`) |
| `cli.rs` | Command-line arguments (`--title`, `--fps-limit`, `--language`, `--grid` / `--loginuri`, `--login`, the startup SLURL, `--version`); title with the common version and the build profile; the Linux desktop identity (`DESKTOP_ID`: Wayland app_id, X11 WM_CLASS, name of the desktop entry) |
| `desktop_entry.rs` | Linux: the menu entry and the icon the window's app_id points to, written by the viewer at start to `~/.local/share` (`applications/aurora-viewer.desktop` with this viewer's path, `icons/hicolor/scalable/apps/aurora-viewer.svg`), embedded from `packaging/linux/` and `assets/branding/`; an entry it did not write (by hand, a package's) is left as it is |
| `external_url.rs`, `slurl_handoff.rs`, `slurl_handoff/windows/`, `url_scheme.rs`, `app/external_links.rs` | SLURLs from outside the viewer: what a link from the command line or a web page asks for and what is refused from outside (`external_url.rs`), the named pipe (Windows) or session bus name (Linux) that hands a link to the viewer already running (`slurl_handoff.rs`); `slurl_handoff/windows.rs` owns each Windows instance's endpoint and compatibility relays, `windows/security.rs` grants the interactive logon request-writing and attribute-reading access at medium integrity across elevation levels, and `windows/discovery.rs` publishes main-window properties on creation/focus and selects the last focused receiver without per-frame polling. Native regressions live in `windows/tests.rs` and `windows/discovery/tests.rs`. The user's `secondlife:` link handler is in the Windows registry or the Linux desktop entry and `mimeapps.list` (`url_scheme.rs`, Preferences › Language and updates), and their use covers login start location, place details, commands once in the world, `--login` (`app/external_links.rs`) |
| `uninstall.rs`, `uninstall/system.rs`, `ui/uninstall.rs`, `app/uninstall.rs` | Removal from this computer (Preferences › Language and updates, `--uninstall`): pure plan and run over a `System` trait (`uninstall.rs`) — this executable's link handler, Windows' notification identity, the credential store's entries deleted unread, the Blender add-on (`blender_live/installer.rs`, bridge operation `uninstall`) — then the folders left, from the viewer's path helpers, and apart from them the user's own folders the viewer saves chat history, photos or films in, never offered for deletion (`left`, `kept`); the computer, or the demo's and the tests' dry run (`uninstall/system.rs`); the confirmation modal and the result window (`ui/uninstall.rs`); the removal on its own thread (`app/uninstall.rs`) |
| `cmdline/` | Chat bar as a command line (FSCmdLine): parsing of the commands, calculator (LLCalc), dice; executed by `app/chat_commands.rs` |
| `agent.rs` | Our avatar (AgentUpdate, extrapolation from the server velocity / acceleration, smoothing like LLDrawable; with Aurora's movement, the lead of `own_motion.rs` added and the corrections riding on the extrapolation). Before movement assistance and control submission, `World::auto_land` clears FLY when descend is held within 0.25 m of terrain or the simulator's object contact plane and horizontal speed is below 4 m/s. Contact uses the reported physical centre/height, independently of visual hover and prediction; no STOP is sent. |
| `own_motion.rs`, `app/own_motion.rs` | Aurora's movement of our avatar (Preferences › Aurora › Movement, Firestorm's by default): the intent of the control flags sent, the lead of the drawn avatar over the simulator's (the keys' motion over the last round trip, given up when the simulator does not follow), the speeds, ramps and delay learned from the simulator's reports, the slow fade of corrections of 0.5 to 3 m, and the walk / run / fly animations started and stopped with the keys over the simulator's signals (`Locomotion`, read by the AO and the pose through `World::own_signals`); never seated. `app/own_motion.rs` runs it each frame, drives the demo's simulated link and answers a sit on any prim of the demo and the stand up from it (`demo::sit_on_prim`, `demo::stand_from_prim`) |
| `autopilot.rs` | Walking our avatar to a point by itself (LLAgent::autoPilot: body turn and walk flags of AgentUpdate), the double click on the world and its setting, where a teleport by double click goes; avatar approach and persistent follow with arrival/restart hysteresis and precise parented avatar positions. Received flight/hover signals drive automatic takeoff; a landed leader requests a nearby descent, with FLY cleared only through `World::auto_land` on our physical support. Unknown signals preserve the last mode; Go to keeps sampling flight signals without moving its destination. Ground follow temporarily matches a running leader. Flight plans one continuous burn per axis toward a point beside the target at its height. Physical reports, report age, link transit and the learned flight ramp determine a latched release; a stationary target never triggers final approach impulses. Takeoff observes region/parcel/RLVa policy. `app/double_click.rs` runs the pilot, publishes `World::following_avatar` for menus and cancels on user movement, target loss or teleport. Region-origin shifts move the pilot with the world. |
| `avatar_align.rs`, `app/avatar_align.rs`, `ui/avatar_align.rs`, `demo_avatar_align.rs` | Turning our avatar on purpose: the Legacy Viewer's Face nearest avatar and Compass (FSAvatarAlignBase). The rules: the nearest avatar within 20 m, compass bearings, steps, nearest 45°, the zones of a click on the compass (`avatar_align.rs`); the heading set at once, the drawn bodies snapped and an AgentUpdate forced (`NetCommand::ForceAgentUpdate`, `app/avatar_align.rs`); the Compass window in its full and compact layouts (`ui/avatar_align.rs`); the demo (`AURORA_DEMO_AVATAR_ALIGN`) |
| `world/motion.rs` | The other avatars and the objects between two reports of their simulator: extrapolation along the clock of their region (`ObjectStore::motion_time`, advanced by `World::advance_motion` at the region's time dilation, stopped with a silent circuit), and the fading of the gap a report opens with where the object was drawn (`Correction` and `ScaleCorrection` share the report timestamp and 0.06 s half-life, keeping scripted stretches attached to their anchored edge; authoritative dimensions stay unchanged, HUDs and direct edits stay immediate; neutral foot calibration uses target dimensions; shared world scale helpers keep their existing handling of local mesh previews; while either fades the object counts as moving for the scene, `ObjectStore::expire_corrections` ends it); a report moves from the moment the network read it (`ObjectStore::report_clock`, `World::apply_received`) |
| `world/edit_echo.rs` | Our own transform edits against the simulator's late reports of them: the values of each MultipleObjectUpdate sent (`ObjectStore::note_sent_transforms`, from `App::send`; with the prims of a stretched linkset) are kept over the reports of earlier sends until one agrees with them, so a stretch streamed ten times a second does not shake once released; a refused edit shows the simulator's last report after 2 s (`ObjectStore::expire_sent_edits`) |
| `ao/`, `app/ao.rs`, `ui/ao.rs` | Built-in Animation Overrider: catalogue of the authoritative `#Aurora/Aurora AO` sets, inventory links and ZHAO import (`inventory.rs`), one startup reconstruction from `#Firestorm/#AO` when the Aurora folder is absent (`bootstrap.rs`), explicit single-set Legacy Viewer copying (`migration.rs`, on-demand picker in `ui/ao/migration.rs`), states / cycles / groups / tracks and remapping of the pose of our avatar only (`runtime.rs`), synthetic assets and transitions (`demo.rs`); AIS operations and asynchronous replies in `app/ao.rs`, management window opened by the AO button of the bottom bar. The raw signals of the simulator are still used for movement and transitions; the overrides are announced through AgentAnimation. Activation and last set saved per account UUID; pause and standing poses specific to the session. A renamed brand folder (OpenSim Hypergrid appends " (Unavailable)") does not drop the loaded sets: the catalogue keeps the brand and AO root ids until an explicit reload (`ao/inventory.rs`). |
| `camera/` | The camera like LLAgentCamera: view behind the avatar, Alt camera on a point or an object (`focus.rs`), seat camera, scripted camera (`follow.rs`: LLFollowCam parameters, per-object activation stack held by World and avatar-relative simulation; `world/mod.rs` deactivates seat/attachment linkset sources before parent changes, retaining parameters and unrelated sources), mouselook and its right-button zoom (`mouselook_zoom.rs`: LLToolCompGun's held zoom, the wheel steps, the view limits), transitions, smoothing, pull-back in flight, collision sent by the simulator; camera presets (`presets.rs`, issue #1164: a saved `CameraShot` held by the avatar, a place in global metres or an object it follows, with the photo mode's lens, looks and light as optional parts; captured and applied by `app/camera_presets.rs`, listed by the viewfinder's `ui/viewfinder/presets.rs` panel and the Controls window); the photo window's free camera (`free.rs`: its own position and heading while the avatar stays, moves in the camera's frame like the Legacy Viewer's 3D mouse flycam, optional collisions that slide along objects and the ground; `Camera::update` shows it and keeps the avatar's view behind it); Legacy Viewer settings (`settings.rs`, with `SavedViews`: the Rear, Front, Side and Shoulder views the user saved over their templates, #2755), demo scenarios (`demo.rs`) |
| `world/` | World state received from the network: the favourites (`favorites.rs`: the Favorites folder's landmarks in the account's order, LLFavoritesOrderStorage), objects, regions, terrain, objects of the out-of-range regions set aside until these close or come back into range (`parked.rs`), environment (EEP: cycles and settings assets in `eep.rs`, choice local > parcel > region > default day, local environment and fades in `eep_env.rs`, the photo's own sky, water, day cycle, time and sun laid over it in `eep_photo.rs`, what experience controllers push (ENV_PUSH, above the parcel and under the local environment) in `eep_push.rs`, lists of the environment picker and loading of the folders in `env_select.rs`), selected parcel of "About Land", its rights and its refresh while the window is open (`land.rs`), who may freeze or eject a resident where they stand (`land_moderation.rs`), social, avatar profiles, inventory, groups (active, pinned; the open profile's members and roles in `group_data.rs`, its parcels and accounts in `group_money.rs`), contact sets and nicknames (`contact_sets.rs`; a set's own online notices and automatic responses in `contact_sets/notices.rs`), blocks, derendered objects and residents and the account's asset blacklist (`derender.rs`: their updates dropped, kept to come back at once; Show Friends Only hides the avatars that are not friends the same way, `friends_only.rs`), messages of the Legacy Viewer's LSL bridge (hidden), body orientation, gaze (LookAt), map, place profiles of "Places" and of the separate windows (`place_details.rs`: region by its name, landmark, RemoteParcelRequest, ParcelInfoRequest), the parcel snapshots of the favourites and of the Places rows without a thumbnail, by landmark or by point (`place_snapshots.rs`), landmark assets and handles of their regions (`landmarks.rs`), dated and saved teleport history (`tphistory.rs`), how long a teleport or crossing waits for the region to confirm the arrival (`arrival_wait.rs`), a Legacy Viewer's teleport history, asset blacklist, media filter list and contact sets added to the account, its files only read (`legacy_lists.rs`), what an avatar wears against the worn objects its appearance lists, for the Dev Toolbox's J2 (`worn_listed.rs`, issue #2747), offers of friendship and their card in the conversation (`friend_offers.rs`), teleport offers and requests from other residents waiting for their answer (`teleport_invites.rs`), whether the teleport screen offers Cancel and what a cancel leaves (`teleport_cancel.rs`), what a teleport refused for its content rating offers (handle_teleport_access_blocked's prompts, the maturity dialog) and the refused request sent again once the preference is kept (`teleport_access.rs`), what any other teleport failure tells the resident: the Legacy Viewer's wording of the simulator's code and the line that explains an OpenSim Hypergrid refusal (`teleport_failure.rs`), our temporary attachments (an experience's or llAttachToAvatarTemp's, with no inventory item) and their names from AttachmentResources (`temp_attachments.rs`), residents' inventory offers as cards in the giver's conversation, answered through their notification, and the inventory opened on a kept offer's item (ShowInInventory) (`inventory_offers.rs`), direct payments between a resident and us as cards in their conversation, and lines in its transcript (`payments.rs`), calling cards given and received (`calling_cards.rs`), the content rating chosen during the session and its sync with the server (`maturity.rs`), the animation editor's stand-in Person B, a client-only mirror of our avatar and what it wears, its shape and bakes read from ours (`mirror.rs`), LiveMesh's Fit lab mannequins, copies of the same kind each in a shape of its own (`mannequins.rs`), the AO window's preview skeleton, a copy of our avatar alone that plays the previewed entry and is drawn nowhere, its joints posing our outfit on the preview's Inspect stage (`ao_preview.rs`, `app/ao_preview.rs`), experiences' details, the permission questions waiting for them and the agent's permission for each (`experiences.rs`), one text rule for the names of objects and owners in dialogs: on one line, without bidi embeddings, overrides or isolates, the name as sent kept for blocking (`dialog_names.rs`), a script's link offer and the name of its object's owner (`link_offers.rs`), Set Home to Here and the map's home that follows it (`home.rs`), the account settings of Preferences › Privacy the grid keeps (`user_info.rs`)… |
| `camera/vr.rs` | Pure VR comfort controls: positional centering layered on native Avatar movement, horizontal zoom and delayed-authority first-person body arrival, independent from direct headset tracking. |
| `scene/` | What is sent to the GPU: geometry and LOD, textures (streaming), avatars (skeleton, animations, silhouette), particles, water, reflection probes, world sounds, impostors, environment settings assets (`settings.rs`: sky, water, day cycle) |
| `ui/` | egui interface: bars (`bars.rs`: the Legacy Viewer's full-width bars and what both looks share; `bars/islands.rs`: Aurora's top bar, glass islands over the world sampling the windows' blur, the system island's items, detailed tooltip and right click; `bars/clock.rs`: the bars' clock, SLT or local time with its zone's abbreviation (tz database) switched by a click, with or without seconds, in 12 or 24 hours (Auto: the system's regional format); `bars/place.rs`: the place island, what it shows by the room it has, its menu; `bars/location_suggest.rs`: what the destination field and the Legacy bars' location field suggest while a place is typed (landmarks, then places of the history, Legacy matching and dictionary order) and the row Enter takes; `bars/dock.rs`: the bottom islands, the chat island with the chat bar's field and the toolbar's buttons in a centred dock, one height for both; `bars/side.rs`: the left and right toolbars; `bars/sizing.rs`: the widths of a toolbar's buttons; `bars/favorites.rs`: the favourites in the place island's menu, the row under the islands or the dock's grid, chosen by "Favourites access"; `bars/torn.rs`: the wolf menu's sub-menus torn off into windows of their own (LLTearOffMenu), drawn again from the main menu's catalogue through `menu::scoped`; `bars/demo.rs`: `AURORA_DEMO_BARS`; `interface.rs`: the interface hidden by Alt+Shift+U, immersive mode (hidden but the chat) and the bars in mouselook), windows, options, chat, contacts (friends, groups, contact sets: `contacts.rs`), avatar profiles (`profile.rs`, the Legacy Viewer's tabbed window, and `profile/aurora.rs`, the default window with its header and cards, on the same state), world map (`worldmap/`: the full-frame layout's floating panels in `overlay.rs`, the Legacy Viewer's side panel in `mod.rs`, the globe in `globe.rs` (past the widest flat zoom, or at every zoom with the map's Globe switch), the flat map or the globe behind one projection for all the map draws in `projection.rs`, the real night sky behind the globe in `sky.rs`, the sectors of Agni's community atlas (`assets/worldmap/`, built once off the frame into borders, label boxes and a lookup) and the regions' faint borders in `sectors.rs`), "Places" (`places.rs`: the Legacy Viewer's tabs of favourites, landmarks, teleport history; `places/legacy_inventory.rs`: inventory editing in the Legacy tabs through the shared inventory clipboard, permissions, confirmation and mutation paths; `places/aurora.rs`: Aurora's look, narrow with tabs and rows that open in place, widened with a rail of sources and folders and a preview; `places/model.rs`: its places, one per landmark asset, their last visit from the history, the history's places without a landmark) and place profiles (`place_details.rs`, also as separate windows), "Create landmark" (`landmark_create.rs`), "Asset blacklist" (`blacklist.rs`: the derendered objects and residents), "Region / Estate" (`region/`: the window, its roles and "View as" in `mod.rs`, the header and the overview in `overview.rs`, Manage's sections in `manage.rs`, the "Region settings" of Aurora-Sim based grids (shown with the DispatchOpenRegionSettings capability, a Manage section and a classic tab) in `opensim.rs`, its Interventions and their dialogs (message, teleport home, kick, objects returned, restart, schedule) in `interventions.rs`, the Top scripts / Top colliders window in `top_objects.rs`, Environment, Experiences and Covenant with their pickers and scope question in `estate_wide.rs`, the rules' and terrain's Advanced folds (telehub and spawn points, PBR terrain materials and their transforms, RAW file) in `advanced.rs`, the classic window (the Legacy Viewer's eight tabs over the same sections) in `classic.rs`, their changes waiting for "Apply" in `draft.rs`, the questions and notices in `confirm.rs`, People's four estate lists with their pickers, scope question and CSV files in `people.rs`; data in `world/estate.rs`, what the app feeds it (the selection for the telehub, the terrain's materials) in `app/region_window.rs`, protocol in `aurora-net/src/estate.rs`, `session/estate.rs` and `session/terrain_raw.rs` (the RAW file's Xfer)), "About Land" (`land/`, one file per tab, dialogs; Aurora's layout over them in `aurora.rs`, its overview in `overview.rs`, the settings by intent in `manage.rs`, the access lists and object owners in `people.rs`, Script info in `scripts.rs`), the pieces the redesigned windows share (`sheet.rs`: header on the field's face with its gauge, page tabs with "View as", pills, cards with a title and a link, lines of facts, settings rows with their sentence, amber lock banner and line, "Advanced" folds, a column of sections whose navigation follows the scrolling (a row of icons in a compact window), the bar of changes waiting for "Apply", list heads and resident rows), group profile (`group_profile.rs` and `group_profile/`: header, Home, Members, Notices, Land and L$ (`land.rs`), Experiences (`experiences.rs`) and Administration tabs, or the classic window), resident picker (`avatar_picker.rs`), experience profile with its permission (`experience_profile.rs`), the Me › Experiences window with its five lists (`experiences.rs`), web page in a window (`web_view.rs`), the media filter's question and its list in the preferences (`media_filter.rs`), the import window of a Legacy Viewer's lists (`options/legacy_lists.rs`; reading and merging in `app/legacy_lists.rs`), the nearby media panel under the top bar's media button (`nearby_media.rs`: LLPanelNearByMedia, rows from `media/nearby.rs`, applied by `app/nearby_media.rs`), the Marketplace web site in a window (`marketplace.rs`), the toolbar's built-in web browser (`web_browser.rs`: LLFloaterWebContent on `web_view.rs`), the Avatar Welcome Pack (`avatar_welcome.rs`: the grid's page in a trusted `web_view.rs`, whose folder commands the app wears), the login screen's "Create an account" (`signup.rs`: LLFloaterJoin, Second Life's sign-up page or the grid's registration page in a modal `web_view.rs`, the page's `floaterjoin` commands read by `slapp.rs`, the Terms and Privacy pages in a modal of their own, the new account's name and password handed to the login form), the grid's Destination Guide (`destinations.rs`: LLFloaterDestinations on `web_view.rs`, the guide's address per grid, the Legacy style; `destinations/aurora.rs`: Aurora's window on the guide's feed, compact with category chips and rows that open in place, widened with a rail of categories, cards and a preview; the shared place rows of `place_card.rs`), texture picker, inventory, environment picker and "Personal lighting" (`environment.rs`), maps, debug overlays; sounds caused by the widgets (`sound_cues.rs`: clicks, refused keys, windows); the progress window of a selection's script actions (`script_queue.rs`); right-click menus: shared look (`menu.rs`: Tabler icon, submenus, checked boxes) and entries like the Legacy Viewer (`context.rs`: world, avatar names, groups); what the searches share beyond the words typed (`search_words.rs`: an entry's other names from the catalogues, `menu-keywords-*` and `prefs-keywords-*`, and a word one letter off, for the menu, Preferences, Customize interface and Debug settings searches) |
| `build/` | Building tools like LLFloaterTools: selection and manipulators (`manip.rs`), selection regressions for linked parts and whole objects (`selection_tests.rs`), cycling through the selection under the pointer with CTRL + wheel (`cycle.rs`: units per linkset or prims of a single object, high-precision wheel), the face buttons 0 to 8 that pick a face on every selected prim at once (`face_buttons.rs`), direct moving of HUDs (`hud_drag.rs`: root of the linkset, screen / attachment point conversion, local echo and position MultipleObjectUpdate on release), Move (`grab.rs`) and Align (`align.rs`) tools, a click that puts the selection against the surface under the cursor (`place.rs`, "Place on surface"), snap to objects while moving (`object_snap.rs`: the selection flush against nearby prims, a box prim by its box and a mesh or shaped prim by its visible triangles, stopped at their faces, with its guides; Aurora's own, `object_snap_tests.rs` on the demo boxes), terrain (`land.rs`), edits of the selection (`edits.rs`), materials and media (`materials.rs`), object contents (`contents.rs`) and the inventory dropped into them, one item or a whole selection with its folders, from the world or the Contents tab (`contents_drop.rs`), the texture transforms that line planar-mapped faces up for "Align planar faces" (`planar_align.rs`, from the drawn geometry and the renderer's planar projection), the texture and material ids a face, sculpt or projector copy may carry to another prim, and the limited item that follows them into its contents (`texture_copy.rs`), the script actions of a selection (`script_queue.rs`: Reset / Run / Stop / Remove scripts, object after object), impact and weights (`costs.rs`), whether a mesh has a physics shape of its own for the Features tab's Prim entry, with the collision blocks asked for to find out and released every frame (`mesh_physics.rs`), the avatars and animated objects whose animations pause while something they carry is selected (`anim_pause.rs`), the selection saved as a Collada, OBJ or glTF file (`export/`: the rights of the Legacy Viewer's export in `rights.rs`, the prims and their shapes in `gather.rs`, faces and materials in `model.rs`, the formats in `collada.rs`, `obj.rs` and `gltf.rs` (binary glTF with its textures embedded, the faces' PBR materials and rigged meshes' skins), the texture files or embedded images in `textures.rs`; its window `build/ui/export.rs`), demo simulator (`demo_sim.rs`); the window and its tabs in `build/ui/`. An empty click on that window, when it does not hold the keyboard, focuses Name or the last of Name and Description and selects all (`build/ui/name_focus.rs`) |
| `interaction.rs`, `cursors.rs`, `ui/object_actions.rs` | Rules of the click actions 0–9, inheritance, permissions, cursors drawn from the Tabler icons (Firestorm's rules), buy / pay windows and contents list; transaction after confirmation |
| `hover_tips.rs`, `ui/hover_tips.rs`, `app/hover_tips.rs` | The world's hover tips (LLToolPie::handleToolTip, LLToolTipMgr): the object, avatar or parcel under the pointer and what makes it the same tip, the rest delay, the press that hides it and the room the pointer may cross to the card (`Timing`), the hovered parcels asked per 4 m cell with HOVERED_PARCEL_SEQ_ID and kept by bitmap (`HoverParcels`), the tip's content and its Legacy text (`build`); drawn as Aurora's bubble, card with its buttons or readout, or the Legacy Viewer's text (`ui/hover_tips.rs`); the frame's requests (ObjectPropertiesFamily, GetObjectCost) and the card's actions as context menu actions (`app/hover_tips.rs`); avatars from `Scene::avatar_on_ray`, the hover search leaving them out; demo `AURORA_DEMO_HOVER_TIPS` (`demo_hover_tips.rs`) |
| `app/object_actions.rs` | Triggering of the actions, held touch, physical move, parcel playback, opening of media and camera framing |
| `app/avatar_welcome.rs` | The Avatar Welcome Pack's folder commands, one after the other: the Library folder found by its name, copied into Clothing (its own items), then worn replacing or added to the outfit; `remove_folder` takes a folder off |
| `app/contents_copy.rs` | "Copy to inventory" of an object's contents: the move warning of no-copy items, a new folder named after the object (under Clothing to wear it), MoveTaskInventory of each item, then the folder worn once all its items arrived |
| `ui/controls.rs`, `app/controls.rs` | The Controls window (LLFloaterCamera, LLFloaterMove): camera and movement tabs whose joysticks and buttons are held keys (`App::update_move_input`), the four views, object view, saved camera positions (`camera::CameraShot`), the Position button, or Firestorm's two windows (`Settings::classic_controls`); while the photo window's free camera flies, its camera tab drives it (`App::photo_free_camera` / `photo_free_move` in `app/snapshot.rs`: the movement keys and the window's buttons move the camera instead of the avatar) |
| `game_control/`, `app/game_control.rs`, `ui/options/pages/game_controls.rs` | Game Controls, like the LL viewer 26.5 (LLGameControl, llgamecontrol.cpp): `mappings.rs` the actions of each mode (avatar, mouselook, flycam, seated, mouse cursor) and their default and saved bindings; `device.rs` each controller's options (offset, invert, dead zone, axis and button remapping, Auto calibrate) in LL's saved string; `engine.rs` the canonical and semantic state, the keyboard's share of it and the resend schedule of GameControlData (`aurora-net` `NetCommand::GameControlData`, sent only where the region's SimulatorFeatures carry `GameControlEnabled`); `actions.rs` what the controller does this frame; `flycam.rs` LLFlycam's flight. `app/game_control.rs` reads the joystick worker's gamepads each frame, sends the data and, while the Aurora gamepad profile is off, drives the avatar, the flycam, the cursor and simulated clicks; Preferences › Controls › Game Controls has LL's four tabs; `AURORA_DEMO_GAME_CONTROL` |
| `ui/pay.rs`, `ui/pay/terminal.rs`, `app/pay.rs` | Paying a resident, a group or (Aurora look) an object (LLFloaterPay): quick and free amounts, message, confirmation above a threshold, Buy L$ for what is missing, the server's answer; the Legacy Viewer's window as the classic look of Preferences › Aurora. The Aurora look's contactless terminal in `terminal.rs` (`Settings::pay_contactless`): the click held on a payment card, or the Pay button that holds it in our place, until four lights are on; its hold is a function of the time, so the tests need no clock |
| `ui/money_tracker.rs`, `ui/money_tracker/`, `app/money_tracker.rs` | Money tracker (FSMoneyTracker): the L$ received and paid during the session from MoneyBalanceReply's TransactionInfo, while open or always (Track when closed); its list, totals, selection, CSV copy and undo in `money_tracker.rs`, the Aurora look in `aurora.rs`, the Legacy Viewer's window in `legacy.rs`; what is recorded and when, the actions and the demo in the app bridge |
| `interaction/check.rs` | Before a Pay or Buy window shows anything, the region confirms the object clicked (`NetCommand::CheckObjects`): one that changed, or no answer, closes it. Menus and windows about an object keep it as it was picked |
| `ui/buy_currency.rs`, `app/buy_currency.rs`, `aurora-net/src/currency.rs`, `aurora-net/src/session/currency.rs` | Buying L$, opened from the balance of the top bar: window and estimate / confirmation / purchase cycle (LLFloaterBuyCurrency, LLCurrencyUIManager), choice of the grid's help page, end notification and simulated service of the demo; XML-RPC calls `getCurrencyQuote` / `buyCurrency` (sent only once, parameters never logged) |
| `ui/buy_land.rs`, `app/buy_land.rs`, `world/land_buy.rs`, `aurora-net/src/land_tool.rs` | Buying land (LLFloaterBuyLand): the rules of the purchase (who may buy, price, billable area, L$ missing), the window with its steps and the estate covenant, the selection it follows (About Land's or the land tool's), XML-RPC `preflightBuyLandPrep` / `buyLandPrep` on `landtool.php`, then ParcelBuy / ParcelClaim; simulated service of the demo |
| `ui/inventory/listings.rs`, `ui/marketplace_listings.rs`, `app/marketplace_listings.rs`, `world/marketplace.rs`, `world/marketplace/{validate,demo,tests}.rs`, `aurora-net/src/slm.rs`, `aurora-net/src/session/slm_net.rs` | Me › Marketplace listings (LLFloaterMarketplaceListings): the SLM API of the `DirectDelivery` capability (`slm.rs`, pure: routes, JSON bodies, answers and the Legacy Viewer's alerts; sent off the frame loop by `slm_net.rs`, capability URL never logged); the listings store of LLMarketplaceData (`world/marketplace.rs`: records, version folders, folders being updated, stock counts, outbox of requests, consistency with the inventory); the audit and the drop checks of LLMarketplaceValidator on a working copy of the folders whose fixes become one inventory mutation (`validate.rs`); window with four tabs, filter, drops, shared inventory menus and inline rename through a hosted inventory panel (`ui/inventory/listings.rs`, with independent selection, shared clipboard and ordinary inventory dialogs), listing commands by depth, associate dialog and audit (`ui/`), drawn with the inventory's tree pieces (`ui/inventory/tree.rs`: caret, type icons, row label, list frame, filter field, drop outline) and listing badges in the style of the permission badges; bridge to the session, the notifications and the demo's simulated SLM server (`app/`, `demo.rs`) |
| `scene/picking.rs` | World rays against triangles shared with displayed prim / sculpt / mesh geometry; exact hit prim rather than overlapping bounds, IGNORE traversed outside build mode, Touch surface data. Right click includes transparent surfaces without an action; left selection tests world Blend texels, testing candidates in parallel while keeping displayed-depth occlusion; fully invisible objects retain their CPU geometry in the pick index. Blend presses and hover resolve the material mode per intersected face. World left clicks and hover reject texels with alpha <= 32/255; worn objects retain their geometric alpha policy. Ordinary clicks and hover exclude reflection probe volumes, including scripted probes and searches behind IGNORE or posed geometry; selection retains its explicit probe toggle. |
| `scene/drawn.rs` | Click target from the GPU-posed faces under the pixel (aurora-render/src/drawn_pick.rs): animesh, rigged attachments and worn meshes reached where displayed by left click, right click and build tools. Isolated gesture × object-status rule (reaches), posed Touch surface data (face, position, ST / UV, normal and binormal). Worn Blend stops presses at every texel alpha; world Blend left picks skip texels with alpha <= 32/255. Mask retains its displayed cutout. The posed point bounds media and prevents fallbacks to a background action or avatar. Deliberate difference from the Legacy Viewer, which reaches rigged meshes only by right click and the Move tool. |
| `scene/face_pattern.rs` | Select face mode's face-select pattern (#2505, LLPipeline::renderSelectedFaces): which faces show it (the build tool's face selection only) and the grid texture IMG_FACE_SELECT, acquired at the first use of the mode, kept at full resolution, slot 0 (the shader's stand-in) until loaded |
| `scene/shown_bakes.rs` | The bake an avatar draws: a new bake waits behind the last one that had pixels until it has its own (LLVOAvatar::updateBakedTextures, last known good bake), held so it downloads; then `World::refresh_bakes` builds the avatar and what shows its bakes again. A rebake never shows the body grey or as the rez grid |
| `scene/render_types.rs` | Advanced › Rendering types (the Legacy Viewer's Develop › Rendering Types, not saved): the kind of each object (Objects, Avatars with what they wear, Animesh, Trees, Grass; never a HUD) from its skeleton (`animesh::owner`) then its pcode; a hidden kind is flagged with the photo isolation's `ObjGpu::hidden` (not drawn, no shadow, reflection nor pick), the terrain and the water are left out of `build_lists`, the sky (`FrameParams::hide_sky`) and the clouds (cloud scale 0) by the app. `AURORA_DEMO_RENDER_TYPES` |
| `scene/rez.rs` | The rez effect (Preferences › Aurora, Aurora / Legacy): nothing loading is ever grey. A face whose texture has not come (its slot still on the shared grey placeholder) is drawn as a grid in the brand gradient by the shader itself (`rez_still_grey` in object.wgsl), near or far, from its first frame, and fades into its texture as soon as that texture shows its first pixels (`TextureStreamer::take_first_texels`, `Scene::rez_first_texels`): no CPU work per object for it. Events get a whole-object effect from a per-object state machine: a rez in the world (ours by FLAGS_CREATE_SELECTED, others' new near us in a region watched for a while) stays in the grid until loaded, then a line rises from its bottom (six at once at most, near and big enough on the screen); avatars get the grid instead of the loading cloud until complete, then one line with what they wear (shown anyway after 20 s, never a cloud again); an avatar already shown whose look changes is never the grid again: it stays as it is until its new look is complete, then a glint; objects streaming in get a glint, a line that hides nothing (`rez_mode::GLINT`), the biggest on the screen first, on four of the six lines; a line only starts for what is not behind a wall (`Scene::segment_blocked`, a few rays through the pick index); worn items rez and derez on their avatar; what the simulator kills gets the reverse, a derez, its last frame kept drawn for 0.7 s by `collect_garbage`. Every path that first syncs an object tells it (`Scene::after_full_sync`). The records carry its start, mode and bounds (`DrawRecord::rez`), `rez_apply` in object.wgsl draws it inside the existing passes and the faces of a line join the glow pass. `AURORA_REZ_EFFECT`, `AURORA_REZ_STYLE`, demo `AURORA_DEMO_REZ_EFFECT` |
| `scene/banlines.rs`, `scene/banlines/layout.rs`, `scene/banlines/art.rs` | Ban lines, the wall of the parcel that refuses the agent (LLViewerParcelMgr::renderCollisionSegments): when it shows, where it stands and how high are Firestorm's; its look is Aurora's own. `layout.rs` is the pure geometry: the borders of the collision parcel near the agent as straight stretches, and the textured quads of each (a 1 m grid fixed in the world and lit in a bubble around the avatar's chest, a ribbon at its waist with the reason's label turned to the camera's side, a glow and a line on the ground up to 13 m, the wall's top edge), each with its alpha, its sort point and its number for the order-independent transparency. Every fade is a picture's: a grid line takes one axis of the bubble's Gaussian in its alpha and the other in its picture, so nothing is stepped and no shader is involved. `art.rs` draws the pictures on a thread: six shared 256 px ones (bubble, stroke, ribbon, ring, cross, ground glow), clear at their edges because the sampler repeats, and the label of the reason in the interface's language (Tabler icon and words through resvg, with the fonts of `director_titles.rs`). `banlines.rs` owns the textures, the records and the draws, sorted with the other blended faces. The reason, its colour and its icon are one rule, `Refusal` next to `Collision` in `world/worldmap.rs`, which the mini-map (`ui/minimap.rs`) follows too: the parcel's cells in that colour, and the icon on a disc where `Collision::anchor` puts it |
| `scene/list_index.rs` | What the draw lists look for in each object slot every frame (avatar, transparent or glowing faces, drawn object, worn HUD): one byte per slot, written where the GPU's object table is written (after the sync of an object, when its faces are reclassified for alpha, when its slot is freed), so as not to walk the `ObjGpu` of every slot ever used; `AURORA_LIST_INDEX=0|check` |
| `scene/worn_reach.rs` | What avatars wear that reaches far from their body (wings, a long tail, a big held object): the sync lists those parts as it visits them, and in a crowd over the limit their wearer counts as in view, for the fully rendered places, when one of them is on screen without the body. Each part is tested on its own, a rigged one as the frame poses it; `AURORA_WORN_REACH=0` |
| `app/hover_pick.rs` | Cursor target for posed objects and attachments: reuse the asynchronous left-click drawn-face query when rigged geometry is present or rigid wearer bounds meet the ray, at most once per 100 ms and one in flight. Rigged proxy bounds never rule out an extended posed surface. Share body clearance and designation with clicks; identify requests by physical pixel, retain posed targets across animated depth changes, prioritize CPU foreground surfaces, cancel on HUD/UI/click input, and retain the indexed CPU fallback. While the pointer moves, the last answer still names the posed object drawn around its pixel (`Scene::drawn_hover_under`: the blended face's when the click acts on it) and the CPU searches from the depth under the pointer at each frame (`Scene::drawn_hover_between`), or tests the answer's worn unrigged mesh alone (`Scene::drawn_hover_on`), without a further query: the cursor no longer falls back on the CPU answer, blind to those surfaces, until the pointer stops. |
| `aurora-render/src/pick_bounds.rs`, `shaders/pick_bounds.wgsl` | Filter a separate copy of the hover commands against the current pose and the four pick pixels. Keep unknown bounds, the original order, and all press commands. |
| `scene/hover.rs` | Cached object and surface point under the cursor: compact sphere index maintained by sync, candidates near the ray or displayed depth, reused while the question and nearby scene stay unchanged, refreshed at least every 100 ms; never a click cache. World Blend triangles share the left-click alpha > 32/255 rule, including automatic masks and hidden clickers; large-face hierarchies filter texels without pruning the surfaces behind holes. The cached point bounds media hover. Always-tested objects (avatars and rigged meshes in crowds) have classes computed after arrival / change to exclude irrelevant steps. AURORA_HOVER_CHECK compares the full reference search; AURORA_HOVER_LEGACY compares the index / hierarchy strategy; hover summary provides profiling. |
| `scene/pick_accel.rs` | Triangle bounding-volume hierarchy for a picking face. Every pick mode (hover, clicks, build tools, placement and foot support) traces large faces through it once built and shares a limit on queued and running builds of half the background workers, rounded down with a minimum of one. A ray that cannot queue a build tests the triangles directly. A later ray can retry. Sound occlusion can initialise the same hierarchy inside its own job. The searches keep the same texture filter as exhaustive triangle tests. |
| `scene/sound_occlusion.rs` | World sounds muffled by what stands between them and the listener (Aurora's own, Preferences › Sound, on): ten times a second, seven rays per playing world sound from the camera to the source (the straight one and a ring over the first Fresnel zone); the main thread gathers the objects near the rays from the pick index (`PickIndex::segment_candidates`), their transforms and shared geometry, and the terrain under the rays; a background job counts the drawn triangles crossed (large faces through their hierarchies, `Accel::crossings`) into layers, ignoring avatars, worn and rigged objects, plants, see-through faces, the emitting linkset and a small object the sound plays inside. For the nearest muffled sounds it also looks for ways around: through points along the free probes from the listener and the source, a bounce off a surface both see, over or round an edge, over a hill's crest (the terrain sampled on a grid round the listener, `Ground`); the amount goes to the mixer's per-voice low-pass and gain cut (`AudioEngine::world_occlusion`), and the first turn of the way to `scene/sounds/heard.rs`, which pans the sound from there. `AURORA_DEMO_SOUND_OCCLUSION` |
| `scene/sound_reverb.rs` | The reverb of the surroundings (Aurora's own, Preferences › Sound, off): about three times a second, 48 rays from the camera in fixed Fibonacci-lattice directions up to 40 m; the main thread gathers the objects in range from the pick index (`PickIndex::sphere_candidates`, the 160 that look largest kept), their transforms and shared geometry (`Scene::sound_surface`, the occlusion's rule) and the terrain and water along the rays; a background job finds each ray's nearest hit (`Accel::nearest` for large faces). Enclosure, openness and mean distance, glided over ~1.2 s, become the decay (Sabine), pre-delay, damping, mean free path and level sent to the mixer (`AudioEngine::set_reverb`); each world sound's send factor grows with its distance (`AudioEngine::world_reverb_send`). `AURORA_DEMO_SOUND_REVERB` |
| `media/` | Media of prims and parcels (objects with media kept up to date by the change stream of the `ObjectStore`, with no pass over all the objects), OpenID cookie of the grid's web pages (`openid.rs`), private browser profile deleted after use for the Web tab of "Search" (`private_profile.rs`: its own folder under `cache\web-private`, usage lock, deletion once the browser's process has ended, on exit too, and at the next startup), shared browser cache emptied at every start (`cef_cache.rs`: the plugin's `cache/cef/cef_cache/<pid>` profiles of the earlier runs renamed `_old` before the first browser, then deleted in the background), download of Aurora's media plugins pack when no plugins are found, once the user agreed (the answer kept in the settings), with retries (`pack.rs`), the media filter (`filter.rs`: the account's allow / deny list of sites, `medialist.xml`, and the questions; checked before a parcel media, a prim media or the parcel music reaches a site); the nearby media list (`nearby.rs`: its rows, in this parcel or not, on others' attachments, a row's tick and Start all / Stop all, LLViewerMedia::setAllMediaEnabled); the focused media's bar (`ui/media.rs` `chrome`, `LLPanelPrimMediaControls::updateShape`: no bar on a prim without control permission, no address or time under Mini controls, no address for a video or sound) |
| `dlss_install/` | NVIDIA DLSS installed from Preferences (a `dlss` build, Windows and Linux x86-64): choosing NVIDIA DLSS without its files shows NVIDIA's licence, and Accept puts in the folder what `scripts/dlss-setup.ps1` or `scripts/dlss-setup.sh` would, from the same pinned sources with the same checks, on a thread of its own (`mod.rs`: the dialog's state, the HTTP client through the user's proxy with connect and read timeouts, the work folder `.aurora-dlss-installing` inside the DLSS folder, each file renamed into place, the restart; `windows.rs`: only the needed entries of NVIDIA's Streamline zip read by HTTP ranges, each checked against its SHA-256 and each DLL against NVIDIA's Authenticode signature, the whole zip kept in the temporary folder between the licence and Accept where the server answers no ranges; `linux.rs`: NVIDIA's DLSS SDK files and sl-ngx at the script's commits, built with `g++`, or `CXX`) |
| `destination_guide.rs` | The Destination Guide's feed for Aurora's Destinations window: the categories and places the guide's page reads (guide.js, `worldaping` v2), bounded and checked as untrusted, the pictures downloaded and decoded off the frame (https, public hosts, size limits) and kept as textures while the window is open; nothing runs while it is closed |
| `demo_destinations.rs` | `AURORA_DEMO_DESTINATIONS=compact\|wide\|legacy\|empty`: a made-up guide in the feed's shape, plain pictures drawn here, two visits in the demo's teleport history |
| `demo_animation_layers.rs` | `AURORA_DEMO_INVENTORY=animation-play-two`: two animations of the inventory, one per arm, played at the same time |
| `demo_tex_refresh.rs` | `AURORA_DEMO_TEXREFRESH` scenario: a panel whose texture file in the disk cache is stale, the right one on the local asset server (`demo_asset_server.rs`); "Refresh textures" (or `auto`) downloads it again |
| `demo_lamp.rs` | `AURORA_DEMO_LAMP_BLINK` and `AURORA_DEMO_LAMP_MOVE` scenarios: a lamp ahead of the start view switched off and on every few frames, or carried from side to side behind a post, for what keeps a history of the light (the traced indirect light, the lamps' traced shadows) |
| `demo_edge_fade.rs` | `AURORA_DEMO_EDGE_FADE` scenario: rows of objects and a draw distance that goes out and back, for the fade at the draw distance (`scene/edge_fade.rs`) |
| `demo_hall.rs` | `AURORA_DEMO_HALL` scenario: a closed hall around the crowd, one panel of its roof that goes away and comes back, for the casters no sunlight reaches (`aurora-render/src/shadow_occlusion.rs`) |
| `demo_lamp_rows.rs` | `AURORA_DEMO_LAMP_ROWS` scenario: a pale plate with seven low walls under 64 small lamps in 8 rows, nothing moving, for the lamps' traced shadows where about twenty lights reach a pixel and one ray a frame goes to one of them |
| `demo_tree_lights.rs` | `AURORA_DEMO_TREE_LIGHTS` scenario: eight trees of 4,096 small lights each and two strings of bulbs of about a pixel, for the discs of a true lens |
| `demo_thin_shadows.rs` | `AURORA_DEMO_THIN_SHADOWS` scenario: rods and wire loops thinner than a pixel over a pale slab, or two sheets a hairline apart, with a view that can turn over them, for the sun's traced shadows of thin parts |
| `demo_lamp_walk.rs` | `AURORA_DEMO_LAMP_WALK` scenario: a wall along the avatar's walk, three street lamps and four posts, for the lamps' traced shadows of what moves and of what stands still |
| `demo_skirt.rs` | `AURORA_DEMO_SKIRT` scenario: two long skirts with fringed hems on a pale floor, or one that our avatar wears, for the traced indirect light on the ground under a hem |
| `demo_snow_traced.rs` | `AURORA_DEMO_SNOW_TRACED` scenario: a tilted mirror, a shed and a pale wall on a plate in the lying snow, for the snow in the traced reflections and the bounced light, on and off the screen and under a roof |
| `demo_reflect_edge.rs` | `AURORA_DEMO_REFLECT_EDGE` scenario: a pillar and a cube before a mirror laid on the ground, seen whole, down at the mirror, turning from one to the other or level with the mirror under the screen, for the traced reflections and the indirect light of what the view shows only in part |
| `demo_slideshow.rs` | `AURORA_DEMO_SLIDESHOW` scenario: a panel whose texture entry changes every few seconds, as a scripted slideshow, its pictures from the local asset server (`demo_asset_server.rs`), with boxes competing for the downloads (`crowd=`) and a link of limited throughput (`mbps=`) |
| `demo_sprite.rs` | the sprite panel of `AURORA_DEMO_TEXANIM`: a script that moves its texture itself, over an animation left on at rate 0 |
| `demo_mask_255.rs` | `AURORA_DEMO_MASK_255` scenario: a real `.j2c` of flat alpha 250-254 in the disk cache, on a panel with no material and on one with a Mask of cutoff 255, hidden; 255: no alpha channel, shown whole |
| `demo_mirror.rs` | The plaza's mirror, and the `AURORA_DEMO_MIRROR` scenario: a closed room with a mirror, our avatar facing it, blended lace and glass and a black shiny ball between them (#3479) |
| `demo_skin_layer.rs` | `AURORA_DEMO_BLEND_AO=layer` scenario: two skin spheres in niches, one under a layer of the same colour that fades in soft patches: the patches should not show with the ambient occlusion on |
| `demo_wet_layer.rs` | `AURORA_DEMO_WET_LAYER` scenario: spheres under transparent shells, two with a shiny blended legacy material whose glare shows drips (#1420), one control without |
| `demo_window_size.rs` | `AURORA_DEMO_WINDOW_SIZE_SWITCH`: the window resized at given frames, the surface reconfigured at each (frame generation's pacing thread presents on the swapchain itself) |
| `demo_aa_switch.rs` | `AURORA_DEMO_AA_SWITCH`: the anti-aliasing changed at given frames, to watch the pipelines for new MSAA samples compile on their worker without a long frame |
| `demo_blend_order_switch.rs` | `AURORA_DEMO_BLEND_ORDER_SWITCH`: the order of transparent surfaces changed at given frames, to watch the stochastic order's pipelines being made (the log gives the longest frame before and after) |
| `demo_rt_switch.rs` | `AURORA_DEMO_RT_SWITCH`: ray tracing turned on at given frames as Preferences would or alternated with shadow maps in stress mode, to watch the ray tracer made on its worker without a long frame (the log gives the longest frame before and after) |
| `demo_oit_column.rs` | `AURORA_DEMO_OIT_COLUMN` scenario: a tall translucent column of nested tubes with a fine woven texture beside the start view, to compare the order-independent transparency across the anti-aliasing modes |
| `demo_blend_shadows.rs` | `AURORA_DEMO_BLEND_SHADOWS` scenario: alpha-blended panels in the sun (greenhouse pane with opaque frame, face and texture alpha above and under the shadow cutoffs), or 400 greenhouse panes for the cost of blended casters |
| `demo_deck.rs` | `AURORA_DEMO_DECK` scenario: a wide pale deck over a white floor, high above the plaza, plain or with a PBR material whose emissive colour is white and whose emissive map is black, seen from beside or from under it: the traced light between two wide faces that face each other, and what a traced hit sends as its emission |
| `demo_contact_shadows.rs` | `AURORA_DEMO_CONTACT_SHADOWS=paws\|fur\|thin\|round\|arm[:near]` scenario: paws whose toes hover over a pale plate, without or with fur tips, a thin post and panel, a ball with a belt and a cap, or an arm beside a hip, seen close up, for the sun's contact shadows |
| `demo_soft_blend.rs` | `AURORA_DEMO_SOFT_BLEND` scenario: a glass desk top and a pane of streaked glass over shelves, whose opacity varies within a face, under things that occlude them: the screen-space occlusion and the contact shadows of translucent faces |
| `demo_soft_shadows.rs` | `AURORA_DEMO_SOFT_SHADOWS=1\|near\|slope` scenario: a pale receiving plate over the ground and, standing on it, a pergola (roof 3 m up), a pole 14 m high, a table, a thin lamp post and a sphere in a fixed 35 degree sun (`near`: the same at 0.4 of the distance); the soft shadows are on at the Preferences' softness |
| `demo_plants.rs` | `AURORA_DEMO_PLANTS` scenario: the 21 tree species and 6 grass species near or far along the start view, or a forest of about 600 trees and 400 grass tufts; stand-in species textures drawn under their ids, in this scenario only |
| `demo_still_view.rs` | `AURORA_DEMO_VIEW`: the camera held at a place, looking at another |
| `demo_object_snap.rs` | `AURORA_DEMO_OBJECT_SNAP` scenario: a slab, cubes, a turned box, a tilted plank and a pillar to snap together with the build tools' "Snap to objects" |
| `demo_parked.rs` | `AURORA_DEMO_PARKED` scenario: a body the size of a parked van low over a slab (hollow, closed or without its underside; on request the slab polished, the body at another height and a chassis under it), for the traced light and the reflections under it |
| `demo_sculpt.rs` | `AURORA_DEMO_SCULPT_ZERO` scenario: ordinary torus and two sculpts sharing its path/profile, subtype zero and sphere, with a synthetic JPEG2000 map in the demo cache |
| `demo_sim_version.rs` | `AURORA_DEMO_SIM_VERSION` scenario: the region's simulator version changes during the run (the notice of Preferences › Confirmations, off by default, or on for the run) |
| `demo_missing_texture.rs` | `AURORA_DEMO_TEXTURE_MISSING` scenario: boxes whose texture the asset server does not have (the Legacy Viewer's grey, not the rez grid) |
| `demo_texture_res.rs` | `AURORA_DEMO_TEXTURE_RES` scenario: three boards whose 2048 px textures go through the streamer (`DemoSource`), each level tinted by its resolution, to see the maximum texture resolution |
| `demo_bom_rezzed.rs` | `AURORA_DEMO_BOM_REZZED` scenario: a box of bake-on-mesh placeholders on the ground, with stand-in placeholder textures drawn under their ids, in this scenario only |
| `demo_social_menu.rs`, `app/social_menu_demo.rs` | `AURORA_DEMO_SOCIAL_MENU` scenario: a resident's "Invite to group" (group picker, then the invitation), "Add to contact set" (a new set), "Block particles" (the fountain they own), calling cards (given, accepted by the demo server, or offered by the resident) and "Share" (their conversation and the inventory) |
| `demo_notifs.rs` | `AURORA_DEMO_NOTIFS` scenario: the notification center's mockup (an IM, a friend online, a teleport and an inventory offer, a burst of five), in do not disturb, with the list or the history open, or with Firestorm's toasts |
| `demo_freeze_world.rs` | `AURORA_DEMO_FREEZE_WORLD` scenario (issue #1154): a prop derezzed and a script's particles started while the photo mode holds the world still; the prop stays and nothing is emitted until the thaw |
| `demo_seat_kill.rs` | `AURORA_DEMO_SEAT_KILL` scenario (issue #746): a resident's seat deleted before the simulator stands them up; they stay where they sat, with what they wear |
| `demo_couple_dance.rs` | `AURORA_DEMO_COUPLE_DANCE` scenario: two residents whose dance draws them metres from their seats, in front of a crowd over the avatar limit, with wings 7 m across if asked |
| `demo_presence.rs` | `AURORA_DEMO_PRESENCE` scenario: the friends' online / offline toasts at one of their six places, above the nearby chat lines, waiting at the top right under an IM card and the open list (shown, or dropped after 3.5 s) |
| `demo_attention.rs` | `AURORA_DEMO_ATTENTION` scenario: the window to the taskbar, then an IM, mentions in nearby and group chat, an object's message, a teleport offer and a script dialog |
| `demo_im_announce.rs` | `AURORA_DEMO_IM_ANNOUNCE` scenario: Nova and Tess in turn start typing IMs to us, then send them; both settings on for the run, or `prefs` |
| `demo_conv_button.rs` | `AURORA_DEMO_CONV_BUTTON` scenario: the Conversations button flashing for a nearby chat line and an IM, nearby chat left out, Reduce motion, its right-click menu |
| `demo_conv_options.rs` | `AURORA_DEMO_CONV_OPTIONS` scenario: tabs of every type (a friend, a group with a moderator, a conference), our lines, a system line, transcript history and offline messages at login, in one chat style; every option on with `on` |
| `demo_delivery.rs` | `AURORA_DEMO_DELIVERY` scenario: a Marketplace delivery landing in Received items with no offer, its card under the bell (one or several), "Show in inventory" and its history entry |
| `demo_muted_chat.rs` | `AURORA_DEMO_MUTED_CHAT` scenario: the demo's blocked resident talking in nearby chat among Nova's lines, and a blocked object, the history hiding, folding or greying the blocked lines (`ChatLine::blocked`, `ui/chat/blocked.rs`) |
| `demo_toasts.rs` | `AURORA_DEMO_TOASTS` scenario: a friend offline then online, two IMs from one resident, a group IM, then the bell list or a click on the IM card (window closed or minimized) |
| `demo_chat_range.rs` | `AURORA_DEMO_CHAT_RANGE` scenario: residents and objects talking from near and from beyond the say range around the agent, the far lines dimmed (`ChatLine::beyond_range`, `ui::colors::beyond_range_alpha`) |
| `demo_compact_wrap.rs` | `AURORA_DEMO_COMPACT_WRAP` scenario (#3137): long nearby chat lines from a long name with a tag, an emote, a long link and an object, to see how the Compact style wraps them (`ui/chat/thread.rs::compact_row`, `ui::emoji::text_rows_continued`) |
| `demo_chatlog.rs` | `AURORA_DEMO_CHATLOG` scenario: history files of the demo account (in its own folder), conversation with history, search, History window on a long file, IMs received offline, long conversation to measure the view |
| `demo_group_error.rs` | `AURORA_DEMO_GROUP_ERROR` scenario: the group chat service failing on our messages, with its copy before the error, after it or never (`world/sent_copies.rs`) |
| `demo.rs`, `demo_land.rs`, `demo_region.rs`, `demo_place.rs`, `demo_eep.rs`, `demo_env.rs`, `demo_sky.rs`, `demo_stream.rs`, `demo_arrival.rs`, `demo_turn.rs`, `demo_asset_server.rs`, `demo_source.rs`, `demo_glyphs.rs`, `demo_tags.rs`, `demo_deform.rs`, `demo_link.rs`, `demo_tangents.rs`, `demo_rez.rs`, `demo_coplanar_layers.rs`, `demo_mesh_body.rs`, `demo_snow_roof.rs`, `demo_snow_drifts.rs`, `demo_snow_spin.rs`, `demo_footprints.rs`, `demo_neon_room.rs`, `demo_lod_fade.rs`, `demo_lod_repair.rs`, `demo_wear.rs` | Demo mode: a local scene that simulates a server (and its replies to "About Land", to the place profiles, landmarks and history of "Places" and to ExtEnvironment, a library of environments for the picker; `demo_sky.rs`: a rainbow or a 22° halo, with stand-in textures); `demo_stream.rs`: objects and textures that arrive in waves (test of the streaming hitches, AURORA_DEMO_STREAM), `demo_turn.rs`: fast camera turns, again and again (AURORA_DEMO_TURN), and `demo_asset_server.rs`, the local HTTP server its `net=` option downloads the textures from, at the round trip of a distant grid; `demo_arrival.rs`: an arrival in a busy region, objects, meshes and animated avatars all around, every asset downloaded from that server, with the times the loading shows what is in front (AURORA_DEMO_ARRIVAL); `demo_source.rs`: how these scenarios read the files of their folder (plain files in every build, files of the cache's format in development builds only); `demo_glyphs.rs`: residents whose title, name and message use the extended characters of display names (AURORA_DEMO_GLYPHS); `demo_deform.rs`: an avatar left deformed by a finished pose, to reset (AURORA_DEMO_DEFORM); `demo_link.rs`: our avatar moved by a stand-in simulator through a simulated link (AURORA_DEMO_LINK: ping, jitter, a vehicle to sit on, optional native flight speed/inertia); `demo_tangents.rs`: a low-poly ball with a normal map baked through its own MikkTSpace tangents (AURORA_DEMO_BUMP=sphere); `demo_rez.rs`: objects and an avatar appearing and leaving in front of the camera, for the rez effect (AURORA_DEMO_REZ_EFFECT); `demo_coplanar_layers.rs`: a worn layer lying exactly on a worn skin, in strips (AURORA_DEMO_COPLANAR_LAYERS); `demo_snow_roof.rs`: canopies in the snow, plain, open at the top, glass and leaves, for the rain's shelter map (AURORA_DEMO_SNOW_ROOF); `demo_snow_drifts.rs`: a pitched roof and a wall in a west wind, where the snow piles up (AURORA_DEMO_SNOW_DRIFTS); `demo_snow_spin.rs`: boxes turning slowly, fast and by a script's steps in the lying snow, and "Snow settles" turned off in rain (AURORA_DEMO_SNOW_SPIN); `demo_footprints.rs`: a trail of footprints pressed in the lying snow, then Footprints turned off for that run only (AURORA_DEMO_FOOTPRINTS_OFF, #4019); `demo_neon_room.rs`: a room with a doorway, a red wall and two emissive neons for the traced global illumination, `closed` and `dark` walling the doorway up (AURORA_DEMO_NEON_ROOM); `demo_lod_fade.rs`: glowing spheres, tori and two Linden trees along a path our avatar walks back and forth, for the smooth changes of level of detail (AURORA_DEMO_LOD_FADE); `demo_lod_repair.rs`: a mesh with collapsed levels of detail and one with heavy levels, as uploaded and repaired, at the distances of the three levels (AURORA_DEMO_LOD_REPAIR); `demo_mesh_body.rs`: a smooth rigged mesh body with stockings made by the demo, worn beside our avatar's own or standing in the world, for the traced light on a body's long curves and folds (AURORA_DEMO_MESH_BODY); `demo_wear.rs`: the rigged mesh assets of a folder worn by our avatar over the hidden system body (AURORA_DEMO_WEAR) |
| `settings.rs`, `keybinds.rs`, `keybinds/layout.rs`, `keybinds/layout/linux.rs`, `keybinds/layout/macos.rs`, `keybinds/layout/windows.rs`, `app/shortcuts.rs`, `theme.rs` | Saved settings (written off the frame thread by `saves.rs`), shortcuts, keyboard layout, read at start and followed while the viewer runs without waiting in the frame loop (the input locale on Windows, `layout/windows.rs`; the keyboard input source on macOS, `layout/macos.rs`; on Linux the XKB keymap of the Wayland compositor or the X server, `layout/linux.rs`) and default movement keys, palette; one-shot viewer commands stay out of held controls, while `build/ui/keyboard.rs` shares the build accelerator table between native keyboard ownership and egui dispatch, including logical letters, per-event modifiers and text/web/media history priority; number-row build tools (Ctrl+1 to Ctrl+5) follow the physical key, as the Legacy Viewer's virtual-key map does, so a layout that types another character on that key still selects the tool; `app/shortcuts.rs` runs the Legacy Viewer's menu shortcuts that reach an existing feature (People on a tab, master mute, double-click teleport, selection outlines, Reset Camera Angles, Focus on / Zoom to Selection) |
| `saves.rs` | The user's files written off the frame thread: each file with saves waiting has a thread of its own (`aurora-save`) that writes them in the order they were asked, a whole-file save (`replace`) dropping that file's saves not started yet, a read-modify-write one (`change`) running after every earlier one, work tied to a file's saves (`in_turn`: the safe graphics backup's steps, on the settings' queue) never dropped; `wait` before the viewer ends and `wait_for` before a file is read back, each with a bound; a file whose thread the system refuses keeps its saves until a later save or wait starts one, never written on the caller but by the exit's `wait` as a last resort; a `ticket` puts a write made by a thread of its own among a file's saves, holding the later ones until it is dropped with no thread waiting for it (the thread that drops it writes them). Used by the settings, the window layout, the inventory cache, the account list, the session marker, the asset blacklist, the tracked regions, the contact sets, the flying state, the omnifilter's last save, the end of a session's social history and the exports and restores of the frame (#3466); a refused write still goes through `save_retry.rs` |
| `file_watch.rs` | Files looked at on a thread of their own, for the frame to notice a change without waiting for the disk, one look at a time: the skin's files every second (`ui/skin.rs`), the PC's list of saved interfaces every 2 seconds (`ui/toolbar/saved.rs`) |
| `tolerant.rs` | Forward-compatible reading of saved files (settings, account catalogue, HUD sizes, skin): a value this build does not understand costs that value only; a newer build's `settings.json` is written back with what this build does not know; `<name>.newer-backup.json` keeps a repaired file |
| `gpu_driver.rs` | Is the graphics driver recent enough: NVIDIA's version against a written minimum, any vendor's install date (Windows registry) against 24 months; offline, a driver it cannot read is never old; the vendors' download pages |
| `graphics_presets.rs` | The five graphics levels of Preferences › Graphics (the quality settings each one writes, from the Legacy Viewer's featuretable; the level whose settings match, or none: "Custom") |
| `ui/options.rs`, `ui/options/cx.rs`, `ui/options/pages.rs`, `ui/options/pages/` | The preferences window: a sidebar of pages in sections (Aurora, the modified settings, World and rendering, Communication, Interface, Controls, System) with the search of every setting at its top, the page's tabs, its rows in two columns, the footer (reset everything, reset the page with an Undo, Close). `cx.rs` is the engine of the rows: one declaration per setting (`Cx::row`, `toggle`, `slider`, `combo`, `choice`…, with the settings it edits as `field!` paths) draws it, marks it when it differs from its default (a dot that resets it), finds it for the search (words starting the name, help or choices, accents folded), lists it among the modified settings, counts it for the sidebar and resets it with its page; `subs` puts rows behind the cog of the row before; `borrow` draws, on another page, the rows of a page that edit given settings (only drawn there: the search, the counts and the resets keep them on their page), which Accessibility uses to gather the settings that help to see, read and hear. `ui/options/scale.rs` shares physical gesture references between interface zoom and text resizing, retaining each setting's limits, mapping and units; numeric entry commits before applying the resize. Numeric fields reserve a font- and locale-aware slot shared by their display and text editor; named levels and volume percentages reserve their longest label so changing values does not move the slider rails. `pages/` holds one module per page; a test checks that every setting of the former pages still has a row, and that a setting has one page |
| `ui_sound.rs` | Catalogue of the interface sounds (Firestorm's UISnd*), per-sound settings |
| `oiia/`, `app/spinning_cat.rs`, `scene/spinning_cat.rs`, `ui/spinning_cat.rs` | The spinning cat, an easter egg of Aurora's own behind a key sequence, local to this viewer. `oiia/konami.rs` watches the keys without taking them; `oiia/mod.rs` holds the warning, the show and its clock; `oiia/show.rs` turns a moment of the music into the cat's pose, the circle and the look of the view (a look of its own per phrase of a drop; it flashes on purpose, behind its warning, and its tests hold the calm show of the Reduce motion setting to no flash at all); `oiia/video.rs` is the cue sheet of the video the music plays from (YouTube's player in the video window of `ui/chat/previews.rs`, which reports where the video is through `link_preview::video_time`; the viewer holds none of the music, and there is no show without the video); `scene/spinning_cat.rs` draws the cat (a bundled glTF, its morph blended on the CPU), the cats circling it and the circle on the ground; `ui/spinning_cat.rs` the warning and the Stop button |
| `keywords.rs` | Keyword alerts in chat and IMs (#674, the Legacy Viewer's FSKeywords): the settings of Preferences › Chat › Keyword alerts and the matcher installed process-wide (`set`); the world asks `matches` when a line arrives (`World::keyword_alert` in `world/attention.rs`: sound and system notification), the chat asks `ui/colors.rs::keyword_color` when it draws one |
| `spelling.rs`, `spelling/words.rs`, `spelling/dictionaries.rs`, `spelling/tests.rs`, `assets/dictionaries/` | Spell checking (#675, the Legacy Viewer's LLSpellChecker, SpellCheck / SpellCheckDictionary): `SpellSettings` (on, main dictionary, extra ones), the ten bundled Hunspell dictionaries and the Second Life glossary (gzipped into the exe by build.rs), imported ones and the user's added / ignored words in `<config>/dictionaries` (Legacy file names). spellbook (pure-Rust Hunspell) dictionaries are built and the suggestions computed on one `aurora-spelling` thread; the fields check their words on the interface thread through a per-word verdict cache (`misspelled`), the suggestions prepared as soon as a word is marked. `words.rs` is the Legacy word scan (3 characters or more, contractions), without digits, `_` or addresses. |
| `autoreplace.rs`, `autoreplace/tests.rs`, `assets/autoreplace.xml` | Auto-replace (#675, LLAutoReplace / LLAutoReplaceSettings, AutoReplace): the lists in their order in `<config>/autoreplace.xml` (Legacy LLSD format; the bundled Abbreviations and Spelling Corrections until changed), read and saved on threads; `after_space` replaces the keyword before a typed space; single lists import and export in the Legacy format. |
| `dof.rs`, `app/dof.rs`, `ui/options/pages/graphics.rs` | Depth of field: settings, focus distance and its transition, the lens of a frame (`aurora_render::DepthOfField`); the focus point (camera, pointer, click, lock), its "Show focus point" triad (`dof::focus_mark`, drawn by `App::draw_focus_point`) and `AURORA_DEMO_DOF`; the photo's own lens over it (`PhotoDof`: aperture from f/0.5 to f/128, focus, a largest blur and quality that are Preferences' until chosen in the photo window or in Phototools, and its bokeh, `Bokeh`: highlights, sides and rim, neutral by default); the Preferences › Graphics group. The effect itself is `aurora-render/src/dof.rs` with `shaders/dof.wgsl`; the photo's highlights are `bokeh.rs` with `shaders/bokeh.wgsl`, between its blur and its composite: the lights out of focus found per small tile, each drawn as a disc of the lens's opening (`shaders/iris.wgsl`, joined to both). What is a light comes from the scene, not from how bright a pixel is: `scene/lens_lights.rs` lists the faces that glow, are full bright or emissive, and those of light prims (`DrawLists::lens_lights`, only while the photo's or the demo's Highlights are over 0), which the renderer draws once more into a mask (object.wgsl `fs_lens_light`); only a glint, many times brighter than white, is told by its brightness; the circles it leaves out as too small to show are told in the window's pixels (`DepthOfField::pixel`), so that a photo is blurred like its viewfinder whatever its size |
| `motion_blur.rs`, `app/director.rs` (`motion_blur_frame`), `ui/options/pages/graphics.rs` | Motion blur, Aurora's own: the Preferences › Graphics setting (strength as a share of a sixtieth of a second), the Director's shutter angle at the film's rate (`Director::motion_blur`, its Look tab) and the blur of a frame (`aurora_render::MotionBlur`); `AURORA_MOTION_BLUR`. The effect itself is `aurora-render/src/motion_blur.rs` with `shaders/motion_blur.wgsl` |
| `settings.rs` (`RayTracingSettings`), `graphics_presets.rs`, `ui/options/pages/graphics.rs` | Ray tracing (Preferences › Graphics › Light): the sun shadows' switch and, behind its cog, the local lights' shadows, the indirect light and the reflections (experimental), the two shadow softnesses and how many lights cast traced shadows; the shadows on by default, in High and Deluxe, off in Potato, Low and Medium (`graphics_presets::Effects::ray_tracing`; settings version 45 turns them on once); the group says why a card or a VR run cannot trace (`aurora_render::RayTracingSupport`); turned on, they need no other device (it has its ray queries from the start) and the renderer makes its ray tracer on a worker thread; `AURORA_RT_SHADOWS`, `AURORA_RT_LIGHTS`, `AURORA_RT_GI` and `AURORA_RT_REFLECTIONS` force the options for a launch. The effect itself is `aurora-render/src/rt_shadows.rs` with `shaders/rt_*.wgsl` |
| `world/env_edit.rs`, `ui/env_editor.rs`, `app/env_editor.rs`, `world/env_apply.rs`, `app/env_apply.rs`, `world/windlight_presets.rs`, `ui/sky_beacons.rs` | Sky and water editors (LLFloaterFixedEnvironment): the settings map kept as loaded with only the edited keys written back (`env_edit.rs`, also the Windlight XML import), the window with Firestorm's panels (`ui/env_editor.rs`), opening on a snapshot or an inventory item, saving through UpdateSettingsAgentInventory and "Apply only to myself" (`app/env_editor.rs`); the edit slot (ENV_EDIT) is in `world/eep_env.rs`; the day cycle editor (LLFloaterEditExtDayCycle): tracks and key frames with the floater's rules (`world/env_day_edit.rs`), the window with its timeline and the frame panels of the sky and water editor (`ui/env_day_editor.rs`), loading items, frames and tracks, saving and applying (`app/env_day_editor.rs`), the Windlight day import (`env_day_edit.rs`) and its parcel and region contexts (About Land's "Custom"); applying to the parcel or the region (`world/env_apply.rs`: canAgentUpdateParcelEnvironment, the item's flags, a sky or water wrapped in the current day like createDayCycleFromEnvironment, the local textures check; `app/env_apply.rs`: the ExtEnvironment update of the asset or of the settings inline and its answer, the editors' parcel and region contexts, a new day from the default day asset, whose settings map `scene/settings.rs` keeps, the parcel context following About Land's environment, SettingsMakeNoTrans); Firestorm's Windlight presets built in for the day import (`world/windlight_presets.rs`, `assets/windlight/windlight.zip`); the sun and moon beacons (`ui/sky_beacons.rs`, the `sun_beacon` / `moon_beacon` settings) |
| `snapshot/`, `ui/snapshot.rs`, `app/snapshot.rs` | Photos (LLFloaterSnapshot): `snapshot/mod.rs` holds the pure rules (proportions, resolutions up to 7680 and typed sizes up to 15360 a side and 16K widescreen in all, file names like the Legacy Viewer's, tile plan and off-centre tile projection, the GPU time a pass may take (`GpuCost`: a pass a driver would end past its time limit reads back black), focal length ↔ field of view, settings), `save.rs` writes the file on a worker (PNG row by row with its progress, JPEG, BMP, `.part` then rename), `gallery.rs` lists the latest photos of the folder, `reel.rs` the session's photo reel (the last ten photos whatever their destination, its own PNG copy of every photo in a locked session folder of the cache under the account (`accounts/<id>/photo-roll/<session>/photos/`), deleted when the session ends and swept at start for every account, what deleting one does, the size one is sent again at), `inventory.rs` turns a photo into a texture for the Photo Album (power-of-two sizes, name and description, JPEG 2000 on a worker), `profile.rs` posts one to the profile feed (session cookie from the OpenID cookie, upload configuration, multipart form, 303) with `profile/demo.rs`, the local web profile of the demo and the tests, `quality.rs` the "Photo quality" (the graphics raised for the photo, the user's values set aside), `light.rs` the quick light (time of day, exposure, clouds, worn lights for the photo only), `viewfinder.rs` the viewfinder's logic (display levels, the autofocus that hunts and locks, the zone kept sharp, the distance and exposure scales, the synthesized focus beep, its settings), `looks.rs` the photo's filter (issue #969: three families shown as tabs, the Legacy Viewer's photo filters, Aurora's looks by section and the user's 3D tables, by id, name, description and search; the setting and its strength, placed on the live view's frame or on the part of the photo drawn, drawn by `aurora_render::looks`), `luts.rs` the library of the user's .cube tables (copied into the configuration folder on import, several at once, read on a worker), `lut_packs.rs` the creators' LUT packs built into the executable (`assets/photo-luts/`, shown above the user's tables under the creator's name), `knobs.rs` the sliders of Aurora's looks (the numbers of their operations each changes, kept per look in the settings), the stack of looks in `looks.rs` (up to 8 layers, the renderer's limit, each on or off at its strength; a click adds one, or swaps the chosen one with Replace on; a drop puts one at its place), `look_thumbs.rs` which of the catalogue's pictures to draw and when to take a new still, `isolate.rs` the photo's isolation (issue #977: our avatar alone or the whole avatars and linksets chosen, the empty background of a cut-out photo, read by the scene as `object_flags::PHOTO_HIDDEN`, by the particles, name plates and water effects, and by the renderer as `FrameParams::cutout`); `ui/viewfinder.rs` is the viewfinder (Preferences › Aurora › Photo window, the default): masks and guide, top bar, light, histogram, level, AF point and face box, distance scale, bottom bar of dials, dock, quick menu, help and the drawer that holds the panel's settings in three tabs (`SnapshotUi::drawer`; its filters have their own panel), and `ui/viewfinder/controls.rs` its on-screen controls (the lens ring, the AF choices, the camera pad with its sticks, zoom rocker and tilt, the self-timer's countdown), `ui/viewfinder/looks.rs` its filter panel around `ui/looks_editor.rs`, the filters editor the photo window's Filters section shares (the active effects as cards, closed or open to their strength and sliders, dragged to reorder through `widgets::reorder` with their places shown while one is held, Alt + arrows and the ⋯ actions without a mouse, taken out by a drop on the catalogue; the effects catalogue with the Legacy / Aurora / LUTs tabs, Aurora's sections, a search over all three, tiles with their pictures and descriptions, the one pointed at tried live, dragged in or clicked, Replace, the tables' import and bin) and the before / after line over the frame, `ui/viewfinder/side_panel.rs` the place, width, title and scrolling its panels share, `ui/viewfinder/light.rs` its light panel (the window's Light section alone, opened from the dock), `ui/viewfinder/presets.rs` its camera presets panel (the list applied with a click, the save form with the anchor and the parts kept, the anchor object chosen in the scene through the isolation's picking), `ui/viewfinder/isolate.rs` its isolation panel and the choosing in the scene (`app/photo_isolate.rs` turns a click into a choice and names what is under the pointer with `Renderer::request_drawn`; a frame that draws a part of a photo is laid out with the isolation its shutter found, `Job::isolation`, the panel's put aside for it, and the photo mode closed meanwhile closes once the photo is complete, `App::photo_closing`), with `app/viewfinder.rs` asking the depth under the AF point (`Renderer::request_pick`), the avatar's face it takes, the beep, the two-stage shutter, the keys and the wheel; the renderer counts its histogram (`aurora-render/src/histogram.rs`) and paints its focus peaking in the depth of field's composite; `ui/snapshot.rs` is the window anchored on the right (or the Legacy Viewer's floater layout, Preferences › Aurora) and the full-frame view (mask, guides, strip), with the price dialogs of the inventory; `ui/photo_reel.rs` is the reel on screen (the viewfinder's floating tray (the photos shuffled as loose prints, the newest on top, pulsing when one lands; a click opens the quick view, Shift+click the newest photo's folder; dragged anywhere and kept in `snapshot::viewfinder::Prefs::reel_at`, the card's photo flying to it in an arc wherever it is) and the window's row, the quick view with its filmstrip, the photo sent again, the delete confirmation), with `app/photo_reel.rs` (thumbnails, copies and pictures read on workers, a photo sent again held like a freeze frame, deletion to the Recycle Bin and the inventory's Trash) and its demo `app/photo_reel/demo.rs`; `app/snapshot.rs` asks the renderer for the photo frames (preview, tiles, freeze frame), stitches them and starts the save or the upload (`NetCommand::UploadAsset` with `upload::Kind::Snapshot`); `app/picture_order.rs` says once that a photo, a 360° picture or a film was made with the Standard order of transparent surfaces, while the video memory has no room for the exact one (`RenderStats::blend_exact_refused`, `scene/blend_order.rs` `set_exact_refused`); one text says it together with ray tracing where the picture was made without that too (`Lacks` in `app/picture_order.rs`, `AsideNotice` in `app/busy_pause.rs`), and an outfit batch is told once, not for each photo; `ui/viewfinder/quick_menu.rs` the quick menu: its rows of choices and its tiles as data, what a click on each does, and their drawing; `ui/viewfinder/dock.rs` the dock: the list of its buttons, what each does, which are hidden (`viewfinder::Prefs::hidden_buttons`), its columns and its right-click menu. |
| `ui/appearance.rs`, `ui/appearance/items.rs`, `ui/appearance/gallery.rs`, `world/appearance.rs` | Appearance window, gallery / outfits / worn, editing and Save as dialog; menus of the items and of the gallery, save / delete confirmation, image choice, renaming; attachment points / HUD, profile and original; rules for changing the COF, saving through links, protection of the body parts, offline scenario |
| `ui/appearance/stamp.rs` | When what the Appearance window shows changed: two stamps, the outfits (My Outfits, its groups and outfits, what they hold and the originals they link to) and the Current Outfit (with its base outfit), and when each covered folder last moved, followed through the folders' records and the items' journal (`Items::changed_since`), so that the window's caches are not built again at every change of the inventory |
| `ui/appearance/showcase.rs` | Aurora's outfit gallery (Fider #447; Preferences › Aurora › Outfit gallery, the Legacy tiles of `appearance.rs` otherwise): the rail of collections (all, favorites, no picture, the folders of My Outfits) with its cached counts, the grid of square cards drawn only where in sight (one row pitch) with the star and the hover actions gated by `gallery::menu_rules` and RLVa, the no-picture banner, and the preview of the picked outfit (picture, path, outfit menu, Wear / Add / Edit or Take off, items by section, Copy outfit list); widens the window once, folds the rail into a menu and leaves the preview to the selection card as the window narrows |
| `snapshot/painting.rs`, `snapshot/painting/lamps.rs`, `snapshot/sum_plan.rs`, `app/painting.rs`, `app/exposure.rs`, `ui/viewfinder/open_shutter.rs`; in `aurora-render`, `picture_sum.rs`, `light_trail.rs` | Light painting in the photo mode (Aurora's own; "Open shutter" in the interface, `painting` in the code, the renderer's part `picture_sum`). `painting.rs`: the brush, the strokes in global metres, their changes and the way back; nothing of them is saved nor sent. `lamps.rs`: a stroke as lamps 5 cm apart (480 at most, further apart past that), each as strong as the length it stands for, and the pieces of its trail. A frame cannot be lit by hundreds of lamps with their shadows, so `sum_plan.rs` spreads them over frames of a frozen world, eight at a time: the scene is a frame like any other, then a base and one frame per eight lamps are drawn plainly (no ray tracing, no volumetric cloud, nothing of the frames before, one jitter and one noise: `SumStep::plain`), and what each has more than the base is added up, in linear light, before the depth of field (`picture_sum.rs`). `ViewSum` does it behind the picture the view shows, with a few lamps for all of them while the camera moves; `PhotoSum` over the frames of each part of a photo. While the light is added up nothing else may change (`Canvas::exposing`): no asset uploaded, no media drawn, no reflection probe captured, shadow maps at full strength at once (`LightView::steady`), a studio light below zero giving nothing in the frames compared, as it takes from the scene alone (`PaintedFrame::lit`), and between the frames of a photo the effects hold too. `light_trail.rs` lays the trail over the result with the depth of the scene and the lens's blur. `app/painting.rs`: the pointer, the wheel and Escape, and the view's frame; `app/exposure.rs`: a photo's frames, asked one after the other by `app/snapshot.rs` (`SnapshotSpec::more`: nothing is read back before the last). Torches get shadow maps of their own on top of the user's limit (`PhotoLight::painted_torches`). In the Avatar Studio the strokes are measured from its podium (`placed_lights::Space`), as the poses of a strobe (`Moment::on`), and it has a painting and a recording of its own (`SnapshotUi::show_exposed`). Not under @setenv nor @setsphere, in a 360° photo nor on a transparent background |
| `snapshot/strobe.rs`, `snapshot/strobe/plan.rs`, `scene/replay.rs`, `app/strobe.rs`, `app/exposure.rs`, `ui/viewfinder/strobe_page.rs`; in `aurora-render`, `strobe.rs` | Strobe in the photo mode, the other page of "Open shutter" (Aurora's own): a few seconds of a dance recorded, then several of its poses in one photo. `strobe.rs`: how it is shown, and the recording, in memory only: 30 moments a second for 10 s at most, of four avatars at most, each with its place, the joints of its skeleton and of the animated objects it wears, and the bend of its flexible prims, as the frame drew them; past 64 MB half of the moments go. `replay.rs` reads a moment from the scene (`Scene::figures`) and puts one back in the frozen world (`Scene::set_replay`), or takes the avatars away with all they wear: the palettes and `World::replayed` change for the frame, the objects never do. In the Avatar Studio, whose stage follows our avatar, the stage is placed by the avatar's own place (`Scene::object_transform_own`), not by the pose put back. `plan.rs`: a picture takes a frame without the avatars (`Figures::Gone`), then one a pose; `ViewStrobe` makes one after the other behind the picture shown while the camera moves (each from the place of its first frame, `Tripod`) and keeps the last at rest, `PhotoStrobe` makes one for each part of a photo. The frames have one jitter, one noise and one clock (`renderer.rs` `begin_compared`, shared with light painting) but are drawn as a photo is, traced light and clouds included. `strobe.rs` of the renderer joins them: Solid takes the nearest body, else the pose that changes the pixel the most (the shadows), before the depth of field, with a depth of its own; Ghosts lays them one over the other after it. A body is told by the depth of what is solid, which does not depend on the order of the see-through faces. `app/strobe.rs`: the recording, the view's frame and the camera |
| `snapshot/true_lens.rs`, `app/true_lens.rs`, `app/exposure.rs`; in `aurora-render`, `lens_points.rs`, `true_lens.rs` | True lens in the photo mode (Aurora's own): the blur of the depth of field, made as a lens makes it. The depth of field of `dof.rs` blurs one picture by its depth: it has nothing to show behind what is blurred, nor two distances in one pixel (hair, glass, a mirror). Here the scene of a frozen world is drawn from 32 to 256 points of the opening, each aimed so that what is in focus stays in place (`aim`), and the pictures are averaged. `lens_points.rs`: the points, spread evenly up to the rim, their share of the light (the rim's setting) and the patch each stands for. Each picture has a small blur of its own (`left`), as wide as the gaps between two of them, so that few are enough. `true_lens.rs` of the renderer sums them up in linear light, in two steps of 16 bits; with the bokeh's highlights, the lamps of each picture are found (as in `bokeh.rs`) and drawn over the exact patch of the lens it stands for, so that a disc is even and its edge clean. A pixel of a mirror counts as far as what it shows, one of hair as the hair, and a lamp behind hair as itself. `ViewLens` makes the view's picture once the camera rests: 32 points, shown together, then all of them behind it; the quick blur shows while anything moves. A photo is taken from every point, part by part, through `Exposure` like a light painting; `Pace` says how long. The lens is smaller where something would stand in it (`room`). Not with a light painting nor a strobe, in 360°, in an outfit's photo, nor while RLVa holds the camera |
| `snapshot/placed_lights.rs`, `snapshot/kept_lights.rs`, `app/placed_lights.rs`, `snapshot/placed_lights/cloud.rs`, `ui/viewfinder/placed_lights.rs` (`head.rs`: the head of a light's row), `scene/light_beam.rs`, `scene/bokeh_lights.rs` | The studio lights of the photo mode, of the Avatar Studio and of the world (Aurora's own; "placed lights" in the code, "studio" being the Avatar Studio's): up to eight bulbs, spots, softboxes or bokeh lights around, in this viewer only. A bokeh light (`Kind::Bokeh`, `cloud.rs`) is a cloud of small points behind the subject, which lights nothing and counts as one of the eight: `PlacedLights::glows` gives the frame's points, each in a place of its own whatever their number, and `scene/bokeh_lights.rs` adds them to the draw lists as small full-bright balls, to the lens's mask (`DrawLists::lens_lights`) while it draws discs, and to the reflections; no shadow, no probe. A light that becomes one goes behind the subject, and back when it is one no more (`PlacedLight::become_kind`). `SnapshotUi::placed` has them all; each says what it stays with (`Stays`: a place of the world, our avatar's body, or the Avatar Studio's podium) and is measured from it (`Space`), and `Stage`, the world or the Avatar Studio in this frame, says which are around. Those of the Avatar Studio are counted apart, and stay on the same side of the avatar wherever it is opened again; the light the page shows and "Only studio lights" are the stage's own too, exchanged as the Studio opens and closes (`App::placed_stage`). They shine while the photo mode, their window (toolbar `studio_lights`, World › Photo and camera) or the Avatar Studio is open; one kept on (`PlacedLight::keep`) shines at any time, in the Director's track and films too, where no other does (`app::placed_lights::shine`), with Preferences' shadows, and `snapshot/kept_lights.rs` saves it: one file per account and per grid (`studio_lights-<grid>.json`), in the settings backup, never written over when it could not be read. Past eight around, the nearest shine. Outside the photo mode and the Avatar Studio a softbox casts a spot's plain shadow, but with ray-traced lamps (`App::placed_soft`): the filter below is too slow for a light that stays on. A softbox is a spot with a size (`Projector::light_radius`), whose shadows are soft, and with no texture. Their filter is in `aurora-render`, `shaders/softbox_shadow.wgsl`: joined to the common shader and compiled in only for a frame that has a softbox (`ShaderPaths::SOFTBOX`), it runs once a pixel, before the lights, for the lamps whose light counts there (`softbox_prepare` in `shaders/common.wgsl`); tests on the GPU in `softbox_shadow_tests.rs` and `softbox_share_tests.rs`. A brightness below 0 takes light away (`PlacedLight::darkens`): the frame's light has a colour below zero (`PointLight::takes_light`), gives no highlight (`lamp_glint` in `shaders/common.wgsl`), and what it takes is summed apart from what the others give (`lamp_given`), then dims all the light of the surface, of the fog or of a traced hit by its share, hue kept, but for the face's own glow (`darkened`, once all the surface shows is summed: what it mirrors, the caustics, the wet and the snow; `hit_left` in `shaders/rt_light.wgsl` for a hit); the reflections laid over the image later take the same share from the G-buffer (`metal_and_left`, `gbuf_steps` in `renderer.rs`, while such a light shines only); it never casts a traced shadow (`lamp_casters.rs`), its map does; tests on the GPU in `shade_light_tests.rs`. `snapshot/placed_lights.rs` their data, the place around the subject the sliders show, the colour temperature and the frame's light each gives; `app/placed_lights.rs` when they shine (never under @setenv nor @setsphere), the move handles and Escape; `ui/viewfinder/placed_lights.rs` their page of the light panel, and the window with the same page; `scene/light_beam.rs` the round image a spot projects. A spot may project a texture instead (`LightTexture`): the light keeps the inventory item or the local image, never the asset, which `app/placed_lights.rs` looks up each frame by the shared rule (`actions::light_texture`: one the agent may copy), and the round beam stands in until it is there. `demo_light_texture.rs` is the demo's. Or a gobo built into the viewer (`snapshot/gobos.rs`, files in `assets/gobos/`), kept by its name, which the picker shows in a tab of its own under its maker's (`ui/texture_picker/gobo_tiles.rs`) and `scene/textures.rs` makes from its file, never asking the grid (`made_picture`). `scene/lights.rs` puts them before the world's lights, over the user's maximum, and gives the spots the first shadow maps (`snapshot::light::projector_budget`); a camera preset keeps those around in the frame of what holds its camera (`camera::presets::LightFrame`), and takes the place of those that are not kept on (`PlacedLights::give`). "Only studio lights" (`PlacedLights::only`, `App::placed_only`) leaves the world's lights out of that list (`LightView::world_lights`) while the studio lights may shine, with one placed or not; the reflections are drawn again when it changes, and a preset keeps it with the lights |
| `app/photo_inventory.rs` | The inventory over the photo mode (issue #2349, Aurora's own): when it shows (asked for over the picture, with a flag of its own beside `Panels::inventory`; or its windows outside the viewer's alone), the dock's button and the shortcut, `@showinv` and the outfit's square photo mode, which keys the viewfinder hears, Escape (the inventory closes before the photo mode), and photos from the viewfinder without the interface. The texture library's previews come with it; what else it opens waits behind, and the viewfinder says so. With the inventory on a second screen, what it opens since shows over the picture, not what was open before. It draws with `App::inventory_windows` (`app/inventory.rs`), as the ordinary frame does, between two `ui::widgets::set_photo_windows`, which puts the windows above the viewfinder's controls (`PhotoWindows`), in the room `App::photo_windows_room` leaves beside its dock |
| `app/photo_edit.rs` | The Build tools over the photo mode (Aurora's own): Edit is on there exactly when `BuildTool::open` is true. `PhotoEdit` puts the tools away as the photo mode begins and gives their windows back as it ends; the dock's button and Build's shortcuts turn Edit on and off, `@edit` and the outfit's square photo mode; who takes Escape, what the photo leaves out, the lens it keeps, and the windows Build opens behind |
| `app/build_windows.rs` | The Build windows, their shortcuts and their marks over the world: one function for the ordinary frame and for the photo mode's |
| `snapshot/portrait.rs`, `ui/appearance/portrait.rs`, `app/outfit_portrait.rs`, `app/outfit_hd.rs` | The outfit's auto portrait and square photo mode (Fider #447): `snapshot/portrait.rs` the choices (framing, pose, angle, backdrop, light, kept in `Settings::outfit_portrait`), the framing from the drawn joints (`frame`: level camera from the front, three-quarter or profile, the part chosen filling the square with a margin), the backdrop colours and the flattening of the cut-out photo; `ui/appearance/portrait.rs` the window (live preview, choices, Take / Use / Retake, wear the outfit first, put the previous one back) and the viewfinder's banner and helpers; `app/outfit_portrait.rs` the session: camera and isolation saved and restored, `isolate::Mode::Own` (studio backdrop) or `Mode::OthersHidden`, a local poser layer (`ik_edit::poser::standing_pose`), the studio light through the photo's light (`photo_light`), the 256² previews (`Purpose::Portrait`) a few times a second only while it is open, and the photo to the free thumbnail through `inventory_thumbnail`; `app/outfit_hd.rs` the optional paid HD picture: its offer (`hd_offer`: the texture upload price and the balance), the confirmed photo reduced and encoded on a worker, uploaded into the outfit's folder (`HD_PICTURE_DESC`, found by `world::appearance::outfit_hd_picture` for the showcase's large preview), the older ones moved to the Trash; the batch portraits' pictures queued one after the other and counted for its summary (`BatchTally`) |
| `ui/appearance/batch.rs`, `app/outfit_batch.rs` | The outfits' batch portraits (Fider #447): `ui/appearance/batch.rs` the window (the outfits to tick, the auto portrait's choices, what is going to happen, then "Photo i of n…", each outfit's state, Pause and Stop); `app/outfit_batch.rs` the steps: each outfit worn like the gallery's Replace, at least `MIN_GAP` after the last change, its loading waited for (`load_step`: the outfit write, the Current Outfit, every item worn, a new appearance, `Scene::own_look_complete`), then the photo through the auto portrait's session without its window (`App::outfit_portrait_batch`) and the free thumbnail, and the starting outfit put back at the end |
| `ui/appearance/folders.rs`, `world/outfit_folders.rs` | Folders of My Outfits grouping outfits (#1002): the Legacy subfolder rules (plain folders, old-style outfits, four levels), the outfit tree in list or gallery order with the filter, the folders kept loaded; group rows and gallery sections, their menu, Move to folder, New / Rename / Delete dialogs, all sent as inventory mutations (moves as MoveInventoryFolder). Move destinations scroll within the viewport with New folder pinned below; inventory outfit/group drops share these move rules and retain inventory protection checks (#1485). |
| `world/night_sky.rs`, `demo_night_sky.rs`, `aurora-render/src/stars.rs` | The night sky (Preferences › Graphics › Environment, "Night sky"): `night_sky.rs` turns the star catalogue into the region's sky each frame (the real sky seen from the latitude of a preset city or a custom one, its hour from the region's sun and its season from today's date, with the stars' brightness gain, or the Legacy Viewer's slow turn about the vertical); `stars.rs` decodes `assets/stars/stars.bin` and `milky_way.bin` (Tycho-2, BSD-2-Clause), makes the Legacy Viewer's 1,000 random stars and sorts both into the cube-map cells of the frame's storage buffer 24; `demo_night_sky.rs` is `AURORA_DEMO_NIGHT_SKY` (the stars at midnight, the camera looking at the sky) |
| `aurora-render/src/curvature.rs`, `scene/water.rs` (`void_reach`), `demo_horizon.rs` | Planet curvature (Preferences › Graphics › Sky and environment, Aurora's own, off by default): the world drawn on a planet of the chosen radius (the Earth's by default) so that open water ends at a real horizon. A projection only: `apply_curvature` in `shaders/common.wgsl` lowers every position on its way to clip space by d² / 2R from the main camera (`eye_clip` for the objects, terrain and pickers, `world_clip` for water, particles, impostors and the rain), and `world_from_depth` and the click picks (`PickPixel::world`) raise what the depth gives back by the same drop, so lighting, shadows, fog, the waterline and the simulator keep the flat region; the void water's slabs reach past the horizon as graded grids on the region cells' lines, crack-free against them (`scene/water.rs` `slab_lines`); the planar water reflection is drawn with the bend negated, which its z mirror turns into the flat world's reflection bent down; HUD and impostor frames are flat, the volumetric clouds' shell takes the same radius and goes on under eye level where the sea leaves sky (`clouds.wgsl` `meets_sea`). `AURORA_DEMO_HORIZON` shows it over the demo's sea |
| `far_terrain/`, `app/far_terrain.rs`, `ui/far_regions.rs`, `aurora-render/src/far_terrain.rs`, `aurora-render/src/far_objects.rs`, `demo_far_terrain.rs` | Far terrain (Preferences › Graphics › Sky and environment, Aurora's own, off by default): the land past the draw distance. `world/worldmap.rs` `want_around` learns the regions around (MapBlockRequest, once the agent has arrived, a block a second at most, the nearest first, each once an hour, in the 64-region requests of `LLWorldMap::updateRegions`; a request no region came back for is asked again after 10 s, then 30 s, after the blocks not asked yet); `far_terrain/heights.rs` keeps a 33 x 33 grid of each region's received land in the cache store (folder `terrain`, named by grid and region, versioned); `far_terrain/survey.rs` what was seen of the regions from above (`aurora-render/src/far_survey.rs`, `far_survey.wgsl`: squares of 64 m drawn straight down while loaded, the ground and four cuts over it, without what hangs in the air; `Scene::survey` lists what is drawn), kept beside the heights; `far_terrain/objects.rs` light copies of the objects (`Scene::far_objects` lists what is drawn of a loaded region a few objects a frame, one thread of its own simplifies it, `Limits` sets how much a machine draws, `aurora-render/src/far_objects.rs` draws one mesh a region, the biggest objects first), kept there too; `far_terrain/saved.rs` lists what is kept on the grid and deletes a region (the Saved regions window, `ui/far_regions.rs`); `far_terrain/tiles.rs` is the seam to the map pictures (`TileSource`; the grid's through `ui::map_tiles::fetch` and its disk cache); `far_terrain/tree.rs` a quadtree whose levels are the map server's, up to 16 regions a side; `far_terrain/build.rs` makes a patch on the rayon pool (heights, or flat land told from sea by the picture, and a BC7 picture). `aurora-render/src/far_terrain.rs` keeps up to 512 patches on the GPU, culls them and picks one of four levels of detail in a compute shader (`far_terrain_cull.wgsl`: frustum, reach, horizon of the curved planet, error in pixels) and draws them, then the blocks of what stands on them, last in scene pass A through `world_clip` (so with the curvature) with the terrain's light, haze and fog (`far_terrain.wgsl`). The real terrain, drawn whole however far it is, keeps its place chunk by chunk (`Scene::land_chunks`), and the blocks come in over it past the draw distance, dithered; the points read back from the depth that are the far terrain's are refused (`FarFrame::covers`), so nothing there is hovered or clicked. Hidden under RLVa `@showworldmap` and `@showminimap`. Not drawn in the probes, the mirrors, the planar water reflection, the shadows nor the second camera |
| `world/outfit.rs`, `aurora-net/src/session/attach_queue.rs`, `demo_outfit_restore.rs` | Outfit restore at login (LLAppearanceMgr::updateAppearanceFromCOF): COF and items fetched, the region's own restore waited for until it is quiet, the other objects requested, those the region takes off asked for again with their COF link kept, no COF link removed by an unrequested detach before the COF is read (mAttachmentInvLinkEnabled), one retry at 30 s; objects a COF change links before their items are known worn once fetched; attachment requests leave one at a time, a limited number waiting for their object (eight at first, more as objects arrive, half after a simulator refusal, which also pauses the queue) (LLAttachmentsMgr::requestAttachments); `AURORA_DEMO_OUTFIT_RESTORE` |
| `world/avatar_cache/`, `aurora-net/src/objects.rs` (`encode_compressed`), `demo_avatar_cache.rs` | Avatars drawn from a cache while the region sends them: their look and what they wear (Aurora's own; the Legacy Viewer shows a cloud and waits for the region). `capture.rs` keeps each avatar's last appearance (shape, bakes, hover height) and what it wears once it is whole (our outfit restored, or everything another's appearance lists), HUDs left out, each prim as a compressed ObjectUpdate stripped of name values, text, media, sound and particles, with its glTF overrides; `file.rs` is the sealed per-avatar file of the asset cache (`objects/<avatar>.look`, LRU and Clear Cache included); `mod.rs` reads it on a thread of its own, draws the kept look until the region's appearance comes (`World::shown_appearance`: never read as the region's by the COF checks or the list of worn objects), plays the animations our worn objects' scripts played on us while their copies are drawn, until the region lists them, draws copies (client previews, not clickable, never counted as worn) of the objects not there yet, ours by inventory item of the Current Outfit, the others' by the object ids their appearance lists, and hands each over when the region's object is drawn (ours 120 s at most, another's as long as the region lists the object); the `avatar_cache` setting (Graphics); `AURORA_DEMO_AVATAR_CACHE` |
| `ui/appearance/json.rs`, `world/outfit_backup.rs` | Outfit backup to JSON (#2115): Export to JSON and Import from JSON in the Appearance gear menu; native file dialogs, bounded reads, parsing and atomic writes on a worker; versioned recipe of inventory references (item UUIDs, clothing layer order in the link descriptions cut to the server's 127 bytes, gestures, attachment points), no asset copies; import confirmation with an editable name, missing originals fetched then listed, partial import only on an explicit choice, an empty or fully unavailable backup refused; the new outfit is created and worn through `appearance::Action::ImportJson`, keeping the current body parts the backup lacks |
| `ui/appearance/layers.rs` | Worn clothing layers in the outfit editor: listed furthest from the body first within each wearable type, arrows hidden past either end, and the drag of a layer within its type to a new place (insertion marker, edge scrolling), sent as `Action::PlaceLayer` and written in the COF links' `@<type * 100 + index>` descriptions |
| `ui/world_look.rs`, `app/world_look.rs` | The world filters (Preferences › Graphics › Image), Aurora's own: `snapshot::looks::WorldLook` (`Settings::world_look`) is a stack of looks with its own settings, apart from the photos', edited in its window with `ui/looks_editor.rs` (through `looks_editor::Stack`) and drawn on the whole 3D view by `App::world_look` while neither the photo window nor the Director draws the photos' looks (`looks::world_stack`); never on a photo or a film; a change of the stack in the window switches it on; AURORA_DEMO_WORLD_LOOK |
| `ui/appearance/wearable_favorites.rs`, `world/wearable_favorites.rs`, `app/wearable_favorites.rs` | Favorite Wearables (FSFloaterWearableFavorites): `#Aurora/#Wearable Favorites`, created once while the window is open, holds links to wearables and attachments and subfolders; the window picks All Favorites (each original once) or a subfolder, New / Rename / Delete folder, filter (worn tag and type included), sort by name / most recent / type (FSWearableFavoritesSortOrder, saved) or a Custom order dragged by hand (`widgets::reorder`, one order per view, kept per account), Remove, links what is dropped from the inventory (where it is let go, in Custom order), picture rows with the attachment point and a tooltip, wears or takes off on a double click or the hovered row's button (with a status line), waits for the bridge to make `#Aurora`, and shares the outfit rows' menu with Assign to Folder; every change is an ordinary inventory mutation or outfit action; AURORA_DEMO_WEARABLE_FAVORITES |
| `ui/appearance/selection.rs` | Shared gallery/list outfit selection in display order: Ctrl/Cmd toggles, Shift ranges, stable UUID anchors, right-click preservation and pruning of hidden or deleted outfits |
| `ui/appearance/clipboard.rs`, `world/outfit_paste.rs` | Ctrl+C / Ctrl+X / Ctrl+V in Appearance on the inventory's clipboard (outfits, items of an outfit, Worn, the outfit editor; links copied, not originals), and the outfit branches of the Legacy paste shared with the inventory: items linked into an outfit (a cut link of another outfit moves), worn when pasted into the Current Outfit, folders made outfits or groups in My Outfits, cut outfits and groups moved |
| `aurora-net/src/outfits.rs`, `aurora-net/src/outfits/categories.rs` | Writing of the outfit links, favourites, names and images through AIS InventoryAPIv3, move to the trash; confirmation and read-back of the folders / items. Without AIS the folder is a diff (`sync_inventory_folder`): only the links that change are sent, and a removal the server still lists is left out of the applied folder |
| `aurora-net/src/freeze.rs`, `release_notes.rs`, `sim_console.rs`, `voice_moderation.rs`, `postcard.rs`, `session/sim_requests.rs`, `world/sim_console.rs`, `world/voice_moderation.rs`, `ui/sim_console.rs`, `demo_sim_extras.rs` | The small simulator features: being frozen (ViewerFrozenMessage, the state shown by a snowflake among the parcel icons, and the AvatarFrozen alerts worded by the viewer); Help › Server release notes (ServerReleaseNotes, its `Location` opened); Advanced › Region console of estate managers (SimConsoleAsync, its output from the event queue's SimConsoleResponse); nearby voice moderation (SpatialVoiceModerationRequest: who may moderate, the entries under a resident's voice row, the notice when a moderator mutes us); a photo by e-mail (SendPostcard, the photo window's E-mail destination in `ui/snapshot.rs` and `app/snapshot.rs`); their demo (`AURORA_DEMO_FREEZE`, `AURORA_DEMO_SIM_CONSOLE`, `AURORA_DEMO_VOICE_MODERATION`) |
| `slurl.rs`, `slapp.rs`, `link_trust.rs` | Links in texts: SLURL (navigation bar, "Region (x,y,z)" labels of the place links); the other `secondlife:///app/...` commands (`slapp.rs`: group, parcel, objectim, inventory, experience, classified, event, map, chat, search, agent verbs, the ones refused from a text received; their labels and menus in `ui/chat/app_links.rs`, what a click runs in `app/app_links.rs`, the remote object inspector in `ui/remote_object.rs`); trust of web links (trusted site, unknown, dangerous: shorteners, fake official names, IP addresses…), judged locally on the URL |
| `link_preview.rs`, `link_preview/services.rs` | Link previews of the conversations (issues #538, #739): which links of a message get a picture under them (a picture's file, a YouTube video, a video file of a trusted site played by the media plugins' browser in a loopback page that reports its shape, #983, the page of an image service: Gyazo and Flickr through their oEmbed (a Gyazo video capture leads to its `.mp4`), Imgur and Lightshot through the page's `og:image`, Reddit through the post's Atom feed, #923; the picture found must be on the service's own servers, Reddit's blurred until clicked; saved answers with made-up ids in `link_preview/fixtures/` for the tests and the demo) and whether it loads by itself (Preferences › Chat: trusted sites by default, the others after a click; never a link that hides its destination), the download (no cookie or referrer, redirects kept on trusted sites, 8 MB at most) and the decoding off the frame (PNG, JPEG, GIF and WebP frames, BMP, kept at the size drawn), YouTube's oEmbed title, the loopback page that holds a video's player (YouTube's player wants a referrer), and the demo's pictures made without network |
| `gif_search.rs` | GIF search of the Conversations field's GIF picker (issue #932): GIPHY and KLIPY, their addresses (search, trending, categories, favourites by id; the content filter; GIPHY's offset, KLIPY's page and key in the path), their answers read into tiles (the small animation of a tile, the link sent: on the service's own https media servers only), the requests straight from the viewer (no proxy, no cookie, the key never in the log), GIPHY's analytics links and KLIPY's share count, the user's own keys from Preferences (none built in; the button hidden until one is entered, unless the user hid it), the favourites kept by id, and the demo's answers and drawn tiles; saved answers with made-up ids in `gif_search/fixtures/` for the tests |
| `ui/search.rs`, `ui/search/details.rs`, `ui/search/aurora.rs`, `ui/search/aurora_details.rs`, `ui/place_card.rs`, `world/search.rs`, `world/search/native_places.rs`, `world/search/web_places.rs`, `world/search/web_places/transport.rs`, `aurora-net/src/search.rs`, `aurora-net/src/session_search.rs`, `demo_search.rs` | "Search" (the Legacy Viewer's search): directory queries and their flags, reading of the replies and of the event / group details (`aurora-net/src/search.rs`, pure; sending and receiving in `session_search.rs`); one result list per tab with the pending query, pages of 100, statuses, sorting and selection (`world/search.rs`); the Places list of the main grid, filled from Linden Lab's web search for its relevance order (`world/search/native_places.rs`: the request, its pages and sorts, and the directory query that answers instead when the page fails or cannot express the filters; `world/search/web_places.rs` reads the page, pure; `world/search/web_places/transport.rs` fetches it through the central proxy, with the session and redirects kept to Linden Lab's hosts); window with seven tabs, forms, sortable list and web page in the built-in browser (`ui/search.rs`, the Legacy look), detail cards and their actions (`ui/search/details.rs`); Aurora's look, the default: one field, type chips with their counts, the chip's filters on one line, rich rows and the sections of "All" (`ui/search/aurora.rs`), the details pane beside them (`ui/search/aurora_details.rs`); the place card shared with the windows that list places (`ui/place_card.rs`: snapshot, name, region, rating, trailing figures; the rows of Aurora's Places, their favourites dragged by a grip); offline directory of the demo (`demo_search.rs`, AURORA_DEMO_SEARCH) |
| `ui/minimap.rs`, `ui/minimap/prims.rs`, `world/footprints.rs`, `demo_map_meshes.rs` | Mini-map (LLNetMap) and the map of People › Near you: tiles, parcel lines, avatars, the camera cone, tracking, its menu. `prims.rs`: the prims as the ground they cover (LLViewerObjectList::renderObjectsForMap for which ones and their colours), from the list the object store keeps (`ObjectStore::mapped`, `mapped_revision`); the parts of someone's large linked object are listed too (`ObjectStore::map_part`); their outlines are triangles in the map's own points, redone by a background job when a listed prim, the zoom or the frame's place changes, and kept on the GPU between frames (`aurora-render/src/ui_kept.rs`): a frame carries where they go, not the triangles. `world/footprints.rs`: the ground a mesh covers seen along one of its axes, with its holes, made once per mesh away from the frame from the finest level of detail the scene holds (`MeshStreamer::finest_held`, nothing downloaded) and kept in `World::footprints`; the maps draw an upright mesh with it. `ui/minimap.rs` also eases the dots known by their coarse location alone (`Glide`) and rings the dot of who speaks (`MiniMap::hear`, the halo of the name tags). `demo_map_meshes.rs`: the two meshes of `AURORA_DEMO_MAP=mini,prims` |
| `ui/map_tiles.rs` | World map tiles from the grid's map server (`map-<level>-<x>-<y>-objects.jpg`). `region_picture` stitches every 256 m cell of one region, north up, for the loading screen, About Land and Region/Estate. A 256 m region stays the one level-1 tile. The Legacy Viewer squares the cell count; both extents are kept, so a region wider than it is deep is not cropped and the pin uses each side (#3231) |
| `ui/map_surveys.rs` | The maps' own pictures of the regions (`MapSettings::mini_surveyed`): turns the far terrain's region surveys (`far_terrain/survey.rs`) into textures for the minimap and the world map's closest level, transparent where a part of 16 m is not surveyed, decoded on rayon and dropped 30 s after their last use. With the far land off, the surveys are made for these pictures alone: the parts of each square within the draw distance, once settled 12 s and with the shapes of the square's own objects made (`Scene::survey`), whatever builds elsewhere |
| `ui/group_profile.rs`, `ui/group_profile/`, `world/group_data.rs`, `aurora-net/src/groups.rs`, `aurora-net/src/session_groups.rs`, `demo_group.rs` | Group profile: LLGroupMgr's data of a group (members by the GroupMemberData capability or GroupMembersRequest, roles, role / member pairs, titles, notice list; replies and request ids in `aurora-net/src/groups.rs`, pure; sending and receiving in `session_groups.rs`), kept per group with stale replies dropped (`world/group_data.rs`); a ban (or its lifting) in every group where we manage bans, one group at a time, its report and the muted ejection alerts (`world/group_ban_all.rs`, `NetCommand::BanInGroups`); window in the Aurora look (`group_profile/view.rs` header and tabs, `home.rs`, `members.rs` with `admin_members.rs` and the abilities catalogue `abilities.rs`, `notices.rs`, `invite.rs`, `administration.rs`) or the classic one; "Create a group" (`create.rs`: LLPanelGroupCreate's rules, the profile's header and the identity cards of `administration.rs`, or Firestorm's creation panel; CreateGroupRequest and its name rules in `aurora-net/src/groups.rs`); demo group server (`demo_group.rs`, AURORA_DEMO_GROUP_PROFILE, AURORA_DEMO_GROUP_CREATE) |
| `ui/group_titles.rs`, `world/region_titles.rs`, `app/group_titles.rs`, `demo_group_region.rs` | Group titles (FSFloaterGroupTitles, FSGroupTitleRegionMgr): the window lists every title of every group (their own GroupTitlesRequest, apart from the profiles' 20-group cache), Activate, the default title, and the regions given a title; `world/region_titles.rs` keeps the rules per account and grid (`region_group_titles-<grid>.json`), matches the region by its sanitized lower-case name, and once per arrival (end of the move, region name and our groups known) sends GroupTitleUpdate and ActivateGroup only when needed, nothing for a group left or under RLVa @setgroup; a typed region is looked up with MapNameRequest (10 s). `app/group_titles.rs` loads the rules at login and sends; `demo_group_region.rs` is AURORA_DEMO_GROUP_REGION. A blank role title is kept and shown as "<Blank title>" (beyond the Legacy Viewer, which drops it in `processGroupTitlesReply`); the group profile's title combo still omits it |
| `ui/region_tracker.rs`, `world/region_tracker.rs` | Region Tracker (ALFloaterRegionTracker): `world/region_tracker.rs` keeps the watched regions per account (`tracked_regions.json`, `{name: {label}}`, names matched ignoring case) and reads each one's state from the world map (unknown, online, down with 0 avatars; the avatar count of MAP_ITEM_AGENT_LOCATIONS, +1 in our own region, variable regions by their south-west slot); `World::refresh_tracked_regions` asks, while the window is open, each region by name (MapNameRequest) and a known one's avatars (MapItemRequest), each at most once a minute through `world/worldmap.rs`. `ui/region_tracker.rs` is the window (label, maturity, region, avatars, rebuilt every 5 s; Add, Add current region, Remove, a row's label edited through the fields, double-click or World map on the region); the World Map's Track region button of both styles fills its fields |
| `ui/find_shortcut.rs` | Ctrl+F requested by three features: the single rule (`owner`) that gives it to the window one of whose fields has the keyboard (script editor, conversation), otherwise to the conversation under the pointer, otherwise to the viewer's shortcut ("Search"); the windows with a search bar declare themselves to it every frame (`take`), the application queries it before running its shortcut (`window_takes_it`) |
| `ui/fly_override.rs` | The fly override's first-use caution (the Legacy Viewer's FirstUseFlyOverride alert): a `widgets::Modal` with one OK, raised once ever by `App::toggle_fly_override` (`Settings::fly_override_warned`); the override itself is `World::fly_override`, never saved, read by `autopilot::land_allows_flight` and `World::land_if_fly_blocked` |
| `ui/stand_fly.rs`, `app/stand_fly.rs` | The floating Stand / Stop flying / Flycam buttons (the Legacy Viewer's LLPanelStandStopFlying), centred above the bottom bar in the overlay glass: `stand_fly::buttons` is the pure rule (sitting, flying, joystick flycam, mouselook with or without the interface, hidden interface); `App::stand_fly_action` stands up as the panel does (nothing under RLVa @unsit, the selection dropped, then STAND_UP), lands through `App::toggle_fly` and ends the flycam through `App::toggle_joystick_flycam`; `AURORA_DEMO_STAND_FLY` |
| `ui/shader_notice.rs`, `app/shader_notice.rs` | The notice that shaders compile or load after a change of the graphics settings (`RenderStats::shader_work`: the scene's set or the ray tracer's on their worker, said to be in the pipeline cache or not; the set the start makes behind the loading screen is not said): " - Compiling shader" or " - Loading shader" and a spinner beside the title of Preferences › Graphics while that page is on screen, else a small spinner in the navigation bar, in a slot in front of the parcel's rights (`in_bar`, `bar_slot`: the place island of the Aurora bars, `bars/place.rs`, and the location field of the Legacy ones, `bars.rs`), the text in its tooltip, in room the bar keeps at all times before the rights (nothing moves when it comes and goes); nothing while the bar's place is hidden. `Notice::follow` keeps a notice up for at least 0.8 s (a cached set loads in a few tens of milliseconds); the page's title marks the frames it is drawn on, and the bars, drawn before the windows, leave the notice to it. `AURORA_DEMO_SHADER_NOTICE` holds it up in the demo. Aurora's own |
| `ui/click_away_focus.rs` | egui plugin installed by `Theme::apply`: a click elsewhere takes the focus from a widget at the end of the pass, as egui 0.36 did, instead of before a `TextEdit` handles its events (egui 0.37 then drops its selection before the button clicked, the field menu's Cut or the notecard toolbar's Bold, can use it); a focus requested back during the pass keeps it. To be removed once egui is fixed |
| `ui/password_ime.rs` | No input method in a masked password field (LLLineEditor::updateAllowingLanguageInput): the pass's `IMEPurpose::Password` request is dropped before egui-winit applies it, in the viewer's window (`App`) and the windows outside (`outside.rs`), so egui-winit turns the IME off; winit ignores the password purpose on Windows. A password shown in clear keeps the IME |
| `ui/keyboard_focus.rs` | Shared keyboard-navigation focus outline, installed by `Theme::apply` in every interface context. Observes Tab / Shift+Tab without consuming keys, hides on pointer press, and paints the current focused widget in its own layer and clipped visible rectangle; the theme supplies contrasting colors and rounding. Per-viewport input mode, no focus or navigation changes |
| `ui/close_key.rs` | Ctrl+W closes the window or script prompt the user opened or clicked in last (a window that appears within a second of a click or a shortcut key is theirs, a prompt only once clicked in its card, `prompt_rect`; #6032), else the newest script prompt, else the frontmost window, as File › Close Window, and on macOS Command+W does too (both are the keyboard Control mask). Ctrl+Shift+W, and Command+Shift+W on macOS, closes every window, as File › Close All Windows, including the visible mini-map. The mini-map also joins the frontmost list in mouselook. Script prompts kept in the notification list are closed only by Close All (`shown_extra`). Taken at the start of the interface's frame, before a text field reads it (`begin`), only when a window is there; every `widgets::Floater` declares itself (`shown`) and closes as its cross when the key is for it (`take`); the Conversations window takes a single close first for its conversation shown, and Close All closes that window |
| `ui/widgets.rs`, `ui/widgets/title_buttons.rs`, `ui/widgets/resize.rs`, `ui/widgets/cascade.rs`, `ui/widgets/demo.rs`, `ui/widgets/scroll_offset.rs`, `ui/widgets/hero.rs` | Shared widgets and floating windows; the head shared by the Aurora avatar and group profiles, a banner as tall as what it holds with the picture, who it is and the actions centred on one line and the tabs along its bottom, laid out again when its height changes (`hero`); Construction and inventory menu customization share organization typography, headings, close controls and drag previews in `ui/widgets/workspace.rs`; a scroll offset decided after a scroll area is shown (rows above that changed height, automatic scrolling) given back to it at its next show, egui keeping the offset private (`scroll_offset`); the capitals of every text field centred on its face, the field keeping its height (`field_text_margin`, used by `theme.rs` for the theme's fields and by the bare fields laid on their own face); Firestorm inventory preview/editor cascades by type and creation order; collapsing by double-clicking the title or by a button, expanded size kept and collapsed bar movable; offline gestures on the real title; the choice of the title bar buttons and the title bar's right-click menu (`title_buttons`: stable keys for the buttons most windows share, every window and one kind of window, a sync switch, published once per change and read by every title bar, edits taken by the app and saved); resize handles bounded before the move, opposite edge fixed, limits of the content and of the visible area; position and size kept by egui; names longer than their space cut with "…" with the whole name on hover (`elided_label`, `paint_elided`) for the lists of residents, groups and conversations |
| `ui/layout.rs`, `ui/layout/anchor.rs`, `ui/layout/gesture.rs`, `ui/layout/layers.rs` | Interface layout: egui's memory (positions, sizes, collapsed windows) written to `ui_layout.ron` on exit and read back at startup; `layers.rs` drops the layers egui keeps for every tooltip and popup it ever showed (#6602), which egui walks several times a frame: those not shown at the restore, and in the session once 1,024 more have gathered since the last pruning (the file saved holds at most those); work area left by the bars (`work_area`) and common gap `GAP` of the default layout and of snapping (none: the windows touch); `Slot`, through which `widgets::Floater` and the minimap (`widgets::bare_window`) go, records each measured window and its movement room; `anchor.rs` converts existing default positions/sizes and older layouts directly into the closest of eight corresponding perimeter points and its signed offset. A window can supply an explicit first-opening point. Completed moves/resizes recompute the closest pair among four corners and four side midpoints. Its invisible point and signed offset persist across viewer resizing and sessions, including closed windows and migration of older layouts; glued windows share a point chosen from their block bounds. `gesture.rs`: the gestures of the frame (`layout::frame`, `layout::resizing`): window dragged by its title together with those stuck to it, block kept within the screen, snapping proposed then applied on release (under the pointer for a resize), sticking links created, saved with the layout and removed when they no longer hold (window closed, collapsed, moved apart, Alt) |
| `ui/theme_guard.rs` | Test only: reads the interface sources (`ui/`, `build/ui/`, `imports/ui*`, `crash/window.rs`, `splash/window.rs`, `splash/card.rs`) and fails if a window directly uses an egui widget replaced by a shared widget of `ui/widgets.rs`, or itself writes a radius or a colour instead of those of the theme (AGENTS.md, section 7); list of the rules, of their replacement and of the exceptions (files of `ALLOWED`, lines marked `// theme-guard:`), themselves checked |
| `ui/frame_output_guard.rs` | Test only: reads every source of `crates/` and fails if a test drops the output of an egui frame (`ctx.run_ui`) with its textures unapplied, which panics under the debug assertions of the merge queue's tests and not on a PC (AGENTS.md, section 5): bound to `_`, left as a statement, read for something else at once, or bound to a name whose `textures_delta` the block neither clears nor hands on; the exceptions are lines marked `// frame-guard:`, themselves checked |
| `ui/snap.rs`, `ui/snap/overlay.rs` | Window snapping, geometry only: which moving edges stick to what (edge facing another window, same-side edge of a neighbour, work area; 10 px margin, edges that touch (`layout::GAP`, no gap), size limits of a resize, holding of the displayed snap), guide to draw, side-by-side windows (`touching`), groups (`group`, `block_limits`). `layout/gesture.rs` only snaps and attaches moved windows while Alt is held, and Alt also detaches the dragged window from its group; resize snapping retains its separate behavior. `overlay.rs`: the guide and the "Alt" pill drawn above the windows |
| `ui/text_menu.rs`, `ui/text_menu/tests.rs` | Right-click menu of every text field, like the Legacy Viewer's text editors (menu_text_editor.xml: Cut, Copy, Paste, Delete, Select All, greyed by canCut / canCopy / canPaste / canDoDelete): one hook around the interface pass, no change at the fields. It finds the focused field with a `TextEditState` under the right click, reads editable / password from the IME request egui makes for it, keeps a selection right-clicked inside it, and plays the chosen entry into the field at the next frame as egui events (the clipboard's text for Paste). A field with its own right-click menu (script editor, notecards) keeps it. On a misspelled word of a spell-checked field (`ui/spelling.rs`), up to five suggestions, Add to Dictionary and Add to Ignore come first (LLSpellCheckMenuHandler); a suggestion selects its word and is pasted over it, only if the field still holds it. Demo `AURORA_DEMO_TEXT_MENU`, `AURORA_DEMO_SPELLING=menu` |
| `ui/spelling.rs`, `ui/spelling/tests.rs`, `ui/options/pages/spelling.rs` | Spelling in a field, called after the fields the Legacy Viewer checks (chat bars, Conversations inputs, notecards, group notices, landmark notes, About Land description, postcard and profile photo texts): the auto-replace of a typed space (chat and notecards only), then the misspelled words (cached per field id with the text's hash and the checker's revision) drawn as the Legacy red zigzag over the galley, none under the word being typed for half a second; `marked` gives them to `ui/text_menu.rs`. Preferences › Chat › Spelling: the dictionaries (main, extra, import / remove) and the auto-replace lists and keywords. |
| `ui/numeric_drag.rs` | Continuous dragging of the numeric fields, including those of the sliders: virtual pointer fed by relative movement, pointer and native anchor held in physical pixels so UI zoom adds no motion; release, loss of focus and disappearance of the widget free the pointer. Keyboard entry and slider bars unchanged |
| `ui/options/scale.rs` | Live interface scaling: native input sampled before egui's pending zoom and numeric pointer rewriting, gesture origin and sensitivity fixed in physical pixels while the control resizes. Percent display/input with the default 100% at the track midpoint and the established 75–200% limits; saved factors unchanged, numeric text commits on Enter or loss of focus. Two sliders share it: the windows' scale (egui's zoom) and the bars' (`ui/bar_scale.rs`). Ctrl+Plus/Equals, Ctrl+Minus and Ctrl+0 move both saved scales by the same step after fields consume their shortcuts and before egui's context-only zoom handler. `OptionsResult::ui_scale_changed` and keyboard changes take a dedicated zoom action in `app.rs`, without reapplying render/network/theme settings or synchronously saving the unchanged crash record at each movement |
| `world/staff.rs`, `ui/staff.rs`, `ui/nameplate/mark.rs`, `ui/nameplate/aurora.rs`, `ui/nameplate/linden.rs` | The staff's marks: `world/staff.rs` says whose staff a resident is (`Mark`): the Aurora team by avatar key (shipped with the viewer, nothing sent to the grid), Linden Lab by the last name Linden (`AURORA_DEMO_STAFF` adds demo residents). `mark.rs` gives each mark its look, built every frame: the team's northern light (`aurora.rs`: curtains behind the plate's top edge, a border flowing along `Palette::borealis`) or Linden Lab's stars and shine (`linden.rs`, in the Linden colour of the preferences), and its tag floating over the plate. `ui/staff.rs` is the same tag in the windows' corners after the name in People, the Conversations window and the profile, plus the mark's light over the profile's banner |
| `ui/hud.rs`, `ui/nameplate.rs`, `ui/nameplate/mesh.rs`, `ui/nameplate/paint.rs`, `ui/nameplate/declutter.rs`, `ui/nameplate/fidget.rs`, `ui/nameplate/combo.rs`, `ui/nameplate/playground.rs`, `ui/nameplate/tests.rs` | Name tags above avatars and floating texts. `Projector::for_ui` samples the scale inside the UI pass, after pending zoom is applied, so projection and painting use the same scale. `hud.rs` chooses the tagged avatars, their anchor point and what is known about them (names, status, voice, complexity), and draws the classic name tag. `nameplate.rs` is the name plate (default style, `Settings::classic_name_tags` for the old one): pure functions for the level according to the distance with its hysteresis (`level_for`), the lines, badges and status dot of each level, the measurements taken from the mock-up (`Metrics`) and the layout (`layout`), the voice envelope and its halo, and `Plates`, what each plate keeps from one frame to the next (level and transition, envelope, photos requested at most four per second, geometry). `mesh.rs` builds the geometry as simple meshes — pill, border, shadow and halo as rings around an outline, antialiased discs and rings — instead of egui's rounded shapes, tessellated again every frame; `paint.rs` draws a plate, keeps its geometry as long as its state does not change and redraws it without a copy when it has not moved. `declutter.rs` slides the tags that overlap apart, on both styles (LLHUDNameTag::updateAll: ten passes of pair pushes, eased, held while the camera moves), within a reach and inside the screen; the nearest tag of a pile stays on its avatar and the farther ones move around it (Aurora's own: the reference viewers move both tags of a pair), two people about as far away keep their order (`Declutter::far_first`), and the places are worked out again only when a tag, the view or a setting changed; `hud.rs` gives it each tag with its bubble, a plate by its size at rest (`Plates::steady_size`: not grown by the pointer, not between two levels); `Plates::paint` draws the hovered plate last, on top. Preferences › Just for fun (`ui/options/pages/fun.rs`): `fidget.rs` is the jelly of a jiggly plate (two damped springs kicked by the pointer, the overshoot of a growing plate); `combo.rs` the click combo (its rules, the counts kept per account in `plate-clicks.json`, the counter drawn in the northern light of `aurora.rs`); `playground.rs` the sample plate of that page |
| `world/contact_sets/appearance.rs`, `ui/contacts/visuals.rs`, `ui/contacts/drag.rs` | Optional contact-set presentation (#408): priority cascades independently by enabled attribute, resolved once per membership/settings generation into shared per-resident snapshots. Persist under Aurora-specific LLSD keys without changing the Legacy fields. The editor (`ui/contacts/set_editor.rs`) has a curated badge grid and a live preview through the nameplate and marker painters. Single/all badge selection is global; plates cap visible set badges at eight plus an overflow count, while profiles retain every set label. Preferred sizes preserve distance, crowds and hover; classic name tags retain their original appearance. The shared resident drag payload assigns from chat/People to real set pills/member panes without consuming inventory drops. |
| `ui/people/sets.rs`, `ui/people/sets/sidebar.rs` | People › Contact sets: the sets in priority order in a column (a picker when narrow or beside a sheet) with their tiles, counts and editor cog, dragged to reorder the priority; the pseudo-sets as smart lists; the members as People's rows with chips of their other sets, in online / offline / not friends parts, and a bar of actions for the people chosen. |
| `ui/contacts/set_editor.rs`, `ui/contacts/set_options.rs`, `ui/contacts/quick_sort.rs` | The set editor (live preview near and far, the set's tile and name edited in place, Look / Behaviour / Auto-replies / Members tabs), the options shared by every set in their own window, and Quick sort of the friends in no set. `ui/contacts/visuals.rs` holds the set's tile shared by them (badge, tint and border as its plates wear them). |
| `world/contact_markers.rs`, `ui/contact_markers.rs` | Markers over contact-set members (an Aurora addition). Each set chooses a scope (off, our parcel, our region), a shape (circle or diamond) and an optional fade-out distance from our avatar; the border and background are the resident's plate border and tint, the plain ones without a set's; `Appearance::marker` takes them whole from the highest-priority set that has a marker. `world/contact_markers.rs`, pure: who is in scope and `Tracker`, which keeps a marker from frame to frame (2 s of grace at parcel lines, a glide between coarse locations, the last altitude known, the ease into the exact position when the avatar loads). `ui/contact_markers.rs` collects the residents from the loaded avatars and the region's coarse locations each frame, projects them and paints a disc or diamond of glass (`aurora_render::glass_diamond`, the 12 nearest) on `world_painter` without a depth mark, so the scene never hides them and the interface always covers them; above the name plate when there is one, otherwise above the head, or on the avatar's chest (`Settings::contact_marker_anchor`). Within 15 m of the camera it goes, so that nothing shows through what stands in front of the plate: it lands on the badge of its set's symbol (`NameTag::marker_slot`), a diamond rounding into it, or fades where it is when the plate has no such badge. It leaves from the place it landed on (`Entry::badge`), which it keeps while the plate shrinks. Off screen, the marker stops at the edge of `layout::work_area` along the ray from the screen centre (`minimap::edge_point`, shared with the destination beacon), with an eased direction so that a resident straight behind the camera does not make it jump between edges. Hidden with `shownearby` / `showminimap`, blocked residents, immersive mode without name tags and over a held photo; shown in mouselook. |
| `world/avatar_marks.rs`, `ui/avatar_marks.rs` | Avatar marks (LLNetMap's mark feature). `world/avatar_marks.rs`, pure: the colour of each marked resident, in `World::avatar_marks`, for the session only (a new World at each login), with the Legacy Viewer's five colours. `ui/avatar_marks.rs`: the "Markers" submenu the radar menus (one resident or several, both People looks) and the mini-map menus share, which hands its choices to the app as `CtxAction`s; the ring of a marked resident's picture in the People lists; the custom colour window (`widgets::color::color_panel`); the demo (`AURORA_DEMO_RADAR_MARKS`). `ui/colors.rs` gives the mark first to every mini-map dot and mouselook arrow (`map_color`) and to the name tags (`tag_color`, `relation_tag`). |
| `world/lookat.rs`, `ui/lookat_targets.rs`, `ui/options/pages/privacy.rs`, `ui/options/pages/avatars.rs` | Look-at (LLHUDEffectLookAt): `lookat.rs` keeps our target with its priorities and timeouts, the targets the other avatars send, the preferences of the Legacy Viewer's Privacy › LookAt and Avatar panels (`lookat::Settings`, migrated from the former single switch) and the pure rules of what the others get (`outgoing`: nothing, a dull target or ours) and of the distance limit (`within`); `app.rs` (`set_look_at`, `update_look_at`, `sync_static_eyes`) applies them. `lookat_targets.rs` draws the targets, names and lines on the world layer (Aurora's halo, or the Legacy Viewer's crosshair as the legacy `lookat::Style`), hidden by the scene like the name tags (`aurora_render::world_label_at`, lines cut into pieces by their length on screen). `options/pages/privacy.rs` has what we send of where we look; the others' targets and the head-follows-mouse sliders are on the Avatars page; the halo / crosshair style and the aim (point under the cursor, or the Legacy Viewer's direction: `lookat::Aim`, `cursor_look`) are on the Aurora page |
| `ui/crosshair.rs`, `ui/options/pages/camera.rs` | The mouselook crosshair (#1166, LLToolGun::draw and ShowCrosshairs): its settings (shown or not, a dot by default, a cross, a circle, the Legacy Viewer's four corners or a picture of one's own; size, thickness, gap, centre dot, colour, outline), its drawing in the middle of the world view snapped to whole pixels, the preview of Preferences › Camera › Mouselook › Crosshair, and the picture read on a background thread and kept in the context's memory; `AURORA_DEMO_CROSSHAIR` |
| `world/object_im_filter.rs`, `ui/options/pages/privacy.rs`, `demo_object_im.rs` | Objects' messages from elsewhere (issue #623): the location of an IM_FROM_TASK binary bucket ("Region/x/y/z") read and compared with our region and parcel (`landmarks::in_parcel`); llInstantMessage from another region or parcel and llRegionSayTo from outside the parcel dropped when Preferences › Privacy asks for it, our own objects and (by choice) friends' objects let through. |
| `omnifilter.rs`, `omnifilter/file.rs`, `omnifilter/tests.rs`, `world/omnifilter.rs`, `world/omnifilter/tests.rs`, `ui/omnifilter.rs`, `demo_omnifilter.rs` | The Omnifilter (OmnifilterEngine, Omnifilter floater; OmnifilterEnabled, OmnifilterRuleSetID in `Settings::omnifilter`): named rule sets of ordered rules (sender, content, region, owner key, kinds of message, each text exact, substring or a bounded Perl regular expression compiled once per edit), the first enabled rule of the set in use wins and is logged. `omnifilter/file.rs` reads and writes `<config>/omnifilter.xml` in the Legacy Viewer's LLSD format (versions 1 to 4) on threads, saved 5 s after a change and at exit. `world/omnifilter.rs` hooks nearby chat, every IM dialog, group chat invitations, script dialogs and text boxes and llLoadURL: a matched line is dropped or replaced, a matched dialog is not shown and is answered with the rule's button or text after its delay (ScriptDialogReply, a block, the link opened). `ui/omnifilter.rs` is the Rules Editor (Communicate › Omnifilter, toolbar `omnifilter`). |
| `ui/options/pages/rlva.rs` | Preferences › RLVa: the global switch of the scripted restrictions, their options, the RLVa tools button and the session's active restrictions, on a page of their own (out of Protections). RLVa is very experimental: `Page::experimental` puts the amber experimental mark on its sidebar entry, and the page opens on `Cx::experimental_notice`, a framed notice with the same mark |
| `ui/options/pages/aurora.rs` | Preferences › Aurora: what Aurora does differently from the Legacy Viewer, each redrawn element with its way back to the Legacy look (windows, the world and the interface, gaze, movement, animation timing); `set_all` sets every look at once and turns no experimental rendering on (Aurora's water, colored sky ambient); the entry of the sidebar carries the aurora gradient |
| `ui/bar_scale.rs` | The bars' own scale beside the windows' (Aurora's own; Firestorm has one UIScaleFactor). The bars' code runs in `scope`/`show`; each layer it grows is scaled by egui (`set_transform_layer`) by the ratio of the two: from the screen's origin for the layers laid out in the bars' points (the classic bars all in one, right above the root's: `share_layer`), from their corner at the pointer for the popups egui opens from them, at their control for those placed by hand (`popup_from`, their anchor found with `layer_rect_on_screen`); the root layer and the windows (`window_layer`) are never scaled. New text is laid out again at the size shown (sharp glyphs), glass radii follow. Code inside a scope reads the screen and the pointer in the bars' points (`screen`, `pointer`, `pointer_in`, `layer_at`); what the bars leave to the rest (room, edges, anchors) is converted to the screen (`to_screen`) |
| `ui/bidi.rs` | Right-to-left text (Arabic, Hebrew) in reading order on top of egui, which lays rows out from left to right: the Unicode Bidirectional Algorithm (`unicode-bidi`) on the rows of a text, each right-to-left word given to egui as its own section (its shaper reverses and joins it). `layout` returns a `Visual`: the galley and the box of each character of the original text (`range_rects`, `cursor_rect`, `cursor_at`) for links and selection. Texts without right-to-left characters are laid out as they are |
| `ui/fonts.rs`, `ui/fonts/fallback.rs`, `ui/fonts/preview.rs` | Interface fonts: main font, embedded (Inter by default, Noto Sans, Roboto, OpenDyslexic, each with its semi-bold or bold face) or chosen, those of egui, PromptFont in a family of its own for the game controller pictograms (`game_control`), then system text fallback fonts before egui's icon font for characters the main faces do not have (display names, titles, chat: Georgian, CJK, Arabic, mathematical letters…). `fallback.rs`: list per script, first installed font that draws the probe character, files memory-mapped and checked on the `aurora-fonts` thread, alignment of their baseline with the main font; installed on the next frame if the search was not finished. `AURORA_FONT_FALLBACK=0` removes them. `preview.rs`: the system font list's visible rows (and a margin), each name drawn in its own face into a picture by a thread of its own, uploaded as it is ready and dropped once the list closes; the faces never enter egui |
| `ui/emoji.rs`, `ui/emoji/codes.rs`, `ui/emoji/recent.rs` | Colour emoji: the built-in font's pictures, the text fields that draw them, and the picker (its search takes the keyboard, Escape is its own). `recent.rs`: the emojis of the messages sent and the favourites, kept for the account, and their row over the chat fields (under them with the Legacy chat style). `codes.rs`: the `:code:` shortcodes of the chat fields, converted when the closing `:` is typed, a list of suggestions from `:` and two letters (arrows, Tab / Enter, Escape), and the same rules for what is sent (not inside a word, a time or a link). |
| `ui/exit.rs` | Translated exit modal: quit, log out to the login screen, cancel; background blurred on the GPU and interactions blocked; non-blocking wait for the end of the session, with Firestorm's six-second fallback timeout |
| `updater.rs`, `ui/update.rs`, `app/update_notice.rs` | Asynchronous controller and update window, laid out as a release splash (the login's aurora sky with the logo and the version beside the text, a banner above it in a narrow window): the release's own news from the login's feed (found by its version in the title: summary, date, link) or else its notes (`ui/update/notes.rs`: the Markdown GitHub generates, read as categories and pull request titles with their links), progress, restart and errors; manual check in Help / login, ignored tag, Ask / Automatic / Required only choice and Stable / Beta channel (a change checks again). A running viewer checks again every `update_check_interval` (10 min by default): a quiet check that never blocks the login nor opens the window, whose new version becomes a notice once per session (`app/update_notice.rs`: a card of the notifications in the world, the window on the login screen), downloaded first in the Automatic mode. Isolated synthetic demo through `AURORA_DEMO_UPDATE`, the notice through `AURORA_DEMO_UPDATE_NOTICE`. |
| `ui/news.rs`, `ui/news/markdown.rs`, `links.rs` | News of the login screen: Markdown files `news/<language>.md` of the repository, one per interface language (fallback to the base language, then English). At startup, the last download kept in the cache (`news-<language>.json`) or, failing that, the files compiled into the viewer; then the file from `main`, downloaded in the background (bounded size, 20 news items, texts cut, `https://` links only), replaces them. Reloaded when the interface language changes; a failure leaves the panel as it is. No download in demo nor in the test installation of updates; `AURORA_NEWS_URL` reads a local server or another branch, without cache. `markdown.rs`: tolerant reading of the format (`## date — title`, text, link), HTML comments ignored |
| `ui/inventory.rs`, `ui/inventory/view.rs`, `ui/inventory/controls.rs`, `ui/inventory/context.rs`, `ui/inventory/clipboard.rs`, `ui/inventory/delete.rs`, `ui/inventory/dialogs.rs`, `ui/inventory/properties.rs`, `ui/inventory/thumbnail.rs`, `app/inventory.rs`, `app/inventory_thumbnail.rs` | Inventory: pure sorting / filters and per-generation view cache in `view.rs` (index, sorting and filtering in parallel with rayon), persistent commands and preferences in `controls.rs`, filtered tree including the parent folders, expansion states per tab, results drawn according to the visible area without a limit of 500 and status area of fixed height; scrolling on both axes, width of the names measured in the visible area then kept for the virtual results, commands adapted to small widths; menus per type (`inventory/context_catalog.rs` builds native commands with live permissions and caches a complete locale-specific, command-free catalogue for customization regardless of the clicked type; `inventory/menu_layout.rs` resolves stable identities, eight-cell icon bars, a recoverable hidden zone, independent dividers and named groups; locked presentation hides recursively empty groups without changing the saved arrangement; the movable layout lock and its containing groups/bars cannot be hidden, and legacy fixed Delete-footer placements migrate to the bottom icon bar; `inventory/context_customize.rs` handles layout editing in an adjacent settings companion, locking and bounded undo without executing commands; one common arrangement, group filters, expansion and lock state are stored globally across inventory types in `InventoryPreferences::context_menus`; `inventory/context_notecards.rs` validates a bounded, versioned presentation-only snapshot and uses native notecard upload/download callbacks before replacing settings; `inventory/context_notecards/picker.rs` uses shared inventory view/tree caches for the searchable notecard hierarchy, virtual rows and bounded descendant loading; initial/reset menu defaults preserve the supplied shared arrangement and open groups without replacing saved customizations; save/restore confirmations use the same five-second success notice as inventory mutations, shared by both window presentations), multiple selection with grouped add / detach, renaming in the row after creation or on request, folder windows limited to their descendants with a filter of their own, clipboard shared between windows and native Ctrl+C / Ctrl+X / Ctrl+V shortcuts according to the focus of the list in `clipboard.rs`, Delete and bottom-of-window trash through the shared deletion in `delete.rs`, the keyboard shortcuts of the lists in one table (`shortcuts.rs`: what each key does, and the labels the tooltips and the menus show), the selection keys and the type-ahead (`select_keys.rs`: native IME composition offered at the list, `ImeEvent::Commit` accepted, a click starts a new prefix), the desktop file manager's menu entries and the explorer's empty-space menu (`context_catalog/explorer.rs`), drag modes and the right-button drop menu in `drag.rs`, properties and confirmations, previews / editing of notecards and scripts, reading of the animation statistics; image editor with six actions, tree picker and screenshot of the scene without the interface; decoding / resizing / encoding off the render thread and execution of the actions after the interface is drawn |
| `world/inventory/actions.rs`, `world/inventory/wearable.rs`, `world/inventory/demo.rs`, `world/inventory/preview.rs`, `world/inventory/tests.rs`, `world/inventory/background.rs` | Permission rules, moves / copies / links and offers, preparation of the Marketplace listings, default clothing assets and synthetic scenario; v3 inventory cache with full permissions and AIS favorite metadata; the whole inventory fetched in the background from login on (port of LLInventoryModelBackgroundFetch: batched recursive AIS reads, at most 19 in flight) |
| `aurora-net/src/inventory/operations.rs`, `aurora-net/src/inventory/thumbnail.rs`, `aurora-net/src/session/inventory_upload.rs` | AIS mutations with read-back, remapping of the UUIDs assigned by the server, UDP creations / copies and acknowledgements with expiry, saving of the documents through capabilities; AssetUpload / Xfer upload of clothing before the item is created; free thumbnails through InventoryThumbnailUpload, JPEG2000 POST then AIS and read-back |
| `aurora-assets/src/j2k/encode.rs` | Aurora's own JPEG2000 encoder for uploads and thumbnails: the layers of Firestorm's release builds, square RGB / RGBA thumbnails of 64 to 256 pixels, alpha preserved |
| `logging.rs`, `cache.rs`, `cache_key.rs`, `credentials.rs` | Logs (written by the `aurora-log-write` thread from a bounded queue, so a stalled disk never holds a thread that logs, and flushed to the disk once per second, so a frozen and reset PC keeps them; the capture of the lines one thread logs, and in memory the last warnings and the recent output of the diagnostics, for the Dev Toolbox), disk cache (`cache/store`, one store per grid under one size limit: Second Life's (main and beta) at its root, any other grid's in `grids/<hash of its login address>`, because the same asset id can name another asset there; Second Life's sounds in `grids/second-life`, never the root's `sound`, which earlier versions fill with any grid's; `Scene::change_store` moves the asset loaders to the grid's store at login; `cache_key.rs` keeps the key of the files in the OS vault), remembered password (OS vault) |
| `open_files.rs` | The open-file limit on Linux and macOS (#2970): at startup the soft limit is raised to the hard one (macOS: at most `OPEN_MAX`, 10240), and both are logged (`open files:`). A desktop session's 1024 ran out in a busy region, and the drivers' refused descriptors came back as a GPU device loss |
| `open_path.rs` | Files and folders handed to the system's file manager or viewer (`xdg-open`, `open`, `explorer`), the launcher waited for on a short thread so that none stays a zombie process |
| `dev_toolbox/`, `ui/dev_toolbox.rs` | The Dev Toolbox (Advanced › Dev Toolbox, Ctrl+Alt+D; the former Preferences › Debug page): every tool with its stable identifier (J2, L1, R3…), kind, icon and group, the layout the user arranges and its saved form (new tools join their group, removed ones stay out), the anonymisation of what is copied ("Avatar 1", "Me", from every resident the session knows: the name cache with the names it forgot, every avatar seen in an update or a coarse location, the friends, the open conversations, the blocked residents and the recent people, rebuilt only when one of those stores changes) and the header of a copy (`dev_toolbox/`); the window: target bar, groups dragged in Customize, "Send a diagnostic", the last warnings (`ui/dev_toolbox.rs`). The agents' guide is docs/DEV_TOOLBOX.md; `AURORA_DEMO_TOOLBOX` |
| `world/rlva_selftest.rs`, `world/rlva_selftest/`, `app/rlva_selftest.rs`, `ui/rlva_selftest.rs` | The RLVa self-test (Dev Toolbox T1, development builds only): the runner and its step types, the inventory and relay factory, the guard of what a case may send, the phase 1 and phase 2 cases, the cleanup, the report and the offline simulator (`world/`); the tool, the frame step and the hand-over to the send and receive paths (`app/rlva_selftest.rs`); the confirmation dialog and the report window (`ui/rlva_selftest.rs`). `AURORA_DEMO_RLVA=selftest` |
| `legacy_profile.rs` | Where a Legacy Viewer keeps an account's files on this computer, for the imports that read them: its application folders on each system, the account's folder in them |
| `ui/conversation_log.rs`, `app/conversation_log.rs`, `demo_conversation_log.rs` | The Conversation log window (toolbar `conversation_log`, Communicate › Conversation log…, People › Friends' view menu; LLFloaterConversationLog): the filter, the rows with their offline mark and picture, the actions of the selection and the view menu (`ui/conversation_log.rs`); what it asks of the app, a transcript in the History window or outside and an entry removed (`app/conversation_log.rs`); the demo (`AURORA_DEMO_CONVERSATION_LOG`). The log follows the conversations in `world/transcripts.rs` |
| `app/chat_import.rs` | The import of a Legacy Viewer's chat history from Preferences › Chat: its folders looked for off the frame, the import window's list, and what follows a finished import (result line, History window read again) |
| `language_file.rs` | The interface language file chosen in Preferences › Language and updates (an Aurora addition): read and installed once at startup from the settings file (`aurora_i18n::install_user_catalog`), the selection of the list's language or the file (`select`), and what the preferences say of the file in the settings (in use, at the next start, why it is not used). The file dialog is `app/folders.rs`' |
| `cache_location.rs`, `app/folders.rs` | The cache and transcript folders chosen in the preferences (CacheLocation, InstantMessageLogPath): `cache_location.rs` reads the cache's choice from the settings file at startup, before anything uses the cache, and removes the previous cache when the folder changed (only the viewer's own folders); `app/folders.rs` runs the folder dialog off the frame, and moves the account's transcripts at once through `chat_log` |
| `settings/autotune.rs`, `app/autotune.rs`, `ui/monitor/autotune.rs` | The target frame rate, the Legacy Viewer's Autotune (LLPerfStats): `settings/autotune.rs` is the pure decision (the median of 50 frame times against the target, one step at a time, the avatars in full first, then the draw distance, back-off against oscillation) and the `Hold` that keeps the user's own draw distance and avatars in full apart (the settings file, the graphics level shown and a saved profile read the user's, as for draw distance stepping and the photo quality); `app/autotune.rs` measures each frame's work without the frame limiter's wait, pauses it (background, teleport, photo quality, stepping, VR), writes the decisions, hands the scene the avatars kept in full (always render fully, friends when friends are always shown fully: `scene::impostors::in_full`) and gives the user's values back on Stop and at the logout; `ui/monitor/autotune.rs` is the resource monitor's section with its controls |
| `settings/backup.rs`, `app/settings_backup.rs`, `ui/options/backup.rs` | Back up and restore the settings (the Legacy Viewer's Backup tab), Preferences › Language and updates › Backup: `settings/backup.rs` is the one-file format (the settings without the login nor this PC's window, folders, devices and machine id, the windows' layout, the skin's JSON files, each account's preference files by a fixed list of names) and the restore that keeps this PC's values; `app/settings_backup.rs` runs the file dialogs, the reading and the writing off the frame, then puts back the layout, the skin and the accounts' files (not the logged-in account's); `ui/options/backup.rs` is the confirmation with the parts to restore, which swaps the settings as the undo of a reset does |
| `settings/stream_list.rs`, `app/stream_list.rs` | Advanced › Media streams backup: the saved music streams (`audio.saved_streams`) to and from the Legacy Viewer's stream list file (its FSStreamList setting as pretty LLSD XML, `stream_list.xml`); `settings/stream_list.rs` writes and reads the format, `app/stream_list.rs` runs the file dialogs, the reading and the writing off the frame and tells the result in a notice |
| `world/open_ims.rs` | Private and group conversations open at logout, kept per account (`open_ims.xml`, extending FSLastOpenIMs) and reopened when FSRestoreOpenIMs is on. Typed entries exclude conferences; older untyped group ids migrate from membership replies. Membership names display immediately; `GroupChats::restoring` tracks visible, unjoined groups until mutes arrive. Incoming traffic remains deferred, blocked previews are removed, and authorized groups quietly use the ordinary start/history path (#1683). Manual sends/calls start normally, while close/snooze cancels pending restoration; previews do not grant RLVa existing-session exemptions. `AURORA_DEMO_CHATLOG=restore[:slow|echo]` exercises the file reader and restoration, optionally withholding mutes until frame 1100 (`echo`: see `world/session_echo.rs`). |
| `world/sent_copies.rs` | Our own messages to a group chat or a conference until the server sends them back, which tells what a "message" event error is about. The Second Life viewer and Firestorm show our session line only when that copy comes; Aurora shows it at once, so Firestorm's "if it does not appear…" sentence could not help and showed for messages everyone had. `SentCopies`, held by each session (`SessionInfo::sent` in `world/groups.rs`), records each part sent (`World::send_session_text`) and the copies as received, before the OmniFilter (`World::own_session_copy`, from `on_im`). A generic error about messages that all came back says nothing; otherwise the notice waits a minute (`WINDOW`) for the copy (`World::expire_unconfirmed_messages`, every frame) and quotes the message when none came. A copy also settles the same text already in doubt or told, as the notice says to send it again; the end of a session (`SessionInfo::end`) gives up what no error is about. A refusal (muted, removed…) is told at once, as before, and the group chat is still joined again before the next message. `AURORA_DEMO_GROUP_ERROR=kept|late|lost` shows each case. |
| `world/session_echo.rs`, `world/group_echo_tests.rs` | The second copy of one chat session message, arriving by the other path (#6319): a group chat rejoined at login can get, for a message also sent as IM_SESSION_SEND, a ChatterBoxInvitation carrying it. `Echoes`, held by each open group chat (`SessionInfo::echoes` in `world/groups.rs`; ad hoc conferences are never matched, both copies shown as on main; emptied at every ending of the session by `SessionInfo::end`: the grid's close, the accepted invitation's 404, a failed start reply, the group left, a conference whose start failed; nothing matched or recorded while the chat is closed), keeps the messages of the last minute (`WINDOW`) by path, sender UUID and trimmed body as received (before the OmniFilter); `World::on_session_invite` (for a chat already open, never offline) and `World::on_session_im` (live only) call `World::session_echo`, and the later copy from the other path is dropped before its sound, unread count, flash and transcript line, each earlier copy matching once. The dropped copy raises the keyword alert the shown one did not (`Echo::alerted`). The Second Life viewer, Firestorm and Alchemy show both copies; `AURORA_DEMO_CHATLOG=restore:echo` reproduces it. |
| `world/region_alerts.rs` | The region's script count change (SimStats, nearby chat) and simulator version change (AgentMovementComplete, a notice) alerts of Preferences › Alerts |
| `world/suitcase.rs` | What stays behind on a Hypergrid trip: the worn items (the Current Outfit's links) outside My Suitcase (folder type 100), which a visited grid using OpenSim's suitcase cannot load; the app asks before such a teleport leaves the home grid |
| `world/region_messages.rs` | A message to the whole region (an IM to nobody: an estate manager's or a god's, GodMessage): its notification and its line of nearby chat, before the rules of conversations (mute, friends only, automatic responses) |
| `world/system_messages.rs` | A message of the grid itself (an IM with no sender or from "Second Life"): a notice of the nearby chat instead of a "System" line; a delivered Marketplace purchase links its Received Items folder |
| `ui/about.rs`, `ui/about/credits.rs`, `ui/about/notice.rs`, `ui/about/libraries.rs`, `app/about.rs`, `system_info.rs` | Help › About Aurora Viewer (LLFloaterAbout): the banner with the logo, the version, the build and the project's links; the Info tab's cards (viewer, computer, graphics, location with RLVa @showloc, network), a click on a value copying it alone, and "Copy to clipboard" in English (`ui/about.rs`, the information gathered by `app/about.rs`); the Credits tab, the team written by hand, the authors of the code Aurora follows kept in step with NOTICE.md by its tests, and the Second Life viewer's contributors read from its `doc/contributions.txt` (`assets/credits/`) and shuffled once a launch as its build does (`ui/about/credits.rs`); the Licences tab, NOTICE.md built into the viewer and read into cards (`ui/about/notice.rs`); the Libraries tab, THIRD-PARTY-LICENSES.md built in and shown as text, only the lines in view laid out (`ui/about/libraries.rs`); the computer (OS, CPU, threads, memory and the viewer's share) read with sysinfo off the frame, shared with the Dev Toolbox's J4 (`system_info.rs`); `AURORA_DEMO_ABOUT` |
| `world/complexity_notice.rs`, `app/render_info.rs` | The avatar complexity notice, port of LLAvatarRenderNotifier: "Your avatar complexity is N" after an outfit change, and how many people around may not see us fully from the regions' `AvatarRenderInfo` answers (the 70 s and 5 min delays, a tenth of change, none in mouselook), shown for Preferences › Graphics › Avatars › Complexity notices seconds (`world/complexity_notice.rs`, pure); the avatars we see handed to the network side every 5 s, our own avatar read every 2 s, the notice as a toast of the notifications and `AURORA_DEMO_RENDER_INFO` (`app/render_info.rs`) |
| `world/collisions.rs`, `ui/bumps.rs` | Bumps, pushes and hits (MeanCollisionAlert): the last 20, one per resident and kind, newest first, the optional nearby chat line and report to the agent's scripts (`world/collisions.rs`), and the Help menu's "Bumps, pushes & hits" window with its copy and avatar menu (`ui/bumps.rs`, LLFloaterBump) |
| `ui/voice_controls.rs`, `demo_voice_controls.rs` | The toolbar's Voice controls window (FSFloaterVoiceControls, FSParticipantList): the title by voice channel, our row, the participants joined / invited / left (left ones removed after 10 s), sort by name or recent speakers, Leave call, the RLV restriction |
| `grid_status.rs`, `grid_status/tests.rs`, `ui/grid_status.rs`, `app/grid_status.rs`, `demo_grid_status.rs` | Help › Grid status and the toolbar's Grid status command (LLFloaterGridStatus): the grid's status feed (Second Life's Atom feed, an OpenSim grid's `OpenSimExtras` `GridStatusRSS`), fetched off the frame every 60 s while the command stands on a toolbar or the window is open, read as entries and updates (Atom or RSS 2.0, the status page's HTML), and the new or changed entries that flash the button (`grid_status.rs`); the native window listing them (`ui/grid_status.rs`); the polling, the flash and the window in the frame (`app/grid_status.rs`); the demo feed (`AURORA_DEMO_GRID_STATUS`) |
| `pose_stand.rs`, `ui/pose_stand.rs`, `app/pose_stand.rs`, `demo_pose_stand.rs` | The toolbar's pose stand (FSFloaterPoseStand, FSPose): the eleven poses of posestand.xml, the opening and closing rules as ordered effects (the AO paused, the optional ground lock, every animation stopped, the pose started and stopped through AgentAnimation), the FSPoseStandLock / FSPoseStandLastSelectedPose settings (`pose_stand.rs`); the window, a list of poses and the lock (`ui/pose_stand.rs`); the effects sent and the window's opening / closing followed each frame (`app/pose_stand.rs`); the offline scenario (`AURORA_DEMO_POSE_STAND`) |
| `settings/autoresponse_account.rs` | The automatic responses of each account (#5024, the Legacy Viewer's settings_per_account.xml): the modes, rejections and texts of `Settings::autoresponse` are bound at login to `accounts/<id>/autoresponse.json`, written only by the viewer logged in to that account, while settings.json keeps the values of before the login; the first account takes the former shared values, the next ones their texts with every mode off |
| `settings/test_hold.rs` | The user's own settings while the test variables of a launch (`AURORA_*`) hold others: found by comparing the settings before and after them (`Settings::for_this_launch`), written to the file in their place (`to_saved`), let go when the user changes them; a choice that writes several settings goes through `Settings::choose` |
| `settings/registry.rs` | The settings by name (`camera.fov`), read from their serialised form so that the list cannot drift: kind, value, default, and a change that goes back through the settings' deserialisation and `sanitized`. Keeps out the login, this PC's values, service keys and any text holding a UUID; `Locks` is the rule for what RLVa holds |
| `ui/camera_position.rs` | The camera position window (LLFloaterPreferenceViewAdvanced) of the Controls window's Position button: the live camera and focus offsets and the distance, Reset angles, save as a camera position; its offset fields are also Preferences › Camera's, and keep a value set past their range |
| `ui/debug_settings.rs`, `app/debug_settings.rs` | The Debug Settings window (LLFloaterSettingsDebug) over `settings/registry.rs`: search, changed only, the editor of each kind, Copy name, Reset, the warning; a setting's comment is what Preferences says of it (`options::describe_settings`) |
| `ui/quick_prefs.rs`, `app/quick_prefs.rs` | The toolbar's Quick preferences command (FloaterQuickPrefs): seven of the nine default rows of the Legacy Viewer's quick_preferences.xml (Tags Offset and Color Under Cursor have no Aurora setting) bound to the typed settings Preferences edits (each row sets the same field with the same clamp), Hover Height, Max Bandwidth, Max Complexity, and the environment block shared with the Environment window (`EnvironmentUi::selector_body`); changes are applied and saved like Preferences' (`ui/quick_prefs.rs`); the window in the frame and its demo (`app/quick_prefs.rs`, `AURORA_DEMO_QUICKPREFS`) |
| `ui/phototools.rs`, `ui/options/phototools.rs`, `app/phototools.rs` | The toolbar's Phototools command (FloaterPhototools, floater_phototools.xml): the window's tabs and collapsing sections in the Legacy Viewer's order (Environment, Light, Depth of field & glow and General so far; the others appear with their changes; while the photo window is open the rows it overrides are its own values, `options::PhotoLayer`), the environment block shared with the Environment window (`EnvironmentUi::selector_body`), and the rows of Preferences it borrows (`Cx::borrow`, one call per row so that the Legacy order wins) through `options::phototools_section`, with an `OptionsUi` of its own fed by `OptionsUi::share_from`. The Legacy rows left out are listed at the top of `ui/options/phototools.rs`. `app/phototools.rs` applies a change like a change of Preferences and opens the new-preset editors. |
| `director.rs`, `director/shots.rs`, `director/group.rs`, `camera/track.rs`, `ui/director.rs`, `ui/director/shots.rs`, `app/director.rs`, `app/director/shots.rs`, `director_capture.rs`, `director_anim.rs`, `director_keys.rs`, `ui/director_capture.rs`, `ui/director_key_rows.rs`, `ui/director_drag.rs`, `app/director_extra.rs`, `director_library.rs`, `director_montage.rs`, `director_thumbs.rs`, `director_ffmpeg.rs`, `ui/director_library.rs`, `ui/director_ruler.rs`, `app/director/library.rs`, `aurora-render/src/thumbnail.rs`, `aurora-updater/src/ffmpeg_pack.rs` | The Director (the toolbar's `director` command), Aurora's own: a camera track laid out in the world, then played with the interface out of sight, for filming. `camera/track.rs`: the keyframes (a pose: position, full rotation, view angle, as the flycam's) on a timeline, and the curve between them (cubic Hermite with Catmull-Rom tangents on an uneven timeline, the rotation on the quaternion's components kept in one hemisphere, the lens bounded by its two keyframes; `handles` gives the same span as a cubic Bézier), `even_speed`, `advance`. `director.rs`: the timeline around it (the playhead, the selected keyframe, what "Add keyframe" does, the playback with its start delay and its hold on the last view). `Camera::set_track_view` hands the view to the track while it plays or the playhead is held, in front of the flycam and the free camera, and gives it back with the roll it had; RLVa's camera limits still apply in `Camera::update`, and `Rlva::camera_restricted` refuses the playback, the scrub and "Go to". `ui/director.rs`: the window (in six tabs, `Tab`: Track with the selected keyframe, the path and the playback; Camera with the live camera, the photo mode's Freeze the world, the lock, the shots and the path by hand; Look with the picture, the fades and titles, the isolation and the environment block of Quick preferences; Filters, the Photo window's looks and LUTs (`ui::looks_editor`, the same stack: `App::live_look` draws it over the Director's picture while its window is open, `director_render_look` over each frame of a render); Output; Library), the timeline strip above the bottom bar, the track in the world on the world layer (path, a dot each second, a camera at each keyframe, the Bézier handles of the selected one) and the start delay's countdown. `app/director.rs`: the view taken for a keyframe, "Go to" (the flycam, the free camera or the alt-camera), the playback (`director_playing`: `draw_ui` draws the world alone, `huds_shown` drops the HUDs unless RLVa locks one, no selection outline), Escape, the free camera shared with the photo window (`photo_free_camera`), and `AURORA_DEMO_DIRECTOR`. The pace is the track's: `set_span` and `set_span_speed` give a segment its time or its mean speed and move the keyframes after it, `set_duration` stretches them all, a keyframe's `rest` stops the camera on it. The lock (`director::Lock`: a joint of an avatar or an object, a smoothing) keeps its target in the centre of the view: `App::director_target` reads the joint as it was last drawn (`Scene::joint_world`), `director::follow` smooths it, `Camera::aim_at` turns the user's own camera to it after each `Camera::update` (no keyframe needed), and the track's view is aimed by `Pose::aimed` with `Track::lock_weight` (each keyframe's `locked`, blended between two). `director::Format` is the picture's proportions (guides while editing, black bars while playing), with the rule of thirds; `App::director_pointer` hides the mouse pointer while the track plays. `director::History` keeps the track's changes for undo and redo: it notices them (`observe`, once the mouse is released) instead of being told; `App::director_key` gives Delete, Ctrl+Z and Ctrl+Y to the Director while it has the keyboard (`ui::director::keys`: the last press of a mouse button landed on its strip, its window or a keyframe in the world). The photo's isolation (`world.photo_isolation`) is open with the Director as with the photo mode (`photo_isolate_frame`): the window's section and the choosing in the scene (`ui::director::isolate_picking`) go through `photo_isolate_out`, the photo mode's own. `Director::key_color` fills the isolation's empty background with a flat color (`FrameParams::cutout_key`: the post pass mixes it where the cut-out's coverage is 0, in place of the live view's checkerboard; a snapshot keeps its alpha). `recorder.rs` records a film: `Tool::probe` asks the ffmpeg found (`find_on_path`, or chosen) for its encoders on a thread, `arguments` writes what it is run with (raw RGBA on its standard input, the picture cut by `picture`), `Recording` hands the frames to a writer thread through a short queue (`Pace`: one frame every 1 / fps second of the clock, repeated when the viewer or the encoder is late, so the film keeps real time) and `Finishing` waits for the encoder's end; `App::director_record_frame` asks the renderer for the view when a frame is due (`capture_scene`, as the photo's backdrop) and `director_recorded` takes it; `FrameParams::cutout_alpha` keeps the coverage in the live frame's alpha for a format with transparency. `Track::to_file` / `from_file` (`TrackFile`, global positions, checked as outside data) save and load a track in `<account>/director/`, on a thread; `track::hand_held` shakes the played view; `App::director_dof` gives `dof_frame` the Director's lens. `director/shots.rs`: the shots (`make`: orbit, dolly zoom, crane, tracking, push in, pull out, fly-over, from `Here`, the current view and its centre; `lay`: one change of the track, so one undo step) and what a keyframe adds for them (`Keyframe::shot`, `KeyShot`): the easing of the way to it (`Ease`, applied to the span's time in `Track::span`, so the path, its length and its pace stay), the dolly zoom's lens (`dolly_fov`, from where the camera is on the way, in `Track::span_pose`) and the target it travels with (`anchor`, applied by `travelled` in `Director::view`); `ui/director/shots.rs` is the Shots section and the keyframe's rows, `app/director/shots.rs` the centre of a shot (`director_shots_here`), the travel's anchor and `AURORA_DEMO_DIRECTOR=orbit`. The path by hand (`director_capture.rs`: `Take` keeps the live view twenty times a second, `simplify` keeps the fewest views that leave the others within the detail's tolerance at their own time, `keyframes` lays them after the end of the track through `Track::push_keys`, one undo step; its section `ui/director_capture.rs`). A keyframe's own extras (`director_keys.rs`: `KeyExtra` on each `Keyframe`, `ExtraFile` in the track file under `extra`, absent when nothing is set): an animation started there and the later keyframe that stops it (item id and name, never the asset id), its aperture and focus (`lens`, read by `director_dof`) and its time of day (`sun`, the photo layer's sun over the local environment in `photo_light`); `director_anim.rs`: `Schedule` turns the passing of the keyframes, by the playback or by a render (`RenderJob::time`, never backwards), into starts and stops, and stops everything the track started when either ends; `app/director_extra.rs` plays them through `actions::animation_playable` and AgentAnimation (in a render `World::preview_animation`, here alone, its first picture waiting for them: `RenderJob::wait_for_animations`), takes the path, and `ui/director_key_rows.rs` shows the selected keyframe's rows. `ui/director_drag.rs` drags a keyframe's camera in the world (`Grab`: slide, Ctrl lifts, Ctrl+Shift turns, as the build tool's grab) and draws the move and turn handles on the selected cameras (`key_gizmo`, the IK editor's `ik_edit::gizmo`). `director/group.rs`: several keyframes selected (`Director::group` beside `selected`; Ctrl + click toggles, Shift + click takes a run), moved as one (`moved`, about their `centre`), shifted in time together (`Track::move_times`), deleted together, and given the setting changed on the one shown (`spread`). The library (`director_library.rs`, pure): a montage's file (`MontageFile`, its shots by track name, in `<account>/director/montages/`), the file a montage is exported to with its tracks (`BundleFile`), the checks of every file read (size, version, finite numbers, counts), free names for an import, the rename of a track in the montages; `ui/director_library.rs` draws the saved tracks (rows with Load, Rename, Delete; Import and Export), the montage (shots moved up and down, its length, Play and Film) and, in Output while no ffmpeg is found, the help (`ffmpeg_section`); `app/director/library.rs` reads and writes the files on threads, starts a montage and keeps the thumbnails. `director_montage.rs`: `MontagePlayer` puts each shot's track in the Director's place in turn, cutting with the time left of the frame, so that its playback and its film are one; the track being edited comes back at the end. `director_thumbs.rs`: the keyframes' thumbnails by view (`PoseKey`), in memory only; the renderer copies the frame and reads it back without waiting (`aurora-render/src/thumbnail.rs`, `Renderer::thumbnail_request` and `thumbnails`), `ui/director_ruler.rs` draws them above the keyframes, with the ruler's zoom (`View`: Ctrl + wheel, the buttons, following the playhead). `director_ffmpeg.rs`: "Look again" reads the PATH as it is now (the system's and the user's, then the usual install folders), and the project's ffmpeg pack (`aurora-updater/src/ffmpeg_pack.rs`, offered only once `PACK` is filled in; size and SHA-256 checked before it is unpacked), installed beside the media plugins. |
| `director/lights.rs`, `director/lights/desk.rs`, `ui/director_lights.rs`, `app/director/lights.rs` | The studio lights that change along the Director's track, Aurora's own. `director/lights.rs`: the track's own copies of up to eight studio lights and its light changes (`TrackLights`, in `Track::lights` and in the track's file), each a moment, a fade, and what some lights become, how strong they are and their colour apart; the first is the Start. `at` gives every light at a moment, or once a change is over (`Moment`): a fade is gentle at both ends and even to the eye, a colour goes through the mix of the two, and a second change takes over from where the light is. The changes follow what moves the rest of the camera's row (`span_changed`, `stretched`, `begins_at`, called by `Track`), not one keyframe. `mended` reads them from a file as data from outside; a texture is kept by its item, never an asset id. `desk.rs`: they are edited as a set of studio lights laid in the place of the user's own (`lay`), so that the Studio lights window, the handles and the texture picker work on them as they are; what was touched is then written in the change selected, or in the light for the whole track, and the user's own are back (`clear_away`; `App::placed_desk`). `App::track_lights_on` is the one condition for what shines, what is edited and what has the keyboard: with the Director open, such a track shows its own lights and no others. `ui/director_lights.rs`: the lights' row of the strip, on the ruler's own seconds (`Lane`), and the Track tab's section; `AURORA_DEMO_DIRECTOR_LIGHTS` |
| `director_render.rs`, `film_memory.rs`, `director_titles.rs`, `film_sound.rs`, `app/director_render.rs`, `ui/director_output.rs`, `ui/director_look.rs`, `aurora-render/src/film_readback.rs`, `aurora-audio/src/record.rs` | The Director's films beyond the live recording, Aurora's own. `film_readback.rs`: a film frame (`Renderer::film_request`: the window's 3D view, or the frame drawn offscreen at the film's size) is copied into a small ring of readback buffers, mapped after the submit and answered with a later frame's result (`Renderer::films`), never waited for; the live film now takes its frames there (`App::director_film_ask`, up to `LIVE_FILM_FRAMES` in flight, each paced at the instant it was asked). `director_render.rs`: the offline render (Render in the Output section): `render_size` (Window, 1080p, 1440p, 4K, the track's picture format), `Schedule` (frame `n` at `n / fps`, the last on the track's end), `RenderJob::plan` (a film frame when few are in flight, the writer keeps up and its instant is in the real clock's past, else a window frame every 250 ms at most), the world's clock (`RenderJob::hold` through `App::photo_hold`: a film frame steps `1 / fps`, a window frame holds the world as a photo's later parts, but lets the network's events in while the render waits; they are stamped on that clock, `App::director_render_stamp`), the writers (`Recording::offer` to ffmpeg, `PngWriter`'s threads to PNG images). `film_memory.rs`: the video memory a render takes beside the window's (`Need`, the film's own render targets) against what is free, the other programs' share counted where `gpu_load.rs` reads it: a size that does not fit is refused with the largest that does (`Fit`), and a render that runs short of room waits for it, then stops (`Watch`). `director_titles.rs`: the fades and title cards (`Finish`, saved beside the track by `SavedTrack`, the file's version unchanged), the frame tint step (`Tint`, an `OverlayEffect` of the RLVa overlay pass, reusable for a crossfade), the cards drawn on a thread with resvg from the bundled fonts and the system's, placed by `card_rect` and drawn as overlay rectangles (`overlay_rect`, `shaders/rlva_overlay.wgsl`). `record.rs`: the audio engine's own mix of the channels chosen, at the user's volumes, in blocks through a bounded queue, the frames lost counted; `film_sound.rs` writes it as raw float beside the film, silence where it was lost, fits it to the picture's length and muxes both (`recorder::mux_arguments`: AAC in MP4, PCM in MOV, Opus in WebM, FLAC in MKV); a film with sound keeps every frame (`Pace::uncapped`). `ui/director_output.rs`: the Output section (Live and Render, the format, size, sound, More options, progress and Stop); `ui/director_look.rs`: the Fades and Titles sections. |
| `vehicle_hud.rs`, `app/vehicle_hud.rs`, `ui/vehicle_hud.rs`, `demo_vehicle.rs` | The vehicle instruments (wolf menu › Vehicles: Boating, Flying, Driving), Aurora's own. `vehicle_hud.rs`: the modes, their instruments and the saved choices (`Prefs`), and the maths on plain values: the speed from where we are drawn (`Motion`), the vehicle's forward and level (`Calibration`), the region's and the felt wind, the border, the land and the shallows ahead, collision courses, the lap timer. `app/vehicle_hud.rs`: what they read in the world each frame, only while a mode is shown, and RLVa's limits (`@showminimap`, `@shownearby`: no radar; `@showloc`: no region name). `ui/vehicle_hud.rs`: a `bare_window` per instrument, kept in mouselook, and the menu; `ui/vehicle_hud/instruments.rs` draws each of them, with the arcs and shapes of `ui/vehicle_hud/paint.rs`. `demo_vehicle.rs`: `AURORA_DEMO_VEHICLE` |
| `camera/second.rs`, `ui/second_camera.rs`, `app/second_camera.rs`, `aurora-render/src/second_view.rs` | The second camera (World › Second camera, the toolbar's `second_camera` command), Aurora's own; the idea comes from SnowPastel's multi-view-viewer (NOTICE.md). `camera/second.rs`: the framings (`Framing`: Face, Full body, Back), the user's turn and zoom (`Orbit`), the shot that frames our avatar (`shot`, turned with the body, not the head) and its smoothed follow (`SecondCamera::follow`). `app/second_camera.rs`: our avatar as last posed (`Scene::face_world`, the feet's joints), the view asked of the renderer once a frame before the culling (`Renderer::second_view`), whose frustum the CPU culling takes in beside the window's (`CullView::second`: terrain, water, blended faces), and why it pauses: out of the world, mouselook, an RLVa hold on the view (`Rlva::second_camera_blocked`); `AURORA_DEMO_SECOND_CAMERA`. `ui/second_camera.rs`: the window, the picture edge to edge (dragged: the orbit; the wheel: the zoom; a double click: back to the framing) and the framing's choice floating over it while hovered. `second_view.rs`: a second external `Backend`, made on a worker the first time (`Making`: the frames go on, the window says the picture is being prepared; given up when it is no longer asked for, on a lost device, in VR and as the viewer closes) and let go 120 frames after the last request, draws after the window's frame from a copy of its packet (`packet`: the GPU culling's view of the second camera, the blended faces back to front from it by `resort_blend`, no HUD, selection, depth of field nor impostor card) into a texture of its own, which egui shows through a paint callback (`paint`, `replace`) one frame late, with no readback. |
| `window_display.rs` | Shared monitor identity and placement recovery for the viewer and detached windows: per-PC settings retain display name, geometry, scale and each detached window's position; restore scale-adjusted offsets, preserve reachable title bars and fall back to a reachable display when a monitor disappears. Geometry only; window lifecycle stays in the existing viewer/outside paths. A monitor name is `GetMonitorInfoW` on Windows (winit 0.30.13's `MonitorHandle::name` panics on a stale handle) and winit's `name` on Linux and macOS. |
| `outside.rs`, `outside/demo.rs`, `outside/carry.rs`, `outside/activation.rs`, `app/outside.rs`, `aurora-render/src/outside.rs` | The windows of the interface outside the viewer's window (#925), Aurora's own. `aurora-render/src/outside.rs`: the render thread's side, one surface per window on the viewer's device, drawn with the interface's renderer from the frames the viewer hands over (`Renderer::open_outside`, `draw_outside`, `close_outside`), never synchronized with its screen where the surface offers another mode. `outside.rs`: the viewer's side (`Outside`): the native windows, each with its own input state and where its events go (`Route`: its own pass, or the pass of a dialog over it), requested by the title-bar button or a title-bar drag past the viewer's edge, and their passes run inside the viewer's pass as egui's immediate viewports; a window is handed to the renderer only when its shapes, its size or a texture changed, and never before the system asked for its first picture (its title bar is drawn by then); the rule of the keys that go on to the viewer (`key_goes_on`), the viewer in front while any of its windows has the focus (`in_front`), and the wish of a window of the interface to be outside, kept with the layout (`wanted`, `ask`, `seen`, `Outside::reconcile`). `app/outside.rs`: the frame's steps and the events of the windows outside in `App` (`outside_frame_start`, `outside_window_event`, `App::in_front`). `outside/demo.rs`: the test window of `AURORA_DEMO_OUTSIDE`. The button and the body outside are `widgets::Floater::goes_outside` (every plain window but the Dev Toolbox) and `show_outside` (`ui/widgets.rs`). `outside/carry.rs`: an item dragged out of one of the viewer's windows stays in hand until a click drops it in another, since a held drag is only sent to the window it began in; the cargo stays egui's, taken by the drag's own code. |
| `scroll_bars.rs` | Scroll bars for accessibility (Preferences › Accessibility › Scrolling): width (standard, wide, extra wide), the high-visibility `Look` from the palette, arrow buttons, track paging, Shift fine control and middle-click auto-scroll, kept process-wide like the glass; egui's `ScrollStyle` for `widgets::reserved_scroll_style` (the strip's width) and the `Config` the theme installs for `ui/scroll_area.rs`; `AURORA_DEMO_SCROLL_BARS` sets the choices for a demo run |
| `ui/scroll_area.rs`, `ui/scroll_area/tests.rs` | Aurora's `ScrollArea`: egui's, with the same builder, whose bar it draws and drives on stock egui (egui's bar keeps its strip, painted transparent and hover-only): the look, arrow buttons, gliding track paging, the steady drag, Shift fine drag, middle-click auto-scroll (an egui `Plugin` takes the press that ends it out of the input) and `stop_autoscroll` for widgets that give the middle click a meaning; the offset set before the layout, with an explicit scroll in the same pass so a list stuck to its bottom does not snap back; the tests drive a real egui context. Not every window uses it yet (the AV plan) |
| `ui/surface_opacity.rs` | Opacity of what lies over the world (Preferences › Appearance › Skin): the focused, unfocused and Conversations window rules (`level`, simpler than the Legacy Viewer's), plus bars, menus, the chat over the world, name tags, the mini-map and the pie menu. `fade_after` fades a layer's surfaces by their palette colour, leaving text and pictures; nothing is walked at 1. Ignored in high contrast and when Disable glass is on |
| `stream_title.rs`, `ui/stream_title.rs` | World › Stream title (FSFloaterStreamTitle, FSStreamTitleManager): the parcel radio's title now and the titles played before, a new one kept when it differs from the last, at most `audio.stream_title_history` (`stream_title.rs`, fed by `App::update_audio`); the window with the sliding title and its History button, Aurora's text-only look laid over the world and dragged anywhere, and the history window with its selection, copy, Clear and maximum (`ui/stream_title.rs`) |
| `movement/crouch_toggle.rs` | Crouch as a toggle (FSCrouchToggle): the Down key's latch, let go by a jump or flying |
| `world/chat_log.rs`, `world/chat_log/`, `world/transcripts.rs` | Conversation history on disk, like the Legacy Viewer (LLLogChat, LLIMModel::logToFile). `chat_log/format.rs`: text of a line (`[YYYY/MM/DD HH:MM]  Name: text`, SLT time, following lines preceded by a space, `:` of a name written `%3A`) and its reading back; `names.rs`: file of each conversation (`chat`, Legacy display and username 1:1 forms, `<group> (group)`, dated conference), forbidden characters, reserved names of Windows, date in the names, `conversation.log` target lookup, candidate discovery across dated/undated spellings, naming-scheme detection, and shared append target selection (`shared_file_path`: the existing spelling, then the file the Legacy Viewer reads back with either date setting, whatever Aurora's own: the current period's dated file, else the undated one, else the newest dated one, else a new undated one); `place.rs`: where an account's files go (`accounts/<uuid>/chat_logs/<grid>`, or, with the user's yes to sharing, the Legacy Viewer's `<folder>/<first_last>`; another account's folder or, on the beta grid, the main-grid one refused) and the checks of a folder picked in the preferences (refused, a Legacy Viewer's folder to ask about, or a plain one), both run on the transcript thread; `store.rs`: folder of an account on a grid (location and sharing per account and grid in `settings/chat_log.rs`, with the `chat_log_legacy_default` migration), `aurora-chatlog` thread that places the account and checks picked folders (`place`, `check`, `locate`), resolves and caches shared append targets per epoch (resolved again on a new day, when the file is gone or when a file ranked higher appears) and appends lines (file opened, written and closed again for each batch), and reads back the history shown when a group chat, a conference or the nearby chat opens (the combined time-ordered tail of the newest files in a shared folder, `LOG_RECALL_SIZE`; a 1:1 conversation reads the Chat Service's stitched history instead, `world/chat_service/stitch.rs`); `transcript.rs`: single-file offset index or merged, time-ordered, deduplicated streaming multi-file `MsgRef` index (`HistorySource`) for the History window of those conversations in pages of 100 messages, without holding transcripts in memory, plus page-by-page search; `import.rs`: a Legacy Viewer's transcripts brought in one way (its folders on each system, InstantMessageLogPath, merge by time without what the Aurora file already has, one file at a time on the transcript thread, plus its `conversation.log`); `conversations.rs`: the conversation log (`LLConversationLog`): its entries, `conversation.log` in Legacy format (read at login and written whole after a change on the transcript thread; entries older than 120 days dropped; in a shared folder the Legacy Viewer's is only read, the session's entries listed until the logout), its merge, sort and filter; `chat_log.rs`: facade opened at login and closed at logout, settings, the placement asked from the transcript thread and applied when it comes (lines, histories, the conversation log's read and the login import waiting for it; epochs drop older answers). `transcripts.rs` links the conversations to the files: file name of a session, lines waiting for a name, history requested before the first write, history lines (`Origin::Log`, `Origin::ServerLog`) placed before the new ones, merge with the history of the group chat server, stable numbering of the lines for the view (`LineClock`) |
| `world/chat_service/`, `world/chat_log/service/`, `world/direct_history.rs`, `world/direct_history/` | The Chat Service's direct (one-to-one) IM history, port of the Second Life viewer 26.5 (LLChatServiceHistory, LLChatServiceHistoryCore; Firestorm has ported it on its development branch, not released yet). `chat_log/service/`: the archive's CSV rows (`csv.rs`), a message captured or read back (`message.rs`), the merge with the live session without duplicates (`merge.rs`, replace_history). `chat_service/`: the sans-I/O manager (`manager.rs`: lifecycle, gates, residents, actions with tickets; `sync.rs`: the conversation list and the history pages; `delete.rs`: Delete Transcripts in steps; `masks.rs`: RLVa's `@recvim` in the rows, Aurora's own (#5246): our RLVa busy replies never shown nor kept, the row of an IM the viewer masked given the masked text before it is shown or archived, the masks kept until their rows come back and then by row id), `offers.rs`: how a stored row of an offer or an automatic response reads, worded like the live offer's line (Aurora's own, #4891), `storage.rs`: its files (`accounts/<uuid>/chat_service/<grid>`, beside `chat_logs`: one `chat_service_<resident uuid>.csv` archive per resident, `chat_service_index.csv`, `chat_service_state.xml`, Aurora's `chat_service_rlva_masks.txt`; `.tmp` then rename, durable state, torn tail truncated, corrupt archive set aside), `stitch.rs`: the read that stitches a resident's plaintext and archive (200 rows for a conversation, 10 000 for the History window), for every 1:1 conversation while logged in (the manager runs at every login): in a shared Legacy Viewer folder every candidate file whole (Legacy/username/dated and `conversation.log`-named, `all_candidate_files`, duplicates removed among dated lines), in Aurora's own folder `<stem>.txt` and `<stem>-YYYY-MM.txt` only (`transcript_family`); lines without a date go after the dated ones (mergeDirectHistory). `direct_history.rs`: the World's side: starts the manager at login, feeds it the region, the mute list and the names, runs its storage on the `aurora-chatlog` thread (`ChatLog::run_job`), places the stitched history in a private conversation (`Origin::Log`, never unread) and in the History window (with the transcript source's stem while the resident is not named yet), reloads it when folder placement settles or changes, and captures the live messages and offers (an offer's service copy as a second live row of its card or notice); online receipts captured before `ui::bars::clock::GridClock`'s first accepted HTTP Date can be refined once on a continuous computer clock, and only the affected open conversations are recomposed, with the original transcript logging time preserved (#6215); setting `chat_service_history` |
| `world/social_history.rs`, `world/recent.rs` | Per-account/grid recent residents in `accounts/<uuid>/social/<grid>/social_history.json` follow Keep a conversation log. Independent `open_tabs.json` checkpoints preserve tab recovery when logging is off. New people/tabs checkpoint within two seconds and activity-only changes within 30 seconds. A logout, the exit and a switch of the log setting hand the last state to the worker without waiting for the disk: its end is a `saves.rs` ticket, dropped by the worker as it ends, which the exit waits for (bounded) and the next session's read comes after. Recent keeps the newest 1,000 UUIDs and bounded region labels. `chat_service::Action::ConversationsListed` forwards the shared manager's validated list to Recent; names resolve through the ordinary cache and publication rechecks service consent and server-loaded mutes. There is no additional HTTP client. Hashed custom URI keys deliberately differ from transcript names; the legacy unscoped open-tab file is migrated into the main-grid profile only and left unchanged for older builds. |
| `ui/notifications.rs`, `ui/notification_center.rs`, `ui/notification_center/presence.rs`, `ui/notification_center/aurora.rs`, `ui/friend_moment.rs`, `app/friend_moment.rs`, `app/moment_preview.rs` (previews from the Dev Toolbox, V1 to V6), `ui/moment.rs`, `ui/gift_moment.rs`, `ui/gift_moment/tint.rs`, `app/gift_moment.rs`, `ui/teleport_moment.rs`, `app/teleport_moment.rs`, `world/notifications.rs`, `world/notification_history.rs`, `world/script_dialog_limit.rs` | Notifications: the list and its answers (`world/notifications.rs`, what leaves it recorded with its outcome; the radio's song has one place there, never counted on the bell; `world/script_dialog_limit.rs`: which older script dialog a new one of the same object replaces, the Second Life viewer's ScriptDialogLimitations), the Legacy style's toasts and bell next to the wolf and the shared cards (`ui/notifications.rs`: script dialog messages and fixed button labels use the shared color emoji renderer, with the original button indices and link dispatch unchanged), Aurora's center (`ui/notification_center.rs`: cards unrolling from the bell at the right end of the top bar and folding back into it (with the islands exactly under the system and bell islands, `NotifUi::column`), "To do" and "History" tabs, paused bell in do not disturb; `presence.rs`: the friends' online / offline toasts at the place chosen in Preferences › Chat, laid out in the room the bars leave (`ui::layout::bars_room`) above the nearby chat lines, waiting at the top right while the cards or the list are out), chosen by Preferences › Aurora › Notifications; the history kept per account (`notification_history.json`, 30 days or 500 entries, and 100 songs of their own, written on a worker thread, read with the tolerant reader); `ui/friend_moment.rs`: a friendship offer in the middle of the view instead of its toast (#465, Preferences › Chat › Notifications, on), on the line of light of the gifts and the teleport offers, answered through the same list (`app/friend_moment.rs`: when it may show, its answers, its demo); `ui/region_message_prompt.rs`: a message to the whole region there too (#1404, same page, on), shown before the friendship offers; `aurora.rs`: the aurora's edge, halo and title of the new version's card in Aurora's center; a resident's teleport offer opening there with a picture of the place, then a welcome once there, and a request to join us with their picture (`ui/teleport_moment.rs`, `app/teleport_moment.rs`; what the two moments share is in `ui/moment.rs`); a resident's gift opening on a line of light in the middle of the view (`ui/gift_moment.rs`, its colours taken from the picture by `tint.rs`, its answers and its light on the world in `app/gift_moment.rs`, drawn by `aurora-render/src/ui_moment.rs`, over the view softened by `aurora-render/src/ui_soft.rs`, its pulse over our avatar and the world by `aurora-render/src/ui_pulse.rs`) |
| `world/region_restart.rs`, `ui/region_restart.rs`, `app/region_restart.rs`, `aurora-net/src/region_restart.rs` | Region restart alert (LLFloaterRegionRestarting): the simulator's notice read from AlertInfo `RegionRestartMinutes` / `RegionRestartSeconds` or OpenSim's `/RESTART_X_…`, and the cancellation (`aurora-net/src/region_restart.rs`, pure); the countdown, its steps (5 min, 1 min, 30 s, 10 s), its sound once per step, its shakes, minimized / closed / back at 30 s, cancelled or left (`world/region_restart.rs`); the alert card in the top third of the view, its pill, the landmark menu, the managers' line and its confirmation, the bell's pinned card, Firestorm's yellow box as the legacy look (`ui/region_restart.rs`); the glue: sound, taskbar flash, Firestorm's view shake (`Camera::shake`), nearby chat line, channel announcement, `EstateOwnerMessage` "restart" -1, the order of the layers (above the toasts, below the open center), the reconnect after the restart, `AURORA_DEMO_RESTART` (`app/region_restart.rs`) |
| `ui/link_health.rs`, `app/link_health.rs` | The link with the agent's region as the user feels it: the pill while the region is silent for 5 s or more (blip, lagging simulator, waking laptop) and its count, read from the main simulator's last packet (`NetStats::simulator_motion`); after a lost link (`NetEvent::Disconnected { lost: true }`: silence of 100 s, event queue given up, region gone, not a kick) the login screen offers to go back to the region and the spot the user was in (`reconnect_place`, the login's `uri:` start, for the same grid and account only); `AURORA_DEMO_LINK` (`app/link_health.rs`) |
| `world/calls.rs`, `ui/chat/call.rs`, `ui/call_invite.rs`, `ui/context/multi.rs`, `voice.rs`, `demo_calls.rs` | Voice calls with a resident, a group or a conference (LLVoiceChannelGroup, LLIMMgr::startCall / inviteToSession): `world/calls.rs` holds the call in progress and its state, asks the credentials (ChatSessionRequest through `NetCommand::Call`), handles the invitations, their notification and the errors; `voice.rs` joins the call's "multiagent" channel instead of the spatial one while it lasts and reports its state and participants. An existing call keeps its transport across teleports even before the destination's region, capabilities or voice backend are known; hangup returns to the destination's spatial rules, and voice disabled, logout or loss of audio output still close the transport; `ui/chat/call.rs` is the strip under the conversation's head (state, timer, participants, microphone, add, hang up); `ui/call_invite.rs` adds residents to a conversation (picker, residents dropped on it, the confirmation that turns a conversation with one resident into a conference); `ui/context/multi.rs` is the menu of several residents chosen in a list, independent of how the list is drawn; `demo_calls.rs` answers the requests and stands in for the voice server in the demo (`AURORA_DEMO_CALL`) |
| `ui/presence.rs` | Status of a resident and the color and shape of its dot, shared by the name plates, the lists, the profiles and our own status: in our regions from the away / do not disturb animations, else a friend's online status, else an automatic response until the next message, else unknown. The shape (`Shape`, `paint_mark`: a disc online, a crescent away, a barred disc in do not disturb, a hollow ring offline) says the status without its colour (#418) |
| `colorblind.rs`, `ui/options/pages/accessibility.rs` | Colour blindness (#418, Preferences › Accessibility): the deficiency and its strength, process-wide (`set` / `current`), read by `Theme::palette`. `palette` moves only the colours that carry a meaning and collide for the deficiency, to an Okabe–Ito hue of the same luminance (success blue for red–green, warning orange and links sky blue for blue–yellow, a ladder of greys for monochrome); `adapt` daltonises the other colours (`ui/colors.rs`, the complexity ramp of the name tags) from the simulation of Machado et al. 2009. `options/pages/accessibility.rs` is the page, with a preview of the status dots |
| `high_contrast.rs` | High contrast (#906, Preferences › Accessibility): process-wide (`set` / `current`), read by `Theme::palette`, which then takes its palette instead of the skin's (before the colour blindness adaptation): opaque black surfaces, white text, one light violet accent, states apart by lightness. `Palette::high_contrast` gives buttons, fields, windows, islands and dividers a light border (`Theme::apply`, `widgets::border_stroke`). Its tests measure the WCAG ratios of every text / surface pair |
| `disable_glass.rs` | Disable glass (Preferences › Accessibility › Vision, under High contrast): process-wide (`set` / `current`), applied by `Theme::palette` (`panel_alpha` 255) and `aurora_render::set_ui_blur`. Windows, bars, menus, name plates and dialogs stay opaque, without frosting the world. High contrast already does this. Off by default. Demo `AURORA_DEMO_GLASS=0` |
| `interface_colors.rs` | Interface colours (Preferences › Appearance › Skin): the user's accent, windows' background, text and teal, process-wide (`set` / `current`), applied by `Theme::palette` over the skin's colours (not in high contrast, before the colour blindness adaptation). The other roles follow by the skin's own relations: the accent family in OKLCH (lightness step, chroma ratio, hue turn), the surfaces and the muted texts by their place between the background and the text in OKLab, so that the skin's bases give back every colour exactly. Lightness moves until text reads 4.5:1 on the panel and the accent 3:1, and so do the states and the teal, chosen or the skin's (hue kept; the teal is one colour for all its uses, nothing follows from it); `on_panel` does the same for the chat's configurable colours and the name tags (`ui/colors.rs`, `text`); `on_accent` switches to navy when white no longer reads |
| `ui/chat/input_history.rs` | Sent-message recall per conversation, shared by both nearby chat fields, with independent browsing and drafts per editor. Its keys (Ctrl+Up/Down by default, `shortcuts.rs`) apply in every chat style; in memory, without a count limit, consecutive duplicates skipped. |
| `ui/chat/input.rs` | Paragraph editing shared by conversations and nearby-chat bars: native multiline paste/undo, Ctrl+Shift+Enter insertion before completion/sending, wrapping and a four-row scrolling viewport whose measured height reserves space in its parent. |
| `ui/chat/quote.rs` | Quotes, in every chat style: what the message menu's Quote writes in the field ("> " before each line of the message, without what it quotes itself, then a line break for the answer), and the drawing of a resident's "> " lines, set in behind a bar without their sign. Plain text on the wire and in the transcript: the signs and line breaks nothing draws stay in the line's text for the selection (`select::unseen`). The styles draw a message through `quote::message`; the bubbles measure it with `quote::width`, and the list previews its answer (`quote::answer`). |
| `ui/chat/suggest.rs`, `app/suggest_demo.rs` | The chat fields' suggestions (#980), in every chat style: `@` lists the residents of the conversation to mention (nearby chat: within chat range, taken by the app only while a nearby field asks; an IM or a session: its members) and writes `@Name`, sent as the mention link; `/` lists the nearby chat's matching gestures under `completion.rs`'s inline completion; the optional name prediction of residents around. Options of Preferences › Chat; `AURORA_DEMO_MENTION` scenario. |
| `ui/chat/shortcuts.rs` | The chat fields' rebindable shortcuts (Preferences › Controls › Shortcuts › Communication › Chat (while typing)): the user's bindings published to the egui context each frame, matched on the fields' key events, and the fields' tooltips built from them. Send, Close and Find stay fixed. |
| `ui/chat/keys.rs` | The keyboard of the Conversations tabs (#651), in every chat style: the Next / Previous conversation keys (Ctrl+Tab and Alt + Down / Up by default, `shortcuts.rs`) go round the conversations as the list shows them while the keyboard is in the window; Ctrl+W closes the conversation shown and shows the next one, or the window on a tab that cannot be closed. |
| `ui/chat/latest.rs` | The button back to the latest messages (#558), in every chat style: it fades in over the bottom of a conversation's lines once others wrote while the reader was away from the end (`view.rs` keeps from which line the messages are new; scrolled up with nothing new it stays hidden, #2364), says how many came in since, and puts the scroll offset past the end, where the scroll area sticks to it again. |
| `ui/chat/popout.rs` | Conversations in their own windows (#717), in every chat style: "Detach" from the title bar or an entry's menu, "Attach to Conversations" from the window's title bar or the menu, the window's cross closing the conversation (the nearby chat's only puts its window away, still detached); the Preferences › Chat option that opens the conversations asked for (a name, a notification, a call) in their own window. Each window draws the pane of the Conversations window, its own state (conversation shown, keyboard, selection, emoji picker) swapped into `ChatUi` while it draws; it counts as a conversation in sight for the unread lines, the toasts and the sounds. Its controls take its window's ids (`popout::window`), its find fields its conversation's, and one emoji picker shows at a time: no id is used twice. |
| `ui/chat/flash.rs` | The soft violet flash of a conversation's entry when a message comes in while another is shown (eight rises over four seconds, then a faint tint until read), shared by the column and the tabs; Preferences › Chat. |
| `ui/chat/thumbnails.rs` | The thumbnails of the open conversations (the Legacy Viewer's IM chiclets, #1134, #3552): beside the chat bar (a glass island between the chat island and the dock, or in the Legacy bar; with Preferences › Chat › "Scroll the thumbnails with arrows" (`chat_thumbnails_scroll`, off by default; `AURORA_DEMO_THUMBNAILS_SCROLL=on`), a screen-centred dock with no aligned block or stretch separator keeps its place when `centred_gap_width` finds a strip with at least one face, else the strip stays left of the dock; without it the strip takes its room and the dock moves; shipped presets with a start-aligned chat block still move with the strip as on `main`; a lone "+N" stays in the bar for other rooms; start / end fill beside the dock) or at the top right (`AURORA_DEMO_THUMBNAILS=top` / Preferences › Chat); `prepare` / `reserve`, then `show` draws them; picture, red unread counter, the flash of `flash.rs` with the Conversations button's mark, click to show or put away, the list's right-click menu; overflow goes to a "+N" slot with unread kept in sight, or with the option uses left / right scroll arrows (› after the last square, one wheel notch per step, hold, unread count above the arrow and kept inside a top bar's clip, LLChicletPanel) when they fit with one square. |
| `ui/chat/snooze.rs` | The duration asked before a group chat's snooze (Preferences › Chat, FSEnablePerGroupSnoozeDuration); the snooze itself, a group chat closed without leaving its session and its messages dropped until it ends, is in `world/groups.rs`. |
| `ui/chat/reorder.rs` | In-memory presentation order of open conversations, shared by all chat styles; category-bound row dragging (the entry carried, the others sliding out of its way, the dropped one gliding into its place), edge scrolling and cancellation. Does not reorder network sessions or move pinned entries. |
| `ui/chat/previews/lightbox.rs`, `ui/chat/previews/clipboard.rs` | Picture enlargement (#806): a dependent layer clipped to the dimmed chat body, or an independent resizable floater kept when the chat closes. Shared fitted geometry, pointer-centered zoom, panning and bounded GIF frames; Escape/Ctrl+W close the overlay first and restore focus. Only an enlarged still requests up to 2048 pixels per side, decoded off the frame with the card's download/redirect policy; closing drops the request and detail textures, failed detail keeps the cached picture. Clipboard requests survive discarded UI passes. On Windows, one serial worker publishes a content-addressed PNG into the bounded viewer cache and offers CF_HDROP alongside bitmap/PNG formats, so Explorer can paste a file and image editors paste pixels. Source files survive closing the view/viewer until ordinary cache clearing; encoding and clipboard locks stay off the frame. Legacy chat retains text links. |
| `ui/chat.rs`, `ui/chat/view.rs`, `ui/chat/bubbles.rs`, `ui/chat/header.rs`, `ui/chat/find.rs`, `ui/chat/history.rs`, `ui/chat/invite_card.rs`, `ui/chat/offer_card.rs`, `ui/chat/payment_card.rs`, `ui/chat/previews.rs`, `ui/chat/select.rs`, `ui/chat/workspace.rs`, `ui/chat/sidebar.rs`, `ui/chat/conv_menu.rs`, `ui/chat/close_all.rs`, `ui/chat/conversation_options.rs`, `ui/chat/line_menu.rs`, `ui/chat/link_label.rs`, `ui/chat/head.rs`, `ui/chat/stage.rs`, `ui/chat/thread.rs`, `ui/chat/members.rs`, `ui/chat/moderation.rs`, `ui/chat/compose.rs`, `ui/chat/gif_picker.rs`, `ui/chat/typing.rs`, `ui/chat/console.rs`, `ui/chat/object_row.rs`, `ui/chat/plain.rs`, `world/notice_topics.rs`, `demo_object_chat.rs` | Conversations window and the nearby chat lines above the chat bar (`console.rs`: Aurora's cards grouped by sender, beside the Legacy Viewer's one-line look of `chat.rs`'s `toasts`). Aurora's workspace (the `Aurora` and `Compact` styles, `ChatStyle::workspace`; the Bubbles and Legacy styles keep the window of tabs; the Legacy style's lines are plain text, "[12:34] Name: text", in `plain.rs` with Firestorm's PlainTextChatHistory, or under header strips): `workspace.rs` lays it out and keeps the window still on its background; `sidebar.rs` the column of conversations (search that filters and starts, Contacts and nearby chat pinned, private / groups / conferences sections with their "+", entries with status shape, sub-line and unread, rail of pictures below 600 px, the panel of a call shown elsewhere); `conv_menu.rs` the right-click menu of a conversation of the list, the column's and the tabs' (Close, its call, the resident's menu of a name or the group's actions, the transcript); `head.rs` the 48 px head (picture, title, sub-line, call, profile, members, find, menu); `stage.rs` the calls (incoming banner, stage with speakers and volumes, its one-line strip, the call going on without us); `thread.rs` the messages grouped by author (picture gutter) or in compact rows, with tags, hover toolbar (copy, quote, profile, menu), mentions and the "New" line; `members.rs` the members' panel of a group or conference; `moderation.rs` a group chat's moderator options in a member's menu (eject from the group, allow / forbid their text, ban, ban from all our groups), their rules and confirmation; `compose.rs` the field (typing line, emoji, GIFs, gestures or inventory, channel, whisper / say / shout, send); `gif_picker.rs` the GIF picker of the Aurora and Legacy fields (a tab per service, search after a pause in the typing, categories, trending, favourites, the GIFs sent last, tiles loaded while in view and freed on closing; a click sends the GIF's link); `typing.rs` our IM_TYPING notices (start / repeat / stop, FSFloaterIM) and the "is typing" text. `bubbles.rs`: the lines of the IMs and group chats as a messenger shows them (bubbles on either side, grouped by sender, day between days, notices in a pill); `header.rs`: head of a conversation (picture, status, names, actions and their menu); `line_menu.rs`: transcript-owned context menus retain their original message and sender independently of row visibility; their stable sequence number highlights the target in Conversations and History. Live updates continue below a held viewport, including the bottom padding of short conversations; the workspace New marker starts before the arrivals. Closing resumes following only when the reader was at the end before opening. Inline link/preview menus share the hold and highlight while keeping their native actions, and dismiss if their source is evicted. Moving or resizing the containing window dismisses the menu; `view.rs`: only the visible lines are laid out (heights measured and kept per width, off-screen lines measured without being drawn within a per-frame budget, scroll offset corrected when a line changes height above); `find.rs`: toolbar filter and Ctrl+F search bar specific to each conversation; `history.rs`: History window (pages, search in the whole file, folder); `invite_card.rs`: card of a teleport offer or request in the sender's conversation, with its buttons or its answer (its frame shared by the cards); `offer_card.rs`: card of a resident's inventory offer in the giver's conversation, Keep / Reject or its answer; `payment_card.rs`: card of a resident's direct payment in the payer's conversation (amount and message); `previews.rs`: the cards under live links in all four styles of the Conversations window, including Lines (Legacy), and in detached windows (picture with open / copy / hide, animated GIF, blurred group pictures, a card that asks before loading, too large; a YouTube video playing in its card or in the player window, through the media plugins' browser; one video at a time, stopped when its card is no longer drawn); `object_row.rs` (#475, #741, Preferences › Chat, off): what no person sent (objects' lines and IMs, the viewer's notices) on one small row in every style and above the chat bar, a cube for objects (their name under the pointer, a click inspects) and for notices the icon of their topic (`world/notice_topics.rs`, kept beside the lines by time and text); the same option keeps the objects' lines out of the nearby chat's unread count (`World::counts_as_unread`; the viewer's notices never count) and all of those lines out of its alerts (`World::alerts`); `conversation_options.rs`: the conversation options of Preferences › Chat (tabs ordered by type, private tab names, group moderators' styles, "(You)", system messages in brackets, faded transcript lines, opening on offline messages), published once a frame and read by the lines and the tabs of every style; `select.rs`: text selection across the lines (Conversations and History), held as line number + character so that it outlives the lines laid out only in sight: the pieces of text drawn in a line (`label`, `atom`, used by the emoji runs and the links) are recorded with their place and painted selected, the pointer finds its character among them, Ctrl+A / Ctrl+C copy as the Legacy Viewer's transcript lines |
| `aurora-net/src/offline_im.rs`, `aurora-net/src/session_offline.rs` | IMs kept by the grid during the absence: decoding of the reply to `ReadOfflineMsgs`, request made once after login (capability, otherwise `RetrieveInstantMessages`), replies through capability to the friendship offers and group invitations received offline |
| `bug_report/`, `ui/bug_report.rs`, `ui/bug_report/tests.rs`, `app/bug_report.rs` | **Disabled, out of the build**: "Report a bug" opens GitHub's issue chooser in the browser (`links::NEW_ISSUE`); to bring the form back, uncomment the lines marked "Bug report form (disabled, see main.rs)". Bug report: explicit snapshot of the authorised data, form with Description / Picture / Data tabs, localised values that can be unchecked, export with English titles; public diagnostics with a closed vocabulary and images re-encoded off the main thread. Local export with separate public / private folders; prefilled GitHub link with clipboard fallback, or issue creation after the Device Flow of a GitHub App, text only (the picture is dragged into the issue by the tester). The GitHub authorisation stays only in memory in `github.rs`. No SL login secret, chat or IM enters the public model. |
| `report_abuse.rs`, `ui/report_abuse.rs`, `app/report_abuse.rs`, `aurora-net/src/abuse_report.rs`, `aurora-net/src/session/abuse_reports.rs` | Report Abuse, like LLFloaterReporter: `report_abuse.rs` holds the rules (built-in categories, the checks and the copyright notice of onClickSend, the summary and details of gatherReport, the screenshot scaled and encoded off the main thread); `ui/report_abuse.rs` the window; `app/report_abuse.rs` its targets (menu, avatar, object, chat line), the object picker, the screenshot taken without the window and the sending. `aurora-net/src/abuse_report.rs`: the report's LLSD, the AbuseCategories request, SendUserReportWithScreenshot (the report as the body of the screenshot's upload) and SendUserReport; `session/abuse_reports.rs` the object's RequestObjectPropertiesFamily (COMPLAINT_REPORT_REQUEST) and, without these capabilities, UserReport after the screenshot's legacy upload (`session/inventory_upload.rs`). |
| `raw_mouse.rs` | Raw mouse motion of the devices that give a position (remote desktops such as Shadow or Remote Desktop, virtual machines, pen tablets: `MOUSE_MOVE_ABSOLUTE`): winit 0.30 sent the position as a motion. Its message hook reads each `WM_INPUT` first, scales the position to the screen and gives the camera its difference with the previous one, like LLWindowWin32 |
| `screen_info.rs` | A screen's size read without panicking, and the one `GetMonitorInfoW` call behind it and behind `window_display::monitor_name`: None for a screen Windows no longer describes (winit 0.30 unwraps it, #4851); used by the window placement, the outside windows, the splash and the crash window. `borderless` gives no fullscreen on such a screen, since winit sizes that window with the same unwrapping call |
| `screen_rate.rs` | Refresh rate of the screen under the window, read again once per second (window moved, screen mode changed): cap of the login screen and frames already paced by vertical sync. The name in that log uses the same panic-safe monitor read as `window_display.rs`; a stale handle is logged as unknown. When `GetMonitorInfoW` fails, winit's `refresh_rate_millihertz` returns `None`, so the rate falls back to 60 Hz until a later read succeeds, the same as on `main` |
| `gpu_load.rs` | The graphics card as every program on the PC uses it (Windows: PDH counters `GPU Adapter Memory` and `GPU Engine`, read every 2 s on a thread, for the card named by its LUID): the memory all programs hold there: past what the card keeps, the textures give back this viewer's part of the excess (`oversubscribed`), each reading numbered so that the relief is applied once per reading (`Load::seq`). Windows only, off in demo and timed runs; elsewhere nothing is read |
| `instances.rs` | The other Aurora viewers on this PC: each rewrites a small file in the `instances` folder (next to `logs`) every 2 s, from a thread of its own, with its video memory in use, whether its window is in front and the LUID of its card, and reads the others' on the same card (a file older than 8 s is a viewer that is gone). A viewer on another card counts for the disk cache, where it writes too (`Instances::others`, `cache_names.rs`), and for the switch of the busy card's pause, which all of them follow. Gives the texture streamer its fair share of the driver's budget (`share_cap`, room left only to a neighbour in front that is growing) and caps a window that is not in front at 10 fps while another viewer is in front (`throttle`, not with the background cap off, nor while the Director records or renders a film). Not used in demo and timed runs |
| `window_hold.rs` | Frames while Windows holds the window (mouse button pressed on the title bar, a border or a title bar button, move, resize, system menu): Windows follows those in a message loop of its own, in which winit's loop does not turn and no redraw is asked. The window procedure is hooked to know when a hold begins and ends, and a helper thread then asks for an immediate repaint, which winit delivers as a `RedrawRequested` on the main thread. During a hold the frame limiter does not wait on the main thread (`paces`): the helper waits between two frames, and spaces them out while the cursor moves so that the window keeps following it. A window outside the viewer's is hooked too (`follow`): held, it starts the same hold, and the frames asked are still the main window's, which draw the windows outside |
| `wide_chars.rs` | Characters beyond U+FFFF (most emoji) typed as two `VK_PACKET` presses by remote desktops and text-injection tools (`SendInput` with `KEYEVENTF_UNICODE`): winit 0.30 drops each lone surrogate half. `raw_mouse.rs`'s message hook joins the halves when key messages came between them, and `App::window_event` gives the character to the text-less press of the second half, in its place among the other characters, like `LLWindow::handleUnicodeUTF16` |
| `alt_codes.rs` | Windows Alt codes in text fields: left Alt, or right Alt where the layout has no AltGr, + numpad digits read from the key events while egui has a text field focused (the digits kept from it), the character given at Alt's release in the OEM code page, or the ANSI one after a leading 0 (winit drops the `WM_CHAR` Windows sends after the Alt key-up) |
| `natural_order.rs` | Dictionary order of the names in every list: case ignored, runs of digits compared by value ("Pose 2" before "Pose 10", as LLStringUtil::compareDict); `cmp` for comparators, `key` for `sort_by_key` / `sort_by_cached_key`, `cmp_folded` for names already in lower case (the inventory's index) |
| `world/attention.rs`, `app/attention.rs`, `system_notify.rs` | Taskbar flash and system notifications while the window is not in front (LLWindow::flashIcon, the Growl manager): what asks for attention, recorded by the world beside its notifications (`world/attention.rs`); the settings, the focus, do not disturb, the one-second throttle by title, the flash (FlashWindowEx between frames) and the click back to the conversation (`app/attention.rs`); Windows notifications from a worker thread, with the AppUserModelID registered for the current user, and the kind and conversation each notification carries for the desktop to group by: the freedesktop `category` and `x-aurora-thread` hints, the Windows toast's `Group` (`system_notify.rs`; `toast_kind` and `thread_key` in `app/attention.rs`) |
| `world/im_announce.rs` | "Announce incoming IMs as soon as the sender starts typing" (FSAnnounceIncomingIM, LLIMMgr::processIMTypingCore): a resident's typing start with no conversation open opens it with an unread, unlogged, untoasted "Incoming message from <name>" line, and sends the automatic response then; the unread count before the window title (FSShowMessageCountInWindowTitle) is `app/attention.rs::titled`, and the logged-in account's name after it `app/attention.rs::MainTitle` |
| `mac_quit.rs` | macOS: the Quit item of winit's application menu (Cmd+Q) sent to the window's `performClose:`, so that it shows the exit prompt (`WindowEvent::CloseRequested`) instead of ending the process (handleQuit, llappdelegate-objc.mm) |
| `mac_window_menu.rs` | macOS: the Window menu winit does not install, with Minimize (Cmd+M, `performMiniaturize:`) and Enter Full Screen (Ctrl+Cmd+F, `toggleFullScreen:`), the items of the Legacy Viewer's Firestorm.xib; AppKit consumes the chords before the viewer's shortcuts, where Command counts as Control (Command+M would open the World Map, Ctrl+Cmd+F Search). Native full screen, as the green button, so Game Mode follows; `Cargo.lock` gains the `objc2-foundation` already in the tree |
| `window_show.rs` | Showing the startup window once its first frame is drawn: on Windows one `ShowWindow`, already maximized when it has to be, then a foreground and focus request that follows Windows' rules (LLWindowWin32::show), then winit's flags, visible first (winit maximizing a window it thinks hidden showed it, activated it and hid it again, leaving it without the keyboard focus). A launch that leaves the front to the user (`leaves_front`: a capture, a title with the automation tag, `AURORA_NO_FOCUS=1`; Windows only) opens its windows behind every other one, not activated: the main window, the splash, the windows outside and the crash window (`create`, `show_behind`), which neither rise (`raise`) nor move the cursor (`move_cursor`) until the user has brought one in front (`came_in_front`, `left_behind`); `App::seen_in_front` tells such a window from one the user has in front. On macOS, where Metal gives an image to a window AppKit counts as visible alone, the window is on the screen from its creation, wholly transparent and deaf to the mouse (`open_unseen`), shown by its opacity (before its first frame where AppKit does not count it as visible, `still_unseen`), and takes its full screen once shown |
| `window_hidden.rs`, `screen_power.rs`, `session_lock.rs`, `wayland_queue.rs` | The main window not shown, on Wayland, where winit reports neither a minimise nor an occlusion (#4940). `window_hidden.rs` asks the compositor for one frame callback of its own at a time on the main window's surface (an event queue of its own on winit's connection, `wayland_queue.rs`, shared with `outside/activation.rs`); unanswered for 1 s, or sooner when presentation feedback (`wp_presentation`) reports discarded updates, while the viewer does not have the focus (`App::in_front`), the window counts as hidden until it is drawn again. For the mute when minimised the cause is decided once, when the drawing stops: the session locked (`session_lock.rs`: logind's `LockedHint` or a screen saver on the session bus, on a thread of its own) or the window's screen off (`screen_power.rs`: the kernel's connector state under `/sys/class/drm`) keep the sound; a lit screen mutes; an unknown one mutes only after the viewer lost the focus just before. Gaming mode's rate out of sight reads it too, beside winit's `Occluded`; while neither reader is on the compositor is asked nothing. X11, Windows and macOS keep `Window::is_minimized`. |
| `present_gate.rs` | The Wayland side of the renderer's present gate (aurora-render `present_gate.rs`, #6975): at the renderer's opening the registry is read on a queue of the viewer's own (`wayland_queue.rs`); without `wp_fifo_manager_v1` the renderer gets a side that asks for a frame callback before each window present and reads the connection a bounded time for it, from the render thread, or from the thread of sl-ngx's presenter while DLSS frame generation presents through it (`Queue::read_for`); closed from `App::exiting` and before a GPU recovery replaces the renderer |
| `frame_profile.rs` | Frame profile (AURORA_PROFILE): time of each step of the frame, summary line per second in the log (average and maximum of each step, number of slow frames; detail of the streaming on the main thread, `s_*`, of the frame parameters, `p_*`, and of the interface per group of windows, `u_*`; time spent off the CPU per step, `off_cpu:`; meeting of the main thread and the render thread, `thread` segment) |
| `ui_steady.rs` | AURORA_UI_STEADY: the interface's lookups done the old way to compare (`0`, or `alt` one second in three): the friends list walked whole instead of `world::social::Friends`' index, each mini-map gathering the avatars for itself |
| `net_adapters.rs` | Network adapters known to lose their link under many simultaneous downloads (Marvell AQtion / Aquantia, #1545): GetAdaptersAddresses once at startup, and the download mode that follows from it (never more than the limited mode's 24 with such an adapter) and from Preferences › Network and cache › Download connections (`aurora_net::AssetConnections`: adaptive, the Legacy Viewer's bounded connections, or the user's own number, 2 to 192) |
| `net_profile.rs` | Network profile: what the link and the session did over each second, from the counters of `aurora-net` (`NetStats`: packets, resends, sequence gaps, longest pause of the session loop, delay between a key and its AgentUpdate), the wait of the events before the main thread applies them and the corrections and prediction lead of our avatar (`agent.rs`, `own_motion.rs`). Read by the Performance window; one `net summary` line per second in the log with AURORA_PROFILE |
| `deep_profile.rs` | Deep profile (AURORA_PROFILE): every 10 s, the `msg summary`, `http summary`, `asset summary` (decode and mesh job durations, queues, GPU uploads, disk caches), `avatar summary` and `memory summary` lines, from the probes of `aurora-net` (`probe.rs`), of the background jobs and of the scene; `memory largest`, the largest allocations of the GPU (`aurora_render::vram::largest`) |
| `sys_probe.rs` | What the system knows of the process (Windows, Linux through `/proc`, parsed by its `proc_text` module, and macOS through the Mach and `libproc` calls of `sys_probe/macos.rs`), and on a hybrid processor the kind of core a thread runs on and the two performance cores kept for the main and render threads, which the background pools leave (`sys_probe/cores.rs`, Windows): its memory, and the CPU time of its threads by group, written as `cpu summary` every 10 s by a thread of its own (AURORA_PROFILE); while the resource monitor is open, a sampler thread (`aurora-monitor`) reads every half second the threads' groups with their priority (none on macOS), the load of each logical core (the system's `\Processor(*)` counters, `/proc/stat` on Linux, `host_processor_info` on macOS) and the media plugins' processes with those they started |
| `disk_io.rs` | Bytes the viewer reads from and writes to its own files, by origin (texture, mesh and object caches, inventory, logs, the rest), counted where the files are touched: the resource monitor's disk rates |
| `ui/monitor/`, `app/monitor.rs` | The resource monitor, the Performance window's full view (`ui/perf.rs` keeps the compact one and the switch between them): `mod.rs` the rail of nine sections, the status bar, the CSV report; `model.rs` what each part of the viewer costs in processor, frame time, GPU, memory, video memory, network and disk, attributed from the thread loads, the frame's steps, the GPU timers, the probes and the disk counters (nothing measured stays unknown); `snapshot.rs` the half-second snapshot and a minute of history; `draw.rs` its cards, graphs, segmented bars and tables; one file per section (`overview.rs`, `subsystems.rs`, `threads.rs`, `memory.rs`, `network.rs`, `disk.rs`, `scene.rs`, `region.rs`, `autotune.rs`); `app/monitor.rs` turns the measures on while the view shows (frame profile and probes without a log line, the sampler), gathers the snapshot, lists the scene's costliest avatars and objects and answers the monitor's actions |
| `app/crash_state.rs` | What a crash report says the viewer was doing: every 2 seconds the screen, frame rate, window size, graphics preset, video memory (each memory of an integrated GPU apart too), texture pressure, counts, the swapchain recreations of the last 10 seconds and the window's images that timed out (`aurora_render::present::main_timeouts`), frozen when the GPU is lost, plus the effects on, the GPU frame times and heaviest pass, the uploads, the time since the login and the last region change, and how a GPU loss was seen, handed to `crash/watchdog.rs` (numbers and fixed names only). |
| `app/gpu_stall.rs` | The graphics card stopped finishing frames (`Renderer::stalled_for`): after 6 s a native message box (own thread) says so and asks to keep waiting or close; the render thread's stack to the crash session; the box goes away when frames come again, and when the viewer ends (`withdraw_all`: on macOS a CFUserNotification cancelled, on Linux the zenity process ended, both drawn by another process that would keep the box). A box the system could not show (no zenity or one that cannot open its window, the alert or message box refused) is no answer: the viewer keeps waiting and tries it again a minute later. Also closes at once when exit is asked during a stall (the exit prompt cannot be drawn). A device lost for good (`Renderer::device_lost`) shows its own box at once (OK alone), then closes the same way; the session is marked `gpu-lost.txt`. |
| `app/busy_pause.rs` | A window behind whose GPU frames crawl (two of 150 ms or more in a row: another program in front keeps the card busy, #2355) stops drawing its 3D until it has the focus again, with the pause of `texture_budget::Background` (empty lists, `PAUSED_RESOLUTION_DIVISOR`) but its textures kept; the world blurred and darkened, an amber notice under the windows and "— Paused" in the window title. Not during a photo, a headset or a timed run; Preferences › Graphics switch, on by default (AURORA_DEMO_BUSY_PAUSE). Also the notifications that ray tracing is paused for want of video memory and that it is back (`AsideNotice`, #7166). |
| `room_setting.rs` | What makes room in the video memory for ray tracing, as the notice of its pause says it (`AsideNotice` in `app/busy_pause.rs`, #7166). `RoomSetting::hint` names other programs to close first, then the setting that sizes the world (the upscaler's mode, or the 3D render scale without an upscaler) and the textures' memory, each only where the user can lower it now and, for the textures, where that frees some. The notice's button opens the first setting named: `OptionsUi::open_room_setting` opens its tab of Preferences › Graphics and shows its row, a mode under the name it has by then (`RoomSetting::shown`: DLSS's or FSR's, the upscaler may have changed since). |
| `app/gaming_mode.rs` | Gaming mode, from its toolbar button: the 3D paused at once, or at the end of a live recording of the Director (`gaming_mode_rests`), by the pause of `busy_pause.rs`, the loop at 5 fps in sight and 2 fps minimised or covered, in-world media at Hidden priority, "— Gaming mode" in the window title; more time a frame for the network's events (`event_budget`), the textures' video memory given back as from a minimised window (`Textures::set_stepped_back`) and, 3 s in, the idle decoded sounds, mimalloc's free pages and the working set (`release_memory`); ends when the window comes back in front (Preferences › Graphics switch, on by default), with the button, or when a headset presents (AURORA_DEMO_GAMING_MODE). Not in the Legacy Viewer. |
| `power_state.rs` | What the system asks of its programs: Low Power Mode and the thermal state (nominal, fair, serious, critical), read on macOS from `NSProcessInfo` (Foundation alone, the same API on Apple's other systems). Its two change notifications store the values in atomics, so a frame reads them with two loads; nothing asked on a system that reports neither. `AURORA_LOW_POWER_MODE` and `AURORA_THERMAL_STATE` set either for a launch on every system; a timed run (capture, profile) leaves the system's state out and follows the variables alone |
| `power_saving.rs`, `app/power_saving.rs` | Power saving: the frame limiter holds a lower rate in Low Power Mode (`low_power_fps_limit`, 30; on by default) and, experimental and off by default, while the computer runs hot (`heat_fps_limit`, 30 from the serious thermal state, 15 at most when critical, kept two minutes after the last serious reading while the state is fair). The frame rate only: nothing of the picture changes. The rule is pure (`limit`, `cap`, `last_hot`, `cooling`) and has nothing of one system in it; the app applies it after `frame_cap`, logs each change, tells the user once a session for each reason and gives Preferences › Graphics the rate held. Each has its switch and rate, shown where `power_state::reported()` (`AURORA_HEAT_LIMIT` counts the heat's switch as on or off for a launch, without changing the setting). Left alone: a headset that presents. Not in the reference viewers |
| `app/gpu_recovery.rs` | The window, the renderer and egui's input state made the same way at start (`resumed`) and after a GPU device loss; the recovery itself (Preferences › Graphics `gpu_recovery`, on by default; `AURORA_GPU_RECOVERY=1`/`0` forces it; not in VR): a new window and device, the old window kept until the new one has presented, the session and the world kept, the scene released on the lost renderer (`Scene::forget_gpu`) and reloaded on the new one (`Scene::adopt_gpu`, `TextureStreamer::gpu_reset`), particles, media and terrain paint brought back, the lost renderer's tickets dropped; the rule for repeated losses (`loss_step`: of the last five minutes, recover, recover with the safe graphics level, close). |
| `app/lost_textures.rs` | Textures whose texels the renderer could not stage (video memory refused the staging buffer of their write, `write_staging.rs`): the slots of `Renderer::take_lost_textures` wait 2 s, then up to 30 s apart while the refusals go on, and each owner sends its texture again: the streamer's (`TextureStreamer::send_again`: decoded again from the data in memory or read again from the cache, into the same slot), the scene's own (ban lines, snow detail, the spinning cat, the land overlays), media, the Director's title cards, the renderer's reserved slots (`Renderer::send_texture_again`), and `AURORA_DEMO_STREAM`'s checkers, which have no data to decode again from (`StreamDemo::textures_lost`) |
| `app/egui_shadow.rs` | A CPU copy of egui's textures from the deltas it hands to the renderer (egui keeps no pixels), given whole to the renderer of a GPU recovery. |
| `splash/` | The startup splash: another process of the executable (`--splash`, `mod.rs` starts it and feeds it the start's step on its standard input), a borderless window (`window.rs`, a `softbuffer` surface) showing the card drawn on the CPU with the crash window's painter (`card.rs`: egui, the login card's look painted once), the step, its share of the bar and its text (`progress.rs`, from the viewer's phase and `aurora_render::start_progress`); it closes when the viewer's window shows. An update's switch shows the same window from the updater's helper (`UpdateWindow`, fed `aurora_updater::install::HelperStage`), until the new viewer's splash is on screen. On macOS, where a second process would add a second icon to the Dock, the viewer shows the same card in a borderless window of its own (`mac.rs`): opened before the viewer's window is made, the start going on at a later turn of the event loop, once it is seen (`App::resumed`), and drawn by a thread of the splash into a Core Animation layer while the renderer's start holds the main thread; it fades over the viewer's window at its first frame, and an update shows none |
| `app/ui_image_cache.rs` | Which interface images (pictures, `ui_images`) go when too many sit idle: used means asked for or drawn in the frame's shapes. |
| `app/ui_refine.rs` | The interface images first shown from coarse levels, followed until each handle reaches its UI size (copies before the size is known included), slowly retried past 300 s while still used. |
| `app/safe_graphics.rs` | The safe graphics after GPU trouble in the last session: the login card's choices, the Potato level applied only on the user's click, the level's values (with the Weather quality and saved profile it changes) kept in `graphics-before-safe.json` (with a `graphics-before-safe.older` mark beside it while forced safe graphics could not replace older settings there) and put back on request, the file kept when Restore cannot read it; every write and removal of that file goes through the settings' save queue, in order with `settings.json`. |
| `app/vr_start.rs` | The renderer's VR step marked in the session (`crash::vr_start`, through `aurora_render::start_progress::on_vr_step`), and the start after one that ended there (#6217): opened without the VR runtime, "Set up VR at startup" turned off, the login card's way back. |
| `scene/lights.rs` | Local lights of the frame: the prim lights closest to the camera (range × 1.5, falloff, colour) and, for those that have a texture, their projector — cone computed from the position, the rotation and the size of the prim (`aurora-render` `Projector`), texture reserved as long as the light stays in the list; up to 4096 of them ("Maximum nearby lights"), those past the 64 of the frame's uniform in `aurora-render` `light_list.rs`, where lamps of one hue at one spot are one light and a pixel takes the first 64 that reach it, then one light for each block of the others; choice of up to 16 projectors that cast shadows (saved budget, default 2), with a 20% apparent-area retention margin and camera-driven shadow-map fades capped at 4 m/s (`SpotShadowSlots`, #1494) |
| `scene/animesh.rs` | Standalone skeletons of the animated objects, animations of the linkset, bounds of the poses for culling and shadows, demo scenario |
| `scene/animesh_report.rs` | Dev Toolbox J9: the skin joints, joint overrides (and the winning mesh), control skeleton and motions of each animesh the target wears, then its ordinary rigged attachments and the motions on the wearer; the text builder is pure and tested |
| `scene/anim_box.rs` | Animated box of each animated object (rigged extents per joint, posed each frame), which the detail level of its rigged meshes is judged by (`LLVOAvatar::calculateSpatialExtents`) |
| `scene/body_physics.rs` | Avatar body physics (LLPhysicsMotion). The parallel pose loop samples chest and pelvis once per fixed step and advances up to six springs in order for avatars wearing a physics layer. Their offsets move the LEFT_PEC / RIGHT_PEC / BELLY / BUTT collision volumes of the posed palette that mesh bodies use. Preferences › Graphics controls detail and activation. |
| `scene/morph.rs` | Morphs of the system avatar body: the visual parameters that move the vertices of the base meshes (sex, body fat, face, system hair, eyelashes, skirt). A body part is built by a job for a set of weights and shared by the avatars that have them (`GeomKey::AvatarMorph`); hidden parts are not built |
| `scene/skin_binds.rs` | Skin bindings sent to the GPU (inverse matrix and palette bone of each bone of a rigged mesh, default skeleton first): one range per mesh, returned when its last geometry is freed and reused by the following meshes; only the modified ranges are sent |
| `aurora-render/src/skin_products.rs`, `shaders/skin_products.wgsl` | Dense rigged meshes share joint products across their faces for each skeleton. The range ends at the highest weighted joint. Meshes with a single weighted joint have a higher vertex threshold. Before rasterization a compute pass reads the current and previous palettes, after any motion cut. When ranges become empty, the CPU redirects empty workgroups to live groups at the end of the job table. Product addresses stay stable. Eye-relative passes with invariant positions preserve the rounding and influence order. A third plane stores current world-space products with the arithmetic used for raster shadows. All three planes share a binding with persistent wetness data. Full tables and missing ranges use direct evaluation. |
| `aurora-viewer/src/demo_crowd_skin.rs`, `scene/animesh.rs` | The offline crowd can wear a dense three-face shirt with twelve joints, selectable weight distributions and optional translucent panels. A worker prepares the four levels while the renderer starts. The main thread uploads them and requests a single retry for any incomplete levels. The four levels share a topology by default. The `levels` option gives each level a distinct triangle count and checks the draw commands. The moving crowd exercises attachment placement through ordinary terse avatar updates. |
| `aurora-viewer/src/scene/mod.rs`, `scene/anchors.rs`, `scene/anim.rs`, `scene/anim/grounding.rs` | Each cached skeleton tracks its mesh dependencies, including skins still loading. Invalidation survives a held impostor pose. A complete hierarchy with a root pelvis propagates breadth first through compact parent and child pairs. Four joints at a time produce matrix columns in palette order. Short tails and exceptional rotations keep the scalar path. Editors retain the depth-first order. Foot placement reads the two ankle chains and their ancestors. Workers produce complete attachment matrices after pose corrections, leaving the previous poses available to support queries until all workers finish. The spare matrix buffers follow the resident poses through impostor holds and shrink after departures. `Anchors` owns the placement references indexed by object slot. |
| `scene/sync_sets.rs` | Objects that the scene sync visits every frame, kept up to date by events (modified objects noted by `ObjectStore`, set of the objects that move by themselves and of what follows them, pending geometries — those waiting for a geometry still in progress parked until it is ready or dropped —, level-of-detail checks: still objects due when the camera has moved enough, objects placed by the GPU in turn (every 24 frames if the camera moves, every 0.4 s otherwise), every object every 10 s; worn HUDs listed on their changes and not with their wearer) instead of a walk over all the objects; the old LOD slice of all the objects stays behind `AURORA_SYNC_SLICE`; queue of the full syncs that did not fit in the frame's time budget, served from the nearest to the farthest (`Backlog`, `FullSyncBudget`); queue of the new objects, which wait for their first sync in arrival order without going through the frame's list (`Arrivals`, marked by the `ObjectStore` until that first sync) |
| `scene/arrival_share.rs` | What a frame gives to the objects that have just come and to what the jobs made for them: a twentieth of it, or, when more than a hundred wait, three quarters of what the main thread would sleep (`Renderer::spare_time`), and for the first seconds in a place of what a frame lacks to last a sixtieth of a second. `AURORA_ARRIVAL_SHARE=0` to compare |
| `scene/sync_slow.rs` | `AURORA_SYNC_SLOW`: the steps, the full syncs and the slowest object of each frame whose scene sync is slower than a limit |
| `scene/mat_changes.rs` | Each material records its last change generation. In targeted mode, a compact tag filter rejects unrelated changes before the exact UUID and generation checks. Unfinished objects stay eligible. The user set retains its order, including for the diagnostic modes of `AURORA_MATERIAL_REBUILD`. |
| `scene/growth_watch.rs` | What has just grown on screen: while the camera moves, an eighth of the objects each frame (4096 at least) are looked at through their culling spheres alone, and those that came into view, or grew by half a level, have the size of their textures noted in the same frame instead of at their thirtieth (`Scene::fresh_usage`), 256 objects a frame at most. The finer level is then asked for at once (`Entry::sharpen`); only the thirtieths go back to a coarser one |
| `scene/lod_watch.rs` | When to review the level of detail of a still object: each check leaves it the distance the camera can still travel before `lod_for` can change level (`lod_slack`, rounded down), and the object becomes due again when the camera has travelled it (queue sorted by deadline); a settings change (LOD factor, field of view) makes everything due. The check itself remains that of the sync: same levels at the same distances; with smooth changes of level, `lod_slack` also stops at the thresholds pushed back by their margin |
| `scene/lod_fade.rs` | Smooth changes of level of detail (Preferences › Graphics, `smooth_lod`; `AURORA_LOD_FADE`), Aurora's own: the other viewers swap at once. A cross-fade: when an object takes another level of the same shape (`level_change`), `Scene::start_lod_fade` keeps its old faces (records, geometry, textures) in a `Fade` for `LOD_FADE_MS`; old and new faces are marked in `DrawRecord::lod_fade` (mode and start on the shaders' clock) and drawn through the masked passes (`routed`), where object.wgsl `lod_fade_hides` keeps each pixel from one of the two by a complementary dither (moving under TAA, FSR and DLSS, still otherwise and in the shadows); `Scene::update_lod_fades` lets the old level go when its time is over. The old level's glowing faces stay in the CPU glow list while they fade, and `glow_amount` dithers both levels' glow like their colour. Linden trees fade between the levels of their species too. A margin: a coarser level only past its threshold + 10 % (`keep_finer`, through `SyncCtx::level_for` in the parallel plan and the full sync alike; not for trees). Rigged meshes, avatars, HUDs, flexible prims, grass, blended faces and the CPU draw lists swap at once |
| `scene/edge_fade.rs` | Fade of objects at the draw distance and of those that arrive (Preferences › Graphics "Fade objects in and out", `Settings::object_fade`, on by default; `AURORA_OBJECT_FADE`): this frame's share of the fade, for the GPU culling, which keeps how much of each face is gone beside its bins, tagged with its object so that a record handed on starts afresh (gpu_cull.rs `edge_fade`, `edge_kept`; cull.wgsl `masks`), draws a fading opaque face with the masked ones, and leaves a face wholly gone out of the shadows and reflections; `Arrivals` times the fade in of a new object from its first faces (`CullObject::arrive`); object.wgsl `edge_out` (dither) and `edge_alpha` (blended faces). While it is on, the CPU lists of blended and glowing faces reach two fade margins past the draw distance, and the far terrain's light copies show three margins nearer (app/far_terrain.rs `far_objects_lead`) |
| `scene/sync_check.rs` | `AURORA_SYNC_CHECK` diagnostic: per second, the objects the sync visits per frame, according to what listed them and to their nature, and what came out of it (checked, re-placed, full sync) |
| `scene/still_check.rs` | `AURORA_STILL_CHECK` diagnostic: per second, what changed while the frame should be still (camera, our avatar, rebuilt faces and their reason, placed objects re-placed) |
| `scene/describe.rs` | The Dev Toolbox's "Debug to log / clipboard" (J1, J2), read-only: textures, lights and materials of the objects within 12 m, a summary line per attachment of the avatars within 10 m (faces drawn and left out), and for each of them its worn objects against the simulator's list (`world/worn_listed.rs`), and for the avatars within 3 m or the target every face of every prim: texture entry as received, legacy or glTF alpha mode and cutoff, texture alpha class, pass, or why `rebuild_faces` left the face out, and for an object that is not rigged how its blended faces lie on one another (`blended faces of prim`: vertices at the same place, gap in millimetres); for L1 / L2, one prim face by face and each attachment's faces drawn and left out |
| `scene/sculpt_watch.rs` | Optional `AURORA_SCULPT_WATCH` diagnostic: changed attachment classification, geometry binding and sculpt-map streaming state for one avatar; no rendering or network behavior changes. |
| `scene/blend_order.rs` | Order of the frame's blended faces: those of rigged meshes first, back to front, drawn writing depth (`DrawLists::blend_depth`, the Legacy Viewer's rigged alpha pass), then the others back to front; a fixed order for faces at the same distance; nearest first instead for the exact blend order, whose passes need no order and leave early behind what is already filed; `AURORA_RIGGED_BLEND` |
| `aurora-render/src/blend_exact.rs`, `blend_exact_tests.rs` | The exact blend order (`RiggedBlendDepth::Exact`), the default of the setting "Order of transparent surfaces": the fronts of the pixels (a buffer of slots and of pages from a pool that follows what the views take) and the two targets of their haze, which the pass of the blended faces fills (`fs_blend_once`, `fs_blend_cut` of `shaders/object.wgsl`) and the pass over the screen composes (`blend_compose`, `fs_blend_over`, `fs_blend_glow`, `fs_blend_both`); their sizes and layout, the precision of the setting (`BlendPrecision`), the shader source for devices without the early depth test or the blending from two sources; the GPU tests draw layers in every order through the production shaders and compare with a sort. Before the next draw, `PageClear` clears the heads that hold something, the previous draw’s occupied key planes and all reserved pages. A view of more pixels than one row of workgroups holds (8 388 480, just over 3840 × 2160) takes several rows. Devices outside its limits clear every key and the whole pool, which the log says. A failed count readback leaves the last measurement intact and allows an idle pool to be released in Standard. |
| `aurora-render/src/water_gate.rs` | The planar water reflection's gate: after the depth prepass, the main view's water is tested against that depth (`fs_water_seen` in env.wgsl, the depth test before the shader) and the first visible fragment opens a small buffer, which the reflection's draws read as their counts (`multi_draw_indexed_indirect_count`). With no water in view, the reflection's sky alone is drawn, on the GPU in the same frame; the image is the same, as only the water reads the reflection. `AURORA_REFL_GATE=0|alt` for the A/B |
| `demo_veils.rs` | `AURORA_DEMO_VEILS`: a hall of lace curtains that cross one another and glowing strings, for the order and the cost of many blended layers |
| `scene/sync_plan.rs` | Parallel placement (`frame_par.rs`) of the frame's objects, level by level of the parent chains: transform, LOD, bounds; update of the matrix alone or full sync |
| `allocator.rs` | The process's memory allocator: mimalloc (one heap per thread, no lock shared with the background jobs), or the system's with `AURORA_ALLOCATOR=system`, chosen once at the first allocation. On Windows the blocks over 16 MB come from the system in both cases (`apart`): mimalloc 2.3.1 writes to memory Windows refused it for those |
| `allocator/refused.rs` | A memory request the system refused: the thread sleeps 10 to 50 ms at a time and asks again once the system has room, up to 2 s in each 10 s counted from a first refusal (1 s on the main thread and the one that renders, never in a sound device's callback, not at all past 4 GB), before the viewer ends out of memory; counts for the crash report. Allocates, locks and logs nothing |
| `frame_par.rs` | Parallel loops of the frame in which the calling thread takes part (placement of the sync, draw lists, poses, flexible prims): it starts the loop at once, a few workers of the rayon pool join it as they wake up, and those that arrive too late are not waited for. The number of helpers follows the amount of work (`Grain`); a short loop stays on the calling thread |
| `fast_hash.rs` | `FastMap` / `FastSet`: the hash maps of the paths that run every frame (object store, geometries, mesh streaming, the scene's per-avatar maps), hashed with foldhash instead of SipHash |
| `scene/anchors.rs` | What avatars wear, placed by the GPU: each bone palette ends with anchors, rigid world matrices written in each frame where their wearer moves or is posed (an impostor keeps its pose between pictures) — the first places the skeleton (skeleton space to world), the following ones the attachment points of the body as they are posed. The record of a worn prim contains its placement relative to the anchor of its point (`flags::ANCHORED`), that of a rigged mesh (worn mesh, bento, animesh worn or on the ground) and of an avatar's body reads the anchor of its skeleton: the vertex shaders compose. The GPU culling likewise composes the sphere of the worn prims (`CullObject::anchor`) and computes every frame that of the rigged meshes from the per-bone boxes of their geometry (`JointBoxes`, `object_flags::POSED`). The sync writes the anchors in use, sends them with the posed palettes, keeps the centre of the anchored objects up to date for the CPU (sorting of the transparent faces, hover, lights, impostors; the lists the CPU still builds test a rigged mesh with the extent of its skeleton) and no longer visits these objects as long as only their wearer moves. An object that moves by itself (spin or velocity; not an avatar nor a HUD) gets a "mover": a world matrix of its own in a palette slot set aside for movers (256 per slot), written each frame, from which the GPU places it and what is linked under it (`AnchorRef::slot == MOVER`). Left to the sync: HUDs, flexible prims, objects whose correction is fading and what is linked to them |
| `scene/textures.rs`, `cache.rs` | Pending reads of the disk cache follow visible demand. HTTP retries keep the latest rank received in flight. Source saves and invalidations run in order per texture on one or two background lanes. A single decode worker gets a separate save thread. Source buffers have a 256 MiB queue budget, and the records on their way to the texture pack another. A refresh also takes the texture out of the pack from a background lane, after the record of any decode that the frame has the result of (`texture_pack::keeping`); nothing reads the pack for that texture until it is done. A failed rejection marker is retried on the same lane with backoff. The bytes received are saved in the texture pack, and a texture stays listed until the pack itself says that it has as much |
| `scene/texture_arrival.rs`, `scene/decode_queue.rs` | From the network to the staging memory without waiting for a frame. The fetcher hands each reply to `Reception` as its last byte arrives; a worker joins it to what was held, reads its size, chooses the level that its size on screen asks (`View`) and decodes it. The frame files the other decodes it wants (`Shop::file_soon`) and is told of what the workers did (`Arrived`, `Grows`, `take_finished`, once more just before the copies). `decode_queue.rs` keeps the decodes that no worker has taken, in the order of `texture_turn.rs`: they can still be ranked again, lowered to a coarser level or withdrawn, and one is taken only when the staging memory has room for what it will give. The frame never waits for a worker that holds the queue: what it could not file or withdraw is done at the next one. The workers leave half of the pool to the other jobs while some wait, and with four workers or fewer the decodes may have the texture worker of `jobs.rs` besides (`Jobs::call_workers`). The first picture of a texture that nothing shows is filed last: when something shows it, or once the workers have nothing else to do (`Entry::unseen`, `TextureStreamer::let_some_out`, `AURORA_TEXTURE_FIRST`). The pictures are made by the workshop (`aurora_j2k::workshop`), which shares one large texture between the workers that have nothing else to do; they help in the same way with a picture that a window, a bump or a bake waits for (`Shop::help_others`, `aurora_assets::j2k::decode_shown`) |
| `scene/texture_turn.rs` | The turn of a texture among the decodes that wait for a worker and among the pictures that wait for the GPU: first what the interface shows and our own avatar, then what is seen and shows nothing yet, then the largest side on screen for each byte that it costs. While more waits than the workers do in a frame or two, a large texture that shows nothing is made two levels coarser first |
| `scene/texture_storm.rs` | Tests of the whole streamer, thrown about by dice: a network that answers in pieces, late or with an error, a disk that falls silent, a card without pages or memory, places left and come back to. After each step what the streamer counts and lists is what its entries say, and each picture given to the card is, to the last bit, the one that its file gives; once all is calm nothing is left undone, and a second visit asks the network for nothing (`AURORA_STORMS`) |
| `scene/texture_early.rs` | Provisional pictures, of the textures whose rest is late (`Moment`), and of those that already show something only while a worker is at rest: the bytes held of a file tell at which level it is worth decoding them; made again once enough more came, never written to the disk cache (`AURORA_TEXTURE_EARLY`). A window, an export or a bake is never given one: it reads the level that the bytes held finish (`Entry::finished_level`), and what takes the place of a sharp texture waits for `TextureStreamer::is_sharp` |
| `scene/texture_pack.rs`, `cache_pack.rs` | Disk cache of the textures: one record a texture in the store's pack (crate `aurora-texture-pack`, a few large sealed files with their index in memory) instead of a file each: what the decoder read in its JPEG 2000 file, in a form that it reads back several times faster, the smallest size first. Which sizes it gives is answered from memory, so the frame knows at once whether it needs the file, or the network; a worker makes the picture from it like any other (`DecodeSource::Record`). A finer record takes the place of a coarser one. A second record, under another key, has the bytes received of a texture whose own record is not of its full size (`keep_file`). Written after the texture is on its way to the card, by the thread `aurora-texcache`. The scene, the previews, the avatars' bakes and the bump maps read it. One pack has the textures of every grid: another grid's than Second Life have keys of their own there (`texture_pack::Pack`), and what is read for a grid keeps them, so that a late write goes under the right ones. Its size counts in the store's limit, of which it has what the meshes' pack and the files leave (`cache_pack.rs`, `Shares`) |
| `scene/texture_places.rs`, `scene/texture_travel.rs`, `world/teleport_region.rs` | A teleport to a known place has its textures on the card before the arrival. What a place shows is noted every two seconds and written in the disk cache when one leaves it (`Visit`: 16,384 textures at most, with their level and their side on screen, those near the landing point even if one walks away). From the request of a teleport on, when its region can be told (`World::teleport_region`), the textures of that list that the disk has are loaded and held (`Ahead`, `Entry::hold`), the heavy ones coarse first, behind all that the present place shows, and only while they cost the screen no more than one level (`Share::settle`). Nothing is downloaded for it. `AURORA_TEXTURE_PLACES` |
| `cache_names.rs` | The names of the files that the store holds, in memory: a search for one that is not there costs no disk access |
| `scene/texture_level.rs` | Which reduction of a texture fits a size on screen: the discard levels that a JPEG 2000 file, the GPU and the disk cache share |
| `app/texture_refresh.rs` | "Refresh textures" of an object (every texture of its linkset), of an avatar (its bakes, then `avatartexturesrequest`) and "Force appearance update (rebake)" (`World::rebake`: IncrementCOFVersion then the bake request, `world/outfit.rs`). `TextureStreamer::refresh` forgets a texture once no read, decode or download of it is under way, removes its files in the disk cache and downloads it again; an upload decoded before is dropped (`Entry::epoch`) |
| `scene/tangents.rs` | Background workers generate one-byte tangent frames for normal maps. Prims and sculpts use the volume convention of LLVolumeFace::createTangents. The MikkTSpace-compatible generator in `aurora-mesh` handles indexed meshes. The general solver in `scene/tangents/frames.rs` handles faces beyond its working limits. It preserves the upload proportions (`NormalizedScale`), bind shape, mirrored islands and source indices for skinning. `aurora_render::pack_tangent` stores the signed angle in the fourth component of the packed normal. `object.wgsl` reads it without increasing the 24-byte vertex size. Faces without tangents use the per-pixel frame in `perturb_normal` (`AURORA_TANGENTS`). |
| `scene/mesh_bytes.rs` | The mesh header and the blocks needed for display. Nearby ranges are combined. For a block up to 1 MiB with at least 1 KiB already in the initial 8 or 32 KiB, download the missing suffix and join the reply on a worker. A received block still covers its range while a worker parses it. A file of the disk cache holds individual parts (`AMSH`) or the original whole asset; new ones are only written without a pack, or for what the pack does not take (next line). |
| `scene/mesh_pack.rs`, `cache_pack.rs` | Disk cache of the meshes: records of the store's second pack, `pack-mesh`, instead of a file each, for their bytes (`.mesh`) and for what the viewer makes of them, levels (`.lv…`) and tangents (`scene/tangent_cache.rs`). What comes of a mesh and is not there yet becomes a record of its own: nothing is read, nor written twice, to add to a mesh, and a read puts its pieces together. A whole asset is one record, and is then enough. Read and handed over by the background tasks; written to the disk by the thread `aurora-meshpack`. A file of an earlier version is read as long as the pack does not have the whole mesh; its bytes go into the pack in the same task, and the pack removes it once they are on the disk. Without a pack, in a folder where it does not open, the files as before. One pack has the meshes of every grid: another grid's than Second Life have keys of their own (`cache::grid_store`) |
| `scene/meshes.rs` (generated levels) | "Repair poor levels of detail" can replace a poor lower level after comparing it with the high level. "Lighten dense meshes seen from a distance" selects a high variant within the projected error budget. The uploaded high level always owns slot zero. `scene/meshes/first_high.rs` lets the first job try a compatible cached variant when the source is local or cached and all current views allow it. A miss builds the original in that job. A hit goes to its own slot, leaving the original available on demand. A close view, HUD, inspector pin or foot support can still require the upload. For worn meshes, focus can promote the requested level while distance and field of view determine the variant. Zooming across a threshold triggers a new check. |
| `scene/lod_hold.rs`, `scene/lod_hold/load.rs` | Cached repairs and lighter high variants can display while the scene loads. On a miss the uploaded level or an available substitute can stay visible. With at least two workers, spare CPU time and steady frames, the viewer can reduce resident high levels during arrival. An idle pool before frame submissions and a fresh CPU reading can allow one job behind visible work. Lower-level repairs normally wait for two seconds without initial mesh work and with at most eight texture transfers or decodes. Each request has its own timeout (`AURORA_LOD_AFTER_LOAD`, 30 seconds by default). When this admission is closed, an overdue reduction, or any in a calm scene, starts alone, the oldest first: every 500 ms if workers, CPU time and steady frames still leave room for one, every two seconds otherwise or with a single worker, every ten when no worker is ever free. |
| `scene/level_cache.rs`, `scene/level_cache/direct.rs` | Each generated mesh level has a size-limited record in the pack of the meshes, next to the asset (without a pack, a sealed file `.lv<level><version>`). An LZ4 block stores source vertex numbers, normal changes and triangle indices in separate byte planes. A CRC32 checks the expanded bytes. Small variants and repairs made from the high level can carry all their attributes within half the source block size and 768 KiB. They skip decoding the high level again. Use grid coordinates only when the floats reconstruct exactly. Worn meshes check the original bounds and contributing joints against the current skeleton. The level must match the simplifier and be at most a quarter finer than requested, never coarser. Only decisions to keep the original survive from format 1. Each is replaced by itself as needed. |
| `app/lod_repair_bar.rs` | AURORA_LOD_REPAIR_BAR: a test bar at the bottom of the screen for the generated levels of detail: a switch for each of the two settings, next to each a button that makes the objects it changes flash (`Scene::lod_repair_objects`, `lod_lightened_objects`, through the overlay of selected faces), and the frame rate and triangles drawn of each combination, measured while it is shown; a switch and a field for the close-up of avatars (`Settings::lod_worn_original`, `lod_worn_distance`, `Scene::worn_near`) |
| `scene/fetch_priority.rs` | Rank of every asset request in the fetcher's queue (`aurora-net/src/fetch.rs`): an urgent lane first (the sky, animations, sounds, materials, our own bakes and worn meshes, a window's image), then meshes and textures together by their size on screen, what shows nothing yet first; ranks sent again when the view changes them, requests dropped when nothing uses the asset any more |
| `scene/texture_load.rs` | Measurement of the texture loads: time of the decoding tasks (their picture, then its staging) and `texture load:` line of the log at the end of each load (duration, decodes per level, bytes downloaded, disk cache) |
| `scene/texture_trace.rs` | `AURORA_TEXTURE_TRACE`: when each texture passes each step of its way from the network to the screen, in a file that `scripts/texture-trace.py` reads (textures by number, never by id). Costs nothing while the variable is not set |
| `scene/texture_loading.rs` | Adaptive texture loading. On modest hardware, arrival, a burst of new texture IDs or fast camera movement temporarily limit requests for world textures. The same size guides HTTP ranges, JPEG 2000 decoding and the reads of the disk cache. Camera picks can refine immediately. The memory budget and the saved maximum still govern resident textures. |
| `scene/textures.rs`, `scene/shown_bakes.rs` | Optional scenery priority reduces the queue weight of textures used only by other residents and their outfits. Downloads, decodes and uploads share this adjustment. Their weight rises after five seconds. Shared scenery, our own avatar and urgent uses retain their normal priority. |
| `scene/loading.rs`, `scene/loading_logo.rs` | First appearances can wait for the body, bakes, worn geometry and visible base colour and alpha behind a shared alpha-masked Aurora logo or out of sight. The scene poses the resident before revealing them. Refinements to a bound mesh and secondary maps can follow. With scenery priority, size the first requests by the wearer's projected size. The textures that a loading avatar waits for come early, but at the size that each will have on screen (`Entry::waited_px` ranks, and never sets a level). |
| `scene/meshes/admission.rs`, `scene/jobs.rs` | Keep excess cache reads and mesh builds in streamer order, where priorities can still change. Twice as many are under way as the workers ended since the frame before (`Depth`): enough until the next one, however long it lasts. Give every fourth batch to the oldest requests. On a busy pool of up to four workers a single background worker can take one texture decode within the streamer's existing limit. |
| `scene/meshes/idle.rs` | The files of the meshes that nothing uses any more: they stay in memory for a return, up to a part of the PC's memory; past it those unused for the longest leave. Their header and skin stay, and the file is read from the disk cache when something wants the mesh again. `AURORA_MESH_IDLE_MB` |
| `scene/texture_importance.rs` | Size a face's textures are loaded for, as the Second Life viewer computes it (LLViewerTextureList::updateImageDecodePriority, LLFace::calcPixelArea, calcImportanceToCamera): the circle around the object from its nearest point, boosted up to eight times in area near the camera and in the middle of the view (none while the camera moves fast, nor under the pressure of `AURORA_TEXTURE_SHARE=steps`), divided by the repeats squared; the same size for every map of the face. `AURORA_TEXTURE_SIZING=screen` brings the former sizing back |
| `scene/texture_ui.rs` | Bounded, revisioned worker decoding of interface thumbnails for assets already resident on the GPU or in the texture cache; retries missing progressive cache files with backoff. Reserved white/transparent textures supply their known pixels without a download |
| `scene/texture_share.rs`, `scene/texture_fit.rs` | What each texture has of a video memory that lacks room for all of them. A level of a texture has a score: the pixels that it covers for the bytes that the level takes of the card (`texture_costs.rs`); one cut for all the scores, found at once from the bytes of each, is the best use of the room. What is out of view fades, a level on the card stays half a level longer than one that is not there comes, and nothing is lowered before its room is needed. With room for everything there is no cut and the levels are those of the size on screen. `texture_share.rs` decides from numbers alone; `texture_fit.rs` plugs it into the streamer: the pass over the textures, the reading of the card, the limit of a texture between two passes, the turn of a finer picture. With more than 4,000 textures (`IN_TURN`) a pass takes some of them in each frame, first a look at each, then the cut, then their levels (`TextureStreamer::recompute_wants_in_turns`): all of them in one frame was a spike of 5 ms twice a second in a crowd. `AURORA_TEXTURE_SHARE=steps` goes back to the steps of `texture_budget.rs` |
| `aurora-render/src/texture_costs.rs` | What a texture takes of the card with its mip chain: the driver gives each level whole tiles and each texture whole blocks, so that a small one takes several times its texels. `dedicated.rs` asks it once for each size, when the table of the textures is made; the pages are sized and counted by it, and the share (`scene/texture_share.rs`) compares the levels by it. The texels alone where the pages are wgpu's own (macOS) |
| `scene/texture_budget.rs` | The texture memory target accounts for other GPU allocations and the driver budget (`aurora-render/src/vram.rs`). The process keeps to four fifths of that budget; on a small card it also leaves half a gigabyte, as the reference viewers do, unless the memory of the meshes grows by blocks (`geometry_memory.rs`): nothing then takes a large amount at once. What is taken for a moment only (a buffer that grows by copies is there twice, and a block of meshes on its way to memory of its size) lowers no texture (`Passing`). It also tells when a window behind gives its textures back. With `AURORA_TEXTURE_SHARE=steps`, its steps and recovery stages say what is reduced under pressure: textures finer than their on-screen size, off-screen ones first. Either way, once the render thread is ready, the streamer rechecks usage and texture revisions before `TextureTable::try_shrink` reserves a smaller layer. If a layer is unavailable, lower-ranked textures can still contribute to the byte goal. Only accepted copies count. The GPU copies existing levels before compacting pages. `AURORA_TEXTURE_BUDGET_MB` overrides the budget. |
| `scene/geometry_budget.rs` | Select the adaptive policy before growing the arena. Distant outfits that lost their detail to a full card have it back once the card has room for what they gave back (`texture_budget::room_for_meshes`), and later each time that it does not hold: without that count, a crowd on a small card lost and loaded it in turn. Keep the ordinary wearer extent and revisit the previous and current camera targets on a focus change. The target's meshes request the source high level. `scene/impostors.rs` gives the target and ready people in view priority within the full-avatar setting. The camera picks visible impostors by the alpha mask of their card and the wearer's face record. |
| `scene/geometry_cache.rs` | On a modest card the scene limits the time and space kept for geometry levels after their last user releases them. A rebind cancels the charge. Each class returns its oldest unused ranges to the shared arena. Ordinary ranges go first, then compact mesh levels, then small generated, reused or rebuilt levels. All share the same idle budget and give way to a refused allocation. Every geometry refused for want of memory is asked for again: pace these retries, allowing more when ranges return or when nothing is short. Under pressure, distant outfits behind cards and logos can use the medium level until promoted or focused. |
| `scene/rest.rs` | Between two sessions, the frames of the login screen give the card back what the last place left on it, as those of a world do: at once when the card was short of memory, after two minutes otherwise (a login back to the same place finds its meshes). The next session's textures begin without the cut of the last one. |
| `scene/meshes/rebuilds.rs` | Count preparations by asset, level and variant. The scene tracks desired and substitute levels separately from draw references. Withdraw unstarted work after the last request goes away. Keep live requests across slow downloads. Within the existing idle budget, small rebuilt levels get extra time for reuse. |
| `scene/geometry_need.rs` | Geometry each region needed at its last visit (peak use of the geometry arena while the agent was there, `cache/geometry-needs.txt`): behind a loading or teleport screen the arena grows at once to it, or ahead of need beyond three quarters full, so that its buffers are not replaced in the middle of the scene (`GeometryArena::grow_ahead`; nothing to do where the arena grows in place) |
| `aurora-render/src/arena.rs`, `arena/in_place.rs`, `arena/in_place/squeeze.rs`, `geometry_memory.rs`, `present_apart.rs` | The arena holds vertices, a second vertex stream and indices. On NVIDIA Vulkan, the buffers keep their virtual addresses. `in_place.rs` allocates backing memory in runs. Under severe pressure it gives new runs a fraction of a block so even a full card can return an empty run without copying. For partially occupied runs, `squeeze.rs` selects the pages to keep, starting with the smallest copy under severe pressure. Two sets of buffers share the memory. The geometry thread binds replacement memory to the idle set. A frame copies the retained pages, switches sets (`GoOver`) and lets the old memory go after the GPU finishes. Mesh offsets stay unchanged. `geometry_memory.rs` handles sparse binding on `aurora-geometry` using its own queue, requested at device creation (`open_hal`). Code that waits for the entire device holds `geometry_memory::paused`. The driver holds a display that meets one of those orders for several frames, so every window shows its pictures through `present_apart::show`, which keeps the two apart (a test sees to it). Elsewhere, or when the driver refuses it, a full buffer is made again larger and copied. `AURORA_GEOMETRY_IN_PLACE`, `AURORA_GEOMETRY_SQUEEZE` |
| `aurora-render/src/frame_priority.rs` | Priority of the threads a frame waits for (main, render, frame helpers, the sea's maps, the memory of the texture pages and of the meshes), and of the voice's: one step above normal, applied by each thread at its next turn (the voice's as they start); `AURORA_FRAME_PRIORITY=normal` or `alt` to compare. The workers of `scene/jobs.rs` are behind them: level with the other programs on a PC of up to twelve logical processors, below normal elsewhere (`AURORA_JOBS_PRIORITY`) |
| `aurora-render/src/upload.rs`, `host_memory.rs`, `host_pool.rs`, `chunk_pool.rs` | The staging memory, where the workers write what the GPU is to copy (`StagingPool`, `Staged`), and the copies of a frame (`UploadQueue`). On Vulkan, one buffer in the memory of the PC, mapped for its whole life (`HostMemory`): a region can be copied as soon as it is written, and is free again once the GPU has copied it (`HostPool`); textures and meshes have a share each. Elsewhere, or when the driver refuses it, chunks that wgpu maps and unmaps (`ChunkPool`). On a card with little memory a producer that can choose is told to keep to 16 MB (`max_region_bytes`: bakes and the painted terrain of 1024²), whichever memory it is. `AURORA_STAGING_MB` |
| `aurora-render/src/adapter_choice.rs` | Which GPU the renderer opens (#894): every Vulkan adapter listed with its type, memory and whether it can present, then tried in order (the one asked for by `AURORA_GPU` or Preferences › Graphics, then discrete before integrated, the most video memory first), the next one if one fails to open; the log hint when only an integrated GPU is visible; `software`: why a software renderer (Mesa's llvmpipe) draws when it does (#3740: chosen, a card that failed to open, one that cannot present, none visible), `Lack` the feature a failed card's driver lacks in Aurora's words, `public_line` the crash report's copy of that line without a driver's error text nor the name asked for. The hybrid-GPU exports `NvOptimusEnablement` / `AmdPowerXpressRequestHighPerformance` are in aurora-viewer's `main.rs` (export table: `build.rs`) |
| `aurora-render/src/vulkan_drivers.rs` | Vulkan drivers kept out of the process: Dozen (Vulkan on Direct3D 12, Microsoft's compatibility pack), which crashed an old AMD Direct3D 12 driver inside `vkCreateInstance`, through `VK_LOADER_DRIVERS_DISABLE=*dzn*` set at the start of `main` unless the user chose the drivers; let back in by the renderer when no adapter is left without it; `AURORA_VULKAN_DRIVERS=keep` to load it |
| `aurora-render/src/vulkan_layers.rs` | Third-party implicit Vulkan layers kept out of the process: those that crash (Overwolf's, in `vkCreateInstance`, #901) always, the other overlays' (OBS Studio's game capture, Steam overlay, RivaTuner, Epic…) unless Preferences › Graphics › Overlays allows them (`Settings::allow_overlays_at_start`, read before any thread); their manifests' disable variables set at the start of `main`; ReShade and the drivers' layers kept; `AURORA_VULKAN_LAYERS=keep` to load them all |
| `openxr_layers.rs` | Implicit OpenXR layers of other programs kept out of the process because they crash the viewer in VR: OpenKneeboard's (#7236), on Windows, through the variable its manifest names, set at the start of `main`; named in the log and, in a session that loaded a VR runtime, in the crash report; `AURORA_OPENXR_LAYERS=keep` to load it |
| `overlay_hooks.rs` | Overlay and capture hooks other programs inject into the running viewer (Discord's `DiscordHook64.dll`, the Steam overlay, RivaTuner, OBS game capture), which the viewer cannot refuse: a background thread lists the process's modules every 10 s and writes one warning per hook that appears, with what to turn off if the image is lost, and notes it for the crash report (`overlay-hooks.txt`) |

`app/parcel_music.rs` keeps radio intent separate from the last known parcel
and the session's manual station. Unknown parcels leave the station alone;
logout clears station URLs. `settings.parcel_music_accounts` remembers only an
explicit on/off choice per account at the user's request (#2514), restored
after login, before parcel music
passes through the media filter. `ui/audio.rs` reports engine, filter and
channel state independently of that intent, with the reason of a failure,
and `App::tell_music_error` says a station's failure once per session in the
local chat (#2582). HTTP(S) and certificate validation
remain the audio client's responsibility; no transport downgrade is performed.

`aurora-audio/src/decode.rs` tapers the edges of decoded sound assets over
about 2.9 ms, at most a quarter of the clip, following
`LLVorbisDecodeState::finishDecode` (`indra/llaudio/llaudiodecodemgr.cpp`).
Both stereo channels share the envelope after resampling, so starts, stops
and loop wraps meet silence without a step (#1653). It runs once on the
decode worker; raw synthesized PCM, music and voice keep their own envelopes.

`scene/sounds.rs` keeps attached HUD sounds at the audio listener, including
linked HUD prims, following `LLAudioSourceVO::update`. They share the Sfx
channel and normal attached-sound lifecycle; HUD coordinates never enter
world panning or attenuation. Triggered sounds retain their world positions.
World voices also carry an occlusion amount (`AudioEngine::world_occlusion`,
from `scene/sound_occlusion.rs`): the mixer runs their mono signal through
two one-pole low-passes and a gain cut that glide to it, with neither
allocation nor lock in the audio callback. A muffled sound whose way around
(a doorway, a roof's edge) is clearer than its straight way is panned from
the first turn of that way, as far as it is clearer (`scene/sounds/heard.rs`,
fed by the occlusion's answers, gliding over a quarter of a second); its
distance gain and Doppler shift stay its own.
With the 3D sound for headphones (Preferences › Sound, Aurora's own, off),
`scene/sounds.rs` places a world sound by its distance gain and its direction
in the camera's frame (`AudioEngine::play_world_binaural` / `world_binaural`)
instead of the two panned gains; HUD sounds and sounds at the camera stay
panned. `aurora-audio/src/hrtf.rs` renders those voices binaurally after the
occlusion filter: the MIT KEMAR measurements of `assets/hrtf/kemar.bin`
(368 directions mirrored to 710, 64-tap minimum-phase filters at 48 kHz and
the interaural delay), the four nearest blended for a direction, a
fractional delay line and a FIR per ear, by blocks of 64 frames; a new
direction crossfades over 64 frames and the delays glide, and a voice moving
between panned and binaural crossfades over 256 frames. The voices' states
are preallocated by the mixer (one per voice it holds): the callback neither
allocates nor locks. About 0.5 ms per 10 ms buffer for 30 moving sounds.
`demo_sound_hrtf.rs` (`AURORA_DEMO_SOUND_HRTF`) moves two sources around the
camera.
The Doppler shift (Preferences › Sound, "Doppler effect", 1 as the Legacy
Viewer's fixed FMOD level) is computed once a frame per playing world sound
by `scene/sounds/doppler.rs` from the agent's velocity and the source's (its
parent's), and sent as a playback rate (`AudioEngine::world_rate`, kept
within an octave); the mixer reads the clip at that rate with a fractional
position and linear interpolation, the rate gliding over a buffer; at rate 1
the read is the plain one, bit for bit. `demo_sound_doppler.rs`
(`AURORA_DEMO_SOUND_DOPPLER`) passes a source in front of the listener.
With the reverb of the surroundings (Preferences › Sound, Aurora's own, off),
`scene/sound_reverb.rs` sends the mixer the parameters of the place
(`AudioEngine::set_reverb`) and each world sound's send factor
(`AudioEngine::world_reverb_send`, more for a farther sound; HUD sounds stay
dry). `aurora-audio/src/reverb.rs` is one shared bus: the world voices of
the Sounds and Ambient channels add their mono signal after the occlusion
filter and before the panning or the HRTF (the late reverberation is
diffuse); a pre-delay, four allpass diffusers and an 8-line feedback delay
network (Householder matrix, per-line RT60 gain and one-pole damping, line
lengths following the room's mean free path through allpass fractional
delays) return a plain stereo tail at the master volume. Parameters glide,
the lengths slew by 1.5 % at most, on / off fades over 50 ms; preallocated,
no lock, idle (and cleared) once a tail dies out; off, the mix is the dry
one bit for bit. Interface sounds, voice chat, music and media never feed
it. `demo_sound_reverb.rs` (`AURORA_DEMO_SOUND_REVERB`) builds a small room
and a hall and keeps a clapper above our avatar.

`aurora-audio/src/processing.rs` owns Sonora/WebRTC AEC3, AGC2, noise suppression
and high-pass processing. Device callbacks only queue microphone samples and
bounded 10 ms stereo reference blocks tapped after the final mixer gains.
`aurora-audio/src/wind.rs` synthesises the ambient wind noise in the mixer
(LLWindGen: pink noise through a resonant low-pass, on the Ambient channel),
moving towards targets the viewer sets with `AudioEngine::set_wind`;
`scene/wind_sound.rs` computes them each frame from the region's wind at our
avatar and its motion, faded in while flying above the water.
The capture device worker processes 48 kHz mono blocks before manual input gain
and metering; preferences apply live without running DSP on the UI thread.
`ui/options/pages/sound.rs` owns Sound and voice preferences and the shared ear/noise
controls in the microphone popup. `AudioSettings` persists the processing,
camera/avatar listening and visualizer options with the Legacy Viewer defaults.
`scene/live_morphs.rs` implements the Legacy Viewer's 24 Hz Aah/Ooh babble
curves and holds the system body's other live morphs: the body physics' driven
parameters (`scene/body_physics.rs`), the facial expressions and the hand
poses (`scene/default_motions.rs`). Static deltas are shared, sparse, in a
reserved prefix of the GPU palette buffer: per vertex of a part, where its
entries start, their count and a mask in morph order. Each entry holds the
position delta and weight column of one morph, then its normal delta. The
four matrices after each skeleton's anchors hold 64 columns. Live weights
start at the front and per-part activity flags at the back. A part at rest
costs the vertex shader one read. Up to 24 morphs fit exactly in a float
as a mask. The vertex shader intersects the two masks to visit the active
deltas in order. Longer lists and repeated entries keep the linear scan.
The CPU motion detector sees each activity flag as zero or one.
The relaxed hands, the
usual pose, are baked into the shape (`scene/mod.rs`, `RELAXED_HANDS`), the
live hand weights moving from them.
Object, shadow and picking vertex passes apply the deltas before skinning,
including shape-morphed system parts, without rebuilding meshes per speech,
expression or physics frame.
`scene/shape.rs` computes the initial driver values in XML parameter ID
order when loading the library. It evaluates each transmitted parameter at
all 256 byte values with the same driver traversal. The last writer of a
target determines its lookup table. Short blocks that may omit that writer
and definitions exceeding the table limits retain the original traversal.
The full map also takes that path for very small updates. It starts with
an independent copy of the defaults. The skeleton and body physics read
only the curves they use, with sex filtering applied to physics after
shaping. The shared rig resolves the ten joint names for body height.
The system body evaluates the current bytes independently because the
interpolation advances between pose evaluation and body synchronization.

Each animation controller stays in its own allocation while the pose
workers borrow the frame's jobs. The object change feed distinguishes
terse reports and the end of transform damping from updates that may
change the rest skeleton. Both kinds reach the scene and its attachment
placement. A general change remains pending across later motion reports
until the feed is drained. Removed slots and incoming skin metadata still
invalidate the previous owners independently.

For small edits, `world/shape_tween.rs` advances only the parameters that
differ between the two appearances, with the same curve and rounding.
The transition reuses the attachment list and its joint adjustments until
the original verification deadline or a change to the wearer or a mesh.
Mesh joint overrides are collected once per distinct worn asset.
`scene/default_motions.rs` ports LLEmote, LLHandMotion, LLBodyNoiseMotion and
LLBreatheMotionRot: the expressions are built-in motions without joints
(registered in the animation streamer, never fetched), started by the
simulator or by the `emote_name` of an animation's header (`anim::Controller::sync`);
the hand pose is the `hand_pose` of the strongest animation, blended in
0.2 s; breathing and body noise are joint states of the controller's
default motions, the noise blended additively.

The voice indicators of the classic name tags are drawn by
`ui/voice_tag.rs` (the name plates have their own outline and halo,
`ui/nameplate.rs`): outline smoothed according to the speech level, colours
calibrated on the WebRTC scale (red from 0.58, the local microphone peaking
around 0.63), struck-through Tabler microphone (`microphone-off`) for the
avatars outside voice. `voice.rs` guarantees the entry of our avatar from the
local microphone, even without an echo of its presence from the voice server.

The configurable Import shortcut (Ctrl+U by default), toolbar and Build menu
open one `asset_imports_v8` floater, `imports/ui/studio.rs`: the queue on the
left, the selected row's settings in the middle, a full-height preview on the
right (`imports/ui/preview_column.rs`), and under the first two a footer that
calculates the price, then uploads after an inline confirmation. The queue's top
row is Add files and Folder, or the category strip (all and the five types,
with their counts), which only filters the rows. Rows are grouped by where they
came from: Live from Blender, a source folder's kit, single files, then the
local previews ("Only in your viewer"). Clear queue asks once ("Clear all 4?")
and removes every upload row through the ordinary removal path, unchecked and
filtered-out rows included, never a local preview, which may be on an object or
the avatar (`Imports::cleared_by_clear`); it waits for
loading and active uploads. Missing or filtered active entries reconcile to the
first visible row. The settings column holds the summary, the "Checked for you"
tips, the type's cards (`imports/ui/type_cards.rs`, `mesh_panel/cards.rs`,
`material_panel.rs`, `sound_panel.rs`, `animation_controls.rs`) and "In your
inventory", with the in-world preview dock (`imports/ui/try_band.rs`) at its
foot. Options, at the queue's foot, swaps the settings for the Upload defaults
page (`imports/ui/permission_panel.rs`: per-type rights and payment, the options
common to every type). Confirmation schedules acknowledged folder mutations,
then refreshes mesh quotes against the real destination UUIDs before any paid
transfer, within the approved price ceiling.
`imports/ui/mesh_panel.rs` retains its structure, including its preview, LOD,
avatar, physics and summary structure. Mixed inputs now accept BVH animations
through the existing animation decoder/editor and upload encoder.
`imports/sound.rs` retains the original PCM, a cached
amplitude envelope and non-destructive crop / gain / segmentation options. `ui/sound_panel.rs`
draws the waveform and a playhead started when the audio engine receives the
prepared clip; gain commits restart audition with the processed PCM, while
cropping stops stale audio. Gain is applied once, with a digital ceiling and
waveform clipping indication; preview and upload use the same renderer.
PCM cropping, upload encoding and preview preparation stay on workers, and
each confirmed queue step freezes the sound options with its permissions.
Optional splitting plans exact consecutive sample ranges, suffixed inventory
names and per-piece costs. The parent draft stays until the last receipt;
acknowledged indices survive a failed draft's explicit restoration, so a retry
does not charge its successful pieces again. Bounded long WAV sources are
accepted for editing; each output still obeys the grid's asset duration limit.
Animations pair the preview with labelled metadata, loop units and easing
grids in a narrow inspector, with a full reserved reset-button row below the
preview. Materials retain their preview and map editors, choosing the compact layout
when the shared detail pane is narrow. Mesh and material palettes open
a separate small floater, so clicking the shared `widgets::color_button`
does not dismiss a parent menu. Colors update the preview's render uniforms
immediately, without rebuilding geometry or changing imported data.
Parsing, preview jobs and the confirmed upload queue stay shared across all types.
Collada skin controllers absent from visual-scene instances are decoded through
that same scene path, once per controller, following LLDAELoader::OpenFile /
processDomModel. Explicit instancing and nested transforms remain intact.
The mesh inspector allocates its panel once and keeps its metadata/preview,
tab viewport and bottom summary in independent bounded rectangles. Its section
viewport owns scrolling; the shared outer details scroller is bypassed for
upload meshes, so scroll bars cannot feed their dimensions back into the window.
Mesh completion follows LLMeshUploadThread::onCompleted and
on_new_single_inventory_upload_complete: a complete server acknowledgement
creates the object inventory entry with the granted permissions and flags.
An immediate FetchInventory2 re-read is not a condition of paid-upload success;
ordinary inventory synchronization can subsequently reconcile the entry.

`movement/movelock.rs` owns the optional native-sit Movelock state machine;
`app/movelock.rs` samples voluntary input and travel eligibility before the
movement controllers and dispatches ordinary SIT_ON_GROUND/STAND_UP controls.
The existing bridge lock remains the per-avatar default. Native mode requires
Aurora's integrated AO to be active with at least one compatible standing idle.
Otherwise its effective bridge preferences enable the existing scripted anchor;
the saved native choice is retained and resumes automatically when the AO is
ready. Routing follows AO eligibility even while moving or manually seated;
the bridge retains its normal movement/sitting rules. Only the scripted anchor
is disabled while native mode is eligible, retaining other bridge services.
Preparation and the owned ground sit are mapped to Standing by the AO;
manual seats take priority.
Preparation starts only after simulator travel and local visual settling fall
below the ordinary 0.5 m/s walk-stop threshold, including vertical flight.
The legacy interpolation residual and Aurora's drawn glide both count; key
release alone cannot force the idle animation during deceleration. Residual
motion cannot release an already owned anchor; voluntary input still can.
Native acquisition uses physical contact and the newest stock animation signal;
completed jump/landing transitions and a supported stale fall cannot suspend it
forever. Dry support near water is distinct from swimming. Water proximity and
jump/fall signals cannot release a confirmed ground sit; active water/travel
controllers, user input, region changes and AO compatibility still take priority.
Localized status and transition logs distinguish region arrival, water movement,
airborne transitions and other travel controllers.
The optional position-lock indicator starts disabled. When enabled, its area
can be dragged within the work area and its position uses the shared saved UI
layout; a simple click still opens the lock options. Compact state labels keep
the indicator short; its tooltip and the options retain the full diagnostic.
Acquisition waits at least 250 ms at rest, releases immediately for movement or mode
changes, bounds retries, handles cancelled requests' late echoes and drops
ownership across regions. Water movement, jumps/falls and autopilot pause it.
Click-to-walk/run releases an owned ground sit and keeps its autopilot alive
through stand-up acknowledgement; manual ground/chair seats still block it.
`ao/anchor.rs` caches per-asset channel coverage against the actual constrained
sit animation: every possible standing group/parallel-track cycle must loop
and override all its rotation/translation channels at a higher joint priority.
The AO broadcasts the ordinary standing selection while retaining the native
ground-sit system signal for the simulator and observers. A verified set is
retained through asynchronous stand-up when AO preferences change. No animation is
uploaded and no seat object is created. Simulator push resistance and observer
appearance require human grid acceptance.

`ao/anchor_blend.rs` keeps one fully weighted standing group through native
entry, stand cycles and movement handover. Acquisition additionally waits for
the simulator's animation echo, the authored ease-in and a 150 ms delivery
margin. The existing stand clock is retained through preparation/request/echo.
The regular AO starts the next group before stopping its full cover; a separate
raw-animation motion-controller regression reproduces the observer's pelvis dip
without the owner's pose filtering. Standing acknowledgements before walking
retain coverage too. Missing movement replacements have a bounded timeout;
manual seats, swimming and explicit AO disable release the handover. Ordinary
AO playback never queries these easing timings. The offline animation mock
echoes batched starts/stops and preserves separate custom motions across native
system-state changes. There is no bridge script change or new render pass.

`scene/creation_preview.rs` owns the Create tool's render-only placement
hologram (#854): each primitive's geometry is prepared once on rayon and
cached in the GPU arena; pointer motion changes one draw record. The
loading shader's explicit HOLOGRAM mode and fine wire-grid style remain
active independently of the rez preference. Preview and click share
`Scene::creation_surface`, using indexed visible triangles and terrain,
without flora, avatars, invisible faces or GPU readbacks. A separate draw
list and pipeline depth-test the preview without writing pick depth,
casting shadows or entering reflection / probe captures. Logout clears
its mesh and record allocations. Selected invisible meshes temporarily
retain draw records for their wireframe; manipulation keeps the selection
outlines visible.

`scene/build_hologram.rs` draws the build tools' holograms in that same
HOLOGRAM mode: through the creation hologram's list, copies of the
selection's own faces (their draw records copied, placed where "Place on
surface" would put it, `build/place.rs`, or where a move began); and, for
"Hologram while moving" (Preferences › Aurora), the dragged prims' own
records set to the mode until the drag ends, then given the rez effect's
value back. No geometry is uploaded; rigged and worn faces (placed by the
GPU) are left out.

In the photo viewfinder, `app/viewfinder.rs::viewfinder_click` consumes Ctrl
alone before dispatching an ordinary world press. The asynchronous pick keeps
the consumed modifier state, while keyboard Ctrl is restored immediately.
Scene object actions and visible HUDs therefore remain usable without moving
the AF point; Alt camera gestures and Shift group focus keep their priority.
The upper-left controls and help in `ui/viewfinder.rs` document the shortcut.

Aurora Weather (Aurora's own; the Legacy Viewer has none): `weather/mod.rs`
holds the settings of the Aurora Weather window (`ui/weather_window.rs`, its
own floater, drawn from `ui/environment.rs` and opened from the Environment
window and the toolbar: every weather setting, Preferences has none) and the
gusting `Wind`.
It is this viewer's own and nothing else's: Aurora writes no weather
into an environment (no code in a sky's or day's name, nothing in a sky's
numbers) and reads none from one (Second Life's shared experience policy;
AGENTS.md, "No data of our own in shared places"). `App::update_weather_now` takes the settings each frame. The rain and
snow are drawn by `aurora-render` (`shaders/env.wgsl`, the rain sections:
drops or flakes, the shelter map, distant layers, wet ground and puddles;
`puddle_tests.rs` checks on the GPU that a puddle goes up to what stands before it),
the snow lying on the ground by the same wet pass from the memory's third channel, with its detail
texture uploaded by `scene/snow_detail.rs` (assets/snow, CC0) and footprints pressed by
`scene/snow_trail.rs` (the feet of the avatars near, set down) into a trail map
(`fs_snow_trail_update`), deep snow by a mesh of nested squares round my
avatar (`DeepSnowMesh`, `vs_snow_mesh` / `fs_snow_mesh`) on a base map of its
own (`fs_snow_base`, redrawn with the shelter map), its grid points, their
shape and its triangles worked out once a frame in small passes
(`fs_snow_points`, `fs_snow_point_shape`, `fs_snow_cells`; its textures,
`water_effects::SnowBaseTextures`, made only while it is drawn), the thunder and lightning by
`scene/thunder.rs` (its bolts as particles),
the rain's sound by `scene/rain_sound.rs`, the snow gathering on the avatars
near the camera by `scene/avatar_snow.rs` (per body part and side, a block of
its joint palette read by `vs_main`: gathering on what faces the sky in the
open, melting under cover, in rain or turned away, sliding off what turns steep) and the terrain's dips the puddles
gather in and the lying snow follows by `scene/rain_ground.rs` (the heightmap
around the camera, only while rain or snow falls and a while after). The footprints and the snow on avatars run only while snow
falls or lies (`RenderStats::snow_lying`).

On wet ground the renderer uses the same snow and sand thresholds as the
shader to choose the rain-only pass. The full pass remains available for
mixed weather, debug views and devices that refuse the faster pipeline.
During rain, `fs_rain_rings` computes the drop parameters once per grid cell
and layer for the current view and time. The wet pass reads the 256 × 384
RGBA32F texture (1.5 MiB) and computes the ripple at the pixel. It evaluates
the drops directly outside the grid or if the cache cannot be made. The
cache is released when the wetness memory goes idle or a required target
runs out of memory.

The fog (the Fog card) is
`weather/fog.rs` (its settings made into `aurora_render::FogLook`, the wind's
drift, `AURORA_FOG`), `scene/fog_ground.rs` (the terrain and the water around
the camera, smoothed, which the fog pools on) and `aurora-render`'s `fog.rs`
with `shaders/fog.wgsl` (a froxel volume in compute: density, the sun's
shadowed light and the local lights, temporal blend, integration; the sky's
fog; the fog's flow: the walls around the camera drawn into a grid of solid
cells by `fs_fog_voxel` in `shaders/object.wgsl`, and the fog spread from the
open sky through the empty ones) and `weather_fog` in `shaders/common.wgsl` (every surface, blended faces
and particles through the volume or the height fog); none of it exists while
the fog is off. Its demo scenes are `demo_fog.rs` (`AURORA_DEMO_FOG`).
The colour of what falls (the Colour card) is `weather/tint.rs`: the rain's
and the snow's colour and opacity, the puddles' opacity, the snow's fall speed,
flutter and melting, and the presets that set them with the fog and the wind
(`AURORA_WEATHER_PRESET`), made into `aurora_render::WeatherTint` and the
frame's `weather_tint` (read by `rain_tint`, `snow_tint`, `puddle_opacity` and
`weather_gust` in `shaders/common.wgsl`; a zeroed frame takes no tint).
The debris (the Debris card) is `weather/debris.rs` (its settings made into
`aurora_render::DebrisLook`, `AURORA_DEBRIS`) and `aurora-render`'s
`debris.rs`: a pool of particles on the GPU moved by `cs_debris`
(`shaders/debris_sim.wgsl`, after the shadows: the wind, curl-noise eddies
and the gust, landing on the shelter map's top surface and never blowing
under cover) and drawn by `vs_debris` / `fs_debris` (`shaders/debris.wgsl`,
in the scene module, with the rain); none of it exists while it is off.
Leaves fall from foliage: `scene::jobs::classify_foliage` judges each texture
once (by id, from a level of 64 px or less, in `TextureStreamer`'s uploads:
holes in its alpha, many fine edges, a leafy average colour; an exclusion
list for false positives), Linden trees always count, and the faces get the
`FOLIAGE` record mark; the canopy map (`fs_canopy` in `shaders/object.wgsl`)
draws the shelter map's casters again from above to keep, per texel, whether
the topmost surface is foliage (never a worn object) and its height.
Tumbleweeds are `scene/tumbleweeds.rs`: a few procedural meshes simulated on
the CPU (rolling with the wind, rays through the picking's triangles for the
ground and the walls ahead, `Scene::ground_below`, `obstacle_ahead`), added
to the frame's lists with their shadows.
The user's own pictures for the leaves and the paper are `scene/debris_textures.rs`
(image files on this computer, read small on a worker thread, given bindless
slots, passed in the frame's `debris_pictures`).
The light pillars (the Light pillars card) are `weather/pillars.rs` (the
settings made into `PillarLook`, `AURORA_LIGHT_PILLARS`) and
`scene/light_pillars.rs`: at night (`aurora_render::night`, the northern
lights' own rule), the world's real lights in the draw distance, chosen four
times a second apart from the frame's light list, each looked at for what
covers it (`covered` and `Scene::meets`, a few a frame: a roof, or solid
walls around its light, not a small cap, glass nor its own bulb), and drawn as one additive quad of the particle
pass (`particle_flags::PILLAR`, its shape in `fs_particle`);
nothing is kept or run while they are off or by day. Their demo is
`demo_light_pillars.rs` (`AURORA_DEMO_LIGHT_PILLARS`).
Blowing sand (`WeatherSettings::sand_blowing`, `RainLook::sand`) feeds the
snow's memory, its lying snow drawn in the sand's colour (the drifts), and
`sand_snakes` in `shaders/env.wgsl` draws wisps racing along the open ground.
The light a gift winds around who receives it, us or who we give to, is
`aurora-render`'s `gift_light.rs`, asked for by `App::gift_lights` (`app/gift_moment.rs`): one way
down the body and over the ground (`shaders/gift_wrap.wgsl`), drawn as bands in
the scene after the rain (`vs_wrap` / `fs_wrap`, `shaders/gift_light.wgsl`), as
the gift's pulse and the light they lay on the body and the ground (`embrace` in
`shaders/ui_pulse.wgsl`, from the depth), and as a wave that bends the finished
view (`rippled` in `shaders/post.wgsl`); none of it runs without a gift.

### Legacy Places inventory commands

`ui/places/legacy_inventory.rs` gates Cut, Copy, Paste, Rename and Delete for the
selected entry in the Landmarks or Favorites tab, using the link's own UUID
rather than its resolved asset. `PlacesAction::Inventory` goes through the
shared Inventory clipboard, mutation and Trash confirmation pipeline. The
paste target is the selected folder or the selected landmark's parent;
Favorites accepts landmarks, not folders or other assets. Folder editing is
limited to Landmarks. The focused list keeps its editing keys; a captured rename
target is checked again on submission. Delete never purges from Places.
`Facts::permissions_only` builds the common world permission snapshot once per
frame on demand for the Legacy controls; `Facts::from_world` uses the same
constructor and adds presentation data for Inventory and fresh execution checks.

## Life of a frame

For dense blended geometry, `aurora-render/src/depth_commands.rs` filters
indirect commands for the three receiver depth passes into the spent
prepass buffer. Colour and shadow draws keep their original commands.
The vertex path makes the same decision for smaller lists. Devices without
the extra vertex storage binding keep the regular depth shaders.

`pipeline_fold.rs` keys the colour passes by transparency mode and sample
count. The main thread tracks the uploaded joint palettes and reports
whether any avatar carries water or snow. GPU culling classifies each
object (`gpu_cull.rs` `WeatherTables`, cull.wgsl `weathered`). Solid faces
with either mark go into separate bins (`BIN_WEATHER`) and draw last
with a shader that supports those marks. CPU culling keeps the weather
code for the whole scene whenever an avatar has a mark. Blended faces
stay in one sorted list. `DrawLists::blend_weather` identifies the runs
that need weather effects.

The record store classifies blends at material edits. When it builds
the packet, the main thread checks the texture placements and the weather
of the uploaded joint palettes. Exact, Layers and Split can specialise a
dry face while another avatar is wet. A diffuse face has at most a colour
map. With PBR lighting off, a glTF face can join it only when the material
has no other maps, emission or metal and its roughness is one. The shader
keeps the glTF UVs and multiplies the linear tint after converting the
texel. The usual face tint multiplies the texel in sRGB. A run that needs
weather effects always uses the full shader. Mapped PBR
and Legacy retain the scene vertex shader, map coordinates, normals and
highlights. Their specialised shaders convert the base colour
after the coverage test and any depth cut. An ambiguous material, a loading
texture, a portal or a rez effect keeps the full shader.

After four stable frames a worker can compile the two Exact pipelines
for one visible material class (single and double sided). The larger
sets still wait 15 frames. The classes share one compiler with the scene
and water, and each keeps its two most recent sets. The point-light
variant requires both projector masks to be empty. A projector on either
mask restores general lighting on the same frame. A material set may omit
the rain veil only while `cam_right.w` is zero, the frame's switch for
distant precipitation. This is independent of moisture on the avatar or
ground. A set that still checks for rain or projectors can stand in for
one that skips those checks. A missing or refused variant always has the
regular shader as a fallback.

Adjacent runs can change shaders without changing face order, culling,
coverage or glow. With many transitions in one batch, keep the long
runs on specialised shaders and use the full shader for the rest. Exact
can split those remaining stretches at material changes, up to 1,024
extra draws across all sides and depth cuts of a view. The draw selects
a pipeline for the actual pass, so a change of order after a failed
allocation cannot send a sorted face to an Exact pipeline.

The mask prepasses without normals and the rigged transparency depth
passes use `vs_coverage` for the same clip position, world position and
base map coordinates. They never test the layer against the surface behind
it, so they need no normal. A replacement shader without that vertex
entry keeps `vs_main`.

With a single Depth32Float sample and a blendable RGBA32Float range,
Exact can keep the nearest rigged depth in the third channel of the
range. The mask uses the base alpha before lighting and fading, including
a texel exactly half covered. The prefix of rigged faces uses this mode.
The remaining faces still contribute colour, with no change to the mask.
A stack of thin layers can block all light without any single layer
covering half a pixel. During the prefix such a cut can reject colour
in the shader but cannot raise hardware depth past a known contact.
A screen pass writes the mask into scene depth before particles when
the rigged half-coverage draw reaches one triangle per 16 pixels and
at least 16,384 triangles. Smaller batches and devices without the extra pipeline or
bind group draw the rigged geometry again as before.

Exact still keeps six slots per pixel and six more per pool page. The cut
and composition passes sort six keys in registers, merge two sorted groups
directly for up to twelve layers and compare the heads of sorted groups for
deeper pixels. Beyond 42 layers, each group tracks its farthest key. Only
the group that loses a key needs to update that minimum. The slot breaks
ties and stays with its replacement. The tail is mixed in visit order.
The view shares the sun, ambient and haze terms of `rt_hit_light::sky_air`
between raster and ray-traced lighting.

With local reflection probes off, the renderer requests one cube slot
for the sky and needs no probe shadow atlas. A refused resize keeps the
old resources together. When that single slot is the only active probe,
a folded shader samples the sky directly with its usual weight and fade.
A new cube becomes usable only after all six sky faces have been submitted
and filtered. A refresh that misses a face leaves the previous filtered
sky in place. Each eye tracks its own captures.

`shade_once.rs` chooses, from the solid triangles in view for each pixel,
whether the depth prepass also writes what the lighting reads of the
surface (object.wgsl `fs_thin`), so that one full-screen pass (`fs_once`)
lights each pixel once in place of the opaque and masked draws, with the
G-buffer beside it where the frame has one (`fs_once_g`).
The vertex stage reads just the fields needed to pose the mesh. A
skinned attachment uses its skeleton's anchor for placement. For plain
rigged meshes the thin pass and the diffuse blend vertex shader share
the same placement and normal calculation. Both keep the direct joint
path when prepared matrices are unavailable. Lip morphs, terrain,
planar coordinates and animated UVs keep the full vertex path.

On small discrete GPUs, placing a pair of full-size targets after a burst
of mesh uploads can make the depth prepass much slower. In automatic mode
the main view can prepare the targets while the scene loads, once Exact
has measured its pool. A fresh memory sample must cover the pair and the
normal upload margin. The same density, delay and frame limits still
select the lighting pass. Unused targets yield to a competing allocation
or a loss of headroom. Once used, they have the normal lifetime of the pass.

The in-place mesh allocator gives waiting meshes priority after a refusal.
It asks for smaller blocks and pauses prefetch during the first retry.
When the render thread returns unused targets for an upload, the frame
result carries the time of that decision. The scene can retry up to two
eligible mesh levels per quarter second from that wave. A mesh whose
request timed out can also retry when its own block arrives. Another
refusal keeps the normal delay.

`joystick/` owns persisted NDOF settings, native input and the six-axis flycam
pose. `backend.rs` reads generic joysticks through gilrs-core and SpaceMouse
HID reports through hidapi on one worker. Joystick and Gamepad preferences
store separate device selections, enable switches and tuning. Each lists its
own devices, and both switches default off. Native gamepads are recognized by
two stick pairs and four face buttons. Recognized pads use the console defaults
and unsigned trigger pressure. The frame copies a bounded latest
snapshot without waiting. `Controller` applies mapping, dead zones, gain,
button edges, focus/stale-input gating and re-centring after changes.
Relative channels re-arm independently; absolute zoom needs no centre.
Mode switches retain button edges while clearing held movement, so an
off-centre axis cannot block the flycam toggle or the other controls.
`app/joystick.rs` joins avatar input to the existing simulator controls and
running state. Stick magnitude selects walk or run at the saved threshold;
the simulator protocol carries directional movement as held flags, so it has
no continuous speed value. Turning and camera axes retain their analogue
values. Gamepads use a console-style camera: the right stick orbits the idle
third-person view around the avatar, while movement folds that orbit behind
the avatar and routes right-stick yaw to avatar steering. The gamepad backend
resolves the standardized right-stick X/Y axes from gilrs-core's native axis
codes, so driver-specific trigger ordering cannot swap orbit and elevation.
It also identifies standardized buttons and triggers, detects Xbox and
PlayStation styles from device metadata when possible, and retains a Generic
fallback. Preferences › Controls › Controller (a dedicated page immediately below
Mouse and keyboard in the Controls sidebar section) configures gamepad mappings, camera sensitivity and independent horizontal and vertical inversion.
Its Settings and Map controls tabs keep configuration together. Map controls has
separate Avatar Mode, First person and Flycam sections: each mode can choose its movement and
camera sticks, while buttons and analog triggers are selected from the connected
controller's available inputs. Older joystick profiles can retain inherited avatar up/down bindings until
the user assigns a flycam-specific input. Gamepad defaults resolve A/B and bumpers through native control metadata rather
than fixed button indices. Avatar flight and Flycam use B/Circle to ascend and X/Square to descend.
RB/R1 and LB/L1 select the next and previous nearby avatars. Avatar and Flycam camera gains default to 4.0, first
person to 1.875 in the Gamepad profile. Gamepad Settings exposes a
gamepad-only flycam travel-speed multiplier and the existing Keep the flycam
level setting. Leveling uses the original feathered return when enabled and
allows free roll when disabled.
The Flycam mappings include pressure-sensitive slowdown and speedup triggers,
with separate minimum and maximum speed multipliers that blend linearly from
the default speed according to trigger pressure. The first trigger pressed
owns speed adjustment until it is released, and the configured default speed
resumes after release.
`joystick/bindings.rs` resolves Gamepad mappings for preferences and sampling.
Each profile arms and samples independently. When both send input in one
frame, gamepad input takes priority. Flycam keeps the profile that entered it.
Older enabled gamepad profiles migrate from Joystick to Gamepad while preserving
native axes, gains and button numbers. Device classification is deferred across
saves when the saved device is disconnected. Explicit Gamepad profiles take
precedence. Raw joystick profiles keep their existing input path.
Avatar-mode camera bindings expose pressure-sensitive trigger zoom, D-pad
four-way pan, and nearest/previous avatar cycling. Cycling calls
`ui::people::nearby` for its existing nearest-first ordering and dispatches the
same `CtxAction::ZoomAvatar` used by People. The player is a stop between the
nearest and furthest ends of that list in both directions. The selected avatar starts at the
posed head from `Scene::head_world`, then uses the camera's existing object
tracking and orbit/pan paths. Movement returns to the player through
`Camera::reset_view`. Vertical pan uses the existing unlocked camera focus and
persists through movement, orbit and zoom. Reset camera, mode changes and explicit
target cycling clear pan; movement returns to the player while preserving pan. On the player, panning unlocks around the
avatar's horizontal center, not the preset's forward aim offset, preserving the
eye and focus height. Entering that pivot retains the existing focus animation
with `CameraSettings::zoom_time`; continued pan updates its destination without
restarting it. That temporary own-avatar focus reuses object-relative
tracking with the normal camera's `AvatarFrame` position, so passive movement
and seated motion keep the pan even before the own object is available.
Returning to the normal player view clears this temporary tracking. Controller zoom never enters mouselook and retains a
nonzero minimum orbit radius even with mouse constraints disabled; mouse-wheel
mode switching remains unchanged. No extra player height is serialized.
Digital D-pads and native hat axes share semantic bindings; the backend
normalizes their platform-specific vertical sign.
The gamepad view button cycles First person → Avatar → Flycam → First person through
existing mouselook, flycam and reset transitions. Disabled modes are skipped.
`joystick.first_person` contains independent stick/button bindings and signed
axis gains; look input feeds the existing `AgentState` yaw/pitch path.
First-person trigger zoom uses a transient lens in `camera/mouselook_zoom.rs`: pressure
integrates a log-space target, eased over 80 ms. It survives release and yaw/pitch
changes and passive avatar movement. Explicit player movement input (before
crouch latching), leaving mouselook or changing the normal
FOV resets it. The existing mouse-button zoom remains independent and takes precedence. Avatar and raw joystick/flycam tuning remain shared
with the legacy preferences; first-person tuning is independent.
Travel scaling is applied during flycam position integration, after device
axis safety clamps, so the configured 20×–50× speed endpoints are effective.
The independent flycam pose is shown by `camera::Camera`,
including roll, zoom and region-origin shifts. It is cleared by reset,
mouselook, teleport and photo free-camera entry. Preferences › Mouse and
keyboard › Joystick and 3D mouse (`ui/options/pages/joystick.rs`) shares the
normal search, modified-settings and reset paths.

Its four button assignments capture native press counters from the selected
device, including taps released between frames. Capture suspends controller
actions and cancels when its row, device or application focus goes away.
Axis assignments use the same capture lifecycle. `joystick/capture.rs`
observes displacement from the initial sample, selects the dominant axis
over a short gesture and ignores resting triggers, jitter and ambiguous
diagonals. One inversion switch beside the axis assignment and None applies
to Avatar and Camera together, using the existing signed tuning gains.
A negative legacy gain in either mode reverses both; unused Avatar gains
for Roll/Zoom do not participate. Sensitivity and dead zones remain separate.
Axis rows span the preferences width, with Avatar and Camera tuning in
aligned columns below the assignment, wrapping in narrow windows. Assigning
a zoom axis enables its zero Camera gain without replacing an existing
non-zero gain. `Camera::start_flycam` tracks lens preference edits during flight;
absolute controller zoom uses the flight's editable reference field of view.
The Windows backend preserves the driver's 0–1 pressure range for known
gamepad trigger codes; centred sticks and generic raw axis ranges retain
their existing normalization. Released triggers can arm relative zoom and
stop it without crossing a fictitious centre position.
`ZoomMode` preserves direct-axis profiles and adds two held zoom controls
or a held modifier plus a bidirectional axis. Zoom assignments encode
physical buttons as 0–31 and native axis directions as 32–47; the latter
have separate edge/release arming and use an axis threshold of ±0.5.
`ZoomCapture` combines native press counters with dominant-axis capture,
ignoring controls already held when listening begins. While adjusting,
shared camera channels and analog modifier/button sources are consumed;
the shared stick must centre before its ordinary camera action resumes.
All three modes share absolute/relative zoom. Absolute input offsets the
flight's editable reference lens; two-control triggers retain their full
pressure range and require release before arming after focus loss. In
relative mode, button zoom uses its own positive speed and stops immediately;
release retains the lens. `joystick/zoom.rs` recognizes relative reset
gestures: both controls together, a double modifier press, or two direct-axis
impulses. The first tap must release within 250 ms and the second must start
within 350 ms of the first; hysteresis ignores jitter and lifecycle resets
discard gesture history. Native button counters preserve intervening releases.
Reset restores only the reference lens, clears smoothing and consumes zoom
until the controls return to rest. The preferences keep these controls in a zoom
group; `Cx::conditional` hides inactive branches on their page while
retaining their search, modified-view and reset declarations.

`build/task_inventory.rs` centralises the permissions and the destinations of
the transfer of an object's contents to the personal inventory;
`ui/inventory/task_drop.rs` provides the common source of the two contents
windows, the drop targets and the confirmation of removals.
`ui/inventory/task_selection.rs` shares Ctrl/Shift selection with the editor.
`ui/object_actions/contents_list.rs` applies it to the Open window, routes its
focused Delete/Ctrl+A before world shortcuts, and shares the existing batch
transfer and inventory-drop rules. `app/contents_copy.rs` rechecks mutations
against the current object before dispatch and refreshes the contents after drops.
Copies also observe the destination's received records, matching names/types
with multiplicity despite the server assigning new IDs. Folder creation and
content arrival have bounded waits; late creation replies cannot start a timed-out
transfer. Inventory feedback changes from pending to success/error, then expires
after five seconds; request IDs keep older copies from replacing newer feedback.
`app/inventory.rs` checks the permissions again before the
`MoveTaskInventory` message, with two persistent warning preferences
(ordinary object or object containing scripts).

Face selection keeps a mask of TextureEntry indices per prim in
`scene/mod.rs`. The world and HUD draw lists carry a highlight pass for the
visible faces, coloured by the palette, without changing the materials. Each
draw keeps its true face index, even when transparent faces are omitted.
Selecting an opaque face does not rebuild its records; a selected, fully
transparent face temporarily receives a record meant for the highlight
only.

`aurora-render/src/selection.rs` and `shaders/selection.wgsl` compute an
outer halo from the coverage of the selected triangles, with the depth of
the world or of the HUD and the usual posed geometry. Two separable passes on
the GPU follow the silhouettes, the holes and the disconnected pieces,
including a closed face with no border edge. The halo is composited after
post-processing, without touching the inside of the faces; a brief tint on
click fades out in 0.7 s. "Show selection again" restarts this tint without
changing the objects. `scene/selection_demo.rs` provides the offline mesh
with separate curved islands of the `faces-complex` scenario, next to a
closed torus primitive.

In the build tool's Select face mode the selected faces also carry the
Legacy Viewer's face-select pattern (#2505). `scene/face_pattern.rs` keeps
the faces that show it (the build selection only, not a local appearance,
a dragged texture or the pipette) and holds the grid texture
IMG_FACE_SELECT from the first use of the mode. The draw lists
`select_pattern` / `hud_select_pattern` are drawn between the coverage mask
and the halo composite (`selection::begin_pattern`, `fs_selection_pattern`
in `object.wgsl`), with the face's own diffuse or base color coordinates;
a procedural stand-in replaces the texture while it loads and offline.

PBR BOM maps retain their canonical UUIDs in assets and face overrides.
`scene/shown_bakes.rs` resolves all four rendered channels per wearer, including
last-good-bake retention and appearance-service sources. Effective PBR maps
also feed `Scene::bom_mask`; material arrivals invalidate that visibility mask.
Editing windows retain the coloured `BAKED_*` reference images in texture
pickers, map swatches and material previews, for both PBR and Blinn-Phong.
Only the scene substitutes the avatar's current bakes, following the requested
editing behaviour rather than the Legacy Viewer's resolved picker preview.

`ui/texture_picker/tree.rs` shares the search cache and the virtual tree of
`ui/inventory/view.rs`. The folders load in bounded batches; the expanded
states of search and of navigation stay separate. `ui/texture_picker.rs`
presents the visible rows, the long names truncated with a tooltip, a
single selected preview above a virtual folder list. Inventory, Local and
Aurora Library tabs preserve folder browsing; the latter scopes the real
#Aurora/Textures Library subtree. Rows paint resource icons without requesting
thumbnail assets. Default/Blank/Transparent/None appear below the list, with
inapplicable choices disabled; a validated UUID sits directly below them.
The collapsible "Local files" folder belongs to Local and filters textures /
materials separately. Inventory roots are opened once and can stay collapsed.
`ui/texture_picker/keys.rs` is the list's keyboard: a click in the list gives
it egui's focus, which keeps the movement keys from the avatar, and the arrows
choose rows through the same path as a click (`TexturePicker::pick_row`); a
folder row only takes the keyboard's place, drawn as an outline. `app/imports.rs` prepares the local images
and materials as soon as they are loaded on the workers, so that they can be
selected before their first application.
Its intentional choices are distinct from the confirmation:
`build/ui/texture_preview.rs` applies the immediate preview to the captured
selection, keeps the original textures and materials of each face, confirms
without resending with "OK" or restores with "Cancel". `build/ui/alpha_follow.rs`
then makes the alpha mode stored in each face's Blinn-Phong material follow the
new diffuse picture, once that picture and the material are loaded.
`build/ui/material_wait.rs` holds back every other edit of a Blinn-Phong
material until the face's own is known, loaded or just sent from here: an edit
replaces the whole material. Single-value controls
share `TexturePicker::show_live`: intentional choices apply without closing,
Closing keeps applied choices; OK confirms once and Cancel restores the opening value. Material/environment
editors, imported material maps, particles, profiles, group insignias, parcel
pictures/media and outfit thumbnails retain their targets across live choices.
Imported maps also restore their original local pixels on Cancel. Wearables
and region terrain keep their existing specialized rollback sessions.
Non-copyable inventory textures require confirmation, as in the Legacy Viewer.
The picker's Inventory and Aurora Library rows open the inventory's own
right-click menu (#4896) through `ui/inventory/picker_menu.rs`, a hosted
inventory panel like the Marketplace listings' (independent selection and
inline rename, shared clipboard, ordinary inventory dialogs). Every caller's
picker shares it: `ui::inventory::show` takes it back into its windows at the
start of its pass and lends it through the egui context at the end, so a
picker drawn before or after that pass, in any viewport, draws the menu on its
row; what the menu did reaches the inventory at its next pass.

The `ui/inventory/move_to.rs` picker offers the destinations of
"Move to…" for the original selection, with a filter by name and
paths. The list is computed in parallel, guarded by generation and drawn
only for the visible rows; the move reuses the existing inventory
mutations, with a check of the rights on validation.

`ui/inventory/replace_links.rs` is the Replace links window
(LLFloaterLinkReplace): the new target is dropped from an inventory window
on its field, or picked from the items of the same kind, filtered by name.
Like Move to, its list is built in parallel once per inventory generation
and drawn only for the visible rows.

Parent changes go through `aurora-net/src/session/inventory_moves.rs`
(reliable UDP MoveInventoryItem / MoveInventoryFolder, like Firestorm).
Moves alone publish `InventoryMoved` as soon as they are sent: the tree
changes immediately, without waiting for an HTTP read-back. The status shows
"Move requested"; the server updates reconcile the model.
Mutations that mix moves and metadata keep their AIS check.

`inventory/operations.rs` remaps the UUIDs of the folders confirmed by AIS
and returns their metadata, without reading back folders that are still
empty. The model can thus receive their items immediately.
`session/inventory_copies.rs` sends the reliable copies and tracks their
confirmations; the empty name is encoded with a zero length, like
`LLTemplateMessageBuilder::addString(std::string)`.
The reception of the items completes the copy, without imposing a second
HTTP snapshot.
The creations without copy of the callers of `mutate` / `mutate_with_moves`,
in particular the replacement of prims, keep their confirmation by read-back
before continuing their work.
The folders published directly in the inventory use the normalised name
sent to the server, with the same rules of characters and length.

`inventory/ais.rs` reads agent folders and items through InventoryAPIv3,
following `AISAPI::FetchCategoryChildren` / `FetchItem`. Complete folder
snapshots include every child's favorite metadata, links and embedded
originals, with bounded parallel HTTP reads. Favorite mutations verify the
whole parent through AIS; overlaying only the last changed flag onto a
legacy listing would erase earlier favorites in the same folder. Library
and servers without AIS retain their legacy fetch paths. The model tracks
whether favorite metadata is authoritative: partial/UDP/legacy records
preserve known flags, while complete AIS records can explicitly clear them.
Cache version 3 invalidates older snapshots once, reloading favorites that
earlier builds may have lost from their local listing.
Readback retries never repeat a write, and diagnostics log only field states.
Item reads accept explicit null parents, derive omitted inventory types from
asset types, and recognize direct or embedded records with the requested identity.
Background batches preserve successful items and report only failed identities;
mutation readback still requires all requested records.
Inventory links read and modify their original's favorite through
`world/inventory/actions.rs`; the menu, filter, count and star share that
rule. Multi-selection sets a common state and deduplicates aliases,
following `set_favorite` / `doToSelected` (llinventoryfunctions.cpp).

`session/inventory_updates.rs` receives `UpdateCreateInventoryItem` and
`BulkUpdateInventory` directly over HTTP, like Firestorm's `LLEventPollImpl`,
and the LLSD variants of `LargeGenericMessage` / `GenericMessage`, in
addition to the UDP transport. `InventoryUpdated` applies items and folders
as soon as they arrive. `world/inventory.rs` advances the versions of the
loaded parents, ignores older replies and avoids counting repeated records
again.

Confirmed attachment removal (`ObjectsKilled` or an unparenting update)
unregisters our root's `AttachItemID` before discarding its object state.
`world/appearance.rs::unlink_attachment` removes only its Current Outfit
links locally and queues their individual AIS deletions through the existing
background inventory edits, without another appearance synchronization.
The original and saved outfits remain available; teleport/crossing kill
protection runs before unregistering.

`ui/inventory/progress.rs` distinguishes the submission of a mutation from
the tracking of the copies in the background: several copies can be tracked
without disabling the other commands. `InventoryProgress` passes on steps
and counters; the status line, shared between windows, shows the activity
and the elapsed time, then the end confirmation. Errors keep the possibility
of reloading the folders concerned, without replaying the copies or the
moves.

Legacy texture-entry bump codes are resolved in `scene/legacy_bump.rs`.
`TextureStreamer` requests the diffuse image for brightness/darkness or the
`std_bump.ini` source for codes 3–17, then generates wrapped heightfield
normals and mip chains on the background job pool. `scene/legacy_bump_stream.rs`
is a child of `scene/textures.rs`: it reserves one ordinary streamed entry and
stable flat-normal slot per source/mode. Source revision and refresh epochs
reject stale work. Uploads use the existing staging, page preparation and frame
budgets; residency, resolution reduction, unused eviction and device recovery
share the ordinary streamer. No CPU normal-image cache or whole-scene
invalidation is retained. At most eight conversions and pending normal uploads
are admitted together. A chain too large for a region of the staging memory
uses the existing bounded direct-upload fallback, with mips still built by the
worker. `Scene::rebuild_faces` binds the
result only when the face has no explicit legacy normal; PBR normal maps keep
their material precedence. The conversion follows
`LLBumpImageList::generateNormalMapFromAlpha` and `normgenF.glsl` in the
Legacy Viewer. Brightness/darkness uses normalized source RGB bytes and float
luminance until normal encoding. Derived normal alpha is opaque because
`deferred/bumpF.glsl` takes Shininess from vertex data, independently of height;
explicit material normal alpha remains unchanged.
`AURORA_DEMO_LEGACY_BUMP=1` supplies local stand-in sources and valid competing
explicit-normal/PBR controls; `matrix` adds all four Shininess levels.

### Window surfaces

Windows opened or raised through the shared floater helpers in
`ui/widgets.rs` request the front, including viewer-driven opens.
On a press and release delivered in one pass, egui can raise both the source
window and the destination, keeping their previous relative order. The
latest pending ordinary internal floater gets one correction within egui's
root pass budget when a different ordinary area above it receives a
pointer press or pending helper requests compete. Uncontested opens and
repeated raises do not request a second layout. A destination already drawn
before the request is raised on its next draw; undelivered requests expire after the
next root frame, and retries never extend to a later displayed frame.
Direct panel flags and direct layer raises bypass this mechanism; the
single retry slot does not serialize all opens in one pass. Foreground
precedence, keyboard focus and detached-window raising retain their
existing rules.

`ui/widgets.rs::window_dragging` identifies a move or resize of any floater or
bare window from its active move ID or the grips of `ui/widgets/resize.rs`.
The shared `ui/menu.rs` entry points dismiss context menus and their popup
state during that gesture, regardless of their owner or drawing order.
`ui/context.rs` applies the same rule to the world pie. Native main-window
move/resize events also clear popup and world-menu state. Click tolerance
still distinguishes a deliberate move from pointer jitter or a child control.

`world/radar.rs` holds the radar of the People window (sweep of the avatars once per second, first
appearance, crossings reported, regions left behind by a teleport), `ui/people/radar.rs`
its table (Firestorm's look), its rows, its settings and its options menu; `ui/people/nearby.rs`
the same list in Aurora's look (rows grouped by chat range, compact density, the counts and the
sort's menu on one line above the rows, quick actions over the row under the pointer),
`ui/people/sheet.rs` the sheet of the person held,
at the right (rights of a friendship, what the radar knows, the avatar menu under "…"; the window
widens for it before its frame and gives the width back, "Nickname and contact sets"),
`ui/people/friends.rs`, `groups.rs` (with a group's sheet), `sets.rs`, `recent.rs` and
`blocked.rs` the other tabs of Aurora's look (the Contacts tab's rights, actions and dialogs,
reused from `ui/contacts.rs`). Aurora's rich rows do not receive the Legacy table's presentation
settings: search, pictures and rights are always available, names follow the global name
preferences, and name colours use contact-set UI-name appearance and priority. The Legacy
table keeps its column/name options and optional list pictures/colouring in its own Options
menu; its search is permanent too. `ui/people/rows.rs` holds what their rows share (faces, names, a right
end that never covers anything, quick actions, Ctrl / Shift selection and the 0.5-second
hold that opens contact settings in People and Conversations › Contacts), and
`ui/people/type_ahead.rs` the type-ahead of the friend lists in both the Aurora rows and the
Legacy contact table (a click gives the list the keyboard; typed letters jump to the first
matching name, as `LLScrollListCtrl::handleUnicodeCharHere`). Resident row
interaction IDs include the UUID, so their right-click popups retain their target and
position across sorting and roster updates, like the More buttons. `world/recent.rs` holds the
residents met lately (LLRecentPeople; capped at 1,000 and persisted by `world/social_history.rs`), `demo_people.rs` their offline scenario; `ui/people.rs`
the window, its tabs, and the simple Friends, Groups and Blocked lists of Firestorm's look.
`ui/widgets/drag_autoscroll.rs` scrolls a text field while a mouse selection
is held past the edge of its view, as LLScrollContainer::autoScroll does for
every LLTextEditor: the script editor calls `drag_autoscroll` with its own
view; the other multi-line fields go through `text_edit` / `text_edit_output`
(or `text_field` and `restricted_text`, which call it), and scroll the scroll
area around them.

`ui/widgets/pills.rs` shares the tabs in pills, the filter pills and the search box of the
redrawn windows (group profile, About Land, People).
The "Invisible" status (right to see us online withdrawn from each friend, then given back to those who had it)
is in `world/status.rs`.
`ui/widgets/choice.rs` draws the drop-down lists that open with the current
choice in view, those of Preferences and most of the long ones elsewhere:
`show_choices` (or `show_choices_within`, for a height of its own) in place of
`ComboBox::show_ui`, with `choice_value` and `choice_label` in place of egui's
`selectable_value` and `selectable_label` for the entries, and `choice_entry`
for an entry drawn another way.
`ui/widgets/tracks.rs` holds the tracks: choices with an icon (and a
short word) in one sunken bar, the chosen cell lit and sliding
(`icon_track`; `segmented` is its plain-text form), clusters of square
buttons (`button_track`, `track_button`), an inspector row's two-way choice
(`labelled_choice`), the Apple-style help tag (`help_tag`) and a row's
icon-over-label button face (`paint_tile_button`). The compact poser is
their first user.
`ui/widgets/reorder.rs` is the one drag-to-reorder list: the row dragged
is carried as a lifted card, the others slide out of its way, a drop waits
where it was let go until the caller's new order shows, and a gap can open
for something dropped from elsewhere (Favorite Wearables; the contact sets'
priority list and the conversation list can move onto it later).
`ui/widgets/unread.rs` is the one unread counter (islands, dock, Firestorm's
bars, Conversations list): dark red, its digits' ink centred to the pixel.
`ui/widgets/volume.rs` is the one volume slider (Preferences › Sound, the
volume panel, media controls, a resident's voice): the stored gain stays
linear, the knob follows a loudness curve when "Perceptual volume sliders"
is on.
Text beside an icon, a badge or in a box is placed where epaint draws it
(`widgets::ink_rect`, `galley_baseline`, `row_text_origin`: each glyph and
the face's vertical shift rounded to the pixel); `ui/widgets/alignment_tests.rs`
checks the shared widgets with every embedded font and a system font at
several scales.
A list over a footer (buttons, a note) goes through `widgets::above_footer`:
the list gets exactly the room the footer measured, so the window never
grows from frame to frame; `ui/widgets/steady_tests.rs`
(`assert_window_steady`) runs a window's real `show` over frames, zooms and
a larger text and checks that its rect stays put with its bottom button
inside.
`ui/widgets/modal_keys.rs` gives every `widgets::Modal` its keyboard: Enter
clicks the dialog's `Primary` button (its `Danger` one when it has none)
unless a focused button or a multi-line field keeps it, and the first text
field takes the focus, its text selected, when the dialog opens
(`LLPanel::handleKeyHere`, `LLToastAlertPanel`); a dialog that does
something else with Enter takes it with `widgets::enter_pressed`.
Inventory confirmations use `widgets::default_button_sized` to show the
default Enter action with the theme's keyboard highlight and actual focus.
The first Tab therefore reaches Cancel, then the ignore checkbox when offered,
and returns to Delete; disabled actions stay neutral.
`ui/widgets/keycap.rs` draws the keys of a shortcut (list of
shortcuts, microphone panel). `ui/widgets/color.rs` is the compact colour picker (`color_button`,
`color_panel`, RGB / HSV / hexadecimal conversions) and the eyedropper it shares
with the application (`app/color_picker.rs`).
`ui/widgets/workspace.rs` shares the navigation, the detail panels, the
dialogs and the rows of the user inventory and of object contents
(density, hover, selection and name style). `build/ui/compact.rs` arranges
building in five sections in a compact inspector: General includes identity, group/share/deed, everyone/next-owner permissions before Click to, sale and search. Two button bars (top and bottom) take any of the five section and five tool buttons, each shown by its icon, its label or both (its right-click menu). `build/ui/detach.rs` takes a section or the transform block out into a window of its own (Alt+drag a bar button or the block, `BuildSettings::detached`): the button then shows or hides that window, which follows the build window, opens at a size fitted to its block, and goes back in when dragged onto the build window; the transform block's window has no title bar (`Floater::headless`, a small close box outside its edge) and `build/ui/object.rs` lays its X / Y / Z out by width, down to one under the other. Inventory held over a section button, the PBR / Blinn-Phong tabs or the inventory's tabs opens it after 0.2 s (`drag_navigation::tab_held_over`). Its visible rows set the minimum window height; the rail never uses a scrollbar, and short screens constrain the independently scrollable editing panels first. Position/size/rotation and their independent copy/paste controls occupy a full-width folding area; three reference icons and the settings gear sit in its right strip or folded bar. Option rows and whole manipulation/action toolbars can move between footer, side settings and hidden storage; rail icons can move between the rail and hidden storage. Organization disables ordinary control actions without changing their geometry. Layout and fold state are local preferences shared by every account in the global settings file. Versioned notecards export only construction settings and layout. Existing command permissions, drafts, material updates and object history remain authoritative. The object inventory fills the remaining section viewport. Native regressions cover pointer organization, checkbox row geometry, profile validation/roundtrip and existing material/content keyboard interactions.
World / Local / Reference use three persistent icon buttons: vertical at the
top of the expanded transform strip, horizontal in its folded bar, with a violet
face for the active mode and muted inactive icons. Rez-under-land-group is in
side settings by default and remains available in Edit and Create. Linked-prim
and face navigation have separate arrows.
The shared Floater supports a compact status row in its title; construction
uses independent lock, no-mod and ownership states. Material projection/options
are inline rather than collapsed. Materials list the Blinn-Phong maps in one
column of 56-pixel swatches. PBR, the first sub-tab, pairs the same swatches in
rows: an actual GPU material preview with the base colour, normal with emissive,
then metallic-roughness; "Save material as" sends the selected faces' material
to the inventory under `build::texture_copy::material_save_allowed`. The shared material preview cache
builds the effective asset plus face overrides on scene workers. Tint, surface,
lighting and per-channel UV controls follow below
through the same native edit transactions; rectangular tint swatches use the
shared color picker and preserve its live preview/accept/cancel behavior.
`build/material_preview.rs` follows FSPanelFace::onMatTabChange and
LLSelectMgr::hideGLTFMaterial/showGLTFMaterial: the visible Blinn-Phong section
sets a transient render override on selected modifiable PBR objects, including
all faces of selected linkset prims. `Object::visual_material` then resolves to
Blinn-Phong for scene records and picking. As requested for Aurora, the last
mode of each object survives deselection, leaving the section, folding and
closing the editor. `ObjectStore` tracks those UUIDs for the region visit;
`World::set_main_region` clears them on a real region change, and session reset
discards them on logout or disconnection. Cached/parked objects cannot resurrect
the choice. An unchanged inspector cannot reapply it after arrival. Asset IDs,
face overrides and local asset bindings stay authoritative; no material network
command is generated. Only changed objects are marked material-dirty; steady
frames neither scan the world nor rebuild records.
Construction uses the shared Floater's steady body sizing: content cannot widen
the chosen inspector, including during or after PBR numeric scrubbing. PBR rows
reserve the measured number field and its step buttons before truncating labels,
so enlarged fonts fit without feeding minimum-width growth back into the window.
The shared footer keeps its own bounded viewport so wider section content cannot
push its coordinate buttons outside the inspector.
`build::can_transform` applies effective simulator
Move / Modify flags to numeric controls and manipulators before any local echo,
with whole-selection validation and checks during dragging and release.
`build::family` follows `LLViewerObject::addThisAndNonJointChildren`: seated
avatars and their attachments are outside the editable linkset. Selection
bounds, highlights, packets and linked-root transform compensation share this
boundary. Object menus inspect each prim's direct avatar children separately
to keep attachment of occupied objects disabled.
Blinn-Phong UV controls remain available for empty normal/specular channels;
non-default map transforms remain in RenderMaterials even before assigning maps.
Floating-point spinners in `build/ui/common.rs` retain the active drag value
until release, so panels that submit only committed edits do not reset it each
frame. Drafts are used only while their original widget is dragging or releasing;
numeric transform previews still report their final commit on release.
Existing server values outside a spinner's editing range remain unchanged on
display (including megaprim sizes); only deliberate edits apply its bounds.
Typed float/integer build values commit on Enter or focus loss, with Escape
canceling the draft; text-only changes never submit unchanged object values.
The texture panel retains a submitted Blinn-Phong material until the simulator's
replacement material is loaded, keeping map controls and their input focus stable
between ObjectUpdate and RenderMaterials. Loaded replacements and explicit
material removal supersede the pending edit.
Float/integer build fields and color fields share themed increment/decrement
buttons; steps respect bounds and disabled permissions and commit once per click.
After confirmed simulator parent updates, whole-object selection and highlighting
resolve and deduplicate actual roots, preventing old roots from keeping their
root colors or duplicating outlines. Link requests report pending until all
parents agree; only then is the outgoing ObjectLink order retained, independent
of UDP arrival order. Existing linksets without a locally confirmed instruction
still require simulator-side link-number verification.
`build/ui/contents_selection.rs` owns the task list's Ctrl/Shift selection,
focus and Delete/F2 dispatch before global object shortcuts. Rename requests
focus once and commits on Enter, blur or leaving the panel, rechecking access
to the pinned object/item; Escape cancels. Filtering prunes hidden selections.
`build/ui/contents_keyboard_tests.rs` drives the native inspector with pointer
and key events, checking that task Delete never sends an object DeRez.
`ui/inventory/properties.rs` supplies the same properties floater and panel
for agent items and task items. `build/ui/item_properties.rs` pins the source
object/item and rechecks access before saving through UpdateTaskInventory;
task thumbnails remain unavailable because the task protocol has no thumbnail
field. `build/ui/contents_permissions.rs` provides the eleven bulk type
filters, three permission columns and Apply/Close. Its request job pins
the selected objects/options, fetches each inventory, skips failed, expired or
no-longer-modifiable sources, and continues if Close hides the floater. Close
never submits an operation and keeps the choices for reopening.
`build/ui/contents_tests.rs` exercises task saves and the bulk UI/request path.
`ui/color_picker.rs` composes the shared picker (RGB / LSL / Hex, HSL,
previews, palette of 32 slots and eyedropper); `ui/color_picker/model.rs`
keeps the conversions and serialised preferences, `demo.rs` the offline
gestures.
`build/ui/color.rs` captures the colours per object and face, applies the
previews and restores only the RGB on cancel. The intermediate sends are
grouped in `build/edits.rs` until release. `app/color_picker.rs` routes the
eyedropper to `Scene::color_at_ray`: candidates of the spatial index, real
triangles in parallel and tint of the face, with no GPU readback and no
effect of the lighting. It does not change the selection.
The picker keeps the identity of its calling window: placement against its
right edge, aligned at the top, or on the left if space is lacking,
recomputed at every move of the window or change of screen size. Its
measured size keeps the commands visible and moving it keeps its collapsed
state.
Moving the picker detaches it; on release, a proximity of 10 points to a
docked position on the left or on the right makes it follow again. The
chosen side stays stable as long as it fits on screen. The link to the
original colour stays present when the windows are independent. "Apply" is
checked by default, then the last choice is serialised with the saved
palette.
The swatches pass on their visible rectangle on every pass: a gradient cone
links them to the picker while it is moved separately, with no additional
interactive surface. A second click on the same swatch closes the
transaction; another swatch restores the previous one before opening.
`cursors.rs` keeps the Tabler eyedropper cursor in memory, with the tip as
the sampling point and the contrasted outline of the skin, like the cursors
of the HUDs, of the Alt camera and of the click actions.
`aurora-render/src/ui_glass.rs` produces a frosted background shared
by the visible windows: copy and two blur passes on the GPU, then
sampling within their rounded rectangles only. The resources are
reused as long as the size and the scale stay stable, then freed when
no surface needs them. The world around the windows stays sharp. A skin
with `panel_alpha = 255` keeps opaque windows without these passes.
Preferences › Accessibility › Disable glass (`panel_alpha` 255,
`aurora_render::set_ui_blur`) skips the passes and keeps surfaces opaque. A
GPU surface that does not allow the copy keeps the tinted frame; the markers
stay undrawn to preserve the indices of the blur of the modals.
What belongs to the world (name tags and name plates, floating texts,
destination beacon) passes in front of no element of the interface: it is
painted first, with `ui::hud::world_painter`, before the bars, and ends
with the `aurora_render::end_world_labels` marker
(`aurora-render/src/ui_world.rs`). The renderer draws what precedes the
marker onto the scene, then the worn HUDs, then the rest of the interface.
The name plates sample a blur of the scene alone, limited to the area they
cover; the windows and the bars, a blur of the scene with its labels and the
HUDs. A new world label is painted with `world_painter`, never on a layer of
its own.
The scene hides the name tags and floating texts behind it, as in Firestorm
(LLHUDNameTag::render and LLHUDText::render test the depth): before a label
is painted, `aurora_render::world_label_at` marks the point of the world it
stands at, and the renderer draws what `world_painter` painted with a
pipeline of its own instead of egui-wgpu's (`aurora-render/src/label_depth.rs`,
`shaders/labels.wgsl`: egui's vertices, textures and colours, each fragment
compared with the scene's depth at its pixel, the cut smoothed over the four
texels around it). A wall cuts the name of someone standing half behind it;
nothing is read back from the GPU. On frame generation's frame, which has no
depth of its own, what hides a label is looked for in the real frame's depth
half its own motion further (`stood` in the shader); where the generated
frame uncovers what this one's depth has behind something, what is beside it
tells whether the label is hidden (`uncovered`). What is painted without a mark (the
destination beacon) is never hidden. Its column is clipped in homogeneous
coordinates so its visible part remains when the summit is off screen
(`ui/minimap.rs`). The pin, direction arrow and location label return hit
rectangles tied to that destination; `app/click_pick.rs` consumes their
unmodified left press before requesting a world pick, after the UI and worn
HUDs. A name tag stands half a metre in front
of its anchor (`ui::hud::tag_point`), so that its avatar's head never cuts it,
and a click on it reaches the avatar only where the tag shows.

The display of item permissions is shared by the inventory, the contents
window of an object and the Contents tab of building in
`ui/inventory/permissions.rs`: compact C·M·T indicators, granted rights in
green and refused rights in red and struck through, colours taken from the
theme's palette, detail of the current owner and of the next owner on hover;
inventory links take the rights of their original.

Flexible prims have their own simulation (`aurora-prim/src/flexible.rs`,
port of `LLVolumeImplFlexible`) and a single geometry per object. The physics
accumulates real time in double precision and advances in fixed steps
of 1/60 s, like Firestorm's `SEC_PER_FLEXI_FRAME` clock, with at most
0.2 s of catch-up per frame. The placement of the parent is interpolated at
each step. The rendering interpolates the last two physical states (one step
of delay), with lengths preserved and the base anchored to the current
placement of the parent; this interpolation never goes back into the
simulation.
The scene (`scene/flexible.rs`) computes in parallel the forces, the deformed
path, the normals, the bounds and the selection triangles; it rewrites
only the vertices in their existing GPU allocations. The wind of each
region is received through `LayerData` (two DCT patches), interpolated like
`LLWind`. With enhanced water's waves, the sections under the water take the
water's motion and buoyancy instead (`FlexiWater`, `WaterDrive`: the sea's
flow sampled once a frame where the prim is anchored, faded by each
section's depth).
Flexible prims are in the set of active objects, even without network
movement; origin changes shift their simulation with the world.
Selected flexibles use the same deformed GPU geometry for their wireframe
or outline as for the prim itself. The move and rotate tools
use their negative Z anchor; the box and the size handles keep the straight
dimensions, like `LLManipScale`. Changing the size or the softness remaps
the existing chain instead of resetting it straight.

Linden trees and grass (`LL_PCODE_LEGACY_TREE`, `LL_PCODE_LEGACY_GRASS`)
get their geometry from `aurora-prim` (`tree.rs`, `grass.rs`, ports of
`LLVOTree` and `LLVOGrass`) and are drawn like the other objects
(`scene/plants.rs`): a tree's mesh depends only on its species and detail
level and is shared by every tree of it, built by a background task and
placed with a uniform scale; a grass tuft has its own small mesh, built at
once from the terrain heights under its blades and rewritten in place when
terrain patches arrive for its region (`Region::terrain_revision`). Both
take their species texture whatever their texture entry says, alpha-tested
at 0.5, so they cast shadows and are picked through their cut-out. A
tree's detail level follows `scene/tree_detail.rs` (RenderTreeLODFactor,
LLVOTree::idleUpdate) instead of the volumes' rule, with its own slack for
the LOD watch; at a factor of 0 neither trees nor grass are drawn.

`World::group_for_rez` shares the agent-parcel membership / active-group
fallback rule between inventory rezzing, the Create tool, `rezplat`, Ctrl+D
and Create > Copy selection, including Shift-drag duplication in the move
manipulator.
The demo simulator retains the group supplied by each creation request for
its property replies.
`RezScript` (new/dropped scripts and bridge installation) and `DeRezObject`
(Delete, Take and Take Copy, including separate items) instead send the
current active group directly, independent of the parcel rez preference.
The script inventory item keeps its own permission group unchanged.

Rezzing from the inventory goes through `ui/inventory.rs` (payload and release before the end of the egui pass), `app/inventory_drag.rs` (rules, group, preparation of the commands and local consumption of the non-copyable items), `Scene::hud_drop_pick` (our own HUDs first: the prim seen under the pointer, which takes contents and never a rez), `Scene::inventory_surface` (triangles among the candidates of the index, terrain, without a GPU wait) and `aurora-net/src/inventory/rez.rs` (reliable `RezObject` message in the targeted region). Transparent pixels are tested with a mask of one bit per 2×2 block, prepared by the decoding tasks; invisible and rigged surfaces are discarded. The cursor keeps the result for 100 ms at most when the ray does not move; the release always recomputes the surface. Over an object, what goes into its contents (Ctrl for an object, without it for the other items, and a selection or a folder of several entries) is decided by `build/contents_drop.rs`, all the entries accepted or none, and sent with `UpdateTaskInventory` / `RezScript`; the Contents tab uses the same rules. The demo uses a synthetic cube as the reply to the rez. `app/contents_drop_demo.rs` drives `AURORA_DEMO_CONTENTS_DROP`.

Giving goes through the same reading: inventory carried over another resident, or over what they wear, opens the Share confirmation of `ui/inventory/dialogs.rs` for every entry carried, textures and materials included (`App::avatar_give_input`, the nearest surface of `Scene::inventory_surface` deciding; the texture library's surface drop yields while `InventoryDrag::giving` is set), and `Scene::mark_give_target` outlines their avatar and attachments with the photo subjects' pass. A private conversation and another resident's profile window take the drop too (`ui::inventory::drag::give_target` / `give_target_on`); `ui/give_drop.rs` fades their content behind "Drop here to give to <name>" from the start of the drag. `app/give_demo.rs` drives `AURORA_DEMO_GIVE`. `world/inventory/outgoing.rs` tracks outgoing offers in the current inventory session. It checks no-copy originals by UUID after an ambiguous transport result. An in-flight or removed original keeps its source folder out of the disk snapshot so the next login reloads it, even at an unchanged version.

For transfers out of object contents, `ui/inventory/task_drop.rs` keeps the
hovered row's acceptance ahead of its enclosing inventory surface for the
current egui pass. `app/inventory_drag.rs` reads that feedback after all
windows, before released cargo is cleared. `cursors.rs` caches native Tabler
copy / move badges, since Windows substitutes its ordinary arrow for the
system Copy cursor; release and Escape restore ordinary widget feedback.
`cursors::Shown` hands a cursor picture to the window once, when it changes:
egui-winit would send it again at every frame, which stalls a Wayland desktop
for as long as the picture is up. egui-winit keeps the system cursors.

1. **Network → world.** `aurora-net` decodes the messages on its runtime and
   sends them as `NetEvent`; `World::apply` updates the state (objects,
   avatars, animations, chat…).
2. **Input → agent.** The keys become control flags; `AgentState` and the
   camera advance; the `AgentUpdate` is sent.
3. **World → scene.** The poses of the avatars are computed (motion
   controller in the manner of `LLMotionController`), then the drags of the
   building tools apply their local transform, after the replies of the
   simulator and before `Scene::sync`. This way, the displayed object and its
   handles follow the same size every frame, without going back to an old
   network echo.
   When the focus belongs to the selection being edited, the camera is
   computed after this drag, before the render matrices and the culling.
   The "Follow object while editing" toggle is off by default:
   focus point and framing stay fixed at the centre of the screen; during
   a move at the edge, `build/edge_pan.rs` slides the camera
   progressively along the axis or in the plane of the handle. The inverse
   projection takes the perspective into account; the camera advances
   before the move solver, which applies the same translation to the object
   in the current frame. Their distance therefore does not drift while the
   cursor is held at the edge (no effect on HUDs).
   When on, the toggle follows the local transform. The projection of the
   cursor is then kept at the start of the drag
   so that the camera movement does not change the object without input.
   `Scene::sync` updates the
   geometry, the textures and the GPU records of what has changed or
   moves (sets maintained by events, placement computed in parallel).
   Moves and avatars are applied every frame; the full syncs (new object,
   linked geometry, rebuilt faces) and the freeing of the removed objects
   fit within a time budget: the rest waits a few frames, the closest to
   the camera first.
4. **Scene → GPU.** The sync keeps up to date on the GPU a face table
   (one entry per draw record, with its pass) and an object table
   (bounding sphere, flags, state of the avatars). `build_lists` prepares
   on the CPU only what the GPU does not do: terrain, water, transparent
   faces sorted back to front, glow, impostors, selection and debug lists
   (only the objects that have some are walked). `aurora-render` runs the
   culling in compute (main view, shadow cascades, reflections, probe;
   two-phase Hi-Z occlusion), then encodes the passes (shadows, prepass,
   scene, water, reflections, post-processing) with indirect draws whose
   count is written by the GPU. Without `MULTI_DRAW_INDIRECT_COUNT` (or with
   `AURORA_CPU_CULL=1`), `build_lists` prepares all the lists on the CPU as
   before. The scene pass always starts from a depth that is already
   written, so as to compute the colour only of what is seen: that of the
   single-sample prepass without MSAA; with MSAA, that of a second prepass
   in its own multisampled depth (terrain and opaque faces, the very draws
   of the scene pass; the alpha-masked faces, whose edge then comes from
   `alpha to coverage`, are not in it). The
   vertices of the objects and of the terrain are computed relative to the
   camera (the objects and the terrain like the depth prepasses, operation
   for operation: the scene pass tests them against that depth, and a
   difference of one rounding would show the sky through the ground): the
   vertex shader subtracts its position from the translation of the model
   (the records stay in region coordinates), and the view matrix of the
   main camera reduces to its rotation (`eye_view_proj` in `renderer.rs`);
   at altitude, single precision is not enough in region coordinates. The
   main thread stops at the closing of the frame (`Renderer::render`): the
   rest of this step is done by the render thread from the frame packet,
   while the next frame begins (see "Threads and data ownership").
5. **Interface.** egui composes the windows on the main thread; its
   shapes leave as they are in the frame packet, and the render thread
   cuts them into triangles (`aurora-render/src/ui_frame.rs`) then draws
   them over the scene. The name tags of the avatars, the floating texts
   and the dots of the maps read the `ObjectStore`'s lists of avatars and of
   objects with text (`world/objects.rs`), kept up to date by the changes:
   no window walks all the objects every frame. A large mesh that is the
   same from one frame to the next (the objects of a mini-map) does not go
   through egui's triangles at all: it is handed over once
   (`aurora_render::ui_kept::Kept`), the frame carries where it goes
   (`ui_kept::paint`, a 2D placement), and the renderer draws it from
   buffers of its own inside egui-wgpu's pass, in its turn among the other
   shapes, with a pipeline that gives egui-wgpu's colours
   (`aurora-render/src/ui_kept.rs`, `shaders/ui_kept.wgsl`). The frames
   drawn without the renderer's passes, and a video memory that refuses the
   buffers, get the same mesh placed on the CPU (`ui_kept::flatten`).

The other passes of the frame follow the same rule. The particle systems
and the attached sounds brought by object updates are picked up by two
streams of the `ObjectStore` (`take_particle_changes`,
`take_sound_changes`); the mirrors are listed by the sync like the lights;
the orientation of the bodies and the loading of the avatars read the list
of avatars.

Heavy processing (image decoding, mesh building, sounds) goes through
background tasks (`scene/jobs.rs`, rayon, behind the frame's threads) to keep the
frame smooth. What they produce for the GPU (mip chains, vertices and
indices), they write themselves into the staging memory of the renderer
(`aurora-render/src/upload.rs`): the main thread only records the copies,
those that show the most for their size first (`scene/texture_turn.rs`),
within a budget of about 1 ms per frame, or of the time that it would sleep
when many objects wait (`scene/textures.rs`, `Scene::process_results`,
`scene/arrival_share.rs`). Upkeep is done through
queues, with no periodic pass over all the textures (eviction of a few
unused textures per frame, downloaded data to be written noted on arrival),
and the memory the main thread gives back (decoded levels, J2C data, picking
triangles) is freed by a separate thread (`Jobs::discard`): while the tasks
allocate on all the cores, freeing it in place cost several milliseconds.

The Rust reader in `aurora-mesh/src/inflate.rs` can stop after a
64-byte probe for the face count. Geometry, skin and collision readers
require a complete zlib stream with a valid checksum and at most 32 MiB
per section. Back references stay within the declared history and the
bytes written for the current section. A reduced window uses the
distance checks of the symbol chain for both fixed and dynamic codes.
The full-window decoder can start at several positions in a large block,
join their token streams in input order and copy matches using the
already produced bytes. Tables and temporary buffers belong to the
worker. Runtime instruction checks select the appropriate kernels.

Up to four expanded levels can be shared by byte range within the same
live reply. A weak reference identifies the source. The two pools
retain at most 10 MiB for levels and 2 MiB for skins. Only verified
output is shared. Decoding and parsing happen outside the pool locks.

The mesh LLSD reader validates the complete document as it selects
fields. A small original level (at most 64 KiB compressed and 1.5 KiB
expanded, or 128 KiB when no tangents are kept) can feed faces directly to
the worker in material order.
Each face reuses the temporary attribute and base vertex arrays. A
failed section publishes no geometry. If the expanded level is too
large, the same bytes supply all its faces without a second inflation.
Multiple variants can share the original decoded level. Simplification
and selection retain their original error limits and work priorities.

On a complete first download, a worker with spare pool capacity can
send the header and skin to the scene and continue with the requested
original high level. A complete disk hit can use the same path when
the only requested level is the original high and the current view
requires it for both worn and static meshes. Other views still check
for a cached lighter version before choosing a level. Both messages
use the same channel, with metadata first.
The scene accepts the build ticket only for a current request and the
same GPU device generation. A cancelled request or a lost device cannot
install an obsolete staged buffer. Partial downloads and later levels
go through the normal update queue. This changes neither the upload
budget nor the priorities of optional reductions.

A mesh can use its prefix immediately. When the prefix alone cannot
supply any wanted level, `scene/meshes.rs` allows 650 ms to combine its
disk write with the next block. Up to four background writers handle
raw mesh files separately from decodes. They reserve up to 48 MiB for
at most 64 queued and running snapshots. A larger asset can run alone.
On saturation the streamer queues one ID per mesh, so later blocks
join the next snapshot. A fixed array of locks protects each file
across the read, merge and atomic replacement. If the writer pool
cannot start, at most one save uses the existing pool.

Generated levels still use a single worker created on demand by
`Jobs::save_mesh` and a separate 48 MiB budget. Only these derived
files can spill over to the shared pool during a burst. They never
take the raw mesh lock. Shutdown drains both paths and feeds deferred
raw saves within the existing deadline.

For dense static and rigged assets with several material faces, `mesh_job_faces`
prepares positions and bounds in original order. It estimates spare
capacity from the background pool's in-flight count. Helpers can finish
independent faces, including MikkTSpace, welding and skin weights. The
owner drains the queue itself and collects the results by face number.
It waits only for work already claimed. This avoids a nested Rayon join
running another asset task on the same stack. Per-mesh limits bound the
extra temporary storage. The direct path also serves the demo and physics.

The scene can only draw a mesh once all of its material faces are ready.
For at least two nonempty faces that fit together in a quarter of the
staging memory (2 MiB when it is made of chunks),
`StagedMesh::together` in `aurora-render/src/upload.rs` reserves one
region. One worker writes the vertex, skin and index streams in material
order. Each face owns a separate aligned slice of that region and can
release it independently. This keeps one face from holding memory
while another waits for its own. Larger meshes use the individual
face path. The pool capacity, copy budget, draw order, material slots
and picking indices are unchanged.

On pools with up to four workers, `scene/meshes.rs` can transfer the
last part of a decoded level to one lazy background worker in
`scene/jobs.rs`. A face with complete attributes and at least 65,536
corners can keep a worker busy in the tangent generator for seconds.
The decision reads lengths and capacities only. At most four levels,
including the running one, can hold 8 MiB each of decoded vectors on
this path. Saturation, larger buffers or an unavailable worker keep the
usual path. Both paths use the same generator, cache and geometry result.

`aurora-mesh` expands little-endian positions, normals, texture
coordinates and weights. Missing words decode as zero. Each level
prepares its bind transform and joint map once. Workers reduce bounds
in material order, then pack the final vertices and skin records in
the order of the splits. The scalar and vector implementations share
the rounding rules of `Vertex::new` and the same tangent cache keys.

`aurora_assets::adaptive_triangle_order` keeps 16-bit vertex indices for
faces of any size. `mesh/order16.rs` verifies complete runs of
strips and disjoint triangle pairs before skipping a sort. The Rust
sorter in `aurora-mesh/src/order.rs` records the exact source triangle
during emission when the cache needs a permutation. It handles duplicate
triples without a second search. It gives the order of Meshoptimizer to
the last tie, which transparent surfaces need, and the library is no
longer called for a received mesh. A face whose vertices are shared by
thousands of triangles each, far past any met on the grid, keeps the
order of its asset: sorting it takes a time that grows with their square.

`aurora-mesh/src/tangents.rs` evaluates compatible tangent frames in
batches and resolves uncertain rounding and orientation with the scalar
rules. Mirrored islands, shared endpoints and unusual fans may require
the full corner ordering. Exhausting the fast solver's work budget
continues with `scene/tangents/frames.rs`, the general solver for
indexed triangles. It groups identical shading inputs without merging
skin weights. An ordered spill handles crowded hash buckets. The
`frames/edges.rs` module pairs directed edges, resolves non-manifold
ties and preserves the original corner order within each fan. Regular
panels and ribbons use implicit adjacency in `frames/grid.rs`. A regular
panel with distinct UV coordinates can use either diagonal in each
cell. The vectorized angle loop still requires uniform diagonals.
`frames/packed.rs` evaluates four angles at once. It uses double precision
for the angle weights and scalar evaluation near rounding boundaries.
The x86-64 build detects AVX at runtime. The portable code has the same
input and output. A face that needs more than 65,536 vertices after
splitting keeps the original indices and one tangent per vertex. So does
a face that asks the general solver for too many comparisons of corners,
whose number grows with the square of those that meet at a point.
The tangent cache stores this layout as one byte per source vertex.
Replays set the packed directions on the current vertices and use the
mesh's original skinning sources.
`scene/tangents/reference.rs` and `parity.rs` compare the final bytes,
indices and skinning sources against MikkTSpace in tests only.

`scene/tangent_cache.rs` keeps the tangents of each level of 256 triangles
or more, the vertices that they split at seams and the draw order of the
triangles, in one record of the pack of the meshes (`mesh_pack.rs`).
Positions, UVs and skin weights always come from the current job. The name
of a record is 128 bits of all that it was made from
(`scene/tangent_cache/face_key.rs`): the decoded faces, with the actual
normals of a restored level, the bind shape, the number of the format, the
sort of the triangles (`AURORA_MESH_ORDER`), and a secret of the installation
(`Key::seed`, in `sealed.rs`). The same geometry is kept once, whatever asset
or level it is in, and the first calculation of a generated level can also
serve a later visit, since the level cache restores the exact normals. The
key takes 4 ns a triangle on a processor without instructions for SHA-256,
which took more time there than the tangents themselves.
`scene/tangent_cache/prepared.rs` writes the part of a face: the tangent of
each welded vertex, the source vertices that do not follow one another, the
permutation of whole triangles as deltas, and the corner indices at seams,
some 3 bytes a triangle in all. A replay checks each length and each
index, and restores the draw order without sorting again. The small faces of
a level are in its record too: they are the ones that a calculation serves
the worst. A level whose record is missing, damaged, or of no use is made on
the worker, and what comes of it is kept again. Two workers that miss the
same level at once both make it, and the pack takes the first record. The
pack has it in memory until its own thread writes it: no worker waits for
that, and nothing else holds it. Without a pack, the last 2 MiB of records
stay in memory for the session.
All of this runs on workers. Picking takes the original index vector
after staging when possible. A deferred upload or a GPU renumbering
still needs a separate vector. A late failure cannot evict live geometry.

In repair-only mode, during the two-second wait, `LodHold` can start
up to four requested static levels after 250 ms idle. The blocks must
already be in memory and the last completed frame must have used the
current renderer settings. At least half the pool stays free and a single
worker runs no early batch. `MeshEntry::early` keeps the uploaded level
available for display until its replacement arrives.

When workers build several high variants of one mesh in the same batch,
overlapping jobs share the decoded source through a weak reference.
This also applies to rigged meshes. The source joint indices and weights
are read-only, and the jobs can reuse the size of the mesh as worn.
Each variant keeps its own error budget and produces its own geometry
before the bind transform. Queued jobs do not keep the source alive.

Each texture in use holds a slot of the renderer's table (262,144 of them,
`aurora-render/src/textures.rs`); one that found it full is drawn white
until a slot frees up, then gets it and loads again, and the objects that
draw it are built again (`TextureStreamer::give_slots`,
`Scene::rebuild_reslotted`; #2822). Until its first pixels are there, a slot
shows what stands in for the texture as its faces read it
(`aurora_render::textures::ReadAs`): the loading grey for a colour, a flat
relief for a normal map, a rough surface without metal nor shade for a
metallic-roughness map, no shine for a specular map, no glow for an emissive
one. The reference viewers bind their grey default image for all of them
(`LLFetchedGLTFMaterial::bind`, indra/newview/llfetchedgltfmaterial.cpp),
which tilts the relief, shines and glows until the map is there. A texture
that two faces read differently is a colour. One that will never come shows
the missing grey, as in the reference viewers, but for a relief, which stays
flat. The built-in transparent texture, the
invisible bake and the water-exclusion ramp are never downloaded;
`TextureStreamer::has_alpha_channel` still reports an alpha channel for
them, so the build tools offer Alpha mode (Alpha blending by default) the
way `LLPanelFace` does for the preloaded `transparent.j2c` and alpha ramp;
the invisible bake, a downloaded asset in the Legacy Viewer, is drawn here
with the transparent slot and reports its alpha (#2826).

Alpha coverage restoration (`aurora-render/src/textures.rs`) only increases
the box-filtered mip alpha. A texture may be shared by faces with different
cutoffs; reducing its alpha to match coverage at 0.5 erased HUD panels cut
at 200/255. Fuller mips keep their plain alpha, while foliage still receives
the coverage boost.

## Threads and data ownership

A frame costs the longer of the two threads, not their sum: the main thread
simulates and prepares frame N+1 while the render thread draws frame N.
`AURORA_RENDER_THREAD=0` runs the same packet on the main thread
(comparison, debugging).

| Thread | What it owns |
|---|---|
| **Main** (winit loop, `App::frame`) | The world, the scene, the egui interface (up to the shapes to draw, not tessellated), the window. In `aurora-render`, the `Renderer` (`main_thread.rs`): *what* to draw — draw records and face table (`RecordStore`), object table of the culling (`CullTables`), allocators of the geometry arena, pages, slots and positions of the textures (`TextureTable`), bone palettes and skin bindings, staging memory and staging copies (`UploadQueue`), settings and window size. It creates GPU resources (creation has no order) but **never writes into the GPU queue and submits nothing** |
| **Render** (`aurora-render`, `render_thread.rs`) | The `Backend` (`renderer.rs`): *how* to draw — surface and swapchain, pipelines, render targets, uniforms of the frame, tessellation of egui's shapes (`ui_frame.rs`) and egui renderer, compute culling and its tiles, occlusion, probes, impostor atlas, readbacks (depth under the cursor, culling counters, GPU timers, screenshots). **Sole user of the queue** (`write_*`, `submit`, `present`); two helper threads finish the encoders in parallel (`helpers.rs`). The main thread never waits for it without a bound: past `STALL_AFTER` (2 s) a frame is not built until it is free (`Renderer::stalled_for`; the notice counts the time outside setup, `stalled_outside_setup`), and closing leaves it behind after 3 s |
| Frame helpers (global rayon pool, `aurora-worker-<i>`) | Nothing: they lend a hand to the main thread in its parallel loops (`frame_par.rs`), on the data it lends them for the duration of the loop. The main thread does its share without waiting for them: a helper woken too late does not delay the frame |
| Window hold (`window-hold`, `window_hold.rs`, Windows) | Nothing: asleep except while Windows holds the window, when it asks the main thread for the next frame, one at a time (it waits for each to be drawn) and does the wait of the frame limiter in its place |
| The sea's maps (`sea spectrum`, `sea cascade-<i>`, `aurora-render/src/water_fft.rs`) | The wind's chop of the next frame, with its foam, which that frame waits for. They stay from one frame to the next, at the priority of the frame's threads (`frame_priority.rs`): a thread starts at normal priority, and each frame would wait for a new one behind the background tasks |
| Background tasks (`scene/jobs.rs`, behind the frame's threads) | Decoding, mesh building; they write into the mapped staging memory, never into the queue |
| Texture pack (`aurora-texcache`, `aurora-texture-pack/src/writer.rs`) and mesh pack (`aurora-meshpack`, the same code) | Writes the records that the background tasks hand to it, many in one write, and makes room when the pack is over its budget: the tasks never wait for the disk. Queue bounded to 256 MB on a PC with 16 GB of memory or more, else to 128 MB (64 MB for the meshes); beyond that, the record is not written: the texture will be decoded from its file again, the mesh goes to a file |
| Frees (`aurora-trash`: `Jobs::discard`) and texture pages (`aurora-pages`, `textures.rs`) | Free, off the main thread, the memory and the texture pages that nothing uses any more. A page is handed to `aurora-pages` only after the rebuild of the texture group that contained it; since the handles are counted, a frame still in progress on the render thread (its packet holds the old group) keeps it alive until its end, and these threads never touch the queue. `aurora-pages` also creates the pages of the streaming textures (a page that asks for a new block of video memory waits for the driver for 1 ms or more): the main thread requests the page of a size as soon as it knows of uploads that will take a layer of it, and the next one as soon as more of them wait than there are layers left (`TextureTable::expect_pages`, then `TextureTable::prepare_page` at the turn of each). A picture written where its texture has a layer of that size already needs none; an upload whose page is not there yet waits a frame or two. The first page of a size is 2 MB, 256 KB on a card with less than 4 GB (`TextureTable::start_small`): some fifty sizes share its memory, and most have few textures |
| Conversation history (`aurora-chatlog`, `world/chat_log/store.rs`; `aurora-transcript`, `chat_log/transcript.rs`) | `aurora-chatlog` places the account's folder at login and on a folder change, checks a folder picked in the preferences and finds a transcript to open outside (each answered on a later frame, an older answer dropped by epoch), resolves shared append targets (cached per epoch), writes the lines of the conversations into their files, reads back the history of a group chat, a conference or the nearby chat when it opens, and runs the Chat Service's storage jobs and the stitched reads of 1:1 conversations (`ChatLog::run_job`): no reading or writing of these files, nor listing of their folders, on the main thread, which drops tasks into a bounded queue and receives the answers. `aurora-transcript` (one per open History window) resolves candidate files from a `HistorySource`, indexes a single file or merges/deduplicates split files stream-wise, and serves pages and search on demand |
| User files (`aurora-save`, `saves.rs`) | One thread per file with saves waiting (settings, layout, inventory cache, account list, session marker…), ended once they are written: the main thread hands the write and goes on, never waiting for a flush or a file another program holds. The exit waits for them, 5 s at most, and a read of a file at login waits for its saves still under way |
| File watches (`aurora-skin`, `aurora-toolbars`, `file_watch.rs`) | Nothing: they read the dates of the skin's files and of `interfaces.json`, which waits for the disk. The main thread asks each for a look every second or two, one at a time, and picks the answer up on a later frame; it reads the files itself only when one changed |
| Network (`aurora-net`, tokio runtime) | Circuits, capabilities, downloads |

What passes from one thread to the other:

- **Object export** (`app/object_export.rs`). A missing preview can first
  request the texture through normal streaming. A worker reads who uploaded
  it: in the whole file if that is in memory, else in its record
  (`Kept::by`), else in what there is of its file. The record alone refuses
  what is not ours, for the window and for Save, and lets the window list
  what is; it lets nothing be saved. When an uploader check needs a whole
  original that is still missing, as Save does for each upload of ours that
  has only its record left, `ExportOriginals` requests it through the bulk
  queue. Up to three transfers can be outstanding, including cancellations
  awaiting a result. A cancelled transfer finishes its current attempt without
  retrying. Direct downloads never update the displayed texture.
  The menu records each prim's UUID and local key. Save checks the uploader
  again after the dialog, in the file itself, and captures volume parameters
  with the face entries.
  Verification waits up to 30 seconds for originals and eligible mesh headers.
  Already delivered originals and running checks get up to 15 more seconds.
  Up to three verification workers read originals of at most 32 MiB each.
  The verified originals and decoded sculpt pixels share 128 MiB of retained
  buffers per export (`build/export/storage.rs`). Workers spill any excess
  to one private temporary file, with a separate key per record and a 2 GiB
  file limit. A failed append rolls back or disables further appends. The last
  handle releases the file. Workers use the snapshots even if the cache changes.
  A failed shape is skipped individually. The model writer waits off the frame
  thread for texture results and references only files saved by this export.
  Only textures used by final materials are written. Images and OBJ material
  files get fresh names on collision and never replace earlier files.
  The completion notice counts omitted prims and textures offered by the window.
- **Write log** (`writes.rs`). `Queue::write_*` takes effect at the next
  `submit`, whichever thread calls it: a write made directly by the main
  thread for frame N+1 would leave with frame N still in progress.
  Everything the stores of the scene want to write (modified ranges of the
  CPU mirrors, geometry, texels, copies to submit in the middle of a frame
  such as the growth of an arena) is therefore recorded, in order, in the
  log of the frame under construction; the render thread replays the log of
  frame N just before encoding frame N. A frame is always drawn with the
  data of a single frame, whole, and the uploads keep their order relative
  to the draws. When a worker cannot stage a streamed RGBA texture,
  the log takes ownership of its large mip levels after placement. The
  viewer keeps the smaller levels for previews and foliage detection,
  including levels up to 1024 pixels for the outfit portrait. Both moved
  and copied levels count against the same frame budget. When the record
  of a texture has already ruled out BC7, a lone worker tries staging once and
  hands the RGBA chain to the frame if staging is busy. This keeps other
  reads and decodes moving. Multiple workers keep the bounded wait to
  limit the number of full chains awaiting upload. Where the staging
  memory is made of chunks (`chunk_pool.rs`), on discrete GPUs with
  a small mappable window, its 64 MiB are 32 and 28 MiB
  buffers for full chains and two 2 MiB buffers for smaller requests.
  It fills the largest available buffer first and returns remapped
  buffers in size order. A single region above 28 MiB needs the 32 MiB
  buffer. Other GPUs have uniform chunks. The replay
  copies the bytes of the buffer writes into one
  staging buffer kept mapped and submits one GPU copy per run of writes
  before the frame (`write_staging.rs`), instead of a `Queue::write_buffer`
  per write, which makes a staging buffer of its own each time. Texture
  writes go the same way, rows padded to the copy's 256 bytes, beside the
  buffer writes or in staging buffers made through `gpu_alloc::try_buffer`:
  wgpu-core loses the device when the staging buffer of a
  `Queue::write_texture` is refused, while a refused buffer of ours is cut
  in pieces of fewer rows, down to 64 KB; still refused, that write (with
  the levels of its texture staged before it in the frame) and the
  frame's texture writes after it are not made, and their slots go back to
  the viewer (`FrameResult::lost_textures`, `Renderer::take_lost_textures`),
  whose owners send those textures again (`app/lost_textures.rs`). Nothing
  waits in the renderer: what is sent again is the owner's current texture,
  at its current place. Where little video memory is mappable (under 1 GB,
  a card without Resizable BAR: the staging buffers sit in that window,
  `vram::mappable_mb`), a frame's texture writes grow a staging buffer to
  8 MB at most and 8 MB of spare buffers are kept, against 32 MB of each
  elsewhere.
- **Frame packet** (`packet.rs`), one per frame, self-contained: the log,
  the encoder of the staging copies and what of the staging memory is free
  again after its submission, the handles of the scene's buffers as they are
  for this frame (the main thread can replace them afterwards), camera and
  environment (`FrameParams`), CPU draw lists (`DrawLists`, copied) and view
  of the GPU culling, egui shapes still to tessellate and changes to its
  textures (`ui_frame.rs`), window size / vsync / settings to apply,
  readback requests (hovered pixel, clicked pixels, screenshot).
- **Rendezvous handoff** (`render_thread::handoff`): the render thread holds at most one
  packet, none waits behind. If the rendering is late, the main thread
  waits (back-pressure) instead of piling up frames; each side measures its
  wait (`wait_render`, `rt_idle` of the profile).
- **Frame pacing** (`pacing.rs`): back-pressure keeps the rate, but the
  input of a frame that waits for the render thread and the swapchain is
  stale by the time it is drawn. Once frame N is handed over, the main
  thread waits for the news that the GPU has finished frame N−1
  (`Renderer::wait_for_gpu`, at most 100 ms), at the place of the frame
  limiter and before the next input: at most one frame waits for the GPU.
  The news (`GpuFrames`) comes from the render thread, which waits on the
  device itself after presenting N: a device wait on the main thread holds
  the device's locks and stalls the render thread's `submit` and `present`.
  Both waits run only while the GPU alone sets the pace, its time over the
  main and render threads' together (`pacing::Gate`, fed by each frame
  result): otherwise the stages overlap as without pacing, which the wait
  would cost up to a third of the frame rate (#1711). The gate turns only
  on a change that lasts half a second. Once it turns on, until a wait
  ends on the news, both waits stop when the frame's input is the frames'
  pace while it was off (`Gate::unpaced_period`, the GPU's or vsync's)
  and a quarter old (`Gate::period_cap`, `GpuFrames::bound`): the
  frames queued meanwhile drain over several frames instead of in one
  long wait.
  `pace`, `input` of the profile; `AURORA_FRAME_PACING=0`.
- **GPU times of the frames** (`gpu_times.rs`): they come back a frame or
  more later, none for one frame and two for the next. The pacing and the
  windows read the newest frame's (`RenderStats::gpu_ms`, the same until a
  newer one comes); the averages read `RenderStats::gpu_new`, where each
  frame measured is counted once and those without a time are told apart.
- **GPU time outside the passes** (`gpu_outside.rs`, `AURORA_PROFILE`): the
  frame's timestamps cover its passes only. While profiling, two more,
  first and last of each frame's commands, time the streamed copies before
  the passes, the interface after them and the gap between two frames;
  the main thread counts what each frame asks of video memory besides its
  passes (`MemoryWork`: staged copies, pages in and out, buffers grown) and
  names it when a `pace` wait is far longer than the GPU's frames
  (`gpu wait:` lines).
- **Frame result**, returned at the next handoff: statistics of the
  rendering, reply to the hover (kept with the camera of the frame that
  requested it), replies to the clicks, culling counters, screenshot,
  buffers of the packet to reuse.

Only one thing waits for the render thread: the frame that carries a
screenshot (same frame captured as before, read just after). A photo is
such a frame (`Capture::Snapshot`): the render thread gives its targets the
photo's size for that frame alone, draws into an offscreen texture that is
not presented, reads it back and restores the window's targets
(`Backend::begin_snapshot` / `end_snapshot`). Beyond the card's largest
texture or the memory budget, the photo is drawn in tiles, each with an
off-centre projection, and stitched on the main thread. The depth under
a click no longer waits for it (`Renderer::request_pick`): the request
leaves in the packet of the next frame, the render thread copies the texel
before encoding that frame — the depth and the camera are still those of the
frame on which the click was made — in commands submitted separately, and
the reply comes back with a frame result, one to three frames later (the
result of a frame the render thread has already finished is taken without
waiting for the next handoff)
(`aurora-render/src/pick.rs`, `aurora-viewer/src/app/click_pick.rs`).
Input replay preserves its position before later `UiTurn` barriers: queued
events and resolved picks ignore those later barriers while their handlers
run, but a new GPU depth request still stops the queue. Outside replay,
new arrivals continue to wait for the interface pass.
The same click also asks what is drawn under its pixel
(`Renderer::request_drawn`, `aurora-render/src/drawn_pick.rs`): the frame
that carries the request redraws the faces of the view through a camera
tightened on this pixel and its neighbours, with the vertex shader of the
scene, into a target of 2 × 2 texels (draw record, depth, surface
coordinates): opaque and masked faces, then the transparent faces in front
of them. The camera (Alt-click, Object view and Focus) uses the same posed
geometry with a visible-texture alpha test; touch/build keeps invisible
Blend surfaces. Red/blue transparency overlays contribute their actual draw
lists to the second pass with full, two-sided triangles and no alpha test,
including hidden faces and only the rigged faces enabled for display.
Camera focus therefore stops on the highlighted surface while opaque depth
still occludes it (`LLViewerWindow::pickAsync` / `pickImmediate`).
An ordinary world press or camera press outside Build can look through
Ignore Object volumes. The scene tracks their draw owners and checks their
bounds at the press. For a possible hit, the same narrow pass runs before
Hi-Z removes hidden draws and skips flagged volumes, preserving posed
surfaces, terrain and empty sky behind them. Its opaque hit also supplies
depth for the press, so this path skips the main view's depth readback.
CPU searches never intersect the unposed rest geometry of
GPU-posed meshes. Nothing is drawn or allocated per frame outside a click.
Name-tag hit planes and their rectangles are captured with the press and
tested against that frame's displayed depth, matching the label shader;
invisible touch geometry cannot steal the name plate's action.
`app/world_click_demo.rs` exercises these paths and other residents' scripted
attachments through actual queued presses/releases (`AURORA_DEMO_WORLD_CLICKS`).
The old read, which waited for the frame in progress then for everything the
GPU had queued (`Renderer::pick_world`), is now only used for comparison
(`AURORA_CLICK_PICK=wait` or `check`). If the render thread disappears
(panic), every wait ends, the pending clicks receive an empty reply and the
viewer closes cleanly.

The interest list (`app/interest_list.rs`, LLAgent::changeInterestListMode) normally follows the camera. The 360° photo and Area Search share one request for everything around. For the first 30 s of Area Search a frame applies fewer network messages, unless they wait.

Once a second, `app/worn_complete.rs` compares nearby avatars on every side with their simulator lists. Missing attachments can temporarily widen the interest list of the affected regions (`NetCommand::SetInterestListRegions`, with the same eased frames). "Reload avatar" makes the same request. In the logs of crowded places (the simulator's own rules are not public), each change of mode makes a region send everything again from where the camera is, the nearest avatars first, and in a crowd it stops before the farthest. Automatic requests therefore wait for the avatar's region to have done sending (`Flow`, counted region by region from `NetStats::objects_full_of`), or to have dressed hardly anybody for 90 s, then for the camera to have moved 3 m since that sending started (from the same place, the region sends the same avatars) and to stop, well closer to an avatar left out, or with one nearer than half of those dressed (the usual mode passes over most of those out of the camera's view); that region is not asked again around the same spot for 5 minutes, unless we left it in between: coming back is a new connection, for which it sends everything again. It is asked once without moving where the avatars wear too little for the region to have stopped short; that request does not hold back the one made once the camera has moved. Observation starts after the loading screen clears. Avatar display mode and camera focus leave these timings unchanged. With `AURORA_WORN_TRACE=1`, `aurora-net/src/worn_trace.rs` records what the regions sent of the worn objects and `app/worn_trace.rs` logs where the missing ones were lost.

The 360° snapshot is a format of the photo window (`SnapshotUi::pano`, the "360°" chip after the proportions; the toolbar's `360capture` opens the window in it). The engine is `app/capture_360.rs` (LLFloater360Capture), its rules `snapshot/capture_360.rs` (qualities, output sizes, the heading roll, the XMP block, the item name and its marker). For each face the camera is swapped for a flycam looking along the face, 90° high and wide (`PhotoFrame::cube_face`, put back at the next frame); the world holds still through the photo mode's freeze, and "Hide all avatars" flags every avatar and what it wears through the photo isolation's `hide_avatars`. The photo window's colour looks apply to each face (`LookOp::is_pointwise`: the others, which would differ from face to face, stay greyed in the stack). The faces never leave the GPU: each photo frame carries `SnapshotSpec::cube` and is copied into its layer of a cube texture (`equirect::CubeTarget`), the main thread does not wait for it, the six frames share one set of render targets (`Backend::cube_hold`: made for the first face, again after the last, with the history of the temporal passes cleared at each face), and a compute pass (`shaders/equirect.wgsl`) projects the cube, whose faces are mirrored by the cube map layout (the +X and -X captures swap layers and the cube is sampled at (-x, y, z), `aurora-render/src/equirect.rs`, proven against the cube face formulas). Only the panorama is read back, asynchronously (`equirect::Readbacks`: the map is polled by later frames, the rows are copied on a worker thread, the answer comes in a later `FrameResult`). The panorama is four faces wide (512 to 8192 pixels, the card's limit with a fallback to 4096); a JPEG carries the GPano XMP block as an APP1 segment (`sl360_<region>_<w>x<h>_<face>_<stamp>.jpg`); for the inventory the panorama is rolled so that the camera's heading is its middle column (the XMP does not survive the upload) and uploaded as a 2048 x 1024 texture named `360 Snapshot : <place>` (ASCII: the grid replaces every other byte of a name) to the Photo Album. The panorama viewer is `aurora-render/src/panorama.rs` (a paint-callback region of `preview::Cache`: a mip chain built by 2x2 blits, `textureSampleGrad` with gradients from the view direction so that the longitude wrap leaves no seam, redrawn only when the view or the image changes) with its controls in `ui/panorama.rs` (drag, wheel zoom 30° to 100°, double-click reset, slow auto-rotate, arrows and `+` / `-` while focused, enlarge). The inventory's texture preview offers it for any 2:1 texture of 256 pixels or more (a "360°" switch; a texture named for the marker opens as a panorama), under the same Copy UUID and Save As gates as the flat preview (`texture_view::gates`). While the window is open in 360° the session posts `{"mode":"360"}` to the InterestList capability of every region (`NetCommand::SetInterestListMode`), again to the agent's region when its capabilities arrive, and `default` when it closes or the format is left, and the textures treat every direction as in view.

Worn HUDs go through `scene/hud.rs` (lists of our avatar, interest of the textures, triangle picking) and the shared projection `aurora-render/src/hud.rs`. The attachment points in `Scene::object_transform` are relative to the screen, with the aspect of `mScreen`, without the position or the orientation of the avatar. The renderer draws the opaque / masked then the transparent faces after post-processing, in an independent depth, before egui; it reuses the geometry, the bindless textures, the materials and the UV animations of the world. `demo_hud.rs` provides the offline updates and touch replies. The HUDs chosen for a photo (`snapshot/isolate.rs`, `app/photo_isolate.rs`) are the ones kept on screen (`World::kept_huds`), laid out in the photo's frame; alone, and with "Fill the frame" on, `scene/hud_fill.rs` changes the projection so that they fill it. In a photo with a transparent background they go through a layer of their own (`aurora-render/src/hud_layer.rs`, `shaders/hud_layer.wgsl`), which keeps the color of their see-through parts.

The editing of HUDs reuses the building tools: `build/geom.rs` adapts their camera to the orthographic HUD projection (parallel rays, handles of constant size in pixels), `build/mod.rs::edit_parent` provides the transform of the attachment point to convert the moves into local coordinates. HUD and world selections stay separate. `build/manip.rs` sends the local positions on release with the linkset flag; the Object tab also uses the local values for HUDs. Direct moving with the chosen key (Ctrl by default) shares this same edit_parent and the picking of the visible faces, with the double-sided exceptions. Preferences › Shortcuts › Other › HUDs uses `ui/options/pages/shortcuts.rs` and the `keybinds::Action::HudDrag` action: the two keys share the capture, the clearing, the conflicts and the reset of the other shortcuts. Modifiers alone are captured on release and their left / right sides are equivalent. `Settings::sanitized` migrates the old `hud_drag_key` to the main key without overwriting the two choices already saved; `app/hud_drag.rs` uses these shortcuts for the gesture and the cursor. Settings version 10 replaces the former Alt-only default with Ctrl once (#266), while preserving other saved bindings and cleared slots.

What our avatar wears on its body is edited in the same way: `build/mod.rs` distinguishes three selection spaces (`SelectType`: world, worn object, HUD, never mixed, like `LLSelectMgr::canSelectObject`), `edit_parent` gives the reference frame of the attachment point as it is posed at that instant (animated bone included), and the positions typed or dragged are sent in that reference frame. With the "World" grid, the arrows follow that reference frame (`LLSelectMgr::getGrid`). A worn object cannot be deleted, taken, copied or linked and does not enter a selection rectangle; those of the other avatars stay unselectable. "Touch" and "Edit" in the menus of the inventory (`ui/inventory/context.rs`) and of the outfit (`ui/appearance/items.rs`) go through `CtxAction::TouchWorn` / `EditWorn`, resolved by `World::worn_attachment`. `demo_worn.rs` and `app/worn_demo.rs` provide the worn object and the offline scenario (`AURORA_DEMO_WORN`).

"Inspect Objects" (`ui/inspect.rs`, port of LLFloaterInspect with the Legacy Viewer's additions) lists the prims of the clicked object, or of everything an avatar wears: `app/inspect.rs` requests their properties through ObjectSelect / ObjectDeselect (without touching the selection of the building tools), assembles the rows every frame and outlines the prims in the world; `scene/inspect.rs` gives faces, vertices and triangles at the displayed level of detail, the textures and their memory, and the complexity of the linkset with the rules of `scene/complexity.rs`. The chosen columns are saved (`Settings::inspect_columns`, FSInspectColumnConfig).

The HUD faces turned away from the screen are rejected in `fs_hud`, before any colour or depth write. The `DOUBLE_SIDED` material flag keeps the explicit glTF exception without breaking the order of the translucent faces. HUD picking follows the same triangle winding and the double-sided materials / overrides; the invisible back faces do not intercept the visible buttons.

The HUD projection and lists are part of the copy of the frame packet (`DrawLists::copy_from`): the render thread owns its own copy while the main thread keeps the projection for picking. `HudView::screen_bounds` projects the normal screen rectangle for the editing outline in `app/hud_drag.rs`, using the same zoom and physical viewport as the HUDs and converting to egui points once. `BuildTool::sync_hud_zoom` tracks the HUD editing selection and restores 100% on deselection, a world/body selection, removal or closing Build; changing between HUDs preserves the zoom. Explicit World > HUDs zoom outside editing stays independent of this transition.

`app/hud_drag.rs::hud_area` uses a projection reference independent of
`Interface::last_room`, which remains the floater movement work area. The
reference follows the Legacy Viewer's default `world_view_rect`: the full
window below its 19-interface-unit menu/status strip, rounded to physical
pixels (`main_view.xml`, `LLViewerWindow::updateWorldViewRect`). At 2560 x
1369 and display scale 1, a HUD unit spans 1350 pixels, independently of
Aurora's floating bars. The existing shared `HudView` keeps drawing,
attachment anchors, picking, edit gestures and floating text in that same
projection. Hidden UI, mouselook and full-frame captures use the full window.

HUD move/rotate manipulators use the root's effective Move flag; Modify is
required for stretching or editing individual linked parts, following
`LLManipTranslate / Rotate::canAffectSelection`. The world selection distance
limit does not hide HUD handles, whose orthographic depth range is independent
of avatar distance. Handle sizing uses `HudView::unit`, including the viewport
strip and view zoom, so drawing and hit testing retain the same pixel sizes.

The world menus share a model of entries in `ui/context/entries.rs`
(actions, rights, submenus, check marks). `ui/menu.rs` draws the existing list;
`ui/context/pie.rs` lays out these same entries in eight sectors, with
Firestorm's directions and "More" submenus for the additional actions. The
sectors that are not hovered take the transparency of the theme's windows.
Left click selects; right click goes up one level (closes at the root). The
navigation path stays in the open menu and is reset when it closes.
`Settings::use_pie_menu` keeps the choice of Preferences › Interface; the list
remains Aurora's initial choice.

## Data on the machine

`world/hud_lock.rs` owns the per-account `hud_locks.json` inventory-item set
and per-instance temporary HUD locks. Reads and atomic ordered writes run on
one storage worker; late attachment metadata preserves toggles made before
the stable item ID arrives. Both context menus share the checked movement
lock action. It guards the direct held-key drag without changing server
permissions, scripted touches, local size or deliberate build edits. Camera
gestures continue through a movement-locked HUD. HUD picking uses the decoded
texture pick masks and the existing transformed/animated UV path for direct
drag/local scale and masked cutouts. Normal clicks and hover retain the whole
Blend face at every texture/face opacity, including zero-alpha faces omitted
from the draw records, following LLToolPie::handleMouseDown's transparent
attachment priority. The material's Blend/Mask mode determines this behavior,
independently of its visible render pass. Build tools disable the direct held-key
drag/local scale; the wheel keeps its common HUD editing view zoom. Editing
and the displayed transparency overlay explicitly include invisible faces.
The frame packet carries separate HUD red/blue transparency lists, rendered
after HUD colour with their own projection/depth and single-sample pipelines.

The local zoom specific to each HUD is held by `world/hud_scale.rs`: `hud_scales.json` profiles in the account folder, stable identity by inventory item UUID, with the attached object name and creator shared by new copies and temporary experience HUDs. Full ObjectProperties are requested with batched ObjectSelect / ObjectDeselect messages, preserving the user selection; failed requests retry at most once per ten seconds. Inventory labels remain legacy aliases, and inherited inventory fallback sizes yield to the common object identity when metadata arrives. Aliases are persisted and forgotten with the shared profile. Each inventory item retains its own size after reattachment or renaming, including before creator metadata arrives; old name / creator profiles are read and bound to items as they return. Writes are atomic on a helper thread and worn copies remain independent. Forgetting removes the selected item profile and the shared fallback while preserving the current visual size and other item profiles. `app/hud_drag.rs` reserves the wheel with the move key, draws the border / percentage and keeps a part of the HUD reachable. While editing with a HUD selection, wheel input left by the build tools changes only `World::hud_zoom`, a projection common to all the HUDs, like LLAgentCamera; it comes before the media and the camera even in an empty area. This view zoom does not change the local factors or offsets. The root keeps its origin on screen; the linked offsets and the placement / picking matrices follow the uniform factor. The building tools convert the linked positions back, and the touch information sent to the server gets its original coordinates back. Server dimensions and positions are not changed by the zoom; the possible offset that keeps the HUD reachable stays local.

### Crash recovery

`aurora-viewer/src/crash/` keeps one folder per session (UUID), before
the initialisation of the network and of the rendering. `mod.rs` manages the
snapshots (version, commit, language, theme), the Rust trace and the recovery
at the next launch; `native.rs` installs the Windows exception filter and
watches the end of the process through a system handle, with a check of its
creation date to avoid the reuse of a PID. The watcher is the same
executable, started in internal mode before any initialisation of the viewer.
Its working folder is that of the reports, to let the updater replace the
installation folder after the viewer has stopped. It never relaunches the
viewer. The native stacks (exception and Rust panic) are written as
`module+0xoffset` with each module's PDB identity, read from the PE headers
in memory: the only form that can be symbolized after the process is gone.
The watcher also keeps a hidden window that hears Windows end the session
(`system-ending`): a viewer stopped by a shutdown is not reported.
A vectored handler writes a stack overflow's stack as soon as it is raised
(the unhandled filter would run on what is left of the overflowed stack),
and `allocator/refused.rs` hands an allocation still refused after its wait
to `crash::out_of_memory`, which writes its size, its wait and its stack to
the pre-opened `oom.txt` without allocating, before the standard library
aborts. On Linux, `linux.rs`
writes the same `native.txt` from a handler of the fatal signals (SIGSEGV,
SIGBUS, SIGILL, SIGFPE, SIGABRT) on the thread's alternate signal stack:
the libgcc unwinder's frames through the signal frame, then each frame as
`module+0xoffset` (the ELF virtual address) with the module's build ID,
the unwinder and the loader's list under an alarm (another thread that
crashes meanwhile waits for the file); it then hands the signal
to the standard library's overflow handler or the default action, so the
process ends as before. A fault at an address where nothing is mapped is
written without the unwinder, which would fault there in turn; and a fatal
signal that a library gave its own handler (NVIDIA's shader compiler takes
SIGABRT at its first compile) is taken back, every second by the watchdog
and once the renderer is dropped at exit. Panics and failed allocations get the same stacks.
Each stack says how its walk ended (`native::WalkEnd`): a crash handler
writes `Stack walk: started` before the stack and, after its modules,
`Stack walk: finished` or `Stack walk: stopped early (<reason>)` (the
frame limit, a frame check that refused, a stack that did not move, a
frame outside the stack, a frame in no module, no return address, a
fault not unwound). A file that began a walk and
never ended it was cut short: the handler stopped while writing it, for
example in the unwind of the frames below a fault and its caller, which
`native.txt` holds as a first part already synced. The Windows freeze
sampler ends each thread's stack the same way; `summary.rs` publishes it
as the report's **Stack walk** row, for the stack the triage signs.
`open_files.rs` (Linux) counts the process's open files by kind once per
GPU loss, for the report's "Open files at the loss" row (#2970): Mesa
reports a descriptor it could not get as "out of memory"; it opens
`/proc/self/fd` when crash recovery starts, since none is left at the
limit. `threads.rs` names the
long-lived background threads the session cannot do without (network
runtime, texture pages, frees, disk caches, chat history): their panic,
which used to leave the viewer running without them, ends the session at
the next frame and the report names the thread. `windows_end.rs`
reads what Windows recorded of a session's end, from
the event log queries of `os_events.rs`: how a boot that ended under the
session stopped (Kernel-Power 41 and its bugcheck, Kernel-General 13), and the session's own
Application Error and Application Hang records, with the fast fail's
code; fixed shapes only, checked again by the report.

`watchdog.rs` is the session's sign of life, on its own thread: every
5 seconds `alive.txt` (the time, the last time the window answered, the
process memory, on Windows the allocator's part of it
(`allocator::committed`), the memory requests the system refused
(`allocator/refused.rs`), and the state `app/crash_state.rs` notes every
2 seconds: screen, frame rate, window size, graphics preset, video memory,
texture pressure, objects, avatars, regions, mesh assets in memory,
swapchain recreations in the last 10 s or before a GPU loss, the window's
images that timed out; numbers and fixed names only). When
Windows considers the window hung (`IsHungAppWindow`, the test behind "Not
responding"), it suspends the main and render threads one after the other,
unwinds their stacks from their registers into a fixed array
(`native::write_thread_stack`) and writes them to `freeze.txt`, again every
15 seconds; the file goes away when the window answers again. A Mac has
only `mac_start.rs`: a start that shows no window for 90 s asks macOS'
`sample` once for the main thread's calls and writes them in the log. Linux has
no such system test: the main loop marks each of its passes
(`crash::pumped`, from `about_to_wait`, which runs at every pass as the
loop polls) and 5 seconds without one count as a frozen window; each
thread is then sent a real-time signal (tgkill) whose handler unwinds its
own stack into a fixed array (`linux::Thread::write_stack`), the threads
being named from `/proc/self/task/<id>/comm`. A session
that ends with it is reported as a freeze with those stacks; a session
whose watcher died with it (process tree ended, Windows gone) gets its
duration from `alive.txt`. The app saves the render thread's stack in
`gpu-stall.txt` when the GPU keeps a frame (`app/gpu_stall.rs`), reported as
"GPU not responding", and `gpu-lost.txt` when it closes after a device loss,
reported as "GPU device lost" (`crash::finished` writes it too for a loss
only the renderer saw, after the last frame, of the running renderer only:
a replaced renderer's device can outlive it; `crash::end_process` looks once
more, for a loss recorded after `normal` was written). At the first loss of a run of losses (none
in the 5 minutes before it), the state kept at the loss is written to
`state-at-loss.txt` (`crash::note_state_at_loss`), which the report shows as
"State at the GPU loss" and takes the Risk factors from: after a recovery,
`alive.txt` follows the new renderer; a loss seen only at the close more than
5 minutes after the last one the viewer saw drops it, and the report takes
`alive.txt`. `crash/photo.rs` notes each part of a photo in `photo.txt`
before its frame is asked of the renderer (size, part, time and memory
planned), then how it ended, for the report's Photo rows; the same loss copies
it to `photo-at-loss.txt`. Each known overlay hook that arrives in the
process (`overlay_hooks.rs`) is added to `overlay-hooks.txt`, which the report
names as "Overlay hooks" (checked again against the fixed list). A session ended with one of these files, or a
GPU device loss in its log, leaves a `gpu-trouble` mark in the crash root, consumed by
the next start (`crash::take_gpu_trouble`) to offer the safe graphics.

`summary.rs` builds the public text of a crash report (`public-report.md` in
the session folder, written before the window opens): only values of a known
shape, re-validated from the session files, and the closed log vocabulary of
`privacy.rs` (time before the end, level, Rust module and failure kind of
each warning, repeats folded). A panic gives its location and the number of
an OS error its message names. The raw traces, the text of panic messages,
paths and the log stay local.
`github.rs` publishes that text as a GitHub issue in the tester's name: the
GitHub App's Device Flow on a worker thread, the authorization in the system
credential store (`keyring`), refreshed without client secret; the window
polls it between frames and shows the preview, the connection code and the
issue (Preferences › Privacy › Crash reports: Ask, Always or Never).

`window.rs` reuses Fluent, the Palette, the fonts, the Tabler icons
and the buttons of the viewer. `software.rs` draws its egui meshes on the
CPU and `softbuffer` presents the pixels, without initialising Vulkan or any
graphics adapter. The loop waits for events between frames.

"Send a crash report" opens the preview of `github.rs` above. While the
built-in bug report form is disabled (see `bug_report/` above), `report.rs`
stays out of the build. Once enabled, it
composes the draft from this snapshot and the markers of
the stopped session, and the button opens the same
`ui/bug_report.rs` as the viewer, with its checkboxes, its preview and its
GitHub sending modes. The form receives the folder of the session; it does
not collect the configuration or the log of the recovery process.
The workers read the filtered excerpt and prepare the files while
the window waits for events. The Rust / native traces are copied to the
local private folder of the saved report, never in the public text of the
issue.

The log is also written in the session's own folder: neither
the rotation of the ordinary log nor another instance can replace
it. The full traces and logs stay local. A file lock
prevents two windows from presenting the same report; a single
automatic recovery attempt is made at the next launch if
the first window could not open. Confirmed reports stay
on disk; the folders of the sessions that ended normally are removed, by
their watcher or, when it could not start, at the next launch.

Immediate watching and native capture concern Windows
(the platform of the releases). A native trace contains the exception code,
the faulting address and the addresses of the stack; a Rust trace contains
the available symbols. A damaged stack or a forced stop may
leave no trace, which the window explains explicitly.

The reports are under `logs/crashes/sessions/<uuid>/`, and the offline
trials under `logs/crashes/demo/<uuid>/`; `session.json`, `session.log`,
`panic.txt`, `native.txt` and the markers belong to a single
run. The internal arguments `--crash-watch` and `--crash-show`
take the UUID of a session, never a path: the helper process opens
only the real folder (not a link) of that name immediately under its
own root. In the offline demo the viewer hands it that root through
`AURORA_DEMO_CRASH_DIR`, as an absolute path.

| What | Where (Windows) |
|---|---|
| Settings, skins, window layout | `%APPDATA%\Aurora\AuroraViewer\config\` |
| Files of an account (contact sets, pinned groups, teleport history, HUD zooms) | `%APPDATA%\Aurora\AuroraViewer\config\accounts\<account uuid>\` |
| Conversation history (readable text, one file per conversation; never attached to a bug report) | `%APPDATA%\Aurora\AuroraViewer\config\accounts\<account uuid>\chat_logs\<grid>\` (`agni`, `aditi`, `custom_<login address>`; the demo: `config\demo\accounts\<uuid>\chat_logs\demo\`) |
| Conversation log (who, when; the Legacy Viewer's format) | `conversation.log` in the same folder as the conversation history |
| Chat Service history (the grid's direct IM history, one CSV archive per resident; never attached to a bug report) | `%APPDATA%\Aurora\AuroraViewer\config\accounts\<account uuid>\chat_service\<grid>\`, beside `chat_logs` and never moved with it (the demo: `config\demo\accounts\<uuid>\chat_service\demo\`) |
| Cache (textures, mesh, animations, inventory…) | `%LOCALAPPDATA%\Aurora\AuroraViewer\cache\` |
| Logs (`aurora.log`, `aurora-demo.log`, `aurora-demo-<title>.log`) | `%LOCALAPPDATA%\Aurora\AuroraViewer\data\logs\` |
| Cache or conversation history in a folder chosen in the preferences | the cache in `<chosen folder>\AuroraViewerCache\` (from the next start); the history in `<chosen folder>\<account uuid>\chat_logs\<grid>\` |
| Remembered password (hash, never the password) | Windows Credential Manager, "Aurora Viewer" service |

AO window, one page per group (2026-11-27): `ui/ao.rs` lays the floater out in three columns, the AO switch in its title bar (`Floater::title_switch`) and the preview column resized by a drag on its left edge (its width kept with the window's layout). `ui/ao/sidebar.rs` holds the card of the set open in the window (`AoUi::editing`, apart from the set in use, FloaterAO::onSelectSet), a "Use this set" banner while it is not the one in use (FloaterAO::onClickActivate), the "Your sets" panel it opens (sets dragged into the order kept in `Account::set_order`, local only; "Active" on the set in use; ⋯ menu: use, rename in place, duplicate, load at login, show in inventory, delete with a confirmation under the list; the open set's sit and mouselook options; tiles for a new set and a notecard import; migration and reload), the All slots / Essentials switch, the five groups of `category.rs` with their filled counts, and Movement. `ui/ao/page.rs` shows every slot of a group, folded until opened, each group keeping its open slot (`AoUi::open_slots`); each slot takes inventory drops and the open one unfolds `ui/ao/slot.rs`: Main and layers as tabs, the take-turns card (a track of stops from Auto, the next one at each entry into the state, to 2 min, a typed time between two stops, the time left to the next one while the slot plays from `Runtime::next_switch`, the order menu In order / Shuffle / Manual over the `:CY` / `:RN` options), rows dragged with `widgets::reorder` (the dropped order shown at once, `AoUi::held_order`, moves during a save queued, `queued_moves`), together stacks, and the drop box. `ui/ao/preview.rs` is the preview column: Inspect's 3D stage (`ui/object_stage.rs`, framed upright from the live pose and held still, its bar on the stage's ground) under a caption with the saving and "Set saved" notices, laid on a fade and on the stage's progressive blur (`aurora_render::preview_veil`). `world/ao_preview.rs` keeps the copy of our avatar it shows: client-only, wearing copies of what we wear without their lights (`World::copy_own_avatar`, shared with the animation editor's mirror), left out of every view by the scene, playing the previewed entry over our non-AO animations, our held joint positions shared with it (`Scene::share_held_positions`, deformers); `app/ao_preview.rs` drives it while the column is drawn. `ui/ao/first_run.rs` replaces the page while the account has no set. Every edit still goes through the inventory plans of `ao/inventory.rs` and `ao/inventory/editor.rs`.

The integrated Movement tab persists physical settings independently of AO activation. Water instructions are short gesture rows using the current Up/Down primary and secondary bindings, with modifiers and mouse buttons drawn through shared keycaps. Page Up/Down labels use compact Page arrows. Unbound actions are explicit; the double-tap and jump-then-descend sequences are distinct. Detailed dive timing stays in a dynamically keyed tooltip. Remove the former swimming-animation navigation button and dense AO implementation paragraph; the ordinary Animations tab remains the editor. `movement::Runtime::swim_signal` supplies a stable swim state to `ao::runtime`, which alone chooses and broadcasts swimming animations through the normal AO lists/cycles. The AO never uploads or automatically seeds the contributed swim pack. Its former import button/uploader and legacy swim-seeding module have been removed; existing inventory swimming choices remain user-owned. Obstacle passage is separately enabled and uses Ctrl plus the current jump bindings, with explicit conflicting bindings winning and nonce-stable physical commands. The native key handler suppresses only the ordinary jump for that active passage chord. The shared toolbar reflects any enabled movement aid.

Flight settings use a neutral x1..x5 multiplier. Preferences migrate the legacy absolute `fly_speed` field and no longer serialize it; native x1 releases mode 2, while boosts convert to m/s before using the existing bridge wire contract. Horizontal/ascent and downward nominal speeds are separate. The flight payload validator admits the x5 descent target, with the same collision-aware LSL motor and unchanged run/Movelock behavior.

`movement/swim.rs` interprets the resolved ascent/descent actions: a short descent starts a complete dive; a short underwater ascent returns to the configured flotation height. At the surface, an ascent tap takes off unless an actual steep obstruction calls for a physical shore jump. A 0.5 s hold takes off and hands continued ascent to native/enhanced flight. Bounded bridge 1.13 modes 7/8/10 carry water-relative vertical goals; mode 9 carries a nonce-stable shore displacement with a rise-then-advance trajectory. `scene/picking.rs::swim_landing` uses the existing parallel picking index to find a nearby walkable top with headroom; terrain probes supply terrain landings. The simulator remains authoritative for collisions and positions. Pending water goals expire if unreachable, and disable/focus/region/bridge-loss paths release them. During an explicit bounded water destination, `syncMotionLock` temporarily yields the shared motor; normal `setLock`/`syncLock` and the accepted run regulator remain unchanged, and the user's Movelock activation stays on. AO swimming states still have one owner in the ordinary AO runtime; no effects/sounds are added.

Bridge 1.16 mode 5 implements the maintainer's remote-Movelock-anchor experiment. The existing bounded far-side destination becomes a temporary anchor. The motor uses exactly the accepted setLock(TRUE) parameters: VEHICLE_TYPE_SLED, linear/angular friction timescales 0.05, and llMoveToTarget(target, 0.05), refreshed while the action is live. It does not change gEnabled, gLocked, gAnchor, the user's Movelock selection or native key forwarding. It replaces the 1.15 impulse/near-target damping combination after human feedback showed 0.60 m progress, 1.31 m remaining and 11 unsuccessful impulse requests. No impulse, velocity assignment, teleport or avatar-position write is used. Replay retains the original target and 1.2 s server deadline; the viewer still allows 1.5 s for delivery. Arrival/target-plane crossing, cancellation, sitting, region change and timeout release the temporary target and restore VEHICLE_TYPE_NONE. If normal Movelock has already taken ownership, releasePass leaves its target/vehicle parameters intact. The normal setLock/syncLock functions and accepted run regulator remain unchanged. This motor remains subject to simulator collisions; a distant anchor does not guarantee penetration.

The private acknowledgement appends an optional bounded PassageReport: action, execution/result state, observed forward displacement, remaining distance and highest sampled forward velocity. It retains the v1.15 impulse-counter wire slot as zero; the anchor feedback no longer displays an impulse count. No coordinates or avatar/object identities are included. Final release emits the existing hidden OwnerSay status; a late startup HTTP reply cannot replace that terminal result. movement/passage.rs matches results to the current action, distinguishes startup/arrival/expiry/cancellation/Movelock ownership and reports a missing final result after five seconds. Feedback appears in AO Movement and never changes activation or claims crossing from command receipt alone. The offline passage-* fixtures are synthetic UI/protocol states, not physics validation.

Passage completion uses a 0.10 m radius, not the former 0.35 m: with the viewer's original 0.55 m far-side clearance, the latter could stop/brake with only 0.20 m clearance, inside its conservative 0.35 m avatar radius. Plane crossing still handles overshoot. A delayed deadline callback checks the observed arrival before classifying expiry as failure. Neither change grants collision bypass.

Bridge 1.17 replaces the unbounded two-second discovery announcement with viewer-initiated discovery. Aurora sends an object-addressed auroraHello request on a fixed negative channel through ScriptDialogReply (agent ObjectID, index zero), following Firestorm really_send_chat_from_viewer in fsnearbychathub.cpp. ChatFromViewer is rejected on negative channels; the initial 1.17 viewer used that invalid transport and the old offline simulator incorrectly accepted it. Discovery now runs only during startup/handshake or recovery from an HTTP error, at most once every five seconds. The worn root listens only to its owner and exact root UUID, checks those conditions again and throttles responses independently. A request arriving before permission/HTTP-in readiness is fulfilled once when startup completes. A previously paired bridge announces a replaced simulator endpoint once; unsupported viewers do not trigger indefinite announcements. URL acquisition retries stay silent unless discovery is pending. No endpoint, authentication key, physical command or public chat is sent in the probe; authenticated increasing-sequence HTTPS commands remain unchanged. Discovery probes do not change stored movement preferences. Both the offline demo and factory tests now discover through actual outgoing probe commands instead of injecting periodic hellos. The 1.16 far-side anchor motor is unchanged in 1.17. Early failure reports preceded the discovery transport repair; the maintainer subsequently confirmed successful physical passage with the corrected viewer. Local control-flow checks do not simulate Havok; actual collision behavior still requires human validation.

Bridge 1.38 (#1168) requires a fresh, owner-filtered, exact-root auroraHello probe during the current login/attachment before any controller, query or IK OwnerSay output. on_rez and initialize revoke restored pairing before delayed callbacks; the IK relay no longer announces at startup. Unpaired scripts reject HTTP commands and peer relays. The controller runs a one-second timer only while discovery is pending and detaches after 60 seconds without Aurora, using checked PERMISSION_ATTACH requested with the control/camera permissions. Unpaired crossings do not extend this deadline. A valid probe cancels it, preserving autonomous Movelock with no idle heartbeat. Confirmed pairing survives region/URL changes during the same login: duplicate region events must not strand an idle Aurora viewer on an expired URL. The IK relay retires its session and listeners on each crossing, announcing the replacement only for a confirmed Aurora login; login/attach still reset it completely. This supersedes the earlier keep-worn-on-viewer-mismatch policy. Aurora probes a ready controller while the IK relay is missing and stops once all services answer. The inventory factory restores the same detached object on the next Aurora login. scripts/test-bridge-lsl.py compiles the actual sources through a standalone Lummao test runtime and exercises their event handlers offline; Rust factory tests cover late IK discovery and login restoration. Offline tests do not measure the compiled Mono memory margin; the human accepted the correction on 2026-10-27.

Bridge 1.39 (#1248) anchors the normal Movelock 10 cm below the avatar, as movelockMe (EBEDD1D2-A320-43f5-88CF-DD47BBCA5DFB.lsltxt): the floor stops it, so the 0.05 s motor presses the avatar down instead of balancing it against gravity, which bobbed it by a few centimetres. Hovering in flight settles 10 cm once, as in the Legacy Viewer; the held check (0.35 m) is unchanged.

Bridge diagnostics retain the actual provisioning stage or command failure in AO Movement and passage refusal text. aurora-net classifies timeouts, connection failures, HTTP status, malformed acknowledgement and sequence mismatch without formatting reqwest errors, their source chain, private URLs or response bodies. The viewer retains this safe message instead of replacing it with a generic unavailable label. Existing five-second discovery/HTTP recovery and motor watchdog remain in place; errors do not change the user's Movelock selection or detach the bridge. Offline tests explicitly reject ChatFromViewer discovery and wrong dialog addresses, exercise request loss/recovery, and verify cause propagation, parsing distinctions and error privacy. No LSL source or physical motor changes are part of this repair.

After the corrected discovery transport, the maintainer confirmed that script 1.17 physically crosses a wall. Passage selection now considers the nearest solid front face up to 3 m from the avatar centre (previously 1.5 m), while keeping the same far-side box clearance and conservative free-space rejection. The longer approach does not move the exit farther beyond the wall; total travel remains bounded at 8 m and the validated motor/LSL source is unchanged. Swimming's obstacle/shore probes retain their own reach.

Bridge 1.18 makes the temporary passage anchor slightly firmer by changing only its llMoveToTarget tau from 0.050 s to 0.045 s, above the documented minimum of two physics frames (2/45 s). This is a response-time adjustment, not a claimed fixed percentage gain in simulator force. The SLED/friction parameters, target, completion checks, replay guard, 1.2 s action deadline and cleanup/Movelock ownership remain unchanged. Normal Movelock still uses its accepted 0.050 s response. No impulse, new persistent force or coordinate assignment is introduced. The viewer keeps the 3 m obstacle reach and 8 m total travel limit; the stable inventory object/script names allow the factory to upgrade the same bridge.

Passage selection now adds 0.60 m beyond the inflated far-side box instead of 0.15 m: the goal moves 0.45 m farther along the passage direction, giving 1.00 m clearance for a perpendicular wall (including the 0.40 m box inflation). This is independent of the avatar's approach distance. The existing free-space and region checks validate the farther destination, and total travel remains bounded at 8 m. Detection still reaches 3 m. The compatible 1.18 script, its 0.045 s passage response, 0.10 m completion radius and 1.2 s deadline are unchanged; only its clearance comment is made version-independent.

Water entry and an underwater ascent tap dispatch the same Surface action, selecting bounded mode 8 and the ordinary AO SwimmingUp state. A fall in progress starts the return at entry; descending through flotation is not arrival. Completion accepts the height-aware target within 0.18 m and vertical velocity between -0.5 and 1.0 m/s. Depth hysteresis uses that same target: a surface swimmer submerges below it by 0.42 m; a submerged swimmer returns within 0.18 m. The settled previous float offset still protects live height changes. The shared physical root drives classification, so local visual waves cannot toggle AO states. An underwater ascent press remains a return throughout its hold/release, even if it arrives before release; another ascent press continues the destination. Descent cancels it and retains deliberate depth. A fresh surface tap jumps in open water or uses the existing collision-aware shore landing; a fresh 0.5-second surface hold requests flight when permitted. Surface up input alone no longer selects an underwater ascent animation. Observed distance changes of at least 0.05 m renew the surface budget; an unchanged blocked destination still expires. Disable, sitting, suspension, bridge loss, shallow/no water and passage release the destination. Entry assistance respects normal Movelock ownership. Bridge 1.23 bounds ascent to 3-5 m/s, ramps its command at 6 m/s per second, and brakes with a gain of 4 near the goal; its combined horizontal/vertical target remains bounded to 1.6 m. Existing dive, flight, run, lock and passage motors are unchanged. The Legacy AO's checkBelowWater only maps animations; these physical controls are Aurora extensions requested by the maintainer.

Bridge 1.19 softens only the shared mode 8 surface-return motor. Horizontal swim settings and the existing 0.2 s steering response/target envelope remain intact. A separate signed vertical command is capped at min(selected swim speed, 2 m/s), changes by at most 1.5 m/s per second of bounded script tick time and approaches error * 1.2 near flotation. The vertical target is clamped between the current height and flotation, including an overshoot while the command ramp reverses. These are command/target bounds, not measured Havok speed or acceleration guarantees. Release, normal Movelock ownership and mode changes clear the ramp; same-mode command refreshes retain it. Dive, takeoff, ordinary surface/depth swimming, run, passage and normal Movelock parameters are unchanged. The native surface completion, progress budget and vertical interruption rules remain unchanged. The compatible 1.19 source updates through the existing bridge factory with stable inventory names.

Movement enhancements remain experimental at the maintainer's request. The integrated AO Movement tab and panel heading explicitly say EXPERIMENTAL; the shared movement-title localization also marks its menu, toolbar and keybinding names. English/French labels identify the physical enhancements without marking ordinary AO animation management as experimental. No physical controller or radar behavior changes accompany the label.


Bridge 1.20 adds authenticated read-only services without changing the accepted physical motors. `aurora-net/src/bridge/query.rs` owns bounded altitude/script-statistics requests and strict JSON/base64 decoding, with the same simulator HTTPS trust/hostname rules as motor requests, no redirects, a three-second timeout and a 4 KiB response cap. The LSL query dispatcher authenticates and limits the request before returning independently of motor sequence, watchdog, permissions and timers; there are no new global motor variables. Names are base64 text so numeric/JSON-shaped object names cannot change the response schema. Neither payloads nor endpoint credentials are logged.

`world/bridge/services.rs` schedules the optional radar corrections and explicit object inspections; its `services/tests.rs` covers bounds, expiry, authority and session changes. This follows Firestorm FSRadar::updateRadarList/getZOffsets and handle_script_info/getScriptInfo (fsradar.cpp, llviewermenu.cpp and fs_resources/EBEDD1D2-*.lsltxt, originally LGPL 2.1). Only missing coarse altitudes are queried in batches of at most 32 (a smaller request than Firestorm's 60 to bound script/HTTP work), no more than one batch per second and one attempt per avatar every seven seconds. Unqueried avatars and the oldest attempts take priority so a crowd larger than seven batches cannot starve later entries. Corrections expire after fourteen seconds and belong to the avatar's sighting region and the current agent/region/bridge-token epoch. Known native/coarse heights always win over cached or delayed bridge replies; unknown heights stay unknown without a valid reply. The simulator may resolve avatars in its documented adjacent-region border zone; ordinary object inspection is restricted to the bridge's current region. Radar correction defaults on, with an opt-out under People / Nearby / radar options; arrival/departure alerts keep their existing native behavior and defaults.

Object / Script information resolves the selected linkset root, queues while the existing bridge provisions, then prints only a localized local-chat report: running/total scripts, allowed memory in KiB, average CPU in milliseconds and nonzero pathfinding time. It does not read script source or claim to measure live heap usage. The latest explicit inspection supersedes the previous one, and late replies after repair, teleport or relog are discarded. A current read failure requests throttled quiet endpoint rediscovery without resetting the motor sequence, pending acknowledgement, enabled selection or physical state; a repeated hello for the same endpoint remains idempotent. Inspection and radar reads have separate request UUIDs and do not keep movement alive. Offline fixtures use the actual factory/typed command path with synthetic replies, never a grid.


Radar cleanup (2026-10-16): the reported 2500 m target was actually at 250 m; its approximately 235 m range from an observer at 20 m was valid. The maintainer requested removing the speculative additions. Known positions are authoritative as in Firestorm: no verification queries, pose-age heuristics, per-region coarse clocks, raw-height fingerprints or diagnostic counters remain. The simple radar option and its default-on behavior remain. `world/radar.rs` still resolves the complete bounded parent chain so missing/cyclic seat ancestors use coarse fallback instead of seat-relative region coordinates (matching LLWorld::getAvatars' orphan exclusion). Nil targets are filtered before batching. The read-only protocol, LSL 1.20 source, object inspection and accepted physical motors are unchanged.

AO inventory startup ownership (2026-10-16): `Catalog::refresh` reads `#Aurora/Aurora AO`; an existing folder, even empty, prevents fallback. `ao/bootstrap.rs` reads the fully fetched Legacy Viewer catalogue only when that folder is absent, waits for unresolved original items, and reconstructs recognized sets, options, cycles, groups, tracks and ordered animation links without changing the source or uploading assets. It waits for the independent bridge factory to acknowledge the shared `#Aurora` parent, avoiding competing startup parent creation. Reconstruction stages an `Aurora AO (Legacy Viewer import)` folder and renames it to `Aurora AO` only after its preceding AIS operations succeed. Interrupted staging is retained for inspection and never blindly replayed; failures remain local AO status, with Reload resetting the source fetch state. Missing/empty sources produce no AO mutation. Saved valid Aurora selection is preserved; fallback selection is remapped to its newly created set. Bridge creation/version checks already run independently of AO and Movelock activation; the physical/controller source is unchanged.


AO swimming ownership (2026-10-16): Aurora never writes to #Firestorm or any descendant during startup, successful reconstruction, interrupted reconstruction or AO edits. Original animation targets may be read and linked under #Aurora/Aurora AO; the AO mutation guard rejects source writes, removals, renames and moves into/out of that tree. The bridge factory issues only a reliable detach for an exactly identified worn Legacy Viewer bridge (owned object, versioned inventory name, source ancestry and Center 2 root), once per worn root; no script or inventory edit, authentication or reattachment of that legacy bridge. The four actual Legacy Viewer swim states (Floating/Swim.H, Swimming Forward/Swim.N, Swimming Up/Swim.U and Swimming Down/Swim.D) are fetched and reconstructed with their original animation links and cycle settings. The source reader ignores Aurora-only folders. Before writing a new migrated set, `ao/completion.rs` fills missing destination water states from the approved real donor configurations: underwater float from surface float, underwater swimming from surface swimming, flight exit from Flying Up, obstacle exit from Jumping, dive jump from Flying, dive entry from Swimming Down, Cannonball from Crouching and cushioned entry from Falling. It preserves existing assigned slots, main lists, simultaneous groups and independent track cycles. Missing/unresolved donors remain missing; no bundled clip or uploaded asset is manufactured.

Each Aurora set requires eight core swimming states with at least one resolved inventory animation in each: surface idle, swimming, down, up, underwater idle, flight exit, water entry and obstacle exit; four optional extensions are described below. The native Animations tab exposes their inventory pickers, link replacement/removal and drag/drop. Resolved assets in all eight slots of the selected, fetched set are required before swimming can be enabled; incomplete selections disable saved swimming, and loading/failure suppresses the effective motor without guessing readiness. No older Bridge-folder stroke discovery supplies missing slots. Active swimming owns its animations through the existing AO runtime and AgentAnimation even while ordinary AO overrides are off/paused. Surface and underwater idle signals are distinct despite sharing the stock hover UUID. Water entry remains selected only during the initial downward fall while buoyancy cushions it, then yields to the existing return-to-surface animation. Flight exit uses the near-surface part of the physical flight-exit action; deeper ascent keeps the up animation. Obstacle exits follow the separate bounded shore-jump state. Cancellation, disable, bridge loss, sitting and suspension release the contexts. Completed non-looping transition clips are not replayed every frame; a new context entry rearms them. These core slots retain the established physical swim motors; passive jump observers are described below.

The explicit offline AO design preview carries the chosen swimming context alongside its stock signal UUID, so surface/underwater idle and jump/fall exits cannot alias ordinary hover/jump/fall states. This path is restricted to the synthetic demo and has no grid commands.

AO startup service readiness (2026-10-16): cached source data can be complete before the login seed supplies InventoryAPIv3 and FetchInventoryDescendents2. Bootstrap now waits for both nonempty services in the current region, completed arrival, no teleport and a released inventory-cache hold before consuming its one reconstruction attempt. Read-only source fetching continues while waiting; the existing AO loading label includes this bootstrap state. A native AO arriving during the wait still wins, including an empty one. This pre-send gate does not retry an ambiguous failed AIS mutation or alter interrupted-staging protection. The explicit firestorm-wait demo delays synthetic services until frame 720 and exercises the production gate.

Explicit AO migration (2026-10-16): `AoUi::migration` exists only while the user opens the Legacy Viewer migration. Its independent source catalogue never changes the startup fallback decision or native selection; missing originals join the existing bounded item-fetch queue. The modal selects one exact source set and an unused native name; cancellation is read only, disappearance never selects another source implicitly, and the request rechecks inventory/services before planning ordinary native folder/link creation. The existing pending AIS acknowledgement remaps the new selected UUID. No source write/upload occurs, the four actual legacy swim mappings are copied when present, and the existing native default remains intact. The shared completion runs for both manual migration and initial reconstruction before ordinary native folder/link creation. It uses the maintainer-approved donor mappings, leaves unavailable donors explicit and never changes the swimming preference or an existing native set.

Approved AO editor integration (2026-10-16, its state rail replaced by the group pages of 2026-11-27): the editor shows one swimming slot for the selected state. Sit options follow activation; main entries use single-click choice and drag ordering. `ui/ao/combinations.rs` provides a native guided dialog, explicit group/track contexts, add/rename/back/dissociate controls, and independent track cycles. All surfaces, typography and controls retain the shared theme and palette. `ao/inventory/editor.rs` plans bounded native folder/link mutations: destination links precede removal of old Aurora links, originals remain read only, dissolved folders go to Trash, and no ambiguous failure is replayed. Main steps, group/track members and tracks retain their order on reload; tracks use an optional `OR` folder parameter alongside `TR` and their cycle suffix, preserved by renaming and cycle saves. Pending editor selection is bound to its original set/state and remapped only after acknowledged AIS creation; an intervening navigation is respected. Existing AO runtime and AgentAnimation own simultaneous groups and independent tracks without a second animation owner. Independent movement controls use side-by-side run/flight factors, obstacle passage before swimming, and EXPERIMENTAL labels; accepted physics and bridge protocol are unchanged. The extra standing entries and combination examples exist only in explicit offline `interface*` fixtures, never in user inventories. The water state rail uses the shared amber warning triangle for missing required slots, a green check for assigned required slots and no marker for optional slots. The detail pane and swim switches share the same concise missing-animation warning; the optional-slot count is removed. `interface-swim-missing` provides an offline incomplete-set preview.

Aurora folder naming (2026-10-17): native roots are `#Aurora/Aurora AO` and `#Aurora/Aurora Bridge`. Discovery prefers these names and falls back to previous native `AO` / `Bridge` folders only when the new sibling is absent. Startup renames the old folders in place with acknowledged AIS patches, preserving all descendant IDs, selected AO set, swimming assignments and the bridge folder UUID embedded in its handshake. An old AO, including an empty one, remains authoritative and cannot trigger legacy reconstruction. An existing new sibling wins without merging/deleting the old one. Failed/ambiguous renames are not replayed automatically in the session; ordinary Reload/Repair uses refreshed inventory. Both generations of interrupted reconstruction staging remain guarded. The LSL, movement motors and legacy inventory protection are unchanged.

Cached bridge provisioning readiness (2026-10-17): `World::inventory_writable` shares the AO startup gate (completed arrival, no crossing/cache hold, nonempty metadata-write and descendant-readback services) with the bridge factory. Provisioning waits before sending edits or spending the stage timeout; pending edits retain their deadline and errors are never blindly replayed. This covers in-place old-folder renames as well as fresh installation. Active bridge physics and authenticated read queries remain independent of inventory-service availability. The offline transport now models unavailable services instead of accepting an impossible startup edit.

The import layout uses `imports/mesh/inspector.rs` for bounded actual worker
diagnostics and cached per-model joint overrides. `imports/ui/mesh_panel/panels.rs`
contains the Avatar dependencies/read-only position tables and Journal view;
`mesh_panel/cards.rs` lays out the mesh's cards (levels, collision, model and
the Advanced fold that holds those tables) and `mesh_panel/impact.rs` the Land
impact card. Geometry processing and fee protocol
remain on their existing worker/session paths.

Native animation creation (`ik_edit/clip.rs`) is a separate mode of the same
pose editor. It keeps IK Edit's goals while keyed samples and staged
pose goals drive the own avatar. `clip/document.rs` captures LL-local
rotations and scaled-parent positions, records pelvis translations by default
and other directly edited position channels, trims/rebases native tracks and
samples new boundaries; every key edit matches a key by the frame the
timeline draws it on, so off-grid imported keys stay editable. `clip/ui.rs`
draws the editor's own window: Bone, Tracks, Clip and Display pages over the
key/export footer. `clip/timeline.rs` draws the timeline window: one toolbar
(transport, Move/Rotate, IK/FK, Mirror, keying, edit, view, File), a frame
ruler sharing the lanes' scale, and the bone lanes with their keys.
`clip/picker.rs` builds the Bone page's clickable Body/Hands/Face skeleton
from the rig's rest pose (pure classification, projection and fit, cached per
rig). `clip/couple.rs` is couple mode: Person B, a nearby resident who
accepted the poser's consent, gets a document of their own; the editor
works on one person at a time and swaps the whole editing state (document,
undo, preview, goals, selection) with the person set aside, whose keyed
preview the scene still plays on their avatar (`Scene::ik_edit_others`).
`World::set_couple_partner` keeps a partner who left drawn until the mode
ends. `clip/files.rs` binds previews and runs the
existing `aurora_assets::import_animation` codec, full native validation,
file dialogs and writes on background jobs. Preview revisions atomically
replace the sample before recorded corrections are removed; later pose edits
are retained. Immutable draft snapshots and a bounded session draft selector
keep concurrent worker results separate. Generated native bytes enter the
ordinary `Imports::authored_animation` inspector with normal folder selection;
no upload/payment command is created by this handoff. Real skeletal keys
include captured IK results.
Auto-key records on pose release, waits for the rebuilt preview to replace the
temporary edit, then advances by a saved, adjustable time step (0.5 seconds by
default); the visible timeline range extends when needed. Timeline preview
looping can use the full timeline or end at the last key of an enabled authored
track, independently of exported loop metadata. The timeline's resize container
keeps the track list scrollable within the user's chosen panel height.

`ik_edit/pose.rs` owns detailed posing and release rebasing: explicit edits
clear an inactive bone's suppression, while passive selection does not.
Released bones start manual posing from their displayed transform without
changing their authored mode. All parented joints default to
length-preserving chains; Detach is explicit. The parentless root remains
directly movable and has no Detach option. Limb activation counts IK goals and
explicitly converts a direct goal back to its body-assisted IK chain.
`ik_edit/pose/tests.rs` exercises both transforms through real pointer events.
`ik_edit/authoring.rs` records manual, unbound edits as local joint channels
instead of world-space pins. Rotation changes only the chosen joint; a
translation solves its configured chain once and records the affected local
channels. Previously edited descendants follow later parent rotations.
`scene/ik.rs::EditRequest::joints` applies these channels after animation
sampling and before explicit targets. Local translation deltas preserve root
offsets and shaped proportions. Explicit limb activation removes the
corresponding manual ownership. Native clip authoring saves and
restores this layer and records its affected channels.
`ik_edit/segments.rs` owns visible shaft geometry, canonical terminal tips and
narrow screen-space selection. Real segments select their origin joint.
Endpoint/effector/bend controls, gizmos, foreground windows, Alt camera
navigation and object Edit handles retain priority. One small background hit
widget follows the nearest segment, avoiding large bounding rectangles
intercepting object editing.
`ik_edit/poles.rs` draws active-only bend handles at their real bend targets
and owns bend-target orbits. Their rotation gizmos pivot at the middle joint.
Hand/foot grips and their translation/rotation axes stay at the physical
contact. The four activations choose torso/hip ancestry through
`scene/ik::extended_root`; explicit roots elsewhere remain creator-controlled.
`scene/ik/body.rs` preserves analytic distal bend planes on longer chains.
Coarse reach-shell projections recruit body ancestors beyond local reach;
damped shared-body updates and bounded contact reprojection reconcile
full-strength pins without accumulating partial-weight blends. Alternating
Bento spine offsets retain their animation rather than becoming extra hinges.
The shared gizmo shows translation arrows/planes by default, with no toggle.
Ctrl exposes rotation rings; Shift hides the gizmo for free point translation.
Ctrl wins when both modifiers are held. The grabbed gizmo operation stays
fixed until mouse release if either modifier changes.
Point hit areas take precedence over idle gizmo axes; covered point areas
pass clicks through to the owning control rather than reserving an otherwise
passive background layer.
The default Human display shows the torso/head, arms and legs. Four auxiliary
Bento spine joints have their own opt-in display group; hidden spine pairs
are skipped only for overlay connections, without changing rig transforms.

`scene/anim/legacy_grounding.rs` corrects the native standing/crouching
motions before animation blending and captures native stand-up recovery's
support tilt and descent-dependent ease-in. Its support queries use terrain
and the simulator foot plane without object geometry. The saved Aurora foot
placement option exclusively replaces native leg and pelvis corrections;
ineligible Aurora frames never fall back to the native solver. A half-second
handoff interpolates independent corrections relative to the same current
source pose; source channels retain neither solver's corrections. The native
solver shares the analytic two-segment math in `scene/hand_ik.rs`.

Explicit IK is applied after additive animation and the selected automatic
foot placement, without writing either correction into the held animation channels.
IK Edit suspends automatic foot placement before capturing its frozen source.

## Avatar Studio

Avatar Studio (`avatar_studio.rs`, `app/avatar_studio.rs`,
`scene/avatar_studio.rs`) is a session-local dressing-room presentation,
toggled by the configurable `avatar_studio` toolbar command or the wolf menu's
Build > Avatar Studio entry, before Poser and IK Edit. Both share the same
toggle and active indication. Seated entry uses the avatar's resolved world
rotation through the seat/link hierarchy to frame its front; standing entry
retains the agent's heading.
The seated podium uses the furniture linkset's bounds, excluding sitters and
attachments. Its centre is cached in the furniture root's local frame and follows
that root without a per-frame linkset scan; the camera still focuses on the avatar.
Left-drag orbits; right-drag adjusts the avatar-relative focus height without avatar-height bounds.
Right clicks retain the native avatar and attachment context menus. The shared
10-point right-gesture threshold separates a click from a focus-height drag;
dragging never opens a menu on release. Attachment editing keeps native
left-button selection/manipulator input while the build tools are open.
Middle-button dragging translates eye and target together in the viewing
plane, with a separate smoothed two-dimensional offset. The offset uses
the camera's right/up axes so orbiting preserves screen composition; Reset
clears it. Captured button releases remain owned over UI, and focus loss or
transitions cancel the drag. Native UI and worn HUDs retain pointer ownership.
The wheel changes distance to that focus independently of pointer position.
Studio has no framing zoom bounds or view-plane pan radius; finite-value guards
and a 1 mm numerical eye/target separation keep the camera valid. Reset restores
the initial composition and retains the selected pose and lighting.
The studio bar uses the top islands' shared glass surface and 36-point height,
smaller mouse hints, and Pose / Lighting dropdowns. AO / In-world is the default
pose; T-Pose and A-Pose override only our final joint palette, including worn
attachment anchors, after the ordinary motion and physics update on the same
parallel pose workers. Animation signals and controller clocks continue, so
releasing the override restores the current phase. The shaped rest skeleton is
retained, with A-Pose lowering each straight arm 45 degrees. Leaving the studio
releases the local override.
The Hover control applies a session-only vertical offset to the displayed joint
and attachment palettes after posing. The stage and avatar world transform stay
fixed, and animation keys are untouched; Reset returns the offset to zero.
Studio's optional Animation Editor mode reuses the native IK Edit clip document
and avatar pose preview rather than rendering a second avatar. Its bottom
timeline captures and scrubs bone tracks while the Studio orbit, pan and zoom
remain active. The whole timeline body scrolls vertically so wrapped controls
cannot push tracks beyond the window. Changing the auto-key advance step can be
applied to existing keys as one reversible time-scale around the clip start;
the operation rejects frame collisions and durations over 60 seconds. Timeline
FPS and smooth, linear, stepped or editable Bézier
interpolation are editor properties; eased curves are sampled at up to 60 Hz
within the native per-joint key limit, and authored key times are preserved in
the ANIM format on export.
Optional auto-key records changed joints
once a pose drag ends. Compatible `.anim` and `.bvh` files become editable
native joint tracks, while `.auroraanim` project files preserve editor-only
interpolation and timing.
Final uploads still pass through the ordinary upload inspector for review and
fee confirmation. The editor suspends around that upload flow and reopens the
same draft when the inspector closes. Opening Studio's Animation Editor also
suspends any active Poser session so its early-return pose path cannot bypass
animation key capture.
Each preset's final matrices are translated as one unit so the lowest foot
joint, less the shared sole-height approximation, meets the entry floor. The
conversion uses the actual skeleton model, including mesh pelvis offsets and
root rotation; the stage and camera do not move. Body attachments consume the
same grounded palette, and photo face/eye focus reads those displayed joints.
Photo mode temporarily replaces the ordinary camera with a native camera
seeded from the Studio view (`PhotoSession`), while the Studio scene remains
active. Its pointer/keyboard controls, lens projection, exposure and depth of
field take precedence and the Studio guide hides. Simulator controls retain
the saved world camera and aim. Closing Photo mode restores that camera and
Studio's input ownership; regional origin shifts also move the saved camera.
Studio lighting remains the default. Current environment skips the neutral
environment, studio lights and aurora overrides, reusing the ordinary resolved
local/parcel/region EEP frame, its sky/water textures and live changes. It never
changes the environment selection. The reveal radiance is independent of the
aurora enable flag so it also works with the current environment.
Focus height, view-plane pan and distance ease towards their targets with a frame-rate
independent exponential response. These use a separate render camera; the agent transform and
camera sent to the simulator retain their ordinary ownership. A circular
podium and ocean plane use private meshes and draw records, released on
exit or GPU cleanup. The sky lifts the login illustration's four aurora
curtains and distant ridgelines (`ui/aurora_bg.rs`) onto sky directions in
`common.wgsl`, using the same palette and motion. The normal water and
material reflection paths see that sky too. It is disabled by default in
`SkyParams`, enabled only in the studio frame, and respects reduced motion.
The backdrop and three neutral local lights follow the inspection angle.
The user's own studio lights (`app/placed_lights.rs`) come before those three in
the frame's list and stay where they are put around the podium; the bar's Studio
lights button opens their window. Their spots and softboxes are all that casts a
shadow in the Studio: `FrameParams::projector_shadows_only` draws the projectors'
maps alone, with the sun's cascades empty and nothing traced, as the ray tracer
holds the world that is not drawn. With none of them lit no map is drawn at all.
"Only studio lights" there leaves out the three lamps and the daylight
(`avatar_studio::sky`, a faint glow left), not the current environment's sun.
On a screen too narrow for the whole bar, its mouse hints keep their icons and
tooltips and lose their names (`studio_hints_width`).
The pedestal is a closed, rounded-bevel cylinder with a satin-metal PBR
finish using the renderer's built-in neutral textures. Its supplemental CPU
draw is included in the main view and both water captures, alongside GPU
avatar draws; the reflected camera therefore sees the same solid occluder.
The existing isolation visibility path selects the live avatar and its
attachments without replacing photo choices. When seated, it also includes
the seat's complete linkset and avatars seated on any prim of that linkset,
with their body attachments but not their HUDs. The sorted root set invalidates
GPU visibility when sitters join, stand or change seats; existing hidden render
types and avatar detail limits still apply. The entry floor accounts for the
furniture's rotated bounds so the podium does not intersect its base.
Terrain isolation also clears
the separate classic/PBR terrain lists used by water reflection and refraction,
including offscreen land. Region terrain, water and
particles are replaced by the local stage; native windows and worn HUDs
remain active. Camera restrictions, VR, logout and teleport close the mode.
No simulator object, asset upload or avatar relocation is involved.

`avatar_studio::Transition` delays the camera change until a fully black
frame has been drawn, holds black on the switched frame, then uncovers it.
The final UI shape covers scene, HUDs and windows together for 120 ms out /
180 ms in. A separate visual age holds the avatar white through that fade
and 80 ms beyond it, then linearly restores normal radiance over 850 ms.
`studio_aurora[3].w` carries this temporary white amount; material alpha and
animation clocks remain untouched, HUD shaders bypass it, and the stage's
private records opt out with `flags[3]::STUDIO_STAGE`. Up to 96 analytically
aged, additive GPU billboards drift outwards and fade within 1.2 seconds,
without world emitters or asset loading. Reduced motion skips both reveal
effects; the ordinary particle budget also bounds the burst. Teleport,
logout, VR and camera restrictions cancel pending transitions immediately.

The Studio Animation Editor entry point reuses `ik_edit::clip::Document` and
the existing native clip preview, capture, timeline, history, ANIM/BVH import
and ANIM export jobs. It does not add another skeleton, animation clock or renderer. While the
editor is active the Studio preset override is released so the authored clip
is visible on the live local avatar; the existing Studio view-projection keeps
bone handles aligned with the inspection camera. Closing the Studio-owned
editor ends its clip preview and returns to the Studio's ordinary pose mode.

## Local interactive water

AO quick controls (2026-10-18, the card of 2026-11-27): `ui/ao/quick.rs` opens above the toolbar AO
button (or beside a relocated side-bar button), using the shared overlay and
popup behavior. It is the mockup's Now Playing card: its title with the mini
window's pin (lit while the strip is shown, a click then closes it) and
Settings, the set as a wide picker beside the AO's power, what plays with its
countdown, previous / cycle / next, and tiles for Override sits, Swimming and
Walk on water, editing the same account and movement preferences as the
manager and keeping the selected set's swimming-readiness gate. Its set list
keeps the panel open; Escape/outside clicks dismiss it. The popup and the
persistent `ui/ao/mini.rs` window share the transport, the sit override save
and the swimming gate (`quick::cycle_buttons`, `save_sits`,
`swimming_guard`). The mini window is a one-line strip without a title bar or
close button, on the toolbar islands' glass and height (`Floater::bar_glass`,
`widgets::island_alpha` / `island_border`): what plays now (a click opens the
set list, a right click its menu with Close), then icon buttons with
tooltips. It can be pinned from the popup, toggled from the toolbar, and is
remembered per account; its Settings button opens the manager beside it.
`ui/ao/category.rs` partitions every state
into General, Ground, Jumping, Flying and Swimming, in that order. General
contains Standing, Sitting, Sitting on ground, Standing up, Typing and Always,
with the sitting states immediately after Standing. Ground groups walking/running,
crouching and turns. Jumping orders preparation, jump, fall, soft landing and
hard landing, and initially selects Jumping. Flying orders hover, slow flight,
flight, descent and ascent. Underwater floating immediately precedes
underwater swimming. The editor's
category tabs remember their selected state, follow external state links, and restrict rail
keyboard navigation to that category. The rail reserves vertical arrows and
retains pending focus while scrolling to an offscreen state. Inventory folders
and runtime states are unchanged.

AO water states (2026-10-17): the canonical `Swimming Forward` inventory folder
is the single surface swimming list; `Underwater Swimming` is an independent
list with an explicit surface-list fallback for old sets. Water states share
the ordinary AO editor, groups, tracks and cycles. `ao/bootstrap.rs` plans one
acknowledged consolidation per selected set/session from old crawl/backstroke
folders, moving AO links/containers and preserving source folders and foreign contents.
Original animation items remain untouched. `ao/swimming_tests.rs` covers depth,
loading handoff, list selection and local/observer transition consistency.
A selection that plays is kept for up to three seconds while the next one
downloads; one that is not loaded itself is never held, so the region's stock
motion stays on until the AO's own is there (`ao/loading_tests.rs`).
The AO prefetches four unique assets per frame after an assignment revision.
`AgentAnimationChanges` carries stops/starts in the same bounded reliable
message; the runtime retains the underlying locomotion context when its own
default-animation stop is echoed. Simulator jump/landing control clips remain
active. Missing looping-clip echoes can be repaired every two seconds;
one-shots are never replayed by that repair path.

Local surface flotation (2026-10-17): `movement/water_float.rs` filters the
rendered macro-wave displacement with a short exponential response and a
bounded vertical speed. `app/movement.rs` reads the movement controller's pure
swim intent (or the resolved AO state without a motor): idle surface float,
surface swimming in any horizontal direction enables it, without flat-target convergence,
terrain availability or velocity thresholds. A broad body/water intersection
guard and explicit submersion, seats, dives, entries and departure exclude it.
Inspecting an established surface hold preserves its visual heave while the
motor is suspended. Intent queries do not advance AO animation clocks.
`World::water_visual_dz` supplies this self-avatar-only offset to the common
draw transform and camera frame. Body geometry, posed anchors, attachments,
picking and contact positions therefore agree. Simulator positions, raw
unshifted transforms, saved hover/float settings and bridge targets retain
their existing values. Teleports, region changes, long gaps and seating clear
stale state; leaving the surface or disabling waves settles to zero. Carried
heave is removed from anatomical material velocities so waves alone do not
create splash/bubble streams. Only the macro spectrum drives the body: its
own fine interaction ripples cannot feed back into flotation.


Anatomical contact revision (2026-10-17): `scene/water_contacts.rs` replaces the
single avatar-waterline emitter with seventeen independent fitted collision
ellipsoids: feet, lower/upper legs, hands, lower/upper arms, pelvis, belly,
chest, neck and head. Current shape-adjusted palette matrices place each one.
A water-plane cross-section supplies the local contact, size and displaced
area; shallow submerged motion attenuates with depth. Material velocity uses
the same local point under successive transforms, so a waterline sliding along
a stationary tilted limb cannot create a false wake. Fast vertical crossings
are swept between frames. Each moving part leaves a short fine-atlas trail;
a downstroke/entry or head emergence produces its own small expanding ring and
spray. There is no root-level bow emitter. Only the moving submerged head owns
sparse air, with the existing 1.25 s budget.

Shoreline footfall refinement (2026-10-17): continuous wake pressure uses the
interval's squared speed with bounded high-speed response and linear displaced
area, preventing small overlapping parts and brief animation peaks from making
large furrows at walking speed. Feet use separate lift/contact hysteresis instead
of repeated submerged downstrokes, including an upward heel lift that only
partly emerges. Each descending contact emits one shallow
ring and a low pair of broken water sheets with sparse ballistic rim droplets;
strength follows landing speed, foot area and available water depth. Dragging,
idle wave crossings and dry ground produce no foot slap. The footfall flag
reuses events 7/8, existing draw instances, quality budgets and independent
spray/displacement switches. This is a visual extension of the independent
left/right contact transitions in `LLVOAvatar::updateFootstepSounds`
(`indra/newview/llvoavatar.cpp`), with no sound or movement change.

The CPU contact surface inverts the same Gerstner horizontal displacement as
the rendered spectrum, using the GPU's bilinear bathymetry and shore damping;
a production-WGSL GPU comparison guards all four qualities and shallow/deep
water. Per-avatar sampling is shared across the frame workers, with fine parts
limited to the local water patch. Visibility is rebuilt on the bounded candidate
cadence: native head/upper/lower draw records and the nearest anatomical ancestor
of visible rigged-mesh skin influences select the active parts. Fully hidden
bakes/meshes and HUDs supply no coverage. These are fitted animated volumes,
not per-triangle fluid collisions: unusual mesh silhouettes and partial texture
alpha holes remain approximate. No full mesh skinning, GPU readback, network
message or physical force is added. Independent strike/spray clocks preserve
water displacement when particle switches change. The shared event caps are
64/96/160/192, with two-second part wakes and entry-sheet priority.

Avatar splash refinement (2026-10-17): dives and cannonballs share a radial
entry sheet, with six smaller dive sectors or ten larger cannonball sectors.
Each packet uses two curved, subdivided patches and leaves instances for ballistic rim
droplets even at Low quality. The sheet uses its interpolated normal for
dielectric reflection/refraction and broken translucent coverage; its foamy rim
expands as the sheet falls. Limb downstrokes and body translation emit low,
directed lateral fans instead of radial fountains. Each anatomical contact follows its own posed material motion;
the furrow follows swept world-space contact intervals instead of stamping a
foam V along the latest heading. `water_wake.rs` / `water_wake.wgsl` rasterize
those intervals additively into the lower half of the existing water atlas:
a 32 m local patch at 128–512 resolution (25–6.25 cm cells). It stores slope,
height and restrained breaking foam. The central depression refills while
shoulders and secondary ripples spread outward, staying on the old path after
a turn or stop. Length-normalized kernels keep the reconstructed ribbon stable
across emission/frame rates. One small pass touches only segment bounds;
coarse compute excludes these historical segments. The atlas keeps the existing
scene bindings/samplers, with no surface-pixel event loop or GPU readback.
Fine height displaces the waves' grids, whose 64 m patches take cells by their
distance (12.5 cm by the camera to 32 m by 1 km, `scene/water.rs` `lod_*`),
the vertices morphing between levels (env.wgsl `water_lod_morph`). Fine normals,
refraction, Fresnel and local micro-wave damping reveal the furrow even with
spray/bubbles or contact foam disabled. Foam remains independently switchable.
The same terrain/water-level guards reject dry or mismatched region water.
Spent displacement events expire after integration; droplets, entry sheets and
bubbles retain only their respective flight/lifetime windows. At the quality
event cap, an active dive/cannonball sheet and foam ring take priority over
ordinary contacts, so Low quality retains a complete entry silhouette.

`aurora-render/src/water_effects.rs` and `shaders/water_sim.wgsl` maintain a bounded, world-anchored GPU height/velocity/foam field (128–512 square, 128–256 m extent). A damped wave equation propagates contact impulses; foam advects and decays. The field scrolls by integer cells, clears on region changes/large jumps, and never reads back to the CPU. Bathymetry is sampled in parallel into a shared 64-square snapshot. The master switch and per-effect choices are in Preferences › Aurora › Water (`WaterEffectsSettings`), independent of GTAO and the existing planar-reflection controls.

`aurora-render/src/water_sea.rs` is the wind's sea of the geometric waves: `SeaDriver` eases the wind (Aurora Weather's while its wind blows, else the region's at the camera, `App::sea_wind`) and integrates each swell train's phase, anchored on the camera, once a frame in `Scene::update_water_effects`; the resulting `Sea` reaches the shaders in the water-effects uniform (`WaterSea`, `water_sea` in `shaders/water_spectrum.wgsl`) and every CPU sampler (`surface_level`: buoyancy, contacts, camera waterline) through `DrawLists::water_sea`. Open-water trains hand over to a depth-driven shore train that shortens, steepens and breaks. The region's `wave1`/`wave2` normal-map scroll is unchanged. The sea grid: `scene/water_shelter.rs` bakes 128 cells over 512 m around our avatar (the camera when it is far from it; `WaterGround::sea`, following it in 64 m steps, baked with a margin so a cell keeps its value as it moves, and again only when its prims, the lee or the ground change): the wave depth (smoothed, land below 0, so no step of the bed or region edge raises a wall of water) and sheltered water, a calm and an underside clearance per cell from the static prims at the water (`Scene::moves_for_shelter`, the rain shelter's rule, leaves moving and physical ones out, holds out for 2 minutes a prim seen moving, and keeps a prim that drops out unmoved, as the region sends objects again when the view turns; a new grid fades in all of the old one, its depth and shelter included). A prim stands there as its box; the meshes by their real shape, from the shore map (`aurora-render/src/water_shore.rs`: the meshes of the shelter drawn from just under the water looking up over the grid at 25 cm a texel, `fs_shore` in object.wgsl writing the nearest face's height and whether it faces up, which says the view began inside a solid that crosses the water, or down, an underside; reduced to the grid's cells by `shaders/water_shore.wgsl` and read back a few frames later, asked through `DrawLists::water_shore` and answered in `Renderer::shore_maps`; a new grid waits up to a second for it, the first one bakes at once with the boxes). It sits under the 64 bathymetry rows of the same texture (`water_fx_sea`), so the shaders and the CPU samplers (`WaterGround::sea_point`, `SeaPoint`) read it alike. The grid also refracts the main swell: fast marching (the eikonal |∇travel| = refraction index, from the edges it comes in by) gives each cell how far the swell has travelled, so in the shallows its crests slow, shorten, turn to face every shore and wrap round islands, and in open water it stays the open sea's plane wave; looking back up the swell, land casts an island shadow that dims it downwave. Both sit in the sea grid's z/w (`water_fx_sea_at` reads the travel's gradient as the swell's local wave vector). The swell grows in the shallows, is capped by the depth, breaks by the beach's surf similarity (spilling, plunging, crashing) and runs up the sand as swash; where the swell does not reach (a lake, a closed cove: `lake_share`), the main wave is the wind sea's own instead (`Sea::main`, `water_sea_main`: the chop's fetch-limited peak running downwind, `Sea::lake_wave`, which lines up as the water shoals and takes over from the chop there, so a lake's downwind shores get their surf and swash); the shorter wind chop is a spectrum (`aurora-render/src/water_fft.rs`: JONSWAP or Phillips, two tiles of 128² for the open sea and a third for the lakes, a JONSWAP sea grown over 800 m that takes over where the sea grid finds a short fetch, `ocean_weights`, brought back by inverse FFTs on a worker thread and its two helpers a frame ahead, with the foam their folds leave, lingering and riding the crests), the whitecaps as many as the wind makes (`whitecap_coverage`, Monahan's share, their folds measured on the sea drawn by `whitecap_folds` into `Sea::foam`), its maps uploaded under the sea grids (`water_fx_ocean`) and carried to the CPU samplers by `WaterGround::ocean`, capped by the depth; `aurora-render/src/water_ocean_gpu.rs` (`shaders/water_ocean.wgsl`, `water_ocean_mip.wgsl`) works out finer maps of it on the GPU each frame from the spectrum the CPU lays out (the short tile at 256², the same waves, and a 5 m tile of ripples), their slopes and folds with their mips (the foam the crests leave is the CPU's alone, `Ocean::linger`), which the surface reads per pixel (frame group binding 36, `water_fx_fine`); the surface's detail is read where its water lies before the waves move it (`WaterOut::rest`), and its foam through the foam texture (`scene/water_foam.rs`, assets/water, CC0, a bindless slot in `RainLook::water_foam`); `scene/water_spindrift.rs` sends spray off breaking crests in a strong wind (`WaterEvent` kind 12); the Stylized style keeps three crossing plane waves instead. Waves crash on what stands steep: `scene/water_crash.rs` finds, near the camera, the faces of static prims through the water and the steep shores of the ground turned to the swell, follows the swell's phase there (`Sea::crest_phase`) and sends a burst of spray (`WaterEvent` kind 9: fanned sheets of water tearing apart, and droplets) and the white water it leaves (kind 10: foam spreading at the foot, water streaming down the face), drawn by `water_crash_particle` and `water_crash_color` in env.wgsl, as each crest arrives; on steep ground the swell also stands up the face (Sea::local's `wall`). The Sea section of the Aurora Weather window (`weather/sea.rs`, `ui/environment/sea.rs`) chooses the wind and shapes the sea through `SeaTune` (swell, chop, fetch, crests, foam, style, the height limit, and the Extreme waves catch). Floating objects: `scene/water_ride.rs` picks the physical linkset roots at the water near the camera and samples the sea at their hull's centre, bow, stern and sides; `movement/water_ride.rs` eases their heave and tilt (render only, like our avatar's `water_float.rs`), applied to the root in `Scene::object_transform_in` so the linkset and its sitters follow, and `Object::render.rides_water` keeps them in the scene's moving set while they ride. Wet avatars: `scene/avatar_wet.rs` (after Radiance's wet look) keeps, for each avatar near the camera at the water, eight cells of wetness per joint and attachment point along the water's up in the joint's frame, run as the anchors are written (`Scene::update_anchors`) and sent as they change to a fixed buffer of 32 blocks (`AVATAR_WET_BLOCKS`, records group binding 5); the avatar's water palette entry (`AVATAR_WATER`, right after the snow's block) carries the water line around it and its block. `vs_main` mixes the cells of a vertex's joints by its weights (`avatar_wet_memory`), `scene/avatar_drip.rs` drips water off them from the wet memory (`WaterEvent` kind 11, drawn by `vs_water_particle` and `water_drip_color`), and `avatar_wet_on` darkens what the memory or the water line wets and makes it shine by what its material says it is (matte: soaks it up; smooth: sealed, with beads of water laid over the body at rest, `VsOut::rest`; see-through: hair and fur). `scene/water_bed.rs` eases the ground under the waves round the camera, so that ground loading in does not drop or raise the sea at once. `scene/water_land.rs` says what stands for the land that has not come: the heights Far Terrain kept of the region (`FarTerrain::heights_around`), else the land it draws of a region never visited (kept with the coarse map below, every 8 m), else a calm sea until our own region's land is there after an arrival, else open sea until a region's land has come as a whole.

The land round the camera, coarse: `scene/land_map.rs` keeps, once a frame, the lowest and highest ground of 16 m cells over 2 km (the connected regions' land once whole, else the heights Far Terrain kept, else the land it draws of a region never visited, not that one's sea), and two things read it. The far sea (`scene/water_far.rs`, `WaterGround::far`, rows 1920 on of the bathymetry texture, `water_fx_far`) gives the waves past the sea grid their depth and exposure, baked on a worker by the sea grid's own `exposure`, so they end at distant shores and calm behind distant land; the sea grid's rays go on over the same land and its edge turns into it. No refraction, surf foam nor swash out there. And `Scene::follow_land` tells `scene/water.rs` which 64 m patches lie well under land that is drawn, real chunks or the Far Terrain patches the last frame really drew (`FarPatch::shown`: one asked for waits for its pipelines and its upload; `land_map::Cover`): those are not drawn where the land goes on unbroken from the camera to them, with no step between two sheets of it, as it has no sides (all of them are again from under the ground, with the terrain hidden or with the second camera window open; in a headset the far land hides none).

`aurora-render/src/water_optics.rs` schedules a reduced-resolution exterior
colour/depth view only when the submerged camera's field can contain a Snell
window. Its wider auxiliary frustum contains opaque/masked air geometry missing
from the main image. Its apparent eye depth follows the central refraction
angle; two depth reprojections refine parallax in `env.wgsl`.
Low/Medium/High/Ultra use quarter/three-eighths/half/three-quarters
linear resolution. The capture reuses reflection pipelines and the existing
water draw bin, whose GPU candidates are the union of reflection/exterior
frusta; each pass raster-clips to its own view. It renders neither water nor
new shadow/GTAO passes and adds no readback or main-scene copy. The source has
no water fog, so only the true eye-to-interface segment attenuates it. GPU
Water timing includes this capture and the interface depth prepass. Physical
Fresnel/total internal reflection remain intact. This single exterior depth
view improves offscreen coverage but does not resolve transparent layers or
all disocclusions around nearby geometry.

`scene/water_effects.rs` selects nearby object footprints and displayed avatar joint contacts with bounded counts. It emits local events from actual displayed motion, rejects teleports, and retains events only through their effect lifetime (at most three seconds). The renderer evaluates droplet/bubble trajectories on GPU; submerged particles enter the refraction source before water, airborne particles follow the water. No simulator commands or forces are generated. Terrain, static and moving object foam, crest foam, ripples/wakes, caustics, geometric waves and physical Fresnel/absorption have separate switches. Coarse object footprints approximate arbitrary meshes; custom mesh/prim water is not inferred as a water volume.

The scene's water tiles share quality-dependent grids near the camera and flat quads at distance; all use the same world-space wave phase. Caustics light receiving opaque surfaces before water fog/refraction. The opaque prepass and its GTAO input remain unchanged. `demo_water.rs` is the offline `AURORA_DEMO_WATER` scenario, using ordinary synthetic object updates.

Water realism revision: `water_spectrum.wgsl` shares the metre-scale Gerstner derivatives and periodic capillary spectrum between the visible surface and `water_caustics.wgsl`. Refracted triangles accumulate conserved source-area light into one 256-square HDR map, with the analytic optical Jacobian smoothing triangle density and a finite focus width limiting peaks. RGB encodes three receiving depths; opaque receivers sample it with depth interpolation, sun projection, extinction and shadows. Nearby water tiles subdivide into 64 m patches, preserving shared boundary phase while distant parents stay quads. Sub-grid limb/contact waves affect normals; the finer avatar atlas also displaces close geometry. Zero-volume contact impulses, divergent hull wakes and stern foam feed the bounded simulation. Shore fronts follow bathymetry; actual opaque-depth intersections refine proxy foam, with filtered continuous coverage and wet terrain at the shoreline. Foam uses a world-stable integer hash, four-tap cubic reconstruction and a known-obstacle mask to avoid regular pore lattices, grid contours and false terrain contacts. Displacement events are distinct from short impact/downstroke spray; only a moving submerged head releases a sparse air packet. Particle emitters are packed before particle-free displacement events, with newest-first budget priority. All effects keep their existing independent controls.

Surface-motion/underside revision: an avatar body-waterline contact is derived from its displayed feet/head envelope, so horizontal run/swim motion still drives local part trails and modest spray with flat custom poses. Dry bodies and bodies well below the surface have no such emitter. Horizontal poses include body thickness and near-surface wrists; the sampled submersion attenuates their wake, and submerged bodies cannot throw bow spray from depth. Head air remains bounded and idle-suppressed (2–4 bubbles per packet, minimum 1.25 s interval). Water fog clips rising underwater rays at the water/air exit. The underside retains quality-bounded reflected submerged rays against the existing opaque depth/color (12–30 steps, fixed 200 m range, four hit-refinement steps); source fog is removed before applying the actual surface path once. Transmission uses the reduced exterior capture described above, with screen-space reconstruction as a fallback when that capture is inactive. A blurred bathymetric bottom-radiance projection stabilizes terrain reflection, with water scattering when no submerged source is visible. Reflected sharp geometry remains screen-space limited; the exterior capture is also a single-depth approximation. The Fresnel switch controls Snell/Fresnel behavior; disabling it retains transparent baseline transmission. Refraction and dielectric Fresnel follow [PBRT, Specular Reflection and Transmission](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission).


Water interface revision (2026-10-18): the actual displaced mesh uses hardware
near-depth clamping, with a perspective-preserving fragment-depth fallback
near water on unsupported adapters. A depth-only GPU prepass chooses the
closest wave interface by monotonic view distance, including inside the
normal near plane; water shading samples this separate single-sample depth
while preserving the opaque scene depth for submerged alpha geometry. The
prepass reuses the indirect water draws, runs only with displacement, and is
included in GPU Water timing. Opaque optical segments retain immersed
endpoints from either side of the camera-local boundary; interface hits use
the actual known water segment and undo source fog before refraction.
Coloured attenuation follows water distance without a camera-depth fade,
and submerged lighting stays consistent across camera crossings. Sky/EEP
parameters and physical swimming remain unchanged.

Water action presentation (2026-10-17): `movement/water_jump.rs` predicts a
bounded native jump from the current velocity and terrain, with the existing
scene picking hierarchy rejecting known solid walls, decks and roofs. A jump
alone retains its ordinary pose. A fresh descent edge within 450 ms of the jump
signal arms configured dive clips toward a clear deep-water landing; a second
edge switches to the optional cannonball. A later descent edge can also arm the cannonball directly
while airborne above water, without a previous jump or predicted landing, but
never in flight: Down in flight only flies down, as in Firestorm and Alchemy
(#4476), and a cannonball from the sky starts once flight is left. Flight,
teleports, bridge loss, seating, lock and suspension cancel any water jump. No fall force or avatar
relocation is introduced. Bridge protocol 1.25
adds passive modes 11/12 carrying only height and a bounded action nonce; native
controls pass through, repeated requests cannot renew an action's deadline,
and existing acknowledgements report states 12/13/14. Dive observation lasts at
most five seconds; cannonball observation allows a bounded 120-second long fall.
Arming permits unknown terrain and shallow water, rejecting known dry terrain;
the entry burst still requires actual body contact over sufficiently deep water.
The AO remains the sole
AgentAnimation owner. Actual posed head/feet/hands/pelvis determine first water
contact and one bounded local spray/ring event. Recovery temporarily suppresses
priority-six AO replacements so the supplied priority-five entry can finish.
The keyframe controller follows LLKeyframeMotion::setStopTime: loop tails play
before ease-out, including a zero-length held loop with a full authored outro.

The eight original water states still gate the swim motor. Independent
underwater forward swimming, dive jump, dive entry and cannonball bring the
visible catalogue to twelve. Horizontal input uses one surface state or the
underwater state according to depth, with ordinary AO list/cycle selection.
Old style assignments are consolidated into the surface list. Jump presentation requires its configured, decoded optional clips;
no bundled asset is used as an online fallback. `ao/water_demo.rs` is an explicit
offline-only read-only native pack decoder, ephemeral catalogue and trajectory
fixture. `scripts/author-water-cannonball.py` authors the body-only native clip
for that fixture and human-controlled import later; it has no upload API.

Cannonball recovery uses the configured native loop phase at actual stop time,
including the remaining intro if PageDown arrived just before impact. Repeated
PageDown presses during one airborne action neither renew its deadline nor restart
the pose. The impact reuses the particle pass: each of six dive or ten cannonball
radial packets spends two instances on curved, torn crown patches, leaving the
rest as droplets. Foam/ripple injection stays in the existing bounded compute
field. The underside floor fallback approximates a rough multiple-bounce lobe
continuously across grazing ray directions, avoiding alternating blue holes.

Water walking (updated 2026-10-23): `movement/water_walk.rs` supplies a separate,
per-account opt-in physical support controller. Bridge mode 13 steers toward
native water height plus half the avatar height, with collision-aware targets
bounded to 1.6 m; it uses ordinary 3.2/5.13 m/s walk/run speeds. Descend selects
Crouching at rest or CrouchWalk while moving, with the existing ground crouch
speed of 1.2 m/s taking priority over run. Bridge 1.27 keeps water support during
Descend and caps speed directly from captured controls before the next viewer
command. It releases for dry terrain, flight, seats, suspension or bridge loss.
Movelock retains its normal anchor ownership. Ascent at the supported surface
starts a 2.5-metre, 1.25-second commanded jump in bridge 1.32 mode 13,
tuned by human simulator feedback between the initial 1 m and native-sized 4 m
targets. A nonzero action ID
and jump height distinguish it from ordinary support; retransmission never
renews the trajectory. Collision-aware targets preserve directional movement
and walk/run speed. The viewer keeps one continuous Jumping AO signal through
ascent and descent until actual landing (three-second timeout), suppressing
native Falling locally and for observers through the ordinary AO owner. This prevents repeated
jumps from a held key. A tap performs the water jump, and holding Jump for at least 0.5 seconds
takes off into flight; another script's Up hold still blocks automatic flight. Crouching may start
a jump, but a
submerged avatar must first reach the surface. The bottom-toolbar `water_walk` button and Movement
switch share this preference. Existing nonempty custom bars receive the button
once; deliberate empty bars, side placement and later removal are preserved.
The ordinary AO standing/walking/running/crouching selections, groups and cycles own
local and AgentAnimation playback. Disabled/paused/missing AO slots use standard
motions through that same owner, with stock ownership removed immediately on
release. The visual wave follower accepts these supported ground states too,
including while Descend is held. Acquiring support counts as grounded for water
gestures immediately, preventing a crouch from arming a cannonball.

Bridge 1.24 deepens the surface descent goal to `-max(height/2 + 1.1, 1.8)` m
relative to water. Modes 7/8 share a bounded 4–6 m/s vertical speed limit,
with proportional braking near the goal and a combined target budget independent
of horizontal swim speed. Ascent ramps at 8 m/s²; explicit descent responds
immediately, like the former dive motor. The existing control gestures,
collision steering and command watchdog remain authoritative.

Water response follow-up (bridge 1.25): a captured surface-mode Down edge
selects the bounded dive goal directly in `surfaceDive`, before waiting for
HTTP. It clears the old surface target and executes on the same control event;
descent uses a 0.12 s target horizon/response with the existing speed and distance
bounds. A one-second guard prevents an older in-flight surface refresh from
undoing that edge; explicit return/release commands take precedence. Controls
do not renew the HTTP watchdog. The viewer preserves recent acknowledged capture
across compatible motor transitions, including superseded HTTP refreshes, while
still sending immediate release even when it matches an older idle acknowledgement.

A water-origin ascent hold suppresses native AutomaticFly until release, even
after reaching land. A reachable platform takes precedence over flight at the
surface hold threshold; open-water deliberate flight remains available. Water
jumps retain an explicit nonflying end state, and an old pre-swim flight flag is
never restored onto measured support. Native jump signals refresh the early
dive-gesture window so server delay does not consume it before the jump begins.

`world/received_items.rs` files only newly observed inventory offers when the experimental preference is enabled. It waits for legacy owner names and acknowledged ordinary folders below `#Aurora/Received items`, moves direct offers by their delivered item/category ID, and supplies the exact destination in direct and scripted acceptance buckets. Refusals cancel pending moves; disabling or failed folder/name resolution preserves acceptance through its original system destination. Fully fetched empty sender folders move to Trash while filing is enabled; pending deliveries protect their destination. The Received inventory view joins FT_INBOX (presented as the first MarketPlace folder) and the sender-folder subtree with view-only parents, preserving server Marketplace membership. `ui/inventory/received.rs` caches unread delivery IDs by inventory generation for the compact tabs and wide sidebar; sender containers and nested gift contents are not deliveries. Its known/unread UUID sets persist in `accounts/<agent>/received-<inventory-root>.json`, outside the disposable cache; `received/storage.rs` performs ordered atomic writes and reads off the frame thread. The first complete snapshot establishes old history without a red badge, fetching only the delivery containers, including while the inventory window is closed. Exact direct receipts and scripted destination snapshots preserve arrivals during that baseline. Displayed search results acknowledge individual items/categories; reads survive logout, and a new UUID arriving online or offline counts even when its asset creation date is old.

`ui/avatar_render_settings.rs` owns the virtualized, filterable display-exceptions
window and its resident picker. `app/avatar_render_settings.rs` resolves names with
RLVa privacy and shares batch edits with the avatar menus. The existing
`Settings::render_exceptions` remains the persisted source read by complexity
rules; distant residents need no scene object to be edited.

Inventory link icons resolve target metadata through the existing cycle-safe
`world/inventory/actions::original` helper. `ui/inventory::inventory_item_icon`
shares target-type artwork and tint across inventory rows, details, properties,
thumbnail pickers, share dialogs and Marketplace listings. `ui/icons.rs` embeds
the `assets/tabler-icons/**/*-link.svg` variants and rasterizes their dark
shortcut outline as a transparent cutout in the theme-tinted mask.

Inventory categories (`ui/inventory/category.rs`) are the one table of each
kind of content's Tabler symbol, its folder types (LLFolderType), its type
filter bit and its icon names (the Legacy Viewer's `Inv_TexturesClosed`…):
item icons, system folder icons (`tree::folder_icon`), folder links, the Aurora
sidebar and the type filters read it, and `ui/icons.rs` derives its item
aliases from it. The system folder icons are SVGs generated by
`scripts/generate-inventory-icons.py` (Tabler's folder with the symbol cut out
through a mask, committed in `assets/icons/aurora/`), so a skin replaces them
by name; a skin's Legacy-named image of the same folder (`Inv_LookFolder*`,
`Inv_Sys*`, `Inv_Folder*`) wins over Aurora's own when the skin has it
(`category::skin_image`, applied by `Icons::load`). `Icons::sized` draws an icon larger than 1.5x its 64 px raster from a
192 px copy rasterized on first use (`Icons::large`, gallery tiles and the
details picture): the egui renderer has no mipmaps, so one raster cannot
serve both sizes. In rows, `category::row_icon_size` draws folders half as
large again as the 16-point icon slot (their Tabler margins keep them in
the row), so the symbol is legible without changing the row height.

Avatar impostor pictures (`scene/impostors.rs`, `aurora-render`): only visible
avatars allocate or refresh tiles. Who is visible, for these pictures and for
the fully rendered places, and where a picture is framed and its card stands
follow the drawn body (`ObjGpu::body_place`, `body_in_view`), not the avatar's
position: a dance or a seat can draw it metres away. For the places alone, what
it wears further out counts too (`scene/worn_reach.rs`). Offscreen cached pictures expire after five
seconds and are reclaimed immediately under pressure. The renderer grows an
array atlas from one to four 64-tile pages (32 to 128 MiB), preserving existing
pictures by GPU copy. The two-capture frame budget and full-avatar limit remain
independent. Pending or over-budget avatars draw neutral silhouette cards rather
than disappearing; cards have a dynamically sized instance buffer.

`build/linking.rs` follows LLSelectMgr::enableLinkObjects / linkObjects: full selection properties and effective rights are checked before sending, with permanent-object, region, owner, RLVa and animated-mesh limits shared by both layouts and the object menu. Scene mesh-header estimates are refreshed before editor input. `aurora-net::build::link_batches` retains the root in every 254-object packet; confirmation accounts for later batches preceding earlier children. OpenRegionInfo supplies the region link limit; SimulatorFeatures supplies the animated-object triangle budget.

`imports/attachments.rs` keeps private texture/material preview bindings on inventory attachment identities across re-rez; child geometry and transforms disambiguate parts independently of arrival order. The saved library order drives the texture picker's newest-first sort.

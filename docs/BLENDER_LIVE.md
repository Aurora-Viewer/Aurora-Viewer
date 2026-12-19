# LiveMesh

LiveMesh sends rigged mesh edits to your own animated avatar and static
mesh edits to local world objects or attachments in Aurora. You can sculpt,
move vertices, paint weights, edit UVs, adjust shape keys and geometry modifiers,
and see the result without saving or uploading. The preview is local: other
residents do not see it, and it does not create inventory items or charge an
upload fee.

## Static objects (plug-in 0.13.0)

LiveMesh accepts rigged and non-rigged mesh selections, including a mixture
in the same synchronization list. Connect with the selection or use **Add
selected meshes**. A static mesh needs neither an armature nor vertex weights;
shape keys, geometry modifiers, UVs and live materials still work. Geometry is
expressed in metres, retaining authored rotation/scale and ignoring the object's
Blender scene translation; linked children retain their offsets from the root. An existing rig without valid weights remains an
error rather than silently turning into a static object.

With plug-in **0.14.0+**, adding several static meshes at once creates **one
linkset**, even when they have no Blender parents. The active selected static
mesh becomes the **root**; if the active object is rigged, the first static
entry is used. Each mesh keeps its own geometry, materials, relative position,
rotation and size. Rigged meshes stay outside these static linksets.

With plug-in **0.14.1+**, click a name in Blender's synchronization list to select
it. **Ctrl-click** (Cmd-click on macOS) adds or removes individual entries;
**Shift-click** selects a range in the displayed order. **Group** groups only
the selected static entries, using the active selected entry as root.
**Ungroup** on a selected root makes its entire linkset independent. On selected
children, it detaches only those children and keeps the other members linked.
Select any member and click **Make root** to change the root of its complete
linkset. These operations do not change Blender parents or object transforms.
Removing a root from the list promotes a remaining member. Groups survive
save/load, renaming, list reordering and Undo/Redo.

Existing entries without an explicit group still follow Blender parenting:
the highest synchronized static mesh parent is the root, including through
intermediate empties. Explicit grouping overrides this hierarchy; Ungroup also
keeps parented meshes independent in Aurora. The source list groups the prims under one
root, numbered #1, #2 and onward, with an object/prim counter matching the build
tools. Clicking Edit uses the whole linkset by default. Enable **Edit linked parts**
in the normal build tools or object context menu to select a child alone.
All static draw prims, including extra material batches, are direct children
of the same root rather than nested objects. Rez, drop, derez, body/HUD attachment
and detach apply to the complete set, even when
requested from a child. Unparenting inherited groups or using Ungroup creates
independent previews and preserves their current placement. Paused or absent
roots are not referenced. Linksets require the viewer's `object-links` capability.

Static objects initially appear on the floor two metres in front of your
avatar. In Aurora's **LiveMesh** window, click the object's row: it opens in
place, under its Quick look, with where the object is and **Edit**, **Drop
to ground**, **Derez**, **Attach to** a body point or **Attach to HUD**. **Detach**
removes a worn preview; **Rez** brings it back. Derez/detach keep the source in
the list and subsequent Blender edits never rez it automatically. A Derez,
Detach, Drop or Attach happens at once and shows a toast under the summary
card for 8 seconds, whose **Undo** puts the object and its prims back where
they were. Made from the world's menu while the window is closed or
minimized, the same toast shows over the world, above the toolbar. The card's
eye remains independent. **Stop** clears all session previews and placement.

**Edit** uses the normal Aurora translation, rotation and size tools, with the
same controls for body attachments and HUDs. Right-clicking any prim opens the
ordinary object context menu, with Edit, Edit linked parts, Inspect and supported
local attachment/removal actions.
Inspect shows one object with its separate root and linked prims. Link/unlink
authoring remains in Blender's synchronization list. Numeric
position, rotation and size are also available below the source list; attachment
positions use the attachment point's local frame. Dropping a body attachment
retains its current orientation and horizontal location, resting its rotated
bounds on the supporting floor or terrain below it. Elevated platforms and
skybox floors are picked from scene geometry. Dropping a HUD places it in front of the avatar.

Placement survives renaming, source reordering and live geometry/material
updates. Size edits act as a multiplier over subsequent Blender dimensions.
Render batches for extra materials stay part of one local source. Import/LOD
preparation also accepts static sources, through the existing explicit importer.
The optional `static-meshes` handshake feature protects older viewers: update
Aurora if the plug-in reports it cannot preview non-rigged meshes.

These objects remain local previews visible only in your viewer. They are not
uploaded, saved in grid inventory or simulated by the server; no physics or
script is started. Rigged sources continue to follow the avatar as before.

## Install and connect

1. In Aurora, open **Build → LiveMesh**. In the **Setup** tab, click **Install in Blender**
   and select Blender's executable (`blender.exe` on Windows). Aurora checks only
   this executable, installs and enables the matching bundled plug-in, and shows
   the current step followed by a completion message with the Blender version.
   To list all installations instead, click **Search for Blender**. It shows
   each executable's version, path and installed Aurora plug-in version. Click **Install**, **Update** or
   **Enable** on the desired row. Aurora chooses the compatible bundled package,
   installs it and saves its enabled state in that Blender profile.
2. If Blender is already open, restart it when convenient to load the updated
   plug-in. Aurora never closes its windows or changes your scene. **Search for Blender**
   rescans installations. **Install in Blender** also supports custom or portable
   locations and remembers the selected executable for later searches. It never
   searches or launches other Blender executables. Standard application folders,
   common portable folders, PATH and Windows application registrations are
   searched without recursively scanning your disks. Removable drives are added
   through **Install in Blender**, avoiding empty card readers during
   detection. Prior Aurora package files and `userpref.blend` are preserved under the selected profile's
   `aurora-backups` directory; failed installation restores these files. Newer
   plug-in versions are never downgraded. Multiple executables of the same
   Blender major/minor version can share one profile.

   For installation on another computer or manual control, expand
   **Manual installation (ZIP)** and click **Save Blender plugin**. The viewer
   bundles both matching formats; no source checkout, download or external Python
   installation is needed. Install the ZIP matching your Blender version:
   - **Blender 4.2 or later:** choose the **extension** package in Aurora.
     In Blender, open Preferences → Get Extensions → the top-right menu →
     Install from Disk, choose that ZIP, and enable it. Allow its network
     permission: it communicates with `127.0.0.1` only.
   - **Blender 2.93–4.1:** choose the **classic add-on** package in Aurora.
     In Blender, open Preferences → Add-ons → Install, select the ZIP,
     then enable **3D View: Aurora LiveMesh**. Keep the ZIP intact.
3. In Aurora's **LiveMesh** window, click **Enable preview** on the summary card above the tabs.
   The plug-in finds the preview's key by itself (see "Wire protocol v1").
   The default port is **17655**. Change it in both applications if another
   program is already using that port, or to preview in another viewer.
4. In Blender, open the 3D view sidebar (`N`) → **Aurora** → **Live**, then
   **Connect to Aurora**. No object selection or rigged mesh is required.
   To preview meshes, select them and click **Add selected meshes** at any time.
5. Edit your mesh. **Automatic updates** is enabled by default, with an
   **Interval (seconds)** of **2**. Larger meshes can take longer to capture
   and prepare. Aurora supplies the
   animation and avatar shape, independently of Blender's current pose.

Automatic captures wait for a short 150 ms pause during mesh editing, sculpting
or painting, so a continuous editing gesture is not interrupted by capture.
The chosen interval remains the minimum delay between captures. **Update now**
still captures immediately, and animation playback does not wait for this pause.
With a current viewer, geometry and the strongest four skin weights are prepared
in bulk as detached byte buffers; the socket worker encodes these directly.
Meshes without shape keys or enabled modifiers other than Armature are read
directly in their rest state, avoiding a temporary object and a scene evaluation.
Other meshes retain the evaluated export path. Material-only changes reuse the
captured geometry.
Geometry edits still rebuild the mesh at each retained update; all changes
currently send a complete snapshot, with compression on the socket worker.
Idle connection feedback redraws only the sidebar when its content changes.

If an object cannot be exported or sent, its list row shows a warning button.
Click it to open the full error and object name, then **Copy error** to copy
all details to the clipboard. Object errors do not fill the top of the sidebar.
The other valid objects continue to update. Fix the reported problem and use
**Update now**, or wait for the next automatic capture, to retry. The entry stays
in Blender's list; failed sources are omitted from that preview snapshot. Import
and LOD preparation still require the complete requested source to be valid.
With plug-in 0.16.0 or later, Aurora's **Objects** tab shows the same warnings:
an object whose textures Blender could not read keeps its row, with an amber
dot, and its opened row has an amber "Textures skipped, plain color shown"
line and Blender's reason; an object Blender could not send has a card of its
own under the rows, "Not in the preview", with the reason (an export error,
or over the transfer limit).

The four navigation buttons keep the sidebar focused on one task:

- **Live**: connection, automatic/manual update controls and the synchronized-object
  list. **Connection settings** is collapsed by default and holds the port and coordinates.
- **Skeleton**: bone visibility and display options. Expand **Create an SL avatar**
  to create a starter rig and optional test T-shirt.
- **Controls**: hand/foot IK, root/COG controls and independent classic/Bento eye targets.
- **Weights**: separate sections for automatic weights, donor transfer and cleanup.

The **Avatar rig** selector is shared by Skeleton, Controls and Weights. Navigation
belongs to the window manager, stays outside the scene's mesh/settings data,
and defaults to Live on a fresh session.

New starter rigs face **Blender -Y**, like Avastar, with the arms along X.
**Coordinates → Automatic (Avastar / SL)** is the default. It detects each
armature's rest orientation and converts its mesh, normals and joint binds to
Second Life's +X axes together. Imported compatible Avastar rigs do not need
Aurora-specific bone properties. Older Aurora +X rigs and -Y rigs can share one
live list without rotating the Blender objects or editing their weights.
The explicit **SL / Z up** and **Blender -Y forward** choices remain available
and retain their saved values. If an older scene explicitly selected native
coordinates for an Avastar rig, choose **Automatic (Avastar / SL)** and click
**Update now**. Existing scenes and skeletons are never rotated automatically.
See [Avastar's coordinate conventions](https://avalab.org/avastar/300/reference/usermanual/advanced/foreign-rigs/).

Some rigs, body dev kits in particular, bind their meshes in a rest pose other
than SL's T-pose (arms lowered into an A-pose) and on a shape that scales some
bones. Each bone keeps that bind pose in its `bind_mat` property, with or
without Avastar installed ("no add-on" kits included). LiveMesh and
**Import / LOD** undo its rotation and scale the way Blender's and Avastar's
Collada exports do, so meshes rigged to the kit sit where they do after a
normal upload. A bone without its own bind data follows its parent's rotation.
An Avastar rig with **Use Bind Pose** and no bind data at all is undone from
each bone's default rest pose, as Avastar's export does. If the rest pose was
edited after binding, the stale bind data is ignored and the bones' rest
positions are used as they are.

**Automatic updates** sends changed geometry, weights, UVs, materials and list
membership at most once per configured interval (**0.1–3,600 seconds**). Idle
scenes send no repeated snapshots, including unchanged texture-paint content.
The interval is expressed in seconds independently of Blender's frame rate.
Uncheck this option to work in **manual mode**: edits remain pending until
you click **Update now**. This button captures immediately while connected,
bypassing the interval and resending even unchanged content. During the
connection handshake, its request waits until Aurora is ready. Connecting
always sends an initial preview, including in manual mode. The interval and
automatic/manual choice are saved per scene in the `.blend` file.

The **Synchronized objects** list is saved with each scene in the `.blend`
file. **Add selected meshes** appends mesh objects without duplicates, keeping
existing entries and their enabled/paused state. You can prepare the list before
connecting. If it is empty, **Connect to Aurora** adds the current mesh selection
for convenience; an existing list is used independently of the current selection.

Each row has a selectable name, a synchronization chain toggle and a remove
button. Selected names are highlighted; the counter below the list shows the
selection size. Turning synchronization off removes the object from the
Aurora preview while retaining its list entry. Turning it back on sends its
latest geometry, weights and materials. Clicking a name only selects entries
for the list actions; it does not change the preview or the scene's 3D selection.
Paused entries can also be selected and grouped. The remove button
removes the entry and its preview, preserving the Blender object. Disabling or
removing every entry sends an empty preview. Add/remove and grouping support Undo/Redo.
Renaming updates the displayed name and keeps the same object reference.
Deleted objects are pruned at the next live tick or list operation.

Disconnecting retains the list and pause flags. Loading another file stops the
connection and restores that file's saved list. During a connection, switching
scenes schedules the new scene's enabled entries according to its update settings.
**Update now** also retries the current enabled objects after an error. List
changes respect the update mode and interval; in manual mode, click **Update now**
to publish additions, pauses, resumptions, removals or grouping changes.

The add-on reconnects automatically when Aurora becomes available again,
resending its latest snapshot. Disconnecting Blender leaves the last good
preview visible. Aurora's **Stop and remove** closes the listener and removes
the preview; **Remove meshes** (in the folded **Connection** section of the
**Setup** tab) withdraws all current objects until restored.
Closing the window keeps the bridge active. The listener is
off on each viewer launch, and changing accounts stops it.

## Manage objects and upload in Aurora

Aurora's **Build → LiveMesh** window is compact, like the Inspect window: a
summary card above three tabs. The card says which program is connected
(**Blender 4.5 connected** with the Blender mark, **Maya 2025 connected**
with a plug; a plug-in older than Blender 0.17.1 or Maya 0.5.2 does not name
its program and shows **Plug-in connected**), the revision and the time since
the last change, the objects, prims and triangles shown, and **Enable
preview** or **Stop** (hover it: Stop also removes the preview). At the foot of the
window, the footer reminds you that only you see the preview.

- **Objects**: a search (Ctrl F) and **View** (sort by name, last change or
  triangles; show all, rigged or static objects; **Hide all** and **Show
  all**, which act on every object not removed), then one row per source
  object, by its Blender name, even if it spans several render batches. A
  small live thumbnail shows the object as Blender last sent it, in its rest
  pose; it is rebuilt in the background once an object stops changing for
  0.4 s, so a drag in Blender does not rebuild it at each revision. While a
  change is on its way (sent by Blender, not yet in the picture), a light
  sweeps over the thumbnail; with **Reduce animations**, the thumbnail is
  tinted instead. The row shows a **Rigged** tag, an amber dot when Blender
  reported a problem with it, its triangles (a linkset's prims first), and
  the time since Blender last changed that object (teal for the first five
  seconds): a revision that leaves an object as it was does not reset its
  time. A linkset's caret folds its prims (`#2 · Frame`). Click a row to
  open it in place: **Quick look**, the object larger (drag to turn it,
  double-click to face it again; a rigged object bends there at the elbows
  and knees as the **Avatar** tab sets them); for a rigged object, **Follows
  your avatar** with **Check weights**, which opens the Avatar tab; for a
  static one, where it is, its placement actions and its position, rotation
  and size (a linked prim's are relative to its root); its triangles, joints
  or prims, materials and last change; and **Import**. The **…** menu imports
  it too, and has **Edit** for an object in the world.
- **Avatar**: **Check the weights** bends your avatar's **Elbows** and
  **Knees** (0–150°) on top of what it plays, or of its rest pose with
  **Hold this pose instead of my animations**, to see how a rigged mesh in
  progress deforms. The bend is drawn for you only, while the preview runs:
  nothing is sent, and your animations, other residents' view and the import
  are unchanged. The axes are those of the mesh importer's test bend.
  **Fit lab** stands mannequins 2.2 m in front of you, facing you: each is a
  copy of your avatar with everything you wear (mesh body, head, hands,
  Bake on Mesh skin, the body's current alpha cuts, the LiveMesh preview) in
  another shape: **Me** (yours), **Slim**, **Curvy**, **Full figure**,
  **Athletic**, **Tall** or **Petite**, your shape with its body, torso and
  leg sliders changed. Fitted mesh follows each shape as it would on a
  resident with it. They **Stand**, **Walk** in place, **Sit**, or play what
  you play (**Like me**: your AO, a pose, a dance), and the elbow and knee
  bend shows on them too (and on you, while they stand, even with the
  preview stopped). **Range of motion** takes them to the ends of
  what a body does, where a garment stretches or lets the body through:
  **Arms up**, **Reach forward**, **Arms crossed**, **Squat**, **Kneel**,
  **Knee raised**, **Twist** and **Bend forward**, held, or **All, in
  turn** (each reached in 0.8 s and held 1.4 s). These poses are made by
  Aurora for the mannequins alone and are never sent. What you wear or change, a new revision from
  Blender, an alpha cut from your body's HUD, a shape edit, reaches them on
  the next frame. **Bring them here** places the row in front of you again.
  **Show where the body comes through** paints, on your avatar and the
  mannequins, the skin or body mesh that pokes out of the LiveMesh garment:
  red where the body stands out of it by up to 3 cm, amber where body and
  garment meet (within 3 mm). It is worked out on the graphics card every
  frame, as the camera sees it, so it follows the animations, the bend and
  each shape; turn the camera to check the back. Only the garment's outer
  surface counts (both sides of a double-sided material): an arm before the
  chest, farther than 3 cm, is not marked. Everything else rigged you wear
  counts as body, hair and a jacket over the garment included: take them
  off for the check. At an opening (neckline, cuff, hem) of a double-sided
  garment, thin marks can show along the edge of the skin: its far side
  lies close behind there. The map is drawn in the window only: not in photos,
  while the Director plays or films, with the interface hidden, nor in VR.
  A texture or a mesh tried on a worn item locally shows on you, not on
  the mannequins.
  After a teleport or a region crossing they stand in front of you again,
  once you have arrived. They are drawn as you are: the complexity limit
  and Render Friends Only leave them alone. The maximum number of avatars
  drawn in full counts them: past it, some are impostors.
  Only you see them: nothing is sent or saved, and they go when you remove
  them or log out. To test another mesh body, wear it.
  The Fit lab works with the preview stopped. Then the shape transfer
  (below).
- **Setup**: **Get started** (until a first search or a first connection),
  the plug-in in each Blender found with its action (**Up to date** has
  Reinstall beside it), **Search for Blender** and **Install in Blender**,
  the Maya plug-in, the manual ZIP, and the folded **Connection** (the port,
  which changes only while the preview is off, and **Remove meshes**). A dot
  on the tab says that a Blender found has an older plug-in.

Click an object's eye to hide it temporarily; showing it again displays its
latest geometry and materials.
**Remove meshes** withdraws all sources from the list and avatar preview.
Subsequent live revisions keep them removed. To bring them back, restart the
preview and use **Update now** in Blender. These controls affect Aurora's
local preview and do not
change the synchronization list or scene in Blender.

Visibility and removal survive source renames with plug-in 0.8.6+ and list
reordering. Settings reset when a source stops being sent (for example, when
disabled/removed in Blender), when stopping the bridge or changing accounts.
Older plug-ins use names as their identity, so renaming starts a new entry.

**Import** (in the opened row, or the row's **…** menu) takes that object.
With plug-in 0.11.0+, it asks Blender to prepare the current object and all
three lower LODs, then opens them in the Import window. All four levels
are assigned automatically. The Import window's **Live from Blender** group
also lists every object Blender sends that is not in the queue yet, dimmed,
with **Add**, which does the same.

An added object follows Blender: when you change it and then pause for two
seconds, Aurora asks Blender for its levels again and the row takes them,
keeping what you chose in the window (name, folder, size, collision, the
levels you set yourself). The price goes back to **Calculate price**. The
**LiveMesh** card at the top of the row's settings says where it stands, and
**Get updates from Blender** turns this off. With plug-in 0.17.0 or later the
levels are prepared in Object Mode, Edit Mode and the paint modes alike, from
the mesh as it is being edited, and Blender stays in the mode you work in; it
waits only while a move, rotate or scale is under way. A change to the
object's lower levels alone counts too: a level's settings in **Import /
LOD**, the mesh it takes (assigned, or found by its name), or an edit of that
mesh. Importing from the
LiveMesh window brings the Import window to the front once the row is
updated. The row stops following while its price is
asked, while the price confirmation is open (the snapshot: changes made in
Blender from then on stay out of the upload) and during the upload, so what
is paid for is what was priced. Importing an object that already has a row
updates that row. Adding or following an object does not request a quote,
charge money or create an inventory item.

Select a source in Blender's synchronization list and expand **Import / LOD**.
Each source retains its own Medium, Low and Lowest settings in the `.blend`:

- **Existing object:** choose a mesh explicitly, or detect it by name suffix.
  Defaults are `_medium`, `_low`, `_lowest`, case insensitive. A trailing
  `_high`, `.high` or `-high` is removed before adding the configured suffix.
  Explicit assignment takes priority; hidden objects are supported.
- **Automatic:** reduce disposable copies of the current rest mesh with
  Blender's Decimate modifier. Set a percentage of High triangles (defaults:
  50%, 25%, 12.5%) or an approximate triangle target for each level.
- **Existing or automatic:** the default; use an assigned/detected object,
  generating only when none exists. An invalid existing mesh reports an error
  instead of being silently replaced.

Existing levels must use the same armature and High's materials. Material slots
are matched and reordered; omitted surfaces become empty geometry at that level.
Incompatible or ambiguous slots are rejected. All levels share one validated
joint/bind palette. Generation bakes current shape keys and geometry modifiers
on copies at rest, retaining interpolated weights, UVs and material assignments.
Original meshes, modifiers, keys, pose, selection and list flags stay intact.

In Aurora, select each LOD row to inspect its geometry and triangle count. The
skinned preview's **Test bend (°)** slider bends elbows and knees to inspect
deformations; it changes only the preview pose. Review the reductions visually,
especially seams and small details, before confirming an import. Automatic
triangle counts are approximate and may require adjusting the target.

Preparation waits for Blender's Object Mode, with an actionable error after
30 seconds; Aurora abandons an unanswered request after 180 seconds or a
disconnect. Each bundle is bounded to 600,000 exported corners and 64 MiB
on the wire; with a viewer that offers `compressed-lods`, the plug-in deflates
it first, so prepared LODs of up to 256 MiB fit when they deflate under 64 MiB
(#3519).
Older plug-ins can still synchronize live, but must be updated for this import
workflow. A paused source can be imported without enabling its live preview.

The existing mesh upload format includes base colors and diffuse/base-color
textures. PBR material assets require a separate material upload; the importer
displays this limitation beside the frozen-source notice. The live preview
continues to show its supported PBR materials.

Both packages contain the same rig, automatic weights, live materials and
transport. Install only one format in each Blender profile; disable any older
Aurora LiveMesh installation before switching between the two formats.
Updating within the same format replaces the existing add-on. Blender 2.93 LTS
is the minimum supported version; Blender 2.79 is not supported.

Developers can build either format from the repository root:

```powershell
python blender/package.py .scratch/aurora-live-mesh-0.8.7.zip
python blender/package.py --legacy .scratch/aurora-live-mesh-0.8.7-legacy.zip
```

The extension ZIP has a root manifest and targets Blender 4.2+. The classic
ZIP contains an `aurora_live/` directory with `bl_info` and targets 2.93–4.1.

## Create a rig and test T-shirt

In Blender's 3D view, open the sidebar (`N`) → **Aurora** → **Skeleton**,
then expand **Create an SL avatar**. Click
**Create SL avatar rig** to add a new armature at the 3D cursor. Leave
**Add rigged test T-shirt** enabled to create a garment with it, or disable
the option for the armature alone. Use Object Mode to create a starter.
The operator supports Undo and never replaces existing scene objects.

The rig contains **all 133 Second Life Bento bones and 26 Fitted Mesh
collision bones**, using the same `avatar_skeleton.xml` as Aurora. Original
joint names, parents and rest positions are preserved. Bone collections
separate the body, hands, face, wings, tail and other extensions in Blender
4.0+. Blender 2.93–3.x uses matching named pose groups and one armature layer
per group. Body and hand sets are visible initially; enable other collections
or layers in Armature Data Properties when needed. All 159 bones can deform
meshes. Classic layer indices are recorded in the rig's
`aurora_bone_layers` custom property.

The optional T-shirt has editable quad topology, open neck/hem/cuffs, a UV
map, a fabric material, an Armature modifier and normalized vertex weights
(up to four influences). It is selected when created: click **Connect to
Aurora** to preview it. Creating a T-shirt adds it to the synchronization list,
keeping existing entries, whether or not a connection is active. Pose the
armature to inspect its weights in Blender; Aurora still receives the rest
mesh and uses its own animations.

The starter respects the current **Coordinates** choice and scene unit
scale. Its proportions are the standard SL rest skeleton, independent of
your current account's shape. The shirt is sample geometry for testing
weights and live edits; fit it to your intended body before using it as
clothing. It includes no avatar body mesh. Optional IK controls can be added
through the **Controls** category.

## Skeleton visibility and hand/foot IK

Choose **Avatar rig** in **Skeleton**, or leave it empty to use
the active armature or the active mesh's rig. The category shows separate
toggles for the back/torso, head/neck, arms, legs, Bento fingers, face/eyes, wings, tail, hind
limbs, Fitted Mesh volumes and IK controls. **Show all / Hide all** affect
every bone. Enabling a part also reveals its containing collections/layers,
without revealing unrelated hidden parts. These controls work in Edit Mode
too. **In front**, **Names**, and Blender's rest/pose switch help inspect the
skeleton. Visibility follows the current mode: Object/Pose uses pose visibility,
while Edit Mode uses edit-bone visibility. Visibility changes display only;
they do not disable deformation. Plug-in 0.6.2 corrects Blender 5's separate
pose hide flag, so showing a part and hiding it again both affect the viewport.

### Simple back and advanced Bento spine

In plug-in 0.7.0, **Back / torso** shows the three classic bones: `mPelvis`,
`mTorso` and `mChest`. **Head / neck** has its own toggle. Showing the back
always hides the four folded spine joints, including on existing rigs that
previously showed everything. Hiding the back hides those joints too, so no
overlapping spine bones remain on screen. Other parts keep their visibility.

Expand **Advanced bones → Bento spine** to show `mSpine1` through `mSpine4`
explicitly. This section starts collapsed. **Show all** and the deform-bone
operator still expose the complete rig. Existing scripted `BODY` operator
calls remain supported as classic back plus head/neck.

The apparent three-way split of the lower back is intentional SL geometry.
The [official skeleton XML](https://raw.githubusercontent.com/secondlife/viewer/develop/indra/newview/character/avatar_skeleton.xml)
has this parent chain:

```text
mPelvis → mSpine1 → mSpine2 → mTorso → mSpine3 → mSpine4 → mChest
```

Reading its rest coordinates shows that `mSpine1` runs back down the pelvis
segment and `mSpine2` runs up again over the same 8.4 cm span. This produces
three overlapping Blender bone drawings (`mPelvis` plus those two joints),
rather than three successive lumbar vertebrae. The same arrangement occurs
over `mTorso` with `mSpine3` and `mSpine4`.

The [official Bento spine guide](https://wiki.secondlife.com/wiki/Project_Bento_Skeleton_Guide#Spine)
places two extra joints between pelvis and torso and two between torso and
chest. They permit more flexible custom models. Their folded neutral layout
keeps the classic avatar's proportions, as described in the
[Bento release notes introducing them](https://wiki.secondlife.com/wiki/Release_Notes/Second_Life_Project_Bento/5.0.0.311861).
Custom rigs can deliberately reposition and animate them.
[Avastar's display documentation](https://avalab.org/avastar/300/help/n-panel/avastar/rig-display/)
similarly separates torso visibility from the advanced folded spine.

Aurora changes visibility only: it keeps all 159 deform bones, their parents,
rest matrices, animation and existing weights. Hidden spine weights still
transfer, normalize and export. This display action does not unfold or
reparent joints. Custom joint-position overrides and Blender animation
streaming remain outside the live bridge's current scope.

### Hand/foot IK

In **Controls**, **Create IK controls** adds eight non-deforming target/pole bones
and four independent two-bone IK chains. The 159 SL deformation bones retain
their rest matrices and canonical joint names. The controls are optional,
excluded from live export, and kept in an **Aurora IK** collection (layer 32
in Blender 2.93–3.x). Creating controls again is idempotent. Use a simple,
editable SL armature; limbs already constrained by another rigging tool are
rejected before adding controls.

Plug-in 0.8.5 gives IK controls clean, continuous custom-shape outlines:
rounded hand frames, slim foot platforms with a heel arc, rounded elbow
diamonds and knee circles with small center marks. Left controls are teal;
right controls are coral, with brighter selection states. Decorative cages,
arrows and 3D lettering have been removed. Blender 4.2+ uses a three-pixel
native wire width; earlier versions use Blender's native custom-shape lines.
Shape size follows limb proportions, independent of the tiny underlying
helper bone's length. All eight outlines remain directly selectable.
Hand frames lie flat in the palm's plane, with their long side pointing
toward the fingers, and follow wrist rotation. Earlier vertical Aurora hand
frames migrate automatically without rotating bones or changing a pose.

In **Controls**, adjust **Handle size** (0.4–3 times normal) for the current
rig. **In front** keeps handles visible through the garment. The refresh icon
rebuilds all eight IK widgets without resetting a pose or changing the solver.
Selecting **Target** or **Pole** enters Pose Mode and selects the corresponding
control; you can also click its custom shape directly in the viewport.
The default elbow poles sit behind the arms at elbow height, about two upper
arm lengths away. Each knee pole sits directly ahead of its own knee at knee
height, about 0.6 thigh lengths away. Avatar facing is derived from SL joint
geometry, so the native and -Y starter orientations behave consistently.
The small sideways rest bend of SL legs no longer sends the poles across
the body. When enabling IK on a clearly bent FK limb, its current bend plane
is retained instead.

The solver is initialized geometrically in the pole plane. Shortest-arc bone
rotations retain twist, and the pole angle is measured from the actual seeded
bend, matching Blender's
[ConstrainPoleVector implementation](https://github.com/blender/blender/blob/v4.3.0/intern/iksolver/intern/IK_QJacobianSolver.cpp).
Moving only a foot target upward now bends its knee toward its pole throughout
the lift and return. The original SL neutral leg splay shifts slightly into
that forward plane when IK is enabled (about 2.5 cm at the knee); ankle targets,
SL rest matrices, weights and live export stay fixed. Already-bent FK poses
retain their visible shape when switching to IK.

For an older rig whose active knees still fold sideways, use **Controls >
Feet > Correct knee bend**. It recalibrates only active foot IK chains, using
their existing foot targets and pole positions. Those controls stay fixed
while the knees return to the pole plane. This explicit correction updates
the current pose and leaves animation keys untouched; file loading does not
silently recalibrate existing rigs.

For an existing rig, **Controls > Reposition poles** applies the corrected
placement without rebuilding controls, editing rest bones or changing the
current IK/FK switches. This explicit action affects the current pose; it
does not rewrite animation keys. Loading a file never repositions authored
or animated poles automatically. Avastar's
[IK controls](https://avalab.org/avastar/300/help/n-panel/rigging/ik-controls/)
and [pole-angle explanation](https://avalab.org/avastar/300/help/n-panel/avastar/posing/pose-mode/)
describe the same distinction between endpoint targets and elbow/knee poles.
The native [Blender custom-shape display system](https://docs.blender.org/manual/en/4.2/animation/armatures/bones/properties/display.html)
keeps these shapes outside rendered geometry.

Existing Aurora rigs receive missing/older Aurora widgets on plug-in enable
or file load. Hand-authored custom shapes are preserved during automatic
migration and size changes; the explicit refresh action replaces them.
Widget templates are unlinked datablocks, never scene meshes or synchronized
objects. Existing poses, keyframes, rest bones, weights, constraints and live
capture stay unchanged. Size is saved per armature object. Earlier Blender
uses left/right bone groups for the same colors; 4.0+ uses pose-bone colors.

Enable each hand or foot independently. **Target** selects its control in
Pose Mode: move it to position the wrist/ankle, rotate it to orient the
hand/foot. **Pole** selects the elbow/knee direction control. IK does not
stretch limbs; targets beyond their reach cannot be reached. Enabling snaps
controls to the current FK pose; disabling bakes the visible limb pose back
to FK. The straight SL T-pose uses a tiny local pose seed to avoid Blender's
singular straight-chain solve; the SL rest skeleton stays unchanged. Native
SL joint gaps can introduce pose differences of about one millimetre during switching.
Use Pose Position and leave Edit Mode before switching IK.

These controls support fitting and weight inspection in Blender. Aurora
continues receiving the rest mesh and playing its own avatar animations;
Blender IK poses and animation playback are not streamed. This is a focused
set of SL rigging tools, not an Avastar import/export or animation replacement.

## Root / COG and look-at controls

Plug-in 0.8.0 adds optional pose controls under **Controls** (the former IK
category). They work on existing simple SL rigs as well as the starter.
Create them with the rig outside Edit Mode. Each creation supports Undo,
preserves object selection and the previous mode, and is idempotent. A shared
armature datablock is copied before controls are added. Conflicting bone names
or existing constraints on driven joints are rejected before changing the rig.

### What these helpers represent

Avastar distinguishes its deform skeleton from animator controls. Its
[animation manual](https://deliveries.avalab.org/docs/avastar/300/reference/usermanual/my-first-animation/)
describes **Origin** as scene placement for an entire character, excluded
from its exported animation, and **COG** as movement around the center of
gravity, mapped to the SL pelvis by Avastar's animation exporter.
The [Avastar Eye Rig manual](https://avalab.org/avastar/279/avastar-2/reference/advanced/rigging-eyes/)
describes independent targets for the classic eyes (`mEyeLeft`/`mEyeRight`)
and the alternate Bento eyes (`mFaceEyeAltLeft`/`mFaceEyeAltRight`). Moving a
target rotates the corresponding eyes toward it. A nearby target makes them
converge more strongly. These targets are editing handles, not new SL joints.

### Use Aurora's root and COG

Click **Add root / COG**. **Root** selects the global ring at the armature
origin; move or rotate it to place the whole posed avatar in Blender. **COG**
selects the diamond at the pelvis; it moves the body and rotates it around
that pivot. Active hand/foot IK targets remain anchored relative to Root
when COG moves. Root moves those targets with the character. Both creation
orders (IK first or Root first) work. Existing look targets also follow Root.

The new bones are `auroraPose.Root` and `auroraPose.COG`, both non-deforming.
A pose constraint connects COG to the pelvis without changing any SL rest
matrix or parent. The original pelvis pose/keyframes remain intact. These
are Aurora helpers, not Avastar rig data or the viewer's runtime `mRoot`.

### Use classic and Bento gaze

Under **Look at**, create **Classic eyes +** and/or **Bento eyes +**. A rig
without one of those complete pairs can still use the other. Each target
starts ahead of the eyes at a distance derived from the rig's scale (about
two metres on the standard starter). Focus starts **disabled**, preserving
existing eye poses. Enable its checkbox and choose **Target** to enter Pose
Mode and move the cross-shaped target. Classic and Bento controls are
independent. Disabling focus retains the visible eye rotation for manual
posing. The curved-arrow button recenters the target in front of the current
head pose. The head itself does not automatically turn toward the target.

**Skeleton → Root / COG controls** and **Look-at targets** show/hide these
helpers independently of deform bones and IK controls. Selecting a hidden
helper reveals its group. Custom shapes are unlinked helper datablocks,
not scene meshes. No geometry is added to the synchronized-object list.

All controls stay outside automatic weights, deform-weight transfer/cleanup
and the live joint palette. The existing 159 SL bones, hierarchy and rest
positions remain unchanged. These tools pose the character **in Blender**;
Blender's current Root/COG/eye poses and their animation are not streamed or
exported as SL animation by the live bridge. Aurora keeps animating the rest
mesh itself. Only the supported SL bones should receive garment weights.

## Automatic weight painting

Select your mesh objects and choose **Avatar rig** in **Weights**.
The starter selects its newly created rig automatically. Leaving the field
empty uses each mesh's existing armature, or the single selected armature.
Under **Automatic weights**, click **Recalculate weights** in Object
Mode or Weight Paint mode.
This replaces the selected meshes' bone weights using Blender's native heat
solver, keeps the strongest four influences and normalizes them. Undo restores
the previous result. An existing Aurora connection immediately tracks these
meshes and sends the updated weights. Existing list entries remain; paused
objects keep their pause state.

**SL body** uses enabled classic body deform bones, excluding overlapping
Bento and collision bones. **All deform bones** includes enabled Bento/custom
deform bones, except collision volumes and the four overlapping Bento spine
joints. The source rig's deform flags and rest pose are preserved. Empty
counterpart groups are kept for Mirror modifiers. Non-bone groups, shape keys,
UVs, selection and world placement are preserved; a mesh shared with another
object becomes independent before its weights change.

The calculation runs on disposable mesh/rig copies in rest pose. If a solve
leaves any vertex unweighted, no selected source mesh is changed. Check the
topology and retry, or paint the problematic weights manually. Use editable
objects with at most one Armature modifier.

## Transfer and normalize weights

In **Weights → Weight transfer**, choose a **Weight source** mesh, then select the
target meshes. The donor can remain selected; it is excluded from targets.
**Transfer weights** replaces only target bone groups, binds the
targets to **Avatar rig** (or their existing/donor rig), keeps the strongest
four weights and normalizes them. **Nearest surface** interpolates weights
on the closest donor triangle; **Nearest vertex** copies the closest donor
vertex's weights. Matching uses world coordinates, including object transforms.
Target matching uses the current shape-key fit, retaining original vertex indices
and excluding target topology modifiers and armature posing.
**Max distance** rejects any vertex too far from the source; zero is unlimited.

The donor is evaluated on a disposable copy, with shape keys and geometry
modifiers but without armature posing. Bone aliases map through `aurora_joint`.
Bento and Fitted Mesh deform weights are included; non-deforming IK controls
are excluded. A donor without deform weights, an unweighted target vertex,
a locked target bone group, or an exceeded distance rejects the entire
selected batch before publishing any weight changes. Unlock target bone
groups deliberately before replacing them.

**Weight cleanup → Normalize to 4 weights** cleans selected meshes' existing deform
weights without a donor. Both operations support Undo and preserve non-bone
mask groups, UVs, shape keys, placement, selection and Weight Paint mode.
Shared target mesh data becomes independent. The donor stays unchanged.
Connected target meshes are added to the live list without resuming paused
entries, and weight changes trigger a new capture.

## Live materials

Plug-in **0.8.5 requires an Aurora viewer with live PBR support**. It recognizes the
connected Principled BSDF of each material: base color, alpha, metallic,
roughness, emission color/strength and backface culling. Older Principled
input names and Separate RGB channel nodes are supported. Direct RGB/Value
constants work too. Changing material parameters or assignments updates the
preview without moving the mesh. Texture painting also captures continuously
at the normal update interval.

The supported image maps are base color, tangent-space normal, metallic/
roughness and emission. Images are embedded from Blender's loaded pixel data;
no paths are sent to Aurora. Metallic/roughness channels are packed automatically.
Use a Normal Map node in Tangent space with strength 1; connect an image's Alpha
output to Principled Alpha to use its transparency. Otherwise image alpha is
ignored, as in Blender. Alpha is opaque or blended.

Use the mesh's active UV map, flat Image Texture nodes, Repeat extension and
Linear interpolation. A Point Mapping node supports translation, scale and Z
rotation. Metallic and roughness maps must share the same UV transform. Image
color spaces are sRGB, Linear Rec.709/Linear or Non-Color/Raw (Blender 3.x
names included); float images are read in any space. Each source image is
limited to 16 megapixels and downsampled to at most 1024 pixels on its longest
edge. At most 16 images and 16 MiB of RGBA pixels travel in one snapshot.
Unchanged images reuse GPU slots; old materials/images remain until their last
geometry reference is released. Unchanged image mip chains/staging are reused
on the socket worker too; a temporary staging shortage retries automatically.

Bake procedural shaders, material groups and advanced Principled effects
(coat, transmission, subsurface, sheen) to compatible images first. SL's PBR
model does not represent every Blender shader input. When a material cannot be
captured, the live preview keeps syncing the mesh in the material's viewport
display color and the object's warning icon gives the reason; **Import / LOD**
still rejects the material until it is fixed. Reload an
externally edited image in Blender; **Update now** also refreshes image caches.

## Rig and coordinate conventions

### Send your shape to Blender

With plug-in **0.10.0+** connected, Aurora's LiveMesh **Avatar** tab
offers **Add a skeleton with my shape** and **Apply my shape to the selected
skeleton**. Aurora requires the worn shape's resolved inventory item
to belong to you and grant **Modify**. Missing inventory data or a no-modify
shape disables the action; Copy/Transfer rights do not substitute for Modify.
Rights, worn item and asset identity are checked again after loading and just
before publishing. A shape change or revoked permission cancels pending work.

The first action creates a **new collection** with the shape's 159-bone SL skeleton and
a neutral rigged system-body reference (head, torso, legs, eyes and eyelashes).
It retains the shape parameters on the new rig. Existing rigs, meshes, weights
and synchronization-list entries remain intact. The reference faces -Y in
Automatic mode and respects scene units and the 3D cursor. Object Mode is
required; an import waiting in another mode expires after 30 seconds. The
creation is undoable. Aurora reports success only after Blender imports it.

The second action requires the target armature to be the active selected object
in Blender (the sidebar's saved rig choice is not a substitute). It keeps the
object, bone names, aliases, hierarchy, constraints, pose channels, weights,
materials and sync-list flags. Generic SL rigs receive the shape's skeletal
proportions; their bound meshes and all shape keys follow that rest change.
Shared mesh/armature data is copied so other objects keep their original data.
Repeating a shape does not multiply its scale. This operation is also undoable.
Unmasked vertex-group Armature modifiers and editable local data are required.
Generic mesh heads/bodies do not acquire surface morphs from SL sliders; the
new reference body has those morphs. An Avastar rig uses the enabled Avastar
add-on's own shape-slider updater for its controls, body morphs and mesh fitting;
with Avastar disabled, it is rejected rather than edited as a generic rig.
Enable Avastar's appearance sliders before applying; its disabled updater is
reported instead of claiming a successful shape change.
Object and Pose Mode are supported for application; Pose Mode is restored after
the operation. Avastar versions without that API report an error. The `shape-apply` capability
is negotiated separately: a 0.9 plug-in can create references but cannot receive
an Apply command and accidentally create another rig.

This transfers the saved worn **shape**, not worn mesh bodies, heads, clothes,
skin textures, animations or unsaved shape-editor changes. Use the reference
to fit a garment or transfer its weights. It is not added to the live list
automatically. Shape-specific bind matrices keep a garment rigged to this new
skeleton from receiving the shape twice when previewed in Aurora.

Use a Second Life compatible armature and its deform vertex groups (`mPelvis`,
`mTorso`, `mChest`, Bento joints, supported aliases and collision volumes).
An optional string custom property **`aurora_joint`** on a Blender bone maps
its name to an Aurora joint. Unrecognized weighted bones are reported.
Unweighted vertices
inherit the nearest weighted vertex's influences in the exported copy, using
the same normalized-distance rule as mesh import. A wholly unweighted rigged
mesh follows the pelvis, or the shallowest supported deform bone available.
Blender's source vertex groups remain unchanged. The four strongest influences
are retained and normalized, as in Second Life mesh assets.

**Automatic (Avastar / SL)** detects an existing SL rig's rest axes. Explicit
**SL / Z up** and **Blender -Y forward** overrides remain available. Scene unit scale is
converted to metres. The armature's placement and orientation in the Blender
scene are removed; its authored scale, the mesh's relative transform, normals,
mirrored winding, UV seams and material assignments are preserved.

Inverse binds use source rest joint heads in the SL coordinate frame and
Aurora's neutral joint axes, including collision-volume rotation and scale. Blender
bone roll is a rigging aid, not an SL joint rest rotation. The current Blender
pose is excluded: capture evaluates temporary mesh copies with Armature
modifiers removed, keeping geometry modifiers and shape keys. The source mesh,
selection, object mode and modifier settings remain intact. Custom joint
position overrides are not applied to Aurora's skeleton.

## Maya

Aurora LiveMesh also works from Autodesk Maya 2022 and later (plug-in 0.5.2). It uses the same
connection, port (17655) and key as the Blender plug-in, so the viewer side is
the same: start the preview in Aurora's **LiveMesh** window first.

**Install.** In Aurora's LiveMesh window, open the **Setup** tab: under
the Blender card, the **Maya** card has **Save plugin**. Extract the ZIP anywhere, then drag
`install.mel` into a Maya viewport. It copies the `aurora_live_maya` folder to
your Maya scripts folder, adds a **LiveMesh** button to an **Aurora** shelf
and opens the window. Dragging a newer `install.mel` replaces the old copy.

**Use.** The window has five tabs: **Live**, **Import / LOD**, **Rig**,
**Weights** and **Controls**. In **Live**, select mesh objects and click **Add
selected**, then **Connect**. The list is saved with the scene. **Pause**
keeps an entry but takes it out of the preview; **Resume** sends it again.
**Group** makes the selected meshes without a skin one linkset, the first
selected being its root; **Ungroup** on a root frees its whole linkset, on a
child only that child; **Make root** changes a linkset's root. These choices
win over Maya parenting and are saved with the scene; a paused root leaves
its children independent while paused. Edits are sent after a short pause, at most once
per interval (2 seconds by default) with **Automatic updates** on; **Update
now** sends at once and reloads the texture files.

- **Rigged meshes** are meshes with a skinCluster. The plug-in reads the skin's
  input mesh: blend shapes and the other deformers before the skin are
  included, the current pose is not. Joints are matched by name without
  namespace (`rig:mPelvis` is `mPelvis`), or by a string attribute
  `auroraJoint` on the joint. Every weighted joint must be a Second Life joint
  (`mPelvis`, `mChest`, the Bento joints, the collision volumes such as
  `BELLY`); the strongest four weights of each vertex are kept and normalized.
  Vertices without weight take those of the nearest weighted vertex.
- **Bind pose.** By default the skin's bind matrices (`bindPreMatrix`,
  `geomMatrix`) are used whole, as a Collada export from Maya writes them for
  an upload. **Use Second Life joint axes** keeps only each joint's bind
  position and takes Aurora's own joint axes: use it for a rig whose joint
  orientations do not follow Second Life's (the mesh then twists after an
  upload too).
- **Axes and units.** The plug-in reads Maya's up axis: a Y-up scene is
  turned to Second Life's Z-up frame like a Y-up Collada file at upload, a
  Z-up scene is not turned. **Scene units** says how large the scene is.
  Maya keeps every length in centimetres, whatever unit its preferences
  show: **Real size** takes them as they are, **1 Maya centimetre = 1 metre**
  fits a kit built at one unit per metre in a centimetre scene, as many
  Second Life kits are. **Automatic** chooses from the rig: Second Life's
  pelvis stands about a metre above the feet. Without a rig, Automatic uses
  real size. The window shows the scale and up axis in use. A rig is also
  turned so that its left side (found from `mShoulderLeft` and
  `mShoulderRight`, or the collar, hip, eye or wrist pairs) is the avatar's
  left, whichever way it faces in Maya; an upload does not turn it, so a rig
  that does not face +X still needs turning before its upload.
- **Static meshes** (no skin) keep their rotation and scale; their position in
  the scene is not used: Aurora places them in front of your avatar, as with
  Blender. A static mesh parented under another synchronized static mesh is a
  prim of that mesh's linkset.
- **Materials.** Standard Surface, aiStandardSurface and USD Preview Surface
  give base colour, metalness, roughness, emission, opacity and a normal map;
  Lambert, Blinn and Phong give their colour, transparency and incandescence.
  Textures must be `file` (or `aiImage`) nodes on one image (no UDIM), with a
  plain `place2dTexture` (repeat and offset only). Normal maps go through a
  `bump2d` set to **Tangent Space Normals** with depth 1, or an `aiNormalMap`
  at strength 1. For transparency, connect the base colour file's alpha to
  the opacity (Lambert: `outTransparency` to Transparency). Colour spaces sRGB
  and Raw are read. Source images may be up to 16 megapixels and are scaled to at most 1024 pixels. A material that
  does not follow these rules is shown in its plain colour, and the list says
  why.
- **Import / LOD.** Click **Import** next to a mesh in Aurora's LiveMesh
  list: the plug-in prepares four levels and Aurora opens its Import window
  with them, as with Blender. High is the synchronized mesh. Medium, Low and
  Lowest are set in the Maya window's **Import / LOD** tab, for the mesh
  selected in its list: **Existing or automatic** (default) uses the mesh
  named in the field, or else the one named after High with the level's
  suffix (`Body_medium`, `Body_low`, `Body_lowest`; a trailing `_high` of
  High's name is dropped), and makes a reduced copy when there is none;
  **Existing mesh** requires one; **Automatic** always reduces. A reduced
  copy is High at rest put through `polyReduce`, to 50 %, 25 % and 12.5 % of
  High's triangles by default or to a triangle count; a skinned one takes each
  vertex's weights from the nearest High vertex. The copies are deleted and
  leave no undo step; your meshes are not changed. A level's surfaces are
  matched to High's by shading group, so a lower level can drop a material
  but not add one. Existing skinned levels must be bound to the same rig as
  High (same bind matrices).
- **Send your shape to Maya.** **Add a skeleton with my shape** in Aurora's
  LiveMesh window works with Maya too, with the same rights check as for
  Blender (your own worn shape, with Modify). Maya then gets a new group in
  its own namespace (`AuroraShape`, `AuroraShape2`…): the 159-joint Second
  Life skeleton at your shape's proportions, world-aligned joints named
  `mPelvis`, `mChest`… (collision volumes hidden), and the neutral reference
  body (head, torso, legs, eyes, eyelashes) skinned to it. A Y-up scene gets
  it facing +Z with its left on +X, a Z-up scene in Second Life's axes; it is
  built at real size, or at one centimetre per metre when **Scene units** says
  so. One undo removes it; receiving the same shape again does not duplicate
  it. Each joint keeps the shape's bind (`auroraShapeBind`,
  `auroraShapeHead`), so a garment skinned to this skeleton previews with
  your shape once, not twice. Nothing existing is changed and nothing is
  added to the live list.
- **Apply my shape to a MayaStar rig.** With MayaStar open and its rig in the
  scene (select the rig when the scene holds more than one), **Apply my
  shape to the selected skeleton** hands your shape to MayaStar's own
  **Import XML shape**, as the Blender plug-in hands it to Avastar: MayaStar
  moves its sliders, controls and meshes itself. Aurora sends the shape as
  the Legacy Viewer's appearance XML (the shape editor's **Save as XML**,
  now with the `display`, `u8` and `type` attributes MayaStar reads); the
  plug-in answers MayaStar's file dialog with it for that one call and
  deletes the file. One undo reverts it. Each joint of the rig then keeps
  the shape's bind, so a garment previews with your shape once. 
- **Apply my shape to another rig.** Without MayaStar, the plug-in reshapes
  the selected SL rig itself, like the Blender plug-in's generic path: each
  SL joint moves by its change from the previous shape (the rig's last
  received one, or SL's default skeleton) to yours, the rest geometry of the
  meshes skinned to it follows by their weights, and their skins re-bind at
  the new joint places (Go to Bind Pose follows). Joints, weights and
  orientations are kept; one undo reverts it. The rig should stand at the
  origin and in its bind pose, with no Aurora controls (or other
  constraints) driving its joints; its size is read from its own pelvis
  height unless **Scene units** is set by hand. Meshes with blend shapes or other deformers before their skin are
  refused: use MayaStar or the Blender plug-in for them.
- **Rig.** **Create SL avatar rig** adds the 133 Bento bones and 26 Fitted
  Mesh collision volumes at SL's standard rest, world-aligned in their own
  `AuroraRig` namespace, with an optional rigged test T-shirt (open neck,
  hem and cuffs, four weights per vertex) that joins the live list. Its
  joints go to display layers (`SL_Body`, `SL_Bento_Hands`, `SL_Bento_Face`,
  `SL_Fitted_Mesh`…): body and hands shown, the rest hidden; the tab shows a
  checkbox per layer, **Show all** and **Hide all**. **Sort the selected rig
  into SL layers** does the same for an existing rig. Hiding a layer changes
  the display only.
- **Weights.** The tools use the selected rig, the rig of the selected
  meshes or the scene's only rig, which must stand in its bind pose.
  **Recalculate weights** binds the selected meshes with Maya's heat-map bind
  to the classic SL body joints (**SL body**) or every deforming joint but
  collision volumes and the folded Bento spine (**All deform joints**), then
  keeps the strongest four, normalized; a vertex left unweighted cancels the
  run. **Transfer weights** copies a skinned source mesh's weights to the
  selected meshes (nearest surface point or nearest vertex), refusing the
  whole run when a vertex is farther than **Max distance** (0 for
  unlimited). **Normalize to 4 weights** cleans existing weights. Each is one
  undo step; weighted meshes join the live list, paused ones stay paused.
- **Controls.** **Add root / COG** adds a ring on the ground that moves the
  whole posed rig and a diamond at the pelvis that the pelvis follows.
  **Create IK controls** adds a target and a pole for each hand and foot
  (elbow poles behind the arms, knee poles ahead), off until you tick the
  limb; ticking snaps the target to the wrist or ankle, and rotating the
  target turns the hand or foot; unticking leaves the limb as it stands, free
  to pose in FK. **Classic eyes +** and **Bento eyes +** add
  a look-at target two metres ahead; **Focus** turns the eyes toward it
  (switching it off leaves them where they look), **Recentre** puts it back
  in front. Controls are never skinned, so the
  preview ignores them; joints already driven by a constraint are refused.
  Aurora keeps playing its own animations on the rest mesh.
- **Not in this version:** blend shapes before the skin when applying a shape
  without MayaStar.

The plug-in's pure rules (frames, binds, weights, packing, colour tables) have
tests that run without Maya: `python maya/tests/test_convert.py`.
`python maya/package.py <file.zip>` builds the same ZIP as the viewer's button.

## Current limits

- 32 enabled source objects and 600,000 exported corners. Transfer frames stay
  within 64 MiB; negotiated lossless compression accepts up to 256 MiB of decoded
  snapshot JSON. The plug-in compresses on its socket worker without reducing
  geometry or texture quality. A source that still exceeds the negotiated
  budget is omitted and gets its own warning; other valid sources keep updating.
  Paused entries remain in the list and do not count toward these limits.
- 110 weighted joints per source object and 32 nonempty material surfaces.
  Large surfaces and more than eight faces are split into render objects.
- Materials follow the supported PBR/image conventions above. Arbitrary
  Blender shader graphs and Blender animation playback are not transmitted.
- This previews the fit over the avatar and its existing outfit. It does not
  replace an inventory attachment or automatically hide body/outfit parts.
- Saving the `.blend` file does not save the connection. File loading and
  disabling the extension stop its worker.

Aurora retains the last valid geometry while a replacement is prepared.
Invalid snapshots are rejected as a whole. Obsolete preview GPU buffers are
freed when no draw object refers to them. Render objects occupy a private
namespace and cannot be selected for simulator edits or touches.
They are excluded from automatic hover calibration, so fitting preview shoes
cannot change the hover height sent to the simulator.

## Offline verification

Run the normal `scripts/check.ps1` for protocol, skinning and socket tests.
The exporter tests use Blender itself without logging into a grid:

```powershell
& '<Blender executable>' --background --factory-startup --python-exit-code 1 --python blender/tests/test_exporter.py
& '<Blender executable>' --background --factory-startup --python-exit-code 1 --python blender/tests/test_starter.py
& '<Blender executable>' --background --factory-startup --python-exit-code 1 --python blender/tests/test_materials_weights.py
& '<Blender executable>' --background --factory-startup --python-exit-code 1 --python blender/tests/test_tracking.py
& '<Blender executable>' --background --factory-startup --python-exit-code 1 --python blender/tests/test_rig_tools.py
python -m unittest discover -s blender/tests -p 'test_client.py' -v
```

`AURORA_DEMO=1` plus `AURORA_DEMO_BLENDER_LIVE=1` opens the bridge window and
places a purple rigged shell on the demo avatar. It uses the production
protocol and skinning pipeline. A Blender client can replace it live.

With that offline viewer running, `blender/tests/bridge_smoke.py` (run with
Blender's same background arguments) sends a real exported mesh, edits it,
checks a rejected weight, clears it and restores a final green mesh. Pass
`-- --port <port>` after the script path when using another local port.
Add `--starter` to use the generated 159-bone rig and weighted T-shirt
instead of the sphere, including its actual inverse binds and weight palette.
Add `--pbr` to recalculate its automatic weights, send base/normal/ORM/emission
maps and stream repeated image edits through the renderer.
`bridge_tracking.py` uses the real Blender client and list operators to add two
objects, isolate an invalid material while the valid source keeps updating,
restore the repaired source, pause them individually/together, resume updated pixels, remove/re-add
entries and reconnect without a selection. Use the same `-- --port <port>`
arguments. Its optional `--save-blend <absolute-path.blend>` saves the final list
with one active object, one paused object and a packed test image.
Add `--save-blend <absolute-path.blend>` with `--pbr` to save the prepared
rig, weighted T-shirt and packed test images before connecting. The saved file
can be opened normally and connected through the Aurora sidebar.

## Wire protocol v1

TCP listens on IPv4 loopback only. Each time the preview starts, Aurora draws
a new random key (64 hex characters) and writes it to `blender-live/<port>.token`
in its data folder (`%LOCALAPPDATA%\Aurora\AuroraViewer\data` on Windows,
`~/.local/share/auroraviewer` on Linux, `~/Library/Application
Support/org.Aurora.AuroraViewer` on macOS; owner-only on Linux and macOS). It
removes the file when the preview stops. The plug-in reads it before every
connection, so no other program, another user's included, can push meshes to
the preview. The client sends the eight bytes `AURBLD2\n`, then that key.
A wrong key closes the connection and the LiveMesh window says so. A plug-in
older than 0.15.0 sends `AURBLD1\n` alone: it receives `{"protocol":2}` and
reports an incompatible protocol until it is updated. Aurora responds with one newline-terminated JSON object containing
`protocol`, the supported `joints`, their inverse neutral `rest_axes` (column-major,
translation removed), negotiated `features`, `max_bytes` (64 MiB), and
`max_decoded_bytes` (256 MiB). Every subsequent client message is a four-byte
unsigned little-endian byte count, then a UTF-8 snapshot. Peers advertising
`compressed-snapshots` also accept `ZLIB` followed by a complete zlib stream of
that same JSON. Compression is lossless and runs only on the socket workers.
Truncated, corrupt, concatenated or over-budget streams are rejected. Plain
frames keep the original 64 MiB cap, so older clients remain compatible.
With `packed-geometry`, a surface can replace its `vertices` and `indices` arrays
with `packed: {"vertices": "<base64>", "indices": "<base64>"}`. Each vertex is a
52-byte little-endian record: eight f32 values (position, normal, UV), four u8
joint indices and four f32 weights. Indices are little-endian u32. Values are
identical to the ordinary JSON-to-f32 conversion; bounds, skinning, normals and
index validation still apply. Mixing nonempty arrays and packed data is invalid.
With `object-warnings`, a snapshot may carry `warnings`: at most 64 entries of
`{"source_id": "<uuid>", "name": "…", "kind": "textures" | "not-sent",
"reason": "…"}` (`source_id` optional; name and reason at most 512 characters,
untranslated). `textures` names a sent object shown in its plain colour;
`not-sent` an object left out of the revision. The viewer drops unknown kinds
and entries without a name instead of refusing the snapshot; an older viewer
never receives the field.
Length zero is a heartbeat. The reply is newline-terminated JSON
with `ok`, `revision` on success, or `error` on rejection. A success acknowledges
CPU preparation, not a displayed GPU frame. Revisions strictly increase within
a connection; reconnecting starts a new revision sequence.
Only an explicitly transient staging failure sets `retry: true` on a rejected
reply; the client retries its newest snapshot after 0.5 seconds without needing
another edit. Invalid content is retained as an error until edited or resent.

Shape-capable clients explicitly negotiate with a framed
`{"type":"features","features":["shape-transfer"]}` control. From Blender
plug-in 0.17.1 and Maya plug-in 0.5.2 on, it also names the program the
plug-in runs in, for the window's summary card:
`"client":{"app":"blender","version":"4.5.2"}` (`app` is `blender` or
`maya`; `version` is up to four numbers of one to four digits, of which the
card shows the first two). The viewer ignores any other value and keeps the
features; an older plug-in sends no `client`. An explicitly
authorized shape may then accompany one normal reply in `shape`, containing
a transient request `id`, display name, shape parameters, canonical rest
joints/inverse binds and neutral system-body geometry (maximum 8 MiB).
The main-thread import answers with
`{"type":"shape-result","id":"<request UUID>","error":null}` or an error.
Controls are bounded to 4 KiB and never affect mesh revisions. Old clients
receive no shape data. Pending sends are cleared on disconnect, not replayed.
An optional `shape_cancel` request UUID in a reply clears a matching reference
still waiting for Object Mode when authorization is revoked or the send expires.

Clients negotiating `import-lods` can receive
`prepare_import: {"id":"<request UUID>","source":"<source UUID>"}` in a reply.
Blender's main thread prepares the source's configured levels; its socket worker
sends a length-prefixed body beginning with four ASCII bytes `LODS`, followed
by UTF-8 JSON containing `id`, `source`, `levels` and shared `images`. When
the viewer advertises `compressed-lods`, the JSON after `LODS` may instead be
`ZLIB` and a complete zlib stream of it, bounded like `compressed-snapshots`
(64 MiB on the wire, 256 MiB decoded); plain bodies stay accepted. `levels`
is ordered Lowest, Low, Medium, High. Each level contains the regular wire
`mesh`, `slots` mapping its nonempty surfaces to High, and a bounded `origin`
label. Errors send `id`, `source`, `error` instead. The viewer validates the
bundle on its transport worker and reuses the strict mesh decoder; it never
places these scenes in the live render mailbox. Request identity is checked
before decoding and again before publication. Stale responses are ignored;
requests are transient, cancelled on disconnect and never replayed. LOD replies
and acknowledgements do not advance or replace live mesh revisions.

Snapshots have `protocol`, `revision` and `meshes`. Each mesh has `name`,
`joints`, column-major `inverse_bind` matrices, and `faces`. The optional
`static-meshes` capability permits empty `joints` and `inverse_bind` arrays;
all static vertex joint indices and weights must be zero. A nonempty joint
palette still requires valid positive weights. The optional
`source_id` is a non-null UUID unique within a snapshot, identifying a scene's
synchronization entry, never a grid asset. The add-on sends it only when the
viewer advertises `source-ids`; older viewers continue to receive v1 meshes
without that field. Older add-ons work with name-based identity.
The optional `object-links` feature adds `link: {parent, offset}` to a static
mesh. `parent` is a synchronized, unskinned root source UUID; `offset` is the
child origin minus root origin, in metres in the same baked coordinate frame
as its vertices. Each source keeps its own geometry and identity. Roots have
no link, and the exporter flattens explicit LiveMesh groups and inherited
Blender parenting to the same format. Missing, cyclic, rigged,
self and excessive-offset links are rejected before installation. The worker
orders roots before children independently of the synchronization-list order.
A peer without this feature receives a clear update error for linked scenes.
The optional `lod-inputs` feature adds `lod_inputs` to a mesh with a
`source_id`: 16 lowercase hex digits, a hash of what its lower levels are
prepared from (each level's settings, the mesh it takes and that mesh's
edits). It is not part of the geometry: the viewer leaves the preview and its
thumbnail alone and only asks for the levels again when it changes. Peers
without the feature never receive it.
The optional `import-revision` feature adds `revision` to the reply that
carries an object's prepared levels: the snapshot revision of the scene
those levels were read from, which the add-on captures in the same tick. The
viewer records that revision's digest for the row, once the snapshot comes
if it has not yet; a revision never streamed (a later one replaced it) leaves
the row unknown, and it asks for the levels again. Peers without the feature
never receive it. Their replies name no version: the row takes the levels but
is never marked current. Its LiveMesh card says **Unconfirmed**, with **Try
again**, and the viewer asks for the levels again only once the object
changes. One exception: when the object changed after the viewer asked, it
asks once more at once.

A face contains
linear RGBA `color`, `vertices` and triangle `indices`; a vertex has `position`,
`normal`, `uv`, four `joints` indices and four `weights`. `meshes: []` removes
all previews. No paths, executable commands, grid URLs or asset UUIDs are
accepted. The socket thread parses and encodes meshes and publishes one
replaceable latest snapshot; Blender's socket thread also uses a single
latest snapshot and never accesses Blender data.

An optional root `images` array holds `width`, `height` and Base64 `rgba`
(RGBA8, top row first). A surface's optional `material` contains `metallic`,
`roughness`, linear `emissive`, `double_sided`, `alpha_mode` (`OPAQUE`, `BLEND`,
`MASK`), four `textures` indices (base, normal, ORM, emission; null if absent)
and four UV `transforms` ([offset U/V, scale U/V, rotation radians]). Surface
`color` is the linear base factor. Color images use sRGB, data images linear.
Missing material/image fields preserve the original v1 color-only behavior.

Blender API references: [evaluated dependency graph](https://docs.blender.org/api/4.3/bpy.types.Depsgraph.html),
[object mesh capture](https://docs.blender.org/api/4.3/bpy.types.Object.html#bpy.types.Object.to_mesh),
[mesh corner normals and triangulation](https://docs.blender.org/api/4.3/bpy.types.Mesh.html).

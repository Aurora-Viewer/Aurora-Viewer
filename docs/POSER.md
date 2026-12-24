# Local photo poser

Local trial for [issue #727](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/727),
based on the merged IK workbench (PR #893) and the supplied Poser
handoff and mockup. Issue #727 remains open while grid validation is pending.
The human validated the local demo on 2026-10-23 and authorized main integration on 2026-10-24. Two-client grid validation remains required.

The poser edits joint rotations and scales directly and moves joints through
their articulated ancestor chains. It reuses the shaped Bento
skeleton and transform tools from the IK editor. Its selection, overlays and
pose history are independent of IK Edit's.

## Posing

Open **Build > Poser**, or add Poser to the toolbar. In the photo mode's
viewfinder, which hides the rest of the interface, the dock's wand button
opens it over the shot (#1389): its joints take their clicks before the
focus, and a worn HUD keeps its own. The window follows
the layout validated on 2026-10-24: the subject strip (subject, posing
status, "Visible to you only" with the full notice as tooltip, Start / Stop),
the tabs, the joints column on the left and the selected joint on the right,
then the file footer. The subject button opens a menu with yourself and your
owned animesh roots, then every nearby avatar with its consent action (see
Consent). Other subjects must be within 50 m, in the same region and unmuted.
Several subjects can retain independent poses at once. Eligibility is
checked every frame; losing it removes the corresponding local pose.
An active pose follows shape and worn-mesh rest changes: joint positions and
scales are rebased while authored rotations, locks and undo history are kept.
This extends the Legacy Viewer behavior, which does not rebase an open pose
after a shape change.

### Compact window

The poser opens in the full window described above, as the Legacy
Viewer's. A small window is an Aurora addition: the title bar's ⤡ button
switches to it, and ⤢ back; the choice is remembered, and the other window
opens with the same top right corner. Both windows share the subject, the
pose, the undo history, the joints selected together and the settings.
With joints selected together (Shift + click on their markers), the
selected joint's row is followed by "+ n joints move with it" and Only
this one; Reset acts on all of them, as in the full window.

- **Head**: the subject's picture, name and state (a teal dot that breathes
  while posing). The picture opens the subject menu. Every other avatar
  posed, or who accepted, has a small picture at the right (a "+n" past
  four): a click poses that one.
- **Groups**: Body, Face, Hands, Other and Physics in one segmented strip.
- **Transform, depth of field and side**: Rotation / Position / Scale, the
  depth of field switch, then Left / Right / Mirror.
- **Selected joint**: a disclosure row with its name (a violet dot when it
  is edited) and its values (X · Y · Z). Opened, it shows Fine-tune:
  Handles Show / Hide, an X, Y and Z slider, the full window's, and for
  Scale Values Total / Change.
- **Last row**, three groups of one kind each: picking (the eye, Ctrl +
  click body parts, Ctrl + click avatars), going back
  (undo, redo, reset) and files (Save, Load, Upload). The reset greys out
  when it would change nothing; its tip names the joint; with Shift it
  resets the whole pose. Save is a small form: the name, BVH, pelvis,
  priority, Save to the library, and Save as… (the file chosen in the
  system dialog). Load lists the library, with the load mode in a submenu
  and Open file.
- **Start / Stop**, alone across the window under the last row.
- **Options** (the title bar's gear): only the settings the window does not
  show itself: stop posing when the window closes (and the question before
  losing the pose, shown while it is on), joint markers only when the cursor
  is over the avatar, natural rotation, and the question before replacing a
  pose. The full window's settings hold them all.

Posing in the compact window goes through the markers and gizmos in the
world, and the Fine-tune sliders; the joint list and the trackball are in
the full window.

**Other parts with Ctrl** (Ctrl + click body parts on): holding Ctrl over a
part that another group governs (a hand while posing the Body) tints it in
the accent, with "Ctrl + click: Hands" by the cursor, and Ctrl + click
selects its nearest joint and opens its group. Without Ctrl nothing shows
and the click stays the world's (in the photo mode, a plain click on the
face still sets the focus, and a Ctrl + click on a part stays the
poser's instead of passing to the world). The wings and the tail are
offered only when a worn rigged mesh uses them.

**Drawn and picked from the meshes** (an avatar: you, or a resident who
accepted): the part lights on the avatar's own meshes as they are drawn,
its body, a Bento head, mesh hands, rigged clothing, with a tint that fades
where the skin passes to the next part (a knuckle, the neck) and a soft
halo on the outer outline only. The part under the cursor is the one the
mesh shows there: the part carrying the most combined skinning weight at
the pixel under the pointer, read on the GPU (a frame or two later). A
Ctrl + click selects that part's nearest joint. Visible accessories in
front of the avatar hide what is behind them, including blended ones;
the invisible back of a one-sided face does not capture the hover.
The face takes the whole head and a hand its
palm (the wrist), and the body stops at the neck and the wrists. A part
the meshes do not weight (the system head is weighted to the head alone,
its hands to the wrists) lights through the bone it hangs from. An animesh,
and the first frames before the GPU answers, use the outline built from
the bones: the body without the head, the hand reaching its wrist, the face
an oval that follows the head.

The subject menu (both windows) uses the People list's rows: the picture,
the name over the account name, and the distance at the right in Near
you's colours. A nearby avatar's square button reads Ask, Asked (a click
cancels), Accepted (a click poses them), Declined or No answer.

**Hiding the armature**: the eye (the full window's title bar, the compact
window's last row) hides the bones, the joint markers and the handles in one
click, to judge the pose or a photo's framing without them; the next click
brings them back with the same joint selected. While they are hidden the
pose stays, the sliders, undo and reset work, a click on the avatar in the
photo mode sets the focus, and the two Ctrl + click choices wait, greyed.

**Markers on hover** (Settings › Handling, and the compact window's gear):
the joints and shafts fade in while the pointer is over the avatar being
posed, and out when it leaves; the selected joint's gizmo stays, and a drag
keeps them.

**Clicks in the world**, in both windows (Aurora's own: the Legacy Viewer
changes joint from its list only): a click that no joint, shaft or gizmo
takes unselects the joint, and the pelvis is not picked again by itself (a
click a worn HUD takes leaves it selected); Ctrl + click on another avatar
posed, or who accepted, poses that one at once (with Ctrl held, their
skeleton shows under the pointer). A plain click on them stays the
world's: a photo's focus, a HUD drawn over them.

**The Other tab** lists only the bones a worn rigged mesh uses or the pose
moved (Aurora's own: the Legacy Viewer lists them all). The bones inside the
body (the spine, the groin, the skull) are left to the full window's list,
even used, posed there with the sliders and the trackball, with no markers
nor handles in the world: the spine's are collapsed pairs whose markers sit
upside down over the torso and whose moves tear the body apart, and the
body's own bones bend it. Unused, the wings, the tail and the hind limbs
rest unseen.

In the compact window's Other tab, a mesh that uses only the bones inside
the body says so and points to the full window.

**Ctrl and the handles:** where Ctrl shows another part or avatar under the
pointer, the selected joint's handles let the pointer through, so the Ctrl +
click reaches it (a rotation sphere over the body); elsewhere they keep Ctrl
(its temporary rotation, a handle's click in the photo mode), and a drag
already begun keeps them.

Reset on the selected joint, with Mirror chosen, also resets its
counterpart, as the Legacy Viewer's mirror does (`FSPoserAnimator::resetJoint`).

The pose captures the displayed shaped skeleton and overrides its final
animation palette. Body, Face, Hands, Other joints and Physics expose the
actual Bento joints and collision volumes. Whole-avatar movement is the
first Body row. Each joint pair has one row: the **Side** selector above the
list (Left / Right / Mirror) chooses which one is edited, and Mirror is the
symmetry (the left joint is edited and its counterpart follows). A joint
picked in the world shows its side in the selector. The Hands tab has the
five presets, applied to the chosen side (both in Mirror, in one undo step),
and a finger grid: finger × base, middle and tip. Edited joints have violet dots, including their
in-world markers.
**Several joints at once**: Shift + click a joint's marker, row or finger
cell (Ctrl + click works in the lists too) adds it to the selected joint, or
takes it out; a plain click selects one joint again, and "Only this one"
under the joint's name does the same. The joints added follow every change
of the selected one: the same turn in their own frame, the same move, the
same scale ratio, so both eyes look the same way (Mirror would turn them
in opposite directions). Their markers have a thinner ring and their rows
are lit. Mirror, Reset joint and the world pin apply to all of them, as in
the Legacy Viewer's multi-select joint lists. Dragging another joint of the
selection makes it lead the others. Changing tabs keeps only the joints
the new tab shows, and the Side selector swaps a selected pair's lead.
Only the active tab's joints and shafts are visible and selectable. Changing
tabs selects a joint in that group and replaces the previous group's gizmo.

Use the Rotation / Position / Scale inspector, rotation trackball, axis
sliders or in-world movement/rotation/scale gizmos. The trackball's axes and
drag directions follow the current camera, including orbit and roll.
Horizontal and vertical trackball drags rotate the joint with the pointer.

The poser does not move the camera by default, as in the Legacy Viewer. Two
Aurora options in Preferences › Camera › Behavior change that, both off by
default: "Frame the avatar while posing" frames the avatar when the poser
opens and a joint when a click selects it (never a drag, a side or tab
change, nor the photo viewfinder), and "Keep the camera still while posing"
stops the camera's own follows and its reset on movement while you pose.
Rotations use the joint's parent
frame in degrees; positions use avatar axes in metres; scales are factors.
Delta mode is
relative to the captured initial pose. Children follow their parent with
the normal skeleton scale rules. Parent offsets are retained during positional
edits: moving a wrist bends its shoulder/elbow chain, without detaching or
stretching the hand away from the forearm. A target beyond the chain's reach
is clamped. Only the unparented skeleton root translates freely. Explicit
scale edits still change proportions through the normal skeleton rules.
A world lock attempts to hold a joint's position and orientation when its
ancestors or subject move, yielding at reach limits to preserve attachments.
The rotation gizmo has an outer, camera-facing ring beyond its three axis
rings, shown in amber when the pointer comes near it: dragging it turns the
joint about the line from the camera to the joint, in the pointer's
direction. The axis rings win where they are close; locks, Mirror and undo
apply as for the axis rings.
Scale has local X/Y/Z cube handles and a central uniform-scale cube. Drag an
axis cube outward to enlarge that channel, or drag the central cube right/up
to enlarge all three channels. Scale values stay bounded and keep their
sign: some shape sliders mirror a face or pectoral joint on one axis (Head
Shape at 100 does it to the forehead), and the poser keeps that axis.
Dragging a joint marker directly rotates or moves that joint, according to
the selected transform mode. This changes the pose without assigning a target.
A saved pose loads as it was saved: a joint moved by position, with Move this
joint only or not, keeps the offset the pose gives it, and a joint moved by
hand keeps its own when a load brings no position for it. Only a position the
file gives whole rather than as a change (`.anim`, `.bvh` and the old pose
file formats) belongs to the shape the file was made on: there the joint keeps
its captured shaped offset, and its displacement is retargeted through joint
rotations.

The joint's header holds its own actions: the world pin (lit while locked),
Mirror (copies the joint to its counterpart) and Reset joint. The **Whole
pose** group holds Flip, Left → right, Right → left, T-pose and Reset all.
Mirror on the Side selector mirrors ongoing edits. The hand presets
Relaxed, Fist, Open, Point and Pinch follow the Side selector. Undo/redo is independent per subject and retains 64 checkpoints;
a continuous drag creates one checkpoint. A number typed in a joint's
Rotation, Position or Scale box is applied once, on Enter or when the box is
left (to the joint it was typed for, when a click selects another), and is one
checkpoint too; Escape gives it up. The title bar's curved arrows undo
and redo, as do Ctrl+Z and Ctrl+Y (or Ctrl+Shift+Z), unless a text field has
the keyboard or the build tools' window is in front of the poser's (their
Undo then). Gestures bound to these keys wait while the poser is open. Reset joint / Reset all restore
the captured initial channels. T-pose restores the rig's neutral rotations.

Stop releases a subject's pose while retaining its edits for Start. Closing
stops posing by default; disable that setting to keep poses with the window
closed. Switching to IK editing, teleporting or logging out releases the
poser. Poses affect only this viewer, including poses of other residents.

## Library and files

Save reports the saved file’s full path. Load > Pose library opens the saved
poses directly; its Open folder button opens their directory in the file manager.
File pickers start in that same directory.

Save writes a named `*.aurora-pose.json` under the current account's local
`poses/` directory. It retains rotation, relative translation, scale and
world-lock flags, without subject IDs, avatar names or world coordinates.
The book in the title bar shows the library in the joints column's place
(the window keeps its size): back arrow, refresh, open folder, search, the
entries with their date; a double click loads everything. Save's menu (its
chevron) holds the optional BVH output next to the pose file, the pelvis
unlock and the priority. Load's menu holds the four modes, applied to the
selected library entry while the library is shown or to a file chosen
otherwise, and "Open a file".

Load accepts Aurora pose documents, native `.anim` files and `.bvh` files,
up to 4 MiB. Animation imports sample their first frame. The four load modes
are All, Rotations only, Unedited joints and Selective rotations. Selective
loads preserve joints already edited in the current pose. Loading finishes
on the subject originally chosen, even if the picker changes during I/O.
World locks are reanchored to the destination subject.

Files and uploads contain what you authored, as in the Legacy Viewer
(`FSPoserAnimator::getJointExportRotation`, `FSFloaterPoser::savePoseToXml`):
the pose captured when posing starts is what the changes apply to, and stays
out of them. **T-pose** clears it, so a pose built from there is saved
complete; a hand preset or a loaded file does the same for its joints. Reset
brings the captured pose back, and undo restores this state with the pose.
A pose document stores complete joints as they are and the others as changes,
which apply to the destination's own pose (the Legacy Viewer's "Save Diff").
Files saved before this are read as complete. BVH and uploads write the same
changes on the rest skeleton: an untouched capture exports a T-pose.

The screen shows what such an export writes (#5275). While **Also .bvh** is
ticked, a joint drops the rotation the captured animation gave it as soon
as you change it and keeps your change on the rest skeleton, as in Firestorm
(`FSJointPose::setPublicRotation` with its base zeroed while "Also save BVH"
is on). A turn is given to the joint as the export writes it, from the
drag's first step: the joint jumps once to the exported pose, then turns. A
ring of the joint's own axes turns it about that axis, and the export holds
that turn alone, as Firestorm's bone frame does (`FSManipRotateJoint::drag`
hands the turn over in the joint's own frame); a ring of the world's axes,
the outer ring, a free rotation and the window's ball give the world's turn
to the exported joint, and Mirror reflects what is shown. A slider keeps the
value you give it, which is what the export writes. A position move starts from the exported pose: at its
first step the joint and the chain it bends show what the export writes,
changed or not, and the joint then moves as far from there as you drag it.
It jumps once to the exported pose, as in Firestorm
(`FSPoserAnimator::saveDragStartPose`, `moveJointFromDragStart`), and is not
brought back to the place the animation gave it; "Move this joint only"
bends no joint and releases none. A world lock holds only a chain that shows
what the export writes, as in Firestorm (`pullPinnedJointToPin` clears a pin
whose joint, parent or grandparent still has its captured rotation while
"Also save BVH" is ticked): a joint whose chain still follows the animation
cannot be locked while the option is on. The window says so and names the
joints to turn first: those the lock bends that still follow the animation
(the joints of the limb, and up to the chest for a shoulder). Moving a wrist
or an ankle with its chain shows its whole limb as exported and does it too;
a joint moved alone, or one that moves directly, leaves them on the
animation. Such a lock goes when the option is ticked or at
**Upload as animation…**. With the option on or off, a lock also goes when a
joint of the chain it bends starts to count from the rest rotation (shown as
exported, a hand preset, a loaded file, a counterpart given by Mirror or a
mirrored edit): it was read on a pose that joint no longer holds, and the
chain is not bent back to it. Lock the joint again on the pose shown then.
A drag ends once another pose took the place of its own under it (Ctrl+Z
while you drag, a file that finishes loading), with the option on or off:
what a drag aims at was read on the pose it began on. Start a new drag.
The joints you leave
alone keep following the animation and are not exported; Reset joint gives a
joint back to the animation. Ticking the option shows the joints you had
already changed the same way, at once. With the option off, posing over an
animation looks as before, and **Upload as animation…** makes the same
change at the click, so that the pose on screen is the one the preview and
the uploaded animation show. Each is one undo step, and the window says what
happened. Save names the `.bvh` it wrote next to the pose file.

The Rotation and Position values (sliders, fields, the compact window's
readout) show your change alone, as Firestorm's do
(`FSPoserAnimator::getJointRotation` and `getJointPosition` read the joint's
own rotation and offset, never the base the animation gave it): right after
a capture every value reads zero, whatever the animation makes of the joint,
and a Rotation stays at zero until that joint is turned (by you, or by a
move that bends it). A Position is how
far the joint stands from where the pose without your changes puts it: the
joints carried by one you turned or moved read that travel too. A joint
still on its captured rotation counts from the captured pose: zero is where
the animation holds it, and the export writes the change. A joint whose
rotation is exported in full (after T-pose, a hand preset, a loaded file, or
once it shows what the export writes) counts from its rest rotation: right
after T-pose every value reads zero, and zero is the T-pose. Aurora used to
offer a "Total" reading of the whole angle and place, the animation's
included; it is gone for these two transforms. Scale keeps the choice
(Values Total / Change, "Sliders show only my change" in the full window): a
size holds nothing of the animation.

BVH export writes the actual skeleton hierarchy in inches and Y-up, with
a reference frame and two identical posed frames. The pelvis-unlock setting
controls root rotation and translation. Native animations and BVH have no
scale tracks; BVH also omits collision volumes. The Aurora pose document
retains those channels. **Upload as animation…** reuses the existing native
encoder and opens the normal import preview. The Poser stays open, with every
subject's pose and undo history intact, so you can prepare the next subject's
animation or cancel the import without restarting the pose. Upload and the simulator price
confirmation still require the human's action; saving never uploads.

## Consent

The subject menu lists every nearby avatar without probing their viewer or
bridge. Ask needs the worn bridge (the dialog is shown by its query
service): until that service answers the button is disabled and the menu says
why: the bridge is starting, it was taken off, it failed, or it is worn but
its query script stays silent for 10 seconds. The last two offer **Repair
Aurora bridge**, the Movelock window's Repair. Ask sends one explicit request,
with Cancel while pending. The Poser and the IK Poser (couple mode) share the
same consent.

The consent is asked the way any posing HUD asks it, whatever viewer the
resident uses: our bridge shows them a standard script dialog (`llDialog`),
in our language, with **Yes**, **Yes, always** and **No**. It says the pose is
on our screen only, how to stop, and what "Yes, always" adds. Once they
accept, a second dialog explains how to stop
at any time, and the same text comes to them in an IM, which stays in their
history: the dialog's **Stop** button, or `/2525 stop` in nearby chat (the stop
channel, `POSE_STOP_CHANNEL`; not 99, which many HUDs use). Chat is heard
within 20 m, hence the button. Stopping says a short line to them alone
(`llRegionSayTo`) and ends our pose at once, with a notice. Viewers title a
script dialog with its owner's name, but an object's IM with the object's name
alone: the IM starts with our account name, so that their history shows who
they said yes to.

Nothing goes from our viewer to theirs: no message between viewers, no
probe (Second Life's shared experience policy; AGENTS.md, "No data of our
own in shared places"). The answers come from the resident's own avatar key
(dialog buttons and chat), which no object can speak as; the viewer checks
the worn bridge root, owner and region before reading the private owner-say
tag, and needs the matching request ID and peer. No answer after 60 seconds
expires the request; refusal and timeout impose a 10-minute cooldown. Muted
residents cannot be asked. Their Stop, our Cancel, either leaving the region,
a teleport or a logout end the consent; the bridge forgets every consent on
a region change too.

### "Yes, always"

A plain Yes lasts while both stay in the region. **Yes, always** keeps the
permission: only the resident can choose it, in their dialog. Firestorm and
Alchemy never pose another resident
(`FSFloaterPoser::havePermissionToAnimateOtherAvatar` says no), so these rules
are Aurora's own.

- **Where it is kept**: on the poser's computer only, in the account's folder,
  one file per grid (`posing_permissions-<grid>.json`: their id, their name,
  the date). Nothing is written on the grid.
- **At the next meeting**, the viewer has the bridge hold the permission again
  as soon as both are in the region, without a word to the resident. Their row
  shows **Always**, greyed until the bridge has confirmed it: before that,
  their Stop would not be heard, so they cannot be posed. A bridge that loses
  the permission meanwhile (its script restarts, it is taken off) greys the row
  again, and a pose already on ends if the bridge does not hold it again within
  30 seconds.
- **The first time it is used** at a meeting (posed, Person B of the animation
  editor, or turned to the camera by "Others look at camera"), the bridge tells
  them so in a dialog with a **Stop** button. A meeting ends after 10 minutes
  apart: a teleport together shows them nothing new.
- **Taking it back**: Stop, or `/2525 stop` in nearby chat, deletes the saved
  permission for good, whether they are posed or not. The poser's bridge has to
  be worn to hear them: in the same region for the button, within 20 m for the
  chat command.
- **The poser's list**: **Always allowed**, at the bottom of the subject menu,
  names everyone who said so, here or away, with a button that removes them.

### Who may pose me: `/2525 who`

A resident who accepted, with a plain Yes or "Yes, always", types `/2525 who`
in nearby chat, on any viewer. Each poser within 20 m whose bridge holds their
consent answers with a dialog: who they are, how long the consent lasts (this
region, or every meeting), and a **Stop** button that takes it back from them
alone. `/2525 stop` takes it back from everyone within 20 m. The words said
after "Yes, always" name the command.

- The bridge listens on the channel only while it holds a consent, and answers
  no one else. No answer usually means that nobody near them has theirs, but it
  proves nothing: a poser farther than 20 m, one whose bridge is off, or one who
  answered less than 5 seconds ago does not answer. Come closer, wait a few
  seconds and type it again.
- A poser who is away does not answer, and cannot pose them either: they have
  to be within 50 m.
  Telling a resident on any viewer of everyone would need data of our own on
  the grid, or messages between viewers. On Aurora, their own viewer remembers
  what they answered: the list below.
- The bridge only relays the question to our viewer, which writes the answer
  (`PoseKind::Who`, then the `hold` query with its notice), at most once every
  5 seconds. It gives our real display name and user name, whatever alias or
  name option this viewer uses.

A bridge that restarts in the middle of a session (taken off and worn again,
repaired) is handed every consent in force the same way, a plain Yes included.
The viewer asks its bridge one thing at a time about each resident, so that a
Stop is never overtaken by a consent still on its way, and hands it no more than
the 32 residents its script keeps. The bridge is sent one dialog at a time,
whoever it is for, and the next one once it replied, whether or not the resident
answered: `llDialog` stops its script for a second, and a reply later than 3
seconds counts as lost.

### Who may pose me: the "Can pose me" list

**Can pose me**, under "Always allowed" at the bottom of the subject menu, names
who the user of this viewer let pose them (`world/poser_consent/given.rs`). It
needs no bridge of ours. It is their own answers, kept on their computer
(`posing_given-<grid>.json` in the account's folder for "Yes, always"; a plain
Yes shows "In this region only" and goes with the region).

- **Where it comes from**: the dialogs and the line that the poser's bridge
  shows on any viewer, known by the object's name, its owner and the channel it
  answers on. Their texts are not read, nothing is asked of the other viewer,
  and nothing marks these dialogs for us.
- **It follows what their bridge confirms**, not what was pressed: the dialog on
  how to stop after a Yes adds them; the line that posing stopped takes them
  out, whether Stop was pressed there, in the dialog, or typed in chat.
- **Stop** presses the Stop button of the last dialog their bridge showed, heard
  anywhere in the region. Without one since both came to the region, it says
  `/2525 stop` in nearby chat, which takes the permission back from everyone
  within 20 m (the tooltip says so); farther, the button is greyed out.
- **No answer** after 8 seconds: their bridge is off, or they had already
  removed us, which tells nobody. The row stays, with Stop and a button that
  only takes it off the list.
- **Away**: the permission can only be taken back when both meet again. The row
  can be taken off the list; if they still have the permission, the notice of
  its next use puts them back.

## Settings and validation

The gear of the title bar opens the settings as a panel over the joint,
grouped Window (stop on close, confirm a close that loses the pose, DoF
while posing), Handling (markers, natural
alignment, trackball sensitivity) and Files (overwrite confirmation, BVH,
pelvis unlock, priority), with the note on the formats' limits.

The eye (next to the full window's gear, in the compact window's last row)
hides or shows the joint markers and gizmos in one click, the same setting
as Handling's switch: an open eye while they are
shown, a struck-through one once hidden. It follows the Legacy Viewer's
visual manipulators button (`FSFloaterPoser::onToggleVisualManipulators`);
Aurora keeps the choice at the next opening.

With stop on close, closing the window (its cross, Ctrl+W, the photo
viewfinder's wand) loses the edited joints of every subject. When some are
edited, a dialog asks first: **Minimize** keeps the pose in the window's bar,
**Close anyway** closes, Escape or a click beside it cancels; "Do not ask
again" turns the setting off. The Legacy Viewer closes at once
(`FSFloaterPoser::onClose`); Aurora asks so that no pose is lost by mistake.

Defaults were checked against the local Legacy Viewer source: stop on close,
joint markers and natural alignment on; DoF in edit, additional BVH, pelvis
unlock and overwrite confirmation off; trackball sensitivity 0.5. DoF while
posing permits the normal configured DoF effect, without enabling it globally.
Settings are saved through Aurora's existing settings store.

Main integration validation on 2026-10-24: the script parser, formatting and Clippy
pass; the complete workspace has 4,860 passing tests, zero failures and 29
ignored tests. The suite used one test thread on the shared PC. Twenty-three poser/consent
regressions cover actual pointer actions for both hands, visible scroll
clips, scaled text and window stability, pose/BVH/native files, eligibility,
history and authenticated consent lifetime. Rotation and articulated movement drags create one undo
step; idle controls preserve exact values, and stale IK Edit goals cannot
affect the poser. Camera orbit/roll is checked against
projected axes; pointer tests cover axis/uniform scale drags and tab-exclusive
marker sets. Seventeen native poser scenarios were inspected, with zero
runtime errors.
This does not validate real two-client LSL delivery.

Offline demos use `AURORA_DEMO=1` and `AURORA_DEMO_POSER=` with `self`, `frame`,
`connected`, `camera`, `scale`, `hands`, `face`, `misc`, `physics`, `library`, `settings`, `arm`, `bvh`, `bvh-move`, `animesh`,
`consent-accept`, `consent-always`, `consent-saved`, `consent-given`, `consent-refuse`,
`consent-timeout` or `consent-withdraw`.
Capture frame 620, or 485 for the lists of `consent-saved` and `consent-given`.
The synthetic answers exercise the real consent state
machine; they are not a substitute for the real dialog between two
residents.

Human checks: edit each tab and channel, use presets and undo, save/reload
each load mode, enable BVH and inspect its import, confirm overwrite, prepare
an animation import, switch subjects, and test both close behaviours. On a
grid, use two accounts (the posed one on any viewer) to verify bridge
reprovisioning, the dialog's Yes / No, Stop, `/2525 stop` and `/2525 who`, mute, timeout,
region departure and logout, and the "Can pose me" list on the posed side when
it is Aurora. Also validate owned and unowned ground/worn animesh and mesh/shape
overrides. The agent never logs into a grid or performs an upload.

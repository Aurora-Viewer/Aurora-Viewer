# Avatar

Your shape, your height, your animations, your gestures and your HUDs.

## Shape editor

Open **Appearance › Edit worn shape**, use **Appearance › Edit Shape** in your
avatar's right-click menu, or right-click your worn shape in the
inventory and choose **Edit**. Nine body/face categories and a filter expose the
shape parameters as 0–100 sliders and numeric values, with male/female selection
and height in metres or feet. The images show the minimum and maximum effect on
your body under neutral lighting; clicking one changes the value by one percent. Preview visibility
and height units are remembered. Scroll the wheel over the categories to move
between them. Hints use the worn head, including rigged and static mesh heads,
and retain their images while new assets are prepared.

A faint marker shows the original value of an edited slider. Use the restore
arrow next to that parameter's label to return only that value to its saved
baseline, without discarding other adjustments. The arrow is disabled for an
unchanged or read-only parameter and while a save is pending.

Changes are previewed locally until **Save**. **Save As** preserves the original
and wears the confirmed copy; Copy permission is required. **Cancel** restores
the current server appearance. Closing a modified shape offers Save, Discard or
Cancel. A shape without Modify is read-only and can only be copied unchanged;
a modifiable no-copy shape can be saved in place.

## Hover height

Open **Appearance › Hover Height** to adjust your height from -3 to +3 m.
Automatic adjustment is off by default. Enable it to estimate ground contact
from your foot attachments and apply your saved offset. A manual height
change disables automatic adjustment; the automatic offset controls keep
it enabled. **Affect camera view** decides whether the camera follows the
height change. Your hover height is remembered per avatar.

## Animation Overrider (AO)

The **AO** button of the bottom bar opens a compact panel: the set, the
previous / next animation buttons of the state being played with the auto
cycle button between them, the AO switch, and swimming or water walking. The
run and flight boosts are in Settings › Movement. Its **Settings** button
opens the full Animation Overrider, with its movement editor and the
animation lists by category (General, Ground, Jumping, Flying, Swimming).
Each account remembers its last animation in every list and independent track
after reconnecting; automatic cycling continues according to the set's options.
Swimming has its own lists at the surface and underwater. Sets are kept under `#Aurora/Aurora AO`; at first
start, the sets of a Legacy Viewer `#Firestorm/#AO` folder are brought over.
Import a ZHAO notecard from the same folder as its animations. The AO is off at first, as in the Legacy Viewer. `cao on` /
`cao off` turn it on or off; `cao sit` toggles the sit, `cao sit off` replaces
the sit and `cao sit on` keeps the standard sit, like the Legacy Viewer. The demo
scenario is described in
[the test options](TESTING.md#avatars-and-animations).

## Gestures

Open the gesture manager with **Ctrl+G** to activate, play or edit gestures.
Gestures can combine animations, sounds, chat messages and waits, with chat
triggers and keyboard shortcuts. Active triggers complete inline in local
chat; activation is also available from the inventory's right-click menu.

## HUDs

HUDs can be moved directly with Ctrl + drag (the key is configurable), without
opening the build tools. Hold the same key and scroll over a HUD to resize it
locally (Shift gives finer steps), including no-modify HUDs. Sizes from 10%
to 800% are saved per account by inventory name and creator, then restored on
new copies. Right-click a HUD to reset its size to 100% or forget its saved
size (the current copy keeps its size). While editing a HUD, scrolling
without the HUD key zooms the entire HUD view, revealing off-screen HUDs
while keeping their saved local sizes.

## RLVa

RLVa is off by default. Turn it on in **Preferences › RLVa › Enable
RLVa**: scripted outfits, furniture and experiences can then restrict and
drive your viewer with the RLV 3.4.3 / RLVa 2.4.2 commands. Turning it off
releases every restriction of the session and drops the queued commands;
attachment and folder locks never outlive the session. What is implemented,
command family by command family, is in [docs/RLVA.md](RLVA.md).

## Export your appearance XML

Open **Appearance**, click the gear menu and choose **Export my appearance XML…**.
Choose where to save `appearance.xml`. The option becomes available when your
own appearance has loaded. The file uses the Legacy Viewer’s appearance XML
format, including the shape parameters its wearable editor can import. It
holds the settings of everything you wear, items you may not modify included,
as in the Second Life viewer. It contains no texture or mesh files and does
not change what you are wearing.

To pose your avatar for a picture, see the [poser](POSER.md) and
[IK Edit](IK_EDIT.md).

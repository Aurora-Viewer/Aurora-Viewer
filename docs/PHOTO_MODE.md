# Photo mode

<img width="1920" height="1025" alt="The photo viewfinder: rule of thirds, the autofocus point locked on an avatar's face, the camera pad, the focal ring and the exposure readouts" src="screenshots/viewfinder.webp" />

## The viewfinder

Open the photo mode from the toolbar or with **Ctrl+Shift+S**. It opens in
the **viewfinder**: the world full screen under a camera's overlay, its
display switched between Full, Essential and Hidden with **I**. Click the
subject to focus: the lens hunts, the AF point turns green on the avatar's
face and beeps twice. **Enter** is a two-stage shutter (held: the focus,
released: the photo), the wheel zooms the camera as usual, Alt + wheel
drives the underlined value of the bottom bar (the focal length at first,
the distance for manual focus with focus peaking), Alt + Shift + wheel the
aperture and Alt + Ctrl + wheel the exposure; Alt + click and the camera's
drags work as everywhere. **N** switches AF-S, AF-C and MF, **V** the
avatar or point area, **Tab** opens the quick menu, **H** the help, and
the dock on the right holds the same for the mouse, with every setting of
the photo panel in a drawer of three tabs. Without the keyboard: the value chosen in the
bottom bar becomes a lens ring to drag (or − and +), the focus mode and
area are choices at the start of the bar, and the dock's joystick button
shows a camera pad (turn, slide, a spring-loaded zoom rocker, the tilt, and
orbit, free or first person). **L** or the AE-L button holds the automatic
exposure, and the quick menu has a 2 s or 10 s self-timer. The photo panel anchored on the right and the
Legacy Viewer's floater remain in Preferences › Aurora › Photo window.

While the photo mode is open, in every photo window style:
**Alt+Shift+L** switches Look at camera, **Alt+Shift+P** opens or closes
the Poser, **Alt+Shift+K** switches Freeze frame, and **Alt+Shift+G**
switches every filter off and back on as they were (each filter's own
switch, as its eye in the looks editor). Change them in Preferences ›
Shortcuts › Other › Photo.

## Destination and size

In the panel, choose a
destination (disk, inventory or profile feed), an aspect ratio and a
resolution. Disk photos support PNG, JPEG and BMP, with presets up to 8K (4K by default)
and a custom size of up to 15360 pixels a side, 15360 x 8640 in all. The
arrows beside a custom size swap its width and its height, to go from a
landscape to a portrait and back; locked proportions turn with it.
Inventory uploads use the grid's upload charge; the profile destination
offers a caption and an optional location.

## Photo quality

**Photo quality** temporarily raises graphics settings and draws the photo
at twice its size (up to a photo in 4K). The window also offers depth of
field (aperture, largest blur, quality, focus), exposure, time of day, cloud
pause and worn-light controls. Closing it restores your ordinary graphics and
lighting settings.

**Transparent surfaces** (hair, lashes, lace, glass) are drawn in their
**Exact** order while the photo mode is open, whatever Preferences › Graphics
say: overlapping surfaces are in their true order, even where several cross.
**Standard** sorts them object by object, which is lighter on the graphics
card. The Stochastic order of Preferences is for the view only, so it is not
offered here. Exact cannot be drawn with MSAA: SMAA replaces it for as long.
With Standard, Photo quality uses MSAA, up to 8×. If the video memory has no
room for Exact, the photo is taken in Standard and the viewer says so. A Mac
cannot draw Exact: photos there are sorted as in Standard and keep their MSAA.

## True lens

The usual depth of field blurs a finished picture, which shows around hair, in
mirrors and through glass. **True lens**, under **Depth of field**, makes the
photo of 32 to 256 pictures taken from all over the lens instead. Turn on
**Freeze world** to see it in the viewfinder: the usual blur shows while
anything moves, the true one about half a second after the camera stops. The
panel says how long a photo of the chosen size takes, and why the photo has
the usual blur when a true lens cannot make it: with a light painting, a
strobe or a 360° photo. **Largest blur** is greyed, as a true lens has none.
With **Highlights** up, every lamp out of focus is an even disc.

## Open shutter: light painting and strobe

The **Open shutter** button of the dock opens a panel with two pages; the page
chosen is the effect the photo has. Both work in the Avatar Studio too, which
has a painting and a recording of its own. Nothing of them is sent nor saved:
they last until you clear them, teleport, change region or log out.

- **Light painting**: the world freezes. Turn **Paint** on and drag with the
  left button to draw with a light; the mouse wheel pushes it away or brings
  it closer meanwhile. **Orb** shines all round and leaves a trail, **Torch**
  points at your subject and casts shadows. Each stroke of the list can be
  recolored, hidden or removed, and Undo and Redo go back and forth. Escape
  ends a stroke, then turns **Paint** off.
- **Strobe**: **Record** takes up to 10 seconds of you, or of the avatars you
  focus on (four at most). Then choose how many **Poses** the photo shows, from
  where to where on the timeline, and **Solid** or **Ghosts**, whose earlier
  poses can fade. Move the camera around them before the photo.

A 360° photo and a transparent background are greyed while either shows. A
large photo takes longer, with its progress shown; Escape stops it.

## Filters and effects

**Filters and effects**: the dock's three-circle button (or the **Filters**
section of the photo window) opens the effects panel. Its tabs hold the
Legacy Viewer's 30 photo filters, Aurora's 36 effects in five sections
(film, colour, lens, creative, depth) and **My LUTs**, where **Import a
.cube file…** adds a 3D LUT from Lightroom, DaVinci Resolve or Photoshop;
the search looks in all three. Point at an effect to try it live, click to
use it. **Replace the chosen one** swaps the selected effect, **Add on top**
stacks a new one (up to six): each line of **Active looks** can be switched
off, moved up or down, or taken out. The selected effect's **Strength** and
its own sliders (a glitch's amplitude and bands, a grain's size, a haze's
distance and colour…) are under the list, with **Default values**; your
settings are kept for each effect. **Before / after** puts a line on the
frame that you drag. The depth effects (Haze, Miniature 3D, Background blur,
Subject spotlight) focus where the depth of field focuses, or on the middle
of the photo. The photo is drawn with the same effects, at its resolution.

## Isolate your subject

**Isolate**: the dock's button under the shutter shows **All**, **My
avatar** (alone) or **My choice**: click avatars and objects in the scene to
add or remove them (a whole avatar with its attachments, a whole linkset),
listed by name with a cross each. With a transparent background (the
default) the photo has no sky, ground or water and is saved as a PNG whose
transparency follows the real edges, soft hair included.

A large photo is drawn in several parts and can take a few seconds. It keeps
what was isolated when you pressed the shutter, so you can go on and change
the choice for the next one. Leave photo mode meanwhile and it closes once the
photo is finished (a photo with light painting, strobe or the true lens stops
instead).

**My choice** also takes the HUDs you wear: they all show while you choose,
and a click on one adds or removes it without pressing its buttons. Once you
have chosen a HUD, only the HUDs you chose are on the screen and in the photo,
whatever the **HUDs** switch says. Choose HUDs alone, with no avatar or
object, for a picture of the HUD itself:

- **Fill the frame** (on by default) fits the HUDs to the photo's frame.
  Panels that a HUD keeps beyond the edge of the screen are left out.
- With the switch off, the HUDs stay where they sit on your screen.

The buttons of a HUD still work once you have stopped choosing, to open the
page you want in the picture.

## Menus and messages

**Ctrl + click** a pose ball, a piece of furniture or any scripted object: its
menu opens over the picture, left of the dock, and your choice is made without
leaving the shot. The menus of the HUDs you wear open there too. In a small
window the **Filters** panel steps aside for them, and comes back after. They
are never in the photo. With the display on **Hidden** they wait until the
interface shows again.

Messages and the other notices wait too, and come out when you leave the photo
mode.

## Free camera

Enable **Free camera** to move the camera with the movement keys while your
avatar stays put. Hold the right mouse button to look, use Shift to move
faster or Ctrl to move slower, and press Escape to return. The **Controls**
window provides camera and movement pads, saved camera positions and free
camera controls. A classic Legacy photo layout is available in
Preferences › Aurora.

<img width="1600" height="900" alt="The photo mode's filter panel: three effects stacked (silver black and white, old lens, glitch), the glitch's sliders, and the Aurora tab with its sections" src="screenshots/photo-looks.webp" />

Everything the photo mode can do is listed in
[All the features](FEATURES.md#a-photo-mode-like-a-real-camera). To pose
avatars for the picture, see the [poser](POSER.md).

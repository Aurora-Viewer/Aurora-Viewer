# NVIDIA DLSS (optional build feature)

> **The simplest way: the DLSS Compiler/Updater.** It builds and installs
> the viewer with DLSS, then keeps it up to date.
>
> - **Windows:** [download `aurora-dlss-updater.bat`](https://github.com/Aurora-Viewer/Aurora-Viewer/raw/main/scripts/aurora-dlss-updater.bat)
>   (right-click › *Save link as…*), put it in a folder of its own and
>   double-click it.
> - **Linux:** [download `aurora-dlss-updater.sh`](https://github.com/Aurora-Viewer/Aurora-Viewer/raw/main/scripts/aurora-dlss-updater.sh)
>   (right-click › *Save link as…*), put it in a folder of its own and run
>   `bash aurora-dlss-updater.sh` there, in a terminal.
>
> It asks which version: **Stable**, the latest release, or **Dev**, `main`
> with the newest changes, which **can be unstable**.
> Details: [The DLSS Compiler/Updater](#the-dlss-compilerupdater).

A viewer built with the `dlss` feature (off by default:
`cargo build --features aurora-viewer/dlss`) can draw the world with NVIDIA
DLSS super resolution. The viewer speaks only the public interface of
NVIDIA Streamline, NVIDIA's DLSS integration layer, whose headers are MIT
licensed. The files behind it are NVIDIA's, under NVIDIA's own licence, so
neither the viewer nor its package contains them: you download them from
NVIDIA and accept that licence yourself, once. A build without the feature
has no DLSS choice.

- **Windows:** NVIDIA's own signed Streamline release.
- **Linux:** NVIDIA ships Streamline for Windows only. The setup builds
  [sl-ngx](https://github.com/Aurora-Viewer/sl-ngx), an MIT library that
  implements Streamline's interface for Vulkan on NVIDIA's NGX, against
  NVIDIA's DLSS SDK.

A package of such a build made with `scripts/package.ps1 -Dlss` holds the
setup script next to the viewer: `dlss-setup.sh` on Linux,
`dlss-setup.ps1` on Windows. From a source checkout, run them from the
`scripts` folder. A Linux package of such a build may install the script
next to the viewer as `aurora-viewer-dlss-setup` instead. It is the same
script with the same options, and the viewer finds it under either name.
Where this guide, the viewer or the script itself says `dlss-setup.sh`, run
`aurora-viewer-dlss-setup`.

## Build it yourself

DLSS is not in the published downloads. To use it, build the viewer with the
`dlss` feature, for your own use. You need an NVIDIA RTX card (frame
generation: RTX 40 or 50, experimental), Git, [Rust](https://rustup.rs) and,
on Windows, the Visual Studio C++ build tools. On Linux, see first
[Installing on Linux](LINUX.md#building-from-source).
[The DLSS Compiler/Updater](#the-dlss-compilerupdater) does all of this for
you, on Windows and on Linux.

```powershell
git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
cd aurora-viewer
git checkout v0.9.15
cargo build --release -p aurora-viewer --features aurora-viewer/dlss
./target/release/aurora-viewer.exe
```

On Linux the viewer is `./target/release/aurora-viewer`. Then choose
**NVIDIA DLSS** in Preferences › Graphics › Anti-aliasing and follow
**Accept and install** (below).

- **Keep your build for yourself:** do not redistribute it. The licence
  permission needed to distribute a viewer with DLSS is not in place.
- **Do not use the viewer's Update on your own build:** it installs the
  official package, without DLSS. Take the new version's tag and build again.

### The DLSS Compiler/Updater

It does the steps above by itself, and nothing else is needed: no copy of
the repository. There is one script for each system, and both do the same.

**On Windows**, save
[`aurora-dlss-updater.bat`](https://github.com/Aurora-Viewer/Aurora-Viewer/raw/main/scripts/aurora-dlss-updater.bat)
in a folder of its own (for example `Aurora DLSS` on the Desktop, not the
Desktop itself) and double-click it.

**On Linux** (x86-64), save
[`aurora-dlss-updater.sh`](https://github.com/Aurora-Viewer/Aurora-Viewer/raw/main/scripts/aurora-dlss-updater.sh)
in a folder of its own and run it in a terminal, as yourself, without
`sudo`:

```bash
mkdir -p ~/Aurora-DLSS && cd ~/Aurora-DLSS
wget https://github.com/Aurora-Viewer/Aurora-Viewer/raw/main/scripts/aurora-dlss-updater.sh
bash aurora-dlss-updater.sh
```

(Without `wget`: `curl -fLO` and the same address.)

- **Which version:** it asks at each launch. **Stable** is the latest
  release. **Dev** is the development version (`main` on GitHub), with the
  newest changes: it is not tested as much and **can be unstable**. Enter
  keeps the version installed.
- **The tools:** it installs what the PC lacks, once you say yes. On
  Windows: Git, the Visual Studio C++ tools, Rust and CMake, through winget.
  On Linux: Git, the C++ tools, CMake, clang and the sound, window and
  Vulkan libraries, through `pacman` (Arch and its relatives) or `apt`
  (Debian, Ubuntu and theirs), with `sudo`, which asks for your password;
  Rust comes from `pacman`, or from
  [rustup.rs](https://rustup.rs) for your account. On another distribution
  it lists what is missing, for you to install. A Rust your distribution
  installed serves when it is recent enough.
- **The build:** 20 min to 1 h the first time, usually 10 to 20 min for
  an update. The disk space it takes, 15 to 25 GB on Windows and about 4 GB
  on Linux, is in a `build` folder next to the script (safe to delete, or
  use the clean option). The tools, and the `.cargo` and `.rustup` folders
  Rust keeps in your account, come on top.
- **The install:** the viewer goes in a `viewer` folder next to the script;
  the version before stays in `viewer-previous`. Keep no files of yours in
  these two: an update replaces them, and carries over a `skins` folder
  only. Windows gets a shortcut, Linux an entry in the desktop's menu,
  **Aurora Viewer (DLSS)**. Run the script again to update, and decline the
  viewer's own update.
- **NVIDIA's files** come from the viewer, as for any build (*Install*,
  below): the script never touches them.
- **Share the script, never the viewer it builds** (above).

Its options, on the command line:

| Windows | Linux | What it does |
|---|---|---|
| `-Stable`, `-Dev` | `--stable`, `--dev` | That version, without the question |
| `-Check` | `--check` | Only says whether an update is there |
| `-Force` | `--force` | Builds and installs again, even when up to date |
| `-Clean` | `--clean` | Deletes the `build` folder; the next update builds everything again |
| `-Demo` | `--demo` | Plays every step without downloading or building anything |

## Install

**From the viewer** (Windows and Linux x86-64): in Preferences › Graphics
› Image › Anti-aliasing, choose **NVIDIA DLSS** (or press **Install…**
under its note). The viewer shows NVIDIA's licence; **Accept and install**
downloads the same files as the setup scripts below, from the same pinned
releases and commits, checks each one's SHA-256 (and, on Windows, NVIDIA's
signature on each DLL), and puts them in the folder (*What is installed,
and where*). On Windows only the files the viewer uses are read out of
NVIDIA's Streamline zip, about 58 MB; a proxy that refuses range requests
gets the whole zip (276 MB), kept in the temporary folder until the
install ends or the licence is turned down. On Linux the viewer builds
sl-ngx itself and needs only `g++` (or the compiler `CXX` names) and the
Vulkan loader, about 118 MB of downloads (the files as they land; the
setup script's figure below is git's compressed transfer of the SDK). A
download that stalls for a
minute fails, and the dialog says why. Then **Restart now** starts the
viewer again with DLSS chosen.

**With the setup script**, on Linux:

1. Run, in a terminal, from the viewer's folder:

   ```bash
   ./dlss-setup.sh
   ```

   If a package installed it as `aurora-viewer-dlss-setup`, run that
   instead:

   ```bash
   aurora-viewer-dlss-setup
   ```

   It downloads the Linux files of NVIDIA's DLSS SDK at a fixed commit from
   <https://github.com/NVIDIA/DLSS> (about 60 MB through git) and shows
   you NVIDIA's
   licence. Once you type `yes`, it downloads sl-ngx at a fixed commit,
   builds it against the SDK and installs. It needs `git`, `make`, `g++` and
   the Vulkan headers (Arch: `vulkan-headers`; Debian, Ubuntu:
   `libvulkan-dev`). Already have the SDK? `./dlss-setup.sh --sdk <its folder>`.
2. Start the viewer (restart it if it was running).
3. Preferences › Graphics › Image › Anti-aliasing: choose **NVIDIA DLSS**.
   On Linux, the first time in a run, NVIDIA's library starts only now,
   and the window does not respond meanwhile (0.6 to 0.9 s seen with an
   RTX 5090, about 13 s after a driver update); a line under the choice
   says so until DLSS is ready.
   Its group below, **NVIDIA DLSS** (there only while NVIDIA DLSS is
   chosen; FSR's group stands in its place otherwise), chooses the mode:
   how much smaller the world is drawn before DLSS rebuilds it at the
   window's size (DLAA keeps the window's size), and the model: Automatic
   lets NVIDIA pick one per mode (a driver update may change it); K, L or
   M pins one in every mode. DLSS no longer sharpens by itself:
   Preferences › Graphics › Image › Sharpness (CAS) applies after it, as
   after TAA.

NVIDIA graphics cards (RTX) only. On another card, or when the driver does
not open DLSS, the choice stays greyed with the reason, and the log says why.
When NVIDIA's library refuses DLSS while the viewer runs, FSR draws, DLSS
stays chosen with its mode and model, and the reason shows under the list
with a **Try again** button (it is not asked again by itself until another
device opens). Changing the model makes only the DLSS feature again. The
second camera and the VR eyes draw DLSS too; when it fails there they draw
FSR, and Preferences shows the main view's state, plus a start of NVIDIA's
library refused for any of them. Each eye falls back on its own, so after
a failure the two eyes can differ (DLSS in one, FSR in the other) until
**Try again**. For VR the headset's
device is opened with what DLSS needs too; if NVIDIA's library cannot add
that, FSR draws while the headset is in use and Preferences says so. DLSS in
VR was run on Windows by a contributor (Quest 3, Meta's OpenXR runtime
over Link, 2026-11-24): both eyes drew DLSS, and the window drew it again
after leaving VR. Not run in VR on Linux.
After a graphics driver reset (the device lost and opened again), DLSS
starts again on the new device, with any earlier refusal forgotten; if
NVIDIA's library refuses it there, FSR draws. On Windows that holds only
where Streamline had not started on the lost device; otherwise DLSS stays
off until the viewer restarts (*Windows*, below). Nothing of NVIDIA's
is called on a lost device. If NVIDIA's library is still busy on the lost
device after a second, it is left as it is and the new device opens
without DLSS: FSR draws, and Preferences says so. The same
holds when a closing window's render thread stays stuck in the GPU or
the VR runtime with DLSS started on a device that still works: its DLSS
is kept as it is, never ended under it, and the next device opens without
DLSS. If that device was lost, or DLSS had not started, the next device
starts DLSS as usual; if the thread returns later, its DLSS is shut down
then, and the devices after it start DLSS again. On Linux, after a library
still busy on a lost device, the next device that opens with it free
starts DLSS again. When the video memory refuses what DLSS needs, FSR
draws, Preferences says DLSS failed, and the next remake of the targets
(a resize, a setting) tries again.
Film export from the Director keeps the window's DLSS aside while it draws
its frames at their own size, so neither is made again for each frame.
The settings file keeps DLSS as FSR with DLSS on, so a viewer without DLSS
sharing the settings folder (a build without the feature) draws FSR. An
anti-aliasing chosen in such a build turns DLSS off in the settings, so
the DLSS build does not pick it again; only opening Preferences there
leaves it on.
Help › About and the Dev Toolbox name what drew the last frame: NVIDIA
DLSS, DLAA or DLSS Ray Reconstruction, or FSR 3.1 while it stands in for
DLSS. The crash report writes the same as `aa-dlss<mode>`, `aa-dlaa`,
`aa-dlss-rr<mode>` or `aa-fsr<mode>`, the mode as the setting's number.
While the window is being resized FSR draws, and DLSS is made once the
size has held for a moment.
With stochastic transparency on, the transparency pass keeps its own
temporal blend before DLSS, which gets no reactive mask for it: moving
blended faces may leave a double trail. Not yet compared side by side.

## What is installed, and where

On Linux the folder is `$AURORA_DLSS_DIR`, else
`$XDG_DATA_HOME/aurora-dlss`, else `~/.local/share/aurora-dlss`:

- `libnvidia-ngx-dlss.so.<version>`, copied from the SDK's
  `lib/Linux_x86_64/rel`, `libnvidia-ngx-dlssd.so.<version>`
  beside it for Ray Reconstruction (optional: the driver ships its own),
  and `libnvidia-ngx-dlssg.so.<version>` for frame generation (optional);
- `libsl_ngx.so`, sl-ngx built against the SDK
  (`make DLSS_SDK=<the SDK>`), and the same as `libsl_ngx.<commit>.so`,
  named after the sl-ngx commit it was built from (its first 12
  characters). It holds NVIDIA's NGX core from the SDK's
  `libnvsdk_ngx.a`: keep it for your own use;
- `NVIDIA-DLSS-LICENSE.txt`, NVIDIA's licence you accepted.

The viewer names its Vulkan instance and device to sl-ngx
(`slSetVulkanInfo`, Streamline's manual hooking).

To update DLSS, run the setup again. To remove it:
`./dlss-setup.sh --remove`. Both refuse an `AURORA_DLSS_DIR` anywhere
inside an SDK checkout.

**After a viewer update.** Each viewer version names the sl-ngx commit it
was made for, and loads `libsl_ngx.<commit>.so` when the folder has it
(else `libsl_ngx.so`). When the folder lacks it, the viewer runs
`dlss-setup.sh --update` in the background at its start. It downloads
NVIDIA's DLSS SDK again (its licence, headers and Linux files, about
60 MB), builds that commit against it, installs sl-ngx under its versioned
name only (keeping the three newest, so viewers of other versions on the
PC keep theirs) and replaces the folder's `libnvidia-ngx-dlss*.so` with
the SDK's. Its output goes to `update.log` in the folder. The new
sl-ngx is used from the next start; until then the viewer runs with the
one it loaded. Preferences › Graphics › Image › NVIDIA DLSS says it under
**Frame generation**: being built, built (restart to use it), or why not.
Once it has finished, with DLSS chosen, a dialog says it too, once per
run: built, with **Restart now** (the viewer quits as usual, logging out
first in the world, and starts again) or **Later**; or not built, with
what to run. The update never shows NVIDIA's licence: when the SDK's licence differs
from the one you accepted, it stops with status 3, and you run
`./dlss-setup.sh` to read it.

One run of the script at a time changes the folder: an install, `--update`
and `--remove` each hold a lock, `.aurora-dlss.dlss-setup.lock` beside the
folder (named after the folder), where `flock` (util-linux) is installed;
without it, runs are not kept apart. An install or `--remove` started during
another run waits for it and says so; `--update` does not wait: it exits
with status 4 at once, writing nothing (not even `update.log`), and
Preferences says the update is running. `./dlss-setup.sh --help` lists its
exit statuses.

## Ray Reconstruction

Preferences › Graphics › Image › NVIDIA DLSS › **Ray Reconstruction**
(experimental, off by default) has DLSS also denoise the ray-traced
shadows, lights, indirect light and reflections. The scene pass then draws
its guides (normals, roughness, metallic and base colour) beside the image.
Every traced pass keeps its own denoiser, temporal history and à-trous
filter: handed to DLSS unfiltered, the sun's soft shadow (filtered with
the lights') crawled as grain over shadowed skin and washed out a tattoo
blended over it, and the reflections hand DLSS no hit distance or motion of
their own. Its model (Automatic, D, E, F) is chosen under it while it is on;
super resolution's model, changed while it draws, leaves it as it is.
DLSS reads one surface for the depth, the motion and the guides, as
NVIDIA's Ray Reconstruction guide asks: the opaque surface, the impostor
cards (moved by the camera through their depth), and the blended faces
opaque to the eye (heads, bodies, hair that look solid), which give their
own depth, motion and mesh normal, matte, with their colour standing for
their base colour. Fainter blended faces (glass, a soft strand edge) and
the water keep the surface behind them in all three, the guide's choice
for a transparent surface without reflection motion of its own: they are
in the image alone. Deep snow is a known limit: its raised surface is drawn
after the guides are taken, so its edges move with the ground buried under
it. So is an object derezzing: the guides test its texture's alpha
without the fade, so its fading texels keep their guides until they are
gone. Streamline's camera matrices are row major, as NVIDIA's guide
says.

It needs a card and driver with Ray Reconstruction (the choice is greyed
while it is off, otherwise; on, it can always be turned off, and a note
under it says why it cannot draw, or that ray tracing and the shadows must
be on) and NVIDIA's Ray Reconstruction
library. On Linux the driver
ships one (`libnvidia-ngx-builtin-dlssd.so`, in nvidia-utils 620), which
NGX uses when the folder has none; the setup also installs the SDK's copy,
which may be newer. On Windows it comes with Streamline's release. It costs more than super resolution alone. With
the ray-traced shadows or the shadows off, or where the card cannot trace,
DLSS draws
super resolution and the guides are not drawn; the choice stays saved. Ray
Reconstruction never draws in the second camera or the VR eyes, which trace
nothing. If
Streamline refuses Ray Reconstruction, or the video memory refuses its guides or
the render targets only it reads, DLSS falls back to super resolution, and
the log says why; the refusal holds for that card until **Try again**
under it (shown while it is refused, on or off), or another model, asks
Streamline again. A photo or film frame for which Streamline, the video memory or its
evaluate refuses Ray Reconstruction is drawn with super resolution, at once
where it can be (a refused feature or guides), from the next frame or 360°
face otherwise; the frame whose evaluate failed is itself drawn by FSR.
From there every capture, of any size and in any later photo or film,
draws super resolution until one begins with enough more video memory
free: 256 MB more than the refused one began with, that room counted by the
pixels of each one's largest part. A minute after a first refusal, three quarters
of what was free then is enough, once: another program may have taken the
memory for a moment. (Memory another program lets go counts after 60 seconds: the viewer
goes by the lowest budget of that long.) Ray Reconstruction is then tried again by itself,
for the whole photo, film or 360° capture, never from one of its parts to
the next, nor for one that begins within two seconds of the last; a photo
taken while a film is rendered to files goes as the film does, and a film
started during a photo as the photo does, whatever their sizes, though what
each is refused counts by its own size and the memory free as it began. A smaller
capture that draws with it (the Photo window's preview) leaves the larger
one's refusal as it was. After three refusals, or without a reading of the
video memory, only **Try again** (shown meanwhile too while Ray
Reconstruction is on, with a note under the choice that says which), another
model or the next device does it. The window
goes on drawing Ray Reconstruction all along. The tiles of a tiled photo drawn
before the refusal stay Ray Reconstruction's. The pipelines without the
guides are compiled once, at the next capture; the window's frames between
captures draw super resolution with them until no capture has followed for
two seconds, then Ray Reconstruction again, so that a film does not
compile them again at every frame; **Try again** or another model chosen
during a film takes effect then, and the retry they ask during a tiled
photo or a 360° capture at its end, so that its later tiles or faces do
not take up Ray Reconstruction its first drew without (another model
itself applies at once, as any setting changed during a photo does). Pipelines compiled for a settings change while a photo is drawn wait
for its end, the frames between its tiles included: a tiled photo's tiles
and a 360° capture's faces keep the pipelines they began with (a film's
frames each keep theirs). A Vulkan instance or device that lacks Ray
Reconstruction's extensions, or refuses them, is made with super
resolution's alone (the log says which are missing), and DLSS draws super
resolution there.

## Frame generation (Linux)

Preferences › Graphics › Image › NVIDIA DLSS › **Frame generation**
(experimental, off by default; Windows: *Frame generation on Windows*,
below) has DLSS make a frame between each two the viewer draws, or up to
five of them (*How many frames*, below), shown before the drawn one. The
frame is drawn aside, into a texture in the window's format.

**sl-ngx's presenter** shows the frames when it can. The viewer lets go of
the window's surface and makes a new one, which it hands to sl-ngx
(`slngxPresenterCreate`) without making a swapchain on it. At each frame's
end it hands over the generated frames and the drawn one, in a ring of
three. A thread of sl-ngx, on a queue of its own, copies them into its own
swapchain and presents the generated frames first, then the drawn one,
spread evenly over the time between two drawn frames, under Fifo, with Reflex where the driver has
`VK_NV_low_latency2` and `VK_KHR_present_id` (at least On, or the Reflex
setting's On + Boost:
*Reflex*, below). Turned off, the presenter stops and the window
gets a swapchain of the viewer's again. It needs an sl-ngx with the
presenter (one built from the commit the viewer names: *After a viewer
update*, above) and a second queue in the graphics family.

**The fallback** (the first prototype), when the presenter cannot run: at
the frame's end the generated frame is presented in the window image
acquired at the frame's start, then the drawn one in a second. It has no
Reflex. It runs until neither frame generation nor Reflex wants the
presenter (both off, the window behind another, or DLSS not drawing:
*Reflex*, below), except while the
second camera holds the window: the presenter starts once it closes. A
presenter that stalled (no frame's images given back for 10 seconds) is
tried once more 5 seconds later; a second stall keeps the fallback.

**A presenter that is behind.** The compositor may give the presenter no
window image for a while, as it can when the window is not on screen: the
presenter then keeps a frame for up to a second. The viewer does not wait
with it: it skips its frames, about 60 a second, until the presenter has
given back the last one it took, and the windows outside the viewer's are
still drawn. sl-ngx says when its window takes no frames
(`slngxPresenterGetWindow`: a wait of 0.25 s, past the hitches of a window
that is shown) and when it takes them again (eight in a row without a wait
of 0.1 s). Only the first frame that finds no room waits 0.1 s for it,
the next ones less, but with more than one generated frame at least one and
a half times as long as the presenter takes to show a drawn frame and those
before it; the presenter's pace before the input waits for
nothing then, nor does Reflex's sleep while the presenter is behind.
With an sl-ngx that does not say, the viewer counts 0.3 s without a
frame given back. On a Wayland compositor without the fifo-v1 protocol
(sway, for one) the driver would keep the presenter's thread for as long as
the window is hidden, and Reflex's sleep on the main thread with it: there
the presenter first asks the viewer whether the compositor has shown its
last frame (`slngxPresenterSetGate`), and gives its frame up where it has
not. The log says when it starts (`sl-ngx's presenter is
behind`) and when it ends (`keeps up again`, with the frames skipped).

**How many frames.** *Frames shown per frame drawn*, under the switch, on
Linux and Windows: 2x (the default) to 6x, one to five frames generated for
each one drawn. Those the card, or the installed sl-ngx, cannot make
are greyed, with the reason on hover. What runs can be fewer than chosen, and a
line under the list then says why (`crates/aurora-render/src/fg_count.rs`):

- the card makes no more: an RTX 40 makes 2x, an RTX 50 up to 6x, as the
  driver and NVIDIA's library say: on Linux when DLSS starts, on Windows
  once frame generation runs (until then nothing is greyed);
- on Linux, an sl-ngx from before multi frame generation or one that did not
  say how many frames the card makes, or the fallback's two presents: 2x;
- the rate shown leaves too few drawn frames. The frame rate limit counts
  the frames shown, and on Linux the screen shows no more than its refresh
  rate, so at 4x on a 120 Hz screen the viewer draws 30 a second. The
  count is the largest that leaves about 30 (29.5) drawn a second under
  those two (a screen whose rate the system does not report holds nothing);
  2x is never refused. A limit of 60 therefore gives 2x whatever
  is chosen. The rate the card reaches plays no part: a heavy place does not
  change the count. Where the limit is what holds the count and the screen's
  rate leaves room for more, a button under the line, *Set the limit to
  240*, sets the limit to that rate, rounded (119.88 Hz: 120) and at most
  the 360 the setting goes to. It is not there where the screen holds the
  count too, or where the system does not say the screen's rate;
- on Linux, no video memory for the images: each generated frame has one of
  the window's size in each of the ring's three slots (at 3840 x 2160,
  32 MiB each: 95 MiB at 2x, 475 MiB at 6x).

More generated frames make motion smoother, not the controls: those answer
at the rate drawn. On Linux NGX makes each frame in a run of its own, so the
cost on the card grows with the count.

**Turned off after failures in a row.** Ten frames in a row that frame
generation fails on turn it off, as if its setting were: NGX's feature is
let go, the presenter stops, its images are let go and the vsync setting's
mode comes back. When Reflex is chosen, the presenter keeps running for
Reflex alone, with its images and under Fifo. It is tried once more, at
least 5 seconds later and with the window in front (a capture or
`AURORA_PROFILE` lets it run behind, the try included). Another ten
failures in a row turn it off again, and it then stays off until the window
takes another size, or its setting is turned off and on. 600 generations in
a row without a failure, while it runs, give it one more such try should it
fail again later.
Preferences says so under the switch, and whether the viewer will try again
by itself; the log says why. Under `AURORA_DLSS_FG=1` the switch changes only
the saved setting, so another window size or another launch starts it again.
A frame held for want of video memory is not a failure.

**Under the switch**, while it runs, a line in Preferences says what shows
the frames (the presenter, or the fallback and why), and Reflex when it is
not running. The top bar counts the frames shown, marked FG, with both
rates in its hover; the Resource monitor counts the frames drawn, with the
frames shown beside them. The shown frames are the ones presented: the
viewer does not turn on present timing, so they are not the ones the
screen showed.

sl-ngx's presenter runs on Wayland; on X11 frame generation presents the
fallback way, and Preferences says why.

DLSS makes the frame from the drawn one before
the interface; the interface on the generated frame is the drawn frame's.
The world labels (name tags, floating texts) are drawn again on each
generated frame, each moved back toward where the last drawn frame drew it,
as far as that frame stands between the two (half way at 2x), so that they
move with the scene (`fg_labels.rs`; `AURORA_FG_LABELS=0` lays the drawn
frame's over it, as before). The alpha of the
window's image, which nothing shows, keeps how much of each pixel the HUD
attachments and the windows cover, and the generated frame is laid under them
with that transparency, so that the world seen through a window's shadow and
edge is that frame's; a window being dragged, with those glued to it, is
drawn again where that frame's moment has it, between the last two
drawn frames (`fg_interface.rs`; `AURORA_FG_INTERFACE=0` takes the drawn
frame's pixel wherever the interface drew, as before). What scrolls inside a
window moves at the rate of the frames drawn. While it runs the window presents under Fifo,
whatever the vsync setting (not an `AURORA_PRESENT_MODE` forced for a
test: *For a test*, below). The frame rate limit of Preferences counts the
frames shown, as the top bar does: at 2x the viewer draws half of it (the
background limit, `--fps-limit` and the screen's rate outside the world
count the frames shown too). With no limit, or one at the refresh rate or
above, the screen paces the frames, so at 2x the viewer draws at half the
refresh rate, at 3x at a third, and shows a frame at every refresh. It stops
while the viewer is not in front (neither its window nor one of its windows
outside has the focus), so the window presents in the vsync setting's mode
behind another workspace, and starts again with the focus; a capture or an
`AURORA_PROFILE` run keeps it behind. Left running there, the window's first
images once in front again waited up to a second each, for up to 11 s. A frame
generation did not run on (a reset, a gap, a modal's blur, a photo) shows
the drawn frame alone. Turned off, its images are let go and the vsync
setting's mode comes back; NGX's own frame generation stays loaded until
DLSS frees its resources (DLSS turned off, or the viewer closed).

It needs sl-ngx with frame generation (NGX's `FrameGeneration` feature,
and on Linux its presenter, in sl-ngx since `5b0dd82`; `scripts/dlss-setup.sh`
builds `4d3cdb2`, the presenter with its review fixes, its pace before
the input (`AURORA_FG_PACING`, docs/TESTING.md) and its word on whether the
window takes frames, motion vectors handed to NGX in pixels, frame
generation made again after a GPU recovery and kept through a frame NGX
refuses, a replaced feature released once the GPU is done with it, a Reflex
sleep the driver does not end given up after 5 s, a late frame dropped
without a wait for the queue, its question before each present whether
the window showed the last, frames whose numbers go back kept, and a marker
or sleep that waits for a present no longer in the way of the presenter's
other calls; the viewer builds it again at start after an update), the
SDK's `libnvidia-ngx-dlssg.so.*` beside it, and a card and
driver NGX offers it on:
Streamline is asked when DLSS starts, and the choice is greyed while it is
off and not offered (on, it can always be turned off, with a note under it).
The viewer's GPU timers do not see NGX's pass; the log's
`DLSS frame generation:` lines count the runs and the frames presented,
and with the presenter, its own numbers (frames taken and skipped,
swapchains made, its copies' GPU time, low latency, its last error).

## Windows

DLSS on Windows (64-bit, NVIDIA RTX) works the same way, from a build with
the `dlss` feature, with NVIDIA's signed Streamline release. Nothing is
built. Run on Windows by a contributor (RTX 4090, 2026-11-24): DLSS drew
at each mode and model, through a resize, fullscreen and an overlay.

Install it from the viewer (*Install*, above), or with the setup script:

1. Close the viewer (it holds the DLSS files open while it runs), then run,
   in PowerShell, from the viewer's folder:

   ```powershell
   powershell -ExecutionPolicy Bypass -File dlss-setup.ps1
   ```

   It downloads NVIDIA Streamline v2.14.16 from
   <https://github.com/NVIDIA-RTX/Streamline/releases> (about 280 MB),
   checks the zip's SHA-256 and that each DLL is signed by NVIDIA, shows
   you NVIDIA's DLSS licence, and installs once you type `yes`. Already
   downloaded the zip? Add `-Zip <the file>`. To remove DLSS: `-Remove`. A
   relative `AURORA_DLSS_DIR` is read from PowerShell's current folder.
   Both refuse a folder inside an unpacked Streamline release, or one
   that is, or lies under, a junction or a symbolic link (the default
   folder too, when the profile is moved through one: then set
   `AURORA_DLSS_DIR` to another folder).
2. Restart the viewer and choose **NVIDIA DLSS** as above.

The folder is `%AURORA_DLSS_DIR%`, else `%LOCALAPPDATA%\aurora-dlss`. These
files come from the release's `bin\x64`, unchanged, except the two
licences, renamed:

- `sl.interposer.dll`, `sl.common.dll`, `sl.dlss.dll`: NVIDIA Streamline;
- `nvngx_dlss.dll`: the DLSS model;
- `sl.dlss_d.dll` and `nvngx_dlssd.dll`: the same, for Ray Reconstruction;
- `sl.dlss_g.dll` and `nvngx_dlssg.dll`: frame generation, with
  `sl.reflex.dll`, `sl.pcl.dll` and `NvLowLatencyVk.dll`, the Reflex it
  needs, which the Reflex setting loads alone too (*Frame generation on
  Windows* and *Reflex*, below; files installed by an earlier run of the
  script lack them: run it again);
- `NVIDIA-DLSS-LICENSE.txt`, NVIDIA's licence you accepted
  (`bin\x64\nvngx_dlss.license.txt`), and `STREAMLINE-LICENSE.txt`,
  Streamline's own (MIT; `license.txt` at the top of the zip).

The viewer makes its Vulkan instance through `sl.interposer.dll`, so
Streamline sees the instance and device it makes. Streamline holds one
device at a time and keeps it until it is shut down. So on Windows, after a
graphics driver reset that took a device Streamline had started on, DLSS
stays off until the viewer restarts: FSR draws, and Preferences says so.
The VR headset opens its own Vulkan instance and
device through `sl.interposer.dll` too: Streamline is shut down on the
window's device first and starts again on the headset's. Streamline normally also watches the frames
presented. The viewer calls DLSS without that, which Streamline allows,
but whether its long-running cleanup then runs has not been checked.

### Frame generation on Windows (experimental)

Preferences › Graphics › Image › NVIDIA DLSS › **Frame generation** works
on Windows too, through NVIDIA's own DLSS frame generation in Streamline
rather than the Linux prototype's two presents: Streamline hooks the
window's present (the viewer's Vulkan calls already go through
`sl.interposer.dll`) and presents the generated frames itself, paced on
its own queue, with Reflex keeping input latency down. Not yet run on
Windows.

- **A restart to turn it on.** Streamline loads frame generation when it
  starts, with the viewer's GPU, or not at all; loaded, the main window's
  swapchain goes through its proxy, which costs a copy even with frame
  generation off. So
  the setting is read as the viewer starts, and Preferences says when a
  change waits for a restart. Off at that start, nothing of it is loaded,
  and the switch can be turned on whether or not the card has it: the
  restart tells. Turned off while it runs, it stops at once; the proxy goes
  at the next restart.
- **What it is given.** For each frame DLSS draws: the depth and motion
  DLSS reads, copied by the viewer before DLSS runs, the window's image
  before the interface (a copy of it, in the window's format), and the
  interface alone (Streamline's "UI colour and alpha": the frame as shown
  where it differs from the image before the interface, opaque, transparent
  elsewhere), all four tagged valid until the
  present, so Streamline copies none of them. With the interface given,
  Streamline's interface recomposition is on: the scene and the interface
  are interpolated apart and the interface laid over the generated frame,
  so it does not move with the scene. `AURORA_DLSS_FG_UI=0` leaves the
  interface out, as before, for a comparison: Streamline then takes it from
  the difference itself, and moved it with the scene.
  The world labels are part of that interface: on Windows they stand
  where the drawn frame has them on the generated frame too (they move
  with the scene on Linux, above).
- **Off for a frame** DLSS did not draw, under a modal's blur, and before
  the window's size or vsync changes (NVIDIA's guide: not while the
  swapchain is made again): the swapchain is made again once a present has
  asked it off, or after three frames, or at once when the window gives no
  image, asked off first. Off too in a window under the smallest size it
  takes, and after three presents in a row whose status is not `ok`: tried
  once more 2 seconds later (a present Streamline could not make as the
  window started must not keep it off), then off until the window takes
  another size; 600 `ok` presents in a row give it that retry again. Off
  as DLSS goes (another anti-aliasing,
  another model), its memory let go.
- **Off without room in the video memory.** Each new upscaler (the window
  resized, the model changed, a recovery from full video memory) has
  Streamline make frame generation's feature again, at the first present
  with it on. Before that present, the video memory free must cover NVIDIA's
  estimate for the window's size (272 MB at 1080p, 489 MB at 1440p, 725 MB
  at 4K), in a reading of the driver's budget and usage begun after the
  upscaler was made, or the last one after 2 seconds without (it is made
  unchecked where the driver gave no reading at all in that time);
  until then the drawn frames are shown alone, the log says `not made for
  <W>x<H>` and Preferences that it is not running for now. It is not checked
  again while it runs, but is once its memory was let go: after the window
  was behind, the setting off and on, or its try again after failures.
  Linux's feature outlives an upscaler; Windows' does not.
- **Off after failures in a row.** Ten frames in a row with a failed
  Streamline call (its tags, its options, its state, or an ask to turn it
  off while it is still on) turn it off as on Linux: tried once more 5
  seconds later with the window in front, then at another window size or
  once its setting is off and on; Preferences says so. Frames that show the
  interface alone, the render targets short of memory, are not counted.
- **Vsync is not applied** while it is on: NVIDIA supports vsync with frame
  generation on Direct3D 12 only (DLSS-G guide §22.5), so the window
  presents in the vsync-off mode until it is turned off, the window is
  behind, or DLSS goes. The frame rate limit stays in effect and counts
  the frames shown: the viewer draws half of it at 2x, a third at 3x.
- **Vsync off presents under `Immediate`** whenever Streamline is loaded
  (the window, the windows outside, the VR mirror), not under `Mailbox` as
  without it: its frame generation plugin makes every swapchain itself once
  it is loaded and paced a `Mailbox` one at the screen's rate, frame
  generation on or off (60 FPS at most on a 60 Hz screen under SMAA, the
  frame rate limit off), and its interposer alone held each `Mailbox`
  acquire (about 120 FPS). `Immediate` may tear, as vsync off does in
  Firestorm. `AURORA_PRESENT_MODE=mailbox` still forces the old mode.
- **Needs** an RTX 40 or 50 card, Windows 10 20H1 or later, and
  hardware-accelerated GPU scheduling on (Windows' Graphics settings).
  RTX 40 makes one frame per frame drawn (2x), RTX 50 more: *How many
  frames*, above. The most is what Streamline says, read before the first
  ask (the log's `up to <n>x here`), and it is never asked for more. Only
  the frame rate limit lowers the count here: vsync is not applied.
- **The log.** `DLSS: frame generation supported here` (or why not) at the
  start; `DLSS frame generation: on` when it is first asked for; then at the
  first present with it, each 600th and at each change, its status (`ok`,
  or what Streamline refused) and the frames presented per frame drawn.
  A warning or an error of Streamline's own that repeats is logged the
  first time, then once in 600 with how many came; after 10 seconds without
  it, as a first again.
- **Not available.** Preferences says why under the setting when Streamline
  said why: GPU scheduling off, Windows too old, an old driver, or frame
  generation's files missing from the DLSS folder (`eErrorFeatureMissing`:
  run `dlss-setup.ps1` again); any other answer by name.
- **Windows outside the viewer's** (a window sent outside it) make their
  swapchains past Streamline: their surface is made on the render thread
  and loads its swapchain functions for the same `VkInstance` through the
  system's loader, `vulkan-1.dll` (`dlss::swapchains_past_streamline`,
  wgpu-hal's `Surface::set_swapchain_instance`), so Streamline never sees
  them and the main window keeps frame generation and Reflex. Their
  `presentation` log line says `its swapchain made past Streamline`; if the
  system's loader cannot be loaded, the window goes back inside. With one
  open, the main window draws half its screen's refresh rate under
  `Mailbox` (#5493); `Immediate` is not capped.
- **The exit with a window outside.** Destroying the device after
  Streamline's shutdown faults in the driver once frame generation was
  loaded and a window outside had a swapchain on it. In that case, or when
  a render thread was left behind in the GPU, the device is left to the
  process at the exit instead of destroyed (`outside::device_kept_at_exit`;
  the log says `the device is left to the process at exit:` and why), as on
  Linux with sl-ngx's presenter. A GPU recovery or a switch to or from VR
  still destroys it.

## Reflex (experimental)

Preferences › Graphics › Image › NVIDIA DLSS › **Reflex**:
Off (the default), On or On + Boost (`RenderSettings::dlss_reflex`;
`AURORA_DLSS_REFLEX` for one launch). NVIDIA Reflex keeps the graphics card
from queueing frames ahead of the processor, so input reaches the screen
sooner; Boost also keeps the card's clocks up while the processor holds it
back, for more power. Frame generation keeps Reflex at least On, as NVIDIA
requires: while frame generation runs with Reflex, Off chosen gives On, and
Preferences shows On with Off greyed (the reason on hover; a click on
that On saves On). Where frame generation presents without Reflex
(Linux's fallback, below), Off stays free. Every frame DLSS draws where
Reflex runs (on Windows, Streamline with Reflex loaded and supported; on
Linux, sl-ngx's presenter), the viewer calls its sleep (on the main thread,
last before the next frame reads its input) and its PCL markers whatever the
mode (NVIDIA's Reflex guide asks for them even when Reflex is
off), and gives Streamline the mode when it changes (`slReflexSetOptions`;
the log's `DLSS: Reflex off`, `on` or `on + boost`); a mode Streamline
refuses is logged once and asked again each frame, the sleep and markers
going on. While frame generation was last asked on, Reflex stays at least
On until it is asked off. No frame limit is set through Reflex: the viewer's own
frame rate limit applies.

- **Windows:** Streamline loads Reflex and PCL at its start when Reflex is
  On or On + Boost then, or frame generation is on; otherwise not at all.
  So turning Reflex on from Off waits for a restart (Preferences says so),
  and between On and On + Boost, or back to Off, it changes at once.
  Without frame generation the frame's token, sleep and markers are
  Reflex's alone: nothing is tagged or presented through frame generation.
  The simulation's markers frame the main thread's work, as NVIDIA's PCL
  guide places them: its start right after the sleep, its end as the frame
  goes to the render thread, which marks the submit's start. A frame the
  main thread did not mark (the first once Reflex runs) has the three sent
  together at the render thread's start. On Linux they are still all sent
  there.
  With another anti-aliasing chosen, or FSR standing in, and frame
  generation not wanted, Reflex is asked off once, as no frame of DLSS's
  paces it (On + Boost kept the card's clocks up), and the main thread
  sleeps no more until DLSS draws again. The log says `DLSS: Reflex supported here` (or why not) at
  the start; where it is not, Preferences says Reflex is not available
  (an NVIDIA card or driver without it, or a DLSS folder without
  `sl.reflex.dll`, `sl.pcl.dll` and `NvLowLatencyVk.dll`). Not yet run on Windows.
- **Linux:** sl-ngx applies Reflex through `VK_NV_low_latency2` on the
  swapchain of its presenter (*Frame generation (Linux)*, above), and only
  there. So with Reflex On or On + Boost and frame generation off, the
  presenter runs for the real frames alone: each frame is drawn into its
  ring and handed over with no generated frame before it (the log's
  `DLSS: sl-ngx's presenter started for Reflex alone`). What that costs
  and leaves out:
  - **Fifo, whatever the vsync setting:** the presenter's swapchain is
    Fifo only, so the frames wait for the screen's refresh as with vertical
    sync on. The frame rate limit still applies.
  - **A copy a frame and a second queue:** the frame is copied into the
    presenter's swapchain on a queue and thread of sl-ngx's own, and the
    ring's images are made as for frame generation.
  - **The window in front only:** as frame generation, the presenter runs
    while the viewer's window is in front and DLSS draws the world;
    otherwise the window presents itself, without Reflex.
  - **Where the presenter refuses, Reflex is off**, and Preferences says
    why under the list: X11 (the presenter runs on Wayland only), the
    second camera holding the
    window (tried again once it closes), `AURORA_PRESENT_MODE` forcing
    another mode than Fifo, the window's surface not let go or the
    presenter not starting (a Vulkan result, a format it is not given),
    or the presenter stopped: no
    frame released for 10 s, a pause refused, or the video memory
    refusing its ring. Each refusal holds
    while Reflex or frame generation runs, and is tried again once neither
    does: both off, the window behind another, or DLSS not drawing (as
    for frame generation, a presenter that stopped then has 10 s again
    before it refuses). A Reflex sleep or marker call that fails
    turns Reflex off on the running presenter with frame generation on
    (a mode refused is asked again at the next frame, the sleep and
    markers going on); on a presenter
    running for Reflex alone, the presenter stops, Reflex stays off and
    the window presents itself again (the log says which).
  Where Reflex cannot run at all (an sl-ngx older than its presenter, a
  device without its second queue, or a driver without
  `VK_NV_low_latency2` or `VK_KHR_present_id`, under which
  the presenter still shows frame generation's frames, without Reflex),
  the presenter does not start for Reflex alone, and Preferences says
  Reflex is not available on Linux here; with frame generation on, its
  line says Reflex is off, and Off stays free
  in the list.

## Which DLSS version

The version is that of NVIDIA's files, not of the viewer:

- **Linux:** the DLSS SDK commit the setup pins on
  <https://github.com/NVIDIA/DLSS> (`SDK_COMMIT`, its v310.9.16 tag). The
  installed file's name gives it: `libnvidia-ngx-dlss.so.<version>`. A newer
  SDK comes with a viewer update that moves the pin; `--sdk <its folder>`
  installs one you downloaded yourself.
- **Windows:** the `nvngx_dlss.dll` of the Streamline release the setup
  pins (v2.14.16). Its file properties give the version.

"DLSS 4.5" is NVIDIA's name for its second-generation transformer models,
L and M, added in DLSS SDK 310.5.0; K is the DLSS 4 transformer model
([NVIDIA](https://www.nvidia.com/en-us/geforce/news/dlss-4-5-super-resolution-available-now/)).
On Automatic, NVIDIA's defaults pick K for DLAA, Quality and Balanced, M
for Performance and L for Ultra Performance (`nvsdk_ngx_defs.h` in the
SDK); NVIDIA may change them in a driver update. Choosing L or M uses
them in every mode. RTX 20 and 30 cards lack FP8, so L and M cost them
more than K does.

## For a test

- `AURORA_DLSS=1` turns DLSS on for one launch, whatever the DLSS
  setting; it draws in FSR's place, so the anti-aliasing must be FSR too
  (`AURORA_AA=7`, for example `AURORA_DEMO=1 AURORA_AA=7 AURORA_DLSS=1`).
  `AURORA_DLSS=0` keeps DLSS and NVIDIA's files out of that launch entirely.
  Starting a viewer from a build with the feature, and without the files,
  is the same as a build without it: the log says so, and FSR draws.
- `AURORA_DLSS_DIR=<folder>` looks for the files in another folder.
- `AURORA_DLSS_PRESET=<n>` uses NVIDIA's preset number `n` whatever the
  setting (11 K, 12 L, 13 M; 0 NVIDIA's own choice).
- `AURORA_DLSS_RR=1` or `0` turns Ray Reconstruction on or off for one
  launch, whatever the setting; `AURORA_DLSS_RR_PRESET=<n>` uses NVIDIA's
  Ray Reconstruction preset `n` (4 D, 5 E, 6 F; 0 NVIDIA's own).
  `AURORA_DLSS_RR_FAIL=1` has the viewer refuse Ray Reconstruction as if
  Streamline had, to check the fall back to super resolution;
  `AURORA_DLSS_RR_FAIL=snapshot:<from>[-<to>]` refuses it for the photos
  and films alone (docs/TESTING.md). Its other debug
  variables (`AURORA_DLSS_RR_SHOW`, `AURORA_DLSS_RR_TRANSPOSED`,
  `AURORA_DLSS_RR_BEHIND`) and the traced passes' denoisers
  (`AURORA_RT_RAW`, `AURORA_RT_GI_RAW`) are in docs/TESTING.md.
- `AURORA_DLSS_FG=1` or `0` turns frame generation (*Frame generation*,
  above) on or off for one launch, whatever the setting. With it on, an
  `AURORA_PRESENT_MODE` other than `fifo` (and one the window offers)
  keeps sl-ngx's presenter from starting: the viewer presents both frames
  itself, in that mode, and Preferences says why.
  `AURORA_DLSS_FG_DUMP=<folder>` writes three frames' images as PPM
  (docs/TESTING.md). `AURORA_DLSS_FG_FAIL=<from>[-<to>]` fails
  those generations (on Windows, those asks for one), to see it turned off
  after failures in a row. `AURORA_DLSS_FG_FRAMES=<n>` asks for `n`
  generated frames per frame drawn (1 to 5: 2x to 6x) for one launch,
  whatever the setting and however few frames that leaves drawn; no more
  than the card makes, the presenter takes and the video memory holds.
- `AURORA_DLSS_REFLEX=0`, `1` or `2` (or `off`, `on`, `boost`) runs
  Reflex Off, On or On + Boost for one launch, whatever the setting
  (*Reflex*, above); frame generation still raises Off to On. On Windows
  it also decides whether Streamline loads Reflex at its start.
- `AURORA_DLSS_EXPOSURE=dlss` has DLSS super resolution guess the
  exposure itself, as before. By default it is given the viewer's own,
  Preferences' exposure times the automatic one, the exposure the tone
  mapping applies, as NVIDIA's DLSS guide advises an engine that has one
  (Ray Reconstruction takes none). The log's `DLSS: exposure …` line says
  which.
- The log's `DLSS:` lines say what was found and why DLSS did not start.

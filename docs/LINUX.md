# Installing Aurora Viewer on Linux

Every release of Aurora Viewer comes with a Linux build: an archive to
extract and run, with nothing to install as root. It is tested on Arch Linux
and CachyOS; other recent distributions work the same way.

## Requirements

- A 64-bit PC (x86-64) and a graphics card with a **Vulkan** driver.
- A recent distribution: the viewer is built on Ubuntu 24.04 and needs glibc
  2.39 or later (Arch, CachyOS, Manjaro, Fedora 40 or later, Ubuntu 24.04 or
  later, Debian 13…).
- X11 or Wayland, and PipeWire, PulseAudio or ALSA for the sound. When a
  PipeWire (with `pipewire-pulse`) or PulseAudio server runs, the viewer
  plays and records through it, so its own sinks and sources appear in
  Preferences; otherwise it uses ALSA directly. No extra package is needed.

## 1. Install the system packages

The viewer itself needs Vulkan, the sound and the windowing libraries. Web
pages, YouTube and video on media faces also need the libraries of the
built-in browser and **GStreamer** for video, as in the Legacy Viewer.

**Arch Linux, CachyOS, Manjaro**

```bash
sudo pacman -S --needed vulkan-icd-loader alsa-lib libxkbcommon wayland libx11 libxcursor libxrandr libxi \
  gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-plugins-ugly gst-libav \
  nss nspr at-spi2-core libcups libxcomposite libxdamage mesa pango cairo
```

**Debian, Ubuntu**

```bash
sudo apt install libvulkan1 libasound2t64 libxkbcommon0 libwayland-client0 libx11-6 libxcursor1 libxrandr2 libxi6 \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
  libnss3 libatk-bridge2.0-0t64 libcups2t64 libxcomposite1 libxdamage1 libgbm1 libpango-1.0-0 libcairo2
```

Plus the Vulkan driver of your graphics card if it is not there yet:
`vulkan-radeon` (AMD), `vulkan-intel` (Intel) or the NVIDIA driver on Arch;
`mesa-vulkan-drivers` or the NVIDIA driver on Debian and Ubuntu.

Optional: `zenity` draws the box that says the graphics card is not
responding, and the file picker when no desktop portal offers one. Without
it, no box opens: the viewer keeps waiting for the card, and the window's
close button still closes it.

## 2. Download and extract

From the [latest release](https://github.com/Aurora-Viewer/Aurora-Viewer/releases/latest),
download `Aurora-Viewer-vX.Y.Z-linux-x64.tar.gz` and its `.sha256` file into
the same folder, then:

```bash
sha256sum -c Aurora-Viewer-vX.Y.Z-linux-x64.tar.gz.sha256
tar -xzf Aurora-Viewer-vX.Y.Z-linux-x64.tar.gz
```

The archive holds one folder, `Aurora-Viewer-vX.Y.Z-linux-x64`, with the
viewer (`aurora-viewer`), its desktop entry and icon, its licences and the
README. Move it where you like, for example `~/.local/opt/aurora-viewer`.

## 3. Start the viewer

```bash
cd Aurora-Viewer-vX.Y.Z-linux-x64
./aurora-viewer
```

The first start puts the viewer in your desktop's menu, with its icon in
the panel, the dock and the task switcher: it writes its desktop entry
(`~/.local/share/applications/aurora-viewer.desktop`, with the viewer's
path) and its icon (`~/.local/share/icons/hicolor/scalable/apps/aurora-viewer.svg`),
under `$XDG_DATA_HOME` instead of `~/.local/share` when you set that to an
absolute path.
If you move the folder, the next start points the entry to the new place,
and a deleted or outdated icon is put back. An `aurora-viewer.desktop` you
installed yourself is left as it is (delete it to let the viewer manage
it); when a distribution's package installed later brings its own entry,
the viewer removes the one it wrote so the package's answers. Deleting the
two files does not take the viewer out of the menu for good: the next start
writes them again. To keep it out, put your own entry in place, which the
viewer never touches:

```bash
# the viewer ignores a relative XDG_DATA_HOME, as the XDG specification says
case "${XDG_DATA_HOME-}" in /*) data="$XDG_DATA_HOME" ;; *) data="$HOME/.local/share" ;; esac
mkdir -p "$data/applications"
entry="$data/applications/aurora-viewer.desktop"
# an entry of your own is kept: add Hidden=true to it instead. A link to a
# missing file is yours too: remove the link and run this again
if { [ -e "$entry" ] || [ -L "$entry" ]; } && ! grep -qsE '^[[:space:]]*X-Aurora-Managed=true[[:space:]]*$' "$entry"; then
  echo "Your own $entry is kept: add Hidden=true to it to hide the viewer (a broken link: remove the link and run this again)." >&2
else
  # a new file takes its place: a link is replaced, not the file it points to
  new="$(mktemp "$entry.XXXXXX")" &&
    printf '[Desktop Entry]\nType=Application\nName=Aurora Viewer\nHidden=true\n' > "$new" &&
    chmod 644 "$new" && mv -fT "$new" "$entry"
fi
```

Avoid a `%` in the folder's path: GNOME and other GLib desktops refuse such
an entry. The archive still holds `aurora-viewer.desktop` and
`aurora-viewer.svg` for packagers. The window identifies itself as `aurora-viewer` (Wayland app_id and X11
`WM_CLASS`), the name of the entry and its `StartupWMClass`: that is how
the desktop puts the window under the entry's icon. Compositor rules can
match it too (Hyprland: `class:^(aurora-viewer)$`; KDE: window class
`aurora-viewer`).

## Web pages and video

The first time a web page or a video needs them, the viewer asks before it
downloads the media plugins (about 200 MB), once; "Not now" leaves a
Download button in Preferences › Sound and voice › Media and where the page
would show, and the same row shows the progress. They go to
`~/.local/share/auroraviewer/media-plugins`.

- **Video does not play:** check that the GStreamer packages of step 1 are
  installed (`gst-libav` / `gstreamer1.0-libav` for H.264 and AAC).
- **A web page stays blank:** this command lists the browser libraries that
  are missing; install their packages.

  ```bash
  ldd ~/.local/share/auroraviewer/media-plugins/*/llplugin/libcef.so | grep "not found"
  ```

- **"Web pages are off because this system does not let the built-in browser
  protect your files from them":** web pages only show behind Chromium's
  sandbox, which needs unprivileged user namespaces. The button "How to turn
  them on" under that message opens this section. Some systems switch them
  off; Ubuntu 23.10 and later allow them only to the programs AppArmor knows.
  To allow them to Aurora there, save this as `/etc/apparmor.d/aurora-viewer`
  with the folder of your viewer, then run `sudo service apparmor reload` and
  restart the viewer:

  ```text
  abi <abi/4.0>,
  include <tunables/global>

  profile aurora-viewer /@{HOME}/.local/opt/aurora-viewer/aurora-viewer flags=(unconfined) {
    userns,
  }

  profile aurora-media /@{HOME}/.local/share/auroraviewer/media-plugins/*/llplugin/{SLPlugin,dullahan_host} flags=(unconfined) {
    userns,
  }
  ```

  Where that is not possible, `chrome-sandbox` (in the same `llplugin`
  folder) can belong to root and have the setuid bit instead.
- **"This page used too much memory and was stopped":** a page may hold 2 GB
  in one of its processes and 3 GB in all of them. Ask for its address again,
  click the prim that shows it, or open it in your own browser.

## Updates

The viewer tells you when a new version is out and installs it in place, as
on Windows: "Install and restart Aurora" downloads the release's archive,
checks its published SHA-256, then replaces the viewer's folder while the
old instance closes. The previous version is kept until the new one has
drawn a frame; if it stops before that, the old one is restored and
restarted. Your settings, cache and logs are kept: they are not in the
viewer's folder.

| What | Where |
|---|---|
| Settings | `~/.config/auroraviewer` |
| Cache | `~/.cache/auroraviewer` |
| Logs, media plugins | `~/.local/share/auroraviewer` |

The viewer must own its folder: it replaces it from the folder above, and
only the package's own entries are moved, so your own files beside it stay
where they are. A folder it cannot write to (a system-wide installation made
by root) or a sandbox that mounts the package read-only (Flatpak, Snap,
AppImage) is refused rather than forced: the update window says so as soon as
it offers the new version, with no "Update" button, and links the release
page, for the package manager or the bundle to update. The Automatic mode
downloads nothing there. Aurora asks for no elevation, and an installation
updated by such a tool keeps working: the viewer only offers the new version.

**For packagers.** A distribution package whose package manager installs
Aurora's updates can say so: its launcher sets `AURORA_PACKAGED=1`. Aurora
then opens no update window for an ordinary release and checks no more while
it runs, except once when the user changes the update channel; the sign-in screen still shows that a newer version exists. At
launch it still checks for a release it needs to sign in (below the minimum
supported version); the update window then says to update through the
package manager, without a link to the release download. Once the release's
grace period to sign in anyway is over, it offers only Quit until the
package is updated. A **Check for updates** the user asks for still opens the
window, with the same advice. The update channel stays in the Preferences:
the launch check reads the minimum version from that channel's latest
release. A link opened while Aurora is closed keeps the setting, when the
user lets Aurora open them: the entry it registers passes `--packaged` to
the viewer (on Windows, the link command too), an entry registered before
the launcher set the variable gets it at the next launch, the rest of its
line kept, and Restart in VR keeps it. A launch without the variable never
removes it: turning the links off and on again in the Preferences does.

These checks need the release's own version number: build with
`--release` from the release's Git tag (`vX.Y.Z`), or, from a source archive
without Git, set `AURORA_VERSION_TAG=vX.Y.Z` at build time. A build that
identifies itself otherwise (`0.0.0+0.gunknown`, or a number with commits
after the tag) checks nothing.

## Saved passwords

"Remember password" and the 30-day two-factor choice keep what they save in
your desktop's wallet, through the Secret Service: KWallet, GNOME Keyring,
KeePassXC with its Secret Service integration on, or any other provider of
`org.freedesktop.secrets`. If none answers the first time the viewer reaches
the wallet, which can be at the login itself, nothing is saved, in a file or
anywhere else, until the viewer restarts.

For a password, the chat says so after the login and "Remember password"
turns itself off: start a wallet, restart the viewer and turn it on again.
The two-factor choice gives no such message: the viewer asks for the code
again at the next login.

## Second Life links

Preferences › Language and updates › "Open SLURL and Hypergrid links in
Aurora" makes Aurora the handler of `secondlife://`, `hop://` and
`x-grid-location-info://` links for the current user. It writes a hidden
desktop entry, `~/.local/share/applications/aurora-viewer-slurl.desktop`,
and makes it the default for the three schemes in `~/.config/mimeapps.list`;
the rest of that file is kept. Turning it off removes both. A link opened
while Aurora runs goes to that viewer over the session bus instead of
starting a second one. Wayland does not let it bring its window to the
front, so the window stays where it is (X11 is not tested yet).

A desktop-specific list (`~/.config/<desktop>-mimeapps.list`, such as
`kde-mimeapps.list`) comes first: if it names another program for these
links, Preferences names that program instead.

`xdg-open` (from xdg-utils) cannot start a program whose path holds a
space or a symbol such as `'`, `&` or `(`: it then opens the link in
another viewer. Keep the viewer's folder path plain, or open links through
your desktop (GNOME, KDE and other GLib desktops read such paths).

## Mute when minimised

The "Mute when minimised" option (Preferences, Sound and voice page) works
on Wayland too. Firestorm mutes only when its window is minimised, which
Wayland does not report to a window; the viewer counts its window as not
shown when the compositor stops drawing it while the viewer does not have
the focus (neither its main window nor one of its windows outside has it):
minimised, or on another workspace. Whether a window that
another one covers entirely counts depends on the compositor: GNOME
(Mutter) and sway stop drawing it, so it counts; KWin keeps drawing it,
so the sound stays (seen under another program's maximised window in a
Plasma 6.8.3 session in a virtual machine with software graphics, and
with KWin 6.7.5 run nested). The sound stops once no frame of
the window has been drawn for about a second; where the compositor also
reports what it does with each picture (presentation feedback), three
pictures in a row that it discards stop it sooner, within a fraction of a
second. The sound comes back as soon as the compositor draws the window
again. While the sound is off this way the microphone is off too.

Screens asleep or switched off keep the sound. Firestorm mutes on a
minimise only, so what it does then depends on whether the system
minimises its window. A compositor also stops drawing the windows of a
screen it turns off, so when the drawing stops, the viewer reads the state
of the window's screen from the kernel (its connector, under
`/sys/class/drm`): asleep, off or unplugged, the sound stays; lit, the
window is hidden and the sound stops while the viewer does not have the
focus. A screen switched off at its own button keeps the sound either way:
the compositor goes on drawing on it, or its connector reads disconnected.
Where the screen's state cannot be read (some graphics drivers, a sandbox
without `/sys`, a nested or remote session), the sound stops only when the
viewer lost the focus just before the window stopped being drawn, as a
minimise or a workspace switch takes it: there a window hidden while
another program has the focus keeps its sound.

The sound does not stop this way either when the session locks, as
logind's `LockedHint` or a screen saver on the session bus tells it
(`org.freedesktop.ScreenSaver`, held by KDE's screen locker and by
hypridle, as seen with hypridle 0.1.8, or GNOME Shell's): the sound stays
on behind the lock screen on KDE, on GNOME and on Hyprland with hypridle.
A viewer already muted on another workspace stays muted through the lock,
and through the screens going to sleep. A screen saver that quits counts
as unlocked, and one that comes back is asked again. A screen locker that
tells neither (hyprlock started without hypridle, swaylock and the like)
is not seen: there the sound stops within about a second after the screen
locks, as for any window that is not drawn on a lit screen while the
viewer does not have the focus (the lock screen takes it).

With vsync on (`AURORA_PRESENT_MODE=fifo`), the mute was checked on
Hyprland 0.56 with the NVIDIA 610 driver: a hide mutes in 0.68 s, as with
vsync off. On a compositor without the fifo-v1 protocol (sway, labwc,
niri, COSMIC), the driver would wait for a hidden window without end; the
viewer waits itself, 50 ms at most, and skips its frames until the window
shows. Checked on sway without a screen, with a Radeon 610M and Mesa
26.3: the hidden window is found not drawn in about a second.

Under X11 the viewer reads the window manager's hidden state (X11 is not
tested yet).

## Not on Linux yet

- The crash window right after a crash: it opens at the next launch
  instead, and a native crash (a signal) leaves no trace in it.

## Building from source

```bash
sudo pacman -S --needed git base-devel rustup cmake clang pkgconf alsa-lib libxkbcommon wayland libx11 libxcursor libxrandr libxi vulkan-icd-loader
rustup default stable
git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
cd aurora-viewer
cargo build --release -p aurora-viewer
./target/release/aurora-viewer
```

On Debian and Ubuntu, the build packages are `build-essential cmake clang
pkg-config libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev`, with
Rust from [rustup.rs](https://rustup.rs).

For a viewer with NVIDIA DLSS, `aurora-dlss-updater.sh` does all of this and
keeps it up to date:
[the DLSS Compiler/Updater](DLSS.md#the-dlss-compilerupdater).

To work on the code with an AI agent, also install the search tools the
agents are told to use ([AGENTS.md](../AGENTS.md), section 5, "Tools"):
ripgrep (`rg`), `fd`, `jq` and `ast-grep`. They are optional; the Aurora
tools' Repair installs them (below), or by hand:

```bash
sudo pacman -S --needed ripgrep fd jq ast-grep
```

On Debian and Ubuntu: `sudo apt install ripgrep fd-find jq` (`fd` is named
`fdfind` there), and `cargo install ast-grep --locked`; Repair installs
all but ast-grep there.

### Development environment

The Aurora tools run on Linux with PowerShell 7 (`pwsh`, needed first): the
same menus as `aurora-tools.cmd`, explained in
[the guide for humans](../HUMANS.md#the-aurora-tools-aurora-toolscmd). Clone the
repository into a folder for the project, then run `aurora-tools.sh`:

```bash
git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
./aurora-viewer/aurora-tools.sh
```

Repair installs what is missing with `pacman` or `apt`, through `sudo`.

## Reporting a problem

See [Reporting bugs](BUG_REPORTING.md), and say that you are on Linux, with
your distribution and graphics card.

## Experimental VR scene viewing

See the cross-platform [VR setup and limitations](VR.md) guide. Linux uses the
native Vulkan/OpenXR path; start WiVRn and connect the headset before launching
Aurora. Quest 3 / WiVRn 26.9 / RTX 3090 is the human-validated configuration.
The guide covers toolbar entry, Esc restoration, recording, dependencies and
viewing-only limitations, plus Windows and experimental macOS setup.

# Installing Aurora Viewer on Linux

Every release of Aurora Viewer comes with a Linux build: an archive to
extract and run, with nothing to install as root. It is tested on Arch Linux
and CachyOS; other recent distributions work the same way.

The same viewer also comes as a **Flatpak** bundle, which needs no system
package at all: see [Flatpak](#flatpak) below. The steps 1 to 3 are for the
archive.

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

To start it from your desktop's menu, with its icon in the panel and the
dock, install the desktop entry and the icon of the archive, from its
folder. The entry gets the viewer's real path, quoted and escaped as the
desktop entry specification asks, so a folder name with spaces or symbols
works:

```bash
install -Dm644 aurora-viewer.svg ~/.local/share/icons/hicolor/scalable/apps/aurora-viewer.svg
mkdir -p ~/.local/share/applications
exe=$(printf '%s' "$PWD/aurora-viewer" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
EXEC="\"$exe\"" awk '/^Exec=/ { print "Exec=" ENVIRON["EXEC"]; next } 1' aurora-viewer.desktop > ~/.local/share/applications/aurora-viewer.desktop
```

Run the last two lines again if you move the folder. Avoid a `%` in the
folder's path: GNOME and other GLib desktops then refuse the entry. The
window identifies itself as `aurora-viewer` (Wayland app_id and X11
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

- The built-in browser runs without Chromium's sandbox, as in the Legacy
  Viewer, unless `chrome-sandbox` (in the same `llplugin` folder) belongs to
  root and has the setuid bit.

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

## Flatpak

Each release also has `Aurora-Viewer-vX.Y.Z-linux-x64.flatpak`: the same
viewer, in a sandbox, built with the libraries of the Freedesktop runtime.
Nothing else needs installing: GStreamer, the Vulkan loader and the window
system's libraries come with the runtime, and the graphics driver comes from
the system, as for any Flatpak. The media plugins of web pages and video are
downloaded on first use, as in the archive. Download the bundle and its
`.sha256` file, then:

```bash
sha256sum -c Aurora-Viewer-vX.Y.Z-linux-x64.flatpak.sha256
flatpak install --user Aurora-Viewer-vX.Y.Z-linux-x64.flatpak
flatpak run org.aurora_viewer.AuroraViewer
```

The first install also downloads the Freedesktop runtime from Flathub. The
viewer then shows in your desktop's menu, with its icon. To update, install
the new version's bundle the same way: the viewer's update window says so.
To remove it: `flatpak uninstall org.aurora_viewer.AuroraViewer` (add
`--delete-data` to remove your settings and cache too).

What changes from the archive:

- **Your files** live under `~/.var/app/org.aurora_viewer.AuroraViewer/`
  (`config/auroraviewer`, `cache/auroraviewer`, `data/auroraviewer`), not
  in the folders of the table above. To keep the settings of the archive,
  copy `~/.config/auroraviewer` to
  `~/.var/app/org.aurora_viewer.AuroraViewer/config/` before the first
  start.
- **Second Life links** are declared by the Flatpak's desktop entry, so
  Preferences does not show the "Open SLURL and Hypergrid links in Aurora"
  choice. Your desktop's default applications settings choose which viewer
  opens them.
- **Photos** are saved to your pictures folder, the only folder the sandbox
  can write without asking; the file dialogs go through the desktop portal
  and reach any folder you pick.
- **Devices**: the graphics card, gamepads, the microphone and the sound are
  allowed. A SpaceMouse reads `/dev/hidraw*`, which needs
  `flatpak override --user --device=all org.aurora_viewer.AuroraViewer`.
- **Not in the Flatpak**: VR (the OpenXR runtime lives outside the sandbox)
  and the Blender bridge (the sandbox cannot find or start the system's
  Blender). The external script editor is not tested there yet.

To build the bundle yourself, from a repository checkout, follow
`packaging/linux/flatpak/README.md`: `flatpak-builder` compiles the viewer
from that checkout
(`packaging/linux/flatpak/org.aurora_viewer.AuroraViewer.yml`). It needs
`flatpak` and `flatpak-builder`, and the Freedesktop runtime, SDK and Rust
extension that the README installs.

## Not on Linux yet

- The crash window right after a crash: it opens at the next launch
  instead, and a native crash (a signal) leaves no trace in it.
- Preferences › Sound and voice › "Mute when minimised" on Wayland: the
  compositor does not tell a window that it is minimised, so the sound
  keeps playing. Under X11 the viewer reads the window manager's hidden
  state (X11 is not tested yet).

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

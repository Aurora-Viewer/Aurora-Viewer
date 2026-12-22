# Aurora Viewer on the Valve Steam Frame

The Steam Frame runs SteamOS on an ARM64 Snapdragon chip with an Adreno GPU
(Vulkan through Mesa's Turnip driver) and SteamVR's OpenXR runtime. Aurora is
already a Vulkan + OpenXR viewer on Linux (`docs/VR.md`). This folder adds
what's needed to put it on the headset.

| Route | What runs on the Frame | Build needed | Status |
|---|---|---|---|
| **A. Native ARM64** (recommended) | `aurora-viewer` for Linux aarch64, runtime *Steam Linux Runtime 3.0 ARM64 (sniper)* | Yes: GitHub workflow or container (below) | Best performance; Vulkan/OpenXR without translation |
| **B. Proton + FEX** (quick test) | The published Windows x64 build, runtime *Steam Play (Proton)*, x86 code translated by FEX | No: unzip a release | Slower; VR passes through Proton's OpenXR bridge |

> Neither route is supported or tested by the Aurora project: the Linux
> build is only validated on x86-64 PCs, and VR only with Quest 3 / WiVRn and
> Virtual Desktop. Treat the Frame as a new, experimental platform.

## 1. Prepare the headset and the PC (both routes)

1. On the Frame: **Settings › System › Developer Mode** on, then
   **Settings › Developer › Pair new host**.
2. On the PC: install **SteamOS Devkit Client** (Steam › Library › Tools),
   open the *Devkits* tab and **Register** the Frame (it is found on the
   network, or enter its IP / hostname).

## 2A. Native ARM64 build

Pick one way to build; each gives `Aurora-Viewer-steamframe-arm64/` (and a
`.tar.gz` of it) containing `aurora-viewer`, `launch.sh`, `launch-vr.sh`,
the licences and this guide.

### With GitHub Actions (easiest from Windows, nothing to install)

1. Fork https://github.com/Aurora-Viewer/Aurora-Viewer and push this folder
   and `.github/workflows/steam-frame.yml` to the fork (or copy them in
   through GitHub's web editor).
2. In the fork: **Actions › Steam Frame (Linux ARM64) › Run workflow**. It
   builds on GitHub's free `ubuntu-24.04-arm` runner inside
   `registry.gitlab.steamos.cloud/steamrt/sniper/sdk/arm64`.
3. Download the `Aurora-Viewer-steamframe-arm64` artifact and extract the
   `.tar.gz` inside it (Windows: `tar -xzf Aurora-Viewer-steamframe-arm64.tar.gz`).

### In a container on your own PC

Needs Docker Desktop or Podman Desktop (WSL 2 backend) on Windows, or Docker
/ Podman on Linux.

```powershell
# Windows, from the repository root
.\packaging\steamframe\build-steamframe.ps1                # ARM64 SDK under QEMU: slow, reliable
.\packaging\steamframe\build-steamframe.ps1 -Mode Cross    # cross-compile: fast, experimental
```

```bash
# Linux ARM64 machine (or any machine, under QEMU, with --platform linux/arm64)
docker run --rm -v "$PWD:/src" -w /src -e CARGO_PROFILE_RELEASE_STRIP=debuginfo \
  -e AURORA_VERSION_TAG=v0.9.15 \
  registry.gitlab.steamos.cloud/steamrt/sniper/sdk/arm64:latest \
  bash packaging/steamframe/build-linux-arm64.sh
```

A source snapshot without `.git` reports version `0.0.0+0.gunknown`; pass
`-VersionTag v0.9.15` on Windows (or `-e AURORA_VERSION_TAG=v0.9.15` in the Linux
container command above) to name it.

### Deploy

In the Devkit Client, **Title Upload**:

| Field | Value |
|---|---|
| Name | `Aurora Viewer` |
| Local Folder | the extracted `Aurora-Viewer-steamframe-arm64` folder |
| Start Command | `launch.sh` (flat window first) or `launch-vr.sh` (enters VR after login) |
| Runtime | **Steam Linux Runtime 3.0 ARM64 (sniper)** |

**Upload**, then **Start**. It also appears in the headset's library under
*Non-Steam › Devkit Game*.

## 2B. Proton + FEX (no build)

1. Download `Aurora-Viewer-vX.Y.Z-windows-x64.zip` from the
   [releases](https://github.com/Aurora-Viewer/Aurora-Viewer/releases/latest)
   and extract it.
2. Devkit Client › **Title Upload**: Local Folder = the extracted folder,
   Start Command = `aurora-viewer.exe`, Runtime = **Steam Play (Proton)**.

## Using it on the Frame

- Log in on the flat window (Steam's on-screen keyboard, or a Bluetooth
  keyboard). Saved passwords use the Secret Service on Linux, which may not
  be available inside the runtime: expect to type the password.
- Toolbar **VR View** › First person / Avatar mode / Flycam, or the headset
  button's **Restart in VR**. `launch-vr.sh` does that for you
  (`AURORA_VR_MODE=avatar` or `flycam` to change the mode).
- In VR, controllers drive the curved in-headset UI and world interaction:
  Trigger = left click, Grip = right click, Left thumbstick = move,
  Right thumbstick left/right = turn (smooth or comfort snap turn in
  **Preferences › VR**), Right thumbstick up/down = scroll UI,
  X = recenter UI panel, Y / B / Menu = show/hide VR HUD (and name tags),
  and Esc leaves VR.
- Web pages / media on a prim use downloadable plugins that exist for
  x86-64 only: not available on the native ARM64 build.
- The viewer's self-updater is disabled by the launchers (`AURORA_PACKAGED=1`):
  it would install the x86-64 Linux archive. Update by rebuilding and
  re-uploading.

## Troubleshooting

| Symptom | Try |
|---|---|
| "Permission denied" at start | The upload lost the executable bit. Devkit Client › *Devkits* › open a shell, then `chmod +x ~/devkit-game/*/aurora-viewer ~/devkit-game/*/launch*.sh` |
| No VR / "no headset" | Check SteamVR runs on the Frame. For a custom runtime, `XR_RUNTIME_JSON=/path/to/runtime.json` |
| Vulkan device errors | Turnip/Adreno may lack a feature Aurora needs: report it upstream with the log |
| Logs | `~/.local/share/auroraviewer/` on the Frame (settings `~/.config/auroraviewer`, cache `~/.cache/auroraviewer`), via the Devkit shell |
| Build fails on `openxr-sys` / CMake | Build without the built-in loader: `-Features ''` on Windows (`.\packaging\steamframe\build-steamframe.ps1 -Features ''`), `-e AURORA_FEATURES=` in the Linux `docker run` command, or untick *vr_static_loader* in the workflow |
| Build fails on a missing `*.pc` file | The SDK lacks a dev package: `apt-get install` it inside the container (Debian names in the error) |

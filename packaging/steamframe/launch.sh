#!/bin/sh
# Steam Frame start command (SteamOS Devkit Client, runtime "Steam Linux
# Runtime 3.0 ARM64"). Starts Aurora as a flat window; the toolbar's headset
# button ("Restart in VR") switches to the headset through OpenXR.
here="$(cd "$(dirname "$0")" && pwd)"

# New versions arrive by re-uploading the build: keep the viewer's own updater
# away (it would install the x86-64 Linux archive over this ARM64 build).
export AURORA_PACKAGED=1

# The Devkit Client may drop the executable bit when uploading from Windows.
[ -x "$here/aurora-viewer" ] || chmod +x "$here/aurora-viewer" 2>/dev/null

exec "$here/aurora-viewer" "$@"

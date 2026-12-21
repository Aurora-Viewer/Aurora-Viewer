#!/bin/sh
# Steam Frame start command that goes straight to the headset: Aurora sets up
# OpenXR at startup and enters VR as soon as the world shows (after login).
# AURORA_VR_MODE: first-person (default), avatar or flycam.
here="$(cd "$(dirname "$0")" && pwd)"
exec "$here/launch.sh" --vr "--vr-mode=${AURORA_VR_MODE:-first-person}" "$@"

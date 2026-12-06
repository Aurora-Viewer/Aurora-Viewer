#!/bin/sh
set -eu
exec python3.12 "$(dirname "$0")/setup.py" "$@"

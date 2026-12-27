#!/bin/bash
# The merge checks: gate.py (what they are, options), with the workspace's .env loaded (the disc paths, never printed).
#   bash tools/rust-port/gate.sh [--only STEP,..] [--skip STEP,..] [--exe FILE] [--list]
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; ws="${GW_WORKSPACE:-E:/Projects/Melee Workspace}"
if [ -z "${GW_ISO_VANILLA:-}" ] && [ -f "$ws/.env" ]; then set -a; . "$ws/.env"; set +a; fi
py=python; command -v python >/dev/null 2>&1 || py=python3   # Linux (notes/linux.md)
exec $py "$here/gate.py" "$@"

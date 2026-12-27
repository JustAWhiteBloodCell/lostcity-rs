#!/usr/bin/env bash
# Runs the original client on the private world without a display:
#   harness/reference.sh NAME STEP...            takes the same steps as `lc shot`
#   harness/reference.sh compare OURS THEIRS [DIFF]   compares two screenshots
set -euo pipefail
H=$(cd "$(dirname "$0")/.." && pwd)/.harness
script=client.mts
[ "${1:-}" = compare ] && { script=compare.mts; shift; }
exec "$H/node/bin/node" --disable-warning=ExperimentalWarning --import "file://$H/engine/node_modules/tsx/dist/loader.mjs" "$H/../harness/reference/$script" "$@"

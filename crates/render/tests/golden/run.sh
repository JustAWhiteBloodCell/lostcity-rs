#!/usr/bin/env bash
# Regenerates the fixtures from the reference client. Needs harness/setup.sh and a packed world.
set -euo pipefail
cd "$(dirname "$0")"
H=$(cd ../../../../.harness && pwd)
[ $# -gt 0 ] || set -- flat title sounds words models figures world
for part in "$@"; do
    "$H/node/bin/node" --max-old-space-size=900 --import "file://$H/engine/node_modules/tsx/dist/loader.mjs" "$part.mts"
done

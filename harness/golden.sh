#!/usr/bin/env bash
# Regenerates the fixtures that tests compare with, from the pinned reference client.
set -euo pipefail
cd "$(dirname "$0")/.."
H=$PWD/.harness
"$H/node/bin/node" --max-old-space-size=900 --import "file://$H/engine/node_modules/tsx/dist/loader.mjs" harness/golden/game.mts

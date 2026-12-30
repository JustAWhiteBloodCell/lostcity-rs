#!/usr/bin/env bash
# Records what the original engine answers, for the tests of crates/server to compare with.
# It reads the packs and the code, and touches neither the database nor a running world.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.harness/engine"
mkdir -p ../answers
for part in routes scripts; do
    ../node/bin/node --max-old-space-size=1200 --import tsx --import "$here/server/hook.mjs" "$here/server/$part.mts" "$(realpath ../answers)/$part.txt"
done

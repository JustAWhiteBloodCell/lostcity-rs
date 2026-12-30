#!/usr/bin/env bash
# Records what the original engine answers, for the tests of crates/server to compare with.
# It reads the packs and the code, and touches neither the database nor a running world.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.harness/engine"
mkdir -p ../answers
answer() {
    ../node/bin/node --max-old-space-size=1200 --import tsx --import "$here/server/hook.mjs" "$here/server/$1.mts" "$(realpath ../answers)/$2.txt"
}
# Two at a time, as there may not be more processors.
answer routes routes &
answer scripts scripts
wait $!
answer map map &
FREE=1 answer map map-free
wait $!

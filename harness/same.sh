#!/usr/bin/env bash
# Checks in all sorts of situations that what our client leaves out of a frame, because it should
# look the same, really looks the same. Needs the private world and a release build of `lc`.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
play() {
    local name=$1
    shift
    timeout 100 "$root/target/release/lc" shot "$name" "$@" 2>&1 | sed "s/^/$name: /"
    return "${PIPESTATUS[0]}"
}
jobs=()
play samea "do tele 0,50,50,22,18" "wait 4" "same 100" "tab 2" "same 20" "tab 6" "move 620 270" "same 20" "tab 3" "same 20" "menu 667 226" "same 20" "move 20 20" "same 20" & jobs+=($!)
play sameb "do tele 0,50,53,13,32" "wait 4" "same 100" "type hello" "same 30" "type  world" "same 60" "click 300 260" "same 150" "click 648 50" "same 150" & jobs+=($!)
play samec "do tele 0,52,60,40,40" "wait 4" "do npcadd cow" "same 50" "do hit 1" "same 50" "do openmain bank_main" "same 50" "close" "same 20" "click 455 485" "same 60" & jobs+=($!)
play samed "do tele 0,46,52,30,30" "wait 4" "same 60" "do tele 1,50,50,8,20" "same 200" "do tele 0,50,50,20,20" "same 200" & jobs+=($!)
failed=0
for job in "${jobs[@]}"; do wait "$job" || failed=1; done
exit $failed

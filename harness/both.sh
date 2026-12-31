#!/usr/bin/env bash
# Takes the same steps with our client and then with the original, and compares what they show:
#   harness/both.sh NAME DIR STEP...      `shot X` writes DIR/X.ours.png, X.theirs.png and X.diff.png
# NAME can be two names with a colon between them. Needs the private world and a release build of `lc`,
# or another command in LC, such as one with other ports, which go in WORLD=HOST:PORT for the original.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
name=$1 dir=$2
shift 2
ours=() theirs=() shots=()
for step in "$@"; do
    if [[ $step == "shot "* ]]; then
        shot=${step#shot }
        shots+=("$shot")
        ours+=("shot $dir/$shot.ours.png")
        theirs+=("shot $dir/$shot.theirs.png")
    else
        ours+=("$step")
        theirs+=("$step")
    fi
done
${LC:-"$root/target/release/lc"} shot "${name%:*}" "${ours[@]}"
"$root/harness/reference.sh" "${name#*:}" "${theirs[@]}" | grep -v "%\|RS2 user client" || true
for shot in "${shots[@]}"; do
    printf '%s: ' "$shot"
    "$root/harness/reference.sh" compare "$dir/$shot.ours.png" "$dir/$shot.theirs.png" "$dir/$shot.diff.png"
done

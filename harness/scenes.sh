#!/usr/bin/env bash
# Plays short scenes with our client and the original, and compares every picture:
#   harness/scenes.sh DIR [SCENE...]
# Creatures wander and animations run on, so the game area only matches where nothing moves.
# Every scene has its own character, made on its first run, so that they can play at once.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
dir=$1
shift
mkdir -p "$dir"

declare -A scenes
# Dragging, using one item on another, and the menus of items.
scenes[items]='move 667 226|shot item|menu 667 226|move 667 270|shot menu|move 20 20|drag 584 230 710 302|wait 1|shot dragged|drag 710 302 584 230|wait 1|shot back|drag 667 226 673 229|shot near'
# Lists with scrollbars, spells and prayers.
scenes[tabs]='tab 2|wait 1|drag 735 300 735 400|shot quests|click 735 214|shot scrolled|tab 6|move 620 270|shot spell|click 570 240|move 300 200|shot aimed|tab 5|move 640 260|shot prayer|tab 11|wait 1|shot options|tab 12|wait 1|shot run|tab 1|move 600 250|shot stats'
# Chat modes, friends, talking and reporting, out of earshot of the others.
scenes[social]='do tele 0,52,60,10,56|wait 3|menu 50 485|move 60 460|shot modes|move 300 200|click 455 485|wait 1|shot report|close|wait 1|tab 8|click 595 460|shot adding|type Zezima|wait 2|shot added|menu 595 245|shot friendmenu|move 20 20|type hello world|wait 1|shot said|type red:wave:look at this|wait 1|shot coloured|drag 487 380 487 366|shot chatscroll'
# Walking by clicking on the ground and on the map.
scenes[walk]='do tele 0,52,60,20,20|wait 14|shot before|click 300 260|shot cross|wait 5|shot walked|click 648 50|wait 1|shot flag|wait 14|shot mapped|menu 300 200|shot menu|move 5 5|wait 1|shot closed'
# Places where little moves. The camera takes a while to settle after a change of height.
scenes[places]='do tele 0,50,53,20,20|wait 4|shot varrock|do tele 0,52,60,20,20|wait 4|shot wild|do tele 0,46,52,30,30|wait 14|shot falador|do tele 1,50,50,8,20|wait 14|shot upstairs|do tele 0,50,50,20,20|wait 14|shot lumbridge'
# The camera and the map away from where they belong, as they drift in the original.
scenes[drift]='do tele 0,50,50,20,20|wait 14|drift 50 -55 40 60 10|wait 14|shot far|drift -50 55 -40 -60 -20|wait 14|shot near|click 660 60|wait 8|shot walked'
# Damage, health, overheads and a shop full of things.
scenes[fight]='do tele 0,52,60,40,40|wait 4|do hit 1|wait 1|shot hit|do npcadd cow|wait 2|move 256 200|shot cow|do openmain bank_main|wait 2|move 300 200|shot bank|menu 300 200|shot bankmenu|move 5 5|close|wait 1|shot closed'
# How new characters look. Only their first login shows this, so it takes new ones every time.
scenes[design]='shot first|click 165 90|click 54 195|click 466 96|click 354 166|move 5 5|shot changed|click 458 292|wait 1|shot female|click 165 90|click 165 125|shot parts|tab 10|shot logout'

play() {
    IFS='|' read -ra steps <<<"wait 2|${scenes[$1]}"
    mkdir -p "$dir/$1"
    local name=scene$1
    [ "$1" = design ] && name=o$(date +%s):t$(date +%s)
    timeout 100 "$root/harness/both.sh" "$name" "$dir/$1" "${steps[@]}" 2>&1 | sed "s/^/$1 /"
}
[ $# -gt 0 ] || set -- "${!scenes[@]}"
for scene in "$@"; do
    [ -n "${scenes[$scene]:-}" ] || { echo "no scene called $scene" >&2; exit 1; }
    play "$scene" &
done
wait

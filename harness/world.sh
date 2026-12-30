#!/usr/bin/env bash
# Builds the content and runs it on the original server: harness/world.sh build | start | stop | status | log
set -euo pipefail
cd "$(dirname "$0")/../.harness"
export PATH="$PWD/node/bin:$PATH"
PID=$PWD/world.pid LOG=$PWD/world.log
WEB=${WEB_PORT:-18888} GAME=${GAME_PORT:-43694} MGMT=${MGMT_PORT:-18898}

alive() { [ -f "$PID" ] && kill -0 "$(cat "$PID")" 2>/dev/null; }

build() {
    mkdir -p engine/data/config
    # The engine listens on every interface; private ports keep it apart from other worlds.
    # No login server, no rate limits, no file watchers.
    cat > engine/data/config/world.json <<J
{"web":{"port":$WEB,"managementPort":$MGMT},
 "node":{"port":$GAME,"debug":true,"production":false,"maxConnected":2000,"rateLimitAddressLogin":0,"rateLimitDeviceLogin":0},
 "build":{"liveReload":false,"verify":false,"verifyFolder":false,"verifyPack":false,"srcDir":"../content"}}
J
    # A command of our own, for which the scripts have to be compiled again.
    ours=content/scripts/_test/scripts/cheats/skill_event.rs2
    if ! cmp -s ../harness/skill_event.rs2 "$ours" || [ ! -f .packed ] || [ "$ours" -nt .packed ]; then
        cp ../harness/skill_event.rs2 "$ours"
        (cd engine && node --import tsx tools/pack/Build.ts) > pack.log 2>&1 || { tail -20 pack.log; exit 1; }
        touch .packed
    fi
}

case "${1:-status}" in
build) build; echo "content ready" ;;
start)
    alive && { echo "already running"; exit 0; }
    build
    cd engine
    NODE_OPTIONS=--max-old-space-size=1800 setsid nohup node --import tsx src/app.ts > "$LOG" 2>&1 < /dev/null &
    echo $! > "$PID"
    for _ in $(seq "${WAIT:-100}"); do
        grep -q 'World ready' "$LOG" && { echo "world ready: web $WEB, game $GAME"; exit 0; }
        alive || { tail -20 "$LOG"; exit 1; }
        sleep 1
    done
    echo "still starting, see $LOG"; exit 2 ;;
stop) alive && kill "$(cat "$PID")"; rm -f "$PID" ;;
status) alive && echo up || { echo down; exit 1; } ;;
log) tail -n "${2:-40}" "$LOG" ;;
esac

#!/usr/bin/env bash
# Fetches a pinned private LostCity world (engine, content, reference client, Node) into .harness/.
# Safe to run again: finished steps are skipped.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .harness && cd .harness

ENGINE_REV=d27dc32057ef024149732132639e6db28ee86f2c
CONTENT_REV=a922d4220611f13384058fed2843c512cd06cca1
CLIENT_REV=5368ee96217eedcd37f9ad645826ec24a007dc0d
NODE_MAJOR=24

fetch() { # repo dir rev
    [ -f "$2/.fetched" ] && return
    mkdir -p "$2"
    git -C "$2" init -q
    git -C "$2" fetch -q --depth 1 "https://github.com/LostCityRS/$1" "$3"
    git -C "$2" checkout -q FETCH_HEAD
    touch "$2/.fetched"
}

node() {
    [ -x node/bin/node ] && return
    local base="https://nodejs.org/dist/latest-v$NODE_MAJOR.x" file sum
    read -r sum file < <(curl -fsS "$base/SHASUMS256.txt" | grep 'linux-x64.tar.xz$')
    curl -fsS "$base/$file" -o node.tar.xz
    echo "$sum  node.tar.xz" | sha256sum -c --quiet
    mkdir -p node && tar xJf node.tar.xz -C node --strip-components=1 && rm node.tar.xz
}

pids=()
fetch Engine-TS engine "$ENGINE_REV" & pids+=($!)
fetch Content content "$CONTENT_REV" & pids+=($!)
fetch Client-TS client-ts "$CLIENT_REV" & pids+=($!)
node & pids+=($!)
for p in "${pids[@]}"; do wait "$p"; done

export PATH="$PWD/node/bin:$PATH"
[ -d engine/node_modules/fastify ] || (cd engine && npm ci --no-audit --no-fund --loglevel=error)
echo "harness ready: node $(node/bin/node --version)"

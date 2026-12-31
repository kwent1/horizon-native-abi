#!/usr/bin/env bash
# game.sh ASSET OUT : the published Horizon nightly on this Mac, offscreen, with pictures of the title and a new world.
# Minecraft's files come from Mojang, stay on the runner and are never uploaded.
set -euo pipefail
out=$2; here=$(cd "$(dirname "$0")" && pwd); work=$(mktemp -d "$RUNNER_TEMP/probe.XXXXXX"); mkdir -p "$out"
cd "$work"
for f in "$1" SHA256SUMS; do
  curl -fsSL --retry 3 -O "https://github.com/horizon-rust/horizon/releases/download/nightly/$f"
done
grep " \*\{0,1\}$1\$" SHA256SUMS | shasum -a 256 -c -
unzip -q "$1" -d game
bin=$(dirname "$(find "$work/game" -name horizon-client -type f | head -1)")
python3 -I "$here/getmc.py" "$work/mc"
cd "$bin"
./horizon-prepare --prepare --server-jar "$work/mc/server.jar" --minecraft-dir "$work/mc" | tail -5
home=$work/home; mkdir -p "$home"; echo onboardAccessibility:false > "$home/options.txt"
export HORIZON_HOME=$home HORIZON_NO_AUDIO=1 HORIZON_TELEMETRY_URL=off HORIZON_LAUNCHER_NO_SELF_UPDATE=1
export HORIZON_LAUNCHER_HOME=$home/launcher XDG_DATA_HOME=$home/data XDG_CONFIG_HOME=$home/config
sock=/tmp/horizon-probe.sock
ctl() { "$bin/horizon-ctl" --socket "$sock" --timeout 120 "$@"; }
(cd "$home" && exec "$bin/horizon-client" --resources "$bin/.local/horizon-client/26.4.1" --developer-single-player \
  --game-dir "$home" --control-socket "$sock" --offscreen --width 1280 --height 720) > "$out/client.log" 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true; tail -60 "$out/client.log"' EXIT
for _ in $(seq 120); do [ -S "$sock" ] && break; kill -0 $pid; sleep 1; done
sleep 15; ctl screenshot "$out/title.png"
ctl open Probe || true
sleep 60; ctl screenshot "$out/world.png"
ctl status > "$out/status.json" || true
ctl quit || true

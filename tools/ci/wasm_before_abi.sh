#!/usr/bin/env bash
# Load a WebAssembly mod compiled from the commit BEFORE in this game, and exchange calls with it both ways.
#   tools/ci/wasm_before_abi.sh BEFORE
# The mod, its SDK and the tool that compiles it are BEFORE's. The game, the library WebAssembly mods share, the native mod
# and what they expect of each other are this tree's.
set -euo pipefail
before=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
scratch=$(mktemp -d)
trap 'git worktree remove --force "$scratch/before" || true; rm -rf "$scratch"' EXIT
git worktree add --detach "$scratch/before" "$before"
fixture=crates/horizon-mod-wasm/tests/extension-pair
# The mod must be the one this tree's test talks to.
git diff --exit-code "$before" HEAD -- "$fixture" crates/horizon-mod-wasm/tests/extension_pair crates/horizon-mod-wasm/tests/extension_pair.rs
export CARGO_TARGET_DIR=$scratch/target
(cd "$scratch/before" && cargo build --locked -p cargo-horizon-mod)
tool=$scratch/target/debug/cargo-horizon-mod
cp "$scratch/before/Cargo.lock" "$scratch/before/$fixture/Cargo.lock"
(cd "$scratch/before/$fixture" && "$tool" horizon-mod build --wasm)
unset CARGO_TARGET_DIR
cargo build --locked -p cargo-horizon-mod
target/debug/cargo-horizon-mod horizon-mod wasm-std "$scratch/std.wasm"
package=$(find "$scratch" -name extension_wasm.hmod | head -1)
HORIZON_WASM_EXTENSION_PAIR=$package HORIZON_WASM_STD=$scratch/std.wasm \
  cargo test --locked -p horizon-mod-wasm --test extension_pair -- --nocapture 2>&1 | tee "$scratch/log"
# The test returns early, and so passes, when it is not given the two files.
! grep -q "^skipping:" "$scratch/log"

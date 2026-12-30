# Experimental native C transport

This local trial supports one trusted, API-only client mod on x86_64-pc-windows-msvc.
It calls `ClientHost::hud_mode` from `Hooks::client_setup`. The game needs both the
`experimental-native-c` feature and an absolute directory in
`HORIZON_EXPERIMENTAL_NATIVE_C`. Neither is on by default. An invalid opt-in stops
startup. Never point the variable at untrusted downloads. A DLL can execute code
during loading, before the descriptor is read. It has the player's privileges.

## Build the author example once

In PowerShell, from the repository root, choose a new directory outside the checkout.

```powershell
cargo build --locked --release -p horizon-mod-native-c --example hud_probe
cargo run --locked --release -p horizon-mod-native-c --example stage -- target/release/examples/hud_probe.dll ../package
Get-FileHash ../package/mod.dll
```

Ship the same three files together. The author tool writes `native-c.json` for the
author SDK and copies the DLL and compiled-in `native-c.toml`. The declaration has
no capabilities. Only the in-memory inventory carries the mandatory API 0.2
`registries` marker. No data directory is installed. Preserve the declaration's
line endings. This directory is a local test fixture, outside the launcher and
the source .hmod pipeline. There is no mod build step on the player path.

## Run on each compatible revision

```powershell
cargo build --locked --release --no-default-features -p horizon-game --features experimental-native-c
python -S tools/native_c_probe.py target/release/horizon-client.exe ../package $resources ../fresh-run --build (git rev-parse HEAD)
```

Set `$resources` to a private copy of the prepared 26.4.1 resources. Give each run
a fresh scratch path. The Windows test driver starts the real game offscreen with
an isolated player home and no compiler on PATH. A two-process Windows job
allows the test driver and client only. The driver checks the process count,
build ID, one AllVisible result, successful exit and identical before/after DLL
digests. The game itself needs neither Python nor a Rust toolchain. To use the
fixture directly, set the opt-in variable to the absolute package path for the
game process only and launch the client normally.

## Verify

```powershell
cargo test --locked --release --no-default-features -p horizon-mod-native-c -p horizon-mod-host -p horizon-mod-wasm --features horizon-mod-host/experimental-native-c --lib
python -S tools/native_c_schema.py
python -S tools/native_c_refusals.py target/release/horizon-client.exe ../package $resources ../negative --build (git rev-parse HEAD)
```

The schema test uses Cargo's local cache. The refusal driver builds two deliberately
invalid fixtures and launches a fresh client process for each case. Do not run
arbitrary native binaries as a validation technique.

## V1 boundary

* The entry `horizon_native_c_v1` fills host-owned storage and returns a signed
  32-bit status. The fixed 72-byte descriptor and 48-byte host prefix have C layout.
  The header provides byte size, major, required or available minor, core and target.
  An older reader can ignore appended host fields. An incompatible descriptor
  layout needs a new export. Required hook and call IDs are name hashes, independent
  of indices. Signatures cover the selected vocabulary, access and C lowering.
  HUD tags follow the generated mapping AllVisible=0, NoHud=1, AllHidden=2.
  Adding or reordering a variant changes that call's fingerprint.
* No allocation transfers ownership. A nonzero, never-recycled u64 names a
  synchronous read-only frame on the originating thread. Retention, cross-thread
  use and nesting are refused. The C call returns a tag or a negative error.
  Status values are -1 invalid handle, -2 bad ABI, -3 panic and -4 unknown tag.
  Both Rust callback directions contain unwinding. Aborts and memory faults can
  still terminate the process. A failing callback is reported through the normal
  listener failure path. All opened libraries remain mapped until process exit.
* Metadata and SHA-256 check consistency, not publisher identity. The ABI does
  not cover patching, internals, owned values, general API discovery, semantic
  changes or hot unload. Existing native packages still use the pinned compiler
  and build, and existing WASM and builtin registrations are unchanged.

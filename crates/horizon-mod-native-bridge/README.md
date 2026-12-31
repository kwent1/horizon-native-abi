# Experimental generated native mod ABI

This is an opt-in bridge for trusted native code. The older unpacked test folder is a Windows x64 MSVC client DLL;
ready-made packages also support other platforms and server or two-sided mods. A mod keeps
its ordinary `mod_api` traits, `#[mod_api::horizon_mod]` and public `hooks()`
factory. The author builds the native library. A compatible host can load it
without Cargo on the player's machine. The loader is separate from the
exact-build native loader, the first C prototype and the WASM runtime.

To ship a mod to players, follow [the guide for authors](../../docs/native-abi-guide.md).
It puts the libraries in a `.hmod`: see
[Ready-made native mods](../../docs/native-abi-package.md). The next section
makes the older local test folder.

## Package an existing mod

Use a library crate that exports `hooks()` and depends on this checkout's
`horizon-mod-api`. The separate experimental manifest must describe the same
mod, with `side = "client"` and `capabilities = []`. The included
[manifest](examples/shared/manifest.toml) shows the format. Run from the
Horizon workspace root in PowerShell, with fresh output directories.

```powershell
python tools/native_bridge.py wrap C:\dev\my-mod C:\dev\my-mod-client.toml C:\dev\entry
cargo build --release --manifest-path C:\dev\entry\Cargo.toml --target-dir C:\dev\entry-target
python tools/native_bridge.py stage C:\dev\entry-target\release\horizon_native_entry.dll C:\dev\entry\native-c.toml C:\dev\package
```

The wrapper depends on the author crate. It leaves the mod's source, license
and manifest untouched. Staging writes the exact manifest, `mod.dll` and
`native-bridge.json`. It creates an experimental directory, not an `.hmod`.
A distribution can include the author's source and license separately with
permission. The loader does not compile or execute bundled source.

Build `horizon-game` with `--features generated-native`. Set
`HORIZON_EXPERIMENTAL_NATIVE_C` to the absolute package directory, or to a
`.hmod`, for that process. Separate several paths as in `PATH`. Without that variable no experimental module loads. A directory with
both native record types is rejected. The ordinary native build-ID, compiler,
and integrity checks stay in their original path.

## How it works

* The SDK and native host use the same API catalog and type layouts. Cargo's
  build script emits `native.rs` and `coverage.tsv`. The latter is also
  available from `horizon_mod_native_bridge::inventory()`. It covers the
  generator's detected methods. Rust-only helpers compiled into a mod, free
  functions, internals and mixins do not constitute a catalog of callable
  cross-image services.
* The host verifies the target, DLL digest and PE image, then pins the library.
  The native entry `horizon_native_bridge_v1` fills a versioned C descriptor.
  Its fixed-width fields cover the target, protocol revision, core
  layout, and the exact manifest identity. SHA-256 detects file
  changes when compared to a trusted record. A local record supplies no proof
  of authorship. DLL constructors already run during loading.
* The game resolves imports by name, direction and layout at attachment.
  New methods may shift host indices without changing a guest's imports.
  Export IDs come from the catalog. A subscribed hook must exist on both sides.
* A mod compiled against an earlier API keeps working. The descriptor names its
  wire revision, and the game reads and writes values as that revision had them.
  A mod newer than the game is refused. Every mod carries its whole SDK's calls,
  so the game doesn't refuse one for a call that changed or is gone: it logs
  those names when the mod loads, and stops the mod with the name if it makes
  that call. A mod that answers a hook that changed is refused when it loads, or
  stopped when it registers the handler. The layouts of a prepared hook
  (`ItemPart::can_equip`) count only for mods with that hook. The core layout,
  which all calls share, still has to match.
* A synchronous call lends a pointer plus a bounded byte count. Responses
  remain readable until the next call in the same direction on that thread.
  Each side retains its own buffers and owns its Rust values, allocators,
  trait objects and resource handles. The SDK reuses its dispatch machinery
  without starting a WASM engine. A stale token, a wrong thread or recursive
  host import is refused. An invalid reply or unwinding panic stops dispatch.
  A panic configured to abort, an invalid pointer or a fault in trusted code
  can still terminate the game.
* Hot paths borrow validated string arguments and reuse thread-local buffers.
  Each side reads the other's bytes where they were written. While a module
  reads an answer it cannot call the game, so nothing overwrites that answer.
  Arguments that are all numbers, or arrays of them, are written on the stack.
  `Option<(u32, [u32; N])>` results have a contiguous little-endian encoding.
  The published codec and its compatibility fingerprint remain unchanged.
  The host still checks scope, load phase and permission before dispatch.
* A module reads and writes the clipboard only if its manifest says
  `capabilities = ["clipboard"]`, or `clipboard = true` under `[abi]` in a `.hmod`. Without it a read answers `None`, a write
  `false`, and the first attempt is logged. The game's own rule stays: the
  clipboard is there only while a key, mouse or typed-text event is handled.
* Several packages run in one game (a dedicated server excludes client-only packages)
  ([how](../../docs/native-abi-package.md#several-mods)). Each module has its
  own tables of handlers and of the game's objects, and a call from one can
  reach another in the middle of it. Handler
  callbacks stay on the thread that gave them, unless their trait is `Send` and
  `Sync`: those run and drop on any thread. A handler the game asks while it
  serves its module's own call nests, up to 16 deep over all modules. Beyond
  that the module with the most calls in progress is stopped, not one it reached.
* A module that panics, refuses a call or answers wrongly is stopped: it is
  called no more, and the game takes back what the module held once none of its
  calls runs on that thread. An event it was hearing goes on to the next
  listener as it was before.
* What the game gives a mod to keep, as a socket or a cache, is called inside a
  hook on the thread it was given on; elsewhere the call panics in the mod. It
  can be dropped anywhere: the game hears at that thread's next call.
* A value with a codec (`AttachmentType`) is saved with its world, and one
  without lives until the world closes. A reload listener prepares on a worker
  and applies on the game's thread. A mod that fails while it prepares is
  stopped, that reload changes nothing and the next one goes on without it.
  What a stopped mod had prepared is not applied.
* Full-game server operation, large mod packs and long runs of the full game need
  more testing before treating this path as a replacement for the existing
  loader. A generated signature alone makes no runtime guarantee.

## Change the API without breaking compiled mods

* A new method or hook needs nothing.
* A new field or enum case takes `#[wire(since = N, absent = ...)]` with the next
  `wire::REVISION`. A mod that doesn't know a case isn't called with it, and gets
  lists without it.
* Any other change to a method breaks the mods that use it, and only those.
* A change to the shared codecs changes the core layout and refuses every mod.
  If the bytes stayed the same, add the old hash to `SAME_TRANSPORT` in
  `src/host/link.rs`.

`python tools/native_older_mods.py` checks this with real libraries. It loads
mods compiled from earlier commits in this checkout's host, and this checkout's
mod in the host of a changed next game. Add a commit to `KEPT` in it with each
new revision.

## Reproduce the comparison

Use a trusted local checkout, the same toolchain and a fresh output directory.
These are author-side commands. The benchmark control is a Rust dylib built
against the exact `mod_api` artifact from the executable's build graph.
Its Rust factory is for this comparison only. The game never loads this fixture
through its production Rust loader. The standalone harness directly calls
the real `Hooks` methods on a deterministic test host.

```powershell
$env:RUSTC_BOOTSTRAP="1"
$env:RUSTFLAGS="-Zthreads=2"
$env:CARGO_TARGET_DIR="$PWD\target\bridge"
cargo build --release --locked -p horizon-mod-native-bridge --features host,guest --example generated_probe --example compare --message-format=json-render-diagnostics > bridge.jsonl
$bin="$env:CARGO_TARGET_DIR\release\examples"
python tools/native_frame_bench/build_bridge_control.py bridge.jsonl "$bin\exact.dll"
$guest="$bin\generated_probe.dll"
$control="$bin\exact.dll"
& "$bin\compare.exe" $guest (Get-FileHash $guest).Hash $control (Get-FileHash $control).Hash > bridge.csv
python tools/native_frame_bench/analyze_bridge.py bridge.csv
```

### Untimed differential API shape fixtures

The comparator's explicit `shape-fixtures` feature opts into the SDK's
thread-local registration snapshots for independent fixture runs. Ordinary
bridge library tests, sanitizer runs, guest builds and the benchmark leave
that feature off and use the production registration lifetime.

The additional `shape_probe` compiles the *same* Rust source as a native C-ABI
library and as a trusted, exact-SDK Rust control. The control uses a
`cdylib` container with a single explicitly named Rust-ABI factory: the
MSVC import library would overflow its member limit if the unused SDK
symbols were also exported by a Rust `dylib`. The factory still returns a
Rust `Box<dyn Hooks>` from the comparison executable's exact SDK artifact.
`compare --shape-fixtures` uses the actual hooks, registration, callbacks
and host traits in a deterministic in-memory host. Independently specified
expected values verify return values, errors (including denied clipboard
access), call order, mutable writeback,
cancellation and owned resource cleanup. Event-specific fixture state and
nested/reentrant calls are observed; no game data, device or network is used.
This is complementary to the original probe, rather than replacing its old
binary replay or timing comparison.

The [shared test fixtures](examples/shared/tests) use one source for both routes.
The generator emits a coverage inventory from the current supported directional
method catalog. Its labels distinguish argument/return and import/export
lowering forms, including primitive widths, nested borrowed forms, held
handlers, prepared hooks and framed references, special published-codec and
writeback branches, and the fixed-buffer/borrowed-argument fast paths. Owned values that use the same
`Wire` lowering are grouped by form, not counted as every individual API
method. Host-only resources retain their reachable held-import inventory;
reverse export stubs that have no API path passing such an implementation from
mod to host do not count as public export shapes. A fixture records an explicit
`(method, shape)` claim only after checking observable behavior. Unknown or
stale claims and any currently unexercised shape cause the comparison to fail.
Merely adding a method with a shape already exercised is not a new shape claim;
a new lowering form requires a real assertion and a new explicit claim.

On Linux, with an isolated Cargo target directory if desired:

```sh
cargo build --locked -p horizon-mod-native-bridge --features guest --example shape_probe
cargo rustc --locked -p horizon-mod-native-bridge --features host,shape-fixtures --example compare --message-format=json-render-diagnostics > shape-cargo-events.jsonl
out="${CARGO_TARGET_DIR:-target}/debug/examples"
python tools/native_frame_bench/build_bridge_control.py shape-cargo-events.jsonl "$out/libpinned_shape_probe.so" --shape-fixtures
python tools/native_frame_bench/replay_shape_fixtures.py --host "$out/compare" --abi "$out/libshape_probe.so" --rust "$out/libpinned_shape_probe.so"
```

Use `.dylib` instead of `.so` on macOS, and `shape_probe.dll`,
`pinned_shape_probe.dll` and `compare.exe` on Windows. On Windows add
`-- -Clink-arg=/STACK:16777216` to `cargo rustc`; the unoptimized generated
frames require the same stack allowance as the original comparison. The
`native ABI` workflow executes the untimed test in its bridge matrix. Its
`memory (address)` job repeats it with both libraries and the host built for
AddressSanitizer.

For a separate build of the same probe, pass just its DLL and SHA-256 to
`compare.exe` to verify setup, tick, missing world, duplicate IDs and a valid
batch. This mode expects the exact probe manifest embedded in the executable.

The timing run warms both implementations, then alternates AB/BA across 32
blocks per workload. A tick checks two booleans and changes HUD state.
A frame resolves a level and verifies 32 unique IDs in an owned 64-slot
response. The scan variant computes the same count by testing 4,096 positions
against a bounding box. Host and guest counters observe successful Rust
allocation and reallocation requests during each block. Timings include
dispatch and callback work. They exclude loading, startup, frame rendering
and the actual engine simulation. Use the earlier game harness for live frame
metrics. Do not infer FPS from these timings.

```powershell
cargo test --locked -p horizon-mod-native-bridge --features host,guest -p horizon-mod-api-gen -p horizon-mod-vocab --lib
cargo check --locked -p horizon-mod-host --no-default-features --features generated-native
python tools/test_native_bridge.py
```

### Cost by stage and argument shape

`shapes` times an empty hook, a resource scope, the phase check, the codec, a
copy and twelve kinds of call. Every check stays on. Give it a shape's number
(12 for the empty hook) to repeat that one under a sampling profiler.

```powershell
cargo build --release --locked -p horizon-mod-native-bridge --features host,guest --example shapes_probe --example shapes
& "$bin\shapes.exe" "$bin\shapes_probe.dll"
```

Medians of three runs, in nanoseconds. The cloud columns come from one 4-core
Linux machine whose speed changed between the two sessions, so compare
only within a pair. The first pair is [pull request 13][13], which reads answers
in place and lends arrays and numbers without the codec. The second adds fixed
bytes for handles and arrays answered in place. The Windows column is an Intel
Core i7-13620H at pull request 13; the second pair isn't measured there yet.

| Stage or call | Before 13 | At 13 | At 13, again | Now | Windows, at 13 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Enter and leave an empty hook | 182 | 54 | 65 | 70 | 45 |
| Open and close one resource scope | 39 | 11 | 12 | 12 | 9 |
| `() -> bool` | 53 | 24 | 29 | 28 | 19 |
| `() -> enum` | 67 | 24 | 31 | 31 | 19 |
| `(enum) -> ()` | 66 | 28 | 36 | 33 | 20 |
| `([f32; 2]) -> bool` | 70 | 25 | 31 | 29 | 19 |
| `([f64; 3]) -> Option<[f32; 3]>` | 98 | 47 | 54 | 42 | 55 |
| `(EntityRef) -> bool` | 80 | 37 | 45 | 33 | 28 |
| `(&str) -> Option<LevelRef>` | 104 | 59 | 78 | 76 | 45 |
| `(&str) -> Option<String>` | 112 | 75 | 95 | 93 | 96 |
| `(LevelRef, box) -> 64 ids` | 156 | 137 | 140 | 138 | 79 |

Short texts are written on the module's stack since then. In a third session,
which ran faster, that took the call answered with a `LevelRef` from 61 to 55 ns
and the one answered with a `String` from 74 to 68 ns. The other calls stayed
as they were.

Items and NBT are written and read without two costs of their published codecs:
clearing 40 KB for the deepest possible tree before each tag, and copying an
item's components twice. The bytes are the same. In a fourth session, six runs
of each build in turn gave these medians:

| Call | Codec | Now | Rust |
| --- | ---: | ---: | ---: |
| `(&ItemStack, f32) -> Option<f32>` | 74 | 71 | 2 |
| The same, with a name and enchantment | 1,085 | 440 | 2 |
| `(&ItemStack) -> Option<ItemStack>` | 140 | 131 | 12 |

What is left for an item with components is mostly allocation: the game builds
its own tree of them from the bytes. A Rust build passes a pointer.

The empty hook now also takes the profiler's mark, which came with the missing
calls. The same calls take 1 to 34 ns in a Rust build of the probe, and 1 to
25 ns on Windows. There, writing the arguments and answer takes 3 to 69 ns,
reading them 1 to 76 ns, copying them 2 to 3 ns and the phase check 1.3 ns.

In the paired comparison above, pull request 13 cut the extra cost from 355 to
130 ns for a tick, from 431 to 233 ns for a batch and from 521 to 283 ns for a
scan. Later changes left the tick as it is (162 and 163 ns in the second
session): it calls the game only with values that were already fixed.

### Startup and memory

`compare startup` takes the same four arguments after the word `startup`. It
starts 21 new processes for each library, in turn, and prints one row for each.
The library's file is in the disk cache, so this is a cold process, not a cold
disk. `private_kib` is what the process wrote and shares with no other.

| Median of 21 processes, cloud | Rust dylib | Native ABI |
| --- | ---: | ---: |
| Map the library | 1,989 us | 277 us |
| Attach: match every call by name and layout | 5 us | 4,045 us |
| Setup hook | 2.2 us | 25.5 us |
| First and second tick | 0.20, 0.08 us | 7.0, 0.7 us |
| Heap the game keeps | 0 | 371 KiB |
| Heap the mod's library keeps | 0 | 1.1 KiB |
| Private memory | 3.8 MiB | 1.6 MiB |

Most of what the game keeps is its own list of calls, made once for each wire
revision and shared by all mods. Before the last change the two heaps kept 452
and 257 KiB: the game held each mod's call names, and the mod held its longest
reply.

[13]: https://github.com/kwent1/horizon-native-abi/pull/13

### The check on GitHub

`python tools/native_call_cost.py` builds `shapes` before and after a change and
measures both on the same machine. The native ABI workflow runs it on every pull
request. It fails when an empty hook or one of the nine calls takes 10% more
instructions, or 1.5 times as long. It needs Linux and Valgrind. When a call has
to cost more, say why in a line of a commit message, and the check only reports:

```text
Slower-calls: the reply is checked twice
```

## Fast edit and test loop

For a new parameter or return shape, start with its generator or codec test.
Generate the complete catalog and run the bridge library tests together.
Rerun failures by their Cargo test names before repeating the wider suite.
Use a stable target directory between edits. The following overrides affect
only the build-time generator. Keep the optimized game and DLL profiles
unchanged for timing runs.

```powershell
cargo check --locked -p horizon-mod-native-bridge --features host,guest --examples --config profile.dev.package.horizon-mod-api-gen.opt-level=0
cargo test --locked -p horizon-mod-native-bridge --features host,guest --lib --config profile.dev.package.horizon-mod-api-gen.opt-level=0
cargo rustc --locked -p horizon-mod-native-bridge --features host --example compare --config profile.dev.package.horizon-mod-api-gen.opt-level=0 -- "-Clink-arg=/STACK:16777216"
python tools/native_frame_bench/replay_bridge.py --host "$env:CARGO_TARGET_DIR\debug\examples\compare.exe" --host "$bin\compare.exe" --probe $guest
```

Repeat `--probe` for each locally trusted build of the same mod. Replay stops
on the first wrong result and records each input's SHA-256 before and after
execution. Keep the previous DLL when changing the game to catch accidental
compatibility breaks without recompiling the mod. The debug executable's
larger stack accommodates the unoptimized generated dispatch code.

The untimed comparison enumerates 48 states (three HUD modes, overlay,
pause, level availability and cancellation) across 74 batch inputs. They
include missing data, counts from empty to overflow, and a duplicate or zero
at every used index. The two-argument verification mode uses the same probe
compiled into the host as its Rust reference. The timing mode uses the
exact-build Rust DLL. Both compare call order, checked arguments, HUD
mutations, event cancellation and returned flow. These cases currently
cover six host calls and three hooks. The combinations come from fixture
code. Generating equivalent fixtures for other signatures remains open.

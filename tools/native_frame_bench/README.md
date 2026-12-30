# In-world frame transport benchmark

This is an experimental client-only test for x64 Windows MSVC. Only load locally built, trusted DLLs.
The C listener uses the same `horizon_native_c_v1` envelope as the setup example. A package declares
one of the two hooks. The render example calls `ClientHost::hud_mode` before each world render and
cancels that frame on an incorrect checksum. It expects the HUD to be fully visible. It requires
no benchmark instrumentation to receive the callback. Use `experimental-native-c` for that feature
alone. The extra `native-frame-bench` game feature enables the test fixture, sampling and SDK loader
path and selects the system allocator for all routes.

## Build and run

Use a clean disposable checkout, PowerShell 7.4+, Python 3.11+, matching rustc and Cargo, the locked
dependency cache, and prepared local game resources in `../resources/26.4.1`. Use a fresh parent directory.
The game build and Rust fixture must come from the same revision and compiler. Keep the author package
outside the game build directory. None of the commands install the probe in a player's profile.

```powershell
$work = (Resolve-Path ..).Path
$env:RUSTFLAGS = '-Zthreads=2'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_PROFILE_RELEASE_INCREMENTAL = 'false'
$env:CARGO_PROFILE_RELEASE_LTO = 'off'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '3'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
$env:CARGO_TARGET_DIR = "$work\frame-author"
cargo build --release --locked --offline -p horizon-mod-native-c --example frame_probe --example stage -v
if ($LASTEXITCODE) { throw 'author build failed' }
$examples = "$work\frame-author\release\examples"
& "$examples\stage.exe" "$examples\frame_probe.dll" "$work\frame-package" --render-frame
if ($LASTEXITCODE) { throw 'staging failed' }
cargo test --release --locked --offline -p horizon-mod-native-c --lib

$env:CARGO_TARGET_DIR = "$PWD\target"
$env:CARGO_BUILD_JOBS = '2'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '1'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '32'
$cfg = @()
foreach ($crate in 'horizon-client','horizon-client-lib','horizon-client-render') {
    $cfg += @('--config',"profile.release.package.$crate.opt-level=0")
    $cfg += @('--config',"profile.release.package.$crate.codegen-units=128")
}
$out = "$work\flight-run"
New-Item -ItemType Directory "$out\logs","$out\frame-exe" | Out-Null
git rev-parse HEAD > "$out\frame-exe\revision.txt"
cargo build --release --locked --offline -p horizon-game --no-default-features --features native-frame-bench @cfg --message-format=json-render-diagnostics > "$out\logs\frame-events.jsonl" 2> "$out\logs\frame-game.log"
if ($LASTEXITCODE) { throw 'client build failed' }
Copy-Item target\release\horizon-client.exe "$out\frame-exe"
python -S -B tools/native_frame_bench/build_rust.py $out
if ($LASTEXITCODE) { throw 'Rust fixture build failed' }

# Run once to create a local snapshot. A previous unmodded compatible client can also make the seed.
python -S -B tools/native_frame_bench/run.py .. --seed-with "$out\frame-exe\horizon-client.exe"
if ($LASTEXITCODE) { throw 'seed failed' }
python -S -B -u tools/native_frame_bench/run.py ..
if ($LASTEXITCODE) { throw 'series failed' }
python -S -B tools/native_frame_bench/analyze.py ..\series
```

The source revision embedded in the client is read by the normal build script. Never override it.
`build_rust.py` takes the actual resolved mod API library from Cargo's JSON stream and produces a
matching `dylib`, runtime, content declaration and integrity record for the existing native loader.
The WASM listener uses a local WAT fixture with Horizon's generated proxy, named import and Wasmtime.
The Rust and C fixtures include one Rust loop. The WASM guest implements the same counted loop,
ordinal sum and frame decision in WebAssembly.

## Read the data

The controller launches a fresh client from each copy of the same world and options, moving only the
derived game cache between processes. It uses a private local control socket and requests five identical
four-second camera flights in each client. The first two warm the world. The remaining three must have
a live renderer, matching endpoint, one hook per recorded frame, one or 4,096 actual reads per hook,
the expected sum and zero cancellations. Each configuration runs twice, in reverse order on the second
pass. To repeat with the same snapshot, pass `--series series2` to `run.py` and analyze that directory.

Each `flight-N.json` includes frame intervals in `frame_ms`. The `native_frame` object carries active
integrated-server `ticks_ns` and `hooks` rows of elapsed nanoseconds, actual read count, ordinal-plus-one
sum and cancellation bit. Ignore the older smoothed `tick_ms` field for this comparison.
`analyze.py` verifies common inputs and recomputes `flights.csv`, `sessions.csv` and `summary.csv`
from the raw arrays. FPS is frames divided by elapsed frame seconds, percentiles use nearest rank and
MSPT is the arithmetic mean of individual active ticks. When sharing samples, omit control endpoints,
user profiles, resources, world saves and caches.


## Owned entity batches and the unmodded control

The additional scenario uses a separate package. `entity_probe` owns a bounded result array and
retains the network IDs across queries. Each frame it ensures exactly 32 distinct nonzero IDs occupy
the survey region. Missing or duplicated residents cancel that frame and invalidate a measured lap.
Use this example in the supplied test scene only. The normal frame example remains available.

`HORIZON_ENTITY_BATCH=1` queries eight separate three-block columns. `HORIZON_ENTITY_BATCH=8` merges the same volume into
one 24-block query. Both check the same eight groups of four stationary cows. For this legacy study the host performs
`level("minecraft:overworld")` once, then `LevelRef::entities_in` per box. The C transport caches
the resolved level for this callback. Its single contracted projection includes both underlying
vocabulary declarations. The table adds a synchronous query function. The caller supplies the output buffer
and its capacity in rows. The host never exports a Rust vector or retains a guest pointer.

Follow the environment and release settings above in a fresh workspace with the same resources.
Set `CARGO_TARGET_DIR` to `"$work\entity-author"` for the author step. Replace the author build and
staging commands with the following.

```powershell
cargo build --release --locked --offline -p horizon-mod-native-c --example entity_probe --example stage -v
if ($LASTEXITCODE) { throw 'author build failed' }
$examples = "$work\entity-author\release\examples"
& "$examples\stage.exe" "$examples\entity_probe.dll" "$work\entity-package" --entities
if ($LASTEXITCODE) { throw 'staging failed' }
cargo test --release --locked --offline -p horizon-mod-native-c --lib
```

For the client step set `$out = "$work\entity-final"` in place of `flight-run`. Use the same client
command, save the events and revision and run `build_rust.py` as above. The scripts below use the
resulting executable without any listener to prepare the saves. A previously prepared `frame-seed`
can be reused by skipping the first command.

```powershell
$exe = "$out\frame-exe\horizon-client.exe"
python -S -B tools/native_frame_bench/run.py .. --seed-with $exe
python -S -B tools/native_frame_bench/entities.py .. --populate $exe
python -S -B -u tools/native_frame_bench/entities.py .. --pilot --series entity-pilot
if ($LASTEXITCODE) { throw 'check the pilot logs' }
python -S -B -u tools/native_frame_bench/entities.py ..
if ($LASTEXITCODE) { throw 'check the session logs' }
python -S -B tools/native_frame_bench/analyze_entities.py ..\entity-series
cargo test --release --locked --offline -p horizon-mod-host --lib --no-default-features --features native-frame-bench,horizon-client/native-frame-bench @cfg
$env:RUSTC_BOOTSTRAP = '1'
python -S -B tools/native_c_schema.py
```

The controller records a server roster after each lap, outside the timed interval. IDs can be
reassigned when reopening a save. The same 32 coordinates and species are required in every client,
including the no-mod control. Each measured callback must agree with the server on count, ID sum and
sum of squared IDs. Raw `native_frame.queries` rows contain query count, handle count, the two sums,
successful allocation requests and requested bytes. `client_alloc` counts requests and bytes on the
client thread for the entire flight, including the instrumented hook. The no-mod client skips hook dispatch entirely. Its hook times
are blank. Do not add the hook counters to the whole-flight values.

The opt-in system allocator wrapper counts successful Rust alloc, alloc_zeroed and realloc requests.
A resize contributes one request and the full new size. Figures exclude other threads, driver allocations,
guest-private heaps and Wasm linear-memory operations. The guests use bounded scratch storage. The engine
owns and drops its returned vectors on the legacy C and Wasm paths. The pinned native guest consumes the owned Vec
directly. None of these counters measures live memory or memory leaks.

## Reusable entity batches

The experimental C transport now answers the existing caller-owned query via the generated
`ClientHost::client_entity_batch` method. Callers receive the full hit count and up to 64 ordered
IDs. They belong to the supplied level epoch. Slots beyond the count are zero. A larger count signals
overflow. The C entry returns `TOO_MANY` before writing any rows if the caller lacks capacity.
Use `LevelRef::entities_in` to obtain an arbitrary-length list. Other native packages still require a
matching build. The original C entity package can be reused as-is.

The host takes a thread-local ID vector for a query, copies the bounded result, clears the vector
and returns it to the same thread. Nested calls get independent storage. Capacity above 4,096 IDs
is released. Short item and TNT lists use the direct walk. A live mob in this client level with
a tracking record can be checked locally. Other candidates still use the general handle lookup.
Initial growth, larger populations, index maintenance or grid candidates can allocate. No result
references the scratch vector. The WASM fixture looks up the current client level and exchanges
tuple bounds and inline IDs using generated imports and fixed guest memory. The native routes
look up the overworld by name once. Both lookups must identify the same level in this scene.

Use the entity setup above with `$out = "$work\reuse-final"` and `$env:CARGO_BUILD_JOBS = '1'`.
Keep the saved herd and staged C package from the earlier study when available. For a new save,
run the seed and populate commands once. Always build the Rust comparator from this client's events.
Use a Windows machine on AC power with battery saver off. Run the series serially without concurrent
builds. The script leaves system settings unchanged. Use an unused folder name for each series.

```powershell
python -S -B tools/native_frame_bench/test_reuse.py -v
rustc --edition=2024 --test crates/horizon-client/src/game/modding/native_entity_refs/batch.rs -o ..\reuse-batch-test.exe
if ($LASTEXITCODE) { throw 'batch test build failed' }
..\reuse-batch-test.exe
python -S -B -u tools/native_frame_bench/reuse.py .. --pilot --series reuse-pilot
if ($LASTEXITCODE) { throw 'check the pilot logs' }
python -S -B -u tools/native_frame_bench/reuse.py .. --series reuse-series
if ($LASTEXITCODE) { throw 'check the session logs' }
python -S -B tools/native_frame_bench/analyze_reuse.py ..\reuse-series
```

The pilot is separate. The measured order is unmodded, Rust legacy, Rust reuse, C reuse, C legacy,
WASM legacy, WASM reuse, unmodded, then the six modded launches in reverse and a final unmodded
launch. The bench feature recognizes the presence of `HORIZON_ENTITY_LEGACY` for positive controls.
Each modded frame checks all 32 IDs after one merged query. Each process gets two warmups and three
measured flights. The controller records system-wide CPU counters, available memory and counts of rustc and linker processes before and after
each flight, outside the timed intervals. The CPU metric includes the game and other processes.

The three columns of `native_frame.batch_meter` are completed bounded queries, successful host allocation
requests inside them and requested bytes. This narrower scope includes scratch acquisition, traversal,
projection and release. Level lookup, validation before acquisition and guest marshaling fall within the
outer hook. Legacy cases never enter the bounded method, so their inner counters are inactive. Compare
whole-hook counts across modes and inspect `frames_with_hook_allocs` for rare requests. The no-mod control
uses the same instrumented client without any test listener. No client-wide allocation claim follows
from a zero in a nested scope.

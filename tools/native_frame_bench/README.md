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

## Release profile and compact C results

For proximity queries that retain only IDs, `overworld_entity_ids` can use a packed ID result. The
required row table stays 56 bytes. A host with the optional 80-byte table also advertises an ID
call fingerprint and a checked function pointer. A matching ID with a bad signature or null pointer
is refused. Older row hosts and unrelated extensions use the original query. Older guests ignore
the suffix. Use `overworld_entities_in` for epoch-tagged rows across world transitions. The ID-only
reply has no epoch. Its count and ownership rules are the same, with at most 64 IDs in guest storage.
The compact write copies the initialized prefix only.

Use a fresh work directory with the same resources, isolated game homes and herd from the preceding
study. This series uses the workspace `release` profile, including ThinLTO and its package overrides.
Start in a fresh PowerShell session with no `CARGO_PROFILE_RELEASE_*` overrides. Run the game and
author build steps at both source revisions. The pre-extension revision is `d78afe7a92d680af5d61c1d19025bd83f202b476`.
Build its `entity_probe` and stage it as `../full-rows`. Its optional compatibility client goes in
`../full-prep`. Use the current benchmark scripts for both Rust comparison builds. The updated
revision uses `../full-ids` and `../full-game`. The evidence bundle retains the build commits.
Keep `../entity-package` from the earlier experiment for the original-binary check.

```powershell
$work = (Resolve-Path ..).Path
$env:RUSTFLAGS = '-Zthreads=2'
$env:RUSTC_BOOTSTRAP = '1'
$env:CARGO_TARGET_DIR = "$work\full-author"
cargo build --release -j 1 --locked --offline -p horizon-mod-native-c --example entity_probe --example stage
if ($LASTEXITCODE) { throw 'author build failed' }
$examples = "$work\full-author\release\examples"
& "$examples\stage.exe" "$examples\entity_probe.dll" "$work\full-ids" --entities
if ($LASTEXITCODE) { throw 'staging failed' }
$env:CARGO_TARGET_DIR = "$work\full-target"
$out = "$work\full-game"
New-Item -ItemType Directory "$out\logs","$out\frame-exe" | Out-Null
git rev-parse HEAD > "$out\frame-exe\revision.txt"
cargo build --release -j 2 --locked --offline -p horizon-game --no-default-features --features native-frame-bench --bin horizon-client --timings -v --message-format=json-render-diagnostics > "$out\logs\frame-events.jsonl" 2> "$out\logs\frame-game.log"
if ($LASTEXITCODE) { throw 'client build failed' }
Copy-Item "$env:CARGO_TARGET_DIR\release\horizon-client.exe" "$out\frame-exe"
python -S -B tools/native_frame_bench/build_rust.py $out --release
if ($LASTEXITCODE) { throw 'Rust fixture failed' }
rustc --edition=2024 -C opt-level=3 -C lto=thin -C codegen-units=1 tools/native_frame_bench/transfer.rs -o ..\full-transfer.exe
if ($LASTEXITCODE) { throw 'transfer build failed' }
..\full-transfer.exe > ..\full-transfer.csv
python -S -B tools/native_frame_bench/test_release.py
python -S -B -u tools/native_frame_bench/release.py .. --pilot
if ($LASTEXITCODE) { throw 'pilot failed' }
python -S -B tools/native_frame_bench/analyze_release.py ..\full-pilot --pilot
if ($LASTEXITCODE) { throw 'diagnostics failed' }
python -S -B -u tools/native_frame_bench/release.py ..
if ($LASTEXITCODE) { throw 'release series failed' }
python -S -B tools/native_frame_bench/analyze_release.py ..\full-series
```

The full-release Rust fixture requests `-Zdylib-lto` with ThinLTO and a statically linked standard
library. Keep the same instrumented client in all timed launches. The fixture must pass Horizon's
normal identity checks. `transfer.rs` isolates reply handling over 32 IDs, without traversing the
world or loading DLLs. Diagnostic launches turn on `HORIZON_C_PROFILE` only for C and report
2,048 successful 32-ID callbacks in nanoseconds. The four recorded intervals cover listener entry
through level lookup, the live client query, output transfer, and the return through the guest and
listener. The first and last intervals include guest work, validation and timers. Clock granularity
can dominate sub-microsecond values. The profile window can include startup and warmup frames.

The primary series disables those timers and rotates Rust, original C rows, compact C and WASM
through all four positions in four balanced blocks. `HORIZON_ENTITY_ROWS` forces the old table in the
benchmark build. The original C control also uses its own pre-change release DLL. Baseline launches
bracket each half. All sessions replay the same single-box query scenario. Use `--series` with
a fresh name to repeat a study and pass that path to the analyzer.


### Paired C query diagnostic

Run after the primary benchmark. This optional DLL performs a reference read to resolve the level,
then two timed reads on the same frame in alternating order. It requires exact ordered agreement
between both sets of IDs and the reference. Each read copies the result into an owned 32-ID array.
It records the first 4,096 valid pairs per process. The clock excludes the duplicate check and logging.
This comparison deliberately uses warm level lookup and three actual queries per frame. Keep it out
of the FPS series. A positive saved time means that the ID result took less time than the row result.

```powershell
$env:CARGO_TARGET_DIR = "$work\full-author"
cargo build --release --locked --offline -j 1 -p horizon-mod-native-c --example entity_pair --example stage
if ($LASTEXITCODE) { throw 'diagnostic build failed' }
& "$examples\stage.exe" "$examples\entity_pair.dll" "$work\full-pair" --entities
if ($LASTEXITCODE) { throw 'diagnostic staging failed' }
python -S -B -u tools/native_frame_bench/pairs.py .. --run
```

`release.py` checks the explicit camera command, world hash, graphics, power and post-warmup endpoint.
The position sampled at login is logged for context. It can change during the first tick before the
controller resets the camera. A timed launch must still finish warmup and all three measured flights at
the fixed endpoint.


### Randomized follow-up

Use the full-release artifacts and populated world above. Run the series alone, on AC power.
The client, Rust dylib, original C guest and updated C guest can be reused unchanged. To reproduce
the recorded binaries, use the same revision and compiler as in the full-release evidence.

```powershell
python -S -B -m unittest discover -s tools/native_frame_bench
if ($LASTEXITCODE) { throw 'controller tests failed' }
python -S -B -u tools/native_frame_bench/randomized.py ..
if ($LASTEXITCODE) { throw 'randomized runs failed' }
python -S -B tools/native_frame_bench/analyze_randomized.py ..\rnd-series --previous ..\full-series
```

Omit `--previous` if the older series is unavailable. It adds `previous.csv` from the raw shorter
flights after checking that the world, renderer and binaries match. Use `--series` with a fresh
directory name to repeat, or `--resume` to continue after a complete launch with the same plan.
The runner refuses to overwrite an incomplete launch. Keep the failed folder for diagnosis.

Before timing, `plan.json` records a fixed seed, two independently randomized Williams squares,
flight commands and the primary comparison. Each of 12 blocks includes all six configurations
once. In each square, every case occupies each position once and immediately precedes every
other case once within blocks. `rows` uses the pre-change C DLL. `fallback` uses the updated DLL
with the suffix withheld. `ids` uses that same DLL with packed results. All modded configurations
issue one reusable batch per frame. Two four-second warmups precede two eight-second timed flights.

The analyzer verifies schedule, binary digests across launches, renderer, workload and telemetry,
then writes `flights.csv` and `sessions.csv`. Each process pools both measured flights. Frame and
hook percentiles use nearest rank and MSPT uses integrated-server work time. `summary.csv` reports
means and two-sided 95% Student t intervals across 12 process values, plus pooled FPS and counts.
In `comparisons.csv`, `fps_pct` is 100 times the geometric mean of the within-block FPS ratios
minus 100. Its interval uses the 11-degree-of-freedom t critical value on log ratios before
back-transformation. Other columns are arithmetic differences of matched process metrics, in
their original units. The `_lo` and `_hi` columns are pointwise bounds. All comparisons except
`ids` versus `rows` FPS are exploratory. Neither frames nor individual flights count as replicates.

`hook_us` is mean elapsed callback time per frame, zero without a listener. `outside_us` subtracts
this mean from mean frame time. Reported CPU time excludes the renderer's recorded waits. The
render phase covers encoder work, and preparation includes the listener. CPU and phase recording
have slightly different endpoints. GPU timestamps overlap CPU work. Do not sum the GPU time,
phase times and hook time or interpret residuals as isolated causal effects.


`sensitivity.csv` checks dependence on individual blocks using the range of estimates after
omitting each block in turn, the two balanced halves, the median log ratio, and a percentile
bootstrap of 20,000 draws of 12 complete blocks with replacement (seed 20261231). These checks
are exploratory. They do not change the prespecified estimate or exclude data from it.

The equal-duration diagnostic compares frame counts over the identical requested durations.
A flight's wall clock includes time without a presented interval. The controller verifies the
request span and reports it separately from the sum of recorded frame durations used for FPS.

## Generated ABI: matched full-game benchmark (Windows x64)

This is a different study from the hand-written C experiments above. It uses **one** unmodified
release-profile instrumented game executable for unmodded Horizon, the matching pinned Rust
library, the generated native ABI DLL, and the existing generated-proxy Wasm/WAT listener. The
pinned and ABI guests compile the same [`abi_workload.rs`](abi_workload.rs): resolve the active
client level, perform one bounded 32-ID query for the fixed herd and reject an absent level,
incorrect count, zero or duplicate ID. The bounded Wasm survey performs the same work, including
checking prior IDs. A standalone test loads the real generated guest and checks its results and
call arguments against the direct Rust workload; it is not a substitute for a real game run.

Use a clean disposable checkout of the **same revision** for game and both Rust fixtures, x64
MSVC Rust/Cargo, PowerShell 7.4+, Python 3.11+ and the official, privately prepared game resources
(see [native client preparation](../../docs/native-client.md#run-from-a-checkout)). Give an empty
work folder on a drive with ample build space its own `resources/26.4.1` directory containing those
resources. Never reuse normal player profiles or copy resources into Git. Start from a fresh
PowerShell, no `CARGO_PROFILE_RELEASE_*` overrides, and avoid concurrent builds during sampling.

```powershell
# Set this to your fresh, private benchmark work directory first.
$work = (Resolve-Path 'C:\horizon-abi-bench').Path
$env:RUSTC_BOOTSTRAP = '1'
$env:RUSTFLAGS = '-Zthreads=2'
$env:CARGO_INCREMENTAL = '0'
if (Get-ChildItem Env:CARGO_PROFILE_RELEASE_* -ErrorAction SilentlyContinue) {
    throw 'Use the workspace release profile without overrides'
}
if (!(Test-Path "$work\resources\26.4.1")) { throw 'Prepare your private resources first' }

# Build and stage the same-revision guest, recording source and binary hashes.
python -S -B tools/native_frame_bench/build_abi.py $work
if ($LASTEXITCODE) { throw 'ABI guest build or staging failed' }

# Build the game as released, not the reduced-opt-level development fixture.
$env:CARGO_TARGET_DIR = "$work\full-target"
$out = "$work\full-game"
New-Item -ItemType Directory "$out\logs","$out\frame-exe" | Out-Null
git rev-parse HEAD | Set-Content -Encoding ascii "$out\frame-exe\revision.txt"
cargo build --release --locked -j 2 -p horizon-game --no-default-features --features native-frame-bench,generated-native --bin horizon-client --message-format=json-render-diagnostics > "$out\logs\frame-events.jsonl" 2> "$out\logs\frame-game.log"
if ($LASTEXITCODE) { throw 'game build failed' }
Copy-Item "$env:CARGO_TARGET_DIR\release\horizon-client.exe" "$out\frame-exe"
python -S -B tools/native_frame_bench/build_rust.py $out --release --abi-workload
if ($LASTEXITCODE) { throw 'matching Rust comparator failed' }

python -S -B -m unittest discover -s tools/native_frame_bench
if ($LASTEXITCODE) { throw 'benchmark controller tests failed' }
# This single command prepares the seed/herd (the first time), validates all
# four routes, runs one randomized balanced square and writes the report.
python -S -B -u tools/native_frame_bench/full_game.py $work --short --series abi-short
if ($LASTEXITCODE) { throw 'check the short trial logs; do not collect measurements yet' }
# Only after a successful short trial, on AC power and with the machine idle:
python -S -B -u tools/native_frame_bench/full_game.py $work --series abi-series
if ($LASTEXITCODE) { throw 'check the logs; do not interpret an incomplete series' }
# A new invocation can re-audit the saved raw samples without launching games.
python -S -B tools/native_frame_bench/full_game.py $work --series abi-series --analyze
```

### Measure on a computer without Rust

The workflow [native ABI timing programs](../../.github/workflows/native-abi-timing.yml) does all
of the building above on GitHub, together with the programs for [single
calls](../../crates/horizon-mod-native-bridge/README.md#reproduce-the-comparison), and
uploads one folder, `native-abi-timing`. It has no Minecraft files. Start it by hand, then on the
computer that measures, with Python 3.11+ and its own prepared resources:

```powershell
gh run download <run> -R kwent1/horizon-native-abi -n native-abi-timing -D C:\hz-timing
cd C:\hz-timing
.\run.ps1 check
.\run.ps1 calls
.\run.ps1 short -Resources C:\path\to\resources\26.4.1
.\run.ps1 full
```

Every step first checks each file against the list made by the build, the records of the
fixtures, and that all parts are of one revision. `calls` runs `shapes` three times, `compare startup` and
the paired comparison. `short` and `full` are the two series described here, in `work\abi-short` and
`work\abi-series`; `full` needs a short trial of the same files that passed. Both stop at once on battery,
beside a compiler or with less than 5 GB of free memory, and keep the computer from sleeping. `results` gets the tables and the raw samples without worlds and logs.

The short run uses four independent complete blocks (16 measured processes, after four validation
launches), two four-second warmups and one two-second timed flight per process; its comparisons
are diagnostic, never a parity or speedup conclusion. The full run uses three randomized Williams
squares (12 blocks, 48 measured processes), each with all four routes once, two four-second warmups
and two eight-second timed flights. All launches restore the same seed-314159 save, fixed noon,
clear weather, no natural spawning, 32 stationary cows, graphics and exact camera path. Every
launch's world/options hash, image and build-record hashes (both native fixtures),
source/revision identity, initial position, route logs, actual renderer, roster and completed
query/cancellation/allocator counters are checked. The runner validates one independent four-second
flight on each route **before** starting the timed study. It rejects missing flights, concurrent
Rust/compiler processes at sampled boundaries, battery saver, loss of AC power, unequal inputs,
changed artifacts or invalid output. Control commands have a bounded total deadline, including
authentication, so a hanging game cannot stall the series indefinitely. Failed launches are kept for diagnosis; start a fresh series
name after resolving a failure, not a selective replacement of unfavorable measurements.

`plan.json` fixes order, durations, artifact hashes and the practical margin before any measured
run. `flights.csv` and `sessions.csv` derive from the raw `flight-N.json` traces, `summary.csv`
contains process-level estimates, and `comparisons.csv` reports arithmetic within-block paired
differences (and geometric ratios for FPS, p95/p99 frame times and MSPT) with pointwise two-sided
95% Student t intervals. `report.json` contains the complete summary, paired comparisons, scene hash,
renderer and verdict. The prespecified noninferiority rule requires the ABI vs pinned Rust FPS-ratio
confidence lower bound to be at least -5% and the p95/p99 frame-time and MSPT ratio upper bounds to
be at most +5%. A material FPS gain additionally requires the FPS lower bound to exceed +5%.
If the result is inconclusive, retain the opt-in default. Neither frames nor separate flights
within one process are independent replicates. Report the measured workload and uncertainty; one
scene does not establish superiority for all mods or hardware.

Allocation counters measure the host's instrumented client thread (per hook, bounded query and
whole flight), including Rust alloc/realloc requests and bytes, **not** DLL-private allocators,
Wasmtime guest linear memory, driver allocations, memory retention or leaks. The shared guest
workload itself uses a bounded inline array; it does not make a separate dynamic allocation.
Keep the raw local study for reproducibility, but never share game saves, resources, control socket
credentials, private mod source/binaries or unreviewed logs containing personal paths. Only share
reviewed flight/session telemetry and sanitized route evidence and reports.

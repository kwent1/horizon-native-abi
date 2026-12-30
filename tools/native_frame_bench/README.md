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

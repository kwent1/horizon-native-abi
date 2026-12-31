# Existing column-read batch crossing diagnostic

`ClientViewClientHost::client_surface_heights` already accepts up to 65,536
columns, with one result per column in input order. This diagnostic compares N
singleton calls to one N-column call, at N = 1, 8, 32 and 64. It adds no method,
changes no encoding, and leaves all ABI checks enabled.

Both an exact-SDK Rust dylib and a generated-ABI guest use the same mod source
and same ordered input with missing and repeated columns. The deterministic
host models a retained-column lookup. It validates every argument and counts
actual host invocations, encoded ABI crossings (zero for Rust), and successful
allocation/reallocation requests separately in the host and loaded image. The
mod checks a literal expected result. A deliberately corrupted first reply must
be detected by all 16 route/width combinations before the measurements begin.

This is a **standalone transport diagnostic**: it includes the hook, request and
reply codec where applicable, fixture lookup, and output validation. It does
not include real terrain reads, game simulation, rendering, mod loading,
startup, or FPS. Both Rust and ABI benefit from batch calls; avoiding N−1 ABI
crossings is not evidence that ABI is faster than equally batched native Rust.

## Reproduce (PowerShell 7, matching Rust toolchain)

Run these from a trusted checkout at one pinned revision. Use a fresh target
and retain the two SHA-256 hashes, control receipt, Cargo event stream and raw
CSV. Keep the computer otherwise idle. Coordinate with the full-game study;
do not run this or compile while that study is sampling.

```powershell
$env:CARGO_TARGET_DIR = "$PWD\target\batch-crossing"
$env:CARGO_BUILD_JOBS = "1"
$env:RUSTFLAGS = "-Zthreads=1"
cargo build --release --locked -p horizon-mod-native-bridge --features guest --example batch_crossing_probe
cargo build --release --locked -p horizon-mod-native-bridge --features host --example batch_crossing --message-format=json-render-diagnostics > batch-crossing-events.jsonl
$bin = "$env:CARGO_TARGET_DIR\release\examples"
python -S -B tools/native_frame_bench/batch_crossing.py build-pinned batch-crossing-events.jsonl "$bin\exact-batch.dll"
$guest = "$bin\batch_crossing_probe.dll"
$pinned = "$bin\exact-batch.dll"
& "$bin\batch_crossing.exe" $guest (Get-FileHash $guest).Hash $pinned (Get-FileHash $pinned).Hash > batch-crossing.csv
python -S -B tools/native_frame_bench/batch_crossing.py analyze batch-crossing.csv
```

On Linux/macOS use `.so`/`.dylib` and `libbatch_crossing_probe` for the guest,
`sha256sum`/`shasum -a 256` to get digests, and `batch_crossing` without `.exe`.
The exact Rust factory and selector are for this comparison only, not the
production loader. Only load trusted local fixture libraries.

For a low-resource correctness smoke, use debug Cargo builds (omit
`--release`), `build-pinned --smoke`, and `batch_crossing ... --smoke`.
The analyzer validates the smoke's 64 CSV rows and refuses to report speedups.
Debug host builds and debug-assertion probe images refuse timing mode. The fixture uses 16 positive and 16
corrupted-answer checks in both modes. On Linux a larger stack may be necessary
for unoptimized generated dispatch (`ulimit -s 65536` before running); on
Windows see the bridge's debug stack flags in its README.

The release experiment warms each route, then runs 32 paired blocks per width.
Each block executes all four routes with equal column work. A deterministic
shuffle is followed by its reversal to balance positions, rather than running
all the scalar samples first. The audit rejects missing, duplicate or reordered
rows, unequal work, nonpositive/nonfinite durations, incorrect crossings, and
negative allocation counts. Per-route p50/p95 are of whole block means, not
individual calls. Paired deltas and log speedups use a 95% percentile bootstrap
that resamples the complete adjacent order-reversed block pairs. The ABI vs
Rust comparisons always use like workload modes; batching comparisons are
reported within each backend. No pass/fail speed threshold is fitted or
inferred from the smoke.

Tests: `python -S -B tools/native_frame_bench/test_batch_crossing.py -v`.
The actual loaded-image corruption check is in the Rust executable. For CI, the
smoke is optional independent tooling; it does not replace the full-game
benchmark or the API-shape/older-module differential tests.

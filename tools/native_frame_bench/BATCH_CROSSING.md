# Existing column-read batch crossing diagnostic

`ClientViewClientHost::client_surface_heights` already accepts up to 65,536
columns, with one result per column in input order. This diagnostic compares N
singleton calls to one N-column call, at N = 1, 8, 32 and 64. It adds no method,
changes no encoding, and leaves all ABI checks enabled.

Both an exact-SDK Rust dylib and a generated-ABI guest use the same mod source
and same ordered input with missing and repeated columns. The deterministic
host models a retained-column lookup. It validates every argument and counts
actual host invocations, corresponding encoded call crossings (one per
successful generated host invocation, zero for Rust), and successful
allocation/reallocation requests separately in the host and loaded image. The
mod checks a literal expected result. A deliberately corrupted first reply must
be detected by all 16 route/width combinations before the measurements begin.

This is a **standalone transport diagnostic**: it includes the hook, request and
reply codec where applicable, fixture lookup, and output validation. It does
not include real terrain reads, game simulation, rendering, mod loading,
startup, or FPS. Both Rust and ABI benefit from batch calls; avoiding N−1 ABI
crossings is not evidence that ABI is faster than equally batched native Rust.

## Reproduce (PowerShell 7, matching Rust toolchain)

Run these from a clean trusted checkout at one pinned revision, using the
matching default Rust toolchain without custom compiler or profile overrides.
The fresh study directory holds the target, both Cargo event streams, exact
Rust-control receipt, combined artifact/revision/target receipt, and verified
raw CSV. Keep it private (event streams contain local paths). Keep the
computer otherwise idle. Coordinate with the full-game study;
do not run this or compile while that study is sampling.

```powershell
$study = "$PWD\target\batch-crossing-study"
python -S -B tools/native_frame_bench/batch_crossing.py prepare $study
python -S -B tools/native_frame_bench/batch_crossing.py run $study
python -S -B tools/native_frame_bench/batch_crossing.py analyze $study
```

On Linux/macOS use the same Python commands with a native path. `prepare`
builds both images at the compiler's native target, then compiles the control
against the host build's actual SDK artifact. `run` revalidates the receipt,
revision/toolchain, Cargo target/profile and artifact hashes before loading
either image, then audits the complete output before sealing its digest.
`analyze` refuses raw data without a matching verified run. Do not invoke the
internal Rust executable directly with arbitrary libraries or freshly computed
hashes: a mismatched Rust trait-object ABI can be unsafe. These local receipts
prevent accidental artifact mix-ups; they are not signatures or a sandbox.
Use only trusted local builds. Start another trial in a new study directory.

For a low-resource correctness smoke, use a new study directory and pass
`--smoke` to `prepare`; `run` selects the smoke mode from its receipt.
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

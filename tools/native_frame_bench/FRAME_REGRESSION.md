# Same-runner whole-game frame regression

Compare two **source revisions**, not ABI vs Rust/Wasm, and not the Windows four-route FPS acceptance.
Both release-profile `generated-native` games run on one Apple Silicon Metal runner with the *same*
`.hmod`, packed once with the baseline SDK and packer, with an ad hoc signed native library. The only
source overlay is the reviewed, SHA-pinned `frame_witness.rs` into the baseline package example in a
third **guest-only** checkout. Neither measured game nor either preparer is built from modified
source. The guest observes real local-player positions on every client post-tick; all sixteen timed
processes must emit the same valid stopping witness of 5 complete sweeps / 15 ordered gates (2 / 6
for seed creation), in addition to matching the original setup/first-tick callbacks. No per-tick log,
frame flip or simulated fixture substitutes for this in the hosted trial. Each preparer imports the
same verified official inputs; the driver
rejects changes to the inputs, compiler pin, or canonical prepared-resource digest rather than silently
comparing different workloads. A candidate that cannot load the old package is invalid, not faster.
The controller measures actual frame intervals, validates its scenario and callbacks, and computes a
paired decision. There are 8 independent process pairs (alternating AB/BA), each process on a copy
of the same frozen-noon save. After 2 warmup laps it times 3 four-second flights. The primary result
per process is the median of its three mean **offscreen rendered-frame** intervals, not monitor
presentation FPS. All arms must render at the same verified physical size: 960×540 or 1920×1080,
depending on the Mac’s backing scale for the requested logical 960×540 view. A clear regression requires
**both** >10% and >0.5 ms slowdown in at least 7 of 8 pairs (one-sided sign test). Two to six pairs
over both margins are inconclusive. See the aggregate `decision`, not just the green/red job icon.

**After the workflow is registered on the fork's default branch:** a maintainer who reviewed both
revisions and is authorized to use the official game inputs can open Actions → **Native ABI whole-game
frame regression** → **Run workflow**. Select `main` (trusted controller); supply exact, distinct
40-character `base_sha` and `head_sha`. Base must be on the pinned fork `main` history and an ancestor of
head; head must be on `main` or a same-repository `astra/*` branch. No fork PRs, synthetic merge refs,
moving branch inputs, upstream source or release-artifact fallbacks. Do not dispatch while another
owner acceptance is consuming the Mac budget. Manual runs keep these full pin controls; there is **no** automatic PR, label or push trigger.

**Weekly on `main`:** the workflow is scheduled for Monday 04:17 UTC. It uses the
immutable main commit in the GitHub schedule event, not a newer tip that may arrive
while the runner queues. Capture the execution UTC time once; the before revision
is the newest commit on that main commit's first-parent chain committed at least
seven days earlier (committer timestamps, inclusive cutoff). No younger fallback or
synthetic merge commit is used. The exact checkout and main ancestry are checked.
If main itself is already at least seven days old, or the endpoint trees differ only
in files known not to affect the built game, the preflight skips. If no qualifying
baseline exists, or the pinned inputs, Rust toolchain, or probe manifest/availability
cannot be compared, it reports why and skips. Unknown potentially game-affecting
changes are measured conservatively. Invalid or incomplete Git history is an error,
not a successful skip. These checks run before Java/Rust setup or any release build;
a skip has **no performance verdict**. The approved weekly schedule starts only
after this workflow is merged onto main. It does not activate from a draft PR.

**Before merge:** `gh workflow run --ref <feature-branch>` cannot bootstrap an unregistered workflow
and the guard intentionally rejects non-main controls. For a separately authorized draft trial, use a
fresh disposable Apple Silicon Mac, a clean full clone of the fork with its remote-tracking branches,
the reviewed *driver* commit checked out by full SHA (including the controller), Python 3.12, Xcode
command-line tools, the exact Rust toolchain from `tools/ci/rust-version` and the Temurin JDK major from
`research-lock.json`. No signing keys, real launcher directories, credentials or saved game are needed.
The driver downloads only the approved, pinned public inputs; do not run it on another machine without
permission. With enough disk space and time for **two** clean game release builds, an independent guest-only build and two preparations:

```sh
# BASE_SHA, HEAD_SHA are the full commits reviewed for this run; use immutable values, not branch names.
set -eu
umask 077
work=$(mktemp -d)
main_sha=$(git rev-parse refs/remotes/origin/main)
python3.12 -B tools/native_frame_bench/frame_regression_ci.py pins \
  --base-sha "$BASE_SHA" --head-sha "$HEAD_SHA" --main-sha "$main_sha"
python3.12 -B tools/native_frame_bench/frame_regression_ci.py run \
  --base-sha "$BASE_SHA" --head-sha "$HEAD_SHA" --main-sha "$main_sha" \
  --scratch "$work" --report "$work/aggregate.json"
```

The workflow runs one comparison at a time, with a 340-minute hosted cap, a 330-minute driver budget and individual stage timeouts. Only one Cargo target tree is
kept at a time, no parallel builds compete with the game, and official files are staged only after
**both** programs are built. The public report includes only aggregate measurements and provenance, including hashes of the pinned input set
and equivalent prepared resources, exact witness source hash and verified sweep/gate counts. All game
data, raw traces/logs, worktrees and binaries are temporary;
there is no artifact or cache upload. Normal exits and handled cancellation clean scratch; a forcibly
killed local run may leave private scratch/worktree metadata. Destroy its disposable volume rather
than sharing it. The exact validated aggregate JSON is emitted to both the hosted job log and step
summary so it can be read through the Actions log API as well. Invalid or partial
controller evidence is withheld from both destinations; raw logs and private data
remain in scratch. A scheduled preflight skip prints only its fixed reason, the
selected immutable SHAs (if any), UTC selection time and an explicit no-verdict note.
Runner images,
Python patch and JDK patch may change between jobs; both arms within a job use the exact same tools.

Exit `0`: no clear regression, **or inconclusive**, as labeled in the report (never proof of a speedup).
Exit `1`: validated clear frame-time regression. Exit `2` or a failed setup: measurement/infra error,
**no performance verdict**; a fixed reason code may distinguish a scene/callback mismatch, invalid frame
intervals, renderer size, transport failure or timeout without exposing the private trace. Investigate
rather than treating a missing measurement as a pass or a measured slowdown.

The weekly and manual gates are not automatic pull-request checks. Leave existing
Mac smoke and other acceptance workflows untouched. A successful green measured
run may be either no clear regression or inconclusive; the aggregate must be read
to distinguish them. A clear regression alone is a performance failure (exit 1);
infra or validation errors are separately reported as no verdict (exit 2), never
as a measured slowdown. The authorized one-time trial established hosted feasibility
for two source revisions with no production-code delta; it did not show an optimization.
Wait for the outstanding owner acceptance before starting another measured manual run.

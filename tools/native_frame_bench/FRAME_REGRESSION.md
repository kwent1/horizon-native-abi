# Same-runner whole-game frame regression (opt in)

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
owner acceptance is consuming the Mac budget. This is a manual gate, **not** an automatic PR check.

**Temporary owner-approved hosted bootstrap (remove after the attempt):** the workflow
accepts only the first creation push of `astra/frame-regression-trial62` on
`kwent1/horizon-native-abi`, not updates, other branches, force pushes, deletions,
reruns, PRs, or forks. Its before/main is the reviewed
`044222c05e4ce91c23653e7528e6ed951228537c`; after is the distinct immutable
push-event commit. The driver verifies that exact trial branch tip, checkout,
ancestry and common inputs. Both release games are built from those commits
without changing game source; only this test harness differs, so this is
a no-production-change feasibility/noise trial, not evidence of an optimization.
Do not recreate the trial branch or rerun the hosted job. After the one attempt
has settled, restore the previously reviewed manual-only tree (remove the push
stanza, job guard and event-pins changes, along with this note and temporary tests)
with a normal fast-forward commit on the same branch. That push cannot allocate
another frame-comparison Mac runner. Leave manual main dispatch unchanged. Do
not merge the draft or publish the bootstrap when another owner acceptance is running.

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
than sharing it. Only the validated aggregate is printed to the hosted job summary. Runner images,
Python patch and JDK patch may change between jobs; both arms within a job use the exact same tools.

Exit `0`: no clear regression, **or inconclusive**, as labeled in the report (never proof of a speedup).
Exit `1`: validated clear frame-time regression. Exit `2` or a failed setup: measurement/infra error,
**no performance verdict**; a fixed reason code may distinguish a scene/callback mismatch, invalid frame
intervals, renderer size, transport failure or timeout without exposing the private trace. Investigate
rather than treating a missing measurement as a pass or a measured slowdown.

**Activation proposal, not implemented:** after an approved hosted trial and owner review of cost/noise,
opt in only same-repo `astra/*` PRs explicitly labeled for frame testing by a maintainer. Validate the
exact reviewed base and head with a trusted default-branch controller, deduplicate each SHA pair, and
exclude docs-only changes, forks, upstream, and routine syncs. Leave existing Mac smoke/acceptance
checks untouched. Manual/fake-fixture results alone do not close the automated regression checklist row.

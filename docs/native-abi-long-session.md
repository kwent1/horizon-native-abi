# Native ABI mod pack soak test

Use this **after** the four-route benchmark has been validated. The soak is a
compatibility and longevity diagnostic, not a controlled comparison of ABI
overhead. It opens a fresh creative world and keeps the client renderer and
integrated server ticking at spawn, with the supplied mod pack. A mod's
interactive/gameplay features still need their own scenarios. A successful
stationary soak does not prove all callbacks, all pack content, or leak freedom.

## Run on a test machine

Use Python 3.11 or newer, a Horizon client built with `generated-native` (see
[the ABI build guide](native-abi-package.md#run-a-package-without-the-launcher)),
and your own legally prepared resources. Keep the game, resources and the pack
outside Git. Nothing in the harness downloads these assets or recompiles a mod.

`--pack` is a directory containing ready-made `.hmod` files (sorted by
filename); alternatively repeat `--package` for the desired load order.
At least one must have an `[abi]` manifest. Ready-made WASM and content-only
packages can accompany it. The existing loader decides dependency order and
checks target, IDs, ABI revisions, signatures and hashes. The harness does not
load pinned/source `[native]` packages, mixins or arbitrary modpack archives.

**Trust only files you intend to execute.** Native code has all of your
account's OS privileges. The opt-in flag acknowledges that, not a sandbox.
The script copies the supplied files into a fresh test directory, starts
offscreen with isolated player/launcher/config/cache homes, no audio and no
self-update or account/session arguments, and never opens an existing save.

Run a short actual-game trial first. Example from the repository root in
PowerShell (choose your own private paths and a fresh output name):

```powershell
$game = "C:\private\abi-game\horizon-client.exe"
$resources = "C:\private\resources\26.4.1"
$pack = "C:\private\ready-made-pack"
python -S -B tools/native_abi_long_session.py --game $game --resources $resources --pack $pack --trust-native-code --out C:\private\abi-soak-short --duration-seconds 60 --sample-seconds 10
if ($LASTEXITCODE) { throw 'short soak failed: inspect the local report and private diagnostics' }
```

The short run must say `outcome: complete`, have several advancing tick/frame
and memory samples, admit every expected ID/version, observe the actual
`generated-native id=` loader line for each ABI package, and shut down cleanly.
The short run must also leave the original/staged package and client digests
unchanged. Do not count a process that started **without** the requested mods.
If a mod was refused or stopped after an error, the run fails even if the
game stays up.

Once the short trial and benchmark are good, run a longer session in a **new**
folder. For example, eight hours with 30-second samples:

```powershell
python -S -B tools/native_abi_long_session.py --game $game --resources $resources --pack $pack --trust-native-code --out C:\private\abi-soak-8h --duration-seconds 28800 --sample-seconds 30
```

Keep the machine plugged in, with battery saver off and no parallel builds
or other substantial work. The workload and inputs are isolated and fixed;
`--width`, `--height`, `--render-distance` and `--seed` can vary them across
cases. Use the same values in repeats. The controller does not change system
settings. On Linux/macOS use the corresponding game binary and private paths.

## Interpret the report

- `samples.csv` contains monotonic elapsed seconds, real process resident
  memory (RSS on Linux/macOS, working set on Windows), optional GPU reserved
  memory reported by the renderer, observed game frames/ticks,
  per-window frame count, FPS and p50/p95/p99 frame time, and admitted pack
  count. There is a baseline memory sample at world readiness and periodic
  samples after it. FPS uses the game's `stats reset` frame history, not a
  synthetic rate based on sleep; observed ticks/s are client game tick
  progression, **not** server MSPT. Sampling/diagnostics themselves have a
  small cost; this is a soak rather than the four-route performance study.
- `report.json` is updated as samples arrive. The final report gives first,
  last and peak **sampled** RSS, change, a descriptive least-squares slope in
  MiB/hour when at least three samples exist, weighted FPS (frames divided by
  summed frame seconds), minimum interval FPS and worst interval p99 frame
  time. Cached data, new entities, allocator retention and GPU memory can
  change during normal play, so a positive slope alone is not proof of a
  leak. The p99 is a worst *window* p99, not a session-wide frame percentile.
- Nonzero exit means the run did not complete: refusal/stop, lack of frame
  or tick progress, crash or premature exit, startup/control timeout,
  changed inputs, interrupted sampling or unsuccessful shutdown. Each TCP
  control command has one elapsed-time deadline including authentication and
  the complete reply, even if the game keeps sending partial bytes. The report
  records actual exit code, crash-report count, completed samples, and
  cleanup method. The supervisor requests a save/quit, then terminates or
  kills only its own launched process if necessary. A forcibly killed
  supervisor can leave an incomplete report and partial CSV; do not call it
  a pass.
- `private/` contains copied packages, identity digests, game saves, log and
  control endpoint, and local failure details. Keep all of it private,
  including any generated game files, account details or private mod
  identifiers. **Do not commit, cache publicly or upload it.** Only
  `report.json` and `samples.csv` are designed to omit paths, tokens, IDs,
  package digests, and source; still review before sharing.
- If a mod fails, run the same scenario against its pinned Rust build
  separately before attributing the problem to the ABI. Only record a
  compatibility fix as such when the reference passes and the ABI fails.

## Script validation (no game assets)

```sh
python -S -B tools/test_native_abi_long_session.py -v
```

The automated fixture is a real child process that speaks the documented local
control protocol and deliberately grows its resident memory. It verifies the
same supervisor, staging, parsing, output and cleanup path using actual OS
memory samples. Its mock renderer values only validate reporting; they are
**not** Horizon FPS. Failure cases include missing/refused mods, a stopped
module, corrupted staged bytes, a crash, clean early exit, stalled world,
startup/control timeout, a trickling control reply, malformed endpoint and
observation data, and shutdown timeout. The real game trial above and long
runs against existing packs remain separate evidence.

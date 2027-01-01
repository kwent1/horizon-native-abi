# One mod file in two game builds

Run on a Windows 11 x64 PC on 31 December 2026 with full games and a prepared creative world. Each mod was compiled once and never changed. Its SHA-256 was the same before and after every run.

Game B is game A plus one unrelated `ClientHost` method ([replay_change.py](../tools/native_frame_bench/replay_change.py)), which shifts the game's import numbers. GitHub built the games of the `main` round with `--profile fast --no-default-features --features generated-native-trace,native-frame-bench` and rustc 1.101.0 ([workflow](../.github/workflows/replay-builds.yml)). The trace prints each distinct callback with the host calls it made and the first bytes of each answer.

## The probe

[two_builds.py](../tools/native_frame_bench/two_builds.py) shows and hides the HUD and the debug overlay, flies a fixed path past 32 entities, and removes one of them. The probe cancels every frame in which the batch of 32 isn't right.

| | Before pull request 6 | `main` at `209450b8` |
| --- | --- | --- |
| Builds | earlier commits of this work | [run 52943803329][second] |
| Game A | `1064e2f1`, client `06d6c638…` | `6c0ca9dd`, client `d3a27746…` |
| Game B | `3109ddeb`, client `67a408dc…` | `ecc3bb16`, client `e42c26d2…` |
| `mod.dll` | `65d90585…` | `0e4fdb2c…` |
| `ClientHost::hud_mode`, A and B | 361 and 362 | 364 and 365 |
| `ClientHost::client_entity_batch`, A and B | 414 and 415 | 417 and 418 |
| `Host::level`, A and B | 32 and 32 | 33 and 33 |
| Distinct callbacks, equal in A and B | 9 of 9 | 9 of 9 |
| Frames with 32 entities, cancelled | A 0 of 3,707, B 0 of 3,637 | none in either game (the script's check) |
| Frames with one missing, cancelled | A 5,802 of 5,802, B 6,383 of 6,383 | all in both games (the script's check) |

The callbacks cover setup, HUD reads and writes, the tick, the level lookup, the 32-ID batch and cancellation.

## Packages the game must not run as they are

Both games gave the same answer in every case.

| Case | Before pull request 6 | `main` at `209450b8` |
| --- | --- | --- |
| Wrong digest | refused: `mod.dll SHA-256 mismatch` | the same |
| Another target | refused: `generated native version or target mismatch` | the same |
| A call with another signature | refused: `changed native signature: ClientHost::client_entity_batch` | not finished, see below |
| A call the game doesn't have | refused: `missing native call: ClientHost::future_marker` | not finished, see below |

Since pull request 9 a changed or missing call no longer refuses a mod. The game warns, and stops the mod when it makes the call. The run on `main` found that the warning never reached the log: the game attaches native mods before its log opens. The probe with the missing call, which it never makes, played the whole scene in game A without a fault, and the script then stopped on the absent warning. The warning now comes from `Module::initialize`, which runs after the log opens. **These two cases still have to be repeated on a build with that fix.**

## Rustmotes

[Rustmotes](https://github.com/kwent1/rustmotes) 0.1.3 at `76de8260`, a real mod, was compiled from its unchanged source with an `[abi]` manifest and packed as one `.hmod`. [rustmotes_builds.py](../tools/native_frame_bench/rustmotes_builds.py) runs its command, opens its emote wheel, plays an emote and closes it.

| File | Games | Imports used, shifted by one in B | Result |
| --- | --- | ---: | --- |
| `ea0f04f7…` | before pull request 6, [run 52906645340][zero]: `1b1e0d5a`, `343e064e` | 38 | same answers, no error in the log |
| `5908548b…` | pull request 6, [run 52911793483][first]: `abc0bda9`, `95b4b6ee` | 36, misnamed by the trace of that build | same |
| `2ee28603…` | `main`: `6c0ca9dd`, `ecc3bb16` | 38 | same |
| `5908548b…`, the older file | `main`: `6c0ca9dd`, `ecc3bb16` | 38 | same |

The last row is a mod file from before pull requests 8 and 9 in games built after them.

## Repeat it

Start the workflow "replay builds" on GitHub and download its artifacts. `ROOT` holds `resources/` and the seed world `herd/game`, as in the [harness instructions](../tools/native_frame_bench/README.md).

```powershell
python tools/native_frame_bench/two_builds.py ROOT guest-same game-A game-B --unused guest-missing ClientHost::future_marker --used guest-signature ClientHost::client_entity_batch
python tools/native_frame_bench/rustmotes_builds.py ROOT rustmotes-hmod/rustmotes.hmod game-A game-B
```

[zero]: https://github.com/kwent1/horizon-native-abi/actions/runs/52906645340
[first]: https://github.com/kwent1/horizon-native-abi/actions/runs/52911793483
[second]: https://github.com/kwent1/horizon-native-abi/actions/runs/52943803329

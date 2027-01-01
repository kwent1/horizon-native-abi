# One mod file in two game builds

On 1 January 2027 one ABI mod, compiled once, ran unchanged in two different builds of the full game on Windows x64.
Both games gave it the same answers. Both refused the damaged, mismatched and outdated packages before any gameplay code
of the mod ran.

The same replay had passed on a Windows PC on 31 December 2026, on builds from before
[pull request 6](https://github.com/kwent1/horizon-native-abi/pull/6). This one repeats it on the code of `main`.

The run is a [GitHub workflow](../.github/workflows/two-game-replay.yml) that anyone with write access can start again.
[This run](https://github.com/kwent1/horizon-native-abi/actions/runs/53109088936) built the games and the mods, and
[this one](https://github.com/kwent1/horizon-native-abi/actions/runs/53117567395) played them. The first run's own replay
stopped at a check in the script that was too strict (see [Refusals](#refusals)). The second used the same files with the
corrected script.

## Builds

Built with Rust 1.101.0 (`x86_64-pc-windows-msvc`), profile `fast`, from `main` at `044222c0` plus this workflow's branch.
The games' features are `generated-native-trace,native-frame-bench`. The first is `generated-native` with a line in the
log for each distinct callback, and the second brings the test controls.

| | Game A | Game B |
| --- | --- | --- |
| Build id | `f20d9cf6b443a320beb16c2fe4906e29c6322380` | `105b91f0d3c077579d04765d0b46d8ba041eb7d9` |
| Mod API | as in the repository | one unrelated method more, before those the mod calls |
| Game SHA-256 | `8d6dd4f80b3e704d75326191e89cb433c6de960ea7493ec200602730e0d115c6` | `6f12170b5d6fc97b1c72ad098cd8007b883207dfc46d17784705a437c936cd27` |
| Place of `hud_mode` among the calls | 364 | 365 |
| Place of `client_entity_batch` | 417 | 418 |
| Log line | `generated-native id=bridge_probe entry_us=18869` | `generated-native id=bridge_probe entry_us=17211` |

The mod is the [probe](../crates/horizon-mod-native-bridge/examples/shared/probe.rs), built from the SDK at `f20d9cf6`.
Its files had these SHA-256 values before and after each game:

| File | SHA-256 |
| --- | --- |
| `mod.dll` | `06234ca07eee50b27ee5f057299df1672fe9a8c09f7e7b5abc2a6fa02c2ec261` |
| `native-c.toml` (manifest) | `24af89423187849d2829fa8a2aae66309024763431472e28b1b531b19cde1b2f` |
| `native-bridge.json` | `cbd7aa08e742767a02dec36f7d13dcd37f43616560121f52ed4868993f4d47d5` |

## What the mod did

The set of distinct callbacks, with their calls and the first bytes of every answer, was the same in both games.

| Check | Game A | Game B |
| --- | --- | --- |
| Setup reads the HUD mode | yes | yes |
| After a tick it reads the debug screen and pause state, and hides the HUD once the debug screen is open | yes | yes |
| Finds the overworld and its 32 cows in one batch of ids, and draws the world | 187 frames, 0 cancelled | 166 frames, 0 cancelled |
| One cow moved away: it gets 31 and cancels the world's drawing | 17,845 of 17,845 frames | 17,978 of 17,978 frames |

The probe writes the HUD mode at setup only if the HUD starts hidden, which it didn't.

## Refusals

Each case ran in both games with the same outcome.

| Package | Outcome |
| --- | --- |
| Wrong DLL digest in its metadata | refused at the start: `mod.dll SHA-256 mismatch` |
| Metadata for another target (`aarch64-pc-windows-msvc`) | refused at the start: `generated native version or target mismatch` |
| Built with another signature of a hook it listens to | refused at the start: ``this game changed or removed `Hooks::client_tick_post` since the mod was built: rebuild the mod`` |
| Built with another signature of a call it makes | loads with a warning, is stopped at that call with the same reason for `ClientHost::client_entity_batch`, and the game plays on |
| Built with a call neither game has, which it doesn't make | loads with a warning that names `ClientHost::future_marker`, and passes every check above |

For the first two no code of the mod ran except, at most, the list of its calls. For the changed hook the game also asked
which hooks the mod listens to, which is how it knows. A changed call doesn't refuse a mod at the start
([the rule](../docs/native-abi-package.md#older-mods)).

At the changed call the mod unwinds out of its callback and the bridge catches that. The log shows it as a panic in the
mod's `guest.rs`. The script first took any panic for a failure, and now allows exactly this one.

The pinned Rust loader's refusal tests passed on Windows in the same runs: all three of
`native_libraries::tests`, among them `hash_phase_refuses_missing_corrupt_and_traversal_by_mod_name`. So did the
[fast checks](../TODO.md#fast-checks).

## What it found

The warning that names an older mod's changed calls never reached the log: the game wrote it while it attached the mod,
before its log exists. It is written at the mod's start now.

## Limits

The runner has no graphics card, so Mesa's llvmpipe drew the pictures. The run checks behavior and says nothing about
speed. Game data came from Mojang on the last runner only and stayed there. Nothing but the report was kept.

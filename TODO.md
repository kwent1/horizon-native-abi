# Horizon native ABI roadmap

**Goal** — Every native mod works as it does today, but ships ready to run, like a Java `.jar`: the player puts one file in and starts the game, and nothing is compiled on their computer. There are two routes. Mods that use only `mod_api` ship through this ABI, and one file runs on many game builds. Mods with mixins or game internals need a ready-made build for each game build.

**For the ABI route** — A mod author writes ordinary Rust against `mod_api` and compiles once per supported platform. Players can run the same binary on compatible Horizon builds without installing Rust or Cargo. Preserve behavior and aim to match or beat the current native Rust dylib on equivalent workloads.

**Next task** — Measure the performance gap (phase 3). Keep `generated-native` opt-in while this work is in progress.

[Build guide](crates/horizon-mod-native-bridge/README.md) · [Baseline results](prototype/results.md) · [Method inventory](prototype/coverage.tsv) · [Replay evidence](prototype/replay.csv) · [Repository rules](AGENTS.md)

## Start here

1. Read the linked baseline and check the working tree. Work in the public `kwent1/horizon-native-abi` repo, and keep private mod source out of it. Preserve other contributors' changes. Upstream submission needs separate authorization.
2. Run the [fast checks](#fast-checks) on the current checkout. Build and stage the [probe](crates/horizon-mod-native-bridge/examples/shared/probe.rs) **once** using the [packaging helper](tools/native_bridge.py). Keep its DLL, manifest and metadata outside Git. Record the DLL SHA-256 and SDK revision.
3. Build game A with `--features generated-native`. For game B, introduce a compatible, unrelated API addition that shifts import order. Use two distinct game build IDs. Keep the original guest binary and manifest unchanged.
4. Use isolated game directories per [AGENTS.md](AGENTS.md). Set `HORIZON_EXPERIMENTAL_NATIVE_C` to the absolute package directory for each process. Start with the [existing game harness](tools/native_frame_bench/README.md) and adapt it to the [generated loader](crates/horizon-mod-host/src/native_c.rs). The old timing harness uses a different C entry point.
5. Verify setup, HUD reads and writes, post-tick behavior, level lookup, the 32-ID batch and cancellation. The test probe deliberately cancels world rendering for missing or unexpected batches. Use the fixture world and keep it away from normal saves.
6. Add negative cases for a changed required signature, a bad DLL digest and a mismatched target. Verify rejection before gameplay dispatch. Repeat the existing pinned Rust loader rejection tests.
7. Record both build IDs, feature flags, DLL hashes before and after, observed callback outcomes and rejection reasons in `prototype/`. Link the evidence in phase 4. The standalone replay matrix alone cannot close this task.

**Preview milestone** — Demonstrate the full-game replay above, test an existing mod, publish the measured performance gap and document known limitations. A 2–3 day preview is a planning target. The remaining production work continues below.

## Baseline at `da9889ad`

| Evidence | Result |
| --- | --- |
| Catalog | 3,379 distinct methods. 3,318 generated, 24 local accessors and 37 with open restrictions or gaps |
| Executed behavior | 3 hooks and 6 host calls. 3,552 cases per pairing across two standalone hosts and two probe DLLs |
| Tests | 829 active Rust tests and 3 packaging tests passed. 57 Rust tests were ignored |
| Warm allocations | Zero measured Rust allocations or reallocations in the host and both DLLs for the three timed fixtures |
| Median paired overhead | +338 ns for HUD tick, +466 ns for the prefilled entity batch and +507 ns for the 4,096-position scan |

The generated path was slower in all three fixtures. The catalog measures emitted bindings. Runtime coverage and full-game performance need their own evidence. The initial loader supports one trusted Windows x64 MSVC client package with no extra capabilities.

## Phase 1 — Foundation

- [x] Implement an experimental versioned C ABI for native mods.
- [x] Prove cross-build compatibility of the initial hand-written prototype.
- [x] Generate native bindings from Horizon's shared API catalog.
- [x] Keep the same Rust mod source and `#[mod_api::horizon_mod]` entry across both native builds.
- [x] Reuse buffers and remove warm allocations from the measured hot paths.
- [x] Implement automated comparisons against direct Rust and a matching Rust dylib.
- [x] Publish the prototype, inventory and results in the repository.

## Phase 2 — Complete public API coverage

**Status on 31 December** — The generator now binds all 37 methods that were partial, unsupported, excluded or denied: 3,492 generated, 31 local, none left over. Each group now has its tests. The audit finds no public declaration left that works in a mod built with the game but not in a separate library. What needs no call of its own, or stays pinned on purpose, is listed with its reason in [native-coverage.toml](crates/horizon-mod-api-gen/native-coverage.toml).

Use [coverage.tsv](prototype/coverage.tsv) as the work queue. Start with the [guest generator](crates/horizon-mod-api-gen/src/wire/calls.rs), [host generator](crates/horizon-mod-api-gen/src/wire/host.rs) and [bridge tests](crates/horizon-mod-native-bridge/src/host/tests.rs). Fix the shared cause for each group. Regenerate the inventory and explain every status change.

- [x] **4 partial methods** — Test calling a held handler in the reverse direction. Cover `EntityRenderStateModifier::modify` and the three `ClientItemExtensions` armor methods. Verify mutations, return values, owner-thread checks and stale handles. Evidence: [held_calls.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests/held_calls.rs), with what the game gets once the mod has stopped.
- [x] **7 unsupported methods** — Handle the six path-related signatures and `ServerHost::enchantment_level_for`. Test ownership, platform path round trips and invalid inputs. Evidence: [native_calls_tests.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests.rs) and [held_calls.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests/held_calls.rs), with paths that are no Unicode, and [values.rs](crates/horizon-mod-vocab/src/native_calls/values.rs) for broken ones.
- [x] **24 excluded methods** — Group the 13 registrar methods, 3 client requests, 7 hooks and 1 block-entity callback by shared type or lifetime requirements. Implement and test each group. Evidence: [native_calls_tests.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests.rs), [held_calls.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests/held_calls.rs) and [late_calls.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests/late_calls.rs).
- [x] **2 denied methods** — Resolve clipboard reads and writes through an explicit permission decision. Test the denied path. Keep restrictions in force unless approved. *Off unless the mod's manifest asks, the refusal is [tested](crates/horizon-mod-host/src/native_c/package/tests.rs), and the launcher [shows the player](docs/native-abi-package.md#install-a-package) that a mod asks before it is installed.*
- [x] Audit the entire public Rust API against the catalog. Identify missing callable methods, local helpers and intentionally pinned internals. Flag new unclassified declarations in checks.
- [x] Close the five causes the audit found: biome mappers, hit reads and writes, profiler scopes, registry keys with ticket controllers, and attachment types without a codec. Evidence: [bridge tests](crates/horizon-mod-native-bridge/src/host/native_calls_tests/late_calls.rs), and a [compiled library](crates/horizon-mod-host/src/native_c/package/tests.rs) for an entity key and a profiler scope.
- [x] Support registration, persistence, resource ownership, handler teardown, thread transitions and nested dispatch. Test failures and cleanup during reload and shutdown. Evidence: [lifecycle.rs](crates/horizon-mod-native-bridge/src/host/native_calls_tests/lifecycle.rs) saves, closes and reopens a world, refuses and repeats reloads, and stops the mod between a reload's two steps; [several_tests.rs](crates/horizon-mod-host/src/native_c/package/several_tests.rs) does so with compiled mods, one failing in a reload; [several_tests.rs](crates/horizon-mod-native-bridge/src/host/several_tests.rs) covers nesting and threads that end. *These run in test hosts. The full game is in phase 4.*

## Phase 3 — Reach native performance

- [x] Profile dispatch, scope checks, encoding, copying and callback work separately. Keep validation enabled. [Measured in the cloud and on a Windows PC](crates/horizon-mod-native-bridge/README.md#cost-by-stage-and-argument-shape) with every check on.
- [ ] Generate specialized fast paths by argument and return shape. Compare each with the published encoding and reference behavior. *[Done](crates/horizon-mod-native-bridge/README.md#cost-by-stage-and-argument-shape) for arguments that are numbers, handles such as `EntityRef` and `LevelRef`, or arrays of them, for arrays of numbers in an answer, for every answer read in place, and for counted ID batches. Short strings the mod sends are written on its stack, and all are read in place. Items and NBT skip their codecs' slow steps in both directions. Left: Windows timings of the handles, texts and items.*
- [ ] Remove avoidable copying and allocations. Measure cold startup, warm calls, retained memory and allocation counts in each image. *The transport no longer copies arguments or answers, warm calls of the probe allocate nothing in either image, and [startup and retained memory](crates/horizon-mod-native-bridge/README.md#startup-and-memory) are measured in the cloud. Left: the same startup run on a Windows PC.*
- [ ] Run randomized, matched full-release gameplay benchmarks for unmodded Horizon, pinned Rust dylibs, generated native DLLs and WASM. Use the same scene, game settings, seed, entity population and equivalent mod work. Verify outputs before timing. *The [four-route controller and instructions](tools/native_frame_bench/README.md#generated-abi-matched-full-game-benchmark-windows-x64) prepare the fixed herd, validate all routes and randomize paired launches. Left: the real short and full Windows PC runs.*
- [ ] Record FPS, p50/p95/p99 frame times, milliseconds per tick (MSPT), callback times, allocations, run order and raw samples. Report paired differences with 95% confidence intervals. *The controller audits raw samples and writes process-level and paired reports; synthetic audit tests are not gameplay evidence. Left: real PC samples.*
- [ ] Define a practical parity margin before the run. Demonstrate parity or improvement against pinned Rust on representative workloads. If results are inconclusive, report uncertainty and retain the opt-in default. *The protocol fixes a 5% practical noninferiority margin and material FPS-gain rule before timing. Left: PC measurements and results.*

## Phase 4 — Prove compatibility

- [x] **First priority** — Complete the two-game-build replay in [Start here](#start-here) and link its evidence. [Evidence](prototype/two-game-replay.md): one unchanged file gave the same callbacks in two Windows builds whose API differs, and both refused a changed hook, a bad digest and a wrong target. The [workflow](.github/workflows/two-game-replay.yml) repeats it.
- [x] Generate differential fixtures for every supported API shape. The [strict shape fixture](crates/horizon-mod-native-bridge/examples/shared/tests/) compares return values, side effects, order, errors, mutation, cancellation and cleanup using the same source with the native ABI and the exact pinned Rust SDK. The [catalog guard](crates/horizon-mod-native-bridge/src/conformance.rs) requires verified claims for all 162 generated shape labels at this revision; a deliberately broken host binding fails the comparison. [ABI CI](.github/workflows/abi.yml) runs the fixture alongside the original probe.
- [ ] Test Dreams Menu's Horizon port with its original Rust source. Record the exact version, APIs used, missing capabilities and behavioral comparison. Respect its ARR license and keep third-party source and binaries out of this repo unless permitted.
- [x] Test complex client and server mods, including registration, rendering, persistence, networking and lifecycle hooks. [Sided fixtures and evidence](prototype/sided-mods.md): the focused loader-source host matched 42 pinned/ABI observations. [Full-host CI at `a4af4b5f`](https://github.com/kwent1/horizon-native-abi/actions/runs/52967276754) passed on [Linux](https://github.com/kwent1/horizon-native-abi/actions/runs/52967276754/job/163995024445) and [Windows](https://github.com/kwent1/horizon-native-abi/actions/runs/52967276754/job/163995024439): all three ordinary-allocator package tests and the matching system-allocator pinned/ABI comparison passed (zero failures or ignored tests), covering dedicated and integrated hosts, independent expected values and client-only refusal before loading.
- [x] Load multiple simultaneous mods. Check handler ownership, isolation, event order, cancellation and failure containment. Done with three compiled mods in the game's loader and a test host ([PR 8](https://github.com/kwent1/horizon-native-abi/pull/8), [how it behaves](docs/native-abi-package.md#several-mods)), and in the real game: on [Linux and Windows](https://github.com/kwent1/horizon-native-abi/actions/runs/53108931182) three packages start beside a WebAssembly mod and a damaged package, take their events by priority, and one that fails leaves the others running. In a [running world on Linux](https://github.com/kwent1/horizon-native-abi/actions/runs/53115114849) one of them cancelled a chat line from the server, one brought another back and one failed alone ([how](tools/native_abi_world.py)).
- [x] Support backward-compatible API evolution. Check first whether a newer SDK revision makes the game refuse older mods, as a reading of the code suggests. Keep earlier DLLs as fixtures. Accept additive changes and reject incompatible required calls with useful errors. Address the current full-catalog check for unused methods. It did refuse them. [native_older_mods.py](tools/native_older_mods.py) now compiles mods from earlier commits and loads them in this game, and this mod in a changed next game, on Windows, Linux and macOS ([run](https://github.com/kwent1/horizon-native-abi/pull/9/checks), [tests](crates/horizon-mod-native-bridge/src/host/older_tests.rs)). *A changed hook is refused when the mod loads or registers it. A changed call is found only when the mod makes it, and stops the mod then.*

## Phase 5 — Distribution

- [ ] Integrate automatic native ABI generation and compilation into Horizon's SDK. Keep the existing Rust modding API and remove manual wrapper steps for authors. *[`horizon-launcher native-pack`](docs/native-abi-package.md#make-a-package) wraps, compiles and packs a mod in one step, and the launcher jobs of [abi.yml](.github/workflows/abi.yml) make their test mods with it. The SDK's [API source](tools/sdk_api_source.py) now has the bridge, and `native-pack` fetches the SDK a mod names, so the mod needs no path or Git dependency on this repository; the launcher jobs make a mod that way on every system, from an SDK signed for the test. Left, and only a published Horizon release can finish it: an SDK with the bridge, signed with Horizon's release key. Until then a mod depends on this repository, by path or from Git.*
- [x] Support precompiled `.hmod` packages with per-platform binaries, manifest identity, integrity checks and clear compatibility errors. See the [format and game loader](docs/native-abi-package.md), its [tests](crates/horizon-mod-package/src/abi/tests.rs) and the [run on Windows, Linux and macOS](https://github.com/kwent1/horizon-native-abi/pull/6/checks).
- [x] Preserve optional viewable source and author license files, including ARR packages. Never compile bundled source on a player's machine. See [licences and source](docs/native-abi-package.md#licences-and-source).
- [x] Integrate automatic package selection and loading into the launcher. Test installation, upgrades and rollback on a clean machine without Rust or Cargo. *Install, update, rollback and platform choice are in the [launcher](docs/native-abi-package.md#install-a-package), checked on clean machines by the "no Rust" jobs of [abi.yml](.github/workflows/abi.yml). The whole game, started from the launcher with such a mod, draws a world on Linux and Windows in [launcher-abi-game.yml](.github/workflows/launcher-abi-game.yml).*
- [x] Build and test Windows, Linux and macOS targets independently. Verify platform-specific loader checks and reject wrong-platform artifacts. [Linux ARM64 bridge](https://github.com/kwent1/horizon-native-abi/actions/runs/52961794357/job/163978725312) and [loader](https://github.com/kwent1/horizon-native-abi/actions/runs/52961794357/job/163978725365), [Windows ARM64 bridge](https://github.com/kwent1/horizon-native-abi/actions/runs/52961794357/job/163978725405) and [loader](https://github.com/kwent1/horizon-native-abi/actions/runs/52961794357/job/163978725329) passed with real compiled probes and wrong-CPU refusal. [Real macOS ARM64 game](https://github.com/kwent1/horizon-native-abi/actions/runs/52961794430/job/163976158361) drew 1,503 world frames (117 chunks, 2,084 meshed sections), loaded the exact `.hmod` without changing its SHA-256, ran setup and tick callbacks, and exited 0. [Tested commit](https://github.com/kwent1/horizon-native-abi/commit/3d104145f0c9ce358fb6eea6dbf203da97a13c38).
- [x] Preserve WASM, builtins, exact-build Rust dylibs and advanced native mods. Keep mixins and direct Rust internals on the pinned route unless a stable public contract exists. [abi-other-mods.yml](.github/workflows/abi-other-mods.yml) passed on [Linux and Windows](https://github.com/kwent1/horizon-native-abi/actions/runs/53108931182): the real game loads built-in, WebAssembly and locally compiled mods beside a ready-made one, also those with mixins or game internals, and all calls and hooks that WebAssembly mods had before the ABI are unchanged.
- [x] Ship mods with mixins or game internals without compiling them on the player's computer. Players get a library already built for their exact game build and platform, with the same functions as a local build, and a clear message when there is none for their build. Five mods made once were installed on computers without Rust and started in the game, where their changes to the same functions ran in the right order: [Linux and Windows](https://github.com/kwent1/horizon-native-abi/actions/runs/53007853775), [macOS ARM64](https://github.com/kwent1/horizon-native-abi/actions/runs/53044021477) with [its game build](https://github.com/kwent1/horizon-native-abi/actions/runs/53018394586). A large mod with a 3D scene and mixins also runs from its ready-made Linux file. How it works: [docs](docs/ready-made-native-mods.md).

## Phase 6 — Production readiness

- [x] Review every unsafe boundary for pointer lifetimes, aliasing, allocator ownership, panic containment, invalid descriptors, malformed buffers and thread safety. Native code runs with the player's privileges. Done for older mods, several mods, the missing calls, call speed and the launcher: errors found are [fixed with tests](https://github.com/kwent1/horizon-native-abi/pull/14), and AddressSanitizer, ThreadSanitizer and Miri run on every pull request (`memory` in [abi.yml](.github/workflows/abi.yml)).
- [x] Add automated compatibility replay and performance regression checks. [abi.yml](.github/workflows/abi.yml) builds, tests and loads a compiled mod on Linux, Windows and macOS. The inherited workflows stay off. It also [replays older mods](tools/native_older_mods.py). It [measures native calls](tools/native_call_cost.py) before and after each change, and fails when they get slower. A [weekly check](.github/workflows/native-abi-frame-regression.yml) compares the frame times of two whole game builds on one Mac and fails when the newer one is clearly slower; [its first run on `main`](https://github.com/kwent1/horizon-native-abi/actions/runs/53185586641) found no clear slowdown. How it decides: [docs](tools/native_frame_bench/FRAME_REGRESSION.md).
- [ ] Test existing mod packs and record compatibility, crashes, memory growth and performance across long sessions. *The [soak harness](docs/native-abi-long-session.md) records a short real child-process memory series and exercises failure reporting in its [tests](tools/test_native_abi_long_session.py). Left: a short full-game trial, then long runs with actual mod packs after the benchmark.*
- [x] Document author migration, supported APIs, packaging, licensing, diagnostics, fallback behavior and developer workflows. See [the guide for authors](docs/native-abi-guide.md). Its example was made by following it word for word.
- [ ] Prepare a focused upstream PR when authorized. Include the compatibility matrix, reproducible results and unresolved limits.
- [ ] Make the stable ABI the default native path only after compatibility, security, performance, platform and rollback checks pass and maintainers approve.

## Fast checks

Run from the repository root. Reuse the Cargo target directory between edits.

```powershell
cargo check --locked -p horizon-mod-native-bridge --features host,guest --examples --config profile.dev.package.horizon-mod-api-gen.opt-level=0
cargo test --locked -p horizon-mod-native-bridge --features host,guest --lib --config profile.dev.package.horizon-mod-api-gen.opt-level=0
python tools/test_native_bridge.py
```

Test one representative case for each new data shape, implement the related methods together, then regenerate the full catalog. Rerun failing tests by name while fixing the cause. Keep the published WASM compatibility checks intact. Once focused checks pass, run the wider suite.

```powershell
cargo test --locked -p horizon-mod-native-bridge --features host,guest -p horizon-mod-api-gen -p horizon-mod-vocab --lib
cargo check --locked -p horizon-mod-host --no-default-features --features generated-native
python tools/check_layers.py
python tools/check_public_tree.py
```

Use the [release comparison instructions](crates/horizon-mod-native-bridge/README.md#reproduce-the-comparison) for performance changes. Replay prior binaries with [replay_bridge.py](tools/native_frame_bench/replay_bridge.py). Keep game assets, credentials, compiled artifacts and caches out of Git.

**At each handoff**, check off only verified work. Link the relevant commit and evidence, list remaining failures or skipped tests and update the next task at the top. Keep this roadmap aligned with the latest inventory and measurements.

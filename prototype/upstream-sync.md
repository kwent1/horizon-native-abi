# Upstream conflict preflight: 1 January 2027

**17 files require manual resolution** between the current ABI main and the current upstream main. Git reported 28 conflict regions, not 28 independent bugs. Eleven of those files (22 regions) belong to the launcher. This is a report-only audit of exact revisions. The simulation made no integration commit, build, branch, release or CI dispatch.

## Which histories were compared

| Role | Commit |
| --- | --- |
| ABI main | [`044222c0`](https://github.com/kwent1/horizon-native-abi/commit/044222c05e4ce91c23653e7528e6ed951228537c) |
| Upstream main | [`766fbfb0`](https://github.com/horizon-rust/horizon/commit/766fbfb08e1ba9ccee5f9847661ff71e85dd708a) |
| Original upstream snapshot | [`8df07107`](https://github.com/horizon-rust/horizon/commit/8df07107417dc421e7f26d5c4461ecc5914e46b4) |
| ABI repository's independently imported root | [`202df2e3`](https://github.com/kwent1/horizon-native-abi/commit/202df2e3a77b51d2a4ed6101929deb29993e5cbf) |

Both default branch tips were rechecked at **2027-01-01 03:47:56 UTC**. The [ABI README at this revision](https://github.com/kwent1/horizon-native-abi/blob/044222c05e4ce91c23653e7528e6ed951228537c/README.md) identifies the source repository and original snapshot. GitHub metadata says the ABI repository is standalone, not a GitHub fork. A complete commit-only ancestry check found no natural merge base between the tips. The imported root and original upstream snapshot have the **identical Git tree** `705b23f162129ecdbc08868273f38546f2183eaa`, making that tree an exact three-way content base. There are 227 ABI-side commits after the imported root and 603 upstream commits after the source snapshot.

## What the dry run actually found

Counting adds/modifications/deletions by path, without rename pairing, ABI touched 376 paths (237 added, 139 modified); upstream touched 4,545 (1,639 added, 2,798 modified, 108 deleted). Both modified 76 of the same paths. A native Git merge-tree simulation with rename detection enabled produced **59 automatically resolved overlaps and 17 content conflicts**, no structural conflict messages. An automatic textual result is not behavioral or compilation proof.

At the 01:05 UTC preflight, upstream commit [`d6f11911`](https://github.com/horizon-rust/horizon/commit/d6f11911f67826ffb2d6aeb4c30077ac4155ee8e) was 592 commits ahead of the source snapshot: 75 overlaps, 15 files and 24 conflict regions. Eleven further upstream commits added one overlapping path and two conflicted files (four regions): `launcher/src/glass_mod_states.rs` and `launcher/src/instance_mods.rs`. Every earlier conflicted path is still present, with the same region count. A moving upstream is a reason to repeat the audit, not a reason to treat the original snapshot as current.

| Conflicted path | Regions | Added since 01:05 UTC |
| --- | ---: | --- |
| `crates/horizon-client/src/game.rs` | 1 | no |
| `crates/horizon-client/src/game/modding/native_entity_refs.rs` | 1 | no |
| `crates/horizon-client/src/game/runtime/control.rs` | 1 | no |
| `crates/horizon-mod-package/src/lib.rs` | 1 | no |
| `docs/README.md` | 1 | no |
| `launcher/lang/en.json` | 1 | no |
| `launcher/lang/zh.json` | 1 | no |
| `launcher/src/browser/horizon/next_build.rs` | 1 | no |
| `launcher/src/cli.rs` | 5 | no |
| `launcher/src/cli_native_permission.rs` | 2 | no |
| `launcher/src/glass_mod_states.rs` | 1 | yes |
| `launcher/src/instance_mods.rs` | 3 | yes |
| `launcher/src/launcher_messages.rs` | 1 | no |
| `launcher/src/native_mods.rs` | 1 | no |
| `launcher/src/native_mods/planning.rs` | 1 | no |
| `launcher/src/native_mods/registry_compile.rs` | 5 | no |
| `tools/prebuilt_game.py` | 1 | no |

## Where porting effort belongs

1. **Launcher build and CLI:** Upstream moved large parts of `cli.rs`, `native_mods.rs` and registry staging to modules such as `cli/args.rs`, `cli/native_build.rs` and `native_mods/registry_compile/staging.rs`. Picking an entire side of those conflict regions would either resurrect the old monolith or lose the ABI changes. Port the downstream behavioral deltas into the split implementation, retaining ready-made package selection, explicit no-compile refusals, shared libraries, package attribution, permissions, and upstream's registry/history checks. Include the UI compiler message in the new dispatch path, not the old complete match statement. The two newly conflicted instance-mod paths combine ABI ready-made row metadata with upstream file stamps (size and modification time), refreshed row/refusal caching and stale file detection. Preserve both flows: a missing or replaced file must not leave cached refusals or stale authenticated package metadata, and ready-made rows must still work without a local compiler. Test refresh, replacement and selection in the real launcher.
2. **Game control and entity queries:** Upstream split the large game and entity-test modules. For example, ABI adds four guarded lines in the original `game.rs` for frame timing, although Git's enclosing conflict spans over 10,000 lines on the ABI side. Port the specific timing calls, add/refuse compatible batch query behaviors and preserve entity tests in their new locations. The control-socket `fly` dispatch now calls a helper upstream; preserve the benchmark collection semantics there. Do not interpret a large conflict marker as an invitation to copy the old file whole.
3. **Localized strings, package declarations and docs:** English and Chinese catalogs were independently parsed as JSON with duplicate keys rejected. ABI changed 79 keys in each, upstream changed 88 English and 87 Chinese; the sets of changed keys are disjoint. Merge at key level with deletions relative to the base and validate placeholders instead of choosing a whole file. Retain both the ABI package module and the upstream configuration limits in package `lib.rs`. Recombine the docs index by topic and verify links. The first-party game UI language JSON under the Horizon namespace auto-merged; no game archives, binaries, private mods or media were required.
4. **SDK test harness:** `tools/prebuilt_game.py` has one conflicting `RUSTFLAGS` construction. Keep the ABI staging/lint expectation, preserve upstream's centralized SDK lint behavior, and retain the existing test-only feature path. Prove both roles still produce the expected SDK flags; do not weaken warnings merely to get a clean merge.

## Evidence a future integration would need

- Refresh both default-branch SHAs and redo the dry run and path classification. This audit does not include unmerged strict, group or dedicated-server PR work. If the snapshot is no longer the most recent shared content baseline, establish and document the new one first.
- Run the issue #16 locked generator, bridge (host+guest), package ABI, real package/older-mod, layers, public-tree, hygiene and formatter checks. Also exercise moved launcher options through the actual CLI and check regenerated command docs, both language catalogs and permissions/consent.
- Run real ready-made author-to-player validation on fresh matching Linux and Windows SDKs: exact-build selection, strict refusal, install/upgrade/rollback without a player compiler and, when present, group/server role fixtures. Preserve unrelated upstream launcher/staging behavior. Exercise frame instrumentation and entity batches before handing Windows timing to its existing owner; no FPS inference follows from this dry run.
- Only after a resolved revision passes its checks could an integration be described as working. The upstream-PR and performance boxes remain unchanged; no upstream submission is authorized.

## Reproduction

Use a disposable Git object store with both public histories available. The selected common file tree, not an automatic empty base for unrelated histories, is what makes this comparison meaningful. The `--no-lazy-fetch` form assumes the trees, all Git attribute files and three versions of the 76 double-modified public source/doc/translation blobs are already present. No checkout, remote write or branch is needed.

```sh
git merge-base --all 044222c05e4ce91c23653e7528e6ed951228537c 766fbfb08e1ba9ccee5f9847661ff71e85dd708a  # no output, status 1
git rev-parse '202df2e3a77b51d2a4ed6101929deb29993e5cbf^{tree}' '8df07107417dc421e7f26d5c4461ecc5914e46b4^{tree}'  # identical
git --no-lazy-fetch -c merge.renames=true -c merge.directoryRenames=conflict -c merge.conflictStyle=merge merge-tree --write-tree --messages --name-only -z --merge-base=8df07107417dc421e7f26d5c4461ecc5914e46b4 044222c05e4ce91c23653e7528e6ed951228537c 766fbfb08e1ba9ccee5f9847661ff71e85dd708a
```

Git 2.56.1 returned status 1 (expected conflicts), result tree `8918f20d1b6a2f957070dfe7199fd4641889607c`. SHA-256 of the unmodified NUL-delimited output: `4079de90b8d78131257a8f83b314acf5c83e359b5ca38420f3069f4a6ef20ad9`. Replacing the explicit base with the ABI snapshot root reproduced byte-identical output. Reversing the two tips independently gave the same 17 paths, types and per-file region counts. These are hypothetical conflict trees inside the dry-run object store only; they are not resolved or deployed commits.

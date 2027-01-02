# Upstream snapshot sync

This is a standalone repository. Its first commit
`202df2e3a77b51d2a4ed6101929deb29993e5cbf` contains exactly the same tree
(`705b23f162129ecdbc08868273f38546f2183eaa`) as Horizon upstream
`8df07107417dc421e7f26d5c4461ecc5914e46b4`. The repositories have no shared
commit ancestor. This sync uses that **verified common content** for a
three-way merge, not an overlay of upstream on the fork. It does not join
upstream's unrelated historical object graph or enable any workflows.

| Input | Pinned commit | Tree |
| --- | --- | --- |
| Fork main before sync | `7729713396defefa96ad71c7ca5f7ed5a6ba352e` | `7583539d0d62ae0f27de9cf2f9d51e8ba6242592` |
| [horizon-rust/horizon main](https://github.com/horizon-rust/horizon/commit/3acf5ec411ce21de52ba6004c000e4ff70a45bce) | `3acf5ec411ce21de52ba6004c000e4ff70a45bce` | `15b87ec0ce1d721453901fb4aa114434c56c1574` |

From the common content, upstream changed 5,071 paths (798 commits) and
this fork changed 428 (305 commits). Both changed 83 paths; 63 merged
textually, and the remaining 20 had 34 conflict regions. A clean textual
merge does not prove ABI compatibility.

## Fork overlay

* Keep the runnable native ABI, ready-made groups and dedicated-server
  support, archive validation, explicit trust and exact package identity.
  Port client frame timing, entity batching and the launcher into the
  upstream split modules rather than restoring removed monoliths.
* The launcher keeps its explicit author terminal commands. In particular
  native package creation that can trust code is not an MCP tool. Ready
  native rows neither receive nor retain refusal messages for WASM files.
* Preserve upstream cold-process/stamp logic, staged registry phases,
  stricter SDK lints, build input tracking and generated CLI documentation;
  keep the fork's native ABI and historical replay inputs.
* The upstream `.github/workflows/design.yml` and
  `.github/workflows/codeowners-report.yml` were **not** registered on the
  fork. Identical inert source copies are under `prototype/upstream-workflows/`.
  The design workflow listens to privileged events; having it present under
  the Actions directory would change this fork's automation policy. Existing
  inherited workflow files are carried forward without changing their
  disabled state. The fork's own ABI workflows remain in place.
* The snapshot contains the public source and existing first-party
  resources. It does not introduce external Minecraft assets, private
  SDKs, signing material, or an upstream commit as a parent.

## Revision 9 compatibility

The upstream SDK adds `Side::BothOptional`. New authors may select
`both_optional`; it is not a requirement to recompile a revision 8 mod.
The old reader keeps its existing side tags. The revision-aware writer
omits an unrepresentable optional inventory entry for that reader and
reports its type, without renaming its side or dropping neighboring
representable entries. Revision 9 sees the full inventory. The experimental
generated-ABI launcher installer still accepts only `side = "client"`.
Authoring/packing and explicit host loading support the other valid sides,
including `both_optional`; this sync does not claim GUI parity. Dedicated
hosts still refuse client-only packages before loading a library.

The upstream listener API can restrict the packet bodies it receives. The
native host queries subscribed revision 9 guests for their two selections
at attachment: absent is unfiltered, present-and-empty hears none. A
malformed answer refuses attachment; it does not broaden a filter. Older
guests keep their existing selection behavior and are not queried for an
operation they never implemented.

A fresh `cargo run --locked -p horizon-mod-api-gen --example native_coverage`
audit classified 8,987 public declarations: 3,431 catalog entries, 231
wrappers, 2,859 local declarations, 2,459 data declarations and 7
intentionally pinned declarations. This counts declarations, **not** tested
methods, game runs or FPS. The separate [generated method
inventory](coverage.tsv) records 3,638 distinct methods (3,607 generated, 31 local). It is byte-for-byte the table emitted by the integrated native host build.

## Keeping the next sync reproducible

The sync commit has **one fork parent** and trailers naming the upstream
commit, upstream tree and previous common-content commit. To prepare another
sync on an `astra/...` branch, first pin both current tips, verify the
last recorded upstream tree, then use the previous **Upstream-Snapshot**
commit as the content base (not the initial fork commit, and not an
automatic unrelated-history merge):

```sh
base=<last-upstream-snapshot-commit>
ours=<current-fork-main-commit>
theirs=<new-upstream-main-commit>
git rev-parse "$base^{tree}" "$ours^{tree}" "$theirs^{tree}"
git -c merge.conflictStyle=diff3 merge-tree --write-tree \
    --merge-base="$base" "$ours" "$theirs"
```

A nonzero exit with a tree and conflict records means resolution is
required. Review overlaps and automatic ports, including generated
vocabulary, selectors, side admission, license/notices and executable
workflows. Keep the fork's workflow exclusions explicit. Verify the
resolved tree, keep its commit parent on the fork, and update all three
trailers and this record. A prior release's CI, PC bundle, FPS result or
checked box is not evidence for a different tree.

## Non-ABI API contract after the sync

The mixed-mods workflow's historical WASM import check still builds
`202df2e3a77b51d2a4ed6101929deb29993e5cbf` and requires every original
hashed import in the current generated guest. The rebuilt historical
import inventory and complete historical hook catalog also have their
own semantic SHA-256 fingerprints in the reviewed contract. The independent actual
WebAssembly mod compiled from that commit is still replayed unchanged.
The original exact hook-catalog comparison was only appropriate until
the upstream source itself changed. All 984 historical hook rows, labels
and their relative order are retained and now checked directly. The
canonical upstream adds 27 hook rows and 58 import IDs; none of the 2,311
old import IDs were removed. The fork retains exactly one additional
import, the existing bounded `client_entity_batch` signature. The full current import set and
ordered hook catalog are now checked against the separately generated
[pinned upstream contract](../tools/ci/mod-api-upstream-contract.json),
not a lower-bound check for arbitrary new imports or a baseline taken
from the ABI branch. Any reviewed fork-only import is explicitly named
by its full signature hash. The contract pin and its SHA-256 are checked
before building; the existing mixed-mods workflow runs negative tests
as well. No foreign checkout, mutable upstream ref, or external fetch
is needed by this check in CI.

To independently reproduce the upstream contract, use a clean, separately
obtained public Horizon checkout (not this repository or its integrated
tree), verify its commit and tree against the table above, and run the
same generator under Rust 1.101.0:

```sh
# Run in the clean upstream checkout, after verifying its exact HEAD
# and tree. OUT and TARGET must be separate from the fork's output.
git rev-parse HEAD HEAD^{tree}
CARGO_TARGET_DIR="$TARGET" cargo +1.101.0 run --locked --quiet \
    -p horizon-mod-api-gen --example hook_snapshot -- "$OUT" "$PWD"
```

The contract contains the sorted unique full import IDs from
`wire_guest_generated.rs` (the `host_…!("name#signature_hash")` imports)
and the entire JSON value from `catalog.json`, keeping array ordering.
Its provenance records the original generated file hashes and exact
compiler. The hook catalog lists the names/NeoForge labels emitted by
the upstream generator; equality is not proof of game hook behavior.
Future upstream syncs must independently reproduce and review the new
canonical inventory, update the immutable commit/tree/digest pin and
any explicit fork-only exceptions, and rerun both the original-mod
compatibility test and the mixed-mods native/WASM runtime checks.

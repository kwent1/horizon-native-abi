# Author-combined native mixin packs: executable design contract

**Independent prototype, not the package implementation.** `tools/ci/combined_mixin_contract.py` is an
independent, developer-only model of the group identity and admission rules.
It does not parse a shipped .hmod, make patch libraries, execute mod code, or
enable installation. Run its deterministic vectors with:

```sh
python -S -B tools/ci/test_combined_mixin_contract.py -v
```

No SDK, game assets, compiler or native libraries are needed for these
contract-only tests. No full-game, launcher, distribution or roadmap claim
follows from them.

## Why a new contract is needed

The existing author command (`native_mods.rs`, the `options.pack` branch)
groups projects through declared code dependencies, then compiles each mod
with `Patching::for_mod(id)`. Consequently, separately published ready-made
builds can contain two incompatible replacement bodies for one game function.
`ready::choose` correctly refuses those or chooses a source compile;
`patch::prepare` already knows how to copy a function once and pass all mods'
rows to horizon-mixins in its defined order. Do not remove the clash check,
load two copies of a body, or try to disguise a patch as a support library.

The initial proposed **author** option is an explicit
`native-pack FOLDER --together --without-source` (the production CLI is now implemented on this draft, but authentic integration proof is pending).
An author selects the complete set of projects, including every code
dependency, that must share a body. This opt-in avoids guessing compatibility
from source rows: some HEAD/RETURN rows require a body, and filled loop slots'
functions are known only after resolving the SDK. A set with no shared body
can use ordinary per-mod packing. The author's combined mixin tool may itself
refuse conflicting semantics (e.g. incompatible overwrites); prebuilt packaging
does not make incompatible mods compatible.

## One patch, exact group

A group is scoped to the game's **exact** revision, native Rust SDK platform,
Rust release, SDK identity-record SHA-256, and target side. This proposal
covers only the existing client SDK route (including its integrated server);
dedicated-server prebuilt artifacts are a separate job. Per-member identity
contains mod ID and version, source digest, resolved code dependency build
keys, the actual mod library SHA-256 and embedded identity, and support library
digests. The ordered member list is the independently resolved launcher order,
not ZIP order or lexicographic sorting. Code dependencies must be present
with the required key earlier in that order. Identical support files may be
deduplicated; conflicting names/digests refuse before installation.

The compiler's verified per-member changed-function inventory uses canonical
keys from `api_gen::functions::key`, including resolved published loop owners.
The group patch must report exactly the union of changed **bodies**, and the
union of line-only targets with all changed bodies removed. The prototype does
not reimplement function-key normalization or infer exact bodies from the
manifest alone. Producing this per-member inventory is an explicit compiler
work item: today's patch record only reports the final union.

The first resolved member is the deterministic owner of one combined patch
library; other members have **no** patch library. The stable crate/file name
comes from the domain-separated input key (exact build and ordered member
IDs/versions/source digests/dependency IDs). It can be decided before
compilation and hashing output bytes. A separate final group commitment binds
that plan, exact linked module bytes, support bytes, actual body/line union, and
the combined patch bytes and embedded identity. This avoids a name/hash cycle.
The Python contract deliberately uses a versioned canonical JSON vector and
distinct hash domains; the production serialization still needs agreement.
Hashes pin identity, not authorship. They do not replace native-code consent,
the package parser, binary/architecture checks, or loader identity validation.

A player must have **every** member enabled, in their recorded relative order,
with the exact record commitment and actual library identities, and exactly
one owner carrying exactly the recorded patch. Missing, disabled, stale,
wrong-platform, wrong-SDK, duplicate, or partial group installs refuse as a
whole. The recorded linked library keys must not stand in for the player's
current resolution: every committed dependency is still declared and selected,
and the independent source fact follows today's `ready::choose`. For a
source-bearing member, a newly present optional code dependency that was not
linked at author build would require a rebuild, so strict admission refuses the
whole group. A source-less member can retain its exact recorded links as it
does today. Both are checked against the actual resolved selected set.
A verified unrelated ready-made mod may line up around the group's body;
it must not bring its own body replacement of that function. Unknown body
classification cannot be treated as proof of compatibility. The existing
global loader/library collision checks still apply to all groups and outsiders.

A group can span multiple platforms or game revisions via the existing
`--add` idea, but each variant has its own exact group and artifact commitment.
The reference `variants` contract insists on identical ordered mod IDs,
versions and source hashes across slots and distinct game/platform slots.
Replacing one slot requires an explicit complete-group replacement, not a
mix of old and new member records. Production publishing must stage/check all
member packages first, then expose the complete set together.

A .hmod still describes one mod. This design does not secretly make one
single-mod package register other mods or bypass their permissions. A group
is distributed as its set of .hmod files; a one-file pack download may use an
existing checked instance/archive import only after verifying it preserves the
exact native member packages and consent. A new multi-mod archive format is
not part of this contract.

## Production integration requirements

1. Add an opt-in group variant to the native author CLI and group compile
   path. Reuse the existing full-set patch compiler and resolver, not a new
   mixin engine. Extend `Patching` with a group-specific crate/library/shared
   support name and an always-line-up mode, so external HEAD/RETURN links can
   still join as on today's per-mod builds. Build selected code dependencies in
   the same group. This must work for both direct-SDK and registry routes, or
   refuse the unimplemented route on the author's machine by name.
2. Collect independent compiler-produced member target ownership as well as
   the final patch inventory. Bind the actual mod and support library digests
   after compilation. Make one patch and place it only in its deterministic
   owner's package. Preserve the existing patch library descriptor format and
   loader check that the identity matches exact game and Rust builds.
3. Add a versioned group record to `crates/horizon-mod-package/src/prebuilt.rs`
   with strict parsing for the new fields; keep reading existing v1 records.
   The previous parser denies unknown fields and version != 1: older launchers
   must fail closed, not silently ignore a member requirement. Each member's
   record carries or references the same complete group commitment and its
   member identity. Validate the actual checked files, manifests, and member
   record against the commitment, not merely the metadata's own assertion.
4. In `ready::choose`, treat the group as an indivisible candidate and expose
   its union of changed bodies and line targets to normal clash/line-up logic.
   Compare each committed dependency key with both the selected group's actual
   build keys and the independent present code dependencies from the current
   manifests/resolver (`Candidate.links`), not the group's own record alone.
   On dependency, SDK or selection mismatch evict the whole group and propagate
   to consumers in the existing dependency fixed point, including compiled
   outsiders that need one of the group's libraries. Preserve actual
   `Candidate.source`; both ordinary and prebuilt-only player policies
   refuse a grouped package without a partial fallback compile. Do not let a compiled
   outsider with unknown loop bodies bypass that check. Revalidate membership
   and exact SDK after SDK re-selection, before cache reuse and before loading.
5. In `ready::libraries`, keep support/individual-mod/patch order and install
   the combined patch exactly once after every linked mod library. Reuse
   `library_record::keep/collect` and the host's exact build/hash verification;
   verify the whole package set and order before the host invokes a descriptor
   or registers any mod. No relaxation of consent, hash checks, or loader ABI.

## Authentic acceptance once the implementation exists

Use the current owned `tools/ci/ready_made_check.py` fixture and its isolated
author/player homes. Make a uniquely named second fixture (including
a distinct Cargo library name); the first fixture's
`MODIFY_EXPRESSION_VALUE` wraps `std::path::absolute(root)` in
`horizon_client::game::loading_screen::missing_resources` to add `inside`.
The second should modify a **distinct expression in that same function**
(e.g. the resource-json `is_file()` check, preserve its bool result and emit
a distinct marker). Expect the independently fixed `inside` path, marker
exactly once, and the existing HEAD/RETURN order. A separate reference
`native-build` of both sources together must give the same trace. Preserve
the current negative fixture's source-less separate-body refusal (#21);
don't turn that negative test into a permissive one.

On clean computers with genuine matching SDKs and no compiler, source-less
packages with the combined author build must use the ready route, contain
both mods and one checked combined patch, produce both effects in the
same order, and not fetch source, Rust or mixin tools. Repeat for accepted
source-bearing packages under the new strict player policy when that exists.
Mutate one member at a time (omit, disable, replace with another group's
build, stale source/library/link identity, missing/duplicate patch, wrong
platform revision or SDK). Verify named refusal **before** toolchain
setup, no partial group registration, and no unrelated ready mod lost. A third
line-only mod must compose without a compiler; a third body-changing mod
must be refused absent a complete author-combined replacement build.
Test group updates atomically and preserve standalone v1 behavior. Run both
native SDK compiler routes and each supported platform, not stable-ABI targets
by analogy. Leave genuine asset and toolchain preparation in authorized,
isolated CI; never publish game resources.

The current tests deliberately exercise only the pure contract, including a
known deterministic record vector, ordered exact-member admission, body/line
unions, stale/disabled/wrong build refusal, current dependency resolution and
source-bearing optional dependency changes, library collisions and coordinated
per-platform variants. Actual author compilation, .hmod parsing and clean
machine launch remain **unverified by the prototype**. The production code,
package-record and focused Rust tests in this draft are separate from the
authentic author/player SDK acceptance run.

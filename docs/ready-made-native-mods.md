# Ready-made native mods

A mod's author compiles a native mod once, and players install the result without Rust and without compiling. It works
for every native mod, mixins and internals included, because the package holds the libraries that a player's launcher
would have built itself. For authors: [Ship a native mod ready-made](modding/src/how-to/native-mods/021-ready-made.md).

It is not the [ABI package](native-abi-package.md). An ABI mod uses only the mod API, so one library plays on many game
builds. A ready-made build may use anything in the game, and plays on one exact game build and platform.

## In the package

A `.hmod` with `[native]` may have any number of ready-made builds beside its other files:

```text
prebuilt/<game commit>/<platform>/build.json      the record
prebuilt/<game commit>/<platform>/<library>       the client mod, its patch library, and what they load
prebuilt/<game commit>/<platform>-server/build.json   dedicated server record
prebuilt/<game commit>/<platform>-server/<library>    dedicated server mod and its dependencies
```

`crates/horizon-mod-package/src/prebuilt.rs` reads and checks them. The platforms are those of the mod SDK: Windows'
game with native mods is `x86_64-pc-windows-gnu`. `src/` may be missing when there is a ready-made build. A launcher
from before this feature refuses a package with `prebuilt/`.

`build.json` names the mod and its version, the game commit, the platform, the Rust release, the digest of the compiled
game's own record, the digest of the source, each library with its SHA-256 and role, the game functions it changes, and
the mods it links with the build of each.

Standalone client packages continue to use record version 1. Author-combined client packages use record
version 2: every member has the same ordered, exact group plan and final commitment, a
per-member compiled library and dependency identity, and the compiler's body/line inventory.
The first resolver-ordered member alone carries the shared patch and the union of changes.
The group plan also binds the files retained when source is omitted (including the manifest,
Cargo metadata and resources). The final commitment binds the actual library bytes. Launchers
which cannot read version 2 must not load it as a standalone image.

Standalone dedicated-server variants use record version 3, with the role encoded by the
`-server` slot. The `target` still names the actual Rust triple (not a new ABI). Their
`server` binding carries the complete `rustc -vV` fingerprint, the SDK's optimized
`release` profile, and the SHA-256 of the retained non-source contents. The exact SDK
record digest binds the server's features, compiler flags and file digests. The server's
link identity covers the selected SDK, full compiler, source, actual mod library SHA-256
and linked mod keys. The client and server slot for the same commit and triple coexist;
`--add` replaces only the matching slot and only for the same mod version/source.
Client v1 and v2 are unchanged. The initial supported dedicated SDKs are Linux x64 GNU
and Windows x64 GNU; there is no role or architecture fallback.

## Which build is used

`launcher/src/native_mods/ready.rs` decides for the whole set of mods. A build is used when all of this holds:

- its files match the record, and the record matches the mod, the game commit, the platform and the launcher's Rust;
- the package has no source, or the build was made from that very source;
- the mods it links are used in the very builds it was linked with;
- no other mod changes the body of the same game function.

Any other mod compiles, beside the ready-made ones. A mod that can neither be used nor compiled is left out with the
reason, as one that fails to build is. When no mod has to compile, the launcher fetches no Rust, no source and no mod tools; it
fetches the game's own libraries for mods (part of the SDK), as for every native mod.

Players who want a client installation that must never compile mod source can request
`horizon-launcher native-build --prebuilt-only` (normal package trust approval still applies).
This mode checks matching ready-made images even when the package includes source. A wrong
revision, platform, compiled SDK, linked dependency or conflicting body receives an actionable
refusal; unaffected compatible mods can still be installed under the existing dependency and
world-backup rules. When none remain, it stops rather than compiling a stock game.
It checks the actual compiled SDK before installing, bypasses the legacy compiled-build cache,
and installs validated images under a distinct build identity instead of reusing a potentially
stale installation. It also checks the SHA-256 of the actual SDK executable and every SDK
runtime library it copies against the selected SDK record, not just the cache's file lengths.
Already compatible ready images do not need today's source list to name their original
horizon-mixins tool revisions: no mod tool runs, and the installation record's
`horizon_mixins` is `prebuilt-only`. The actual SDK and image checks still apply; the game
SDK's own libraries may still need to be fetched.

This is an explicit client command, not a change to the default launcher window.

### Dedicated server without a player compiler

An author publishes a separate exact SDK role with:

```sh
horizon-launcher native-pack mods --server --output server-dist --version TAG --trust-native-code
```

Use the same source and `--add path/to/client.hmod` to retain matching client slots,
and optionally `--without-source`. The author must use the corresponding dedicated
server SDK and exact compiler. Publication checks the actual compiler inputs and full
SDK inventory before and after compiling, using a fresh work unit. The resulting
record binds both source and the files that remain when source is omitted.

A server operator installs the checked packages (including a direct .hmod path or a
folder of .hmods and projects) into a **new** export folder:

```sh
horizon-launcher native-build server-dist --version TAG --server-output /path/to/new-server \
  --prebuilt-only --trust-native-code
```

The dedicated server accepts only the matching `-server` records. An integrated
client/server installation still uses the client slot, independently of whether the
manifest says `side = "both"`, `side = "server"`, or (since SDK revision 9) `side = "both_optional"`. A client-only native package
is refused on a dedicated server. No missing image, stale compiler/SDK/profile,
wrong role, mismatched dependency or unsupported combination is retried through
Rust, a linker, or source tools in strict mode. Even without the explicit flag,
any `prebuilt/<game commit>/<platform>-server/` slot in a selected mod declares
ready-made server intent, including an empty slot, one without `build.json`, or
one for an older game commit or another platform. A valid matching server variant
can still be used; if any selected mod lacks a matching valid variant, the entire
export is refused rather than compiling, even with source present. Without server
intent or the strict flag, legacy server source projects can still compile normally.
The v1 client slot never satisfies dedicated-server admission. There is no partial
server export or instance selection: failure leaves the requested export path absent.
The executable is `horizon-engine` (`.exe` on Windows), with the verified runtime files and
`native-mods.json` identifying `target: server`, `route: ready`, and the precise
SDK/compiler/profile. Pinned SDK runtime libraries can still be fetched; any
exact-hash jar downloads still require `--allow-jar-downloads` as before.

The initial server format is standalone. It does not support author-combined
`--together` server groups, or a set mixing an intended server-ready variant with
source-only builds, and explicitly refuses them rather than silently compiling or
partially exporting. Existing client author groups are unaffected.

## Changes to one game function

A game function that can be changed is called through one cell, and one address fits in it. Mods compiled
together share one patched copy of the function. Mods compiled apart each bring their own, so:

- **`HEAD` and `RETURN` rows are links.** Each is a small function that runs the helper and calls the next one. The
  libraries only announce their links. Before any mod code runs, the host joins them in order
  (`crates/horizon-mod-vocab/src/line_up.rs`) and puts the first one into the cell.
- **Every other row changes the body**, and so does a `HEAD` or `RETURN` that needs the body: one with `$local` bindings, a parameter
  the function moves or takes apart, or a published loop. There can be one changed body per function, at the end of the line. When two mods
  need one, the launcher compiles the two together; without the source of both it leaves one out.

The order is the one horizon-mixins gives the same rows compiled together, so a mod behaves the same either way:
`RETURN` rows around `HEAD` rows, then `load_before`, then the higher `priority`, then the mod's id, then the row's id.
The rule for authors is in [Mixins](modding/src/concepts/native-route/2-mixins.md#with-other-mods).

A game from before the line-up has no `line_up.rs` in its source. There a mod's links are part of its body copy, and one
mod per function can be ready-made.

### Author-combined patches

Authors of a coordinated set can run `horizon-launcher native-pack MODS --output NEW_DIR
--together --trust-native-code` (optionally `--without-source`). The complete selected native
set, including linked code dependencies, is built once against an exact client SDK. The
existing compiler orders and combines its body/line changes; no separate patch is built on
the player. Both direct SDK and Registry compilation use the same group contract. The author
needs a SDK with line-up support and at least one actual changed body; no unsupported older
SDK or API-only group is silently published.

Distribute **all** the resulting individual .hmods together. A group is not a multi-mod .hmod
or a new trust grant. Matching source-bearing and source-less group packages are admitted
only as a complete ordered set, including the exact compiled SDK, linked libraries, group
commitment and current dependency selection. A missing, disabled, mismatched or filtered
member refuses the group together in both normal and strict client policies, never
partially compiles it. Unknown or malformed group formats fail closed. A separate body
on the same target cannot be installed beside the group; line-only outsiders remain
compatible with the normal line-up. Author output uses a new directory, staging the
checked packages before publishing the set. `--add` accepts prior variants only if
all members of each exact game/platform slot are represented, with the same ordered
inputs; replacing a variant publishes the whole slot. Removing only the record but
leaving prebuilt files is refused; if *all* ready data are deliberately stripped from a
source-bearing archive, what remains is an ordinary source project. A surviving group
peer still refuses its absent ready member, and strict mode refuses any missing ready
image.


## Trust

A ready-made build is a program that runs with the player's rights, as a native mod compiled from source is. The launcher
asks the same approval for it. It can't show that a library was really made from the source beside it.

## Checks

- `cargo test -p horizon-mod-vocab --lib line_up` and `launcher/src/native_mods/ready_tests.rs`: the order and the choice.
- `horizon-stage`'s `changes_compiled_apart_run_in_line_around_one_body` (daily): real libraries, compiled apart.
- `.github/workflows/ready-made-mods.yml`: the real game and launcher on Linux and Windows. One computer packs the
  mods of `tools/ci/ready-made-check/`; another, without Rust or a C compiler, installs and starts them, with and without
  source in the packages. The same mods compiled together must give the same order.
- The strict client option has focused Rust policy/selection, CLI and isolation tests. On a
  clean runner with the authentic SDK and packages from that workflow, run
  `python tools/ci/prebuilt_only_check.py LAUNCHER SDK PACKAGES` to test both package forms,
  SDK/missing-image refusal with bundled source, an all-refused set, stale installation repair,
  and an offline source-less fixture whose historical tool pin is deliberately changed without
  changing the actual ready image.
- Standalone dedicated-server v3 has focused package, CLI, role selection, archive,
  exact compiler/SDK identity and final export checks. For actual author/player acceptance,
  build separate authentic client and dedicated SDKs from the same exact commit
  (`tools/prebuilt_game.py build client-sdk` and `tools/prebuilt_game.py build server-sdk --server`).
  Run `python tools/ci/prebuilt_server_check.py pack LAUNCHER client-sdk server-sdk packages`
  on the author runner, then `python tools/ci/prebuilt_server_check.py play LAUNCHER client-sdk
  server-sdk packages` on a clean player runner without Rust or compilers. This exercises
  both archive forms, mixed-role variants, real headless dedicated/client startup markers,
  and refusal without compilation/export; the fixture stops at intentionally absent
  prepared game files, so it is not a gameplay, integrated-server tick, save or FPS test.
  In the existing ready-made mods workflow, select `server=true`, leave `sdk_run`
  empty and set `macos=false`. The optional dedicated SDK legs share the same fresh
  client SDK and launcher jobs as the ordinary checks; on Linux the author also
  provides the clean player's network guard. Authentic SDK/game execution is still
  required; focused tests alone are not that evidence.

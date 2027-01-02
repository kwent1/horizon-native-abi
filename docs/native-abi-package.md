# Ready-made native mods in a `.hmod`

Experimental. A mod author compiles a native mod once for each platform and ships the libraries in one `.hmod`. The
player's game opens it without Rust, Cargo or a build. The libraries speak the
[generated native bridge](../crates/horizon-mod-native-bridge/README.md), so one package works on every game build
the bridge is compatible with.

To make a mod of this kind, start with [the guide for authors](native-abi-guide.md).

Only a game built with `--features generated-native` opens these packages, and only those it is told to open. The
launcher installs them once the player allows the exact file ([Install a package](#install-a-package)). The mod
registry and ordinary games refuse them (see [Who opens it](#who-opens-it)).

## What is in the file

A `.hmod` is a zip:

```text
horizon-mod.toml                      the manifest, with [abi]
abi.json                              which libraries are inside, and their SHA-256
abi/x86_64-pc-windows-msvc/mod.dll    one folder for each platform
abi/x86_64-unknown-linux-gnu/mod.so
abi/aarch64-apple-darwin/mod.dylib
LICENSE, README, NOTICE, ...          the project's notices, always packed
assets/ data/ icon.png                content, under the rules of any other mod
Cargo.toml src/ ...                   the source, only when the author chooses to include it
```

Any other file is refused. So is a library anywhere else, or an executable file under another name.

The platforms are `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`,
`aarch64-unknown-linux-gnu`, `x86_64-apple-darwin` and `aarch64-apple-darwin`. A package needs at least one.

### The manifest

It is an ordinary [`horizon-mod.toml`](modding/src/reference/manifest.md) with one more table:

```toml
id = "my_mod"
name = "My mod"
version = "1.0.0"
api = "0.2"
side = "client"
license = "All Rights Reserved"
capabilities = ["registries"]

[abi]
bridge = 1
```

`bridge` is the revision of the native bridge, which is 1 today. A mod with `[abi]` uses the mod API only, so it has no
`[native]`, `[wasm]`, `[[internals]]`, `[[jar]]` or `builtin`. Its side follows the ordinary manifest:
`client` is local to the player's game, `server` runs on a dedicated or integrated server without requiring joining
clients to carry it, and `both` is required on both installations. To declare `both_optional`, use SDK v9 or later:
the mod can run on either installation without requiring the other to have it. Existing packages using the original
sides do not need rebuilding for this change. Neither `server` nor `both_optional` may declare registry content
that every client needs. A `server` mod must not listen to client-only hooks or send required payloads to clients;
a `both_optional` mod may use client hooks, but its typed payloads must be optional in both directions.
See [mod sides and joining](modding/src/how-to/content-mods.md) for the full rules.

A mod that reads or writes the player's clipboard adds `clipboard = true` under `[abi]`. Without it a read answers
`None` and a write `false`. With it the game's own rule stays: only while a key, mouse or typed-text event is handled.

Each library is compiled with the identity of these exact bytes, comments and line endings included. Finish the
manifest first. Changing it afterwards means compiling every library again.

### `abi.json`

`cargo horizon-mod pack-abi` writes it:

```json
{
  "version": 1,
  "manifest_sha256": "<64 hex digits>",
  "libraries": {
    "x86_64-pc-windows-msvc": { "sha256": "<64 hex digits>" }
  }
}
```

It is separate from the manifest because a library can't contain its own digest. A platform's path in the zip is fixed,
so the record names no paths.

## Make a package

The mod is a library crate that exports `hooks()`, as `#[mod_api::horizon_mod]` makes it. Its `Cargo.toml` names the
Horizon build whose SDK it uses:

```toml
[package.metadata.horizon]
sdk = "<the build's full commit id>"

[dependencies]
mod_api = { package = "horizon-mod-api", path = ".horizon/sdk/api/crates/horizon-mod-api" }
```

`.horizon/` is made for you: keep it out of Git. The builds published so far have an SDK without the bridge, and
`native-pack` says so. Until one with it is out, depend on `horizon-mod-api` in a checkout of this repository, by path,
or on this repository with `git`.

A mod that already has a `[native]` manifest keeps it, and gets a second file, for example
`abi.toml`.

One command compiles the mod and packs it:

```sh
horizon-launcher native-pack ../my-mod --output ../packages --trust-native-code
```

- It takes a mod's folder, a folder of mods, or a manifest file, such as `../my-mod/abi.toml`. Mods with `[native]` are
  made by the same command.
- It uses the launcher's own Rust, which it downloads the first time. On Linux and macOS it needs the system's C
  compiler as well.
- `--trust-native-code` allows the mod's code and that of its crates to run on your computer: compiling a crate runs its
  build scripts and macros.
- It downloads the SDK of the build that `Cargo.toml` names, checks its signature, and puts it in `.horizon/sdk/api`. It
  does so once for each build, and works offline after that.
- The bridge comes from beside the `horizon-mod-api` the mod depends on: the SDK's, or one by path or from Git. The mod's `Cargo.lock`
  decides the versions of its crates.
- The result is `<id>.hmod` with a library for your platform. For more platforms, run it on each, and give the later
  ones the earlier package: `--add ../from-linux/my_mod.hmod`. The manifest has to be the same file everywhere.
- The source goes in, for players to read, unless you add `--without-source`.
- Your own folders' names stay out of the library.

### Compile and pack by hand

1. On each platform, from the root of this checkout, make the entry crate and compile it:

   ```sh
   python tools/native_bridge.py wrap ../my-mod ../my-mod/abi.toml ../entry
   cargo build --release --manifest-path ../entry/Cargo.toml --target-dir ../entry-target
   ```

   The library is `horizon_native_entry.dll`, `libhorizon_native_entry.so` or `libhorizon_native_entry.dylib` in
   `../entry-target/release/`.

2. In the mod's folder, pack the libraries together. Leave out the platforms you haven't compiled:

   ```sh
   cargo horizon-mod pack-abi --manifest abi.toml \
     x86_64-pc-windows-msvc=../built/horizon_native_entry.dll \
     x86_64-unknown-linux-gnu=../built/libhorizon_native_entry.so
   ```

   The package is `target/horizon-mod/<id>.hmod`. The command compiles nothing, and reads the file back before it says
   it is built. Without `--manifest` it takes the folder's `horizon-mod.toml`.

`cargo horizon-mod` here is the one of this checkout: `cargo run -p cargo-horizon-mod --manifest-path <checkout>/Cargo.toml -- pack-abi ...`
runs it without installing.

### Linux

A Linux library needs at least the glibc of the computer it was compiled on, so compile on an old distribution.

### macOS (experimental)

macOS packages use the same format and loader. GitHub's Macs load a test package, but no full game on a Mac has run one yet. Please run the smoke test below on yours and report its evidence.

- Apple Silicon and Intel are two platforms, `aarch64-apple-darwin` and `x86_64-apple-darwin`. Compile the library once
  for each with `--target` and pack both. Universal binaries are refused.
- Apple Silicon loads signed code only. Rust's linker signs the library ad hoc, which is enough. Changing the file
  afterwards, with `strip` for example, breaks the signature: run `codesign --force --sign - <library>` before
  `pack-abi`. The package check finds a missing signature, not a broken one.
- `MACOSX_DEPLOYMENT_TARGET` sets the oldest macOS the library runs on.
- A game signed with a Developer ID and the hardened runtime loads only libraries of the same developer, unless it has
  the `com.apple.security.cs.disable-library-validation` entitlement. Horizon's signed releases don't have it. Games you
  build yourself and ad hoc signed ones aren't affected.

#### Full-game smoke test on a Mac

Use a Mac with previously prepared, private game resources from your own official Minecraft installation
([run from a checkout](native-client.md#run-from-a-checkout)). The hosted loader checks do not replace
running this test. Use a native Rust toolchain for the Mac you are testing (not an emulated one),
and Python 3.11 or newer. From this checkout:

```sh
repo="$PWD"
work="$(mktemp -d)"
build="$repo/target"
target="$(rustc -vV | sed -n 's/^host: //p')"
cargo build --locked --release --target-dir "$build" -p horizon-mod-native-bridge --features guest --example package_probe
cargo build --locked --release --target-dir "$build" -p cargo-horizon-mod
cargo build --locked --release --target-dir "$build" -p horizon-game --features generated-native
(cd "$work" && "$build/release/cargo-horizon-mod" pack-abi \
  --manifest "$repo/crates/horizon-mod-native-bridge/examples/shared/package.toml" \
  "$target=$build/release/examples/libpackage_probe.dylib")
python3 tools/native_abi_game_smoke.py "$build/release/horizon-client" \
  "$work/target/horizon-mod/bridge_package.hmod" "$repo/.local/horizon-client/26.4.1" "$work/game-smoke"
```

The run opens a fresh offscreen world (seed 1), requires 1,500 rendered world frames, and checks
the game's advertised ABI target, the exact package and library hashes, the successful
`generated-native id=bridge_package` load and both probe callbacks (`client_setup` and
`client_tick_post`). Packages, resources, saves and the raw game log remain local;
share only the path-free `$work/game-smoke/evidence.json` on success, not the raw log or any
Mojang files. The script refuses an existing run directory and never downloads game data.
Its harness tests run on the free CI runners without resources; they do not prove a Mac game run.
The [opt-in Mac workflow](../.github/workflows/native-abi-mac-game.yml) also tests the real game on a
free native ARM64 Mac for the platform PR, ABI integration batches or manual runs. It stages only
checksummed official inputs in private runner scratch (no sound/music objects) after all builds,
publishes only the path-free smoke evidence on success, and never uploads or caches the input data,
game binaries, prepared resources, saves, screenshots or raw logs.

[launcher-abi-game.yml](../.github/workflows/launcher-abi-game.yml) starts the same game through the launcher, on
Linux and Windows computers without Rust: `tools/launcher_abi_game.py` prepares the version, adds the mod with
`mods add-file`, presses Play and checks the same lines in the log, then switches the mod off in the launcher and plays
again without it. It uses the launcher's [developer offline mode](launcher-commands.md), so it needs no account, and it
stages the official inputs as the Mac workflow does.

### Licences and source

Files at the top of the project whose names start with `README`, `LICENSE`, `LICENCE`, `COPYING` or `NOTICE` always go
in. That covers an All Rights Reserved mod: its licence travels with it, and its source stays out.

`native-pack`, and `pack-abi` with `--with-source`, add `Cargo.toml`, `Cargo.lock`, `build.rs` and the `.rs` and `.toml`
files in `src/`, for players to read. Nothing compiles it on the player's computer. `native-pack --without-source`
leaves it out: use that for a mod whose source you don't publish. A compiled library still holds names and text from
its source, such as panic messages with file paths. If you compile by hand, use `--remap-path-prefix` to keep the paths
of your computer private.

## Install a package

In the launcher, for a Horizon instance whose game opens these packages, do one of these for client-only packages:

- drop the `.hmod` on the window, or choose **Add a file** on Home's Installed mods;
- put it into the instance's `horizon-mods/` folder, as with a Java jar: the launcher finds it there and asks;
- add the link of a GitHub release that holds it (**Add from GitHub** on the Mods page);
- `horizon-launcher mods add-file my_mod.hmod --trust-native-code`.

Before anything is installed, the launcher checks the package and asks. The question names the mod with its id, its
version, author, source, platform and SHA-256, whether it may use the clipboard, and that it runs with the player's
rights. Nobody at Horizon has checked it. No Rust, compiler or build is needed.

The answer is for exactly that file:

- An update asks again. Until it is allowed, the installed version keeps running.
- **Go back to {version}** in the mod's menu, or `mods rollback <id>`, returns to the version before the last update.
  That one was already allowed, so it doesn't ask. The launcher keeps two versions.
- Allowing one never allows mods that are built on the computer, or the other way round.
- **Settings > Storage > Native mods > Turn off** takes every permission back and switches these mods off.

Packages are kept in `horizon-abi-mods/<id>/<sha256>.hmod` in the instance's folder, with `mod.json` naming the current
and the previous one. `horizon-mods.txt` turns a mod on and off, as for any other.

At every start the launcher asks the game which platform and bridge revisions it opens (`content.native_abi` in
[`--launch-api`](api/content.md#what-a-build-loads)), so an x86-64 game on Windows on ARM or Apple Silicon gets the
x86-64 library. It then compares each package with the SHA-256 the player allowed. A mod that was changed, isn't
allowed, has no library for this game or needs a mod that is missing stays out. The game starts without it, and the
mod's row says why. The others go to the game together, which orders them as in
[Several mods](#several-mods).

Released Horizon versions are built without `generated-native`, so there the launcher says that the version can't open
these mods.

## Run a package without the launcher

Build the game with the feature and give it the absolute path of the `.hmod`:

```sh
cargo build --release -p horizon-game --features generated-native
HORIZON_EXPERIMENTAL_NATIVE_C=/path/to/my_mod.hmod target/release/horizon-client ...
```

The game's data has to be prepared first. `horizon-prepare --prepare` needs a full JDK 25, not only a Java runtime.
A server or two-sided package can be handed to the experimental loader in the same way on a dedicated server or a
client with an integrated server. The launcher currently accepts only client-only packages. A dedicated server
refuses a client-only package before it unpacks or executes any library code.

**Only open packages you trust.** A library runs with all your rights from the moment it loads, before any
compatibility check. SHA-256 shows that a file is damaged or changed. It doesn't show who made it.

At startup the game:

1. checks the zip's layout, the manifest, that the manifest is the one the package was made with, and the installation side;
2. takes the library for its own platform, and checks its SHA-256 and file type;
3. writes it to `.horizon-abi-cache/<sha256>/` in the game folder, because the system loads libraries from files. A
   library already there is compared with the package's and replaced if it differs;
4. loads it, then compares the bridge revision, the manifest identity and the signatures of the calls;
5. adds the mod, with its content read from the `.hmod`.

A package that fails in any step is left out, with the reason in the console and on the Mods page, and the game starts
without it. A path that is wrong stops the start. The cache may be deleted while the game is closed. Old versions
of a mod's library stay in it until then.

### Several mods

Separate the paths as in `PATH`: `;` on Windows, `:` elsewhere.

```sh
HORIZON_EXPERIMENTAL_NATIVE_C=/mods/first.hmod:/mods/second.hmod target/release/horizon-client ...
```

- **Order.** An event goes to the listener with the highest `priority` first. Equal ones follow the mods' dependencies,
  then the order of the paths. Each listener gets the event as the one before left it.
- **Cancelling.** A cancelled event skips the listeners after it, except those marked `receive_cancelled`, which can
  bring it back. This is the order of every Horizon mod: native, WebAssembly and packaged mods share one list.
- **What a mod sees.** `mods()` names every mod of the game in that order, from registration on.
- **A mod that can't load** is left out. So is a mod that needs it, by its manifest's dependencies. The same id twice
  keeps the first. A file that isn't a readable package is named in the console only, since it has no id for the Mods page.
- **A mod that fails later**, by a panic or a wrong answer, is stopped until the game restarts, and the Mods page says so.
  The event it failed in goes on as if it hadn't heard it. What it did before stays, such as a changed setting, and what
  it registered answers with the default. The other mods go on.
- **Switching a mod off and on** works as for any mod: in the launcher, or with a line in `horizon-mods.txt`. While the
  game runs a library stays loaded, so replacing one takes a restart.
- **Mods don't call each other.** Each library has its own copy of the SDK and its own memory. They meet in the game's
  events, registries and capabilities.

### Messages

| Message | What to do |
| --- | --- |
| `the mod has no library for this platform (...); it has ...` | The author has to compile it for that platform |
| `the library for ... doesn't match its SHA-256` | The file is damaged or changed: download it again |
| `horizon-mod.toml changed after the package was made` | Compile and pack again with the new manifest |
| `the library for ... is not a ... library` | The author gave the file under the wrong platform |
| `the library for ... has no code signature` | The author has to sign it ([macOS](#macos-experimental)) and pack again |
| `the mod is newer than this game (ABI revision ...)` | Update the game |
| `the native transport changed since the mod was built`, `the mod is too old for this game` | Compile the mod again with this game's SDK |
| `the mod is made for native bridge N; this Horizon has 1` | The mod and the game are of different bridge revisions: update the older one |
| `native bridge descriptor mismatch: ...` | The library was compiled with another manifest, or for another platform or bridge: compile it again |
| `this game changed or removed ... since the mod was built` | The mod uses a call that is different now: compile it against this game's SDK |
| `a client-only native mod cannot run on a dedicated server` | Leave the client-only package off the server |

### Older mods

A newer game loads a library compiled against an earlier version of the mod API, without compiling it again. It works
as long as the calls the mod uses are the same. If some of the API's calls changed or are gone, the game's log names them
when the mod loads. The mod runs, and is stopped only if it makes one of them. A mod newer than the game is refused.

## Who opens it

`horizon_mod_package::Package::read`, which the launcher, the registry checks, the Mods page and ordinary games use,
refuses a package with `[abi]` and says why. Those places call every mod without `[native]` and `[wasm]` a content mod
with "no program code", and install it without asking. Native code must not arrive that way. Horizon versions from
before this format refuse it as well, since they don't know the `[abi]` field.

The one reader is `horizon_mod_package::abi::AbiPackage`. A launcher that installs these packages has to call it by
name, and ask the player before it turns one on. Horizon's launcher does both in `launcher/src/abi_mods.rs`.

## If a mod doesn't fit

There is no silent fallback. The game doesn't try another package or build the source. The other routes stay as they were:

| The mod needs | Route |
| --- | --- |
| The mod API on the client or server, compiled once | This package (server and both-side packages through the experimental loader) |
| Mixins, internals, bridges, added state | [Pinned native mod](modding/src/how-to/native-mods.md), built for one game build |
| Blocks, items, textures and data only | [Content mod](modding/src/how-to/content-mods.md) |

[The method inventory](../prototype/coverage.tsv) lists what the bridge supports, method by method.

## Move an existing mod

1. Remove what the bridge doesn't have: `[native]` tables, internals, and calls marked unsupported,
   excluded or denied in the inventory.
2. Write the `[abi]` manifest beside the old one. Keep `id` the same, so settings and dependencies still find the mod.
3. Make and run a package as above. The same Rust source can go on building as a pinned native mod.

## Limits

- The mod registry doesn't list these mods yet. Updates come from GitHub releases or a new file.
- Launcher installation is client-only. Server and both-side packages use the explicit experimental loader.
- macOS is experimental until a full game there has run a package.
- The older test folder with `native-bridge.json` still works on Windows and is unchanged.

## Working on the format

| Part | Where |
| --- | --- |
| Reading, packing, unpacking | `crates/horizon-mod-package/src/abi.rs` |
| Loading in the game | `crates/horizon-mod-host/src/native_c/package.rs` |
| `native-pack` | `launcher/src/abi_mods/pack.rs` |
| `pack-abi` | `crates/cargo-horizon-mod/src/abi.rs` |
| Installing, permission, choosing the library | `launcher/src/abi_mods.rs`, its window in `launcher/src/ready_mods.rs` |

```sh
cargo test --locked -p horizon-mod-package --lib abi
cargo test --locked -p cargo-horizon-mod --bin cargo-horizon-mod abi
python tools/test_native_bridge.py
python tools/native_abi_package.py
cargo test --locked --manifest-path launcher/Cargo.toml --lib abi_mods
python tools/launcher_abi_mod.py build /tmp/abi && python tools/launcher_abi_mod.py check /tmp/abi
# With mods that have nothing but the SDK. Its API source is made on Linux.
python tools/sdk_api_source.py build /tmp/api && python tools/sdk_api_source.py archive /tmp/api /tmp/api-source.tar.xz
python tools/launcher_abi_mod.py build --sdk /tmp/api-source.tar.xz /tmp/abi-sdk
```

`native_abi_package.py` compiles six small mods to real libraries, packs them and loads the `.hmod` files with the
game's loader. It runs one alone, then three together, and lets one of the three fail. The two sided fixtures also
exercise independent expected values in the ordinary game-allocator host, then compare against the game's exact pinned
Rust SDK with both routes in a matching `system-allocator` host. This checks their registered network channels, replies,
HUD/render dispatch, saved data after reopening, successful and refused reloads, and shutdown on isolated dedicated and
integrated test hosts. The dedicated package runs refuse a client-only package without stopping the other mods.
These tests do not open a full graphical game. `launcher_abi_mod.py check`
refuses to run where Rust is on the `PATH`. It installs, updates, rolls back and removes mods with the real launcher, one
and two at a time, and loads them with the game's loader each time. It doesn't start a whole game, which needs
Minecraft's files and an account.

A change that an older game can't read needs a new `version` in `abi.json` or a new `bridge`. Both are checked before any
library is unpacked. Adding a platform needs neither: older games look only for their own.

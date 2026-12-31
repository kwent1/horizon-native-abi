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
prebuilt/<game commit>/<platform>/<library>       the mod, its patch library, and what they load
```

`crates/horizon-mod-package/src/prebuilt.rs` reads and checks them. The platforms are those of the mod SDK: Windows'
game with native mods is `x86_64-pc-windows-gnu`. `src/` may be missing when there is a ready-made build. A launcher
from before this feature refuses a package with `prebuilt/`.

`build.json` names the mod and its version, the game commit, the platform, the Rust release, the digest of the compiled
game's own record, the digest of the source, each library with its SHA-256 and role, the game functions it changes, and
the mods it links with the build of each.

## Which build is used

`launcher/src/native_mods/ready.rs` decides for the whole set of mods. A build is used when all of this holds:

- its files match the record, and the record matches the mod, the game commit, the platform and the launcher's Rust;
- the package has no source, or the build was made from that very source;
- the mods it links are used in the very builds it was linked with;
- no other mod changes the body of the same game function.

Any other mod compiles, beside the ready-made ones. A mod that can neither be used nor compiled is left out with the
reason, as one that fails to build is. When no mod has to compile, the launcher fetches no Rust, no source and no mod tools; it
fetches the game's own libraries for mods (part of the SDK), as for every native mod.

A dedicated server export always compiles.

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

## Trust

A ready-made build is a program that runs with the player's rights, as a native mod compiled from source is. The launcher
asks the same approval for it. It can't show that a library was really made from the source beside it.

## Checks

- `cargo test -p horizon-mod-vocab --lib line_up` and `launcher/src/native_mods/ready_tests.rs`: the order and the choice.
- `horizon-stage`'s `changes_compiled_apart_run_in_line_around_one_body` (daily): real libraries, compiled apart.
- `.github/workflows/ready-made-mods.yml`: the real game and launcher on Linux and Windows. One computer packs the
  mods of `tools/ci/ready-made-check/`; another, without Rust or a C compiler, installs and starts them, with and without
  source in the packages. The same mods compiled together must give the same order.

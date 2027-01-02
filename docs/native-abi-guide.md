# Make a ready-made native mod

A guide for mod authors. You compile your mod once for each platform. Players put one `.hmod` file in and play: no
Rust, no compiler, no waiting for a build. The same file keeps working on later game builds, as long as the calls your
mod uses stay the same.

This is experimental. Released Horizon versions don't open these mods yet: you need a game built with
`--features generated-native`. [Ready-made native mods in a `.hmod`](native-abi-package.md) describes the file format,
what the game does with it and every message.

- [Does my mod fit?](#does-my-mod-fit)
- [What your mod can use](#what-your-mod-can-use)
- [Make one](#make-one)
- [Test it](#test-it)
- [Move an existing mod](#move-an-existing-mod)
- [New versions of your mod and of the game](#new-versions-of-your-mod-and-of-the-game)
- [Licence and source](#licence-and-source)
- [When something goes wrong](#when-something-goes-wrong)
- [Working on a mod day to day](#working-on-a-mod-day-to-day)

## Does my mod fit?

| Your mod | Use |
| --- | --- |
| uses `mod_api` only | **a ready-made native mod**, this guide |
| has `[[native.*]]` tables (mixins, loops, bridges) or `[[internals]]` | [a pinned native mod](modding/src/how-to/native-mods.md), compiled for one exact game build |
| comes from someone players have no reason to trust with their computer | [WebAssembly](modding/src/how-to/wasm-mods.md): it runs in a sandbox |
| has no code, only blocks, items, textures or data | [a content mod](modding/src/how-to/content-mods.md) |

All of them can run in one game together. They share one order of events, and none of them has to know what kind the
others are. Your source can also be built in more than one way: the hooks are the same for all three kinds of code
mod.

`side` in the manifest is where the mod runs: `client` on the player's side, `server` on a dedicated server and in
singleplayer worlds, and `both` on both installations when players need the mod to join. SDK revision 9 also
supports `both_optional`: it may run on either installation without requiring the peer to install it. It cannot
declare registry content that every client must have or require a typed payload in either direction. Existing
mods need not be rebuilt to keep their existing side. The launcher installs only client mods so far. Start the
other sides by hand, as in [Test it](#test-it).

There is no silent fallback. If a ready-made mod doesn't load, the game says why and starts without it. It doesn't
compile your source or look for another version.

## What your mod can use

Everything you write against `mod_api`: hooks, `Host` calls, events, registries, handlers and items your mod gives the
game. [The method inventory](../prototype/coverage.tsv) lists each method with its state, and
[native-coverage.toml](../crates/horizon-mod-api-gen/native-coverage.toml) says why something is not in it. Being in the
list means the call is generated and compiled. Not every one of them has been run in a real game, so test what you use.

What is different from a mod compiled with the game:

- **Your library is on its own.** It has its own copy of the SDK and its own memory. Another mod can't call its Rust
  functions, and `static` values are not shared. Mods meet through the game: events, registries and capabilities.
- **Things the game lends you belong to the thread you got them on.** Using one elsewhere panics. Dropping it anywhere
  is fine.
- **Handlers run on the thread that gave them**, unless their trait is `Send + Sync`: those can be called on any thread.
- **Don't build with `panic = "abort"`.** A panic normally stops your mod only. With `abort` it ends the game.
- **The clipboard has to be asked for**: `clipboard = true` under `[abi]`. Without it a read answers `None` and a write
  `false`.
- **The renderer's own `wgpu` objects** (`horizon-mod-render`) are not part of the ABI. Use the drawing calls of
  `mod_api`.

## Make one

You need this repository checked out beside your mod's folder, and Rust for your own editing and checking.

**1. The mod.** An ordinary library crate:

```toml
# Cargo.toml
[package]
name = "hello-chat"
version = "1.0.0"
edition = "2024"

[dependencies]
horizon-mod-api = { path = "../horizon-native-abi/crates/horizon-mod-api" }
```

```rust
// src/lib.rs
use mod_api::{ClientChatReceivedEvent, ClientHost, Flow, Hooks, Text};

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    /// A line arrives in the chat: put a star in front of it.
    fn client_chat_received(
        &self,
        _: &mut dyn ClientHost,
        event: &mut ClientChatReceivedEvent,
    ) -> Flow {
        *event.message = Text::literal(format!("* {}", event.message.plain()));
        Flow::Continue
    }
}
```

`#[mod_api::horizon_mod]` makes the public `hooks()` function that the next step needs. There is no C code to write and
nothing to list by hand.

**2. The manifest**, `horizon-mod.toml` beside `Cargo.toml`:

```toml
id = "hello_chat"
name = "Hello chat"
version = "1.0.0"
description = "Puts a star in front of every chat line."
authors = ["You"]
license = "MIT"
api = "0.2"
side = "client"
capabilities = ["registries"]

[abi]
bridge = 1
```

Finish it before you compile. Every library carries the identity of these exact bytes, so after a change, even of a
comment, all of them have to be compiled again.

**3. Make the package**, from the mod's folder:

```sh
horizon-launcher native-pack . --output dist --trust-native-code
```

This compiles the mod with the launcher's own Rust and writes `dist/hello_chat.hmod`, the one file you publish.
`assets/`, `data/` and `icon.png` of the mod's folder are packed with it. The option allows the mod's code, and that of
the crates it uses, to run on your computer while they compile. On Linux and macOS you need the system's C compiler.
Until a released launcher has the command, compile it from this repository: `cargo build --release` in `launcher/`.

**4. Add the other platforms.** The library is for the kind of computer it was made on. Run the command on each platform
with the same manifest file, and hand each run the package of the one before:

```sh
horizon-launcher native-pack . --output dist --trust-native-code --add from-linux/hello_chat.hmod
```

Linux libraries need at least the glibc of the computer they were made on, so use an old distribution. For Macs read
[macOS](native-abi-package.md#macos-experimental). You can also do the steps yourself with Cargo:
[Compile and pack by hand](native-abi-package.md#compile-and-pack-by-hand).

## Test it

First without a game: `mod_api::testing` has a [`FakeHost`](modding/src/concepts/testing.md) for unit tests. They run
your mod inside the test, not as a library.

Then in a game that opens these mods. In the launcher, drop the `.hmod` on the window and allow it
([Install a package](native-abi-package.md#install-a-package)). Or start a game from this repository:

```sh
cargo build --release -p horizon-game --features generated-native
HORIZON_EXPERIMENTAL_NATIVE_C=/full/path/hello_chat.hmod target/release/horizon-client
```

In PowerShell, set the variable with `$env:HORIZON_EXPERIMENTAL_NATIVE_C = "C:\full\path\hello_chat.hmod"` first. The
path has to be a full one. To start several, separate them as in `PATH`. The game needs
[prepared Minecraft files](native-client.md).

Look for this line in the console. Without it your mod is not running, even if the game is:

```text
generated-native id=hello_chat package=... sha256=... entry_us=...
```

Before you publish, check these as well:

- switch the mod off and on again in the launcher or in `horizon-mods.txt`, press F3+T, and quit from a world;
- start it together with other mods, some that listen to the same events;
- start the file on every platform it has a library for.

## Move an existing mod

**From a pinned native mod.** The source stays the same if it uses `mod_api` only.

1. Remove the `[native]` table, all `[[native.*]]` tables, `[[internals]]` and `[[jar]]`. If you can't do without
   them, stay with the pinned kind: this ABI has no mixins on purpose, because they depend on one game build.
2. Add `[abi]` with `bridge = 1`. Keep the `id`: settings, key bindings and other mods' dependencies find the mod by it.
3. Look for what crossed between mods as Rust: calls into another mod's crate, or a shared `static`. Replace it with
   events, registries or [capabilities](modding/src/concepts/capabilities.md).

To go on publishing the pinned kind too, keep its manifest and put this one beside it as `abi.toml`. Give
`native-pack` that file instead of the folder.

**From WebAssembly.** Remove `[wasm]` and add `[abi]`. The hooks stay. The limits on time and memory are gone, and so is
the sandbox: players have to trust you with their computer.

**From a Java mod.** Start with the porting skill in `.claude/skills/port-mod-to-horizon`, then come back here.

**Is it the ABI's fault or the mod's?** Build the same source as a pinned mod. If the error is there too, it is in the mod.
If it isn't, [report it](https://github.com/kwent1/horizon-native-abi/issues) with both logs.

## New versions of your mod and of the game

- **Your mod.** Raise `version`, compile every platform again, pack, publish the new file.
- **The game gets newer.** Nothing to do. New calls and hooks don't disturb a compiled mod.
- **A call you use changed or was removed.** The game names it in the log when your mod loads, and stops the mod if it
  makes the call. A hook that changed is refused at the start. Compile against the new SDK and publish.
- **The game is older than the SDK you compiled with.** It refuses the mod: `the mod is newer than this game`. Compile
  with the oldest SDK that has what you need.

## Licence and source

- `LICENSE`, `COPYING`, `NOTICE` and `README` files in the mod's folder are always packed.
- Your source is packed too, for players to read. Nothing compiles it. `--without-source` leaves it out.
- An All Rights Reserved mod can ship as a library alone: use `--without-source`, write
  `license = "All Rights Reserved"` and add the licence file.
- A compiled library still contains text from your source, such as panic messages. The names of your own folders are
  left out.
- Check that the licences of the crates you use allow you to give out a compiled copy, and add their notices.

## When something goes wrong

The game's console and log name the mod and the reason. On the Mods page the mod's row shows it as well.

| You see | It means |
| --- | --- |
| no line with `generated-native id=` | The mod was left out: the reason is in the lines before. Or the game was built without the feature, or the variable is not set |
| a message about the package | See [Messages](native-abi-package.md#messages) |
| "it stopped after an error" on the Mods page | The mod panicked or answered wrongly. The log has the panic's text. It stays off until the game restarts, and the others go on |
| the game itself is gone | Unsafe code, `panic = "abort"` or a stack overflow in some native mod. A library runs inside the game, so nothing can catch these |

For a report, add the log, the `.hmod` and its SHA-256 from the `generated-native` line, and the version of the game.

A panic shows more with `RUST_BACKTRACE=1`. To see names instead of addresses, compile with
`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`.

## Working on a mod day to day

- `cargo check` in the mod's folder is the fastest loop. It needs neither a game nor a package.
- Replacing a library takes a restart of the game. Turning the mod off and on keeps the old one.
- Compile all platforms on a build service, with the same commit and the same manifest file. Make sure Git doesn't
  change line endings of the manifest: `horizon-mod.toml -text` in `.gitattributes`.
- Performance: a call into the game costs more than a Rust call. Ask once for a batch, such as all entities in an area,
  instead of once for each. [How to measure](../crates/horizon-mod-native-bridge/README.md#reproduce-the-comparison).

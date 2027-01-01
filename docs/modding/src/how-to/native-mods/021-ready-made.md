# Ship a native mod ready-made

Compile your native mod once, and players install it like any other file: they download it, turn it on and play.
Their computer needs no Rust and compiles nothing. Mixins, support modules, bridges and declared internals all work,
because the file holds the same libraries a player's launcher would have built.

## Make the file

You need the launcher and an installed version of the game, the one players use. In your mod's folder:

```sh
horizon-launcher native-pack . --output dist --trust-native-code
```

`dist/<id>-<version>.hmod` now holds your mod and one **ready-made build**: for this version of the game, on your
kind of computer. Upload that file.

| Option | What it does |
| --- | --- |
| `--version TAG` | Makes the build for that installed version, not the newest one. |
| `--add FILE` | Also takes the ready-made builds in another `.hmod` of the same mod. Repeat it for several. |
| `--without-source` | Leaves `src/` out. The mod then plays only where it has a ready-made build. |
| `--server` | Builds a standalone exact dedicated-server variant (Linux x64 or Windows x64 GNU). Requires `side = "both"` or `side = "server"` and the dedicated SDK. |

A ready-made build fits one version of the game and one platform. So make one on Windows, on Linux and on each kind of
Mac you support, and join them with `--add`. The workflow below does that for you.

## What players get

| The file has | The player's launcher |
| --- | --- |
| A build for their game and platform | Installs it as it is. Nothing is compiled or downloaded for it. |
| No such build, but the source | Compiles the source, as for any native mod. |
| No such build and no source | Leaves the mod out, and says that its author has to make one. |

Keep the source in when you can: the mod then still works on the day a new version of the game comes out.

## When the game updates

A native mod is tied to one exact version of the game, so each new version needs a new build. Builds belong to one
version of the mod and its exact source. If neither changed, run `native-pack` for the new game with `--add` and your
last file: the result plays on both. If you raise the mod's version, make the build for each game version you support again.

## Several mods together

- **The same game function.** `HEAD` and `RETURN` mixins of any number of mods line up by
  [importance](../../concepts/native-route/2-mixins.md#with-other-mods), without compiling.
- **Inside the same function.** Every other kind of mixin changes the function's body, and so do a `HEAD` or `RETURN`
  that reads the function's own variables. When two mods do that to one function, the player's launcher
  compiles those two together, for which both need their source. If one has none, the launcher leaves a mod out and
  names both.
- **A mod that uses another mod's code.** It has to be made with the same build of that mod that players have. Put the
  mods in one folder, run `native-pack` on that folder, and publish the files together.
- **A dedicated server** uses its own exact compiled SDK. The client variant never stands in for a server
  variant. With `--server` an author can provide a server-ready file; an integrated client still uses the
  client variant even for a server-only mod.

### Publish for dedicated servers

Build a server variant of your mod with the same source and exact dedicated SDK;
retain a matching client variant if you also publish to integrated clients:

```sh
horizon-launcher native-pack . --server --output server-dist --trust-native-code --add dist/my-mod-1.0.0.hmod
```

Change the example filename to your mod's actual published client package. You can
repeat `--add FILE` for other slots, and choose `--without-source`. The published
server variant is bound to the exact dedicated SDK, compiler, profile and runtime
library bytes. It supports standalone mods, not `--together` server groups.

To export a complete set without compiling anything on the server:

```sh
horizon-launcher native-build server-dist --server-output new-server --prebuilt-only --trust-native-code
```

Choose a new output folder. The launcher exports the verified `horizon-engine`
and its libraries; it does not change a client instance. If any selected native
package has no valid server-ready image, it refuses the export instead of compiling
or leaving a mod out. A legacy server source project with no intended ready server
variant remains buildable without the strict flag; an incomplete or mismatched
server-ready variant does not silently compile even with source supplied.

More details: [Ready-made native mods](../../../../ready-made-native-mods.md).

### Publish a coordinated group without player compilation

If your mods need to change the same function's body, choose all projects (including
every linked code dependency) in one folder and build them together:

```sh
horizon-launcher native-pack mods --output combined-dist --together --trust-native-code
```

Choose a new output folder. Publish every .hmod from it as one coordinated release.
You can add `--without-source`. The same complete group is required whether you
include source or not; a mismatch never causes part of the group to compile on
the player's machine. They must enable all members in the resolved order for
that exact SDK and platform. Other line-only mixins can still line up around
the group's body. A separate body replacement cannot.

On another platform or supported game build, pack the same group again and
pass every .hmod of each prior complete variant with repeated `--add FILE`.
The group's mod versions, source and retained content must agree across these
variants. For independent mods without jointly changed bodies, keep using normal
`native-pack`.


## Build on GitHub

This workflow makes the file for Windows, Linux and both kinds of Mac each time you push a tag. Save it as
`.github/workflows/ready-made.yml` in your mod's repository, and set `LAUNCHER` to the newest launcher version.

```yaml
name: ready-made
on:
  push:
    tags: ['v*']
  workflow_dispatch:
permissions:
  contents: read
env:
  LAUNCHER: "0.2.0"
  HORIZON_LAUNCHER_NO_SELF_UPDATE: "1"
  GH_TOKEN: ${{ github.token }}
defaults:
  run:
    shell: bash
jobs:
  # Linux joins the others' builds into one file at the end.
  others:
    strategy:
      matrix:
        include:
          - { os: windows-2025, file: horizon-launcher-windows-x64.zip }
          - { os: macos-26, file: horizon-launcher-macos-arm64.zip }
          - { os: macos-26-intel, file: horizon-launcher-macos-x64.zip }
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v7
      - &game
        name: Get the launcher and the game
        env:
          FILE: ${{ matrix.file || 'horizon-launcher-linux-x86_64.tar.gz' }}
        run: |
          if [ "$RUNNER_OS" = Linux ]; then
            sudo apt-get update
            sudo apt-get install -y libasound2-dev libudev-dev libxkbcommon-x11-0 libwayland-client0 libx11-xcb1 \
              libfontconfig1 libvulkan1
          fi
          gh release download "launcher@$LAUNCHER" -R horizon-rust/horizon -p "$FILE" -D "$RUNNER_TEMP/launcher"
          cd "$RUNNER_TEMP/launcher"
          case "$FILE" in *.zip) 7z x -y "$FILE" ;; *) tar -xzf "$FILE" ;; esac
          program="$(find "$PWD" -type f \( -name horizon-launcher -o -name horizon-launcher.exe \) | head -1)"
          chmod +x "$program"
          "$program" install latest
          echo "PROGRAM=$program" >> "$GITHUB_ENV"
      - run: '"$PROGRAM" native-pack . --output dist --trust-native-code'
      - uses: actions/upload-artifact@v7
        with:
          name: made-${{ matrix.os }}
          path: dist
  mod:
    needs: others
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - *game
      - uses: actions/download-artifact@v8
        with:
          path: made
      - run: |
          add=()
          for file in made/*/*.hmod; do add+=(--add "$file"); done
          "$PROGRAM" native-pack . --output dist --trust-native-code "${add[@]}"
      - uses: actions/upload-artifact@v7
        with:
          name: mod
          path: dist
```

The finished `.hmod` is in the run's `mod` artifact. `native-pack` prints each version and platform it holds.

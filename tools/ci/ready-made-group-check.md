# Checking author-combined client mods on real players

This test uses the launcher's real `native-pack --together` and `native-build`. It does not build game assets or use a developer's game installation. Run it after the group implementation, the ready-made starter fixture, and its negative-policy helpers are integrated at the **same** revision. Do not count the Python tests below as a player run.

### Author jobs (Linux and Windows)

Use the freshly built client SDK and matching launcher on each OS. Give each output argument a new directory. Reuse the same-run standalone packages and collision fixture if those jobs already produced them.

```sh
python tools/ci/ready_made_check.py pack LAUNCHER SDK standalone
python tools/ci/ready_made_policy_check.py pack-collision LAUNCHER SDK collision
python tools/ci/ready_made_group_check.py pack LAUNCHER SDK group
```

The group command builds and starts the six source projects together as a control. It then compiles a real Engine group and a real Registry group, once each with sources and once without. The two body members change the same macro-free `ModProgress::new` expression at different priorities. Their separate libraries execute distinct callbacks; the second calls into the first. The Registry group also links the actual `itoa` fixture. The checks read the compiler unit, emitted per-member function tables, package inventories and image bytes, not guessed route names or mod counts. Only fixture archives and a path-free callback oracle belong in group artifacts.

### Clean player jobs (Linux and Windows)

Use a separate fresh machine **without Rust, Cargo, C/C++ compilers/linkers, a producer cache, or real game resources**. Download the two author jobs' group outputs independently; use the current platform's standalone/collision outputs, launcher and SDK. A stale SDK, another revision, or the local packages substituted as the foreign set is not a valid control.

```sh
python tools/ci/ready_made_group_check.py play LAUNCHER SDK group-local standalone-local COLLISION_HMOD group-foreign
# Linux: append --strace /usr/bin/strace to monitor both installation and the game's child commands/connections.
```

`COLLISION_HMOD` is the actual single `line_collision-*.hmod` file, not a directory. Reuse the existing platform setup and artifacts; don't silently start a second SDK/game build. Allow time for four additional genuine author packs and the player matrix.

Thirty-four isolated cases per platform cover the two compiler routes, source-bearing and closed packages, the installed Mods selection and the reversed explicit folder, missing/disabled/mixed members, stale source/manifest/bytes, a genuine foreign target, missing/duplicate patch, an independent body conflict, and all-refused ordinary/strict retries. Ordinary source-bearing failures cannot pass by compiling instead. Positive cases require the source-built HEAD, both members' constructor callbacks, and the ordered RETURN result from the launched client, as well as the exact installed runtime, member and patch bytes. Negative cases check specific member refusals, the unaffected v1 roster, and absence of refused group images. An empty tool PATH, isolated caches and a refusing download witness apply throughout; Linux also supports a child-process/network audit.

### Fast checks without an SDK

```sh
python -B -m unittest discover -s tests -p 'test_ready_made_group_check.py' -v
python -B tools/ci/ready_made_group_check.py sources FULL_COMMIT NEW_OUTPUT_DIRECTORY
```

The first checks the harness (including deliberate bad outputs); the second materializes the real author project sources only. Neither compiles an author group, starts a game, demonstrates FPS, or awards a native-support checkmark.

On an author machine, setting `HORIZON_GROUP_FIXTURE_RUSTC` to the path of the trusted Rust compiler also executes the optional helper smoke: the two actual member functions compile in separate crates, the second fails without the first, and the real two helper files preserve the input and print their three markers in order. This still does not test the Horizon macro, loader, or game.

### Hosted CI

Use the existing manual `ready-made mods` workflow with `groups=true` and `macos=false` to exercise these groups on its two genuine author/clean-player pairs. It uses that run's regular package and collision artifacts, SDK identity checks, clean player setup and Linux `strace`; it does not launch another SDK workflow. An `sdk_run` is legal only when the existing source-identity guard proves the game input unchanged. The group implementation changes SDK inputs relative to the owner positive-only run, so generate a fresh SDK unless the guard positively verifies a compatible producer. A requested single-platform Mac group run fails before the SDK build; it is not reported as group success.

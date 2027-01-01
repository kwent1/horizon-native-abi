# Sided package differential evidence

The two counter mods in [the bridge examples](../crates/horizon-mod-native-bridge/examples/)
are ordinary Rust mod sources built twice: as generated native ABI libraries, and together as a
Rust dylib compiled against the host test's exact `mod_api` artifact. The pinned reference uses
the production native library descriptor, build-identity, and SHA-256 checks; it is not a second
implementation of the mod or an ABI proxy.

The [fixture](../crates/horizon-mod-host/src/native_c/package/sided_tests.rs) first runs two isolated
packaged child processes, on the ordinary host with independent expected values, then four isolated
child processes: pinned and packaged, each on matching dedicated and integrated `system-allocator`
test hosts. The generated
libraries are packed into real `.hmod` files and opened through the game's package loader. Test
hosts supply only the world-independent operations exercised by the mods. They dispatch the real
installed hook and payload tables and perform actual player-file I/O.

## Evidence

Linux x86-64, Rust 1.101.0, based on the repository-checks commit `1dde7927` (descended from ABI
batch 1). All six generated probe libraries compiled with `--locked`. The exact pinned control
was built from the test executable's Cargo artifact inventory. The native loader-source test
suite reported:

| Case | Result |
| --- | --- |
| Ordinary native C and pinned loader checks | 10 passed, 0 failed |
| Compiled package tests (single, multiple, sided) | 3 passed, 0 failed |
| Dedicated server comparison | 19 matched observations |
| Integrated server comparison | 23 matched observations |

Each comparison checks independent expected values and the full observation sequence against its
pinned reference. It exercises the server-only client-requirement check; raw and negotiated
bidirectional channel registration; valid and malformed packets with exact reply bytes; client
HUD mutation and render cancellation before and after a reply; state saved to separate mod-owned
player files; stopping, reopening, resetting live state, reading saved data, and verifying the
restored count; worker-thread data-reload prepare and owning-thread apply; a malformed reload that
does not publish previously prepared state; and the final save after stopping. The dedicated
package run also keeps a real client-only package off the server before library extraction while
the server and two-sided packages run. The unpacked prototype stays client-only.

The local test executable was a focused Linux harness of the exact production
`native_c.rs`, its package modules and tests, and `native_libraries.rs`. Only the unrelated
engine startup entry points and progress-timing calls were stubbed; the loader, ABI, pinned
identity checks, mod API tables, hook dispatch, and package code were unmodified production
sources. All dependency versions were from the repository lockfile. The optional shader-index
feature and engine graph were omitted from this focused host. A normal `horizon-mod-host` test
build was attempted but rustc was terminated by SIGKILL compiling the unrelated
`horizon-client-render` dependency under the shared Linux machine's memory constraints.

## Reproduce in the game's host

```sh
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
python tools/native_abi_package.py
```

This is the regular ABI loader CI entry point. It builds the six libraries and runs all package tests
with the ordinary game allocator. It then builds an explicitly `system-allocator` host, checks the
actual host and client Cargo feature graph, and obtains that exact test executable's SDK artifact for
the pinned reference. Only this second configuration loads the pinned comparator; it compares the
same independent observations from both routes. The full-host Linux CI at the original revision
failed in the pinned comparator, so full-host Linux/Windows CI of the corrected configuration and
the Mac batch are still required. These comparisons
do not exercise a live GPU-rendered game, actual network sockets, or a full game server process.
The launcher still installs client-only ready-made packages; server and both-side packages use
the explicit experimental loader.

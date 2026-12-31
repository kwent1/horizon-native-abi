//! The generated C bridge's package platform is independent of its Rust compiler triple.

/// The exact platform represented by the supported Rust target.
///
/// A generated native library talks over the platform C ABI and never shares
/// Rust values or allocators. On Windows the launcher's managed GNU/LLVM-MinGW
/// targets use the same C calling convention as the corresponding MSVC
/// targets. The package's historical Windows names are MSVC. This is not a
/// mapping for exact-build Rust libraries, and it does not admit any other
/// architecture, operating system or arbitrary Windows target suffix.
pub fn canonical_target(target: &str) -> Option<&'static str> {
    Some(match target {
        "x86_64-pc-windows-msvc" | "x86_64-pc-windows-gnu" => "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc" | "aarch64-pc-windows-gnullvm" => "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu" => "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu" => "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin" => "x86_64-apple-darwin",
        "aarch64-apple-darwin" => "aarch64-apple-darwin",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_the_two_managed_windows_c_abi_aliases() {
        let names = [
            ("x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc"),
            ("aarch64-pc-windows-gnullvm", "aarch64-pc-windows-msvc"),
            ("x86_64-pc-windows-msvc", "x86_64-pc-windows-msvc"),
            ("aarch64-pc-windows-msvc", "aarch64-pc-windows-msvc"),
            ("x86_64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"),
            ("aarch64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"),
            ("x86_64-apple-darwin", "x86_64-apple-darwin"),
            ("aarch64-apple-darwin", "aarch64-apple-darwin"),
        ];
        for (raw, expected) in names {
            assert_eq!(canonical_target(raw), Some(expected));
        }
        for unknown in [
            "i686-pc-windows-gnu",
            "x86_64-pc-windows-gnullvm",
            "aarch64-pc-windows-gnu",
            "x86_64-pc-windows-other",
            "x86_64-unknown-linux-musl",
            "wasm32-unknown-unknown",
        ] {
            assert_eq!(canonical_target(unknown), None);
        }
        assert_ne!(
            canonical_target("x86_64-pc-windows-gnu"),
            canonical_target("aarch64-pc-windows-gnullvm")
        );
        assert_ne!(
            canonical_target("x86_64-pc-windows-gnu"),
            canonical_target("x86_64-unknown-linux-gnu")
        );
    }
}

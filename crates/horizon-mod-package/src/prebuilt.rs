//! A native mod's ready-made builds: its libraries, compiled by its author against exact game
//! builds, so that a player's launcher installs them without Rust or a compiler.
//!
//! They lie beside the mod's other files, `prebuilt/<game commit>/<platform>/`, each folder with a
//! [`RECORD`] that names its libraries. The layout is in `docs/ready-made-native-mods.md`. Reading
//! a package runs none of this code. A package may leave its `src/` out when it has a ready-made
//! build: it then works on the game builds it was compiled for only.
use crate::manifest::revision;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

/// The package folder of the ready-made builds.
pub const FOLDER: &str = "prebuilt";
/// The record in each build's folder.
pub const RECORD: &str = "build.json";
/// The standalone record format, retained for every ordinary ready-made mod.
pub const RECORD_VERSION: u32 = 1;
/// The client author-combined group format. Old launchers refuse it rather than omit the group.
pub const GROUP_RECORD_VERSION: u32 = 2;
mod group;
pub use group::{Group, GroupInput, GroupMember, GroupPlan};
/// The most one library may weigh, unpacked.
pub const MAX_LIBRARY: u64 = 256 << 20;
/// The most a package's ready-made builds may weigh together, unpacked.
pub const MAX_TOTAL: u64 = 1 << 30;
const MAX_RECORD: u64 = 1 << 20;

/// The platforms of the mod SDK, which are not those of [`crate::abi`]: Windows' game with native
/// mods is a GNU build.
pub const TARGETS: [&str; 5] = [
    "x86_64-pc-windows-gnu",
    "aarch64-pc-windows-gnullvm",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

/// What a library of a ready-made build is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// The mod itself.
    Mod,
    /// Its changes to the game's own functions.
    Patch,
    /// A library the others load: Rust's standard library, or one of a crate the mod uses.
    Support,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub file: String,
    pub sha256: String,
    pub role: Role,
    /// What the library itself answers when the game asks which build it is of; empty for
    /// [`Role::Support`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub identity: String,
}

/// One ready-made build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub version: u32,
    #[serde(rename = "mod")]
    pub id: String,
    pub mod_version: String,
    /// The game build's commit.
    pub horizon: String,
    pub target: String,
    /// The Rust release that compiled it, the game's own.
    pub rust: String,
    /// The SHA-256 of the compiled game's own record (`horizon-prebuilt.json`), which lists the
    /// digest of each library this build was linked against.
    pub sdk_sha256: String,
    /// The digest of the files it was made from ([`is_source`]). A package that leaves its source
    /// out can't be checked against it.
    pub source_sha256: String,
    pub libraries: Vec<Library>,
    /// The game functions whose bodies its patch library changes: only one copy of each can be
    /// installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<String>,
    /// The other ones it changes, only around the body: any number of mods' changes line up there
    /// (`mod_vocab::line_up`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    /// Identifies the mod's library to the mods that link it: one with another key may hold the
    /// same functions and types in another form.
    pub link: String,
    /// The mods its library links, each with the [`Build::link`] it was linked to.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Group>,
}

impl Build {
    /// Reads and checks a record found in the folder of `horizon` and `target`.
    pub fn parse(bytes: &[u8], horizon: &str, target: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Format {
            version: u32,
        }
        let place = format!("{FOLDER}/{horizon}/{target}/{RECORD}");
        if bytes.len() as u64 > MAX_RECORD {
            return Err(format!("{place}: record is too large"));
        }
        let format: Format = serde_json::from_slice(bytes).map_err(|e| format!("{place}: {e}"))?;
        if ![RECORD_VERSION, GROUP_RECORD_VERSION].contains(&format.version) {
            return Err(format!(
                "{place} has format {}; this Horizon reads {RECORD_VERSION} and {GROUP_RECORD_VERSION}",
                format.version
            ));
        }
        let build: Self = serde_json::from_slice(bytes).map_err(|e| format!("{place}: {e}"))?;
        if build.horizon != horizon || build.target != target {
            return Err(format!("{place} is of another build"));
        }
        let mut names = HashSet::new();
        for library in &build.libraries {
            if !library_file(&library.file) || !names.insert(library.file.to_ascii_lowercase()) {
                return Err(format!(
                    "{place}: invalid or duplicate library {:?}",
                    library.file
                ));
            }
        }
        let count = |role| build.libraries.iter().filter(|l| l.role == role).count();
        if count(Role::Mod) != 1 || count(Role::Patch) > 1 {
            return Err(format!(
                "{place} needs one mod library, and one patch at most"
            ));
        }
        let changes = !build.patches.is_empty() || !build.lines.is_empty();
        if changes != (count(Role::Patch) == 1) {
            return Err(format!(
                "{place}: the patch library and its functions don't agree"
            ));
        }
        build
            .validate_group()
            .map_err(|why| format!("{place}: {why}"))?;
        Ok(build)
    }

    pub fn library(&self, role: Role) -> Option<&Library> {
        self.libraries.iter().find(|library| library.role == role)
    }

    /// The package path of its file `name`.
    pub fn path(&self, name: &str) -> String {
        format!("{}{name}", folder(&self.horizon, &self.target))
    }

    /// Checks `bytes` against the record's row for them, and that they are a library for its
    /// platform.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn check(&self, library: &Library, bytes: &[u8]) -> Result<(), String> {
        let path = self.path(&library.file);
        if format!("{:x}", Sha256::digest(bytes)) != library.sha256 {
            return Err(format!("{path} doesn't match its SHA-256"));
        }
        crate::abi::check_library(format_target(&self.target), bytes)
            .map_err(|e| format!("{path}: {e}"))
    }
}

/// The package folder of the build for `horizon` and `target`, with its final `/`.
pub fn folder(horizon: &str, target: &str) -> String {
    format!("{FOLDER}/{horizon}/{target}/")
}

/// The ready-made builds' files in the project or unpacked package at `root`, with their sizes.
/// Anything else a project keeps under a folder of this name is its own and stays out.
pub(crate) fn folder_files(root: &std::path::Path) -> Result<Vec<(String, u64)>, String> {
    fn walk(dir: &std::path::Path, name: &str, out: &mut Vec<(String, u64)>) -> Result<(), String> {
        let depth = name.split('/').count();
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{name}: {e}"))? {
            let entry = entry.map_err(|e| format!("{name}: {e}"))?;
            let Some(part) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let name = format!("{name}/{part}");
            // Of the entry itself: a symbolic link is neither a folder nor a file here.
            let meta = entry.metadata().map_err(|e| format!("{name}: {e}"))?;
            if meta.is_dir() && depth < 3 {
                walk(&entry.path(), &name, out)?;
            } else if meta.is_file() && place(&name).is_some() {
                check_entry(&name, meta.len())?;
                out.push((name, meta.len()));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let dir = root.join(FOLDER);
    if std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        walk(&dir, FOLDER, &mut out)?;
    }
    check_total(out.iter().map(|(_, size)| *size))?;
    Ok(out)
}

/// Refuses builds that weigh more than [`MAX_TOTAL`] together.
pub(crate) fn check_total(sizes: impl IntoIterator<Item = u64>) -> Result<(), String> {
    let total = sizes.into_iter().fold(0u64, u64::saturating_add);
    if total > MAX_TOTAL {
        return Err(format!("{FOLDER}/ exceeds {} MiB", MAX_TOTAL >> 20));
    }
    Ok(())
}

/// The library format check knows Windows by its MSVC targets; the file format is the same.
#[cfg(not(target_arch = "wasm32"))]
fn format_target(target: &str) -> &str {
    match target {
        "x86_64-pc-windows-gnu" => "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-gnullvm" => "aarch64-pc-windows-msvc",
        other => other,
    }
}

fn library_file(name: &str) -> bool {
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_.-+".contains(&b))
        && [".dll", ".so", ".dylib"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        && !name.starts_with('.')
        && crate::manifest::plain_path(name)
}

/// Whether `name` is in the folder of ready-made builds.
pub fn holds(name: &str) -> bool {
    name.split('/').next() == Some(FOLDER)
}

/// The most a file at `name` may weigh; `None` when a ready-made build has no such file.
fn place(name: &str) -> Option<u64> {
    let parts: Vec<&str> = name.split('/').collect();
    let [FOLDER, horizon, target, file] = parts.as_slice() else {
        return None;
    };
    if !revision(horizon) || !TARGETS.contains(target) {
        None
    } else if *file == RECORD {
        Some(MAX_RECORD)
    } else {
        library_file(file).then_some(MAX_LIBRARY)
    }
}

/// Checks the place and size of a file for which [`holds`] is true.
pub fn check_entry(name: &str, size: u64) -> Result<(), String> {
    let most = place(name).ok_or_else(|| format!("unexpected package path: {name}"))?;
    if size > most {
        return Err(format!("{name} exceeds {} MiB", most >> 20));
    }
    Ok(())
}

/// Whether the file `name` is one a ready-made build is made from: all but those builds and the
/// table of what the mod uses.
pub fn is_source(name: &str) -> bool {
    !holds(name) && name != mod_surface::uses::USES_FILE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit() -> String {
        "a".repeat(40)
    }

    fn record(edit: impl FnOnce(&mut serde_json::Value)) -> Result<Build, String> {
        let mut json = serde_json::json!({
            "version": 1, "mod": "gems", "mod_version": "1.0.0", "horizon": commit(),
            "target": "x86_64-unknown-linux-gnu", "rust": "1.99.1", "sdk_sha256": "s",
            "source_sha256": "f", "link": "l", "patches": ["game::autosave"],
            "libraries": [
                {"file": "libgems.so", "sha256": "1", "role": "mod", "identity": "i"},
                {"file": "libhorizon_patch_gems.so", "sha256": "2", "role": "patch", "identity": "i"},
            ],
        });
        edit(&mut json);
        Build::parse(
            json.to_string().as_bytes(),
            &commit(),
            "x86_64-unknown-linux-gnu",
        )
    }

    #[test]
    fn a_record_must_describe_its_own_folder_and_one_mod() {
        assert_eq!(record(|_| {}).unwrap().patches, ["game::autosave"]);
        for (edit, why) in [
            (
                (|j| j["horizon"] = "b".repeat(40).into()) as fn(&mut serde_json::Value),
                "another build",
            ),
            (|j| j["version"] = 3.into(), "has format 3"),
            (|j| j["version"] = 2.into(), "group record is missing"),
            (|j| j["libraries"][0]["file"] = "../x.so".into(), "invalid"),
            (
                |j| j["libraries"][1]["file"] = "LIBGEMS.so".into(),
                "duplicate",
            ),
            (
                |j| j["libraries"][0]["role"] = "support".into(),
                "one mod library",
            ),
            (|j| j["patches"] = serde_json::json!([]), "don't agree"),
        ] {
            let error = record(edit).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn only_libraries_and_records_have_a_place() {
        let at = |rest: &str| check_entry(&format!("prebuilt/{}/{rest}", commit()), 1);
        at("x86_64-pc-windows-gnu/gems.dll").unwrap();
        at("x86_64-pc-windows-gnu/build.json").unwrap();
        at("x86_64-unknown-linux-gnu/libstd-0123.so").unwrap();
        for bad in [
            "x86_64-pc-windows-gnu/run.exe",
            "x86_64-pc-windows-gnu/sub/gems.dll",
            "x86_64-pc-windows-gnu",
            "sparc/gems.so",
            "x86_64-pc-windows-gnu/.dll",
        ] {
            assert!(at(bad).is_err(), "{bad}");
        }
        assert!(check_entry("prebuilt/main/x86_64-pc-windows-gnu/gems.dll", 1).is_err());
        let large = format!("prebuilt/{}/x86_64-pc-windows-gnu/gems.dll", commit());
        assert!(check_entry(&large, MAX_LIBRARY + 1).is_err());
    }

    #[test]
    fn a_library_is_checked_against_its_digest_and_platform() {
        let build = record(|_| {}).unwrap();
        let mut elf = b"\x7fELF\x02\x01".to_vec();
        elf.resize(64, 0);
        (elf[16], elf[18]) = (3, 62);
        let row = |bytes: &[u8]| Library {
            sha256: format!("{:x}", Sha256::digest(bytes)),
            ..build.libraries[0].clone()
        };
        build.check(&row(&elf), &elf).unwrap();
        assert!(
            build
                .check(&build.libraries[0], &elf)
                .unwrap_err()
                .contains("SHA-256")
        );
        let other = b"MZ not a library for Linux";
        assert!(build.check(&row(other), other).is_err());
    }
}

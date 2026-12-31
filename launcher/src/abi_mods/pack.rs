//! Makes the packages, for a mod's author (`horizon-launcher native-pack`): compiles a mod whose
//! manifest has `[abi]` with the launcher's own Rust and packs the library, with those made on
//! other platforms. Mods with `[native]` go through [`crate::native_mods`].
use super::at;
use crate::{
    i18n::trf,
    rust_toolchain::{self, Toolchain},
};
use horizon_platform::mod_package::abi::{self, AbiPackage};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

const MANIFEST: &str = "horizon-mod.toml";
pub(super) const API: &str = "horizon-mod-api";
const BRIDGE: &str = "horizon-mod-native-bridge";

/// What to make.
pub struct Pack<'a> {
    /// Where the packages go.
    pub output: &'a Path,
    /// Whether they carry the mod's source, for players to read.
    pub source: bool,
    /// Packages of the same mods made on other platforms, whose libraries go in too.
    pub add: &'a [PathBuf],
}

/// A finished package and the platforms it has a library for.
#[derive(Debug, PartialEq, Eq)]
pub struct Packed {
    pub path: PathBuf,
    pub targets: Vec<String>,
}

/// The manifests with `[abi]` that `named` stands for: a manifest file, a mod's folder, or a
/// folder of mods. Empty when none has it. A folder that also holds other mods is refused, since
/// those need a game build to compile against.
pub fn manifests(named: &Path) -> Result<Vec<PathBuf>, String> {
    // Not canonical: Windows' `\\?\` paths don't work in a Cargo.toml.
    let named = std::path::absolute(named).map_err(at(named))?;
    if named.is_file() {
        let manifest = named.extension().is_some_and(|e| e == "toml") && has_abi(&named)?;
        return Ok(if manifest { vec![named] } else { Vec::new() });
    }
    let own = named.join(MANIFEST);
    if own.is_file() {
        return Ok(if has_abi(&own)? {
            vec![own]
        } else {
            Vec::new()
        });
    }
    let mut found = Vec::new();
    let mut others = false;
    for entry in fs::read_dir(&named).map_err(at(&named))? {
        let manifest = entry.map_err(at(&named))?.path().join(MANIFEST);
        if manifest.is_file() {
            match has_abi(&manifest)? {
                true => found.push(manifest),
                false => others = true,
            }
        }
    }
    if others && !found.is_empty() {
        return Err(trf(
            "{folder} has mods with [abi] beside other mods. Pack each kind from a folder of its own.",
            &[("folder", &named.display().to_string())],
        ));
    }
    found.sort();
    Ok(found)
}

fn has_abi(manifest: &Path) -> Result<bool, String> {
    let text = fs::read_to_string(manifest).map_err(at(manifest))?;
    let table: toml::Table = toml::from_str(&text).map_err(at(manifest))?;
    Ok(table.contains_key("abi"))
}

/// Compiles and packs the mods of `manifests`. The caller has asked: their build scripts and
/// macros run here. `rust` hears how far the download of Rust is.
pub fn pack(manifests: &[PathBuf], pack: &Pack, rust: impl Fn(f32)) -> Result<Vec<Packed>, String> {
    let mods = manifests
        .iter()
        .map(|path| {
            let text = fs::read_to_string(path).map_err(at(path))?;
            let id = abi::parse_manifest(&text).map_err(at(path))?.id;
            Ok((path.as_path(), id, text))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut added = others(&mods, pack.add)?;
    rust_toolchain::linker_server()?;
    let rust = rust_toolchain::install(rust)?;
    let target = platform(rust.host.target)?;
    fs::create_dir_all(pack.output).map_err(at(pack.output))?;
    mods.iter()
        .map(|(path, id, text)| {
            let project = path.parent().ok_or("a manifest is in no folder")?;
            let library = compile(&rust, project, id, text)?;
            let mut libraries = added.remove(id).unwrap_or_default();
            libraries.insert(target.clone(), fs::read(&library).map_err(at(&library))?);
            write(project, id, text, &libraries, pack)
        })
        .collect()
}

/// The name packages use for the platform the launcher's Rust compiles for. On Windows that Rust
/// is the GNU one; the bridge is C's calling convention, which both share.
fn platform(host: &str) -> Result<String, String> {
    abi::canonical_target(host)
        .map(str::to_owned)
        .ok_or_else(|| abi::AbiError::UnknownTarget(host.to_owned()).to_string())
}

/// The libraries of the packages `add`, by mod id and platform. Each has to be of one of `mods`,
/// with the same manifest: a library holds the identity of the manifest it was compiled with.
fn others(
    mods: &[(&Path, String, String)],
    add: &[PathBuf],
) -> Result<BTreeMap<String, BTreeMap<String, Vec<u8>>>, String> {
    let mut found: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for path in add {
        let file = || path.display().to_string();
        let mut package = AbiPackage::open(path).map_err(|e| e.to_string())?;
        let id = package.manifest.id.clone();
        let Some((_, _, text)) = mods.iter().find(|(_, own, _)| *own == id) else {
            return Err(trf(
                "{file} is a package of {mod}, which isn't one of the mods to pack.",
                &[("file", &file()), ("mod", &id)],
            ));
        };
        if package.manifest_text() != text {
            return Err(trf(
                "{file} was made with another {manifest} of {mod}. Make it again on its platform, then add it.",
                &[("file", &file()), ("manifest", MANIFEST), ("mod", &id)],
            ));
        }
        let targets: Vec<String> = package.targets().map(str::to_owned).collect();
        for target in targets {
            let library = package.library(&target).map_err(|e| e.to_string())?;
            let libraries = found.entry(id.clone()).or_default();
            if let Some(other) = libraries.insert(target.clone(), library) {
                if other != libraries[&target] {
                    return Err(trf(
                        "The packages to add have two different libraries of {mod} for {platform}.",
                        &[("mod", &id), ("platform", &target)],
                    ));
                }
            }
        }
    }
    Ok(found)
}

/// Writes `<id>.hmod` in one piece, over an earlier one.
fn write(
    project: &Path,
    id: &str,
    text: &str,
    libraries: &BTreeMap<String, Vec<u8>>,
    pack: &Pack,
) -> Result<Packed, String> {
    let staging = tempfile::Builder::new()
        .prefix(".native-pack-")
        .tempdir_in(pack.output)
        .map_err(at(pack.output))?;
    let made = staging.path().join("mod.hmod");
    abi::pack_to(project, text, libraries, pack.source, &made).map_err(|e| e.to_string())?;
    let path = pack.output.join(format!("{id}.hmod"));
    fs::rename(&made, &path).map_err(at(&path))?;
    Ok(Packed {
        path,
        targets: libraries.keys().cloned().collect(),
    })
}

/// Compiles the mod in `project` to a library that speaks the native bridge.
fn compile(rust: &Toolchain, project: &Path, id: &str, text: &str) -> Result<PathBuf, String> {
    super::kit::prepare(project, id)?;
    let mut cmd = crate::native_mods::cargo(rust, project, "metadata");
    cmd.args(["--format-version", "1"]);
    let metadata: Value = serde_json::from_slice(&run(cmd, id)?).map_err(|e| e.to_string())?;
    let work = Path::new(
        metadata["target_directory"]
            .as_str()
            .ok_or("no target folder")?,
    )
    .join("horizon-abi");
    let entry = work.join(id);
    fs::create_dir_all(&entry).map_err(at(&entry))?;
    let put = |name: &str, bytes: &[u8]| {
        let path = entry.join(name);
        fs::write(&path, bytes).map_err(at(&path))
    };
    let (crate_name, sdk) = sources(&metadata, project, id)?;
    put(
        "Cargo.toml",
        entry_manifest(&crate_name, project, &sdk).as_bytes(),
    )?;
    put(
        "entry.rs",
        b"horizon_mod_native_bridge::export!(guest::hooks, include_bytes!(\"horizon-mod.toml\"));\n",
    )?;
    put(MANIFEST, text.as_bytes())?;
    // The versions the author tested with. Cargo adds the entry crate to them.
    let lock =
        Path::new(metadata["workspace_root"].as_str().unwrap_or_default()).join("Cargo.lock");
    if lock.is_file() {
        put("Cargo.lock", &fs::read(&lock).map_err(at(&lock))?)?;
    }

    let mut cmd = crate::native_mods::cargo(rust, &entry, "build");
    cmd.args(["--release", "--message-format=json-render-diagnostics"]);
    cmd.arg("--target-dir").arg(work.join(".target"));
    // The author's folders, which panic messages would name otherwise.
    let mut hidden = vec![(project.to_owned(), "/mod"), (entry, "/entry")];
    hidden.push((rust_toolchain::cargo_home(), "/cargo"));
    if let Sdk::Folder(bridge) = &sdk {
        // <checkout>/crates/horizon-mod-native-bridge
        if let Some(checkout) = bridge.ancestors().nth(2) {
            hidden.push((checkout.to_owned(), "/horizon"));
        }
    }
    let flags = hidden
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()).into())
        .collect();
    cmd.arg("--config").arg(format!(
        "target.{}.rustflags={}",
        rust.host.target,
        toml::Value::Array(flags)
    ));
    let output = run(cmd, id)?;
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| message["target"]["name"] == "horizon_native_entry")
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| {
            file.extension()
                .is_some_and(|e| e == std::env::consts::DLL_EXTENSION)
        })
        .ok_or_else(|| "Cargo made no library".into())
}

/// Runs Cargo with its own output shown, and gives what it wrote for programs.
fn run(mut cmd: std::process::Command, id: &str) -> Result<Vec<u8>, String> {
    let output = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !output.status.success() {
        return Err(trf(
            "{mod} doesn't compile. Cargo's messages are above.",
            &[("mod", id)],
        ));
    }
    Ok(output.stdout)
}

/// Where the mod's `horizon-mod-api` comes from, and the bridge with it.
#[derive(Debug, PartialEq, Eq)]
enum Sdk {
    /// The bridge's own folder.
    Folder(PathBuf),
    /// A Git address, and the branch, tag or revision when the mod names one.
    Git(String, Option<(String, String)>),
}

/// The mod's crate name, and the bridge of the `horizon-mod-api` it was resolved with: another one
/// would be a different crate to the compiler.
fn sources(metadata: &Value, project: &Path, id: &str) -> Result<(String, Sdk), String> {
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    let path = |package: &Value| package["manifest_path"].as_str().map(PathBuf::from);
    let own = project.join("Cargo.toml");
    // Cargo resolves links in a path, such as macOS' /tmp.
    let same = |a: &Path| a == own || fs::canonicalize(a).ok() == fs::canonicalize(&own).ok();
    let name = packages
        .iter()
        .find(|package| path(package).is_some_and(|p| same(&p)))
        .and_then(|package| package["name"].as_str())
        .ok_or("the mod's Cargo.toml has no [package]")?;
    let api = packages
        .iter()
        .find(|package| package["name"] == API)
        .ok_or_else(|| {
            trf(
                "{mod}: Cargo.toml has no horizon-mod-api dependency.",
                &[("mod", id)],
            )
        })?;
    let bridge = path(api)
        .and_then(|p| Some(p.parent()?.with_file_name(BRIDGE)))
        .ok_or("horizon-mod-api is in no folder")?;
    if !bridge.join("Cargo.toml").is_file() {
        return Err(trf(
            "The horizon-mod-api {mod} uses can't make ready-made mods: {folder} is missing. Use the one of a newer Horizon.",
            &[("mod", id), ("folder", &bridge.display().to_string())],
        ));
    }
    let sdk = match api["source"].as_str().and_then(|s| s.strip_prefix("git+")) {
        Some(source) => {
            let source = source.split('#').next().unwrap_or(source);
            let (address, query) = source.split_once('?').unwrap_or((source, ""));
            let named = query.split_once('=');
            Sdk::Git(
                address.to_owned(),
                named.map(|(kind, value)| (kind.to_owned(), value.to_owned())),
            )
        }
        None => Sdk::Folder(bridge),
    };
    Ok((name.to_owned(), sdk))
}

fn entry_manifest(crate_name: &str, project: &Path, sdk: &Sdk) -> String {
    // Quoted and escaped as TOML.
    let text = |value: &str| toml::Value::String(value.to_owned()).to_string();
    let folder = |path: &Path| text(&path.display().to_string());
    let bridge = match sdk {
        Sdk::Folder(path) => format!("path = {}", folder(path)),
        Sdk::Git(address, None) => format!("git = {}", text(address)),
        Sdk::Git(address, Some((kind, value))) => {
            format!("git = {}, {kind} = {}", text(address), text(value))
        }
    };
    format!(
        r#"[package]
name = "horizon-native-entry"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[lib]
path = "entry.rs"
crate-type = ["cdylib"]

[dependencies]
guest = {{ package = {}, path = {} }}
{BRIDGE} = {{ {bridge}, features = ["guest"] }}

[profile.release]
lto = "thin"
codegen-units = 1
"#,
        text(crate_name),
        folder(project),
    )
}

#[cfg(test)]
mod tests;

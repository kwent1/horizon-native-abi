//! `pack-abi`: the `.hmod` of a mod whose native libraries are already compiled
//! (`docs/native-abi-package.md`). It compiles nothing.
use crate::{PackageOutput, bounded, cli};
use horizon_mod_package::{abi, manifest::MANIFEST};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

const SPEC: cli::Spec = cli::Spec {
    command: "pack-abi",
    usage: "cargo horizon-mod pack-abi <platform>=<library>... [--manifest <file>] [--with-source]",
    flags: &[
        cli::Flag::value("--manifest"),
        cli::Flag::bool("--with-source"),
    ],
    positionals: cli::Positionals::at_least(1),
    passthrough: false,
};

pub(crate) fn pack_command(args: &[String]) -> Result<(), String> {
    let parsed = SPEC.parse(args)?;
    let root = Path::new(".");
    let manifest = parsed
        .value("--manifest")
        .map_or_else(|| root.join(MANIFEST), PathBuf::from);
    let path = pack(
        root,
        &manifest,
        parsed.positionals(),
        parsed.has("--with-source"),
    )?;
    println!("Built {}", path.display());
    Ok(())
}

fn pack(root: &Path, manifest: &Path, named: &[&str], source: bool) -> Result<PathBuf, String> {
    let text = bounded::read(manifest, bounded::MAX_MANIFEST)?;
    let parsed = abi::parse_manifest(&text).map_err(|e| e.to_string())?;
    let mut libraries = BTreeMap::new();
    for argument in named {
        let (target, path) = argument
            .split_once('=')
            .ok_or_else(|| format!("{argument}: expected <platform>=<library>"))?;
        let library = read_library(Path::new(path))?;
        if libraries.insert(target.to_owned(), library).is_some() {
            return Err(format!("{target} is given twice"));
        }
    }
    let output = PackageOutput::prepare(root, &parsed)?;
    std::fs::create_dir_all(&output.dir).map_err(|e| format!("{}: {e}", output.dir.display()))?;
    abi::pack_to(root, &text, &libraries, source, &output.path).map_err(|e| e.to_string())?;
    Ok(output.path)
}

fn read_library(path: &Path) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(error)?
        .take(abi::MAX_LIBRARY + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > abi::MAX_LIBRARY {
        return Err(format!(
            "{}: over {} MiB",
            path.display(),
            abi::MAX_LIBRARY >> 20
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "id='probe'\nname='Probe'\nversion='1'\napi='0.2'\nside='client'\ncapabilities=['registries']\n[abi]\nbridge=1\n";

    #[test]
    fn packs_beside_the_other_builds_and_replaces_its_last_package() {
        let project = tempfile::tempdir().unwrap();
        let manifest = project.path().join("abi.toml");
        std::fs::write(&manifest, TEXT).unwrap();
        let mut image = vec![0; 64];
        image[..6].copy_from_slice(b"\x7fELF\x02\x01");
        image[16] = 3;
        image[18] = 62;
        let library = project.path().join("libprobe.so");
        std::fs::write(&library, &image).unwrap();
        let named = format!("x86_64-unknown-linux-gnu={}", library.display());

        for _ in 0..2 {
            let path = pack(project.path(), &manifest, &[&named], false).unwrap();
            assert_eq!(path, project.path().join("target/horizon-mod/probe.hmod"));
            let mut package = abi::AbiPackage::open(&path).unwrap();
            assert_eq!(package.library("x86_64-unknown-linux-gnu").unwrap(), image);
        }
        let twice = pack(project.path(), &manifest, &[&named, &named], false);
        assert!(twice.unwrap_err().contains("given twice"));
        let bare = pack(project.path(), &manifest, &["libprobe.so"], false);
        assert!(bare.unwrap_err().contains("<platform>=<library>"));
    }
}

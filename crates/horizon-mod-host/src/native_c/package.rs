//! A generated native mod from a ready-made `.hmod` (`docs/native-abi-package.md`).
use super::*;
use horizon_mod_native_bridge as bridge;
use horizon_mod_package::{
    abi::{AbiPackage, library_name},
    packages::AdjacentManifest,
};

/// Unpacked libraries in the game folder, each in a folder named by its SHA-256. Nothing here is
/// a setting: the game fills it again from the packages.
const CACHE: &str = ".horizon-abi-cache";

/// Opens the `.hmod` at `path`, loads this platform's library from it and adds the mod.
pub(super) fn install(
    path: &Path,
    game_dir: &Path,
    native: &mut Runtime,
    mods: &mut Vec<ModEntry>,
) -> Result<()> {
    let started = Instant::now();
    let mut package = AbiPackage::open(path)?;
    if package.manifest.side != Side::Client {
        return Err(format!(
            "{}: the native bridge runs side = \"client\" mods only",
            package.manifest.id
        )
        .into());
    }
    // Before the library loads: its constructors run then.
    if native.built().iter().any(|m| m.id == package.manifest.id) {
        return Err(format!("{} is installed twice", package.manifest.id).into());
    }
    let digest = package.digest(bridge::TARGET)?.to_owned();
    let folder = fs::canonicalize(package.extract(bridge::TARGET, &game_dir.join(CACHE))?)?;
    let file = library_name(bridge::TARGET).ok_or("unsupported platform")?;
    let library = load_library(&folder.join(file), &digest)?;
    let clipboard = package.manifest.abi.is_some_and(|abi| abi.clipboard);
    let listener = attach(
        library,
        package.manifest_text(),
        &package.manifest,
        clipboard,
    )?;

    let manifest = package.manifest.clone();
    let built = BuiltMod {
        id: manifest.id.clone().leak(),
        version: manifest.version.clone().leak(),
        side: manifest.side,
    };
    let adjacent = AdjacentManifest {
        path: path.to_owned(),
        manifest,
        icon: package.icon.take(),
    };
    if !native.push_package(built, adjacent) {
        return Err(format!("{} is installed twice", built.id).into());
    }
    mods.push(ModEntry::new(built.id, listener));
    eprintln!(
        "generated-native id={} package={} sha256={digest} entry_us={}",
        built.id,
        path.display(),
        started.elapsed().as_micros()
    );
    Ok(())
}

#[cfg(test)]
mod tests;

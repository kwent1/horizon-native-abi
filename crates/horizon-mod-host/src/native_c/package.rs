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

/// A package that can't run: listed, so the loader refuses it by name, but never called.
struct LeftOut;
impl Hooks for LeftOut {
    fn subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        &[]
    }
}

/// Opens the `.hmod` at `path`, loads this platform's library from it and adds the mod. One whose
/// library can't run is added as [`LeftOut`] and returned with the reason. The error is for a file
/// that is no mod of its own: unreadable, or of an id already there.
pub(super) fn install(
    path: &Path,
    side: Side,
    game_dir: &Path,
    native: &mut Runtime,
    mods: &mut Vec<ModEntry>,
) -> Result<Option<(String, String)>> {
    let started = Instant::now();
    let mut package = AbiPackage::open(path)?;
    // Before the library loads: its constructors run then.
    if native.built().iter().any(|m| m.id == package.manifest.id) {
        return Err(format!("{} is installed twice", package.manifest.id).into());
    }
    let (listener, refused): (Box<dyn Hooks>, _) = match load(&mut package, side, game_dir) {
        Ok(listener) => (listener, None),
        Err(why) => (
            Box::new(LeftOut),
            Some((package.manifest.id.clone(), why.to_string())),
        ),
    };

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
    if refused.is_none() {
        eprintln!(
            "generated-native id={} package={} sha256={} entry_us={}",
            built.id,
            path.display(),
            package.digest(bridge::PACKAGE_TARGET)?,
            started.elapsed().as_micros()
        );
    }
    Ok(refused)
}

/// Unpacks and attaches the package's library for this platform.
fn load(package: &mut AbiPackage, side: Side, game_dir: &Path) -> Result<Box<dyn Hooks>> {
    // A client-only package must never execute in a dedicated server process.
    // Server packages are also valid on client installations (integrated servers).
    // Check this before extracting or loading anything: DLL constructors run on load.
    if side == Side::Server && package.manifest.side == Side::Client {
        return Err("a client-only native mod cannot run on a dedicated server".into());
    }
    let digest = package.digest(bridge::PACKAGE_TARGET)?.to_owned();
    let folder = fs::canonicalize(package.extract(bridge::PACKAGE_TARGET, &game_dir.join(CACHE))?)?;
    let file = library_name(bridge::PACKAGE_TARGET).ok_or("unsupported platform")?;
    let library = load_library(&folder.join(file), &digest)?;
    let clipboard = package.manifest.abi.is_some_and(|abi| abi.clipboard);
    attach(
        library,
        package.manifest_text(),
        &package.manifest,
        clipboard,
    )
}

#[cfg(test)]
mod mixed_tests;
#[cfg(test)]
mod several_tests;
#[cfg(test)]
mod sided_tests;
#[cfg(test)]
mod tests;

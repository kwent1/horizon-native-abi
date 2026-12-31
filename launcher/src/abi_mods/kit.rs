//! Horizon's modding SDK for a mod's author: its API source in the mod's own `.horizon/sdk/api`,
//! which the mod's `Cargo.toml` names. `cargo horizon-mod` puts it there too, with more beside it.
use super::at;
use crate::{i18n::trf, native_mods::sdk_cache};
use std::{
    fs,
    path::{Path, PathBuf},
};

const SDK: &str = ".horizon/sdk";
/// Names the build an API source this module put there is of.
const OURS: &str = ".build";

/// Puts the SDK the mod in `project` is pinned to in its folder, unless it's there. A mod that
/// takes `horizon-mod-api` from elsewhere, or names no build, is left as it is.
pub(super) fn prepare(project: &Path, id: &str) -> Result<(), String> {
    prepare_with(project, id, sdk_cache::api_source)
}

fn prepare_with(
    project: &Path,
    id: &str,
    fetch: impl FnOnce(&str) -> Result<PathBuf, String>,
) -> Result<(), String> {
    let path = project.join("Cargo.toml");
    let cargo: toml::Table =
        toml::from_str(&fs::read_to_string(&path).map_err(at(&path))?).map_err(at(&path))?;
    if !uses(&cargo) {
        return Ok(());
    }
    let sdk = project.join(SDK);
    let api = sdk.join("api");
    let Some(build) = pin(&cargo) else {
        if api.is_dir() {
            return Ok(());
        }
        return Err(trf(
            "{mod}: Cargo.toml has no [package.metadata.horizon] sdk, the Horizon build whose SDK the mod uses.",
            &[("mod", id)],
        ));
    };
    if held(&sdk).as_deref() == Some(build) {
        return Ok(());
    }
    let source = fetch(build)?;
    fs::create_dir_all(&sdk).map_err(at(&sdk))?;
    let staging = tempfile::Builder::new()
        .prefix(".api-")
        .tempdir_in(&sdk)
        .map_err(at(&sdk))?;
    let made = staging.path().join("api");
    crate::backend::copy_dir(&source, &made).map_err(at(&made))?;
    fs::write(made.join(OURS), build).map_err(at(&made))?;
    // The rest of the folder is of the other build: without its stamp `cargo horizon-mod`
    // fetches all of it again.
    for old in [sdk.join("build"), api.clone()] {
        let gone = match fs::symlink_metadata(&old) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&old),
            Ok(_) => fs::remove_file(&old),
            Err(error) => Err(error),
        };
        match gone {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(at(&old)(error));
            }
            _ => {}
        }
    }
    fs::rename(&made, &api).map_err(at(&api))
}

/// Whether the mod takes `horizon-mod-api` from its `.horizon/sdk`.
fn uses(cargo: &toml::Table) -> bool {
    let Some(dependencies) = cargo.get("dependencies").and_then(|d| d.as_table()) else {
        return false;
    };
    dependencies.iter().any(|(name, spec)| {
        let named = spec.get("package").and_then(|p| p.as_str());
        let path = spec.get("path").and_then(|p| p.as_str());
        named.unwrap_or(name) == super::pack::API
            && path.is_some_and(|p| Path::new(p.strip_prefix("./").unwrap_or(p)).starts_with(SDK))
    })
}

fn pin(cargo: &toml::Table) -> Option<&str> {
    let metadata = cargo.get("package")?.get("metadata")?;
    metadata.get("horizon")?.get("sdk")?.as_str()
}

/// The build whose API source is there: as this module says, else as `cargo horizon-mod` does.
fn held(sdk: &Path) -> Option<String> {
    let api = sdk.join("api");
    if !api.is_dir() {
        return None;
    }
    fs::read_to_string(api.join(OURS))
        .or_else(|_| fs::read_to_string(sdk.join("build")))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "1111111111111111111111111111111111111111";
    const TWO: &str = "2222222222222222222222222222222222222222";

    fn manifest(project: &Path, pin: Option<&str>, path: &str) {
        let metadata = pin.map_or_else(String::new, |pin| {
            format!("[package.metadata.horizon]\nsdk = \"{pin}\"\n")
        });
        let text = format!(
            "[package]\nname = \"m\"\n{metadata}[dependencies]\n\
             mod_api = {{ package = \"horizon-mod-api\", path = \"{path}\" }}\n"
        );
        fs::write(project.join("Cargo.toml"), text).unwrap();
    }

    #[test]
    fn native_pack_puts_the_pinned_sdk_in_the_mod() {
        const PATH: &str = ".horizon/sdk/api/crates/horizon-mod-api";
        let folder = tempfile::tempdir().unwrap();
        let mine = folder.path().join("mod");
        fs::create_dir(&mine).unwrap();
        // A published SDK of each build: one file that names it.
        let publish = |build: &str| {
            let source = folder.path().join(build);
            fs::create_dir_all(source.join("crates")).unwrap();
            fs::write(source.join("crates/which"), build).unwrap();
            Ok(source)
        };
        let which = || fs::read_to_string(mine.join(".horizon/sdk/api/crates/which")).unwrap();
        let nothing = |build: &str| -> Result<PathBuf, String> { panic!("fetched {build}") };

        // From somewhere else, or with no build named.
        manifest(&mine, Some(ONE), "../horizon/crates/horizon-mod-api");
        prepare_with(&mine, "m", nothing).unwrap();
        assert!(!mine.join(".horizon").exists());
        manifest(&mine, None, PATH);
        let refused = prepare_with(&mine, "m", nothing).unwrap_err();
        assert!(refused.contains("[package.metadata.horizon] sdk"));

        manifest(&mine, Some(ONE), PATH);
        prepare_with(&mine, "m", publish).unwrap();
        assert_eq!(which(), ONE);
        prepare_with(&mine, "m", nothing).unwrap();

        // The author moves to another build.
        manifest(&mine, Some(TWO), PATH);
        prepare_with(&mine, "m", |_| Err("offline".into())).unwrap_err();
        assert_eq!(which(), ONE);
        prepare_with(&mine, "m", publish).unwrap();
        assert_eq!(which(), TWO);

        // `cargo horizon-mod` put its own there: used at its build, and replaced at another with
        // its stamp, which would vouch for the wrong files.
        let sdk = mine.join(SDK);
        fs::remove_file(sdk.join("api").join(OURS)).unwrap();
        fs::write(sdk.join("build"), TWO).unwrap();
        prepare_with(&mine, "m", nothing).unwrap();
        manifest(&mine, Some(ONE), PATH);
        prepare_with(&mine, "m", publish).unwrap();
        assert_eq!(which(), ONE);
        assert!(!sdk.join("build").exists());
        assert_eq!(fs::read_dir(&sdk).unwrap().count(), 1);
    }
}

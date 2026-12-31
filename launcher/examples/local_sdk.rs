//! Publishes an API source as a signed SDK in a folder, for `tools/launcher_abi_mod.py`: a test's
//! stand-in for a release. `local_sdk FOLDER API_SOURCE BUILD` prints the throwaway key that
//! signed it, which a debug launcher trusts through `HORIZON_SDK_TRUSTED_KEY`.
use horizon_platform::mod_package::sdk::{Asset, Build, Index, Kind, Side, GAME, INDEX};
use horizon_release_sign::{sha256_hex, sums_file, SigningKey, SIGNATURE, SUMS};
use std::{error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut next = || args.next().ok_or("local_sdk FOLDER API_SOURCE BUILD");
    let (folder, source, commit) = (PathBuf::from(next()?), next()?, next()?);
    let tag = format!("sdk-{commit}");
    let folder = folder.join(&tag);
    fs::create_dir_all(&folder)?;
    fs::copy(source, folder.join("api-source.tar.xz"))?;
    // An index is made of a surface and a compiled slice too. Nothing here reads either.
    let slice = folder.join(Asset::name(
        Kind::Runtime,
        "x86_64-unknown-linux-gnu",
        Side::Client,
    ));
    fs::write(&slice, "compiled")?;
    fs::write(
        folder.join("surface.json"),
        r#"{"schema":1,"hash":"00000000000000000000000000000000"}"#,
    )?;
    let build = Build {
        commit,
        game: GAME.into(),
        date: "2026-12-31".into(),
        nightly: None,
    };
    let rust = horizon_launcher::rust_toolchain::VERSION.to_owned();
    let index = Index::of_folder(&folder, build, rust)?.to_json();
    fs::remove_file(slice)?;
    fs::write(folder.join(INDEX), &index)?;
    let sums = sums_file(&[(INDEX.into(), sha256_hex(index.as_bytes()))]);
    fs::write(folder.join(SUMS), &sums)?;
    let key = SigningKey::generate()?.0;
    fs::write(folder.join(SIGNATURE), key.sign(&tag, sums.as_bytes()))?;
    println!("{}", key.public_base64());
    Ok(())
}

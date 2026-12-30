//! Stage an already-built DLL with the requirements of this author SDK.
use horizon_mod_native_c as abi;
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let dll = args.next().ok_or("expected path to compiled probe")?;
    let folder = PathBuf::from(args.next().ok_or("expected new output directory")?);
    let bytes = fs::read(dll)?;
    let record = abi::Record {
        target: abi::TARGET.to_owned(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        major: abi::MAJOR,
        minor: abi::MINOR,
        core: abi::CORE,
        hook: abi::HOOK,
        call: abi::CALL,
    };
    fs::create_dir(&folder)?;
    fs::write(
        folder.join("native-c.json"),
        serde_json::to_vec_pretty(&record)?,
    )?;
    fs::write(
        folder.join("horizon-mod.toml"),
        include_bytes!("horizon-mod.toml"),
    )?;
    fs::write(folder.join("mod.dll"), bytes)?;
    Ok(())
}

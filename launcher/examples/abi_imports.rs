//! Inspect the actual digest-checked DLL from an author-built test .hmod without loading it.
//! The no-Rust launcher fixture records what its Windows GNU library needs.
use horizon_platform::mod_package::abi::AbiPackage;
use object::{LittleEndian, read::pe::PeFile64};
use std::{collections::BTreeSet, path::PathBuf};

fn main() -> Result<(), String> {
    let path = PathBuf::from(std::env::args_os().nth(1).ok_or("name an ABI package")?);
    let mut package = AbiPackage::open(&path).map_err(|error| error.to_string())?;
    let targets: Vec<_> = package
        .targets()
        .filter(|target| target.ends_with("-pc-windows-msvc"))
        .map(str::to_owned)
        .collect();
    if targets.is_empty() {
        return Err("the Windows test package contains no Windows DLL".into());
    }
    for target in targets {
        let bytes = package
            .library(&target)
            .map_err(|error| error.to_string())?;
        let image = PeFile64::parse(bytes.as_slice()).map_err(|error| error.to_string())?;
        let mut names = BTreeSet::new();
        if let Some(table) = image.import_table().map_err(|error| error.to_string())? {
            // Use descriptors, not only named symbol imports: an ordinal-only
            // import also needs its DLL to be present.
            let mut descriptors = table.descriptors().map_err(|error| error.to_string())?;
            while let Some(descriptor) = descriptors.next().map_err(|error| error.to_string())? {
                let name = table
                    .name(descriptor.name.get(LittleEndian))
                    .map_err(|error| error.to_string())?;
                names.insert(String::from_utf8_lossy(name).to_ascii_lowercase());
            }
        }
        println!("{} {target} PE imports: {names:?}", package.manifest.id);
    }
    Ok(())
}

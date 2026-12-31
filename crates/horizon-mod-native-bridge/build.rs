fn main() {
    // The Windows toolchains share the C calls and layouts, so a library made with one loads in a
    // game made with another. The launcher compiles mods, and the game they run in, with the GNU one.
    let mut target = std::env::var("TARGET").unwrap();
    if let Some((windows, _)) = target.split_once("-windows-gnu") {
        target = format!("{windows}-windows-msvc");
    }
    println!("cargo:rustc-env=BRIDGE_TARGET={target}");
    #[cfg(feature = "host")]
    generate();
}

#[cfg(feature = "host")]
fn generate() {
    use std::path::PathBuf;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for area in [
        "horizon-mod-api",
        "horizon-mod-vocab",
        "horizon-mod-api-gen",
    ] {
        println!("cargo:rerun-if-changed=../{area}/src");
    }
    let (code, inventory) = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || horizon_mod_api_gen::generate_native_host(&root))
        .unwrap()
        .join()
        .expect("native generator panicked")
        .expect("generating native host");
    horizon_mod_api_gen::write_if_changed(out.join("native.rs"), code).unwrap();
    horizon_mod_api_gen::write_if_changed(out.join("coverage.tsv"), inventory).unwrap();
}

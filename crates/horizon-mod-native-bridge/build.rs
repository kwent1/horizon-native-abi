// The package reader and the author packer use this exact same target map.
#[path = "../horizon-mod-package/src/abi/platform.rs"]
mod platform;

fn main() {
    let target = std::env::var("TARGET").unwrap();
    println!("cargo:rustc-env=BRIDGE_TARGET={target}");
    println!(
        "cargo:rustc-env=BRIDGE_PACKAGE_TARGET={}",
        platform::canonical_target(&target).unwrap_or(&target)
    );
    println!("cargo:rerun-if-changed=../horizon-mod-package/src/abi/platform.rs");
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

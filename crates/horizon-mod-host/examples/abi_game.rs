//! Stands in for the game in `tools/launcher_abi_mod.py`: it answers `--launch-api` as the game
//! does and loads the packages a launcher hands over with the game's own loader, then ends. It
//! needs no Minecraft files, so it runs on a computer that has nothing installed.
fn main() {
    horizon_mod_host::register_platform();
    if std::env::args().any(|arg| arg == "--launch-api") {
        let native_abi = horizon_mod_package::abi::support();
        println!(
            "{}",
            serde_json::json!({ "content": { "native_abi": native_abi } })
        );
        return;
    }
    let folder = std::env::current_dir().expect("a working folder");
    match horizon_mod_host::load_ready_made(&folder) {
        Ok(mods) => {
            for (id, version) in mods {
                println!("loaded {id} {version}");
            }
            println!("game started");
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

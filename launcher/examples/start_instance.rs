//! Runs a program as the selected instance's game, for `tools/launcher_abi_mod.py`: what Play does
//! once the account and the prepared files are checked, which a test computer doesn't have.
fn main() -> Result<(), String> {
    let program = std::env::args_os().nth(1).ok_or("name a program")?;
    let instance = horizon_launcher::instances::selected();
    let mut game = std::process::Command::new(program);
    game.current_dir(&instance.home);
    horizon_launcher::instances::apply(&mut game, &instance)?;
    let status = game.status().map_err(|e| e.to_string())?;
    std::process::exit(status.code().unwrap_or(1));
}

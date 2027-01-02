//! Author-side package creation only; playback never enters the compiler path.
use super::*;

#[derive(clap::Args)]
pub(super) struct Options {
    /// A mod folder, a folder of them, or a .hmod; for a mod with `[abi]`, also its manifest
    folder: PathBuf,
    /// Where the finished .hmod files go
    #[arg(long, value_name = "DIR")]
    output: PathBuf,
    /// The installed version to make the mods for (default: the newest installed one). Not for
    /// mods with `[abi]`, which aren't made for one version
    #[arg(long)]
    version: Option<String>,
    /// Also take the ready-made builds of this .hmod of the same mod, made on another
    /// platform or for another version of the game. Can be given more than once
    #[arg(long, value_name = "FILE")]
    add: Vec<PathBuf>,
    /// Leave the source out: a mod with `[native]` then plays only on the versions it has
    /// builds for
    #[arg(long)]
    without_source: bool,
    /// Compile all selected exact-build native mods into one author-combined patch.
    /// Distribute the complete set of packages together.
    #[arg(long)]
    together: bool,
    /// Author exact-build [native] libraries for the dedicated server SDK, not the client.
    /// Combined group packages and [abi] packages are not made by this option.
    #[arg(long, conflicts_with = "together")]
    server: bool,
    /// Approve compiling these mods and the crates they use, this once
    #[arg(long)]
    trust_native_code: bool,
    /// Print each command and its full output
    #[arg(long)]
    verbose: bool,
}

/// Generated ABI packages have their own author route; exact-build author options cannot
/// silently select that route (including a server/both [abi] manifest).
fn validate_abi_pack_options(server: bool, together: bool, version: bool) -> Result<(), String> {
    if server {
        return Err("--server is only for exact-build [native] mods, not [abi].".into());
    }
    if together {
        return Err("--together is only for exact-build [native] mods, not [abi].".into());
    }
    if version {
        return Err(
            "A mod with [abi] isn't made for one version of the game: leave --version out.".into(),
        );
    }
    Ok(())
}

pub(super) fn run(options: Options) -> Result<(), String> {
    let Options {
        folder,
        output,
        version,
        add,
        without_source,
        together,
        server,
        trust_native_code,
        verbose,
    } = options;
    let ready = abi_mods::pack::manifests(&folder)?;
    if !ready.is_empty() {
        validate_abi_pack_options(server, together, version.is_some())?;
    }
    native_permission(trust_native_code)?;
    let _lists = native_mods::Operation::start();
    if !ready.is_empty() {
        pack_abi(&ready, &output, &add, !without_source)?;
        return Ok(());
    }
    if trust_native_code {
        native_mods::trust_native_code();
    }
    let base = match &version {
        Some(version) => backend::resolve_version(Some(version))?,
        None => native_mods::base_for(None, &backend::installed(), true)
            .ok_or_else(backend::no_version_installed)?,
    };
    let progress = native_progress(std::io::stderr().is_terminal());
    let packed = native_mods::pack(
        &base,
        &folder,
        &native_mods::Pack {
            output,
            source: !without_source,
            together,
            server,
            add,
        },
        native_mods::Diagnostics {
            verbose,
            ..Default::default()
        },
        |step| {
            if let Some(label) = progress(step) {
                eprintln!("{label}");
            }
        },
        registry_consent,
    )?;
    for package in packed {
        println!("{}", package.path.display());
        for (horizon, target) in package.builds {
            println!("  {} {target}", &horizon[..7]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_pack_together_is_explicit_and_defaults_to_standalone() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).unwrap().command;
        assert!(matches!(
            parse(&[
                "horizon-launcher",
                "native-pack",
                "mods",
                "--output",
                "packed"
            ]),
            Some(Cmd::NativePack(Options {
                together: false,
                server: false,
                ..
            }))
        ));
        assert!(matches!(
            parse(&[
                "horizon-launcher",
                "native-pack",
                "mods",
                "--output",
                "packed",
                "--together",
                "--without-source"
            ]),
            Some(Cmd::NativePack(Options {
                together: true,
                server: false,
                without_source: true,
                ..
            }))
        ));
    }

    #[test]
    fn native_pack_server_is_explicit_and_refuses_abi_or_combined_routes() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                [
                    &[
                        "horizon-launcher",
                        "native-pack",
                        "mods",
                        "--output",
                        "packed",
                    ][..],
                    args,
                ]
                .concat(),
            )
        };
        assert!(matches!(
            parse(&["--server", "--without-source", "--trust-native-code"])
                .unwrap()
                .command,
            Some(Cmd::NativePack(Options {
                server: true,
                together: false,
                without_source: true,
                trust_native_code: true,
                ..
            }))
        ));
        assert!(parse(&["--server", "--together"]).is_err());
        assert!(validate_abi_pack_options(true, false, false)
            .unwrap_err()
            .contains("exact-build [native]"));
        assert!(validate_abi_pack_options(false, true, false).is_err());
        assert!(validate_abi_pack_options(false, false, true).is_err());
        assert!(validate_abi_pack_options(false, false, false).is_ok());
    }
}

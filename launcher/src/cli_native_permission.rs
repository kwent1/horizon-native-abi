use super::*;

pub(super) fn native_permission(trust: bool) -> Result<(), String> {
    if trust {
        backend::Settings::load().allow_native_mods()?;
    }
    native_mods::require_consent().map_err(String::from)
}

pub(super) fn github_native(
    home: &Path,
    java: bool,
    found: &github_mods::Resolved,
    only: Option<&str>,
    all: bool,
    trust: bool,
    game: &abi_mods::Game,
) -> Result<(), String> {
    if java {
        return Err("Native mods from GitHub are for Horizon instances.".into());
    }
    println!("{}", found.label());
    println!("Source, to read: {}", found.source_url());
    eprintln!("{}", github_mods::WARNING);
    if !trust {
        native_mods::require_consent().map_err(String::from)?;
    }
    let mods = match github_mods::fetch(found, only, github_mods::Want::of(home, only))? {
        github_mods::Fetched::Mods(mods) => mods,
        github_mods::Fetched::Ready(ready) => {
            let settings = backend::Settings::load();
            let offer = abi_mods::offer_github(home, found, &ready, game, &settings)?;
            return ready_native(offer, settings, trust, false);
        }
    };
    native_permission(trust)?;
    let chosen = github_mods::choose(&mods, only, all)?;
    let chosen: Vec<github_mods::Packed> = chosen.into_iter().cloned().collect();
    let plan = github_mods::plan_for(home, &chosen)?;
    for dep in &plan.install {
        println!(
            "Also installing {} {} from the Horizon registry (required), sha256 {}.",
            dep.id, dep.version, dep.sha256
        );
    }
    for on in &plan.enable {
        println!("Turning on {} {} (required).", on.id, on.version);
    }
    let done = github_mods::install_planned(home, found, &chosen, &plan, &|_, _| {})?;
    for o in done {
        println!(
            "Installed {} {} from GitHub ({}), sha256 {}.",
            o.id,
            o.version,
            o.label(),
            o.sha256
        );
    }
    println!("Build it next: horizon-launcher native-build --trust-native-code");
    Ok(())
}

/// Says what a ready-made native mod is and installs it, once the player trusts these bytes: by
/// `--trust-native-code` now, or by an answer they gave about the same file before.
pub(super) fn ready_native(
    offer: abi_mods::Offer,
    mut settings: backend::Settings,
    trust: bool,
    as_json: bool,
) -> Result<(), String> {
    if !as_json {
        println!("{} {}", offer.title(), offer.version);
        if !offer.authors.is_empty() {
            println!("  by {}", offer.authors);
        }
        println!("  sha256 {}", offer.sha256);
        println!("  library for {}", offer.target);
        if offer.clipboard {
            println!("  can read and change the clipboard");
        }
    }
    eprintln!("{}", abi_mods::warning());
    if trust {
        abi_mods::trust(&offer, &mut settings)?;
    } else if !offer.trusted {
        return Err("Nothing was installed. To allow exactly this file, run the command again with --trust-native-code.".into());
    }
    let done = abi_mods::install(&offer, &settings)?;
    said(&done, as_json, "Installed");
    Ok(())
}

pub(super) fn said(mod_: &abi_mods::Installed, as_json: bool, what: &str) {
    if as_json {
        json(ready_json(mod_));
        return;
    }
    println!(
        "{what} {} {}, sha256 {}.",
        mod_.id, mod_.current.version, mod_.current.sha256
    );
    if let Some(previous) = &mod_.previous {
        println!(
            "To go back to {}: horizon-launcher mods rollback {}",
            previous.version, mod_.id
        );
    }
}

pub(super) fn ready_json(mod_: &abi_mods::Installed) -> serde_json::Value {
    serde_json::json!({
        "id": mod_.id, "version": mod_.current.version, "sha256": mod_.current.sha256,
        "file": mod_.file(), "enabled": mod_.enabled, "ready_made": true,
        "previous": mod_.previous.as_ref().map(|p| &p.version),
        "source": mod_.current.origin.as_ref().map(|o| o.label()),
    })
}

pub(super) fn registry_consent(inventory: &native_mods::RegistryInventory) -> bool {
    eprintln!("{}\n{}", inventory.label(), inventory.detail());
    // A changed graph reaches this callback only with this build's explicit flag.
    true
}

/// Compiles and packs the mods of `manifests`, each with `[abi]`, for `native-pack`.
pub(super) fn pack_abi(
    manifests: &[PathBuf],
    output: &Path,
    add: &[PathBuf],
    source: bool,
) -> Result<(), String> {
    let progress = native_progress(std::io::stderr().is_terminal());
    let pack = abi_mods::pack::Pack {
        output,
        source,
        add,
    };
    let packed = abi_mods::pack::pack(manifests, &pack, |done| {
        if let Some(label) = progress(native_mods::Step::Rust(done)) {
            eprintln!("{label}");
        }
    })?;
    for package in packed {
        println!("{}", package.path.display());
        for target in package.targets {
            println!("  {target}");
        }
        if source {
            println!("  its source, to read (--without-source leaves it out)");
        }
    }
    Ok(())
}

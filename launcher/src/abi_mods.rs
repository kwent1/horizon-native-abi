//! Ready-made native mods (`docs/native-abi-package.md`): `.hmod` packages with a compiled library
//! for each platform, which run without Rust or a build.
//!
//! They live apart from the other mods, in `horizon-abi-mods/<id>/` of a game folder: `mod.json`
//! names the current package and the one before it, and each package is kept as `<sha256>.hmod`.
//! No other reader looks there, so none takes one for a mod without program code.
//!
//! A library runs with all the player's rights from the moment it loads. So the player is shown an
//! [`Offer`] and trusts exactly those bytes ([`trust`]): [`install`] refuses any other, an update
//! is asked about again, and [`apply`] hands the game only packages that are still the trusted ones.
use crate::{
    backend::Settings,
    browser::{java, lock_home},
    github_mods::{self, Origin},
    i18n::{tr, trf},
};
pub use horizon_platform::mod_package::abi::Support;
use horizon_platform::mod_package::{abi::AbiPackage, icon::Icon, manifest::Side, Manifest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::SystemTime,
};

mod kit;
pub mod pack;

/// The folder of these mods in a game folder.
pub const DIR: &str = "horizon-abi-mods";
/// What the game reads the packages' paths from.
const ENV: &str = "HORIZON_EXPERIMENTAL_NATIVE_C";
const RECORD: &str = "mod.json";
const MAX_RECORD: u64 = 64 << 10;
/// The most a whole package may weigh: a few platforms of large libraries.
pub const MAX_PACKAGE: u64 = 512 << 20;

/// What the player is told before trusting one.
pub fn warning() -> &'static str {
    tr("This mod is a ready-made program that runs inside your game. Like any program you install, it can read and change your files. Nobody at Horizon has checked it. Allow it only if you trust who made it.")
}

/// Which of these packages the instance's game opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Game {
    Opens(Support),
    /// It answered, and opens none.
    Cannot,
    /// No game is installed yet, or it gave no answer.
    Unknown,
}

impl Game {
    /// From a game's `--launch-api` reply.
    fn from_reply(reply: &serde_json::Value) -> Self {
        match reply["content"].get("native_abi") {
            None => Self::Cannot,
            Some(support) => match Support::deserialize(support) {
                Ok(support) => Self::Opens(support),
                Err(_) => Self::Cannot,
            },
        }
    }

    /// Asks the game at `program`, which can take seconds the first time: never on the window's
    /// thread. An answer is kept while the program stays the same.
    pub fn ask(program: &Path) -> Self {
        type Known = HashMap<PathBuf, (u64, Option<SystemTime>, Game)>;
        static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
        let Ok(meta) = fs::metadata(program) else {
            return Self::Unknown;
        };
        let (len, time) = (meta.len(), meta.modified().ok());
        let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((l, t, game)) = known().get_or_insert_default().get(program) {
            if (*l, *t) == (len, time) {
                return game.clone();
            }
        }
        let Some(reply) = crate::game_shader_api::launch_api(program) else {
            return Self::Unknown;
        };
        let game = Self::from_reply(&reply);
        let entry = (len, time, game.clone());
        known()
            .get_or_insert_default()
            .insert(program.to_owned(), entry);
        game
    }

    /// The game of installed version `tag`.
    pub fn of_version(tag: &str) -> Self {
        Self::ask(&crate::backend::client_program(tag))
    }

    /// The library of `package` this game loads, or why there is none. The one place that chooses:
    /// a package with libraries for single game builds would be matched here too.
    fn library(&self, package: &AbiPackage) -> Result<String, String> {
        match self {
            Self::Cannot => Err(tr("This version of Horizon can't open ready-made native mods. Choose a version that can.").into()),
            Self::Opens(game) => {
                let bridge = package.manifest.abi.map_or(0, |abi| abi.bridge);
                if !game.bridge.contains(&bridge) {
                    return Err(tr("This mod is made for another version of the native bridge. Update the mod or Horizon.").into());
                }
                package.digest(&game.target).map_err(|e| e.to_string())?;
                Ok(game.target.clone())
            }
            Self::Unknown => {
                let here = here();
                let own = format!("{}-{here}", std::env::consts::ARCH);
                let mut targets: Vec<&str> =
                    package.targets().filter(|t| t.ends_with(here)).collect();
                // The computer's own first: another only fits a game for that one.
                targets.sort_by_key(|t| *t != own);
                targets.first().map(|t| (*t).to_owned()).ok_or_else(|| {
                    trf(
                        "This mod has no library for this computer. It has: {platforms}.",
                        &[("platforms", &package.targets().collect::<Vec<_>>().join(", "))],
                    )
                })
            }
        }
    }
}

/// Positive admission evidence for a version choice, distinct from the
/// display/offer memo. Both answers come from one current executable probe.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PickerGame {
    pub(crate) game: Game,
    pub(crate) content_api: Option<Vec<String>>,
}

impl PickerGame {
    fn unknown() -> Self {
        Self {
            game: Game::Unknown,
            content_api: None,
        }
    }

    fn from_reply(reply: &serde_json::Value) -> Self {
        Self {
            game: Game::from_reply(reply),
            content_api: reply
                .pointer("/content/mod/api")
                .and_then(|api| serde_json::from_value(api.clone()).ok()),
        }
    }

    /// Evidence for a version choice, not a redraw hint. Always ask anew:
    /// another executable can have the old file's length and timestamp. A
    /// replacement during the bounded probe invalidates its answer as well.
    pub(crate) fn ask_current(program: &Path) -> Self {
        let regular = || fs::symlink_metadata(program).is_ok_and(|meta| meta.is_file());
        if !regular() {
            return Self::unknown();
        }
        let Ok(before) = digest(program) else {
            return Self::unknown();
        };
        let Some(reply) = crate::game_shader_api::launch_api(program) else {
            return Self::unknown();
        };
        if !regular() || !digest(program).is_ok_and(|after| after == before) {
            return Self::unknown();
        }
        Self::from_reply(&reply)
    }
}

/// The end of this system's platform names.
fn here() -> &'static str {
    match std::env::consts::OS {
        "windows" => "pc-windows-msvc",
        "macos" => "apple-darwin",
        _ => "unknown-linux-gnu",
    }
}

/// One installed package of a mod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    /// The SHA-256 of the whole `.hmod`: what the player trusted.
    pub sha256: String,
    /// The GitHub release it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    current: Release,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Release>,
}

/// An installed mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub current: Release,
    /// What [`rollback`] goes back to.
    pub previous: Option<Release>,
    pub enabled: bool,
}

impl Installed {
    /// Its current package, as a path from the game folder.
    pub fn file(&self) -> String {
        format!("{DIR}/{}/{}.hmod", self.id, self.current.sha256)
    }
}

/// Text from a mod's manifest on one line, without what could forge or hide parts of a question.
pub fn clean(raw: &str) -> String {
    let mut out = String::new();
    let mut spaced = true;
    for ch in raw.chars() {
        if ch.is_whitespace()
            || ch.is_control()
            || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            if !spaced && !out.is_empty() {
                out.push(' ');
            }
            spaced = true;
        } else {
            out.push(ch);
            spaced = false;
        }
    }
    let trimmed = out.trim();
    trimmed
        .chars()
        .take(80)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A checked package and what the player is asked about it. It holds its own copy of the file, so
/// what is installed is what was asked about, whatever happens to the original meanwhile.
#[derive(Clone, Debug)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub authors: String,
    pub version: String,
    pub sha256: String,
    /// The platform whose library runs here.
    pub target: String,
    /// It may read and write the clipboard.
    pub clipboard: bool,
    pub origin: Option<Origin>,
    /// The version it replaces.
    pub replaces: Option<String>,
    /// The player already trusted these bytes.
    pub trusted: bool,
    home: PathBuf,
    file: Arc<tempfile::NamedTempFile>,
    /// The file the player put into the mods folder: the install takes its place.
    put_in: Option<PathBuf>,
}

impl Offer {
    /// The name with the id: a name alone could pass for another mod.
    pub fn title(&self) -> String {
        match self.name.is_empty() || self.name == self.id {
            true => self.id.clone(),
            false => format!("{} ({})", self.name, self.id),
        }
    }

    /// The platform as players know it.
    pub fn platform(&self) -> &str {
        match self.target.as_str() {
            "x86_64-pc-windows-msvc" => "Windows (x64)",
            "aarch64-pc-windows-msvc" => "Windows (ARM64)",
            "x86_64-unknown-linux-gnu" => "Linux (x64)",
            "aarch64-unknown-linux-gnu" => "Linux (ARM64)",
            "x86_64-apple-darwin" => "macOS (Intel)",
            "aarch64-apple-darwin" => "macOS (Apple Silicon)",
            other => other,
        }
    }
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn at<E: std::fmt::Display>(path: &Path) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn digest(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hex(hash.finalize()))
}

/// Whether the file at `path` is one of these packages, whole or not.
pub fn is_package(path: &Path) -> bool {
    !matches!(
        AbiPackage::open(path),
        Err(horizon_platform::mod_package::abi::AbiError::NotAbi { .. })
    ) && fs::File::open(path).is_ok_and(|file| {
        zip::ZipArchive::new(file).is_ok_and(|zip| {
            zip.index_for_name(horizon_platform::mod_package::abi::RECORD)
                .is_some()
        })
    })
}

/// Reads the package in `file` for the game folder `home`: nothing in it runs and nothing is
/// installed.
pub fn offer(home: &Path, file: &Path, game: &Game, settings: &Settings) -> Result<Offer, String> {
    let source = fs::File::open(file).map_err(at(file))?;
    let mut offer = offer_from(home, source, game, settings)?;
    offer.put_in = put_in(home).into_iter().find(|path| path == file);
    Ok(offer)
}

/// The packages the player put into the game folder's mods folders by hand, as with a Java jar.
/// The game reads none of them there: each waits to be asked about.
pub fn put_in(home: &Path) -> Vec<PathBuf> {
    use horizon_platform::mod_package::mod_list::{DIR, NATIVE_DIR};
    let mut out: Vec<PathBuf> = [DIR, NATIVE_DIR]
        .iter()
        .filter_map(|dir| fs::read_dir(home.join(dir)).ok())
        .flat_map(|entries| entries.flatten().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "hmod") && is_package(path))
        .collect();
    out.sort();
    out
}

/// [`offer`] for a package read from `source`.
pub fn offer_from(
    home: &Path,
    source: impl Read,
    game: &Game,
    settings: &Settings,
) -> Result<Offer, String> {
    // Not in the game folder: a launcher that is killed would leave it there.
    let dir = std::env::temp_dir();
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(at(&dir))?;
    let copied = std::io::copy(&mut source.take(MAX_PACKAGE + 1), &mut file).map_err(at(&dir))?;
    if copied > MAX_PACKAGE {
        return Err(tr("The file is too big for a mod.").into());
    }
    file.flush().map_err(at(&dir))?;
    let mut package = AbiPackage::open(file.path()).map_err(|e| e.to_string())?;
    let target = check(&mut package, game)?;
    let sha256 = digest(file.path()).map_err(at(file.path()))?;
    let manifest = &package.manifest;
    if other_kind(home, &manifest.id) {
        return Err(trf(
            "{id} is already installed as another kind of mod. Remove that one first.",
            &[("id", &manifest.id)],
        ));
    }
    let replaces = read(home, &manifest.id)?.map(|m| m.current.version);
    Ok(Offer {
        id: manifest.id.clone(),
        name: clean(&manifest.name),
        authors: clean(&manifest.authors.join(", ")),
        version: clean(&manifest.version),
        target,
        clipboard: manifest.abi.is_some_and(|abi| abi.clipboard),
        origin: None,
        replaces,
        trusted: trusted(settings, &manifest.id, &sha256),
        sha256,
        home: home.to_owned(),
        file: Arc::new(file),
        put_in: None,
    })
}

/// [`offer`] for the package a GitHub release gave.
pub fn offer_github(
    home: &Path,
    found: &github_mods::Resolved,
    ready: &github_mods::Ready,
    game: &Game,
    settings: &Settings,
) -> Result<Offer, String> {
    let mut offer = offer_from(home, ready.bytes.as_slice(), game, settings)?;
    offer.origin = Some(Origin {
        id: offer.id.clone(),
        version: offer.version.clone(),
        owner: found.owner.clone(),
        repo: found.repo.clone(),
        tag: found.tag.clone(),
        commit: found.commit.clone(),
        asset: Some(ready.asset.clone()),
        sha256: offer.sha256.clone(),
    });
    Ok(offer)
}

/// What the game would refuse the package for, found before anything is installed.
fn check(package: &mut AbiPackage, game: &Game) -> Result<String, String> {
    if package.manifest.side != Side::Client {
        return Err(tr("Ready-made native mods run in the player's game only, and this one asks for the server.").into());
    }
    let target = game.library(package)?;
    package.library(&target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Whether a mod of another kind has this id: two mods can't share one.
fn other_kind(home: &Path, id: &str) -> bool {
    github_mods::installed_mods(home).iter().any(|m| m.id == id)
}

/// The key of a mod's trusted packages among the saved native-mod permissions.
fn key(id: &str) -> String {
    format!("!abi-v1:{id}")
}

/// Whether the player trusted exactly these bytes as mod `id`.
pub fn trusted(settings: &Settings, id: &str, sha256: &str) -> bool {
    settings.native_mod_consented(&key(id), sha256)
}

/// Whether any package is trusted, for the setting that takes the permission back.
pub fn any_trusted(settings: &Settings) -> bool {
    settings
        .native_mod_consents
        .keys()
        .any(|k| k.starts_with("!abi-v1:"))
}

/// Records that the player trusts this package, and only this one: mods that are built here keep
/// asking for their own permission.
pub fn trust(offer: &Offer, settings: &mut Settings) -> Result<(), String> {
    let grant = (key(&offer.id), offer.sha256.clone());
    settings.edit_consents(|saved| saved.record_consents(&[grant]))
}

/// The installed package again, to ask about it once more after the permission was taken back.
pub fn offer_installed(
    home: &Path,
    id: &str,
    game: &Game,
    settings: &Settings,
) -> Result<Offer, String> {
    let found = installed(home, id)?;
    let file = intact(home, id, &found.current)?;
    let mut again = offer(home, &file, game, settings)?;
    again.origin = found.current.origin;
    again.replaces = None;
    Ok(again)
}

fn path_of(home: &Path, id: &str, release: &Release) -> PathBuf {
    home.join(DIR)
        .join(id)
        .join(format!("{}.hmod", release.sha256))
}

/// The package's path, once its bytes are still the ones installed.
fn intact(home: &Path, id: &str, release: &Release) -> Result<PathBuf, String> {
    let path = path_of(home, id, release);
    match digest(&path) {
        Ok(found) if found == release.sha256 => Ok(path),
        Ok(_) => Err(tr("The mod's file changed since you allowed it. Install it again.").into()),
        Err(_) => Err(tr("The mod's file is missing. Install it again.").into()),
    }
}

fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn read(home: &Path, id: &str) -> Result<Option<Installed>, String> {
    let path = home.join(DIR).join(id).join(RECORD);
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(at(&path)(e)),
    };
    let record: Record = serde_json::from_reader(file.take(MAX_RECORD))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // The digests name files.
    if [Some(&record.current), record.previous.as_ref()]
        .into_iter()
        .flatten()
        .any(|r| !is_digest(&r.sha256))
    {
        return Err(format!("{}: invalid sha256", path.display()));
    }
    Ok(Some(Installed {
        id: id.to_owned(),
        current: record.current,
        previous: record.previous,
        enabled: java::is_enabled(home, id),
    }))
}

/// Mod `id`, or an error that it isn't installed.
pub fn installed(home: &Path, id: &str) -> Result<Installed, String> {
    let found = if is_id(id) { read(home, id)? } else { None };
    found.ok_or_else(|| trf("{id} is not installed.", &[("id", id)]))
}

/// The installed mods by id. One whose record can't be read is left out, with a line in the log.
pub fn list(home: &Path) -> Vec<Installed> {
    let Ok(folders) = fs::read_dir(home.join(DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<Installed> = folders
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| is_id(id))
        .filter_map(|id| {
            read(home, &id).unwrap_or_else(|error| {
                eprintln!("{id}: {error}");
                None
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// A read-only snapshot for an explicit version choice. Keep the opened
/// archive used for admission; the picker checks its exact digest and permission
/// again before committing a choice, just as it rechecks ordinary mods.
pub(crate) struct PickerReady {
    pub(crate) manifest: Manifest,
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
    package: std::cell::RefCell<AbiPackage>,
}

impl PickerReady {
    /// Check the candidate's reported bridge and target, and the actual library,
    /// without loading guest code. The caller must have a known game response;
    /// the permissive Unknown case is only for offers, not a version fit.
    pub(crate) fn fits(&self, game: &Game) -> bool {
        matches!(game, Game::Opens(_)) && check(&mut self.package.borrow_mut(), game).is_ok()
    }
}

/// Ready packages named by the picker's immutable on/off snapshot. Unlike
/// [`list`], a broken record or unavailable/untrusted package is an error:
/// omitting one must not turn an incompatible choice into a match.
pub(crate) fn picker_packages<'a>(
    home: &Path,
    enabled: impl IntoIterator<Item = &'a str>,
    settings: impl FnOnce() -> Result<Settings, String>,
) -> Result<Vec<PickerReady>, String> {
    let mut installed = Vec::new();
    for id in enabled {
        if is_id(id) {
            if let Some(found) = read(home, id)? {
                installed.push(found);
            }
        }
    }
    if installed.is_empty() {
        return Ok(Vec::new());
    }
    let settings = settings()?;
    installed
        .into_iter()
        .map(|found| {
            if !found.enabled || !trusted(&settings, &found.id, &found.current.sha256) {
                return Err(Held::Permission.reason().into());
            }
            let path = intact(home, &found.id, &found.current)?;
            let package = AbiPackage::open(&path).map_err(|e| e.to_string())?;
            if package.manifest.id != found.id || package.manifest.version != found.current.version
            {
                return Err(tr("The mod's file is of another mod. Install it again.").into());
            }
            Ok(PickerReady {
                manifest: package.manifest.clone(),
                path,
                sha256: found.current.sha256,
                package: std::cell::RefCell::new(package),
            })
        })
        .collect()
}

/// The files that change with these mods, for [`crate::native_status::files_fingerprint`].
pub(crate) fn records(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(home.join(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path().join(RECORD))
        .collect();
    out.sort();
    out
}

/// The name and picture inside the installed package.
pub fn face(home: &Path, found: &Installed) -> Option<(String, Option<Icon>)> {
    let package = AbiPackage::open(&path_of(home, &found.id, &found.current)).ok()?;
    let name = clean(&package.manifest.name);
    Some((name, package.icon))
}

/// Writes the record in one step and drops the packages it no longer names.
fn write(home: &Path, id: &str, record: &Record) -> Result<(), String> {
    let dir = home.join(DIR).join(id);
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    let mut part = tempfile::NamedTempFile::new_in(&dir).map_err(at(&dir))?;
    part.write_all(&bytes)
        .and_then(|()| part.as_file().sync_all())
        .map_err(at(&dir))?;
    part.persist(dir.join(RECORD))
        .map_err(|e| at(&dir)(e.error))?;
    let kept: Vec<String> = [Some(&record.current), record.previous.as_ref()]
        .into_iter()
        .flatten()
        .map(|r| format!("{}.hmod", r.sha256))
        .collect();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // A running game can hold one open: the next change takes it.
        if name.ends_with(".hmod") && !kept.contains(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Installs a trusted package, or updates the mod to it and keeps the version before for
/// [`rollback`]. A new mod is turned on, and so is one installed again; an update leaves the
/// switch as it is.
pub fn install(offer: &Offer, settings: &Settings) -> Result<Installed, String> {
    let (home, id) = (&offer.home, &offer.id);
    if !trusted(settings, id, &offer.sha256) {
        return Err(tr("Allow this mod first: it is a program that runs with your rights.").into());
    }
    let _lock = lock_home(home).map_err(|e| e.to_string())?;
    if other_kind(home, id) {
        return Err(trf(
            "{id} is already installed as another kind of mod. Remove that one first.",
            &[("id", id)],
        ));
    }
    let current = Release {
        version: offer.version.clone(),
        sha256: offer.sha256.clone(),
        origin: offer.origin.clone(),
    };
    let old = read(home, id)?;
    let turn_on = old
        .as_ref()
        .is_none_or(|old| old.current.sha256 == current.sha256);
    let previous = old.and_then(|old| match old.current.sha256 == current.sha256 {
        true => old.previous,
        false => Some(old.current),
    });
    let path = path_of(home, id, &current);
    let dir = home.join(DIR).join(id);
    fs::create_dir_all(&dir).map_err(at(&dir))?;
    if !digest(&path).is_ok_and(|found| found == current.sha256) {
        // The copy that was asked about, checked once more as it is written.
        let mut part = tempfile::NamedTempFile::new_in(&dir).map_err(at(&dir))?;
        let mut source = fs::File::open(offer.file.path()).map_err(at(offer.file.path()))?;
        std::io::copy(&mut source, &mut part)
            .and_then(|_| part.as_file().sync_all())
            .map_err(at(&dir))?;
        if digest(part.path()).map_err(at(&dir))? != current.sha256 {
            return Err(
                tr("The mod's file changed since you allowed it. Install it again.").into(),
            );
        }
        part.persist(&path).map_err(|e| at(&path)(e.error))?;
    }
    write(home, id, &Record { current, previous })?;
    if turn_on {
        java::set_enabled(home, id, true)?;
    }
    // Only the file that was asked about, not one that replaced it meanwhile.
    if let Some(path) = &offer.put_in {
        if digest(path).is_ok_and(|found| found == offer.sha256) {
            let _ = fs::remove_file(path);
        }
    }
    installed(home, id)
}

/// Goes back to the package before the last change. A second time returns to the newer one. The
/// player already trusted both, so this asks nothing unless the permission was taken back since.
pub fn rollback(home: &Path, id: &str) -> Result<Installed, String> {
    let _lock = lock_home(home).map_err(|e| e.to_string())?;
    let found = installed(home, id)?;
    let Some(previous) = found.previous else {
        return Err(trf(
            "{id} has no earlier version to go back to.",
            &[("id", id)],
        ));
    };
    intact(home, id, &previous)?;
    write(
        home,
        id,
        &Record {
            current: previous,
            previous: Some(found.current),
        },
    )?;
    installed(home, id)
}

/// Switches off every one of these mods in `home`, for when the permission is taken back.
pub fn turn_off(home: &Path) -> Result<(), (String, String)> {
    for found in list(home).into_iter().filter(|m| m.enabled) {
        java::set_enabled(home, &found.id, false).map_err(|e| (found.id, e))?;
    }
    Ok(())
}

/// Removes the mod, with the version kept for going back.
pub fn remove(home: &Path, id: &str) -> Result<(), String> {
    let _lock = lock_home(home).map_err(|e| e.to_string())?;
    if !is_id(id) || !home.join(DIR).join(id).is_dir() {
        return Err(trf("{id} is not installed.", &[("id", id)]));
    }
    java::set_enabled(home, id, false)?;
    let dir = home.join(DIR).join(id);
    fs::remove_dir_all(&dir).map_err(at(&dir))
}

/// Why an installed mod that is on stays out of the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// The player hasn't trusted these bytes, or took it back.
    Permission,
    /// Another reason, in words.
    Because(String),
}

impl Held {
    pub fn reason(&self) -> &str {
        match self {
            Self::Permission => tr("Not allowed to run yet."),
            Self::Because(why) => why,
        }
    }
}

/// What a start does with the mods that are on.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub packages: Vec<PathBuf>,
    pub held: Vec<(String, Held)>,
}

/// Which mods of `home` its game gets, and why it doesn't get the others.
pub fn start(home: &Path, game: &Game, settings: &Settings) -> Start {
    let mut out = Start::default();
    let mut ready: Vec<(Manifest, PathBuf)> = Vec::new();
    let on: Vec<Installed> = list(home).into_iter().filter(|m| m.enabled).collect();
    if on.is_empty() {
        return out;
    }
    let others = github_mods::installed_mods(home);
    for found in on {
        let checked = if !trusted(settings, &found.id, &found.current.sha256) {
            Err(Held::Permission)
        } else if others.iter().any(|m| m.id == found.id) {
            Err(Held::Because(trf(
                "{id} is already installed as another kind of mod. Remove that one first.",
                &[("id", &found.id)],
            )))
        } else {
            intact(home, &found.id, &found.current)
                .and_then(|path| {
                    let mut package = AbiPackage::open(&path).map_err(|e| e.to_string())?;
                    if package.manifest.id != found.id {
                        return Err(
                            tr("The mod's file is of another mod. Install it again.").into()
                        );
                    }
                    check(&mut package, game)?;
                    Ok((package.manifest, path))
                })
                .map_err(Held::Because)
        };
        match checked {
            Ok(package) => ready.push(package),
            Err(held) => out.held.push((found.id, held)),
        }
    }
    // One left out can be what another needs, so again until nothing changes.
    loop {
        let missing = ready.iter().enumerate().find_map(|(i, (manifest, _))| {
            github_mods::requirements_of(manifest)
                .into_iter()
                .find(|need| {
                    !ready
                        .iter()
                        .any(|(m, _)| m.id == need.id && need.matches(&m.version, None))
                        && !others.iter().any(|m| {
                            m.enabled
                                && m.id == need.id
                                && need.matches(&m.version, m.sha256.as_deref())
                        })
                })
                .map(|need| (i, need.id))
        });
        let Some((i, need)) = missing else { break };
        let (manifest, _) = ready.remove(i);
        let why = trf(
            "It needs the mod {id}, which is missing or off.",
            &[("id", &need)],
        );
        out.held.push((manifest.id, Held::Because(why)));
    }
    out.packages = ready.into_iter().map(|(_, path)| path).collect();
    out
}

/// Gives the game `cmd` starts the mods of `home` it can run. The others stay out, each with a
/// line in the log: a mod never stops the player from starting the game.
pub(crate) fn apply(cmd: &mut Command, home: &Path) {
    if !list(home).iter().any(|m| m.enabled) {
        return;
    }
    if std::env::var_os(ENV).is_some_and(|v| !v.is_empty()) {
        eprintln!("{ENV} is set: the installed ready-made mods stay out of this start");
        return;
    }
    let game = Game::ask(Path::new(cmd.get_program()));
    hand_over(cmd, start(home, &game, &Settings::load()));
}

fn hand_over(cmd: &mut Command, start: Start) {
    for (id, held) in &start.held {
        crate::launcher_log::outcome("Start a ready-made native mod", false);
        eprintln!("{id}: {}", held.reason());
    }
    if start.packages.is_empty() {
        return;
    }
    match paths(&start.packages) {
        Ok(value) => {
            cmd.env(ENV, value);
        }
        Err(error) => eprintln!("{error}"),
    }
}

/// The packages as the game reads them: absolute, and separated as in `PATH`.
fn paths(packages: &[PathBuf]) -> Result<OsString, String> {
    let absolute = packages
        .iter()
        .map(|p| std::path::absolute(p).map_err(at(p)))
        .collect::<Result<Vec<_>, _>>()?;
    std::env::join_paths(absolute).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;

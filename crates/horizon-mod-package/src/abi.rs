//! A `.hmod` that carries a mod's compiled native libraries, one per platform.
//!
//! The layout is in `docs/native-abi-package.md`. Reading a package runs none of its code and
//! never compiles the source it may carry. [`Package::read`](crate::Package::read) refuses these
//! packages: only a caller that asks for native code by name opens one, so no reader takes it for
//! a content mod.
use crate::{
    Manifest,
    icon::{Icon, MAX_ICON},
    manifest::{MANIFEST, MAX_MANIFEST, MAX_SOURCE_BYTES, MAX_SOURCE_FILES},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    io::{Read, Write},
    path::{Path, PathBuf},
};

mod platform;
pub use platform::canonical_target;

/// The package's list of libraries and their digests.
pub const RECORD: &str = "abi.json";
/// The folder of the libraries: `abi/<target>/<file>`.
pub const FOLDER: &str = "abi";
/// The record format this build reads.
pub const RECORD_VERSION: u32 = 1;
/// The native bridge revision a manifest's `[abi]` table names.
pub const BRIDGE: u32 = 1;
/// The platform of this program's libraries, once it said it opens these packages.
static OPENS: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Says that this program opens these packages, with the libraries for `target`. A game built
/// without the loader never calls it.
pub fn opens(target: &'static str) {
    let _ = OPENS.set(target);
}

/// The `content.native_abi` of `--launch-api`'s reply: what a launcher checks a package against.
/// `None` in a program that opens none.
pub fn support() -> Option<Support> {
    OPENS.get().map(|target| Support {
        bridge: vec![BRIDGE],
        target: (*target).to_owned(),
    })
}

/// Which packages a game opens, as it says itself.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Support {
    /// The native bridge revisions.
    pub bridge: Vec<u32>,
    /// The platform whose library it loads. Not always the computer's: Windows on ARM and Apple
    /// Silicon also run games for x86-64.
    pub target: String,
}

/// The most one library may weigh, unpacked.
pub const MAX_LIBRARY: u64 = 256 << 20;
const MAX_RECORD: u64 = 64 << 10;

/// The platforms a package may carry, with the library's file name on each. A target has one
/// fixed path, so the record names none.
const TARGETS: [(&str, &str); 6] = [
    ("x86_64-pc-windows-msvc", "mod.dll"),
    ("aarch64-pc-windows-msvc", "mod.dll"),
    ("x86_64-unknown-linux-gnu", "mod.so"),
    ("aarch64-unknown-linux-gnu", "mod.so"),
    ("x86_64-apple-darwin", "mod.dylib"),
    ("aarch64-apple-darwin", "mod.dylib"),
];

/// The library's file name for `target`, or `None` for a platform packages don't carry.
pub fn library_name(target: &str) -> Option<&'static str> {
    TARGETS
        .iter()
        .find(|(name, _)| *name == target)
        .map(|(_, file)| *file)
}

fn library_path(target: &str) -> Option<String> {
    library_name(target).map(|file| format!("{FOLDER}/{target}/{file}"))
}

/// Why a package with compiled libraries is refused.
#[derive(Debug)]
#[non_exhaustive]
pub enum AbiError {
    /// The manifest has no `[abi]` table.
    NotAbi { id: String },
    /// The mod was made for another revision of the native bridge.
    Bridge { found: u32 },
    /// The record is of a format this build doesn't read.
    Record { found: u32 },
    /// The manifest was changed after the package was made.
    ManifestChanged,
    /// A platform name this format doesn't know.
    UnknownTarget(String),
    /// The package has no library for the player's platform.
    NoLibrary { target: String, has: Vec<String> },
    /// The library isn't the one the record names.
    Digest { target: String },
    /// The file isn't a shared library for the platform it is listed under.
    WrongFormat { target: String },
    /// Apple Silicon loads signed code only, and this library has no signature.
    Unsigned { target: String },
    /// A listed library is absent, or a library is not listed.
    Unlisted(String),
    /// Any other broken rule, in the words of the check that found it.
    Invalid(String),
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAbi { id } => write!(f, "{id} has no [abi] table, so no compiled library"),
            Self::Bridge { found } => write!(
                f,
                "the mod is made for native bridge {found}; this Horizon has {BRIDGE}"
            ),
            Self::Record { found } => write!(
                f,
                "{RECORD} has format {found}; this Horizon reads {RECORD_VERSION}"
            ),
            Self::ManifestChanged => {
                write!(f, "{MANIFEST} changed after the package was made")
            }
            Self::UnknownTarget(target) => {
                let known: Vec<_> = TARGETS.iter().map(|(name, _)| *name).collect();
                write!(f, "unknown platform {target}; use {}", known.join(", "))
            }
            Self::NoLibrary { target, has } => write!(
                f,
                "the mod has no library for this platform ({target}); it has {}",
                has.join(", ")
            ),
            Self::Digest { target } => {
                write!(f, "the library for {target} doesn't match its SHA-256")
            }
            Self::WrongFormat { target } => {
                write!(f, "the library for {target} is not a {target} library")
            }
            Self::Unsigned { target } => write!(
                f,
                "the library for {target} has no code signature, so macOS can't load it; sign it with codesign --sign -"
            ),
            Self::Unlisted(path) => write!(f, "{path} and {RECORD} don't agree"),
            Self::Invalid(why) => f.write_str(why),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for AbiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<String> for AbiError {
    fn from(why: String) -> Self {
        Self::Invalid(why)
    }
}

impl From<zip::result::ZipError> for AbiError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Invalid(error.to_string())
    }
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> AbiError {
    let path = path.to_owned();
    move |source| AbiError::Io { path, source }
}

type Result<T> = std::result::Result<T, AbiError>;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    /// The SHA-256 of `horizon-mod.toml`, whose exact bytes each library was compiled with.
    manifest_sha256: String,
    libraries: BTreeMap<String, Library>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Library {
    sha256: String,
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Whether `bytes` begin as a shared library for `target`. The system's loader checks the rest.
fn is_library(target: &str, bytes: &[u8]) -> bool {
    let u16_at = |at: usize| {
        let bytes = bytes.get(at..at.checked_add(2)?)?;
        Some(u16::from_le_bytes(bytes.try_into().ok()?))
    };
    let u32_at = |at: usize| {
        let bytes = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let pe = |machine: u16| {
        let Some(at) = u32_at(60).map(|at| at as usize) else {
            return false;
        };
        let field = |offset: usize| at.checked_add(offset).and_then(u16_at);
        bytes.starts_with(b"MZ")
            && u32_at(at) == Some(u32::from_le_bytes(*b"PE\0\0"))
            && field(4) == Some(machine)
            // IMAGE_FILE_DLL, then the PE32+ optional header.
            && field(22).is_some_and(|flags| flags & 0x2000 != 0)
            && field(24) == Some(0x20b)
    };
    // 64-bit, little-endian, ET_DYN.
    let elf = |machine: u16| {
        bytes.starts_with(b"\x7fELF\x02\x01")
            && u16_at(16) == Some(3)
            && u16_at(18) == Some(machine)
    };
    // MH_MAGIC_64, MH_DYLIB. A universal binary holds several platforms, so it is not one.
    let macho = |cpu: u32| {
        u32_at(0) == Some(0xfeed_facf) && u32_at(4) == Some(cpu) && u32_at(12) == Some(6)
    };
    match target {
        "x86_64-pc-windows-msvc" => pe(0x8664),
        "aarch64-pc-windows-msvc" => pe(0xaa64),
        "x86_64-unknown-linux-gnu" => elf(62),
        "aarch64-unknown-linux-gnu" => elf(183),
        "x86_64-apple-darwin" => macho(0x0100_0007),
        "aarch64-apple-darwin" => macho(0x0100_000c),
        _ => false,
    }
}

/// Whether a 64-bit Mach-O image has a code signature. Only macOS can say whether it is valid.
fn is_signed(bytes: &[u8]) -> bool {
    let u32_at = |at: usize| {
        let bytes = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let mut at = 32;
    for _ in 0..u32_at(16).unwrap_or(0) {
        let (Some(command), Some(size)) = (u32_at(at), u32_at(at + 4)) else {
            return false;
        };
        // LC_CODE_SIGNATURE.
        if command == 0x1d {
            return true;
        }
        // A command is never shorter than its own header.
        if size < 8 {
            return false;
        }
        at = at.saturating_add(size as usize).min(bytes.len());
    }
    false
}

/// Checks that `bytes` can be `target`'s library.
pub(crate) fn check_library(target: &str, bytes: &[u8]) -> Result<()> {
    if !is_library(target, bytes) {
        return Err(AbiError::WrongFormat {
            target: target.to_owned(),
        });
    }
    if target == "aarch64-apple-darwin" && !is_signed(bytes) {
        return Err(AbiError::Unsigned {
            target: target.to_owned(),
        });
    }
    Ok(())
}

/// The manifest of a package with compiled libraries, from its exact text.
pub fn parse_manifest(text: &str) -> Result<Manifest> {
    let manifest = Manifest::parse(text)?;
    match &manifest.abi {
        None => Err(AbiError::NotAbi { id: manifest.id }),
        Some(abi) if abi.bridge != BRIDGE => Err(AbiError::Bridge { found: abi.bridge }),
        Some(_) => Ok(manifest),
    }
}

/// An opened `.hmod` with compiled libraries. Its checks, its manifest and the libraries it hands
/// out come from one open file.
pub struct AbiPackage {
    path: PathBuf,
    pub manifest: Manifest,
    text: String,
    pub icon: Option<Icon>,
    record: Record,
    zip: zip::ZipArchive<std::fs::File>,
}

impl AbiPackage {
    /// Opens the `.hmod` at `path` and checks its layout. A library's own bytes are checked by
    /// [`Self::library`], so a package for six platforms costs the player the reading of one.
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path).map_err(io(path))?;
        let mut zip = zip::ZipArchive::new(file)?;
        let names = names(&mut zip)?;
        let text = String::from_utf8(member(&mut zip, MANIFEST, MAX_MANIFEST)?)
            .map_err(|e| AbiError::Invalid(format!("{MANIFEST}: {e}")))?;
        let manifest = parse_manifest(&text)?;
        let record = record(&member(&mut zip, RECORD, MAX_RECORD)?)?;
        if record.manifest_sha256 != sha256(text.as_bytes()) {
            return Err(AbiError::ManifestChanged);
        }
        check_names(&names, &manifest, &record)?;
        // Decide from validated archive paths. An unrecognised or malformed registry file
        // still requires every client; refuse before reading content or exposing a library.
        if let Some(why) = crate::content::registry_side_refusal(
            &manifest,
            names.iter().map(|(name, _)| name.as_str()),
        ) {
            return Err(why.into());
        }
        let icon = if names.iter().any(|(name, _)| name == "icon.png") {
            Some(Icon::parse(member(&mut zip, "icon.png", MAX_ICON as u64)?)?)
        } else {
            None
        };
        // The same content rules a content mod's files pass, read from the archive.
        for (name, _) in &names {
            if listed_library(&record, name) || name == MANIFEST {
                continue;
            }
            let entry = zip.by_name(name)?;
            crate::manifest::check_file(name, 0, || Ok(entry))
                .map_err(|e| AbiError::Invalid(e.to_string()))?;
        }
        Ok(Self {
            path: path.to_owned(),
            manifest,
            text,
            icon,
            record,
            zip,
        })
    }

    /// The `.hmod` this was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The exact `horizon-mod.toml` text, which each library carries the identity of.
    pub fn manifest_text(&self) -> &str {
        &self.text
    }

    /// The platforms this package has a library for.
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        self.record.libraries.keys().map(String::as_str)
    }

    /// The SHA-256 the record gives for `target`'s library.
    pub fn digest(&self, target: &str) -> Result<&str> {
        self.record
            .libraries
            .get(target)
            .map(|library| library.sha256.as_str())
            .ok_or_else(|| AbiError::NoLibrary {
                target: target.to_owned(),
                has: self.targets().map(str::to_owned).collect(),
            })
    }

    /// `target`'s library, checked against the record and its platform.
    pub fn library(&mut self, target: &str) -> Result<Vec<u8>> {
        let digest = self.digest(target)?.to_owned();
        let path =
            library_path(target).ok_or_else(|| AbiError::UnknownTarget(target.to_owned()))?;
        let bytes = member(&mut self.zip, &path, MAX_LIBRARY)?;
        if sha256(&bytes) != digest {
            return Err(AbiError::Digest {
                target: target.to_owned(),
            });
        }
        check_library(target, &bytes)?;
        Ok(bytes)
    }

    /// Writes `target`'s library to `cache/<sha256>/<file>`, where the system's loader can open
    /// it, and returns that folder. One already there is kept when its bytes are the same.
    pub fn extract(&mut self, target: &str, cache: &Path) -> Result<PathBuf> {
        let file = library_name(target).ok_or_else(|| AbiError::UnknownTarget(target.into()))?;
        let bytes = self.library(target)?;
        let digest = self.digest(target)?;
        let folder = cache.join(digest);
        let path = folder.join(file);
        let present = || std::fs::read(&path).is_ok_and(|found| found == bytes);
        if present() {
            return Ok(folder);
        }
        std::fs::create_dir_all(&folder).map_err(io(&folder))?;
        // Another game starting now sees no library, or a whole one.
        let part = folder.join(format!("{file}.{}.part", std::process::id()));
        let written = std::fs::write(&part, &bytes).and_then(|()| std::fs::rename(&part, &path));
        if let Err(error) = written {
            // The other game may have written it first and hold it open.
            let _ = std::fs::remove_file(&part);
            if !present() {
                return Err(io(&path)(error));
            }
        }
        Ok(folder)
    }
}

/// Every file of the archive and its unpacked size, once its name is one all platforms agree on.
fn names(zip: &mut zip::ZipArchive<std::fs::File>) -> Result<Vec<(String, u64)>> {
    let mut names = Vec::with_capacity(zip.len());
    let mut folded = HashSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let name = entry.name()?.into_owned();
        let path = name.strip_suffix('/').unwrap_or(&name);
        if let Some(why) = crate::manifest::path_problem(path) {
            return Err(format!("invalid package path: {name:?}: {why}; rename it").into());
        }
        if !folded.insert(path.to_ascii_lowercase()) {
            return Err(format!("duplicate package path, ignoring case: {name}").into());
        }
        let kind = entry.unix_mode().unwrap_or_default() & 0o170000;
        if entry.is_dir() && matches!(kind, 0 | 0o040000) {
            continue;
        }
        if !matches!(kind, 0 | 0o100000) {
            return Err(format!("{name}: unsupported file type").into());
        }
        names.push((name, entry.size()));
    }
    Ok(names)
}

fn member(zip: &mut zip::ZipArchive<std::fs::File>, name: &str, most: u64) -> Result<Vec<u8>> {
    let entry = zip
        .by_name(name)
        .map_err(|e| AbiError::Invalid(format!("{name}: {e}")))?;
    let mut bytes = Vec::new();
    entry
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| AbiError::Invalid(format!("{name}: {e}")))?;
    if bytes.len() as u64 > most {
        return Err(format!("{name}: over {most} bytes").into());
    }
    Ok(bytes)
}

fn record(bytes: &[u8]) -> Result<Record> {
    let invalid = |e: serde_json::Error| AbiError::Invalid(format!("{RECORD}: {e}"));
    // The version is read first: a later format may have fields this build doesn't know.
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid)?;
    if let Some(found) = value.get("version").and_then(serde_json::Value::as_u64)
        && found != u64::from(RECORD_VERSION)
    {
        return Err(AbiError::Record {
            found: u32::try_from(found).unwrap_or(u32::MAX),
        });
    }
    let record: Record = serde_json::from_slice(bytes).map_err(invalid)?;
    if record.libraries.is_empty() {
        return Err(format!("{RECORD}: no library is listed").into());
    }
    let hex = |digest: &str| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    for (target, library) in &record.libraries {
        if library_name(target).is_none() {
            return Err(AbiError::UnknownTarget(target.clone()));
        }
        // The digest names a folder in the cache.
        if !hex(&library.sha256) {
            return Err(
                format!("{RECORD}: {target}: sha256 is not 64 lowercase hex digits").into(),
            );
        }
    }
    Ok(record)
}

fn listed_library(record: &Record, name: &str) -> bool {
    record
        .libraries
        .keys()
        .any(|target| library_path(target).as_deref() == Some(name))
}

/// Which files a package may hold: the manifest, the record, the listed libraries, `icon.png`,
/// content, notices such as `LICENSE`, and optionally the mod's source.
fn check_names(names: &[(String, u64)], manifest: &Manifest, record: &Record) -> Result<()> {
    for target in record.libraries.keys() {
        let path =
            library_path(target).ok_or_else(|| AbiError::UnknownTarget(target.to_owned()))?;
        if !names.iter().any(|(name, _)| *name == path) {
            return Err(AbiError::Unlisted(path));
        }
    }
    let (mut content, mut content_bytes) = (0usize, 0u64);
    let (mut sources, mut source_bytes) = (0usize, 0u64);
    let (mut cargo, mut src) = (false, false);
    for (name, size) in names {
        if name == MANIFEST || name == RECORD || name == "icon.png" {
            continue;
        }
        if name.split('/').next() == Some(FOLDER) {
            if !listed_library(record, name) {
                return Err(AbiError::Unlisted(name.clone()));
            }
            continue;
        }
        if name.starts_with("assets/") || name.starts_with("data/") {
            crate::content::check_path(name)?;
            crate::content::check_namespace(name, manifest)?;
            if *size > crate::content::MAX_FILE {
                return Err(format!("{name} exceeds the content file size limit").into());
            }
            content += 1;
            content_bytes = content_bytes.saturating_add(*size);
            continue;
        }
        if !crate::manifest::source_file(name) {
            return Err(format!("unexpected package path: {name}").into());
        }
        cargo |= name == "Cargo.toml";
        src |= name.starts_with("src/");
        sources += 1;
        source_bytes = source_bytes.saturating_add(*size);
    }
    if content > crate::content::max_files() || content_bytes > crate::content::MAX_TOTAL {
        return Err("content exceeds its entry or size limit".to_owned().into());
    }
    if sources > MAX_SOURCE_FILES || source_bytes > MAX_SOURCE_BYTES {
        return Err("source exceeds its entry or size limit".to_owned().into());
    }
    if cargo != src {
        return Err("source needs both Cargo.toml and src/".to_owned().into());
    }
    Ok(())
}

/// Whether `name` is a notice a package always carries when the project has it.
fn notice(name: &str) -> bool {
    !name.contains('/')
        && !matches!(name, "Cargo.toml" | "Cargo.lock" | "build.rs")
        && crate::manifest::source_file(name)
}

/// The `.hmod` bytes of the mod in `project`: `manifest_text` byte for byte, each of `libraries`
/// (target, library), and the project's content, icon and notices. Its source goes in only when
/// `source` says so. [`pack_to`] also reads the result back.
pub fn pack(
    project: &Path,
    manifest_text: &str,
    libraries: &BTreeMap<String, Vec<u8>>,
    source: bool,
) -> Result<Vec<u8>> {
    let manifest = parse_manifest(manifest_text)?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut record = Record {
        version: RECORD_VERSION,
        manifest_sha256: sha256(manifest_text.as_bytes()),
        libraries: BTreeMap::new(),
    };
    for (target, bytes) in libraries {
        let path = library_path(target).ok_or_else(|| AbiError::UnknownTarget(target.clone()))?;
        if !is_library(target, bytes) {
            return Err(AbiError::WrongFormat {
                target: target.clone(),
            });
        }
        let digest = sha256(bytes);
        record
            .libraries
            .insert(target.clone(), Library { sha256: digest });
        files.insert(path, bytes.clone());
    }
    let content = crate::Content::read(project, &manifest)?;
    if let Some(why) = content.server_only_refusal(&manifest) {
        return Err(why.into());
    }
    let mut reader = content.reader()?;
    for name in &content.files {
        files.insert(name.clone(), reader.read(name)?);
    }
    match std::fs::read(project.join("icon.png")) {
        Ok(bytes) => {
            files.insert("icon.png".to_owned(), bytes);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&project.join("icon.png"))(e)),
    }
    project_files(project, project, source, &mut files)?;
    let mut json = serde_json::to_vec_pretty(&record)
        .map_err(|e| AbiError::Invalid(format!("{RECORD}: {e}")))?;
    json.push(b'\n');
    files.insert(RECORD.to_owned(), json);

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    // The manifest comes first, then the rest by name: equal inputs give equal bytes.
    for (name, bytes) in std::iter::once((MANIFEST, manifest_text.as_bytes()))
        .chain(files.iter().map(|(name, bytes)| (name.as_str(), &**bytes)))
    {
        zip.start_file(name, options)?;
        zip.write_all(bytes)
            .map_err(|e| AbiError::Invalid(format!("{name}: {e}")))?;
    }
    Ok(zip.finish()?.into_inner())
}

/// Adds the project's notices, and its source when `source` is set.
fn project_files(
    root: &Path,
    folder: &Path,
    source: bool,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    for entry in std::fs::read_dir(folder).map_err(io(folder))? {
        let entry = entry.map_err(io(folder))?;
        let path = entry.path();
        let name = path
            .strip_prefix(root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| AbiError::Invalid(format!("{}: not a UTF-8 name", path.display())))?
            .replace('\\', "/");
        let kind = entry.file_type().map_err(io(&path))?;
        if kind.is_dir() {
            if source && (name == "src" || name.starts_with("src/")) {
                project_files(root, &path, source, files)?;
            }
        } else if notice(&name) || (source && crate::manifest::source_file(&name)) {
            crate::manifest::check_folder_file(root, &name)?;
            files.insert(name, std::fs::read(&path).map_err(io(&path))?);
        }
    }
    Ok(())
}

/// [`pack`], written to `output` and read back from there. A package that doesn't open is removed.
pub fn pack_to(
    project: &Path,
    manifest_text: &str,
    libraries: &BTreeMap<String, Vec<u8>>,
    source: bool,
    output: &Path,
) -> Result<()> {
    let bytes = pack(project, manifest_text, libraries, source)?;
    let mut file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(io(output))?;
    let checked = file
        .write_all(&bytes)
        .map_err(io(output))
        .and_then(|()| AbiPackage::open(output))
        .and_then(|mut package| {
            libraries
                .keys()
                .try_for_each(|target| package.library(target).map(drop))
        });
    drop(file);
    checked.inspect_err(|_| {
        let _ = std::fs::remove_file(output);
    })
}

#[cfg(test)]
mod tests;

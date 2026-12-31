//! Experimental API-only route. No legacy native record is interpreted here.
use horizon_mod_native_c as abi;
use horizon_mod_package::{Manifest, runtime::Runtime};
use mod_api::{__private::native::BuiltMod, ClientHost, ClientSetupEvent, Hooks, ModEntry, Side};
use object::Object;
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    error::Error,
    fs,
    io::Read,
    mem::size_of,
    path::Path,
    ptr,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

#[cfg(feature = "generated-native")]
mod package;
#[cfg(feature = "native-frame-bench")]
mod profile;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Frame<'a> {
    id: u64,
    host: &'a dyn ClientHost,
    level: Cell<Option<mod_api::LevelRef>>,
}

thread_local! {
    static ACTIVE: Cell<*const ()> = const { Cell::new(ptr::null()) };
}

fn scoped(host: &dyn ClientHost, callback: impl FnOnce(u64) -> i32) -> i32 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if !ACTIVE.get().is_null() {
        return abi::INVALID_HANDLE;
    }
    let Ok(id) = NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)) else {
        return abi::INVALID_HANDLE;
    };
    let frame = Frame {
        id,
        host,
        level: Cell::new(None),
    };
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.set(ptr::null());
        }
    }
    let _reset = Reset;
    ACTIVE.set(ptr::from_ref(&frame).cast());
    callback(id)
}

extern "C" fn hud_mode(handle: u64) -> i32 {
    abi::contain(|| {
        let current = ACTIVE.get();
        if current.is_null() {
            return abi::INVALID_HANDLE;
        }
        // SAFETY: only scoped writes this thread's cell. Reset clears it before the
        // stack frame expires, including on unwind. No pointer comes from the mod.
        let frame = unsafe { &*current.cast::<Frame<'_>>() };
        if handle != frame.id {
            return abi::INVALID_HANDLE;
        }
        abi::encode_hud_mode!(frame.host.hud_mode())
    })
}

const TABLE: abi::Host = abi::Host {
    header: abi::Header::for_type::<abi::Host>(),
    call: abi::CALL,
    read: Some(hud_mode),
};

fn reuse_batches() -> bool {
    #[cfg(feature = "native-frame-bench")]
    {
        static REUSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *REUSE.get_or_init(|| std::env::var_os("HORIZON_ENTITY_LEGACY").is_none())
    }
    #[cfg(not(feature = "native-frame-bench"))]
    true
}

enum Output {
    Rows(*mut abi::EntityRow),
    Ids(*mut u32),
}

unsafe extern "C" fn entity_ids(
    handle: u64,
    bounds: *const abi::Bounds,
    output: *mut u32,
    capacity: u32,
) -> i32 {
    // SAFETY: the caller supplies capacity writable IDs for this invocation.
    unsafe { query(handle, bounds, Output::Ids(output), capacity) }
}

unsafe extern "C" fn entities(
    handle: u64,
    bounds: *const abi::Bounds,
    output: *mut abi::EntityRow,
    capacity: u32,
) -> i32 {
    // SAFETY: the caller supplies capacity writable rows for this invocation.
    unsafe { query(handle, bounds, Output::Rows(output), capacity) }
}

#[inline]
unsafe fn query(handle: u64, bounds: *const abi::Bounds, output: Output, capacity: u32) -> i32 {
    abi::contain(|| {
        let current = ACTIVE.get();
        if current.is_null() {
            return abi::INVALID_HANDLE;
        }
        // SAFETY: scoped owns this thread's active frame until the callback returns.
        let frame = unsafe { &*current.cast::<Frame<'_>>() };
        if handle != frame.id {
            return abi::INVALID_HANDLE;
        }
        let null = match output {
            Output::Rows(p) => p.is_null(),
            Output::Ids(p) => p.is_null(),
        };
        if bounds.is_null() || null || capacity > 64 {
            return abi::BAD_ABI;
        }
        let Some(level) = frame
            .level
            .get()
            .or_else(|| frame.host.level("minecraft:overworld"))
        else {
            return abi::INVALID_HANDLE;
        };
        frame.level.set(Some(level));
        // SAFETY: the trusted guest supplies readable bounds for this call.
        let region = unsafe { bounds.read_unaligned() };
        if matches!(output, Output::Ids(_)) || reuse_batches() {
            #[cfg(feature = "native-frame-bench")]
            let begin = profile::start();
            let Some((count, ids)) =
                frame
                    .host
                    .client_entity_batch(level, region.min.into(), region.max.into())
            else {
                return abi::INVALID_HANDLE;
            };
            #[cfg(feature = "native-frame-bench")]
            let end = begin.map(|_| Instant::now());
            // SAFETY: the checked capacity is at most 64 and the result is a local array.
            let result = unsafe { write_batch(output, capacity, level.epoch().get(), count, &ids) };
            #[cfg(feature = "native-frame-bench")]
            profile::query(begin, end, count);
            return result;
        }
        let Output::Rows(output) = output else {
            return abi::BAD_ABI;
        };
        let Some(rows) = level.entities_in(frame.host, region.min, region.max) else {
            return abi::INVALID_HANDLE;
        };
        if rows.len() > capacity as usize {
            return abi::TOO_MANY;
        }
        for (index, row) in rows.iter().enumerate() {
            let value = abi::EntityRow {
                epoch: row.epoch().get(),
                id: row.id(),
                reserved: 0,
            };
            // SAFETY: the checked result fits the caller's writable array.
            unsafe { output.add(index).write_unaligned(value) };
        }
        rows.len() as i32
    })
}

#[inline]
unsafe fn write_batch(
    output: Output,
    capacity: u32,
    epoch: u64,
    count: u32,
    ids: &[u32; 64],
) -> i32 {
    if count > capacity || count > 64 {
        return abi::TOO_MANY;
    }
    let ids = &ids[..count as usize];
    match output {
        Output::Ids(out) => {
            // SAFETY: copy as bytes so the C output need not have Rust alignment.
            unsafe {
                ptr::copy_nonoverlapping(
                    ids.as_ptr().cast::<u8>(),
                    out.cast::<u8>(),
                    std::mem::size_of_val(ids),
                )
            };
        }
        Output::Rows(out) => {
            for (index, &id) in ids.iter().enumerate() {
                // SAFETY: count <= capacity and the caller supplied this writable array.
                unsafe {
                    out.add(index).write_unaligned(abi::EntityRow {
                        epoch,
                        id,
                        reserved: 0,
                    })
                };
            }
        }
    }
    count as i32
}

const ENTITIES: abi::EntityHost = abi::EntityHost {
    base: abi::Host {
        header: abi::Header::for_type::<abi::EntityHost>(),
        call: abi::ENTITY_CALL,
        read: None,
    },
    query: Some(entities),
};

static IDS: abi::IdHost = abi::IdHost {
    rows: abi::EntityHost {
        base: abi::Host {
            header: abi::Header::for_type::<abi::IdHost>(),
            ..ENTITIES.base
        },
        ..ENTITIES
    },
    call: abi::ENTITY_IDS_CALL,
    query_ids: Some(entity_ids),
};

enum Table {
    Hud,
    Rows,
    Ids,
}

struct RenderListener {
    callback: abi::Callback,
    table: Table,
}

#[mod_api::__subscriptions]
impl Hooks for RenderListener {
    fn render_frame(
        &self,
        host: &dyn ClientHost,
        _: &mut mod_api::RenderFrameEvent,
    ) -> mod_api::Flow {
        #[cfg(feature = "native-frame-bench")]
        let start = profile::start();
        let status = scoped(host, |id| {
            let (table, size) = match self.table {
                Table::Hud => (ptr::from_ref(&TABLE), TABLE.header.size),
                Table::Rows => (ptr::from_ref(&ENTITIES).cast(), ENTITIES.base.header.size),
                Table::Ids => (ptr::from_ref(&IDS).cast(), IDS.rows.base.header.size),
            };
            // SAFETY: pointer and size describe the complete table, beginning with the Host prefix.
            unsafe { (self.callback)(table, size, id) }
        });
        #[cfg(feature = "native-frame-bench")]
        if let Some(start) = start {
            profile::finish(start, status);
        }
        match status {
            0 => mod_api::Flow::Continue,
            1 => mod_api::Flow::Cancel,
            _ => panic!("native-c render_frame refused with {status}"),
        }
    }
}

struct Listener {
    callback: abi::Callback,
    started: Instant,
}

#[mod_api::__subscriptions]
impl Hooks for Listener {
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        let first = self.started.elapsed();
        let status = scoped(host, |id| {
            // SAFETY: this trusted DLL stays loaded, the table is immutable and the
            // handle grants a read only on this thread during the current callback.
            unsafe { (self.callback)(&TABLE, size_of::<abi::Host>() as u32, id) }
        });
        eprintln!(
            "native-c client_setup status={status} first_us={}",
            first.as_micros()
        );
        assert_eq!(status, 0, "native-c client_setup refused");
    }
}

/// The capability a mod asks for to read and write the clipboard.
const CLIPBOARD: &str = "clipboard";

/// Whether the manifest `text`, which [`manifest`] accepted, asks for the clipboard.
fn asks_clipboard(text: &str) -> Result<bool> {
    Ok(toml::from_str::<toml::Table>(text)?
        .get("capabilities")
        .and_then(toml::Value::as_array)
        .is_some_and(|asked| asked.iter().any(|one| one.as_str() == Some(CLIPBOARD))))
}

fn inventory(text: &str) -> Result<Manifest> {
    let mut fields: toml::Table = toml::from_str(text)?;
    let asked = fields.get("capabilities").and_then(toml::Value::as_array);
    // The generated bridge carries the clipboard; the hand-written C table has no such call.
    if !asked.is_some_and(|asked| {
        asked.is_empty() || matches!(asked.as_slice(), [one] if one.as_str() == Some(CLIPBOARD))
    }) {
        return Err("a native mod's capabilities are [] or [\"clipboard\"]".into());
    }
    // API 0.2 requires this marker on every inventory entry. No content
    // directory, registry service or registration hook is exposed to this DLL.
    fields.insert(
        "capabilities".into(),
        toml::Value::Array(vec!["registries".into()]),
    );
    Ok(Manifest::parse(&toml::to_string(&fields)?)?)
}

fn manifest(text: &str) -> Result<Manifest> {
    let m = inventory(text)?;
    if m.side != Side::Client
        || m.builtin
        || m.native.is_some()
        || m.wasm.is_some()
        || !m.internals.is_empty()
        || !m.jar.is_empty()
    {
        return Err("expected API-only client manifest without native patches or internals".into());
    }
    Ok(m)
}

fn verified_library(folder: &Path, digest: &str) -> Result<&'static libloading::Library> {
    if abi::TARGET != "x86_64-pc-windows-msvc" {
        return Err("native-c v1 currently supports Windows x64 MSVC only".into());
    }
    load_library(&folder.join("mod.dll"), digest)
}

/// Loads the library at `path` for the rest of the process, once its bytes match `digest`.
fn load_library(path: &Path, digest: &str) -> Result<&'static libloading::Library> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(format!("expected a regular file: {}", path.display()).into());
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ only, through LoadLibraryExW.
    }
    let mut file = options.open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(format!("{} SHA-256 mismatch", path.display()).into());
    }
    if abi::TARGET == "x86_64-pc-windows-msvc" {
        let image = object::read::pe::PeFile64::parse(&*bytes).map_err(|_| "invalid PE64")?;
        if image.architecture() != object::Architecture::X86_64
            || image.kind() != object::ObjectKind::Dynamic
        {
            return Err("expected AMD64 DLL".into());
        }
    }
    // SAFETY: the explicit directory or package opts into trusted native code. Constructors
    // can already run here. Retain even rejected modules for process lifetime.
    let library: libloading::Library = unsafe {
        #[cfg(windows)]
        {
            // LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, without the library's own folder: a DLL beside it
            // was not checked.
            libloading::os::windows::Library::load_with_flags(path, 0x1000)?.into()
        }
        #[cfg(not(windows))]
        {
            // Unlike on Windows, the file could be replaced after the check. Whoever can do that
            // already has the player's account.
            libloading::Library::new(path)?
        }
    };
    Ok(Box::leak(Box::new(library)))
}

#[cfg(feature = "generated-native")]
fn generated(folder: &Path, text: &str, manifest: &Manifest) -> Result<Box<dyn Hooks>> {
    use horizon_mod_native_bridge as bridge;

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Record {
        version: u32,
        target: String,
        sha256: String,
    }
    if folder.join("native-c.json").try_exists()? {
        return Err("ambiguous native package metadata".into());
    }
    let record: Record = serde_json::from_slice(&fs::read(folder.join("native-bridge.json"))?)?;
    if record.version != bridge::VERSION || record.target != bridge::TARGET {
        return Err("generated native version or target mismatch".into());
    }
    let library = verified_library(folder, &record.sha256)?;
    attach(library, text, manifest, asks_clipboard(text)?)
}

/// The attached modules: what the loader still has to tell them, and whether one stopped.
#[cfg(feature = "generated-native")]
static MODULES: std::sync::Mutex<Vec<horizon_mod_native_bridge::Module>> =
    std::sync::Mutex::new(Vec::new());

/// Gives each attached module that runs the packages of this start, itself among them, in dispatch
/// order. Call once, before the first hook. One that fails is stopped and named in the log.
#[cfg_attr(not(feature = "generated-native"), expect(unused_variables))]
pub(super) fn initialize(packages: &[mod_api::PackageInfo]) {
    #[cfg(feature = "generated-native")]
    for module in &*MODULES.lock().unwrap_or_else(|e| e.into_inner()) {
        if packages.iter().any(|p| p.id() == module.mod_id())
            && let Err(error) = module.initialize(packages)
        {
            log::error!("native mod {}: {error}", module.mod_id());
        }
    }
}

/// Whether the mod `id` is an attached module that failed since, and is called no more.
#[cfg_attr(not(feature = "generated-native"), expect(unused_variables))]
pub(super) fn stopped(id: &str) -> bool {
    #[cfg(feature = "generated-native")]
    return (MODULES.lock().unwrap_or_else(|e| e.into_inner()).iter())
        .any(|module| module.mod_id() == id && module.is_stopped());
    #[cfg(not(feature = "generated-native"))]
    false
}

/// The generated bridge's listener for a loaded library, made with exactly this manifest `text`.
#[cfg(feature = "generated-native")]
fn attach(
    library: &'static libloading::Library,
    text: &str,
    manifest: &Manifest,
    clipboard: bool,
) -> Result<Box<dyn Hooks>> {
    use horizon_mod_native_bridge as bridge;

    // SAFETY: explicit trusted native directory, verified and pinned DLL.
    let module = unsafe { bridge::Module::attach(library, text.as_bytes(), &manifest.id) }?;
    if clipboard {
        module.allow_clipboard();
    }
    MODULES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(module.clone());
    Ok(Box::new(module))
}

fn open(folder: &Path, manifest: u64) -> Result<(abi::Item, abi::Item, abi::Callback)> {
    let record: abi::Record = serde_json::from_slice(&fs::read(folder.join("native-c.json"))?)?;
    record.check()?;
    let library = verified_library(folder, &record.sha256)?;
    let mut descriptor = abi::Descriptor::default();
    // SAFETY: v1 promises the C entry signature and the caller supplies storage.
    let status = unsafe {
        let entry = library
            .get::<abi::Entry>(b"horizon_native_c_v1\0")
            .map_err(|e| format!("missing horizon_native_c_v1: {e}"))?;
        entry(&mut descriptor, size_of::<abi::Descriptor>() as u32)
    };
    if status != 0 {
        return Err(format!("horizon_native_c_v1 returned {status}").into());
    }
    Ok((
        record.hook,
        record.call,
        descriptor.validate(&record, manifest)?,
    ))
}

/// What [`install`] did with the paths it was given.
#[derive(Default)]
pub(super) struct Installed {
    pub started: Option<Instant>,
    /// The packages left out, by mod id, with the reason. Each has an entry that hears nothing,
    /// for the loader to refuse with the mods that need it.
    pub refused: Vec<(String, String)>,
}

/// Adds the mods `HORIZON_EXPERIMENTAL_NATIVE_C` names: one path or several, separated as in
/// `PATH`. A `.hmod` that can't run is left out and the others go on; a wrong path or a broken
/// test folder is an error.
pub(super) fn install(
    side: Side,
    game_dir: &Path,
    native: &mut Runtime,
    mods: &mut Vec<ModEntry>,
) -> Result<Installed> {
    let Some(paths) = std::env::var_os("HORIZON_EXPERIMENTAL_NATIVE_C") else {
        return Ok(Installed::default());
    };
    install_paths(&paths, side, game_dir, native, mods)
}

fn install_paths(
    paths: &std::ffi::OsStr,
    side: Side,
    #[cfg_attr(not(feature = "generated-native"), allow(unused_variables))] game_dir: &Path,
    native: &mut Runtime,
    mods: &mut Vec<ModEntry>,
) -> Result<Installed> {
    let started = Instant::now();
    // All paths first: a library's constructors run as it loads.
    let paths = std::env::split_paths(paths)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| {
            if !path.is_absolute() {
                return Err(format!("not an absolute path: {}", path.display()).into());
            }
            fs::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()).into())
        })
        .collect::<Result<Vec<_>>>()?;
    if paths.is_empty() {
        return Err("expected an absolute native-c package path".into());
    }
    // Unpacked C prototypes stay client-only. Validate that constraint for
    // the whole list before any valid package's DLL constructors can run.
    if side != Side::Client {
        #[cfg(not(feature = "generated-native"))]
        return Err("expected a client launch for unpacked native-c packages".into());
        #[cfg(feature = "generated-native")]
        if paths.iter().any(|path| !path.is_file()) {
            return Err("expected a client launch for unpacked native-c packages".into());
        }
    }
    #[cfg_attr(not(feature = "generated-native"), expect(unused_mut))]
    let mut installed = Installed {
        started: Some(started),
        ..Installed::default()
    };
    for path in paths {
        #[cfg(feature = "generated-native")]
        if path.is_file() {
            match package::install(&path, side, game_dir, native, mods) {
                Ok(refused) => installed.refused.extend(refused),
                // Without an id of its own it has no row on the Mods page.
                Err(error) => {
                    eprintln!("Horizon: native mod left out: {}: {error}", path.display())
                }
            }
            continue;
        }
        install_folder(&path, native, mods)?;
    }
    Ok(installed)
}

/// Adds the mod of an unpacked test folder.
fn install_folder(folder: &Path, native: &mut Runtime, mods: &mut Vec<ModEntry>) -> Result<()> {
    let started = Instant::now();
    let text = fs::read_to_string(folder.join("native-c.toml"))?;
    let manifest = manifest(&text)?;
    if native.built().iter().any(|m| m.id == manifest.id) {
        return Err("duplicate native-c mod id".into());
    }
    let built = BuiltMod {
        id: manifest.id.clone().leak(),
        version: manifest.version.clone().leak(),
        side: manifest.side,
    };
    #[cfg(feature = "generated-native")]
    if folder.join("native-bridge.json").try_exists()? {
        let listener = generated(folder, &text, &manifest)?;
        native.push_builtin(built, manifest);
        mods.push(ModEntry::new(built.id, listener));
        eprintln!(
            "generated-native id={} entry_us={}",
            built.id,
            started.elapsed().as_micros()
        );
        return Ok(());
    }
    if asks_clipboard(&text)? {
        return Err("native-c v1 has no clipboard: use a generated native package".into());
    }
    let (hook, call, callback) = open(folder, abi::manifest_id(text.as_bytes()))?;
    let loaded = started.elapsed();
    // Same in-memory inventory as builtins, with builtin=false. No source package.
    native.push_builtin(built, manifest);
    let listener: Box<dyn Hooks> = if hook == abi::FRAME_HOOK {
        let table = if call != abi::ENTITY_CALL {
            Table::Hud
        } else if !reuse_batches()
            || (cfg!(feature = "native-frame-bench")
                && std::env::var_os("HORIZON_ENTITY_ROWS").is_some())
        {
            eprintln!("native-c entity table=rows");
            Table::Rows
        } else {
            eprintln!("native-c entity table=ids");
            Table::Ids
        };
        Box::new(RenderListener { callback, table })
    } else {
        Box::new(Listener { callback, started })
    };
    mods.push(ModEntry::new(built.id, listener));
    eprintln!(
        "native-c build={} rustc={} id={} load_us={} entry_us={}",
        crate::GAME_BUILD_ID,
        crate::RUSTC_VERSION,
        built.id,
        loaded.as_micros(),
        started.elapsed().as_micros()
    );
    Ok(())
}

#[cfg(test)]
mod tests;

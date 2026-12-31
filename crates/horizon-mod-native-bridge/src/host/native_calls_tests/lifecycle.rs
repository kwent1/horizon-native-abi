//! What a module keeps past one call: values and files a world saves, listeners a data reload
//! prepares and applies, and what it lets go of when the world or the module stops.
use super::*;
use mod_api::__private::{
    built::LifecycleContext as BuiltContext,
    game::{
        ReloadContextNew, ReloadFilesNew, ServerReloadListenersOrder, ServerReloadResourcesInstall,
    },
    reload::*,
};
use mod_api::prelude::{ConfigServerHost, ModStateHost};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// Values of the module's own that are still alive, wherever the game keeps them.
static ALIVE: AtomicI32 = AtomicI32::new(0);
struct Counted(i32);
impl Counted {
    fn new(number: i32) -> Self {
        ALIVE.fetch_add(1, Ordering::SeqCst);
        Self(number)
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        ALIVE.fetch_sub(1, Ordering::SeqCst);
    }
}
fn alive() -> i32 {
    ALIVE.load(Ordering::SeqCst)
}

// The module's side.

type Visits = Arc<Counted>;
fn visits(number: i32) -> Visits {
    Arc::new(Counted::new(number))
}
static VISITS: AttachmentType<Visits> = AttachmentType {
    namespace: "probe",
    name: "visits",
    default: || visits(0),
    codec: Some(AttachmentCodec {
        encode: |visits| match visits.0 {
            13 => Err(AttachmentError::Encode),
            n => Ok(Compound::from_iter([("n".into(), Tag::Int(n))])),
        },
        decode: |saved| match saved.get(&"n".into()) {
            Some(Tag::Int(n)) => Ok(visits(*n)),
            _ => Err(AttachmentError::Decode),
        },
    }),
    copy_on_death: true,
    sync: false,
};
fn session(host: &mut dyn ServerHost) -> Result<Visits, AttachmentError> {
    /// The same kind of value, for as long as the world is open.
    static SESSION: AttachmentType<Visits> = AttachmentType {
        namespace: "probe",
        name: "session",
        default: || visits(100),
        codec: None,
        copy_on_death: false,
        sync: false,
    };
    SESSION.get(host.attachments(), Holder::Level)
}
fn file() -> ConfigPath {
    ConfigPath::new("machines/state.bin").unwrap()
}

pub(super) fn started(host: &mut dyn ServerHost) {
    let store = host.attachments();
    let count = VISITS.get(store, Holder::Level).map(|visits| visits.0);
    saw(count);
    if let Ok(count) = count {
        let next = visits(count + 1);
        VISITS.set(store, Holder::Level, next).unwrap();
        // What can't be written is refused, and the value before it stays.
        let bad = visits(13);
        saw(VISITS.set(store, Holder::Level, bad));
        saw(VISITS.get(store, Holder::Level).unwrap().0);
    }
    saw(VISITS.get_existing(store, Holder::Entity(5)).err());
    saw(session(host).unwrap().0);
    let state = host.world_data_files().read(&file());
    saw(state.map(|bytes| (bytes.len(), bytes == state_bytes())));
}
fn state_bytes() -> Vec<u8> {
    // More bytes than one buffer first holds.
    vec![7; 100_000]
}
pub(super) fn save_start(host: &mut dyn ServerHost, wait: bool) {
    let state = state_bytes();
    saw((wait, host.world_data_files().write(&file(), &state)));
}
pub(super) fn level_save(host: &mut dyn ServerHost, dimension: &str) {
    saw(dimension);
    // The level is written after this.
    let last = visits(50);
    saw(VISITS.set(host.attachments(), Holder::Chunk([1, -2]), last));
}
pub(super) fn stopping(host: &mut dyn ServerHost, dedicated: bool) {
    saw((dedicated, session(host).unwrap().0));
}
pub(super) fn stopped(host: &mut dyn ServerHost, dedicated: bool) {
    // The world is gone, the services are not.
    let gone = VISITS.get(host.attachments(), Holder::Level).err();
    saw((dedicated, gone, host.world_data_files().read(&file())));
}

/// What the last reload applied.
static LIVE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Whether the module names a listener twice.
static TWICE: AtomicBool = AtomicBool::new(false);

/// Publishes the files of its folder, and refuses one that says so.
struct Rules {
    folder: &'static str,
    _counted: Counted,
}
impl ServerReloadListener for Rules {
    fn prepare(
        &self,
        context: &ServerReloadContext,
    ) -> Result<Box<dyn ReloadApply>, ReloadResourceError> {
        let mut read = Vec::new();
        for id in context.list() {
            let text = String::from_utf8_lossy(context.read(id).unwrap()).into_owned();
            match &*text {
                "bad" => return Err(ReloadResourceError::new(id.clone(), TooHigh)),
                _ => read.push((id.to_string(), text)),
            }
        }
        let (folder, held) = (self.folder, Counted::new(0));
        Ok(<dyn ReloadApply>::new(move || {
            let _held = held;
            saw(format_args!("apply {folder}"));
            LIVE.lock().unwrap().extend(read);
        }))
    }
}
fn listener(name: &str) -> Identifier {
    Identifier::parse(&format!("probe:{name}")).unwrap()
}
pub(super) fn listen(event: &mut AddServerReloadListenersEvent<'_>) {
    let folder = |name: &str| FileToIdConverter::json(name).unwrap();
    let rules = |folder| {
        let _counted = Counted::new(0);
        Arc::new(Rules { folder, _counted })
    };
    let key = ListenerKey::<Rules>::new(listener("late"));
    let list = &mut *event.listeners;
    list.add_retained_listener(&key, folder("late"), rules("late"))
        .unwrap();
    list.add_listener(listener("early"), folder("early"), rules("early"))
        .unwrap();
    list.add_dependency(listener("early"), listener("late"))
        .unwrap();
    if TWICE.load(Ordering::SeqCst) {
        let again = list.add_listener(listener("early"), folder("early"), rules("again"));
        saw(again.unwrap_err().to_string());
    }
}
pub(super) fn reloaded(host: &dyn ServerHost) {
    let key = ListenerKey::<Rules>::new(listener("late"));
    let other = ListenerKey::<Boulder>::new(listener("late"));
    let resources = host.reload_resources();
    let folder = resources.listener(&key).map(|rules| rules.folder);
    saw((folder, resources.listener(&other).is_none()));
}
impl ServerReloadListener for Boulder {
    fn prepare(
        &self,
        _: &ServerReloadContext,
    ) -> Result<Box<dyn ReloadApply>, ReloadResourceError> {
        unreachable!()
    }
}

// The game's side.

/// What one world leaves on disk.
#[derive(Default)]
struct Disk {
    level: Vec<u8>,
    chunk: Vec<u8>,
    files: BTreeMap<String, Vec<u8>>,
}
fn write(kept: &Attachments) -> Vec<u8> {
    let root = horizon_core::nbt::NamedTag {
        name: "".into(),
        tag: Tag::Compound(kept.to_nbt()),
    };
    horizon_core::nbt::write_named(&root, Default::default()).unwrap()
}
fn read(bytes: &[u8]) -> Attachments {
    if bytes.is_empty() {
        return Attachments::default();
    }
    let (root, _) = horizon_core::nbt::read_named(bytes, Default::default()).unwrap();
    let Tag::Compound(root) = root.tag else {
        panic!("no compound");
    };
    Attachments::from_nbt(root)
}

/// The files of the open world.
#[derive(Default)]
struct Files(Mutex<Option<BTreeMap<String, Vec<u8>>>>);
impl ConfigFiles for Files {
    fn read(&self, file: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
        let files = self.0.lock().unwrap();
        let files = files.as_ref().ok_or(ConfigFileError::NoWorld)?;
        let bytes = files.get(file.as_str()).cloned();
        bytes.ok_or(ConfigFileError::NotFound)
    }
    fn write(&self, file: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
        let mut files = self.0.lock().unwrap();
        let files = files.as_mut().ok_or(ConfigFileError::NoWorld)?;
        files.insert(file.as_str().into(), bytes.into());
        Ok(())
    }
    fn list(
        &self,
        _: &ConfigPath,
        _: Option<&str>,
        _: u32,
    ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
        unreachable!()
    }
    fn stat(&self, _: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
        unreachable!()
    }
    fn delete(&self, _: &ConfigPath) -> Result<(), ConfigFileError> {
        unreachable!()
    }
}

#[derive(Default)]
struct Server {
    maps: HashMap<Holder, Attachments>,
    files: Files,
    resources: RetainedListeners,
}
impl Host for Server {}
mod_api::impl_host_areas!(Server, except(mod_state));
impl ModStateHost for Server {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        self
    }
}
impl AttachmentHost for Server {
    fn attachments(
        &mut self,
        holder: Holder,
        _: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError> {
        let map = self.maps.get_mut(&holder);
        map.ok_or(AttachmentError::MissingHolder)
    }
}
impl ServerHost for Server {}
mod_api::impl_server_host_areas!(Server, except(config));
impl ConfigServerHost for Server {
    fn world_data_files(&self) -> &dyn ConfigFiles {
        &self.files
    }
    fn reload_resources(&self) -> &dyn ServerReloadResources {
        &self.resources
    }
}

/// One world from its opening to the end of its server, on a thread of its own as the game's is.
fn world(module: &Module, disk: &mut Disk) -> Vec<String> {
    on_worker(|| {
        let _world = PhaseOwner::scope(ModPhase::World);
        let mut server = Server::default();
        server.maps.insert(Holder::Level, read(&disk.level));
        let chunk = Holder::Chunk([1, -2]);
        server.maps.insert(chunk, read(&disk.chunk));
        *server.files.0.lock().unwrap() = Some(std::mem::take(&mut disk.files));
        let dedicated = true;
        module.server_started(&mut server, &mut ServerStartedEvent { dedicated });
        module.world_save_start(&mut server, &mut WorldSaveStartEvent { wait: true });
        let dimension = "minecraft:overworld";
        module.level_save(&mut server, &mut LevelSaveEvent { dimension });
        disk.level = write(&server.maps[&Holder::Level]);
        disk.chunk = write(&server.maps[&chunk]);
        module.server_stopping(&mut server, &mut ServerStoppingEvent { dedicated });
        disk.files = server.files.0.lock().unwrap().take().unwrap();
        // The session and the numbers are still the open world's.
        assert!(module.is_stopped() || alive() > 0);
        server.maps.clear();
        let error_text = "disk full";
        let context = LifecycleContext::from(BuiltContext {
            authority: Authority::DedicatedServer,
            epoch: WorldEpoch::new(3),
            tick: TickId::new(9),
        });
        module.world_lifecycle(
            &mut server,
            &mut WorldLifecycleEvent {
                context: &context,
                phase: WorldPhase::WorldCloseFailed,
                error_text,
            },
        );
        module.server_stopped(&mut server, &mut ServerStoppedEvent { dedicated });
        seen()
    })
}

fn saving(module: &Module) {
    let mut disk = Disk::default();
    let closing = [
        "(true, Ok(()))",
        r#""minecraft:overworld""#,
        "Ok(())",
        "(true, 100)",
        r#"(WorldEpoch(3), TickId(9), WorldCloseFailed, "disk full")"#,
        "(true, Some(MissingHolder), Err(NoWorld))",
    ];
    let first = world(module, &mut disk);
    let opening = [
        "Ok(0)",
        "Err(Encode)",
        "1",
        "Some(MissingHolder)",
        "100",
        "Err(NotFound)",
    ];
    assert_eq!(first[..6], opening);
    assert_eq!(first[6..], closing);
    // Every value the closed world held went back to the module.
    assert_eq!(alive(), 0);
    assert_eq!(
        VISITS_ON_DISK.map(|at| number(&disk, at)),
        [Some(1), Some(50)]
    );
    // Only what has a codec is written.
    let level = read(&disk.level).to_nbt();
    let Some(Tag::Compound(ours)) = level.get(&"probe".into()) else {
        panic!("{level:?}");
    };
    assert_eq!(ours.len(), 1);

    let second = world(module, &mut disk);
    assert_eq!(second[0], "Ok(1)");
    assert_eq!(second[2], "2");
    assert_eq!(second[5], "Ok((100000, true))");
    assert_eq!(second[6..], closing);
    assert_eq!(number(&disk, 0), Some(2));

    // A value the module can't read is an error to it, and stays on disk as it was.
    let text = r#"{probe:{visits:{value:{n:"old"},copy_on_death:1b}},other:{kept:{value:{a:1}}}}"#;
    let Tag::Compound(foreign) = mod_api::parse_snbt(text).unwrap() else {
        panic!("no compound");
    };
    disk.level = write(&Attachments::from_nbt(foreign.clone()));
    let third = world(module, &mut disk);
    assert_eq!(third[..3], ["Err(Decode)", "Some(MissingHolder)", "100"]);
    assert_eq!(third[4..], closing);
    assert_eq!(read(&disk.level).to_nbt(), foreign);
    assert_eq!(alive(), 0);
}
const VISITS_ON_DISK: [usize; 2] = [0, 1];
fn number(disk: &Disk, at: usize) -> Option<i32> {
    let nbt = read([&disk.level, &disk.chunk][at]).to_nbt();
    let mut tag = Tag::Compound(nbt);
    for name in ["probe", "visits", "value", "n"] {
        let Tag::Compound(mut map) = tag else {
            return None;
        };
        tag = map.remove(&name.into())?;
    }
    match tag {
        Tag::Int(n) => Some(n),
        _ => None,
    }
}

fn register(module: &Module) -> Result<OrderedServerReload, ReloadOrderError> {
    let mut listeners = <ServerListenerRegistry as ServerReloadListenersOrder>::new();
    module.add_server_reload_listeners(
        &Server::default(),
        &mut AddServerReloadListenersEvent {
            listeners: &mut listeners,
        },
    );
    ServerReloadListenersOrder::finish(listeners)
}
/// Listeners registered here and prepared on a worker, from the files `[folder, name, text]`.
fn prepare(
    module: &Module,
    files: &[[&str; 3]],
) -> (
    Result<Vec<PreparedStep>, ReloadStageError>,
    RetainedListeners,
) {
    let ordered = register(module).unwrap();
    let mut resources = RetainedListeners::default();
    ServerReloadResourcesInstall::install(&mut resources, ordered.retained);
    let steps = on_worker(move || {
        let _world = PhaseOwner::scope(ModPhase::World);
        prepare_listeners(
            ordered.listeners,
            "server_reload_prepare",
            |_| None,
            |id, _| {
                let ours = files.iter().filter(|[folder, ..]| id.path() == *folder);
                let files = ours.map(|[_, name, text]| (listener(name), text.as_bytes().to_vec()));
                <ServerReloadContext as ReloadContextNew>::new(
                    <ReloadFiles as ReloadFilesNew>::new(files.collect()),
                )
            },
            ServerReloadListener::prepare,
        )
    });
    (steps, resources)
}
fn apply(steps: Vec<PreparedStep>) {
    apply_listeners(steps, "server_reload_apply", |()| {});
}
fn live() -> Vec<(String, String)> {
    std::mem::take(&mut LIVE.lock().unwrap())
}

fn reloading(module: &Module) {
    let files = [["late", "b", "two"], ["early", "a", "one"]];
    let one = |id: &str, text: &str| (format!("probe:{id}"), text.to_owned());
    let mut server = Server::default();
    let settle = |server: &mut Server| {
        module.world_saved(server, &mut WorldSavedEvent { wait: true });
        seen()
    };
    for _ in 0..3 {
        let (steps, resources) = prepare(module, &files);
        // Nothing is live before every listener has prepared.
        assert_eq!((seen(), live()), (vec![], vec![]));
        apply(steps.unwrap());
        assert_eq!(seen(), [r#"apply early"#, "apply late"]);
        assert_eq!(live(), [one("a", "one"), one("b", "two")]);
        server.resources = resources;
        assert_eq!(settle(&mut server), [r#"(Some("late"), true)"#]);
        // The retained listener alone: neither the last reload's nor what was applied.
        assert_eq!(alive(), 1);
    }

    // One that refuses takes back what the one before it prepared, and names its file.
    let (steps, resources) = prepare(module, &[files[1], ["late", "c", "bad"]]);
    let Err(ReloadStageError::Listener {
        listener: at,
        source,
    }) = steps
    else {
        panic!("prepared");
    };
    assert_eq!(
        (at, source.to_string()),
        (listener("late"), "probe:c: too high".into())
    );
    drop(resources);
    assert_eq!((seen(), live()), (vec![], vec![]));
    assert_eq!(settle(&mut server), [r#"(Some("late"), true)"#]);
    assert_eq!(alive(), 1);

    // A name taken twice refuses the whole order, to the module and to the game.
    TWICE.store(true, Ordering::SeqCst);
    let refused = register(module).err().unwrap();
    TWICE.store(false, Ordering::SeqCst);
    assert_eq!(seen(), [format!("{:?}", refused.to_string())]);

    server.resources = RetainedListeners::default();
    assert_eq!(settle(&mut server), ["(None, true)"]);
    assert_eq!(alive(), 0);
}

/// Prepared by a module that stops before the reload applies.
pub(super) struct Left(Vec<PreparedStep>, RetainedListeners);

pub(super) fn run(module: &Module) -> Left {
    saving(module);
    reloading(module);
    let (steps, resources) = prepare(module, &[["early", "a", "one"]]);
    Left(steps.unwrap(), resources)
}

/// Once the module has stopped, nothing of it runs, and the game's own reload goes on.
pub(super) fn after(module: &Module, Left(steps, resources): Left) {
    assert!(module.is_stopped());
    apply(steps);
    drop(resources);
    assert_eq!((seen(), live()), (vec![], vec![]));
    let (steps, _) = prepare(module, &[["early", "a", "bad"]]);
    assert_eq!(steps.unwrap().len(), 0);
    let mut disk = Disk::default();
    assert_eq!(world(module, &mut disk), Vec::<String>::new());
}

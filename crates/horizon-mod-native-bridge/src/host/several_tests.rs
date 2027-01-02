//! Several modules on one thread: what one does wrong stays its own.
use super::*;
use mod_api::prelude::{ClientViewClientHost, NetworkClientHost};
use mod_api::*;
use std::rc::Rc;

/// A module of `invoke` whose import 0 is the host method `import`.
fn module(id: &str, invoke: Invoke, import: &str) -> Module {
    static KEY: AtomicUsize = AtomicUsize::new(1 << 21);
    let linked = OnceLock::new();
    let _ = linked.set(Linked {
        imports: vec![boundary::import_id("ClientHost", import).unwrap()],
        ..Linked::default()
    });
    Module {
        inner: Arc::new(Instance {
            key: KEY.fetch_add(1, Ordering::Relaxed),
            id: id.into(),
            invoke,
            revision: wire::REVISION,
            linked,
            packet_filters: OnceLock::new(),
            left_out: Mutex::default(),
            stopped: AtomicBool::new(false),
            clipboard: AtomicBool::new(false),
            clipboard_refused: AtomicBool::new(false),
            slots: Mutex::default(),
            releases: Releases::default(),
        }),
        subscribed: &[],
        listeners: &[],
    }
}

fn tick(module: &Module, host: &mut dyn ClientHost) {
    let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    module.client_tick_post(host, &mut ClientTickPostEvent {});
}

/// Answers nothing.
unsafe extern "C" fn quiet(_: u64, _: Option<Serve>, _: u32, _: Bytes, out: *mut Bytes) -> i32 {
    // SAFETY: the bridge lends the output slot.
    unsafe { out.write_unaligned(Bytes::default()) };
    0
}

/// Calls import 0.
unsafe extern "C" fn asks(
    token: u64,
    serve: Option<Serve>,
    _: u32,
    _: Bytes,
    out: *mut Bytes,
) -> i32 {
    let mut reply = Bytes::default();
    // SAFETY: the bridge lends its entry and the output slot for this call.
    unsafe {
        let status = serve.unwrap()(token, 0, Bytes::default(), &mut reply);
        out.write_unaligned(Bytes::default());
        status
    }
}

/// Asks, then fails: what it was given is still its own when it stops.
unsafe extern "C" fn asks_and_fails(
    token: u64,
    serve: Option<Serve>,
    id: u32,
    input: Bytes,
    out: *mut Bytes,
) -> i32 {
    // SAFETY: as the caller's.
    assert_eq!(unsafe { asks(token, serve, id, input, out) }, 0);
    PANIC
}

/// A game whose `is_paused` ticks every module again, and which counts its open sockets.
struct Game(Rc<[Module]>, Arc<()>);
impl Host for Game {}
mod_api::impl_host_areas!(Game);
impl ClientHost for Game {}
mod_api::impl_client_host_areas!(Game, except(client_view, network));
impl ClientViewClientHost for Game {
    fn is_paused(&self) -> bool {
        let mods = self.0.clone();
        for module in &*mods {
            tick(module, &mut Game(mods.clone(), self.1.clone()));
        }
        true
    }
}
impl NetworkClientHost for Game {
    fn open_udp_socket(&self) -> Result<Arc<dyn UdpDatagramSocket>, UdpRefusal> {
        Ok(Arc::new(Socket(self.1.clone())))
    }
}
struct Socket(#[expect(dead_code, reason = "counted")] Arc<()>);
impl UdpDatagramSocket for Socket {
    fn local_addr(&self) -> String {
        unreachable!()
    }
    fn send_to(&self, _: &str, _: &[u8]) -> Result<u32, UdpSendError> {
        unreachable!()
    }
    fn poll(&self) -> Vec<UdpDatagram> {
        unreachable!()
    }
    fn is_closed(&self) -> bool {
        false
    }
    fn close(&self) {}
}

#[test]
fn endless_nesting_stops_the_module_that_nests() {
    mod_api::__private::initialize().unwrap();
    let run = || {
        let mods: Rc<[Module]> = [
            module("before", quiet, "is_paused"),
            module("loops", asks, "is_paused"),
            module("after", quiet, "is_paused"),
        ]
        .into();
        tick(&mods[1], &mut Game(mods.clone(), Arc::default()));
        let stopped: Vec<_> = mods.iter().map(Module::is_stopped).collect();
        assert_eq!(stopped, [false, true, false]);
        assert_eq!(DEPTH.get(), 0);
    };
    // The unoptimized dispatch needs more stack than a test's thread has.
    let thread = thread::Builder::new().stack_size(64 << 20);
    thread.spawn(run).unwrap().join().unwrap();
}

#[test]
fn a_stopped_module_gives_back_what_it_held() {
    mod_api::__private::initialize().unwrap();
    let open = Arc::new(());
    let mut game = Game([].into(), open.clone());
    let held = || Arc::strong_count(&open) - 2;
    let keeps = module("keeps", asks, "open_udp_socket");
    let fails = module("fails", asks_and_fails, "open_udp_socket");
    tick(&keeps, &mut game);
    assert_eq!(held(), 1);
    tick(&fails, &mut game);
    assert!(fails.is_stopped() && !keeps.is_stopped());
    assert_eq!(held(), 1);
}

#[test]
fn a_call_while_its_thread_ends_is_refused_and_stops_nothing() {
    struct AtEnd(Module);
    impl Drop for AtEnd {
        fn drop(&mut self) {
            tick(&self.0, &mut Game([].into(), Arc::default()));
        }
    }
    thread_local! { static AT_END: RefCell<Option<AtEnd>> = const { RefCell::new(None) }; }
    mod_api::__private::initialize().unwrap();
    let kept = module("kept", quiet, "is_paused");
    let module = kept.clone();
    thread::spawn(move || {
        // Set first, so dropped last: after the bridge's own state of the thread.
        AT_END.set(Some(AtEnd(module.clone())));
        tick(&module, &mut Game([].into(), Arc::default()));
    })
    .join()
    .unwrap();
    assert!(!kept.is_stopped());
}
